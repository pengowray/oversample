"""The numbers the app needs for its Line drawing box, and a check of the app's
readings against these scripts.

  python bundle.py               write v3-moments.bin (read by oversample-ipc/src/moments.rs)
  python bundle.py regions       print which regions each uncommon sound is heard in:
      the names in src/components/pip/drawing.rs use it
  python bundle.py check DIR     compare with the readings that the worker's test wrote to DIR:
      V3_MOMENTS_DIR=DIR cargo test -p birdnet-worker --release --test real_models moments
"""

import os
import sys

import numpy as np

import lib

TAU = 0.03  # as in tracks.py
FARTHEST = 3  # as in moments.rs

# The uncommon kinds of sound that get a mark (js/line-marks.js has the same ids
# in the same order), and the direction of more.txt that each one is.
MARKS = {
    "chords": "P22",
    "two-notes": "P23",
    "slides": "P3",
    "caws": "P44",
    "talking": "D5",
    "rising": "D26",
    "music": "P6",
    "low-whistle": "P38",
    "machines": "P10",
    "whistle-buzz": "D34",
    "night-insects": "P35",
    "hiss": "P42",
    "water": "P20",
    "falling": "P50",
    "clatter": "P13",
    "rasping": "P1",
    "chirps": "P15",
    "squeaks": "P47",
    "high-buzz": "P2",
    "frogs": "P52",
    "cricket-trill": "P54",
    "rustling": "P30",
    "click-bursts": "P39",
    "wind": "P34",
    "level-whistles": "D9",
    "long-hiss": "P48",
}
IDS = list(MARKS)


def inside():
    """Middles of the regions, their two traits and the movement, the last two
    over their standard deviations."""
    i = np.load(f"{lib.CACHE}/inside.npz")
    return i["mid"], i["dirs"][:, :2] / i["sd"][:, :2, None], i["move"] / i["move_sd"][:, None]


def marks():
    """[marks, 1280] and [marks, 1]: a reading (less the table's offset) times
    the first, less the second, is 0 at the 97th percentile of all moments and
    1 at the 99.5th."""
    m, mean = np.load(f"{lib.CACHE}/more.npz"), np.load(f"{lib.CACHE}/axes.npz")["mean"]
    at = [list(m["name"]).index(n) for n in MARKS.values()]
    w = m["dirs"][at] / m["sd"] @ m["axes"]
    low, high = m["at"][at, 3], m["at"][at, 5]  # percentiles 97 and 99.5
    span = (high - low)[:, None]
    return (w / span).astype(np.float32), ((low + w @ (m["mean"] - mean))[:, None] / span).astype(np.float32)


def write():
    d, r = np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")
    out = b""
    for block in (d["place"] + d["mean"], d["axes"], r["centers"], *inside(), *marks()):
        scale = np.float32(np.abs(block).max() / 32767)
        out += scale.astype("<f4").tobytes() + np.round(block / scale).astype("<i2").tobytes()
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v3-moments.bin"), "wb") as f:
        f.write(out)
    print(len(out), "bytes")


def marks_and_regions():
    """For each uncommon sound, the share of its moments that is in each region.

    Its moments are those the app would name it for: 0.3 or more, and higher
    than the other 25. At most 60 moments of a recording are used."""
    from tracks import REGIONS

    d, ax, rg = np.load(f"{lib.CACHE}/dense-more.npz"), np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")
    V, rec, (w, low) = d["v"], d["rec"], marks()
    top, far = [], []
    for i in range(0, len(V), 8192):
        v = V[i : i + 8192].astype(np.float32) - ax["mean"]
        top.append((((v @ ax["axes"].T)[:, None] - rg["centers"]) ** 2).sum(2).argmin(1))
        far.append(v @ w.T - low[:, 0])
    top, far = np.concatenate(top), np.concatenate(far)
    rng, use = np.random.default_rng(0), np.zeros(len(rec), bool)
    for r in np.unique(rec):
        use[rng.permutation(np.where(rec == r)[0])[:60]] = True
    print(" " * 15, " ".join(f"{r[:6]:>6}" for r in REGIONS), " moments")
    for k, name in enumerate(IDS):
        own = use & (far.argmax(1) == k) & (far[:, k] >= 0.3)
        print(f"{name:15}", " ".join(f"{(top[own] == r).mean():6.0%}" for r in range(len(REGIONS))), f"{own.sum():8}")


def check(folder):
    d, rg = np.load(f"{lib.CACHE}/axes.npz"), np.load(f"{lib.CACHE}/regions.npz")
    x = np.fromfile(f"{folder}/windows.f32", "<f4").reshape(-1, lib.WIN)
    _, steps, _, _, _ = lib.run(lib.session(gpu=False), x)
    v = lib.prep(steps) - d["place"] - d["mean"]
    P = v @ d["axes"].T
    w, low = marks()
    far = v @ w.T - low[:, 0]
    D = ((P[:, :, None] - rg["centers"]) ** 2).sum(3)
    W = np.exp(-(D - D.min(2, keepdims=True)) / TAU)
    W /= W.sum(2, keepdims=True)
    mid, traits, move = inside()
    T = np.einsum("wsra,rka->wsrk", P[:, :, None] - mid, traits).reshape(*P.shape[:2], -1)
    for name, want in (("places", np.concatenate([P, far], 2)), ("details", np.concatenate([W, T, P @ move.T, far.clip(0, FARTHEST)], 2))):
        got = np.fromfile(f"{folder}/{name}.f32", "<f4").reshape(want.shape)
        spread = want.reshape(-1, want.shape[2]).std(0).mean()
        print(f"{name}: {want.shape}, largest difference {np.abs(got - want).max():.5f}, mean spread {spread:.4f}")


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "check":
        check(sys.argv[2])
    elif sys.argv[1:] == ["regions"]:
        marks_and_regions()
    else:
        write()
