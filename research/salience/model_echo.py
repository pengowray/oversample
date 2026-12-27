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

# The wide petals of the flower for voices. One edge is higher than the other, so that each
# lies over the next like a roof tile and none cuts through another. The rim is the kind of
# sound: smooth, ruffled, toothed or fringed.
def broad(kind):
    def f(u, v):
        q = 2 * v - 1
        w = 0.05 + 0.5 * sin(pi * (0.02 + 0.6 * u)) ** 1.5
        x = u - 0.3 * u ** 3 * abs(q) ** 2.6 + 0.03 * u ** 6 * cos(5 * q)
        z = 0.1 * u * u - 0.16 * u ** 5 + 0.2 * q * u ** 0.8 + 0.05 * (1 - abs(q)) ** 3 * (1 - u) * u - 0.012 * u * abs(sin(7.5 * q))
        rim = u ** 5 + 0.6 * u ** 2 * abs(q) ** 6
        if kind == "stack":
            z += 0.05 * rim * sin(12 * q + 5 * u)
        if kind == "pulses":
            x -= 0.05 * u ** 8 * (0.5 + 0.5 * cos(2 * pi * 5.5 * q))
            w *= 1 - 0.07 * abs(q) ** 4 * (0.5 + 0.5 * cos(2 * pi * 7 * u))
        if kind == "noise":
            x -= 0.16 * max(0, (u - 0.7) / 0.3) * (int(round(v * 22)) % 2)
        return (x, w * q, z)
    return f

for name in ("tone", "stack", "pulses", "noise"):
    p = Part("broad_" + name)
    p.add(sheet(30 if name == "pulses" else 14, 22, broad(name)), "petal", smooth=80)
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

# A leaf of the vine that shows pitch, 1 long along x: a short stalk, then a heart with a
# fold along its middle and a point that hangs.
p = Part("heart")
def heart(u, v):
    q = 2 * v - 1
    t = max(0, (u - 0.16) / 0.84)
    w = 0.018 + 0.44 * (sin(pi * min(1, t ** 0.52)) ** 0.8 if 0 < t < 1 else 0)
    back = 0.15 * (1 - t) ** 5 * abs(q) * (1 if t > 0 else 0)
    return (u - back, w * q, 0.13 * abs(q) ** 1.3 * min(1, 4 * t) - 0.24 * t ** 2.2 + 0.02 * sin(9 * t) * abs(q))
p.add(sheet(12, 6, heart), "petal", smooth=80)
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

# Three small pads that overlap, one with its rim folded up.
p = Part("pads")
for k, (x, y, r, up) in enumerate(((-0.42, 0.1, 0.52, 0.03), (0.4, 0.28, 0.44, 0.05), (0.18, -0.48, 0.36, 0.09))):
    def young(u, v, x=x, y=y, r=r, up=up, k=k):
        a = k * 2.2 + 0.2 + v * (tau - 0.4)
        q = r * (0.04 + 0.96 * u) * (1 + 0.05 * u * sin(4 * a + k))
        fold = max(0, cos(a - 1.2 * k)) ** 3 * u ** 3 * (0.3 if k == 2 else 0.1)
        return (x + q * cos(a) * (1 - 0.3 * fold), y + q * sin(a), up + 0.09 * r * u ** 9 + 0.02 * r * u * abs(cos(8 * a)) + fold)
    p.add(sheet(8, 40, young), "petal", smooth=60)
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

# Hot spring: travertine. Basins stand in steps, and the wall under each gets wider
# downwards, in folds like a curtain. Hot water fills it to a thin rim. Three shapes: a hill
# with basins down its front, a long low shelf, and a stair that falls to one side.
def basins(name, spots):
    p = Part(name)
    for k, (x, y, r, h, long, turn) in enumerate(spots):
        def rim(a, i, k=k, r=r, long=long, turn=turn):
            oval = 1 / (cos(a - turn) ** 2 / long ** 2 + sin(a - turn) ** 2) ** 0.5
            return oval * (1 + 0.12 * sin(3 * a + k * 2.3) + 0.07 * sin(5 * a + k * 1.1) + (0.075 * abs(sin(8 * a + k + 0.3 * sin(3 * a))) * (1 - i / 6) if i < 5 else 0))
        p.add(lathe([(r * (1.12 + 0.7 * h), -0.02), (r * (1.1 + 0.42 * h), h * 0.25), (r * (1.08 + 0.18 * h), h * 0.6), (r * 1.08, h - 0.04), (r * 1.06, h - 0.012), (r * 1.02, h), (r * 0.96, h - 0.012), (r * 0.93, h - 0.03)], 36, wave=rim), "tint", at=(x, y, 0), smooth=60)
        p.add(lathe([(r * 0.965, h - 0.018), (r * 0.5, h - 0.019), (0, h - 0.018)], 36, wave=rim), "pool", at=(x, y, 0), smooth=60)
    p.done()

