"""Plain measurements of a sound, 25 a second, to compare the models' layers with.

  python layers_sound.py test     what they give for sounds whose answer is known

`measure(x)` gives {name: [n]}. They look at the sound around a moment (0.5 to 4 s of it),
and none of them uses a model. The top of each block says what it is.
"""

import sys

import layers_lib as ll  # first: it keeps numpy to one thread
import numpy as np
from scipy.ndimage import gaussian_filter, gaussian_filter1d
from scipy.signal import butter, sosfilt

from layers_lib import FPS, RATE, maps

HZ = maps.HZ
OCT = np.log2(maps.HIGH / maps.LOW) / maps.ROWS  # octaves in a row
CUT = ((100, 400), (400, 1000), (1000, 2500), (2500, 6000), (6000, 14000))
NAMES = ["slide", "gliding", "vibrato", "vib_rate", "tremble", "trem_rate", "rough", "tail", "density", "regular", "period", "build", "drop", "bright", "brighter", "wider", "end", "again", "surprise"]


def windows(a, before, after):
    """[..., T] -> [..., T, before + after]: the values around each moment."""
    p = np.pad(a, [(0, 0)] * (a.ndim - 1) + [(before, after - 1)], mode="reflect" if a.shape[-1] > before + after else "edge")
    return np.lib.stride_tricks.sliding_window_view(p, before + after, axis=-1)


def slides(L, over):
    """Direction in which the lines of the spectrogram go, octaves a second, from how the
    level changes along both axes around each cell: [rows, T], and how clear it is (0 to 1).
    Rising is above 0. A steady tone or a click has 0."""
    S = np.clip(L, L.max(0, keepdims=True) - 40, None)
    S = gaussian_filter(S, (0.8, 1.0))
    ft, ff = np.gradient(S, axis=1) * 100 / 20, np.gradient(S, axis=0) / OCT / 20
    # Times are weighed as if 10 octaves a second were 45 degrees.
    k = 1 / 10
    a, b, c = ((k * ft) ** 2, k * ft * ff, ff**2)
    a, b, c = (gaussian_filter(q, (1.5, 3)) for q in (a, b, c))
    # The direction along which the level stays the same: v = -(tf) / (ff), if ff is the larger.
    root = np.sqrt((a - c) ** 2 + 4 * b**2)
    clear = root / (a + c + 0.05)
    angle = 0.5 * np.arctan2(-2 * b, c - a)  # 0 for a level line, 45 degrees for 10 octaves a second
    v = np.tan(np.clip(angle, -1.4, 1.4)) / k
    # Steeper than 40 octaves a second is a click.
    v = np.where(np.abs(v) > 40, 0, v)
    return v, clear * over


