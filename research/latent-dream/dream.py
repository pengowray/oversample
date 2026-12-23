"""Changes a sound step by step until a sound recognition model gives the
answer asked for. The sound is a loop, so it plays without a gap and any 3 s of
it can be shown to the model.
"""

import csv
import os
import sys

import numpy as np
import torch
from scipy import ndimage

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../latent-decode"))
import lib
from onnx_torch import Net

RESEARCH = os.path.expanduser("~/.cache/oversample-research")
OUT = os.path.join(RESEARCH, "latent-dream")
V3 = f"{RESEARCH}/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_FP32.onnx"
LABELS = f"{RESEARCH}/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_Labels.csv"
V2 = os.path.expanduser("~/datasets/models/birdnet-v2.4-embeddings-fp32.onnx")
V2_LABELS = os.path.expanduser("~/datasets/models/birdnet_labels.txt")
RATE, WIN = 32000, 96000
LOOP = 4 * RATE  # length of a dream
DEV = "cuda"
torch.backends.cuda.cufft_plan_cache[0].max_size = 64
PLACE = torch.tensor(lib.place(), device=DEV)


def once(names, file):
    """Results of one method are in several files. A run with another split leaves
    the old ones there, and then a name comes twice."""
    twice = {str(n) for n in names if list(map(str, names)).count(str(n)) > 1}
    assert not twice, f"{sorted(twice)} are also in an earlier file than {file}: delete the one that is out of date"


def labels():
    with open(LABELS, encoding="utf-8-sig") as f:
        return list(csv.DictReader(f, delimiter=";" if ";" in open(LABELS, encoding="utf-8-sig").readline() else ","))


