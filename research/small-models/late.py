"""How near to the newest sound the two networks can be read, for live sound.

  late.py > late.txt

A network reads a window that ends at the newest sound. Its last readings have less
sound after them than those the app uses for recordings. Here every reading comes
from a window that ends `after` seconds later, 0.35 s of readings from each window,
and is scored against what was played or spoken (made/music, made/speech). The last
row is what recordings get.
"""

import glob
import json
import os

import numpy as np

import lib
import notes
import speech

APP = os.path.join(os.path.dirname(os.path.abspath(__file__)), "app")
STEP_S = 0.35


def ending_at(x, end, length):
    """The `length` samples before sample `end`, silent where there are none."""
    w = np.zeros(length, np.float32)
    a, b = max(0, end - length), min(len(x), end)
    if b > a:
        w[a - (end - length) : b - (end - length)] = x[a:b]
    return w


def read(x, rate, window, hop, step, after, run):
    """Readings of x, frame by frame, each from a window that ends `after` frames
    after the last one read from it."""
    T = len(x) // hop
    out = []
    frames = window // hop
    for a in range(0, T, step):
        n = min(step, T - a)
        w = ending_at(x, (a + n + after) * hop, frames * hop)
        w = np.pad(w, (0, window - len(w)))
        out.append(run(w)[frames - after - n : frames - after])
    return np.concatenate(out)


def music():
    net = lib.ort_session(f"{APP}/notes.onnx")
    names = ["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"]

    def run(w):
        a, b = net.run(names, {net.get_inputs()[0].name: w[None, :, None]})
        return np.concatenate([a[0], b[0]], 1)

    files = sorted(glob.glob(f"{lib.MADE}/music/*.json"))
    sounds = [(json.load(open(f)), lib.read(f[:-5] + ".wav", lib.BP_RATE)) for f in files]
    print(f"{'Notes: sound after a reading':34} {'right':>6} {'found':>6} {'F':>6}   (start within 200 ms)")
    for ms in (0, 23, 46, 70, 93, 116, 174, None):
        ok = got = want = 0
        for truth, x in sounds:
            if ms is None:
                r = np.concatenate(lib.notes(x)[:2], 1)
            else:
                r = read(x, lib.BP_RATE, lib.BP_WIN, lib.BP_HOP, int(STEP_S * lib.BP_FPS), round(ms / 1000 * lib.BP_FPS), run)
            found = [(a / lib.BP_FPS, p) for a, _, p, _ in lib.note_list(r[:, :88], r[:, 88:], least=5)]
            true = sorted({(a, p) for a, _, p, _ in truth["notes"]})
            ok, got, want = ok + notes.match(found, true, 0.2), got + len(found), want + len(true)
        p, r = ok / got, ok / want
        print(f"{'as for recordings' if ms is None else f'{ms} ms':34} {p:6.0%} {r:6.0%} {2 * p * r / (p + r):6.2f}", flush=True)


def talk():
    net = lib.ort_session(f"{APP}/speech.onnx")
    name = net.get_inputs()[0].name
    run = lambda w: net.run(None, {name: lib.log_mel(w, 200)[None]})[0][0]
    files = sorted(glob.glob(f"{lib.MADE}/speech/*.npz"))
    print(f"\n{'Speech sounds: sound after a reading':38} {'kind right':>10} {'openness':>9} {'back':>6}   (r with the truth)")
    for ms in (0, 40, 80, 120, 200, 300, 500):
        hit, place = [[] for _ in range(6)], []
        for f in files:
            d = np.load(f)
            x = d["x"].astype(np.float32)
            r = read(x, lib.SP_RATE, 32000, 320, int(STEP_S * 50), ms // 20, run)
            i = speech.frames(d["at"], d["name"], len(r), 50, len(x) / lib.SP_RATE)
            for t in np.nonzero(i >= 0)[0]:
                n = d["name"][i[t]]
                k = speech.kind(n)
                if k >= 0:
                    hit[k].append(r[t, :6].argmax() == k)
                if n in speech.VOWELS:
                    place.append((*r[t, 6:], *speech.VOWELS[n]))
        p = np.array(place)
        c = [np.corrcoef(p[:, j], p[:, j + 2])[0, 1] for j in (0, 1)]
        print(f"{f'{ms} ms' + (' (as for recordings)' if ms == 500 else ''):38} {np.mean([np.mean(h) for h in hit]):10.0%} {c[0]:9.2f} {c[1]:6.2f}", flush=True)


if __name__ == "__main__":
    music()
    talk()
