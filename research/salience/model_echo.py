"""The parts of the scene in viewer/echoes.js, modelled in Blender.

  flatpak run --command=blender --filesystem=home org.blender.Blender -b -P $PWD/model_echo.py -- $PWD/viewer/echo.glb

Up is +y in the scene (+z here). Parts of a ring are 1 wide along x and about 1 high,
and are stretched to touch the next one. Up to 4000 are drawn, so they have few faces.
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from parts import *  # noqa: E402, F403

R = Matrix.Rotation


def around(n, make, start=0.0):
    for i in range(n):
        make(i, R(start + i / n * tau, 4, "Z"))


# ---- one part of a ring for each kind of sound ---------------------------------------------

# Tone: a smooth bead with a waist, so that a row of them is one shining tube.
p = Part("tone")
p.add(lathe([(0, -0.5), (0.1, -0.49), (0.17, -0.38), (0.23, -0.15), (0.24, 0), (0.23, 0.15), (0.17, 0.38), (0.1, 0.49), (0, 0.5)], 12), "tint", turn=Matrix.Translation((0, 0, 0.24)) @ X)
p.add(ring(0.235, 0.022, 14, 5), "brass", turn=Matrix.Translation((0, 0, 0.24)) @ X)
p.done()

# Harmonics: a comb of five reeds on one foot, the middle one highest.
p = Part("stack")
beam(p, 0, 0.05, 0, 0.98, 0.1, 0.24, "brass", 0.02)
for i in range(5):
    h = (0.6, 0.86, 1.0, 0.86, 0.6)[i]
    x = (i - 2) * 0.19
    p.add(tube([Vector((x, 0, 0.08)), Vector((x, 0.05 * h, h * 0.5)), Vector((x, 0.17 * h, h))], lambda t: 0.075 * (1 - 0.55 * t), 6), "tint")
p.done()

# Pulses: a stud with a hammered cap.
p = Part("pulses")
p.add(lathe([(0.4, 0), (0.42, 0.08), (0.34, 0.14), (0.3, 0.3), (0.36, 0.36), (0.36, 0.44)], 12), "dark")
p.add(lathe([(0.37, 0.44), (0.34, 0.56), (0.22, 0.66), (0, 0.7)], 12), "tint", smooth=20)
p.add(ring(0.37, 0.03, 14, 5), "brass", at=(0, 0, 0.44))
p.done()

# Noise: four splinters from one root, each cut differently.
p = Part("noise")
for x, y, h, w, a, b in ((-0.3, 0.06, 0.7, 0.13, -0.35, 0.2), (-0.05, -0.05, 1.05, 0.16, 0.08, -0.15), (0.2, 0.08, 0.82, 0.13, 0.3, 0.25), (0.38, -0.06, 0.5, 0.1, 0.6, -0.3)):
    p.add(lathe([(w * 0.6, 0), (w, h * 0.45), (w * 0.55, h * 0.8), (0, h)], 5), "tint", turn=Matrix.Translation((x, y, 0)) @ R(a, 4, "Y") @ R(b, 4, "X"), smooth=1)
p.done()

# One loose splinter, which flies: cut to 4 long faces, with a brass band where it broke off.
p = Part("shard")
p.add(lathe([(0.0, -0.42), (0.16, -0.3), (0.24, 0.02), (0.13, 0.5), (0.0, 1.0)], 4), "tint", turn=Matrix.Diagonal((1, 0.42, 1, 1)))
p.add(lathe([(0.17, -0.31), (0.2, -0.29), (0.215, -0.22), (0.19, -0.2)], 4), "brass", turn=Matrix.Diagonal((1.06, 0.48, 1, 1)))
p.done()

# What joins them: a bar with an eye at each end, from x = 0 to 1.
p = Part("link")
p.add(lathe([(0.5, 0.0), (0.38, 0.1), (0.38, 0.9), (0.5, 1.0)], 8), "tint", turn=X)
p.done()

# ---- the middle of a source: a dish with a groove for each octave, radius 1 -------------------

p = Part("dish")
prof = [(0, -0.12), (0.5, -0.14), (0.98, -0.1), (1.03, -0.05), (1.04, 0.02), (1.0, 0.05), (0.965, 0.02)]
for o in range(8, -1, -1):
    r = 0.2 + 0.76 * o / 9
    prof += [(r + 0.06, -0.01), (r + 0.045, -0.035), (r + 0.012, -0.035), (r, -0.01)]
prof += [(0.16, 0), (0.13, 0.05), (0.06, 0.09), (0, 0.1)]
p.add(lathe(prof, 96), "dark")
p.add(ring(1.03, 0.022, 96, 8), "brass", at=(0, 0, 0.02))
around(12, lambda i, m: p.add(lathe(turned(("line", 0.034, 0), ("bead", 0.034, 0.02, 0.07, 0.02), ("line", 0.02, 0.09), ("line", 0, 0.095)), 12), "brass", turn=m @ Matrix.Translation((1.03, 0, 0.02))))
p.add(lathe([(0.11, 0.05), (0.13, 0.08), (0.09, 0.15), (0, 0.17)], 24, lambda a, i: 1 - 0.09 * (0.5 + 0.5 * cos(a * 12))), "brass")
p.done()

# A key: a sleeve, a plunger 1 high, and a glass cap for its end.
p = Part("sleeve")
p.add(lathe([(0.5, 0), (0.52, 0.12), (0.42, 0.2), (0.4, 0.34), (0.3, 0.34)], 10), "brass")
p.done()
p = Part("key")
p.add(lathe([(0.24, 0), (0.24, 1)], 8), "steel")
p.done()
p = Part("cap")
p.add(lathe([(0.2, -0.12), (0.46, 0), (0.52, 0.14), (0.44, 0.34), (0.24, 0.46), (0, 0.5)], 12), "tint")
p.done()

# A petal for the flower of a note, 1 long, from the middle outwards along x.
p = Part("petal")
bm, n, k = bmesh.new(), 7, 4
G = []
for i in range(n + 1):
    t = i / n
    w = 0.03 + 0.27 * sin(pi * min(1, 0.05 + 0.88 * t)) ** 0.9
    G.append([bm.verts.new((t, w * x, 0.2 * t * t + 0.1 * x * x * sin(pi * t))) for x in (-1 + 2 * j / k for j in range(k + 1))])
for a, b in zip(G, G[1:]):
    for j in range(k):
        bm.faces.new([a[j], a[j + 1], b[j + 1], b[j]])
p.add(bm, "petal", smooth=60)
p.add(tube([Vector((t, 0, 0.2 * t * t + 0.012)) for t in (i / 5 for i in range(6))], lambda t: 0.024 * (1 - 0.7 * t), 5), "brass")
p.done()

# ---- the voice: an iris of 9 blades in a frame, radius 1, with bristles round it --------------

p = Part("frame")
p.add(lathe([(0.98, -0.06), (1.12, -0.06), (1.16, 0), (1.12, 0.07), (1.02, 0.09), (0.98, 0.06), (0.98, -0.06)], 64), "dark")
p.add(ring(1.07, 0.02, 64, 6), "brass", at=(0, 0, 0.085))
around(9, lambda i, m: screw(p, m @ Vector((1.07, 0, 0.08)), 0.036, slot=i), 0.17)
p.done()
# A blade turns about its pin at (1, 0). Shut, its edge is at the middle.
p = Part("blade")
edge = [(cos(a), sin(a)) for a in (0.85 * i / 10 for i in range(11))]
bow = lambda a, b, h: [(a[0] + (b[0] - a[0]) * t - (b[1] - a[1]) * h * sin(pi * t), a[1] + (b[1] - a[1]) * t + (b[0] - a[0]) * h * sin(pi * t)) for t in (i / 10 for i in range(1, 10))]
tip = (-0.05, -0.02)
p.add(flat(edge + bow(edge[-1], tip, 0.16) + [tip] + bow(tip, edge[0], -0.16), [], 0.014), "tint", at=(-1, 0, 0), smooth=10)
p.add(lathe([(0.04, 0), (0.04, 0.02), (0, 0.032)], 10), "brass")
p.done()
p = Part("bristle")
p.add(tube([Vector((t, 0, 0.12 * t * t)) for t in (0, 0.4, 0.75, 1)], lambda t: 0.03 * (1 - 0.6 * t), 5), "steel")
p.add(lathe([(0, -0.04), (0.04, 0), (0, 0.05)], 6), "tint", turn=Matrix.Translation((1, 0, 0.12)) @ X)
p.done()

# ---- the beat: wheels that mesh, of 48, 24 and 12 teeth, and a crank with its rod -------------

wheel("wheel0", 48, 1.0, 0.09, 6, 0.16)
wheel("wheel1", 24, 0.5, 0.09, 5, 0.1)
wheel("wheel2", 12, 0.25, 0.1, 3, 0.06)
p = Part("crank")
p.add(lathe([(0.24, -0.05), (0.26, 0), (0.24, 0.05), (0.08, 0.06), (0.08, 0.1), (0, 0.1)], 32), "steel")
p.add(lathe([(0.05, 0.04), (0.05, 0.18), (0.03, 0.2), (0, 0.2)], 12), "brass", at=(0.18, 0, 0))
p.done()
p = Part("rod")
p.add(ring(0.07, 0.025, 20, 6), "steel")
p.add(tube([Vector((0.08, 0, 0)), Vector((0.92, 0, 0))], lambda t: 0.032 - 0.01 * sin(pi * t), 8), "steel")
p.add(lathe([(0.1, -0.07), (0.12, 0), (0.1, 0.07)], 16), "tint", at=(1, 0, 0))
p.done()

# ---- the pitch: a rack bent to a part of a circle, and what runs on it --------------------------

p = Part("rack")
for r, w in ((1.0, 0.022), (0.86, 0.016)):
    p.add(tube([Vector((r * sin(a), 0, r * cos(a) - 1)) for a in (-1.15 + 2.3 * i / 40 for i in range(41))], lambda t, w=w: w, 8), "brass")
for i in range(41):
    a = -1.15 + 2.3 * i / 40
    p.add(box(0.014, 0.03, 0.14 if i % 5 else 0.2), "steel", turn=Matrix.Translation((0, 0, -1)) @ R(a, 4, "Y") @ Matrix.Translation((0, 0, 0.93)))
p.done()
p = Part("runner")
p.add(lathe([(0, -0.16), (0.1, -0.12), (0.15, 0), (0.1, 0.12), (0, 0.16)], 16), "tint", turn=X)
p.add(ring(0.155, 0.024, 24, 6), "brass", turn=X)
for s in (-1, 1):
    p.add(tube([Vector((0, 0, 0)), Vector((s * 0.34, 0, 0.05)), Vector((s * 0.62, 0, 0.02))], lambda t: 0.045 * (1 - 0.85 * t), 6), "steel")
p.done()

# An arm that carries a machine, from 0 to 1 along x, with a socket at each end.
p = Part("carrier")
p.add(lathe(turned(("line", 0, 0), ("bead", 0.03, 0.0, 0.1, 0.035), ("cove", 0.045, 0.022, 0.1, 0.24), ("line", 0.018, 0.5), ("cove", 0.022, 0.045, 0.76, 0.9), ("bead", 0.03, 0.9, 1.0, 0.035), ("line", 0, 1.0)), 16), "dark", turn=X)
p.done()

save()
