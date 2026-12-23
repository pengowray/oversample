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
from compare import APP, level, windows
from dream import HERE, OUT, RATE, labels, spec
from judge import Perch, ort
from PIL import Image

PAGE = os.path.join(HERE, "page")
METHODS = ["real", "plain", "clean", "synth"]
COLUMNS = 6  # of pictures in pics.webp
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
    species = []
    for n in [r["name"] for r in scores["plain"]]:
        row = dict(name=common[n], latin=n, cells={})
        for m in METHODS:
            x, s = load(f"species_{m}_[0-9].npz").get(n), next((r for r in scores[m] if r["name"] == n), None)
            if x is None:
                continue
            id = f"{n.split()[1]}-{m}"
            write(id, x["x"])
            row["cells"][m] = dict(id=id, v3=round(s["v3"], 3), rank=s["perch_rank"], share=round(s["perch"], 3), first=s["perch_top"][0][0], firstShare=round(s["perch_top"][0][1], 3))
            if "src" in x:
                row["cells"][m]["src"] = str(x["src"])
        row["noise"] = next(r["perch_rank"] for r in scores["noise"] if r["name"] == n)
        species.append(row)

    o = ort.SessionOptions()
    o.intra_op_num_threads, o.log_severity_level = 3, 3
    v3 = ort.InferenceSession(APP, o, providers=["CPUExecutionProvider"])
    L, perch = labels(), Perch()
    places = {}
    for m in ("simple", "synth"):
        for n, d in load(f"spots_{m}_[0-9].npz").items():
            id = "place-" + n.lower().replace(" + ", "-").replace(" ", "-") + "-" + m
            write(id, d["x"])
            p = v3.run(["predictions"], {"input": level(windows(d["x"]))})[0].mean(0)
            k = int(p.argmax())
            q = perch.says([d["x"]], [""], 1)[0]["top"][0]
            places.setdefault(n, dict(name=n, cells={}))["cells"][m] = dict(id=id, close=round(float(d["close"]), 2), birdnet=L[k]["common_name"], conf=round(float(p[k]), 2), perch=common.get(q[0], q[0].replace("_", " ")), share=round(q[1], 2))
    real = json.load(open(f"{OUT}/spots_real.json"))
    for n, v in real.items():
        places[n]["real"] = v
    with open(f"{PAGE}/data.js", "w") as f:
        f.write("const DATA=" + json.dumps(dict(ids=list(sounds), columns=COLUMNS, species=species, places=list(places.values())), ensure_ascii=False, indent=0) + ";\n")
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
