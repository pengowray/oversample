"""What BirdNET+ V3.0's middle layers hold that its last one has lost.

  python layers.py expose            write CACHE/v3_layers.onnx, a copy of the
                                     model with 6 middle layers as outputs
  python layers.py known             sounds made here, with known pitch, slide,
                                     length and rhythm, over real backgrounds
  python layers.py real              the sound of real moments (lib.FEATURES)
  python layers.py blur              how far one click and one tone spread
  python layers.py when              does the last layer say when in the 3 s
                                     each of two species is heard

The numbers are printed: collect them in layers.txt.

Each layer is read the same way: its cells within 0.33 s, averaged and their
highest value taken in 7 frequency bands, then ridge regression, scored on
recordings that were left out.
"""

import sys

import numpy as np

import lib

PATH = f"{lib.CACHE}/v3_layers.onnx"
# Output name, tensor in the model, what to call it. A cell's step in time.
LAYERS = [
    ("s1", "add_403", "1st"),
    ("s2", "add_550", "2nd"),
    ("s3", "add_697", "3rd"),
    ("s4", "add_1260", "4th"),
    ("s5", "add_2100", "5th"),
    ("s6", "add_3509", "6th"),
    ("grid", None, "last"),
]
RNG = np.random.default_rng(11)


def expose():
    import onnx
    from onnx import TensorProto, helper

    m = onnx.load(lib.MODEL)
    for name, tensor, _ in LAYERS[:-1]:
        m.graph.node.append(helper.make_node("Cast", [tensor], [name], to=TensorProto.FLOAT))
        m.graph.output.append(helper.make_tensor_value_info(name, TensorProto.FLOAT, None))
    m.graph.node.append(helper.make_node("Identity", ["upsample_bilinear2d"], ["picture"]))
    m.graph.output.append(helper.make_tensor_value_info("picture", TensorProto.FLOAT, None))
    onnx.save(m, PATH)


def session(gpu=True):
    lib.MODEL = PATH
    return lib.session(gpu)


def run(s, x):
    names = [n for n, _, _ in LAYERS]
    return dict(zip(names, s.run(names, {"input": x.astype(np.float32)})))


