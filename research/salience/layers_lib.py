"""Shared by the layers_*.py scripts: the recordings, the layers of four models over
time, and what the Garden already has of a sound.

  python layers_lib.py real      the layers of about 230 real recordings of up to 20 s
                                 -> CACHE/layers/real-<id>.npz (about 10 minutes)

A layer is kept as [channels, 7 bands of its rows, columns] at its own rate. BirdNET and
mn04 read windows of 3 s, as in the app, which are joined with weights that favour the
middle of each. The recordings have ids only: their names are in no file here.
"""

import glob
import os
import sys
import warnings

# One thread: other work runs on this computer.
for _k in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS"):
    os.environ[_k] = "1"
import numpy as np  # noqa: E402

warnings.filterwarnings("ignore")
import maps  # noqa: E402
import textures  # noqa: E402
from features import module  # noqa: E402
from maps import CACHE, layers, lib  # noqa: E402

small = module("small_lib", "../small-models/lib.py")
# One thread for each model: other work runs on this computer.
_session = small.ort_session
small.ort_session = lambda model, threads=1: _session(model, 1)
OUT = f"{CACHE}/layers"
HERE = os.path.dirname(os.path.abspath(__file__))
RATE, WIN = lib.RATE, lib.WIN
FPS = 25
BANDS = 7
NET = ["s1", "s2", "s3", "s4", "s5", "s6", "grid"]
# Layers of mn04 (`features[i]`) that are kept: 32, 16, 16, 8, 8, 4 and 4 rows.
TAG = [1, 3, 6, 9, 12, 15, 16]
NAMES = [*(f"BirdNET {k}" for k in ("stage 1", "stage 2", "stage 3", "stage 4", "stage 5", "stage 6", "last")), *(f"mn04 {i}" for i in TAG), *(f"Whisper {i}" for i in range(5)), "Basic Pitch"]
KEYS = [*NET, *(f"m{i}" for i in TAG), *(f"w{i}" for i in range(5)), "bp"]
FAMILY_ROWS = 32
_net = None


def rows(a, n=BANDS):
    """[..., rows, T] -> [..., n, T], the mean of each n-th part of the rows."""
    h = a.shape[-2]
    if h <= n:
        return a
    e = np.linspace(0, h, n + 1).round().astype(int)
    return np.stack([a[..., p:q, :].mean(-2) for p, q in zip(e, e[1:])], -2)


def birdnet(X):
    """Windows [N, WIN] -> {layer: [N, channels, bands, columns]}, and stage 4 whole."""
    global _net
    if _net is None:
        _net = layers.session()
    got, whole = {k: [] for k in NET}, []
    for i in range(0, len(X), 16):
        for k, a in zip(NET, _net.run(NET, {"input": X[i : i + 16].astype(np.float32)})):
            got[k].append(rows(a).astype(np.float32))
            if k == "s4":
                whole.append(a)
    return {k: np.concatenate(v) for k, v in got.items()}, np.concatenate(whole)


def tagger(X):
    """The same for mn04, and its input: 128 mel rows, 100 columns a second."""
    import torch

    m, mel, _, dev = small.tag_model()
    got, lm = {f"m{i}": [] for i in TAG}, []
    with torch.no_grad():
        for i in range(0, len(X), 16):
            x = mel(torch.as_tensor(X[i : i + 16].astype(np.float32), device=dev))[..., :300]
            lm.append(x.cpu().numpy())
            x = x[:, None]
            for j, q in enumerate(m.features):
                x = q(x)
                if j in TAG:
                    got[f"m{j}"].append(rows(x.cpu().numpy()))
    return {k: np.concatenate(v) for k, v in got.items()}, np.concatenate(lm)


def pitches(x22):
    """Basic Pitch's notes, starts and contour in 7 bands: [3, bands, T] at 86 a second."""
    n, s, c = small.notes(x22)
    return np.stack([rows(a.T) for a in (n, s, c)])


def players(lm):
    """The app's own file for voices and instruments: [N, 75, 272]."""
    global _players
    try:
        _players
    except NameError:
        _players = small.ort_session(os.path.join(HERE, "../small-models/app/players.onnx"))
    return np.concatenate([_players.run(None, {"x": a[None, None]})[0] for a in lm])


