"""Sounds for places in V3.0's latent space, not for species.

  python spots.py simple|keep3|synth first last

Places: the 10 regions of ../latent-decode (the mean reading of the moments in
each), the middle between two regions, the opposite of a region, and places no
recording comes near. A place is a direction from the mean of all 16,369
moments, because a reading of a moment has no more than that either: its length
is taken out by lib.prep.
"""

import json
import sys
import time

import numpy as np
import torch
from dream import DEV, OUT, WIN, Ears, dream, reading

import lib

REGIONS = ["Insects", "Music", "Rain", "Rumble", "Clicks", "Motors", "Dawn birds", "Single calls", "Crowd", "Quiet"]
BETWEEN = [("Insects", "Crowd"), ("Motors", "Dawn birds")]
OPPOSITE = ["Rain", "Single calls"]
EMPTY = 4


def load():
    d, ax = np.load(f"{lib.CACHE}/dense.npz"), np.load(f"{lib.CACHE}/axes.npz")
    v = d["v"].astype(np.float32) - ax["mean"]
    return v, ax["axes"], np.load(f"{lib.CACHE}/regions.npz")["centers"], ax["mean"], d["rec"]


def norm(x):
    return x / np.linalg.norm(x, axis=-1, keepdims=True)


def places():
    """[(name, direction [1280])], and the real moments as directions."""
    v, A, C, mean, rec = load()
    P = v @ A.T
    lab = ((P[:, None] - C[None]) ** 2).sum(2).argmin(1)
    mid = {n: norm(v[lab == k].mean(0)) for k, n in enumerate(REGIONS)}
    out = [(n, mid[n]) for n in REGIONS]
    out += [(f"{a} + {b}", norm(mid[a] + mid[b])) for a, b in BETWEEN]
    out += [(f"Opposite of {a}", -mid[a]) for a in OPPOSITE]
    # Empty places: directions on the 12 axes, as wide as real moments spread,
    # whose nearest real moment is furthest away.
    rng = np.random.default_rng(5)
    sd = P.std(0)
    q = norm(rng.normal(size=(20000, 12)) * sd).astype(np.float32)
    Pn = norm(P)
    near = np.concatenate([(c @ Pn.T).max(1) for c in np.split(q, 20)])
    order, pick = np.argsort(near), []
    for i in order:
        if all(q[i] @ q[j] < 0.2 for j in pick):
            pick.append(i)
        if len(pick) == EMPTY:
            break
    r = np.concatenate([np.sort(c @ Pn.T, 1)[:, -20:-1].max(1) for c in np.split(Pn[rng.choice(len(Pn), 2000)], 4)])
    print("cosine on 12 axes to the nearest real moment: empty places", near[pick].round(2), " random places", np.median(near).round(2), " a real moment to another", np.median(r).round(2))
    out += [(f"Empty place {k + 1}", norm(q[i] @ A)) for k, i in enumerate(pick)]
    return out, v, lab, A, mean


def targets_of(a, b):
    """Names of places a to b, and closeness(readings [N, 1280], which place
    each is for)."""
    P, _, _, A, mean = places()
    P = P[a:b]
    T = torch.tensor(np.stack([p[1] for p in P]), device=DEV, dtype=torch.float32)
    M = torch.tensor(mean, device=DEV)
    axes = torch.tensor(A, device=DEV)
    # Empty places are only defined on the 12 axes.
    flat = torch.tensor([p[0].startswith("Empty") for p in P], device=DEV)

    def closeness(r, who):
        r = r - M
        full = torch.cosine_similarity(r, T[who])
        low = torch.cosine_similarity(r @ axes.T, T[who] @ axes.T)
        return torch.where(flat[who], low, full)

    return [p[0] for p in P], closeness


def main():
    method, a, b = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
    P, near = targets_of(a, b)
    closeness = lambda grid, who: near(reading(grid), who)
    t = time.time()
    net = Ears()
    if method == "synth":
        from evolve import evolve

        x, _, _ = evolve(net, lambda _, g, __, who: -10 * closeness(g, who), len(P))
    else:
        who = torch.arange(len(P), device=DEV).repeat_interleave(2)
        kw = dict(steps=350, simple=25.0, keep=0.03) if method == "keep3" else dict(steps=300, simple=40.0)
        x, _ = dream(net, lambda _, g, __: -10 * closeness(g, who), len(P), jitter=0.7, **kw)
    # How close, over windows from four places in the loop.
    with torch.no_grad():
        got = torch.stack([closeness(net(torch.roll(x, -k, 1).repeat(1, 2)[:, :WIN] * 0.05)[1], torch.arange(len(P), device=DEV)) for k in range(0, x.shape[1], 32000)]).mean(0).cpu().numpy()
    every, v, lab, _, _ = places()
    vn, every = norm(v), dict(every)
    json.dump({n: round(float(np.median(vn[lab == j] @ every[n])), 2) for j, n in enumerate(REGIONS)}, open(f"{OUT}/spots_real.json", "w"))
    for k, n in enumerate(P):
        real = f"; real moments there {np.median(vn[lab == REGIONS.index(n)] @ every[n]):.2f}" if n in REGIONS else ""
        print(f"{method} {n}: cosine {got[k]:.2f}{real}")
    np.savez(f"{OUT}/spots_{method}_{a}.npz", x=x.cpu().numpy(), names=P, close=got)
    print(round(time.time() - t), "s")


if __name__ == "__main__":
    main()
