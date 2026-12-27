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


# ---- pieces cut out of earlier models -------------------------------------------------------

# Models made earlier for the numbers of a memory system. Only pieces are used, such as
# one antler without its deer.
DONORS = os.environ.get("DONORS", os.path.expanduser("~/sync/dropbox/projects/orca-gen/opus_pegs_440/export/glb"))


def cut(name, colours, keep, faces):
    """The faces of a model that have one of the colours and whose middle `keep` accepts,
    with no more than about `faces` triangles."""
    before = set(bpy.data.objects)
    bpy.ops.import_scene.gltf(filepath=f"{DONORS}/{name}.glb")
    new = [o for o in bpy.data.objects if o not in before]
    o = next(o for o in new if o.type == "MESH")
    me, a = o.data, o.data.color_attributes[0]
    near = lambda c: any(max(abs(c[k] - q[k]) for k in range(3)) < 0.03 for q in colours)
    drop = [p.index for p in me.polygons if not (near(a.data[p.loop_indices[0]].color) and keep(o.matrix_world @ p.center))]
    bm = bmesh.new()
    bm.from_mesh(me)
    bm.transform(o.matrix_world)
    bm.faces.ensure_lookup_table()
    bmesh.ops.delete(bm, geom=[bm.faces[k] for k in drop], context="FACES")
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=0.004)
    for q in new:
        bpy.data.objects.remove(q)
    me = bpy.data.meshes.new("cut")
    bm.to_mesh(me)
    bm.free()
    o = bpy.data.objects.new("cut", me)
    bpy.context.collection.objects.link(o)
    bpy.context.view_layer.objects.active = o
    m = o.modifiers.new("d", "DECIMATE")
    m.ratio = min(1, faces / max(1, sum(len(p.vertices) - 2 for p in me.polygons)))
    bpy.ops.object.modifier_apply(modifier="d")
    bm = bmesh.new()
    bm.from_mesh(o.data)
    bpy.data.objects.remove(o)
    while bm.loops.layers.color:
        bm.loops.layers.color.remove(bm.loops.layers.color[0])
    while bm.loops.layers.float_color:
        bm.loops.layers.float_color.remove(bm.loops.layers.float_color[0])
    return bm


def seat(bm, wide, high):
    """Puts a cut piece on the ground at the middle, and gives it a size."""
    lo = [min(v.co[k] for v in bm.verts) for k in range(3)]
    hi = [max(v.co[k] for v in bm.verts) for k in range(3)]
    bm.transform(Matrix.Translation((-(lo[0] + hi[0]) / 2, -(lo[1] + hi[1]) / 2, -lo[2])))
    bm.transform(Matrix.Diagonal((wide / (hi[0] - lo[0]), wide / (hi[0] - lo[0]), high / (hi[2] - lo[2]), 1)))
    return bm


def sheet(nu, nv, at, thick=0.0):
    """A bent sheet: `at(u, v)` with u and v from 0 to 1. With `thick`, it has a back and
    an edge."""
    bm = bmesh.new()
    G = [[bm.verts.new(at(i / nu, j / nv)) for j in range(nv + 1)] for i in range(nu + 1)]
    for a, b in zip(G, G[1:]):
        for j in range(nv):
            q = list(dict.fromkeys((a[j], a[j + 1], b[j + 1], b[j])))
            bm.faces.new(q)
    if thick:
        bm.normal_update()
        bmesh.ops.solidify(bm, geom=bm.faces[:], thickness=thick)
    return bm


# ---- one part of a ring for each kind of sound ---------------------------------------------

