// The first scene: a dark water under a sky, where each sound that stands out makes one
// thing that stands out, at that moment.
//
// How much a start stands out: how strong it is, less when the same source did much the
// same a moment ago, more after a silence, and next to what else is heard. That sets the
// size, light and life of what it makes. The rest stays calm.
//
// A kind of sound looks and moves in one way, in every recording:
//   a pitch      a ribbon of light in the air, as high as the pitch, drawn as it is heard
//   harmonics    reeds that stand up, and a ribbon of several strands
//   pulses       studs that jump up
//   noise        splinters that fly and fall
//   a low start  a swell that lifts everything, and light in the sky
//   notes at the same time   a shape with a corner for each note, which floats up
// Low is wide, dark and near the water. High is thin, pale and up in the air. The
// colour is the kind of source: gold birds, coral people, violet music, green insects,
// blue weather.
//
// - Each start sends out one ring of parts, with frequency along it. Rings of different
//   sources join further out: a ring is where the product of the distances to all
//   sources has one value.
// - Each source has a flower on the water while it is there: a petal for each note name,
//   in three registers. A petal is out while its note sounds.
// - The sky, the light, the haze and how near the view is come from BirdNET's 10 kinds
//   of recording. Each past start leaves a star, as high as its pitch.
// - Rarely, a start far over what came before it raises arches over the whole scene.
//
// Everything is worked out from the sound up to the moment shown, and a moment always
// has the same picture.
import * as T3 from './vendor/three-0.188.min.js'
import {Bar, Copies} from './bodies.js'
import {Water, at, hold, nameUnder, since} from './hall.js'
import {RATE, ROWS, clamp, lerp} from './loom.js'

const TAU = Math.PI * 2, KEYS = NOTES.keys, OUT = 15, LABELS = 192, STEPS = 64, FINE = 700
const KINDS = ['tone', 'stack', 'pulses', 'noise'], TRAIL = 130, TRAIL_S = 2.6, ARCHES = 9, ARCH_S = 6
// How high the 4 kinds usually are when that is the kind of the sound, as in bodies.js.
const USUAL = [.12, .75, .19, .3]
const V = (x = 0, y = 0, z = 0) => new T3.Vector3(x, y, z)
const mirror = x => 1 - Math.abs(2 * (x - Math.floor(x)) - 1)
const high = p => .55 + 4.6 * p

// The mood of each of BirdNET's 10 kinds of recording: the top of the sky, the horizon,
// the light and its strength, and how far away the view is.
const MOOD = [
  ['#04070d', '#0f3029', '#bfe8c4', .8, .8], // insects: a warm night, near
  ['#120a34', '#9a6a38', '#ffdfae', 1.7, 1], // music: gold under violet
  ['#060b12', '#22394a', '#b9d6e6', .9, 1.1], // rain or hiss: grey blue
  ['#020308', '#171c36', '#9db2ff', .6, 1.3], // low rumble: dark and wide
  ['#0b0b10', '#3b3440', '#e6dccf', .9, .85], // clicks and rustles
  ['#120b08', '#6b3a1c', '#ffc890', 1, 1], // motors: rust
  ['#0d1740', '#a8553f', '#ffc894', 1.5, 1.1], // dawn birdsong: sunrise
  ['#091a2e', '#2f6670', '#fff1d4', 1.3, 1], // separate calls: clear morning
  ['#1b0b12', '#8e3c30', '#ffcda2', 1.2, .8], // crowd and voices: a warm room
  ['#060c16', '#1d3a48', '#d3e4ea', .9, 1.05], // quiet outdoors
].map(([a, b, c, light, far]) => ({top: new T3.Color(a), low: new T3.Color(b), sun: new T3.Color(c), light, far}))

