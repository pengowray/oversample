"""Writes page/explore-data.js: the bank of measured songs, the network that
guesses a place, and the songs to start from. Also page/noise.js.

  python build_explore.py [address of the listening page]
"""

import base64
import glob
import json
import sys

import numpy as np
import torch
from bank import STEP, Meter, as_stored
from dream import HERE, OUT, labels
from song import SIZE

AXES = [  # names from ../latent-decode/README.md
    ("Crowds, machines", "Dawn birdsong"),
    ("Rain, hiss", "Single sharp sounds"),
    ("Human voices, music", "Insects"),
    ("Running water", "Crickets"),
    ("Rustles, clicks", "Whistled calls"),
    ("Low rumble", "Motors"),
]
STEP_P = 0.03
FIRST = "Blue Jay"


def text(a):
    return base64.b64encode(np.ascontiguousarray(a).tobytes()).decode()


def write_noise(play):
    """page/noise.js, for both pages: the synthesizer's three noises."""
    noise = {n: getattr(play, n).reshape(-1).cpu().numpy() for n in ("breath", "rough", "room")}
    scale = 32000 / max(np.abs(v).max() for v in noise.values())
    with open(f"{HERE}/page/noise.js", "w") as f:
        f.write("const NOISE=" + json.dumps(dict(scale=float(scale)) | {k: text(np.round(v * scale).astype(np.int16)) for k, v in noise.items()}) + ";\n")


def songs():
    """The best song of each species and of each place: [(group, name, settings)]."""
    common = {r["scientific_name"]: r["common_name"] for r in labels()}
    best = {}
    for p in sorted(glob.glob(f"{OUT}/species_song*_[0-9]*.npz")):
        d = np.load(p)
        for n, z, l in zip(d["names"], d["z"], d["loss"]):
            if str(n) not in best or l < best[str(n)][0]:
                best[str(n)] = (float(l), z)
    out = [("Species", common[n], z) for n, (_, z) in best.items()]
    for p in sorted(glob.glob(f"{OUT}/spots_song_[0-9]*.npz")):
        d = np.load(p)
        out += [("Places in the latent space", str(n), z) for n, z in zip(d["names"], d["z"])]
    return sorted(out, key=lambda s: s[:2] if s[0] == "Species" else ("Z", ""))


def start_settings():
    """The settings of songs(), [n, 80]."""
    return torch.tensor(np.stack([np.pad(s[2], (0, SIZE - len(s[2])), constant_values=-9) for s in songs()]))


def main():
    b, g, m = np.load(f"{OUT}/bank-page.npz"), np.load(f"{OUT}/guess.npz"), Meter()
    S = songs()
    z = start_settings()
    with torch.no_grad():
        P = torch.cat([m(c.cuda(), 12).mean(1) for c in z.split(16)]).cpu().numpy()
    lo, hi = np.quantile(b["p"][:, :6], [0.005, 0.995], 0)
    data = dict(
        axes=[{"low": a, "high": c, "from": round(float(x), 2), "to": round(float(y), 2)} for (a, c), x, y in zip(AXES, lo, hi)],
        songs=[dict(group=a, name=n, z=[round(float(v), 3) for v in y], p=[round(float(v), 3) for v in p[:6]]) for (a, n, _), y, p in zip(S, z, P)],
        first=next(k for k, s in enumerate(S) if s[1] == FIRST),
        bankZ=text(as_stored(b["z"])),
        bankP=text(np.clip(np.round(b["p"][:, :6] / STEP_P), -127, 127).astype(np.int8)),
        stepP=STEP_P,
        net=dict(mean=text(g["mean"]), sd=text(g["sd"]), layers=[[text(g[f"weight{k}"]), text(g[f"bias{k}"])] for k in range(3)]),
        home=sys.argv[1] if len(sys.argv) > 1 else "index.html",
    )
    write_noise(m.play)
    assert abs(STEP - 4.5 / 127) < 1e-6
    with open(f"{HERE}/page/explore-data.js", "w") as f:
        f.write("const DATA=" + json.dumps(data, ensure_ascii=False) + ";\n")
    print(len(S), "songs to start from,", len(b["z"]), "in the bank; slider ranges", [(a["from"], a["to"]) for a in data["axes"]])


if __name__ == "__main__":
    main()
