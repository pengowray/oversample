"""A song for every species that BirdNET+ V3.0 knows, in one search for all of
them, and for the labels that only Perch 2.0 has.

  python every.py search [minutes]         goes on from every.npz if there is one
  python every.py search [minutes] weak    goes on for the species that V3.0 gives at
                                           most 50% in every-heard.npz
  python every.py search [minutes] perch   the labels only Perch has (names.py others)
  python every.py finish                   hears both songs of every species again,
                                           with Perch as judge: every-heard.npz
  python every.py finish perch
  python every.py show > every.txt         the results

A search per species (sing.py) takes about a minute, so all 11,725 would take
nine days. Here every song that is played is scored for every species at once,
and each species keeps the best song it has had (MAP-Elites, Mouret and Clune
2015). A new song is a changed copy of a species' best song, or a mix of the
best songs of two species, and it may turn out to be the best for a third.

With the BirdNETs each species keeps two songs, from two ways to say what is
best:
  price   both BirdNETs have to be sure, as in sing.py
  apart   the same, and the species has to be ahead of all other species too

A new song is heard once more on two further windows if it may be better, and on
five with "weak". That search begins by hearing the weak species' best songs
again on six windows. A song that was kept because of one lucky window loses its
lead that way, and a better one can take its place.
"""

import json
import os
import sys
import time
import warnings

import names
import numpy as np
import torch
from bank import Meter, as_stored
from bank import STEP as STORED
from dream import DEV, OUT, WIN, Ears, crops, labels, reading
from judge import PERCH, Perch
from onnx_torch import Net
from sing import quiet_noise, shifted
from song import KINDS, NOTE, SIZE, Player
from torch.nn.functional import softplus

B = 80  # songs at a time; the traced networks take no other number
LIMIT = 4.5  # settings stay within this, as the pages store them


def traced(net, x):
    """The same network, 1.5 times as fast, for windows of the shape of x only."""

    class One(torch.nn.Module):
        def forward(self, x):
            return tuple(net(x))

    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        return torch.jit.freeze(torch.jit.trace(One().eval(), x, check_trace=False))


def full(x):
    return torch.cat([x, x.new_zeros(B - len(x), x.shape[1])]) if len(x) < B else x


