"""What the best features do in real recordings: how much they change inside one, in which
kinds of recording they are alive, and where they are highest and lowest.

  python layers_real.py          after layers_fit.py final and layers_again.py

"again" is worked out for each start of a sound: how like it is to the starts of the last
12 s, whatever their loudness. What counts as the same is set with the starts of other
recordings, of which 5% may pass.
"""

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np

import layers_sound as snd
from layers_lib import FPS, OUT, maps

GROUPS = {"reading": ["speech"], "songs": ["song"], "tunes": ["music"], "reading + music": ["speech over music"], "birds": ["birds", "birdset"], "insects": ["insects"], "mammals, frogs": ["mammals", "frogs"], "phone recordings": ["inat"], "places": ["place"], "machines, foley": ["machine or foley"], "the page's clips": ["clip"]}
READ = [("near", "s4"), ("length", "s4"), ("near", "s3"), ("near", "m12"), ("regular", "s5"), ("voices", "s4"), ("build", "s4"), ("brighter", "s4")]
PLAIN = ["regular", "build", "brighter", "slide", "gliding", "rough", "tremble", "vibrato", "density", "tail", "drop"]


def starts(L):
    """Columns (100 a second) at which something starts."""
    base = np.quantile(L, 0.1, axis=1, keepdims=True)
    over = np.clip((L - base - 4) / 12, 0, 1)
    r = np.zeros_like(L)
    r[:, 3:] = np.clip(L[:, 3:] - L[:, :-3] - 3, 0, 20)
    on = (r * over).mean(0)
    pk = (on > max(0.5, 0.25 * np.quantile(on, 0.98))) & (on >= np.stack([np.roll(on, k) for k in range(-8, 9)]).max(0))
    pk[:5] = pk[-40:] = False
    return np.flatnonzero(pk), base


def patches(L, at, base):
    """The levels of the 0.35 s after each start over the background, in 96 rows and 7 times,
    without their mean and with length 1."""
    D = np.clip(L - base - 3, 0, 40)
    v = np.stack([D[:, a : a + 35].reshape(96, 7, 5).mean(2).ravel() for a in at])
    v -= v.mean(1, keepdims=True)
    return v / (np.linalg.norm(v, axis=1, keepdims=True) + 1e-3)


def change(r, k, n, rows=None, now=1.5, past=5.0):
    """How far the last 1.5 s of a layer are from the 5 s before them, [n]. At the end of the
    1.5 s, so it needs no later sound but that of the layer's window."""
    if k == "plain":
        a = ll.at_fps(r, 100, n)
        a = np.concatenate([a - a.mean(0), np.abs(np.gradient(a, axis=1))])
        s = np.r_[np.full(96, 8.0), np.full(96, 2.0)]
    else:
        a, f = r[k]
        a = a.reshape(-1, a.shape[-1]) if rows is None else a.mean(1)
        a, s = ll.at_fps(a, f, n), CHANGE[k, rows]
    a = a / s[:, None]
    c = np.concatenate([np.zeros((len(a), 1)), np.cumsum(a, 1)], 1)
    out = np.zeros(n)
    p, q = int(now * FPS), int(past * FPS)
    for t in range(p + FPS, n):
        b = max(0, t - p - q)
        u = (c[:, t] - c[:, t - p]) / p - (c[:, t - p] - c[:, b]) / (t - p - b)
        out[t] = np.sqrt((u**2).mean()) * min(1, (t - p - b) / (2 * FPS))
    return out


CHANGE = {}


def scales(meta):
    """How much each value of a layer usually differs between recordings and inside them."""
    for k in ("m12", "s5", "s4"):
        A = [ll.load(i)[1][k][0] for i in meta[::4, 0]]
        CHANGE[k, None] = np.concatenate([a.reshape(-1, a.shape[-1]) for a in A], 1).std(1) + 1e-3
        CHANGE[k, 1] = np.concatenate([a.mean(1) for a in A], 1).std(1) + 1e-3


