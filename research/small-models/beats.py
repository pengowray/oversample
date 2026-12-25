"""Beat This! (small) on music whose beats are known, and on sounds without a beat.

  beats.py score     made/music: beats and first beats, with all the music around
                     them and with only the last seconds, as in live listening
  beats.py aubio     the same pieces and sounds with aubio's beat tracker, which
                     needs no model (see README.md)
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


AUBIO = f"{lib.CACHE}/target/release/aubio-bench"


def aubio(path, dur=None):
    """aubio's beats, tempos, confidences, and when it said so (it hears the sound
    in order, as in live listening). Settings of loop-pup: complex, 1024, 512."""
    import subprocess

    x = lib.read(path, 44100, 0, dur)
    r = subprocess.run([AUBIO, "44100"], input=x.tobytes(), capture_output=True, check=True).stdout.decode()
    return np.array([[float(v) for v in l.split()] for l in r.splitlines()]).reshape(-1, 4), len(x) / 44100


def score_aubio():
    print("aubio, in the order of the sound. F within 70 ms, after the first 5 s; the best single shift of all")
    print("beats of a piece in brackets (a steady delay); half: F when half or double the tempo also counts.\n")
    rows = []
    for f in sorted(f[:-5] for f in glob.glob(f"{lib.MADE}/music/*.json")):
        t = json.load(open(f + ".json"))
        b, _ = aubio(f + ".wav")
        end = t["beats"][-1] + 0.3
        true = np.array([v for v in t["beats"] if 5 < v < end])
        got = np.array([v for v in b[:, 0] if 5 < v < end])
        shifts = np.arange(-0.15, 0.151, 0.01)
        best = max((f_score(got + s, true), -abs(s), s) for s in shifts)
        twice = np.sort(np.concatenate([true, (true[1:] + true[:-1]) / 2]))
        half = max(f_score(got, true), f_score(got, twice), f_score(got, true[::2]), f_score(got, true[1::2]))
        late = np.median(b[:, 3] - b[:, 0]) if len(b) else np.nan
        rows.append((f_score(got, true), best[0], half))
        print(f"{os.path.basename(f):16} {rows[-1][0]:5.2f} ({best[0]:4.2f} at {best[2]:+.2f} s)  half {half:4.2f}   {np.median(b[:, 1]):4.0f} a minute, true {60 / np.median(np.diff(t['beats'])):4.0f}   told {late:+.2f} s after")
    print(f"{'mean':16} {np.mean([r[0] for r in rows]):5.2f} ({np.mean([r[1] for r in rows]):4.2f})           half {np.mean([r[2] for r in rows]):4.2f}")


def show_aubio(files):
    for f in files:
        b, dur = aubio(f, 30)
        g = np.diff(b[:, 0]) if len(b) > 4 else np.array([np.nan])
        print(f"  {os.path.basename(f)[:62]:62} {len(b) / dur:5.2f} a second  spread {np.std(g) / np.median(g):4.2f}  {60 / np.median(g):4.0f} a minute  confidence {np.median(b[:, 2]) if len(b) else np.nan:4.2f}")


def others(show=None):
    """Beats per second it marks, and how even they are (spread of the gaps over
    their median: 0 is a clock)."""
    show = show or globals()["show"]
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
    if sys.argv[1] == "aubio":
        others(show_aubio)
        print()
        score_aubio()
    else:
        {"score": score, "others": others}[sys.argv[1]]()
