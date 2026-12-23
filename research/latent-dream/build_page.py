"""Writes the sounds, pictures and numbers of the listening page.

  python build_page.py      (after species.py, spots.py, real.py, compare.py)

page/index.html is written by hand. The rest comes from here and is not in git:
data.js, the sounds as MP3 in base64 (sounds-1.js to sounds-3.js) and all the
pictures in one (pics.webp). So the page is six files, however many sounds.
"""

import base64
import glob
import json
import os
import subprocess

import matplotlib
import numpy as np
import torch
from compare import APP, faint_noise, level, windows
from dream import DEV, HERE, OUT, RATE, Ears, labels, reading, spec
from judge import Perch, ort
from PIL import Image
from sing import shifted
from spots import targets_of

PAGE = os.path.join(HERE, "page")
SONGS = ["song", "song-seed1", "song-seed2"]
METHODS = ["real", *SONGS, "keep3", "keep1"]
FIRST = ["plain", "clean", "synth"]  # the first round, shown for two species
FIRST_OF = ["Cyanocitta cristata", "Strix aluco"]
COLUMNS = 8  # of pictures in pics.webp
sounds, pics = {}, []


def write(name, x):
    """Adds the MP3 and picture (0 to 15 kHz, 60 dB) of one sound."""
    x = level(x) * 2
    x = x * min(1, 0.8 / np.abs(x).max())
    mp3 = subprocess.run(["ffmpeg", "-v", "error", "-f", "f32le", "-ar", str(RATE), "-ac", "1", "-i", "-", "-b:a", "128k", "-f", "mp3", "-"], input=x.astype(np.float32).tobytes(), capture_output=True, check=True)
    sounds[name] = base64.b64encode(mp3.stdout).decode()
    S = 20 * np.log10(spec(torch.tensor(x)[None])[0].numpy()[:481] + 1e-9)
    c = matplotlib.colormaps["magma"](np.clip((S - S.max() + 60) / 60, 0, 1))[::-1, :, :3]
    pics.append(Image.fromarray((c * 255).astype(np.uint8)).resize((480, 240), Image.LANCZOS))


def load(pattern):
    out = {}
    for p in sorted(glob.glob(f"{OUT}/{pattern}")):
        d = np.load(p)
        for k, n in enumerate(d["names"]):
            out[str(n)] = {f: d[f][k] for f in d.files if len(d[f]) == len(d["names"])}
    return out


def main():
    scores = json.load(open(f"{OUT}/compare.json"))
    common = {r["scientific_name"]: r["common_name"] for r in labels()}

    def cell(n, m):
        x, s = load(f"species_{m}_[0-9].npz").get(n), next((r for r in scores[m] if r["name"] == n), None)
        if x is None:
            return None
        id = f"{n.split()[1]}-{m}"
        write(id, x["x"])
        c = dict(id=id, v3=round(s["v3"], 3), v2=round(s["v2"], 3), rank=s["perch_rank"], first=s["perch_top"][0][0])
        return c | ({"src": str(x["src"])} if "src" in x else {})

    species, first = [], []
    for n in [r["name"] for r in scores["plain"]]:
        cells = {m: cell(n, m) for m in METHODS}
        # The song both BirdNETs like best comes first.
        best = sorted(SONGS, key=lambda m: float(load(f"species_{m}_[0-9].npz")[n]["loss"]))
        cells |= {f"song{k + 1}": cells[m] for k, m in enumerate(best)}
        species.append(dict(name=common[n], latin=n, cells={k: v for k, v in cells.items() if v and k not in SONGS}))
        if n in FIRST_OF:
            first.append(dict(name=common[n], latin=n, cells={m: cell(n, m) for m in FIRST}))

    o = ort.SessionOptions()
    o.intra_op_num_threads, o.log_severity_level = 3, 3
    v3 = ort.InferenceSession(APP, o, providers=["CPUExecutionProvider"])
    L, perch = labels(), Perch()
    net, (order, closeness) = Ears(), targets_of(0, 18)

    def close(n, x):
        with torch.no_grad():
            r = reading(net(shifted(torch.tensor(x, device=DEV, dtype=torch.float32)[None]))[1])
        return closeness(r, torch.full((len(r),), order.index(n), device=DEV)).mean().item()

    places = {}
    for m in ("song", "keep3"):
        for n, d in load(f"spots_{m}_[0-9].npz").items():
            id = "place-" + n.lower().replace(" + ", "-").replace(" ", "-") + "-" + m
            write(id, d["x"])
            x = faint_noise(d["x"])
            p = v3.run(["predictions"], {"input": level(windows(x))})[0].mean(0)
            k = int(p.argmax())
            q = perch.says([x], [""], 1)[0]["top"][0]
            places.setdefault(n, dict(name=n, cells={}))["cells"][m] = dict(id=id, close=round(close(n, d["x"]), 2), birdnet=L[k]["common_name"], conf=round(float(p[k]), 2), perch=common.get(q[0], q[0].replace("_", " ")), share=round(q[1], 2))
    real = json.load(open(f"{OUT}/spots_real.json"))
    for n, v in real.items():
        places.setdefault(n, dict(name=n, cells={}))["real"] = v
    with open(f"{PAGE}/data.js", "w") as f:
        f.write("const DATA=" + json.dumps(dict(ids=list(sounds), columns=COLUMNS, species=species, first=first, places=list(places.values())), ensure_ascii=False, indent=0) + ";\n")
    for k in range(3):
        with open(f"{PAGE}/sounds-{k + 1}.js", "w") as f:
            f.write("Object.assign(window.SOUNDS??={}," + json.dumps(dict(list(sounds.items())[k::3]), indent=0) + ");\n")
    sheet = Image.new("RGB", (480 * COLUMNS, 240 * -(-len(pics) // COLUMNS)))
    for k, p in enumerate(pics):
        sheet.paste(p, (k % COLUMNS * 480, k // COLUMNS * 240))
    sheet.save(f"{PAGE}/pics.webp", quality=80)
    print(len(species), "species,", len(places), "places,", len(sounds), "sounds,", sum(os.path.getsize(p) for p in glob.glob(f"{PAGE}/*.*")) // 1024, "KB")


if __name__ == "__main__":
    main()
