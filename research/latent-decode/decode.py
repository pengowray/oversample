"""What the principal components of the averaged 0.33 s readings follow.

  python decode.py > decode.txt

Needs CACHE/dense.npz (dense.py). Fits PCA on the moments, each kind of
recording weighted to at most the same count, and prints per axis: share of
the variation, how much is within recordings, steadiness from one moment to
the next, agreement between a reading every 0.33 s and the app's rate, the
sound measurements and the model's own groups it goes with, how well each can
be read back held out by recording, and the recordings at each end. Writes
CACHE/axes.npz.
"""

import csv
import os
import sys

import numpy as np

import lib
from lib import corr, rank, ridge, within

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), "../species-map"))
N = 12
RNG = np.random.default_rng(1)
PRUNED = os.path.expanduser("~/.cache/oversample-research/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_FP16_pruned.onnx")
LABELS = os.path.join(os.path.dirname(os.path.abspath(__file__)), "../birdnet-v3-bench/birdnet-v3-labels.tsv")
GROUPS = {"Aves": "bird", "Insecta": "insect", "Amphibia": "frog", "Mammalia": "mammal", "Anthropogenic": "man-made", "Geophony": "weather", "Music": "music"}


def labels():
    return [r for r in csv.reader(open(LABELS), delimiter="\t", quoting=csv.QUOTE_NONE)]


def group_scores(raw):
    """Per moment, each group's best class score before the sigmoid."""
    from project_v3 import head

    W, b, s = head(PRUNED)
    z = 5 * (raw.astype(np.float32) @ W.T + b) / s
    g = np.array([GROUPS.get(r[3], "") for r in labels()][-len(b):])
    names = list(GROUPS.values())
    return names, np.stack([z[:, g == n].max(1) for n in names], 1), z


def main():
    d = np.load(f"{lib.CACHE}/dense.npz")
    v, app, feat, rec, kind = d["v"].astype(np.float32), d["app"].astype(np.float32), d["feat"], d["rec"], d["kind"]
    use = []
    for k in np.unique(kind):
        w = np.where(kind == k)[0]
        use.append(RNG.choice(w, min(len(w), 1800), replace=False))
        print(f"{k:18s} {len(w):6d} moments {len(np.unique(rec[w])):4d} recordings, {len(use[-1])} used")
    use = np.concatenate(use)
    X, F, R, K = v[use], feat[use], rec[use], kind[use]
    mean = X.mean(0)
    w, V = np.linalg.eigh(np.cov((X - mean).T))
    axes, share = V[:, ::-1][:, :N].T.astype(np.float32), w[::-1][:N] / w.sum()
    cen = lib.FEATURES.index("centroid")
    flip = np.sign(corr(rank((X - mean) @ axes.T), rank(F))[:, cen])
    axes *= np.where(flip == 0, 1, flip)[:, None]
    P = (X - mean) @ axes.T
    allP = (v - mean) @ axes.T
    print("\nshare of variation PC1..12 (%):       ", " ".join(f"{x * 100:.1f}" for x in share), "sum", f"{share.sum() * 100:.0f}")
    print("within-recording share of variance:   ", " ".join(f"{x:.2f}" for x in within(P, R)))
    nxt = np.where((rec[1:] == rec[:-1]) & (np.abs(np.diff(d["t"]) - 1 / 3) < 0.01))[0]
    print("correlation with the next moment:     ", " ".join(f"{np.corrcoef(allP[nxt, k], allP[nxt + 1, k])[0, 1]:.2f}" for k in range(N)))
    A = (app - mean) @ axes.T
    print("agreement with the app's rate (corr.): ", " ".join(f"{np.corrcoef(A[:, k], allP[:, k])[0, 1]:.2f}" for k in range(N)))
    names, G, _ = group_scores(d["raw"][use])
    cc = corr(rank(P), rank(np.c_[F, G]))
    print("\nrank correlation of each axis with each measurement, then with the best class score of each group")
    print(" " * 20 + " ".join(f"PC{k + 1:<4d}" for k in range(N)))
    for j, f in enumerate(lib.FEATURES + names):
        print(f"{f:20s}" + " ".join(f"{x:+.2f} " for x in cc[:, j]))
    _, ri = np.unique(R, return_inverse=True)
    folds = RNG.integers(0, 5, ri.max() + 1)[ri]
    Y = (rank(F) / len(F)).astype(np.float32)
    rows = [ridge(X - mean, Y, folds), ridge(P, Y, folds, 0.01), ridge(P[:, :6], Y, folds, 0.01), ridge(P, Y[RNG.permutation(len(Y))], folds, 0.01)]
    print("\nhow much of each measurement can be read back, held out by recording (R2 of its rank)")
    print(f"{'':20s}  all 1,280   12 axes    6 axes   shuffled")
    for j, f in enumerate(lib.FEATURES):
        print(f"{f:20s}" + "".join(f"  {r[j]:8.2f}" for r in rows))
    print("\nmean percentile of each kind on each axis")
    pc = rank(P) / len(P)
    for g in np.unique(K):
        print(f"{g:18s}" + " ".join(f"{x * 100:4.0f}" for x in pc[K == g].mean(0)))
    print("\nrecordings furthest along each axis (mean of their moments)")
    un, ui = np.unique(rec, return_inverse=True)
    M = np.stack([np.bincount(ui, allP[:, k]) / np.bincount(ui) for k in range(N)], 1)
    kd = {r: k for r, k in zip(rec, kind)}
    for k in range(8):
        o = np.argsort(M[:, k])
        for nm, ids in (("low ", o[:9]), ("high", o[::-1][:9])):
            print(f"PC{k + 1} {nm}: " + "; ".join(f"[{kd[un[i]][:7]}] {un[i].rsplit('.', 1)[0][:44]}" for i in ids))
    pts = np.linspace(0, 100, 21)
    np.savez(f"{lib.CACHE}/axes.npz", place=lib.place(), mean=mean, axes=axes, share=share, q=np.percentile(P, pts, axis=0).T, groups=names, group_q=np.percentile(G, pts, axis=0).T)


if __name__ == "__main__":
    main()