def more():
    """E. does the Garden have it already?  F. changes of scene in a mix whose parts are known"""
    from layers_novel import EVERY, Data, inside

    q = Data()
    meta = np.load(f"{OUT}/real.npy")
    scales(meta)
    w = np.load(f"{ll.HERE}/layers_weights.npz")
    fits = np.load(f"{OUT}/fits.npz")
    names = ["near", "echo's length", "voices at once", "change, mn04 12", "change, 48 values", "change, stage 5", "change, plain", "regular", "build", "slide", "rough", "tremble", "vibrato", "density", "stage 5 regular"]
    V, whole = [], {}
    for i in meta[:, 0]:
        x, r = ll.load(i)
        n = int(len(x) / ll.RATE * FPS)
        S = maps.spectrum(x)
        m = snd.measure(x, S)
        s4 = ll.smooth(ll.at_fps(r["s4"][0].mean(1), r["s4"][1], n), 0.6)
        s5 = ll.smooth(ll.at_fps(r["s5"][0].mean(1), r["s5"][1], n), 0.6)
        read = lambda a, z: z[:-1] @ a + z[-1]
        v = [w["near_w"] @ s4 + w["near_b"], w["length_w"] @ s4 + w["length_b"], read(s4, fits["voices|s4"]), change(r, "m12", n), change(r, "m12", n, 1), change(r, "s5", n), change(S, "plain", n), *(m[k] for k in ("regular", "build", "slide", "rough", "tremble", "vibrato", "density")), read(s5, fits["regular|s5"])]
        whole[i] = np.stack(v)
        V.append(whole[i][:, np.arange(12, n - 12, EVERY)])
    D = np.concatenate(V, 1).T.astype(np.float32)
    kinds = q.kinds[q.rec]
    share = [1 - (inside(D[:, j : j + 1], q.rec) ** 2).mean() / D[:, j].var() for j in range(D.shape[1])]
    I = inside(D, q.rec)
    I /= I.std(0) + 1e-6
    g, a = q.garden()
    lin, net = q.r2(I, q.ridge(g, I)), q.r2(I, q.mlp(np.concatenate([g, a], 1), I))
    print("\nE. How much of each follows from what the Garden has at the same moment (R2 inside a recording, left out of the fit)")
    print(f"{'':20}{'inside':>8}{'linear':>8}{'network':>9}   highest correlation with another of these")
    c = np.corrcoef(I.T) - np.eye(I.shape[1])
    for j, n in enumerate(names):
        o = np.argsort(-np.abs(c[j]))[:2]
        print(f"{n:20}{1 - share[j]:8.2f}{lin[j]:8.2f}{net[j]:9.2f}   " + ", ".join(f"{names[b]} {c[j, b]:+.2f}" for b in o))
    print("\nF. The mixed clip: cricket 0 to 17 s, birds 5 to 26, speech 11 to 21, music 19 to 30. The highest changes of scene (s)")
    for j in (3, 4, 5, 6):
        v = whole["clip-mix"][j].copy()
        got = []
        for _ in range(7):
            t = int(v.argmax())
            got.append((t / FPS, v[t]))
            v[max(0, t - 38) : t + 38] = 0
        print(f"{names[j]:20}" + ", ".join(f"{t - 1.5:.1f} ({u:.2f})" for t, u in sorted(got)))
    print("\nG. Highest change of scene in each kind of recording: median of the recordings' highest value, in units of the median of all moments")
    for j in (3, 6):
        mid = np.median(D[:, j])
        print(f"{names[j]:20}" + ", ".join(f"{k} {np.median([whole[i][j, 60:].max() for i, z in zip(meta[:, 0], meta[:, 2]) if z in v]) / mid:.1f}" for k, v in GROUPS.items()))
    print("\nH. The plain measurements in the page's clips: mean")
    for i in meta[:, 0]:
        if i.startswith("clip"):
            print(f"{i[5:]:12}" + ", ".join(f"{names[j]} {whole[i][j, 12:-12].mean():.2f}" for j in (0, 1, 2, 7, 9, 10, 11, 13)))