def pooled(a, t0, t1):
    """a [N, C, H, W], a time range in seconds per window -> [N, 14 C]: mean
    and highest value of the cells in the range, in 7 frequency bands."""
    n, c, h, w = a.shape
    out = np.empty((n, 2, c, 7), np.float32)
    for i in range(n):
        l = min(int(round(t0[i] / 3 * w)), w - 1)
        r = max(l + 1, int(round(t1[i] / 3 * w)))
        z = a[i, :, :, l:r].reshape(c, 7, h // 7, -1)
        out[i, 0], out[i, 1] = z.mean((2, 3)), z.max((2, 3))
    return out.reshape(n, -1)


def scores(X, Y, group, kinds, lam=(1e-3, 1e-2, 1e-1, 1)):
    """Held-out score per target, best of a few ridge strengths: R2, or for
    "class" the share of right answers between -1 and 1."""
    import torch

    X = torch.as_tensor(X, device="cuda", dtype=torch.float32)
    X = (X - X.mean(0)) / (X.std(0) + 1e-4)
    K = X @ X.T / X.shape[1]
    del X
    Y = torch.as_tensor(Y, device="cuda", dtype=torch.float32)
    u, g = np.unique(group, return_inverse=True)
    fold = np.random.default_rng(3).integers(0, 5, len(u))[g]
    P = torch.zeros(len(lam), *Y.shape, device="cuda")
    for f in range(5):
        tr, te = torch.as_tensor(np.where(fold != f)[0], device="cuda"), torch.as_tensor(np.where(fold == f)[0], device="cuda")
        w, V = torch.linalg.eigh(K[tr][:, tr].double())
        my = Y[tr].mean(0)
        A = V.T @ (Y[tr] - my).double()
        T = K[te][:, tr].double() @ V
        for i, l in enumerate(lam):
            P[i, te] = (T @ (A / (w + l * len(tr) * K.diagonal().mean())[:, None])).float() + my
    out = []
    for j, k in enumerate(kinds):
        ok = ~torch.isnan(Y[:, j])
        y, p = Y[ok, j], P[:, ok, j]
        out.append(((torch.sign(p) == y).float().mean(1) if k == "class" else 1 - ((p - y) ** 2).sum(1) / ((y - y.mean()) ** 2).sum()).max().item())
    return out


def table(title, targets, rows):
    print(f"\n{title}\n{'':26s}" + "".join(f"{n:>7s}" for _, _, n in LAYERS))
    for j, t in enumerate(targets):
        print(f"{t:26s}" + "".join(f"{rows[k][j]:7.2f}" for k, _, _ in LAYERS))


def backgrounds(n):
    from dense import excerpts

    e = excerpts()
    names = {}
    for x in e:
        names.setdefault(x[0], x)
    e = [list(names.values())[i] for i in RNG.permutation(len(names))[:n]]
    out = []
    for name, _, _, read in e:
        try:
            x = read()
        except Exception:
            continue
        if len(x) >= lib.WIN and x[: lib.WIN].std() > 1e-6:
            out.append((name, x))
    return out


def note(kind, mid, wide, length, up, rate, partials):
    """A made sound: `mid` Hz, `wide` octaves, `length` s."""
    n = int(length * lib.RATE)
    t = np.arange(n) / lib.RATE
    o = np.zeros(n)
    if kind in ("slide", "level", "stack"):
        w = wide if kind == "slide" else 0
        f = mid * 2 ** (up * w * (t / length - 0.5))
    elif kind == "bend":  # up then down, or down then up
        f = mid * 2 ** (up * wide * (0.5 - np.abs(2 * t / length - 1)))
    if kind == "noise":
        o = RNG.standard_normal(n)
        F = np.fft.rfftfreq(n, 1 / lib.RATE)
        o = np.fft.irfft(np.fft.rfft(o) * np.exp(-(np.log2(np.maximum(F, 1) / mid) ** 2) / (2 * (wide / 2) ** 2)), n)
    else:
        ph = 2 * np.pi * np.cumsum(f) / lib.RATE
        for k in range(1, partials + 1):
            if mid * k < 14000:
                o += np.sin(k * ph) / k**0.5
    env = np.sin(np.pi * np.minimum(np.minimum(t, length - t) / 0.01, 1) / 2) ** 2
    if rate:
        env = env * np.clip(np.sin(2 * np.pi * rate * t + RNG.uniform(0, 6.28)) * 1.5, 0, 1)
    o *= env
    return o / (np.sqrt((o**2).mean()) + 1e-9)


def known(count=5600):
    s = session()
    bg = backgrounds(420)
    print(len(bg), "background recordings,", count, "made sounds")
    kinds = ["slide", "level", "bend", "stack", "noise"]
    feats = {k: [] for k, _, _ in LAYERS}
    Y, group, xs, t0, t1 = [], [], [], [], []
    names = ["pitch (octaves)", "slides up or down", "bends up or down", "slide's size (octaves)", "level, not sliding", "tone or noise", "one tone or a stack", "length (octaves)", "pulsed or steady", "pulses a second (octaves)", "loudness over background"]
    how = ["", "class", "class", "", "class", "class", "class", "", "class", "", ""]

    def flush():
        r = run(s, np.stack(xs))
        for k, a in r.items():
            feats[k].append(pooled(a, t0, t1).astype(np.float16))
        xs.clear(), t0.clear(), t1.clear()

    for i in range(count):
        name, b = bg[i % len(bg)]
        a = RNG.integers(0, len(b) - lib.WIN + 1)
        x = b[a : a + lib.WIN].astype(np.float64)
        kind = kinds[i // len(bg) % 5]
        up = RNG.choice([-1, 1])
        mid, wide, length = 2 ** RNG.uniform(np.log2(1200), np.log2(8000)), RNG.uniform(0.25, 1.4), 2 ** RNG.uniform(-3.5, -1.7)
        rate = 2 ** RNG.uniform(np.log2(12), np.log2(60)) if length > 0.15 and RNG.random() < 0.4 else 0
        db = RNG.uniform(0, 20)
        c = RNG.uniform(1.15, 1.85)
        z = note(kind, mid, wide, length, up, rate, 1 if kind != "stack" else 5)
        p = int((c - length / 2) * lib.RATE)
        x[p : p + len(z)] += z * x.std() * 10 ** (db / 20)
        xs.append(x / np.abs(x).max() * 0.5), t0.append(c - 1 / 6), t1.append(c + 1 / 6)
        group.append(name)
        nan = np.nan
        Y.append([
            np.log2(mid / 1000), up if kind == "slide" else nan, up if kind == "bend" else nan,
            wide if kind == "slide" else nan, {"level": 1, "slide": -1}.get(kind, nan),
            {"noise": -1, "level": 1}.get(kind, nan), {"level": 1, "stack": -1}.get(kind, nan),
            np.log2(length), (1 if rate else -1) if length > 0.15 else nan, np.log2(rate) if rate else nan, db,
        ])  # fmt: skip
        if len(xs) == 32:
            flush()
    if xs:
        flush()
    Y = np.array(Y, np.float32)
    rows = {}
    for k, _, _ in LAYERS:
        X = np.concatenate(feats[k]).astype(np.float32)
        r = []
        # Each target alone, with the sounds that have it.
        for j in range(len(names)):
            ok = ~np.isnan(Y[:, j])
            r += scores(X[ok], Y[ok, j : j + 1], np.array(group)[ok], [how[j]])
        rows[k] = r
    print("sounds per row:", (~np.isnan(Y)).sum(0).tolist())
    table("made sounds (share right for the either-or rows, where 0.50 is guessing; otherwise R2)", names, rows)


def real():
    from dense import excerpts

    s = session()
    feats = {k: [] for k, _, _ in LAYERS}
    F, group = [], []
    todo = excerpts()
    for i in RNG.permutation(len(todo))[:1300]:
        name, _, _, read = todo[i]
        try:
            x = read()
        except Exception:
            continue
        if len(x) < lib.WIN or not x[: lib.WIN].any():
            continue
        w = np.stack([x[a : a + lib.WIN] for a in range(0, len(x) - lib.WIN + 1, lib.WIN)])
        w = w[w.std(1) > 1e-6]
        if not len(w):
            continue
        r, f = run(s, w), lib.measure(w)
        for k in (2, 4, 6):
            for n, a in r.items():
                feats[n].append(pooled(a, [k / 3] * len(w), [(k + 1) / 3] * len(w)).astype(np.float16))
            F.append(f[:, k]), group.extend([name] * len(w))
    F = np.concatenate(F)
    keep = np.sort(RNG.permutation(len(F))[:9000])
    F = (lib.rank(F) / len(F)).astype(np.float32)[keep]
    group = np.array(group)[keep]
    print(len(keep), "moments of", len(np.unique(group)), "recordings")
    rows = {}
    for k, _, _ in LAYERS:
        X = np.concatenate(feats[k])[keep].astype(np.float32)
        rows[k] = scores(X, F, group, [""] * F.shape[1])
    table("real sounds, R2 of each measurement's rank", lib.FEATURES, rows)


def blur():
    s = session()
    bg = backgrounds(60)
    print("\nwidth of the part of a layer that changes by half or more of the largest change")
    print(f"{'':8s}{'channels':>9s}{'cells high x wide':>20s}{'one cell':>10s}{'a 3 ms click':>14s}{'a level tone, 0.5 s':>21s}")
    res = {k: ([], []) for k, _, _ in LAYERS}
    shape = {}
    for name, b in bg:
        x = b[: lib.WIN].astype(np.float64)
        x = x / (x.std() + 1e-9) * 0.02
        a, c = x.copy(), x.copy()
        p = int(1.5 * lib.RATE)
        a[p : p + 96] += RNG.standard_normal(96) * 0.4
        n = lib.RATE // 2
        c[p - n // 2 : p - n // 2 + n] += 0.1 * np.sin(2 * np.pi * 2 ** RNG.uniform(np.log2(1500), np.log2(8000)) * np.arange(n) / lib.RATE) * np.hanning(n) ** 0.25
        r = run(s, np.stack([x, a, c]))
        for k, v in r.items():
            shape[k] = v.shape[1:]
            t = np.sqrt(((v[1] - v[0]) ** 2).sum(0)).mean(0)
            f = np.sqrt(((v[2] - v[0]) ** 2).sum(0)).mean(1)
            res[k][0].append((t > t.max() / 2).sum() * 3000 / len(t)), res[k][1].append((f > f.max() / 2).mean())
    for k, _, n in LAYERS:
        c, h, w = shape[k]
        print(f"{n:8s}{c:9d}{f'{h} x {w}':>20s}{3000 / w:7.0f} ms{np.median(res[k][0]):11.0f} ms{np.median(res[k][1]) * 100:15.0f}% of height")


def when(pairs=600):
    """The first half of one recording's window, then the second half of
    another's: is each one's best class higher in its own half?"""
    from decode import group_scores, labels
    from dense import excerpts

    s = session()
    todo, clips = excerpts(), []
    kinds = np.array([r[3] for r in labels()])
    for i in RNG.permutation(len(todo)):
        try:
            x = todo[i][3]()[: lib.WIN]
        except Exception:
            continue
        if len(x) == lib.WIN and x.std() > 1e-6:
            clips.append((todo[i][0], x / x.std() * 0.05))
        if len(clips) == 900:
            break
    half = lib.WIN // 2
    X = np.stack([c[1] for c in clips])
    zero = np.zeros((len(X), half), np.float32)
    # Each half alone, so that the class is known to be heard in it.
    P1, P2 = (np.concatenate([s.run(["predictions"], {"input": np.concatenate(z, 1)[a : a + 32].astype(np.float32)})[0] for a in range(0, len(X), 32)]) for z in ((X[:, :half], zero), (zero, X[:, half:])))
    c1, c2 = P1.argmax(1), P2.argmax(1)
    ok1, ok2 = np.where(P1.max(1) > 0.5)[0], np.where(P2.max(1) > 0.5)[0]
    todo = [(a, b) for a, b in zip(RNG.choice(ok1, pairs * 2), RNG.choice(ok2, pairs * 2)) if clips[a][0] != clips[b][0] and c1[a] != c2[b]][:pairs]
    right, group = [], []
    first, last = slice(0, 4), slice(5, 9)
    for k in range(0, len(todo), 32):
        ab = todo[k : k + 32]
        g = s.run(["grid"], {"input": np.stack([np.concatenate([X[a, :half], X[b, half:]]) for a, b in ab]).astype(np.float32)})[0]
        steps = lib.gmean(g, 2).transpose(0, 2, 1)
        _, _, z = group_scores(steps.reshape(-1, 1280))
        z = z.reshape(len(ab), 9, -1)
        off = len(kinds) - z.shape[2]
        for i, (a, b) in enumerate(ab):
            for c, own, other in ((c1[a], first, last), (c2[b], last, first)):
                right.append(z[i, own, c].max() > z[i, other, c].max())
                group.append(kinds[c + off])
    right, group = np.array(right), np.array(group)
    print(f"\nwhich half a class is heard in, read from the last layer: right {right.mean():.2f} of {len(right)}")
    for g, n in zip(*np.unique(group, return_counts=True)):
        print(f"  {g:15s} {right[group == g].mean():.2f} of {n}")


if __name__ == "__main__":
    {"expose": expose, "known": known, "real": real, "blur": blur, "when": when}[sys.argv[1]]()
