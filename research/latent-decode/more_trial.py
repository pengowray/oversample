"""Candidates for more places and dimensions than the 10 regions and 12 axes.

  python more.py > more.txt

Needs CACHE/dense.npz (dense.py more). Two searches, each repeated on two
halves of the recordings:

  directions: independent components (FastICA) of the first DIMS principal
      components. Most moments are near 0 on such a direction and a few are far
      out, so its far end is something uncommon.
  places: k-means with many more groups than regions.txt has.

A candidate is printed when both halves find it again and it is far out (or
home) in at least 6 recordings. Writes CACHE/more.npz.
"""

import numpy as np

import lib
from decode import group_scores, labels
from lib import corr, rank

DIMS, PLACES = 40, 48
RNG = np.random.default_rng(2)


def pick(rec, kind, per_rec=20, per_kind=3000):
    """Moments with each recording and each kind held to a most."""
    w = np.concatenate([RNG.choice(i, min(len(i), per_rec), replace=False) for i in np.split(np.argsort(rec, kind="stable"), np.unique(rec, return_counts=True)[1].cumsum()[:-1])])
    return np.concatenate([RNG.choice(i, min(len(i), per_kind), replace=False) for i in (w[kind[w] == k] for k in np.unique(kind))])


def pca(X, n):
    m = X.mean(0)
    w, V = np.linalg.eigh(np.cov((X - m).T))
    return m, V[:, ::-1][:, :n].T.astype(np.float32), w[::-1][:n] / w.sum()


def ica(Z, seed=0, iters=300):
    """Z whitened [N, D] -> D unit directions, symmetric FastICA with tanh."""
    r = np.random.default_rng(seed)
    W = np.linalg.qr(r.normal(size=(Z.shape[1],) * 2))[0].astype(np.float64)
    Z = Z.astype(np.float64)
    for _ in range(iters):
        g = np.tanh(Z @ W.T)
        new = g.T @ Z / len(Z) - (1 - g**2).mean(0)[:, None] * W
        u, _, v = np.linalg.svd(new)
        new = u @ v
        done = np.abs(np.abs((new * W).sum(1)) - 1).max() < 1e-5
        W = new
        if done:
            break
    s = np.sign(((Z @ W.T) ** 3).mean(0))  # the long tail is the positive end
    return W * s[:, None]


def kmeans(X, k, seed=0, runs=4, iters=60):
    import torch

    X = torch.as_tensor(X, dtype=torch.float32, device="cuda")
    best = None
    g = torch.Generator(device="cuda").manual_seed(seed)
    for _ in range(runs):
        C = X[torch.randint(len(X), (1,), generator=g, device="cuda")]
        for _ in range(k - 1):
            d = torch.cdist(X, C).min(1).values ** 2
            C = torch.cat([C, X[torch.multinomial(d, 1, generator=g)]])
        for _ in range(iters):
            D, a = torch.cdist(X, C).min(1)
            n = torch.zeros(k, device="cuda").index_add_(0, a, torch.ones(len(X), device="cuda"))
            C = torch.where(n[:, None] > 0, torch.zeros_like(C).index_add_(0, a, X) / n.clamp(min=1)[:, None], C)
        e = (D**2).sum().item()
        if best is None or e < best[0]:
            best = (e, C.cpu().numpy())
    return best[1]


def assign(X, C):
    return (((X[:, None] - C) ** 2).sum(2)).argmin(1)


