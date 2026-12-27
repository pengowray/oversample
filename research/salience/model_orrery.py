"""The parts of the orrery, modelled in Blender.

  flatpak run --command=blender org.blender.Blender -b -P $PWD/model_orrery.py -- $PWD/viewer/orrery.glb

Each part is an object of its own with its pivot at 0, which orrery.js copies and
moves. Lengths are the scene's. The materials are only names here: orrery.js makes
them. Shade in corners is worked out here and kept as a colour at each vertex.
"""

import sys
from math import cos, pi, sin, tau

import bmesh
import bpy
from mathutils import Matrix, Vector

OUT = sys.argv[sys.argv.index("--") + 1]
bpy.ops.wm.read_factory_settings(use_empty=True)
MATS = {}


def mat(name):
    if name not in MATS:
        MATS[name] = bpy.data.materials.new(name)
    return MATS[name]


class Part:
    """Pieces of one or more materials, joined into one object."""

    def __init__(self, name):
        self.name, self.pieces = name, []

    def add(self, bm, material, at=None, bevel=0, smooth=35, turn=None):
        me = bpy.data.meshes.new("p")
        if turn is not None:
            bm.transform(turn)
        if at is not None:
            bm.transform(Matrix.Translation(at))
        bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
        bm.to_mesh(me)
        bm.free()
        o = bpy.data.objects.new("p", me)
        me.materials.append(mat(material))
        bpy.context.collection.objects.link(o)
        bpy.context.view_layer.objects.active = o
        o.select_set(True)
        if bevel:
            m = o.modifiers.new("b", "BEVEL")
            m.width, m.segments, m.limit_method, m.angle_limit = bevel, 2, "ANGLE", 0.6
            bpy.ops.object.modifier_apply(modifier="b")
        bpy.ops.object.shade_smooth_by_angle(angle=smooth / 180 * pi)
        o.select_set(False)
        self.pieces.append(o)
        return self

    def done(self):
        bpy.ops.object.select_all(action="DESELECT")
        for o in self.pieces:
            o.select_set(True)
        bpy.context.view_layer.objects.active = self.pieces[0]
        if len(self.pieces) > 1:
            bpy.ops.object.join()
        o = bpy.context.view_layer.objects.active
        o.name = o.data.name = self.name
        return o


def lathe(points, steps=64, wave=None):
    """`points`: (radius, height) from bottom to top. `wave(angle, i)`: how much of
    the radius is left, for flutes and knurls."""
    bm = bmesh.new()
    rings = []
    for i, (r, z) in enumerate(points):
        if r < 1e-5:
            rings.append([bm.verts.new((0, 0, z))])
        else:
            rings.append([bm.verts.new((r * (w := wave(k / steps * tau, i) if wave else 1) * cos(k / steps * tau), r * w * sin(k / steps * tau), z)) for k in range(steps)])
    for a, b in zip(rings, rings[1:]):
        for k in range(steps):
            q = (k + 1) % steps
            f = [a[k % len(a)], a[q % len(a)], b[q % len(b)], b[k % len(b)]]
            f = list(dict.fromkeys(f))
            if len(f) > 2:
                bm.faces.new(f)
    for ring in (rings[0], rings[-1]):
        if len(ring) > 2:
            bm.faces.new(ring)
    return bm


def turned(*parts):
    """A turned profile from mouldings: ("line", r, z), ("bead", r, z0, z1, out),
    ("cove", r0, r1, z0, z1)."""
    p = []
    for kind, *a in parts:
        if kind == "line":
            p.append(tuple(a))
        elif kind == "bead":
            r, z0, z1, out = a
            p += [(r + out * sin(pi * t / 10), z0 + (z1 - z0) * (1 - cos(pi * t / 10)) / 2) for t in range(11)]
        else:
            r0, r1, z0, z1 = a
            p += [(r1 + (r0 - r1) * (1 - sin(pi / 2 * t / 8)), z0 + (z1 - z0) * (1 - cos(pi / 2 * t / 8))) for t in range(9)]
    return p


