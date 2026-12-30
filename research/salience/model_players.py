"""The parts of the plants of instruments, and of the horsetail that shows the spectrum,
modelled in Blender. pack_models.py puts them into js/garden/parts.glb with the others.

  flatpak run --command=blender --filesystem=home org.blender.Blender -b -P $PWD/model_players.py -- $PWD/viewer/players.glb

Up is +y in the scene (+z here).
"""

import os
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from parts import *  # noqa: E402, F403


def sheet(nu, nv, at, thick=0.0):
    """As in model_echo.py: `at(u, v)` with u and v from 0 to 1."""
    bm = bmesh.new()
    G = [[bm.verts.new(at(i / nu, j / nv)) for j in range(nv + 1)] for i in range(nu + 1)]
    for a, b in zip(G, G[1:]):
        for j in range(nv):
            bm.faces.new(list(dict.fromkeys((a[j], a[j + 1], b[j + 1], b[j]))))
    if thick:
        bm.normal_update()
        bmesh.ops.solidify(bm, geom=bm.faces[:], thickness=thick)
    return bm


# ---- drums ----------------------------------------------------------------------------------

# The seed head of a lotus, 1 across and with its flat top at 0: a cone with ribs, a rolled
# rim, and seeds that sit in pits.
p = Part("pod")
ribs = lambda a, i: 1 + (0.05 * cos(16 * a) if 1 <= i <= 6 else 0.025 * cos(8 * a + 1) if i < 10 else 0)
p.add(lathe([(0.055, -0.74), (0.075, -0.66), (0.13, -0.56), (0.24, -0.4), (0.35, -0.24), (0.44, -0.11), (0.485, -0.045), (0.5, -0.012), (0.485, 0.008), (0.45, 0.004), (0.42, -0.012), (0.2, -0.006), (0, 0)], 48, wave=ribs), "tint", smooth=50)
spots = [(0, 0)] + [(0.17 * cos(k / 5 * tau + 0.2), 0.17 * sin(k / 5 * tau + 0.2)) for k in range(5)] + [(0.33 * cos(k / 10 * tau), 0.33 * sin(k / 10 * tau)) for k in range(10)]
for x, y in spots:
    p.add(lathe([(0.052, -0.01), (0.056, 0.01), (0.046, 0.02), (0.038, 0.008), (0.034, 0.03), (0.02, 0.05), (0, 0.056)], 9), "tint", at=(x, y, 0), smooth=60)
p.done()

# One of its seeds, 1 long, with a point.
p = Part("seed")
p.add(lathe([(0, -0.42), (0.2, -0.36), (0.3, -0.16), (0.31, 0.06), (0.24, 0.28), (0.12, 0.42), (0.05, 0.47), (0.02, 0.55), (0, 0.56)], 10), "tint", smooth=60)
p.done()

# A round leaf of pennywort, 1 in radius, on whose middle the stalk stands: a shallow bowl
# with a scalloped edge and veins from the middle.
p = Part("penny")
def penny(u, v):
    a = v * tau
    lobes = abs(cos(5.5 * a)) ** 0.7
    r = u * (0.93 + 0.07 * lobes * u ** 3)
    return (r * cos(a), r * sin(a), 0.2 * u * u - 0.09 * u ** 6 + 0.02 * u * lobes + 0.018 * u * cos(3 * a))
p.add(sheet(7, 66, penny), "petal", smooth=70)
p.done()

# ---- bowed strings ---------------------------------------------------------------------------

# A piece of a long strap leaf, 1 long along x, 1 wide and 1 thick: a keel under its middle
# and fine ridges, so that light runs along it.
p = Part("blade")
def blade(u, v):
    q = 2 * v - 1
    return (u, 0.5 * q, 0.42 * abs(q) ** 1.4 + 0.05 * cos(9 * pi * q))
p.add(sheet(1, 14, blade), "petal", smooth=50)
p.done()

# ---- keyboard --------------------------------------------------------------------------------

