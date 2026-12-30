"""What changes inside real recordings in the layers of the models and can't be worked out
from what the Garden has.

  python layers_novel.py read     what the Garden has, the plain measurements and the layers
                                  of all recordings, 5 times a second -> CACHE/layers/moments.npz
  python layers_novel.py          the tables

Everything is compared inside a recording: each recording's own mean is taken away first.
Scores are for recordings that were left out (5 parts).
"""

import sys
from concurrent.futures import ProcessPoolExecutor
from multiprocessing import get_context

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np

from layers_lib import FPS, KEYS, NAMES, OUT

FILE = f"{OUT}/moments.npz"
EVERY = 5


def one(i):
    import layers_sound as snd

    x, r = ll.load(i)
    n = int(len(x) / ll.RATE * FPS)
    at = np.arange(12, n - 12, EVERY)
    g = ll.garden(x, r, n)
    out = {"G": np.concatenate([ll.smooth(g, s)[:, at] for s in (0.04, 0.36, 1.2)]).T, "D": np.stack([v[at] for v in snd.measure(x).values()], 1), "t": at / FPS}
    for k in KEYS:
        a, fps = r[k]
        # The last layer has 1280 values, so its bands are joined.
        a = a.mean(1, keepdims=True) if k == "grid" else a
        out[k] = ll.smooth(ll.at_fps(a.reshape(-1, a.shape[-1]), fps, n), 0.2)[:, at].T
    return {k: v.astype(np.float16) for k, v in out.items()}


def read():
    meta = np.load(f"{OUT}/real.npy")
    with ProcessPoolExecutor(4, mp_context=get_context("spawn")) as ex:
        R = list(ex.map(one, meta[:, 0]))
    rec = np.repeat(np.arange(len(R)), [len(r["t"]) for r in R])
    np.savez(FILE, rec=rec, **{k: np.concatenate([r[k] for r in R]) for k in R[0]})
    print(len(rec), "moments of", len(R), "recordings")


def inside(a, rec):
    """Without each recording's mean."""
    n = np.bincount(rec)
    m = np.stack([np.bincount(rec, a[:, j]) / n for j in range(a.shape[1])], 1)
    return a - m[rec]


class Data:
    def __init__(self):
        import torch

        self.torch = torch
        d = np.load(FILE)
        meta = np.load(f"{OUT}/real.npy")
        self.d, self.rec, self.t = d, d["rec"], d["t"].astype(np.float32)
        self.ids, self.kinds = meta[:, 0], meta[:, 2]
        u, g = np.unique(meta[:, 1], return_inverse=True)
        self.fold = np.random.default_rng(5).integers(0, 5, len(u))[g][self.rec]
        self.half = np.random.default_rng(6).integers(0, 2, len(u))[g][self.rec]
        # Every recording counts the same.
        self.w = 1 / np.bincount(self.rec)[self.rec]

    def layer(self, k, dims=160):
        """The layer without each recording's mean, as its main directions (whole variance 1)."""
        torch = self.torch
        a = inside(self.d[k].astype(np.float32), self.rec)
        s = a.std(0) + 1e-4
        a = torch.as_tensor(a / s, device="cuda", dtype=torch.float32)
        w = torch.as_tensor(self.w, device="cuda", dtype=torch.float32)[:, None]
        C = (a * w).T @ a / w.sum()
        e, V = torch.linalg.eigh(C)
        V = V[:, -dims:].flip(1)
        self.last = s, V.cpu().numpy()
        return (a @ V / C.diagonal().sum().sqrt()).cpu().numpy()

    def garden(self):
        a = self.d["G"].astype(np.float32)
        b = inside(a, self.rec)
        # The value itself matters too, for a reading that isn't linear.
        return b / (b.std(0) + 1e-3), a / (a.std(0) + 1e-3)

    def ridge(self, X, Y, lam=(0.01, 0.1, 1.0)):
        """Held-out answers, [moments, values]."""
        torch = self.torch
        X, Y = (torch.as_tensor(q, device="cuda", dtype=torch.float32) for q in (X, Y))
        w = torch.as_tensor(self.w, device="cuda", dtype=torch.float32)[:, None]
        best, top = None, -1e9
        for l in lam:
            P = torch.zeros_like(Y)
            for f in range(5):
                tr = torch.as_tensor(np.where(self.fold != f)[0], device="cuda")
                te = torch.as_tensor(np.where(self.fold == f)[0], device="cuda")
                A = X[tr]
                K = (A * w[tr]).T @ A / w[tr].sum()
                b = (A * w[tr]).T @ Y[tr] / w[tr].sum()
                P[te] = X[te] @ torch.linalg.solve(K + l * torch.eye(len(K), device="cuda") * K.diagonal().mean(), b)
            s = -((Y - P) ** 2 * w).sum().item()
            if s > top:
                best, top = P, s
        return best.cpu().numpy()

    def mlp(self, X, Y, steps=1500):
        """The same with a small network of two hidden layers."""
        torch = self.torch
        X, Y = (torch.as_tensor(q, device="cuda", dtype=torch.float32) for q in (X, Y))
        sd = Y.std(0) + 1e-6
        P = torch.zeros_like(Y)
        for f in range(5):
            torch.manual_seed(f)
            tr = torch.as_tensor(np.where(self.fold != f)[0], device="cuda")
            te = torch.as_tensor(np.where(self.fold == f)[0], device="cuda")
            net = torch.nn.Sequential(torch.nn.Linear(X.shape[1], 256), torch.nn.GELU(), torch.nn.Dropout(0.3), torch.nn.Linear(256, 256), torch.nn.GELU(), torch.nn.Dropout(0.3), torch.nn.Linear(256, Y.shape[1])).cuda()
            o = torch.optim.AdamW(net.parameters(), 1e-3, weight_decay=0.05)
            s = torch.optim.lr_scheduler.OneCycleLR(o, 2e-3, total_steps=steps)
            for _ in range(steps):
                i = tr[torch.randint(len(tr), (512,), device="cuda")]
                loss = ((net(X[i]) - Y[i] / sd) ** 2).mean()
                o.zero_grad()
                loss.backward()
                o.step()
                s.step()
            net.eval()
            with torch.no_grad():
                P[te] = net(X[te]) * sd
        return inside(P.cpu().numpy(), self.rec)

    def r2(self, Y, P):
        w = self.w[:, None]
        return 1 - (w * (Y - P) ** 2).sum(0) / (w * Y**2).sum(0)