def up(x):
    """32 kHz -> 48 kHz"""
    X = torch.nn.functional.pad(torch.fft.rfft(x), (0, WIN // 4))
    return torch.fft.irfft(X, n=WIN * 3 // 2) * 1.5


def lead(l):
    """How far each class is above the best of the others, [N, classes]."""
    top = l.topk(2, 1).values
    return l - torch.where(l == top[:, :1], top[:, 1:], top[:, :1])


class Fast(Player):
    """The synthesizer for the search: compiled, a voice takes 7 ms instead of
    130. That needs B songs every time. Its sound differs from Player's by about
    0.1%, so the results are measured with Player."""

    def __init__(self):
        super().__init__()
        self.quick = torch.compile(super().voice)

    def voice(self, z, higher=None):
        n, higher = len(z), z.new_zeros(len(z), 1) if higher is None else higher
        if n < B:
            z, higher = torch.cat([z, z.new_zeros(B - n, SIZE)]), torch.cat([higher, z.new_zeros(B - n, 1)])
        return self.quick(z, higher)[:n]


class BirdNETs:
    """For up to B windows: what they cost for every species [ways, N, species],
    V3.0's scores before the sigmoid, V2.4's (0 for a species it lacks), and how
    far the species is ahead of all others in V3.0. A lower cost is better."""

    file, ways = f"{OUT}/every.npz", ("price", "apart")

    def __init__(self):
        net, x = Ears(both=True), torch.randn(B, WIN, device=DEV) * 0.05
        self.v3 = traced(lambda x: (lambda l, g: (l, reading(g)))(*net.v3(x)), x)
        self.v2 = traced(net.v2, up(x))
        two = torch.tensor(names.second(), device=DEV)
        self.has, self.two, self.at = two >= 0, two, two.clamp(min=0)
        self.names = [r["scientific_name"] for r in labels()]

    def raw(self, x):
        """V3.0's scores, its reading of the place, and V2.4's scores."""
        n, x = len(x), full(x)
        return *(v[:n] for v in self.v3(x)), self.v2(up(x))[0][:n]

    def __call__(self, x):
        l3, _, l2 = self.raw(x)
        half = lambda v: 0.5 * torch.where(self.has, v, 0.0)
        s2, ahead = l2[:, self.at], lead(l3)
        price = softplus(5 - l3) + half(softplus(4 - s2))
        apart = price + softplus(2 - ahead) + half(softplus(2 - lead(l2)[:, self.at]))
        return torch.stack([price, apart]), l3, torch.where(self.has, s2, 0.0), ahead


class OnlyPerch:
    """The same for the labels only Perch has. Its shares of all labels add up to
    1, so a label that is likely is also ahead of the others."""

    file, ways = f"{OUT}/every-perch.npz", ("share",)

    def __init__(self):
        about = json.load(open(f"{OUT}/perch-only.json"))
        self.at = torch.tensor([a["label"] for a in about], device=DEV)
        self.names = [a["name"] for a in about]
        self.has = torch.zeros(len(about), dtype=torch.bool, device=DEV)
        self.two = torch.full((len(about),), -1, device=DEV)
        with torch.autocast(DEV, torch.float16):
            self.net = traced(Net(PERCH, ["label"], DEV), torch.randn(B, 160000, device=DEV) * 0.05)

    def __call__(self, x):
        n = len(x)
        with torch.autocast(DEV, torch.float16):
            l = self.net(full(torch.cat([x, x], 1)[:, :160000]))[0][:n].float()
        p = l.log_softmax(1)[:, self.at]
        return -p[None], p - torch.log(-torch.expm1(p.clamp(max=-1e-6))), torch.zeros_like(p), lead(l)[:, self.at]


def songs(file, names):
    """The saved songs, if they belong to these species in this order."""
    d = np.load(file)
    assert d["names"].tolist() == names, f"{file} has the songs of other labels"
    return d


class Best:
    """The best song of each species, for each way."""

    def __init__(self, ears):
        w, n, self.names = len(ears.ways), len(ears.names), ears.names
        self.two = ears.two  # V2.4's label for the species, or -1
        self.z = torch.zeros(w, n, SIZE, device=DEV)
        self.loss = torch.full((w, n), 1e9, device=DEV)
        self.l3 = torch.zeros(w, n, device=DEV)
        self.l2 = torch.zeros(w, n, device=DEV)
        self.lead = torch.zeros(w, n, device=DEV)
        self.step = torch.full((w, n), 0.25, device=DEV)  # how much a copy is changed
        self.tried = torch.zeros(n, device=DEV)  # songs made for the species, older ones count less
        self.won = torch.zeros(n, device=DEV)  # how many of them were better
        self.count = 0  # songs played in all

    def save(self, file, history):
        v = {k: v.cpu().numpy() for k, v in vars(self).items() if torch.is_tensor(v)}
        np.savez(file + ".part.npz", count=self.count, history=np.array(history), names=self.names, **v)
        os.replace(file + ".part.npz", file)

    def load(self, file):
        d, two = songs(file, self.names), self.two
        for k, v in vars(self).items():
            if torch.is_tensor(v):
                setattr(self, k, torch.tensor(d[k], device=DEV))
        # A species that now has another label in V2.4 has to be judged again.
        self.loss[:, self.two != two], self.two = 1e9, two
        self.count = int(d["count"])
        return d["history"].tolist()


class Search:
    def __init__(self, ears, seed):
        torch.manual_seed(seed)
        self.rng = torch.Generator(DEV).manual_seed(seed)
        self.ears, self.play, self.n = ears, Fast(), len(ears.names)
        self.best, self.waiting = Best(ears), None
        self.more = 2  # further windows for a song that may be better
        self.turns = torch.ones(self.n, device=DEV)  # 0: no songs are made for the species
        genus = {}
        for k, s in enumerate(ears.names):
            genus.setdefault(s.split()[0], []).append(k)
        # A table with 32 species of the same genus for each, with repeats.
        rng = np.random.default_rng(seed)
        self.kin = torch.tensor(np.stack([rng.choice(genus[s.split()[0]], 32) for s in ears.names]), device=DEV)

    def hear(self, x):
        """One window of each song, with its own start, speed, echo and noise."""
        return self.ears(crops(x, 1, self.rng, 0.3))

    def judge(self, z, step, target=None):
        """Plays up to B songs and hears one window of each. A song that clearly
        beats a species' best there waits until B of them are together. The loss
        of a song differs by 0.5 from window to window, less if it is low."""
        x = self.play(z)
        one = self.hear(x)
        k = (one[0] < self.best.loss[:, None] * 0.95 - 0.1).any(2).any(0).nonzero()[:, 0]
        self.best.count += len(z)
        if target is None:
            target = torch.full((len(z),), -1, device=DEV)
        else:
            self.best.tried.index_add_(0, target, torch.ones(len(z), device=DEV))
        new = [x[k], z[k], step[k], target[k], one[0][:, k].transpose(0, 1), *(v[k] for v in one[1:])]
        self.waiting = new if self.waiting is None else [torch.cat(v) for v in zip(self.waiting, new)]
        if len(self.waiting[0]) >= B:
            now = [v[:B] for v in self.waiting]
            self.waiting = [v[B:].clone() for v in self.waiting]
            self.again(*now)

    def again(self, x, z, step, target, loss, *heard):
        """Further windows. The mean of all of them has to beat the best."""
        best, more = self.best, [self.hear(x) for _ in range(self.more)]
        loss = (loss.transpose(0, 1) + sum(m[0] for m in more)) / (1 + len(more))
        heard = [(u + sum(m[k + 1] for m in more)) / (1 + len(more)) for k, u in enumerate(heard)]
        low, who = loss.min(1)  # [ways, species]
        won = torch.zeros(len(z), dtype=torch.bool, device=DEV)
        for w in range(len(loss)):
            s = (low[w] < best.loss[w]).nonzero()[:, 0]
            k = who[w, s]
            for name, v in zip(("l3", "l2", "lead"), heard):
                getattr(best, name)[w, s] = v[k, s]
            best.loss[w, s], best.z[w, s], best.step[w, s] = low[w, s], z[k], step[k]
            won[k[target[k] == s]] = True
        best.won.index_add_(0, target[won], torch.ones(int(won.sum()), device=DEV))

    def only(self, species, windows=6):
        """Makes songs for these species only, and hears their best songs again."""
        b, self.more = self.best, 5
        self.turns = torch.zeros(self.n, device=DEV).index_fill_(0, species, 1.0)
        for w in range(len(b.z)):
            for s in species.split(B):
                x = self.play(b.z[w, s])
                h = [self.hear(x) for _ in range(windows)]
                k = torch.arange(len(s), device=DEV)
                b.loss[w, s] = sum(m[0][w, k, s] for m in h) / windows
                for name, j in (("l3", 1), ("l2", 2), ("lead", 3)):
                    getattr(b, name)[w, s] = sum(m[j][k, s] for m in h) / windows

    def fine(self):
        """Species whose song is good enough to look for others first."""
        b = self.best
        return ((b.l3 > 3) & ((b.l2 > 1) | ~self.ears.has) & (b.lead > 1)).any(0)

    def new(self):
        """B new songs: whom they are for, their settings, and their step."""
        b, r, ways = self.best, lambda *s: torch.rand(*s, device=DEV), len(self.ears.ways)
        # A species whose songs still get better has more turns, and one with a
        # good song fewer.
        t = torch.multinomial((b.won + 1) / (b.tried + 4) * torch.where(self.fine(), 0.2, 1.0) * self.turns + 0.01 * self.turns, B)
        way, kin = torch.randint(ways, (B,), device=DEV), lambda: self.kin[t, torch.randint(32, (B,), device=DEV)]
        # One in six starts from the best song of a relative.
        a = b.z[way, torch.where(r(B) < 1 / 6, kin(), t)]
        step = (b.step[way, t] * torch.exp(0.4 * torch.randn(B, device=DEV))).clamp(0.01, 0.8)
        # The other parent: a relative or anyone.
        o = b.z[torch.randint(ways, (B,), device=DEV), torch.where(r(B) < 0.5, kin(), torch.randint(self.n, (B,), device=DEV))]
        share = torch.tensor([1.0, 0.3, 0.1], device=DEV)[torch.randint(3, (B,), device=DEV)]
        z = a + step[:, None] * torch.randn(B, SIZE, device=DEV) * (r(B, SIZE) < share[:, None])
        z = z + (r(B, 1) < 0.5) * 0.3 * torch.randn(B, 1, device=DEV) * (o - a)
        # One in six takes over a whole kind of note.
        i, j = torch.randint(KINDS, (2, B), device=DEV)
        at = torch.arange(NOTE, device=DEV)[None]
        note = torch.gather(o, 1, at + j[:, None] * NOTE)
        z = torch.where(r(B, 1) < 1 / 6, z.scatter(1, at + i[:, None] * NOTE, note), z)
        return t, z.clamp(-LIMIT, LIMIT), step

    def row(self, start):
        """One row of the history: songs, minutes, then for each way the shares
        of species whose best song the model gives more than 50% and 90%, which
        it also puts first, which V2.4 gives more than 50%, and the mean loss."""
        b, has, share = self.best, self.ears.has, lambda v: v.float().mean().item()
        v = [b.count, (time.time() - start) / 60]
        for w in range(len(b.l3)):
            v += [share(b.l3[w] > 0), share(b.l3[w] > 2.2), share(b.lead[w] > 0), share(b.l2[w, has] > 0) if has.any() else 0, b.loss[w].mean().item()]
        return v


def first_songs():
    """All songs from the earlier searches."""
    z = [np.load(f"{OUT}/{f}.npz")["z"] for f in ("pool", "bank")]
    z += [np.load(f"{OUT}/{f}")["z"] for f in sorted(os.listdir(OUT)) if f.startswith(("species_song", "spots_song"))]
    z = np.concatenate([v for v in z if v.shape[1] == SIZE])
    return torch.tensor(z, dtype=torch.float32).clamp(-LIMIT, LIMIT)


def search(ears, minutes, weak=False):
    start = time.time()
    s, history = Search(ears, int(start)), []
    show = lambda v: print(f"{v[0]:9.0f} songs {v[1]:6.1f} min  " + "  |  ".join(f"{n}: >50% {a:.3f} >90% {b:.3f} first {c:.3f}, V2.4 >50% {d:.3f}, mean loss {e:.2f}" for n, (a, b, c, d, e) in zip(ears.ways, np.reshape(v[2:], (-1, 5)))), flush=True)
    if os.path.exists(ears.file):
        history = s.best.load(ears.file)
        if (s.best.loss > 1e8).any():
            for z in s.best.z.clone().reshape(-1, SIZE).split(B):
                s.judge(z, torch.full((len(z),), 0.25, device=DEV))
    else:
        z = first_songs()
        if len(ears.ways) == 1:  # the songs of all other species too
            z = torch.cat([torch.tensor(np.load(BirdNETs.file)["z"]).reshape(-1, SIZE), z[torch.randperm(len(z))[:9600]]])
        print(len(z), "songs from before", flush=True)
        for k, c in enumerate(z[torch.randperm(len(z))].split(B)):
            c = c.to(DEV)
            s.judge(c, torch.full((len(c),), 0.25, device=DEV))
            if k % 100 == 99:
                show(s.row(start))
        s.best.save(ears.file, history)
    if weak:
        k = np.nonzero(np.load(ears.file.replace(".npz", "-heard.npz"))["v3"][1] <= 0.5)[0]
        s.only(torch.tensor(k, device=DEV))
        print(f"{len(k)} weak species heard again, {(time.time() - start) / 60:.1f} min", flush=True)
    said = saved = time.time()
    while time.time() - start < minutes * 60:
        t, z, step = s.new()
        s.judge(z, step, t)
        s.best.tried[t] *= 0.97
        s.best.won[t] *= 0.97
        if time.time() - said > 60:
            said = time.time()
            history.append(s.row(start))
            show(history[-1])
        if time.time() - saved > 300:
            saved = time.time()
            s.best.save(ears.file, history)
    s.best.save(ears.file, history)


# ---- the results

WINDOWS = 6


class Hearing:
    """A song once more, with its settings as the page stores them: the mean over
    windows that no search has heard, and Perch's opinion."""

    def __init__(self, ears):
        self.ears, self.birds = ears, isinstance(ears, BirdNETs)
        self.nets, self.perch, self.play, self.meter = ears if self.birds else BirdNETs(), Perch(), Player(), Meter()
        self.mine = names.perch()[0]
        if not self.birds:  # some of Perch's labels that V3.0 lacks are in V2.4
            left = names.left()
            self.two = torch.tensor([left.get(n, -1) for n in ears.names], device=DEV)

    def __call__(self, z, own):
        """z [N, 80] as stored, for the species `own`. For each: V3.0's and V2.4's
        share for it (-1 if the model lacks it) and their first choice, the place,
        and Perch's rank, share and first choice."""
        out = {k: [] for k in ("v3", "v3_top", "v2", "v2_top", "place", "rank", "share", "perch_top")}
        for z, own in zip(torch.tensor(z * STORED, device=DEV).split(40), torch.tensor(own, device=DEV).split(40)):
            x = self.play(z)
            heard = [self.nets.raw(c) for c in torch.cat([shifted(v[None], WINDOWS) for v in x]).split(B)]
            l3, place, l2 = (torch.cat(v).float() for v in zip(*heard))
            by_song = lambda v: v.reshape(len(x), WINDOWS, -1).mean(1)
            p3, p2 = by_song(l3.sigmoid()), by_song(l2.sigmoid())
            two = (self.nets if self.birds else self).two[own]
            b = torch.where(two >= 0, p2.gather(1, two.clamp(min=0)[:, None])[:, 0], -1.0)
            if self.birds:
                a = p3.gather(1, own[:, None])[:, 0]
                wanted = [self.perch.names[self.mine[j][0]] if self.mine[j] else "" for j in own.tolist()]
            else:
                a, wanted = torch.full_like(b, -1.0), [self.ears.names[j] for j in own.tolist()]
            says = self.perch.says(quiet_noise(x, seed=1).cpu().numpy(), wanted, top=1)
            row = (a, p3.argmax(1), b, p2.argmax(1), by_song(self.meter.axes(place)), [s["rank"] or 0 for s in says], [s["share"] or 0.0 for s in says], [self.perch.names.index(s["top"][0][0]) for s in says])
            for k, v in zip(out, row):
                out[k].append(torch.as_tensor(v).cpu())
        return {k: torch.cat(v).numpy() for k, v in out.items()}


def finish(ears):
    z, n = as_stored(songs(ears.file, ears.names)["z"]), len(ears.names)
    hear = Hearing(ears)
    rows = [hear(v, np.arange(n)) for v in z]
    out = dict(z=z, names=ears.names, **{k: np.stack([r[k] for r in rows]) for k in rows[0]})
    if hear.birds:  # the songs of sing.py, which had a search of their own
        best = {}
        for f in sorted(os.listdir(OUT)):
            if f.startswith("species_song"):
                d = np.load(f"{OUT}/{f}")
                for s, v, l in zip(d["names"], d["z"], d["loss"]):
                    if str(s) not in best or l < best[str(s)][0]:
                        best[str(s)] = (float(l), v)
        own = np.array([ears.names.index(s) for s in best])
        z = as_stored(np.stack([np.pad(v, (0, SIZE - len(v)), constant_values=-LIMIT) for _, v in best.values()]))
        out |= dict(sing_own=own, sing_z=z, **{f"sing_{k}": v for k, v in hear(z, own).items()})
    np.savez(ears.file.replace(".npz", "-heard.npz"), **out)


def show():
    """Shares of species, per way and group."""
    h, L, has = np.load(BirdNETs.file.replace(".npz", "-heard.npz")), labels(), np.array(names.second()) >= 0
    d = np.load(BirdNETs.file)
    print(f"{int(d['count'])} songs played\n")
    group = np.array([r["taxon_group"] for r in L])
    knows = h["rank"][0] > 0
    own = np.arange(len(L))
    for w, way in enumerate(BirdNETs.ways):
        v3, v2, first, rank = h["v3"][w], h["v2"][w], h["v3_top"][w] == own, h["rank"][w]
        print(f"{way}: shares of the species{'V3.0 >50%':>14}{'>90%':>7}{'first':>7}{'V2.4 >50%':>12}{'>90%':>7}{'Perch 1st':>12}{'top 5':>7}{'top 100':>9}")
        sets = [("all", np.ones(len(L), bool)), ("V2.4 has them", has), ("V2.4 lacks them", ~has)] + [(g, group == g) for g in ("Aves", "Insecta", "Amphibia", "Mammalia")]
        sets += [("V3.0 > 50%", v3 > 0.5), ("both > 50%", (v3 > 0.5) & (v2 > 0.5)), ("only V3.0 > 50%", (v3 > 0.5) & has & (v2 <= 0.5)), ("neither > 50%", (v3 <= 0.5) & (v2 <= 0.5))]
        for name, s in sets:
            a, b, c = s, s & has, s & knows
            if s.sum():
                print(f"  {name:18}{s.sum():6}" + "".join(f"{x:{q}.3f}" for x, q in ((np.mean(v3[a] > 0.5), 14), (np.mean(v3[a] > 0.9), 7), (np.mean(first[a]), 7), (np.mean(v2[b] > 0.5) if b.any() else np.nan, 12), (np.mean(v2[b] > 0.9) if b.any() else np.nan, 7), (np.mean(rank[c] == 1) if c.any() else np.nan, 12), (np.mean(rank[c] <= 5) if c.any() else np.nan, 7), (np.mean(rank[c] <= 100) if c.any() else np.nan, 9))))
        print()
    own = h["sing_own"]
    print(f"The {len(own)} species with a search of their own (sing.py), Perch 1st: {np.mean(h['sing_rank'] == 1):.3f}; their songs from this search: " + ", ".join(f"{w} {np.mean(h['rank'][k][own] == 1):.3f}" for k, w in enumerate(BirdNETs.ways)))
    own = np.arange(len(L))
    print("Perch 1st, price and apart, for the species with an even number (to choose the way) and an odd one (to report):")
    for odd in (0, 1):
        s = knows & (own % 2 == odd)
        print(f"  {'odd ' if odd else 'even'}{s.sum():6}" + "".join(f"{np.mean(h['rank'][w][s] == 1):9.4f}" for w in range(2)))
    f = OnlyPerch.file.replace(".npz", "-heard.npz")
    if os.path.exists(f):
        h, n = np.load(f), int(np.load(OnlyPerch.file)["count"])
        s, r, v2 = h["share"][0], h["rank"][0], h["v2"][0]
        print(f"\nLabels only Perch has: {len(s)}, {n} songs played; Perch gives more than 50% to {np.mean(s > 0.5):.3f} of them and has {np.mean(r == 1):.3f} 1st. V2.4 has {np.sum(v2 >= 0)} of them and gives more than 50% to {np.sum(v2 > 0.5)}.")


if __name__ == "__main__":
    a = sys.argv[1:]
    with torch.no_grad():
        ears = OnlyPerch if "perch" in a else BirdNETs
        if a[0] == "search":
            search(ears(), float(([v for v in a[1:] if v[0].isdigit()] or [60])[0]), "weak" in a)
        elif a[0] == "finish":
            finish(ears())
        else:
            show()
