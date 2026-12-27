// The first scene: what MilkDrop does with a picture, done with modelled parts.
//
// MilkDrop draws the wave of the sound, then draws the last picture again a little
// larger and turned, and so on, so that the past flows outwards. Here each source has a
// ring of parts that is the sound now, and 10 times a second the ring leaves a copy
// that flows outwards.
//
// - The dish in the middle has a key for each of 107 semitones: an octave is a groove,
//   low inside, and a note's name is a direction, as on a clock. Notes that sound
//   together are joined by bars, so a chord is a shape. At each start the shape flies
//   off with the ring's copies.
// - The ring: along it is frequency, mirrored. A part is as high as its frequency is
//   loud, and its form says what kind of sound is there (bead: tone, comb: harmonics,
//   stud: pulses, splinters: noise). The ring bends with the wave itself, with more
//   bends for a higher sound.
// - The flow: it goes faster when it is loud and jumps at each low start. High starts
//   and a pitch that goes up or down turn it. BirdNET's 10 kinds of recording bend it
//   into 2 to 11 petals. How much echo there is says how long a copy lasts.
// - Copies of different sources join. A ring is where the product of the distances to
//   all sources has one value: near a source that is a circle round it, and further out
//   it is one line round all of them.
// - A machine is for features that belong together, and is there only while they are:
//   an iris for speech, wheels for beats and pulses, a rack for a sliding pitch.
//
// Everything is worked out from the sound before the moment shown, and a moment always
// has the same picture.
import * as T3 from './vendor/three-0.188.min.js'
import {Copies} from './bodies.js'
import {at, hold, nameUnder, since, swing} from './hall.js'
import {RATE, ROWS, clamp, lerp} from './loom.js'

const TAU = Math.PI * 2, KEYS = NOTES.keys, OUT = 15, LABELS = 192, STEPS = 64, FINE = 700
const STEP_S = .1, LIFE_S = 3.4, KINDS = ['tone', 'stack', 'pulses', 'noise']
// How high the 4 kinds usually are when that is the kind of the sound, as in bodies.js.
const USUAL = [.12, .75, .19, .3]
const V = (x = 0, y = 0, z = 0) => new T3.Vector3(x, y, z)
const M = () => new T3.Matrix4()
const pop = (age, over = .3) => 1 - Math.exp(-age * 45) - over * Math.exp(-age * 9) * Math.sin(age * 34)
const mirror = x => 1 - Math.abs(2 * (x - Math.floor(x)) - 1)

// ---- where the copies go ---------------------------------------------------------------

function places(n) {
  if (n < 2) return [[0, 0]]
  if (n === 2) return [[-4, 0], [4, 0]]
  const mid = n > 5 ? 1 : 0, m = n - mid
  return [...(mid ? [[0, .2]] : []), ...Array.from({length: m}, (_, i) => { const a = (i + .5) / m * TAU + Math.PI / 2; return [5.6 * Math.cos(a), 3.6 * Math.sin(a)] })]
}

// For each source and direction, the way from its ring outwards: across the lines on
// which the mean of log(distance) has one value.
// `W`: the weight of each, 1 in all. One that is seldom heard bends the lines little.
function flow(P, W) {
  const n = P.length, near = n < 2 ? 5 : Math.min(...P.flatMap((a, i) => P.slice(i + 1).map(b => Math.hypot(a[0] - b[0], a[1] - b[1]))))
  const rest = P.map((a, i) => P.reduce((m, b, j) => i === j ? m : m + W[j] * Math.log(Math.hypot(a[0] - b[0], a[1] - b[1])), 0))
  // All rings begin at one size. In the first part of the way each comes to the value
  // that all have, so that they meet.
  const r = P.map((_, i) => Math.min(2.1, near * .36) * (.6 + .4 * Math.min(1, W[i] * n))), first = rest.map((q, i) => q + W[i] * Math.log(r[i])), from = Math.max(...first), to = Math.log(OUT)
  const see = (x, z, o) => { let l = 0, gx = 0, gz = 0; for (let i = 0; i < n; i++) { const u = x - P[i][0], v = z - P[i][1], d = u * u + v * v + 1e-9, w = W[i]; l += w * .5 * Math.log(d); gx += w * u / d; gz += w * v / d } o[0] = l; o[1] = gx; o[2] = gz }
  const all = new Float32Array(n * LABELS * FINE * 2), o = [0, 0, 0], moved = new Float32Array(FINE)
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < LABELS; j++) {
      let x = P[i][0] + r[i] * Math.cos(j / LABELS * TAU), z = P[i][1] + r[i] * Math.sin(j / LABELS * TAU)
      for (let k = 0; k < FINE; k++) {
        const want = from + (to - from) * k / (FINE - 1) + (first[i] - from) * Math.max(0, 1 - k / FINE / .25) ** 2, x0 = x, z0 = z
        for (let q = 0; q < 3; q++) { see(x, z, o); const g = o[1] * o[1] + o[2] * o[2] + 1e-4, d = (want - o[0]) / g, m = Math.hypot(d * o[1], d * o[2]), c = m > .25 ? .25 / m : 1; x += d * o[1] * c; z += d * o[2] * c }
        const e = ((i * LABELS + j) * FINE + k) * 2
        all[e] = x; all[e + 1] = z
        if (k) moved[k] += Math.hypot(x - x0, z - z0)
      }
    }
  }
  // The steps are chosen so that the parts go the same way in each, on average.
  for (let k = 1; k < FINE; k++) moved[k] += moved[k - 1]
  const T = new Float32Array(n * LABELS * (STEPS + 1) * 2)
  for (let s = 0, k = 0; s <= STEPS; s++) {
    while (k < FINE - 1 && moved[k] < moved[FINE - 1] * s / STEPS) k++
    for (let q = 0; q < n * LABELS; q++) { T[(q * (STEPS + 1) + s) * 2] = all[(q * FINE + k) * 2]; T[(q * (STEPS + 1) + s) * 2 + 1] = all[(q * FINE + k) * 2 + 1] }
  }
  return {T, radius: r}
}

