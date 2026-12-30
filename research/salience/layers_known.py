"""Which layer of which model tells what, for sounds made here, where the answer is known.

  python layers_known.py make     8400 windows of 3 s over real backgrounds, the layers of
                                  all models for them -> CACHE/layers/known.npz (25 minutes on a busy computer)
  python layers_known.py          the table, on backgrounds and voices that were left out

Every reading is linear, on the mean of a layer over the middle 1.2 s in 7 bands of its
rows. Beside the layers: what the Garden has, the 128 mel rows that mn04 gets, and the plain
measurements of layers_sound.py.
"""

import glob
import sys
from concurrent.futures import ProcessPoolExecutor
from multiprocessing import get_context

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np
from scipy.signal import butter, sosfilt

from layers_lib import OUT, RATE, WIN, small

FILE = f"{OUT}/known.npz"
WHAT = [
    ("slide's speed, octaves a second", "r"), ("slides up or down", "c"), ("vibrato or steady", "c"), ("vibrato's rate", "r"),
    ("trembles (3 to 14 a second)", "c"), ("rate of that", "r"), ("rough (30 to 150 a second)", "c"), ("rate of that", "r"),
    ("regular or uneven starts", "c"), ("starts a second", "r"), ("echo or dry", "c"), ("length of the echo", "r"), ("near or far: sound over echo, dB", "r"),
    ("louder or softer, dB a second", "r"), ("brighter or darker, octaves a second", "r"), ("how many voices at once", "r"), ("chord: clean or clashing", "c"),
]  # fmt: skip
MID = (0.9, 2.1)


def fade(n, s=0.008):
    t = np.minimum(np.arange(n), np.arange(n)[::-1]) / RATE
    return np.sin(np.pi * np.minimum(t / s, 1) / 2) ** 2


def sines(f, r, partials):
    """A line at f(t) with partials whose levels fall off."""
    ph, tilt = 2 * np.pi * np.cumsum(f) / RATE, r.uniform(0.3, 1.6)
    y = np.zeros(len(f))
    for k in range(1, partials + 1):
        if f.max() * k < 14500:
            y += np.sin(k * ph + r.uniform(0, 6.28)) / k**tilt
    return y


def voice(r, B, n):
    """Speech (espeak-ng) or singing (families.py), dry."""
    b = B["said"] if r.random() < 0.5 else B["sung"]
    x = b[r.integers(len(b))]
    a = int(r.integers(0, max(1, len(x) - n)))
    y = x[a : a + n].astype(np.float64)
    y = np.pad(y, (0, n - len(y)))
    return y * fade(n)


def event(r, B, kind=None, n=None):
    """One short dry sound."""
    kind = kind or r.choice(["chirp", "click", "pluck", "voice", "burst", "stack"])
    if kind == "click":
        n = int(r.uniform(0.02, 0.06) * RATE)
        y = r.standard_normal(n) * np.exp(-np.arange(n) / RATE / r.uniform(0.001, 0.01))
        c = 2 ** r.uniform(9.5, 13)
        return sosfilt(butter(2, [c / 1.6, min(15000, c * 1.6)], "bandpass", fs=RATE, output="sos"), y)
    if kind == "pluck":
        n = int(r.uniform(0.25, 0.7) * RATE)
        return sines(np.full(n, 2 ** r.uniform(7.2, 10.8)), r, 12) * np.exp(-np.arange(n) / RATE / r.uniform(0.04, 0.2)) * fade(n, 0.003)
    n = n or int(r.uniform(0.06, 0.4) * RATE)
    if kind == "voice":
        return voice(r, B, max(n, int(0.2 * RATE)))
    if kind == "burst":
        c = 2 ** r.uniform(9.5, 13)
        return sosfilt(butter(2, [c / 1.3, min(15000, c * 1.3)], "bandpass", fs=RATE, output="sos"), r.standard_normal(n)) * fade(n)
    f = 2 ** (r.uniform(9, 12.8) + r.uniform(-0.6, 0.6) * np.linspace(-0.5, 0.5, n))
    if kind == "stack":
        f = f / 3
    return sines(f, r, 8 if kind == "stack" else 1) * fade(n)