basins("terrace", [(1.2 * d * cos(a), d * sin(a), 0.36 - 0.17 * d + 0.05 * cos(k * 1.7), max(0.08, 1.0 - 0.93 * d ** 0.8), 1.0, 0) for k in range(17) for a, d in ((-pi / 2 + 1.35 * sin(k * 2.4), (k / 17) ** 0.75),)])
basins("shelf", [(-0.95 + 0.17 * k, 0.12 * sin(k * 2.1) + (0.16 if k % 3 == 0 else -0.2 if k % 3 == 1 else 0), 0.1 + 0.11 * abs(sin(k * 1.3 + 0.5)), 0.1 + 0.32 * abs(sin(k * 0.55 + 0.4)) * (1.0 if k % 3 == 0 else 0.62), 1.5 + 0.4 * sin(k), 0.3 * sin(k * 1.9)) for k in range(12)])
basins("stair", [(-0.62 + 1.5 * t + 0.1 * sin(k * 2.6), 0.32 * sin(3.4 * t) - 0.3 * t + 0.16 * cos(k * 2.6), 0.22 - 0.08 * t + 0.05 * cos(k * 1.3), max(0.06, 0.8 * (1 - t) ** 1.1), 1.15, k * 0.7) for k in range(11) for t in (k / 10.5,)])

# Tide pool: an anemone. A low soft body, and four circles of arms that get thin to the tip
# and hang over at the end, the outer ones most.
p = Part("anemone")
p.add(lathe([(0.4, -0.02), (0.35, 0.03), (0.31, 0.1), (0.32, 0.18), (0.36, 0.25), (0.34, 0.29), (0.22, 0.28), (0.07, 0.25), (0, 0.26)], 32, wave=lambda a, i: 1 + 0.035 * sin(3 * a + 1) + 0.025 * sin(16 * a)), "tint", smooth=80)
for k in range(66):
    u = (k + 0.5) / 66
    a, r = k * 2.39996, 0.08 + 0.25 * u ** 0.6
    out, h = 0.08 + 0.5 * u ** 1.3 + 0.05 * sin(k * 1.3), 0.62 - 0.3 * u + 0.06 * sin(k * 2.7)
    d, s_ = Vector((cos(a), sin(a), 0)), Vector((-sin(a), cos(a), 0))
    way = [d * (r + out * t ** 1.4) + s_ * 0.09 * sin(k * 1.9) * t * t + Vector((0, 0, 0.24 + h * (1.5 * t - (0.5 + 0.55 * u) * t ** 2.6))) for t in (i / 8 for i in range(9))]
    p.add(tube(way, lambda t: 0.028 * (1 - t) ** 0.6 + 0.005, 6), "tint", smooth=80)
p.done()

# Fan worms: leathery tubes that stand together, each with a crown of fine feathers.
p = Part("fanworm")
for k in range(6):
    a, d, h = k * 2.4 + 0.4, 0.3 * (k / 6) ** 0.5, 0.62 - 0.33 * (k / 6) + 0.05 * cos(k * 3)
    foot, lean = Vector((d * cos(a), d * sin(a), -0.03)), Vector((cos(a), sin(a), 0)) * 0.55 * d
    way = [foot + lean * t * t + Vector((0.02 * sin(5 * t + k), 0, h * t)) for t in (i / 7 for i in range(8))]
    p.add(tube(way, lambda t, k=k: 0.034 + 0.008 * t + 0.004 * sin(38 * t + k), 9), "tint", smooth=80)
    top, size = way[-1], 0.27 - 0.018 * k
    def crown(u, v, top=top, size=size, k=k):
        b = v * tau
        r = 0.03 + size * u ** 0.8 * (1 - 0.16 * u ** 3 * (0.5 + 0.5 * cos(22 * b)))
        return tuple(top + Vector((r * cos(b), r * sin(b), size * (0.75 * u ** 0.6 - 0.35 * u ** 3) + 0.02 * u * (cos(22 * b) + sin(3 * b + k)))))
    p.add(sheet(7, 66, crown), "petal", smooth=80)
