"""Clips and readings for the drawing prototype.

  python tracks.py look            print each candidate's regions over time
  python tracks.py build OUT_DIR   write OUT_DIR/clips/*.mp3 and OUT_DIR/tracks.js

Readings are made as the app could make them: the model runs every 0.67 s (on
the CPU), and each 0.33 s moment is the mean of the middle steps that cover
it. At a file's ends, where no middle step covers a moment, the edge steps are
used.
"""

import json
import os
import subprocess
import sys

import numpy as np

import bundle
import lib
from decode import labels
from extract import B, X

# In the order of regions.txt.
REGIONS = ["insects", "music", "rain", "rumble", "clicks", "motors", "dawn", "calls", "crowd", "quiet"]
NB, BD, SE = f"{X}/no-bat-sounds/sounds", f"{X}/bat-demo-sounds/sounds", f"{X}/sound-event-sounds/sounds"
# id: (file, name shown, start in seconds)
CLIPS = {
    "pauraque": (f"{NB}/XC1083752 - Pauraque - Nyctidromus albicollis.wav", "Pauraque", 4),
    "cricket": (f"{NB}/XC1184660 - Two-spotted Cricket - Gryllus bimaculatus.wav", "Two-spotted cricket", 6),
    "conehead": (f"{NB}/XC1182137 - Bog Bush-cricket - Metrioptera brachyptera.wav", "Bog bush-cricket", 2),
    "bullfrog": (f"{NB}/XC1083971 - American Bullfrog - Aquarana catesbeiana.wav", "American bullfrog", 4),
    "jaguar": (f"{BD}/XC992981 - Jaguar - Panthera onca.mp3", "Jaguar", 4),
    "penguin": (f"{BD}/XC540767 - Gentoo Penguin - Pygoscelis papua.mp3", "Gentoo penguin", 4),
    "badger": (f"{NB}/XC1028084 - European Badger - Meles meles.wav", "European badger, rustling", 34),
    "monkey": (f"{NB}/XC1083798 - Brown-headed Spider Monkey - Ateles fusciceps.wav", "Spider monkey", 4),
    "bat": (f"{BD}/XC1070349 - Hammer-headed Fruit Bat - Hypsignathus monstrosus.wav", "Hammer-headed fruit bat", 1),
    "grasshopper": (f"{NB}/XC1174013 - Common Straw Grasshopper - Euchorthippus declivus.wav", "Common straw grasshopper", 34),
    "stenobothrus": (f"{NB}/XC1172609 -  - Stenobothrus lineatus.wav", "Stripe-winged grasshopper", 3),
    "hexacentrus": (f"{NB}/XC874892 -  - Hexacentrus unicolor.wav", "Hexacentrus bush-cricket", 2),
    "jacobin": (f"{NB}/XC1083732 - White-necked Jacobin - Florisuga mellivora.wav", "White-necked jacobin", 12),
    "dawn": (f"{B}/POW/data#Recording_1_Segment_10", "Dawn chorus, Pennsylvania", 20),
    "thrush": (f"{B}/POW/data#Recording_2_Segment_02", "Wood thrush and chickadee", 185),
    "warblers": (f"{B}/POW/data#Recording_2_Segment_04", "Thrush, ovenbird, chickadee", 245),
    "towhee": (f"{B}/POW/data#Recording_4_Segment_08", "Eastern towhee", 285),
    "crows": (f"{B}/POW/data#Recording_1_Segment_27", "Crows and a cardinal", 186),
    "sparrow": (f"{B}/HSN/data#HSN_025", "White-crowned sparrow", 201),
    "people": (f"{SE}/Group discussion 1.ogg", "People talking", 4),
    "rain": (f"{SE}/RAIN-1.ogg", "Rain", 4),
    "river": (f"{SE}/Shallow small river with stony riverbed.ogg", "Small river", 2),
    "wind": (f"{SE}/Howling wind.ogg", "Howling wind", 108),
    "thunder": (f"{SE}/Summer thunderstorm in the woods.ogg", "Thunderstorm", 4),
    "guitar": (f"{SE}/Fall Rain (Antti Luode).mp3", "Music", 20),
}
LEN = 12
TAU = 0.03