def box(x, y, z):
    bm = bmesh.new()
    bmesh.ops.create_cube(bm, size=1)
    bmesh.ops.scale(bm, vec=(x, y, z), verts=bm.verts)
    return bm


def ring(r, w, steps=72, sides=10, flat=1.0):
    bm = bmesh.new()
    R = [[bm.verts.new(((r + w * cos(b)) * cos(a), (r + w * cos(b)) * sin(a), w * flat * sin(b))) for b in (j / sides * tau for j in range(sides))] for a in (k / steps * tau for k in range(steps))]
    for k in range(steps):
        for j in range(sides):
            bm.faces.new([R[k][j], R[(k + 1) % steps][j], R[(k + 1) % steps][(j + 1) % sides], R[k][(j + 1) % sides]])
    return bm


def tube(path, radius, sides=10):
    """A round bar along points; `radius(t)` for t from 0 to 1."""
    bm, R, n = bmesh.new(), [], len(path)
    side = None
    for i, p in enumerate(path):
        d = (path[min(n - 1, i + 1)] - path[max(0, i - 1)]).normalized()
        side = (side - d * side.dot(d)).normalized() if side else d.orthogonal().normalized()
        up = d.cross(side)
        r = radius(i / (n - 1))
        R.append([bm.verts.new(p + (side * cos(a) + up * sin(a)) * r) for a in (j / sides * tau for j in range(sides))])
    for a, b in zip(R, R[1:]):
        for j in range(sides):
            bm.faces.new([a[j], a[(j + 1) % sides], b[(j + 1) % sides], b[j]])
    bm.faces.new(R[0]), bm.faces.new(R[-1])
    return bm


def screw(part, at, r=0.035, turn=None, slot=0.4):
    """A domed screw with a slot."""
    m = Matrix.Translation(at) @ (turn or Matrix())
    part.add(lathe([(r, 0), (r, r * 0.5), (r * 0.82, r * 0.8), (r * 0.4, r * 0.95), (0, r)], 16), "steel", turn=m)
    part.add(box(r * 1.5, r * 0.22, r * 0.12), "dark", turn=m @ Matrix.Rotation(slot, 4, "Z") @ Matrix.Translation((0, 0, r * 0.98)))


def flat(outline, holes, h):
    """A plate of thickness h cut from an outline with holes, its middle at z = 0."""
    c = bpy.data.curves.new("c", "CURVE")
    c.dimensions, c.fill_mode, c.extrude = "2D", "BOTH", h / 2
    for pts in (outline, *holes):
        s = c.splines.new("POLY")
        s.points.add(len(pts) - 1)
        for q, (x, y) in zip(s.points, pts):
            q.co = (x, y, 0, 1)
        s.use_cyclic_u = True
    o = bpy.data.objects.new("c", c)
    bpy.context.collection.objects.link(o)
    me = bpy.data.meshes.new_from_object(o.evaluated_get(bpy.context.evaluated_depsgraph_get()))
    bpy.data.objects.remove(o)
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.remove_doubles(bm, verts=bm.verts, dist=1e-5)
    return bm


