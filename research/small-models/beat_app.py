"""Beat This! (small) as an optional download of the app.

  beat_app.py export   app-download/beat-this-small-fp16.onnx: 10 s of sound (500 x 128
                       mel values) in, a logit of beat and of first beat of the bar for
                       each 20 ms out. Weights as 16-bit floats, made 32-bit when it loads.
  beat_app.py score    made/music in windows of 10 s with only the middle used, as in the
                       app, beside the whole piece at once (beats.py)
"""

import glob
import hashlib
import json
import os
import sys

import numpy as np
import onnx

import lib
from beats import f_score

OUT = f"{lib.CACHE}/app-download"
FILE = f"{OUT}/beat-this-small-fp16.onnx"
WINDOW = 500


def export():
    os.makedirs(OUT, exist_ok=True)
    m = onnx.load(f"{lib.CACHE}/onnx/beats.onnx")
    casts, small = [], 0
    for t in list(m.graph.initializer):
        a = onnx.numpy_helper.to_array(t)
        if a.dtype != np.float32 or a.size < 256:
            continue
        small += a.size
        m.graph.initializer.remove(t)
        m.graph.initializer.append(onnx.numpy_helper.from_array(a.astype(np.float16), t.name + "_16"))
        casts.append(onnx.helper.make_node("Cast", [t.name + "_16"], [t.name], to=onnx.TensorProto.FLOAT))
    for c in reversed(casts):
        m.graph.node.insert(0, c)
    onnx.checker.check_model(m)
    onnx.save(m, FILE)
    b = open(FILE, "rb").read()
    print(f"{FILE}: {len(b)} bytes, SHA-256 {hashlib.sha256(b).hexdigest()}, {small} weights")
    x = np.fromfile(f"{lib.CACHE}/onnx/beats.in.f32", "<f4").reshape(1, WINDOW, 128)
    y = np.fromfile(f"{lib.CACHE}/onnx/beats.out.f32", "<f4").reshape(1, WINDOW, 2)
    r = run(x[0])
    print("largest difference in a logit from 32-bit weights:", np.abs(r - y[0]).max())


_net = None


def run(mel):
    global _net
    _net = _net or lib.ort_session(FILE)
    return _net.run(None, {_net.get_inputs()[0].name: mel[None].astype(np.float32)})[0][0]


def mel_of(x):
    lib.beats(x[: lib.BEAT_RATE], "cpu")
    return lib._beat["cpu"].signal2spect(x, lib.BEAT_RATE).cpu().numpy()


def windows(mel, margin):
    """Logits from windows of 10 s, of which `margin` s at each end are not used."""
    k, n = int(margin * 50), len(mel)
    own = WINDOW - 2 * k
    out = np.zeros((n, 2), np.float32)
    for a in range(0, n, own):
        w = np.zeros((WINDOW, 128), np.float32)
        lo, hi = max(0, a - k), min(n, a - k + WINDOW)
        w[lo - (a - k) : hi - (a - k)] = mel[lo:hi]
        out[a : a + own] = run(w)[k : k + own][: n - a]
    return out


def score():
    ways = {"whole": None, "3 s each end": 3.0, "2.5 s": 2.5, "2 s": 2.0, "1.5 s": 1.5, "1 s": 1.0}
    got = {w: [] for w in ways}
    for f in sorted(f[:-5] for f in glob.glob(f"{lib.MADE}/music/*.json")):
        t = json.load(open(f + ".json"))
        x = lib.read(f + ".wav", lib.BEAT_RATE)
        end = t["beats"][-1] + 0.3
        cut = lambda a: np.array([v for v in a if v < end])
        mel = mel_of(x)
        for w, margin in ways.items():
            r = np.stack(lib.beats(x, "cpu"), 1) if margin is None else windows(mel, margin)
            beats = lib.beat_times(r[:, 0])
            # A first beat is a beat, as in the authors' own script.
            firsts = lib.beat_times(r[:, 1])
            got[w].append((f_score(cut(beats), cut(t["beats"])), f_score(cut(firsts), cut(t["firsts"]))))
        print(os.path.basename(f), *[f"{a:.2f}/{b:.2f}" for a, b in (g[-1] for g in got.values())], flush=True)
    print("\nF within 70 ms, mean of 24 pieces: sound used only as context at each end of a window")
    for w, g in got.items():
        print(f"{w:14} beats {np.mean([a for a, _ in g]):.2f}  first beats {np.mean([b for _, b in g]):.2f}")


if __name__ == "__main__":
    {"export": export, "score": score}[sys.argv[1]]()