p.done()

# A sea fan: branches in one plane that fork again and again, and hardly touch.
p = Part("seafan")
p.add(lathe([(0.17, -0.02), (0.12, 0.03), (0.05, 0.07), (0, 0.09)], 14, wave=lambda a, i: 1 + 0.12 * sin(4 * a)), "tint", smooth=70)
def fork(x, z, a, l, w, deep):
    way = [Vector((x + sin(a + 0.25 * t * sin(7 * a)) * l * t, 0.05 * sin(3 * x + 5 * (z + l * t)), z + cos(a) * l * t)) for t in (0, 0.33, 0.66, 1)]
    p.add(tube(way, lambda t: w * (1 - 0.28 * t), 6 if deep < 3 else 4), "tint", smooth=80)
    if deep < 6:
        e = way[-1]
        for m, k in ((-1, 0.9), (1, 0.82)) if (deep + int(a * 9)) % 2 else ((-1, 0.8), (1, 0.92)):
            fork(e.x, e.z, a * 0.86 + m * (0.36 - 0.015 * deep), l * k * 0.95, w * 0.72, deep + 1)
fork(0, 0.03, 0.05, 0.2, 0.034, 0)
p.done()

# Sea lettuce: thin leaves with a deep ruffle, in a loose bunch.
p = Part("lettuce")
for k in range(9):
    a, h, tip = k * 2.39996, 0.85 - 0.055 * k, 0.12 + 0.065 * k
    def blade(u, v, a=a, h=h, tip=tip, k=k):
        q = 2 * v - 1
        w = 0.03 + (0.33 - 0.012 * k) * sin(pi * min(1, 0.06 + 0.8 * u)) ** 0.8
        ruffle = 0.085 * abs(q) ** 2 * u * sin(15 * u + 5 * q + k) + 0.03 * u * sin(9 * q + k)
        r = 0.03 + tip * u ** 1.5 + 0.55 * tip * u ** 4 + ruffle + 0.12 * q * q * u
        return (r * cos(a) - q * w * sin(a), r * sin(a) + q * w * cos(a), h * (u - 0.2 * u ** 4) + 0.05 * ruffle)
    p.add(sheet(14, 12, blade), "petal", smooth=80)
p.done()

# Peat bog: cotton grass, thin stalks with a head of white hair.
p = Part("cotton")
for k in range(7):
    a, h, d = k * 2.4, 0.95 - 0.09 * k, 0.05 + 0.03 * k
    way = [Vector((cos(a), sin(a), 0)) * (d + 0.2 * t * t * (0.5 + k / 9)) + Vector((0, 0, h * t)) for t in (i / 6 for i in range(7))]
    p.add(tube(way, lambda t: 0.009 - 0.003 * t, 5), "tint", smooth=80)
    for j in range(26):
        b, c = j * 2.39996, 1 - 1.55 * (j + 0.5) / 26
        o = Vector((cos(b) * (1 - c * c) ** 0.5, sin(b) * (1 - c * c) ** 0.5, c))
        l = 0.1 + 0.02 * sin(j * 3)
        p.add(tube([way[-1] + o * 0.01, way[-1] + o * l * 0.6 - Vector((0, 0, 0.004)), way[-1] + o * l - Vector((0, 0, 0.03))], lambda t: 0.011 * (1 - 0.8 * t), 4), "tint", smooth=80)
p.done()

