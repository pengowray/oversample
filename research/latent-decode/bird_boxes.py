"""Which "Bird sp." boxes are not birds: rules that hide them, compared.

  python -I bird_boxes.py run       the models over the recordings (hours on a
                                    CPU). Adds to CACHE/bird_boxes.json, and
                                    goes on where an earlier run stopped
  python -I bird_boxes.py sounds PROGRAM    the app's boxes of the animals,
                                    for the rules with frequencies
  python -I bird_boxes.py files A.wav ...   the boxes of whole recordings
  python -I bird_boxes.py > bird_boxes.txt

Needs onnxruntime, onnx, numpy and soundfile (~/.cache/oversample-research/
birdnet-v3/venv). Boxes are Just-Bird's from a confidence of 0.3, one per
phrase (the app's defaults), made by the BirdNET demo's graph, which has the
window fusion of oversample-ipc/src/classifier/boxes.rs in it. Scores are
BirdNET+ V3.0's on 3 s windows every 1.5 s, named as src/classifier/boxes.rs
does it.

animals  recordings of an insect, frog, mammal or reptile (no-bat-sounds and
         iNaturalist), the first 12 s. A bird may sing in some of them.
birdset  24 s round each window of BirdSet's HSN and POW mornings (16,560
         windows) whose top class is such an animal from 0.25. Birds were
         marked by hand there, with times and frequencies.
mixed    6 s of marked birds (HSN, POW) and 6 s of an animal, added at three
         levels. A box of the mixture is the bird's when it fits a box of the
         bird's part on its own at least as well as one of the animal's part.
         Only animals that the model names on their own from 0.25, and for half
         of the pairs a bird that it does not name on its own. So the shares
         are for recordings like that, not for all.
"""

import glob
import json
import os
import struct
import subprocess
import sys
import time

import numpy as np

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lib
from decode import PRUNED, labels
from extract import B, X, kind

OUT = f"{lib.CACHE}/bird_boxes.json"
SOUND = f"{lib.CACHE}/bird_boxes_sounds.json"
JUST_BIRD = os.path.expanduser("~/.cache/oversample-research/birdbox/rawcheck/demo.onnx")
HOP = lib.WIN // 2
NAME_FROM = 0.35  # boxes::NAME_FROM
MIN = 0.25  # the default minimum confidence of BirdNET+ V3.0
SOUNDS = ("Anthropogenic", "Geophony", "Music")
LEVELS = (-10, 0, 10)  # of the animal against the bird, dB
PAIRS = 300


# ---- models -----------------------------------------------------------------


