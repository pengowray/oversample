"""The readings that layers_known.py found useful, fitted on all made sounds, and what they
say about real recordings.

  python layers_fit.py rooms    real readers, animals and tunes put into made rooms: does a
                                reading know how far away the sound is? -> CACHE/layers/rooms.npz
  python layers_fit.py plain    the same sounds, read in the usual way without a model
  python layers_fit.py          fits, and prints the tests on real sound
  python layers_fit.py final    layers_weights.npz, the readings that are worth using
  python layers_fit.py pack     v3-salient.bin from it, which BirdNET's worker in the app reads
                                (oversample-ipc/src/salient.rs)

A reading is a sum over the channels of one layer, the same for every row (frequency), so
that it can be read for each cell or for the mean of any rows.
"""

import os
import sys

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np

import layers_known as K
import layers_sound as snd
from layers_lib import FPS, OUT, RATE, WIN

ROOMS = f"{OUT}/rooms.npz"
NAMES = [n for n, _ in K.WHAT]
# What is fitted, and where in `WHAT`.
READ = {"slide": 0, "vibrato": 2, "tremble": 4, "rough": 6, "regular": 8, "density": 9, "echo": 10, "length": 11, "near": 12, "build": 13, "brighter": 14, "voices": 15, "clash": 16}
LAYERS = ["s2", "s3", "s4", "s5", "s6", "m3", "m6", "m9", "m12", "m15", "m16", "w1", "w4"]


def in_rooms(count=1400):
    """3 s of a real recording in a room of known size, with the sound `over` dB over its echo:
    (sound, (over, log2 of the time in which the echo fades by 60 dB, 1 without a room), group, kind)"""
    rng = np.random.default_rng(31)
    meta = np.load(f"{OUT}/real.npy")
    use = [(i, g, k) for i, g, k in meta if k in ("speech", "music", "birds", "inat", "birdset", "insects", "mammals", "frogs", "song")]
    for n in range(count):
        i, g, k = use[n % len(use)]
        x, _ = ll.load(i)
        a = int(rng.integers(0, len(x) - WIN))
        z = x[a : a + WIN].astype(np.float64)
        over, t60 = rng.uniform(-12, 12), 2 ** rng.uniform(-2.3, 1.6)
        dry = rng.random() < 0.25
        y = z if dry else K.room(z, rng, t60, over)
        yield (y / (np.abs(y).max() + 1e-9) * 0.5).astype(np.float32), ((np.nan, np.nan, 1) if dry else (over, np.log2(t60), 0)), int(g), k


def rooms():
    X, Y, G, kinds = zip(*in_rooms())
    D = []
    for y in X:
        m = snd.measure(y)
        D.append([m[q][22:53].mean() for q in snd.NAMES])
    X = np.stack(X)
    b, _ = ll.birdnet(X)
    m, lm = ll.tagger(X)
    out = {k: np.stack([K.middle(q)[0] for q in v]) for k, v in (b | m).items()}
    np.savez(ROOMS, Y=np.array(Y), group=np.array(G), kind=np.array(kinds), dsp=np.array(D), **out)


def plain():
    """The usual way to read an echo without a model (`modulations`), for the same sounds."""
    B = K.bank()
    known = np.stack([snd.modulations(K.scene(i, B)[0]) for i in range(4, 8400, 7)])
    np.savez(f"{OUT}/plain.npz", known=known, rooms=np.stack([snd.modulations(x) for x, *_ in in_rooms()]))


