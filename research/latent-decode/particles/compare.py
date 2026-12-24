"""How much each voice measure depends on the subject, per 1/3 s, and how well one
measured without a subject stands in for it."""
import json, sys
import numpy as np, soundfile as sf
from scipy.stats import spearmanr
res = json.load(open("res.json")); N = [k for k in res[0] if k not in ("kind", "path", "wav")]
M = {"pitch": lambda f: np.log2(f["f0"]) if f["f0"] else None, "clean or noisy (HNR)": lambda f: f["hnr_db"], "voicing": lambda f: f["voicing"], "brightness": lambda f: np.log2(f["centroid_hz"]) if f["centroid_hz"] else None,
     "tilt": lambda f: f["tilt_db_per_octave"], "first formant": lambda f: np.log2(f["formants"][0][0]) if f["formants"] else None, "level": lambda f: f["level_db"]}
def third(frames, get, n=27):
    v = [[] for _ in range(n)]
    for f in frames:
        i = int(f["t"] * 3)
        if i < n:
            x = get(f)
            if x is not None: v[i].append(x)
    return np.array([np.median(x) if len(x) > 8 else np.nan for x in v])
T = {m: {n: np.concatenate([third(r[n]["frames"], g) for r in res]) for n in N} for m, g in M.items()}
kinds = np.repeat([r["kind"] for r in res], 27)
print("moments", len(kinds)); print(f"{'measure':24s} rank corr. between subjects: median, least | moments with a value: fewest and most over subjects")
for m in M:
    c, sh = [], [np.isfinite(T[m][n]).mean() for n in N]
    for i, a in enumerate(N):
        for b in N[i + 1:]:
            ok = np.isfinite(T[m][a]) & np.isfinite(T[m][b])
            if ok.sum() > 25: c.append(spearmanr(T[m][a][ok], T[m][b][ok])[0])
    print(f"{m:24s} {np.median(c):5.2f} {min(c):5.2f}  | {min(sh):.0%} {max(sh):.0%}")
ok = lambda a, b: np.isfinite(a) & np.isfinite(b)
P = T["pitch"]; 
for a, b in (("Adult", "Medium mammal"), ("Adult", "Bird"), ("Adult", "Child"), ("Adult", "Large mammal")):
    k = ok(P[a], P[b]); print("pitch", a, "and", b, f"within a semitone in {np.mean(abs(P[a][k]-P[b][k]) < 1/12):.0%} of {k.sum()} moments")

# Without a subject: 32 ms windows every 10 ms, as the drawing has them.
def free(x, sr):
    L = int(0.032 * sr) // 2 * 2; H = int(sr / 100); w = np.hanning(L); n = 8192 if L > 2048 else 4096
    k = (len(x) - L) // H; F = np.stack([x[i * H:i * H + L] for i in range(k)]); F = (F - F.mean(1, keepdims=True)) * w
    X = np.abs(np.fft.rfft(F, n)) ** 2; f = np.fft.rfftfreq(n, 1 / sr); lo, hi = int(sr / 4000), int(sr / 90)
    X[:, f < 90] = 0
    ac = np.fft.irfft(X)[:, :hi + 1]; own = np.fft.irfft(np.abs(np.fft.rfft(w, n)) ** 2)[:hi + 1]; own = own / own[0]
    r = (ac / np.maximum(ac[:, :1], 1e-20)) / own; r = r[:, lo:]
    # past the first dip, so that a slow wave is not its own repeat
    neg = np.maximum.accumulate(r < 0.3, axis=1) | False
    r = np.where(neg, r, 0).max(1).clip(0, 0.9999)
    hnr = 10 * np.log10(np.maximum(r, 1e-3) / (1 - r))
    b = (f >= 100) & (f < 15000); Q = X[:, b]; g = f[b]; oct_ = np.log2(g)
    cen = (Q * oct_).sum(1) / np.maximum(Q.sum(1), 1e-20)
    e = np.arange(np.log2(100), np.log2(15000), 1 / 3); band = np.stack([10 * np.log10(Q[:, (oct_ >= a) & (oct_ < a + 1 / 3)].mean(1) + 1e-14) if ((oct_ >= a) & (oct_ < a + 1/3)).any() else np.full(k, np.nan) for a in e], 1)
    y = band - band.mean(1, keepdims=True); z = (e - e.mean()); tilt = (y * z).sum(1) / (z ** 2).sum()
    lev = 10 * np.log10(X.sum(1) / n / (w ** 2).sum() * 2 + 1e-14)
    t = np.arange(k) * H / sr + 0.016
    return t, hnr, cen, tilt, lev
FR = {m: [] for m in ("clean or noisy (HNR)", "brightness", "tilt", "level")}
for r in res:
    x, sr = sf.read(r["wav"]); t, *v = free(x, sr); i = (t * 3).astype(int)
    for m, a in zip(FR, v): FR[m] += [np.median(a[i == j]) if (i == j).sum() > 8 else np.nan for j in range(27)]
print("\nwithout a subject against the Voice tab's under the subject that finds most: rank correlation (moments)")
for m in FR:
    a = np.array(FR[m]); o = []
    for n in N: k = ok(a, T[m][n]); o.append(f"{n} {spearmanr(a[k], T[m][n][k])[0]:.2f} ({k.sum()})")
    print(f"{m:22s}", "; ".join(o))
a = np.array(FR["clean or noisy (HNR)"]); print("voicing against free HNR:", *[f"{n} {spearmanr(a[k := ok(a, T['voicing'][n])], T['voicing'][n][k])[0]:.2f}" for n in N])
np.savez("free.npz", kinds=kinds, **{k.split()[0]: np.array(v) for k, v in FR.items()})