# Tone: a vertebra, so that a row of them is a backbone. Its body is drawn in at the
# middle and hollow at both ends, with a leaning spine and a wing to each side.
p = Part("tone")
p.add(lathe([(0, -0.4), (0.13, -0.43), (0.235, -0.49), (0.25, -0.44), (0.18, -0.24), (0.15, 0), (0.18, 0.24), (0.25, 0.44), (0.235, 0.49), (0.13, 0.43), (0, 0.4)], 10, wave=lambda a, i: 1 + 0.07 * cos(2 * a) + 0.05 * sin(3 * a + i)), "tint", turn=Matrix.Translation((0, 0, 0.24)) @ X, smooth=50)
for m, h in ((Matrix(), 0.56), (R(1.95, 4, "X"), 0.36), (R(-1.95, 4, "X"), 0.36)):
    path = [Vector((-0.02 - 0.05 * t - 0.2 * t * t, 0, 0.1 + h * t)) for t in (0, 0.25, 0.5, 0.75, 1)]
    bm = tube(path, lambda t: 0.105 - 0.05 * sin(pi * min(1, t * 1.2)) + 0.012 * t, 6)
    bm.transform(Matrix.Diagonal((1.25, 0.6, 1, 1)))
    p.add(bm, "tint", turn=Matrix.Translation((0, 0, 0.24)) @ m, smooth=60)
p.done()

# Harmonics: one antler.
p = Part("stack")
p.add(seat(cut("a27_buck_portrait", [(0.79, 0.69, 0.52)], lambda c: c.x > 0.05 and c.z > 1.9, 620), 0.98, 1.0), "tint", smooth=50)
p.add(lathe([(0.12, 0), (0.15, 0.03), (0.13, 0.07), (0.07, 0.1)], 9, wave=lambda a, i: 1 + 0.18 * cos(5 * a + i)), "tint", at=(-0.27, 0, 0), smooth=40)
p.done()

# Pulses: a barnacle, six overlapped plates round an opening, with two small ones in it.
p = Part("pulses")
plate = lambda a, i: 1 - (0.16 if i < 5 else 0.05) * (1 - abs(cos(3 * a + 0.15 * i))) ** 2 + 0.035 * cos(18 * a)
p.add(lathe([(0.49, 0), (0.46, 0.1), (0.37, 0.27), (0.29, 0.44), (0.225, 0.58), (0.19, 0.57), (0.17, 0.46), (0.15, 0.34), (0, 0.32)], 36, wave=plate), "tint", smooth=32)
for k in (1, -1):
    p.add(sheet(3, 4, lambda u, v, k=k: (0.15 * (2 * v - 1) * (1 - u * 0.75), k * (0.015 + 0.12 * (1 - u) * sin(pi * v) ** 0.6), 0.36 + 0.24 * u), 0.012), "tint", smooth=50)
p.done()

# Noise: a patch of a sea urchin.
p = Part("noise")
p.add(seat(cut("a64_urchin", [(0.19, 0.1, 0.3), (0.4, 0.26, 0.53), (0.07, 0.05, 0.16)], lambda c: c.z > 1.3 and Vector((c.x, c.y)).length < 0.2 + 0.75 * (c.z - 1.3), 520), 0.98, 1.0), "tint", smooth=40)
p.done()

