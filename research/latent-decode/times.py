"""When in a 3 s window BirdNET+ V3.0 hears a species, from its last layer read
every 1/3 s.

  python times.py > times.txt

First one window at a time. A piece of 0.4 to 1.5 s of one recording, in which the model is sure of a
class, is put at a random time into a window of something else: quiet noise, or
another recording. The class is scored in each of the 9 steps, and a step
counts as heard when its score is near enough to the best step's. Compared with
where the piece is, for several rules. Then 15 s with several such pieces, read
with windows every 3 s and every 1.5 s, as an Analyse does.
"""

import numpy as np

import lib
from decode import group_scores, labels

RNG = np.random.default_rng(17)
STEP = 1 / 3


def clips(s, n=900):
    """3 s windows of different recordings, with the class the model is surest of."""
    from dense import excerpts

    out, todo = [], excerpts()
    for i in RNG.permutation(len(todo)):
        try:
            x = todo[i][3]()[: lib.WIN]
        except Exception:
            continue
        if len(x) == lib.WIN and x.std() > 1e-6:
            out.append((todo[i][0], x / x.std() * 0.05))
        if len(out) == n:
            break
    return out


def score(s, X, steps=True):
    """Every class's confidence in each window, and before the sigmoid in each step."""
    if not steps:
        return np.concatenate([s.run(["predictions"], {"input": np.stack(X[a : a + 32]).astype(np.float32)})[0] for a in range(0, len(X), 32)])
    P, Z = [], []
    for a in range(0, len(X), 32):
        p, _, g = s.run(["predictions", "embeddings", "grid"], {"input": np.stack(X[a : a + 32]).astype(np.float32)})
        z = group_scores(lib.gmean(g, 2).transpose(0, 2, 1).reshape(-1, 1280))[2]
        P.append(p), Z.append(z.reshape(len(p), 9, -1))
    return np.concatenate(P), np.concatenate(Z)


def main():
    s = lib.session()
    all_ = clips(s)
    kinds = np.array([r[3] for r in labels()])
    X, meta = [], []
    for _ in range(4000):
        i, j = RNG.integers(len(all_), size=2)
        if all_[i][0] == all_[j][0]:
            continue
        n = int(RNG.uniform(0.4, 1.5) * lib.RATE)
        o, t = RNG.integers(0, lib.WIN - n), RNG.integers(0, lib.WIN - n)
        quiet = RNG.random() < 0.5
        back = RNG.standard_normal(lib.WIN) * 0.002 if quiet else all_[j][1] * 10 ** (-RNG.uniform(6, 16) / 20)
        piece = all_[i][1][o : o + n].copy()
        k = int(0.01 * lib.RATE)
        piece[:k] *= np.linspace(0, 1, k)
        piece[-k:] *= np.linspace(1, 0, k)
        x = back.copy()
        x[t : t + n] += piece
        alone = RNG.standard_normal(lib.WIN) * 0.002
        alone[t : t + n] += piece
        X.append((x, alone, back)), meta.append((t / lib.RATE, (t + n) / lib.RATE, quiet))
    keep = []
    Pw, Zw = score(s, [x[0] for x in X])
    Pa = score(s, [x[1] for x in X], False)
    Pb = score(s, [x[2] for x in X], False)
    off = Pa.shape[1] - Zw.shape[2]
    for i in range(len(X)):
        c = Pa[i].argmax()
        # In the piece alone, in the whole window, and not in the background.
        if Pa[i, c] > 0.3 and Pw[i, c] > 0.25 and Pb[i, c] < 0.05:
            keep.append((i, c))
    print(len(keep), "windows of 3 s, with a sound of 0.4 to 1.5 s of a class")
    mid = (np.arange(9) + 0.5) * STEP
    z = np.stack([Zw[i, :, c - off] for i, c in keep])
    p = 1 / (1 + np.exp(-z))
    w = np.array([Pw[i, c] for i, c in keep])
    a, b, quiet = (np.array([meta[i][k] for i, _ in keep]) for k in range(3))
    grp = kinds[[c for _, c in keep]]
    inside = (mid[None] > a[:, None] - STEP / 2) & (mid[None] < b[:, None] + STEP / 2)
    print(f"the class's highest step is in the sound: {inside[np.arange(len(z)), z.argmax(1)].mean():.3f}")
    print(f"the window's score against the highest step's, before the sigmoid: median {np.median(np.log(w / (1 - w + 1e-9)) - z.max(1)):.2f}")
    print("\nA step is heard when its score is at most `d` under the highest step's (before the sigmoid)")
    print("  d     right   found   heard s   start off by   end off by   start and end within 0.34 s   gaps")
    for d in (0.5, 1, 1.5, 2, 2.5, 3, 4, 5):
        h = z >= z.max(1, keepdims=True) - d
        first, last = h.argmax(1), 8 - h[:, ::-1].argmax(1)
        t0, t1 = first * STEP, (last + 1) * STEP
        solid = h.sum(1) == last - first + 1
        # The parts of a sound that are read as heard, and of what is read, in it.
        cover = np.clip(np.minimum(t1, b) - np.maximum(t0, a), 0, None)
        print(f"  {d:3.1f}   {(cover / (t1 - t0)).mean():5.2f}   {(cover / (b - a)).mean():5.2f}   {(t1 - t0).mean():6.2f}   {np.median(t0 - a):+.2f} ({np.percentile(np.abs(t0 - a), 90):.2f})   {np.median(t1 - b):+.2f} ({np.percentile(np.abs(t1 - b), 90):.2f})   {((np.abs(t0 - a) < 0.34) & (np.abs(t1 - b) < 0.34)).mean():.2f}   {1 - solid.mean():.2f}")
    print(f"  whole window: right {((b - a) / 3).mean():.2f}, found 1.00. The sounds are {(b - a).mean():.2f} s long")
    d = 2
    h = z >= z.max(1, keepdims=True) - d
    print(f"\nd = {d}, right and found by group and background")
    for name, q in [*((g, grp == g) for g in np.unique(grp)), ("in noise", quiet), ("in a recording", ~quiet)]:
        if q.sum() < 8:
            continue
        hits = (h & inside)[q].sum() / h[q].sum()
        print(f"  {name:16s}{q.sum():5d}   steps right {hits:.2f}   sounds with a step in them {(h & inside)[q].any(1).mean():.2f}")
    print("\nsteps read as heard that are in or beside the sound, by the step's place in the window")
    print("  " + " ".join(f"{(h & inside)[:, k].sum() / max(1, h[:, k].sum()):.2f}" for k in range(9)))
    long(s, all_, off)