def wheel(name, teeth, r, h, spokes, hub):
    """A clock's wheel: `r` is where it meets another. Curved spokes."""
    pitch = tau * r / teeth
    tall, deep = 0.32 * pitch, 0.4 * pitch
    out = []
    for i in range(teeth):
        for q, rr in ((-0.27, r - deep), (-0.21, r), (-0.1, r + tall * 0.85), (0, r + tall), (0.1, r + tall * 0.85), (0.21, r), (0.27, r - deep)):
            a = (i + q) / teeth * tau
            out.append((rr * cos(a), rr * sin(a)))
    rim, w, bend = r - deep - 0.055, 0.035, 0.45
    holes = []
    for k in range(spokes):
        a0, a1, n = k / spokes * tau, (k + 1) / spokes * tau, 12
        at = lambda rr, a, side: (rr, a + bend * (rr - hub) / (rim - hub) + side * w / rr)
        left = [at(hub + 0.03 + (rim - hub - 0.03) * i / n, a0, 0.5) for i in range(n + 1)]
        right = [at(hub + 0.03 + (rim - hub - 0.03) * i / n, a1, -0.5) for i in range(n + 1)]
        top = [(rim, left[-1][1] + (right[-1][1] - left[-1][1]) * i / n) for i in range(1, n)]
        low = [(hub + 0.03, right[0][1] + (left[0][1] - right[0][1]) * i / n) for i in range(1, n)]
        holes.append([(q * cos(a), q * sin(a)) for q, a in left + top + right[::-1] + low])
    p = Part(name).add(flat(out, holes, h), "brass", bevel=0.006)
    p.add(ring(rim + 0.028, 0.008, 72, 6), "steel", at=(0, 0, h / 2))
    p.add(lathe(turned(("line", hub, -h), ("line", hub, h * 0.7), ("cove", hub, hub * 0.7, h * 0.7, h * 1.2), ("bead", hub * 0.62, h * 1.2, h * 1.8, 0.012), ("line", 0, h * 1.8)), 40), "steel")
    for k in range(spokes):
        a = (k + 0.5) / spokes * tau
        screw(p, (hub * 0.82 * cos(a), hub * 0.82 * sin(a), h * 0.7), 0.014, slot=a)
    p.done()


# ---- the stand: a turned foot on three legs, and a plate with a graduated edge ----

p = Part("base")
p.add(lathe(turned(("line", 0.0, -0.3), ("line", 0.95, -0.3), ("bead", 0.95, -0.3, -0.2, 0.05), ("line", 0.92, -0.19), ("cove", 0.92, 0.72, -0.18, -0.06), ("line", 0.74, -0.05), ("bead", 0.74, -0.05, 0.01, 0.03), ("line", 0.7, 0.02)), 96), "dark")
p.add(lathe([(0.7, 0.0), (1.42, 0.0), (1.46, 0.015), (1.46, 0.05), (1.42, 0.065), (1.18, 0.065), (1.17, 0.05), (0.2, 0.05), (0.2, 0.0)], 128), "brass")
for i in range(120):
    a, big = i / 120 * tau, i % 10 == 0
    n = 0.11 if big else 0.07 if i % 5 == 0 else 0.04
    p.add(box(n, 0.011 if big else 0.006, 0.006), "dark", turn=Matrix.Rotation(a, 4, "Z") @ Matrix.Translation((1.41 - n / 2, 0, 0.066)))
for r in (1.2, 1.415):
    p.add(ring(r, 0.004, 128, 5), "dark", at=(0, 0, 0.066))
for i in range(6):
    a = (i + 0.5) / 6 * tau
    screw(p, (0.92 * cos(a), 0.92 * sin(a), 0.05), 0.038, slot=a * 1.7)
for i in range(3):
    a = i / 3 * tau + 0.5
    m = Matrix.Rotation(a, 4, "Z")
    pts = [Vector((0.8 + 0.85 * t + 0.12 * sin(pi * t), 0, -0.24 - 0.3 * t * t + 0.16 * sin(pi * min(1, t * 1.25)))) for t in (j / 24 for j in range(25))]
    p.add(tube(pts, lambda t: 0.085 - 0.045 * t + 0.02 * max(0, 1 - abs(t - 0.45) * 6), 14), "brass", turn=m)
    p.add(lathe(turned(("line", 0.0, -0.09), ("line", 0.1, -0.09), ("bead", 0.1, -0.09, -0.03, 0.02), ("cove", 0.1, 0.045, -0.03, 0.03), ("bead", 0.045, 0.03, 0.09, 0.02), ("line", 0, 0.1)), 32), "steel", turn=m @ Matrix.Translation((1.65, 0, -0.56)))
    p.add(ring(0.082, 0.014, 32, 8), "steel", turn=m @ Matrix.Translation(pts[6]) @ Matrix.Rotation(pi / 2, 4, "Y"))