export class Echoes {
  constructor(loom) {
    this.loom = loom
    const S = this.scene = new T3.Scene()
    S.fog = new T3.Fog('#090a10', 24, 42)
    S.background = new T3.Color('#090a10')
    S.environment = loom.scene.environment
    S.environmentIntensity = .6
    const sun = new T3.DirectionalLight('#fff0e0', 2.2)
    sun.position.set(-8, 13, 3)
    sun.castShadow = true
    sun.shadow.mapSize.set(2048, 2048)
    Object.assign(sun.shadow.camera, {left: -11, right: 11, top: 11, bottom: -11, near: 1, far: 34})
    sun.shadow.bias = -.0005
    sun.shadow.normalBias = .02
    const back = new T3.DirectionalLight('#8fa8ff', 1.6)
    back.position.set(7, 4, -10)
    S.add(sun, sun.target, back)
    this.lights = Array.from({length: 4}, () => { const l = new T3.PointLight('#fff', 0, 12, 1.4); S.add(l); return l })
    this.tags = []
    const most = {tone: 4200, stack: 4200, pulses: 4200, noise: 4400, link: 5200, dish: 8, sleeve: 900, key: 900, cap: 900, petal: 1400, frame: 8, blade: 60, bristle: 200, wheel0: 4, wheel1: 4, wheel2: 4, crank: 4, rod: 4, rack: 4, runner: 4, carrier: 12}
    this.ready = new T3.GLTFLoader().loadAsync('echo.glb').then(g => { this.kit = Object.fromEntries(g.scene.children.map(o => [o.name, new Copies(S, o, most[o.name])])) })
  }

  async open(D, dyes) {
    await this.ready
    this.D = null
    const keys = new Uint8Array(await (await fetch(`clips/${D.clip.id}-notes.bin`)).arrayBuffer()), S = keys.length / KEYS
    const N = Math.max(1, D.sources.length), ids = FEATURES.features.map(f => f.id)
    this.f = id => { const i = ids.indexOf(id) * D.T; return s => { const x = clamp(s * D.fps - .5, 0, D.T - 1.001), k = Math.floor(x); return lerp(D.here[i + k], D.here[i + k + 1], x - k) / 255 } }
    this.v = id => { const i = ids.indexOf(id) * D.T; return s => { const x = clamp(s * D.fps - .5, 0, D.T - 1.001), k = Math.floor(x); return lerp(D.value[i + k], D.value[i + k + 1], x - k) } }
    // A recording without a source has one for all its sound.
    const list = D.sources.length ? D.sources : [{name: '', hits: D.starts.flat().sort((a, b) => a[0] - b[0]), quick: D.bands[0].map((_, i) => Math.max(...D.bands.map(b => b[i]))), here: new Uint8Array(D.T).fill(255), mine: D.level, place: new Uint8Array(D.T).fill(100), stand: new Uint8Array(D.T), tone: [], stack: [], pulses: [], noise: []}]
    // What is heard most is nearest to the middle.
    const share = list.map(q => .04 + q.quick.reduce((a, v, i) => a + v * (q.here[Math.min(D.T - 1, Math.floor(i / RATE * D.fps))] > 127), 0) / q.quick.length), sum = share.reduce((a, b) => a + b, 0), W = share.map(v => v / sum), P = places(N)
    for (const k of [0, 1]) { const mid = P.reduce((a, p, i) => a + p[k] * W[i], 0) * (N === 2 ? 1 : .6); P.forEach(p => p[k] -= mid) }
    const {T, radius} = flow(P, W)
    this.T = T
    const rows = Array.from({length: KEYS}, (_, k) => clamp(Math.round(Math.log(440 * 2 ** ((NOTES.low + k - 69) / 12) / 100) / Math.log(150) * (ROWS - 1)), 0, ROWS - 1))
    const count = N < 2 ? 96 : N < 4 ? 72 : 48, fold = N < 2 ? 4 : N < 4 ? 3 : 2, wide = N < 2 ? .34 : N < 4 ? .2 : .1
    const kinds = KINDS.map(k => [0, 1, 2, 3].map(b => this.f(k + b))), fresh = [0, 1, 2, 3].map(b => this.f('new' + b)), rings = Math.floor(D.clip.seconds / STEP_S) + 1
    this.all = list.map((s, i) => {
      // This source's part of each semitone. What no source has goes to all of them.
      const K = new Float32Array(KEYS * S)
      for (let t = 0; t < S; t++) {
        const m = Math.min(D.T - 1, Math.floor(t / RATE * D.fps)), there = s.here[m] / 255
        for (let k = 0; k < KEYS; k++) {
          const v = keys[k * S + t]
          if (!v) continue
          let all = 0
          for (const q of list) all += q.mine[rows[k] * D.T + m]
          K[k * S + t] = v / 255 * there * (all > 24 ? s.mine[rows[k] * D.T + m] / all : 1 / N)
        }
      }
      // It rises at once and falls in a tenth of a second.
      const fall = Math.exp(-1 / RATE / .1)
      for (let k = 0; k < KEYS; k++) for (let t = 1; t < S; t++) K[k * S + t] = Math.max(K[k * S + t], K[k * S + t - 1] * fall)
      const part = Array.from({length: count}, (_, j) => mirror(j / count * fold)), own = clamp(Math.floor(count / fold / 2), 1, KEYS)
      const loud = (j, t) => { const c = part[j] * (KEYS - 1), w = KEYS / own / 2 + .5; let m = 0; for (let k = Math.max(0, Math.ceil(c - w)); k <= Math.min(KEYS - 1, c + w); k++) m = Math.max(m, K[k * S + t]); return m }
      const band = part.map(p => { const f = 440 * 2 ** ((NOTES.low + p * (KEYS - 1) - 69) / 12); return f < 500 ? 0 : f < 2000 ? 1 : f < 6000 ? 2 : 3 })
      const kindAt = (j, sec) => { const m = Math.min(D.T - 1, Math.floor(sec * D.fps)); let b = 0, top = -1; for (let k = 0; k < 4; k++) { const v = (kinds[k][band[j]](sec) + (s[KINDS[k]][m] || 0) / 255) / USUAL[k]; if (v > top) { top = v; b = k } } return b }
      const L = new Float32Array(rings * count), kind = new Uint8Array(rings * count), start = new Int32Array(rings)
      for (let r = 0; r < rings; r++) {
        const t = Math.min(S - 1, Math.round(r * STEP_S * RATE)), from = Math.max(0, t - Math.round(STEP_S * RATE) + 1)
        for (let j = 0; j < count; j++) { let m = 0; for (let q = from; q <= t; q += 3) m = Math.max(m, loud(j, q)); L[r * count + j] = Math.max(m, loud(j, t)); kind[r * count + j] = kindAt(j, r * STEP_S) }
        start[r] = this.trigger(D, r * STEP_S)
      }
      const [x, z] = P[i], size = radius[i], hsl = dyes[i % dyes.length].getHSL({})
      const events = s.hits.map(([t, p, y, tonal]) => ({t, p, tonal, place: y, notes: this.chord(K, S, Math.min(S - 1, Math.ceil(t * RATE) + 4))}))
      const tag = loom_tag(this.loom, s.name, dyes[i % dyes.length])
      this.tags.push(tag)
      return {s, i, x, z, size, K, S, count, fold, part, loud, band, kindAt, L, kind, start, hsl, wide, events, hits: events.map(e => [e.t, e.p, e]), tag, quick: hold(s.quick, .12), slow: hold(s.quick, .7), o: {position: V(x, 0, z)}, dye: dyes[i % dyes.length], fresh}
    })
    this.tags = this.tags.filter(t => this.all.some(b => b.tag === t) || t.remove())
    this.motion(D, S)
    this.machines(D, S)
    this.D = D
  }

