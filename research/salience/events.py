"""When things start in a recording, to a few milliseconds, and quick levels.

The features are read 25 times a second and the models look at longer pieces, which
is too slow for what must move with the sound. So a start is found in the spectrogram
(100 a second) and then timed in the waveform, filtered to the frequencies that
start there.

  python events.py test       the error for tones with known starts
"""

import sys

import numpy as np
from scipy.signal import butter, sosfiltfilt

import maps
from maps import lib

BANDS = ((100, 500), (500, 2000), (2000, 6000), (6000, 15000))


def rise(L):
    """How much each band is over its highest level 20 to 40 ms before, in dB, where
    it is also clearly over its background. The rows around it count too, so that a
    glide is not a start."""
    before = np.stack([np.roll(L, k, 1) for k in (2, 3, 4)]).max(0)
    before = np.maximum.reduce([np.roll(before, 1, 0), before, np.roll(before, -1, 0)])
    # The background is what the band is under for a third of the 3 s around, and how
    # far noise goes over it is measured in the same place.
    n = L.shape[1]
    at = np.arange(0, n, 25)
    cut = [np.quantile(L[:, max(0, a - 150) : a + 150], (0.1, 0.35), axis=1) for a in at]
    low, mid = (np.stack([[np.interp(np.arange(n), at, [c[q][r] for c in cut]) for r in range(len(L))]])[0] for q in (0, 1))
    over = L - mid - np.clip(2.2 * (mid - low), 3, 9)
    d = np.clip(L - before, 0, 20) * np.clip(over / 6, 0, 1)
    d[:, :5] = 0
    return d


# A low row is narrower than a bin of the FFT, so several rows say the same thing.
WIDE = np.clip(np.gradient(maps.HZ) / (lib.RATE / maps.NFFT), 0.12, 1)


def when(x, t, hz):
    """The moment near t (s) at which the sound around hz starts."""
    lo, hi = max(60, hz / 1.5), min(15500, hz * 1.5)
    a, b = max(0, int((t - 0.12) * lib.RATE)), min(len(x), int((t + 0.1) * lib.RATE))
    e = np.abs(sosfiltfilt(butter(2, [lo, hi], "bandpass", fs=lib.RATE, output="sos"), x[a:b]))
    n = max(int(0.003 * lib.RATE), int(1.2 * lib.RATE / hz))
    e = np.sqrt(np.convolve(e**2, np.ones(n) / n, "same"))
    top = e[int(0.06 * lib.RATE) :].argmax() + int(0.06 * lib.RATE)
    low = e[: top + 1][max(0, top - int(0.07 * lib.RATE)) :].min()
    under = np.where(e[: top + 1] < low + 0.3 * (e[top] - low))[0]
    return (a + (under[-1] if len(under) else top)) / lib.RATE


def starts(x, L, share, gap=0.05):
    """[time in s, strength 0 to 1, place 0 to 1, how tonal 0 to 1] of each start,
    with `share` [96, columns] as how much each cell counts."""
    d = rise(L) * share
    # As much as 3 rows that rise by 10 dB, for a full one 20 dB.
    f = np.sort(np.clip(d - 3, 0, 20) * WIDE[:, None], 0)[-12:].sum(0) / 30
    n = maps.FPS // 4
    around = np.stack([np.roll(f, k) for k in range(-n, n + 1, 2)])
    need = np.maximum(0.3, 0.3 * np.quantile(around, 0.9, axis=0))
    full = max(1.0, np.quantile(f[f > need], 0.9)) if (f > need).any() else 1
    out = []
    for t in range(4, len(f) - 4):
        if f[t] < need[t] or f[t] < f[max(0, t - 3) : t + 4].max():
            continue
        col = d[:, t]
        r = int(col.argmax())
        at = when(x, (t + 2) / maps.FPS, maps.HZ[r])
        if out and at - out[-1][0] < gap:
            if f[t] / full > out[-1][1]:
                out[-1][1] = float(min(1, f[t] / full))
            continue
        p = 10 ** (L[:, min(t + 3, L.shape[1] - 1)] / 10) * share[:, t]
        tonal = np.clip((p.max() / (np.sort(p)[-24:].mean() + 1e-12) - 3) / 9, 0, 1)
        out.append([at, float(min(1, f[t] / full)), float((np.arange(96) * col**2).sum() / (col**2).sum() / 95), float(tonal)])
    return out


def bands(x, L):
    return [starts(x, L, np.repeat(((maps.HZ >= lo) & (maps.HZ < hi))[:, None], L.shape[1], 1).astype(float)) for lo, hi in BANDS]


def owners(E, share, there):
    """The starts of all bands, given to the source with the most of the sound at
    their frequency just after them. `share` [sources, 96, columns], `there` [sources,
    columns]. A start that no source has is left out."""
    out = [[] for _ in share]
    if not len(share):
        return out
    for e in sorted(e for b in E for e in b):
        c, r = min(share.shape[2] - 1, int(e[0] * maps.FPS) + 3), int(e[2] * 95)
        v = share[:, max(0, r - 3) : r + 4, c].mean(1) * there[:, c]
        i = int(v.argmax())
        if v[i] < 0.05:
            continue
        if out[i] and e[0] - out[i][-1][0] < 0.04:
            if e[1] > out[i][-1][1]:
                out[i][-1] = [out[i][-1][0], *e[1:]]
        else:
            out[i].append(list(e))
    return out


def test():
    rng = np.random.default_rng(6)
    for name, tilt in (("white", 0), ("brown", 1)):  # nothing starts in steady noise
        X = np.fft.rfft(rng.standard_normal(60 * lib.RATE))
        x = np.fft.irfft(X / np.maximum(1, np.arange(len(X)) / 60 / 60) ** tilt)
        E = bands(x / x.std() * 0.05, maps.spectrum(x / x.std() * 0.05))
        print(f"60 s of steady {name} noise: {[len(e) for e in E]} starts in the 4 bands")
    for snr in (30, 15, 6):
        x, true = rng.standard_normal(40 * lib.RATE) * 0.01, []
        t = 0.6
        while t < 39:
            hz, n = 2 ** rng.uniform(8.5, 13.3), int(rng.uniform(0.05, 0.25) * lib.RATE)
            i = int(t * lib.RATE)
            w = np.minimum(1, np.arange(n) / (0.003 * lib.RATE)) * np.exp(-np.arange(n) / n * 2)
            # The noise in the third of an octave around it has 0.23 hz / 16000 of the power.
            x[i : i + n] += np.sin(2 * np.pi * hz * np.arange(n) / lib.RATE) * w * 0.01 * 1.41 * (0.23 * hz / 16000) ** 0.5 * 10 ** (snr / 20)
            true.append(t)
            t += rng.uniform(0.25, 0.7)
        L = maps.spectrum(x)
        got = np.array([s[0] for s in starts(x, L, np.ones_like(L))])
        if not len(got):
            print(f"{snr:3d} dB over the noise: none of {len(true)} found")
            continue
        near = [got[np.abs(got - q).argmin()] - q for q in true]
        ok = [1000 * e for e in near if abs(e) < 0.05]
        false = sum(np.abs(np.array(true) - g).min() > 0.05 for g in got)
        print(f"{snr:3d} dB over the noise: {len(ok)} of {len(true)} found, {false} false, error median {np.median(ok):+.1f} ms, 90% within {np.quantile(np.abs(ok), 0.9):.1f} ms")


if __name__ == "__main__":
    test()