# Bridges that hold the two side wheels.
for x, a in ((0.9, 0.0), (0.8, 2.3)):
    m = Matrix.Rotation(a, 4, "Z")
    p.add(lathe(turned(("line", 0.06, 0.05), ("bead", 0.05, 0.05, 0.09, 0.015), ("line", 0.026, 0.1), ("line", 0.026, 0.36), ("bead", 0.02, 0.36, 0.42, 0.02), ("line", 0, 0.42)), 24), "steel", turn=m @ Matrix.Translation((x, 0, 0)))
p.done()

# ---- the column, with 14 flutes between turned rings --------------------------------

p = Part("column")
flute = lambda a, i: 1 - 0.16 * max(0, cos(a * 14)) ** 0.6 * min(1, i / 3, (20 - i) / 3)
for z0, z1 in ((-2.0, -1.2), (1.24, 1.62)):
    p.add(lathe([(0.095, z0 + (z1 - z0) * i / 20) for i in range(21)], 168, flute), "brass")
p.add(lathe([(0.075, -1.2), (0.075, 1.24)], 48), "steel")
for z in (-2.0, -1.2, 1.24):
    p.add(lathe(turned(("line", 0.1, z - 0.07), ("bead", 0.105, z - 0.07, z - 0.03, 0.025), ("line", 0.12, z - 0.02), ("bead", 0.13, z - 0.02, z + 0.04, 0.03), ("cove", 0.13, 0.095, z + 0.04, z + 0.09)), 64), "brass")
p.add(lathe(turned(("line", 0.09, 1.6), ("bead", 0.1, 1.6, 1.65, 0.03), ("cove", 0.1, 0.17, 1.66, 1.74), ("line", 0.22, 1.75), ("bead", 0.22, 1.75, 1.79, 0.015), ("line", 0.1, 1.795)), 64), "brass")
p.done()

wheel("wheel60", 60, 0.6, 0.06, 6, 0.17)
wheel("wheel30", 30, 0.3, 0.05, 5, 0.09)
wheel("wheel20", 20, 0.2, 0.05, 4, 0.065)

# ---- an arm: hub, three tubes that slide in each other, counterweight ----------------

SIDE = Matrix.Rotation(pi / 2, 4, "Y")
knurl = lambda n, d: (lambda a, i: 1 - d * (0.5 + 0.5 * cos(a * n)))
p = Part("hub")
p.add(lathe([(0.14, -0.11), (0.185, -0.1), (0.185, -0.075)], 64), "brass")
p.add(lathe([(0.185, -0.07), (0.195, -0.06), (0.195, 0.06), (0.185, 0.07)], 192, knurl(48, 0.045)), "steel", smooth=20)
p.add(lathe([(0.185, 0.075), (0.185, 0.1), (0.15, 0.115), (0.13, 0.15), (0.09, 0.155)], 64), "brass")
for s in (-1, 1):  # the fork that the arm tilts in
    p.add(box(0.2, 0.028, 0.14), "brass", at=(0.23, s * 0.085, 0), bevel=0.012)
    screw(p, (0.29, s * 0.099, 0), 0.032, Matrix.Rotation(-s * pi / 2, 4, "X"), 0.7)
p.done()