  // The sample at which a picture of the wave begins: where it goes up through 0 before
  // its highest peak, so that a steady sound stands still.
  trigger(D, s) {
    const a = D.wave, from = Math.max(1, Math.floor(s * D.waveRate) - 700), to = Math.min(a.length - 2, from + 640)
    let top = from
    for (let i = from; i < to; i++) if (a[i] > a[top]) top = i
    while (top > from && a[top] > 0) top--
    return top
  }

  // The loudest semitones that are peaks, 6 at most, as [key, level].
  chord(K, S, t) {
    const out = []
    for (let k = 0; k < KEYS; k++) { const v = K[k * S + t]; if (v > .38 && v >= (K[(k - 1) * S + t] || 0) && v > (K[(k + 1) * S + t] || 0)) out.push([k, v]) }
    return out.sort((a, b) => b[1] - a[1]).slice(0, 6).sort((a, b) => a[0] % 12 - b[0] % 12 || a[0] - b[0])
  }

  // How far the flow has gone and turned at each moment, and where the view is.
  motion(D, S) {
    const far = this.far = new Float32Array(S), turn = this.turn = new Float32Array(S), dt = 1 / RATE, up = this.f('rising'), down = this.f('falling'), slides = this.f('mark-slides'), level = this.f('level'), many = this.all.length > 1
    const loud = Float32Array.from({length: S}, (_, t) => Math.max(...D.bands.map(b => b[Math.min(b.length - 1, t)])))
    const push = new Float32Array(S), spin = new Float32Array(S)
    D.starts.forEach((E, b) => E.forEach(([t, p, , tonal], n) => {
      for (let i = Math.max(0, Math.ceil(t * RATE)); i < S && i < t * RATE + 40; i++) {
        const e = Math.exp(-(i / RATE - t) / .05) / .05 * dt
        push[i] += p * [.085, .06, .035, .025][b] * e
        spin[i] += p * [.02, .05, .13, .16][b] * e * (n % 2 ? 1 : -1)
      }
    }))
    for (let i = 1; i < S; i++) {
      const s = i * dt
      far[i] = far[i - 1] + (.05 + .17 * loud[i] * (.4 + .6 * level(s))) * dt + push[i]
      turn[i] = turn[i - 1] + ((.05 + 1.5 * (up(s) - down(s)) * (.5 + slides(s))) * dt * (.3 + loud[i]) + spin[i]) * (many ? .5 : 1)
    }
    const way = this.way = {x: new Float32Array(S), z: new Float32Array(S), near: new Float32Array(S)}, now = {x: 0, z: 0, near: 0}, v = {x: 0, z: 0, near: 0}, heat = this.all.map(() => 0)
    let to = {...now}, set = -9
    for (let i = 0; i < S; i++) {
      const s = i * dt, t = Math.min(D.T - 1, Math.floor(s * D.fps))
      this.all.forEach((b, k) => heat[k] += (b.slow[Math.min(b.slow.length - 1, i)] * b.s.here[t] / 255 * (.5 + b.s.stand[t] / 255) - heat[k]) * dt / .5)
      if (s - set > 2) { const k = heat.indexOf(Math.max(...heat)), sum = heat.reduce((a, b) => a + b, 1e-6), next = heat[k] < .05 ? {x: 0, z: 0, near: 0} : {x: this.all[k].x * .6 * heat[k] / sum, z: this.all[k].z * .5 * heat[k] / sum, near: many ? .22 * heat[k] / sum : 0}; if (Math.hypot(next.x - to.x, next.z - to.z) > .5) { to = next; set = s } }
      for (const k in now) { v[k] += ((to[k] - now[k]) * 3.2 - v[k] * 3.6) * dt; now[k] += v[k] * dt; way[k][i] = now[k] }
    }
    this.petals = Array.from({length: 10}, (_, i) => this.f('region' + i))
  }