// ---- where the rings go ----------------------------------------------------------------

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
    S.fog = new T3.Fog('#07080c', 14, 46)
    S.environment = loom.scene.environment
    const sun = this.sun = new T3.DirectionalLight('#fff', 2)
    sun.position.set(-7, 9, -5)
    sun.castShadow = true
    sun.shadow.mapSize.set(2048, 2048)
    Object.assign(sun.shadow.camera, {left: -11, right: 11, top: 11, bottom: -11, near: 1, far: 34})
    sun.shadow.bias = -.0005
    sun.shadow.normalBias = .02
    const front = this.front = new T3.DirectionalLight('#fff', 1)
    front.position.set(4, 6, 12)
    S.add(sun, sun.target, front)
    this.sky = new T3.Mesh(new T3.SphereGeometry(58, 48, 32), new T3.ShaderMaterial({
      side: T3.BackSide, depthWrite: false, fog: false,
      uniforms: {top: {value: new T3.Color()}, low: {value: new T3.Color()}, glow: {value: new T3.Color()}, from: {value: V(0, 0, -1)}, wide: {value: 0}},
      vertexShader: 'varying vec3 way; void main(){ way = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.); }',
      fragmentShader: `uniform vec3 top, low, glow, from; uniform float wide; varying vec3 way;
        void main(){
          vec3 d = normalize(way); float h = max(0., d.y);
          vec3 c = mix(low, top, 1. - exp(-h * 5.2));
          // Light over the source, and all along the horizon.
          float a = max(0., dot(normalize(vec3(d.x, 0., d.z)), from));
          c += glow * (exp(-h * mix(9., 2.2, wide)) * (.25 + .75 * pow(a, 6.)));
          // A dither, or dark skies have steps.
          c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - .5) * .004;
          gl_FragColor = vec4(max(c, 0.), 1.);
        }`,
    }))
    this.sky.renderOrder = -1
    S.add(this.sky)
    this.water = new Water(S, 0)
    this.stars = new T3.InstancedMesh(new T3.SphereGeometry(1, 8, 6), new T3.MeshBasicMaterial({fog: false}), 400)
    this.stars.frustumCulled = false
    this.stars.setColorAt(0, new T3.Color('#fff'))
    S.add(this.stars)
    this.lights = Array.from({length: 4}, () => { const l = new T3.PointLight('#fff', 0, 14, 1.3); S.add(l); return l })
    this.arches = Array.from({length: ARCHES}, () => ({bar: new Bar(S, 128, 7), P: Array.from({length: 128}, () => V())}))
    this.tags = []
    this.trails = []
    const most = {tone: 2600, stack: 2600, pulses: 2600, noise: 3000, link: 5000, petal: 330, cap: 400, shard: 1200}
    this.ready = new T3.GLTFLoader().loadAsync('echo.glb').then(g => { this.kit = Object.fromEntries(g.scene.children.filter(o => most[o.name]).map(o => [o.name, new Copies(S, o, most[o.name])])) })
  }

  async open(D, dyes) {
    await this.ready
    this.D = null
    const keys = new Uint8Array(await (await fetch(`clips/${D.clip.id}-notes.bin`)).arrayBuffer()), S = keys.length / KEYS
    const N = Math.max(1, D.sources.length), ids = FEATURES.features.map(f => f.id)
    this.f = id => { const i = ids.indexOf(id) * D.T; return s => { const x = clamp(s * D.fps - .5, 0, D.T - 1.001), k = Math.floor(x); return lerp(D.here[i + k], D.here[i + k + 1], x - k) / 255 } }
    // A recording without a source has one for all its sound.
    const list = D.sources.length ? D.sources : [{name: '', group: '', hits: D.starts.flat().sort((a, b) => a[0] - b[0]), quick: D.bands[0].map((_, i) => Math.max(...D.bands.map(b => b[i]))), here: new Uint8Array(D.T).fill(255), mine: D.level, place: new Uint8Array(D.T).fill(100), stand: new Uint8Array(D.T), tone: [], stack: [], pulses: [], noise: []}]
    // What is heard most is nearest to the middle.
    const share = list.map(q => .04 + q.quick.reduce((a, v, i) => a + v * (q.here[Math.min(D.T - 1, Math.floor(i / RATE * D.fps))] > 127), 0) / q.quick.length), sum = share.reduce((a, b) => a + b, 0), W = share.map(v => v / sum), P = places(N)
    for (const k of [0, 1]) { const mid = P.reduce((a, p, i) => a + p[k] * W[i], 0) * (N === 2 ? 1 : .6); P.forEach(p => p[k] -= mid) }
    const {T, radius} = flow(P, W)
    this.T = T
    const rows = Array.from({length: KEYS}, (_, k) => clamp(Math.round(Math.log(440 * 2 ** ((NOTES.low + k - 69) / 12) / 100) / Math.log(150) * (ROWS - 1)), 0, ROWS - 1))
    const count = N < 2 ? 96 : N < 4 ? 72 : 48, fold = N < 2 ? 4 : N < 4 ? 3 : 2
    const kinds = KINDS.map(k => [0, 1, 2, 3].map(b => this.f(k + b)))
    this.trails.forEach(t => t.o.removeFromParent())
    this.trails = []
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
      const [x, z] = P[i], dye = dyes[i] || new T3.Color('#b8c4d8'), hsl = dye.getHSL({}), tag = loom_tag(this.loom, s.name, dye)
      this.tags.push(tag)
      const line = this.follow(K, S), strands = Array.from({length: 3}, () => { const b = new Bar(this.scene, TRAIL, 6); this.trails.push(b); return b })
      return {s, i, x, z, size: radius[i], K, S, count, fold, part, loud, band, kindAt, hsl, dye, tag, line, strands, quick: hold(s.quick, .14), o: {position: V(x, 0, z)}, points: Array.from({length: TRAIL}, () => V()), side: x < -.5 ? Math.PI : x > .5 ? 0 : i % 2 ? 0 : Math.PI}
    })
    this.tags = this.tags.filter(t => this.all.some(b => b.tag === t) || t.remove())
    this.salience(D, S)
    this.moods(D, S)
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

  // The strongest semitone at each moment, which keeps to a line where it can, with how
  // loud it is.
  follow(K, S) {
    const key = new Float32Array(S), loud = new Float32Array(S)
    const from = new Int32Array(S), to = new Int32Array(S)
    let was = -1, quiet = 99, start = 0
    for (let t = 0; t < S; t++) {
      from[t] = start
      let k = -1, top = .12
      for (let q = 0; q < KEYS; q++) { const v = K[q * S + t]; if (v < .2) continue; const g = v - (was >= 0 && quiet < 12 ? Math.min(.3, Math.abs(q - was) * .025) : 0); if (g > top) { top = g; k = q } }
      if (k < 0) { quiet++; key[t] = was; continue }
      // Between two semitones, by how loud the ones beside it are.
      const a = K[(k - 1) * S + t] || 0, b = K[(k + 1) * S + t] || 0, c = K[k * S + t], fine = k + (b - a) / (a + b + c + .01) * .5
      // It glides to a pitch nearby. A jump begins a new stroke.
      const glide = quiet < 5 && Math.abs(fine - was) < 3.2
      key[t] = glide ? was + (fine - was) * .35 : fine
      loud[t] = c
      if (!glide) start = t
      from[t] = start
      was = key[t]
      quiet = 0
    }
    // Where each stroke ends: at the next one, or after its last sound.
    let end = S, next = -1
    for (let t = S - 1; t >= 0; t--) { if (from[t] !== next) { next = from[t]; end = 0 } if (loud[t] && !end) end = t + 1; to[t] = end || t }
    return {key, loud, from, to}
  }

  // How much each start stands out, and what it makes.
  salience(D, S) {
    const all = []
    for (const b of this.all) {
      const make = (t, p, place, tonal, soft) => {
        const f = Math.min(S - 1, Math.ceil(t * RATE) + 3), before = b.events.slice(-14).filter(e => t - e.t < 7 && !e.soft)
        const same = before.reduce((a, e) => a + Math.exp(-(t - e.t) / 2.2) * Math.exp(-Math.abs(place - e.place) * 9) * Math.exp(-Math.max(0, p - e.p) * 3), 0), last = before.at(-1), rest = last ? Math.min(1, (t - last.t) / 2.5) : 1
        const m = Math.min(D.T - 1, Math.floor(t * D.fps) + 1), raw = soft ? .08 : p * (1 / (1 + .36 * same)) * (.75 + .35 * rest) * (.75 + .4 * b.s.stand[m] / 255)
        const L = new Float32Array(b.count), kind = new Uint8Array(b.count), votes = [0, 0, 0, 0]
        for (let j = 0; j < b.count; j++) { L[j] = Math.max(b.loud(j, f), b.loud(j, Math.min(S - 1, f + 3))); kind[j] = b.kindAt(j, t + .03); votes[kind[j]] += L[j] }
        b.events.push({t, p, place, tonal, soft, raw, L, kind, main: votes.indexOf(Math.max(...votes)), notes: this.chord(b.K, S, f), wave: this.trigger(D, t + .015), b, turn: last ? clamp((place - last.place) * 2.5, -1, 1) : 0})
      }
      b.events = []
      // A sound that goes on without a new start sends out a faint ring every 0.6 s.
      const hits = [...b.s.hits]
      let next = 0, was = 0
      for (let i = 0; i < S; i += 2) {
        const t = i / RATE
        while (next < hits.length && hits[next][0] <= t) { const [h, p, place, tonal] = hits[next++]; make(h, p, place, tonal, false); was = h }
        if (t - was > .6 && b.s.here[Math.min(D.T - 1, Math.floor(t * D.fps))] > 150 && b.s.quick[Math.min(b.s.quick.length - 1, i)] > .22) { make(t, .3, b.s.place[Math.min(D.T - 1, Math.floor(t * D.fps))] / 255, 0, true); was = t }
      }
      all.push(...b.events)
    }
    // Next to the strongest of the last seconds, of any source.
    all.sort((a, b) => a.t - b.t)
    let top = .35, time = 0
    for (const e of all) { top = Math.max(.35, top * Math.exp(-(e.t - time) / 6)); time = e.t; e.sal = e.soft ? .1 : clamp(.16 * e.p + clamp(e.raw / Math.max(top, e.raw)) ** 1.35 * clamp(.4 + e.raw) * .9); top = Math.max(top, e.raw) }
    this.events = all.map(e => [e.t, e.sal, e])
    for (const b of this.all) b.hits = b.events.map(e => [e.t, e.sal, e])
    // How much of the attention each source has. It rises at once.
    const pres = this.all.map(b => { const q = new Float32Array(S); for (const e of b.events) q[Math.min(S - 1, Math.ceil(e.t * RATE))] = Math.max(q[Math.min(S - 1, Math.ceil(e.t * RATE))], e.sal); return hold(q, 1.1) })
    this.all.forEach((b, k) => { b.focus = new Float32Array(S); for (let i = 0; i < S; i++) { const own = pres[k][i] + .06 * b.quick[Math.min(b.quick.length - 1, i)]; b.focus[i] = own * own / (.03 + pres.reduce((a, q) => a + q[i] * q[i], 0)) * Math.min(1, .35 + own) } })
    // The big moments: far over the last seconds in loudness, and not soon after another.
    const loud = Float32Array.from({length: S}, (_, i) => D.bands.reduce((a, b) => a + b[Math.min(b.length - 1, i)], 0) / 4), mean = new Float32Array(S)
    for (let i = 1; i < S; i++) mean[i] = mean[i - 1] + (loud[i - 1] - mean[i - 1]) * (1 - Math.exp(-1 / RATE / 2.5))
    this.big = []
    for (const e of all) {
      if (e.soft || e.t < 1.5) continue
      const i = Math.min(S - 1, Math.ceil(e.t * RATE)), peak = Math.max(...loud.slice(i, i + 12)), jump = peak - mean[i], gap = e.t - (this.big.at(-1)?.[0] ?? -9)
      const score = jump * (.4 + .6 * e.sal)
      if (score > .39 && gap > 6 && score > .8 * (this.big.at(-1)?.[1] ?? 0) * Math.exp(-gap / 14)) this.big.push([e.t, clamp(score * 1.6), e, Array.from({length: ARCHES}, (_, a) => { let m = 0; for (let k = Math.floor(a / ARCHES * KEYS); k < (a + 1) / ARCHES * KEYS; k++) for (const q of this.all) m = Math.max(m, q.K[k * S + Math.min(S - 1, i + 4)]); return m })])
    }
  }

  // The kinds of recording, slowly, and where the view is.
  moods(D, S) {
    const F = MOOD.map((_, i) => this.f('region' + i)), low = this.f('tag15')
    this.mood = MOOD.map(() => new Float32Array(D.T))
    const now = MOOD.map((_, i) => F[i](.3) + .02)
    for (let t = 0; t < D.T; t++) { for (let i = 0; i < 10; i++) { const want = F[i](t / D.fps) + (i === 3 ? 2 * low(t / D.fps) : 0) + .02; now[i] += (want - now[i]) / D.fps / 1.6; this.mood[i][t] = now[i] } }
    const dt = 1 / RATE, keys = ['x', 'z', 'near'], way = this.way = Object.fromEntries(keys.map(k => [k, new Float32Array(S)])), p = {x: 0, z: 0, near: 0}, v = {x: 0, z: 0, near: 0}
    let to = {...p}, set = -9
    const heat = this.all.map(() => 0)
    for (let i = 0; i < S; i++) {
      this.all.forEach((b, k) => heat[k] += (b.focus[i] - heat[k]) * dt / .5)
      if (i * dt - set > 2.2) { const k = heat.indexOf(Math.max(...heat)), h = heat[k], b = this.all[k], next = h < .15 ? {x: 0, z: 0, near: 0} : {x: b.x * .7 * h ** .5, z: b.z * .6 * h ** .5, near: (this.all.length > 3 ? .42 : .2) * h}; if (Math.hypot(next.x - to.x, next.z - to.z) > .6 || Math.abs(next.near - to.near) > .1) { to = next; set = i * dt } }
      for (const k of keys) { v[k] += ((to[k] - p[k]) * 2.6 - v[k] * 3.2) * dt; p[k] += v[k] * dt; way[k][i] = p[k] }
    }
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

  // A colour of a source: low is dark and full, high is pale.
  tint(b, p, v) { return this.c.setHSL((b.hsl.h + (p - .5) * .09 + 1) % 1, clamp(b.hsl.s * (1.12 - .35 * p)), clamp(.2 + .26 * p + .22 * v)) }

  draw(s) {
    const D = this.D, L = this.loom, K = this.kit
    if (!D) return
    this.c ||= new T3.Color()
    const now = Math.min(this.all[0].S - 1, Math.floor(s * RATE + .5)), t = Math.min(D.T - 1, Math.floor(s * D.fps))
    // A low start lifts what is near it, and the swell runs outwards.
    const swells = []
    since(this.events, s, 1.8, (age, [, sal, e]) => { const low = clamp(1 - e.place * 2.6); if (low * sal > .05 && swells.length < 5) swells.push([e.b.x, e.b.z, age * 6.5, low * sal * 1.1 * Math.exp(-age * 1.9)]) })
    this.swell = (x, z) => { let y = 0; for (const [a, b, r, p] of swells) { const d = (Math.hypot(x - a, z - b) - r) / 1.3; if (d < 3 && d > -3) y += p * Math.exp(-d * d) } return y }
    const big = this.big.findLast(b => b[0] <= s), after = big ? s - big[0] : 99
    this.place(s, t, big, after)
    for (const b of this.all) {
      const here = b.s.here[t] / 255, focus = b.focus[now]
      since(b.hits, s, 5, (age, [, sal, e]) => { this.ring(b, e, sal, age); this.shape(b, e, sal, age); this.spray(b, e, sal, age) })
      this.flower(b, s, now, here, focus)
      this.ribbon(b, s, focus)
      const l = this.lights[b.i]
      if (l) { l.position.set(b.x, 1.6, b.z + .4); l.color.copy(b.dye); const q = at(b.quick, s); l.intensity = 46 * q * q * focus }
    }
    for (let k = this.all.length; k < 4; k++) this.lights[k].intensity = 0
    this.arch(big, after)
    this.night(s)
    for (const k in K) K[k].done()
    // A name is there for 3 s after its source comes in.
    nameUnder(this.all, L, D, s, 1.2)
    for (const b of this.all) { let n = 0; while (n < 3.4 * D.fps && t - n >= 0 && b.s.here[t - n] > 127) n++; b.tag.style.opacity *= n && t - n >= 0 ? clamp(3.4 - n / D.fps) : n ? clamp(4 - s) : 0 }
    const W = this.water
    let r = 0
    since(this.events, s, 4, (age, [, sal, e]) => { if (r >= W.rings.length || sal < .04) return; W.rings[r].set(e.b.x, e.b.z, age, 1.5 * sal); W.tones[r] = clamp(e.tonal * 1.5); W.dyes[r++].copy(e.b.dye).multiplyScalar(.8) })
    for (; r < W.rings.length; r++) W.rings[r].w = 0
    W.mirror(L.r, this.scene, L.camera)
    this.render()
  }

  // What one start sends out: a ring that goes out fast, slows down, and sinks.
  ring(b, e, sal, age) {
    const life = 1 - age / (.9 + 3.6 * sal)
    if (life <= 0) return
    const K = this.kit, N = b.count, pts = this.pts ||= new Float32Array(97 * 4), q = [0, 0], u0 = (.1 + .5 * sal) * (1 - Math.exp(-age * 3.6)) + .012 * age, spin = e.turn * .09 * (1 - Math.exp(-age * 1.6))
    const span = (2 + e.place * 7) * this.D.waveRate / (100 * 150 ** e.place), top = 1 / Math.max(.02, this.peak(this.D, e.wave, span)), sway = b.size * .16 * (.3 + sal), wave = this.D.wave
    const rise = 1 + .35 * Math.exp(-age * 8) * Math.cos(age * 26), sink = clamp(life * 1.7) ** 1.5, fire = Math.exp(-age * 3.2)
    for (let j = 0; j <= N; j++) {
      const a = (j % N) / N, x = e.wave + mirror(a) * span, x0 = Math.floor(x), v = ((wave[x0] || 0) + ((wave[x0 + 1] || 0) - (wave[x0] || 0)) * (x - x0)) * top * sway
      this.go(b.i, a + spin, u0, q)
      const dx = q[0] - b.x, dz = q[1] - b.z, d = Math.hypot(dx, dz) || 1, k = j * 4
      pts[k] = q[0] + dx / d * v; pts[k + 2] = q[1] + dz / d * v
      pts[k + 1] = .03 + this.swell(q[0], q[1])
      pts[k + 3] = e.L[j % N]
    }
    const near = 3.2 * TAU * b.size / N * (1 + 3.4 * u0), thick = (.012 + .035 * sal) * sink
    for (let j = 0; j < N; j++) {
      const k = j * 4, x = pts[k], y = pts[k + 1], z = pts[k + 2], v = pts[k + 3], tx = pts[k + 4] - x, ty = pts[k + 5] - y, tz = pts[k + 6] - z, long = Math.hypot(tx, ty, tz)
      if (long > near || long < 1e-4) continue
      const ix = tx / long, iy = ty / long, iz = tz / long, ol = Math.hypot(ix, iz) || 1, nx = -iz / ol, nz = ix / ol, ux = -nz * iy, uy = nz * ix - nx * iz, uz = nx * iy, p = b.part[j]
      let c = this.tint(b, p, .2)
      K.link.raw(tx, ty, tz, ux * thick, uy * thick, uz * thick, nx * thick, 0, nz * thick, x, y, z, c.r, c.g, c.b, (.1 + 1.2 * fire) * sal)
      if (v < .08 || e.soft) continue
      // Low parts are wide and heavy, high ones thin.
      const kind = e.kind[j], h = b.size * (.12 + 1.15 * v) * (.12 + 1.05 * sal) * sink * rise, wide = Math.min(long * .98, .7) * (1.05 - .35 * p), flat = kind === 0 ? Math.min(h, wide * 1.4) : h, deep = kind === 0 ? flat : wide
      const jump = kind === 2 ? b.size * 1.5 * sal * v * Math.max(0, age * 3.4 - age * age * 5.6) : 0
      c = this.tint(b, p, v)
      K[KINDS[kind]].raw(ix * wide, iy * wide, iz * wide, ux * flat, uy * flat, uz * flat, nx * deep, 0, nz * deep, x + tx / 2, y + ty / 2 + jump, z + tz / 2, c.r, c.g, c.b, .02 + .85 * v * sal * fire)
    }
  }

  // Notes that sound together: a corner for each, which floats up from the flower.
  shape(b, e, sal, age) {
    if (e.main === 3 || e.notes.length < 2 || sal < .12 || age > 2.8) return
    const fade = clamp((2.8 - age) / 1.6), r = b.size * (.55 + .5 * sal + .55 * (1 - Math.exp(-age * 1.8))), P = e.notes.map(([k]) => { const a = k % 12 / 12 * TAU + e.turn * .5 * age; return V(b.x + Math.cos(a) * r, high(k / KEYS) * .55 + .5 * age, b.z + Math.sin(a) * r) })
    const w = b.size * (.012 + .05 * sal) * fade, light = .1 + 1.5 * sal * Math.exp(-age * 3)
    P.forEach((q, i) => { const c = this.tint(b, e.notes[i][0] / KEYS, .8), z = b.size * (.05 + .16 * sal * e.notes[i][1]) * fade; this.kit.cap.raw(z, 0, 0, 0, z, 0, 0, 0, z, q.x, q.y - z * .2, q.z, c.r, c.g, c.b, light * 1.3) })
    for (let i = 0; i < (P.length > 2 ? P.length : 1); i++) { const c = this.tint(b, e.notes[i][0] / KEYS, .6); this.bar(this.kit.link, P[i], P[(i + 1) % P.length], w, c.r, c.g, c.b, light) }
  }

  // Noise throws splinters, each as far as a sample of the sound is high.
  spray(b, e, sal, age) {
    if (e.soft || e.main !== 3 && e.main !== 2 || age > 1.5) return
    const n = Math.round((e.main === 3 ? 80 : 20) * (.25 + sal)), a0 = Math.floor(e.t * this.D.waveRate) + 30, top = Math.max(.02, this.peak(this.D, a0, 1400)), q = [0, 0]
    for (let i = 0; i < n; i++) {
      const w = Math.abs(this.D.wave[a0 + i * 29] || 0) / top, up = b.size * (1.2 + 4.2 * w) * (.35 + .9 * sal), y = .15 + up * age - 4.6 * age * age
      if (y < 0) continue
      const a = i * .381966, out = (.25 + 1.5 * w) * age * b.size * (.5 + sal), x = b.x + Math.cos(a * TAU) * (b.size * .3 + out), z = b.z + Math.sin(a * TAU) * (b.size * .3 + out), h = b.size * (.05 + .2 * w) * (.4 + sal), r = age * (5 + 9 * w) + i, cr = Math.cos(r), sr = Math.sin(r), c = this.tint(b, .4 + .6 * w, .5)
      this.kit.shard.raw(cr * h * .75, sr * h * .75, 0, -sr * h * 1.7, cr * h * 1.7, 0, 0, 0, h * .75, x, y, z, c.r, c.g, c.b, .7 * sal * Math.exp(-age * 2.5))
    }
  }

  // The flower of a source: 12 note names round it, and 3 registers from the outside in.
  flower(b, s, now, here, focus) {
    if (here < .04) return
    const size = b.size * (.34 + .5 * focus) * clamp(here * 1.5), K = this.kit.petal, y0 = .05 + this.swell(b.x, b.z)
    for (let r = 0; r < 3; r++) for (let n = 0; n < 12; n++) {
      let v = 0
      for (let k = n + r * 36; k < Math.min(KEYS, (r + 1) * 36); k += 12) v = Math.max(v, b.K[k * b.S + now])
      if (n % 2 && v < .12 && r) continue
      // Shut it stands up. Its note lays it open and makes it longer.
      const a = (n + r / 3) / 12 * TAU, open = (.32 - .08 * r) + 1.0 * Math.min(1, v * 1.5), long = size * (1.05 - .2 * r) * (.55 + 1.05 * v), wide = size * (.62 - .12 * r) * (.7 + .5 * v), ca = Math.cos(a), sa = Math.sin(a), so = Math.sin(open), co = Math.cos(open), c = this.tint(b, .2 + r * .3, .15 + .8 * v)
      K.raw(ca * so * long, co * long, sa * so * long, -ca * co * size, so * size, -sa * co * size, -sa * wide, 0, ca * wide, b.x + ca * size * .08, y0, b.z + sa * size * .08, c.r, c.g, c.b, .03 + 1.5 * v * v * (.3 + .7 * focus))
    }
  }

  // The pitch, as strokes that are drawn at their head and drift away. A stroke is one
  // note or one glide. Sound with harmonics has 3 strands wound round each other.
  ribbon(b, s, focus) {
    const {key, loud, from, to} = b.line, P = b.points, now = Math.min(b.S - 1, Math.floor(s * RATE)), first = Math.ceil(s * 50 - .01), Q = this.at ||= Array.from({length: TRAIL}, () => ({age: 0, v: 0, p: 0, w: 0, f: 0, o: 0}))
    let any = false
    for (let i = 0; i < TRAIL; i++) {
      // The places along it are fixed in time, or its ends would shake.
      const q = Q[i], time = i ? (first - i) / 50 : s, t = clamp(Math.round(time * RATE), 0, now)
      q.age = s - time
      q.p = Math.max(0, key[t]) / KEYS
      q.v = time < 0 ? 0 : loud[t]
      q.f = b.focus[t]
      q.w = q.v < .1 ? 0 : clamp((t - from[t]) / 2) * (to[t] <= now ? clamp((to[t] - 1 - t) / 6) : 1)
      q.o = b.s.stack.length ? b.s.stack[Math.min(this.D.T - 1, Math.floor(t / RATE * this.D.fps))] / 255 : 0
      any ||= q.w > 0
      q.time = time
    }
    const side = Math.cos(b.side) > 0 ? 1 : -1
    for (const [n, bar] of b.strands.entries()) {
      bar.o.visible = any
      if (!any) continue
      Q.forEach((q, i) => {
        // Fast at the head, so that a short note is a long stroke.
        const out = b.size * .25 + 3.4 * (1 - Math.exp(-q.age * 1.5)) + .5 * q.age, a = .5 * q.age, tw = n * TAU / 3 + q.time * 16, o = (.03 + .1 * q.o) * b.size * (n || q.o > .25 ? 1 : 0)
        P[i].set(b.x + side * Math.cos(a) * out + Math.cos(tw) * o * .5, high(q.p) + .1 * q.age + Math.sin(tw) * o, b.z - Math.sin(a) * out * .9 + Math.cos(tw) * o)
      })
      bar.set(P, i => { const q = Q[i]; return (n && q.o < .25 ? 0 : 1) * q.w * b.size * (.008 + .055 * q.v * (1.3 - .85 * q.p)) * (.35 + .9 * q.f) * (1 - i / TRAIL) ** .8 * (n ? .6 : 1) }, (i, c) => { const q = Q[i]; c.copy(this.tint(b, q.p, .35 + .55 * q.v)).multiplyScalar(.45 + 1.7 * q.v * Math.exp(-q.age * 2) * (.3 + .7 * q.f)) })
    }
  }

  // A big moment: arches over everything, low sounds in the widest one. Each is a string
  // with the shape of the sound at that moment.
  arch(big, age) {
    const on = big && age < ARCH_S
    this.arches.forEach(({bar, P}, i) => {
      const v = on ? big[3][i] : 0
      bar.o.visible = v > .08
      if (!bar.o.visible) return
      const b = big[2].b, p = i / ARCHES, r = (15 - 9.5 * p) * (.8 + .2 * (1 - Math.exp(-age * 7)) + .035 * age), span = (3 + 16 * p) * this.D.waveRate / (130 * 60 ** p), high = 1 / Math.max(.02, this.peak(this.D, big[2].wave, span)), shake = (.25 + .9 * v) * (1 - .6 * p) * Math.exp(-age * .8), fade = clamp((ARCH_S - age) / 4) ** 1.4, w = (1 - .75 * Math.exp(-age * 40)) * (.05 + .42 * v * (1.2 - .8 * p)) * big[1] * fade
      P.forEach((q, k) => { const u = k / 127, a = Math.PI * u, w = (this.D.wave[Math.floor(big[2].wave + u * span)] || 0) * high * shake * Math.sin(a) ** .6, d = r + w; q.set(b.x * .4 + Math.cos(a) * d, Math.sin(a) * d * .72 - .1, -7 - 3 * (1 - p) - .3 * age) })
      bar.set(P, k => w * Math.sin(Math.PI * (.04 + .92 * k / 127)) ** .2, (k, c) => c.copy(this.tint(b, p, .8)).multiplyScalar(.35 + 1.1 * v * Math.exp(-age * 1.1)))
    })
  }

  // A star for each start so far. It shines again when a start has its pitch.
  night(s) {
    const S = this.stars, c = this.c, m = this.m ||= new T3.Matrix4(), now = []
    since(this.events, s, .8, (age, [, sal, e]) => { if (!e.soft) now.push([e, sal * Math.exp(-age * 5)]) })
    let n = 0
    for (let i = this.events.length - 1; i >= 0 && n < 400; i--) {
      const [t, sal, e] = this.events[i], age = s - t
      if (age < 0 || e.soft || sal < .1) continue
      let shine = 0
      for (const [q, v] of now) if (q.b === e.b && Math.abs(q.place - e.place) < .02) shine = Math.max(shine, v)
      const a = -Math.PI / 2 + clamp(e.b.x * .06, -.5, .5) + ((e.notes[0]?.[0] ?? 6) % 12 / 12 - .46) * 1.5 + (e.tonal - .5) * .3, h = .1 + e.place * .62, r = 50, z = (.045 + .16 * sal) * (1 + 1.4 * shine) * clamp(age * 5)
      m.makeScale(z, z, z).setPosition(Math.cos(a) * Math.cos(h) * r, Math.sin(h) * r, Math.sin(a) * Math.cos(h) * r)
      S.setMatrixAt(n, m)
      S.setColorAt(n++, c.copy(e.b.dye).lerp(this.white ||= new T3.Color('#fff'), .55).multiplyScalar((.35 + .65 * Math.exp(-age / 14)) * (.4 + .6 * sal) + 2 * shine))
    }
    S.count = n
    S.instanceMatrix.needsUpdate = S.instanceColor.needsUpdate = true
  }

  // Sky, light, haze and view.
  place(s, t, big, after) {
    const L = this.loom, cam = L.camera, U = this.sky.material.uniforms, m = this.mood, sum = m.reduce((a, q) => a + q[t], 0), mix = (k, c) => { c.setRGB(0, 0, 0); MOOD.forEach((q, i) => { const w = m[i][t] / sum; c.r += q[k].r * w; c.g += q[k].g * w; c.b += q[k].b * w }); return c }
    let light = 0, far = 0
    MOOD.forEach((q, i) => { light += q.light * m[i][t] / sum; far += q.far * m[i][t] / sum })
    mix('top', U.top.value); mix('low', U.low.value); mix('sun', this.sun.color)
    // A start lights the sky over its source, a low or a big one all of it.
    const glow = U.glow.value.setRGB(0, 0, 0)
    let wide = 0, x = 0
    since(this.events, s, 1.2, (age, [, sal, e]) => { const v = sal * sal * Math.exp(-age * 4.5) * (.08 + .42 * clamp(1 - e.place * 2.6)); glow.r += e.b.dye.r * v; glow.g += e.b.dye.g * v; glow.b += e.b.dye.b * v; if (v > wide) { wide = v; x = e.b.x } })
    const flood = big ? big[1] * Math.exp(-after * .75) * (1 - Math.exp(-after * 60)) : 0
    if (flood > .01) { const d = big[2].b.dye; glow.r += d.r * flood * .34; glow.g += d.g * flood * .34; glow.b += d.b * flood * .34 }
    U.from.value.set(x * .08, 0, -1).normalize()
    U.wide.value = clamp(wide * 1.6 + flood)
    this.sun.intensity = 2.1 * light * (1 + .5 * flood)
    this.front.intensity = .75 * light
    this.front.color.copy(this.sun.color)
    this.scene.environmentIntensity = .3 * light + .3 * flood
    const haze = this.scene.fog.color.copy(U.low.value)
    haze.r += glow.r * .3; haze.g += glow.g * .3; haze.b += glow.b * .3
    this.water.haze.copy(U.low.value)
    this.water.glow.copy(glow)
    this.water.from.copy(U.from.value)
    const half = Math.tan(cam.fov / 2 * Math.PI / 180), w = this.way, f = L.follow ? {x: at(w.x, s), z: at(w.z, s), near: at(w.near, s)} : {x: 0, z: 0, near: 0}, pull = L.follow && big ? .3 * big[1] * (1 - Math.exp(-after / .6)) * Math.exp(-after / 3) : 0
    const room = this.all.length < 2 ? 4.4 : this.all.length === 2 ? 5.6 : 7, d = Math.max(room * .85 / half, room / half / cam.aspect) * (L.follow ? far : 1) * (1 - f.near) * (1 + pull), up = clamp(.27 + (L.lift - .3) + .1 * pull, .05, 1.5), turn = L.turn + f.x * .02
    cam.position.set(f.x + Math.sin(turn) * Math.cos(up) * d, Math.sin(up) * d + .3, f.z + Math.cos(turn) * Math.cos(up) * d)
    cam.lookAt(f.x, 1.9 + 1.4 * pull, f.z)
    cam.updateMatrixWorld()
    this.sky.position.set(cam.position.x, 0, cam.position.z)
    this.scene.fog.near = d + 2
    this.scene.fog.far = d + 34
    this.water.mesh.material.uniforms.fog.value.set(d + 4, 60, 0, 0)
  }

  peak(D, a, span) { let m = 0; const step = Math.max(1, Math.floor(span / 60)); for (let i = a; i < a + span; i += step) m = Math.max(m, Math.abs(D.wave[i] || 0)); return m }

  // A bar from one point to another.
  bar(kit, a, b, w, r = 1, g = 1, bl = 1, light = 0, h = w) {
    const x = b.x - a.x, y = b.y - a.y, z = b.z - a.z, l = Math.hypot(x, y, z) || 1, o = Math.hypot(x, z) || 1, nx = -z / o, nz = x / o
    kit.raw(x, y, z, -nz * y / l * h, (nz * x - nx * z) / l * h, nx * y / l * h, nx * w, 0, nz * w, a.x, a.y, a.z, r, g, bl, light)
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
