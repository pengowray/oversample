"""What one cell of a middle layer of BirdNET+ V3.0 answers to: groups of
cells that read alike, each shown as the pieces of sound behind them.

  python patterns.py DIR [GROUPS]

Writes DIR/s2.png, s3.png, s4.png and s6.png (one row for each group, 14
pieces from different recordings, 0.6 s wide, as the model's own input picture)
and prints what was measured in each group. Needs layers.py expose.
"""

import sys

import numpy as np
import torch
from PIL import Image, ImageDraw

import layers
import lib

OUT = sys.argv[1]
K = int(sys.argv[2]) if len(sys.argv) > 2 else 16
RNG = np.random.default_rng(5)
USE = ("s2", "s3", "s4", "s6")
HW, HH = 28, 28  # half a piece: columns of 10.7 ms, rows of the 224


def cells():
    """Cells that stand out most, up to 24 for each window and layer."""
    from dense import excerpts

    s = layers.session()
    todo = excerpts()
    by = {}
    for e in todo:
        by.setdefault(e[0], []).append(e)
    pick = [v[RNG.integers(len(v))] for v in by.values()]
    V, W, pics, rec = {k: [] for k in USE}, {k: [] for k in USE}, [], []
    mean = {k: 0 for k in USE}
    keep = []
    for e in pick:
        try:
            x = e[3]()
        except Exception:
            continue
        for a in range(0, len(x) - lib.WIN + 1, lib.WIN):
            w = x[a : a + lib.WIN]
            if w.std() > 1e-6:
                keep.append(w), rec.append(e[0])
    keep = np.stack(keep)
    for a in range(0, len(keep), 32):
        r = s.run([*USE, "picture"], {"input": keep[a : a + 32]})
        for k, v in zip(USE, r):
            mean[k] = mean[k] + v.mean(3).sum(0)
            V[k].append(v.astype(np.float16))
        pics.append((r[-1][:, 0] * 255).astype(np.uint8))
    pics = np.concatenate(pics)
    out = {}
    for k in USE:
        a = np.concatenate(V[k])
        a = a.astype(np.float32) - (mean[k] / len(a))[None, :, :, None]  # each row's own mean
        sd = a.std((0, 2, 3), keepdims=True) + 1e-4
        a /= sd
        n, c, h, w = a.shape
        size = np.sqrt((a**2).mean(1))
        # The highest of its 3 x 3 neighbours, so one sound gives one cell.
        t = torch.as_tensor(size)[:, None]
        top = (torch.nn.functional.max_pool2d(t, 3, 1, 1) == t)[:, 0].numpy()
        size = np.where(top, size, 0)
        edge = max(1, round(w * 0.1))
        size[:, :, :edge] = size[:, :, -edge:] = 0
        o = np.argsort(-size.reshape(n, -1), 1)[:, :24]
        i = np.repeat(np.arange(n), 24)
        r_, c_ = np.unravel_index(o.ravel(), (h, w))
        v = a[i, :, r_, c_]
        out[k] = (v, i, (r_ + 0.5) / h, (c_ + 0.5) / w, size.reshape(n, -1)[i, o.ravel()])
    return out, pics, np.array(rec)


def groups(v, k, rounds=60):
    x = torch.nn.functional.normalize(torch.as_tensor(v, device="cuda"), dim=1)
    g = torch.Generator(device="cuda").manual_seed(2)
    best = None
    for _ in range(6):
        c = x[torch.randperm(len(x), generator=g, device="cuda")[:k]]
        for _ in range(rounds):
            s, a = (x @ c.T).max(1)
            c = torch.nn.functional.normalize(torch.zeros_like(c).index_add_(0, a, x), dim=1)
        if best is None or s.mean() > best[0]:
            best = (s.mean().item(), a.cpu().numpy(), s.cpu().numpy(), c)
    return best


def main():
    data, pics, rec = cells()
    print(len(pics), "windows of", len(set(rec)), "recordings")
    P = np.pad(255 - pics, ((0, 0), (HH, HH), (HW, HW)))
    for k in USE:
        v, i, fr, ti, size = data[k]
        fit, a, s, _ = groups(v, K)
        print(f"\n{k}: cosine to the group's middle {fit:.2f}")
        rows = []
        for g in range(K):
            m = np.where(a == g)[0]
            rows.append((np.median(fr[m]), g, m))
        im = Image.new("L", (60 + 14 * (2 * HW + 4) * 2, K * (2 * HH + 4) * 2), 40)
        d = ImageDraw.Draw(im)
        for y, (_, g, m) in enumerate(sorted(rows, key=lambda r: r[0])):
            seen, x = set(), 0
            for j in m[np.argsort(-s[m])]:
                if rec[i[j]] in seen:
                    continue
                seen.add(rec[i[j]])
                r, c = int(fr[j] * 224), int(ti[j] * pics.shape[2])
                p = Image.fromarray(P[i[j], r : r + 2 * HH, c : c + 2 * HW]).resize((4 * HW, 4 * HH))
                im.paste(p, (60 + x * (2 * HW + 4) * 2, y * (2 * HH + 4) * 2))
                x += 1
                if x == 14:
                    break
            d.text((6, y * (2 * HH + 4) * 2 + 40), f"{y + 1}\n{len(m) / len(a) * 100:.0f}%", fill=255)
            print(f"  {y + 1:2d}: {len(m) / len(a) * 100:4.1f}% of cells, {len(set(rec[i[m]])):4d} recordings, height {1 - np.median(fr[m]):.2f}")
        im.save(f"{OUT}/{k}.png")


main()