# Pitcher plants: trumpets with a lip and a hood over the mouth.
p = Part("pitcher")
for k in range(6):
    a, h, lean = k * 2.39996, 0.92 - 0.1 * k, 0.1 + 0.05 * k
    d = Vector((cos(a), sin(a), 0))
    def horn(u, v, d=d, h=h, lean=lean, a=a):
        b = v * tau
        r = 0.022 + 0.085 * u ** 1.7 + 0.022 * max(0, u - 0.92) / 0.08
        c = d * (0.04 + lean * u ** 1.6)
        back = max(0, -cos(b - a)) * max(0, u - 0.8) * 0.5
        return (c.x + r * cos(b), c.y + r * sin(b), h * 0.8 * u + back)
    p.add(sheet(14, 18, horn), "petal", smooth=80)
    def hood(u, v, d=d, h=h, lean=lean, a=a):
        q = 2 * v - 1
        w = 0.035 + 0.1 * sin(pi * min(1, 0.12 + 0.86 * u)) ** 0.7
        c = d * (0.04 + lean - 0.1 + 0.24 * u + 0.02 * q * q)
        return (c.x - q * w * sin(a), c.y + q * w * cos(a), h * 0.8 + 0.09 + 0.12 * sin(1.9 * u) - 0.05 * q * q + 0.012 * sin(9 * q))
    p.add(sheet(9, 10, hood), "petal", smooth=80)
p.done()

# Flooded forest: the knees of a cypress, that come up out of the water round it.
p = Part("knees")
for k in range(7):
    a, d, h = k * 2.4, 0.62 * (k / 7) ** 0.6, 1.0 - 0.72 * (k / 7) ** 0.7
    r = 0.09 + 0.13 * h
    p.add(lathe([(r * 1.5, -0.03), (r * 1.05, h * 0.1), (r * 0.72, h * 0.3), (r * 0.5, h * 0.58), (r * 0.42, h * 0.8), (r * 0.36, h * 0.92), (r * 0.18, h * 0.99), (0, h)], 22, wave=lambda t, i, k=k: 1 + 0.16 * sin(3 * t + k + 0.3 * i) * (1 - i / 9) + 0.07 * sin(7 * t + k)), "tint", at=(d * cos(a), d * sin(a), 0), smooth=70)
p.done()

# Two trunks from one foot, that part and bend.
p = Part("twin")
for m, h, w in ((-1, 1.0, 0.055), (1, 0.8, 0.042)):
    way = [Vector((m * (0.02 + 0.13 * t ** 1.3) + 0.014 * sin(7 * t + m), 0.03 * sin(4 * t + m), h * t - 0.02)) for t in (i / 12 for i in range(13))]
    p.add(tube(way, lambda t, w=w: w * (1 - 0.5 * t) + 0.055 * max(0, 0.16 - t) / 0.16, 14), "tint", smooth=60)
    for q, a, l in ((6, 0.5, 0.2), (8, 2.6, 0.24), (10, 4.0, 0.16)):
        d = Vector((cos(a) * m, sin(a), 0))
        p.add(tube([way[q] + d * l * t + Vector((0, 0, l * (0.75 * t - 0.2 * t * t) + 0.012 * sin(8 * t))) for t in (i / 5 for i in range(6))], lambda t: 0.014 * (1 - 0.85 * t), 6), "tint", smooth=70)
p.done()

# A broken trunk that leans, with moss that hangs from its branches.
p = Part("snag")
way = [Vector((0.16 * t * t + 0.012 * sin(9 * t), 0.02 * sin(6 * t), -0.02 + 0.86 * t)) for t in (i / 12 for i in range(13))]
p.add(tube(way, lambda t: 0.058 * (1 - 0.55 * t) + 0.05 * max(0, 0.12 - t) / 0.12, 12), "tint", smooth=60)
for k in range(4):
    b = k * tau / 4 + 0.4
    p.add(tube([way[-1] + Vector((cos(b), sin(b), 0)) * 0.013 - Vector((0, 0, 0.03)), way[-1] + Vector((cos(b) * 0.019, sin(b) * 0.019, 0.05 + 0.025 * k))], lambda t: 0.012 * (1 - 0.9 * t), 5), "tint", smooth=50)
