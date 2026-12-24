"""The numbers the app needs for its Line drawing box, and a check of the app's
readings against these scripts.

  python bundle.py               write v3-moments.bin (read by oversample-ipc/src/moments.rs)
  python bundle.py regions       print which regions each uncommon sound is heard in:
      the names in src/components/pip/drawing.rs use it
  python bundle.py layers        write v3-layers.bin (read by oversample-ipc/src/layers.rs)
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


BANDS = 12  # of the drawings' frequency axis, 100 Hz to 15 kHz by octaves
STROKE_ROWS, LEAST = 56, 0.4  # how sure a stroke must be to be drawn


def layers():
    """What reads strokes from the 2nd stage and textures from the 4th
    (strokes.py, textures.py), as float32: for each of the 6 outputs of a
    stroke cell (nothing, line, click, noise, height in the cell, rise) its 48
    weights and what is added; for each of the 6 of a texture cell (nothing,
    tone, stack, pulses, noise, start) its 128 and the same; then where 57
    heights of the model's picture, top to bottom, are on the axis (0 to 1)."""
    from strokes import scale

    out = []
    s, t = (np.load(f"{lib.CACHE}/{n}.npz") for n in ("strokes", "textures"))
    for z, k, parts in ((s, "s2", ("k", "l")), (t, "s4", ("k", "s"))):
        W = np.concatenate([z[f"{k}_{p}w"] for p in parts])
        b = np.concatenate([z[f"{k}_{p}b"] for p in parts])
        # The reading is of (value - mean) / SD.
        W = W / z[f"{k}_sd"]
        out.append(np.c_[W, b - W @ z[f"{k}_m"]])
    y = scale()
    # The picture ends near 16 kHz, a little over the axis.
    hz = 100 * 150 ** np.linspace(-0.4, 1.013, 4000)
    at = np.linspace(0, 1, STROKE_ROWS + 1)
    out.append(np.log(np.interp(at, y(hz)[::-1], hz[::-1]) / 100) / np.log(150))
    return out


def write_layers():
    out = b"".join(np.asarray(b, "<f4").tobytes() for b in layers())
    with open(os.path.join(os.path.dirname(os.path.abspath(__file__)), "v3-layers.bin"), "wb") as f:
        f.write(out)
    print(len(out), "bytes")


def read_layers(s2, s4, table):
    """One window's strokes [n, 5] (time in s and place on the axis of both
    ends, strength) and textures [18, 4, BANDS] (stack, pulses, noise, start).
    The app's version is oversample-ipc/src/layers.rs."""
    A, B, at = table
    c, h, w = s2.shape
    k = np.einsum("oc,crt->ort", A[:, :c], s2) + A[:, c][:, None, None]
    p = np.exp(k[:4] - k[:4].max(0))
    p /= p.sum(0)
    axis = lambda y: np.interp(y, np.arange(h + 1), at)
    out = []
    line = p[1]
    above, below = np.pad(line, ((1, 0), (0, 0)))[:-1], np.pad(line, ((0, 1), (0, 0)))[1:]
    for r, t in np.argwhere((line > LEAST) & (line >= above) & (line > below)):
        y = r + 0.5 + np.clip(k[4, r, t], -0.7, 0.7)
        # `rise` is over 0.1 s, as a share of the picture's height. A line is
        # drawn a little longer than its cell, so it joins the next one.
        half = 0.575 * 3 / w
        d = np.clip(k[5, r, t] / 0.1 * half * h, -2.5, 2.5)
        m = (t + 0.5) / w * 3
        out.append((m - half, axis(y + d), m + half, axis(y - d), (line[r, t] - LEAST) / (1 - LEAST)))
    # A click's cells one over the other are one stroke.
    for t in range(w):
        r = 0
        while r < h:
            r0 = r
            while r < h and p[2, r, t] > LEAST:
                r += 1
            if r - r0 >= 3:
                m = (t + 0.5) / w * 3
                out.append((m, axis(r), m, axis(r0), (p[2, r0:r, t].mean() - LEAST) / (1 - LEAST)))
            r += 1
    c, h, w = s4.shape
    k = np.einsum("oc,crt->ort", B[:, :c], s4) + B[:, c][:, None, None]
    p = np.exp(k[:5] - k[:5].max(0))
    p /= p.sum(0)
    p = np.stack([p[2], p[3], p[4], 1 / (1 + np.exp(-k[5]))])
    y = np.interp((np.arange(BANDS) + 0.5) / BANDS, at[::-1], np.linspace(h, 0, STROKE_ROWS + 1))
    return np.array(out, np.float32).reshape(-1, 5), p[:, np.clip(y.astype(int), 0, h - 1)].transpose(2, 0, 1)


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
    import layers as earlier

    s, got, at = earlier.session(gpu=False), np.fromfile(f"{folder}/layers.f32", "<f4"), 0
    for w in x:
        s2, s4 = s.run(["s2", "s4"], {"input": w[None]})
        lines, tex = read_layers(s2[0], s4[0], layers())
        n = int(got[at])
        t = got[at + 1 :][: tex.size].reshape(tex.shape)
        at += 1 + tex.size
        own = got[at : at + 5 * n].reshape(-1, 5)
        at += 5 * n
        order = lambda a: a[np.lexsort(np.round(a[:, [1, 0]], 3).T)]
        far = np.abs(order(own) - order(lines)).max() if n == len(lines) else np.nan
        print(f"textures: largest difference {np.abs(t - tex).max():.5f}; strokes: {n} and {len(lines)}, largest difference {far:.5f}")


if __name__ == "__main__":
    if len(sys.argv) > 2 and sys.argv[1] == "check":
        check(sys.argv[2])
    elif sys.argv[1:] == ["regions"]:
        marks_and_regions()
    elif sys.argv[1:] == ["layers"]:
        write_layers()
    else:
        write()