  // When each machine is there, and the source it is joined to.
  machines(D, S) {
    const top = (...ids) => { const F = ids.map(this.f); return s => Math.max(...F.map(f => f(s))) }
    const when = (level, from, name) => {
      const out = []
      for (let t = 0; t < D.T; t++) { const s = t / D.fps; if (level(s) > from) { const q = out.at(-1); q && s - q[1] < 1.4 ? q[1] = s : out.push([s, s]) } }
      return out.filter(q => q[1] - q[0] > .06).map(([a, b]) => {
        const heard = this.all.map(o => { let m = 0; for (let i = Math.floor(a * RATE); i <= b * RATE; i++) m += o.s.quick[Math.min(o.s.quick.length - 1, i)]; return m * (o.s.name.endsWith(name) ? 30 : 1) })
        return {from: Math.max(0, a - .02), to: b + .5, on: heard.indexOf(Math.max(...heard))}
      })
    }
    const music = top('region1', 'mark-music', 'tag3'), beat = this.f('beat'), throb = this.f('throb'), repeat = this.f('repeat'), pitched = top('tonal', 'pitched'), moves = top('mark-slides', 'mark-rising', 'mark-falling', 'rising', 'falling')
    this.speech = when(top('speech', 'tag0', 'tag1'), .45, 'People')
    this.beats = []
    for (let t = 1; t < D.T - 1; t++) { const s = (t + .5) / D.fps; if (beat(s) > .4 && beat(s) >= beat(s - .04) && beat(s) > beat(s + .04) && music(s) > .25) this.beats.push([s, 1, this.f('bar')(s)]) }
    // A beat's time comes 25 times a second, so it takes the time of the nearest start.
    const starts = D.starts.flat().map(e => e[0]).sort((a, b) => a - b)
    for (const b of this.beats) { const q = starts.find(t => Math.abs(t - b[0]) < .05); if (q !== undefined) b[0] = q }
    this.wheels = when(s => Math.max(this.beats.some(b => Math.abs(b[0] - s) < .5) ? 1 : 0, throb(s) * .8, repeat(s) * .7), .5, 'Music')
    this.slide = when(s => pitched(s) > .45 ? moves(s) : 0, .4, '')
    const rate = this.v('throbs'), glide = this.f('say4')
    this.phase = new Float32Array(S)
    this.glide = new Float32Array(S)
    for (let i = 1; i < S; i++) { const s = i / RATE; this.phase[i] = this.phase[i - 1] + (throb(s) > .3 ? Math.min(20, 2 ** rate(s)) : 0) / RATE; this.glide[i] = this.glide[i - 1] + 5 * glide(s) / RATE }
    this.g = Object.fromEntries(['say0', 'say1', 'say2', 'say3', 'echo', 'lines', 'transients', 'level', 'rising', 'falling', 'throb', 'entropy'].map(k => [k, this.f(k)]))
    for (const k of ['open', 'back', 'pitch', 'strongest', 'centre']) this.g['v-' + k] = this.v(k)
  }

  // A point of a source's flow: `a` its direction in turns, `u` how far, 0 to 1.
  go(i, a, u, out) {
    const T = this.T, W = STEPS + 1, x = (a - Math.floor(a)) * LABELS, j = Math.floor(x) % LABELS, f = x - Math.floor(x), y = clamp(u) * STEPS, k = Math.min(STEPS - 1, Math.floor(y)), g = y - k
    const p = ((i * LABELS + j) * W + k) * 2, q = ((i * LABELS + (j + 1) % LABELS) * W + k) * 2
    let ax = T[p] + (T[p + 2] - T[p]) * g, az = T[p + 1] + (T[p + 3] - T[p + 1]) * g, bx = T[q] + (T[q + 2] - T[q]) * g, bz = T[q + 1] + (T[q + 3] - T[q + 1]) * g
    // Where the ways of two neighbours part, a point keeps to the nearer one.
    if (Math.hypot(ax - bx, az - bz) > 1.6) { if (f < .5) { bx = ax; bz = az } else { ax = bx; az = bz } }
    out[0] = ax + (bx - ax) * f
    out[1] = az + (bz - az) * f
  }