def readings(s, x, start, end):
    """Per 0.33 s moment from `start` to `end` s: the regions' shares, axis
    values, and the 22 details of `inside.py` (two traits for each region, then
    the place on the two directions of movement), how far it is out on each of
    the marks (`marks` of `bundle.py`); and per window its middle time
    and its top 3 classes with their confidences."""
    d, rg, ins = (np.load(f"{lib.CACHE}/{n}.npz") for n in ("axes", "regions", "inside"))
    first = max(0, int(np.floor((start - 2.5) * 3)) // 2 * 2)
    last = int(min((len(x) - lib.WIN) / lib.RATE, end) * 3)
    at = list(range(first, last + 1, 2))
    w = np.stack([x[int(i / 3 * lib.RATE) : int(i / 3 * lib.RATE) + lib.WIN] for i in at])
    steps, top, conf = [], [], []
    for i in range(0, len(w), 12):
        _, st, _, t, c = lib.run(s, w[i : i + 12])
        steps.append(st), top.append(t), conf.append(c)
    v = lib.prep(np.concatenate(steps)) - d["place"]
    mid = range(lib.STEPS)[lib.MIDDLE]
    out = []
    for m in range(int(start * 3), int(end * 3)):
        near = [(j, m - i) for j, i in enumerate(at) if 0 <= m - i < lib.STEPS]
        # Past the last window (the end of a file), its last step.
        good = [(j, k) for j, k in near if k in mid] or near or [(len(at) - 1, lib.STEPS - 1)]
        out.append(np.mean([v[j, k] for j, k in good], 0))
    out = np.stack(out) - d["mean"]
    P = out @ d["axes"].T
    w, low = bundle.marks()
    far = np.clip(out @ w.T - low[:, 0], 0, bundle.FARTHEST)
    D = ((P[:, None] - rg["centers"][None]) ** 2).sum(2)
    W = np.exp(-(D - D.min(1, keepdims=True)) / TAU)
    W /= W.sum(1, keepdims=True)
    traits = np.einsum("mra,rka->mrk", P[:, None] - ins["mid"][None], ins["dirs"][:, :2] / ins["sd"][:, :2, None])
    details = np.c_[traits.reshape(len(P), -1), P @ (ins["move"] / ins["move_sd"][:, None]).T]
    pct = np.stack([np.interp(P[:, k], d["q"][k], np.linspace(0, 1, 21)) for k in range(P.shape[1])], 1)
    return W, pct, details, far, [(i / 3 + 1.5, list(zip(t.tolist(), c.tolist()))) for i, t, c in zip(at, np.concatenate(top), np.concatenate(conf))]


def path_of(p):
    if "#" in p:
        p, part = p.split("#")
        return next(os.path.join(r, f) for r, _, fs in os.walk(p) for f in fs if part in f)
    return p


def credit(p):
    j = p + ".xc.json"
    if not os.path.exists(j):
        j = p.rsplit(".", 1)[0] + ".xc.json"
    if os.path.exists(j):
        m = json.load(open(j))
        return m["rec"], f"XC{m['xc_id']}", m["url"], m["lic"]
    if "/POW/" in p:
        return "Chronister, Rhinehart, Place and Kitzes (2021)", "Dryad", "https://doi.org/10.5061/dryad.d2547d81z", "CC0 1.0"
    if "/HSN/" in p:
        return "Clapp, Kahl, Meyer, McKenna, Klinck and Patricelli (2023)", "Zenodo", "https://zenodo.org/records/7525805", "https://creativecommons.org/licenses/by/4.0/"
    idx = json.load(open(f"{X}/sound-event-sounds/index.json"))
    for m in idx if isinstance(idx, list) else idx.get("sounds", []):
        if m.get("filename") == os.path.basename(p):
            import re

            return re.sub("<[^>]+>", "", m["author"]).strip(), "Wikimedia Commons", m["source"], m["licence"]
    return "", "", "", ""


def main():
    if sys.argv[1] == "look":
        s = lib.session()
        for k, (p, name, _) in CLIPS.items():
            p = path_of(p)
            x = lib.read(p, 0, 45)
            W, *_ = readings(s, x, 0, len(x) / lib.RATE)
            a = W.argmax(1)
            print(f"{k:9s} {len(x) / lib.RATE:4.0f} s  " + " ".join("".join(REGIONS[i][0] if REGIONS[i] not in ("rumble", "clicks") else {"rumble": "u", "clicks": "k"}[REGIONS[i]] for i in a[j : j + 12]) for j in range(0, len(a), 12)), f"| mean top weight {W.max(1).mean():.2f} |", credit(p)[0][:24], credit(p)[3][-22:])
        return
    out = sys.argv[2]
    os.makedirs(f"{out}/clips", exist_ok=True)
    s = lib.session(gpu=False, threads=4)
    names = labels()[-11725:]
    rows = []
    for k, (p, name, start) in CLIPS.items():
        p = path_of(p)
        x = lib.read(p, 0, start + LEN + 4)
        end = min(start + LEN, int(len(x) / lib.RATE * 3) / 3)
        W, pct, details, far, win = readings(s, x, start, end)
        y = x[int(start * lib.RATE) : int(end * lib.RATE)]
        f = np.minimum(1, np.minimum(np.arange(len(y)), len(y) - 1 - np.arange(len(y))) / (0.02 * lib.RATE))
        y = y * f * 0.7 / np.abs(y).max()
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(lib.RATE), "-ac", "1", "-i", "-", "-b:a", "80k", f"{out}/clips/{k}.mp3"], input=y.astype(np.float32).tobytes(), check=True)
        who, src, url, lic = credit(p)
        rows.append(dict(id=k, name=name, seconds=round(end - start, 3), by=who, source=src, url=url, licence=lic,
                         marks=[{bundle.IDS[k]: round(float(m[k]), 2) for k in np.flatnonzero(m > 0.005)} for m in far],
                         w=np.round(W.astype(float), 3).tolist(), details=np.round(details.astype(float), 2).tolist(), axes=np.round(pct[:, :8].astype(float), 3).tolist(),
                         matches=[[round(t - start, 2), [[names[c][2], round(v, 3)] for c, v in top]] for t, top in win if start <= t < end]))  # fmt: skip
        print(k, f"{end - start:.1f} s,", len(W), "moments,", REGIONS[W.mean(0).argmax()], "|", ", ".join(f"{bundle.IDS[k]} {(far[:, k] > 0.35).sum()}" for k in np.argsort(-(far > 0.35).sum(0))[:4] if (far[:, k] > 0.35).any()), "|", who, "|", lic, flush=True)
    with open(f"{out}/tracks.js", "w") as f:
        f.write("// Made by batchi/research/latent-decode/tracks.py\nwindow.TRACKS = [\n" + ",\n".join(json.dumps(r, ensure_ascii=False) for r in rows) + "\n];\n")


if __name__ == "__main__":
    main()
