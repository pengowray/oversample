"""The parts of the hall around the loom, modelled in Blender.

  flatpak run --command=blender --filesystem=home org.blender.Blender -b -P $PWD/model_hall.py -- $PWD/viewer/hall.glb

Each part is an object of its own with its pivot at 0. y is up in the scene. hall.js
makes what moves by itself: water, skins, wool and pleats.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from random import Random  # noqa: E402

from parts import *  # noqa: E402, F403


def around(n, part, make, start=0.0):
    for i in range(n):
        make(part, i, Matrix.Rotation(start + i / n * tau, 4, "Z"))


# ---- a vat: staves, hoops with rivets, three clawed feet. The dye's radius is 0.6 ------

p = Part("vat")


def stave(p, i, m):
    bm, R = bmesh.new(), []
    half = pi / 22 * 0.965
    for k in range(9):
        t = k / 8
        r, z = 0.6 + 0.1 * sin(pi * (0.15 + 0.75 * t)), 0.16 + 0.78 * t
        R.append([bm.verts.new((q * cos(a), q * sin(a), z + (0.012 if i % 2 and k == 8 else 0))) for q, a in ((r, -half), (r + 0.012, 0), (r, half), (r - 0.06, half), (r - 0.06, -half))])
    for a, b in zip(R, R[1:]):
        for j in range(5):
            bm.faces.new([a[j], a[(j + 1) % 5], b[(j + 1) % 5], b[j]])
    bm.faces.new(R[0]), bm.faces.new(R[-1])
    p.add(bm, "wood-y", turn=m, bevel=0.006)


around(22, p, stave)
for t in (0.1, 0.52, 0.9):
    r, z = 0.618 + 0.1 * sin(pi * (0.15 + 0.75 * t)), 0.16 + 0.78 * t
    p.add(lathe([(r - 0.015, z - 0.035), (r + 0.004, z - 0.032), (r + 0.008, z), (r + 0.004, z + 0.032), (r - 0.015, z + 0.035), (r - 0.015, z - 0.035)], 88), "brass")
    around(22, p, lambda p, i, m: p.add(lathe([(0.011, 0), (0.009, 0.006), (0, 0.009)], 8), "steel", turn=m @ Matrix.Translation((r + 0.007, 0, z)) @ X))
p.add(lathe([(0, 0.2), (0.6, 0.2), (0.6, 0.17), (0, 0.17)], 44), "dark")


def foot(p, i, m):
    pts = [Vector((0.5 + 0.22 * sin(pi * t * 0.9), 0, 0.2 - 0.36 * t)) for t in (j / 12 for j in range(13))]
    p.add(tube(pts, lambda t: 0.055 - 0.025 * t, 12), "brass", turn=m)
    p.add(lathe(turned(("line", 0, -0.2), ("bead", 0.04, -0.2, -0.12, 0.03), ("line", 0.02, -0.11)), 20), "brass", turn=m @ Matrix.Translation((0.57, 0, 0)))


around(3, p, foot, 0.4)
for s in (0, pi):  # two rings to lift it by
    m = Matrix.Rotation(s, 4, "Z")
    p.add(ring(0.085, 0.012, 36, 8), "steel", turn=m @ Matrix.Translation((0.735, 0, 0.6)) @ Matrix.Rotation(1.35, 4, "Y"))
    p.add(ring(0.024, 0.01, 20, 8), "brass", turn=m @ Matrix.Translation((0.722, 0, 0.685)) @ Matrix.Rotation(pi / 2, 4, "X"))
p.done()

# ---- a drum of radius 1: a turned shell, laced with cord. Its skin is at 0.9 ------------

p = Part("drum")
p.add(lathe([(0.9, -0.62), (0.97, -0.6)] + [(0.93 - 0.17 * sin(pi * i / 16) ** 1.3, -0.56 + 1.38 * i / 16) for i in range(17)] + [(0.97, 0.86), (0.95, 0.89), (0.9, 0.89)], 96), "wood-y")
for z in (-0.5, 0.76):
    p.add(ring(1.0, 0.035, 96, 10), "brass", at=(0, 0, z))
    p.add(ring(0.965, 0.02, 96, 8), "steel", at=(0, 0, z + 0.06))


def lace(p, i, m):
    for a, b in ((0.0, 0.5), (1.0, 0.5)):
        at_ = lambda t: (a + (b - a) * t) / 20 * tau
        pts = [Vector((r * cos(at_(t)), r * sin(at_(t)), 0.74 - 1.22 * t)) for t, r in ((j / 10, 1.035 - 0.12 * sin(pi * j / 10)) for j in range(11))]
        p.add(tube(pts, lambda t: 0.0115, 6), "yarn", turn=m)
    p.add(lathe([(0.026, -0.035), (0.03, 0), (0.026, 0.035)], 14), "brass", turn=m @ Matrix.Rotation(0.5 / 20 * tau, 4, "Z") @ Matrix.Translation((0.95, 0, -0.1)))


around(20, p, lace)
around(4, p, lambda p, i, m: p.add(tube([Vector((0.75 + 0.34 * t * t, 0, -0.5 - 0.75 * t)) for t in (j / 10 for j in range(11))], lambda t: 0.06 - 0.025 * t, 12), "wood-y", turn=m), 0.6)
p.done()

# ---- a bell of radius 1 that hangs from 0, and the hoop for twelve -----------------------

p = Part("bell")
wall = [(0.0, -0.42), (0.3, -0.43), (0.47, -0.5), (0.56, -0.64), (0.6, -0.9), (0.64, -1.25), (0.72, -1.55), (0.86, -1.82), (1.0, -2.0), (1.0, -2.06), (0.93, -2.06), (0.8, -1.85), (0.66, -1.55), (0.58, -1.25), (0.52, -0.7), (0.0, -0.55)]
p.add(lathe(wall, 72), "bell")
for r, z in ((0.585, -0.75), (0.6, -0.8), (0.685, -1.42), (0.7, -1.47), (0.945, -1.93)):
    p.add(ring(r, 0.018, 72, 8), "brass", at=(0, 0, z))
around(16, p, lambda p, i, m: p.add(lathe([(0.03, 0), (0.026, 0.02), (0, 0.032)], 12), "brass", turn=m @ Matrix.Translation((0.625, 0, -1.08)) @ X))
p.add(ring(0.16, 0.045, 36, 10), "brass", turn=Matrix.Translation((0, 0, -0.3)) @ Matrix.Rotation(pi / 2, 4, "X"))
p.add(lathe([(0.022, -0.2), (0.022, 0.0)], 10), "steel")
p.done()
p = Part("clapper")
p.add(lathe(turned(("line", 0, -2.32), ("bead", 0.05, -2.32, -2.0, 0.13), ("line", 0.03, -1.95), ("line", 0.025, -0.6), ("line", 0, -0.55)), 24), "steel")
p.done()
p = Part("hoop")  # of radius 1
p.add(lathe([(0.985, -0.02), (1.0, -0.024), (1.015, -0.02), (1.018, 0.02), (1.0, 0.026), (0.982, 0.02), (0.985, -0.02)], 144), "brass", smooth=20)
around(12, p, lambda p, i, m: p.add(lathe(turned(("line", 0, -0.055), ("bead", 0.012, -0.055, -0.025, 0.012), ("line", 0.02, -0.02), ("line", 0.02, 0.028), ("cove", 0.02, 0.006, 0.03, 0.06), ("bead", 0.006, 0.06, 0.085, 0.009), ("line", 0, 0.085)), 20), "steel", turn=m @ Matrix.Translation((1, 0, 0))))
around(3, p, lambda p, i, m: p.add(tube([Vector((1 - t, 0, 0.02 + 0.75 * t + 0.1 * sin(pi * t))) for t in (j / 24 for j in range(25))], lambda t: 0.008, 8), "steel", turn=m), pi / 12)
p.done()

# ---- a lantern with six pierced sides, hung from 0. "flame" is what is lit ---------------

p = Part("lantern")
H, R6 = 1.0, 0.36
for i in range(6):
    m = Matrix.Rotation(i / 6 * tau, 4, "Z")
    w = 2 * R6 * 0.5
    out = [(-w / 2, 0), (w / 2, 0), (w / 2, H), (-w / 2, H)]
    holes = []
    for row in range(5):  # diamonds and drops, larger in the middle
        for col in range(-1, 2) if row % 2 == 0 else (-0.5, 0.5):
            s, x, y = 0.052 - 0.007 * abs(row - 2), col * 0.108, 0.14 + row * 0.18
            holes.append([(x, y - s * 1.45), (x + s * 0.85, y), (x, y + s * 1.45), (x - s * 0.85, y)])
    p.add(flat(out, holes, 0.014), "dark", turn=m @ Matrix.Translation((R6 * cos(pi / 6), 0, -1.32)) @ Matrix.Rotation(pi / 2, 4, "Z") @ Matrix.Rotation(pi / 2, 4, "X"), bevel=0.003)
    a = Matrix.Rotation((i + 0.5) / 6 * tau, 4, "Z")
    p.add(lathe(turned(("line", 0, -1.4), ("bead", 0.018, -1.4, -1.35, 0.01), ("line", 0.017, -1.34), ("line", 0.017, -0.31), ("bead", 0.018, -0.3, -0.25, 0.01), ("line", 0, -0.24)), 14), "brass", turn=a @ Matrix.Translation((R6, 0, 0)))
hexa = lambda pts: lathe(pts, 6)
half = Matrix.Rotation(pi / 6, 4, "Z")
p.add(hexa([(0.0, -0.05), (0.05, -0.06), (0.1, -0.14), (0.24, -0.22), (0.45, -0.28), (0.45, -0.31), (0.0, -0.31)]), "brass", turn=half, smooth=10)
p.add(hexa([(0.0, -1.46), (0.24, -1.44), (0.4, -1.36), (0.4, -1.32), (0.0, -1.32)]), "brass", turn=half, smooth=10)
p.add(ring(0.05, 0.012, 24, 8), "steel", turn=Matrix.Rotation(pi / 2, 4, "X"))
p.add(lathe(turned(("line", 0, -1.62), ("bead", 0.02, -1.62, -1.54, 0.025), ("line", 0.01, -1.53), ("line", 0.02, -1.45)), 16), "brass")
p.add(lathe([(0, -1.28), (0.26, -1.26), (0.29, -0.8), (0.26, -0.36), (0, -0.34)], 32), "tint")
p.done()
p = Part("post")  # out of the water, its hook at 0
p.add(tube([Vector((0.55 * (1 - t) ** 1.6, 0, 0.35 * sin(pi * t))) for t in (j / 20 for j in range(21))], lambda t: 0.03 - 0.012 * t, 10), "steel")
p.add(lathe(turned(("line", 0.05, -4.6), ("line", 0.045, -3.4), ("bead", 0.045, -3.4, -3.3, 0.03), ("line", 0.036, -3.25), ("line", 0.03, -0.1), ("bead", 0.03, -0.1, 0.02, 0.025), ("line", 0, 0.03)), 24), "wood-y", at=(0.55, 0, 0))
p.done()

# ---- one leaf of a sail that opens as a fan: it stands on 0 and is 1 long ----------------

p = Part("leaf")
bm, n = bmesh.new(), 14
A, B, C = [], [], []
for i in range(n + 1):  # folded paper with a scalloped end
    t = 0.24 + 0.76 * i / n
    w = 0.062 * t
    A.append(bm.verts.new((-w, 0.0, t - 0.0)))
    B.append(bm.verts.new((0, 0.03 * t, t + (0.02 if i == n else 0))))
    C.append(bm.verts.new((w, 0.0, t)))
for S in ((A, B), (B, C)):
    for i in range(n):
        bm.faces.new([S[0][i], S[1][i], S[1][i + 1], S[0][i + 1]])
p.add(bm, "paper", smooth=5)
p.add(tube([Vector((0, 0.03 * t + 0.004, t)) for t in (i / 10 for i in range(11))], lambda t: 0.0075 - 0.004 * t, 6), "wood-y")
p.add(lathe([(0, 1.012), (0.006, 1.02), (0.008, 1.032), (0, 1.048)], 10), "brass", at=(0, 0.032, 0))
p.done()
p = Part("pivot")
p.add(lathe(turned(("line", 0, -0.07), ("bead", 0.05, -0.07, -0.03, 0.02), ("line", 0.045, -0.02), ("line", 0.045, 0.05), ("bead", 0.05, 0.05, 0.09, 0.02), ("cove", 0.05, 0.015, 0.09, 0.13), ("bead", 0.012, 0.13, 0.16, 0.012), ("line", 0, 0.16)), 36), "brass", turn=Matrix.Rotation(pi / 2, 4, "X"))
p.add(lathe(turned(("line", 0.06, -0.62), ("bead", 0.06, -0.62, -0.57, 0.03), ("line", 0.03, -0.55), ("line", 0.026, -0.08), ("bead", 0.026, -0.08, -0.04, 0.02), ("line", 0, -0.03)), 24), "wood-y")
p.done()

# ---- a stone broken into pieces that fit: "piece-00" and on, each where it belongs -------

rnd = Random(11)
seeds = []
while len(seeds) < 38:
    v = Vector([rnd.uniform(-1, 1) for _ in range(3)])
    if v.length < 0.98 and all((v - s).length > 0.34 for s in seeds):
        seeds.append(v)
for i, s in enumerate(seeds):
    bm = bmesh.new()
    bmesh.ops.create_icosphere(bm, subdivisions=2, radius=1)
    for v in bm.verts:  # a stone, longer than wide, with flat sides
        v.co *= 0.92 + 0.1 * sin(3 * v.co.x + 1) * sin(2.5 * v.co.y) + 0.05 * sin(6 * v.co.z)
        v.co.z *= 1.22
    for j, q in enumerate(seeds):
        if j == i or not bm.verts:
            continue
        cut = bmesh.ops.bisect_plane(bm, geom=bm.verts[:] + bm.edges[:] + bm.faces[:], plane_co=(s + q) / 2, plane_no=(q - s), clear_outer=True)
        edge = [e for e in cut["geom_cut"] if isinstance(e, bmesh.types.BMEdge)]
        if edge:
            bmesh.ops.edgeloop_fill(bm, edges=edge)
    if len(bm.verts) < 4:
        bm.free()
        continue
    bmesh.ops.scale(bm, vec=(0.985,) * 3, verts=bm.verts, space=Matrix.Translation(-s))
    o = Part(f"piece-{i:02d}").add(bm, "stone", bevel=0.018, smooth=25).done()
    c = sum((v.co for v in o.data.vertices), Vector()) / len(o.data.vertices)
    o.data.transform(Matrix.Translation(-c))
    o.location = c

# ---- the two ends of a concertina, of radius 1 and with their plates at 0 ---------------

p = Part("end")
hole = [[(r * cos(a), r * sin(a)) for r, a in ((0.24 + 0.52 * t if s else 0.24 + 0.52 * (1 - t), k / 12 * tau + (0.1 * sin(pi * t) + 0.012) * (1 if s else -1)) for s in (0, 1) for t in (j / 8 for j in range(9)))] for k in range(12)]
p.add(flat([(cos(k / 6 * tau), sin(k / 6 * tau)) for k in range(6)], hole, 0.05), "wood-x", bevel=0.01, at=(0, 0, 0.05))
p.add(flat([(1.06 * cos(k / 6 * tau), 1.06 * sin(k / 6 * tau)) for k in range(6)], [[(0.93 * cos(k / 6 * tau), 0.93 * sin(k / 6 * tau)) for k in range(6)]], 0.09), "brass", bevel=0.012, at=(0, 0, 0.05))
p.add(lathe(turned(("line", 0.2, 0.07), ("bead", 0.18, 0.07, 0.13, 0.03), ("cove", 0.17, 0.05, 0.13, 0.25), ("bead", 0.04, 0.25, 0.33, 0.03), ("line", 0, 0.33)), 40), "brass")
around(6, p, lambda p, i, m: p.add(lathe(turned(("line", 0.05, 0.05), ("bead", 0.045, 0.09, 0.13, 0.015), ("line", 0, 0.14)), 18), "steel", turn=m @ Matrix.Translation((0.99, 0, 0))))
p.done()

# ---- the deck that the loom stands on: planks in a ring, on a turned rim ------------------

p = Part("deck")
for i in range(-13, 14):
    y = i * 0.34
    w = 2 * (4.55**2 - y * y) ** 0.5
    p.add(box(w, 0.325, 0.09), "wood-x", at=(0, y, 0.0), bevel=0.015)
    for s in (-1, 1):
        for x in (w / 2 - 0.16,):
            p.add(lathe([(0.022, 0), (0.018, 0.01), (0, 0.014)], 10), "brass", at=(s * x, y, 0.045))
p.add(lathe([(4.55, -0.12), (4.72, -0.12), (4.76, -0.06), (4.76, 0.04), (4.7, 0.09), (4.56, 0.09), (4.55, -0.12)], 160), "wood-y")
p.add(ring(4.77, 0.02, 160, 8), "brass", at=(0, 0, -0.01))
around(18, p, lambda p, i, m: p.add(lathe(turned(("line", 0.09, -0.9), ("line", 0.09, -0.3), ("bead", 0.09, -0.3, -0.2, 0.04), ("line", 0.12, -0.12)), 20), "wood-y", turn=m @ Matrix.Translation((4.5, 0, 0))))
p.done()

save()
