// Shapes for the drawings of recorders and microphones: outlines, slabs with
// rounded edges, turned parts, bent tubes, lettering. js/device-models.js puts
// them together into devices, and js/device-view.js draws them. How they are
// made and checked is in research/device-drawings/README.md.
//
// Lengths are millimetres. x is to the right, y is up, z is towards the viewer,
// so a device's front face looks along +z. Angles are degrees.
(function () {
  const RAD = Math.PI / 180;
  const sub = (a, b) => [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
  const cross = (a, b) => [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
  const len = (a) => Math.hypot(a[0], a[1], a[2]);
  const unit = (a) => { const l = len(a) || 1; return [a[0] / l, a[1] / l, a[2] / l]; };

  // ---- Outlines: closed lists of [x, y], anticlockwise ----

  // Rounds each corner [x, y, r] of a polygon. Corners without r stay sharp.
  function poly(corners, r = 0) {
    const n = corners.length, out = [];
    for (let i = 0; i < n; i++) {
      const A = corners[(i + n - 1) % n], B = corners[i], C = corners[(i + 1) % n];
      const rr = B[2] ?? r;
      const la = Math.hypot(A[0] - B[0], A[1] - B[1]), lc = Math.hypot(C[0] - B[0], C[1] - B[1]);
      const ua = [(A[0] - B[0]) / la, (A[1] - B[1]) / la], uc = [(C[0] - B[0]) / lc, (C[1] - B[1]) / lc];
      const angle = Math.acos(Math.max(-1, Math.min(1, ua[0] * uc[0] + ua[1] * uc[1])));
      if (!(rr > 0) || angle > Math.PI - 0.02) { out.push([B[0], B[1]]); continue; }
      const t = Math.min(rr / Math.tan(angle / 2), la * 0.499, lc * 0.499);
      const real = t * Math.tan(angle / 2);
      const mid = [ua[0] + uc[0], ua[1] + uc[1]], ml = Math.hypot(mid[0], mid[1]);
      const cd = real / Math.sin(angle / 2);
      const cx = B[0] + (mid[0] / ml) * cd, cy = B[1] + (mid[1] / ml) * cd;
      const a0 = Math.atan2(B[1] + ua[1] * t - cy, B[0] + ua[0] * t - cx);
      let da = Math.atan2(B[1] + uc[1] * t - cy, B[0] + uc[0] * t - cx) - a0;
      while (da > Math.PI) da -= 2 * Math.PI;
      while (da < -Math.PI) da += 2 * Math.PI;
      const steps = Math.max(2, Math.ceil(Math.abs(da) / (18 * RAD)));
      for (let s = 0; s <= steps; s++) {
        const a = a0 + (da * s) / steps;
        out.push([cx + real * Math.cos(a), cy + real * Math.sin(a)]);
      }
    }
    return tidy(out);
  }
  function area(o) {
    let s = 0;
    for (let i = 0, j = o.length - 1; i < o.length; j = i++) s += (o[j][0] - o[i][0]) * (o[j][1] + o[i][1]);
    return s / 2;
  }
  // Drops repeated points and makes the outline anticlockwise.
  function tidy(o) {
    const out = o.filter((p, i) => { const q = o[(i + o.length - 1) % o.length]; return Math.hypot(p[0] - q[0], p[1] - q[1]) > 1e-4; });
    return area(out) < 0 ? out.reverse() : out;
  }
  // r is one radius, or [top left, top right, bottom right, bottom left].
  function rect(w, h, r = 0, x = 0, y = 0) {
    const [a, b, c, d] = Array.isArray(r) ? r : [r, r, r, r];
    return poly([[x - w / 2, y + h / 2, a], [x + w / 2, y + h / 2, b], [x + w / 2, y - h / 2, c], [x - w / 2, y - h / 2, d]]);
  }
  function circle(r, x = 0, y = 0, n = Math.max(10, Math.min(48, Math.round(10 + r * 2)))) {
    return Array.from({ length: n }, (_, i) => [x + r * Math.cos((2 * Math.PI * i) / n), y + r * Math.sin((2 * Math.PI * i) / n)]);
  }
  // Part of a ring, for button pads: from angle a to b, radii r0 to r1.
  function sector(r0, r1, a, b, x = 0, y = 0) {
    const n = Math.max(3, Math.ceil(Math.abs(b - a) / 10)), out = [];
    for (let i = 0; i <= n; i++) { const t = (a + ((b - a) * i) / n) * RAD; out.push([x + r1 * Math.cos(t), y + r1 * Math.sin(t)]); }
    for (let i = n; i >= 0; i--) { const t = (a + ((b - a) * i) / n) * RAD; out.push([x + r0 * Math.cos(t), y + r0 * Math.sin(t)]); }
    return tidy(out);
  }
  // The half with x >= 0, listed from the top down, mirrored to the left.
  const mirrored = (right, r = 0) => poly([...right.map((p) => [...p]), ...right.map((p) => [-p[0], ...p.slice(1)]).reverse()], r);
  const shift = (o, x, y) => o.map((p) => [p[0] + x, p[1] + y]);

  // Moves every point inwards by d, keeping the number of points.
  function inset(o, d) {
    const n = o.length;
    return o.map((p, i) => {
      const a = o[(i + n - 1) % n], b = o[(i + 1) % n];
      const e0 = [p[0] - a[0], p[1] - a[1]], e1 = [b[0] - p[0], b[1] - p[1]];
      const l0 = Math.hypot(...e0), l1 = Math.hypot(...e1);
      const n0 = [-e0[1] / l0, e0[0] / l0], n1 = [-e1[1] / l1, e1[0] / l1];
      const m = [n0[0] + n1[0], n0[1] + n1[1]], k = Math.max(0.5, (m[0] * m[0] + m[1] * m[1]) / 2);
      return [p[0] + (m[0] / k) * d, p[1] + (m[1] / k) * d];
    });
  }

  // ---- Solids ----

  class Mesh {
    constructor() { this.p = []; this.uv = []; this.t = []; }
    vert(x, y, z, u = x, v = y) { this.p.push([x, y, z]); this.uv.push([u, v]); return this.p.length - 1; }
    tri(a, b, c) { this.t.push([a, b, c]); }
    map(f) { this.p = this.p.map((q) => f(q)); return this; }
    at(x = 0, y = 0, z = 0) { return this.map((q) => [q[0] + x, q[1] + y, q[2] + z]); }
    scale(x, y = x, z = x) {
      this.map((q) => [q[0] * x, q[1] * y, q[2] * z]);
      if (x * y * z < 0) this.t = this.t.map(([a, b, c]) => [a, c, b]);
      return this;
    }
    rx(d) { const c = Math.cos(d * RAD), s = Math.sin(d * RAD); return this.map(([x, y, z]) => [x, y * c - z * s, y * s + z * c]); }
    ry(d) { const c = Math.cos(d * RAD), s = Math.sin(d * RAD); return this.map(([x, y, z]) => [x * c + z * s, y, z * c - x * s]); }
    rz(d) { const c = Math.cos(d * RAD), s = Math.sin(d * RAD); return this.map(([x, y, z]) => [x * c - y * s, x * s + y * c, z]); }
    copy() { const m = new Mesh(); m.p = this.p.map((q) => [...q]); m.uv = this.uv; m.t = this.t.map((q) => [...q]); return m; }
    with(o) {
      const k = this.p.length;
      this.p.push(...o.p.map((q) => [...q])); this.uv.push(...o.uv);
      for (const [a, b, c] of o.t) this.t.push([a + k, b + k, c + k]);
      return this;
    }
  }

  // Fills an outline (with holes) at height z, facing +z, or -z if `back`.
  function cap(m, rings, z, back) {
    const flat = [], holes = [], ids = [];
    rings.forEach((ring, i) => {
      if (i) holes.push(flat.length / 2);
      for (const [x, y] of ring) { flat.push(x, y); ids.push(m.vert(x, y, z)); }
    });
    const t = window.earcut.default(flat, holes);
    for (let i = 0; i < t.length; i += 3) {
      const [a, b, c] = [t[i], t[i + 1], t[i + 2]];
      const s = (flat[2 * b] - flat[2 * a]) * (flat[2 * c + 1] - flat[2 * a + 1]) - (flat[2 * c] - flat[2 * a]) * (flat[2 * b + 1] - flat[2 * a + 1]);
      if (s > 0 !== !!back) m.tri(ids[a], ids[b], ids[c]); else m.tri(ids[a], ids[c], ids[b]);
    }
  }
  function wall(m, lower, z0, upper, z1, flip) {
    const n = lower.length, a = [], b = [];
    let u = 0;
    for (let i = 0; i <= n; i++) {
      const p = lower[i % n], q = upper[i % n];
      if (i) u += Math.hypot(p[0] - lower[i - 1][0], p[1] - lower[i - 1][1]);
      a.push(m.vert(p[0], p[1], z0, u, z0)); b.push(m.vert(q[0], q[1], z1, u, z1));
    }
    for (let i = 0; i < n; i++) {
      if (flip) { m.tri(a[i], b[i], a[i + 1]); m.tri(a[i + 1], b[i], b[i + 1]); }
      else { m.tri(a[i], a[i + 1], b[i]); m.tri(a[i + 1], b[i + 1], b[i]); }
    }
  }
  // An outline given a thickness, centred on z = 0. `edge` rounds the front
  // and back edges: a radius, [inset, height], or { f, b } for front and back.
  // `flat` cuts the edges at an angle instead of rounding them.
  function slab(outline, depth, edge = 0, { holes = [], flat = false } = {}) {
    const m = new Mesh(), o = tidy(outline);
    const both = edge && typeof edge === "object" && !Array.isArray(edge) ? edge : { f: edge, b: edge };
    const pair = (e) => (Array.isArray(e) ? e : [e || 0, e || 0]);
    const [fi, fh] = pair(both.f), [bi, bh] = pair(both.b);
    const rings = [];
    const steps = (i) => (i === 0 ? 0 : flat ? 1 : 4);
    const nb = steps(bi), nf = steps(fi);
    for (let s = 0; s < nb; s++) {
      const a = (s / nb) * 90 * RAD;
      rings.push([flat ? bi : bi * (1 - Math.sin(a)), flat ? 0 : bh * (1 - Math.cos(a))]);
    }
    const zs = rings.map(([i, h]) => [i, -depth / 2 + h]);
    zs.push([0, -depth / 2 + bh]);
    zs.push([0, depth / 2 - fh]);
    for (let s = 1; s <= nf; s++) {
      const a = (s / nf) * 90 * RAD;
      zs.push([flat ? fi : fi * (1 - Math.cos(a)), flat ? depth / 2 : depth / 2 - fh * (1 - Math.sin(a))]);
    }
    const loops = zs.map(([i, z]) => [i ? inset(o, i) : o, z]);
    for (let i = 1; i < loops.length; i++) if (loops[i][1] - loops[i - 1][1] > 1e-6 || loops[i][0] !== loops[i - 1][0]) wall(m, loops[i - 1][0], loops[i - 1][1], loops[i][0], loops[i][1]);
    const hs = holes.map((h) => tidy(h));
    cap(m, [loops[0][0], ...hs], -depth / 2, true);
    cap(m, [loops[loops.length - 1][0], ...hs], depth / 2, false);
    for (const h of hs) wall(m, h, -depth / 2, h, depth / 2, true);
    return m;
  }
  const box = (w, h, d, r = 0.6, edge = Math.min(r, 0.6)) => slab(rect(w, h, r), d, edge);

  // A profile [[radius, y], ...] from the bottom up, turned around the y axis.
  // One that ends at the height it began is a ring with a hole.
  function lathe(profile, n) {
    const m = new Mesh(), big = Math.max(...profile.map((p) => p[0]));
    n = n || Math.max(14, Math.min(56, Math.round(14 + big * 2)));
    const prof = [...profile], [first, last] = [prof[0], prof[prof.length - 1]];
    if (first[1] === last[1]) { if (first[0] !== last[0]) prof.push(first); }
    else {
      if (first[0] > 1e-6) prof.unshift([0, first[1]]);
      if (last[0] > 1e-6) prof.push([0, last[1]]);
    }
    const rows = prof.map(([r, y]) => Array.from({ length: n + 1 }, (_, i) => {
      const a = (2 * Math.PI * i) / n;
      return m.vert(r * Math.sin(a), y, r * Math.cos(a), a * big, y);
    }));
    for (let j = 1; j < rows.length; j++) for (let i = 0; i < n; i++) {
      const [a, b, c, d] = [rows[j - 1][i], rows[j - 1][i + 1], rows[j][i], rows[j][i + 1]];
      if (prof[j - 1][0] > 1e-6) m.tri(a, b, c);
      if (prof[j][0] > 1e-6) m.tri(b, d, c);
    }
    return m;
  }
  // A cylinder standing on y, centred, with edges rounded by e.
  const cyl = (r, h, e = Math.min(0.4, r / 4), n) => lathe(e ? [[r - e, -h / 2], [r - e * 0.3, -h / 2 + e * 0.3], [r, -h / 2 + e], [r, h / 2 - e], [r - e * 0.3, h / 2 - e * 0.3], [r - e, h / 2]] : [[r, -h / 2], [r, h / 2]], n);
  // The same, lying along z: a knob or button on the front face, base at z = 0.
  const knob = (r, h, e, n) => cyl(r, h, e, n).rx(90).at(0, 0, h / 2);
  // A knob whose edge has n grooves.
  function gripKnob(r, h, n = 24, depth = r * 0.06, e = 0.5) {
    const o = [];
    for (let i = 0; i < n; i++) for (const [f, k] of [[0, 0], [0.3, 0], [0.5, 1], [0.8, 1]]) {
      const a = ((i + f) / n) * 2 * Math.PI;
      o.push([(r - k * depth) * Math.cos(a), (r - k * depth) * Math.sin(a)]);
    }
    return slab(o, h, { f: e, b: 0 }).at(0, 0, h / 2);
  }
  const ball = (r, n) => lathe(Array.from({ length: 13 }, (_, i) => [r * Math.sin((i / 12) * Math.PI), -r * Math.cos((i / 12) * Math.PI)]), n);

  // A round bar through points [x, y, z, r], bent with radius r at each.
  function tube(points, radius, { closed = false, n = 12, caps = true } = {}) {
    const P = [];
    points.forEach((B, i) => {
      const last = points.length - 1;
      const A = points[i - 1] || (closed ? points[last] : null), C = points[i + 1] || (closed ? points[0] : null);
      const r = B[3] || 0;
      if (!A || !C || !r) { P.push(B.slice(0, 3)); return; }
      const la = len(sub(A, B)), lc = len(sub(C, B)), ua = unit(sub(A, B)), uc = unit(sub(C, B));
      const angle = Math.acos(Math.max(-1, Math.min(1, ua[0] * uc[0] + ua[1] * uc[1] + ua[2] * uc[2])));
      if (angle > Math.PI - 0.02) { P.push(B.slice(0, 3)); return; }
      const t = Math.min(r / Math.tan(angle / 2), la * 0.499, lc * 0.499), real = t * Math.tan(angle / 2);
      const mid = unit([ua[0] + uc[0], ua[1] + uc[1], ua[2] + uc[2]]), cd = real / Math.sin(angle / 2);
      const c = B.slice(0, 3).map((v, k) => v + mid[k] * cd);
      const s0 = unit(sub(B.slice(0, 3).map((v, k) => v + ua[k] * t), c)), s1 = unit(sub(B.slice(0, 3).map((v, k) => v + uc[k] * t), c));
      const total = Math.PI - angle, steps = Math.max(2, Math.ceil(total / (12 * RAD)));
      for (let s = 0; s <= steps; s++) {
        const a = (total * s) / steps, w0 = Math.sin(total - a) / Math.sin(total), w1 = Math.sin(a) / Math.sin(total);
        P.push(c.map((v, k) => v + real * (s0[k] * w0 + s1[k] * w1)));
      }
    });
    const m = new Mesh(), N = P.length, rings = [];
    let normal = null, v = 0;
    for (let i = 0; i < N; i++) {
      const prev = P[i - 1] || (closed ? P[N - 1] : P[i]), next = P[i + 1] || (closed ? P[0] : P[i]);
      const d = unit(sub(next, prev));
      if (!normal) normal = unit(cross(d, Math.abs(d[1]) < 0.9 ? [0, 1, 0] : [1, 0, 0]));
      const k = normal[0] * d[0] + normal[1] * d[1] + normal[2] * d[2];
      normal = unit([normal[0] - k * d[0], normal[1] - k * d[1], normal[2] - k * d[2]]);
      const bi = cross(d, normal);
      if (i) v += len(sub(P[i], P[i - 1]));
      const rad = typeof radius === "function" ? radius(i / (N - 1)) : radius;
      rings.push(Array.from({ length: n + 1 }, (_, j) => {
        const a = (2 * Math.PI * j) / n, c = Math.cos(a) * rad, s = Math.sin(a) * rad;
        return m.vert(P[i][0] + normal[0] * c + bi[0] * s, P[i][1] + normal[1] * c + bi[1] * s, P[i][2] + normal[2] * c + bi[2] * s, a * rad, v);
      }));
    }
    for (let i = 1; i < rings.length + (closed ? 1 : 0); i++) {
      const a = rings[i - 1], b = rings[i % rings.length];
      for (let j = 0; j < n; j++) { m.tri(a[j], a[j + 1], b[j]); m.tri(a[j + 1], b[j + 1], b[j]); }
    }
    if (!closed && caps) [[0, true], [N - 1, false]].forEach(([i, back]) => {
      const c = m.vert(...P[i]);
      for (let j = 0; j < n; j++) back ? m.tri(c, rings[i][j + 1], rings[i][j]) : m.tri(c, rings[i][j], rings[i][j + 1]);
    });
    return m;
  }

  // ---- Lettering ----

  // Stand-ins for lettering: "bars", "blocks" or "squiggle".
  function mimic(style, str, size, { wide, align, slant }) {
    const m = new Mesh(), W = (c) => (/[iljtfI1.:,!']/.test(c) ? 0.42 : /[mwMW]/.test(c) ? 1.08 : /[A-Z0-9]/.test(c) ? 0.86 : 0.74) * size * wide;
    const low = 0.72, put = (o) => cap(m, [tidy(o.map(([x, y]) => [x + y * slant, y]))], 0, false);
    let x = 0;
    for (const word of str.split(/( +)/)) {
      if (!word) continue;
      if (word[0] === " ") { x += size * 0.5 * wide; continue; }
      const start = x;
      if (style === "blocks") {
        for (const c of word) {
          const w = W(c), g = size * 0.14 * Math.min(wide, 1.3);
          const top = /[a-z]/.test(c) && !/[bdfhklti]/.test(c) ? low : 1, down = /[gjpqy]/.test(c) ? -0.24 : 0;
          if (/[.:]/.test(c)) { put(rect(w - g, size * 0.2, 0, x + (w - g) / 2, size * (c === ":" ? 0.5 : 0.1))); }
          else put(rect(w - g, size * (top - down), 0, x + (w - g) / 2, size * (top + down) / 2));
          x += w;
        }
      } else if (style === "strokes") {
        // Made-up letters: stems and short bars, never a real letter on purpose.
        const t = size * 0.19, kinds = [
          [[0, 0, 0, 1], [1, 0.45, 1, 1], [0, 0.45, 1, 0.45]], [[0.5, 0, 0.5, 0.62], [0, 1, 1, 1]], [[0, 0, 1, 0], [0, 0, 0, 0.55], [1, 0.4, 1, 1]],
          [[0, 0.55, 0, 1], [0, 0.55, 1, 0.55], [1, 0, 1, 1]], [[0, 1, 1, 1], [1, 0.4, 1, 1], [0, 0, 0, 0.62]], [[0, 0, 1, 0], [0.5, 0.36, 0.5, 1]],
        ];
        for (const c of word) {
          const w = W(c) - size * 0.2, up = (/[a-z]/.test(c) && !/[bdfhklti]/.test(c) ? low : 1) * size, code = c.charCodeAt(0);
          if (/[.:]/.test(c)) put(rect(t, t, 0, x + w / 2, t / 2));
          else if (w < size * 0.34) put(rect(t, up, 0, x + w / 2, up / 2));
          else for (const [x0, y0, x1, y1] of kinds[(code * 7 + 3) % kinds.length]) {
            const ax = x + t / 2 + x0 * (w - t), bx = x + t / 2 + x1 * (w - t), ay = t / 2 + y0 * (up - t), by = t / 2 + y1 * (up - t);
            put(rect(Math.abs(bx - ax) + t, Math.abs(by - ay) + t, 0, (ax + bx) / 2, (ay + by) / 2));
          }
          x += W(c);
        }
      } else if (style === "shapes") {
        // The word's outline: tall where it has capitals and tall letters.
        const top = [], g = size * 0.14;
        for (const c of word) { const h = (/[a-z]/.test(c) && !/[bdfhklti]/.test(c) ? 0.62 : 0.86) * size; top.push([x, h], [x + W(c), h]); x += W(c); }
        top[top.length - 1][0] -= g;
        const o = [[start, size * 0.08], [x - g, size * 0.08], ...top.reverse()].filter((q, i, l) => { const a = l[(i + l.length - 1) % l.length], b = l[(i + 1) % l.length]; return Math.abs((q[0] - a[0]) * (b[1] - a[1]) - (q[1] - a[1]) * (b[0] - a[0])) > 1e-6; });
        put(poly(o.map((q) => [q[0], q[1], size * 0.12])));
      } else {
        for (const c of word) x += W(c);
        const caps = !/[a-z]/.test(word), h = size * (caps ? 0.9 : low), w = x - start - size * 0.14;
        if (style === "bars") {
          // One bar per word, with a break where a hyphen, dot or colon is.
          let at = start;
          for (const bit of word.split(/[-_.:]/)) { let n = 0; for (const c of bit) n += W(c); if (n) put(rect(n - size * 0.14, h * 0.8, h * 0.3, at + (n - size * 0.14) / 2, h / 2)); at += n + size * 0.42 * wide; }
        }
        else {
          // A pen stroke going up and down once per letter.
          const t = size * 0.13, steps = Math.max(2, Math.round(w / (size * 0.62 * wide))) * 2, P = [];
          for (let i = 0; i <= steps * 6; i++) { const u = i / (steps * 6), swing = (i / 6) * Math.PI; P.push([start + u * w, h / 2 - Math.cos(swing) * (h / 2 - t / 2) * (0.8 + 0.2 * Math.sin(i * 0.37))]); }
          const L = [], R = [];
          P.forEach((p, i) => { const a = P[Math.max(0, i - 1)], b = P[Math.min(P.length - 1, i + 1)], l = Math.hypot(b[0] - a[0], b[1] - a[1]) || 1, n = [(-(b[1] - a[1]) / l) * t, ((b[0] - a[0]) / l) * t]; L.push([p[0] + n[0], p[1] + n[1]]); R.push([p[0] - n[0], p[1] - n[1]]); });
          for (let i = 1; i < P.length; i++) put([R[i - 1], R[i], L[i], L[i - 1]]);
        }
      }
    }
    const width = x;
    return m.at(align === 0 ? -width / 2 : align < 0 ? 0 : -width, -size / 2, 0);
  }

  // Letters as flat shapes, `size` mm tall for a capital. `wide` stretches them.
  function text(str, size, { wide = 1, align = 0, track = 0, slant = 0 } = {}) {
    const F = window.oversampleDeviceFont, m = new Mesh(), k = size / F.capital;
    const style = window.oversampleLettering;
    if (style) return mimic(style, str, size, { wide, align, slant });
    let x = 0;
    for (const ch of str) {
      const g = F.glyphs[ch];
      if (!g) { x += F.space * k * wide; continue; }
      for (const shape of g.shapes) {
        cap(m, shape.map((ring) => {
          const pts = [];
          for (let i = 0; i < ring.length; i += 2) pts.push([x + (ring[i] + ring[i + 1] * slant) * k * wide, ring[i + 1] * k]);
          return pts;
        }), 0, false);
      }
      x += (g.width * k + track * size) * wide;
    }
    const width = x - track * size * wide;
    return m.at(align === 0 ? -width / 2 : align < 0 ? 0 : -width, -size / 2, 0);
  }
  // A flat shape lying on a face, facing +z.
  function sheet(outline, holes = []) {
    const m = new Mesh();
    cap(m, [tidy(outline), ...holes.map((h) => tidy(h))], 0, false);
    return m;
  }

  // ---- A device: parts with colours ----

  // Materials, numbered as in the shader in js/device-view.js.
  const MATERIALS = { plastic: 0, metal: 1, ink: 2, screen: 3, mesh: 4, foam: 5, glass: 6 };
  const rgb = (hex) => [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16) / 255);

  class Device {
    constructor() { this.parts = []; this.frames = []; this.nextId = 1; }
    // Everything added inside `body` is moved by `place`, a function of a mesh.
    in(place, body) { this.frames.push(place); body(); this.frames.pop(); return this; }
    // `same: true` draws no line between this part and the last one.
    add(mesh, colour, { mat = "plastic", same = false, crease = 40, ink = false } = {}) {
      const m = mesh.copy();
      for (let i = this.frames.length - 1; i >= 0; i--) this.frames[i](m);
      if (!same) this.nextId = (this.nextId % 250) + 1;
      this.parts.push({ mesh: m, colour: rgb(colour), mat: MATERIALS[mat], id: this.nextId, crease, ink });
      return this;
    }
    // Printing on a face: no lines around it.
    ink(mesh, colour, mat = "ink") { return this.add(mesh, colour, { mat, same: true, ink: true }); }
    label(str, size, x, y, z, colour, opts) { return this.ink(text(str, size, opts).at(x, y, z), colour); }

    // Triangles with normals: a corner is smooth where its faces meet at less
    // than `crease` degrees. Faces count by area, so a flat face stays flat
    // beside its rounded edge.
    bake() {
      const out = [];
      for (const part of this.parts) {
        const { mesh, colour, mat, crease } = part, id = part.ink ? -part.id : part.id, key = new Map();
        const faces = mesh.t.map(([a, b, c]) => cross(sub(mesh.p[b], mesh.p[a]), sub(mesh.p[c], mesh.p[a])));
        const at = mesh.p.map((q) => { const k = q.map((v) => Math.round(v * 200)).join(); if (!key.has(k)) key.set(k, []); return key.get(k); });
        mesh.t.forEach((t, f) => t.forEach((v) => at[v].push(f)));
        const cosine = Math.cos(crease * RAD);
        mesh.t.forEach((t, f) => {
          const own = unit(faces[f]);
          if (len(faces[f]) < 1e-9) return;
          for (const v of t) {
            const s = [0, 0, 0];
            for (const g of at[v]) {
              const n = faces[g], l = len(n);
              if (l > 1e-9 && (n[0] * own[0] + n[1] * own[1] + n[2] * own[2]) / l > cosine) { s[0] += n[0]; s[1] += n[1]; s[2] += n[2]; }
            }
            out.push(...mesh.p[v], ...unit(s), ...colour, id, mat, ...mesh.uv[v]);
          }
        });
      }
      return new Float32Array(out);
    }
    // [least, greatest] x, y and z.
    bounds() {
      const lo = [1e9, 1e9, 1e9], hi = [-1e9, -1e9, -1e9];
      for (const { mesh } of this.parts) for (const q of mesh.p) for (let k = 0; k < 3; k++) { lo[k] = Math.min(lo[k], q[k]); hi[k] = Math.max(hi[k], q[k]); }
      return [lo, hi];
    }
  }

  window.oversampleDeviceKit = { poly, rect, circle, sector, mirrored, shift, inset, tidy, slab, box, lathe, cyl, knob, gripKnob, ball, tube, text, sheet, Mesh, Device };
})();
