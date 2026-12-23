"""Clips for checking the names of the 26 uncommon sounds by ear.

  python listen.py OUT_DIR     write OUT_DIR/{*.mp3, spectrograms.jpg, sounds.js} and
                               copy listen.html to OUT_DIR/index.html

Needs CACHE/dense-more.npz and more.npz. For each sound, 6 clips of 4 s from 6
recordings. The middle second of a clip is one that the app would give this
name: the mean of its 3 moments is 0.3 or more on this direction and higher
than on the other 25. The first 3 clips are the furthest out, as in the pictures
that the names were made from. The other 3 are taken at random from the rest,
most of them nearer to 0.3, which is what the app names most often.

Recordings that may not be passed on (sound-effect libraries and commercial
music) are left out, so 3 sounds have fewer clips. A sound's clips are one after
another in its MP3 file, and in its row of spectrograms.jpg.
"""

import glob
import html
import json
import os
import re
import shutil
import subprocess
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np
from PIL import Image

import bundle
import lib

out = sys.argv[1]
sys.argv = [sys.argv[0], "more"]
import dense  # noqa: E402  (reads sys.argv)

X = os.path.expanduser("~/sync/dropbox/projects/batchi-extras")
HERE = os.path.dirname(os.path.abspath(__file__))
LEN, NAMED_FROM, STRONG, OTHER = 4, 0.3, 3, 3
W, H = 320, 150
SITES = {
    "POW": ("Powdermill, Pennsylvania", "Chronister et al. 2021, in BirdSet", "https://huggingface.co/datasets/DBD-research-group/BirdSet"),
    "HSN": ("High Sierra Nevada, California", "Clapp et al. 2023, in BirdSet", "https://huggingface.co/datasets/DBD-research-group/BirdSet"),
}


def app_names():
    """The names as the app has them, in the order of bundle.MARKS."""
    code = open(f"{HERE}/../../src/components/pip/drawing.rs").read()
    table = code.split("const MARK_NAMES")[1].split("];")[0]
    names = re.findall(r'\("([^"]+)", &\[', table)
    assert len(names) == len(bundle.IDS)
    return names


def credit(name, talks, places):
    """(title, by, link) of a recording."""
    if name[:3] in SITES:
        site, by, url = SITES[name[:3]]
        return f"{site}, {name[4:].replace('_', ' ')}", by, url
    if name in talks:
        t = talks[name]
        # Most are of a person talking, or of something that makes no sound, so
        # the observation's species would say nothing about the clip.
        n = t["page_url"].rsplit("/", 1)[1]
        return f"iNaturalist observation {n}", t.get("recordist") or "Licence on its page", t["page_url"]
    if name in places:
        p = places[name]
        return name.rsplit(".", 1)[0], f"{html.unescape(re.sub('<[^>]*>', '', p['author'])).strip()}, {p['licence']}", p["source"]
    j = json.load(open(glob.glob(f"{X}/*/sounds/{glob.escape(name.rsplit('.', 1)[0])}*.xc.json")[0]))
    lic = "CC " + j["lic"].split("/licenses/")[1].strip("/").replace("/", " ").upper() if "/licenses/" in j["lic"] else j["lic"]
    return j.get("en") or f"{j['gen']} {j['sp']}", f"{j['rec']}, {lic}", j["url"]


