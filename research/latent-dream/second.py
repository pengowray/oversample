"""BirdNET V2.4's view of the ten regions, so that two models have to agree on a
place. The real moments of ../latent-decode are cut out again, 3 s each, and
the mean of V2.4's embedding is taken for each region. Regions are V3.0's: V2.4
has never been asked for its own.

  python second.py                       writes OUT/second.npz
  python second.py real                  closeness of the same moments in V3.0, read
                                         as songs are; writes OUT/spots_real.json
                                         and OUT/real-windows.npz
  python second.py judge FILES > places.txt   which region each model hears in the
                                         sounds of spots_*.npz

The same for Perch 2.0, which is never in a search and only judges the results.
"""

import json
import os
import sys
import time
from concurrent.futures import ThreadPoolExecutor

import numpy as np
import torch
from dream import DEV, OUT, V2, WIN, once, unit
from judge import Perch
from onnx_torch import Net
from spots import REGIONS, load, norm

import lib

EMBEDDING = "model/GLOBAL_AVG_POOL/Mean_reduced_0"
EACH = 2  # moments per excerpt


class Second:
    """V2.4's embedding [N, 1024] and scores for windows [N, WIN]."""

    def __init__(self):
        self.net = Net(V2, [EMBEDDING, "output"], DEV)

    def __call__(self, x):
        X = torch.nn.functional.pad(torch.fft.rfft(x), (0, WIN // 4))
        e, s = self.net(torch.fft.irfft(X, n=WIN * 3 // 2) * 1.5)
        return e.reshape(len(x), -1), s


def moments():
    """Real 3 s windows around moments of dense.npz: samples, numbers in dense.npz."""
    from dense import LEN, excerpts

    d = np.load(f"{lib.CACHE}/dense.npz")
    at = {}
    for i, (r, t) in enumerate(zip(d["rec"], d["t"])):
        at.setdefault(str(r), []).append((float(t), i))
    todo = [e for e in excerpts() if e[0] in at]

    def cut(e):
        n, (name, _, start, read) = e
        rng = np.random.default_rng([0, n])  # one for each excerpt: the threads end in any order
        inside = [(t, i) for t, i in at[name] if start + 1.5 <= t <= start + LEN - 1.5]
        if not inside:
            return []
        x = read()
        out = []
        for k in rng.choice(len(inside), min(EACH, len(inside)), replace=False):
            t, i = inside[k]
            a = int((t - start - 1.5) * lib.RATE)
            if a >= 0 and a + WIN <= len(x):
                out.append((x[a : a + WIN], i))
        return out

    X, I = [], []
    with ThreadPoolExecutor(3) as ex:
        for got in ex.map(cut, enumerate(todo)):
            for x, i in got:
                X.append(x), I.append(i)
    return X, np.array(I)


def regions():
    """The region of each moment of dense.npz."""
    v, A, C, _, _ = load()
    return (((v @ A.T)[:, None] - C[None]) ** 2).sum(2).argmin(1)


def real():
    from dream import Ears, reading

    (X, I), lab = moments(), regions()
    net, (_, _, _, mean, _) = Ears(), load()
    with torch.no_grad():
        R = np.concatenate([reading(net(unit(torch.tensor(np.stack(X[k : k + 40]), device=DEV)) * 0.05)[1]).cpu().numpy() for k in range(0, len(X), 40)])
    c = (norm(R - mean) * spots_targets()[lab[I]]).sum(1)
    out = {n: round(float(np.median(c[lab[I] == j])), 2) for j, n in enumerate(REGIONS)}
    print(len(X), "moments; median closeness to their region, read over 1.7 s as a song is:", out)
    json.dump(out, open(f"{OUT}/spots_real.json", "w"))
    np.savez(f"{OUT}/real-windows.npz", reading=R, moment=I)


def main():
    t0, rng, net = time.time(), np.random.default_rng(0), Second()
    (X, I), lab, rec = moments(), regions(), load()[4]
    E = []
    with torch.no_grad():
        for k in range(0, len(X), 40):
            E.append(net(unit(torch.tensor(np.stack(X[k : k + 40]), device=DEV)) * 0.05)[0].cpu().numpy())
    l, r = lab[I], rec[I]
    fold = {n: k % 2 for k, n in enumerate(rng.permutation(np.unique(r)))}
    f = np.array([fold[n] for n in r])
    print(f"{len(X)} moments, {len(np.unique(r))} recordings, {time.time() - t0:.0f} s")
    out = {}
    for who, e in (("V2.4", np.concatenate(E)), ("Perch", Perch().embeddings(X))):
        mean, mid, real = learn(who, e, l, f)
        out |= dict(zip((("mean", "mid", "real") if who == "V2.4" else ("perch_mean", "perch_mid", "perch_real")), (mean, mid, real)))
    np.savez(f"{OUT}/second.npz", **out)


def learn(who, E, l, f):
    """Embeddings, their regions and the half of the recordings they are in ->
    mean, middles of the regions, median closeness of real moments."""
    mean = E.mean(0)
    U = norm(E - mean)
    # Can it tell the regions apart in recordings that were left out?
    right = np.zeros(len(l), bool)
    for k in (0, 1):
        mid = norm(np.stack([U[(f != k) & (l == j)].mean(0) for j in range(10)]))
        right[f == k] = (U[f == k] @ mid.T).argmax(1) == l[f == k]
    mid = norm(np.stack([U[l == j].mean(0) for j in range(10)]))
    print(who, "puts a moment of a left-out recording in V3.0's region:", f"{right.mean():.2f} of the time, {np.bincount(l).max() / len(l):.2f} if it always said the largest")
    for j, n in enumerate(REGIONS):
        print(f"  {n:14} {(l == j).sum():5} moments  right {right[l == j].mean():.2f}  median closeness of real moments {np.median(U[l == j] @ mid[j]):.2f}")
    return mean, mid, np.array([np.median(U[l == j] @ mid[j]) for j in range(10)])


def judge(paths):
    """The region each model finds nearest, over 12 windows with faint noise."""
    from dream import Ears, reading
    from sing import shifted

    s, net, second, perch = np.load(f"{OUT}/second.npz"), Ears(), Second(), Perch()
    _, _, C, mean, _ = load()
    P3 = spots_targets()
    groups = {}
    for p in paths:
        d = np.load(p)
        g = groups.setdefault(os.path.basename(p).rsplit("_", 1)[0] + (" (round 2)" if "round2" in p else ""), [])
        g += zip(d["names"], d["x"])
        once([n for n, _ in g], p)
    for g, sounds in groups.items():
        print(f"\n{g:26} {'V3.0 hears':14} {'V2.4 hears':14} {'Perch hears':14} closeness V3.0  V2.4  Perch")
        right, n = np.zeros(3, int), 0
        for name, x in sounds:
            if name not in REGIONS:
                continue
            j = REGIONS.index(name)
            with torch.no_grad():
                w = shifted(torch.tensor(x, device=DEV, dtype=torch.float32)[None])
                v = reading(net(w)[1]).cpu().numpy() - mean
                e = second(w)[0].cpu().numpy() - s["mean"]
            q = perch.embeddings(w.cpu().numpy()) - s["perch_mean"]
            c = [(norm(a) @ m.T).mean(0) for a, m in ((v, P3), (e, s["mid"]), (q, s["perch_mid"]))]
            hears = [int(k.argmax()) for k in c]
            right += [k == j for k in hears]
            n += 1
            print(f"  {name:24} {REGIONS[hears[0]]:14} {REGIONS[hears[1]]:14} {REGIONS[hears[2]]:14} {c[0][j]:14.2f} {c[1][j]:5.2f} {c[2][j]:6.2f}")
        print(f"  the region that was asked for: V3.0 {right[0]}, V2.4 {right[1]}, Perch {right[2]} of {n}")


def spots_targets():
    """The middles of the ten regions in V3.0's own space."""
    v, lab = load()[0], regions()
    return norm(np.stack([v[lab == j].mean(0) for j in range(10)]))


if __name__ == "__main__":
    judge(sys.argv[2:]) if sys.argv[1:2] == ["judge"] else real() if sys.argv[1:2] == ["real"] else main()
