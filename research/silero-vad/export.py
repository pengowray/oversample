"""Writes silero-vad-6.3-16k.bin, the weights of Silero VAD that the Voice tab uses to find pauses.

    python export.py <folder of the silero_vad package's data files>

Needs numpy. The input is silero_vad_16k.safetensors from the silero-vad 6.3
package on PyPI (MIT, silero-vad-6.3.LICENSE). The output is every weight as a
little-endian 16-bit float, in the order of KEYS, which
oversample-core/src/dsp/voice/speech.rs reads. The model's first layer
(`stft_conv`) is left out: it is a Fourier transform with a Hann window, and
speech.rs calculates it.
"""
import json, struct, sys
import numpy as np

KEYS = ["conv1.weight", "conv1.bias", "conv2.weight", "conv2.bias", "conv3.weight", "conv3.bias",
        "conv4.weight", "conv4.bias", "lstm_cell.weight_ih", "lstm_cell.bias_ih",
        "lstm_cell.weight_hh", "lstm_cell.bias_hh", "final_conv.weight", "final_conv.bias"]

raw = open(sys.argv[1] + "/silero_vad_16k.safetensors", "rb").read()
n = struct.unpack("<Q", raw[:8])[0]
head, data = json.loads(raw[8:8 + n]), raw[8 + n:]


def weights(key):
    a, b = head[key]["data_offsets"]
    return np.frombuffer(data[a:b], "<f4").reshape(head[key]["shape"])


t, k = np.arange(256), np.arange(129)[:, None]
window = 0.5 - 0.5 * np.cos(2 * np.pi * t / 256)
fourier = np.concatenate([window * np.cos(2 * np.pi * k * t / 256), -window * np.sin(2 * np.pi * k * t / 256)])
assert abs(weights("stft_conv.weight")[:, 0] - fourier).max() < 1e-6, "the first layer is not a Fourier transform"
out = np.concatenate([weights(key).ravel() for key in KEYS]).astype("<f2")
assert len(out) == 243_585
out.tofile(__file__.rsplit("/", 1)[0] + "/silero-vad-6.3-16k.bin" if "/" in __file__ else "silero-vad-6.3-16k.bin")
