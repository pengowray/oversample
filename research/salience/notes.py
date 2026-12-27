"""The level of each semitone at 100 a second, and the notes that Basic Pitch hears,
for viewer/echoes.js.

  python notes.py     -> viewer/clips/<id>-notes.bin, viewer/clips/notes.js

Two windows are used for each octave, a long one that tells semitones apart and a short
one that has the right time, and the lower of the two levels is kept.
"""

import json

import numpy as np
from scipy.signal import resample_poly

import build
import features as F
from maps import CACHE, FPS, lib

LOW, KEYS = 24, 107  # C1 (33 Hz) and up, to 15 kHz: MIDI note numbers
RATE = lib.RATE


def level(x, n, f, width):
    """dB of each frequency in f, with a Hann window of n samples, at FPS."""
    hop, T = RATE // FPS, len(x) // (RATE // FPS)
    p = np.pad(x, (n // 2, n + hop))
    S = np.empty((len(f), T), np.float32)
    hz = np.fft.rfftfreq(n, 1 / RATE)
    # A semitone gets the largest bin in it, or the nearest when it has none.
    lo, hi = np.searchsorted(hz, f / width), np.searchsorted(hz, f * width)
    near = np.round(f * n / RATE).astype(int)
    for a in range(0, T, 512):
        i = np.arange(a, min(T, a + 512))
        w = np.abs(np.fft.rfft(p[i[:, None] * hop + np.arange(n)] * np.hanning(n), axis=1)) / n * 4
        for k in range(len(f)):
            S[k, i] = w[:, lo[k] : hi[k]].max(1) if hi[k] > lo[k] else w[:, near[k]]
    return 20 * np.log10(S + 1e-7)


def semitones(x):
    f = 440 * 2 ** ((np.arange(LOW, LOW + KEYS) - 69) / 12)
    out = np.empty((KEYS, len(x) // (RATE // FPS)), np.float32)
    for o in range(0, KEYS, 12):
        q = f[o : o + 12]
        long = min(8192, 2 ** int(np.ceil(np.log2(34 * RATE / q[0]))))
        short = max(512, min(2048, long // 4))
        a, b = level(x, max(1024, long), q, 2 ** (1 / 24)), level(x, short, q, 2 ** (1 / 24))
        out[o : o + 12] = np.minimum(a, b)
    # Over what is usual for this semitone, and not far under the loudest.
    base = np.percentile(out, 25, axis=1, keepdims=True)
    top = np.percentile(out.max(0), 99)
    over = np.clip((out - np.maximum(base, top - 60) - 5) / 28, 0, 1)
    loud = np.clip((out - (top - 48)) / 44, 0, 1)
    # A semitone beside a stronger one is the same tone.
    side = np.maximum(np.roll(out, 1, 0), np.roll(out, -1, 0))
    return over**0.7 * loud * np.clip(1 - (side - out) / 9, 0, 1)


def main():
    about = dict(low=LOW, keys=KEYS, recordings={})
    for k in build.CLIPS:
        d = np.load(f"{CACHE}/{k}.npz")
        x, a, b = d["x"], int(d["a"]), int(d["b"])
        S = semitones(x)[:, a:b]
        open(f"{build.OUT}/clips/{k}-notes.bin", "wb").write(np.round(np.clip(S, 0, 1) * 255).astype(np.uint8).tobytes())
        n, s, _ = F.small.notes(resample_poly(x, 22050 // 50, RATE // 50).astype(np.float32))
        f, notes = F.small.BP_FPS, []
        for t0, t1, p, v in F.small.note_list(n, s, onset=0.4, least=5):
            t0, t1 = t0 / f - a / FPS, t1 / f - a / FPS
            if t1 > 0 and t0 < (b - a) / FPS:
                notes.append([round(max(0, t0), 3), round(t1, 3), p, round(min(1, v), 2)])
        about["recordings"][k] = sorted(notes)
        print(k, S.shape, "semitones over a half:", (S > 0.5).sum(0).mean().round(2), "notes:", len(notes))
    open(f"{build.OUT}/clips/notes.js", "w").write("window.NOTES = " + json.dumps(about) + ";\n")


if __name__ == "__main__":
    main()
