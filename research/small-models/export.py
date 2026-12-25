"""ONNX files of the beat model and mn04 for the app's engine, a fixed input each,
and one input and answer of all four models to compare the engine with.

  export.py      -> onnx/*.onnx, onnx/*.in.f32, onnx/*.out.f32
"""

import os
import sys

import numpy as np
import onnx
import torch

import lib

OUT = f"{lib.CACHE}/onnx"
BEAT_FRAMES = 500  # 10 s


def save(name, x, y):
    x.astype("<f4").tofile(f"{OUT}/{name}.in.f32")
    y.astype("<f4").tofile(f"{OUT}/{name}.out.f32")
    print(name, "in", x.shape, "out", y.shape, f"{os.path.getsize(f'{OUT}/{name}.onnx') / 1e6:.1f} MB")


class Beats(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, x):
        r = self.m(x)
        return torch.stack([r["beat"], r["downbeat"]], -1)


class Tags(torch.nn.Module):
    def __init__(self, m):
        super().__init__()
        self.m = m

    def forward(self, x):
        p, e = self.m(x)
        return torch.cat([p.reshape(1, -1), e.reshape(1, -1)], 1)


def torch_model(name, m, x):
    m = m.cpu().eval()
    with torch.no_grad():
        y = m(x).numpy()
    torch.onnx.export(m, (x,), f"{OUT}/{name}.onnx", opset_version=17, input_names=["x"], output_names=["y"], dynamo=False)
    r = lib.ort_session(f"{OUT}/{name}.onnx").run(None, {"x": x.numpy()})[0]
    print(name, "largest difference, PyTorch and onnxruntime:", np.abs(r - y).max())
    save(name, x.numpy(), r)


def main():
    os.makedirs(OUT, exist_ok=True)
    song = f"{lib.MADE}/music/jazz_0.wav"
    a = lib.read(song, lib.BEAT_RATE, 5, 10)
    lib.beats(a, "cpu")
    f = lib._beat["cpu"]
    torch_model("beats", Beats(f.model), f.signal2spect(a, lib.BEAT_RATE)[:BEAT_FRAMES][None])

    m, mel, _, _ = lib.tag_model("cpu")
    with torch.no_grad():
        x = mel(torch.as_tensor(lib.read(song, lib.TAG_RATE, 5, 3))[None]).unsqueeze(1)
    torch_model("tags", Tags(m), x)

    x = lib.read(song, lib.BP_RATE, 5, 3)[: lib.BP_WIN][None, :, None]
    onnx.save(onnx.load(f"{lib.CACHE}/basic-pitch/nmp.onnx"), f"{OUT}/notes.onnx")
    s = lib.ort_session(f"{OUT}/notes.onnx")
    r = s.run(["StatefulPartitionedCall:1", "StatefulPartitionedCall:2"], {"serving_default_input_2:0": x})
    save("notes", x, np.concatenate([a.ravel() for a in r]))

    # Whisper's layer 3 is the answer: later layers are cut off.
    m = onnx.load(f"{lib.CACHE}/whisper-tiny/encoder_model_int8.onnx")
    speech = np.load(f"{lib.MADE}/speech/en_0_m1.npz")["x"]
    x = lib.log_mel(speech)[None]
    m.graph.output.append(onnx.helper.make_tensor_value_info(lib.SP_LAYERS[3], onnx.TensorProto.FLOAT, None))
    r = lib.ort_session(m.SerializeToString()).run([lib.SP_LAYERS[3]], {"input_features": x})[0]
    onnx.save(m, f"{OUT}/speech.onnx")
    save("speech", x, r)


sys.exit(main())
