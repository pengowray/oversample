"""CMA-ES, a search that needs no gradient, for many targets at once. It learns
which settings have to change together (Hansen, "The CMA Evolution Strategy: A
Tutorial")."""

import math

import torch


def search(score, start, rounds, pop=40, sigma=0.5, say=0, watch=None):
    """score(z [n, m, D]) -> loss [n, m]. start [n, D]. Returns the last middle
    [n, D] and the five best seen [n, 5, D] with their losses, lowest first.
    watch(round, z, loss) gets every song tried."""
    n, D = start.shape
    dev = start.device
    mu = pop // 2
    w = math.log(mu + 0.5) - torch.log(torch.arange(1, mu + 1, device=dev).float())
    w = w / w.sum()
    mueff = 1 / w.square().sum().item()
    cs, cc = (mueff + 2) / (D + mueff + 5), (4 + mueff / D) / (D + 4 + 2 * mueff / D)
    c1 = 2 / ((D + 1.3) ** 2 + mueff)
    cmu = min(1 - c1, 2 * (mueff - 2 + 1 / mueff) / ((D + 2) ** 2 + mueff))
    # The covariance learns slowly in 76 dimensions, so its rates are raised.
    c1, cmu = min(3 * c1, 0.1), min(3 * cmu, 0.4)
    damp = 1 + 2 * max(0, math.sqrt((mueff - 1) / (D + 1)) - 1) + cs
    chi = math.sqrt(D) * (1 - 1 / (4 * D) + 1 / (21 * D * D))
    m, s = start.clone(), torch.full((n, 1), sigma, device=dev)
    C = torch.eye(D, device=dev).expand(n, D, D).clone()
    ps, pc = torch.zeros(n, D, device=dev), torch.zeros(n, D, device=dev)
    best_z, best_l = start[:, None].repeat(1, 5, 1), torch.full((n, 5), float("inf"), device=dev)
    for r in range(rounds):
        if r % 3 == 0:
            d, B = torch.linalg.eigh((C + C.mT) / 2)
            d = d.clamp(min=1e-8).sqrt()
        e = torch.randn(n, pop, D, device=dev)
        y = (e * d[:, None]) @ B.mT
        z = (m[:, None] + s[:, :, None] * y).clamp(-4.5, 4.5)
        l = score(z)
        if watch:
            watch(r, z, l)
        o = l.argsort(1)
        pick = lambda v, k: torch.gather(v, 1, o[:, :k, None].expand(-1, -1, v.shape[2]))
        # The best seen, each judged once: noise in the score favours lucky ones,
        # so the caller scores the five again.
        az, al = torch.cat([best_z, pick(z, 5)], 1), torch.cat([best_l, torch.gather(l, 1, o[:, :5])], 1)
        k = al.argsort(1)[:, :5]
        best_z, best_l = torch.gather(az, 1, k[:, :, None].expand(-1, -1, D)), torch.gather(al, 1, k)
        ys = pick(y, mu)
        yw = (w[None, :, None] * ys).sum(1)
        m = m + s * yw
        ps = (1 - cs) * ps + math.sqrt(cs * (2 - cs) * mueff) * (((yw[:, None] @ B) / d[:, None]) @ B.mT)[:, 0]
        long = ps.norm(dim=1, keepdim=True)
        h = (long / math.sqrt(1 - (1 - cs) ** (2 * (r + 1))) < (1.4 + 2 / (D + 1)) * chi).float()
        pc = (1 - cc) * pc + h * math.sqrt(cc * (2 - cc) * mueff) * yw
        C = (1 - c1 - cmu) * C + c1 * pc[:, :, None] * pc[:, None] + cmu * torch.einsum("k,nki,nkj->nij", w, ys, ys)
        s = (s * torch.exp((cs / damp) * (long / chi - 1))).clamp(0.02, 1.5)
        if say and (r % say == 0 or r == rounds - 1):
            print("round", r, "best", best_l[:, 0].cpu().numpy().round(2), "middle half", l.median(1).values.cpu().numpy().round(2), "step", s[:, 0].cpu().numpy().round(2), flush=True)
    return m, best_z, best_l
