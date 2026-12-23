"""Regions of the averaged 0.33 s readings: k-means on the top 12 axes.

  python regions.py [K] > regions.txt

Prints each region's make-up by kind of recording, the measurements that set
it apart (difference from the mean rank, -50 to 50), its typical recordings
and the model's best classes there. Writes CACHE/regions.npz.
"""

import sys

import numpy as np
from sklearn.cluster import KMeans
from sklearn.metrics import adjusted_rand_score

import lib
from decode import group_scores, labels

RNG = np.random.default_rng(1)


def main():
    K = int(sys.argv[1]) if len(sys.argv) > 1 else 10
    d, ax = np.load(f"{lib.CACHE}/dense.npz"), np.load(f"{lib.CACHE}/axes.npz")
    P = (d["v"].astype(np.float32) - ax["mean"]) @ ax["axes"].T
    rec, kind = d["rec"], d["kind"]
    use = np.concatenate([RNG.choice(w, min(len(w), 1500), replace=False) for w in (np.where(kind == k)[0] for k in np.unique(kind))])
    for k in range(6, 15):
        a, b = (KMeans(k, n_init=5, random_state=s).fit(P[RNG.choice(use, len(use) // 2, replace=False)]) for s in (1, 2))
        print(f"K={k}: two halves agree {adjusted_rand_score(a.predict(P[use]), b.predict(P[use])):.2f}")
    km = KMeans(K, n_init=20, random_state=1).fit(P[use])
    lab = km.predict(P)
    names, G, z = group_scores(d["raw"][use])
    L = labels()
    L = L[-z.shape[1] :]
    F = np.c_[lib.rank(d["feat"][use]), lib.rank(G)] / len(use) * 100 - 50
    fn = lib.FEATURES + names
    lu = lab[use]
    zbar = z.mean(0)
    same = np.mean(lab[1:][rec[1:] == rec[:-1]] == lab[:-1][rec[1:] == rec[:-1]])
    print(f"\nnext moment is in the same region: {same:.2f}")
    for c in range(K):
        m = lu == c
        ks, n = np.unique(kind[use][m], return_counts=True)
        o = np.argsort(-n)[:4]
        f = F[m].mean(0)
        fo = np.argsort(-np.abs(f))[:7]
        dist = ((P - km.cluster_centers_[c]) ** 2).sum(1)
        near = []
        for i in np.argsort(dist):
            if rec[i] not in near:
                near.append(rec[i])
            if len(near) == 7:
                break
        cls = np.argsort(-(z[m].mean(0) - zbar))[:5]
        print(f"\nregion {c + 1}: {m.sum()} moments, {len(set(rec[use][m]))} recordings; " + ", ".join(f"{ks[i]} {n[i] / m.sum():.0%}" for i in o))
        print("  centre: " + " ".join(f"{v:+.1f}" for v in km.cluster_centers_[c] / P[use].std(0)))
        print("  sound:  " + ", ".join(f"{fn[i]} {f[i]:+.0f}" for i in fo))
        print("  typical: " + "; ".join(r.rsplit(".", 1)[0][:46] for r in near))
        print("  classes: " + "; ".join(L[i][2] for i in cls))
    np.savez(f"{lib.CACHE}/regions.npz", centers=km.cluster_centers_)


if __name__ == "__main__":
    main()
