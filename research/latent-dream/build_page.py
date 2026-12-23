"""Writes the sounds, pictures and numbers of the listening page.

  python build_page.py [address of the slider page]
                            (after species.py, spots.py, real.py, compare.py)

page/index.html is written by hand. The rest comes from here and is not in git:
data.js, noise.js, the sounds as MP3 in base64 (sounds-1.js, sounds-2.js) and
all the pictures in one (pics.webp). The synthesizer's songs are not stored as
sound: data.js has their settings and page/synth.js plays them.
"""

import base64
import glob
import json
import os
import subprocess
import sys

import matplotlib
import numpy as np
import torch
from compare import APP, faint_noise, level, windows
from dream import DEV, HERE, OUT, RATE, Ears, labels, once, reading, spec
from build_explore import write_noise
from judge import Perch, ort
from PIL import Image
from sing import shifted
from song import Player
from species import SPECIES
from spots import REGIONS, targets_of

PAGE = os.path.join(HERE, "page")
SONGS = ["song", "song-seed1"]
SPARSE = ["keep3", "keep1"]
FIRST = ["plain", "clean", "synth"]  # the first round, shown for two species
FIRST_OF = ["Cyanocitta cristata", "Strix aluco"]
KINDS = {"Birds": None, "Frogs and toads": ["Lithobates catesbeianus", "Pseudacris crucifer", "Lithobates clamitans", "Dryophytes versicolor", "Anaxyrus americanus"], "Insects": ["Oecanthus fultoni", "Pterophylla camellifolia"], "Mammals": ["Canis latrans"]}
COLUMNS = 12  # of pictures in pics.webp
sounds, settings, ids, pics = {}, {}, [], []


def picture(name, x):
    """Adds the picture (0 to 15 kHz, 60 dB) of one sound."""
    S = 20 * np.log10(spec(torch.tensor(np.asarray(x, np.float32))[None])[0].numpy()[:481] + 1e-9)
    c = matplotlib.colormaps["magma"](np.clip((S - S.max() + 60) / 60, 0, 1))[::-1, :, :3]
    ids.append(name)
    pics.append(Image.fromarray((c * 255).astype(np.uint8)).resize((400, 200), Image.LANCZOS))


def write(name, x, z=None):
    """Adds one sound: as settings of the synthesizer, or as MP3."""
    picture(name, x)
    if z is not None:
        settings[name] = [round(float(v), 3) for v in z]
        return
    x = level(x) * 2
    x = x * min(1, 0.8 / np.abs(x).max())
    mp3 = subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", "1", "-i", "-", "-b:a", "128k", "-f", "mp3", "-"], input=x.astype(np.float32).tobytes(), capture_output=True, check=True)
    sounds[name] = base64.b64encode(mp3.stdout).decode()


def load(pattern):
    out = {}
    for p in sorted(glob.glob(f"{OUT}/{pattern}")):
        d = np.load(p)
        once([*out, *d["names"]], p)
        for k, n in enumerate(d["names"]):
            out[str(n)] = {f: d[f][k] for f in d.files if len(d[f]) == len(d["names"])}
    return out