def weights(X, y, group, kind):
    """One set of weights, for channels whose bands are joined: value = sum(w * mean) + b."""
    import torch

    Z = X.astype(np.float32)
    s, P = K.fits(Z, y, group, kind)
    m, sd = Z.mean(0), Z.std(0) + 1e-3
    A = torch.as_tensor((Z - m) / sd, device="cuda").double()
    t = torch.as_tensor(y, device="cuda").double()
    best = None
    u = np.unique(group)
    hold = np.isin(group, np.random.default_rng(1).permutation(u)[: len(u) // 5])
    for l in (1e-4, 1e-3, 1e-2, 1e-1, 1):
        def solve(i):
            q = torch.as_tensor(np.where(i)[0], device="cuda")
            B = A[q]
            return torch.linalg.solve(B.T @ B / len(B) + l * torch.eye(B.shape[1], device="cuda", dtype=torch.float64), B.T @ (t[q] - t[q].mean()) / len(B)), t[q].mean()
        w, b = solve(~hold)
        v = K.score(y[hold], (A[torch.as_tensor(np.where(hold)[0], device="cuda")] @ w + b).cpu().numpy(), kind)
        if best is None or v > best[0]:
            best = v, solve(np.ones(len(y), bool))
    w, b = (q.cpu().numpy() for q in best[1])
    return s, (w / sd).astype(np.float32), float(b - (m / sd * w).sum())


def main():
    from scipy.stats import spearmanr

    d = np.load(K.FILE)
    Y, group = d["Y"], d["group"]
    W, S = {}, {}
    print("A. One weight for each channel, bands joined: held-out score on made sounds")
    print(f"{'':12}" + "".join(f"{k:>7}" for k in LAYERS))
    joined = {k: d[k][:, 0].mean(-1) for k in LAYERS}
    for name, j in READ.items():
        ok = ~np.isnan(Y[:, j])
        row = []
        for k in LAYERS:
            s, w, b = weights(joined[k][ok], Y[ok, j], group[ok], K.WHAT[j][1])
            W[name, k], S[name, k] = (w, b), s
            row.append(s)
        print(f"{name:12}" + "".join(f"{v:7.2f}" for v in row), flush=True)
    np.savez(f"{OUT}/fits.npz", **{f"{n}|{k}": np.r_[w, b] for (n, k), (w, b) in W.items()})
    r = np.load(ROOMS)
    print("\nB. Real recordings in made rooms. Fitted on made sounds only. Rank correlation with the truth")
    dry = r["Y"][:, 2] > 0
    print(f"{'':12}" + "".join(f"{k:>7}" for k in [*LAYERS[:11], "modul", "tail"]))
    said = {(n, k): r[k].mean(-1).astype(np.float32) @ W[n, k][0] + W[n, k][1] for n in ("near", "echo", "length") for k in LAYERS[:11]}
    tail = r["dsp"][:, snd.NAMES.index("tail")]
    # The same fit on the plain values: `modulations`, and with all of layers_sound.py too.
    q = np.load(f"{OUT}/plain.npz")
    four = np.arange(4, 8400, 7)
    add = d["dsp"][four].reshape(1200, -1)
    room = dict(modul=(q["known"], q["rooms"]))
    print("made sounds, the usual way without a model: ", end="")
    for n in ("near", "echo", "length"):
        y = Y[four, READ[n]]
        ok = ~np.isnan(y)
        s, w, b = weights(room["modul"][0][ok], y[ok], group[four][ok], K.WHAT[READ[n]][1])
        said[n, "modul"] = room["modul"][1] @ w + b
        both = K.fits(np.concatenate([q["known"], add], 1)[ok], y[ok], group[four][ok], K.WHAT[READ[n]][1])[0]
        print(f"{n} {s:.2f}, with the measurements of layers_sound.py {both:.2f};", end=" ")
    print()
    who = {"all": slice(None), "speech": r["kind"] == "speech", "music": np.isin(r["kind"], ["music", "song"]), "animals": ~np.isin(r["kind"], ["speech", "music", "song"])}
    for g, m in who.items():
        ok = ~dry & (np.ones(len(dry), bool) if g == "all" else m)
        print(f"near {g:7}" + "".join(f"{spearmanr(said['near', k][ok], r['Y'][ok, 0])[0]:7.2f}" for k in [*LAYERS[:11], "modul"]) + f"{-spearmanr(tail[ok], r['Y'][ok, 0])[0]:7.2f}")
        long = ok & (np.nan_to_num(r["Y"][:, 0]) < 3)
        print(f"leng {g:7}" + "".join(f"{spearmanr(said['length', k][long], r['Y'][long, 1])[0]:7.2f}" for k in [*LAYERS[:11], "modul"]) + f"{spearmanr(tail[long], r['Y'][long, 1])[0]:7.2f}")
    return W, S


def final(layer="s4"):
    """The readings of near or far and of the length of the echo from stage 4, fitted on made
    sounds and on real recordings in made rooms -> layers_weights.npz, beside this file."""
    from scipy.signal import butter, sosfiltfilt
    from scipy.stats import spearmanr

    d, r = np.load(K.FILE), np.load(ROOMS)
    Y, out = d["Y"], {}
    X = np.concatenate([d[layer][:, 0].mean(-1), r[layer].mean(-1)]).astype(np.float32)
    real = np.r_[np.zeros(len(Y), bool), np.ones(len(r["Y"]), bool)]
    group = np.r_[d["group"], r["group"] + 1000]
    kind = np.r_[np.full(len(Y), "made", "U20"), r["kind"]]
    print("Near or far (dB) and the length of the echo (octaves of s) from BirdNET stage 4, 128 weights, fitted on both kinds of sound. Held-out recordings:")
    for name, j, c in (("near", 12, 0), ("length", 11, 1)):
        y = np.r_[Y[:, j], r["Y"][:, c]]
        ok = ~np.isnan(y)
        if name == "length":  # a faint echo has no length that could be heard
            ok &= np.nan_to_num(np.r_[Y[:, 12], r["Y"][:, 0]], nan=99) < 6
        s, P = K.fits(X[ok], y[ok], group[ok], "r")
        k = kind[ok]
        who = {"made": k == "made", "speech": k == "speech", "music": np.isin(k, ["music", "song"]), "animals": ~np.isin(k, ["made", "speech", "music", "song"])}
        print(f"  {name}: R2 {s:.2f}; rank correlation " + ", ".join(f"{g} {spearmanr(P[m], y[ok][m])[0]:.2f}" for g, m in who.items()) + f"; typical error {np.median(np.abs(P - y[ok])):.1f}")
        _, w, b = weights(X[ok], y[ok], group[ok], "r")
        out[f"{name}_w"], out[f"{name}_b"] = w, np.float32(b)
    # The same fit for the usual way without a model.
    q, four = np.load(f"{OUT}/plain.npz"), np.arange(4, 8400, 7)
    for name, j, c in (("near", 12, 0), ("length", 11, 1)):
        y, e = np.r_[Y[four, j], r["Y"][:, c]], np.nan_to_num(np.r_[Y[four, 12], r["Y"][:, 0]], nan=99)
        ok = ~np.isnan(y) & ((e < 6) | (name == "near"))
        g = np.r_[d["group"][four], r["group"] + 1000]
        s, P = K.fits(np.concatenate([q["known"], q["rooms"]])[ok], y[ok], g[ok], "r")
        k = np.r_[np.full(len(four), "made", "U20"), r["kind"]][ok]
        who = {"made": k == "made", "speech": k == "speech", "music": np.isin(k, ["music", "song"]), "animals": ~np.isin(k, ["made", "speech", "music", "song"])}
        print(f"  {name} without a model (60 plain values): R2 {s:.2f}; " + ", ".join(f"{g} {spearmanr(P[m], y[ok][m])[0]:.2f}" for g, m in who.items()))
    # Two sounds at once, one low and one high, each in a room of its own.
    B, rng = K.bank(), np.random.default_rng(5)
    S, T = [], []
    for i in range(500):
        x, o = np.zeros(WIN), rng.uniform(-12, 12, 2)
        for q, cut in enumerate((("low", 1400), ("high", 3000))):
            z, t = np.zeros(WIN), rng.uniform(0, 0.3)
            f = butter(6, cut[1], cut[0], fs=RATE, output="sos")
            while t < 2.8:
                e = sosfiltfilt(f, np.pad(K.event(rng, B, rng.choice(["voice", "burst", "stack", "pluck", "click"])), 400))
                a = int(t * RATE)
                m = min(len(e), WIN - a)
                z[a : a + m] += e[:m] / (np.abs(e).max() + 1e-6)
                t += len(e) / RATE + rng.uniform(0.05, 0.6)
            y = sosfiltfilt(f, K.room(z, rng, 2 ** rng.uniform(-1.5, 1.2), o[q]))
            x += y / (y.std() + 1e-9)
        b = B["back"][i % len(B["back"])]
        x += b / (b.std() + 1e-9) * 10 ** (-rng.uniform(10, 30) / 20)
        S.append((x / np.abs(x).max() * 0.5).astype(np.float32)), T.append(o)
    _, s4 = ll.birdnet(np.stack(S))
    T = np.stack(T)
    from strokes import scale

    y = scale()
    v = np.tensordot(out["near_w"], s4[..., 5:13].mean(-1), (0, 1)) + out["near_b"]  # [scenes, rows], high rows first
    at = lambda hz: int(np.clip(y(hz) * 14, 0, 14))
    low, high = v[:, at(1400) :].mean(1), v[:, : at(3000)].mean(1)
    c = lambda a, b: spearmanr(a, b)[0]
    print(f"Two sounds at once, each in its own room; the low one is read in the rows under 1.4 kHz, the high one in those over 3 kHz.\n  low rows: with the low sound's distance {c(low, T[:, 0]):.2f}, with the high one's {c(low, T[:, 1]):.2f}; high rows: with the high one's {c(high, T[:, 1]):.2f}, with the low one's {c(high, T[:, 0]):.2f}")
    # How much sound the reading needs, on real recordings in rooms (which were in the fit too).
    Q = [q for _, q in zip(range(1400), in_rooms())]
    Q = [q for q in Q if not np.isnan(q[1][0])][:600]
    _, s4 = ll.birdnet(np.stack([q[0] for q in Q]))
    truth, long = np.array([q[1][0] for q in Q]), np.array([q[1][1] for q in Q])
    v = np.tensordot(out["near_w"], s4.mean(2), (0, 1)) + out["near_b"]
    u = np.tensordot(out["length_w"], s4.mean(2), (0, 1)) + out["length_b"]
    print("Mean of the columns (1/6 s each) of a window: rank correlation of near, and of the echo's length")
    for n, a, b in (("one in the middle", 9, 10), ("3 in the middle", 8, 11), ("7 in the middle", 5, 12), ("all 18", 0, 18), ("the last one (live)", 17, 18), ("the last 3 (live)", 15, 18), ("the last 7 (live)", 11, 18)):
        print(f"  {n:22}{c(v[:, a:b].mean(1), truth):.2f}  {c(u[:, a:b].mean(1)[truth < 3], long[truth < 3]):.2f}")
    # The change of scene: how much each channel of mn04's layer 12 usually varies.
    meta = np.load(f"{OUT}/real.npy")
    a = np.concatenate([ll.load(i)[1]["m12"][0].reshape(48, -1) for i in meta[:, 0]], 1)
    change = dict(change_sd=(a.std(1) + 1e-3).astype(np.float32))
    again = np.load(f"{OUT}/again-fit.npz")
    np.savez(os.path.join(ll.HERE, "layers_weights.npz"), **out, again_mean=again["mean"].astype(np.float32), again_sd=again["sd"].astype(np.float32), again_w=again["w"], **change)


def pack():
    w = np.load(os.path.join(ll.HERE, "layers_weights.npz"))
    # For each output its weights, then what is added.
    again = w["again_w"] / w["again_sd"][:, None]
    rows = [np.append(w["near_w"], w["near_b"]), np.append(w["length_w"], w["length_b"]), *(np.append(a, -(a * w["again_mean"]).sum()) for a in again.T)]
    np.concatenate(rows).astype("<f4").tofile(os.path.join(ll.HERE, "v3-salient.bin"))


if __name__ == "__main__":
    {"rooms": rooms, "plain": plain, "final": final, "pack": pack}[sys.argv[1]]() if sys.argv[1:] else main()
