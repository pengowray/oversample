"""The parts of the loom, modelled in Blender.

  flatpak run --command=blender org.blender.Blender -b -P $PWD/model_loom.py -- $PWD/viewer/loom.glb

Each part is an object of its own. The frame is where it stands in the scene, and
the parts that move have their pivot at 0, which loom.js copies and
moves. Lengths are the scene's. The materials are only names here: loom.js makes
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


# In the scene x is to the right, y is up and z is towards the viewer. The cloth is
# 8 wide and its edge, where the next thread goes in, is at 0. LENGTH and ROLL are
# also in loom.js.
LENGTH, ROLL, HEDDLES, BACK = 4.6, 0.34, -2.9, -6.2
X, Y = Matrix.Rotation(pi / 2, 4, "Y"), Matrix.Rotation(pi / 2, 4, "X")


def at(x, y, z):
    return Vector((x, -z, y))


def beam(part, x, y, z, w, h, d, wood, bevel=0.025):
    """A board with its middle at x, y, z."""
    part.add(box(w, d, h), wood, at=at(x, y, z), bevel=bevel)


def post(part, x, z, low, high, r):
    """A turned post with square ends for the joints."""
    n = high - low
    prof = turned(("line", r * 0.8, low + 0.5), ("bead", r * 0.85, low + 0.5, low + 0.6, 0.05), ("cove", r * 1.0, r * 0.6, low + 0.62, low + 0.85), ("bead", r * 0.6, low + 0.85, low + 0.93, 0.035))
    a, b = low + 0.95, high - 0.6
    prof += [(r * (0.62 + 0.3 * sin(pi * (i / 24)) ** 1.5 * (1 - 0.35 * i / 24)), a + (b - a) * i / 24) for i in range(25)]
    prof += turned(("bead", r * 0.62, b + 0.02, b + 0.1, 0.04), ("cove", r * 0.62, r, b + 0.12, b + 0.3), ("line", r * 0.8, high - 0.25))
    part.add(lathe(prof, 48), "wood-y", at=at(x, 0, z))
    for lo, hi in ((low, low + 0.5), (high - 0.28, high)):
        beam(part, x, (lo + hi) / 2, z, r * 2, hi - lo, r * 2, "wood-y", 0.03)


def bolt(part, x, y, z, r, turn):
    """A brass rose with a steel bolt head."""
    m = Matrix.Translation(at(x, y, z)) @ turn
    rose = lambda a, i: 1 - 0.1 * (0.5 + 0.5 * cos(a * 8))
    part.add(lathe([(r, 0), (r, 0.012), (r * 0.8, 0.03), (r * 0.5, 0.036), (r * 0.5, 0.0)], 64, rose), "brass", turn=m)
    part.add(lathe([(r * 0.4, 0), (r * 0.4, 0.06), (r * 0.32, 0.075), (0, 0.078)], 6), "steel", turn=m, smooth=10)


FRONT = Y  # turns a part that points up towards the viewer

p = Part("frame")
for s in (-1, 1):
    post(p, s * 4.75, HEDDLES, -2.6, 3.75, 0.17)
    post(p, s * 4.6, LENGTH + 0.1, -2.6, 0.35, 0.16)
    post(p, s * 4.6, BACK, -2.6, 0.5, 0.16)
    beam(p, s * 4.72, -0.52, (LENGTH + BACK) / 2, 0.16, 0.26, LENGTH - BACK, "wood-z")
    beam(p, s * 4.72, -2.2, (LENGTH + BACK) / 2, 0.14, 0.2, LENGTH - BACK, "wood-z")
    for z in (HEDDLES, LENGTH + 0.1, BACK):
        for y in (-0.52, -2.2):
            bolt(p, s * 4.6, y, z + 0.18, 0.075, FRONT)
    # Braces from the high posts to the beam over them.
    pts = [at(s * (4.6 - 0.95 * t), 2.55 + 0.85 * t + 0.16 * sin(pi * t), HEDDLES) for t in (i / 20 for i in range(21))]
    p.add(tube(pts, lambda t: 0.055 + 0.02 * abs(2 * t - 1), 12), "wood-y")
    # The rods that the shafts of the machine turn in.
    p.add(lathe(turned(("line", 0, 0), ("line", 0.2, 0), ("bead", 0.2, 0, 0.07, 0.03), ("cove", 0.2, 0.1, 0.07, 0.16), ("bead", 0.1, 0.16, 0.24, 0.03), ("line", 0, 0.24)), 40), "brass", turn=Matrix.Translation(at(s * 4.75, 3.75, HEDDLES)))
    p.add(lathe(turned(("bead", 0.1, 0.24, 0.42, 0.06), ("cove", 0.09, 0.02, 0.42, 0.55), ("bead", 0.02, 0.55, 0.62, 0.03), ("line", 0, 0.63)), 40), "brass", turn=Matrix.Translation(at(s * 4.75, 3.75, HEDDLES)))
# The high beam: a board with mouldings, a row of beads and carved ends.
beam(p, 0, 3.52, HEDDLES, 9.4, 0.34, 0.3, "wood-x", 0.03)
beam(p, 0, 3.72, HEDDLES, 9.55, 0.07, 0.42, "wood-x", 0.02)
beam(p, 0, 3.33, HEDDLES, 9.4, 0.05, 0.36, "wood-x", 0.015)
for i in range(61):
    p.add(lathe([(0, -0.03), (0.022, -0.02), (0.03, 0), (0.022, 0.02), (0, 0.03)], 12), "brass", turn=Matrix.Translation(at(-4.5 + i * 0.15, 3.52, HEDDLES + 0.152)))
for y in (3.42, 3.62):
    p.add(lathe([(0.012, -4.6), (0.012, 4.6)], 8), "brass", turn=Matrix.Translation(at(0, y, HEDDLES + 0.15)) @ X)
# The board with a hole for each cord, and the bar for the spools.
beam(p, 0, 2.02, HEDDLES, 9.3, 0.07, 0.5, "wood-x", 0.015)
for i in range(96):
    p.add(lathe([(0.022, 0), (0.03, 0.006), (0.03, 0.014), (0.02, 0.016), (0.012, 0.0)], 12), "brass", at=at((i + 0.5) / 12 - 4, 2.056, HEDDLES))
    p.add(lathe([(0.012, 0), (0.02, -0.014), (0.03, -0.012), (0.03, 0)], 12), "brass", at=at((i + 0.5) / 12 - 4, 1.985, HEDDLES))
p.add(lathe([(0.045, -4.65), (0.045, 4.65)], 24), "steel", turn=Matrix.Translation(at(0, 2.75, HEDDLES + 0.42)) @ X)
for s in (-1, 1):
    pts = [at(s * 4.62, 2.75 - 0.25 * sin(pi * t / 2) * (1 - t), HEDDLES + 0.42 - 0.42 * t) for t in (i / 12 for i in range(13))]
    p.add(tube(pts, lambda t: 0.045 + 0.02 * t, 12), "brass")
# The beam at the back, with the warp wound on it.
p.add(lathe([(0.3, -4.0), (0.3, 4.0)], 64), "yarn", turn=Matrix.Translation(at(0, -0.3, BACK)) @ X)
for s in (-1, 1):
    p.add(lathe(turned(("line", 0.0, 4.02), ("line", 0.52, 4.02), ("bead", 0.52, 4.02, 4.1, 0.03), ("cove", 0.5, 0.16, 4.12, 4.24), ("line", 0.1, 4.6)), 72), "wood-x", turn=Matrix.Translation(at(0, -0.3, BACK)) @ Matrix.Scale(s, 4, (1, 0, 0)) @ X)
p.done()

# The roll that takes up the cloth, along x. Its ends show beside the cloth.
p = Part("roll")
p.add(lathe([(ROLL - 0.03, -4.12), (ROLL - 0.03, 4.12)], 64), "wood-x", turn=X)
for s in (-1, 1):
    p.add(lathe(turned(("line", ROLL - 0.03, 4.1), ("bead", ROLL + 0.03, 4.1, 4.18, 0.04), ("line", ROLL + 0.03, 4.19), ("cove", ROLL + 0.02, 0.14, 4.2, 4.34), ("bead", 0.14, 4.34, 4.42, 0.03), ("line", 0.08, 4.43), ("line", 0.08, 4.7), ("line", 0, 4.7)), 72), "wood-x", turn=Matrix.Scale(s, 4, (1, 0, 0)) @ X)
    for i in range(8):
        a = i / 8 * tau
        p.add(lathe([(0.016, 0), (0.016, 0.006), (0, 0.012)], 10), "brass", turn=Matrix.Translation((s * 4.19, 0.3 * cos(a), 0.3 * sin(a))) @ Matrix.Scale(s, 4, (1, 0, 0)) @ X)
p.done()

# The two shelves where the shuttles wait, with a lane for each.
p = Part("boxes")
for s in (-1, 1):
    beam(p, s * 4.92, -0.12, -0.98, 1.36, 0.05, 1.66, "wood-x", 0.012)
    for k in range(8):
        beam(p, s * 4.95, -0.03, -0.2 - k * 0.22, 1.3, 0.14, 0.022, "wood-x", 0.006)
    for z in (-0.17, -1.77):
        beam(p, s * 4.95, -0.06, z, 1.42, 0.2, 0.05, "wood-x", 0.012)
        for x in (4.4, 5.5):
            bolt(p, s * x, -0.06, z + 0.026, 0.036, FRONT)
    beam(p, s * 5.62, -0.06, -0.97, 0.05, 0.2, 1.66, "wood-z", 0.012)
    for z in (-0.45, -1.5):
        pts = [at(s * (4.75 + 0.6 * t), -0.45 + 0.3 * t ** 0.6, z) for t in (i / 12 for i in range(13))]
        p.add(tube(pts, lambda t: 0.03, 10), "brass")
p.done()

# The batten: two swords, the reed with its dents, and a cap for the hand. It turns
# at the foot of the swords.
p = Part("batten")
H = 2.35
for s in (-1, 1):
    beam(p, s * 4.22, 1.35, 0, 0.13, 3.3, 0.1, "wood-y", 0.02)
    bolt(p, s * 4.22, 0.0, 0.052, 0.07, FRONT)
beam(p, 0, H - 0.26, 0, 8.6, 0.2, 0.17, "wood-x", 0.02)
cap = [(0.0, -0.09), (0.08, -0.09), (0.095, -0.05), (0.095, 0.03), (0.08, 0.1), (0.045, 0.15), (0.0, 0.16)]
bm = bmesh.new()
outline = cap + [(-x, y) for x, y in cap[-2:0:-1]]
R = [[bm.verts.new(at(x, y + H + 0.93 + 0.07 * (1 - (x / 4.4) ** 2), z)) for z, y in outline] for x in (-4.4 + i * 0.2 for i in range(45))]
for a, b in zip(R, R[1:]):
    for j in range(len(outline)):
        bm.faces.new([a[j], a[(j + 1) % len(outline)], b[(j + 1) % len(outline)], b[j]])
bm.faces.new(R[0]), bm.faces.new(R[-1])
p.add(bm, "wood-x")
for i in range(97):
    p.add(box(0.007, 0.05, 1.02), "steel", at=at(i / 12 - 4, H + 0.34, 0))
for y in (-0.14, 0.82):
    for z in (-0.032, 0.032):
        p.add(lathe([(0.013, -4.03), (0.013, 4.03)], 8), "brass", turn=Matrix.Translation(at(0, H + y, z)) @ X)
p.done()

# ---- what hangs from a cord: a bead, the eye for a thread at 0, and a weight ----------

p = Part("heddle")
p.add(lathe([(0.0055, 0.04), (0.0055, 3.3)], 6), "yarn")
p.add(lathe([(0, 1.02), (0.018, 1.03), (0.024, 1.06), (0.018, 1.09), (0, 1.1)], 12), "tint")
p.add(ring(0.026, 0.0075, 18, 6), "steel", turn=Matrix.Diagonal((1, 1, 1.7, 1)) @ Y)
p.add(lathe([(0.0045, -0.75), (0.0045, -0.04)], 6), "yarn")
p.add(lathe(turned(("line", 0, -1.62), ("line", 0.012, -1.6), ("line", 0.019, -1.5), ("line", 0.019, -0.85), ("bead", 0.015, -0.85, -0.8, 0.012), ("line", 0.006, -0.76)), 12), "steel")
p.done()

# ---- a shuttle, along x, 1.1 long -------------------------------------------------------


def hull(half, wide, tall, n=40, sides=20, lift=0.045):
    bm, R = bmesh.new(), []
    for i in range(n + 1):
        t = -cos(pi * i / n)
        k = max(0.0, 1 - abs(t) ** 2.4) ** 0.62
        ring_ = []
        for j in range(sides):
            a = j / sides * tau
            c, q = cos(a), sin(a)
            sq = lambda v: (abs(v) ** 0.7) * (1 if v > 0 else -1)
            ring_.append(bm.verts.new((t * half, sq(c) * (wide * k + 0.004), sq(q) * (tall * k + 0.004) + lift * abs(t) ** 3)))
        R.append(ring_)
    for a, b in zip(R, R[1:]):
        for j in range(sides):
            bm.faces.new([a[j], a[(j + 1) % sides], b[(j + 1) % sides], b[j]])
    bm.faces.new(R[0]), bm.faces.new(R[-1])
    return bm


p = Part("shuttle")
p.add(hull(0.55, 0.092, 0.07), "wood-x", smooth=50)
body = p.pieces[-1]
cut = Part("cut").add(hull(0.3, 0.062, 0.09, 24, 20, 0), "dark", at=(0, 0, 0.05)).done()
m = body.modifiers.new("c", "BOOLEAN")
m.object, m.operation, m.solver = cut, "DIFFERENCE", "EXACT"
bpy.context.view_layer.objects.active = body
bpy.ops.object.modifier_apply(modifier="c")
bpy.data.objects.remove(cut)
for s in (-1, 1):
    p.add(lathe([(0.03, 0.47), (0.028, 0.5), (0.018, 0.56), (0.006, 0.61), (0, 0.615)], 20), "steel", turn=Matrix.Translation((0, 0, 0.034)) @ Matrix.Scale(s, 4, (1, 0, 0)) @ X)
    p.add(ring(0.034, 0.007, 28, 8), "brass", turn=Matrix.Translation((s * 0.468, 0, 0.03)) @ X)
    p.add(lathe([(0.012, 0), (0.012, 0.006), (0, 0.01)], 12), "brass", at=(s * 0.37, 0, 0.076))
p.add(ring(0.018, 0.005, 20, 8), "brass", turn=Matrix.Translation((0.2, -0.087, 0.02)) @ Y)
p.add(lathe([(0.009, -0.27), (0.009, 0.27)], 12), "steel", turn=Matrix.Translation((0, 0, 0.035)) @ X)
wound = [(0.012, -0.21)] + [(0.045 * min(1, (i + 1) / 5, (31 - i) / 8) + 0.004 * (i % 2) + 0.004, -0.2 + 0.4 * i / 30) for i in range(31)] + [(0.012, 0.21)]
p.add(lathe(wound, 24), "tint", turn=Matrix.Translation((0, 0, 0.038)) @ X)
p.done()

# ---- a spool, along x: its reel, and the thread on it with a radius of 1 -----------------

p = Part("spool")
p.add(lathe([(0.055, -0.16), (0.055, 0.16)], 24), "wood-x", turn=X)
for s in (-1, 1):
    p.add(lathe(turned(("line", 0.05, 0.13), ("line", 0.165, 0.135), ("bead", 0.165, 0.135, 0.165, 0.012), ("cove", 0.155, 0.075, 0.168, 0.2), ("bead", 0.07, 0.2, 0.225, 0.012), ("line", 0.05, 0.226)), 48), "wood-x", turn=Matrix.Scale(s, 4, (1, 0, 0)) @ X)
    for i in range(6):
        a = i / 6 * tau
        p.add(lathe([(0.01, 0), (0.01, 0.006), (0, 0.009)], 8), "brass", turn=Matrix.Translation((s * 0.168, 0.13 * cos(a), 0.13 * sin(a))) @ Matrix.Scale(s, 4, (1, 0, 0)) @ X)
p.done()
p = Part("pack")
p.add(lathe([(0.2, -0.13)] + [(0.95 + 0.05 * cos(pi * i), -0.128 + 0.256 * i / 28) for i in range(29)] + [(0.2, 0.13)], 40), "tint", turn=X)
p.done()

wheel("wheel60", 60, 0.6, 0.06, 6, 0.17)
wheel("wheel30", 30, 0.3, 0.05, 5, 0.09)
wheel("wheel20", 20, 0.2, 0.05, 4, 0.065)

# ---- charms, about 1 in radius ----------------------------------------------------------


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


p = Part("charm-ball")
bm = bmesh.new()
bmesh.ops.create_uvsphere(bm, u_segments=48, v_segments=32, radius=0.72)
p.add(bm, "tint")
for z in (-0.42, 0, 0.42):
    p.add(ring((0.72**2 - z * z) ** 0.5, 0.035, 64, 8), "brass", at=(0, 0, z))
for s in (-1, 1):
    p.add(lathe(turned(("line", 0.24, 0.66), ("bead", 0.24, 0.66, 0.74, 0.04), ("cove", 0.2, 0.06, 0.74, 0.88), ("bead", 0.05, 0.88, 1.0, 0.05), ("line", 0, 1.0)), 28), "brass", turn=Matrix.Scale(s, 4, (0, 0, 1)))
p.done()

p = Part("charm-ring")
p.add(lathe([(0.7, -0.13), (0.86, -0.13), (0.92, -0.06), (0.92, 0.06), (0.86, 0.13), (0.7, 0.13), (0.7, -0.13)], 96), "tint", smooth=30)
for z in (-0.13, 0.13):
    p.add(ring(0.78, 0.035, 96, 8), "brass", at=(0, 0, z))
for i in range(12):
    a = i / 12 * tau
    p.add(lathe([(0.055, 0.9), (0.055, 0.94), (0.03, 0.97), (0, 0.98)], 14), "brass", turn=Matrix.Rotation(a, 4, "Z") @ X)
p.done()

p = Part("charm-rings")
for r, tilt in ((0.98, 0), (0.74, 0.5), (0.5, 1.0)):
    m = Matrix.Rotation(tilt, 4, "X")
    p.add(ring(r, 0.05, 80, 10, 1.5), "tint", turn=m)
    for s in (-1, 1):
        p.add(lathe([(0.03, r - 0.2), (0.03, r + 0.05), (0.06, r + 0.07), (0.05, r + 0.11), (0, r + 0.13)], 14), "brass", turn=m @ Matrix.Scale(s, 4, (1, 0, 0)) @ X)
bm = bmesh.new()
bmesh.ops.create_icosphere(bm, subdivisions=1, radius=0.2)
p.add(bm, "tint", smooth=1)
p.done()

wheel("charm-gear", 14, 0.82, 0.2, 3, 0.26)
o = bpy.data.objects["charm-gear"]
o.data.materials[[m.name for m in o.data.materials].index("brass")] = mat("tint")

p = Part("charm-shard").add(gem(8, 0.72, 0.36, 0.42, -0.95), "tint", smooth=1)
claws(p, 4, 0.76, -0.98, 0.22)
p.done()

p = Part("charm-rough")  # a cluster of crystals on a plate
for i in range(13):
    a, far = i * 2.4, (i / 13) ** 0.5
    m = Matrix.Rotation(a, 4, "Z") @ Matrix.Rotation(far * 0.95, 4, "Y")
    h, r = 1.15 - 0.55 * far, 0.17 - 0.04 * far
    p.add(lathe([(r * 0.8, -0.1), (r, h * 0.7), (0, h)], 6), "tint", turn=Matrix.Translation((0, 0, -0.4)) @ m, smooth=1)
p.add(lathe(turned(("line", 0, -0.62), ("line", 0.4, -0.6), ("bead", 0.42, -0.58, -0.48, 0.05), ("cove", 0.42, 0.25, -0.48, -0.36)), 40), "brass")
p.done()

for name, s in (("charm-up", 1), ("charm-down", -1)):  # a spire with turning edges
    p = Part(name)
    twist = lambda a, i: 1 - 0.2 * (0.5 + 0.5 * cos(5 * a - i * 0.28))
    p.add(lathe([(0.52 * (1 - t / 24) ** 0.85 + 0.01, -0.45 + 1.5 * t / 24) for t in range(25)], 80, twist), "tint", turn=Matrix.Scale(s, 4, (0, 0, 1)), smooth=50)
    p.add(lathe(turned(("line", 0, -0.8), ("bead", 0.12, -0.8, -0.68, 0.08), ("cove", 0.2, 0.5, -0.66, -0.52), ("bead", 0.52, -0.52, -0.42, 0.06), ("line", 0.4, -0.4)), 40), "brass", turn=Matrix.Scale(s, 4, (0, 0, 1)))
    p.done()

# ---- shade in corners, and the file ----------------------------------------------------

sc = bpy.context.scene
sc.render.engine = "CYCLES"
sc.cycles.samples = 32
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
