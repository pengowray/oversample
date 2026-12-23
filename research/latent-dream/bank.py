"""A bank of synthesizer songs spread over V3.0's latent space, for the sliders
of page/explore.html.

  python bank.py grow       from the pool of sing.py, songs are changed at random
                            towards places where real sounds are; writes bank.npz
  python bank.py measure    picks the songs for the page and measures each over
                            six windows
  python bank.py reach      how far those songs go on the axes, against real sounds
  python bank.py again      measures the songs of `grow` and `near` once more
  python bank.py near       changed versions of the songs the page starts from
                            (every.py finish), as the page changes them
  python bank.py apart      how good that guess is for songs unlike the training
  python bank.py learn      a small network that guesses a song's place from its
                            settings, for songs changed by hand on the page
"""

import sys
import time

import numpy as np
import torch
from dream import DEV, OUT, Ears, reading
from sing import shifted
from song import KINDS, LOUD, NOTE, PITCH, SIZE, Player
from spots import load

from bundle import IDS, marks

GROWN, WINDOWS = 24000, 2
AXES = 12 + 26
NEAR, NEAR_TEST = 9600, 960
PAGE_SONGS, PAGE_WINDOWS = 6000, 6
STEP = np.float32(4.5 / 127)  # the page has settings as whole numbers of -127 to 127


def as_stored(z):
    return np.round(np.clip(z, -4.5, 4.5) / STEP).astype(np.int8)


class Meter:
    """Places of songs on the 12 axes and then in the directions of the 26 uncommon
    kinds of sound (../latent-decode), in standard deviations of real sounds."""

    def __init__(self):
        v, A, _, mean, _ = load()
        A = np.concatenate([A, marks()[0]])
        middle = (v @ A.T).mean(0)  # 0 for the axes
        P = v @ A.T - middle
        self.sd = P.std(0)
        self.middle = torch.tensor(middle / self.sd, device=DEV, dtype=torch.float32)
        self.real = torch.tensor(P / self.sd, device=DEV, dtype=torch.float32)
        self.A = torch.tensor(A / self.sd[:, None], device=DEV, dtype=torch.float32)
        self.mean = torch.tensor(mean, device=DEV)
        self.net, self.play = Ears(), Player()

    def axes(self, r):
        return (r - self.mean) @ self.A.T - self.middle

    def __call__(self, z, windows):
        """z [N, SIZE] -> [N, windows, AXES]"""
        x = torch.cat([shifted(v[None], windows) for v in self.play(z)])
        return torch.cat([self.axes(reading(self.net(c)[1])) for c in x.split(48)]).reshape(len(z), windows, AXES)


def grow():
    t = time.time()
    m, rng = Meter(), torch.Generator(DEV).manual_seed(0)
    d = np.load(f"{OUT}/pool.npz")
    Z = torch.zeros(len(d["z"]) + GROWN, SIZE, device=DEV)
    P = torch.zeros(len(Z), AXES, device=DEV)
    n = len(d["z"])
    Z[:n] = torch.tensor(d["z"], device=DEV)
    P[:n] = m.axes(torch.tensor(d["reading"], device=DEV, dtype=torch.float32))
    w = torch.tensor([1.0] * 6 + [0.4] * 6 + [0.0] * (AXES - 12), device=DEV)  # the page has sliders for the first six
    r = lambda *s: torch.rand(*s, device=DEV, generator=rng)
    reach = lambda: torch.cdist(m.real[::8] * w, P[:n] * w).min(1).values.median().item()
    print("median distance from a real moment to the nearest song", round(reach(), 2), flush=True)
    while n < len(Z):
        # Where real sounds are, pushed outwards a little; the nearest of a
        # random third of the songs is changed, or crossed with another.
        goal = m.real[(r(32) * len(m.real)).long()] * (0.8 + 0.6 * r(32, 1))
        far = torch.cdist(goal * w, P[:n] * w) + 1e6 * (r(1, n) > 0.33)
        a, b = far.topk(2, 1, largest=False).indices.unbind(1)
        z = torch.where(r(32, SIZE) < 0.8, Z[a], Z[b]) if n % 64 else Z[a]
        some = r(32, SIZE) < 0.1 + 0.4 * r(32, 1)
        z = (z + some * torch.randn(32, SIZE, device=DEV, generator=rng) * 0.8).clamp(-4.5, 4.5)
        Z[n : n + 32], P[n : n + 32] = z, m(z, WINDOWS).mean(1)
        n += 32
        if n % 3200 == 0:
            print(n, "songs,", round(reach(), 2), f"{time.time() - t:.0f} s", flush=True)
            np.savez(f"{OUT}/bank.npz", z=Z[:n].cpu().numpy(), p=P[:n].cpu().numpy())
    np.savez(f"{OUT}/bank.npz", z=Z.cpu().numpy(), p=P.cpu().numpy())


