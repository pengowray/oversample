"""Candidates for more places and dimensions than the 10 regions and 12 axes.

  python more.py > more.txt

Needs CACHE/dense-more.npz (dense.py more). Two searches in the first DIMS
principal components, each scaled to the same spread, and each repeated on two
halves of the recordings:

  directions: independent components (FastICA). Most moments are near 0 on such
      a direction and a few are far out, so its far end is something uncommon.
  places: k-means with many more groups than regions.txt has. A place is used
      as the direction from the middle of all moments to it.

So every candidate is one direction, and a moment's score is how far out it is.
A candidate is printed when both halves find it again, when at least 6
recordings are far out on it, and when no better one points the same way.
Writes CACHE/more.npz.
"""

import numpy as np

import lib
from decode import group_scores, labels
from lib import corr, rank

DIMS, PLACES = 40, 60
RNG = np.random.default_rng(2)


def pick(rec, kind, per_rec=24, per_kind=2500):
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


def half(rec, seed):
    """Half of the recordings. BirdSet's files of one morning stay together."""
    day = np.array([r.rsplit("_", 1)[0] if r.startswith("HSN") else r.split("_Segment")[0] for r in rec])
    u = np.unique(day)
    return np.isin(day, np.random.default_rng(seed).permutation(u)[: len(u) // 2])


def main():
    d = np.load(f"{lib.CACHE}/dense-more.npz")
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
    parts = []  # each half's own measure of the same 40 components
    for m in (h, ~h):
        mu, s2 = P[m].mean(0), P[m].std(0)
        parts.append(((P[m] - mu) / s2, (P - mu) / s2))
    found = [allm @ ica(own).T for own, allm in parts]
    S = white @ W.T
    agree = np.minimum(*[np.abs(np.corrcoef(S.T, f.T)[: len(W), len(W) :]).max(1) for f in found])
    C = kmeans(white, PLACES)
    U = C / np.linalg.norm(C, axis=1, keepdims=True)
    others = [allm @ (lambda c: c / np.linalg.norm(c, axis=1, keepdims=True))(kmeans(own, PLACES, 1)).T for own, allm in parts]
    T = white @ U.T
    agree_u = np.minimum(*[np.corrcoef(T.T, f.T)[: len(U), len(U) :].max(1) for f in others])
    dirs, score, name = np.r_[W, U], np.c_[S, T], [f"D{k}" for k in range(len(W))] + [f"P{k}" for k in range(len(U))]
    both = np.r_[agree, agree_u]
    kept = []
    for k in np.argsort(-both):
        far = np.where(score[:, k] > np.percentile(score[:, k], 98.5))[0]
        n, big = len(np.unique(R[far])), np.unique(R[far], return_counts=True)[1].max() / len(far)
        near = max([(abs(dirs[k] @ dirs[q]), name[q]) for q in kept], default=(0, ""))
        if both[k] < 0.7 or n < 6 or big > 0.4 or near[0] > 0.7:
            continue
        kept.append(k)
        tail = (score[:, k] ** 4).mean() / (score[:, k] ** 2).mean() ** 2 - 3
        print(f"\n#{len(kept) - 1} ({name[k]}): halves agree {both[k]:.2f}, tail {tail:.1f}; top 1.5% are from {n} recordings, the largest {big:.0%}; closest other {near[1]} {near[0]:.2f}")
        tell(score[:, k], far)
    at = np.percentile(score[:, kept], (50, 90, 95, 97, 98.5, 99.5), axis=0).T
    allS = allP / sd @ dirs[kept].T
    print(f"\n{len(kept)} candidates; a moment beyond the 97th percentile of at least one: {(score[:, kept] > at[:, 3]).any(1).mean():.0%}, of two or more: {((score[:, kept] > at[:, 3]).sum(1) > 1).mean():.0%}")
    np.savez(f"{lib.CACHE}/more.npz", mean=mean, axes=axes, share=share, sd=sd, dirs=dirs[kept], at=at, agree=both[kept], name=np.array(name)[kept], scores=allS.astype(np.float32))


if __name__ == "__main__":
    main()
