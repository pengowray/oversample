"""Do the dreams look like the real calls? The pattern of notes in each
dream is compared with one real clip of its own species and of the others, at
the shift in time that fits best. Also how full each spectrogram is.

  python likeness.py > likeness.txt
"""

import glob

import numpy as np
import torch
from control import shape
from dream import DEV, OUT, once, spec


def filled(x):
    """Share of the spectrogram within 40 dB of its loudest point, in percent,
    and the same for the part above 6 kHz."""
    S = 20 * torch.log10(spec(torch.tensor(x, device=DEV, dtype=torch.float32)[None])[0, 5:481] + 1e-9)
    on = (S > S.max() - 40).float()
    return 100 * on.mean().item(), 100 * on[183:].mean().item()


def main():
    r = np.load(f"{OUT}/species_real_0.npz")
    names = [str(n) for n in r["names"]]
    R = shape(torch.tensor(r["x"], device=DEV, dtype=torch.float32))
    R = R / R.flatten(1).norm(dim=1)[:, None, None]
    for method in ("plain", "clean", "clean-seed1", "clean-seed2", "keep3", "keep1", "synth", "song", "song-seed1", "noise"):
        x, n = [], []
        for p in sorted(glob.glob(f"{OUT}/species_{method}_[0-9]*.npz")):
            d = np.load(p)
            x += list(d["x"])
            n += [str(v) for v in d["names"]]
            once(n, p)
        full = np.median([filled(v) for v in x], 0)
        both = [m for m in names if m in n]
        D = shape(torch.tensor(np.stack([x[n.index(m)] for m in both]), device=DEV, dtype=torch.float32))
        T = R.shape[2]
        best = torch.full((len(both), len(both)), -1.0, device=DEV)
        Q = R[[names.index(m) for m in both]]
        for s in range(0, D.shape[2], 2):
            w = torch.roll(D, -s, 2)
            w = torch.cat([w, w], 2)[:, :, :T]
            w = w / w.flatten(1).norm(dim=1)[:, None, None]
            best = torch.maximum(best, w.flatten(1) @ Q.flatten(1).T)
        C = best.cpu().numpy()
        print(f"{method:12} own species {np.diag(C).round(2)}  others, mean {((C.sum(1) - np.diag(C)) / (len(C) - 1)).round(2)}  own is best for {(C.argmax(1) == np.arange(len(C))).sum()} of {len(C)}  filled {full[0]:.1f}%, above 6 kHz {full[1]:.1f}%")


if __name__ == "__main__":
    main()
