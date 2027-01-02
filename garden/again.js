// The same sound again. From the second time that a source makes a sound, that sound has a
// water lily of its own in the water near the plant, which opens each time that it comes back.
//
// Which sounds are the same comes from BirdNET's 4th stage (oversample-ipc/src/salient.rs):
// 16 values for each start, which stay much the same when the sound comes louder, softer or
// a little changed. They also say in which direction from the plant the lily is, so a sound
// has much the same place whenever it is heard, and two sounds that take turns are two lilies
// that open in turn.
//
// A petal is as long as its frequency is loud in that sound, low ones at the front, then
// round. So each sound has a shape, and the longest petal has the marks of its frequency. There
// is an anther for each time it was heard in the last 9 s. The lily opens as far as what is
// heard now is like its sound.
import {KEYS, TAU, clamp} from './kit.js'
import {aim} from './players.js'
import {Color} from './three-0.188.min.js'

// Starts nearer together than this are one sound, and one is remembered for so long.
const APART_S = .25, HELD_S = 9
// From so alike on two starts are the same sound (5% of those of other recordings are too).
const SAME = .86
// Lilies of a source.
const MOST = 5
const leaf = new Color('#4f7f3a')
const KINDS = ['tone', 'stack', 'pulses', 'noise'], frame = () => ({o: [0, 0, 0], X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1]})

const like = (a, b) => { let ab = 0, aa = 1e-9, bb = 1e-9; for (let i = 0; i < a.length; i++) { ab += a[i] * b[i]; aa += a[i] * a[i]; bb += b[i] * b[i] } return ab / Math.sqrt(aa * bb) }

// Where a sound's lily is: its direction from the plant, never right behind it, and how far
// out, 0 to 1. Sounds that are alike are near each other. The first values say more of the
// recording than of the sound, so the others are used.
function placeOf(v) {
  const long = Math.hypot(...v) || 1, on = (...of) => of.reduce((s, i, k) => s + (k % 2 ? -1 : 1) * v[i], 0) / long, there = x => Math.abs(x - 2 * Math.round(x / 2))
  return {a: Math.PI / 2 + (2 * there(2.2 * on(3, 5, 7, 9)) - 1) * 2.2, far: there(2.2 * on(4, 6, 8, 10))}
}

// The place of these starts of one sound at `s`: that of their mean, which moves slowly while
// they change.
function place(of, s) {
  const v = new Float32Array(of[0].alike.length)
  for (const e of of) { const w = clamp(.1 + (s - e.t) / .8) * clamp((HELD_S - s + e.t) / 2); for (let i = 0; i < v.length; i++) v[i] += w * e.alike[i] }
  return placeOf(v)
}

// Start `e` of source `b` has its values now: which of the sounds before it is it?
export function again(b, e) {
  let best = null, top = SAME
  for (const q of b.events) {
    if (!q.sound || q === e || Math.abs(e.t - q.t) < APART_S || Math.abs(e.t - q.t) > HELD_S) continue
    const v = like(q.alike, e.alike)
    if (v > top) { top = v; best = q }
  }
  const same = best?.sound
  if (!same) b.sounds.push(e.sound = {of: [e]})
  else { e.sound = same; same.of.push(e); same.of.sort((p, q) => p.t - q.t) }
}

// Which time it is that the sound of `e` is heard, of those that are remembered.
export const nth = e => e.sound ? e.sound.of.filter(q => q.t <= e.t && e.t - q.t < HELD_S).length : 0

// The lilies of source `b` at `s`. `P`: the plants, for their way to place a part.
export function lilies(P, b, s) {
  const {e: scene} = P, {kit} = scene, F = P.lily ||= frame(), D = P.disc ||= frame(), white = P.white ||= new Color('#fff6ea'), parts = Math.round(b.count / b.fold / 2) + 1, list = []
  for (const q of b.sounds) {
    const of = q.of.filter(e => e.t <= s && s - e.t < HELD_S)
    // How many, without a step when one is forgotten.
    if (of.length > 1) list.push([of, of.reduce((n, e) => n + clamp((s - e.t) / .3) * clamp((HELD_S - s + e.t) / 2), 0), clamp((HELD_S - s + of.at(-2).t) / 2.5)])
  }
  list.sort((p, q) => q[1] * q[2] - p[1] * p[2])
  const left = list[MOST] ? list[MOST][1] * list[MOST][2] : -1
  for (const [of, n, there] of list.slice(0, MOST)) {
    const fade = there * clamp((n * there - left) / .5)
    if (fade < .01) continue
    // The last one says what the sound is like now.
    const last = of.at(-1), {L} = last, age = s - last.t, grown = 1 - Math.exp(-(s - of[1].t) * 12), kind = KINDS[last.main]
    let top = .05, ab = 0, aa = 1e-6, bb = 1e-6, high = 0
    for (let j = 0; j < parts; j++) { const now = b.live[j]; if (L[j] > top) { top = L[j]; high = j } ab += now * L[j]; aa += now * now; bb += L[j] * L[j] }
    const open = Math.max(clamp((ab / Math.sqrt(aa * bb) - .6) / .3) * clamp(ab / bb), Math.exp(-age * 5)), at = place(of, s), size = b.size * (.34 + .42 * clamp((n - 1) / 7) ** .7) * grown * fade ** .5, r = b.size * (1.25 + .55 * at.far)
    F.o[0] = b.x + Math.cos(at.a) * r; F.o[2] = b.z + Math.sin(at.a) * r * .9; F.o[1] = .03 + scene.swell(F.o[0], F.o[2])
    aim(F, 0, 1, .3)
    const c = P.leafy(b, .3 * open).lerp(leaf, .75)
    kit.pad.raw(F.X[0] * size, F.X[1] * size, F.X[2] * size, 0, size * .5, 0, F.Z[0] * size, 0, F.Z[2] * size, F.o[0], F.o[1] - .02, F.o[2], c.r, c.g, c.b, .03)
    // Two circles of petals, the inner one between those of the outer one.
    for (const inner of [0, 1]) for (let j = 0; j < parts; j++) {
      const v = L[j] / top, p = b.part[j], on = clamp(b.live[j] / top) * open, long = size * (.42 + .58 * v) * (inner ? .68 : 1), c = scene.tint(b, .3 + .6 * p, .25 + .4 * v * open).lerp(white, inner ? .55 : .35)
      P.put(kit['petal_' + kind], F, Math.PI / 2 + (j + inner / 2) / parts * TAU, (inner ? .12 : .3) + (inner ? .7 : 1) * open * (.65 + .35 * v), size * .05, size * .04 * inner, long, long * .62, size * .6, c, .05 + .6 * on * v, !inner && j === high ? scene.mark(p * (KEYS - 1), 1) : 0)
    }
    of.slice(-9).forEach((e, i) => {
      const w = i * 2.39996, d = size * .075 * Math.sqrt(i), hit = Math.exp(-(s - e.t) * 5), g = size * .075 * (1 + .6 * hit)
      P.at(F, Math.cos(w) * d, size * .2, Math.sin(w) * d, D.o)
      P.stand(kit.cap, D, 0, 0, 0, g, g, scene.accent(b, e.place, .4 + .4 * hit), .15 + .9 * hit)
    })
  }
}