def bands_of(x, rate=1000):
    """Power envelopes [5 bands, T] at 1000 a second."""
    out = []
    for lo, hi in CUT:
        e = sosfilt(butter(3, [lo, hi], "bandpass", fs=RATE, output="sos"), x) ** 2
        n = RATE // rate
        out.append(e[: len(e) // n * n].reshape(-1, n).mean(1))
    return np.stack(out)


def share(E, lo, hi, long, n, low=1.0):
    """How deep each band's loudness goes up and down between lo and hi times a second, in
    windows of `long` s: [bands, n] (1: all the way), and the strongest rate."""
    w = int(long * 1000)
    e = np.pad(np.sqrt(E), ((0, 0), (w // 2, w)), mode="reflect")
    at = ((np.arange(n) + 0.5) / FPS * 1000).astype(int)
    h = np.hanning(w)
    f = np.fft.rfftfreq(2 * w, 1e-3)
    ok = (f >= lo) & (f <= hi)
    deep, rate = np.zeros((len(E), n)), np.zeros((len(E), n))
    for a in range(0, n, 256):
        i = at[a : a + 256, None] + np.arange(w)[None]
        g = e[:, i]
        m = g.mean(-1, keepdims=True) + 1e-7
        P = np.abs(np.fft.rfft((g / m - 1) * h, 2 * w, axis=-1)) ** 2 / (h**2).sum() / w
        q = P[..., ok]
        deep[:, a : a + 256] = np.sqrt(2 * q.sum(-1))
        rate[:, a : a + 256] = f[ok][q.argmax(-1)]
    return deep, rate


def measure(x, L=None):
    x = np.asarray(x, np.float64)
    L = maps.spectrum(x) if L is None else L
    n = int(len(x) / RATE * FPS)
    T = L.shape[1]
    P = 10 ** (L / 10)
    at = np.clip(((np.arange(n) + 0.5) / FPS * 100).astype(int), 0, T - 1)
    out = {}
    base = np.quantile(L, 0.1, axis=1, keepdims=True)
    over = np.clip((L - base - 4) / 12, 0, 1)
    # How much each cell counts: louder ones more.
    W = over * 10 ** (np.clip(L - L.max(0, keepdims=True), -40, 0) / 20)
    # ---- slides ----
    v, w = slides(L, W)
    clear = np.clip(w / (W + 1e-9), 0, 1)
    total = gaussian_filter1d(W.sum(0), 4) + 0.3
    s = gaussian_filter1d((np.clip(v, -20, 20) * w).sum(0), 4) / total
    out["slide"] = s[at]
    out["gliding"] = (gaussian_filter1d((np.minimum(np.abs(v), 20) * w * clear**2).sum(0), 4) / total)[at]
    # ---- vibrato: the strongest frequency goes up and down 3.5 to 9 times a second ----
    k = 2048
    fr = np.pad(x, (k // 2, k))[np.arange(T)[:, None] * (RATE // 100) + np.arange(k)[None]] * np.hanning(k)
    F = np.abs(np.fft.rfft(fr, axis=1)) + 1e-9
    lo, hi = int(150 * k / RATE), int(9000 * k / RATE)
    i = F[:, lo:hi].argmax(1) + lo
    r = np.arange(T)
    u, m, d = (np.log(F[r, i + j]) for j in (-1, 0, 1))
    f = 12 * np.log2((i + 0.5 * (u - d) / np.minimum(u - 2 * m + d, -1e-6)) * RATE / k)
    g = windows(f, 40, 40)[at]
    jump = (np.abs(np.diff(g, axis=1)) > 1.2).any(1)
    t = np.arange(80) - 39.5
    m = g - g.mean(1, keepdims=True)
    m = m - (m * t).sum(1, keepdims=True) / (t**2).sum() * t
    M = np.abs(np.fft.rfft(m * np.hanning(80), 400, axis=1)) ** 2
    q = np.fft.rfftfreq(400, 0.01)
    ok = (q >= 3.5) & (q <= 9)
    part = M[:, ok].sum(1) / (M.sum(1) + 1e-9)
    out["vibrato"] = np.where(jump, 0, np.clip((part - 0.4) / 0.4, 0, 1) * np.clip(m.std(1) * 1.4 / 0.3, 0, 1))
    out["vib_rate"] = np.log2(q[ok][M[:, ok].argmax(1)])
    # ---- loudness that trembles (3 to 14 a second) and roughness (30 to 150 a second) ----
    E = bands_of(x)
    loud = maps_mean(E, n)
    q = loud / (loud.sum(0) + 1e-12)
    for name, lo, hi, long in (("tremble", 3, 14, 1.0), ("rough", 30, 150, 0.2)):
        deep, rate = share(E, lo, hi, long, n)
        out[name] = (deep * q).sum(0)
        if name == "tremble":
            out["trem_rate"] = np.log2(np.maximum(rate[q.argmax(0), np.arange(n)], 1))
    # ---- tail: how slowly the sound fades where it fades, s for 60 dB, in the 3 s around ----
    B = 10 * np.log10(gaussian_filter1d(P.reshape(12, 8, T).mean(1), 1.5, axis=1) + 1e-9)
    d = np.stack([(B[:, 6:] - B[:, :-6])]).squeeze(0) / 0.06  # dB a second over 60 ms
    d = np.pad(d, ((0, 0), (3, 3)), mode="edge")
    floor = np.quantile(B, 0.1, axis=1, keepdims=True)
    fall = np.where((d < -8) & (B > floor + 8) & (B > B.max() - 45), -d, np.nan)
    tail = np.full(T, np.nan)
    for t in range(0, T, 10):
        z = fall[:, max(0, t - 150) : t + 150]
        z = z[~np.isnan(z)]
        tail[t : t + 10] = np.log2(60 / np.quantile(z, 0.4)) if len(z) > 30 else np.nan
    ok = ~np.isnan(tail)
    tail = np.interp(np.arange(T), np.flatnonzero(ok), tail[ok]) if ok.any() else np.zeros(T)
    out["tail"] = tail[at]
    # ---- starts: how many in a second, and how regular (the last and next 2 s) ----
    r = np.zeros_like(L)
    r[:, 3:] = np.clip(L[:, 3:] - L[:, :-3] - 3, 0, 20)
    on = (r * over).mean(0)
    pk = (on > np.roll(on, 1)) & (on >= np.roll(on, -1)) & (on > max(0.5, 0.25 * np.quantile(on, 0.98)))
    pk &= on >= np.stack([np.roll(on, k) for k in range(-5, 6)]).max(0)
    out["density"] = gaussian_filter1d(pk.astype(float), 60, mode="reflect")[at] * 100
    o = gaussian_filter1d(np.sqrt(on), 1.5)
    g = windows(o, 200, 200)[at[::5]]
    m = g - g.mean(1, keepdims=True)
    ac = np.fft.irfft(np.abs(np.fft.rfft(m, 800, axis=1)) ** 2, axis=1)[:, :400]
    ac = ac / (ac[:, :1] + 1e-6) * 400 / (400 - np.arange(400))
    z = ac[:, 12:220]
    top = (z[:, 1:-1] > z[:, :-2]) & (z[:, 1:-1] >= z[:, 2:])
    z = np.where(top, z[:, 1:-1], 0)
    best = z.max(1)
    first = (z > 0.85 * best[:, None]).argmax(1) + 13  # the shortest of about equal ones
    few = np.clip(gaussian_filter1d(pk.astype(float), 60, mode="reflect")[at[::5]] * 100 - 0.4, 0, 1)
    out["regular"], out["period"] = np.repeat(np.clip(best, 0, 1) * few, 5)[:n], np.repeat(np.log2(first / 100), 5)[:n]
    # ---- over seconds: louder or softer (dB a second over 4 s), and a sudden drop ----
    lv = 10 * np.log10(P.sum(0) + 1e-9)
    sm = gaussian_filter1d(lv, 20)
    g = windows(sm, 200, 200)[at]
    t = (np.arange(400) - 199.5) / 100
    out["build"] = (g * t).sum(1) / (t**2).sum()
    past = windows(sm, 200, 1)[at][:, :200].mean(1)
    out["drop"] = past - gaussian_filter1d(lv, 8)[at]
    # ---- brightness and width, and how they change within 1 s ----
    F = P * over + 1e-9
    o = np.log2(HZ / 1000)[:, None]
    c = (F * o).sum(0) / F.sum(0)
    sp = np.sqrt((F * (o - c) ** 2).sum(0) / F.sum(0))
    out["bright"] = gaussian_filter1d(c, 4)[at]
    ch = lambda a: (gaussian_filter1d(np.roll(a, -30), 15) - gaussian_filter1d(np.roll(a, 30), 15))[at]
    out["brighter"], out["wider"] = ch(c), ch(sp)
    # ---- sudden ends: as starts, the other way round ----
    r = np.zeros_like(L)
    r[:, :-4] = np.clip(L[:, :-4] - L[:, 4:] - 4, 0, 20)
    out["end"] = (r * over).mean(0)[at]
    # ---- the last 0.5 s is like an earlier 0.5 s of the last 6 s, whatever its loudness ----
    D = (L * 1.0)[:, : T // 10 * 10].reshape(96, -1, 10).mean(2)
    D = np.clip(D - base - 4, 0, 30)
    D = D[: 96 // 2 * 2].reshape(48, 2, -1).mean(1)
    K = D.shape[1]
    pa = np.stack([np.concatenate([np.zeros(48 * max(0, 4 - t)), D[:, max(0, t - 4) : t + 1].T.ravel()]) for t in range(K)])
    pa -= pa.mean(1, keepdims=True)
    pa /= np.linalg.norm(pa, axis=1, keepdims=True) + 1e-3
    C = pa @ pa.T
    rep = np.array([C[t, max(0, t - 60) : max(1, t - 5)].max() if t > 5 else 0 for t in range(K)])
    out["again"] = np.interp(at, np.arange(K) * 10 + 5, rep)
    out["surprise"] = np.clip(maps.follow(L, 1.0, 3.0, 0.01), 0, 6).mean(0)[at]
    return {k: np.nan_to_num(out[k]).astype(np.float32) for k in NAMES}


def modulations(x):
    """What is usually read for the echo of a room without a model, over the whole of x (3 s):
    how strong each of 8 speeds of loudness change is in 5 bands (as in SRMR, the measure of
    echo in speech), and how fast the level falls where it falls. 60 values."""
    E = np.sqrt(bands_of(np.asarray(x, np.float64))) + 1e-7
    T = E.shape[1]
    w = 256
    at = np.arange(0, T - w + 1, 64)
    g = E[:, at[:, None] + np.arange(w)[None]]
    P = np.abs(np.fft.rfft((g - g.mean(-1, keepdims=True)) * np.hanning(w), 1024, axis=-1)) ** 2
    f = np.fft.rfftfreq(1024, 1e-3)
    e = 4 * 2 ** (np.arange(9) * 5.2 / 8)
    M = np.stack([P[..., (f >= a) & (f < b)].sum(-1).mean(-1) for a, b in zip(e, e[1:])], -1)
    M = np.log(M / (M.sum(-1, keepdims=True) + 1e-12) + 1e-5)
    B = 20 * np.log10(gaussian_filter1d(E, 12, axis=1))
    d = (B[:, 60:] - B[:, :-60]) / 0.06
    low = np.quantile(B, 0.1, axis=1, keepdims=True)
    out = []
    for r, (v, b) in enumerate(zip(d, B[:, 30:-30])):
        z = -v[(v < -6) & (b > low[r] + 6)]
        out += list(np.log2(np.quantile(z, (0.2, 0.4, 0.6, 0.8)) if len(z) > 40 else np.full(4, 6.0)))
    return np.concatenate([M.ravel(), out]).astype(np.float32)


def maps_mean(E, n):
    e = (np.arange(n + 1) / FPS * 1000).astype(int)
    c = np.concatenate([np.zeros((len(E), 1)), np.cumsum(E, 1)], 1)
    e = np.minimum(e, E.shape[1])
    return (c[:, e[1:]] - c[:, e[:-1]]) / np.maximum(1, e[1:] - e[:-1])


def test():
    rng = np.random.default_rng(1)
    n = 6 * RATE
    t = np.arange(n) / RATE
    back = rng.standard_normal(n) * 0.002
    tone = lambda f, a=0.1: a * np.sin(2 * np.pi * np.cumsum(np.broadcast_to(f, n)) / RATE)
    env = np.clip(np.minimum(t % 1.0, 0.8 - t % 1.0) / 0.02, 0, 1)
    up = 800 * 2 ** (2 * (t % 1.0))

    def clicks(at, tail=0.002, amp=None):
        x = np.zeros(n)
        k = int(max(0.02, tail * 1.2) * RATE)
        for i, a in enumerate(at):
            j = int(a * RATE)
            z = rng.standard_normal(k) * np.exp(-6.9 * np.arange(k) / RATE / tail)
            x[j : j + k] += (z * 0.2 * (1 if amp is None else amp[i]))[: n - j]
        return x

    even = np.arange(0.2, 5.9, 0.25)
    S = {
        "level tone, 1 kHz": tone(1000) * env,
        "tone up 2 oct/s": tone(up) * env,
        "tone down 2 oct/s": tone(3200 / 2 ** (2 * (t % 1.0))) * env,
        "tone up 8 oct/s": tone(500 * 2 ** (8 * np.minimum(t % 1.0, 0.45))) * np.clip(np.minimum(t % 1, 0.4 - t % 1) / 0.01, 0, 1),
        "vibrato 6/s, half a semitone": tone(1000 * 2 ** (0.5 / 12 * np.sin(2 * np.pi * 6 * t))),
        "tremolo 6/s": tone(1000) * (0.55 + 0.45 * np.sin(2 * np.pi * 6 * t)),
        "rough, 70/s": tone(1000) * (0.55 + 0.45 * np.sin(2 * np.pi * 70 * t)),
        "clicks every 0.25 s": clicks(even),
        "as many clicks, uneven": clicks(np.sort(rng.uniform(0.1, 5.9, len(even)))),
        "clicks, tail 0.3 s": clicks(even[::3], 0.3),
        "clicks, tail 1 s": clicks(even[::3], 1.0),
        "noise, +4 dB a second": rng.standard_normal(n) * 0.003 * 10 ** (4 * t / 20),
        "steady noise": rng.standard_normal(n) * 0.02,
    }
    show = ["slide", "gliding", "vibrato", "vib_rate", "tremble", "trem_rate", "rough", "tail", "density", "regular", "period", "build", "again"]
    print(f"{'middle 3 s':32}" + "".join(f"{k:>10}" for k in show))
    for k, x in S.items():
        m = measure(x + back)
        print(f"{k:32}" + "".join(f"{2 ** np.median(m[q][38:112]) if q in ('vib_rate', 'trem_rate', 'tail', 'period') else m[q][38:112].mean():10.2f}" for q in show))


if __name__ == "__main__":
    if sys.argv[1:] == ["test"]:
        test()
