"""Whisper tiny's encoder cut down to its first layer, for a window of any length:
the app needs no more of it to read speech sounds (speech.txt).

  cut.py [SECONDS]     onnx/speech1-<SECONDS>s.onnx, and its input and answer
"""

import sys

import numpy as np
import onnx
from onnx import helper, numpy_helper

import lib


def cut(seconds, layer=1):
    """The model from the mel bands to the end of `layer`, for `seconds` of sound:
    the table of places in the 30 s is cut to its first rows."""
    m = onnx.load(f"{lib.CACHE}/whisper-tiny/encoder_model_int8.onnx")
    T = int(seconds * lib.SP_FPS)
    g = m.graph
    end = lib.SP_LAYERS[layer]
    made = {o: n for n in g.node for o in n.output}
    need, todo = set(), [end]
    while todo:
        t = todo.pop()
        n = made.get(t)
        if n is not None and id(n) not in need:
            need.add(id(n))
            todo += list(n.input)
    nodes = [n for n in g.node if id(n) in need]
    used = {i for n in nodes for i in n.input}
    init = []
    for t in g.initializer:
        if t.name in used:
            a = numpy_helper.to_array(t)
            if a.shape in ((1500, 384), (1, 1500, 384)):  # the places
                a = a[..., :T, :]
                t = numpy_helper.from_array(a.copy(), t.name)
            init.append(t)
    x = helper.make_tensor_value_info("input_features", onnx.TensorProto.FLOAT, [1, 80, 2 * T])
    y = helper.make_tensor_value_info(end, onnx.TensorProto.FLOAT, None)
    out = helper.make_model(helper.make_graph(nodes, "speech1", [x], [y], init), opset_imports=m.opset_import, ir_version=m.ir_version)
    return out


if __name__ == "__main__":
    s = float(sys.argv[1]) if len(sys.argv) > 1 else 2.0
    m = cut(s)
    name = f"{lib.CACHE}/onnx/speech1-{s:g}s"
    onnx.save(m, name + ".onnx")
    d = np.load(f"{lib.MADE}/speech/en_0_m1.npz")["x"][: int(s * lib.SP_RATE)]
    x = lib.log_mel(d, int(s * 100))[None]
    y = lib.ort_session(m.SerializeToString()).run(None, {"input_features": x})[0]
    x.tofile(name + ".in.f32")
    y.tofile(name + ".out.f32")
    whole = lib.speech(d)[1]
    a, b = whole - whole.mean(0), y[0] - y[0].mean(0)
    c = (a * b).sum(1) / np.linalg.norm(a, axis=1) / np.linalg.norm(b, axis=1)
    print(name, f"{len(m.SerializeToString()) / 1e6:.1f} MB", x.shape, y.shape, f"same as in a 30 s window: cosine {np.median(c):.3f}, lowest tenth {np.quantile(c, 0.1):.3f}")