  draw(s) {
    const D = this.D, L = this.loom, K = this.kit
    if (!D) return
    const cam = L.camera, G = this.g, c = this.c ||= new T3.Color(), m = this.m ||= M(), tmp = this.tmp ||= M(), q = [0, 0], far = at(this.far, s), turn = at(this.turn, s), one = this.all.length < 2
    this.view(s)

    // Bends of the flow into petals, for each direction.
    const petal = this.petal ||= new Float32Array(LABELS), w = this.petals.map(f => f(s)), total = w.reduce((a, b) => a + b, .2)
    for (let j = 0; j < LABELS; j++) { petal[j] = 0; for (let n = 0; n < 10; n++) petal[j] += w[n] / total * Math.cos((n + 2) * j / LABELS * TAU) }
    // A low start lifts the parts near it, and the lift runs outwards.
    const lifts = []
    for (const b of [0, 1]) since(D.starts[b], s, 1.1, (age, e) => { if (lifts.length < 6) lifts.push([age * 1.15, e[1] * (b ? .55 : 1) * Math.exp(-age * 2.4)]) })
    const lift = u => { let y = 0; for (const [a, p] of lifts) { const d = (u - a) / .07; if (d < 3 && d > -3) y += p * Math.exp(-d * d) } return y * 1.3 }
    const floor = r => .012 * r * r - .1

    for (const b of this.all) {
      const t = Math.min(D.T - 1, Math.floor(s * D.fps)), quick = at(b.quick, s), there = b.s.here[t] / 255, rest = .72 + .28 * Math.max(there, quick), N = b.count, H = b.size * .62, now = Math.min(b.S - 1, Math.floor(s * RATE + .5))
      const newest = Math.floor(s / STEP_S), first = Math.max(0, Math.ceil((s - LIFE_S) / STEP_S)), pts = this.pts ||= new Float32Array(97 * 4)
      for (let r = newest + 1; r >= first; r--) {
        const live = r > newest, born = live ? s : r * STEP_S, age = s - born, m0 = Math.min(D.T - 1, Math.floor(born * D.fps))
        if (!live && (r * b.count >= b.L.length || b.s.here[m0] < 100)) continue
        const life = live ? 1 : 1 - age / (1.5 + 1.9 * G.echo(born))
        if (life <= 0) continue
        const u0 = live ? 0 : far - at(this.far, born), spin = live ? 0 : (turn - at(this.turn, born)) / TAU
        if (u0 > 1.15) break
        const fade = Math.min(1, life * 2.2), loudThen = live ? quick : at(b.quick, born), place = b.s.place[m0] / 255, bends = 2 + place * 7, sway = (.05 + .5 * loudThen) * b.size * .3 * fade
        const a0 = live ? this.trigger(D, s) : b.start[r], wave = D.wave, span = bends * D.waveRate / (100 * 150 ** place), high = 1 / Math.max(.02, this.peak(D, a0, span))
        let any = 0
        for (let j = 0; j < N; j++) {
          const a = j / N, x = a0 + mirror(a) * span, x0 = Math.floor(x), v = ((wave[x0] || 0) + ((wave[x0 + 1] || 0) - (wave[x0] || 0)) * (x - x0)) * high * sway
          const u = Math.max(0, u0 * (1 + .55 * petal[Math.floor((((a + spin) % 1 + 1) % 1) * LABELS) % LABELS]))
          this.go(b.i, a + spin, u, q)
          const e = j * 4
          if (live) { q[0] = lerp(b.x, q[0], rest); q[1] = lerp(b.z, q[1], rest) }
          // The wave moves a part to and from the middle, and up and down.
          const dx = q[0] - b.x, dz = q[1] - b.z, d = Math.hypot(dx, dz) || 1
          pts[e] = q[0] + dx / d * v * .7; pts[e + 2] = q[1] + dz / d * v * .7
          pts[e + 1] = floor(Math.hypot(q[0], q[1])) + v * .55 + lift(u)
          pts[e + 3] = live ? b.loud(j, now) : b.L[r * N + j]
          any = Math.max(any, pts[e + 3])
        }
        if (!live && any < .06) continue
        for (let k = 0; k < 4; k++) pts[N * 4 + k] = pts[k]
        const near = 3.2 * TAU * b.size / N * (1 + 3.4 * u0)
        const thick = (.02 + .03 * G.lines(born)) * (live ? 1.5 : fade) * (one ? 1.15 : 1)
        for (let j = 0; j < N; j++) {
          const e = j * 4, x = pts[e], y = pts[e + 1], z = pts[e + 2], v = pts[e + 3], tx = pts[e + 4] - x, ty = pts[e + 5] - y, tz = pts[e + 6] - z, long = Math.hypot(tx, ty, tz)
          if (long > near || long < 1e-4) continue
          // Up is away from the floor, and out is across both.
          const ix = tx / long, iy = ty / long, iz = tz / long, ol = Math.hypot(ix, iz) || 1, nx = -iz / ol, nz = ix / ol, ux = -nz * iy, uy = nz * ix - nx * iz, uz = nx * iy, sg = 1
          if (live || v > .03 || any > .3) { c.setHSL((b.hsl.h + age * .05) % 1, b.hsl.s * .7, .3); K.link.raw(tx, ty, tz, ux * thick, uy * thick, uz * thick, nx * thick, 0, nz * thick, x, y, z, c.r, c.g, c.b, .25 + .9 * loudThen * Math.exp(-age * 2)) }
          if (v < .05) continue
          const h = H * (.2 + 1.25 * v) * fade * (live ? 1.12 : 1), wide = Math.min(long * .96, .5), k = live ? b.kindAt(j, s) : b.kind[r * N + j], flat = k === 0 ? Math.min(h, wide * 1.5) : h, deep = k === 0 ? flat : wide * (k === 2 ? 1 : .9)
          const p = b.part[j], hot = live ? b.fresh[b.band[j]](s) : b.fresh[b.band[j]](born), kick = Math.exp(-age * 2.2)
          c.setHSL(((b.hsl.h + (p - .5) * b.wide * 2 + age * .05 + 1) % 1), clamp(b.hsl.s * 1.05, 0, .95), clamp(.3 + .3 * v + (p - .5) * .1))
          const mx = x + tx * .5, my = y + ty * .5, mz = z + tz * .5
          K[KINDS[k]].raw(ix * wide, iy * wide, iz * wide, ux * sg * flat, uy * sg * flat, uz * sg * flat, nx * deep, 0, nz * deep, mx, my, mz, c.r, c.g, c.b, (live ? .15 + 1.1 * v * v : .03 + .8 * v * v * kick) + .3 * hot * v * kick)
        }
      }
      this.eye(b, s, now, quick, rest, floor)
      this.shapes(b, s, far, turn, petal, floor, lift)
      const l = this.lights[b.i]
      if (l) { l.position.set(b.x, 1.7 * b.size * .6 + 1, b.z); l.color.copy(b.dye); l.intensity = 2 * there + 26 * quick * quick * (one ? 1.6 : 1) }
    }
    for (let k = this.all.length; k < 4; k++) this.lights[k].intensity = 0
    this.iris(s, floor)
    this.clock(s, floor)
    this.rack(s, floor)
    for (const k in K) K[k].done()
    nameUnder(this.all, L, D, s, 1.12)
    this.render()
  }

