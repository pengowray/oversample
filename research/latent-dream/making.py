"""Records one search from start to end, for the part of the page that shows how
a song is made: what is tried, what is kept and what is thrown out. Also builds
the finished song up from plain tones, a group of settings at a time.

  python making.py      (after sing.py pool)
"""

import json

import numpy as np
import torch
from dream import DEV, OUT, Ears
from sing import POOL, price, quiet_noise, sing
from song import KINDS, LOUD, NOTE, PITCH, Player, full_size
from species import targets

SHOWN = ["Cyanocitta cristata", "Poecile atricapillus", "Strix aluco"]
SEED = 1
ROUNDS = [0, 9, 29, 99]  # of the long search


def built_up(z):
    """The song z [SIZE] with more and more of its settings: [(what, settings)]."""
    out, z = [], z.clone()
    a = PITCH + LOUD
    off = {4: 9.0, 5: -9.0, 6: -9.0, 8: -9.0, 11: -9.0, 13: -9.0}  # numbers as in song.Player
    plain = z.clone()
    plain[-4], plain[-2] = -9, -9  # no echo, one voice
    for k in range(KINDS):
        plain[k * NOTE + PITCH : k * NOTE + a] = 0
        for i, v in off.items():
            plain[k * NOTE + a + i] = v
    out.append(("Pitch and timing", plain.clone()))
    for what, back in (("Overtones", (4, 11)), ("Vibrato and tremolo", (6, 8)), ("Breath and roughness", (5, 13))):
        for k in range(KINDS):
            for i in back:
                plain[k * NOTE + a + i] = z[k * NOTE + a + i]
        out.append((what, plain.clone()))
    for k in range(KINDS):
        plain[k * NOTE + PITCH : k * NOTE + a] = z[k * NOTE + PITCH : k * NOTE + a]
    out.append(("Loudness", plain.clone()))
    out.append(("Echo and voices", z))
    return out


def main():
    d = np.load(f"{OUT}/pool.npz")
    i3, i2 = targets(SHOWN)
    pool_loss = price(torch.tensor(d["v3"][:, i3.cpu().numpy()], dtype=torch.float32), torch.tensor(d["v2"][:, i2.cpu().numpy()], dtype=torch.float32))
    order = pool_loss.argsort(0)
    net, play, n = Ears(both=True), Player(), len(SHOWN)
    tried = {}

    def loss_of(l3, _, l2, who):
        r = torch.arange(len(who), device=DEV)
        return price(l3[r, i3[who]], l2[r, i2[who]])

    x, z, _ = sing(net, loss_of, pool_loss, SEED, watch=lambda stage, r, z, l: tried.__setitem__((stage, r), (z.clone(), l.clone())))
    sounds, songs, kept = [], [], []

    def add(j, zs):
        """Plays a song and scores it as everywhere else on the page."""
        with torch.no_grad():
            y = play(zs.to(DEV)[None])
            l3, _, l2 = net(quiet_noise(y))
        sounds.append(y[0].cpu().numpy())
        kept.append(full_size(zs).cpu().numpy())
        return dict(sound=len(sounds) - 1, v3=round(l3[0, i3[j]].sigmoid().item(), 3), v2=round(l2[0, i2[j]].sigmoid().item(), 3))

    top = order[torch.randperm(48, generator=torch.Generator().manual_seed(SEED))[:6]]  # as in sing
    Z = torch.tensor(d["z"])
    for j, name in enumerate(SHOWN):
        rank = {int(p): k + 1 for k, p in enumerate(order[:, j])}
        taken = [int(p) for p in top[:, j]]
        # Three that were thrown out, simply the first of the pool that were not taken.
        lost = [p for p in range(9) if p not in taken][:3]
        random = [add(j, Z[p]) | dict(rank=rank[p], kept=k) for k, ps in ((False, lost), (True, taken)) for p in ps]
        # The end of each short search: the best of its last round.
        zs, l = tried["short", 15]
        short = [zs[j * 6 + k][l[j * 6 + k].argmin()] for k in range(6)]
        # The one kept is the one the long search started from.
        first = tried["long", 0][0][j].mean(0)
        start = torch.stack([tried["short", 15][0][j * 6 + k].mean(0) for k in range(6)])
        won = int((start - first).norm(dim=1).argmin())
        short = [add(j, s) | dict(kept=k == won) for k, s in enumerate(short)]
        long = []
        for r in ROUNDS:
            zs, l = tried["long", r]
            o = l[j].argsort()
            long.append(dict(round=r + 1, best=add(j, zs[j, o[0]]), typical=add(j, zs[j, o[len(o) // 2]])))
        songs.append(dict(name=name, random=random, short=short, long=long, final=add(j, z[j]), built=[add(j, s) | dict(what=w) for w, s in built_up(z[j])]))
        print(name, "| random", [(s["rank"], s["v3"]) for s in random], "| short", [(s["v3"], s["v2"], s["kept"]) for s in short], "| long", [(s["round"], s["best"]["v3"], s["typical"]["v3"]) for s in long], "| final", songs[-1]["final"]["v3"], songs[-1]["final"]["v2"], "| built", [(s["what"], s["v3"], s["v2"]) for s in songs[-1]["built"]])
    count = dict(pool=POOL, starts=6, short=sum(v[0][:6].shape[0] * v[0].shape[1] for k, v in tried.items() if k[0] == "short"), long=sum(v[0].shape[1] for k, v in tried.items() if k[0] == "long"), final=tried["final", 0][0].shape[1])
    print(count)
    np.savez(f"{OUT}/making.npz", x=np.stack(sounds), z=np.stack(kept))
    json.dump(dict(songs=songs, count=count), open(f"{OUT}/making.json", "w"))


if __name__ == "__main__":
    main()
