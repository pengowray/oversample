"""Does the torch port give what onnxruntime gives, and does a gradient reach
the sound?

  python check_port.py            (CPU reference, needs the prototype's clips)
"""

import glob
import os
import sys

import numpy as np
import torch

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, "../latent-decode"))
import lib
import onnxruntime as ort
from onnx_torch import Net

V3 = os.path.expanduser("~/.cache/oversample-research/birdnet-v3/zenodo/BirdNET+_V3.0_Global_12K_FP32.onnx")

clips = sorted(glob.glob(os.path.join(HERE, "../latent-decode/prototype/clips/*")))[:6]
x = np.stack([np.resize(lib.read(c, 2, 3), lib.WIN) for c in clips])
o = ort.SessionOptions()
o.intra_op_num_threads = 2
pred, emb = ort.InferenceSession(V3, o, providers=["CPUExecutionProvider"]).run(["predictions", "embeddings"], {"input": x})
net = Net(V3, ["add_3997", "embeddings", "clamp_4"])
t = torch.tensor(x, device="cuda", requires_grad=True)
logit, e, grid = net(t)
p = logit.sigmoid().detach().cpu().numpy()
print("largest difference in a confidence", np.abs(p - pred).max(), "of", pred.max(1).round(3))
print("same best class", (p.argmax(1) == pred.argmax(1)).all(), " grid", tuple(grid.shape))
c = (e.detach().cpu().numpy() * emb).sum(1) / np.linalg.norm(emb, axis=1) / np.linalg.norm(e.detach().cpu().numpy(), axis=1)
print("embedding cosine, lowest", c.min())
logit[range(len(x)), p.argmax(1)].sum().backward()
print("gradient size per clip", t.grad.abs().mean(1).cpu().numpy())