# The parts above are for low sounds, except the antler. High sounds have crystals, the
# antler, the seed head of a poppy and the comb of a moth's feeler. Low harmonics have
# an antelope's horn.
p = Part("tone_high")
p.add(seat(cut("o61_geode", [(0.4, 0.26, 0.53)], lambda c: c.x > 0.3 and c.z < 1.3, 420), 0.98, 1.0), "tint", smooth=20)
p.done()
p = Part("stack_low")
# The horn of an antelope, with rings on its lower two thirds. It bends out and back in.
horn = [Vector((-0.2 + 0.52 * sin(1.9 * t) - 0.3 * t * t, 0.1 * sin(3 * t), t)) for t in (i / 40 for i in range(41))]
p.add(tube(horn, lambda t: (0.125 * (1 - t) ** 0.75 + 0.006) * (1 + (0.17 * abs(sin(pi * t * 15)) ** 3 if t < 0.68 else 0)), 9), "tint", smooth=60)
p.done()
p = Part("pulses_high")
# The seed head of a poppy: a ribbed pod under a crown of ten rays, on a short neck.
p.add(lathe([(0.05, 0), (0.042, 0.12), (0.05, 0.24), (0.09, 0.27), (0.075, 0.3), (0.16, 0.36), (0.25, 0.48), (0.27, 0.6), (0.23, 0.72), (0.13, 0.79), (0.12, 0.83), (0, 0.83)], 30, wave=lambda a, i: 1 + (0.055 * cos(10 * a) if 5 <= i <= 9 else 0)), "tint", smooth=50)
crown = lambda a, i: 1 + (0.13 * cos(10 * a) if i in (1, 2, 3) else 0)
p.add(lathe([(0.1, 0.8), (0.27, 0.85), (0.3, 0.885), (0.26, 0.9), (0.08, 0.93), (0, 1.0)], 40, wave=crown), "tint", smooth=40)
p.done()
p = Part("noise_high")
p.add(seat(cut("a38_moth", [(0.11, 0.04, 0.02)], lambda c: 0 < c.x < 0.75 and c.z > 1.98 and c.y < 0.45, 420), 0.98, 1.0), "tint", smooth=40)
p.done()

# The wing of a moth, which flutters: ribs from the root, a scalloped edge, and an eye.
p = Part("wing")
def moth(u, v):
    a = -0.62 + 1.3 * v
    r = u * (0.62 + 0.42 * v ** 0.7 + 0.03 * abs(cos(5.5 * pi * v)) - 0.2 * max(0, 0.25 - v))
    x, y = r * cos(a), r * sin(a)
    eye = max(0, 1 - ((x - 0.52) ** 2 + (y - 0.08) ** 2) * 60)
    return (x - 0.45, y, 0.1 * sin(pi * u * 0.8) + 0.018 * u * abs(cos(5.5 * pi * v)) + 0.05 * eye)
p.add(sheet(12, 16, moth), "petal", smooth=80)
p.done()

# The middle of a flower: a seed pod with a crown of knobs.
p = Part("core")
pod = lambda a, i: 1 + (0.1 * cos(7 * a) if 0 < i < 8 else 0)
p.add(lathe([(0.0, 0), (0.2, 0.02), (0.3, 0.14), (0.42, 0.34), (0.5, 0.52), (0.47, 0.6), (0.4, 0.57), (0.3, 0.54), (0.14, 0.58), (0, 0.6)], 42, wave=pod), "tint", smooth=40)
for r, n in ((0.4, 14), (0.25, 9), (0.09, 4)):
    for i in range(n):
        a = i / n * tau + r * 9
        p.add(lathe([(0.055, -0.03), (0.06, 0.04), (0.035, 0.1), (0, 0.115)], 6), "tint", at=(r * cos(a), r * sin(a), 0.58), smooth=50)
p.done()

# A loose bit of shell, which flies: a broken fan of a scallop, hollow, with 6 ribs, a
# scalloped rim and one corner gone.
def flake(u, v):
    q = 2 * v - 1
    long = 0.98 + 0.07 * abs(cos(3 * pi * v)) - 0.4 * max(0, v - 0.62)
    r, a = 0.12 + u * long, 0.62 * q
    return (r * sin(a), 0.42 * sin(pi * min(1, 0.12 + 0.72 * u)) * cos(1.25 * q) + 0.085 * u * abs(cos(3 * pi * v)) + 0.03 * sin(9 * u + q), r * cos(a) - 0.55)


p = Part("shard")
p.add(sheet(6, 18, flake, 0.05), "tint", smooth=50)
p.done()

# What joins them, from x = 0 to 1: a sinew of three strands.
p = Part("link")
p.add(lathe([(0.5, 0), (0.42, 0.25), (0.36, 0.5), (0.42, 0.75), (0.5, 1)], 7, wave=lambda a, i: 1 + 0.24 * cos(3 * a + 1.57 * i)), "tint", turn=X, smooth=60)
p.done()

