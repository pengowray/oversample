"""Writes page/explore-data.js: the bank of measured songs, the network that
guesses a place, and the songs of the places. Also page/noise.js. The songs of
the species are in page/species-data.js (build_species.py).

  python build_explore.py [address of the listening page]
"""

import base64
import glob
import json
import sys

import numpy as np
import torch
from bank import STEP, Meter, as_stored
from bundle import IDS
from dream import DEV, HERE, OUT
from song import SIZE

AXES = [  # names from ../latent-decode/README.md
    ("Crowds, machines", "Dawn birdsong"),
    ("Rain, hiss", "Single sharp sounds"),
    ("Human voices, music", "Insects"),
    ("Running water", "Crickets"),
    ("Rustles, clicks", "Whistled calls"),
    ("Low rumble", "Motors"),
]
KINDS = {  # the uncommon kinds of sound of ../latent-decode/README.md
    "chords": "Flute-like chords",
    "two-notes": "Two level whistles",
    "slides": "Sliding whistles",
    "caws": "Caws",
    "talking": "Talking",
    "rising": "Rising notes",
    "music": "Music with a beat",
    "low-whistle": "Low whistles",
    "machines": "Machines",
    "whistle-buzz": "Whistle, then buzz",
    "night-insects": "Insect chorus",
    "hiss": "Hissing",
    "water": "Water",
    "falling": "Falling notes",
    "clatter": "Clatter",
    "rasping": "Rasping",
    "chirps": "Cricket chirps",
    "squeaks": "Squeaks",
    "high-buzz": "High buzz",
    "frogs": "Frog trills",
    "cricket-trill": "Cricket trill",
    "rustling": "Rustling",
    "click-bursts": "Bursts of clicks",
    "wind": "Wind",
    "level-whistles": "Level whistles",
    "long-hiss": "Bursts of hiss",
}
REACH = 0.5  # a kind of sound is left out if songs go less than half as far towards it as real sounds
STEP_P = 0.05  # the largest place is 5.8
FIRST = "Blue Jay"


def text(a):
    return base64.b64encode(np.ascontiguousarray(a).tobytes()).decode()


def write_noise(play):
    """page/noise.js, for both pages: the synthesizer's three noises."""
    noise = {n: getattr(play, n).reshape(-1).cpu().numpy() for n in ("breath", "rough", "room")}
    scale = 32000 / max(np.abs(v).max() for v in noise.values())
    with open(f"{HERE}/page/noise.js", "w") as f:
        f.write("const NOISE=" + json.dumps(dict(scale=float(scale)) | {k: text(np.round(v * scale).astype(np.int16)) for k, v in noise.items()}) + ";\n")


def spots():
    """The songs of the places: names, and settings [n, 80]."""
    out = {}
    for p in sorted(glob.glob(f"{OUT}/spots_song_[0-9]*.npz")):
        d = np.load(p)
        out |= {str(n): np.pad(z, (0, SIZE - len(z)), constant_values=-9) for n, z in zip(d["names"], d["z"])}
    return list(out), np.stack(list(out.values()))


def components(p):
    """The page's components: their names, the ends of their sliders and `at`, which
    of bank.Meter's numbers each one is. p: the places of the bank's songs."""
    lo, far, hi = np.quantile(p, [0.005, 0.98, 0.995], 0)
    real = np.load(f"{OUT}/real-reach.npy")  # their 98th percentile too
    kinds = [k for k in range(12, len(real)) if far[k] >= REACH * real[k]]
    out = [dict(low=a, high=c, at=k) for k, (a, c) in enumerate(AXES)]
    out += [dict(name=n, at=k) for n, k in sorted((KINDS[IDS[k - 12]], k) for k in kinds)]
    out += [dict(name=f"PC {k + 1}", at=k) for k in range(6, 12)]
    return [a | {"from": round(float(lo[a["at"]]), 2), "to": round(float(hi[a["at"]]), 2)} for a in out]


def places(p, axes):
    """Places as the page stores them: [songs, components] in steps of STEP_P."""
    return text(np.clip(np.round(p[:, [a["at"] for a in axes]] / STEP_P), -127, 127).astype(np.int8))


def made(axes):
    """What places() depends on. The page compares it in its two data files."""
    return [STEP_P] + [a["at"] for a in axes]


def main():
    b, g, m = np.load(f"{OUT}/bank-page.npz"), np.load(f"{OUT}/guess.npz"), Meter()
    names, z = spots()
    with torch.no_grad():
        P = torch.cat([m(c, 12).mean(1) for c in torch.tensor(z, device=DEV).split(16)]).cpu().numpy()
    axes = components(b["p"])
    data = dict(
        axes=axes,
        songs=[dict(name=n.replace("Empty place", "Far from every recording"), z=[round(float(v), 3) for v in y], p=[round(float(p[a["at"]]), 3) for a in axes]) for n, y, p in zip(names, z, P)],
        first=FIRST,
        bankZ=text(as_stored(b["z"])),
        bankP=places(b["p"], axes),
        stepP=STEP_P,
        made=made(axes),
        net=dict(mean=text(g["mean"]), sd=text(g["sd"]), layers=[[text(g[f"weight{k}"]), text(g[f"bias{k}"])] for k in range(3)]),
        home=sys.argv[1] if len(sys.argv) > 1 else "index.html",
    )
    write_noise(m.play)
    assert abs(STEP - 4.5 / 127) < 1e-6
    with open(f"{HERE}/page/explore-data.js", "w") as f:
        f.write("const DATA=" + json.dumps(data, ensure_ascii=False) + ";\n")
    print(len(z), "places,", len(b["z"]), "in the bank;", len(axes), "components; kinds of sound left out:", ", ".join(k for k in KINDS if KINDS[k] not in [a.get("name") for a in axes]) or "none")


if __name__ == "__main__":
    main()