L = 1.3
for i, r in enumerate((0.052, 0.038, 0.025)):
    p = Part(f"tube{i}")
    x0 = 0.24 if i == 0 else 0
    p.add(lathe([(r * 0.96, x0), (r, x0 + 0.01), (r, L - 0.01), (r * 0.96, L)], 40), "steel" if i % 2 else "brass", turn=SIDE)
    # The ferrule at the end, and scale marks every tenth.
    p.add(lathe(turned(("line", r, L - 0.1), ("bead", r + 0.004, L - 0.1, L - 0.07, 0.01), ("line", r + 0.009, L - 0.065), ("line", r + 0.009, L - 0.03), ("bead", r + 0.004, L - 0.03, L, 0.01)), 40), "brass", turn=SIDE)
    for k in range(3, 12) if i else ():
        p.add(ring(r * 1.0, 0.0028 if k % 5 else 0.005, 32, 5), "dark", turn=Matrix.Translation((k / 10, 0, 0)) @ SIDE)
    if i == 0:
        p.add(lathe(turned(("line", 0.03, 0.2), ("bead", 0.062, 0.2, 0.29, 0.02), ("cove", 0.062, 0.05, 0.29, 0.4)), 40), "brass", turn=SIDE)
        for q in range(26):  # the threaded rod behind
            p.add(ring(0.024, 0.0075, 20, 5), "steel", turn=Matrix.Translation((-0.24 - q * 0.034, 0, 0)) @ SIDE)
        p.add(lathe([(0.024, -1.14), (0.024, 0.24)], 20), "steel", turn=SIDE)
        p.add(lathe(turned(("line", 0, -1.2), ("bead", 0.018, -1.2, -1.13, 0.022)), 24), "brass", turn=SIDE)
    p.done()

p = Part("weight")
p.add(lathe(turned(("line", 0.06, -0.15), ("line", 0.13, -0.15), ("bead", 0.13, -0.15, -0.1, 0.022), ("line", 0.128, -0.09)), 64), "brass", turn=SIDE)
p.add(lathe([(0.13, -0.085), (0.142, -0.075), (0.142, 0.055), (0.13, 0.065)], 240, knurl(60, 0.04)), "dark", turn=SIDE, smooth=20)
p.add(lathe(turned(("line", 0.128, 0.07), ("bead", 0.13, 0.07, 0.11, 0.02), ("cove", 0.13, 0.05, 0.11, 0.2), ("line", 0.035, 0.2)), 64), "brass", turn=SIDE)
p.add(lathe([(0.055, -0.24), (0.06, -0.235), (0.06, -0.19), (0.055, -0.185)], 6), "steel", turn=SIDE, bevel=0.005)
p.done()

# ---- what holds a body of radius 1, and the ends of its axis ------------------------

p = Part("yoke")
arc = [Vector((-1.62 * cos(b), 0, 1.62 * sin(b))) for b in (-pi / 2 + pi * i / 48 for i in range(49))]
p.add(tube(arc, lambda t: 0.05 + 0.035 * (1 - abs(2 * t - 1)), 12), "brass")
for s in (-1, 1):
    p.add(lathe(turned(("line", 0.06, 1.3), ("line", 0.06, 1.5), ("bead", 0.1, 1.5, 1.6, 0.04), ("line", 0.13, 1.62), ("line", 0.13, 1.7), ("bead", 0.08, 1.7, 1.8, 0.05), ("cove", 0.08, 0.03, 1.8, 1.9), ("bead", 0.03, 1.9, 1.99, 0.035), ("line", 0, 1.99)), 32), "steel", turn=Matrix.Scale(s, 4, (0, 0, 1)))
for i in range(1, 12):  # beads along the bow, larger to its middle
    b = -pi / 2 + pi * i / 12
    p.add(lathe([(0, -0.06), (0.05, -0.035), (0.062, 0), (0.05, 0.035), (0, 0.06)], 16), "steel", turn=Matrix.Translation((-1.7 * cos(b), 0, 1.7 * sin(b))) @ Matrix.Scale(0.55 + 0.45 * sin(pi * i / 12), 4))
p.add(lathe(turned(("line", 0.1, -1.98), ("bead", 0.14, -1.98, -1.86, 0.04), ("cove", 0.16, 0.1, -1.86, -1.68)), 32), "brass", turn=SIDE)
p.done()

p = Part("axis")
petal = lambda a, i: 1 - (0.13 if 4 <= i <= 13 else 0) * (0.5 + 0.5 * cos(a * 12))
for s in (-1, 1):
    cap = [(0.5, 0.83), (0.5, 0.88), (0.46, 0.9)] + [(0.46 * cos(t * pi / 2 / 12) + 0.07 * (t / 12), 0.9 + 0.26 * sin(t * pi / 2 / 12)) for t in range(1, 12)] + [(0.07, 1.17), (0.1, 1.2), (0.1, 1.24), (0.055, 1.27), (0.055, 1.36)]
    p.add(lathe(cap, 144, petal), "brass", turn=Matrix.Scale(s, 4, (0, 0, 1)))
    p.add(ring(0.51, 0.022, 64, 8), "steel", at=(0, 0, s * 0.86))