# A leaflet of a cycad, 1 long along x: a short foot, straight sides, a fold along its middle
# and a round end with a point, as a key of leaf.
p = Part("pinna")
def pinna(u, v):
    q = 2 * v - 1
    w = 0.5 * min(1, 0.32 + 3.2 * u) * (1 - max(0, (u - 0.8) / 0.2) ** 2.4) ** 0.6 + 0.003
    return (u + 0.03 * (1 - abs(q)) * u ** 6, w * q, 0.1 * abs(q) ** 1.5 + 0.05 * sin(pi * u) - 0.07 * u ** 4)
p.add(sheet(16, 8, pinna), "petal", smooth=70)
p.done()

# ---- wind ------------------------------------------------------------------------------------

# An angel's trumpet, 1 long along x: a narrow tube that widens late, five folds along it,
# and five points at the rim that roll back.
p = Part("trumpet")
def horn(u, v):
    a = v * tau
    fold = cos(5 * a)
    t = max(0, (u - 0.7) / 0.3)
    r = 0.04 + 0.03 * u + 0.17 * max(0, (u - 0.12) / 0.88) ** 2.6 + 0.2 * t ** 1.7
    r *= 1 + 0.07 * fold * min(1, 3 * u)
    tip = max(0, fold) ** 2.5
    return (min(u, 0.7) + 0.3 * t - 0.2 * t ** 3 * (1 - 0.2 * tip) + 0.07 * t ** 4 * tip, (r + 0.12 * t ** 3 * tip) * cos(a), (r + 0.12 * t ** 3 * tip) * sin(a))
p.add(sheet(16, 50, horn), "petal", smooth=80)
# The green cup that it stands in, and three stamens.
p.add(lathe([(0.03, -0.02), (0.062, 0.0), (0.07, 0.1), (0.066, 0.2), (0.075, 0.27)], 15, wave=lambda a, i: 1 + (0.18 * cos(5 * a) if i == 4 else 0.04 * cos(5 * a))), "petal", turn=X, smooth=60)
for k in range(3):
    q = [Vector((0.3 + 0.62 * t, 0.055 * cos(k / 3 * tau) * t, 0.055 * sin(k / 3 * tau) * t)) for t in (0, 0.5, 1)]
    p.add(tube(q, lambda t: 0.009, 5), "petal", smooth=60)
    p.add(lathe([(0, -0.06), (0.024, -0.03), (0.026, 0.03), (0, 0.06)], 7), "pollen", at=q[-1], smooth=60)
p.done()

# ---- the horsetail ----------------------------------------------------------------------------

# A piece of its stem, 1 high and 1 across, with fine ridges.
p = Part("cane")
p.add(lathe([(0.5, 0), (0.47, 0.04), (0.47, 0.96), (0.5, 1)], 32, wave=lambda a, i: 1 + 0.06 * cos(16 * a)), "tint", smooth=40)
p.done()

# The sheath round a joint, 1 across and 1 high: a sleeve that ends in teeth.
p = Part("sheath")
def sleeve(u, v):
    a = v * tau
    tooth = abs((v * 14) % 1 - 0.5) * 2
    z = 0.62 * u + 0.38 * max(0, u - 0.5) * 2 * tooth
    r = 0.5 + 0.05 * sin(pi * u) + 0.12 * u ** 3
    return (r * cos(a), r * sin(a), z)
p.add(sheet(5, 56, sleeve, 0.02), "petal", smooth=50)
p.done()

# One of the thin branches of a joint, 1 long along x: jointed, with a point, bent up.
p = Part("needle")
path = [Vector((t, 0, 0.16 * t ** 2.2)) for t in (i / 24 for i in range(25))]
p.add(tube(path, lambda t: (0.026 * (1 - 0.65 * t)) * (1 + 0.5 * max(0, 1 - 9 * abs((t * 5) % 1 - 0.5) * 0.9)) + 0.001, 6), "tint", smooth=60)
p.done()

save()
