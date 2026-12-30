"""At which depth is a sound "the same as before", and at which is it "something new"?

  python layers_again.py make sounds      170 scenes made from pieces of real recordings, and
  python layers_again.py make sections    260 longer ones, with the layers of all models for
                                          them -> CACHE/layers/again-*.npz (8 minutes each)
  python layers_again.py make varied      the 170 scenes with each sound a little different
                                          each time, and `compare` for its table
  python layers_again.py fit              CACHE/layers/again-fit.npz, for layers_real.py
  python layers_again.py turns            two sounds that take turns
  python layers_again.py change           the size of a change of scene, after layers_fit.py final
  python layers_again.py                  the tables

Sounds: 9 s with 9 or so short sounds (0.35 s) cut from real recordings: three sounds, two
of them from one recording, each three times, in any order and up to 12 dB louder or softer.
Is a pair the same sound? Scored by how alike the layer is at the two moments.

Sections: 6 s of one recording, 6 s of another, then 6 s of the first again (another part of
it) or of a third. And the same with only a step in loudness. Is there a change, and does the
first one come back?
"""

import sys

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np

from layers_lib import KEYS, OUT, RATE, maps

SOUND, SCENES, SECTIONS = 0.35, 170, 130


def pieces(rng):
    """{recording: short sounds of it that stand out}"""
    meta = np.load(f"{OUT}/real.npy")
    out = {}
    for i, _, kind in meta:
        x, _ = ll.load(i)
        L = maps.spectrum(x)
        # Where many rows go up at once and stay up.
        r = np.zeros(L.shape[1])
        P = 10 ** (L / 10)
        lv = 10 * np.log10(P.sum(0) + 1e-9)
        after = np.array([lv[t : t + 30].mean() for t in range(len(lv))])
        before = np.array([lv[max(0, t - 12) : max(1, t - 2)].mean() for t in range(len(lv))])
        r = after - before
        r[:20] = r[-40:] = -9
        got = []
        while len(got) < 5 and r.max() > 6:
            t = int(r.argmax())
            r[max(0, t - 60) : t + 60] = -9
            n = int(SOUND * RATE)
            a = max(0, t * RATE // 100 - 400)
            z = x[a : a + n].astype(np.float64)
            w = np.minimum(np.minimum(np.arange(n) / 160, (n - np.arange(n)) / 1600), 1)
            got.append(z * w / (np.sqrt((z**2).mean()) + 1e-9))
        if len(got) > 1:
            out[i] = got
    return out, meta


def keep_layers(x, spans):
    """The mean of each layer in 7 bands over each span (s): {key: [spans, values]}"""
    r = ll.read_all(x)
    out = {}
    for k in KEYS:
        a, fps = r[k]
        a = a.reshape(-1, a.shape[-1])
        q = []
        for s, e in spans:
            p = int(s * fps)
            q.append(a[:, p : max(p + 1, int(round(e * fps)))].mean(1))
        out[k] = np.stack(q).astype(np.float16)
    # The plain way: the levels in each 50 ms over the background, whatever their loudness.
    L = maps.spectrum(x)
    base = np.quantile(L, 0.3, axis=1, keepdims=True)
    D = np.clip(L - base - 3, 0, 40)
    q = []
    for s, e in spans:
        p = int(s * 100)
        if e - s < 1:
            z = D[:, p : p + 35]
            z = np.pad(z, ((0, 0), (0, 35 - z.shape[1]))).reshape(96, 7, 5).mean(2).ravel()
        else:
            z = L[:, p : int(e * 100)]
            z = np.concatenate([z.mean(1) - z.mean(), z.std(1), np.zeros(480)])
        q.append(z)
    out["mel"] = np.stack(q).astype(np.float16)
    z = [10 * np.log10((x[int(s * RATE) : int(e * RATE)] ** 2).mean() + 1e-9) for s, e in spans]
    out["loud"] = np.array(z)[:, None]
    return out


def varied(z, rng):
    """The same sound as an animal or a player would make it a second time: up to 8% quicker or
    slower (1.3 semitones), another tone colour, and sometimes with an echo."""
    import layers_known as K

    n = len(z)
    f = rng.uniform(0.92, 1.08)
    y = np.interp(np.arange(n) * f, np.arange(n), z, right=0)
    F = np.fft.rfftfreq(n, 1 / RATE)
    y = np.fft.irfft(np.fft.rfft(y) * (np.maximum(F, 100) / 2000) ** rng.uniform(-0.5, 0.5), n)
    if rng.random() < 0.5:
        y = K.room(np.pad(y, (0, n // 2)), rng, 2 ** rng.uniform(-1.7, 0.3), rng.uniform(0, 10))
    return y / (np.sqrt((y[:n] ** 2).mean()) + 1e-9)


def save(part, info, res):
    np.savez(f"{OUT}/again-{part}.npz", info=np.array(info, np.float32), **{k: np.concatenate(v) for k, v in res.items()})


def make(part):
    rng = np.random.default_rng({"sounds": 12, "sections": 13, "varied": 14}[part])
    P, meta = pieces(rng) if part != "sections" else ({}, np.load(f"{OUT}/real.npy"))
    ids = sorted(P)
    print(len(ids), "recordings with short sounds") if P else None
    group = dict(zip(meta[:, 0], meta[:, 1]))
    kind = dict(zip(meta[:, 0], meta[:, 2]))
    res = {k: [] for k in [*KEYS, "mel", "loud"]}
    info = []
    for s in range(SCENES if P else 0):
        a, c = rng.choice(ids, 2, replace=False)
        i, j = rng.choice(len(P[a]), 2, replace=False)
        three = [P[a][i], P[a][j], P[c][rng.integers(len(P[c]))]]
        b, _ = ll.load(rng.choice(meta[:, 0]))
        x = np.zeros(int(9.5 * RATE))
        bg = np.resize(ll.textures.steady(b[: ll.WIN]), len(x))
        x += bg / (bg.std() + 1e-9) * 10 ** (-rng.uniform(12, 30) / 20)
        t, spans, order = 0.5, [], rng.permutation(np.repeat([0, 1, 2], 3))
        db = rng.uniform(-12, 0, 9)
        for o, g in zip(order, db):
            p = int(t * RATE)
            z = varied(three[o], rng) if part == "varied" else three[o]
            x[p : p + len(z)] += z[: len(x) - p] * 10 ** (g / 20)
            spans.append((t, t + SOUND))
            t += SOUND + rng.uniform(0.25, 0.85)
        assert t < 12
        x = x[: int(max(9.5, t) * RATE)]
        # The last one is the mean of the whole scene.
        for k, v in keep_layers(x, spans + [(0, len(x) / RATE - 0.1)]).items():
            res[k].append(v)
        info += [(0, s, o, g, 0) for o, g in zip(order, db)] + [(3, s, 0, 0, 0)]
        if s % 20 == 19:
            print("sounds", s + 1, flush=True)
    if P:
        return save(part, info, res)
    # Sections: whole recordings that are at least 14 s long.
    long = [i for i in meta[:, 0] if len(np.load(f"{OUT}/real-{i}.npz", mmap_mode="r")["x"]) > 14 * RATE]
    n = 6 * RATE
    ease = lambda z: z * np.minimum(np.minimum(np.arange(n), n - np.arange(n)) / 480, 1)
    level = lambda z: z / (np.sqrt((z**2).mean()) + 1e-6)
    for s in range(SECTIONS):
        a = rng.choice(long)
        others = [i for i in long if group[i] != group[a]]
        near = [i for i in others if kind[i] == kind[a]] or others
        b = rng.choice(near if rng.random() < 0.6 else others)
        c = rng.choice([i for i in (near if rng.random() < 0.6 else others) if group[i] != group[b]] or others)
        xa, xb, xc = (ll.load(i)[0].astype(np.float64) for i in (a, b, c))
        back = s % 2 == 0
        third = xa[-n:] if back else xc[:n]
        g = 10 ** (rng.choice([-10, -8, 8, 10]) / 20)
        x = np.concatenate([ease(level(xa[:n])), ease(level(xb[:n])) * (g if s % 4 < 2 else 1), ease(level(third))])
        # A second scene: one recording, with a step in loudness only.
        y = np.concatenate([ease(level(xa[:n])), ease(level(xa[n : 2 * n])) * g])
        spans = lambda m: [(t, t + 1.5) for t in np.arange(0.25, m * 6 - 1.6, 0.5)]
        for z, m, w in ((x, 3, 1), (y, 2, 2)):
            for k, v in keep_layers(z / np.abs(z).max() * 0.5, spans(m)).items():
                res[k].append(v)
            info += [(w, s, int(back), 0, t0) for t0, _ in spans(m)]
        if s % 20 == 19:
            print("sections", s + 1, flush=True)
    save(part, info, res)


def both():
    a, b = (np.load(f"{OUT}/again-{p}.npz") for p in ("sounds", "sections"))
    return {k: np.concatenate([a[k], b[k]]) for k in a.files}


def auc(good, bad):
    from sklearn.metrics import roc_auc_score

    return roc_auc_score(np.r_[np.ones(len(good)), np.zeros(len(bad))], np.r_[good, bad])


def scene_change():
    """The change of scene as an app would work it out from mn04's layer 12, with one scale for
    each of the 48 channels (`change_sd` in layers_weights.npz): how large it usually is."""
    d, sd = np.load(f"{OUT}/again-sections.npz"), np.load(f"{ll.HERE}/layers_weights.npz")["change_sd"]
    a, I = d["m12"].astype(np.float32).reshape(-1, 48, 7) / sd[None, :, None], d["info"]
    a = a.reshape(len(a), -1)
    R = {"another recording begins": [], "the same goes on": [], "only a step of 8 or 10 dB": []}
    for w in (1, 2):
        for s in range(SECTIONS):
            m = np.where((I[:, 0] == w) & (I[:, 1] == s))[0]
            t, v = I[m, 4], a[m]
            far = lambda at, low: np.sqrt(((v[np.abs(t - at).argmin()] - v[(t > low) & (t < at - 1.6)].mean(0)) ** 2).mean())
            R["another recording begins" if w == 1 else "only a step of 8 or 10 dB"].append(far(6.25, 0))
            if w == 1:
                R["the same goes on"].append(far(10.25, 6.1))
    print("\nChange of scene from mn04's layer 12: middle value, and the middle 80%")
    for k, v in R.items():
        print(f"  {k:28}{np.median(v):.2f}  {np.quantile(v, 0.1):.2f} to {np.quantile(v, 0.9):.2f}")
    b, c, e = R.values()
    print(f"  area under the curve: change or nothing {auc(b, c):.2f}, change or only level {auc(b, e):.2f}")
    lim = np.quantile(c, 0.95)
    print(f"  over {lim:.2f} (5% of the moments without a change) are {np.mean(np.array(b) > lim):.2f} of the changes and {np.mean(np.array(e) > lim):.2f} of the steps in level")


def projection(a, I, scenes, dims=16):
    """16 directions in which different sounds differ most, next to how much one sound differs
    from itself (when louder, softer or beside other sounds)."""
    a = a.astype(np.float64)
    m = np.isin(I[:, 1], scenes) & (I[:, 0] == 0)
    v, s, o = a[m], I[m, 1], I[m, 2]
    v = np.concatenate([v[s == q] - v[s == q].mean(0) for q in scenes])
    c = np.concatenate([o[s == q] + 3 * i for i, q in enumerate(scenes)]).astype(int)
    mean = np.stack([np.bincount(c, v[:, j]) / np.bincount(c) for j in range(v.shape[1])], 1)
    W, B = (v - mean[c]).T @ (v - mean[c]) / len(v), mean.T @ mean / len(mean)
    W += np.eye(len(W)) * np.trace(W) / len(W) * 0.3
    e, V = np.linalg.eigh(W)
    H = V / np.sqrt(e)
    e, U = np.linalg.eigh(H.T @ B @ H)
    return H @ U[:, ::-1][:, :dims]


def learned(a, I, mean=True):
    """Pairs of the hard kind (different sounds of one recording), in scenes left out."""
    S, D = [], []
    if a.shape[1] > 700:
        a = a - a.mean(0)
        a = a @ np.linalg.svd(a[I[:, 0] == 0], full_matrices=False)[2][:200].T
    for f in range(5):
        T = projection(a, I, [q for q in range(SCENES) if q % 5 != f])
        for q in range(f, SCENES, 5):
            m = np.where((I[:, 0] == 0) & (I[:, 1] == q))[0]
            v = (a[m] - a[m].mean(0) if mean else a[m]) @ T
            C = v @ v.T / (np.linalg.norm(v, axis=1)[:, None] * np.linalg.norm(v, axis=1)[None] + 1e-9)
            o = I[m, 2]
            for p in range(9):
                for r in range(p):
                    if o[p] == o[r]:
                        S.append(C[p, r])
                    elif {int(o[p]), int(o[r])} == {0, 1}:
                        D.append(C[p, r])
    return auc(S, D)


def compare():
    """Sounds that are made a little differently each time. The vector of a start is taken over
    the mean of the starts, of all of the scene, or of the recordings of the test."""
    d = np.load(f"{OUT}/again-varied.npz")
    I = d["info"]
    names = {**dict(zip(KEYS, ll.NAMES)), "mel": "plain levels"}
    print("\nThe same sound made a little differently each time (speed, tone colour, echo, loudness): area under the curve")
    print(f"{'':18}| over the mean of | over the scene | over all scenes | fitted, over    | the other")
    print(f"{'':18}| the starts       |                |                 | the scene       | recording")
    for k in names:
        a = d[k].astype(np.float32)
        a = (a - a.mean(0)) / (a.std(0) + 1e-3)
        b = a.copy()
        for s in range(SCENES):
            m = I[:, 1] == s
            b[m] = a[m] - a[m & (I[:, 0] == 3)]
        row, far = [], None
        for v, mean in ((a, True), (b, False), (a, False)):
            S, D, E = [], [], []
            for s in range(SCENES):
                m = np.where((I[:, 0] == 0) & (I[:, 1] == s))[0]
                q = v[m] - v[m].mean(0) if mean else v[m]
                q = q / (np.linalg.norm(q, axis=1, keepdims=True) + 1e-9)
                C, o = q @ q.T, I[m, 2]
                for x in range(9):
                    for y in range(x):
                        (S if o[x] == o[y] else D if {int(o[x]), int(o[y])} == {0, 1} else E).append(C[x, y])
            row.append(auc(S, D))
            far = auc(S, E) if far is None else far
        print(f"{names[k]:18}| {row[0]:.2f}             | {row[1]:.2f}           | {row[2]:.2f}            | {learned(b, I, False):.2f}            | {far:.2f}", flush=True)
    moved()


def moved():
    """The plain levels as an app would compare them: also moved by up to 3 rows (2.7 semitones)."""
    d = np.load(f"{OUT}/again-varied.npz")
    I = d["info"]
    a = d["mel"].astype(np.float32).reshape(-1, 96, 7)
    pad = np.pad(a, ((0, 0), (3, 3), (0, 0)))
    rows = [pad[:, 3 + k : 99 + k].reshape(len(a), -1) for k in range(-3, 4)]
    unit = lambda v: (v - v.mean(1, keepdims=True)) / (np.linalg.norm(v - v.mean(1, keepdims=True), axis=1, keepdims=True) + 1e-3)
    rows = [unit(v) for v in rows]
    S, D, E = [], [], []
    for s in range(SCENES):
        m = np.where((I[:, 0] == 0) & (I[:, 1] == s))[0]
        C, o = np.max([v[m] @ rows[3][m].T for v in rows], 0), I[m, 2]
        for x in range(9):
            for y in range(x):
                (S if o[x] == o[y] else D if {int(o[x]), int(o[y])} == {0, 1} else E).append(max(C[x, y], C[y, x]))
    print(f"plain levels, not standardised, moved by up to 3 rows: {auc(S, D):.2f}; the other recording {auc(S, E):.2f}")


def turns():
    """Two that take turns: is a start like the one before the last, and not like the last?"""
    d = np.load(f"{OUT}/again-varied.npz")
    I = d["info"]
    print("\nTaking turns (A B A, against A B C, A A B, A B B and A A A), area under the curve:")
    for k in ("s3", "s4", "m9", "m12", "mel"):
        a = d[k].astype(np.float32)
        a = (a - a.mean(0)) / (a.std(0) + 1e-3)
        yes, no = [], []
        for s in range(SCENES):
            m = np.where((I[:, 0] == 0) & (I[:, 1] == s))[0]
            v = a[m] - a[(I[:, 1] == s) & (I[:, 0] == 3)]
            v /= np.linalg.norm(v, axis=1, keepdims=True) + 1e-9
            C, o = v @ v.T, I[m, 2]
            for i in range(2, 9):
                (yes if o[i] == o[i - 2] != o[i - 1] else no).append(C[i, i - 2] - C[i, i - 1])
        print(f"  {k}: {auc(yes, no):.2f} ({len(yes)} of {len(yes) + len(no)})")


def fit(k="s4", dims=16):
    """The 16 directions of stage 4, from the scenes of `compare`: a start's vector is (values - mean) / sd @ w,
    with the 128 channels one after another and 7 bands (high to low) in each."""
    d = np.load(f"{OUT}/again-varied.npz")
    a, I = d[k].astype(np.float32), d["info"]
    m, sd = a.mean(0), a.std(0) + 1e-3
    a = (a - m) / sd
    np.savez(f"{OUT}/again-fit.npz", mean=m, sd=sd, w=projection(a, I, list(range(SCENES)), dims).astype(np.float32))


def tables(only=None):
    d = both()
    I = d["info"]
    names = {**dict(zip(KEYS, ll.NAMES)), "mel": "plain levels", "loud": "loudness only", "s4j": "stage 4, 128 val.", "s5j": "stage 5, 160 val.", "m12j": "mn04 12, 48 val."}
    for k in ("s4", "s5", "m12"):  # one value for each channel, all rows joined
        d[k + "j"] = d[k].reshape(len(d[k]), -1, 7).mean(2)
    print("Area under the curve; 0.50 is guessing.\n")
    print(f"{'':18}| short sounds: same or not       | sections")
    print(f"{'':18}| other     same      louder      | change      change or   came back")
    print(f"{'':18}| recording recording or other    | or nothing  only level  or a third | fitted")
    for k in only or [*KEYS, "s4j", "s5j", "m12j", "mel", "loud"]:
        a = d[k].astype(np.float32)
        # Each value in units of how much it usually varies.
        a = (a - a.mean(0)) / (a.std(0) + 1e-3)
        S, D1, D2, louder, other = [], [], [], [], []
        for s in range(SCENES):
            m = np.where((I[:, 0] == 0) & (I[:, 1] == s))[0]
            v = a[m] - a[m].mean(0)
            C = v @ v.T / (np.linalg.norm(v, axis=1)[:, None] * np.linalg.norm(v, axis=1)[None] + 1e-9)
            if k == "loud":
                C = -np.abs(v - v.T)
            o, g = I[m, 2], I[m, 3]
            for p in range(9):
                for q in range(p):
                    same = o[p] == o[q]
                    pair = {int(o[p]), int(o[q])}
                    (S if same else D2 if pair == {0, 1} else D1).append(C[p, q])
                    if same and abs(g[p] - g[q]) > 6:
                        louder.append(C[p, q])
                    if not same and abs(g[p] - g[q]) < 3:
                        other.append(C[p, q])
        first = auc(S, D1), auc(S, D2), auc(louder, other)
        fitted = learned(a, I) if k != "loud" else np.nan
        # Sections: how far 1.5 s of sound is from the mean of the 4 s before it.
        change, inside, step, back, third = [], [], [], [], []
        for w in (1, 2):
            for s in range(SECTIONS):
                m = np.where((I[:, 0] == w) & (I[:, 1] == s))[0]
                t, v = I[m, 4], a[m]
                far = lambda at, low: np.linalg.norm(v[np.abs(t - at).argmin()] - v[(t > low) & (t < at - 1.6)].mean(0)) / np.sqrt(v.shape[1])
                (change if w == 1 else step).append(far(6.25, 0))
                if w == 1:
                    inside.append(far(10.25, 6.1))
                    mean = lambda p, q: v[(t >= p) & (t <= q)].mean(0)
                    A, B, C3 = mean(0.2, 4.3), mean(6.2, 10.3), mean(12.2, 16.3)
                    (back if I[m[0], 2] else third).append(np.linalg.norm(C3 - B) - np.linalg.norm(C3 - A))
        second = auc(change, inside), auc(change, step), auc(back, third)
        print(f"{names[k]:18}| " + "      ".join(f"{v:.2f}" for v in first) + "        | " + "        ".join(f"{v:.2f}" for v in second) + f"      | {fitted:.2f}", flush=True)


if __name__ == "__main__":
    {"fit": fit, "compare": compare, "change": scene_change, "turns": turns}[sys.argv[1]]() if sys.argv[1:] in (["fit"], ["compare"], ["change"], ["turns"]) else make(sys.argv[2]) if sys.argv[1:2] == ["make"] else tables()
