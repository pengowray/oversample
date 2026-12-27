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
# antler, a crab's claw and the comb of a moth's feeler. Low harmonics have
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
p.add(seat(cut("a72_crab", [(0.55, 0.05, 0.03), (0.86, 0.76, 0.58)], lambda c: c.x > 0.85 and c.z > 1.45, 560), 0.98, 1.0), "tint", smooth=50)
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
    """For pulses: thick and hollow, with a row of teeth down each side."""
    q = 2 * v - 1
    teeth = 1 - 0.3 * abs(q) ** 4 * (u * 8 % 1)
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


for name, make, nu, nv in (("petal_tone", lance, 12, 6), ("petal_stack", petal, 12, 14), ("petal_pulses", toothed, 24, 6), ("petal_noise", fringed, 9, 18)):
    p = Part(name)
    p.add(sheet(nu, nv, make), "petal", smooth=80)
    p.add(tube([Vector(make(t, 0.5)) - Vector((0, 0, 0.012)) for t in (i / 8 * 0.8 for i in range(9))], lambda t: 0.024 * (1 - 0.85 * t), 5), "petal", smooth=60)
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

# Hot spring: basins of sinter in steps, with scalloped rims and dripstone under them.
p = Part("terrace")
for k, (x, y, r, h) in enumerate(((0, 0, 0.62, 1.0), (0.42, -0.34, 0.5, 0.68), (-0.45, -0.3, 0.46, 0.56), (0.02, -0.68, 0.42, 0.34), (0.7, -0.6, 0.3, 0.26))):
    rim = lambda a, i, k=k: 1 + (0.075 * abs(cos(4.5 * a + k)) + 0.03 * sin(5 * a + k)) * (1 if i < 7 else 0.6) + 0.02 * cos(26 * a) * (i < 4)
    p.add(lathe([(r * 0.7, 0), (r * 0.76, h * 0.35), (r * 0.86, h * 0.7), (r * 0.98, h * 0.88), (r * 1.04, h * 0.96), (r * 1.01, h), (r * 0.94, h * 0.99), (r * 0.9, h * 0.9), (0, h * 0.88)], 44, wave=rim), "tint", at=(x, y, 0), smooth=50)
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

# Spawning pond: a clump of eggs, each drawn in where it touches the next, with a curled
# young one in it.
p = Part("spawn")
eggs = [(0, 0, 0.2)] + [(0.34 * cos(a), 0.34 * sin(a), 0.14 + 0.05 * cos(3 * a)) for a in (i / 6 * tau for i in range(6))] + [(0.68 * cos(a), 0.68 * sin(a), 0.07 + 0.05 * sin(4 * a)) for a in (i / 11 * tau + 0.2 for i in range(11))]
for k, (x, y, z) in enumerate(eggs):
    r = 0.185 + 0.03 * cos(k * 2.1)
    p.add(lathe([(0, -r * 0.8), (r * 0.7, -r * 0.55), (r, 0), (r * 0.86, r * 0.52), (r * 0.45, r * 0.86), (r * 0.14, r * 0.9), (0, r * 0.82)], 12, wave=lambda a, i, k=k: 1 + 0.07 * cos(6 * a + k)), "tint", at=(x, y, z), smooth=70)
    p.add(tube([Vector((x + 0.075 * cos(t * 4.4 + k), y + 0.075 * sin(t * 4.4 + k), z + r * 0.93 + 0.012 * sin(t * 3))) for t in (0, 0.2, 0.4, 0.6, 0.8, 1)], lambda t: 0.036 * (1 - 0.8 * t), 5), "dark", smooth=70)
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
