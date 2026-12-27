"""Two maps of what stands out in a recording, by time and frequency.

surprise(x)     from the spectrogram: how far the level of each frequency band is
                from its level over the last second or so, in standard deviations.
                Above 0: louder than expected. Below 0: quieter.
novelty(s, x)   from BirdNET+ V3.0's 2nd and 4th stages: how far the values of a
                cell are from the values of the same frequencies over the last
                second or so.

Both read only sound that has already played, except that the model itself reads
windows of 3 s. `python maps.py reference` must run once before novelty().
"""

import os
import sys

import numpy as np

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../latent-decode"))
import layers  # noqa: E402
import lib  # noqa: E402

CACHE = os.path.expanduser("~/.cache/oversample-research/salience")
FPS = 100  # columns a second, of both maps
ROWS = 96  # frequency bands, by octaves
LOW, HIGH = 100.0, 15000.0
HZ = LOW * (HIGH / LOW) ** ((np.arange(ROWS) + 0.5) / ROWS)
NFFT = 1024
STAGES = {"s2": "2nd stage", "s4": "4th stage"}
WINDOW_HOP = 0.5  # s between the model's windows


def spectrum(x):
    """Level in dB of each band, [ROWS, columns]. Low band first."""
    hop = lib.RATE // FPS
    n = len(x) // hop
    p = np.pad(x, NFFT // 2)
    w = np.hanning(NFFT)
    i = np.arange(n)[:, None] * hop + np.arange(NFFT)[None]
    P = np.abs(np.fft.rfft(p[i] * w, axis=1)) ** 2 / (w**2).sum()
    f = np.fft.rfftfreq(NFFT, 1 / lib.RATE)
    # Each band is a triangle at least as wide as two FFT bins.
    half = np.maximum(HZ * (2 ** (np.log2(HIGH / LOW) / ROWS) - 1), f[1])
    W = np.clip(1 - np.abs(f[None] - HZ[:, None]) / half[:, None], 0, None)
    W /= W.sum(1, keepdims=True)
    B = (P @ W.T).T
    # Noise has less speckle when the power is averaged over 30 ms and 3 bands.
    B = np.pad(B, 1, mode="edge")
    B = (B[:-2] + B[1:-1] + B[2:]) / 3
    B = (B[:, :-2] + B[:, 1:-1] + B[:, 2:]) / 3
    return 10 * np.log10(B + 1e-9)


def follow(a, tau, floor, dt):
    """How far each column of `a` [..., T] is from the mean of the columns before
    it (weights that fall to 1/e in `tau` s), and the usual size of that distance.
    With a leading axis of channels the distance is over all of them."""
    k = 1 - np.exp(-dt / tau)
    T = a.shape[-1]
    start = max(1, min(T, int(0.5 / dt)))
    m = a[..., :start].mean(-1)
    channels = a.ndim == 3
    size = lambda d: (d**2).mean(0) if channels else d**2
    v = size(a[..., :start] - m[..., None]).mean(-1)
    out = np.empty(a.shape[-2:], np.float32)
    for t in range(T):
        d = a[..., t] - m
        q = size(d)
        z = np.sqrt(q / (v + floor**2))
        out[:, t] = z if channels else np.sign(d) * z
        m = m + k * d
        v = v + k * (q - v)
    return out


def surprise(x, tau=1.0, L=None):
    L = spectrum(x) if L is None else L
    z = follow(L, tau, 3.0, 1 / FPS)
    # Less where the bands within an octave are as surprising.
    r = int(round(ROWS / np.log2(HIGH / LOW)))
    c = np.cumsum(np.pad(np.abs(z), ((r + 1, r), (0, 0)), mode="edge"), 0)
    around = (c[2 * r + 1 :] - c[: -2 * r - 1]) / (2 * r + 1)
    return np.sign(z) * np.clip(np.abs(z) - 0.5 * around, 0, None)


def heights(h):
    """Which row of a layer with `h` rows each band is in, as a fraction."""
    from strokes import scale

    return np.clip(scale()(HZ) * h - 0.5, 0, h - 1)


def windows(x):
    """Starts in samples of windows that cover x, which is padded by 1.5 s."""
    p = np.pad(x, (lib.WIN // 2, lib.WIN // 2))
    n = int(np.ceil(len(x) / (WINDOW_HOP * lib.RATE))) + 1
    at = (np.arange(n) * WINDOW_HOP * lib.RATE).astype(int)
    p = np.pad(p, (0, max(0, at[-1] + lib.WIN - len(p))))
    return p, at


def stages(s, x):
    """The layers over the whole of x, joined from windows that fade into each
    other, scaled by reference(): {name: [channels, rows, columns]}, with the
    layer's own columns per second."""
    ref = np.load(f"{CACHE}/reference.npz")
    p, at = windows(x)
    parts = {k: [] for k in STAGES}
    for i in range(0, len(at), 16):
        o = s.run(list(STAGES), {"input": np.stack([p[a : a + lib.WIN] for a in at[i : i + 16]]).astype(np.float32)})
        for k, a in zip(STAGES, o):
            parts[k].append(a)
    out = {}
    for k in STAGES:
        a = (np.concatenate(parts[k]) - ref[f"{k}_mean"]) / ref[f"{k}_sd"][None, :, :, None]
        w = a.shape[-1]
        fps = w / 3
        T = int(len(x) / lib.RATE * fps)
        t = (np.arange(T) + 0.5) / fps
        total, weight = np.zeros((*a.shape[1:3], T), np.float32), np.zeros(T, np.float32)
        for j, b in enumerate(at):
            c = (t - (b / lib.RATE - 1.5)) * fps - 0.5  # column of this window
            ok = np.where((c >= 0) & (c <= w - 1))[0]
            if not len(ok):
                continue
            c0 = np.minimum(c[ok].astype(int), w - 2)
            r = c[ok] - c0
            g = np.sin(np.pi * (c[ok] + 0.5) / w) ** 4 + 1e-4
            total[..., ok] += (a[j][..., c0] * (1 - r) + a[j][..., c0 + 1] * r) * g
            weight[ok] += g
        out[k] = total / weight, fps
    return out


def novelty(s, x, tau=1.0, st=None):
    """{name: [ROWS, columns at FPS]}"""
    st = stages(s, x) if st is None else st
    n = len(x) // (lib.RATE // FPS)
    out = {}
    for k, (a, fps) in st.items():
        z = follow(a, tau, 0.5, 1 / fps)
        y = heights(z.shape[0])
        y0 = np.minimum(y.astype(int), z.shape[0] - 2)
        z = z[y0] * (1 - (y - y0))[:, None] + z[y0 + 1] * (y - y0)[:, None]
        c = np.clip((np.arange(n) + 0.5) / FPS * fps - 0.5, 0, z.shape[1] - 1)
        c0 = np.minimum(c.astype(int), z.shape[1] - 2)
        out[k] = z[:, c0] * (1 - (c - c0)) + z[:, c0 + 1] * (c - c0)
    return out


def presence(L):
    """0 to 1: how far each band is over its background, which follows the level
    down in 0.2 s and up in 4 s. A steady sound is background after a few seconds."""
    down, up = 1 - np.exp(-1 / FPS / 0.2), 1 - np.exp(-1 / FPS / 4)
    base = np.percentile(L[:, : FPS // 2], 20, axis=1)
    out = np.empty_like(L)
    for t in range(L.shape[1]):
        d = L[:, t] - base
        out[:, t] = d
        base = base + np.where(d < 0, down, up) * d
    return np.clip((out - 5) / 10, 0, 1)


def both(L, sur, kind):
    """The two together: the shape is that of the sound in the spectrogram, the
    strength is surprise plus the novelty of the 4th stage (`kind`). A product of
    the two missed changes of kind, whose level is not surprising (odd.txt)."""
    return presence(L) * (np.clip(sur / 3, 0, 1.5) + np.clip((kind - 0.9) / 0.6, 0, 1.5))


def reference(count=400):
    """Mean of each cell and SD of each channel and row, over real recordings."""
    os.makedirs(CACHE, exist_ok=True)
    s = layers.session()
    x = np.stack([b[: lib.WIN] / max(np.abs(b[: lib.WIN]).max(), 1e-6) * 0.5 for _, b in layers.backgrounds(count)])
    out = {}
    for k in STAGES:
        a = np.concatenate([s.run([k], {"input": x[i : i + 16]})[0] for i in range(0, len(x), 16)])
        out[f"{k}_mean"] = a.mean(0)
        out[f"{k}_sd"] = (a - a.mean(0)).std((0, 3)) + 1e-3
    np.savez(f"{CACHE}/reference.npz", **out)
    print(len(x), "recordings", {k: v.shape for k, v in out.items()})


if __name__ == "__main__":
    if sys.argv[1:] == ["reference"]:
        reference()