  peak(D, a, span) { let m = 0; const step = Math.max(1, Math.floor(span / 60)); for (let i = a; i < a + span; i += step) m = Math.max(m, Math.abs(D.wave[i] || 0)); return m }

  // A bar from one point to another.
  bar(kit, a, b, w, r = 1, g = 1, bl = 1, light = 0, h = w) {
    const x = b.x - a.x, y = b.y - a.y, z = b.z - a.z, l = Math.hypot(x, y, z) || 1, o = Math.hypot(x, z) || 1, nx = -z / o, nz = x / o
    kit.raw(x, y, z, -nz * y / l * h, (nz * x - nx * z) / l * h, nx * y / l * h, nx * w, 0, nz * w, a.x, a.y, a.z, r, g, bl, light)
  }

  // The dish with its keys, and bars between the notes that sound together.
  eye(b, s, now, quick, rest, floor) {
    const K = this.kit, R = b.size * .84 * rest, y0 = floor(Math.hypot(b.x, b.z)), c = this.c, dish = this.m, spin = at(this.turn, s) * .35
    let hit = 0
    since(b.hits, s, .8, (age, e) => hit += e[1] * swing(age, 3, .16))
    const y = y0 + .1 * b.size - .1 * b.size * clamp(hit, -1, 1)
    dish.makeRotationY(-spin)
    for (let i = 0; i < 12; i++) if (i % 4 < 3) dish.elements[i] *= R
    dish.setPosition(b.x, y, b.z)
    K.dish.put(dish, b.dye)
    const spot = (k, h) => { const o = Math.floor(k / 12), a = k % 12 / 12 * TAU + spin, r = R * (.228 + .76 * o / 9); return [b.x + Math.cos(a) * r, y + h, b.z + Math.sin(a) * r, R * (.04 + .007 * o)] }
    for (let k = 0; k < KEYS; k++) {
      const v = b.K[k * b.S + now], h = R * (.07 + .95 * v), [x, yy, z, w0] = spot(k, 0), w = w0 * (1 + .8 * v)
      K.sleeve.raw(w0, 0, 0, 0, R * .11, 0, 0, 0, w0, x, yy - R * .03, z)
      c.setHSL((b.hsl.h + (k / KEYS - .5) * b.wide * 2 + 1) % 1, clamp(b.hsl.s, 0, .95), .16 + .44 * v)
      K.key.raw(w, 0, 0, 0, h, 0, 0, 0, w, x, yy, z)
      K.cap.raw(w * 1.1, 0, 0, 0, w * 1.1, 0, 0, 0, w * 1.1, x, yy + h, z, c.r, c.g, c.b, .03 + 1.6 * v * v)
    }
    const notes = this.chord(b.K, b.S, now), P = notes.map(([k, v]) => { const [x, yy, z] = spot(k, R * (.09 + .92 * v)); return V(x, yy + R * .1, z) })
    if (P.length > 1) for (let i = 0; i < (P.length > 2 ? P.length : 1); i++) {
      const j = (i + 1) % P.length, v = Math.min(notes[i][1], notes[j][1])
      c.setHSL(b.hsl.h, .4, .75)
      this.bar(K.link, P[i], P[j], R * .05 * v, c.r, c.g, c.b, .5 * v)
    }
  }

