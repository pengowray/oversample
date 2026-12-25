"""The two networks the app uses, and a test sound with their answers.

  app_models.py      -> app/notes.onnx, app/speech.onnx, app/test.wav, app/test.bin

notes.onnx is Spotify's Basic Pitch as it is. speech.onnx is Whisper tiny's
encoder up to the end of its first layer (cut.py), with the linear readings of
speech.py after it: 2 s of mel bands in, 8 numbers for each 20 ms out. The first
6 are logits of the kinds in speech.py, then how open a vowel is (0 to 2) and how
far back (0 to 2). The readings are fitted on all of the made speech.

test.wav has 2 s of a made piano piece and 2 s of made speech. test.bin has, as
float32, what the networks give for it with onnxruntime: notes [172, 88] and
starts [172, 88] of the first 43844 samples at 22,050 Hz, then the mel bands
[80, 200] and the 8 numbers [100, 8] of the last 2 s at 16 kHz.
"""

import os
import shutil
import wave

import numpy as np
import onnx
from onnx import helper, numpy_helper

import cut
import lib
import speech

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "app")
RATE = 44100


def linear():
    """The readings as one matrix and one offset, on the layer's own values."""
    kinds, place = speech.readers()[0]
    parts = []
    for m, last in ((kinds, kinds[-1]), (place, place[-1])):
        s = m[0]
        w = last.coef_ / s.scale_
        parts.append((w, last.intercept_ - w @ s.mean_))
    assert list(kinds[-1].classes_) == list(range(6))
    return np.concatenate([w for w, _ in parts]).T.astype(np.float32), np.concatenate([b for _, b in parts]).astype(np.float32)


def main():
    os.makedirs(OUT, exist_ok=True)
    shutil.copy(f"{lib.CACHE}/basic-pitch/nmp.onnx", f"{OUT}/notes.onnx")
    m = cut.cut(speech.WINDOW)
    w, b = linear()
    g = m.graph
    end = g.output[0].name
    g.initializer.extend([numpy_helper.from_array(w, "readings"), numpy_helper.from_array(b, "offsets")])
    g.node.extend([helper.make_node("MatMul", [end, "readings"], ["scaled"]), helper.make_node("Add", ["scaled", "offsets"], ["y"])])
    del g.output[:]
    g.output.append(helper.make_tensor_value_info("y", onnx.TensorProto.FLOAT, [1, speech.WINDOW * lib.SP_FPS, 8]))
    onnx.checker.check_model(m)
    onnx.save(m, f"{OUT}/speech.onnx")

    a = lib.read(f"{lib.MADE}/music/piano_0.wav", RATE, 5, 2)
    s = lib.read(f"{lib.MADE}/speech/en_0_m1.wav", RATE, 0.2, 2) if os.path.exists(f"{lib.MADE}/speech/en_0_m1.wav") else resampled()
    x = np.concatenate([a[: 2 * RATE], s[: 2 * RATE]])
    with wave.open(f"{OUT}/test.wav", "wb") as f:
        f.setnchannels(1)
        f.setsampwidth(2)
        f.setframerate(RATE)
        f.writeframes((np.clip(x, -1, 1) * 32767).astype("<i2").tobytes())
    x1 = lib.read(f"{OUT}/test.wav", lib.BP_RATE)[: lib.BP_WIN]
    r = lib.ort_session(f"{OUT}/notes.onnx").run(
        ["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"], {"serving_default_input_2:0": x1[None, :, None]})
    mel = lib.log_mel(lib.read(f"{OUT}/test.wav", lib.SP_RATE)[2 * lib.SP_RATE :], 200)
    y = lib.ort_session(f"{OUT}/speech.onnx").run(None, {"input_features": mel[None]})[0][0]
    np.concatenate([a.ravel() for a in (*r, mel, y)]).astype("<f4").tofile(f"{OUT}/test.bin")
    print("kinds, a letter for each 40 ms:", "".join("vhsng."[k] for k in y[::2, :6].argmax(1)))
    for f in sorted(os.listdir(OUT)):
        print(f, os.path.getsize(f"{OUT}/{f}"))


def resampled():
    import soxr

    x = np.load(f"{lib.MADE}/speech/en_0_m1.npz")["x"]
    return soxr.resample(x, lib.SP_RATE, RATE)


if __name__ == "__main__":
    main()