# A piece of a stamen, from x = 0 to 1: a twig with two nodes and a bud.
p = Part("twig")
p.add(lathe([(r, t) for t, r in ((0, 0.46), (0.05, 0.6), (0.11, 0.42), (0.3, 0.36), (0.35, 0.56), (0.41, 0.38), (0.63, 0.34), (0.69, 0.53), (0.75, 0.36), (1, 0.45))], 7, wave=lambda a, i: 1 + 0.1 * cos(2 * a + i) + 0.07 * sin(3 * a - 2 * i)), "tint", turn=X, smooth=60)
p.add(lathe([(0.16, 0), (0.22, 0.2), (0.12, 0.45), (0, 0.6)], 5), "tint", turn=Matrix.Translation((0.36, 0.1, 0.35)) @ Matrix.Diagonal((0.25, 1, 1, 1)), smooth=60)
p.done()

# ---- the flower of a source ----------------------------------------------------------------

p = Part("cap")
# The shell of a sea urchin: ten rows of knobs, and an opening at the top.
knobs = lambda a, i: 1 + (0.035 * cos(5 * a) + 0.15 * max(0, cos(10 * a)) ** 2 * (1 if i % 2 else 0.2)) * (0 < i < 9)
p.add(lathe([(0.12, -0.16), (0.34, -0.14), (0.46, -0.05), (0.51, 0.05), (0.52, 0.14), (0.49, 0.23), (0.43, 0.31), (0.34, 0.38), (0.23, 0.42), (0.12, 0.44), (0.07, 0.4), (0, 0.36)], 40, wave=knobs), "tint", smooth=24)
p.done()

# The petals, 1 long, from the middle outwards along x, one for each kind of sound. This
# one is for harmonics: a narrow claw, a cupped blade and a rim with a deep ruffle.
def petal(u, v):
    q = 2 * v - 1
    w = 0.035 + 0.25 * sin(pi * min(1, 0.03 + 0.84 * u)) ** 1.15
    rim = u ** 3 * abs(q) ** 1.5
    x = u - 0.1 * u ** 6 * (1 - abs(q)) ** 2 - 0.13 * u ** 4 * q * q
    z = 0.24 * u * u - 0.12 * u ** 5 + 0.17 * q * q * sin(pi * min(1, u * 1.05)) + 0.12 * rim * sin(13 * q + 3 * u) + 0.03 * u ** 6 * cos(11 * q)
    return (x, w * q, z)




def lance(u, v):
    """For a clear tone: long, smooth, and hooked at its tip."""
    q = 2 * v - 1
    w = 0.03 + 0.2 * sin(pi * min(1, 0.05 + 0.93 * u)) ** 0.8 * (1 - 0.25 * u)
    return (u - 0.04 * q * q * u, w * q, 0.3 * u * u - 0.26 * u ** 6 + 0.13 * q * q * sin(pi * u))


def toothed(u, v):
    """For pulses: thick and hollow, with a row of rounded teeth down each side."""
    q = 2 * v - 1
    teeth = 1 - 0.17 * abs(q) ** 3 * (0.5 + 0.5 * cos(2 * pi * 9 * u))
    w = (0.05 + 0.2 * sin(pi * min(1, 0.06 + 0.9 * u)) ** 0.9) * teeth
    return (0.94 * u - 0.12 * u ** 3 * q * q, w * q, 0.2 * u * u + 0.02 * u ** 6 + 0.2 * q * q * sin(pi * min(1, 0.1 + 0.8 * u)))


def fringed(u, v):
    """For noise: torn into threads from the middle to the rim."""
    q = 2 * v - 1
    thread = int(round(v * 18)) % 2
    w = 0.03 + 0.36 * u ** 0.8
    torn = max(0, (u - 0.5) / 0.5) if thread else 0
    long = u - 0.42 * torn - 0.16 * u ** 3 * q * q - 0.09 * u ** 6 * (1 + cos(23 * q))
    return (long, w * q * (1 + 0.1 * u ** 4), 0.26 * u * u - 0.1 * u ** 5 + 0.1 * q * q * u + 0.05 * u ** 4 * sin(17 * q))