def main():
    d, ax = np.load(f"{lib.CACHE}/dense-more.npz"), np.load(f"{lib.CACHE}/axes.npz")
    rec, t, V = d["rec"], d["t"], d["v"]
    w, low = bundle.marks()
    F = np.concatenate([((V[i : i + 8192].astype(np.float32) - ax["mean"]) @ w.T - low[:, 0]).clip(0, bundle.FARTHEST) for i in range(0, len(V), 8192)])
    at = np.array([i for i in range(len(rec) - 2) if rec[i] == rec[i + 2] and abs(t[i + 2] - t[i] - 2 / 3) < 0.01])
    f = (F[at] + F[at + 1] + F[at + 2]) / 3
    kept_back = {os.path.basename(p) for p in glob.glob(f"{X}/no-bats-collection-proprietary/**/*", recursive=True)}
    free = np.array([not (r.startswith(("Sonniss", "Signature")) or r in kept_back) for r in rec[at]])
    talks = {s["file"]: s for s in json.load(open(f"{X}/talking-clips/sample.json"))}
    places = {s["filename"]: s for s in json.load(open(f"{X}/sound-event-sounds/index.json"))["sounds"]}
    path = {}
    for name, _, _, get in dense.excerpts():
        path[name] = get.__defaults__[0]
    rng = np.random.default_rng(5)
    os.makedirs(out, exist_ok=True)
    cmap, sounds = plt.get_cmap("magma"), []
    sheet = Image.new("RGB", (W * (STRONG + OTHER), H * len(bundle.IDS)))
    for k, (key, name) in enumerate(zip(bundle.IDS, app_names())):
        ok = np.where(free & (f.argmax(1) == k) & (f[:, k] >= NAMED_FROM))[0]
        best = {}
        for i in ok[np.argsort(-f[ok, k])]:
            best.setdefault(rec[at[i]], i)
        strong = list(best.values())[:STRONG]
        used = {rec[at[i]] for i in strong}
        rest = [r for r in best if r not in used]
        other = [rng.choice(ok[rec[at[ok]] == r]) for r in rng.permutation(rest)[:OTHER]]
        clips, sound = [], []
        for n, i in enumerate([*strong, *other]):
            r, mid = str(rec[at[i]]), float(t[at[i] + 1])
            x = lib.read(path[r], max(0, mid - LEN / 2), LEN)
            lead = max(0, LEN / 2 - mid)  # the start of the file is nearer
            x = np.pad(x, (int(lead * lib.RATE), LEN * lib.RATE))[: LEN * lib.RATE]
            x = x * min(0.08 / (np.sqrt((x**2).mean()) + 1e-9), 0.9 / (np.abs(x).max() + 1e-9))
            fade = np.minimum(1, np.minimum(np.arange(len(x)), len(x) - 1 - np.arange(len(x))) / (0.02 * lib.RATE))
            sound.append((x * fade).astype("<f4"))
            hop = len(x) // (W * 2)
            y = np.pad(x, 256)
            S = np.abs(np.fft.rfft(np.lib.stride_tricks.sliding_window_view(y, 512)[:: hop][: W * 2] * np.hanning(512), axis=1))[:, :256].T
            S = 20 * np.log10(S + 1e-5)
            top = np.percentile(S, 99.8)
            img = Image.fromarray((cmap(((S - top + 55) / 55).clip(0, 1))[::-1, :, :3] * 255).astype(np.uint8))
            sheet.paste(img.resize((W, H), Image.LANCZOS), (W * n, H * k))
            title, by, url = credit(r, talks, places)
            clips.append({"title": title, "by": by, "url": url, "at": round(mid - 0.5, 1), "value": round(float(f[i, k]), 1)})
        subprocess.run(["ffmpeg", "-v", "error", "-y", "-f", "f32le", "-ar", str(lib.RATE), "-ac", "1", "-i", "-", "-b:a", "80k", f"{out}/{key}.mp3"], input=np.concatenate(sound).tobytes(), check=True)
        sounds.append({"id": key, "name": name, "clips": clips})
        print(f"{key:15}", " ".join(f"{c['value']:.1f}" for c in clips), "|", "; ".join(c["title"][:24] for c in clips), flush=True)
    sheet.save(f"{out}/spectrograms.jpg", quality=82)
    with open(f"{out}/sounds.js", "w") as o:
        o.write("const SOUNDS = [\n" + ",\n".join(json.dumps(s, ensure_ascii=False) for s in sounds) + "\n];\n")
    if os.path.exists(f"{HERE}/listen.html"):
        shutil.copy(f"{HERE}/listen.html", f"{out}/index.html")


if __name__ == "__main__":
    main()