class Ears:
    """BirdNET+ V3.0, with BirdNET V2.4 beside it if `both`. Called with
    windows [N, WIN]; gives V3.0's scores before the sigmoid, V3.0's grid and
    V2.4's scores before the sigmoid."""

    def __init__(self, both=False):
        self.v3 = Net(V3, ["add_3997", "clamp_4"], DEV)
        self.v2 = Net(V2, ["output"], DEV) if both else None

    def __call__(self, x):
        logits, grid = self.v3(x)
        if self.v2 is None:
            return logits, grid, None
        X = torch.nn.functional.pad(torch.fft.rfft(x), (0, WIN // 4))
        return logits, grid, self.v2(torch.fft.irfft(X, n=WIN * 3 // 2) * 1.5)[0]


def v2_labels():
    """Scientific names in the order of V2.4's scores."""
    return [n.strip().split("_")[0] for n in open(V2_LABELS, encoding="utf-8") if n.strip()]


# ---- readings of the grid, as in ../latent-decode


def steps_of(grid):
    """grid [N, 1280, 7, 9] -> [N, 9, 1280], prepared and without what the
    place in the window adds."""
    top = grid.amax(2, keepdim=True).clamp(min=6.1035156e-05)
    s = (top * (grid / top).clamp(6.1035156e-05, 1).pow(lib.POWER).mean(2, keepdim=True).pow(1 / lib.POWER)).squeeze(2)
    s = s.clamp(min=1e-8).sqrt().transpose(1, 2)
    return s / s.norm(dim=-1, keepdim=True) - PLACE


def reading(grid):
    """The mean of the middle steps, [N, 1280]."""
    return steps_of(grid)[:, lib.MIDDLE].mean(1)


# ---- a loop and what can happen to it on the way to the model


def band(x, lo=150.0, hi=15000.0):
    """Keeps lo to hi Hz."""
    f = torch.fft.rfftfreq(x.shape[-1], 1 / RATE, device=x.device)
    g = torch.sigmoid((f - lo) / 20) * torch.sigmoid((hi - f) / 100)
    return torch.fft.irfft(torch.fft.rfft(x) * g, n=x.shape[-1])


def unit(x):
    return x / x.square().mean(-1, keepdim=True).sqrt().clamp(min=1e-8)


def respeed(x, factor):
    """The loop played `factor` times faster (pitch and time together)."""
    # Lengths are multiples of 4,000: the GPU keeps memory for each new length.
    n = x.shape[-1]
    m = 4000 * round(n / factor / 4000)
    X = torch.fft.rfft(x)
    k = m // 2 + 1
    X = X[..., :k] if k <= X.shape[-1] else torch.nn.functional.pad(X, (0, k - X.shape[-1]))
    return torch.fft.irfft(X, n=m) * m / n


def coloured(n, m, slope, rng):
    """Noise with a level that falls by `slope` dB per octave."""
    X = torch.fft.rfft(torch.randn(n, m, device=DEV, generator=rng))
    f = torch.arange(X.shape[-1], device=DEV).clamp(min=1) / X.shape[-1]
    return unit(band(torch.fft.irfft(X * f[None] ** (-slope[:, None] / 6.02), n=m)))


def crops(x, per, rng, jitter):
    """x [N, LOOP] -> [N * per, WIN], windows from random places. `jitter`: 0 for
    the bare sound; 1 for speed, tone colour, echo and noise that differ each
    time, so that only a pattern that survives them is worth making."""
    n = x.shape[0]
    out = []
    for _ in range(per):
        r = torch.rand(6, generator=rng, device=DEV).tolist()
        y = respeed(x, 2 ** ((r[0] - 0.5) * 0.3 * jitter)) if jitter else x
        y = torch.cat([y, y], -1)[..., int(r[1] * y.shape[-1]) :]
        y = torch.cat([y, y], -1)[..., :WIN]
        if jitter:
            y = unit(y)
            X = torch.fft.rfft(y)
            f = torch.fft.rfftfreq(WIN, 1 / RATE, device=DEV)
            tilt = (f.clamp(min=100) / 2000) ** ((r[2] - 0.5) * 6 * jitter / 6.02)
            # Echo: noise that dies away in 0.05 to 0.4 s, under the direct sound.
            t = torch.arange(WIN, device=DEV) / RATE
            tail = torch.randn(WIN, generator=rng, device=DEV) * torch.exp(-6.9 * t / (0.05 + 0.35 * r[3]))
            h = tail / tail.square().sum().sqrt() * 0.5 * r[4] * jitter
            h[0] = 1
            y = torch.fft.irfft(X * tilt * torch.fft.rfft(h), n=WIN)
            snr = 6 + 20 * torch.rand(n, 1, generator=rng, device=DEV)
            slope = 6 * torch.rand(n, generator=rng, device=DEV)
            y = unit(y) + coloured(n, WIN, slope, rng) * 10 ** (-snr / 20)
        out.append(y)
    return torch.stack(out, 1).reshape(-1, WIN) * 0.05


def spec(x, nfft=1024, hop=256):
    w = torch.hann_window(nfft, device=x.device)
    return torch.stft(x, nfft, hop, window=w, return_complex=True, pad_mode="circular").abs() / w.sum() * 2


def fullness(x):
    """How evenly the sound fills the spectrogram: about 0.9 for steady noise,
    near 0 for a few thin lines."""
    S = spec(unit(x))
    return S.sum((1, 2)) / S.square().sum((1, 2)).sqrt() / (S.shape[1] * S.shape[2]) ** 0.5


class Gate:
    """Lets only a share of the spectrogram through, so the model hears nothing
    else. What counts is how much the model reacts to a cell (value times
    gradient), smoothed over about 60 ms. In the second half of the search only
    lines are let through: cells that the model reacts to more than to the
    pitches just above and below, joined over at least 60 ms. So the sound is
    notes, with neither specks nor patches of noise. The share shrinks from all
    to `keep` during the first 70% of the steps."""

    NFFT, HOP = 1024, 256

    def __init__(self, n, keep, steps):
        self.keep, self.steps = keep, steps
        self.w = torch.hann_window(self.NFFT, device=DEV)
        self.react, self.mask, self.S = None, None, None

    def __call__(self, x):
        self.S = torch.stft(x, self.NFFT, self.HOP, window=self.w, return_complex=True, pad_mode="circular")
        if self.S.requires_grad:
            self.S.retain_grad()
        S = self.S if self.mask is None else self.S * self.mask
        return torch.istft(S, self.NFFT, self.HOP, window=self.w, length=x.shape[-1])

    def update(self, k):
        """After the gradients of step k."""
        pool = torch.nn.functional.avg_pool2d
        a = pool((self.S.grad.conj() * self.S.detach()).real.abs()[:, None], (3, 7), 1, (1, 3))[:, 0]
        a = torch.nan_to_num(a / a.mean((1, 2), keepdim=True).clamp(min=1e-20))
        self.react = a if self.react is None else 0.95 * self.react + 0.05 * a
        # The last mask stays for the last 15% of the steps, so the sound settles.
        if k < 20 or k % 5 or k > 0.85 * self.steps:
            return
        share = self.keep ** min(1, (k - 20) / (0.7 * self.steps))
        r = self.react
        if k > 0.45 * self.steps:
            r = r * (r >= torch.nn.functional.max_pool2d(r[:, None], (7, 1), 1, (3, 0))[:, 0])
            share = share / 3  # the lines get 3 cells wide below
        r = r.flatten(1)
        cut = r.kthvalue(max(1, int(r.shape[1] * (1 - share))), 1).values[:, None, None]
        on = r.reshape(self.react.shape) > cut
        if k > 0.45 * self.steps:
            on = torch.tensor(np.stack([lines(v) for v in on.cpu().numpy()]), device=DEV)
        self.mask = pool(on.float()[:, None], (3, 3), 1, 1)[:, 0].mul(1.5).clamp(max=1)


def lines(on, shortest=8):
    """The connected lines that last `shortest` frames or more; if none does,
    the five longest."""
    lab, n = ndimage.label(on, np.ones((3, 3)))
    if not n:
        return on
    long = np.array([0] + [s[1].stop - s[1].start for s in ndimage.find_objects(lab)])
    if long.max() < shortest:
        shortest = max(1, np.sort(long)[-5:].min())
    return (long >= shortest)[lab]


# ---- the search


def dream(net, loss_of, n, steps=600, per=2, jitter=1.0, simple=0.0, start=0.02, lr=0.01, seed=0, x0=None, say=100, keep=None):
    """loss_of(what the model gives) -> [n * per]. Returns the loops
    [n, LOOP] and the last losses. `start`: level of the noise it begins from.
    `simple`: price of a full spectrogram. `keep`: share of the spectrogram the
    model may hear in the end (Gate)."""
    rng = torch.Generator(DEV).manual_seed(seed)
    x = torch.randn(n, LOOP, device=DEV, generator=rng) * start if x0 is None else x0.clone()
    x.requires_grad_()
    opt = torch.optim.Adam([x], lr=lr, betas=(0.9, 0.99))
    gate = Gate(n, keep, steps) if keep else lambda v: v
    for k in range(steps):
        for g in opt.param_groups:
            g["lr"] = lr * min(1, (k + 1) / 20) * (0.5 + 0.5 * np.cos(np.pi * k / steps)) + lr * 0.02
        y = gate(band(x))
        main = loss_of(*net(crops(y, per, rng, jitter * min(1, k / (0.3 * steps))))).reshape(n, per).mean(1)
        total = main
        if simple:
            total = total + simple * fullness(y)
        opt.zero_grad()
        total.sum().backward()
        if keep:
            gate.update(k)
        # One size of step per sound, whatever the model's gradient. A window
        # whose gradient overflows is left out.
        x.grad.nan_to_num_(0, 0, 0)
        x.grad /= x.grad.square().mean(-1, keepdim=True).sqrt().clamp(min=1e-20)
        opt.step()
        if say and (k % say == 0 or k == steps - 1):
            print(k, main.detach().cpu().numpy().round(2), flush=True)
    with torch.no_grad():
        return unit(gate(band(x))), main.detach().cpu().numpy()


def save(name, x):
    """16-bit WAV files, loudest sample at -3 dB."""
    import soundfile as sf

    os.makedirs(OUT, exist_ok=True)
    x = x / np.abs(x).max() * 0.7
    sf.write(f"{OUT}/{name}.wav", x, RATE, subtype="PCM_16")


def picture(path, sounds, titles, cols=4):
    """Spectrograms of several sounds, 60 dB range, 0 to 15 kHz."""
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    rows = -(-len(sounds) // cols)
    fig, ax = plt.subplots(rows, cols, figsize=(4.4 * cols, 2.7 * rows), squeeze=False)
    for a in ax.flat[len(sounds) :]:
        a.axis("off")
    for a, x, t in zip(ax.flat, sounds, titles):
        S = 20 * np.log10(spec(torch.as_tensor(x, dtype=torch.float32)[None])[0].numpy() + 1e-9)
        a.imshow(S, origin="lower", aspect="auto", extent=(0, len(x) / RATE, 0, 16), vmax=S.max(), vmin=S.max() - 60, cmap="magma")
        a.set_ylim(0, 15)
        a.set_title(t, fontsize=9)
    plt.tight_layout()
    plt.savefig(path, dpi=70)
