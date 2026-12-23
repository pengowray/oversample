"""A test with a known answer: can a sound be rebuilt from what V3.0 keeps of
it? The search sees only the grid of a real clip (1,280 values x 7 bands x 9
steps) or only its embedding (1,280 values), and starts from noise.

  python control.py grid|embedding [price of a full spectrogram, 0.3]
"""

import os
import sys

import numpy as np
import torch
from dream import DEV, HERE, OUT, WIN, Ears, band, fullness, spec, unit

import lib

CLIPS = os.path.join(HERE, "../latent-decode/prototype/clips")


def shape(x):
    """Spectrogram in 40 steps of pitch, smoothed over 60 ms, less each step's
    mean level, so that only the pattern of notes counts."""
    S = spec(unit(x))[:, 5:481]
    e = torch.logspace(0, np.log10(476), 41, device=x.device).round().long().clamp(max=476)
    B = torch.stack([S[:, a : max(b, a + 1)].square().mean(1) for a, b in zip(e[:-1] - 1, e[1:] - 1)], 1)
    L = (10 * torch.log10(torch.nn.functional.avg_pool1d(B, 7, 2) + 1e-9)).clamp(min=-75)
    return L - L.mean(2, keepdim=True)


def main():
    what = sys.argv[1]
    price = float(sys.argv[2]) if len(sys.argv) > 2 else 0.3
    real = np.load(f"{OUT}/species_real_0.npz")
    x = [real["x"][k] for k in range(4)]
    names = list(real["names"][:4])
    for c in ("bullfrog", "penguin", "guitar", "pauraque"):
        x.append(np.resize(lib.read(f"{CLIPS}/{c}.mp3", 1, 3), WIN))
        names.append(c)
    x = unit(torch.tensor(np.stack(x), device=DEV))
    net = Ears()

    def seen(y):
        g = net(unit(y) * 0.05)[1]
        if what == "grid":
            return g.clamp(min=1e-8).sqrt().flatten(1)
        top = g.amax((2, 3), keepdim=True).clamp(min=6.1e-05)
        return (top[:, :, 0, 0] * (g / top).clamp(6.1e-05, 1).pow(lib.POWER).mean((2, 3)).pow(1 / lib.POWER)).clamp(min=1e-8).sqrt()

    with torch.no_grad():
        want = seen(x)
    rng = torch.Generator(DEV).manual_seed(0)
    y = (torch.randn(len(x), WIN, device=DEV, generator=rng) * 0.02).requires_grad_()
    opt = torch.optim.Adam([y], lr=0.01, betas=(0.9, 0.99))
    steps = 400
    for k in range(steps):
        for g in opt.param_groups:
            g["lr"] = 0.01 * min(1, (k + 1) / 20) * (0.52 + 0.5 * np.cos(np.pi * k / steps))
        z = band(y)
        near = 1 - torch.cosine_similarity(seen(z), want)
        opt.zero_grad()
        (near * 10 + price * fullness(z)).sum().backward()
        y.grad /= y.grad.square().mean(-1, keepdim=True).sqrt().clamp(min=1e-20)
        opt.step()
    y = unit(band(y.detach()))
    a, b = shape(x).flatten(1), shape(y).flatten(1)
    a, b = a - a.mean(1, keepdim=True), b - b.mean(1, keepdim=True)
    C = (b @ a.T / a.norm(dim=1)[None] / b.norm(dim=1)[:, None]).cpu().numpy()
    print(what, "price", price, "| closeness in the model", (1 - near).detach().cpu().numpy().round(2))
    print("spectrogram correlation, rebuilt with its own original:", np.diag(C).round(2))
    print("                         with the other originals (mean):", ((C.sum(1) - np.diag(C)) / (len(C) - 1)).round(2))
    print("own original is the best match for", int((C.argmax(1) == np.arange(len(C))).sum()), "of", len(C))
    np.savez(f"{OUT}/control_{what}.npz", x=y.cpu().numpy(), real=x.cpu().numpy(), names=names)


if __name__ == "__main__":
    main()
