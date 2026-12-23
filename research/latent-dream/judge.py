"""A second opinion on a sound from Perch 2.0, which no search for a species here
uses, except every.py's search for the labels that only Perch has."""

import csv
import os
import sys

import names
import numpy as np
import torch
from dream import DEV
from onnx_torch import Net

sys.path.insert(0, os.path.expanduser("~/datasets/ortgpu"))
import onnxruntime as ort  # for compare.py and build_page.py

ort.preload_dlls(cuda=True, cudnn=True, directory="")
PERCH = os.path.expanduser("~/perch-models/perch_v2.onnx")


class Perch:
    """In torch its scores differ from onnxruntime's by 0.008 at most, and it
    judges 30 sounds a second instead of 11."""

    def __init__(self):
        self.net = Net(PERCH, ["label", "embedding"], DEV)
        self.names = [r[0] for r in csv.reader(open(names.PERCH_LABELS))][1:]
        assert len(self.names) == 14795, len(self.names)
        # Species that Perch has under two names.
        self.twice = [v for v in names.perch()[0] if len(v) > 1] + [[self.names.index(n) for n in v] for v in names.TWICE]

    @torch.no_grad()
    def run(self, x):
        """x [N, samples at 32 kHz], repeated to fill 5 s."""
        out = []
        for k in range(0, len(x), 16):
            y = np.stack([np.resize(v, 160000) for v in x[k : k + 16]]).astype(np.float32)
            y = y / np.sqrt((y**2).mean(1, keepdims=True)) * 0.05
            out.append([v.cpu() for v in self.net(torch.tensor(y, device=DEV))])
        return [torch.cat(v) for v in zip(*out)]

    def scores(self, x):
        """softmax [N, 14795]"""
        return torch.softmax(self.run(x)[0], 1).numpy()

    def embeddings(self, x):
        """[N, 1536], sounds as in scores."""
        return self.run(x)[1].numpy()

    def says(self, x, wanted, top=3):
        """For each sound: its place in the list and share of the wanted name,
        and the best names. Two names of one species count as one."""
        assert np.isfinite(x).all() if isinstance(x, np.ndarray) else all(np.isfinite(v).all() for v in x), "a sound has invalid samples"
        out = []
        for p, n in zip(self.scores(x), wanted):
            k = self.names.index(n) if n in self.names else None
            for v in self.twice:
                best, keep = p[v].max(), k if k in v else v[0]
                p[v] = 0
                p[keep] = best
            o = np.argsort(-p)
            out.append(dict(rank=int((p > p[k]).sum()) + 1 if k is not None else None, share=float(p[k]) if k is not None else None, top=[(self.names[j], float(p[j])) for j in o[:top]]))
        return out
