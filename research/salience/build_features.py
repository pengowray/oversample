"""The features and sources of build.py's recordings, for viewer/features.html.

  python build_features.py      -> viewer/clips/<id>-features.bin, <id>-kinds.png,
                                   <id>-why0.png, <id>-why1.png and features.js

A .bin has, for each feature and moment: here (0 to 255), change (-127 to 127)
and the value itself (float32). Then for each source: its curves (0 to 255) and
its own part of the spectrogram [96, moments]. Last, at 100 a second, how loud each
source and each of 4 frequency bands is. features.js says what is where, and has the
starts of sounds (events.py).
"""

import json
import os
import warnings

import numpy as np
from PIL import Image

import build
import events
import features as F
import maps
import sources
import tracing
from maps import CACHE, layers

OUT = build.OUT
CURVES = ["sure", "here", "place", "loud", "stand", "tone", "stack", "pulses", "noise"]
KIND_COLOUR = np.array([[232, 232, 238], [192, 139, 255], [180, 227, 61], [92, 200, 255]]) / 255  # as textures.py


def tells(r):
    """How much the mean of each feature in an excerpt tells about its kind of
    recording: normalised mutual information, as in Nolasco et al. 2026 (nearest
    neighbours, k = 3), less what shuffled labels give."""
    from scipy.special import digamma
    from scipy.stats import rankdata

    y = np.unique(r["group"], return_inverse=True)[1]
    rng = np.random.default_rng(2)
    p = np.bincount(y) / len(y)
    H = -(p * np.log(p)).sum()

    def mi(x, y, k=3):
        n, own, m, size = len(x), np.zeros(len(x)), np.zeros(len(x)), np.zeros(len(x))
        for c in np.unique(y):
            i = np.where(y == c)[0]
            if len(i) <= k:
                continue
            d = np.sort(np.abs(x[i][:, None] - x[i][None]), 1)[:, k]
            own[i], size[i] = digamma(k), len(i)
            m[i] = [(np.abs(x - v) < max(q, 1e-12)).sum() for v, q in zip(x[i], d)]
        ok = size > 0
        return digamma(ok.sum()) + own[ok].mean() - digamma(size[ok]).mean() - digamma(np.maximum(m[ok], 1)).mean()

    out = []
    for x in r["mean"].T:
        # Equal values get equal ranks. The excerpts are in the order of their kinds,
        # so any other order of equal values would give the kind away.
        x = rankdata(x) / len(x) + rng.uniform(0, 1e-6, len(x))
        out.append(max(0, mi(x, y) - np.mean([mi(x, rng.permutation(y)) for _ in range(8)])) / H)
    return np.array(out)


