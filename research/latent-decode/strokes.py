"""A drawing made from one middle layer of BirdNET+ V3.0: each cell of the
layer says whether a line, a click or a patch of noise goes through it, and for
a line how high in the cell and which way it goes.

  python strokes.py fit                    fit the reading (CACHE/strokes.npz)
                                           and print its test (strokes.txt)
  python strokes.py draw OUT.png FILE:START:TITLE ...
                                           the sound's picture above the drawing

The reading is linear: weights on the layer's channels. It is fitted on sounds
made here, whose lines are known, over coloured noise and real recordings, and
tested on others. "Picture only" is the direction found in the model's input
picture (structure tensor, the usual way to find a line's direction).
"""

import sys

import numpy as np
import torch

import layers
import lib

LAYER = {"s2": (56, 71, 48), "s3": (28, 36, 64)}
KINDS = ["nothing", "line", "click", "noise"]
RNG = np.random.default_rng(21)
SPAN = 0.1  # s between the two ends a line's direction is measured over


def scale():
    """Frequency in Hz -> height in the picture, 0 at the top to 1."""
    import onnx
    from onnx import numpy_helper

    m = onnx.load(lib.MODEL)
    fb = next(numpy_helper.to_array(i) for i in m.graph.initializer if i.name == "permute_1")
    f = np.arange(1025) * lib.RATE / 2048
    mid = (fb * f[:, None]).sum(0) / np.maximum(fb.sum(0), 1e-9)
    row = (126 - np.arange(1, 127) + 0.5) / 125
    return lambda hz: np.interp(hz, mid[1:127], row)


def coloured():
    n = lib.WIN
    F = np.fft.rfftfreq(n, 1 / lib.RATE)
    z = np.fft.rfft(RNG.standard_normal(n)) * (np.maximum(F, 50) / 1000) ** RNG.uniform(-1.2, 0.2)
    return np.fft.irfft(z, n)


def scene(bg, y):
    """One 3 s window with about 5 made sounds. Returns the sound and, for each,
    (kind, time, functions of time ...)."""
    x = coloured() if bg is None else bg.astype(np.float64)
    x = x / (x.std() + 1e-9)
    notes, t = [], RNG.uniform(0.15, 0.4)
    while t < 2.75:
        kind = RNG.choice(["line", "line", "line", "click", "noise"])
        db = RNG.uniform(-4, 22)
        if kind == "line":
            length, wide = RNG.uniform(0.08, 0.45), RNG.choice([0, 1]) * RNG.uniform(0.15, 1.5) * RNG.choice([-1, 1])
            mid, bend = 2 ** RNG.uniform(np.log2(900), np.log2(9000)), RNG.uniform(-0.4, 0.4) * (RNG.random() < 0.4)
            n = int(length * lib.RATE)
            u = np.linspace(-0.5, 0.5, n)
            f = np.clip(mid * 2 ** (wide * u + bend * (4 * u**2 - 0.5)), 300, 14000)
            env = np.sin(np.pi * np.minimum(np.minimum(u + 0.5, 0.5 - u) * length / 0.01, 1) / 2) ** 2
            z = np.sin(2 * np.pi * np.cumsum(f) / lib.RATE) * env
            info = (t, length, y(f))
        elif kind == "click":
            length = 0.012
            n = int(length * lib.RATE)
            z = RNG.standard_normal(n) * np.exp(-np.arange(n) / lib.RATE / 0.002)
            db += 8
            info = (t, length, None)
        else:
            length, mid, wide = RNG.uniform(0.1, 0.4), 2 ** RNG.uniform(np.log2(1200), np.log2(8000)), RNG.uniform(0.6, 1.4)
            n = int(length * lib.RATE)
            F = np.fft.rfftfreq(n, 1 / lib.RATE)
            z = np.fft.irfft(np.fft.rfft(RNG.standard_normal(n)) * (np.abs(np.log2(np.maximum(F, 1) / mid)) < wide / 2), n)
            info = (t, length, (y(mid * 2 ** (wide / 2)), y(mid * 2 ** (-wide / 2))))
        p = int(t * lib.RATE)
        n = min(len(z), lib.WIN - p)
        x[p : p + n] += (z / (np.sqrt((z**2).mean()) + 1e-9) * 10 ** (db / 20))[:n] * 0.5
        notes.append((kind, db, *info))
        t += length + RNG.uniform(0.15, 0.5)
    return (x / np.abs(x).max() * 0.5).astype(np.float32), notes


