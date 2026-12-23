"""Known species from noise, in several ways. real.py picks the real recordings to
put beside them.

  python species.py plain|simple|both|clean|synth|"synth both" [first last [seed]]

plain   the raw sound is changed until V3.0 is sure; nothing else is asked
simple  the same, with changing speed, echo and noise, and a price for a full
        spectrogram
both    simple, and BirdNET V2.4 has to agree
clean   both, with three times the price for a full spectrogram
keep3   both, and the models hear only the 3% of the spectrogram that matters
        most to them; any number works
synth   evolve.py's synthesizer, for V3.0; "synth both" for both models
"""

import sys
import time

import numpy as np
import torch
from dream import DEV, OUT, Ears, dream, labels, v2_labels
from torch.nn.functional import softplus

SPECIES = [
    ("Poecile atricapillus", "bkcchi"),
    ("Pipilo erythrophthalmus", "eastow"),
    ("Seiurus aurocapilla", "ovenbi1"),
    ("Hylocichla mustelina", "woothr"),
    ("Cyanocitta cristata", "blujay"),
    ("Corvus brachyrhynchos", "amecro"),
    ("Strix aluco", None),
    ("Lithobates catesbeianus", None),
    # Round 3, chosen before any of them was tried.
    ("Cardinalis cardinalis", "norcar"),
    ("Baeolophus bicolor", "tuftit"),
    ("Contopus virens", None),
    ("Zonotrichia albicollis", None),
    ("Turdus migratorius", "amerob"),
    ("Zenaida macroura", None),
    ("Cuculus canorus", None),
    ("Phylloscopus collybita", None),
    ("Gavia immer", None),
    ("Dacelo novaeguineae", None),
    ("Antrostomus vociferus", None),
    ("Caprimulgus europaeus", None),
    ("Bubo virginianus", None),
    ("Pseudacris crucifer", None),
    ("Lithobates clamitans", None),
    ("Dryophytes versicolor", None),
    ("Anaxyrus americanus", None),
    ("Oecanthus fultoni", None),
    ("Pterophylla camellifolia", None),
    ("Canis latrans", None),
]


def targets(names):
    a, b = [r["scientific_name"] for r in labels()], v2_labels()
    return torch.tensor([a.index(n) for n in names], device=DEV), torch.tensor([b.index(n) for n in names], device=DEV)


def wanted(i3, i2, method):
    """Loss for windows that belong to species `who`."""

    def loss(l3, _, l2, who):
        r = torch.arange(len(who), device=DEV)
        a = l3[r, i3[who]]
        if method == "plain":
            return -a
        if method in ("simple", "synth"):
            return softplus(4 - a)
        return softplus(4 - a) + 0.5 * softplus(3 - l2[r, i2[who]])

    return loss


def main():
    method = sys.argv[1]
    a, b = (int(v) for v in sys.argv[2:4]) if len(sys.argv) > 2 else (0, 8)  # the 20 species of round 3 are only made by sing.py
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 0
    names = [s[0] for s in SPECIES[a:b]]
    i3, i2 = targets(names)
    loss = wanted(i3, i2, method)
    t = time.time()
    net = Ears(both=method in ("both", "clean", "synth both") or method.startswith("keep"))
    if method.startswith("synth"):
        from evolve import evolve

        # The search often gets stuck, so the best of three tries is kept.
        tries = [evolve(net, loss, len(names), seed=seed * 3 + s) for s in range(3)]
        l = np.stack([v[2] for v in tries])
        print("losses of the tries", l.round(2).tolist())
        x = torch.stack([tries[k][0][j] for j, k in enumerate(l.argmin(0))])
    else:
        per = 2
        who = torch.arange(len(names), device=DEV).repeat_interleave(per)
        kw = dict(steps=200, jitter=0, start=0.05) if method == "plain" else dict(steps=300, jitter=0.7, simple=75.0 if method == "clean" else 25.0)
        if method.startswith("keep"):
            kw = dict(steps=350, jitter=0.7, simple=25.0, keep=float(method[4:]) / 100)
        x, _ = dream(net, lambda *o: loss(*o, who), len(names), per=per, seed=seed, **kw)
    assert torch.isfinite(x).all(), method
    np.savez(f"{OUT}/species_{method}{f'-seed{seed}' if seed else ''}_{a}.npz", x=x.cpu().numpy(), names=names)
    print(method, names, round(time.time() - t), "s")


if __name__ == "__main__":
    main()