def half(rec, seed):
    u = np.unique(rec)
    return np.isin(rec, np.random.default_rng(seed).permutation(u)[: len(u) // 2])


def main():
    d = np.load(f"{lib.CACHE}/dense.npz")
    v, rec, kind = d["v"], d["rec"], d["kind"]
    use = pick(rec, kind)
    X, R, K = v[use].astype(np.float32), rec[use], kind[use]
    print(len(v), "moments,", len(np.unique(rec)), "recordings;", len(use), "moments used:", ", ".join(f"{k} {(K == k).sum()}" for k in np.unique(K)))
    mean, axes, share = pca(X, DIMS)
    sd = ((X - mean) @ axes.T).std(0)
    print("share of variation of components 1 to 40 (%):", " ".join(f"{s * 100:.1f}" for s in share), "sum", f"{share.sum() * 100:.0f}")
    h = half(R, 0)
    Va, Vb = pca(X[h], DIMS)[1], pca(X[~h], DIMS)[1]
    print("components found again by the other half:      ", " ".join(f"{c:.2f}" for c in np.abs(Va @ Vb.T).max(1)))
    P = (X - mean) @ axes.T
    allP = np.concatenate([(v[i : i + 8192].astype(np.float32) - mean) @ axes.T for i in range(0, len(v), 8192)])
    names, G, z = group_scores(d["raw"][use])
    z = (z - z.mean(0)) / (z.std(0) + 1e-3)
    cls = [r[2] for r in labels()][-z.shape[1] :]
    F = rank(np.c_[d["feat"][use], G])
    fn = lib.FEATURES + names

    def tell(score, w_home):
        """What goes with a candidate: measurements, classes, kinds, recordings."""
        c = corr(rank(score[:, None]), F)[0]
        o = np.argsort(-np.abs(c))[:6]
        top = z[w_home].mean(0)
        per = {r: score[R == r].max() for r in np.unique(R[w_home])}
        ks, n = np.unique(K[w_home], return_counts=True)
        print("  sound:   " + ", ".join(f"{fn[i]} {c[i]:+.2f}" for i in o))
        print("  classes: " + "; ".join(f"{cls[i]} {top[i]:+.1f}" for i in np.argsort(-top)[:8]))
        print("  kinds:   " + ", ".join(f"{k} {m / len(w_home):.0%}" for k, m in sorted(zip(ks, n), key=lambda q: -q[1])[:5]))
        print("  recordings: " + "; ".join(r.rsplit(".", 1)[0][:52] for r in sorted(per, key=per.get, reverse=True)[:14]))

    white = P / sd
    W = ica(white)
    S = white @ W.T
    # The same search on each half, compared by the scores they give all moments.
    found = []
    for m in (h, ~h):
        Pm = P[m]
        mu, s2 = Pm.mean(0), Pm.std(0)
        found.append(((P - mu) / s2) @ ica((Pm - mu) / s2).T)
    agree = np.minimum(*[np.abs(np.corrcoef(S.T, f.T)[: S.shape[1], S.shape[1] :]).max(1) for f in found])
    kurt = (S**4).mean(0) - 3
    kept = []
    print("\n==== directions")
    for k in np.argsort(-agree):
        far = np.where(S[:, k] > 3)[0]
        n = len(np.unique(R[far]))
        if agree[k] < 0.7 or n < 6:
            continue
        kept.append(k)
        print(f"\nD{len(kept)}: halves agree {agree[k]:.2f}, tail {kurt[k]:.1f}, beyond 3 SD in {len(far) / len(S):.1%} of moments, {n} recordings")
        tell(S[:, k], far)
    print(f"\n{len(kept)} of {DIMS} directions kept")
    dirs = (W[kept] / sd) @ axes
    at = np.percentile(S[:, kept], (50, 90, 97, 99, 99.7), axis=0).T

    print("\n==== places")
    C = kmeans(P, PLACES)
    lab = assign(P, C)
    other = [assign(P, kmeans(P[m], PLACES, 1)) for m in (h, ~h)]
    keep = []
    for c in range(PLACES):
        a = lab == c
        j = [max((a & (o == q)).sum() / (a | (o == q)).sum() for q in np.unique(o[a])) for o in other]
        n = len(np.unique(R[a]))
        big = np.unique(R[a], return_counts=True)[1].max() / a.sum()
        if min(j) >= 0.45 and n >= 6 and big < 0.4:
            keep.append((min(j), c, n, big))
    keep.sort(reverse=True)
    for i, (j, c, n, big) in enumerate(keep):
        a = np.where(lab == c)[0]
        print(f"\nP{i + 1}: halves overlap {j:.2f}, {len(a) / len(P):.1%} of moments, {n} recordings, largest one {big:.0%}; centre " + " ".join(f"{x:+.1f}" for x in (C[c] / sd)[:12]))
        tell(-((P - C[c]) ** 2).sum(1), a)
    print(f"\n{len(keep)} of {PLACES} places kept")
    np.savez(f"{lib.CACHE}/more-trial.npz", mean=mean, axes=axes, share=share, sd=sd, dirs=dirs, at=at, centers=C[[c for _, c, _, _ in keep]], agree=agree[kept], overlap=np.array([j for j, *_ in keep]))


if __name__ == "__main__":
    main()
