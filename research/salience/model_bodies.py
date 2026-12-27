"""The parts that plug into each other in viewer/bodies.js, modelled in Blender.

  flatpak run --command=blender --filesystem=home org.blender.Blender -b -P $PWD/model_bodies.py -- $PWD/viewer/bodies.glb

A part grows along +y in the scene (+z here) from its ball at 0, which sits in a
socket. Up to 200 of them are drawn, so each has few faces.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from parts import *  # noqa: E402, F403


def around(n, part, make, start=0.0):
    for i in range(n):
        make(part, i, Matrix.Rotation(start + i / n * tau, 4, "Z"))


# ---- what holds: a collar for the stem, and an arm with a ball and a socket, 0.6 long ----

p = Part("collar")
p.add(lathe([(0.2, -0.1), (0.27, -0.09), (0.3, -0.04), (0.27, 0), (0.3, 0.04), (0.27, 0.09), (0.2, 0.1), (0.2, -0.1)], 40), "brass")
around(5, p, lambda p, i, m: p.add(lathe(turned(("line", 0.085, 0.22), ("cove", 0.1, 0.075, 0.24, 0.32), ("bead", 0.075, 0.32, 0.37, 0.02), ("line", 0.055, 0.37), ("line", 0.05, 0.33), ("line", 0, 0.32)), 18), "dark", turn=m @ X))
p.done()

p = Part("arm")
p.add(lathe(turned(("line", 0, -0.085), ("bead", 0, -0.085, 0.085, 0.085), ("line", 0.03, 0.08)), 20), "steel")
p.add(lathe(turned(("line", 0.034, 0.07), ("bead", 0.036, 0.09, 0.13, 0.014), ("cove", 0.05, 0.028, 0.13, 0.24), ("line", 0.024, 0.36), ("cove", 0.026, 0.05, 0.37, 0.46), ("bead", 0.05, 0.46, 0.5, 0.014)), 18), "dark")
p.add(lathe([(0.05, 0.49), (0.085, 0.54), (0.1, 0.6), (0.088, 0.61), (0.07, 0.56), (0, 0.54)], 20), "brass")
p.done()

# ---- a fan's blade, 1 long: lacquered, with a rib and a bead at its end -------------------

p = Part("blade")
bm, n, k = bmesh.new(), 10, 4
R = []
for i in range(n + 1):
    t = i / n
    w = 0.015 + 0.135 * sin(pi * min(1, 0.06 + 0.8 * t)) ** 0.8 * (0.35 + 0.65 * t)
    R.append([bm.verts.new((w * x, 0.035 * (1 - x * x) * t + 0.05 * t * t, 0.1 + 0.9 * t - 0.07 * x * x * t)) for x in (-1 + 2 * j / k for j in range(k + 1))])
for a, b in zip(R, R[1:]):
    for j in range(k):
        bm.faces.new([a[j], a[j + 1], b[j + 1], b[j]])
p.add(bm, "petal", smooth=60)
p.add(tube([Vector((0, 0.035 * t + 0.05 * t * t + 0.006, 0.1 + 0.9 * t)) for t in (i / 8 for i in range(9))], lambda t: 0.014 - 0.008 * t, 6), "brass")
p.add(lathe([(0, 0.985), (0.018, 1.0), (0.024, 1.025), (0.014, 1.05), (0, 1.07)], 10), "brass", at=(0, 0.088, 0))
p.done()
p = Part("hub")
p.add(lathe(turned(("line", 0, -0.09), ("line", 0.1, -0.08), ("bead", 0.12, -0.07, -0.03, 0.02), ("line", 0.1, 0), ("bead", 0.12, 0.03, 0.07, 0.02), ("line", 0.07, 0.09), ("bead", 0.02, 0.09, 0.13, 0.03), ("line", 0, 0.13)), 28), "brass", turn=Matrix.Rotation(pi / 2, 4, "X"))
p.done()

# ---- a drum of radius 0.5 that faces along its axis. Its skin is at 0.42 -------------------

p = Part("bowl")
p.add(lathe([(0.06, 0.0), (0.13, 0.02), (0.3, 0.09), (0.43, 0.22), (0.49, 0.38), (0.5, 0.42), (0.47, 0.42), (0.45, 0.36), (0, 0.2)], 44), "tint")
p.add(ring(0.5, 0.022, 48, 8), "brass", at=(0, 0, 0.41))
p.add(ring(0.31, 0.012, 40, 6), "brass", at=(0, 0, 0.088))
around(12, p, lambda p, i, m: p.add(tube([Vector((0.31, 0, 0.085)), Vector((0.43, 0, 0.19)), Vector((0.505, 0, 0.36))], lambda t: 0.009, 5), "steel", turn=m))
around(12, p, lambda p, i, m: p.add(lathe([(0.022, -0.03), (0.026, 0), (0.022, 0.03)], 8), "brass", turn=m @ Matrix.Translation((0.52, 0, 0.385))))
p.done()

# ---- three rings that turn in each other, of radius 0.6, 0.46 and 0.33 --------------------

for i, r in enumerate((0.6, 0.46, 0.33)):
    p = Part(f"ring{i}")
    p.add(ring(r, 0.036 - 0.006 * i, 64, 10, 1.5), "tint")
    for s in (-1, 1):  # what it turns on, across the one outside it
        p.add(lathe(turned(("line", 0, 0), ("line", 0.018, 0), ("bead", 0.018, 0.02, 0.06, 0.016), ("line", 0.014, 0.1), ("line", 0, 0.1)), 12), "brass", turn=Matrix.Translation((0, 0, 0)) @ Matrix.Rotation(s * pi / 2, 4, "Y") @ Matrix.Translation((0, 0, r + 0.01)))
    around(8, p, lambda p, i, m: p.add(lathe([(0.02, 0), (0.014, 0.012), (0, 0.016)], 8), "brass", turn=m @ Matrix.Translation((r, 0, 0.05))), 0.2)
    p.done()

# ---- a burr: a ball of facets, and one needle, 1 long ----------------------------------------

p = Part("burr")
bm = bmesh.new()
bmesh.ops.create_icosphere(bm, subdivisions=2, radius=0.2)
p.add(bm, "tint", smooth=1)
p.add(ring(0.205, 0.016, 40, 6), "brass")
p.done()
p = Part("needle")
p.add(tube([Vector((0, 0, t)) for t in (0, 0.5, 0.9, 1)], lambda t: 0.022 * (1 - t) + 0.004, 6), "steel")
p.add(lathe([(0, 0.95), (0.03, 0.985), (0.036, 1.0), (0.03, 1.015), (0, 1.05)], 8), "tint")
p.done()

# ---- a wing, 1.1 long to the right, with its ribs ----------------------------------------------

p = Part("wing")
ribs = [[Vector((x * (0.15 + 0.95 * t), 0.02 + 0.1 * sin(pi * t) * (1 - j / 6), y * t + 0.34 * sin(pi * min(1, t * 0.9)) * (1 - j / 5))) for t in (i / 8 for i in range(9))] for j, (x, y) in enumerate(((1.0, 0.32), (0.98, 0.08), (0.88, -0.14), (0.72, -0.32), (0.5, -0.42)))]
bm = bmesh.new()
V = [[bm.verts.new(q) for q in r] for r in ribs]
for a, b in zip(V, V[1:]):
    for i in range(8):
        bm.faces.new([a[i], a[i + 1], b[i + 1], b[i]])
p.add(bm, "petal", smooth=50)
for j, r in enumerate(ribs):
    p.add(tube([q + Vector((0, 0.008, 0)) for q in r], lambda t: (0.022 if j == 0 else 0.013) * (1 - 0.7 * t), 6), "brass")
p.done()

# ---- a lamp for the end of a branch: ribs around a drop of light, 0.62 long ---------------------

p = Part("lamp")
p.add(lathe(turned(("line", 0.03, 0), ("cove", 0.03, 0.1, 0.0, 0.08), ("bead", 0.1, 0.08, 0.12, 0.016), ("line", 0, 0.12)), 20), "brass")
around(6, p, lambda p, i, m: p.add(tube([Vector((0.1 + 0.115 * sin(pi * t) ** 0.8 - 0.09 * t, 0, 0.1 + 0.44 * t)) for t in (j / 8 for j in range(9))], lambda t: 0.012, 5), "dark", turn=m))
p.add(lathe(turned(("line", 0, 0.52), ("bead", 0.02, 0.52, 0.57, 0.025), ("line", 0.012, 0.58), ("line", 0, 0.66)), 12), "brass")
p.done()
p = Part("glow")
p.add(lathe([(0, 0.11), (0.09, 0.15), (0.15, 0.25), (0.15, 0.34), (0.1, 0.44), (0.04, 0.51), (0, 0.53)], 20), "tint")
p.done()

save()