def truth(notes, h, w, real):
    """Per cell: kind (-1 is not used), a line's height in the cell (-0.5 to
    0.5), its rise (share of the picture's height over SPAN), its loudness."""
    kind = np.full((h, w), -1 if real else 0)
    at, rise, loud = np.zeros((h, w)), np.zeros((h, w)), np.zeros((h, w))
    tc = (np.arange(w) + 0.5) / w * 3
    for k, db, t, length, info in notes:
        for c in np.where((tc > t - 1.5 * 3 / w) & (tc < t + length + 1.5 * 3 / w))[0]:
            inside = t <= tc[c] <= t + length
            if k == "click":
                kind[:, c] = 2 if abs(tc[c] - t - 0.003) <= 1.5 / w else -1
            elif k == "noise":
                a, b = info
                rows = (np.arange(h) + 0.5) / h
                near = (rows > a - 1 / h) & (rows < b + 1 / h)
                kind[near, c] = -1
                if inside:
                    kind[(rows > a) & (rows < b), c] = 3
            else:
                f = lambda q: np.interp(q, np.linspace(t, t + length, len(info)), info)
                p = f(tc[c]) * h
                r = min(int(p), h - 1)
                kind[max(0, r - 1) : r + 2, c] = -1
                if inside:
                    kind[r, c], at[r, c] = 1, p - r - 0.5
                    a, b = max(t, tc[c] - SPAN / 2), min(t + length, tc[c] + SPAN / 2)
                    rise[r, c], loud[r, c] = (f(a) - f(b)) / max(b - a, 0.02) * SPAN, db
    return kind, at, rise, loud


