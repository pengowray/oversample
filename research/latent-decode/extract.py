"""Run the model with its grid output over recordings and measure the sound of
each 0.33 s step. Writes CACHE/{birdset,mixed}.npz.

  python extract.py birdset|mixed

birdset: the 16,560 windows of BirdSet's HSN and POW sets used for the app's
component files (North American birds, whole mornings recorded by a machine).
mixed: local recordings of other things (insects, frogs, mammals, birds,
people talking, machines, rain, music, and the audible part of bat
recordings), at most 12 windows from each, evenly spaced.
"""

import glob
import json
import os
import sys
import time

import numpy as np
import soundfile as sf

import lib

X = os.path.expanduser("~/sync/dropbox/projects/batchi-extras")
B = os.path.expanduser("~/datasets/birdset")


def birdset():
    for name, lab in (("HSN", "HSN_hp"), ("POW", "POW")):
        L = np.load(f"{B}/out/{lab}/labels.npz")
        files = {os.path.basename(p).rsplit(".", 1)[0]: p for p in glob.glob(f"{B}/{name}/data/**/*.ogg", recursive=True)}
        for rec in sorted(set(L["rec"])):
            x, sr = sf.read(files[rec], dtype="float32", always_2d=True)
            assert sr == lib.RATE
            x = x.mean(1)
            for s in L["start"][L["rec"] == rec]:
                yield x, int(s) + 1, f"{name}/{rec}", "birdset " + name


def kind(path):
    """Group of a recording, from its xeno-canto metadata or its folder."""
    b = os.path.basename(path)
    if "sound-event" in path:
        return "place"
    if "proprietary" in path:
        return "music" if "/music/" in path else "synthetic"
    if "talking" in path:
        return "inat"
    j = path + ".xc.json"
    if not os.path.exists(j):
        j = path.rsplit(".", 1)[0] + ".xc.json"
    if os.path.exists(j):
        g = json.load(open(j)).get("grp") or "other"
        return {"grasshoppers": "insects", "land mammals": "mammals"}.get(g, g)
    if b.startswith("Sonniss") or b.startswith("Signature"):
        return "place" if "Ambience" in b or "amb_" in b else "machine or foley"
    return "other"


def mixed():
    paths = []
    for d in ("no-bat-sounds/sounds", "sound-event-sounds/sounds", "no-bats-collection-proprietary/music", "talking-clips/audio", "bat-demo-sounds/sounds"):
        for p in sorted(glob.glob(f"{X}/{d}/*")):
            if p.rsplit(".", 1)[-1].lower() in ("wav", "mp3", "ogg", "oga", "m4a", "flac"):
                paths.append(p)
    bats = [p for p in paths if kind(p) == "bats"]
    skip = set(bats) - set(bats[:: max(1, len(bats) // 40)])
    for p in paths:
        if p in skip:
            continue
        try:
            x = lib.read(p, 0, 180)
        except Exception as e:
            print("not read:", os.path.basename(p), str(e)[:80])
            continue
        if len(x) < lib.WIN:
            x = np.pad(x, (0, lib.WIN - len(x)))
        room = len(x) / lib.RATE - 3
        n = min(12, int(room / 1.5) + 1)
        for s in np.linspace(0, room, n):
            yield x, float(s), os.path.basename(p), kind(p)


def main():
    which = sys.argv[1]
    s = lib.session()
    out = {k: [] for k in ("emb", "steps", "bands", "top", "conf", "feat")}
    rec, start, group = [], [], []
    batch, t0 = [], time.time()

    def flush():
        x = np.stack(batch)
        emb, steps, bands, top, conf = lib.run(s, x)
        for k, v in zip(out, (emb, steps.astype(np.float16), bands, top.astype(np.int16), conf, lib.measure(x))):
            out[k].append(v)
        batch.clear()

    for x, st, r, g in {"birdset": birdset, "mixed": mixed}[which]():
        a = int(st * lib.RATE)
        w = x[a : a + lib.WIN]
        w = np.pad(w, (0, lib.WIN - len(w)))
        if not w.any():
            continue
        batch.append(w)
        rec.append(r), start.append(st), group.append(g)
        if len(batch) == 48:
            flush()
    if batch:
        flush()
    out = {k: np.concatenate(v) for k, v in out.items()}
    np.savez(f"{lib.CACHE}/{which}.npz", **out, rec=np.array(rec), start=np.array(start), group=np.array(group))
    g, c = np.unique(group, return_counts=True)
    print(which, len(rec), "windows,", len(set(rec)), "recordings,", f"{time.time() - t0:.0f} s", dict(zip(g.tolist(), c.tolist())))


if __name__ == "__main__":
    main()