# How much two notes this many semitones apart clash, by the usual order of the intervals.
CLASH = {1: 1.0, 2: 0.6, 6: 0.5, 10: 0.3, 11: 0.7, 13: 0.7, 14: 0.3, 18: 0.4}


def chords():
    """I. Do the layers' readings of a clashing chord follow the notes in real music?"""
    import soxr

    fits = np.load(f"{OUT}/fits.npz")
    meta = np.load(f"{OUT}/real.npy")
    D = np.array([[CLASH.get(abs(i - j), 0) for i in range(88)] for j in range(88)])
    R = {k: [] for k in ("w1", "s4", "m12", "m16")}
    for i in meta[np.isin(meta[:, 2], ["music", "song"]), 0]:
        x, r = ll.load(i)
        n = int(len(x) / ll.RATE * FPS)
        a, _, _ = ll.small.notes(soxr.resample(x, ll.RATE, 22050).astype(np.float32))
        a = np.where(a > 0.3, a, 0)
        two = (a.sum(1) ** 2 - (a**2).sum(1)) / 2
        v = ((a @ D) * a).sum(1) / 2 / np.maximum(two, 1e-3)
        there = ll.at_fps((two > 0.1).astype(float)[None], ll.small.BP_FPS, n)[0] > 0.9
        v = ll.smooth(ll.at_fps(v[None], ll.small.BP_FPS, n), 0.4)[0]
        if there.sum() < 100:
            continue
        for k in R:
            w = fits[f"clash|{k}"]
            y = ll.smooth(ll.at_fps(r[k][0].mean(1), r[k][1], n), 0.4).T @ w[:-1] + w[-1]
            R[k].append(np.corrcoef(y[there], v[there])[0, 1])
    print("\nI. Clashing chords: correlation of a layer's reading (1: clean) with the clash of Basic Pitch's notes, inside each of the recordings of music: median, and the middle half")
    for k, v in R.items():
        print(f"{k:6}{np.nanmedian(v):6.2f}  {np.nanquantile(v, 0.25):.2f} to {np.nanquantile(v, 0.75):.2f}  ({len(v)} recordings)")