class Models:
    def __init__(self, threads=4):
        import onnx
        import onnxruntime as ort

        self.v3 = lib.session(gpu=False, threads=threads)
        # The last layer, as head() of ../species-map/project_v3.py has it.
        part = {i.name: onnx.numpy_helper.to_array(i) for i in onnx.load(PRUNED).graph.initializer if i.name in ("head.weight_stored_fp16", "head.bias", "scalar_tensor_default")}
        self.W, self.b, self.s = part["head.weight_stored_fp16"].astype(np.float32), part["head.bias"].astype(np.float32), float(part["scalar_tensor_default"])
        o = ort.SessionOptions()
        o.intra_op_num_threads = threads
        self.jb = ort.InferenceSession(JUST_BIRD, o, providers=["CPUExecutionProvider"])

    def boxes(self, x):
        """[start, end, low, high, confidence] of each box, as drawn."""
        r = self.jb.run(None, {"audio": x.astype(np.float32), "conf": np.array([0.3], np.float32), "song_gap": np.array([0.05], np.float32)})[0]
        return [[round(float(v), 3) for v in (*b[:4], b[5])] for b in r[np.argsort(r[:, 0])]]

    def windows(self, x, near=None):
        """[start, end, [[class, confidence, steps heard]]] of the windows on
        the 1.5 s grid, those that overlap the boxes `near`."""
        last = max(0, -(-(len(x) - lib.WIN) // HOP))
        at = [k * HOP for k in range(last + 1) if k == 0 or len(x) - k * HOP >= lib.RATE]
        if near is not None:
            at = [a for a in at if any(b[0] < a / lib.RATE + 3 and b[1] > a / lib.RATE for b in near)]
        out = []
        for a in at:
            w = np.zeros(lib.WIN, np.float32)
            p = x[a : a + lib.WIN]
            w[: len(p)] = p
            if not w.any():
                continue
            pred, _, grid = self.v3.run(["predictions", "embeddings", "grid"], {"input": w[None]})
            steps = lib.gmean(grid, 2).transpose(0, 2, 1)[0]
            top = np.argsort(-pred[0])[:10]
            z = 5 * (steps.astype(np.float32) @ self.W[top].T + self.b[top]) / self.s
            under = np.full((9, 1), 2.0)
            under[[0, 8]] = 0  # birdnet-worker/src/v3.rs, heard_in
            heard = z >= z.max(0) - under
            out.append([a / lib.RATE, min(a + lib.WIN, len(x)) / lib.RATE, [[int(c), round(float(pred[0, c]), 4), int(sum(1 << k for k in range(9) if heard[k, i]))] for i, c in enumerate(top)]])
        return out


# ---- recordings ---------------------------------------------------------------


def animals():
    """(name, group, path) of recordings of one animal that is not a bird."""
    out = []
    for p in sorted(glob.glob(f"{X}/no-bat-sounds/sounds/XC*.wav")):
        g = kind(p)
        if g in ("insects", "frogs", "mammals"):
            out.append((os.path.basename(p)[:-4], g, p))
    group = {"frogs": "frogs", "insects": "insects", "grasshoppers": "insects", "land mammals": "mammals", "other": "reptiles"}
    for r in json.load(open(f"{X}/talking-clips/sample.json")):
        p = f"{X}/talking-clips/audio/{r['file']}"
        if r["stratum"] in ("random", "other_loud") and os.path.exists(p):
            out.append((f"{r['species']} ({r['file'].rsplit('.', 1)[0]})", group[r["group"]], p))
    return out


def parquet(path, want):
    """Columns of a small Parquet file (Snappy, plain or dictionary pages)."""

    class Thrift:
        def __init__(s, b, i=0):
            s.b, s.i = b, i

        def u(s):
            r = k = 0
            while True:
                c = s.b[s.i]
                s.i, r, k = s.i + 1, r | (c & 127) << k, k + 7
                if c < 128:
                    return r

        def take(s, n):
            s.i += n
            return s.b[s.i - n : s.i]

        def val(s, t):
            if t in (1, 2):
                return t == 1
            if t in (4, 5, 6):
                n = s.u()
                return n >> 1 ^ -(n & 1)
            if t == 12:
                out, f = {}, 0
                while h := s.take(1)[0]:
                    f = f + (h >> 4) if h >> 4 else s.val(4)
                    out[f] = s.val(h & 15)
                return out
            if t in (9, 10):
                h = s.take(1)[0]
                n = h >> 4 if h >> 4 < 15 else s.u()
                return list(s.take(n)) if h & 15 in (1, 2) else [s.val(h & 15) for _ in range(n)]
            return s.take(s.u()) if t == 8 else s.take({3: 1, 7: 8}[t])

    def snappy(b):
        t, o = Thrift(b), bytearray()
        t.u()
        while t.i < len(b):
            c = t.take(1)[0]
            n = c >> 2
            if c & 3 == 0:
                o += t.take(1 + (n if n < 60 else int.from_bytes(t.take(n - 59), "little")))
                continue
            if c & 3 == 1:
                n, d = (n & 7) + 3, (c >> 5) << 8 | t.take(1)[0]
            else:
                d = int.from_bytes(t.take(2 if c & 3 == 2 else 4), "little")
            for _ in range(n + 1):
                o.append(o[-d])
        return bytes(o)

    def runs(b, w, n):
        t, out = Thrift(b), []
        while len(out) < n:
            h = t.u()
            if h & 1:
                q = int.from_bytes(t.take((h >> 1) * w), "little")
                out += [q >> j * w & (1 << w) - 1 for j in range(8 * (h >> 1))]
            else:
                out += [int.from_bytes(t.take((w + 7) // 8), "little")] * (h >> 1)
        return out[:n]

    def plain(b, typ, n):
        if typ != 6:
            return np.frombuffer(b, {1: "<i4", 2: "<i8", 4: "<f4", 5: "<f8"}[typ], n).tolist()
        t = Thrift(b)
        return [t.take(struct.unpack("<I", t.take(4))[0]).decode() for _ in range(n)]

    b = open(path, "rb").read()
    meta = Thrift(b, len(b) - 8 - struct.unpack("<I", b[-8:-4])[0]).val(12)
    optional = {e[4].decode(): e.get(3) == 1 for e in meta[2]}
    out = {w: [] for w in want}
    for m in (c[3] for g in meta[4] for c in g[1]):
        name = m[3][0].decode()
        if name not in want:
            continue
        i, got, words = m.get(11, m[9]), [], None
        while len(got) < m[5]:
            t = Thrift(b, i)
            h = t.val(12)
            i = t.i + h[3]
            d = snappy(b[t.i : i]) if m[4] else b[t.i : i]
            if h[1] == 2:
                words = plain(d, m[1], h[7][1])
                continue
            n, there = h[5][1], None
            if optional[name]:
                k = struct.unpack_from("<I", d)[0]
                there, d = runs(d[4 : 4 + k], 1, n), d[4 + k :]
                n = sum(there)
            v = iter(plain(d, m[1], n) if h[5][2] == 0 else [words[j] for j in runs(d[1:], d[0], n)])
            got += [next(v) if t else None for t in there] if there else list(v)
        out[name] += got
    return out


def marked():
    """{recording: [[start, end, low, high]]} of the birds marked by hand."""
    out = {}
    for s in ("HSN", "POW"):
        r = parquet(f"{B}/{s}/{s}_metadata_test.parquet", ["filepath", "start_time", "end_time", "low_freq", "high_freq"])
        for p, *b in zip(*r.values()):
            out.setdefault(f"{s}/{p.rsplit('.', 1)[0]}", []).append(b)
    return out


def morning(rec, start, secs):
    import soundfile as sf

    s, name = rec.split("/")
    p = glob.glob(f"{B}/{s}/data/**/{name}.ogg", recursive=True)[0]
    return sf.read(p, start=int(start * lib.RATE), frames=int(secs * lib.RATE), dtype="float32", always_2d=True)[0].mean(1)


def loud(x):
    """Level of the loudest tenth of 50 ms frames."""
    n = len(x) // 1600
    e = np.sort((x[: n * 1600].reshape(n, 1600) ** 2).mean(1))
    return np.sqrt(e[-max(1, n // 10) :].mean() + 1e-12)


def mixture(rec, at, path):
    """6 s of a morning and of an animal, equally loud in their loud parts."""
    x, y = morning(rec, at, 6), lib.read(path, 0, 6)
    y = np.pad(y, (0, max(0, len(x) - len(y))))[: len(x)]
    return x / loud(x) * 0.03, y / loud(y) * 0.03


def add_at(x, y, db):
    z = x + y * 10 ** (db / 20)
    return z * min(1, 0.9 / np.abs(z).max())


def audio(key, clip):
    """The sound of a clip that was read before."""
    if key.startswith("animals/"):
        return lib.read(clip["path"], 0, 12)
    if key.startswith("birdset/"):
        _, s, name, at = key.split("/")
        return morning(f"{s}/{name}", int(at), 24)
    rec, at = clip["of"][0].split()
    return add_at(*mixture(rec, int(at), clip["of"][1]), int(key.split("/")[2]))


# ---- the run -------------------------------------------------------------------


def run():
    done = json.load(open(OUT)) if os.path.exists(OUT) else {}
    m = Models()
    kinds = np.array([r[3] for r in labels()])
    animal = ~np.isin(kinds, ("Aves", *SOUNDS))
    t0 = time.time()

    def add(key, value):
        done[key] = value
        json.dump(done, open(OUT + ".new", "w"))
        os.replace(OUT + ".new", OUT)
        print(f"{time.time() - t0:6.0f} s  {key}  {len(value['boxes'])} boxes", flush=True)

    def both(x, **more):
        boxes = m.boxes(x)
        return {"boxes": boxes, "windows": m.windows(x, boxes), **more}

    for name, group, path in animals():
        if f"animals/{name}" not in done:
            x = lib.read(path, 0, 12)
            if len(x) > lib.RATE // 2:
                add(f"animals/{name}", both(x, group=group, path=path))

    d = np.load(f"{lib.CACHE}/birdset.npz")
    top, conf, rec, start = d["top"], d["conf"], d["rec"], d["start"]
    hand = marked()
    last = {}
    for i in np.where(animal[top[:, 0]] & (conf[:, 0] >= MIN))[0]:
        r, s = str(rec[i]), max(0, int(start[i]) - 11)
        s -= s % 3
        if s - last.get(r, -99) < 12:
            continue
        last[r] = s
        key = f"birdset/{r}/{s}"
        if key not in done:
            add(key, both(morning(r, s, 24), hand=[[a - s, b - s, lo, hi] for a, b, lo, hi in hand.get(r, []) if b > s and a < s + 24]))

    # Mixtures: animals the model names on their own, and birds it is sure of.
    rng = np.random.default_rng(5)
    pool = [k for k, v in done.items() if k.startswith("animals/") and v["group"] != "reptiles" and v["boxes"] is not None and any(animal[w[2][0][0]] and w[2][0][1] >= MIN and w[0] < 3 for w in v["windows"]) and not any(kinds[c] == "Aves" and p >= 0.1 for w in v["windows"] for c, p, _ in w[2])]
    # Half of the birds are ones the model is sure of, half ones it is not.
    marks = [any(b > s and a < s + 5 for a, b, *_ in hand.get(str(r), [])) for r, s in zip(rec, start)]
    bird = ~animal[top[:, 0]] & np.array(marks)
    birds = [np.where(bird & (kinds[top[:, 0]] == "Aves") & (conf[:, 0] > 0.5))[0], np.where(bird & (conf[:, 0] < NAME_FROM))[0]]
    print(len(pool), "animals and", *map(len, birds), "windows of birds to mix")
    for n in range(PAIRS):
        a, i = done[pool[rng.integers(len(pool))]], rng.choice(birds[n % 2])
        at = max(0, int(start[i]) - 1)
        if f"mixed/{n}/{LEVELS[-1]}" in done:
            continue
        x, y = mixture(str(rec[i]), at, a["path"])
        mine = [[a - at, b - at, lo, hi] for a, b, lo, hi in hand[str(rec[i])]]
        alone = [[b for b in m.boxes(x) if any(fit(b, h) >= 0.1 or inside(b, h) > 0.5 for h in mine)], m.boxes(y)]
        for db in LEVELS:
            z = add_at(x, y, db)
            add(f"mixed/{n}/{db}", both(z, bird=alone[0], animal=alone[1], of=[f"{rec[i]} {at}", a["path"]], group=a["group"]))


def files(*paths):
    """The boxes of whole recordings, and what is best in their own windows."""
    m, names = Models(), labels()
    kinds = np.array([r[3] for r in names])
    animal = ~np.isin(kinds, ("Aves", *SOUNDS))
    for path in paths:
        x = lib.read(path)
        boxes = m.boxes(x)
        clip = {"windows": m.windows(x, boxes)}
        print(os.path.basename(path))
        for b in boxes:
            q = Box(b, clip, kinds, animal)
            says = ", ".join(f"{names[w[2][0][0]][2]} {w[2][0][1]:.2f}" for w in q.own if w[2])
            end = "has a bird's name" if q.named else "hidden" if hidden(q) else "Bird sp."
            print(f"  {b[0]:.1f} to {b[1]:.1f} s, {b[2]:.0f} to {b[3]:.0f} Hz: best bird {q.bird:.2f}; {says}: {end}")


def sounds(program):
    """The app's boxes of the animals themselves, as src/classifier/
    sound_boxes.rs finds them: of each stretch of windows with the same animal
    on top. `program` runs estimate_heard (oversample-core/src/dsp/
    sound_box.rs) on cases from its input."""
    clips = json.load(open(OUT))
    have = json.load(open(SOUND)) if os.path.exists(SOUND) else {}
    kinds = np.array([r[3] for r in labels()])
    animal = ~np.isin(kinds, ("Aves", *SOUNDS))
    p = subprocess.Popen([program], stdin=subprocess.PIPE, stdout=subprocess.PIPE)
    for key, c in clips.items():
        if key in have:
            continue
        parts = []
        for t0, t1, top in c["windows"]:
            if top and animal[top[0][0]] and top[0][1] >= MIN:
                heard = [(t0 + k / 3, t0 + (k + 1) / 3) for k in range(9) if top[0][2] >> k & 1]
                if parts and parts[-1][0] == top[0][0] and t0 - parts[-1][3] < 1.6:
                    parts[-1][2:] = t1, t0, parts[-1][4] + heard
                else:
                    parts.append([top[0][0], t0, t1, t0, heard])
        have[key] = []
        x = audio(key, c) if parts else None
        for k, t0, t1, _, heard in parts:
            y = x[int(t0 * lib.RATE) : int(t1 * lib.RATE)].astype("<f4")
            p.stdin.write((" ".join(map(str, [len(y), *(v - t0 for h in heard for v in h)])) + "\n").encode() + y.tobytes())
            p.stdin.flush()
            got = p.stdout.readline().decode().strip()
            have[key].append([k, [[t0 + float(b[0]), t0 + float(b[1]), float(b[2]), float(b[3])] for b in (b.split() for b in got.split(",") if b)]])
    json.dump(have, open(SOUND, "w"))


# ---- the rules -------------------------------------------------------------------


class Box:
    """One drawn box and what the scores say about it."""

    def __init__(self, b, clip, kinds, animal, sounds=()):
        t0, t1 = b[:2]
        self.kinds, self.animal = kinds, animal
        self.t0, self.t1, self.f0, self.f1 = b[:4]
        wins = clip["windows"]
        last = max(w[0] for w in wins) if wins else 0
        own = lambda t: min(max(0, int((t - 0.75) // 1.5)), round(last / 1.5))  # boxes::grid_windows
        a, z = (own((t0 + t1) / 2),) * 2 if t1 - t0 <= 1.5 else (own(t0 + 0.75), own(t1 - 0.75))
        self.own = [w for w in wins if a <= round(w[0] / 1.5) <= z]
        self.near = [w for w in wins if w[0] < t1 and w[1] > t0]
        self.bird = max([p for w in self.own for c, p, _ in w[2] if kinds[c] == "Aves"], default=0)
        self.birds = max([p for w in self.near for c, p, _ in w[2] if kinds[c] == "Aves"], default=0)
        self.named = self.bird >= NAME_FROM
        is_ = lambda w, m: animal[w[2][0][0]] and w[2][0][1] >= m
        self.says = lambda ws, m=MIN: [w for w in ws if is_(w, m)]
        # The animals the windows over it name, and their own boxes near it.
        said = {w[2][0][0] for w in self.says(self.near)}
        self.sounds = [q for k, qs in sounds if k in said for q in qs if q[0] < t1 + 1.5 and q[1] > t0 - 1.5]
        self.score = lambda ws, m=MIN: max([w[2][0][1] for w in self.says(ws, m)], default=0)

    def heard(self, ws, m=MIN):
        """The share of the box in which its windows hear the animal they name."""
        t = np.arange(self.t0, self.t1, 0.01) + 0.005
        on = np.zeros(len(t), bool)
        for w in self.says(ws, m):
            k = np.floor((t - w[0]) * 3).astype(int)
            on |= (k >= 0) & (k < 9) & (w[2][0][2] >> np.clip(k, 0, 8) & 1 == 1)
        return on.mean() if len(on) else 0


def shares(b, least):
    """At least `least` of the box's frequencies, in octaves, are the animal's."""
    span = np.log2(b.f1 / max(b.f0, 1))
    return any(np.log2(min(b.f1, q[3]) / max(b.f0, q[2], 1)) > least * span for q in b.sounds)


def tops(b, times=1):
    """An animal is the best match of each of its own windows, at `times` the
    best bird's score or more."""
    bird = lambda w: max([p for c, p, _ in w[2] if b.kinds[c] == "Aves"], default=0)
    return bool(b.own) and all(b.animal[w[2][0][0]] and w[2][0][1] >= times * bird(w) for w in b.own)


def hidden(b):
    """The app's rule: is_other_animal in src/classifier/boxes.rs."""
    return bool(b.says(b.near)) and tops(b)


def above(b):
    return b.score(b.own) > b.bird


RULES = {
    "any window over the box names an animal": lambda b: bool(b.says(b.near)),
    "  and scores above its best bird": lambda b: b.score(b.near) > b.bird,
    "  and above every bird over the box": lambda b: b.score(b.near) > b.birds,
    "  and every own window has one on top (THE APP)": lambda b: hidden(b),
    "    and by 1.5 times each": lambda b: len(b.says(b.near)) > 0 and tops(b, 1.5),
    "    and by 3 times each": lambda b: len(b.says(b.near)) > 0 and tops(b, 3),
    "    and heard in part of the box": lambda b: tops(b) and b.heard(b.near) > 0,
    "    and in 25% of it": lambda b: tops(b) and b.heard(b.near) >= 0.25,
    "    and in the animal's band": lambda b: hidden(b) and shares(b, 0),
    "    and with 25% of its frequencies": lambda b: hidden(b) and shares(b, 0.25),
    "    and with 50% of its frequencies": lambda b: hidden(b) and shares(b, 0.5),
    "one of its own windows does": lambda b: bool(b.says(b.own)),
    "one does, and scores above its best bird": lambda b: b.score(b.own) > b.bird,
    "  by 2 times": lambda b: b.score(b.own) > 2 * b.bird,
    "  by 4 times": lambda b: b.score(b.own) > 4 * b.bird,
    "one does, and no bird from 0.05": lambda b: bool(b.says(b.own)) and b.bird < 0.05,
    "all its own windows do": lambda b: len(b.says(b.own)) == len(b.own) > 0,
    "  and score above its best bird": lambda b: len(b.says(b.own)) == len(b.own) > 0 and b.score(b.own) > b.bird,
    "heard in part of the box": lambda b: b.heard(b.own) > 0,
    "  in 25% of it": lambda b: b.heard(b.own) >= 0.25,
    "  in 50% of it": lambda b: b.heard(b.own) >= 0.5,
    "  in 50%, and above its best bird": lambda b: b.heard(b.own) >= 0.5 and b.score(b.own) > b.bird,
    "above its best bird, and in the animal's band": lambda b: above(b) and shares(b, 0),
    "  with 25% of its frequencies": lambda b: above(b) and shares(b, 0.25),
    "  with 50% of its frequencies": lambda b: above(b) and shares(b, 0.5),
    "above its best bird, and not in another band": lambda b: above(b) and (not b.sounds or shares(b, 0)),
    "one does, from a score of 0.5": lambda b: bool(b.says(b.own, 0.5)),
}


def fit(a, b):
    """Intersection over union of two boxes, frequencies in octaves."""
    t = min(a[1], b[1]) - max(a[0], b[0])
    f = np.log2(min(a[3], b[3]) / max(a[2], b[2], 1))
    if t <= 0 or f <= 0:
        return 0.0
    area = lambda c: (c[1] - c[0]) * np.log2(c[3] / max(c[2], 1))
    return t * f / (area(a) + area(b) - t * f)


def inside(a, b):
    """The share of box `b` that is in box `a`."""
    t = min(a[1], b[1]) - max(a[0], b[0])
    f = np.log2(min(a[3], b[3]) / max(a[2], b[2], 1))
    return t * f / ((b[1] - b[0]) * np.log2(b[3] / max(b[2], 1))) if t > 0 and f > 0 else 0.0


def whose(b, clip):
    """Whose box of a mixture: "bird", "animal", or "neither" (not drawn on
    either part alone). A box with most of a box of the bird in it is its."""
    bird, animal = (max([fit(b, o) for o in clip[k]], default=0) for k in ("bird", "animal"))
    holds = any(inside(b, o) > 0.5 for o in clip["bird"])
    if max(bird, animal) < 0.2 and not holds:
        return "neither"
    return "bird" if bird >= animal or holds else "animal"


def report():
    clips = json.load(open(OUT))
    kinds = np.array([r[3] for r in labels()])
    animal = ~np.isin(kinds, ("Aves", *SOUNDS))
    sound = json.load(open(SOUND)) if os.path.exists(SOUND) else {}
    columns, split = {}, {}

    def put(name, b):
        columns.setdefault(name, []).append(b)

    for key, c in clips.items():
        part = key.split("/")[0]
        boxes = [Box(b, c, kinds, animal, sound.get(key, ())) for b in c["boxes"]]
        if part == "animals":
            # A bird scores 0.1 somewhere: there may be one.
            maybe = any(kinds[k] == "Aves" and p >= 0.1 for w in c["windows"] for k, p, _ in w[2])
            for b in boxes:
                put("animal alone, a bird scores 0.1" if maybe else "animal alone", b)
        elif part == "birdset":
            for b in boxes:
                q = [b.t0, b.t1, b.f0, b.f1]
                put("birdset, marked bird" if any(fit(q, h) >= 0.1 or inside(q, h) > 0.5 for h in c["hand"]) else "birdset, not marked", b)
        else:
            for b in boxes:
                w = whose([b.t0, b.t1, b.f0, b.f1], c)
                put(f"mixed, {w}", b)
                _, n, db = key.split("/")
                for name in (f"{int(db):+d} dB", c["group"], "a bird the model is unsure of" if int(n) % 2 else "a bird it is sure of"):
                    split.setdefault(name, {}).setdefault(w, []).append(b)
    order = sorted(columns)
    print("clips: " + ", ".join(f"{sum(k.startswith(p) for k in clips)} {p}" for p in ("animals", "birdset", "mixed")))
    for i, n in enumerate(order):
        q = columns[n]
        print(f"  {i + 1}: {n}: {len(q)} boxes, {sum(b.named for b in q)} with a bird's name, {sum(not b.named for b in q)} \"Bird sp.\"")
    print('\n"Bird sp." boxes hidden, by rule')
    print(f"  {'':46s}" + "".join(f"{i + 1:7d}" for i in range(len(order))))
    print(f"  {'there are':46s}" + "".join(f"{sum(not b.named for b in columns[n]):7d}" for n in order))
    for name, rule in RULES.items():
        print(f"  {name:46s}" + "".join(f"{sum(rule(b) for b in columns[n] if not b.named):7d}" for n in order))
    print("\nThe app's rule (is_other_animal) in the mixtures, by the animal's level, its\ngroup and the bird: boxes, \"Bird sp.\", hidden")
    for name, q in split.items():
        print(f"  {name:32s}" + "".join(f"  {w} {len(q[w]):4d} {sum(not b.named for b in q[w]):4d} {sum(hidden(b) for b in q[w] if not b.named):4d}" for w in ("animal", "bird") if w in q))


if __name__ == "__main__":
    {"run": run, "sounds": sounds, "files": files}.get("".join(sys.argv[1:2]), report)(*sys.argv[2:])