for name, make, nu, nv in (("petal_tone", lance, 12, 6), ("petal_stack", petal, 12, 14), ("petal_pulses", toothed, 45, 8), ("petal_noise", fringed, 9, 18)):
    p = Part(name)
    p.add(sheet(nu, nv, make), "petal", smooth=80)
    p.add(tube([Vector(make(t, 0.5)) - Vector((0, 0, 0.012)) for t in (i / 8 * 0.8 for i in range(9))], lambda t: 0.024 * (1 - 0.85 * t), 5), "petal", smooth=60)
    p.done()

# ---- the plants of the kinds of source -----------------------------------------------------

# A piece of a stem, from x = 0 to 1: four ribs, and a little thicker at both ends, so that
# the next piece fits on.
p = Part("stem")
p.add(lathe([(0.5, 0), (0.46, 0.12), (0.45, 0.5), (0.46, 0.88), (0.5, 1)], 12, wave=lambda a, i: 1 + 0.1 * cos(4 * a)), "tint", turn=X, smooth=60)
p.done()

# Birds: one flower of a spike, 1 long along x: a tube that widens, five lobes that roll
# back, the lowest the longest, and three anthers in its mouth.
p = Part("floret")
def trumpet(u, v):
    a = v * tau
    lobe = abs(cos(2.5 * a))
    t = max(0, (u - 0.62) / 0.38)
    r = 0.045 + 0.13 * (u / 0.62) ** 1.6 if u <= 0.62 else 0.175 + 0.3 * t * (0.3 + 0.7 * lobe ** 0.7)
    x = u * 0.95 if u <= 0.62 else 0.589 + (0.27 * t - 0.3 * t ** 2.4) * (0.4 + 0.6 * lobe) + 0.14 * t * max(0, -sin(a))
    return (x, r * cos(a), r * sin(a) * 0.9 - 0.12 * t * max(0, -sin(a)) + 0.06 * u * u)
p.add(sheet(10, 30, trumpet), "petal", smooth=80)
for k in (-1, 0, 1):
    q = [Vector((0.2 + 0.62 * t, 0.05 * k * t, 0.05 * t + 0.09 * t * t)) for t in (0, 0.3, 0.6, 1)]
    p.add(tube(q, lambda t: 0.011, 5), "petal", smooth=60)
    p.add(lathe([(0, -0.055), (0.026, -0.03), (0.03, 0.02), (0, 0.055)], 7), "pollen", at=q[-1], smooth=60)
p.done()

# Insects: the end of a ray of an umbel, 1 across: a head of small seeds on hairs.
p = Part("tuft")
for k in range(19):
    up = 1 - 1.15 * (k + 0.5) / 19
    d = Vector(((1 - up * up) ** 0.5 * cos(k * 2.4), (1 - up * up) ** 0.5 * sin(k * 2.4), up))
    q = [d * 0.05, d * 0.27, d * 0.44]
    p.add(tube(q, lambda t: 0.012, 4), "petal", smooth=60)
    side = d.orthogonal().normalized()
    for j in range(5):
        e = (side * cos(j / 5 * tau) + d.cross(side) * sin(j / 5 * tau))
        bm = bmesh.new()
        v = [bm.verts.new(d * 0.43 - e.cross(d) * 0.03), bm.verts.new(d * 0.43 + e.cross(d) * 0.03), bm.verts.new(d * 0.52 + e * 0.12)]
        bm.faces.new(v)
        p.add(bm, "petal", smooth=60)
p.done()

