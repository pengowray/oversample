import os, sys, numpy as np
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)) + "/..")
import lib
d, ax, rg = (np.load(f"{lib.CACHE}/{f}.npz") for f in ("dense", "axes", "regions"))
P = (d["v"].astype(np.float32) - ax["mean"]) @ ax["axes"].T; rec, kind, F = d["rec"], d["kind"], d["feat"].astype(np.float32)
rng = np.random.default_rng(2); use = np.concatenate([rng.choice(w, min(len(w), 1500), replace=False) for w in (np.where(kind == k)[0] for k in np.unique(kind))])
P, rec, F = P[use], rec[use], F[use]; n = len(use); R = lib.rank(F) / n - 0.5
D = ((P[:, None] - rg["centers"][None]) ** 2).sum(2); W = np.exp(-(D - D.min(1, keepdims=True)) / np.median(D.min(1))); W /= W.sum(1, keepdims=True)
_, ids = np.unique(rec, return_inverse=True); folds = rng.permutation(ids.max() + 1)[ids] % 5
i = {f: k for k, f in enumerate(lib.FEATURES)}
model = np.c_[W, P / P.std(0) * 0.2, W * (P[:, :1] / P.std(0)[0])]
shown = np.c_[model, R[:, [i["level"], i["loudest_over_floor"], i["peak_freq"], i["spread"], i["mod_fast"], i["flux"]]]]
within = lib.within(R, rec)
print(n, "moments; how much of each can be told from: the model's reading | that and what the drawing measures; share of its variation that is inside recordings")
names = dict(tonality="one line or noise", harmonic="regular harmonics", centroid="brightness", wobble="pitch wobble", duty="steady or gappy", mod_slow="beats, 2 to 8 a second", mod_mid="trill, 8 to 25 a second", mod_fast="roughness, 25 to 60 a second", flux="sudden rises", slope="rising or falling")
a = lib.ridge(model.astype(np.float32), R, folds, 1.0); b = lib.ridge(shown.astype(np.float32), R, folds, 1.0)
for k, v in names.items(): print(f"{v:30s} {a[i[k]]:5.2f} | {b[i[k]]:5.2f} ; {within[i[k]]:.2f}")
c = np.corrcoef(R[:, [i[k] for k in names]].T); L = list(names)
print("pairs that go together (over 0.5):", ", ".join(f"{L[x]}+{L[y]} {c[x, y]:.2f}" for x in range(len(L)) for y in range(x) if abs(c[x, y]) > 0.5))