def again():
    """New measurements of the songs of `grow` and `near`, for a changed Meter."""
    m = Meter()
    for f in ("bank", "bank-near"):
        z = np.load(f"{OUT}/{f}.npz")["z"]
        P = torch.cat([m(torch.tensor(c, device=DEV), WINDOWS).mean(1) for c in np.array_split(z, len(z) // 32)])
        np.savez(f"{OUT}/{f}.npz", z=z, p=P.cpu().numpy())
        print(f, len(z), "songs", flush=True)


def measure():
    m, d = Meter(), np.load(f"{OUT}/bank.npz")
    P = torch.tensor(d["p"], device=DEV)[:, :6]
    # Spread evenly over the six axes: always the song furthest from those taken.
    take, near = [int(P.norm(dim=1).argmin())], torch.full((len(P),), 1e9, device=DEV)
    for _ in range(PAGE_SONGS - 1):
        near = torch.minimum(near, (P - P[take[-1]]).norm(dim=1))
        take.append(int(near.argmax()))
    z = torch.tensor(as_stored(d["z"][take]) * STEP, device=DEV)
    W = torch.cat([m(c, PAGE_WINDOWS) for c in z.split(16)])
    np.savez(f"{OUT}/bank-page.npz", z=z.cpu().numpy(), p=W.mean(1).cpu().numpy(), take=take, spread=W.std(1).cpu().numpy())
    print("one song's readings differ by", W.std(1).mean(0).cpu().numpy().round(2), "between windows, songs by", W.mean(1).std(0).cpu().numpy().round(2))
    reach(m)


def reach(m=None):
    """How far the page's songs go on the axes, against real sounds read over the
    same length of time (second.py real)."""
    m, d = m or Meter(), np.load(f"{OUT}/real-windows.npz")
    R = m.axes(torch.tensor(d["reading"], device=DEV)).cpu().numpy()
    a, b = (np.quantile(v, [0.02, 0.98], 0) for v in (np.load(f"{OUT}/bank-page.npz")["p"], R))
    np.save(f"{OUT}/real-reach.npy", b[1])  # for build_explore.py
    for k, n in enumerate([f"axis {k + 1}" for k in range(12)] + IDS):
        print(f"{n:16} songs reach {a[0][k]:5.1f} to {a[1][k]:4.1f}, real sounds {b[0][k]:5.1f} to {b[1][k]:4.1f}, share of the range {(a[1] - a[0])[k] / (b[1] - b[0])[k]:.2f}")


def near():
    """A third each: like the page's variations, each setting changed with a chance
    of 1.5 in 80 (a fifth stay as they are), and blends of two songs. The last NEAR_TEST are
    kept out of the training."""
    from build_explore import spots
    from build_species import best

    t = time.time()
    m, rng = Meter(), torch.Generator(DEV).manual_seed(1)
    S = torch.tensor(np.concatenate([best()[0]["z"] * STEP, spots()[1].clip(-4.5, 4.5)]), device=DEV, dtype=torch.float32)
    r = lambda *s: torch.rand(*s, device=DEV, generator=rng)
    pick = lambda n: (r(n) * len(S)).long()
    n = NEAR // 3
    a, b = pick(NEAR), pick(NEAR)
    far = torch.tensor([0.3, 0.7, 1.5], device=DEV)[(r(NEAR, 1) * 3).long()]
    noise = torch.randn(NEAR, SIZE, device=DEV, generator=rng)
    vary = S[a] + (r(NEAR, SIZE) < 0.6) * far * noise
    one = torch.where(r(NEAR, SIZE) < 1.5 / SIZE, 9 * r(NEAR, SIZE) - 4.5, S[a])
    f = r(NEAR, 1)
    blend = S[a] * (1 - f) + S[b] * f
    kind = torch.arange(NEAR, device=DEV)[:, None] % 3
    z = torch.where(kind == 0, vary, torch.where(kind == 1, one, blend)).clamp(-4.5, 4.5)
    P = torch.cat([m(c, WINDOWS).mean(1) for c in z.split(16)])
    np.savez(f"{OUT}/bank-near.npz", z=z.cpu().numpy(), p=P.cpu().numpy())
    print(NEAR, "songs near", len(S), "songs of the page,", round(time.time() - t), "s")


def features(z):
    """What the network gets, [N, SIZE] -> [N, 92]. explore.html has the same."""
    o = z[:, : KINDS * NOTE].reshape(-1, KINDS, NOTE)
    curves, rest = o[:, :, : PITCH + LOUD] / 3, torch.sigmoid(o[:, :, PITCH + LOUD :])
    used = rest[:, :, 12] > 0.25
    used = (used | (~used.any(1, keepdim=True) & (torch.arange(KINDS, device=z.device) == 0))).float()[:, :, None]
    times = (1 + 7.99 * rest[:, :, 3:4] ** 2).floor() / 8
    song = torch.sigmoid(z[:, KINDS * NOTE :])
    voices = (1 + 3.99 * song[:, 6:7] ** 4).floor()
    # The settings of a kind of note that is left out don't count.
    return torch.cat([(torch.cat([curves, rest, times, torch.ones_like(times)], 2) * used).flatten(1), song, song[:, 7:] * (voices > 1), voices / 4, song[:, 4:5] ** 2, song[:, 4:5] ** 2 * song[:, 5:6], used.sum(1) / 3, (times * used).sum(1) / 3], 1)


def fit(F, P, on):
    """The network, trained on the songs that `on` marks."""
    mean, sd = F[on].mean(0), F[on].std(0).clamp(min=1e-3)
    X, Y = ((F - mean) / sd)[on], P[on]
    S = torch.nn.SiLU
    net = torch.nn.Sequential(torch.nn.Linear(F.shape[1], 192), S(), torch.nn.Linear(192, 192), S(), torch.nn.Linear(192, AXES)).to(DEV)
    steps = 6000
    opt = torch.optim.AdamW(net.parameters(), 2e-3, weight_decay=0.05)
    plan = torch.optim.lr_scheduler.OneCycleLR(opt, 4e-3, steps)
    for _ in range(steps):
        i = torch.randint(len(X), (512,), device=DEV)
        loss = torch.nn.functional.smooth_l1_loss(net(X[i] + 0.03 * torch.randn_like(X[i])), Y[i])
        opt.zero_grad(), loss.backward(), opt.step(), plan.step()
    return mean, sd, net


def learn(apart=False):
    """apart: only prints how good the guess is for songs without a relative in the
    training (`grow` and `near` make songs from other songs)."""
    t = time.time()
    d, q = np.load(f"{OUT}/bank.npz"), np.load(f"{OUT}/bank-page.npz")
    torch.manual_seed(0)
    c = np.load(f"{OUT}/bank-near.npz")
    n = len(d["z"])
    left = np.zeros(n + NEAR, bool)
    left[q["take"][:1500]] = True  # never seen in training: the page's most scattered songs
    left[-NEAR_TEST:] = True
    Z, P = (torch.tensor(np.concatenate([d[k], c[k]]), device=DEV) for k in "zp")
    P[torch.tensor(q["take"], device=DEV)] = torch.tensor(q["p"], device=DEV)
    on = torch.tensor(~left, device=DEV)
    test = Z[torch.tensor(q["take"][:1500], device=DEV)]
    alike = torch.cat([(z[:, None] == test[None]).sum(2).max(1).values for z in Z.split(256)])  # settings shared with a test song
    near_test = torch.cat([(z[:, None] == Z[on][None, :, :]).sum(2).max(1).values for z in test.split(8)])
    print(f"of the 1500 test songs, {(near_test >= SIZE / 2).float().mean().item():.0%} share half or more of their settings with a song in the training")
    if apart:
        on &= alike < 8
        print(f"trained on the {int(on.sum())} songs that share fewer than 8 settings with each test song")
    F = features(Z)
    mean, sd, net = fit(F, P, on)
    rest = torch.tensor(left, device=DEV)
    XT, YT = ((F - mean) / sd)[rest], P[rest]
    with torch.no_grad():
        G = net(XT)
    e, all_e = (G - YT)[-NEAR_TEST:, :6].norm(dim=1), (YT - YT[-NEAR_TEST:].mean(0))[-NEAR_TEST:, :6].norm(dim=1)
    for k, what in enumerate(("variations", "few or no settings changed", "blends")):
        some = torch.arange(NEAR - NEAR_TEST, NEAR, device=DEV) % 3 == k
        print(f"near the page's songs, {what}: median error in the first six axes {e[some].median():.2f}, against {all_e[some].median():.2f} for always guessing the mean")
    G, YT = G[:-NEAR_TEST], YT[:-NEAR_TEST]
    r = 1 - ((G - YT) ** 2).mean(0) / YT.var(0)
    noise = (q["spread"][:1500] ** 2).mean(0) / PAGE_WINDOWS / YT.var(0).cpu().numpy()
    print("songs not seen in training: share of the variation it explains, the 12 axes, then the 26 kinds of sound", r.cpu().numpy().round(2))
    print("at most possible, because of the noise in one measurement", (1 - noise).round(2))
    print("median distance on the first six axes together", (G - YT)[:, :6].norm(dim=1).median().item(), "against", (YT - YT.mean(0))[:, :6].norm(dim=1).median().item(), "for always guessing the mean;", round(time.time() - t), "s")
    if apart:
        return
    np.savez(f"{OUT}/guess.npz", mean=mean.cpu().numpy(), sd=sd.cpu().numpy(), r2=r.cpu().numpy(), **{f"{n}{k}": getattr(net[k * 2], n).detach().cpu().numpy() for k in range(3) for n in ("weight", "bias")})


if __name__ == "__main__":
    if sys.argv[1] in ("learn", "apart"):
        learn(sys.argv[1] == "apart")
    else:
        with torch.no_grad():
            {"grow": grow, "again": again, "measure": measure, "reach": reach, "near": near}[sys.argv[1]]()