# Weather: a sword leaf, 1 long along x: thick and hollow, with thorns down both sides.
p = Part("sword")
def sword(u, v):
    q = 2 * v - 1
    thorn = 1 + (0.3 * max(0, 1 - ((u * 9) % 1) * 3) if abs(q) > 0.9 and u < 0.92 else 0)
    w = 0.125 * (0.5 + 1.1 * u) * (1 - u ** 2.6) ** 0.9 * thorn + 0.002
    return (u, w * q, 0.16 * u - 0.24 * u ** 3 + 0.1 * q * q * (1 - 0.6 * u))
p.add(sheet(36, 6, sword), "petal", smooth=70)
p.done()

# Bats and other mammals: a wing of the bat flower, 1 long along x: wide, with veins that
# run to a long tip.
p = Part("bract")
def bract(u, v):
    q = 2 * v - 1
    w = 0.42 * sin(pi * min(1, 0.02 + u ** 0.62)) ** 0.85 * (1 - 0.35 * u) + 0.012 * (1 - u)
    return (u, w * q, 0.24 * sin(pi * u * 0.8) + 0.018 * abs(cos(4.5 * pi * v)) * sin(pi * u) - 0.16 * q * q * sin(pi * u) - 0.12 * u ** 5)
p.add(sheet(16, 18, bract), "petal", smooth=70)
p.done()

# Frogs: an arum, 1 high: a rolled funnel with a long tip, and the club inside it.
p = Part("spathe")
def spathe(u, v):
    a = -pi + v * 1.12 * tau
    r = 0.09 + 0.06 * sin(pi * u) + 0.34 * u ** 3.2
    back = 0.5 - 0.5 * cos(a)
    return (r * sin(a) * (1 + 0.04 * v), -r * cos(a) * 0.9, u * (0.58 + 0.42 * back ** 2) + 0.02 * v)
p.add(sheet(12, 30, spathe), "petal", smooth=80)
p.done()
p = Part("club")
p.add(lathe([(0.04, 0), (0.05, 0.2), (0.085, 0.32), (0.1, 0.55), (0.085, 0.82), (0.04, 0.97), (0, 1)], 16, wave=lambda a, i: 1 + 0.06 * cos(8 * a + 2 * i)), "tint", smooth=60)
p.done()

# An anther on the end of a filament, 1 long, hung at its middle.
p = Part("anther")
for y in (-0.13, 0.13):
    p.add(lathe([(0, -0.5), (0.12, -0.44), (0.17, -0.2), (0.15, 0), (0.17, 0.2), (0.12, 0.44), (0, 0.5)], 10, wave=lambda a, i: 1 + 0.12 * cos(2 * a)), "tint", turn=Matrix.Translation((0, y, 0.08)) @ X, smooth=60)
p.done()

# A small flower of a crowd, open to the top: eight petals in a cup, 1 high.
p = Part("cup")
for k in range(8):
    a = k / 8 * tau
    def cup(u, v, a=a, k=k):
        q = 2 * v - 1
        r = 0.05 + 0.36 * u ** 0.8 + (0.1 if k % 2 else 0) * u * u
        t = a + q * (0.5 * sin(pi * min(1, 0.12 + 0.8 * u)) ** 0.8)
        return (r * cos(t), r * sin(t), 0.12 + (0.86 - 0.12 * (k % 2)) * u ** 1.2 + 0.035 * u ** 3 * cos(9 * q))
    p.add(sheet(7, 6, cup), "petal", smooth=80)
p.done()

# A leaflet of a fern, 1 long along x: lobes down both sides, and the tip hooks over.
p = Part("leaf")
def leaflet(u, v):
    q = 2 * v - 1
    lobes = 1 - 0.38 * (1 - abs(sin(pi * (u * 7 + 0.1)))) ** 1.5
    w = 0.2 * (1 - u) ** 0.7 * min(1, 0.45 + 5 * u) * lobes
    return (u + 0.05 * abs(q) * (1 - u), w * q, -0.22 * u ** 2.4 - 0.05 * abs(q) + 0.02 * sin(14 * u))
p.add(sheet(14, 2, leaflet), "petal", smooth=80)
p.done()

