"""The numbers the app needs for its Line drawing box, and a check of the app's
readings against these scripts.

  python bundle.py               write v3-moments.bin (read by oversample-ipc/src/moments.rs)
  python bundle.py check DIR     compare with the readings that the worker's test wrote to DIR:
      V3_MOMENTS_DIR=DIR cargo test -p birdnet-worker --release --test real_models moments
"""

import os
import sys

import numpy as np

import lib

TAU = 0.03  # as in tracks.py


def inside():
    """Middles of the regions, their two traits and the movement, the last two
    over their standard deviations."""
    i = np.load(f"{lib.CACHE}/inside.npz")
    return i["mid"], i["dirs"][:, :2] / i["sd"][:, :2, None], i["move"] / i["move_sd"][:, None]


def write():
    d, r = np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")
    out = b""
    for block in (d["place"] + d["mean"], d["axes"], r["centers"], *inside()):
        scale = np.float32(np.abs(block).max() / 32767)
        out += scale.astype("<f4").tobytes() + np.round(block / scale).astype("<i2").tobytes()
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v3-moments.bin"), "wb") as f:
        f.write(out)
    print(len(out), "bytes")


def check(folder):
    d, rg = np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")
    x = np.fromfile(f"{folder}/windows.f32", "<f4").reshape(-1, lib.WIN)
    _, steps, _, _, _ = lib.run(lib.session(gpu=False), x)
    P = (lib.prep(steps) - d["place"] - d["mean"]) @ d["axes"].T
    D = ((P[:, :, None] - rg["centers"]) ** 2).sum(3)
    W = np.exp(-(D - D.min(2, keepdims=True)) / TAU)
    W /= W.sum(2, keepdims=True)
    mid, traits, move = inside()
    T = np.einsum("wsra,rka->wsrk", P[:, :, None] - mid, traits).reshape(*P.shape[:2], -1)
    for name, want in (("places", P), ("details", np.concatenate([W, T, P @ move.T], 2))):
        got = np.fromfile(f"{folder}/{name}.f32", "<f4").reshape(want.shape)
        spread = want.reshape(-1, want.shape[2]).std(0).mean()
        print(f"{name}: {want.shape}, largest difference {np.abs(got - want).max():.5f}, mean spread {spread:.4f}")


if len(sys.argv) > 2 and sys.argv[1] == "check":
    check(sys.argv[2])
else:
    write()
