"""Shared by the scripts here: the model with its grid output, audio reading,
and the sound measurements the axes are compared with."""

import os
import subprocess
import sys

import numpy as np

RATE = 32000
WIN = 3 * RATE
STEPS = 9  # time steps of the grid in 3 s
POWER = 6.6359715  # of the model's generalised mean
CACHE = os.path.expanduser("~/.cache/oversample-research/latent-decode")
MODEL = os.path.join(CACHE, "v3_grid.onnx")


def session(gpu=True, threads=3):
    if gpu:
        import torch  # noqa: F401  (loads the CUDA libraries)

        sys.path.insert(0, os.path.expanduser("~/datasets/ortgpu"))
    import onnxruntime as ort

    if gpu:
        ort.preload_dlls(cuda=True, cudnn=True, directory="")
    o = ort.SessionOptions()
    o.intra_op_num_threads = threads
    o.log_severity_level = 3
    pr = ["CPUExecutionProvider"]
    if gpu:
        pr.insert(0, ("CUDAExecutionProvider", {"gpu_mem_limit": 6 * 2**30}))
    s = ort.InferenceSession(MODEL, o, providers=pr)
    if gpu:
        assert s.get_providers()[0] == "CUDAExecutionProvider", s.get_providers()
    return s


def gmean(x, axis):
    """The model's own average (generalised mean)."""
    top = np.maximum(x.max(axis, keepdims=True), 6.1035156e-05)
    r = np.clip(x / top, 6.1035156e-05, 1) ** POWER
    return np.squeeze(top * r.mean(axis, keepdims=True) ** (1 / POWER), axis)


def run(s, x):
    """x [N, WIN] -> window embedding [N, 1280], steps [N, 9, 1280] (each time
    step averaged over frequency the way the model averages the window), band
    activity [N, 7, 9], top 3 classes and confidences."""
    pred, emb, grid = s.run(["predictions", "embeddings", "grid"], {"input": x.astype(np.float32)})
    steps = gmean(grid, 2).transpose(0, 2, 1)
    bands = grid.mean(1)
    top = np.argsort(-pred, axis=1)[:, :3]
    return emb, steps, bands, top, np.take_along_axis(pred, top, 1)


def read(path, start=0.0, dur=None):
    """Mono float32 at RATE."""
    cmd = ["ffmpeg", "-v", "error", "-threads", "1", "-ss", str(start)]
    if dur:
        cmd += ["-t", str(dur)]
    cmd += ["-i", path, "-ac", "1", "-ar", str(RATE), "-f", "f32le", "-"]
    return np.frombuffer(subprocess.run(cmd, capture_output=True, check=True, stdin=subprocess.DEVNULL).stdout, np.float32).copy()


# ---- sound measurements -------------------------------------------------

NFFT, HOP = 1024, 256
SPS = RATE / HOP  # spectrogram columns per second
FEATURES = [
    "level", "loudest_over_floor", "peak_freq", "centroid", "spread", "tonality", "harmonic",
    "slope", "wobble", "flux", "duty", "mod_slow", "mod_mid", "mod_fast",
    "low_share", "mid_share", "high_share",
]  # fmt: skip


