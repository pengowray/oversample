"""What kind of sound goes through each cell of the 4th or 5th layer of
BirdNET+ V3.0: a plain tone, a stack of harmonics, pulses or noise, and
whether a sound starts there.

  python textures.py fit                  fit the reading (CACHE/textures.npz)
                                          and print its test (textures.txt)
  python textures.py draw OUT.png FILE:START:TITLE ...
                                          the sound's picture above the reading

The reading is linear, on the layer's channels, like that of strokes.py. It is
fitted on sounds made here, over coloured noise, noise with the spectrum of real
recordings and the recordings themselves, and tested on others. A cell is 167 ms long and 1/14 of the picture high.
"""

import sys

import numpy as np
import torch

import layers
import lib
from strokes import coloured, scale

LAYER = {"s4": (14, 18, 128), "s5": (14, 18, 160)}
KINDS = ["nothing", "tone", "stack", "pulses", "noise"]
RNG = np.random.default_rng(33)


def fade(n, s=0.01):
    t = np.minimum(np.arange(n), np.arange(n)[::-1]) / lib.RATE
    return np.sin(np.pi * np.minimum(t / s, 1) / 2) ** 2


def band(n, mid, wide):
    F = np.fft.rfftfreq(n, 1 / lib.RATE)
    return np.fft.irfft(np.fft.rfft(RNG.standard_normal(n)) * (np.abs(np.log2(np.maximum(F, 1) / mid)) < wide / 2), n)