for h, a, l in ((5, 0.4, 0.26), (7, 3.3, 0.3), (9, 1.5, 0.2), (10, 4.4, 0.18)):
    d, o = Vector((cos(a), sin(a), 0)), way[h]
    arm = [o + d * l * t + Vector((0.02 * sin(6 * t), 0, l * (0.5 * t - 0.42 * t * t))) for t in (i / 6 for i in range(7))]
    p.add(tube(arm, lambda t: 0.017 * (1 - 0.75 * t), 6), "tint", smooth=70)
    for j in range(2, 7):
        long = 0.09 + 0.07 * abs(sin(j * 2.1 + h))
        for m in range(3):
            o2 = arm[j] + Vector((0.012 * (m - 1), 0.012 * sin(m * 4), 0))
            p.add(tube([o2 + Vector((0.012 * sin(5 * t + m + j), 0.01 * cos(4 * t + m), -long * (0.7 + 0.2 * m) * t)) for t in (0, 0.3, 0.6, 1)], lambda t: 0.006 * (1 - 0.8 * t) + 0.001, 4), "petal", smooth=80)
p.done()

# Lily pond: buds and one open flower of a water lily, on short stalks.
p = Part("lily")
for k in range(3):
    a, d, h = k * 2.2, 0.1 + 0.28 * k, 0.42 + 0.16 * (k == 1)
    foot = Vector((d * cos(a), d * sin(a), 0))
    p.add(tube([foot * 0.5 + Vector((0, 0, -0.03)), foot * 0.85 + Vector((0, 0, h * 0.4)), foot + Vector((0, 0, h * 0.72))], lambda t: 0.024, 7), "tint", smooth=80)
    for n, open_, l in (((8, 1.15, 0.36), (8, 0.8, 0.33), (6, 0.45, 0.27)) if k == 0 else ((6, 0.16, 0.24), (4, 0.06, 0.25))):
        for j in range(n):
            b = (j + 0.5 * (open_ < 1)) / n * tau
            def petal_of(u, v, b=b, o=open_, l=l, top=foot + Vector((0, 0, h * 0.7))):
                q = 2 * v - 1
                w = 0.02 + 0.3 * l * sin(pi * min(1, 0.08 + 0.9 * u)) ** 0.9
                t = o * (0.35 + 0.65 * u) if o > 0.3 else 0.75 * (1 - u) ** 1.0 + o - 0.32 * u
                r, z = 0.03 + l * u * sin(t) + 0.05 * q * q * u * (o < 0.3), l * u * cos(t) + 0.05 * q * q * sin(pi * u)
                r = max(0.004, r)
                return tuple(top + Vector((r * cos(b) - q * w * sin(b), r * sin(b) + q * w * cos(b), z)))
            p.add(sheet(7, 6, petal_of), "petal", smooth=80)
p.done()

# Arrowhead: leaves with two long lobes, on stalks out of the water.
p = Part("arrowhead")
for k in range(7):
    a, h, d = k * 2.39996, 0.9 - 0.085 * k, 0.12 + 0.05 * k
    o = Vector((cos(a), sin(a), 0))
    way = [o * (0.03 + d * t * t) + Vector((0, 0, h * 0.68 * t - 0.03)) for t in (i / 5 for i in range(6))]
    p.add(tube(way, lambda t: 0.015 - 0.006 * t, 6), "tint", smooth=80)
    def arrow(u, v, a=a, top=way[-1], k=k):
        q = 2 * v - 1
        w = 0.17 * (1 - u) ** 0.75 * (1 - 0.12 * u) + 0.002
        along = 0.4 * u - 0.24 * abs(q) ** 1.6 * (1 - u) ** 2
        tilt = 0.75 - 0.05 * k
        x, z = along * cos(tilt), along * sin(tilt) + 0.07 * q * q * (1 - u) - 0.1 * max(0, u - 0.4) ** 2
        return tuple(top + Vector((x * cos(a) - q * w * sin(a), x * sin(a) + q * w * cos(a), z)))
    p.add(sheet(10, 10, arrow), "petal", smooth=80)
p.done()

