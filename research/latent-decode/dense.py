"""Readings of each 0.33 s moment averaged over the overlapping windows that
cover it, for 9 s excerpts. Writes CACHE/dense.npz.

  python dense.py
  python dense.py more     write CACHE/dense-more.npz: up to 10 excerpts spread
                           over each recording, and 900 from each BirdSet part

The model is run every 0.33 s; a moment is read at steps 3 to 7 of five
windows and the five readings (after lib.prep and removing the place
offset) are averaged. "app" is the same with the model run every 0.67 s, which
is about what the app manages: two or three readings per moment.
"""

import glob
import os
import subprocess
import sys
import time
from concurrent.futures import ThreadPoolExecutor

import numpy as np
import soundfile as sf

import lib
from extract import B, X, kind

LEN = 9
HOP = lib.RATE / 3
RNG = np.random.default_rng(4)


MORE = sys.argv[1:] == ["more"]


def spread_starts(path):
    """Starts of up to 10 excerpts, evenly over the recording."""
    try:
        s = float(subprocess.run(["ffprobe", "-v", "error", "-show_entries", "format=duration", "-of", "csv=p=0", path], capture_output=True, text=True).stdout)
    except ValueError:
        return (0,)
    n = int(min(10, max(1, s // LEN)))
    return tuple(float(x) for x in np.linspace(0, max(0, s - LEN), n).round(2))


def excerpts():
    """(name, kind, reader)"""
    out = []
    for d in ("no-bat-sounds/sounds", "sound-event-sounds/sounds", "no-bats-collection-proprietary/music", *(["no-bats-collection-proprietary/synthetic"] if MORE else []), "talking-clips/audio", "bat-demo-sounds/sounds"):
        ps = [p for p in sorted(glob.glob(f"{X}/{d}/*")) if p.rsplit(".", 1)[-1].lower() in ("wav", "mp3", "ogg", "oga", "m4a", "flac")]
        if d.startswith("bat-demo"):
            bats = [p for p in ps if kind(p) == "bats"]
            ps = [p for p in ps if p not in bats] + bats[:: max(1, len(bats) // 40)]
        for p in ps:
            k = kind(p)
            starts = spread_starts(p) if MORE else (0,) if k in ("inat", "bats") else (0, 9, 18)
            out += [(os.path.basename(p), k, s, lambda p=p, s=s: lib.read(p, s, LEN)) for s in starts]
    for name in ("HSN", "POW"):
        L = np.load(f"{lib.CACHE}/birdset.npz")
        ok = np.where((L["conf"][:, 0] > (0 if MORE else 0.3)) & np.char.startswith(L["rec"], name))[0]
        for i in RNG.choice(ok, 900 if MORE else 260, replace=False):
            r = str(L["rec"][i]).split("/")[1]
            p = glob.glob(f"{B}/{name}/data/**/{r}.ogg", recursive=True)[0]
            s = max(0, int(L["start"][i]) - 3)
            out.append((f"{name}/{r}", "birdset", s, lambda p=p, s=s: sf.read(p, start=s * lib.RATE, frames=LEN * lib.RATE, dtype="float32", always_2d=True)[0].mean(1)))
    return out


def moments(steps, place, every=1):
    """steps [W, 9, 1280] of windows 0.33 s apart -> (vectors, raw) of the
    moments that all five middle steps cover."""
    v = lib.prep(steps) - place
    W = len(steps)
    ks = range(lib.STEPS)[lib.MIDDLE]
    out, raw = [], []
    for m in range(ks[-1], W + ks[0]):
        use = [(m - k, k) for k in ks if (m - k) % every == 0]
        out.append(np.mean([v[i, k] for i, k in use], 0))
        raw.append(np.mean([steps[i, k] for i, k in use], 0))
    return np.stack(out), np.stack(raw)


def main():
    t0 = time.time()
    place = lib.place()
    s = lib.session()
    todo = excerpts()

    def load(e):
        try:
            return e, e[3]()
        except Exception:
            return e, np.zeros(0, np.float32)

    keep = {k: [] for k in ("v", "app", "raw", "feat", "rec", "kind", "t", "conf")}
    with ThreadPoolExecutor(5) as ex:
        for (name, k, start, _), x in ex.map(load, todo):
            if len(x) < 5.4 * lib.RATE or not x.any():
                continue
            W = int((len(x) - lib.WIN) / HOP) + 1
            w = np.stack([x[int(i * HOP) : int(i * HOP) + lib.WIN] for i in range(W)])
            _, st, _, _, conf = lib.run(s, w)
            v, raw = moments(st, place)
            app, _ = moments(st, place, 2)
            f = lib.measure(w)
            first = range(lib.STEPS)[lib.MIDDLE][-1]
            fm = np.stack([f[min(max(m - 4, 0), W - 1), m - min(max(m - 4, 0), W - 1)] for m in range(first, first + len(v))])
            keep["v"].append(v.astype(np.float16)), keep["app"].append(app.astype(np.float16)), keep["raw"].append(raw.astype(np.float16)), keep["feat"].append(fm)
            keep["conf"].append(np.repeat(conf[:, 0].max(), len(v)))
            keep["rec"] += [name] * len(v)
            keep["kind"] += [k] * len(v)
            keep["t"] += [start + (m + 0.5) / 3 for m in range(first, first + len(v))]
    out = {k: np.concatenate(v) if isinstance(v[0], np.ndarray) else np.array(v) for k, v in keep.items()}
    np.savez(f"{lib.CACHE}/dense{'-more' if MORE else ''}.npz", **out)
    print(len(todo), "excerpts,", len(out["v"]), "moments,", len(set(keep["rec"])), "recordings,", f"{time.time() - t0:.0f} s")


if __name__ == "__main__":
    main()