  // At each start: the shape of its notes flies outwards with a flower at each note,
  // and a sound with clicks in it throws splinters.
  shapes(b, s, far, turn, petal, floor, lift) {
    const K = this.kit, c = this.c, q = [0, 0]
    since(b.hits, s, 2.6, (age, [t, p, e]) => {
      const u = .02 + (far - at(this.far, t)) * 1.12, spin = (turn - at(this.turn, t)) / TAU, life = clamp((2.6 - age) / 1.4), dish = at(this.turn, t) * .35 / TAU
      if (u > 1) return
      const P = e.notes.map(([k]) => { const a = (k % 12) / 12 + dish + spin; this.go(b.i, a, u * (1 + .3 * petal[Math.floor(((a % 1) + 1) % 1 * LABELS) % LABELS]), q); return V(q[0], floor(Math.hypot(q[0], q[1])) + .35 * b.size + .5 * b.size * p * Math.sin(Math.PI * Math.min(1, age * 1.6)) + lift(u), q[1]) })
      const count = 3 + Math.round(e.place * 5), size = b.size * (.13 + .2 * p) * pop(age) * life, broad = .45 + .9 * e.tonal, open = clamp(.25 + age * 1.6) + .2 * Math.exp(-age * 12)
      e.notes.forEach(([k, v], i) => {
        c.setHSL((b.hsl.h + (k / KEYS - .5) * b.wide * 2 + 1) % 1, clamp(b.hsl.s, 0, .95), .55)
        for (let n = 0; n < count; n++) {
          const a = n / count * TAU + age * (i % 2 ? 1.4 : -1.4), o = open * 1.35, ca = Math.cos(a), sa = Math.sin(a), co = Math.sin(o), si = Math.cos(o)
          K.petal.raw(ca * co * size, si * size, sa * co * size, -ca * si * size, co * size, -sa * si * size, -sa * size * broad, 0, ca * size * broad, P[i].x, P[i].y, P[i].z, c.r, c.g, c.b, .05 + .9 * v * Math.exp(-age * 4))
        }
      })
      if (P.length > 1) for (let i = 0; i < (P.length > 2 ? P.length : 1); i++) { const a = P[i], z = P[(i + 1) % P.length]; if (a.distanceTo(z) < 9) this.bar(K.link, a, z, b.size * .035 * (.4 + p) * life, b.dye.r, b.dye.g, b.dye.b, .15 + .8 * Math.exp(-age * 4)) }
      const clicks = this.g.transients(t) * (1 - e.tonal)
      if (clicks > .25 && age < .9) for (let n = 0; n < 16; n++) {
        const w = Math.abs(this.D.wave[Math.floor(t * this.D.waveRate) + 40 + n * 23] || 0) / Math.max(.02, this.peak(this.D, Math.floor(t * this.D.waveRate), 800)), a = n / 16 + e.place, d = age * (.5 + 1.3 * w), h = b.size * .16 * clicks * (1 - age / .9)
        this.go(b.i, a, .05 + d * .5, q)
        const y = floor(Math.hypot(q[0], q[1])) + .3 + b.size * (2.6 * w * age - 3.2 * age * age), r = age * 9 + n, cr = Math.cos(r), sr = Math.sin(r)
        c.setHSL((b.hsl.h + .08) % 1, .5, .7)
        K.noise.raw(cr * h, sr * h, 0, -sr * h * 1.7, cr * h * 1.7, 0, 0, 0, h, q[0], Math.max(-.2, y), q[1], c.r, c.g, c.b, 1.6 * (1 - age))
      }
    })
  }

  // Where a machine is: on an arm from the ring of its source. `turn`: which way.
  stand(list, s, way, floor) {
    for (const e of list) if (s >= e.from && s < e.to + .5) {
      const b = this.all[e.on], k = pop(s - e.from) * (1 - clamp((s - e.to) / .4) ** 2), q = [0, 0], a = (way + Math.PI * 2) / TAU
      if (k < .02) continue
      const S = clamp(b.size * .55, .5, 1.05), dx = Math.cos(way), dz = Math.sin(way), r0 = b.size, r1 = b.size + 1.75 * S * k, y0 = floor(Math.hypot(b.x, b.z))
      const from = V(b.x + dx * r0, y0 + .12, b.z + dz * r0), to = V(b.x + dx * r1, y0 + .95 * S * k, b.z + dz * r1)
      const o = Math.hypot(to.x - from.x, to.y - from.y, to.z - from.z)
      this.bar(this.kit.carrier, from, to, S * 1.5)
      return {b, k, at: to, S: S * k, m: M().makeTranslation(to.x, to.y, to.z).multiply(M().makeRotationX(.42)).multiply(M().makeScale(S * k, S * k, S * k))}
    }
  }

  iris(s, floor) {
    const q = this.stand(this.speech, s, -2.5, floor), K = this.kit, G = this.g, c = this.c
    if (!q) return
    const loud = at(q.b.quick, s), vowel = G.say0(s), stop = G.say2(s), hiss = G.say1(s), open = clamp(vowel * (.3 + .35 * G['v-open'](s)) * (.35 + .9 * loud) * (1 - .9 * stop)), m = q.m.multiply(M().makeRotationZ((G['v-back'](s) - 1) * -.4)).multiply(M().makeRotationY(at(this.glide, s)))
    K.frame.put(m, q.b.dye)
    c.copy(q.b.dye)
    for (let i = 0; i < 9; i++) K.blade.put(m.clone().multiply(M().makeRotationY(i / 9 * TAU)).multiply(M().makeTranslation(1, .012 * i - .04, 0)).multiply(M().makeRotationY(-1.15 * open)), c, .15 + .5 * loud)
    c.lerp(this.white ||= new T3.Color('#fff'), .5)
    K.pulses.put(m.clone().multiply(M().makeTranslation(0, -.5, 0)).multiply(M().makeScale(1.7, .55, 1.7)), c, 1.6 * open + .8 * G.say3(s))
    for (let i = 0; i < 27; i++) {
      const a = Math.abs(this.D.wave[Math.floor(s * this.D.waveRate) + i * 11] || 0) / Math.max(.05, this.peak(this.D, Math.floor(s * this.D.waveRate), 300)), l = .16 + (.25 + .9 * a) * hiss
      K.bristle.put(m.clone().multiply(M().makeRotationY(i / 27 * TAU)).multiply(M().makeTranslation(1.14, 0, 0)).multiply(M().makeScale(l, 1, 1)), c, .1 + 1.4 * hiss)
    }
  }

