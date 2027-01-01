// Which copies of the parts are a plant's own: to tilt it, and to find the plant that the pointer
// is on.
import {Vector3} from './three-0.188.min.js'

// So near to a part of a plant, in pixels of the page, the pointer is on it. Of several plants
// that is the one in front. Else it is the nearest within `NEAR`.
const ON = 8, NEAR = 22
const A = new Vector3(), B = new Vector3()

// Draws a plant, and keeps which copies of the parts are its own.
export function partsOf(b, kit, draw) {
  const all = Object.values(kit), from = all.map(k => k.n)
  draw()
  b.parts = all.map((k, i) => [k, from[i], k.n]).filter(([, a, z]) => z > a)
}

// Tilts a plant that is drawn round its foot: `k` to the right for each 1 of its height. The
// place where its ribbon comes out goes along.
export function tilt(b, k) {
  if (Math.abs(k) < 1e-3 || !b.parts.length) return
  for (const [kit, from, to] of b.parts) for (const {instanceMatrix: {array: m}} of kit.all) for (let i = from * 16; i < to * 16; i += 16) {
    for (const side of [0, 4, 8]) m[i + side] += k * m[i + side + 1]
    m[i + 12] += k * (m[i + 13] - b.foot)
  }
  if (b.head) b.head[0] += k * (b.head[1] - b.foot)
}

// The one of the sources `all` whose plant is at `x`, `y`, or nothing.
export function plantAt(all, x, y, {camera, box}) {
  const w = box.clientWidth, h = box.clientHeight, on = v => { v.project(camera); v.x = (v.x + 1) / 2 * w; v.y = (1 - v.y) / 2 * h; return v.z < 1 }
  // How far the pointer is from the line between two points.
  const far = () => { const u = B.x - A.x, v = B.y - A.y, k = Math.max(0, Math.min(1, ((x - A.x) * u + (y - A.y) * v) / (u * u + v * v + 1e-9))); return Math.hypot(x - A.x - u * k, y - A.y - v * k) }
  let best = null, least = NEAR, front = Infinity
  for (const b of all) {
    let d = Infinity
    for (const [k, from, to] of b.parts || []) {
      const m = k.all[0]?.instanceMatrix.array
      if (m) for (let i = from * 16; i < to * 16; i += 16) for (const side of [0, 4]) {
        A.set(m[i + 12], m[i + 13], m[i + 14]); B.set(m[i + side], m[i + side + 1], m[i + side + 2]).add(A)
        if (on(A) && on(B)) d = Math.min(d, far())
      }
    }
    const away = camera.position.distanceTo(A.set(b.x, 0, b.z))
    if (d < ON ? least > ON || away < front : front === Infinity && d < least) { best = b; least = d < ON ? ON : d; if (d < ON) front = away }
  }
  return best
}