# ---- what grows in each water (viewer/places.js), 1 high or 1 in radius ----------------------------

# Lily pond: a pad with a slit, a turned-up rim and ribs.
p = Part("pad")
def pad(u, v):
    a, r = 0.13 + v * (tau - 0.26), 0.03 + 0.97 * u
    r *= 1 + 0.03 * u * sin(5 * a) + 0.015 * u * sin(13 * a)
    return (r * cos(a), r * sin(a), 0.02 + 0.11 * u ** 9 + 0.018 * u * abs(cos(8 * a)) + 0.02 * u * sin(3 * a))
p.add(sheet(7, 48, pad), "petal", smooth=60)
p.done()

# Peat bog: a tuft of sedge on a hummock, with two spikes of seed.
p = Part("sedge")
p.add(lathe([(0.3, 0), (0.27, 0.05), (0.17, 0.1), (0, 0.13)], 12, wave=lambda a, i: 1 + 0.14 * cos(3 * a + i) + 0.07 * sin(7 * a)), "tint", smooth=60)
for k in range(15):
    a, h, out = k * 2.4, 0.55 + 0.43 * abs(cos(k * 1.7)), 0.12 + 0.24 * (k / 15)
    def blade(u, v, a=a, h=h, out=out):
        q, w = 2 * v - 1, 0.016 * (1 - u ** 3) + 0.001
        r = 0.05 + out * u ** 2.1
        return (r * cos(a) - q * w * sin(a), r * sin(a) + q * w * cos(a), 0.05 + h * (u - 0.2 * out * 4 * u ** 3) + 0.004 * abs(q))
    p.add(sheet(7, 2, blade), "tint", smooth=60)
for k in (0, 1):
    stem = [Vector(((0.03 + 0.1 * t * t) * (1 if k else -1), 0.05 * t, 0.05 + (0.92 - 0.14 * k) * t)) for t in (i / 6 for i in range(7))]
    p.add(tube(stem, lambda t: 0.008, 5), "tint", smooth=60)
    p.add(lathe([(0, -0.09), (0.02, -0.08), (0.027, 0), (0.02, 0.07), (0.005, 0.1), (0, 0.13)], 8), "tint", at=stem[-1], smooth=60)
p.done()

# Flooded forest: a trunk with buttress roots and the stubs of branches.
p = Part("trunk")
butt = lambda a, i: 1 + (0.42 * max(0, cos(5 * a + 0.4 * sin(2 * a))) ** 1.5 * max(0, 1 - i / 5)) + 0.07 * sin(9 * a + i * 0.6)
p.add(lathe([(0.13, -0.02), (0.105, 0.02), (0.08, 0.05), (0.062, 0.1), (0.052, 0.17), (0.047, 0.3), (0.045, 0.45), (0.04, 0.6), (0.036, 0.75), (0.032, 0.9), (0.03, 1.0)], 30, wave=butt), "tint", smooth=60)
for h, a, l in ((0.34, 0.6, 0.12), (0.47, 3.4, 0.2), (0.58, 5.0, 0.15), (0.7, 1.9, 0.24), (0.8, 4.2, 0.2)):
    d = Vector((cos(a), sin(a), 0))
    p.add(tube([d * (0.03 + l * t) + Vector((0, 0, h + 0.1 * t * t - 0.02 * sin(5 * t))) for t in (0, 0.25, 0.5, 0.75, 1)], lambda t: 0.013 * (1 - 0.8 * t), 6), "tint", smooth=60)
p.done()

