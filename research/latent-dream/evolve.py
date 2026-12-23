"""Dreams from a small synthesizer. It can only play a few notes with a
smooth pitch and loudness curve, overtones, trill and breath, so whatever it is
asked for comes out as a clean call. The settings are bred: many variations are
played to the model, the best are kept and varied again, which needs no
gradient.

A song is a loop of 3 s, so every window holds all of it.
"""

import math

import torch
from dream import DEV, RATE, WIN, coloured, crops, unit

VOICES = 2
PITCH, LOUD, OTHER = 5, 4, 14
SIZE = VOICES * (PITCH + LOUD + OTHER)


def curve(points, u):
    """Smooth curve through equally spaced points [N, K], read at u [N, T]."""
    k = points.shape[1] - 1
    p = u.clamp(0, 1) * k
    i = p.floor().long().clamp(max=k - 1)
    f = p - i
    f = f * f * (3 - 2 * f)
    return torch.gather(points, 1, i) * (1 - f) + torch.gather(points, 1, i + 1) * f


def play(z, noise):
    """Settings z [N, SIZE] (about -3 to 3 each) -> loops [N, WIN]."""
    n = z.shape[0]
    t = torch.arange(WIN, device=z.device) / RATE
    out = 0
    for v in z.reshape(n, VOICES, -1).unbind(1):
        pitch, loud, o = v.split([PITCH, LOUD, OTHER], 1)
        o = torch.sigmoid(o)[:, :, None]
        span = lambda k, lo, hi: lo * (hi / lo) ** o[:, k]
        period = span(0, 0.06, 2.0)
        count = span(1, 1, 40).round()
        note = (span(2, 0.15, 0.95) * period).clamp(max=1.2)
        start = o[:, 3] * 1.0
        base = span(4, 200, 8000)
        second = 12 * (o[:, 5] - 0.5) * 2 * (o[:, 6] > 0.5)  # every other note, semitones
        q = (t[None] - start) / period
        k = q.floor()
        on = (k >= 0) & (k < count) & (t[None] < WIN / RATE - 0.05)
        u = (q - k) * period / note
        on = (on & (u < 1)).float()
        wob = 0.12 * o[:, 7] ** 2 * torch.sin(2 * math.pi * span(8, 5, 80) * t)
        octaves = 0.45 * curve(pitch, u) + second / 12 * (k % 2) + wob
        f = (base * 2**octaves).clamp(100, 14000)
        phase = 2 * math.pi * torch.cumsum(f.double() / RATE, 1).remainder(1.0).float()
        roll = 0.4 + 7 * o[:, 9]
        s = 0
        for h in range(1, 9):
            s = s + torch.sin(h * phase) * h**-roll * (h * f < 14500)
        edge = 0.012
        env = torch.minimum(u * note / edge, (1 - u) * note / edge).clamp(0, 1) * torch.exp(0.8 * curve(loud, u))
        trem = 1 - o[:, 10] ** 2 * (0.5 + 0.5 * torch.sin(2 * math.pi * span(11, 8, 200) * t))
        breath = o[:, 12] ** 3
        s = s * ((1 - breath) + breath * noise * 1.5)
        out = out + s * env * on * trem * 10 ** (-1.5 * o[:, 13])
    return unit(out + 1e-6 * noise)


def evolve(net, loss_of, n, pop=60, keep=12, rounds=35, seed=0, say=15, jitter=0.3):
    """loss_of(what the model gives, which target each window is for) -> one
    loss per window, lower is better. Returns the best loops [n, WIN] and their
    settings and losses."""
    rng = torch.Generator(DEV).manual_seed(seed)
    noise = unit(torch.nn.functional.avg_pool1d(coloured(1, WIN, torch.zeros(1, device=DEV), rng)[:, None], 41, 1, 20)[:, 0])
    who = torch.arange(n, device=DEV)[:, None]
    mid = torch.zeros(n, 1, SIZE, device=DEV)
    dev = torch.full((n, 1, SIZE), 1.6, device=DEV)
    top = None
    w = torch.log(torch.tensor(keep + 0.5)) - torch.log(torch.arange(1, keep + 1).float())
    w = (w / w.sum()).to(DEV)[None, :, None]

    def score(z, per):
        """Mean loss [n, m] of settings z [n, m, SIZE] over `per` windows."""
        m = z.shape[1]
        f, g = z.reshape(-1, SIZE), who.expand(n, m).reshape(-1)
        l = [loss_of(*net(crops(play(c, noise), per, rng, jitter)), h.repeat_interleave(per)).reshape(-1, per).mean(1) for c, h in zip(f.split(40 // per), g.split(40 // per))]
        return torch.cat(l).reshape(n, m)

    with torch.no_grad():
        for r in range(rounds):
            m = pop * 5 if r == 0 else pop
            z = (mid + dev * torch.randn(n, m, SIZE, device=DEV, generator=rng)).clamp(-4, 4)
            if top is not None:
                z[:, :3] = top[:, :3]
            s = score(z, 1)
            o = s.argsort(1)[:, :keep]
            top = torch.gather(z, 1, o[:, :, None].expand(-1, -1, SIZE))
            new = (top * w).sum(1, keepdim=True)
            spread = ((top - mid) ** 2 * w).sum(1, keepdim=True).sqrt()
            mid = 0.2 * mid + 0.8 * new
            dev = (0.6 * dev + 0.4 * spread).clamp(0.08, 2)
            if say and (r % say == 0 or r == rounds - 1):
                print("round", r, s.gather(1, o)[:, 0].cpu().numpy().round(2), flush=True)
        # The best of the last three over four more windows each, so that one
        # lucky window does not decide.
        s = torch.stack([score(top[:, :3], 1) for _ in range(4)]).mean(0)
        l, k = s.min(1)
        best = top[torch.arange(n), k]
        return play(best, noise), best, l.cpu().numpy()