def measure(x, device="cuda"):
    """x [N, WIN] -> [N, 9, len(FEATURES)], each step measured over the 0.5 s
    around its middle. Frequencies are in octaves above 1 kHz."""
    import torch

    x = torch.as_tensor(x, device=device, dtype=torch.float32)
    w = torch.hann_window(NFFT, device=device)
    P = torch.stft(x, NFFT, HOP, window=w, center=True, return_complex=True).abs() ** 2 / (w**2).sum() / NFFT * 2
    f = torch.arange(NFFT // 2 + 1, device=device) * RATE / NFFT
    keep = (f >= 150) & (f <= 15000)
    P, f = P[:, keep], f[keep]
    floor = P.median(2, keepdim=True).values  # steady background per frequency
    F = (P - 1.5 * floor).clamp(min=0)  # what stands out of it
    oct_ = torch.log2(f / 1000)
    n, _, T = P.shape
    out = []
    half = int(0.25 * SPS)
    allE = P.sum(1)
    for k in range(STEPS):
        c = int((k + 0.5) / 3 * SPS)
        a, b = max(0, c - half), min(T, c + half)
        p, e = P[:, :, a:b], allE[:, a:b]
        fg = F[:, :, a:b]
        # If nothing stands out, use the whole sound.
        quiet = fg.sum((1, 2)) < 0.05 * p.sum((1, 2))
        s = torch.where(quiet[:, None, None], p, fg)
        m = s.sum(2)
        m = m / m.sum(1, keepdim=True).clamp(min=1e-20)
        level = 10 * torch.log10(e.mean(1) + 1e-12)
        over = 10 * torch.log10((p.amax(2) / (floor[:, :, 0] + 1e-12)).amax(1) + 1e-12)
        cen = (m * oct_).sum(1)
        spread = ((m * (oct_ - cen[:, None]) ** 2).sum(1)).sqrt()
        # Tonality: 1 for a single line, 0 for noise, per column weighted by energy.
        cs = s / s.sum(1, keepdim=True).clamp(min=1e-20)
        ent = -(cs * (cs + 1e-12).log()).sum(1) / np.log(len(f))
        we = s.sum(1)
        we = we / we.sum(1, keepdim=True).clamp(min=1e-20)
        ton = 1 - (ent * we).sum(1)
        # Peak track, energy weighted.
        pk = oct_[s.argmax(1)]
        pf = (pk * we).sum(1)
        t = torch.arange(b - a, device=device) / SPS
        tm = (we * t).sum(1, keepdim=True)
        # Slope from column to column where both are loud, so a gap between two
        # notes is not counted as a slide.
        wa = torch.sqrt(we[:, 1:] * we[:, :-1])
        d = (pk[:, 1:] - pk[:, :-1]).clamp(-0.3, 0.3)
        wn = wa.sum(1).clamp(min=1e-9)
        slope = (d * wa).sum(1) / wn * SPS
        wob = (d.abs() * wa).sum(1) / wn * SPS
        # Harmonic: how much of the log spectrum repeats at a regular spacing.
        lm = (m + 1e-9).log()
        lm = lm - lm.mean(1, keepdim=True)
        ac = torch.fft.irfft(torch.fft.rfft(lm, n=2 * lm.shape[1]).abs() ** 2)[:, : lm.shape[1]]
        ac = ac / ac[:, :1].clamp(min=1e-9)
        harm = ac[:, 6:140].amax(1) - ac[:, 6:140].amin(1)
        # Loudness pattern.
        le = 10 * torch.log10(s.sum(1) + 1e-9)
        flux = (le[:, 1:] - le[:, :-1]).clamp(min=0).mean(1) * SPS
        top = le.amax(1, keepdim=True)
        duty = (le > top - 12).float().mean(1)
        lin = s.sum(1) ** 0.5
        lin = lin / lin.mean(1, keepdim=True).clamp(min=1e-12)
        sp = torch.fft.rfft((lin - 1) * torch.hann_window(b - a, device=device), n=256).abs() ** 2
        mf = torch.arange(sp.shape[1], device=device) * SPS / 256
        mod = [10 * torch.log10(sp[:, (mf >= lo) & (mf < hi)].sum(1) + 1e-6) for lo, hi in ((2, 8), (8, 25), (25, 60))]
        shares = [m[:, (f >= lo) & (f < hi)].sum(1) for lo, hi in ((0, 1500), (1500, 5000), (5000, 15001))]
        out.append(torch.stack([level, over, pf, cen, spread, ton, harm, slope, wob, flux, duty, *mod, *shares], 1))
    return torch.stack(out, 1).cpu().numpy()


# ---- readings -------------------------------------------------------------

# Steps used, 0-based: the first two and last two of a window read a moment
# differently from the middle ones (steps_check.txt).
MIDDLE = slice(2, 7)


def prep(s):
    """A step as a direction (its length is kept apart, as `size`). The square
    root keeps the few largest of the 1,280 values from deciding everything."""
    s = np.maximum(s, 0).astype(np.float32) ** 0.5
    n = np.linalg.norm(s, axis=-1, keepdims=True)
    return s / np.maximum(n, 1e-6)


def place():
    """What a step's place in the window adds, whatever the sound (place.py)."""
    return np.load(f"{CACHE}/place.npz")["place"]


# ---- statistics -----------------------------------------------------------


def rank(x):
    return np.argsort(np.argsort(x, 0), 0).astype(np.float32)


def corr(a, b):
    a = (a - a.mean(0)) / (a.std(0) + 1e-9)
    b = (b - b.mean(0)) / (b.std(0) + 1e-9)
    return a.T @ b / len(a)


def within(p, rec):
    """Share of an axis's variance that is inside recordings."""
    _, r = np.unique(rec, return_inverse=True)
    c = np.bincount(r)
    m = np.stack([np.bincount(r, p[:, k]) / c for k in range(p.shape[1])], 1)
    return ((p - m[r]) ** 2).mean(0) / p.var(0)


def ridge(X, Y, folds, lam=30.0):
    """Held-out R2 per column of Y."""
    out = np.zeros_like(Y)
    for f in np.unique(folds):
        tr, te = folds != f, folds == f
        mx, my = X[tr].mean(0), Y[tr].mean(0)
        A = X[tr] - mx
        W = np.linalg.solve(A.T @ A + lam * np.eye(A.shape[1], dtype=np.float32), A.T @ (Y[tr] - my))
        out[te] = (X[te] - mx) @ W + my
    return 1 - ((Y - out) ** 2).sum(0) / ((Y - Y.mean(0)) ** 2).sum(0)