def main():
    scores = json.load(open(f"{OUT}/compare.json"))
    common = {r["scientific_name"]: r["common_name"] for r in labels()}

    def cell(n, m):
        x, s = load(f"species_{m}_[0-9]*.npz").get(n), next((r for r in scores[m] if r["name"] == n), None)
        if x is None:
            return None
        id = f"{n.replace(' ', '-').lower()}-{m}"
        write(id, x["x"], x["z"] if m in SONGS else None)
        c = dict(id=id, v3=round(s["v3"], 3), v2=round(s["v2"], 3), rank=s["perch_rank"], first=s["perch_top"][0][0])
        return c | ({"src": str(x["src"])} if "src" in x else {})

    # The song both BirdNETs like best comes first.
    named = [s[0] for s in SPECIES if any(r["name"] == s[0] for r in scores["song"])]
    group = {n: g for g, ns in KINDS.items() for n in ns or []}
    species = []
    for n in named:
        tries = {m: load(f"species_{m}_[0-9]*.npz").get(n) for m in SONGS}
        best = sorted((m for m in SONGS if tries[m]), key=lambda m: float(tries[m]["loss"]))
        cells = [(f"Song {k + 1}", cell(n, m)) for k, m in enumerate(best)] + [("Real recording", cell(n, "real"))]
        species.append(dict(name=common[n], latin=n, group=group.get(n, "Birds"), cells=[c | {"tag": t} for t, c in cells if c]))
    tags = dict(keep3="Sparse, 3%", keep1="Sparse, 1%", plain="Any sound", clean="Sparse, no hard limit", synth="First synthesizer")
    part = lambda ns, ms: [dict(name=common[n], latin=n, cells=[cell(n, m) | {"tag": tags[m]} for m in ms]) for n in ns]
    sparse, first = part(named[:8], SPARSE), part(FIRST_OF, FIRST)

    making = json.load(open(f"{OUT}/making.json"))
    x, play = np.load(f"{OUT}/making.npz"), Player()
    write_noise(play)

    def step(v):
        id = f"making-{v['sound']}"
        write(id, x["x"][v["sound"]], x["z"][v["sound"]])
        return {k: w for k, w in v.items() if k != "sound"} | {"id": id}

    for s in making["songs"]:
        s["name"] = common[s["name"]]
        s["random"], s["short"], s["built"] = ([step(v) for v in s[k]] for k in ("random", "short", "built"))
        s["long"] = [dict(round=r["round"], best=step(r["best"]), typical=step(r["typical"])) for r in s["long"]]
        s["final"] = step(s["final"])

    o = ort.SessionOptions()
    o.intra_op_num_threads, o.log_severity_level = 3, 3
    v3 = ort.InferenceSession(APP, o, providers=["CPUExecutionProvider"])
    L, perch = labels(), Perch()
    net, (order, closeness) = Ears(), targets_of(0, 18)

    def close(n, x):
        with torch.no_grad():
            r = reading(net(shifted(torch.tensor(x, device=DEV, dtype=torch.float32)[None]))[1])
        return closeness(r, torch.full((len(r),), order.index(n), device=DEV)).mean().item()

    second = np.load(f"{OUT}/second.npz")

    def heard(x):
        """The region whose real moments Perch finds most like the sound."""
        e = perch.embeddings(shifted(torch.tensor(x, device=DEV, dtype=torch.float32)[None]).cpu().numpy()).mean(0) - second["perch_mean"]
        return REGIONS[int((second["perch_mid"] @ e).argmax())]

    places = {}
    for m in ("song", "keep3"):
        for n, d in load(f"spots_{m}_[0-9]*.npz").items():
            id = "place-" + n.lower().replace(" + ", "-").replace(" ", "-") + "-" + m
            write(id, d["x"], d.get("z") if m == "song" else None)
            x = faint_noise(d["x"])
            p = v3.run(["predictions"], {"input": level(windows(x))})[0].mean(0)
            k = int(p.argmax())
            q = perch.says([x], [""], 1)[0]["top"][0]
            places.setdefault(n, dict(name=n, cells={}))["cells"][m] = dict(id=id, close=round(close(n, d["x"]), 2), birdnet=L[k]["common_name"], conf=round(float(p[k]), 2), perch=common.get(q[0], q[0].replace("_", " ")), region=heard(d["x"]))
    real = json.load(open(f"{OUT}/spots_real.json"))
    for n, v in real.items():
        places.setdefault(n, dict(name=n, cells={}))["real"] = v
    with open(f"{PAGE}/data.js", "w") as f:
        f.write("const DATA=" + json.dumps(dict(ids=ids, columns=COLUMNS, making=making, species=species, sparse=sparse, first=first, places=list(places.values()), settings=settings, explore=sys.argv[1] if len(sys.argv) > 1 else "explore.html"), ensure_ascii=False, indent=0) + ";\n")
    for k in range(2):
        with open(f"{PAGE}/sounds-{k + 1}.js", "w") as f:
            f.write("Object.assign(window.SOUNDS??={}," + json.dumps(dict(list(sounds.items())[k::2]), indent=0) + ");\n")
    sheet = Image.new("RGB", (400 * COLUMNS, 200 * -(-len(pics) // COLUMNS)))
    for k, p in enumerate(pics):
        sheet.paste(p, (k % COLUMNS * 400, k // COLUMNS * 200))
    sheet.save(f"{PAGE}/pics.webp", quality=80)
    print(len(species), "species,", len(places), "places,", len(settings), "songs,", len(sounds), "other sounds,", sum(os.path.getsize(p) for p in glob.glob(f"{PAGE}/*.*")) // 1024, "KB")


if __name__ == "__main__":
    main()
