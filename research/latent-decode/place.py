"""What a step's place in the 3 s window adds to a reading, whatever the sound.

  python place.py

Needs CACHE/{birdset,mixed}.npz from extract.py. Writes CACHE/place.npz: the
mean prepared reading at each of the 9 steps, every kind of recording counting
the same. Everything else subtracts it: left in, it becomes the first
principal component and flips from step to step.
"""

import numpy as np

import lib

RNG = np.random.default_rng(1)


def main():
    sets = [np.load(f"{lib.CACHE}/{n}.npz") for n in ("mixed", "birdset")]
    steps = np.concatenate([s["steps"] for s in sets])
    group = np.concatenate([s["group"] for s in sets])
    kinds = np.array(["birdset" if g.startswith("birdset") else g for g in group])
    place = np.mean([lib.prep(steps[RNG.choice(w, min(len(w), 1500), replace=False)]).mean(0) for w in (np.where(kinds == g)[0] for g in np.unique(kinds))], 0)
    np.savez(f"{lib.CACHE}/place.npz", place=place)
    print("place offsets", place.shape)


if __name__ == "__main__":
    main()
