"""Songs from song.py's synthesizer that both BirdNETs take for a species.

  python sing.py pool                    9,600 random songs, scored for every class
  python sing.py species first last [seed]
  python sing.py places first last [seed]    places in the latent space (spots.py)

The pool is scored once and every species starts from the songs in it that
come closest: six starts each, a short search from each, and a long one from
the best. Faint noise is always behind a song, because BirdNET often refuses a
sound out of complete silence.
"""

import os
import sys
import time

import numpy as np
import spots
import torch
from cma import search
from dream import DEV, OUT, WIN, Ears, coloured, crops, reading, unit
from second import Second
from song import SIZE, Player
from species import SPECIES, targets
from torch.nn.functional import softplus

POOL = 9600


def quiet_noise(x, snr=20.0, seed=0):
    rng = torch.Generator(DEV).manual_seed(seed)
    n = coloured(len(x), x.shape[1], torch.full((len(x),), 3.0, device=DEV), rng)
    return unit(unit(x) + n * 10 ** (-snr / 20)) * 0.05


def shifted(x, n=12, seed=0):
    """A loop [1, L] -> n windows [n, WIN] from n starts, each with its own faint
    noise. One window alone says little: the closest song of the pool to Rain
    has 0.79 with one noise and 0.06 with another."""
    L = x.shape[1]
    return quiet_noise(torch.cat([torch.roll(x, -int(k * L / n), 1).repeat(1, 2)[:, :WIN] for k in range(n)]), seed=seed)


def pool():
    torch.manual_seed(0)
    net, play = Ears(both=True), Player()
    z = torch.randn(POOL, SIZE, device=DEV) * 1.5
    out = []
    for c in z.split(40):
        l3, grid, l2 = net(quiet_noise(play(c)))
        out.append([v.cpu().numpy().astype(np.float16) for v in (l3, l2, reading(grid))])
    np.savez(f"{OUT}/pool.npz", z=z.cpu().numpy(), **{k: np.concatenate(v) for k, v in zip(("v3", "v2", "reading"), zip(*out))})


def price(l3, l2):
    """Loss from the two scores: neither has to go above 99%, and V2.4 counts
    half, because it gives up sooner on a sound that is only nearly right."""
    return softplus(5 - l3) + 0.5 * softplus(4 - l2)


