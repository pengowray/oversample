"""Do the dreams look like the real calls? The pattern of notes in each sparse
dream is compared with one real clip of its own species and of five others, at
the shift in time that fits best.

  python likeness.py > likeness.txt
"""

import numpy as np
import torch
from control import shape
from dream import DEV, OUT


def main():
    r = np.load(f"{OUT}/species_real_0.npz")
    names = [str(n) for n in r["names"]]
    R = shape(torch.tensor(r["x"], device=DEV, dtype=torch.float32))
    R = R / R.flatten(1).norm(dim=1)[:, None, None]
    for method in ("plain", "clean", "clean-seed1", "clean-seed2", "synth", "noise"):
        x, n = [], []
        for a in (0, 4):
            try:
                d = np.load(f"{OUT}/species_{method}_{a}.npz")
            except FileNotFoundError:
                continue
            x += list(d["x"])
            n += [str(v) for v in d["names"]]
        D = shape(torch.tensor(np.stack([x[n.index(m)] for m in names]), device=DEV, dtype=torch.float32))
        T = R.shape[2]
        best = torch.full((len(names), len(names)), -1.0, device=DEV)
        for s in range(0, D.shape[2], 2):
            w = torch.roll(D, -s, 2)
            w = torch.cat([w, w], 2)[:, :, :T]
            w = w / w.flatten(1).norm(dim=1)[:, None, None]
            best = torch.maximum(best, w.flatten(1) @ R.flatten(1).T)
        C = best.cpu().numpy()
        print(f"{method:12} own species {np.diag(C).round(2)}  others, mean {((C.sum(1) - np.diag(C)) / (len(C) - 1)).round(2)}  own is best for {(C.argmax(1) == np.arange(len(C))).sum()} of {len(C)}")


if __name__ == "__main__":
    main()