def tables():
    import layers_sound as snd

    q = Data()
    g, whole = q.garden()
    both = np.concatenate([g, whole], 1)
    print(len(q.rec), "moments of", len(q.ids), "recordings\n")
    print("A. How much of what changes inside a recording follows from what the Garden has (R2)")
    print(f"{'':20}{'linear':>8}{'network':>9}   main directions, network")
    X, left = {}, {}
    for k, name in zip(KEYS, NAMES):
        X[k] = q.layer(k)
        a, b = q.ridge(g, X[k]), q.mlp(both, X[k])
        w = q.w[:, None]
        whole_r2 = lambda P: 1 - (w * (X[k] - P) ** 2).sum() / (w * X[k] ** 2).sum()
        left[k] = X[k] - b
        print(f"{name:20}{whole_r2(a):8.2f}{whole_r2(b):9.2f}   " + " ".join(f"{v:.2f}" for v in q.r2(X[k], b)[:10]), flush=True)
    D = inside(q.d["D"].astype(np.float32), q.rec)
    D /= D.std(0) + 1e-6
    print("\nB. The plain measurements in real recordings: R2 inside a recording")
    cols = ["garden", "network", *KEYS]
    R = [q.r2(D, q.ridge(g, D)), q.r2(D, q.mlp(both, D))]
    for k in KEYS:
        R.append(q.r2(D, q.ridge(X[k] / X[k].std(0), D)))
    print(f"{'':12}" + "".join(f"{c:>8}" for c in cols))
    for j, n in enumerate(snd.NAMES):
        print(f"{n:12}" + "".join(f"{max(-9.99, r[j]):8.2f}" for r in R))
    print("\nC. Main directions of what is left of a layer: share of the layer's change, how well the")
    print("direction comes back when found in the other half of the recordings (correlation), how long")
    print("it holds (s), and the plain measurements it goes with (correlation inside recordings)")
    keep = {}
    for k, name in zip(KEYS, NAMES):
        if k in ("s1", "m1", "w0", "bp", "w2", "w3"):
            continue
        L = left[k]
        parts = []
        for h in (None, 0, 1):
            ok = np.ones(len(L), bool) if h is None else q.half == h
            C = (L[ok] * q.w[ok, None]).T @ L[ok] / q.w[ok].sum()
            e, V = np.linalg.eigh(C)
            parts.append((V[:, ::-1][:, :6], e[::-1][:6] / e.sum()))
        z = L @ parts[0][0]
        a, b = L @ parts[1][0], L @ parts[2][0]
        cor = lambda p, r: np.abs(ll.lib.corr(p, r))
        total = (q.w[:, None] * X[k] ** 2).sum() / q.w.sum()
        c = ll.lib.corr(z, D)
        P = q.ridge(D, z)
        for i in range(5):
            # The same direction in both halves: how alike the best match of each is.
            m = min(cor(z[:, i : i + 1], a).max(), cor(z[:, i : i + 1], b).max())
            o = np.argsort(-np.abs(c[i]))[:4]
            lag = [np.corrcoef(z[:-n, i][q.rec[:-n] == q.rec[n:]], z[n:, i][q.rec[:-n] == q.rec[n:]])[0, 1] for n in range(1, 21)]
            hold = next((n / 5 for n, v in enumerate(lag, 1) if v < 0.37), 4.0)
            print(f"{name:16}{i + 1}  {z[:, i].var() / total:5.2f} {m:6.2f} {hold:5.1f}   R2 {q.r2(z[:, i : i + 1], P[:, i : i + 1])[0]:5.2f}   " + ", ".join(f"{snd.NAMES[j]} {c[i, j]:+.2f}" for j in o))
        keep[k] = z
    np.savez(f"{OUT}/left.npz", **keep)


if __name__ == "__main__":
    read() if sys.argv[1:] == ["read"] else tables()