def tensor(pic, h, w):
    """Direction of the line in each cell of the picture, as `rise`."""
    x = torch.as_tensor(1 - pic, device="cuda")[:, None]
    g = lambda z, s: torch.nn.functional.conv2d(z, k2(s), padding=k2(s).shape[-1] // 2)

    def k2(s):
        t = torch.arange(-int(3 * s), int(3 * s) + 1, device="cuda", dtype=torch.float32)
        e = torch.exp(-(t**2) / 2 / s**2)
        e = e / e.sum()
        return (e[:, None] * e[None])[None, None]

    x = g(x, 1.2)
    dy, dx = torch.gradient(x, dim=(2, 3))
    A, B, C = g(dx * dx, 4.0), g(dx * dy, 4.0), g(dy * dy, 4.0)
    th = 0.5 * torch.atan2(2 * B, A - C) + np.pi / 2  # along the line
    s = torch.tan(th).clamp(-20, 20)
    H, W = pic.shape[1:]
    s = -s * (SPAN / 3 * W) / H
    rr = ((torch.arange(h, device="cuda") + 0.5) / h * H).long()
    cc = ((torch.arange(w, device="cuda") + 0.5) / w * W).long()
    return s[:, 0][:, rr][:, :, cc].cpu().numpy()


def collect(s, y, layer, bgs, n):
    h, w, _ = LAYER[layer]
    X, T, P = [], [], []
    for a in range(0, n, 32):
        sc = []
        for i in range(32):
            real = (a + i) % 2 == 1
            b = bgs[RNG.integers(len(bgs))][1] if real else None
            if real:
                o = RNG.integers(0, len(b) - lib.WIN + 1)
                b = b[o : o + lib.WIN]
                b = None if b.std() < 1e-6 else b
            x, notes = scene(b, y)
            sc.append((x, truth(notes, h, w, b is not None)))
        v, pic = s.run([layer, "picture"], {"input": np.stack([q[0] for q in sc])})
        k, at, rise, loud = (np.stack([q[1][j] for q in sc]) for j in range(4))
        base = tensor(pic[:, 0], h, w)
        # All cells with a sound, and as many without as there are lines.
        yes, no = k > 0, np.argwhere(k == 0)
        no = no[RNG.permutation(len(no))[: (k == 1).sum() * 2]]
        for idx in (np.argwhere(yes), no):
            i, r, c = idx.T
            X.append(v[i, :, r, c]), T.append(np.stack([k[i, r, c], at[i, r, c], rise[i, r, c], loud[i, r, c], base[i, r, c]], 1))
    return np.concatenate(X), np.concatenate(T).astype(np.float32)


def fit():
    s, y = layers.session(), scale()
    bgs = layers.backgrounds(420)
    cut = len(bgs) * 3 // 4
    saved = {}
    for layer in LAYER:
        X, T = collect(s, y, layer, bgs[:cut], 3200)
        Xt, Tt = collect(s, y, layer, bgs[cut:], 1280)
        m, sd = X.mean(0), X.std(0) + 1e-4
        A, B = (torch.as_tensor((q - m) / sd, device="cuda", dtype=torch.float32) for q in (X, Xt))
        t = torch.as_tensor(T, device="cuda")
        kind = torch.nn.Linear(A.shape[1], 4).cuda()
        line = torch.nn.Linear(A.shape[1], 2).cuda()
        opt = torch.optim.Adam([*kind.parameters(), *line.parameters()], 0.02, weight_decay=1e-5)
        is_line = t[:, 0] == 1
        weight = 1 / torch.bincount(t[:, 0].long(), minlength=4).float().clamp(min=1)
        weight = weight / weight.mean()
        for i in range(1500):
            opt.param_groups[0]["lr"] = 0.02 * (1 - i / 1500) + 1e-4
            p = line(A[is_line])
            loss = torch.nn.functional.cross_entropy(kind(A), t[:, 0].long(), weight=weight) + torch.nn.functional.huber_loss(p[:, 0], t[is_line, 1], delta=0.3) * 4 + torch.nn.functional.huber_loss(p[:, 1], t[is_line, 2], delta=0.05) * 100
            opt.zero_grad(), loss.backward(), opt.step()
        with torch.no_grad():
            k, p = kind(B).argmax(1).cpu().numpy(), line(B).cpu().numpy()
        K = Tt[:, 0].astype(int)
        print(f"\n{layer}: {len(X)} cells to fit, {len(Xt)} to test. Cells of each kind that are read right:")
        for j, n in enumerate(KINDS):
            print(f"  {n:8s} {(k[K == j] == j).mean():.2f}   of the cells read as {n}, right: {(K[k == j] == j).mean():.2f}")
        L = K == 1
        slides = L & (np.abs(Tt[:, 2]) > 0.02)
        print("  up or down, right (0.50 is guessing), by loudness over the background:")
        for lo, hi in ((-4, 4), (4, 12), (12, 22)):
            q = slides & (Tt[:, 3] >= lo) & (Tt[:, 3] < hi)
            print(f"    {lo:3d} to {hi:2d} dB: layer {(np.sign(p[q, 1]) == np.sign(Tt[q, 2])).mean():.2f}, picture only {(np.sign(Tt[q, 4]) == np.sign(Tt[q, 2])).mean():.2f}   lines found {(k[L & (Tt[:, 3] >= lo) & (Tt[:, 3] < hi)] == 1).mean():.2f}")
        print(f"  height in the cell: correlation {np.corrcoef(p[L, 0], Tt[L, 1])[0, 1]:.2f}, rise: {np.corrcoef(p[L, 1], Tt[L, 2])[0, 1]:.2f}")
        for n, q in (("m", m), ("sd", sd), ("kw", kind.weight), ("kb", kind.bias), ("lw", line.weight), ("lb", line.bias)):
            saved[f"{layer}_{n}"] = q if isinstance(q, np.ndarray) else q.detach().cpu().numpy()
    np.savez(f"{lib.CACHE}/strokes.npz", **saved)


def read(v, layer, z):
    """v [C, H, W] -> chances [4, H, W], height in the cell, rise."""
    x = (v.reshape(len(v), -1).T - z[f"{layer}_m"]) / z[f"{layer}_sd"]
    k = x @ z[f"{layer}_kw"].T + z[f"{layer}_kb"]
    k = np.exp(k - k.max(1, keepdims=True))
    k /= k.sum(1, keepdims=True)
    p = x @ z[f"{layer}_lw"].T + z[f"{layer}_lb"]
    return k.T.reshape(4, *v.shape[1:]), *p.T.reshape(2, *v.shape[1:])


COLOUR = {"up": "#ffb347", "level": "#e8e8ee", "down": "#5cc8ff", "click": "#ff6b8b"}


def draw():
    import matplotlib

    matplotlib.use("Agg")
    import matplotlib.pyplot as plt

    s, z = layers.session(), np.load(f"{lib.CACHE}/strokes.npz")
    items = [a.rsplit(":", 2) for a in sys.argv[3:]]
    fig, ax = plt.subplots(2, len(items), figsize=(4.4 * len(items), 6.6), facecolor="#15161a", squeeze=False)
    for j, (path, start, title) in enumerate(items):
        x = lib.read(path, float(start), 3)
        x = np.pad(x, (0, lib.WIN - len(x)))
        pic, *vs = s.run(["picture", *LAYER], {"input": x[None]})
        ax[0, j].imshow(1 - pic[0, 0], cmap="gray", aspect="auto", extent=(0, 3, 1, 0), vmin=0.25)
        ax[0, j].set_title(title, color="#ddd", fontsize=12, loc="left")
        a = ax[1, j]
        for layer, v in zip(LAYER, vs):
            if layer != "s2":
                continue
            k, at, rise = read(v[0], layer, z)
            _, h, w = k.shape
            line = k[1]
            up_, dn = np.pad(line, ((1, 0), (0, 0)))[:-1], np.pad(line, ((0, 1), (0, 0)))[1:]
            for r, c in np.argwhere((line > 0.6) & (line >= up_) & (line >= dn)):
                t, f = (c + 0.5) / w * 3, (r + 0.5 + np.clip(at[r, c], -0.7, 0.7)) / h
                d, half = -rise[r, c] / SPAN, 1.5 / w * 1.15
                if abs(d) * half > 0.045:
                    half = 0.045 / abs(d)
                col = COLOUR["up" if rise[r, c] > 0.015 else "down" if rise[r, c] < -0.015 else "level"]
                a.plot([t - half, t + half], [f - d * half, f + d * half], color=col, lw=2.2, alpha=float((line[r, c] - 0.6) / 0.4) * 0.8 + 0.2, solid_capstyle="round")
            for r, c in np.argwhere(k[2] > 0.6):
                t = (c + 0.5) / w * 3
                a.plot([t, t], [r / h, (r + 1) / h], color=COLOUR["click"], lw=1.3, alpha=float((k[2][r, c] - 0.6) / 0.4) * 0.8 + 0.1)
        a.set_xlim(0, 3), a.set_ylim(1, 0)
        for b in ax[:, j]:
            b.set_facecolor("#0d0e11"), b.set_xticks([]), b.set_yticks([])
            [q.set_visible(False) for q in b.spines.values()]
    fig.tight_layout(pad=0.6, rect=(0.02, 0.05, 1, 1))
    for y, t in ((0.72, "The model's input"), (0.27, "Drawn from its 2nd stage")):
        fig.text(0.011, y, t, color="#ddd", fontsize=12, rotation=90, va="center", ha="center")
    for i, (n, c) in enumerate(COLOUR.items()):
        fig.text(0.35 + i * 0.09, 0.02, {"up": "rising", "down": "falling"}.get(n, n), color=c, fontsize=13, va="center")
    fig.savefig(sys.argv[2], dpi=100, facecolor=fig.get_facecolor())


if __name__ == "__main__":
    {"fit": fit, "draw": draw}[sys.argv[1]]()
