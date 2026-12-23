"""Real recordings of the species, to put beside the dreams: from BirdSet's POW
set (Chronister et al. 2021, CC0), the 3 s around the labelled calls of which
V3.0 is most sure among 40.

  python real.py
"""

import glob
import os

import numpy as np
import pandas as pd
import torch
from dream import OUT, WIN, Ears, unit
from species import SPECIES, targets

import lib

B = os.path.expanduser("~/datasets/birdset/POW")


def main():
    m = pd.read_parquet(f"{B}/POW_metadata_test.parquet").reset_index()
    files = {os.path.basename(p): p for p in glob.glob(f"{B}/data/**/*.ogg", recursive=True)}
    net = Ears()
    rng = np.random.default_rng(3)
    out, names, src = [], [], []
    for name, code in SPECIES:
        if code is None:
            continue
        r = m[(m.ebird_code == code) & m.filepath.isin(files) & (m.end_time - m.start_time < 3.2)]
        r = r.iloc[rng.choice(len(r), min(40, len(r)), replace=False)]
        at = np.maximum(0, (r.start_time + r.end_time) / 2 - 1.5)
        x = np.stack([np.resize(lib.read(files[f], a, 3), WIN) for f, a in zip(r.filepath, at)])
        i, _ = targets([name])
        with torch.no_grad():
            p = torch.cat([net(unit(torch.tensor(c, device="cuda")) * 0.05)[0].sigmoid()[:, i[0]] for c in np.array_split(x, 4)]).cpu().numpy()
        k = p.argmax()
        out.append(x[k])
        names.append(name)
        src.append(f"{r.filepath.iloc[k]} at {at.iloc[k]:.1f} s")
        print(f"{name}: confidence {p[k]:.2f} for the clip kept, median of {len(p)}: {np.median(p):.2f}; {src[-1]}")
    np.savez(f"{OUT}/species_real_0.npz", x=np.stack(out), names=names, src=src)


if __name__ == "__main__":
    main()
