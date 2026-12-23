"""A second opinion on a sound from Perch 2.0, which no search here uses."""

import csv
import os
import sys

import numpy as np
import torch

sys.path.insert(0, os.path.expanduser("~/datasets/ortgpu"))
import onnxruntime as ort

ort.preload_dlls(cuda=True, cudnn=True, directory="")
DIR = os.path.expanduser("~/perch-models")
# Species that Perch has under two names, for the species used here.
SAME = {"Hyla versicolor": "Dryophytes versicolor", "Aquarana catesbeiana": "Lithobates catesbeianus", "Aquarana clamitans": "Lithobates clamitans"}


class Perch:
    def __init__(self):
        o = ort.SessionOptions()
        o.intra_op_num_threads, o.log_severity_level = 2, 3
        self.s = ort.InferenceSession(f"{DIR}/perch_v2.onnx", o, providers=["CUDAExecutionProvider", "CPUExecutionProvider"])
        self.names = [r[0] for r in csv.reader(open(f"{DIR}/labels.csv"))][1:]
        assert len(self.names) == 14795, len(self.names)

    def scores(self, x):
        """x [N, samples at 32 kHz], repeated to fill 5 s -> softmax [N, 14795]"""
        x = np.stack([np.resize(v, 160000) for v in x]).astype(np.float32)
        x = x / np.sqrt((x**2).mean(1, keepdims=True)) * 0.05
        z = np.concatenate([self.s.run(["label"], {"inputs": x[k : k + 8]})[0] for k in range(0, len(x), 8)])
        return torch.softmax(torch.tensor(z), 1).numpy()

    def embeddings(self, x):
        """[N, 1536], sounds as in scores."""
        out = []
        for k in range(0, len(x), 8):
            y = np.stack([np.resize(v, 160000) for v in x[k : k + 8]]).astype(np.float32)
            out.append(self.s.run(["embedding"], {"inputs": y / np.sqrt((y**2).mean(1, keepdims=True)) * 0.05})[0])
        return np.concatenate(out)

    def says(self, x, names, top=3):
        """For each sound: its place in the list and share of the wanted name,
        and the best names. Two names of one species (SAME) count as one."""
        assert np.isfinite(x).all() if isinstance(x, np.ndarray) else all(np.isfinite(v).all() for v in x), "a sound has invalid samples"
        out = []
        for p, n in zip(self.scores(x), names):
            for a, b in SAME.items():
                a, b = self.names.index(a), self.names.index(b)
                p[a], p[b] = 0, max(p[a], p[b])
            o = np.argsort(-p)
            k = self.names.index(n) if n in self.names else None
            out.append(dict(rank=int((p > p[k]).sum()) + 1 if k is not None else None, share=float(p[k]) if k is not None else None, top=[(self.names[j], float(p[j])) for j in o[:top]]))
        return out