  clock(s, floor) {
    const q = this.stand(this.wheels, s, -.62, floor), K = this.kit
    if (!q) return
    // Three teeth of the smallest wheel at each beat, at once. Pulses turn it too.
    let teeth = at(this.phase, s) * 12, hit = 0, n = 0
    const past = this.beats.filter(b => b[0] <= s)
    n = past.length
    if (n) { const age = s - past[n - 1][0]; teeth += 3 * (n - 1 + pop(age, .5)); hit = Math.exp(-age * 7) * (.6 + .6 * past[n - 1][2]) }
    const m = q.m.clone(), a2 = teeth / 12 * TAU, a1 = -teeth / 24 * TAU, a0 = teeth / 48 * TAU, put = (k, x, z, a, y = 0) => K[k].put(m.clone().multiply(M().makeTranslation(x, y, z)).multiply(M().makeRotationY(a)), q.b.dye)
    put('wheel0', 0, 0, a0, .25 * hit)
    put('wheel1', 1.5 * Math.cos(-.5), 1.5 * Math.sin(-.5), a1 + .06)
    const x2 = 1.5 * Math.cos(-.5) + .75 * Math.cos(.7), z2 = 1.5 * Math.sin(-.5) + .75 * Math.sin(.7)
    put('wheel2', x2, z2, a2)
    put('crank', x2, z2, a2, .12)
    // The rod's end runs on a straight line away from the wheel.
    const px = x2 + .18 * Math.cos(a2), pz = z2 - .18 * Math.sin(a2), dir = Math.asin(clamp((z2 - pz) / 1, -1, 1))
    K.rod.put(m.clone().multiply(M().makeTranslation(px, .28, pz)).multiply(M().makeRotationY(-dir)), q.b.dye, .4 + 3 * hit + this.g.throb(s))
  }

  rack(s, floor) {
    const q = this.stand(this.slide, s, 1.05, floor), K = this.kit, G = this.g
    if (!q) return
    const hz = G['v-pitch'](s), strong = G['v-strongest'](s), v = Math.abs(hz - strong) < 1.5 ? hz : strong, a = clamp((v - Math.log2(120)) / Math.log2(9000 / 120)) * 2.2 - 1.1, m = q.m.multiply(M().makeTranslation(0, .75, 0)).multiply(M().makeRotationX(-.3)), quick = at(q.b.quick, s)
    K.rack.put(m, q.b.dye)
    K.runner.put(m.clone().multiply(M().makeTranslation(0, -1, 0)).multiply(M().makeRotationZ(-a)).multiply(M().makeTranslation(0, .93, 0)).multiply(M().makeRotationZ(.9 * (G.rising(s) - G.falling(s)))).multiply(M().makeScale(1 + .5 * quick, 1 + .5 * quick, 1 + .5 * quick)), q.b.dye, .4 + 3 * quick)
  }

  view(s) {
    const L = this.loom, cam = L.camera, half = Math.tan(cam.fov / 2 * Math.PI / 180), w = this.way, f = L.follow ? {x: at(w.x, s), z: at(w.z, s), near: at(w.near, s)} : {x: 0, z: 0, near: 0}
    const wide = this.all.length < 2 ? 4.5 : this.all.length === 2 ? 7 : 8.3, d = Math.max(wide * .78 / half, wide / half / cam.aspect) * (1 - f.near), up = clamp(.8 + (L.lift - .3), .2, 1.5), turn = L.turn + f.x * .025
    cam.position.set(f.x + Math.sin(turn) * Math.cos(up) * d, Math.sin(up) * d, f.z + Math.cos(turn) * Math.cos(up) * d)
    cam.lookAt(f.x, .2, f.z + .25)
    cam.updateMatrixWorld()
    this.scene.fog.near = d + 1.5
    this.scene.fog.far = d + 15
  }

  render() {
    const r = this.loom.r, w = r.domElement.width, h = r.domElement.height
    if (!this.show) {
      this.show = new T3.EffectComposer(r, new T3.WebGLRenderTarget(w, h, {type: T3.HalfFloatType, samples: 4}))
      this.show.setPixelRatio(1)
      this.show.addPass(new T3.RenderPass(this.scene, this.loom.camera))
      this.show.addPass(this.bloom = new T3.UnrealBloomPass(new T3.Vector2(w, h), .2, .4, 1))
      this.show.addPass(new T3.OutputPass())
    }
    if (this.w !== w || this.h !== h) { this.w = w; this.h = h; this.show.setSize(w, h) }
    r.shadowMap.needsUpdate = true
    this.show.render()
  }
}

function loom_tag(loom, name, dye) {
  const t = loom.tag(name, false, dye)
  t.classList.add('echo')
  return t
}