# Hot spring: a slope of travertine. Basins stand in steps down to the front. The wall under
# each gets wider downwards, in folds like a curtain, and hot water fills it to a thin rim.
p = Part("terrace")
for k in range(19):
    a, d = -pi / 2 + 1.35 * sin(k * 2.4), (k / 19) ** 0.75
    x, y, r = 1.05 * d * cos(a) * 1.15, 1.0 * d * sin(a), 0.36 - 0.17 * d + 0.05 * cos(k * 1.7)
    h = max(0.09, 1.0 - 0.93 * d ** 0.8)
    rim = lambda a, i, k=k: 1 + (0.13 * sin(3 * a + k * 2) + 0.07 * sin(5 * a + k)) + (0.075 * abs(sin(8 * a + k + 0.3 * sin(3 * a))) * (1 - i / 6) if i < 5 else 0)
    p.add(lathe([(r * 1.6, -0.02), (r * 1.4, h * 0.25), (r * 1.22, h * 0.6), (r * 1.1, h - 0.045), (r * 1.06, h - 0.012), (r * 1.02, h), (r * 0.96, h - 0.012), (r * 0.93, h - 0.035)], 36, wave=rim), "tint", at=(x, y, 0), smooth=60)
    p.add(lathe([(r * 0.965, h - 0.02), (r * 0.5, h - 0.021), (0, h - 0.02)], 36, wave=rim), "pool", at=(x, y, 0), smooth=60)
p.done()

# Tide pool: an anemone, a ridged foot and two circles of tentacles.
p = Part("anemone")
p.add(lathe([(0.36, 0), (0.27, 0.07), (0.23, 0.25), (0.25, 0.42), (0.31, 0.5), (0.27, 0.53), (0.12, 0.47), (0, 0.45)], 24, wave=lambda a, i: 1 + 0.06 * cos(12 * a)), "tint", smooth=60)
for ringr, n, l, up in ((0.27, 17, 0.5, 0.34), (0.17, 11, 0.4, 0.47)):
    for k in range(n):
        a = k / n * tau + ringr * 7
        d = Vector((cos(a), sin(a), 0))
        s_ = Vector((-sin(a), cos(a), 0))
        p.add(tube([d * (ringr + l * t * (1 - 0.25 * t)) + s_ * 0.05 * sin(4 * t + k) + Vector((0, 0, 0.48 + up * sin(2.3 * t) * (0.9 + 0.2 * cos(k * 2)))) for t in (0, 0.25, 0.5, 0.75, 1)], lambda t: 0.034 * (1 - 0.55 * t) + (0.012 if t > 0.9 else 0), 5), "tint", smooth=70)
p.done()

# Spawning pond: frogspawn. Clear eggs that touch, half in the water, each with a dark
# young one curled up in it.
p = Part("spawn")
for k in range(46):
    a, d = k * 2.39996, 0.95 * ((k + 0.5) / 46) ** 0.5
    r = 0.115 + 0.018 * cos(k * 2.1)
    x, y, z = d * cos(a), d * sin(a), 0.03 + 0.1 * (1 - d * d) + 0.025 * sin(k * 1.3)
    p.add(lathe([(r * 0.8, -r * 0.5), (r, 0), (r * 0.88, r * 0.48), (r * 0.5, r * 0.87), (0, r)], 12), "jelly", at=(x, y, z), smooth=70)
    p.add(tube([Vector((x + 0.034 * cos(t * 4.2 + k), y + 0.034 * sin(t * 4.2 + k), z + r * 0.3)) for t in (0, 0.33, 0.66, 1)], lambda t: 0.034 * (1 - 0.75 * t), 6), "dark", smooth=70)
p.done()

# Frozen pond: a plate of ice with broken edges and a ridge where it was pushed up.
p = Part("ice")
def plate_of_ice(u, v):
    a = v * tau
    r = u * (0.86 + 0.13 * cos(3 * a + 1) + 0.09 * cos(5 * a) + 0.05 * (int(v * 11) % 2))
    return (r * cos(a), r * sin(a), 0.05 + 0.03 * sin(4 * r * cos(a) + 1) * u + 0.13 * max(0, 1 - abs(r * cos(a) * 0.8 + r * sin(a) - 0.35) * 9))
p.add(sheet(8, 33, plate_of_ice, 0.09), "tint", smooth=25)
p.done()

save()