def held(r, n):
    """A steady sound: a tone, a stack or noise in a band."""
    k = r.choice(["tone", "stack", "stack", "noise"])
    if k == "noise":
        c = 2 ** r.uniform(9, 12.8)
        return sosfilt(butter(2, [c / 1.4, min(15000, c * 1.4)], "bandpass", fs=RATE, output="sos"), r.standard_normal(n))
    return sines(np.full(n, 2 ** (r.uniform(8.5, 12.6) if k == "tone" else r.uniform(7, 10.3))), r, 1 if k == "tone" else 14)


def room(x, r, t60, over):
    """x in a room: the echo fades by 60 dB in t60 s (quicker for high sounds), and the sound
    itself is `over` dB over it."""
    n = int(min(3, t60 * 1.3) * RATE)
    h, t = np.zeros(n), np.arange(n) / RATE
    z = r.standard_normal(n)
    for lo, hi, k in ((80, 700, 1.15), (700, 3000, 1.0), (3000, 14500, r.uniform(0.35, 0.8))):
        h += sosfilt(butter(2, [lo, hi], "bandpass", fs=RATE, output="sos"), z) * 10 ** (-3 * t / (t60 * k))
    h[: int(r.uniform(0.002, 0.03) * RATE)] = 0
    m = len(x) + n
    wet = np.fft.irfft(np.fft.rfft(x, m) * np.fft.rfft(h, m), m)[: len(x)]
    return x * 10 ** (over / 20) / (x.std() + 1e-9) + wet / (wet.std() + 1e-9)


