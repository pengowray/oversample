"""Can the synthesizer make the real calls at all? It is fitted to the
spectrogram of each real clip, with no recognition model, and then BirdNET says
what it hears. A low score here means the synthesizer is the limit, not the
search for a dream.

  python imitate.py
"""

import numpy as np
import torch
from cma import search
from dream import DEV, OUT, WIN, Ears, picture, spec, unit
from song import SIZE, Player
from species import targets


def seen(x):
    """What stands out of the background, in dB, in 64 steps of pitch, blurred
    a little so that a near miss counts."""
    S = spec(unit(x))[:, 8:481].square()
    e = torch.logspace(np.log10(8), np.log10(481), 65, device=x.device).round().long() - 8
    B = torch.stack([S[:, a : max(int(b), int(a) + 1)].mean(1) for a, b in zip(e[:-1], e[1:])], 1)
    L = 10 * torch.log10(B + 1e-9)
    L = (L - L.median(2, keepdim=True).values.clamp(min=-60) - 6).clamp(min=0)
    return torch.nn.functional.avg_pool2d(L[:, None], (3, 7), (1, 2), (1, 3))[:, 0]


def main():
    d = np.load(f"{OUT}/species_real_0.npz")
    names = [str(n) for n in d["names"]]
    R = seen(torch.tensor(d["x"], device=DEV, dtype=torch.float32)).flatten(1)
    R = R / R.norm(dim=1, keepdim=True)
    p = Player()
    n = len(names)

    def score(z):
        m = z.shape[1]
        L = torch.cat([seen(p(c)).flatten(1) for c in z.reshape(-1, SIZE).split(60)])
        L = L / L.norm(dim=1, keepdim=True).clamp(min=1e-6)
        return 1 - (L.reshape(n, m, -1) * R[:, None]).sum(2)

    torch.manual_seed(0)
    with torch.no_grad():
        # The best of 1,500 random songs for each clip is where it starts.
        z = torch.randn(1500, SIZE, device=DEV) * 1.5
        L = torch.cat([seen(p(c)).flatten(1) for c in z.split(60)])
        start = z[(L / L.norm(dim=1, keepdim=True).clamp(min=1e-6) @ R.T).argmax(0)]
        _, best, l = search(score, start, 110, say=30)
        x = p(best[:, 0])
        i3, i2 = targets(names)
        a, _, b = Ears(both=True)(x * 0.05)
    k = torch.arange(n)
    for j, m in enumerate(names):
        print(f"{m:26} fit {1 - l[j, 0]:.2f}  V3.0 {a[j, i3[j]].sigmoid():.3f}  V2.4 {b[j, i2[j]].sigmoid():.3f}")
    np.savez(f"{OUT}/imitate.npz", x=x.cpu().numpy(), z=best[:, 0].cpu().numpy(), names=names)
    picture(f"{OUT}/imitate.png", list(d["x"]) + list(x.cpu().numpy()), [f"{m} {w}" for w in ("real", "imitated") for m in names], cols=6)


if __name__ == "__main__":
    main()