p.add(lathe([(0, -0.8), (0.3, -0.76), (0.5, -0.62), (0.62, -0.4), (0.67, 0), (0.62, 0.4), (0.5, 0.62), (0.3, 0.76), (0, 0.8)], 48), "enamel")
p.done()

p = Part("hoop")  # one of the rings for harmonics
p.add(lathe([(1.0, -0.045), (1.03, -0.045), (1.035, -0.03), (1.035, 0.03), (1.03, 0.045), (1.0, 0.045), (1.0, -0.045)], 144), "brass", smooth=30)
for i in range(72):
    p.add(box(0.008, 0.007, 0.05 if i % 6 == 0 else 0.026), "dark", turn=Matrix.Rotation(i / 72 * tau, 4, "Z") @ Matrix.Translation((1.034, 0, 0)))
for i in range(2):
    p.add(lathe(turned(("line", 0.03, 0.97), ("bead", 0.035, 0.97, 1.02, 0.02), ("line", 0.05, 1.03), ("bead", 0.04, 1.05, 1.12, 0.025), ("line", 0, 1.13)), 20), "steel", turn=Matrix.Rotation(i * pi, 4, "Z") @ SIDE)
p.done()

p = Part("ratchet")  # the toothed band for pulses
out = []
for i in range(24):
    a0, a1 = i / 24 * tau, (i + 0.86) / 24 * tau
    out += [(1.14 * cos(a0), 1.14 * sin(a0)), (1.33 * cos(a0 + 0.02), 1.33 * sin(a0 + 0.02)), (1.29 * cos(a0 + 0.06), 1.29 * sin(a0 + 0.06)), (1.16 * cos(a1), 1.16 * sin(a1))]
p.add(flat(out, [[(1.06 * cos(k / 96 * tau), 1.06 * sin(k / 96 * tau)) for k in range(96)]], 0.07), "steel", bevel=0.008)
for i in range(12):
    a = (i + 0.4) / 12 * tau
    screw(p, (1.1 * cos(a), 1.1 * sin(a), 0.035), 0.022, slot=a)
p.done()

p = Part("drop")  # what hangs under a body, from its hook at 0
p.add(ring(0.05, 0.011, 28, 8), "steel", turn=Matrix.Translation((0, 0, -0.05)) @ Matrix.Rotation(pi / 2, 4, "X"))
p.add(ring(0.045, 0.01, 28, 8), "brass", turn=Matrix.Translation((0, 0, -0.125)) @ SIDE)
p.add(lathe(turned(("line", 0, -0.62), ("line", 0.012, -0.6), ("line", 0.03, -0.5), ("line", 0.07, -0.37), ("bead", 0.076, -0.37, -0.33, 0.012), ("cove", 0.076, 0.024, -0.33, -0.24), ("bead", 0.022, -0.24, -0.19, 0.016), ("line", 0.01, -0.165)), 10), "tint", smooth=15)
p.add(ring(0.083, 0.009, 32, 8), "brass", at=(0, 0, -0.35))
p.done()

# ---- the lamp ------------------------------------------------------------------------

p = Part("lamp")
for i in range(9):
    a = i / 9 * tau
    pts = [Vector((r * cos(a + tw), r * sin(a + tw), z)) for r, z, tw in ((0.06 + 0.3 * sin(pi * t) ** 0.75, -0.02 + 0.74 * t, 0.7 * (t - 0.5)) for t in (j / 28 for j in range(29)))]
    p.add(tube(pts, lambda t: 0.009 + 0.007 * sin(pi * t), 8), "brass")
