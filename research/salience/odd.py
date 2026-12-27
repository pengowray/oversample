"""Which map notices which kind of change: `python odd.py > odd.txt`.

A note repeats every 0.5 s over a real background, and one note is different. The
score is the share of the other notes that the map marks less than the different
one: 0.50 is guessing, 1.00 is always the most marked. "Missing" is a note left
out, measured where it would have been.
"""

import sys

import numpy as np

import maps
from maps import layers, lib

RNG = np.random.default_rng(int(sys.argv[1]) if len(sys.argv) > 1 else 6)
KINDS = ["higher", "other direction", "noise, same band", "pulsed", "longer", "louder by 6 dB", "missing", "no change"]
N, GAP = 18, 0.5


def note(kind, mid, wide, up, length):
    if kind == "longer":
        length *= 2
    if kind == "higher":
        mid *= 1.5
    if kind == "other direction":
        up = -up
    n = int(length * lib.RATE)
    t = np.arange(n) / lib.RATE
    f = mid * 2 ** (up * wide * (t / length - 0.5))
    z = np.sin(2 * np.pi * np.cumsum(f) / lib.RATE)
    if kind == "noise, same band":
        F = np.fft.rfft(RNG.standard_normal(n))
        fr = np.fft.rfftfreq(n, 1 / lib.RATE)
        F[(fr < mid * 2 ** (-wide / 2)) | (fr > mid * 2 ** (wide / 2))] = 0
        z = np.fft.irfft(F, n)
    if kind == "pulsed":
        z = z * (np.sin(2 * np.pi * 40 * t) > 0)
    e = np.minimum(1, np.minimum(t, length - t) / 0.008)
    z = z * e
    z /= np.sqrt((z**2).mean())
    return z * (2 if kind == "louder by 6 dB" else 0 if kind == "missing" else 1)


def main(each=60):
    s = layers.session()
    bg = layers.backgrounds(each * 2)
    got = {}
    for k in KINDS:
        for i in range(each):
            _, b = bg[(i * 2 + KINDS.index(k)) % len(bg)]
            x = np.resize(b, int((N * GAP + 2) * lib.RATE)).astype(np.float64)
            x /= np.sqrt((x**2).mean()) + 1e-9
            mid, wide, up, length = 2 ** RNG.uniform(10.5, 12.6), RNG.uniform(0.3, 1), RNG.choice([-1, 1]), RNG.uniform(0.08, 0.2)
            odd = RNG.integers(8, N - 1)
            amp = 10 ** (RNG.uniform(3, 12) / 20)
            for j in range(N):
                z = note(k if j == odd else "", mid, wide, up, length)
                p = int((1 + j * GAP) * lib.RATE)
                x[p : p + len(z)] += amp * z
            x = (x / np.abs(x).max() * 0.5).astype(np.float32)
            L, st = maps.spectrum(x), maps.stages(s, x)
            sur = maps.surprise(x, 1, L)
            nov, slow = maps.novelty(s, x, 1, st), maps.novelty(s, x, 4, st)
            m = {"loudness": L, "surprise": np.abs(sur), "2nd stage": nov["s2"], "4th stage": nov["s4"], "4th stage, 4 s": slow["s4"]}
            m["product"] = m["surprise"] * np.clip(nov["s4"], 0.5, 3)
            m["both"] = maps.both(L, sur, nov["s4"])
            for name, a in m.items():
                # The loudest 5% of each note's part of the map.
                v = []
                for j in range(5, N):
                    p = int((1 + j * GAP) * maps.FPS)
                    v.append(np.sort(a[:, p - 3 : p + 40].ravel())[-200:].mean())
                v = np.array(v)
                o = v[odd - 5]
                rest = np.delete(v, [odd - 5] + ([odd - 4] if odd + 1 < N else []))
                got.setdefault(name, {}).setdefault(k, []).append((rest < o).mean() + 0.5 * (rest == o).mean())
    print(f"{each} sequences of {N} notes for each kind of change\n")
    print(f"{'':18s}" + "".join(f"{k:>18s}" for k in KINDS))
    for name, r in got.items():
        print(f"{name:18s}" + "".join(f"{np.mean(r[k]):18.2f}" for k in KINDS))


if __name__ == "__main__":
    main()
