"""What in BirdNET+ V3.0's 4th stage its answers depend on, found by hiding parts of it.

  python tracing.py cut           write CACHE/after4.onnx (4th stage -> answers) and
                                CACHE/from2.onnx (2nd stage -> 4th)
  python tracing.py > trace.txt   the tables, and viewer/clips/trace.json with
                                trace-<channel>.png for the page

"Hiding" sets values to their mean over real recordings (maps.py reference). The
effect is how far the class's score before the sigmoid falls.
"""

import json
import os
import sys

import numpy as np

import maps
from maps import CACHE, layers, lib

HERE = os.path.dirname(os.path.abspath(__file__))
AFTER, FROM2 = f"{CACHE}/after4.onnx", f"{CACHE}/from2.onnx"
GROUPS = {"Aves": "Birds", "Insecta": "Insects", "Amphibia": "Frogs", "Mammalia": "Mammals", "Human": "People", "Music": "Music", "Geophony": "Weather", "Anthropogenic": "Machines"}
RNG = np.random.default_rng(4)


def part(path, start, end):
    """The nodes between two of the model's tensors, as a model of their own."""
    import onnx
    from onnx import TensorProto, helper, numpy_helper

    m = onnx.load(layers.PATH)
    g = m.graph
    made = {o: n for n in g.node for o in n.output}
    todo, keep = [end], set()
    while todo:
        t = todo.pop()
        if t == start or t not in made or id(made[t]) in keep:
            continue
        keep.add(id(made[t]))
        todo += list(made[t].input)
    nodes = [n for n in g.node if id(n) in keep]
    need = {i for n in nodes for i in n.input}
    kept = [i for i in g.initializer if i.name in need]
    del g.node[:], g.initializer[:], g.input[:], g.output[:], g.value_info[:]
    g.node.append(helper.make_node("Cast", ["x"], [start], to=TensorProto.FLOAT))
    if "input" in need:  # only its shape is used here: how many windows
        g.initializer.append(numpy_helper.from_array(np.array([lib.WIN]), "samples"))
        g.node.append(helper.make_node("Shape", ["x"], ["many"], start=0, end=1))
        g.node.append(helper.make_node("Concat", ["many", "samples"], ["size"], axis=0))
        g.node.append(helper.make_node("ConstantOfShape", ["size"], ["input"]))
    g.node.extend(nodes)
    g.node.append(helper.make_node("Cast", [end], ["y"], to=TensorProto.FLOAT))
    g.initializer.extend(kept)
    g.input.append(helper.make_tensor_value_info("x", TensorProto.FLOAT, None))
    g.output.append(helper.make_tensor_value_info("y", TensorProto.FLOAT, None))
    onnx.save(m, path)
    print(path, len(nodes), "nodes")


def cut():
    part(AFTER, "add_1260", "predictions")
    part(FROM2, "add_550", "add_1260")


def session(path):
    whole = lib.MODEL
    lib.MODEL = path
    try:
        return lib.session()
    finally:
        lib.MODEL = whole


def runner(path):
    s = session(path)
    return lambda a, n=128: np.concatenate([s.run(None, {"x": a[i : i + n].astype(np.float32)})[0] for i in range(0, len(a), n)])


def logit(p):
    p = np.clip(p.astype(np.float64), 1e-6, 1 - 1e-6)
    return np.log(p / (1 - p))


def occlude(after, a, c, mean, size=3):
    """How much each cell of the 4th stage [128, 14, 18] matters to class c: the
    mean fall of its score when a square of cells around it is hidden."""
    h, w = a.shape[1:]
    X, at = [], []
    for r in range(-1, h, 2):
        for t in range(-1, w, 2):
            sl = np.s_[max(0, r) : r + size, max(0, t) : t + size]
            b = a.copy()
            b[:, sl[0], sl[1]] = mean[:, sl[0], sl[1]]
            X.append(b), at.append(sl)
    p = logit(after(np.stack([a, *X]))[:, c])
    total, n = np.zeros((h, w)), np.zeros((h, w))
    for d, sl in zip(p[0] - p[1:], at):
        total[sl] += d
        n[sl] += 1
    return total / n


