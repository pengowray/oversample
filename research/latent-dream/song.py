"""A synthesizer for songs: up to three kinds of note, one after another, each
repeated a few times, and the whole phrase repeated until 3 s are full.

A note has a pitch curve and a loudness curve, overtones that a resonance can
strengthen (as a throat does), trill, tremble, breath and roughness. The song
can get louder or softer and faster or slower. What it can't make is texture.
"""

import math

import torch
from dream import DEV, RATE, WIN, unit

KINDS, PITCH, LOUD, OTHER, SONG = 3, 5, 4, 15, 4
NOTE = PITCH + LOUD + OTHER
SIZE = KINDS * NOTE + SONG
EVENTS = 48  # most notes in a song
OVERTONES = 14


def curve(points, u):
    """Smooth curve through equally spaced points [N, T, K], read at u [N, T]."""
    k = points.shape[2] - 1
    p = u.clamp(0, 1) * k
    i = p.floor().long().clamp(max=k - 1)
    f = p - i
    f = f * f * (3 - 2 * f)
    return torch.gather(points, 2, i[:, :, None])[:, :, 0] * (1 - f) + torch.gather(points, 2, i[:, :, None] + 1)[:, :, 0] * f


def slow_noise(hz, rng, n=WIN):
    """Noise that changes about `hz` times a second, RMS 1."""
    X = torch.fft.rfft(torch.randn(n, device=DEV, generator=rng))
    f = torch.fft.rfftfreq(n, 1 / RATE, device=DEV)
    return unit(torch.fft.irfft(X * torch.exp(-((f / hz) ** 2)), n=n)[None])


class Player:
    def __init__(self, seed=0):
        rng = torch.Generator(DEV).manual_seed(seed)
        self.breath = slow_noise(700, rng)
        self.rough = slow_noise(120, rng)
        self.t = torch.arange(WIN, device=DEV) / RATE

    def __call__(self, z):
        """Settings z [N, SIZE], about -3 to 3 each -> songs [N, WIN]."""
        N, T, t = len(z), WIN, self.t
        notes = z[:, : KINDS * NOTE].reshape(N, KINDS, NOTE)
        song = torch.sigmoid(z[:, KINDS * NOTE :])
        o = torch.sigmoid(notes[:, :, PITCH + LOUD :])  # [N, KINDS, OTHER]

        def span(v, lo, hi):
            return lo * (hi / lo) ** v

        length, gap = span(o[:, :, 1], 0.03, 0.9), span(o[:, :, 2], 0.01, 0.6)
        # A kind with a low level is left out, so a song can have one or two.
        used = o[:, :, 12] > 0.25
        used = used | (~used.any(1, keepdim=True) & (torch.arange(KINDS, device=DEV) == 0))
        times = (1 + 7.99 * o[:, :, 3] ** 2).floor() * used
        ends = times.cumsum(1)
        # The list of notes: which kind each is, when it starts.
        e = torch.arange(EVENTS, device=DEV)[None].expand(N, -1)
        pos = e % ends[:, -1:]
        kind = (pos[:, :, None] >= ends[:, None]).sum(2)
        tempo = span(song[:, 1:2], 0.94, 1.06) ** e
        l = torch.gather(length, 1, kind) * tempo
        g = torch.gather(gap, 1, kind) * tempo + (pos == ends[:, -1:] - 1) * span(song[:, 2:3], 0.01, 1.2)
        start = torch.cumsum(l + g, 1) - l - g + 0.3 * song[:, 3:4]
        n = (torch.searchsorted(start.contiguous(), t[None].expand(N, -1).contiguous(), right=True) - 1).clamp(min=0)
        at, dur = torch.gather(start, 1, n), torch.gather(l, 1, n)
        u = (t[None] - at) / dur
        on = (u >= 0) & (u < 1) & (at + dur < T / RATE - 0.01)
        k = torch.gather(kind, 1, n)
        of = lambda v: torch.gather(v, 1, k)  # a value of the note that sounds now
        read = lambda a, b: torch.gather(notes[:, :, a:b], 1, k[:, :, None].expand(-1, -1, b - a))
        wob = 0.1 * of(o[:, :, 8]) ** 2 * torch.sin(2 * math.pi * of(span(o[:, :, 9], 6, 80)) * t)
        octaves = of(span(o[:, :, 14], 0.03, 0.6)) * curve(read(0, PITCH), u) + wob
        rough = of(o[:, :, 13]) ** 2
        f = (of(span(o[:, :, 0], 250, 8000)) * 2 ** (octaves + 0.12 * rough * self.rough)).clamp(80, 14000)
        phase = 2 * math.pi * torch.cumsum(f.double() / RATE, 1).remainder(1.0).float()
        roll = 0.2 + 6 * of(o[:, :, 4])
        peak, force = torch.log2(of(span(o[:, :, 10], 500, 9000))), 4 * of(o[:, :, 11]) ** 2
        lf = torch.log2(f)
        s, power = 0, 0
        for h in range(1, OVERTONES + 1):
            a = h**-roll * torch.exp(-force * (lf + math.log2(h) - peak).square()) * (h * f < 14500)
            s = s + a * torch.sin(h * phase)
            power = power + a * a
        s = s / power.sqrt().clamp(min=1e-4)
        b = of(o[:, :, 5]) ** 2
        s = s * ((1 - b) + 1.4 * b * self.breath)
        trem = 1 - of(o[:, :, 6]) ** 2 * (0.5 + 0.5 * torch.sin(2 * math.pi * of(span(o[:, :, 7], 8, 200)) * t))
        edge = torch.minimum(u, 1 - u) * dur / 0.012
        loud = torch.exp(0.8 * curve(read(PITCH, PITCH + LOUD), u)) * 10 ** (1.0 * (of(o[:, :, 12]) - 1))
        ramp = 10 ** ((song[:, 0:1] - 0.5) * 2 * t[None] / 3)
        return unit(s * trem * edge.clamp(0, 1) * loud * ramp * on + 1e-6 * self.breath)