def join(a, at, n, long=3.0):
    """Windows [N, ..., w] that start at `at` seconds -> [..., T] for n seconds of sound."""
    w = a.shape[-1]
    fps = w / long
    T = int(n * fps)
    t = (np.arange(T) + 0.5) / fps
    total, weight = np.zeros((*a.shape[1:-1], T), np.float32), np.zeros(T, np.float32)
    for b, s in zip(a, at):
        c = (t - s) * fps - 0.5
        ok = np.where((c >= 0) & (c <= w - 1))[0]
        c0 = np.minimum(c[ok].astype(int), w - 2)
        r = c[ok] - c0
        g = np.sin(np.pi * (c[ok] + 0.5) / w) ** 4 + 1e-4
        total[..., ok] += (b[..., c0] * (1 - r) + b[..., c0 + 1] * r) * g
        weight[ok] += g
    return total / np.maximum(weight, 1e-9), fps


def windows(x, hop):
    """x with 1.5 s of silence before and after it, in windows `hop` s apart."""
    n = int(np.ceil(len(x) / RATE / hop)) + 1
    p = np.pad(x, (WIN // 2, WIN * 2))
    return np.stack([p[int(i * hop * RATE) :][:WIN] for i in range(n)]), np.arange(n) * hop - 1.5


def read_all(x):
    """All layers over the whole of x (32 kHz): {key: ([channels, bands, T], columns a second)}."""
    import soxr

    x = (x / (np.abs(x).max() + 1e-9) * 0.5).astype(np.float32)
    n = len(x) / RATE
    out = {}
    X, at = windows(x, 0.5)
    b, s4 = birdnet(X)
    for k, a in b.items():
        out[k] = join(a, at, n)
    kinds, start = (np.stack(q) for q in zip(*(textures.read(w, "s4", _tex()) for w in s4)))
    out["kinds"], out["start"] = join(kinds, at, n), join(start, at, n)
    X, at = windows(x, 1.0)
    m, lm = tagger(X)
    for k, a in m.items():
        out[k] = join(a, at, n)
    out["told"] = join(np.moveaxis(players(lm), 1, 2), at, n)
    x16 = soxr.resample(x, RATE, 16000).astype(np.float32)
    for i, a in enumerate(small.speech(x16)):
        out[f"w{i}"] = a.T[:, None], 50.0
    out["bp"] = pitches(soxr.resample(x, RATE, 22050).astype(np.float32)), small.BP_FPS
    return out


_texw = None


def _tex():
    global _texw
    if _texw is None:
        _texw = dict(np.load(f"{lib.CACHE}/textures.npz"))
    return _texw


def at_fps(a, fps, n):
    """[..., T] at `fps` -> [..., n] at FPS: the mean of quicker ones, slower ones drawn between."""
    if fps > FPS * 1.5:
        e = (np.arange(n + 1) / FPS * fps).astype(int)
        T = a.shape[-1]
        c = np.concatenate([np.zeros((*a.shape[:-1], 1)), np.cumsum(a, -1, dtype=np.float64)], -1)
        p, q = np.minimum(e[:-1], T - 1), np.minimum(np.maximum(e[1:], e[:-1] + 1), T)
        return ((c[..., q] - c[..., p]) / (q - p)).astype(np.float32)
    c = np.clip((np.arange(n) + 0.5) / FPS * fps - 0.5, 0, a.shape[-1] - 1)
    c0 = np.minimum(c.astype(int), max(0, a.shape[-1] - 2))
    c1 = np.minimum(c0 + 1, a.shape[-1] - 1)
    return a[..., c0] * (1 - (c - c0)) + a[..., c1] * (c - c0)


def garden(x, r, n):
    """What the Garden has at each of n moments: [values, n]. The level of 96 rows, the starts
    and the 4 textures in 4 bands, the shares of 7 families in 4 bands and the tags. Left out:
    the semitones, which say nearly the same as the rows, and BirdNET's names and regions."""
    L = maps.spectrum(x)
    lev = at_fps(L, 100, n)
    rise = np.zeros_like(L)
    rise[:, 3:] = np.clip(L[:, 3:] - L[:, :-3], 0, 20)
    f = maps.HZ
    B = [(f >= a) & (f < b) for a, b in ((100, 500), (500, 2000), (2000, 6000), (6000, 15001))]
    st = np.stack([at_fps(rise[b].mean(0), 100, n) for b in B])
    k, kf = r["kinds"]
    tex = at_fps(rows(k[:, ::-1], 4).reshape(-1, k.shape[-1]), kf, n)
    s4 = at_fps(rows(r["start"][0][::-1], 4), r["start"][1], n)
    t, tf = r["told"]
    fam = at_fps(rows(t[:256].reshape(8, 32, -1), 4).reshape(32, -1), tf, n)
    tags = at_fps(t[256:], tf, n)
    return np.concatenate([lev, st, tex, s4, fam, tags]).astype(np.float32)


def smooth(a, s):
    """A running mean over s seconds of [..., T] at FPS."""
    w = max(1, int(round(s * FPS)))
    if w == 1:
        return a
    p = np.pad(a, [(0, 0)] * (a.ndim - 1) + [(w // 2, w - w // 2)], mode="edge")
    c = np.cumsum(p, -1, dtype=np.float64)
    return ((c[..., w:] - c[..., :-w]) / w).astype(np.float32)[..., : a.shape[-1]]


def recordings():
    """[(id, group for the folds, kind, reader)]"""
    from dense import excerpts

    out = []
    for p in sorted(glob.glob(f"{CACHE}/who/*.wav")):
        i = os.path.basename(p)[:-4]
        kind, num = i.split("-")
        # Reading over music has the sound of one of the readings and one of the tunes.
        g = f"mixed-{num}" if int(num) < 12 and kind in ("read", "tune", "both") else i
        out.append((i, g, {"read": "speech", "song": "song", "tune": "music", "both": "speech over music"}[kind], lambda p=p: lib.read(p)))
    for p in sorted(glob.glob(f"{HERE}/viewer/clips/*.mp3")):
        i = os.path.basename(p)[:-4]
        out.append((f"clip-{i}", f"clip-{i}", "clip", lambda p=p: lib.read(p)))
    rng, seen = np.random.default_rng(21), {}
    many = {"birdset": 26, "inat": 26, "insects": 22, "machine or foley": 22, "place": 22, "mammals": 22, "birds": 22, "bats": 5, "frogs": 14}
    todo = excerpts()
    names = set()
    for i in rng.permutation(len(todo)):
        name, kind, _, get = todo[i]
        if kind not in many or name in names or seen.get(kind, 0) >= many[kind]:
            continue
        names.add(name)
        seen[kind] = seen.get(kind, 0) + 1
        p, s = get.__defaults__
        out.append((f"ref-{kind.split()[0]}-{seen[kind]:02}", name, kind, lambda p=p, s=s: lib.read(p, max(0, float(s) / (RATE if "/birdset" in p.lower() and s > 1000 else 1)), 20)))
    return out


def load(i):
    d = np.load(f"{OUT}/real-{i}.npz")
    r = {k[2:]: (d[k].astype(np.float32), float(d["f_" + k[2:]])) for k in d.files if k.startswith("a_")}
    return d["x"].astype(np.float32) / 32767, r


def real():
    os.makedirs(OUT, exist_ok=True)
    meta = []
    for i, g, kind, get in recordings():
        path = f"{OUT}/real-{i}.npz"
        if not os.path.exists(path):
            try:
                x = get()[: 30 * RATE]
            except Exception as e:
                print(i, repr(e)[:100])
                continue
            if len(x) < 8 * RATE or x.std() < 1e-6:
                continue
            x = x / np.abs(x).max() * 0.5
            r = read_all(x)
            np.savez(path, x=(x * 32767).astype(np.int16), **{f"a_{k}": a.astype(np.float16) for k, (a, _) in r.items()}, **{f"f_{k}": f for k, (_, f) in r.items()})
        meta.append((i, g, kind))
        if len(meta) % 20 == 0:
            print(len(meta), i, flush=True)
    # The group is a number, so that no name is kept.
    u = {g: str(k) for k, g in enumerate(sorted({m[1] for m in meta}))}
    np.save(f"{OUT}/real.npy", np.array([(i, u[g], k) for i, g, k in meta]))
    print(len(meta), "recordings")


if __name__ == "__main__":
    if sys.argv[1:] == ["real"]:
        real()