def main():
    from decode import labels
    from dense import excerpts

    s, after, from2 = layers.session(), runner(AFTER), runner(FROM2)
    ref = np.load(f"{CACHE}/reference.npz")
    mean, mean2 = ref["s4_mean"], ref["s2_mean"]
    rows = labels()
    todo = excerpts()
    X, rec = [], []
    for i in RNG.permutation(len(todo)):
        if rec.count(todo[i][0]) >= 2:
            continue
        try:
            x = todo[i][3]()
        except Exception:
            continue
        for a in (0, 3 * lib.RATE):
            w = x[a : a + lib.WIN]
            if len(w) == lib.WIN and w.std() > 1e-6:
                X.append(w / np.abs(w).max() * 0.5), rec.append(todo[i][0])
    X = np.stack(X)
    P = np.concatenate([s.run(["predictions"], {"input": X[i : i + 32]})[0] for i in range(0, len(X), 32)])
    rows = rows[-P.shape[1] :]
    group = np.array([GROUPS.get("Human" if "uman" in r[2] or r[1] == "Homo sapiens" else r[3], "") for r in rows])
    top = P.argmax(1)
    sure = np.where(P.max(1) > 0.4)[0]
    print(f"{len(X)} windows of {len(set(rec))} recordings; in {len(sure)} the model is over 0.4 sure of a class\n")
    A = np.concatenate([s.run(["s4", "s2", "picture"], {"input": X[i : i + 32]}) [0] for i in range(0, len(X), 32)])
    check = np.abs(after(A[sure[:32]]) - P[sure[:32]]).max()
    print(f"cut model against the whole one: largest difference {check:.4f}\n")
    pick = {}
    for g in GROUPS.values():
        w = [i for i in sure if group[top[i]] == g]
        # At most 3 windows of a species, 45 of a group.
        seen, out = {}, []
        for i in RNG.permutation(w).astype(int):
            if seen.get(top[i], 0) < (3 if g not in ("People", "Music") else 45) and len(out) < 45:
                out.append(i)
                seen[top[i]] = seen.get(top[i], 0) + 1
        if len(out) >= 8:
            pick[g] = out
    names = list(pick)
    print("windows used:", {g: len(v) for g, v in pick.items()})

    # Frequency: hide 2 of the 14 rows.
    y = maps.heights(14)
    hz = [f"{maps.HZ[np.abs(y - (r + 0.5)).argmin()] / 1000:.1f}" for r in range(0, 14, 2)]
    fall = lambda i, B: logit(P[i, top[i]]) - logit(after(B)[:, top[i]])
    print("\nFall of the score when a frequency band is hidden (its middle in kHz)")
    print(f"{'':10s}" + "".join(f"{h:>7s}" for h in hz))
    for g in names:
        R = []
        for i in pick[g]:
            B = np.repeat(A[i][None], 7, 0)
            for r in range(7):
                B[r, :, 2 * r : 2 * r + 2] = mean[:, 2 * r : 2 * r + 2]
            R.append(fall(i, B))
        print(f"{g:10s}" + "".join(f"{v:7.2f}" for v in np.mean(R, 0)))

    # The kinds of sound that textures.py reads: take their direction out.
    z = np.load(f"{lib.CACHE}/textures.npz")
    kinds = ["tone", "stack", "pulses", "noise", "start"]
    W = np.concatenate([z["s4_kw"][1:] - z["s4_kw"].mean(0), z["s4_sw"]]) / z["s4_sd"]
    C = np.cov((A[sure] - mean).transpose(0, 2, 3, 1).reshape(-1, 128)[::7].T)
    rand = RNG.standard_normal((20, 128)) @ np.linalg.cholesky(np.linalg.inv(C + 1e-2 * np.eye(128) * np.trace(C) / 128)).T
    D = np.concatenate([W, rand])
    # What goes with a reading w in the values: C w / (w C w).
    V = (D @ C) / np.einsum("ij,jk,ik->i", D, C, D)[:, None]
    print("\nFall of the score when a kind of sound can't be read from the 4th stage any more")
    print("(random: the mean of 20 random readings, and the highest)")
    print(f"{'':10s}" + "".join(f"{k:>9s}" for k in kinds) + "   random  highest")
    named = {}
    for g in names:
        R = []
        for i in pick[g]:
            a = A[i] - mean
            q = np.einsum("dc,crt->drt", D, a)
            R.append(fall(i, A[i][None] - np.einsum("drt,dc->dcrt", q, V)))
        m = np.mean(R, 0)
        named[g] = dict(zip(kinds, m[:5].round(3).tolist()))
        print(f"{g:10s}" + "".join(f"{v:9.2f}" for v in m[:5]) + f"{m[5:].mean():9.2f}{m[5:].max():9.2f}")

    # Channels, one at a time.
    F = {}
    for g in names:
        R = []
        for i in pick[g]:
            B = np.repeat(A[i][None], 128, 0)
            B[np.arange(128), np.arange(128)] = mean
            R.append(fall(i, B))
        F[g] = np.array(R)
    M = np.stack([F[g].mean(0) for g in names])
    # Two halves of the windows should agree on which channels matter.
    agree = {g: np.corrcoef(F[g][::2].mean(0), F[g][1::2].mean(0))[0, 1] for g in names}
    share = {g: np.sort(np.clip(M[k], 0, None))[::-1][:10].sum() / np.clip(M[k], 0, None).sum() for k, g in enumerate(names)}
    print("\nSingle channels: the 6 that matter most to each group (fall of the score), the share of all falls")
    print("in the top 10 of 128, and how alike two halves of the windows are (correlation)")
    for k, g in enumerate(names):
        o = np.argsort(-M[k])[:6]
        print(f"{g:10s}" + " ".join(f"{c:4d} ({M[k, c]:.2f})" for c in o) + f"   {share[g]:.2f}   {agree[g]:.2f}")
    print("\nHow alike the groups are in the channels they need (correlation)")
    R = np.corrcoef(M)
    print(f"{'':10s}" + "".join(f"{g[:8]:>9s}" for g in names))
    for k, g in enumerate(names):
        print(f"{g:10s}" + "".join(f"{v:9.2f}" for v in R[k]))

    # One level down: what those channels need of the 2nd stage.
    own = M - np.sort(M, 0)[-2]  # over the next group
    chosen = {g: [int(c) for c in np.argsort(-(M[k] + own[k]))[:3]] for k, g in enumerate(names)}
    zs = np.load(f"{lib.CACHE}/strokes.npz")
    S2 = lambda i: s.run(["s2"], {"input": X[i : i + 1]})[0][0]
    sk = ["line", "click", "noise", "rise"]
    Ws = np.concatenate([zs["s2_kw"][1:] - zs["s2_kw"].mean(0), zs["s2_lw"][1:2]]) / zs["s2_sd"]
    some = np.concatenate([S2(i) - mean2 for i in RNG.choice(sure, 60, replace=False)], 2).transpose(1, 2, 0).reshape(-1, 48)[::11]
    C2 = np.cov(some.T)
    rand = RNG.standard_normal((12, 48)) @ np.linalg.cholesky(np.linalg.inv(C2 + 1e-2 * np.eye(48) * np.trace(C2) / 48)).T
    D2 = np.concatenate([Ws, rand])
    V2 = (D2 @ C2) / np.einsum("ij,jk,ik->i", D2, C2, D2)[:, None]
    sd = ref["s4_sd"].mean(1)
    print("\nOne level down: how much weaker each of those channels gets, where it was strongest, when a")
    print("stroke can't be read from the 2nd stage any more (share of its strength)")
    print(f"{'':18s}" + "".join(f"{k:>8s}" for k in sk) + "   random  highest")
    below = {}
    low = np.maximum(maps.LOW, 1)
    for g in names:
        for c in chosen[g]:
            R = []
            for i in pick[g][:14]:
                a2 = S2(i)
                q = np.einsum("dc,crt->drt", D2, a2 - mean2)
                got = from2(np.concatenate([a2[None], a2[None] - np.einsum("drt,dc->dcrt", q, V2)]))[:, c] - mean[c]
                r = np.unravel_index(np.abs(got[0]).argmax(), got[0].shape)
                if abs(got[0][r]) > 2 * sd[c]:
                    R.append(1 - got[1:, r[0], r[1]] / got[0][r])
            if len(R) < 5:
                continue
            m = np.median(R, 0)
            below[c] = dict(zip(sk, m[:4].round(2).tolist()))
            print(f"{g:10s}{c:6d}  " + "".join(f"{v:8.2f}" for v in m[:4]) + f"{np.mean(m[4:]):9.2f}{m[4:].max():9.2f}")

    # What each of those channels answers to: the sounds where it is strongest.
    from PIL import Image

    os.makedirs(f"{HERE}/viewer/clips", exist_ok=True)
    pics = np.concatenate([s.run(["picture"], {"input": X[i : i + 32]})[0][:, 0] for i in range(0, len(X), 32)])
    out = []
    for g in names:
        k = names.index(g)
        for c in chosen[g]:
            # The sign in which it matters: is it higher or lower than usual there?
            e = np.mean([(A[i][c] - mean[c])[np.unravel_index(np.abs(A[i][c] - mean[c]).argmax(), (14, 18))] for i in pick[g]])
            v = (A[:, c] - mean[c]) * np.sign(e)
            best, seen, tiles = np.argsort(-v[:, :, 3:15].reshape(len(v), -1).max(1)), set(), []
            for i in best:
                if rec[i] in seen:
                    continue
                seen.add(rec[i])
                r, t = np.unravel_index(v[i, :, 3:15].argmax(), (14, 12))
                m = int((t + 3.5) / 18 * 281)
                tiles.append(pics[i][:, m - 36 : m + 36])
                if len(tiles) == 8:
                    break
            im = np.concatenate([np.pad(1 - q, ((0, 0), (0, 4))) for q in tiles], 1)
            Image.fromarray((np.clip((im - 0.2) / 0.8, 0, 1) * 255).astype(np.uint8)).save(f"{HERE}/viewer/clips/trace-{c}.png")
            out.append(dict(group=g, channel=c, fall=round(float(M[k, c]), 2), rank={q: int((M[j] > M[j, c]).sum()) + 1 for j, q in enumerate(names)}, below=below.get(c)))
    json.dump(dict(channels=out, kinds=named, windows={g: len(v) for g, v in pick.items()}), open(f"{HERE}/viewer/clips/trace.json", "w"), indent=1)


if __name__ == "__main__":
    cut() if sys.argv[1:] == ["cut"] else main()
