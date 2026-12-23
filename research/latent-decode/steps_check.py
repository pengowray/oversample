"""Do the nine 0.33 s steps line up with their moment in the sound?

  python steps_check.py > steps_check.txt

1. How much of the readings' variation is the step's place in the window (the
   same for any sound).
2. A short sound put at different times in a window with quiet noise: which
   steps change.
3. The same moment read by overlapping windows (0.33 s apart): how alike the
   readings are, by where the moment falls in the window.
"""

import numpy as np

import lib

RNG = np.random.default_rng(3)


def main():
    d = np.load(f"{lib.CACHE}/mixed.npz")
    S = lib.prep(d["steps"])
    flat = S.reshape(-1, S.shape[2])
    pos = S.mean(0)
    tot = flat.var(0).sum()
    print("variation explained by the step's place alone: %.1f%%" % (((pos - pos.mean(0)) ** 2).mean(0).sum() / tot * 100))
    c = pos - pos.mean(0)
    c /= np.linalg.norm(c, axis=1, keepdims=True)
    print("how alike the places' own offsets are (cosine):")
    for r in c @ c.T:
        print("  " + " ".join(f"{v:+.2f}" for v in r))

    s = lib.session(gpu=False, threads=4)
    # 2. Short sounds at 0.17, 0.5, ... s.
    t = np.arange(int(0.15 * lib.RATE)) / lib.RATE
    env = np.sin(np.pi * t / t[-1]) ** 2
    sounds = {
        "chirp 6 to 3 kHz": env * np.sin(2 * np.pi * (6000 * t - 3000 / 0.3 * t**2)),
        "tone 1 kHz": env * np.sin(2 * np.pi * 1000 * t),
    }
    noise = RNG.normal(size=lib.WIN) * 0.002
    for name, y in sounds.items():
        xs = [noise.copy()]
        for k in range(lib.STEPS):
            x = noise.copy()
            a = int((k + 0.5) / 3 * lib.RATE) - len(y) // 2
            x[a : a + len(y)] += 0.3 * y
            xs.append(x)
        _, st, _, _, _ = lib.run(s, np.stack(xs))
        print(f"\n{name}, 0.15 s long: how far each step moves from the quiet window (row: step the sound is in)")
        for k in range(lib.STEPS):
            m = np.linalg.norm(st[k + 1] - st[0], axis=1)
            print(f"  {k + 1}: " + " ".join(f"{v:5.2f}" for v in m / m.max()) + f"   largest at step {m.argmax() + 1}")

    # 3. Overlapping windows on real recordings.
    import glob

    from extract import X

    files = [p for p in sorted(glob.glob(f"{X}/no-bat-sounds/sounds/*.wav"))[45::4]][:10]
    acc = []
    P0 = pos
    for f in files:
        x = lib.read(f, 0, 6)
        if len(x) < 5.4 * lib.RATE:
            continue
        hop = lib.RATE / 3
        w = np.stack([x[int(i * hop) : int(i * hop) + lib.WIN] for i in range(7)])
        _, st, _, _, _ = lib.run(s, w)
        z = lib.prep(st) - P0
        z /= np.linalg.norm(z, axis=2, keepdims=True)
        # Moment 9 (0-based 8) is step 8 of window 0, 7 of window 1, ... 2 of window 6.
        z8 = np.stack([z[i, 8 - i] for i in range(7)])
        acc.append(z8 @ z8.T)
    acc = np.mean(acc, 0)
    print(f"\nthe same moment read at step 9, 8, .. 3 of overlapping windows, {len(files)} recordings, cosine after removing the place offsets")
    for r in acc:
        print("  " + " ".join(f"{v:.2f}" for v in r))


if __name__ == "__main__":
    main()