p.add(ring(0.365, 0.013, 72, 8), "brass", at=(0, 0, 0.35))
p.add(lathe(turned(("line", 0.09, 0.7), ("bead", 0.09, 0.7, 0.75, 0.02), ("cove", 0.09, 0.03, 0.75, 0.84), ("bead", 0.025, 0.84, 0.9, 0.022), ("line", 0.012, 0.91), ("line", 0, 1.02)), 32), "brass")
p.done()
bm = bmesh.new()
bmesh.ops.create_icosphere(bm, subdivisions=2, radius=0.225)
Part("flame").add(bm, "flame", at=(0, 0, 0.35), smooth=1).done()

# One tooth of the comb: it lies along x, fixed at 0, its free end at 0.3.
p = Part("tine")
p.add(box(0.27, 0.03, 0.016), "steel", at=(0.135, 0, 0), bevel=0.004)
p.add(box(0.05, 0.034, 0.03), "tint", at=(0.285, 0, 0.004), bevel=0.006)
p.done()

# ---- moons, about 1 in radius ----------------------------------------------------------


def claws(p, n, r, low, high):
    for i in range(n):
        a = i / n * tau
        pts = [Vector((q * cos(a), q * sin(a), z)) for q, z in ((0.25, low), (r * 0.8, low * 0.55), (r * 1.06, 0), (r * 0.96, high), (r * 0.78, high * 1.25))]
        p.add(tube(pts, lambda t: 0.06 - 0.025 * t, 8), "brass")
    p.add(lathe(turned(("line", 0, low - 0.16), ("bead", 0.12, low - 0.16, low - 0.02, 0.08), ("line", 0.28, low), ("line", 0.2, low + 0.06)), 28), "brass")


def gem(n, girdle, table, top, low):
    """A cut stone of n sides."""
    bm = bmesh.new()
    ring_ = lambda r, z, o: [bm.verts.new((r * cos((i + o) / n * tau), r * sin((i + o) / n * tau), z)) for i in range(n)]
    A, B, C, D = ring_(table, top, 0), ring_((table + girdle) / 2 * 1.04, top * 0.62, 0.5), ring_(girdle, 0.04, 0), ring_(girdle * 0.62, low * 0.45, 0.5)
    tip = bm.verts.new((0, 0, low))
    bm.faces.new(A)
    for i in range(n):
        j = (i + 1) % n
        for f in ((A[i], A[j], B[i]), (A[j], B[j], B[i]), (B[i], C[j], C[i]) if False else (B[i], B[j], C[j]), (B[i], C[j], C[i]), (C[i], C[j], D[i]), (C[j], D[j], D[i]), (D[i], D[j], tip)):
            bm.faces.new(f)
    return bm


p = Part("moon-ball")
bm = bmesh.new()
bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=32, radius=0.72)
p.add(bm, "tint")
for z in (-0.42, 0, 0.42):
    p.add(ring((0.72**2 - z * z) ** 0.5, 0.035, 64, 8), "brass", at=(0, 0, z))
for s in (-1, 1):
    p.add(lathe(turned(("line", 0.24, 0.66), ("bead", 0.24, 0.66, 0.74, 0.04), ("cove", 0.2, 0.06, 0.74, 0.88), ("bead", 0.05, 0.88, 1.0, 0.05), ("line", 0, 1.0)), 28), "brass", turn=Matrix.Scale(s, 4, (0, 0, 1)))
p.done()

p = Part("moon-ring")
p.add(lathe([(0.7, -0.13), (0.86, -0.13), (0.92, -0.06), (0.92, 0.06), (0.86, 0.13), (0.7, 0.13), (0.7, -0.13)], 96), "tint", smooth=30)
for z in (-0.13, 0.13):
    p.add(ring(0.78, 0.035, 96, 8), "brass", at=(0, 0, z))
for i in range(12):
    a = i / 12 * tau
    p.add(lathe([(0.055, 0.9), (0.055, 0.94), (0.03, 0.97), (0, 0.98)], 14), "brass", turn=Matrix.Rotation(a, 4, "Z") @ SIDE)
