"""What varies inside each region: the directions its moments spread along.

  python inside.py > inside.txt

Per region, the principal directions of its moments on the 12 axes, each
recording weighted to at most 12 moments. Prints per direction: share of the
region's variation, how much of it is inside recordings, agreement between the
directions of two halves of the recordings (1 is the same direction), the
measurements it goes with, and the recordings at each end. Then the directions
that recordings move along, and how far. Writes CACHE/inside.npz.
"""

import numpy as np

import lib
from lib import corr, rank, within

RNG = np.random.default_rng(1)
DIRS = 3


def directions(P):
    w, V = np.linalg.eigh(np.cov((P - P.mean(0)).T))
    return V[:, ::-1][:, :DIRS].T, w[::-1] / w.sum()


def main():
    d, ax, C = np.load(f"{lib.CACHE}/dense.npz"), np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")["centers"]
    P = (d["v"].astype(np.float32) - ax["mean"]) @ ax["axes"].T
    rec, feat = d["rec"], d["feat"]
    lab = ((P[:, None] - C) ** 2).sum(2).argmin(1)
    step = np.linalg.norm(P[1:] - P[:-1], axis=1)
    next_ = rec[1:] == rec[:-1]
    print("move to the next moment, distance on the 12 axes (10%, 50%, 90%): " + " ".join(f"{v:.3f}" for v in np.percentile(step[next_], (10, 50, 90))))
    names = "insects music rain rumble clicks motors dawn calls crowd quiet".split()
    dirs, sds, mids = [], [], []
    for c in range(len(C)):
        w = np.where(lab == c)[0]
        w = np.concatenate([RNG.choice(i, min(len(i), 12), replace=False) for i in (w[rec[w] == r] for r in np.unique(rec[w]))])
        X, R, F = P[w], rec[w], rank(feat[w])
        V, share = directions(X)
        halves = RNG.permutation(np.unique(R))
        in_a = np.isin(R, halves[: len(halves) // 2])
        A, B = directions(X[in_a])[0], directions(X[~in_a])[0]
        z = (X - X.mean(0)) @ V.T
        cen = corr(rank(z), F)[:, lib.FEATURES.index("centroid")]
        V, z = V * np.sign(cen)[:, None], z * np.sign(cen)
        dirs.append(V), sds.append(z.std(0)), mids.append(X.mean(0))
        c_ = corr(rank(z), F)
        ins = within(z, R)
        st = step[next_ & (lab[:-1] == c)]
        print(f"\n{names[c]}: {len(w)} moments, {len(np.unique(R))} recordings; next move {np.percentile(st, 50):.3f} (90%: {np.percentile(st, 90):.3f})")
        for k in range(DIRS):
            o = np.argsort(-np.abs(c_[k]))[:5]
            agree = np.abs(A @ B.T)[k].max()
            ends = [" / ".join(dict.fromkeys(R[i].rsplit(".", 1)[0][-34:] for i in q)) for q in (np.argsort(z[:, k])[:5], np.argsort(-z[:, k])[:5])]
            print(f"  {k + 1}: {share[k]:.0%} of variation, {ins[k]:.0%} inside recordings, halves agree {agree:.2f}; " + ", ".join(f"{lib.FEATURES[i]} {c_[k, i]:+.2f}" for i in o))
            print(f"     low: {ends[0][:150]}\n     high: {ends[1][:150]}")
    # Movement: the two directions with most of the change inside recordings.
    keep = np.concatenate([RNG.choice(i, min(len(i), 24), replace=False) for i in (np.where(rec == r)[0] for r in np.unique(rec))])
    X, R = P[keep], rec[keep]
    _, r = np.unique(R, return_inverse=True)
    n = np.bincount(r)
    Y = X - np.stack([np.bincount(r, X[:, k]) / n for k in range(X.shape[1])], 1)[r]
    halves = RNG.permutation(np.unique(R))
    in_a = np.isin(R, halves[: len(halves) // 2])
    V, share = directions(Y)
    A, B = directions(Y[in_a])[0], directions(Y[~in_a])[0]
    F = rank(feat[keep])
    _, r2 = np.unique(R, return_inverse=True)
    Fi = F - np.stack([np.bincount(r2, F[:, k]) / n for k in range(F.shape[1])], 1)[r2]
    c_ = corr(rank(Y @ V.T), Fi)
    flip = np.sign(c_[:, lib.FEATURES.index("centroid")])
    V, c_ = V * flip[:, None], c_ * flip[:, None]
    print("\nmovement inside recordings")
    for k in range(DIRS):
        o = np.argsort(-np.abs(c_[k]))[:6]
        print(f"  {k + 1}: {share[k]:.0%} of it, halves agree {np.abs(A @ B.T)[k].max():.2f}; " + ", ".join(f"{lib.FEATURES[i]} {c_[k, i]:+.2f}" for i in o))
    q = (P[1:] - P[:-1])[next_] @ V[:2].T
    print("  step on the first two (10%, 50%, 90%): " + " ".join(f"{v:.3f}" for v in np.percentile(np.linalg.norm(q, axis=1), (10, 50, 90))))
    np.savez(f"{lib.CACHE}/inside.npz", dirs=np.array(dirs), sd=np.array(sds), mid=np.array(mids), move=V[:2], move_sd=(Y @ V[:2].T).std(0))


if __name__ == "__main__":
    main()
