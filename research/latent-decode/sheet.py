"""Pictures of the moments furthest out on each candidate of more.py.

  python sheet.py OUT_DIR PART     PART 0, 1 or 2: every third candidate

One PNG per candidate: spectrograms (0 to 16 kHz, 2 s, the moment between the
lines) of the 12 recordings furthest out, one moment each.
"""

import os
import sys

import matplotlib

matplotlib.use("Agg")
import matplotlib.pyplot as plt
import numpy as np

import lib

sys.argv, out, part = [sys.argv[0], "more"], sys.argv[1], int(sys.argv[2])
import dense  # noqa: E402  (reads sys.argv)


def main():
    d, m = np.load(f"{lib.CACHE}/dense-more.npz"), np.load(f"{lib.CACHE}/more.npz")
    rec, t, S = d["rec"], d["t"], m["scores"]
    read = {}
    for name, _, start, get in dense.excerpts():
        read.setdefault(name, []).append((start, get))
    for k in range(part, S.shape[1], 3):
        if os.path.exists(f"{out}/{k:02d}.png"):
            continue
        tops = []
        for i in np.argsort(-S[:, k]):
            if rec[i] not in [rec[j] for j in tops]:
                tops.append(i)
            if len(tops) == 12:
                break
        fig, ax = plt.subplots(3, 4, figsize=(16, 9))
        for a, i in zip(ax.flat, tops):
            start, get = max((e for e in read[rec[i]] if e[0] <= t[i]), key=lambda e: e[0])
            x, at = get(), t[i] - start
            x = x[max(0, int((at - 1) * lib.RATE)) : int((at + 1) * lib.RATE)]
            a.specgram(x + 1e-7 * np.random.default_rng(0).normal(size=len(x)), NFFT=512, noverlap=384, Fs=lib.RATE / 1000, cmap="magma")
            e = min(at, 1) * 1000
            a.vlines([e - 167, e + 167], 0, 16, color="w", lw=0.7)
            a.set_title(f"{S[i, k]:.1f}  {rec[i][:44]}", fontsize=8)
            a.tick_params(labelsize=6)
        fig.suptitle(f"candidate {k}: kHz against ms")
        fig.tight_layout()
        fig.savefig(f"{out}/{k:02d}.png", dpi=75)
        plt.close(fig)


if __name__ == "__main__":
    main()