p.done()

p = Part("moon-rings")
for r, tilt in ((0.98, 0), (0.74, 0.5), (0.5, 1.0)):
    m = Matrix.Rotation(tilt, 4, "X")
    p.add(ring(r, 0.05, 80, 10, 1.5), "tint", turn=m)
    for s in (-1, 1):
        p.add(lathe([(0.03, r - 0.2), (0.03, r + 0.05), (0.06, r + 0.07), (0.05, r + 0.11), (0, r + 0.13)], 14), "brass", turn=m @ Matrix.Scale(s, 4, (1, 0, 0)) @ SIDE)
bm = bmesh.new()
bmesh.ops.create_icosphere(bm, subdivisions=1, radius=0.2)
p.add(bm, "tint", smooth=1)
p.done()

wheel("moon-gear", 14, 0.82, 0.2, 3, 0.26)
o = bpy.data.objects["moon-gear"]
o.data.materials[[m.name for m in o.data.materials].index("brass")] = mat("tint")

p = Part("moon-shard").add(gem(8, 0.72, 0.36, 0.42, -0.95), "tint", smooth=1)
claws(p, 4, 0.76, -0.98, 0.22)
p.done()

p = Part("moon-rough")  # a cluster of crystals on a plate
for i in range(13):
    a, far = i * 2.4, (i / 13) ** 0.5
    m = Matrix.Rotation(a, 4, "Z") @ Matrix.Rotation(far * 0.95, 4, "Y")
    h, r = 1.15 - 0.55 * far, 0.17 - 0.04 * far
    p.add(lathe([(r * 0.8, -0.1), (r, h * 0.7), (0, h)], 6), "tint", turn=Matrix.Translation((0, 0, -0.4)) @ m, smooth=1)
p.add(lathe(turned(("line", 0, -0.62), ("line", 0.4, -0.6), ("bead", 0.42, -0.58, -0.48, 0.05), ("cove", 0.42, 0.25, -0.48, -0.36)), 40), "brass")
p.done()

for name, s in (("moon-up", 1), ("moon-down", -1)):  # a spire with turning edges
    p = Part(name)
    twist = lambda a, i: 1 - 0.2 * (0.5 + 0.5 * cos(5 * a - i * 0.28))
    p.add(lathe([(0.52 * (1 - t / 24) ** 0.85 + 0.01, -0.45 + 1.5 * t / 24) for t in range(25)], 80, twist), "tint", turn=Matrix.Scale(s, 4, (0, 0, 1)), smooth=50)
    p.add(lathe(turned(("line", 0, -0.8), ("bead", 0.12, -0.8, -0.68, 0.08), ("cove", 0.2, 0.5, -0.66, -0.52), ("bead", 0.52, -0.52, -0.42, 0.06), ("line", 0.4, -0.4)), 40), "brass", turn=Matrix.Scale(s, 4, (0, 0, 1)))
    p.done()

# ---- shade in corners, and the file ----------------------------------------------------

sc = bpy.context.scene
sc.render.engine = "CYCLES"
sc.cycles.samples = 48
sc.world = bpy.data.worlds.new("w")
sc.world.light_settings.distance = 0.35
parts = [o for o in sc.objects if o.type == "MESH"]
for o in parts:
    for q in parts:
        q.hide_render = q is not o
    a = o.data.color_attributes.new("shade", "BYTE_COLOR", "CORNER")
    o.data.color_attributes.active_color = a
    bpy.ops.object.select_all(action="DESELECT")
    o.select_set(True)
    bpy.context.view_layer.objects.active = o
    bpy.ops.object.bake(type="AO", target="VERTEX_COLORS")
    o.hide_render = False
    print(o.name, len(o.data.polygons), [m.name for m in o.data.materials])
bpy.ops.export_scene.gltf(filepath=OUT, export_format="GLB", export_yup=True, export_vertex_color="ACTIVE", export_all_vertex_colors=False, export_texcoords=False, export_apply=False, export_animations=False)