# Spawning pond: the spawn of toads, two long strings of clear jelly with dark eggs, wound
# round thin weed.
p = Part("strings")
for m in (0, 1, 2):
    way = [Vector(((0.2 + 0.24 * m + 0.1 * sin(5 * t * tau + m)) * cos(t * tau * 1.4 + m * 2), (0.2 + 0.24 * m + 0.1 * sin(5 * t * tau + m)) * sin(t * tau * 1.4 + m * 2), 0.04 + 0.05 * (1 + sin(4 * t * tau + m)) * (1 - 0.3 * m))) for t in (i / 60 for i in range(61))]
    p.add(tube(way, lambda t: 0.042 * min(1, 12 * t + 0.2, 12 * (1 - t) + 0.2), 8), "jelly", smooth=80)
    for j in range(1, 60, 2):
        p.add(lathe([(0, -0.02), (0.016, -0.012), (0.02, 0), (0.016, 0.012), (0, 0.02)], 6), "dark", at=way[j] + Vector((0.012 * (-1) ** j, 0, 0)), smooth=80)
p.done()

# Water starwort: thin stems under and out of the water, with a star of leaves at each top.
p = Part("starwort")
for k in range(13):
    a, d, h = k * 2.39996, 0.62 * ((k + 0.5) / 13) ** 0.5, 0.75 - 0.35 * (k / 13) + 0.12 * sin(k * 2.2)
    way = [Vector((d * cos(a) * (0.35 + 0.65 * t), d * sin(a) * (0.35 + 0.65 * t), -0.04 + h * t)) for t in (0, 0.25, 0.5, 0.75, 1)]
    p.add(tube(way, lambda t: 0.011, 5), "tint", smooth=80)
    for layer in range(4):
        o, n, l = way[-1 - layer] if layer < 4 else way[0], 7 - layer, 0.12 + 0.035 * layer
        for j in range(n):
            b = (j + layer * 0.5) / n * tau + k
            def leaf_of(u, v, b=b, o=o, l=l, layer=layer):
                q = 2 * v - 1
                w = 0.012 + 0.032 * sin(pi * min(1, 0.05 + 0.85 * u))
                return tuple(o + Vector((l * u * cos(b) - q * w * sin(b), l * u * sin(b) + q * w * cos(b), l * (0.75 - 0.2 * layer) * u - 0.8 * l * u ** 3 + 0.01 * q * q)))
            p.add(sheet(4, 2, leaf_of), "petal", smooth=80)
p.done()

# Broken plates of ice pushed over each other, some on edge.
p = Part("floes")
for k, (x, y, r, tilt, way) in enumerate(((0, 0, 0.5, 0.12, 0), (0.45, 0.2, 0.36, 0.5, 2.1), (-0.42, 0.25, 0.33, 0.8, 4.4), (0.1, -0.5, 0.3, 0.3, 1.2), (-0.3, -0.3, 0.24, 1.05, 5.5))):
    n = 5 + k % 3
    def floe(u, v, x=x, y=y, r=r, tilt=tilt, way=way, n=n, k=k):
        a = v * tau
        edge = cos(pi / n) / cos((a + k) % (tau / n) - pi / n)
        px, py = r * u * edge * cos(a), r * u * edge * sin(a) * 0.8
        z = 0.03 + (px + r * 0.6) * sin(tilt)
        px *= cos(tilt)
        return (x + px * cos(way) - py * sin(way), y + px * sin(way) + py * cos(way), z)
    p.add(sheet(3, 35, floe, 0.05), "tint", smooth=25)
p.done()

# Lava shore: columns of basalt with six sides, broken off at different heights, in a
# cliff and in a low group that leans; and lava that set in lobes like pillows.
def columns(name, spots, lean):
    p = Part(name)
    for k, (x, y, r, h) in enumerate(spots):
        bend = Vector((lean * h * h, 0, 0))
        way = [Vector((x, y, -0.03)) + bend * t * t + Vector((0, 0, (h + 0.03) * t)) for t in (0, 0.3, 0.31, 0.62, 0.63, 0.96, 1)]
        p.add(tube(way, lambda t, r=r, k=k: r * (0.985 if 0.302 < t < 0.33 or 0.622 < t < 0.65 else 1.0) * (0.9 if t > 0.99 else 1), 6), "tint", smooth=15)
    p.done()

