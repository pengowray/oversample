"""Who or what is sounding: its sources, each with how sure the models are,
its frequencies, its hits, and the part of the spectrogram that is likely its own.

BirdNET+ V3.0 scores each class in 7 frequency bands of each third of a second.
That says where in the picture a source is, so the sound of two sources at the
same time can be shared between them, as far as they are in different bands.
"""

import numpy as np

import maps
from features import AT, FPS, times, to

NAMES = ["Birds", "Insects", "Frogs", "Mammals", "People", "Music", "Weather and water", "Machines"]
CLASS = {"Aves": 0, "Insecta": 1, "Amphibia": 2, "Mammalia": 3, "Music": 5, "Geophony": 6, "Anthropogenic": 7}
# Other models' word on each source, and how much it counts.
ALSO = {
    0: [("tag8", 1.5), ("region6", 0.5)],
    1: [("tag9", 1.5), ("tag10", 1.5), ("region0", 0.6)],
    2: [("tag11", 1.5), ("mark-frogs", 0.5)],
    4: [("speech", 1), ("tag0", 1), ("tag1", 1)],
    5: [("tag3", 1), ("region1", 0.8)],
    6: [("tag13", 1), ("tag14", 1.2), ("tag15", 1.5), ("tag16", 1), ("region2", 0.6), ("mark-water", 0.6), ("mark-wind", 0.6)],
    7: [("tag17", 1), ("tag18", 1), ("region5", 0.8), ("mark-machines", 0.5)],
}
# As BANDS in ../latent-decode/bands.py, highest first.
HEARD = ((5000, 15000), (5000, 10000), (3000, 6800), (1900, 4200), (1300, 2700), (500, 2000), (0, 900))
SURE = 0.3  # from here a source is there


def groups(rows):
    g = np.array([CLASS.get(r[3], -1) for r in rows])
    g[[("uman" in r[2] or r[1] == "Homo sapiens") for r in rows]] = 4
    return g


def hold(p, sure=SURE):
    """1 while a source is there. It stays through its own pauses: until it has
    been silent 2.5 times as long as its pauses usually are, 2 to 8 s. The
    answer at a moment uses only the sound before it."""
    out, last, gaps, on = np.zeros(len(p)), None, [], False
    for t, v in enumerate(p):
        if v >= sure:
            if last is not None and t - last > FPS * 0.3:
                gaps.append((t - last) / FPS)
            last, on = t, True
        elif on and (t - last) / FPS > np.clip(2.5 * np.median(gaps[-6:]) if gaps else 3, 2, 8):
            on = False
        out[t] = on
    return out


def subjects(more, g, z, head, split):
    """What is in the recording: (group, class or None, evidence [thirds],
    bands [7, thirds]). An animal that BirdNET is over half sure of is a source of
    its own. Two species that it hears at the same times in the same bands are one
    sound, and the surer name is used."""
    W3, full, use = more["windows"], more["full"], more["use"]
    W, b, s = head
    out = []
    for k in range(8):
        c = np.where(g == k)[0]
        c = c[np.argsort(-full[:, c].max(0))]
        if not len(c):
            continue
        kept = []
        for j in c[:12]:
            if kept and not (split and k < 4 and full[:, j].max() > 0.5 and len(kept) < 4):
                break
            step = z[..., j]
            near = 1 / (1 + np.exp(-2 * (step - step.max(1, keepdims=True) + 2)))
            sure = use(W3[:, j][:, None, None] * near[..., None])[:, 0]
            # W is linear on the pooled values, so it also scores one cell.
            cell = use(5 * (np.einsum("v,wvbk->wkb", W[j], more["grid"].astype(np.float32)) + b[j]) / s)
            band = 1 / (1 + np.exp(-(cell - cell.max(1, keepdims=True) + 3)))
            m = (sure[:, None] * band).ravel()
            if any(np.corrcoef(m, q[3])[0, 1] > 0.6 for q in kept):
                continue
            kept.append((j, sure, band, m))
        alone = split and k < 4 and full[:, c[0]].max() > 0.5
        out += [(k, j if alone else None, sure, band) for j, sure, band, _ in kept]
    return out


def find(V, more, L, both, split=True):
    """V: features.read's values. L, both: maps of the same sound. `split`: an
    animal's species is a source. Returns a list of dicts with arrays of FPS a
    second, and `mine` [96 rows, moments]."""
    from decode import labels

    n = V.shape[1]
    W3 = more["windows"]
    rows = labels()[-W3.shape[1] :]
    g = groups(rows)
    z = times.group_scores(more["raw"].reshape(-1, 1280))[2].reshape(len(W3), 9, -1)
    found = subjects(more, g, z, head(), split)
    lev, sal = (to(m, maps.FPS, n) for m in (maps.presence(L), both))
    cover = np.stack([(maps.HZ >= lo) & (maps.HZ < hi) for lo, hi in HEARD]).astype(float)
    sure, weight = np.zeros((len(found), n)), np.zeros((len(found), 96, n))
    for i, (k, one, p, band) in enumerate(found):
        sure[i] = more["third"](p[:, None])[0]
        # Other models know the group only, so they can't tell its species apart.
        for name, much in ALSO.get(k, []) if sum(q[0] == k for q in found) == 1 else []:
            sure[i] = np.maximum(sure[i], np.clip(V[AT[name]] * much, 0, 1))
        weight[i] = (cover[:, :, None] * more["third"](band)[:, None]).max(0)
        if k > 5:  # BirdNET has few classes of these, and their sound can be anywhere
            weight[i] = np.maximum(weight[i], 0.5)
    share = weight * (sure[:, None] ** 2)
    share /= share.sum(0, keepdims=True) + 0.02
    pos = np.arange(96) / 95
    out = []
    kinds = to(more["kinds"][1:5].reshape(4 * 14, -1), 6, n).reshape(4, 14, n)
    y = np.clip(maps.heights(14).round().astype(int), 0, 13)
    for i, (k, one, *_) in enumerate(found):
        h = hold(sure[i])
        if h.mean() < 0.05:
            continue
        mine = lev * share[i]
        much = (sal * share[i]) ** 2
        total = much.sum(0)
        place = np.where(total > 1e-3, (pos[:, None] * much).sum(0) / (total + 1e-9), np.nan)
        ok = ~np.isnan(place)
        if not ok.any():
            continue
        place = np.interp(np.arange(n), np.where(ok)[0], place[ok])
        loud = mine.mean(0)
        loud = loud / (np.quantile(loud, 0.98) + 1e-6)
        stand = np.sort(sal * share[i], 0)[-6:].mean(0)
        # Hits: peaks of what stands out, at least 80 ms apart.
        d = np.maximum(0, np.diff(stand, prepend=stand[0]))
        hits = [t for t in range(1, n - 1) if d[t] > 0.25 and d[t] >= d[max(0, t - 2) : t + 3].max()]
        mk = np.einsum("krt,rt->kt", kinds[:, y], mine) / (mine.sum(0) + 1e-3)
        name = NAMES[k] if one is None else rows[one][2] or rows[one][1]
        out.append(dict(name=name, group=NAMES[k], id=k, sure=sure[i], here=h, place=place, loud=np.clip(loud, 0, 1), stand=np.clip(stand / 1.5, 0, 1), hits=hits, hit=[float(min(1, d[t])) for t in hits], kinds=mk, mine=mine, share=share[i]))
    return out


def head():
    from decode import PRUNED
    from project_v3 import head as h

    return h(PRUNED)
