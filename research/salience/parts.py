"""What model_loom.py and model_hall.py share, for Blender: turned, bent and cut
shapes, and the export."""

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
    # A profile that ends where it began is a ring, and has no ends to close.
    for ring in () if points[0] == points[-1] else (rings[0], rings[-1]):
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


def save():
    """Works out the shade in corners, kept as a colour at each vertex, and writes
    the file."""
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