def hexes(n, r):
    for q in range(-n, n + 1):
        for w in range(-n, n + 1):
            if abs(q + w) <= n:
                yield 1.76 * r * (q + w / 2), 1.52 * r * w
columns("basalt", [(x, y, 0.1, max(0.06, (0.55 + 0.5 * cos(2.1 * x + 1.2) * cos(1.3 * y)) * (1 - 0.35 * (x * x + y * y)) + 0.09 * sin(k * 2.4))) for k, (x, y) in enumerate(hexes(4, 0.1)) if x * x + y * y < 0.62 + 0.16 * sin(k * 1.9)], 0.0)
columns("leaning", [(x * 1.25, y * 0.8, 0.12, max(0.06, 0.62 - 0.42 * abs(x + 0.35) + 0.1 * sin(k * 1.7))) for k, (x, y) in enumerate(hexes(3, 0.12)) if x * x + y * y < 0.4 + 0.12 * cos(k * 2.3)], 0.55)
p = Part("pillows")
for k in range(13):
    a, d = k * 2.39996, 0.85 * ((k + 0.3) / 13) ** 0.55
    r, h = 0.3 - 0.13 * d + 0.03 * sin(k * 2.2), 0.36 * (1 - d) + 0.14
    p.add(lathe([(r * 0.9, -0.03), (r * 1.06, h * 0.3), (r * 1.02, h * 0.6), (r * 0.8, h * 0.86), (r * 0.45, h * 0.98), (0, h)], 26, wave=lambda t, i, k=k: 1 + 0.12 * sin(2 * t + k) + 0.03 * sin(9 * t + 1.6 * i + k)), "tint", at=(d * cos(a), d * sin(a), 0), smooth=70)
p.done()

# Frozen pond: a rosette of long crystals of ice, and reeds with a coat of frost.
p = Part("crystals")
for k in range(15):
    a, u = k * 2.39996, (k + 0.5) / 15
    l, tilt, r = 0.95 - 0.55 * u + 0.1 * sin(k * 2.3), 0.12 + 1.0 * u, 0.055 - 0.022 * u
    d, up = Vector((cos(a) * sin(tilt), sin(a) * sin(tilt), cos(tilt))), 0
    p.add(tube([d * -0.05, d * l * 0.82, d * l], lambda t, r=r: r if t < 0.9 else 0.004, 6), "tint", smooth=10)
p.done()

p = Part("rime")
for k in range(6):
    a, h = k * 2.4, 0.95 - 0.1 * k
    way = [Vector((cos(a), sin(a), 0)) * (0.05 + 0.028 * k + 0.12 * t * t) + Vector((0, 0, h * t - 0.02)) for t in (i / 12 for i in range(13))]
    p.add(tube(way, lambda t: 0.011 * (1 - 0.6 * t), 5), "tint", smooth=80)
    for j in range(2, 13):
        for m in range(4):
            b = m * tau / 4 + j * 1.1
            l = 0.075 * (1 - 0.35 * j / 13) * (0.8 + 0.3 * sin(j * 3 + m))
            o = Vector((cos(b), sin(b), 0.75))
            p.add(tube([way[j], way[j] + o * l], lambda t: 0.008 * (1 - 0.85 * t), 3), "tint", smooth=40)
p.done()

# Hot spring: the cone of a geyser, built up in drops, with small ones at its side.
p = Part("geyser")
for x, y, s_ in ((0, 0, 1), (0.52, -0.2, 0.42), (-0.46, -0.3, 0.3)):
    prof = [(0.5, -0.02), (0.42, 0.08), (0.34, 0.22), (0.25, 0.42), (0.185, 0.62), (0.15, 0.8), (0.145, 0.9), (0.12, 0.94), (0.09, 0.9), (0.08, 0.8)]
    p.add(lathe([(r * s_, z * s_) for r, z in prof], 40, wave=lambda a, i, x=x: 1 + (0.09 * sin(4 * a + 0.5 * i + x) + 0.06 * abs(sin(9 * a + 0.8 * i))) * (1 - i / 14)), "tint", at=(x, y, 0), smooth=70)
    p.add(lathe([(0.088 * s_, 0.84 * s_), (0, 0.845 * s_)], 20), "pool", at=(x, y, 0), smooth=60)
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