def main():
    s, after = layers.session(), tracing.runner(tracing.AFTER)
    r = np.load(F.FILE)
    ref = np.load(f"{CACHE}/reference.npz")
    t = tells(r)
    about = dict(
        fps=F.FPS,
        curves=CURVES,
        excerpts=int(len(r["mean"])),
        kinds=sorted(set(r["group"].tolist())),
        features=[dict(id=f.id, name=f.name, model=f.model, kind=f.kind, unit=f.unit, of=f.of, band=f.band, tells=round(float(t[i]), 3), lasts=None if np.isnan(r["lasts"][i]) else round(float(r["lasts"][i]), 2)) for i, f in enumerate(F.FEATURES)],
        together=[[int(j) for j in np.where(row > 0.5)[0] if j != i] for i, row in enumerate(r["together"])],
        recordings={},
    )
    for k in build.CLIPS:
        d = np.load(f"{CACHE}/{k}.npz")
        x, a, b = d["x"], int(d["a"]), int(d["b"])
        V, more = F.read(s, x)
        here, change = F.score(V)
        L = maps.spectrum(x)
        nov = maps.novelty(s, x, 1, more["stages"])
        both = maps.both(L, maps.surprise(x, 1, L), nov["s4"])
        src = sources.find(V, more, L, both, split=build.CLIPS[k][3] == 1)
        lo, hi = a * F.FPS // maps.FPS, b * F.FPS // maps.FPS
        cut = lambda m: m[..., lo:hi]
        u8 = lambda m: np.round(np.clip(cut(m), 0, 1) * 255).astype(np.uint8).tobytes()
        blob = u8(here) + np.round(np.clip(cut(change), -1, 1) * 127).astype(np.int8).tobytes()
        blob += b"\0" * (-len(blob) % 4) + cut(V).astype("<f4").tobytes()
        src = [q for q in src if cut(q["here"]).mean() > 0.05]
        for q in src:
            blob += u8(np.stack([q["sure"], q["here"], q["place"], q["loud"], q["stand"], *q["kinds"]])) + u8(q["mine"])
        # What must move with the sound. The maps' windows see a sound 20 ms before
        # it starts, so the levels are moved by that.
        P = maps.presence(L)
        near = np.minimum(np.arange(P.shape[1]) * F.FPS // maps.FPS, V.shape[1] - 1)

        def quick(m):
            m = np.roll(m, 2)[a:b]
            return np.round(np.clip(m / (np.quantile(m, 0.98) + 1e-6), 0, 1) * 255).astype(np.uint8).tobytes()

        cut_events = lambda E: [[round(t - a / maps.FPS, 4), round(p, 2), round(y, 3), round(q, 2)] for t, p, y, q in E if 0 <= t - a / maps.FPS < (b - a) / maps.FPS]
        for q in src:
            share = q["share"][:, near] * (q["here"][near] > 0.5)
            blob += quick((P * share).mean(0))
        E = events.bands(x, L)
        shares = np.stack([q["share"][:, near] for q in src]) if src else np.zeros((0, 96, len(near)))
        there = np.stack([(q["here"][near] > 0.5) * 1.0 for q in src]) if src else np.zeros((0, len(near)))
        starts = [cut_events(e) for e in events.owners(E, shares, there)]
        for lo_, hi_ in events.BANDS:
            blob += quick(P[(maps.HZ >= lo_) & (maps.HZ < hi_)].mean(0))
        open(f"{OUT}/clips/{k}-features.bin", "wb").write(blob)
        list_ = []
        for q, h in zip(src, starts):
            list_.append(dict(id=q["id"], name=q["name"], group=q["group"], hits=h))
        # What the 4th stage says is in each cell.
        kinds = more["kinds"]
        y = np.clip(maps.heights(14).round().astype(int), 0, 13)
        rgb = np.einsum("krt,kc->rtc", kinds[1:5] ** 1.5, KIND_COLOUR)[y][::-1]
        c0, c1 = round(a / maps.FPS * 6), round(b / maps.FPS * 6)
        Image.fromarray((np.clip(rgb[:, c0:c1], 0, 1) * 255).astype(np.uint8)).save(f"{OUT}/clips/{k}-kinds.png")
        # Which parts of the picture the two surest species rest on.
        a4 = more["stages"]["s4"][0] * ref["s4_sd"][:, :, None]
        W3 = more["full"]
        top = np.argsort(-W3.max(0))[:2]
        for j, c in enumerate(top):
            n = a4.shape[-1]
            total, w = np.zeros((14, n)), np.zeros(n) + 1e-6
            for p in range(0, max(1, n - 17), 6):
                one = a4[..., p : p + 18] + ref["s4_mean"]
                if one.shape[-1] < 18:
                    break
                g = np.hanning(20)[1:-1]
                total[:, p : p + 18] += tracing.occlude(after, one, c, ref["s4_mean"]) * g
                w[p : p + 18] += g
            m = np.clip(total / w / 1.5, 0, 1)[y][::-1]
            Image.fromarray((m[:, c0:c1] * 255).astype(np.uint8)).save(f"{OUT}/clips/{k}-why{j}.png")
        about["recordings"][k] = dict(moments=hi - lo, species=more["names"], sure=[round(float(W3[:, c].max()), 2) for c in np.argsort(-W3.max(0))[: F.SPECIES]], sources=list_, starts=[cut_events(e) for e in E])
        print(k, more["names"], about["recordings"][k]["sure"])
        print("   starts:", {q["name"]: len(h) for q, h in zip(src, starts)}, [len(e) for e in about["recordings"][k]["starts"]])
        for q in src:
            h = cut(q["here"])
            e = np.flatnonzero(np.diff(np.r_[0, h > 0.5, 0].astype(int))) / F.FPS
            print(f"   {q['name']:18s} " + ", ".join(f"{p:.1f} to {v:.1f} s" for p, v in zip(e[::2], e[1::2])))
    with open(f"{OUT}/clips/features.js", "w") as f:
        f.write("window.FEATURES = " + json.dumps(about) + ";\n")


if __name__ == "__main__":
    warnings.filterwarnings("ignore")
    main()
