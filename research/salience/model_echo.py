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
# The shell of a sea urchin: ten rows of knobs, and an opening at the top.
knobs = lambda a, i: 1 + (0.035 * cos(5 * a) + 0.15 * max(0, cos(10 * a)) ** 2 * (1 if i % 2 else 0.2)) * (0 < i < 9)
p.add(lathe([(0.12, -0.16), (0.34, -0.14), (0.46, -0.05), (0.51, 0.05), (0.52, 0.14), (0.49, 0.23), (0.43, 0.31), (0.34, 0.38), (0.23, 0.42), (0.12, 0.44), (0.07, 0.4), (0, 0.36)], 40, wave=knobs), "tint", smooth=24)
p.done()

# A petal for the flower of a note, 1 long, from the middle outwards along x: a narrow
# claw, a cupped blade and a ruffled rim with a notch.
def petal(u, v):
    q = 2 * v - 1
    w = 0.035 + 0.31 * sin(pi * min(1, 0.03 + 0.8 * u)) ** 1.15
    rim = u ** 3 * abs(q) ** 1.5
    x = u - 0.1 * u ** 6 * (1 - abs(q)) ** 2 - 0.13 * u ** 4 * q * q
    z = 0.24 * u * u - 0.12 * u ** 5 + 0.17 * q * q * sin(pi * min(1, u * 1.05)) + 0.055 * rim * sin(9 * q + 3 * u) + 0.03 * u ** 6 * cos(11 * q)
    return (x, w * q, z)


p = Part("petal")
p.add(sheet(10, 8, petal), "petal", smooth=80)
p.add(tube([Vector((t, 0, 0.24 * t * t - 0.12 * t ** 5 - 0.012)) for t in (i / 7 for i in range(7))], lambda t: 0.026 * (1 - 0.85 * t), 5), "petal", smooth=60)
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