def sing(net, loss_of, pool_loss, seed=0, starts=6, watch=None):
    """loss_of(what the models give, which target each window is for) -> one
    loss per window. pool_loss [POOL, n]: the loss of every song in the pool for
    each target. Returns the best song per target, its settings and its loss.
    watch(stage, round, z, loss) gets every song tried (making.py)."""
    torch.manual_seed(seed)
    rng = torch.Generator(DEV).manual_seed(seed)
    play, n = Player(), pool_loss.shape[1]
    # Every seed takes other starts from the best 48 of the pool.
    top = pool_loss.argsort(0)
    top = top[torch.randperm(48, generator=torch.Generator().manual_seed(seed))[:starts]] if seed else top[:starts]
    z0 = torch.tensor(np.load(f"{OUT}/pool.npz")["z"], device=DEV)[top.T.reshape(-1).to(DEV)]

    def scorer(who, per=1):
        def score(z):
            m = z.shape[1]
            f, w = z.reshape(-1, SIZE), who[:, None].expand(-1, m).reshape(-1)
            out = [loss_of(*net(crops(play(c), per, rng, 0.3)), h.repeat_interleave(per)).reshape(-1, per).mean(1) for c, h in zip(f.split(40 // per), w.split(40 // per))]
            return torch.cat(out).reshape(-1, m)

        return score

    who = torch.arange(n, device=DEV)
    with torch.no_grad():
        m, _, l = search(scorer(who.repeat_interleave(starts)), z0, 16, pop=24, sigma=0.35, watch=watch and (lambda *a: watch("short", *a)))
        l = l.mean(1).reshape(n, starts)
        print("short searches", l.cpu().numpy().round(1).tolist())
        m = m.reshape(n, starts, SIZE)[who, l.argmin(1)]
        m, best, _ = search(scorer(who), m, 100, pop=40, sigma=0.35, say=33, watch=watch and (lambda *a: watch("long", *a)))
        # The five best seen and the middle, over eight more windows each.
        z = torch.cat([best, m[:, None]], 1)
        l = scorer(who, 8)(z)
        if watch:
            watch("final", 0, z, l)
        z = z[who, l.argmin(1)]
        return play(z), z, l.min(1).values.cpu().numpy()


def species(d, net, a, b, seed):
    names = [s[0] for s in SPECIES[a:b]]
    i3, i2 = targets(names)
    pool_loss = price(torch.tensor(d["v3"][:, i3.cpu().numpy()], dtype=torch.float32), torch.tensor(d["v2"][:, i2.cpu().numpy()], dtype=torch.float32))

    def loss_of(l3, _, l2, who):
        r = torch.arange(len(who), device=DEV)
        return price(l3[r, i3[who]], l2[r, i2[who]])

    x, z, l = sing(net, loss_of, pool_loss, seed)
    with torch.no_grad():
        l3, _, l2 = net(quiet_noise(x))
    for j, s in enumerate(names):
        print(f"{s:26} V3.0 {l3[j, i3[j]].sigmoid():.3f}  V2.4 {l2[j, i2[j]].sigmoid():.3f}  loss {l[j]:.2f}")
    return x, z, l, names


class Two:
    """V3.0's scores and grid, with V2.4's embedding instead of its scores."""

    def __init__(self, net):
        self.net, self.second = net, Second()

    def __call__(self, x):
        l3, grid, _ = self.net(x)
        return l3, grid, self.second(x)[0]


def places(d, net, a, b, seed):
    """V2.4 has a say about the regions and the places between two of them. The
    opposite and the empty places exist in V3.0's space only."""
    P, closeness = spots.targets_of(a, b)
    s = np.load(f"{OUT}/second.npz")
    mid = dict(zip(spots.REGIONS, s["mid"]))
    aim = [sum((mid[p] for p in n.split(" + ") if p in mid), np.zeros(1024, np.float32)) for n in P]
    aim, mean = torch.tensor(np.stack(aim), device=DEV), torch.tensor(s["mean"], device=DEV)
    both = lambda r, e, who: closeness(r, who) + torch.cosine_similarity(e - mean, aim[who])  # 0 without an aim
    net = Two(net)
    path = f"{OUT}/pool-second.npy"
    if not os.path.exists(path) or os.path.getmtime(path) < os.path.getmtime(f"{OUT}/pool.npz"):
        with torch.no_grad():
            play = Player()
            np.save(path, np.concatenate([net.second(quiet_noise(play(c.to(DEV))))[0].cpu().numpy() for c in torch.tensor(d["z"]).split(40)]))
    r, e = (torch.tensor(v, device=DEV, dtype=torch.float32) for v in (d["reading"], np.load(path)))
    pool_loss = torch.stack([-both(r, e, torch.full((len(r),), k, device=DEV)) for k in range(len(P))], 1).cpu()
    x, z, l = sing(net, lambda _, grid, e, who: -10 * both(reading(grid), e, who), pool_loss, seed)
    got = []
    with torch.no_grad():
        for k, v in enumerate(x):
            _, grid, e = net(shifted(v[None]))
            who = torch.full((12,), k, device=DEV)
            c = closeness(reading(grid), who).mean().item()
            got.append(c)
            print(f"{P[k]:26} closeness V3.0 {c:.2f}" + (f", V2.4 {both(reading(grid), e, who).mean().item() - c:.2f}" if aim[k].any() else ""))
    return x, z, got, P


def main():
    t = time.time()
    if sys.argv[1] == "pool":
        with torch.no_grad():
            pool()
        return print(round(time.time() - t), "s")
    a, b = int(sys.argv[2]), int(sys.argv[3])
    seed = int(sys.argv[4]) if len(sys.argv) > 4 else 0
    x, z, l, names = {"species": species, "places": places}[sys.argv[1]](np.load(f"{OUT}/pool.npz"), Ears(both=sys.argv[1] == "species"), a, b, seed)
    kind, what = ("species", "loss") if sys.argv[1] == "species" else ("spots", "close")
    np.savez(f"{OUT}/{kind}_song{f'-seed{seed}' if seed else ''}_{a}.npz", x=x.cpu().numpy(), z=z.cpu().numpy(), names=names, **{what: l})
    print(round(time.time() - t), "s")


if __name__ == "__main__":
    main()