def scene(i, B):
    r = np.random.default_rng([77, i])
    x, y = np.zeros(WIN), np.full(len(WHAT), np.nan)
    kind = i % 7

    def put(z, t, g=1.0):
        a = int(t * RATE)
        z = z / (np.abs(z).max() + 1e-9) * g
        m = min(len(z), WIN - a)
        if m > 0:
            x[a : a + m] += z[:m]

    if kind == 0:  # slides, one after another, of all the same direction, or level tones
        up, t, sp = int(r.integers(-1, 2)), r.uniform(0, 0.2), 2 ** r.uniform(-0.5, 3)
        many = int(r.choice([1, 1, 8]))
        while t < 2.9:
            d = r.uniform(0.08, 0.5)
            if up:
                d = float(np.clip(d, 0.25 / sp, 2.0 / sp))
            n = int(d * RATE)
            f = 2 ** (r.uniform(9.3, 12.6 if many == 1 else 10.5) + up * sp * d * np.linspace(-0.5, 0.5, n))
            put(sines(np.minimum(f, 14500), r, many) * fade(n), t)
            t += d + r.uniform(0.03, 0.25)
        y[0] = up * sp
        if up:
            y[1] = up
    elif kind == 1:  # vibrato
        rate, deep = r.uniform(4, 9), 2 ** r.uniform(-2, 0.8) * (r.random() < 0.6)
        t = np.arange(WIN) / RATE
        many = int(r.choice([1, 6, 14]))
        f = 2 ** (r.uniform(9.3, 12) if many == 1 else r.uniform(7.3, 9.8)) * 2 ** ((deep * np.sin(2 * np.pi * rate * t) + 0.5 * np.cumsum(r.standard_normal(WIN)) / np.sqrt(WIN)) / 12)
        x += sines(f, r, many)
        y[2] = 1 if deep else -1
        if deep:
            y[3] = np.log2(rate)
    elif kind == 2:  # loudness that goes up and down
        t, z = np.arange(WIN) / RATE, held(r, WIN)
        slow = r.random() < 0.5
        rate = 2 ** (r.uniform(np.log2(3), np.log2(14)) if slow else r.uniform(np.log2(30), np.log2(150)))
        on = r.random() < 0.67
        x += z * (1 - on * r.uniform(0.4, 1) * (0.5 + 0.5 * np.sin(2 * np.pi * rate * t)))
        k = 4 if slow else 6
        y[k] = 1 if on else -1
        if on:
            y[k + 1] = np.log2(rate)
    elif kind == 3:  # the same sound again and again, evenly or not
        per = 2 ** r.uniform(np.log2(2), np.log2(12))
        n, even = int(3 * per), r.random() < 0.5
        at = np.arange(n) / per + r.uniform(0, 1 / per)
        if not even:
            at = np.sort(r.uniform(0, 3, n))
        z = event(r, B, r.choice(["chirp", "click", "pluck", "burst", "stack"]))
        z = z[: int(0.7 / per * RATE)] * fade(min(len(z), int(0.7 / per * RATE)), 0.004)
        for a in at:
            put(z, a, 10 ** (r.uniform(-4, 0) / 20))
        y[8], y[9] = 1 if even else -1, np.log2(per)
    elif kind == 4:  # a room
        t = r.uniform(0, 0.3)
        k = r.choice(["chirp", "click", "pluck", "voice", "burst", "stack", ""]) or None
        while t < 2.9:
            z = event(r, B, k)
            put(z, t, 10 ** (r.uniform(-8, 0) / 20))
            t += len(z) / RATE + r.uniform(0.05, 0.7)
        wet = r.random() < 0.75
        y[10] = 1 if wet else -1
        if wet:
            t60, over = 2 ** r.uniform(-2.3, 1.6), r.uniform(-12, 12)
            x[:] = room(x, r, t60, over)
            y[11], y[12] = np.log2(t60), over
    elif kind == 5:  # over seconds: louder or softer, brighter or darker
        t = np.arange(WIN) / RATE - 1.5
        if r.random() < 0.5:
            z = held(r, WIN)
        else:
            z, p = np.zeros(WIN), 0
            while p < WIN:
                e = event(r, B)
                m = min(len(e), WIN - p)
                z[p : p + m] += e[:m] / (np.abs(e).max() + 1e-9)
                p += len(e) + int(r.uniform(0.02, 0.2) * RATE)
        slope, sweep = r.uniform(-8, 8), r.uniform(-1.6, 1.6)
        c = 2 ** (10.8 + sweep * t)
        # A low-pass that moves: blocks of 20 ms, each with its own filter in the spectrum.
        z = z + 0.05 * z.std() * r.standard_normal(WIN)
        h = 640
        w = np.hanning(2 * h + 1)[:-1]
        p = np.pad(z, h)
        f = np.fft.rfftfreq(2 * h, 1 / RATE)
        q = np.zeros(len(p) + h)
        for a in range(0, len(p) - 2 * h + 1, h):
            q[a : a + 2 * h] += np.fft.irfft(np.fft.rfft(p[a : a + 2 * h] * w) / (1 + (f / c[min(WIN - 1, a)]) ** 4) ** 0.5)
        x += q[h : h + WIN] * 10 ** (slope * t / 20)
        y[13], y[14] = slope, sweep
    else:
        if r.random() < 0.55:  # voices at once
            n = int(r.integers(1, 7))
            for _ in range(n):
                k, t, z = r.choice(["chirp", "pluck", "voice", "burst", "stack"]), r.uniform(0, 0.3), np.zeros(WIN)
                e = event(r, B, k)
                e = e / (np.sqrt((e**2).mean()) + 1e-9)
                gap = r.uniform(0.02, 0.3)
                while t < 2.95:
                    a = int(t * RATE)
                    m = min(len(e), WIN - a)
                    z[a : a + m] += e[:m]
                    t += len(e) / RATE + gap * r.uniform(0.7, 1.3)
                x += z * 10 ** (r.uniform(-5, 0) / 20)
            y[15] = np.log2(n)
        else:
            clean = r.random() < 0.5
            t, root = r.uniform(0, 0.2), r.uniform(48, 72)
            while t < 2.9:
                d = r.uniform(0.3, 1.2)
                n = int(d * RATE)
                root += r.choice([-5, -2, 0, 2, 5])
                S = [[0, 4, 7, 12], [0, 3, 7, 12], [0, 7, 12, 16]] if clean else [[0, 1, 6, 11], [0, 1, 2, 7], [0, 6, 11, 13]]
                s = S[r.integers(3)]
                z = sum(sines(np.full(n, 440 * 2 ** ((root + q - 69) / 12)), r, 8) for q in s)
                put(z * fade(n) * np.exp(-np.arange(n) / RATE / r.uniform(0.3, 3)), t)
                t += d
            y[16] = 1 if clean else -1
    b = B["back"][(i // 7) % len(B["back"])]
    x = x / (np.sqrt((x**2).mean()) + 1e-9) + b / (b.std() + 1e-9) * 10 ** (-r.uniform(3, 30) / 20)
    return (x / np.abs(x).max() * 10 ** (r.uniform(-20, 0) / 20) * 0.7).astype(np.float32), y


def bank():
    said = [np.interp(np.arange(0, len(x), 0.5), np.arange(len(x)), x) for x in (np.load(p)["x"].astype(np.float64) for p in sorted(glob.glob(f"{small.MADE}/speech/*.npz"))) if len(x) > 8000]
    v = np.load(f"{small.MADE}/families/Voice.npy", mmap_mode="r")
    sung = [v[i].astype(np.float64) / 32768 for i in range(160) if i % 10][:100]
    return dict(said=said, sung=sung, back=[b[1][:WIN] for b in ll.layers.backgrounds(300)])


def middle(a, long=3.0):
    """[..., T] -> the mean and the highest value of the middle: [2, ...]."""
    T = a.shape[-1]
    p, q = int(MID[0] / long * T), max(int(MID[0] / long * T) + 1, int(np.ceil(MID[1] / long * T)))
    return np.stack([a[..., p:q].mean(-1), a[..., p:q].max(-1)]).astype(np.float16)


_w = None


def slow_part(x):
    """What has no quick GPU version here: Whisper's layers in a window of 3 s, Basic Pitch
    and the plain measurements."""
    global _w
    import soxr

    import layers_sound as snd

    if _w is None:
        import onnx

        # cut.py wants the lib.py of its own folder.
        was = sys.modules["lib"]
        sys.modules["lib"] = small
        m = ll.module("cut", "../small-models/cut.py").cut(3.0, 4)
        sys.modules["lib"] = was
        have = {o.name for o in m.graph.output}
        for n in small.SP_LAYERS:
            if n not in have:
                m.graph.output.append(onnx.helper.make_tensor_value_info(n, onnx.TensorProto.FLOAT, None))
        _w = small.ort_session(m.SerializeToString(), 1)
    out = {}
    x16 = soxr.resample(x, RATE, 16000).astype(np.float32)
    for i, a in enumerate(_w.run(small.SP_LAYERS, {"input_features": small.log_mel(x16, 300)[None]})):
        out[f"w{i}"] = middle(a[0].T[:, None])
    out["bp"] = middle(ll.pitches(soxr.resample(x, RATE, 22050).astype(np.float32)))
    d = snd.measure(x)
    out["dsp"] = middle(np.stack([d[k] for k in snd.NAMES]))
    return out


def make():
    B, N = bank(), 8400
    print({k: len(v) for k, v in B.items()}, flush=True)
    keep, Y, slow = {}, [], []
    with ProcessPoolExecutor(4, mp_context=get_context("spawn")) as ex:
        for a in range(0, N, 280):
            X, y = zip(*(scene(i, B) for i in range(a, a + 280)))
            X = np.stack(X)
            Y += y
            work = ex.map(slow_part, X, chunksize=8)
            b, s4 = ll.birdnet(X)
            m, lm = ll.tagger(X)
            got = {k: np.stack([middle(q) for q in v]) for k, v in (b | m).items()}
            told = np.moveaxis(ll.players(lm), 1, 2)
            G = []
            for x, s, t in zip(X, s4, told):
                kinds, start = ll.textures.read(s, "s4", ll._tex())
                g = ll.garden(x, dict(kinds=(kinds, 6.0), start=(start, 6.0), told=(t, 25.0)), 75)
                c = g[:, 22:53]
                G.append(np.concatenate([c.mean(1), c.std(1), c.max(1)]))
            got["garden"] = np.stack(G)
            c = lm[..., 90:210]
            got["mel"] = np.concatenate([c.mean(-1), c.std(-1), np.abs(np.diff(c, axis=-1)).mean(-1), (c[..., 60:].mean(-1) - c[..., :60].mean(-1))], -1)
            for k, v in got.items():
                keep.setdefault(k, []).append(v.astype(np.float16))
            for d in work:
                slow.append(d)
            print(a + 280, flush=True)
    out = {k: np.concatenate(v) for k, v in keep.items()}
    out |= {k: np.stack([d[k] for d in slow]) for k in slow[0]}
    np.savez(FILE, Y=np.array(Y), group=(np.arange(N) // 7) % len(B["back"]), **out)


def fits(X, y, group, kind, folds=5, lam=(1e-3, 1e-2, 1e-1, 1.0, 10.0)):
    """Held-out answers of a linear reading, the best of a few ridge strengths (chosen inside
    the training part): R2, or the area under the curve for either-or."""
    import torch

    X = torch.as_tensor(X.reshape(len(X), -1).astype(np.float32), device="cuda")
    X = torch.nan_to_num(X)
    y_ = torch.as_tensor(y.astype(np.float32), device="cuda")
    u, g = np.unique(group, return_inverse=True)
    fold = np.random.default_rng(3).integers(0, folds, len(u))[g]
    P = np.zeros(len(y))

    def solve(tr, te):
        m, s = X[tr].mean(0), X[tr].std(0) + 1e-3
        A, C = ((X[tr] - m) / s).double(), ((X[te] - m) / s).double()
        my = y_[tr].double().mean()
        K = A @ A.T / A.shape[1]
        w, V = torch.linalg.eigh(K)
        q, T = V.T @ (y_[tr].double() - my), C @ A.T / A.shape[1] @ V
        return [(T @ (q / (w + l * len(tr) * 1e-2)) + my).cpu().numpy() for l in lam]

    for f in range(folds):
        tr, te = np.where(fold != f)[0], np.where(fold == f)[0]
        inner = fold[tr] == (f + 1) % folds
        s = [score(y[tr[inner]], p, kind) for p in solve(tr[~inner], tr[inner])]
        P[te] = solve(tr, te)[int(np.argmax(s))]
    return score(y, P, kind), P


def score(y, p, kind):
    if kind == "c":
        from sklearn.metrics import roc_auc_score

        return roc_auc_score(y > 0, p)
    return 1 - ((y - p) ** 2).mean() / y.var()


def table():
    d = np.load(FILE)
    Y, group = d["Y"], d["group"]
    cols = ["garden", "mel", "dsp", *ll.NET, *(f"m{i}" for i in ll.TAG), *(f"w{i}" for i in range(5)), "bp"]
    X = {}
    for k in cols:
        a = d[k]
        # Layers: the mean of the middle only, so that it is one linear reading for each moment.
        X[k] = a[:, 0] if a.ndim > 2 and k not in ("dsp", "bp") else a
    print("Made sounds: area under the curve for either-or (0.50 is guessing), otherwise R2. Held-out backgrounds.\n")
    print(f"{'':40}{'n':>5}" + "".join(f"{k:>7}" for k in cols))
    for j, (name, kind) in enumerate(WHAT):
        ok = ~np.isnan(Y[:, j])
        print(f"{name:40}{ok.sum():5}" + "".join(f"{fits(X[k][ok], Y[ok, j], group[ok], kind)[0]:7.2f}" for k in cols), flush=True)


if __name__ == "__main__":
    make() if sys.argv[1:] == ["make"] else table()
