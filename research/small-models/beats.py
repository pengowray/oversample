"""Beat This! (small) on music whose beats are known, and on sounds without a beat.

  beats.py score     made/music: beats and first beats, with all the music around
                     them and with only the last seconds, as in live listening
  beats.py others    recordings of animals, weather and talking: how much of the
                     time it hears a beat there
"""

import glob
import json
import os
import sys

import numpy as np

import lib

NEAR = 0.07  # s, the usual tolerance


def f_score(found, true):
    left, ok = list(true), 0
    for a in found:
        c = [k for k, b in enumerate(left) if abs(a - b) <= NEAR]
        if c:
            left.pop(min(c, key=lambda k: abs(left[k] - a)))
            ok += 1
    return 2 * ok / max(1, len(found) + len(true))


def live(x, past, ahead, step=0.5):
    """Logits as a live view could have them: every `step` s the model runs on
    the last `past` s, and gives the moments from `ahead` + `step` to `ahead` s
    before the end."""
    n = int(len(x) / lib.BEAT_RATE * 50)
    b, d = np.full(n, -9.0), np.full(n, -9.0)
    for end in np.arange(step + ahead, n / 50 + step + ahead, step):
        a = max(0.0, end - past)
        w = x[int(a * lib.BEAT_RATE) : int(end * lib.BEAT_RATE)]
        w = np.pad(w, (0, max(0, int((end - a) * lib.BEAT_RATE) - len(w))))
        lb, ld = lib.beats(w)
        i0, i1 = round((end - ahead - step) * 50), round((end - ahead) * 50)
        o = round(a * 50)
        for t in range(max(0, i0), min(n, i1)):
            if t - o < len(lb):
                b[t], d[t] = lb[t - o], ld[t - o]
    return b, d


def score():
    ways = {"all of it": None, "last 10 s, 0.3 s late": (10, 0.3), "last 5 s, 0.3 s late": (5, 0.3), "last 10 s, 0.1 s late": (10, 0.1)}
    got = {w: [] for w in ways}
    names = sorted(f[:-5] for f in glob.glob(f"{lib.MADE}/music/*.json"))
    print("F of beats / first beats, within 70 ms. The first 5 s are left out.\n")
    print(f"{'piece':16}" + "".join(f"{w:>24}" for w in ways))
    for f in names:
        t = json.load(open(f + ".json"))
        x = lib.read(f + ".wav", lib.BEAT_RATE)
        end = t["beats"][-1] + 0.3
        cut = lambda a: np.array([v for v in a if 5 < v < end])
        line = f"{os.path.basename(f):16}"
        for w, how in ways.items():
            b, d = lib.beats(x) if how is None else live(x, *how)
            r = f_score(cut(lib.beat_times(b)), cut(t["beats"])), f_score(cut(lib.beat_times(d)), cut(t["firsts"]))
            got[w].append(r)
            line += f"{r[0]:18.2f} {r[1]:5.2f}"
        print(line, flush=True)
    print(f"{'mean':16}" + "".join(f"{np.mean([a for a, _ in g]):18.2f} {np.mean([b for _, b in g]):5.2f}" for g in got.values()))


def others():
    """Beats per second it marks, and how even they are (spread of the gaps over
    their median: 0 is a clock)."""
    X = lib.EXTRAS
    files = sorted(glob.glob(f"{X}/no-bats-collection-proprietary/music/*.wav")) + [f"{X}/sound-event-sounds/sounds/Fall Rain (Antti Luode).mp3"]
    print("MUSIC")
    show(files)
    pick = ["Cricket", "Bullfrog", "Pauraque", "Badger", "Grasshopper", "Bush-cricket", "Hexacentrus"]
    animals = [f for f in sorted(glob.glob(f"{X}/no-bat-sounds/sounds/*.wav")) if any(p in f for p in pick)][:14]
    print("ANIMALS")
    show(animals)
    print("OTHER SOUNDS")
    show([f for f in sorted(glob.glob(f"{X}/sound-event-sounds/sounds/*")) if "Fall Rain" not in f])


def show(files):
    for f in files:
        x = lib.read(f, lib.BEAT_RATE, 0, 30)
        if len(x) < 3 * lib.BEAT_RATE:
            continue
        b, d = lib.beats(x)
        t, dur = lib.beat_times(b), len(x) / lib.BEAT_RATE
        g = np.diff(t)
        even = np.std(g) / np.median(g) if len(g) > 3 else np.nan
        tempo = 60 / np.median(g) if len(g) > 3 else np.nan
        print(f"  {os.path.basename(f)[:62]:62} {len(t) / dur:5.2f} a second  spread {even:4.2f}  {tempo:4.0f} a minute, first beats {len(lib.beat_times(d))}")


if __name__ == "__main__":
    {"score": score, "others": others}[sys.argv[1]]()