def main():
    meta = np.load(f"{OUT}/real.npy")
    fits = np.load(f"{OUT}/fits.npz")
    W = np.load(f"{OUT}/again-fit.npz")
    names = [f"{n} {k}" for n, k in READ] + PLAIN
    V, P, T, M, A = [], [], [], [], []
    for i in meta[:, 0]:
        x, r = ll.load(i)
        n = int(len(x) / ll.RATE * FPS)
        L = maps.spectrum(x)
        m = snd.measure(x, L)
        row = []
        for a, k in READ:
            w = fits[f"{a}|{k}"]
            row.append(ll.smooth(ll.at_fps(r[k][0].mean(1), r[k][1], n), 0.4).T @ w[:-1] + w[-1])
        V.append(np.stack(row + [ll.smooth(m[k], 0.2) for k in PLAIN]))
        at, base = starts(L)
        T.append(at / 100)
        P.append(patches(L, at, base) if len(at) else np.zeros((0, 672)))
        a, f = r["s4"]
        a = a.reshape(-1, a.shape[-1])
        z = np.stack([a[:, int(t / 100 * f) : int((t / 100 + 0.35) * f) + 1].mean(1) for t in at]) if len(at) else np.zeros((0, len(a)))
        z = (z - W["mean"]) / W["sd"]
        # Over the mean of the whole recording: in a recording of one cricket all starts are alike.
        A.append(z @ W["w"])
        M.append((z - (a.mean(1) - W["mean"]) / W["sd"]) @ W["w"])
    unit = lambda v: v / (np.linalg.norm(v, axis=1, keepdims=True) + 1e-9)
    M, A = [unit(v) for v in M], [unit(v) for v in A]
    kinds = meta[:, 2]
    sd = np.concatenate(V, 1).std(1)
    print("A. Share of the change that is inside a recording, and how much each kind has inside (SD, all together = 1)")
    print(f"{'':14}{'inside':>7}   " + "".join(f"{g[:14]:>16}" for g in GROUPS))
    for j, n in enumerate(names):
        inn = np.array([v[j, 12:-12].var() for v in V])
        print(f"{n:14}{inn.mean() / sd[j] ** 2:7.2f}   " + "".join(f"{np.sqrt(inn[np.isin(kinds, k)].mean()) / sd[j]:16.2f}" for k in GROUPS.values()))
    print("\nB. Mean of each kind")
    print(f"{'':14}{'':10}" + "".join(f"{g[:14]:>16}" for g in GROUPS))
    for j, n in enumerate(names):
        mean = np.array([v[j, 12:-12].mean() for v in V])
        print(f"{n:14}{'':10}" + "".join(f"{mean[np.isin(kinds, k)].mean():16.2f}" for k in GROUPS.values()))
    print("\nC. Recordings with the highest and lowest mean, and the moments (s) with the highest and lowest value of all")
    for j, n in enumerate(names):
        mean = np.array([v[j, 12:-12].mean() for v in V])
        o = np.argsort(-mean)
        flat = np.concatenate([v[j, 12:-12] for v in V])
        rec, t = np.concatenate([np.full(v.shape[1] - 24, i) for i, v in enumerate(V)]), np.concatenate([np.arange(12, v.shape[1] - 12) / FPS for v in V])
        def ends(order):
            got = []
            for q in order:
                if rec[q] not in [g[0] for g in got]:
                    got.append((rec[q], t[q]))
                if len(got) == 4:
                    break
            return ", ".join(f"{meta[a, 0]} {b:.1f}" for a, b in got)
        f = np.argsort(-flat)
        print(f"{n:14} high: {', '.join(meta[o[:5], 0])}; low: {', '.join(meta[o[-5:], 0])}\n{'':14} moments high: {ends(f)}; low: {ends(f[::-1])}")
    print("\nD. The same sound again: share of the starts that are like one in the 12 s before, by kind")
    rng = np.random.default_rng(2)
    for name, Q in (("plain levels", P), ("stage 4, over this recording's mean", M), ("stage 4, over the mean of all", A)):
        null, own = [], []
        for i, (q, t) in enumerate(zip(Q, T)):
            best = np.full(len(t), np.nan)
            j = rng.choice([j for j in range(len(Q)) if kinds[j] == kinds[i] and j != i and len(Q[j]) > 3] or [i])
            for a in range(1, len(t)):
                k = np.where((t < t[a] - 0.3) & (t > t[a] - 12))[0]
                if len(k):
                    best[a] = (Q[i][k] @ q[a]).max()
                    # As many starts of another recording of the same kind.
                    if j != i:
                        null.append((Q[j][rng.integers(0, len(Q[j]), len(k))] @ q[a]).max())
            own.append(best)
        cut = np.quantile(null, 0.95)
        print(f"{name:16} same from {cut:.2f}; " + ", ".join(f"{g} {np.nanmean(np.concatenate([o[~np.isnan(o)] > cut for o, k in zip(own, kinds) if k in v] or [[np.nan]])):.2f}" for g, v in GROUPS.items()))
        clips = [(meta[i, 0], np.nanmean(own[i] > cut) if len(own[i]) > 3 else np.nan, len(own[i])) for i in range(len(own)) if kinds[i] == "clip"]
        print(f"{'':16} " + ", ".join(f"{a[5:]} {b:.2f} of {c}" for a, b, c in clips))
        if name == "plain levels":
            keep = own, cut
        else:
            a, b = np.concatenate(keep[0]), np.concatenate(own)
            ok = ~np.isnan(a) & ~np.isnan(b)
            print(f"both ways agree on {((a[ok] > keep[1]) == (b[ok] > cut)).mean():.2f} of {ok.sum()} starts; correlation {np.corrcoef(a[ok], b[ok])[0, 1]:.2f}")


if __name__ == "__main__":
    main()
    more()
    chords()