def heard(z, d, edge):
    """Which steps of [N, 9] count: at most `d` under the highest, and `edge`
    less for the first and last."""
    d = np.full(9, d, np.float32)
    d[[0, 8]] -= edge
    return z >= z.max(1, keepdims=True) - d


def long(s, all_, off, n=360, secs=15):
    """The parts of `secs` s that each window's best class is given."""
    alone = score(s, [c[1] for c in all_], False)
    sure = np.where(alone.max(1) > 0.6)[0]
    X, truth = [], []
    for _ in range(n):
        x, t, q = RNG.standard_normal(secs * lib.RATE) * 0.002, RNG.uniform(0.3, 2), []
        while t < secs - 2.5:
            i = RNG.choice(sure)
            m = int(RNG.uniform(0.6, 2.5) * lib.RATE)
            o = RNG.integers(0, lib.WIN - m)
            a = int(t * lib.RATE)
            x[a : a + m] += all_[i][1][o : o + m] * np.minimum(1, np.minimum(np.arange(m), np.arange(m)[::-1]) / 320)
            q.append((t, t + m / lib.RATE, alone[i].argmax()))
            t += m / lib.RATE + RNG.uniform(0.5, 3)
        X.append(x), truth.append(q)
    print(f"\n{n} recordings of {secs} s with {sum(map(len, truth))} sounds of 0.6 to 2.5 s, {sum(b - a for q in truth for a, b, _ in q) / n:.1f} s of sound in each")
    print("A class is given to the times of windows where it is the best one, 0.25 or more.")
    print("  windows      times                 right   found   right and found (F1)")
    grid = 0.05
    for hop in (3, 1.5):
        starts = np.arange(0, secs - 3 + 1e-6, hop)
        P, Z = score(s, [x[int(a * lib.RATE) : int(a * lib.RATE) + lib.WIN] for x in X for a in starts])
        P, Z = P.reshape(n, len(starts), -1), Z.reshape(n, len(starts), 9, -1)
        mids = np.arange(0, secs, grid) + grid / 2
        centre = starts + 1.5
        cell = np.abs(mids[:, None] - centre[None]).argmin(1)
        for name, rule in [("whole windows' cells", None)] + [(f"steps, {d} under, edges {e}", (d, e)) for d in (2, 3, 4, 5) for e in (0, 2, 9)]:
            hit = said = there = 0
            for i in range(n):
                best, conf = P[i].argmax(1), P[i].max(1)
                give = np.full(len(mids), -1)
                near = np.full(len(mids), 99.0)
                for w in range(len(starts)):
                    if conf[w] < 0.25:
                        continue
                    if rule is None:
                        on = cell == w
                    else:
                        h = heard(Z[i, w, :, best[w] - off][None], *rule)[0] if best[w] >= off else np.ones(9, bool)
                        k = np.floor((mids - starts[w]) / STEP).astype(int)
                        on = (k >= 0) & (k < 9) & h[np.clip(k, 0, 8)]
                    # Where two windows give a time, the one whose middle is nearer.
                    far = np.abs(mids - centre[w])
                    on &= far < near
                    give[on], near[on] = best[w], far[on]
                real = np.full(len(mids), -1)
                for a, b, c in truth[i]:
                    real[(mids > a) & (mids < b)] = c
                hit += ((give == real) & (real >= 0)).sum()
                said += (give >= 0).sum()
                there += (real >= 0).sum()
            r, f = hit / said, hit / there
            print(f"  every {hop:3} s  {name:28s}{r:5.2f}   {f:5.2f}   {2 * r * f / (r + f):5.2f}")


if __name__ == "__main__":
    main()