def steady(b):
    """Steady noise with the spectrum of a recording: nothing happens in it,
    whatever bands it has."""
    F = np.abs(np.fft.rfft(b[: len(b) // 2048 * 2048].reshape(-1, 2048) * np.hanning(2048), axis=1))
    # The quieter half of each frequency's moments, so that calls are not in it.
    f = np.interp(np.linspace(0, 1, lib.WIN // 2 + 1), np.linspace(0, 1, 1025), np.sort(F, 0)[: max(1, len(F) // 2)].mean(0))
    return np.fft.irfft(np.fft.rfft(RNG.standard_normal(lib.WIN)) * f, lib.WIN)


def scene(bg):
    """One 3 s window with 2 to 4 made sounds, one after another. Returns the
    sound and (kind, dB, time, length, lowest and highest Hz) of each."""
    x = coloured() if bg is None else bg.astype(np.float64)
    x = x / (x.std() + 1e-9)
    notes, t = [], RNG.uniform(0.1, 0.5)
    while t < 2.6:
        kind, db, length = KINDS[RNG.integers(1, 5)], RNG.uniform(-2, 22), RNG.uniform(0.25, 0.9)
        n = int(length * lib.RATE)
        s = np.arange(n) / lib.RATE
        if kind == "tone":
            mid, wide = 2 ** RNG.uniform(np.log2(600), np.log2(9000)), RNG.uniform(-0.5, 0.5) * (RNG.random() < 0.6)
            f = mid * 2 ** (wide * (s / length - 0.5))
            z, lo, hi = np.sin(2 * np.pi * np.cumsum(f) / lib.RATE), f.min() / 1.03, f.max() * 1.03
        elif kind == "stack":
            f0, count, tilt = 2 ** RNG.uniform(np.log2(110), np.log2(900)), RNG.integers(4, 24), RNG.uniform(0, 1.2)
            f = f0 * 2 ** (RNG.uniform(-0.3, 0.3) * (s / length - 0.5))
            first = RNG.integers(1, 4)
            ks = [k for k in range(first, first + count) if f0 * k < 13000]
            z = sum(np.sin(2 * np.pi * k * np.cumsum(f) / lib.RATE + RNG.uniform(0, 6.28)) / k**tilt for k in ks)
            lo, hi = f0 * ks[0] / 1.05, f0 * ks[-1] * 1.05
        else:
            mid, wide = 2 ** RNG.uniform(np.log2(900), np.log2(8000)), RNG.uniform(0.3, 1.8)
            tonal = kind == "pulses" and RNG.random() < 0.5
            z = np.sin(2 * np.pi * mid * s) if tonal else band(n, mid, wide)
            half = 0.08 if tonal else wide / 2
            lo, hi = mid * 2**-half, mid * 2**half
            if kind == "pulses":
                rate, duty = 2 ** RNG.uniform(3, 5.3), RNG.uniform(0.25, 0.6)
                z = z * np.convolve(((s * rate) % 1 < duty).astype(float), np.hanning(65) / np.hanning(65).sum(), "same")
        z = z * fade(n, RNG.choice([0.004, 0.01, 0.03]))
        p = int(t * lib.RATE)
        m = min(n, lib.WIN - p)
        x[p : p + m] += (z / (np.sqrt((z**2).mean()) + 1e-9) * 10 ** (db / 20))[:m] * 0.5
        notes.append((kind, db, t, length, lo, hi))
        t += length + RNG.uniform(0.2, 0.6)
    return (x / np.abs(x).max() * 0.5).astype(np.float32), notes


def truth(notes, h, w, y, real):
    """Per cell: its kind, whether a sound starts in it, and its loudness; -1
    where it can't be said."""
    kind = np.full((h, w), -1 if real else 0)
    start = np.full((h, w), -1 if real else 0)
    loud = np.zeros((h, w))
    a, b = np.arange(w) / w * 3, (np.arange(w) + 1) / w * 3
    top, low = np.arange(h) / h, (np.arange(h) + 1) / h
    for k, db, t, length, lo, hi in notes:
        # The picture's height runs from the highest frequency down.
        y0, y1 = y(hi), y(lo)
        rows = np.minimum(low, y1) - np.maximum(top, y0)
        cols = np.minimum(b, t + length) - np.maximum(a, t)
        r = rows > (0 if k == "tone" else 0.5 / h)
        near = (low > y0 - 1 / h) & (top < y1 + 1 / h)
        kind[np.ix_(near, cols > -3 / w)] = -1
        full = cols > 0.7 * 3 / w
        kind[np.ix_(r, full)] = KINDS.index(k)
        loud[np.ix_(r, cols > 0)] = db
        c = int(t / 3 * w)
        start[np.ix_(near, np.abs(np.arange(w) - c) <= 1)] = -1
        start[np.ix_(r, full & (np.arange(w) > c + 1))] = 0
        start[r, c] = 1
    return kind, start, loud


def collect(s, y, bgs, n):
    X, T = {k: [] for k in LAYER}, []
    h, w, _ = LAYER["s4"]
    for a in range(0, n, 32):
        sc = []
        for i in range(32):
            # Coloured noise, a recording's steady noise (twice as often), or
            # the recording itself, where nothing is known of what is in it.
            b = None
            if i % 4:
                b = bgs[RNG.integers(len(bgs))][1]
                o = RNG.integers(0, len(b) - lib.WIN + 1)
                b = b[o : o + lib.WIN]
                b = None if b.std() < 1e-6 else steady(b) if i % 4 < 3 else b
            x, notes = scene(b)
            sc.append((x, truth(notes, h, w, y, b is not None and i % 4 == 3)))
        vs = s.run(list(LAYER), {"input": np.stack([q[0] for q in sc])})
        k, st, loud = (np.stack([q[1][j] for q in sc]) for j in range(3))
        no = np.argwhere((k == 0) & (st == 0))
        no = no[RNG.permutation(len(no))[: (k > 0).sum()]]
        i, r, c = np.concatenate([np.argwhere((k > 0) | (st == 1)), no]).T
        for l, v in zip(LAYER, vs):
            X[l].append(v[i, :, r, c])
        T.append(np.stack([k[i, r, c], st[i, r, c], loud[i, r, c]], 1))
    return {l: np.concatenate(v) for l, v in X.items()}, np.concatenate(T).astype(np.float32)


def fit():
    s, y = layers.session(), scale()
    bgs = layers.backgrounds(420)
    cut = len(bgs) * 3 // 4
    X, T = collect(s, y, bgs[:cut], 6400)
    Xt, Tt = collect(s, y, bgs[cut:], 1920)
    saved = {}
    for layer in LAYER:
        m, sd = X[layer].mean(0), X[layer].std(0) + 1e-4
        A, B = (torch.as_tensor((q - m) / sd, device="cuda", dtype=torch.float32) for q in (X[layer], Xt[layer]))
        t = torch.as_tensor(T, device="cuda")
        kind, start = torch.nn.Linear(A.shape[1], 5).cuda(), torch.nn.Linear(A.shape[1], 1).cuda()
        opt = torch.optim.Adam([*kind.parameters(), *start.parameters()], 0.02, weight_decay=1e-5)
        ik, js = t[:, 0] >= 0, t[:, 1] >= 0
        weight = 1 / torch.bincount(t[ik, 0].long(), minlength=5).float()
        weight = weight / weight.mean()
        more = (t[js, 1] == 0).sum() / (t[js, 1] == 1).sum()
        for i in range(1500):
            opt.param_groups[0]["lr"] = 0.02 * (1 - i / 1500) + 1e-4
            loss = torch.nn.functional.cross_entropy(kind(A[ik]), t[ik, 0].long(), weight=weight)
            loss = loss + torch.nn.functional.binary_cross_entropy_with_logits(start(A[js])[:, 0], t[js, 1], pos_weight=more)
            opt.zero_grad(), loss.backward(), opt.step()
        with torch.no_grad():
            k, q = kind(B).argmax(1).cpu().numpy(), start(B)[:, 0].cpu().numpy()
        K, S = Tt[:, 0].astype(int), Tt[:, 1]
        print(f"\n{layer}: {len(T)} cells to fit, {len(Tt)} to test")
        print(f"  {'made':8s}" + "".join(f"{n:>9s}" for n in KINDS) + "   (read as, share)   right by loudness: -2 to 6, 6 to 14, 14 to 22 dB")
        for j, n in enumerate(KINDS):
            by = "" if not j else "   " + " ".join(f"{(k[(K == j) & (Tt[:, 2] >= lo) & (Tt[:, 2] < lo + 8)] == j).mean():.2f}" for lo in (-2, 6, 14))
            print(f"  {n:8s}" + "".join(f"{(k[K == j] == i).mean():9.2f}" for i in range(5)) + "                    " + by)
        a, b = q[S == 1], q[S == 0]
        # Chance that a start reads higher than a cell without one.
        o = np.argsort(np.argsort(np.concatenate([a, b])))[: len(a)]
        print(f"  starts: {(a > 0).mean():.2f} found, {(b > 0).mean():.2f} of the other cells also read as one, ranked right {(o.mean() - (len(a) - 1) / 2) / len(b):.3f}")
        for n, v in (("m", m), ("sd", sd), ("kw", kind.weight), ("kb", kind.bias), ("sw", start.weight), ("sb", start.bias)):
            saved[f"{layer}_{n}"] = v if isinstance(v, np.ndarray) else v.detach().cpu().numpy()
    np.savez(f"{lib.CACHE}/textures.npz", **saved)


def read(v, layer, z):
    """v [C, H, W] -> share of each kind [5, H, W], start [H, W] 0 to 1."""
    x = (v.reshape(len(v), -1).T - z[f"{layer}_m"]) / z[f"{layer}_sd"]
    k = x @ z[f"{layer}_kw"].T + z[f"{layer}_kb"]
    k = np.exp(k - k.max(1, keepdims=True))
    k /= k.sum(1, keepdims=True)
    q = 1 / (1 + np.exp(-(x @ z[f"{layer}_sw"].T + z[f"{layer}_sb"])))
    return k.T.reshape(5, *v.shape[1:]), q.reshape(v.shape[1:])


COLOUR = {"tone": "#e8e8ee", "stack": "#c08bff", "pulses": "#b4e33d", "noise": "#5cc8ff"}


def draw(layer="s4"):
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    s, z = layers.session(), np.load(f"{lib.CACHE}/textures.npz")
    items = [a.rsplit(":", 2) for a in sys.argv[3:]]
    fig, ax = plt.subplots(2, len(items), figsize=(3.6 * len(items), 6), facecolor="#15161a", squeeze=False)
    for j, (path, start, title) in enumerate(items):
        x = lib.read(path, float(start), 3)
        pic, v = s.run(["picture", layer], {"input": np.pad(x, (0, lib.WIN - len(x)))[None]})
        ax[0, j].imshow(1 - pic[0, 0], cmap="gray", aspect="auto", extent=(0, 3, 1, 0), vmin=0.25)
        ax[0, j].set_title(title, color="#ddd", fontsize=11, loc="left")
        k, q = read(v[0], layer, z)
        rgb = sum(k[1 + i][..., None] * np.array([int(c[a : a + 2], 16) / 255 for a in (1, 3, 5)]) for i, c in enumerate(COLOUR.values()))
        ax[1, j].imshow(np.clip(rgb, 0, 1), aspect="auto", extent=(0, 3, 1, 0))
        for r, c in np.argwhere(q > 0.7):
            ax[1, j].plot([(c + 0.5) / 18 * 3] * 2, [r / 14, (r + 1) / 14], color="#ff4d6d", lw=2)
        for b in ax[:, j]:
            b.set_xticks([]), b.set_yticks([])
    for i, (n, c) in enumerate([*COLOUR.items(), ("start", "#ff4d6d")]):
        fig.text(0.3 + i * 0.09, 0.015, n, color=c, fontsize=12)
    fig.tight_layout(pad=0.5, rect=(0, 0.04, 1, 1))
    fig.savefig(sys.argv[2], dpi=90, facecolor=fig.get_facecolor())


if __name__ == "__main__":
    {"fit": fit, "draw": draw}[sys.argv[1]]()
