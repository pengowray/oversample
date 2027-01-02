// What the garden works out from the sound, in the order in which the sound comes.
//
// The sound of `HELD_S` seconds is kept, with everything measured in it. `add` puts the
// next part at the end. When there is no more room, the oldest seconds go and all that is
// left moves to the front. So a time in here is in seconds from `this.base`, and what is
// worked out at a moment comes only from the sound up to about 0.2 s after it. The picture
// of a moment is then the same whether the sound before it was played or only read.
// Live sound is worked out up to 0.02 s after it (`reset`).
//
// What `add` takes, for `n` frames of 1/25 s (a row for each frequency, low first):
//   wave     samples at 32 kHz
//   level    [96 rows][n], 0 to 255: how loud each row is
//   keys     [107 semitones][4 n], 0 to 255
//   side     [96][4 n]: where each row is heard, 1 only left, 128 in the middle, 255 only right.
//            0 in a mono sound
//   db       [96][4 n]: how loud each row is, in half dB
//   bands    4 x [4 n], 0 to 1: how loud 100-500, 500-2000, 2000-6000 and 6000-15000 Hz are
//   regions  10 x [n], 0 to 1: BirdNET's kinds of recording
//   section  [16][n], about -1 to 1: alike in the same part of a song
//   low      [n], 0 to 1: thunder
//   kinds    4 x 4 x [n], 0 to 1: tone, harmonics, pulses and noise in each of the 4 bands
//   sources  those that are heard here: {id, name, group, player (Drums, Voice, Strings, Guitar,
//            Keys, Wind or Synth in music, or nothing), and [n] each of 0 to 255: here,
//            stand (how new it is), place (its frequency), tone, stack, pulses, noise; mine
//            [96][n], its part of the level; quick [4 n], 0 to 1, how loud it is; hits: its
//            starts, as [time in s from the sound's start, strength, place, how tonal]; near and
//            echo [n], how near it is and how long its echo is, 0 where that is not known}
//   alike    what sound some of the starts are, as [source, time, values] (again.js)
import {noteNames} from './chords.js'
import {KEYS, RATE, ROWS, TAU, clamp, hzOfKey, lerp, since, spread} from './kit.js'
import {again} from './again.js'
import {SECTION} from './listen.js'

export const HELD_S = 40, FPS = 25, T = HELD_S * FPS, S = HELD_S * RATE, WAVE_RATE = 32000
// Kept before the moment shown: what a start has made is gone by then.
const BEHIND_S = 10
// A start is looked at when this much of the sound after it is there.
const LAG_S = .16
// The same in live sound, which can't wait: a start can then come with a later part, and what
// it makes begins at once.
const LIVE_LAG_S = .02
// A source has its place in the water until it has not been heard for this long. Less than
// what is read before a jump (BEFORE_S in app.js), so that a jump finds the same sources.
const LEAVES_S = 7.5
// How long the sources take to go to other places when one has come or gone.
const MOVES_S = 1.4
// Live, they go this much after it. A new source is not drawn before that.
const SOON_S = .5
// An instrument's notes are as large as they are next to its loudest of this long. All of that is
// read before a jump (BEFORE_S in app.js).
const FULL_S = 7
// Two starts of one instrument are at least this far apart, and a note is new when it gets this
// much louder within `RISE` steps.
const APART_S = .09, RISE = 10, NEW = .38
// Voices and drums have their starts from listen.js. Those of the other instruments are often at the
// same moment as a drum or a voice, which is then louder and has the start for itself.
export const hasNotes = s => s.group === 'Music' && s.player !== 'Drums' && s.player !== 'Voice'
const KINDS = ['tone', 'stack', 'pulses', 'noise'], CURVES = ['here', 'stand', 'place', 'near', 'echo', ...KINDS]
// How high the 4 kinds usually are when that is the kind of the sound.
const USUAL = [.12, .75, .19, .3]
// How much of the sound a rhythm is found in.
const BEATS_S = 8
// A plant leans to where its starts of this long were heard.
const LEANS_S = 7
// How often the view chooses what it looks at, and how often there can be a big moment.
const LOOK_S = 2.4, BIG_S = 6
// How far back the farthest source is.
const BACK = 6
// The ways out from a ring: directions, those of them that are worked out, steps, and the
// steps while they are worked out.
const LABELS = 192, WAYS = 96, STEPS = 64, FINE = 130, OUT = 15, ARCHES = 9
const mirror = x => 1 - Math.abs(2 * (x - Math.floor(x)) - 1)
// Which row of the levels each semitone is in, and which of the 4 bands a frequency.
const rowOf = Array.from({length: KEYS}, (_, k) => clamp(Math.round(Math.log(hzOfKey(k) / 100) / Math.log(150) * (ROWS - 1)), 0, ROWS - 1))
const bandOf = hz => hz < 500 ? 0 : hz < 2000 ? 1 : hz < 6000 ? 2 : 3
// Each kind of source brings its own kind of recording with it.
const OWN = {Insects: 0, Music: 1, 'Weather and water': 2, Mammals: 4, Machines: 5, Birds: 6, People: 8, Frogs: 8}
const smooth = x => { x = clamp(x); return x * x * (3 - 2 * x) }

// ---- where the rings go ----

// The kinds of source in the order in which they stand around the water, from the front to the
// left, back and right. So music is at the left and animals are at the right in every
// recording, and where a source stands depends only on which others are there.
const AROUND = ['People', 'Voice', 'Guitar', 'Bass', 'Keys', 'Piano', 'Organ', 'Bells', 'Strings', 'Wind', 'Woodwind', 'Brass', 'Synth', 'Music', 'Drums', 'Machines', 'Weather and water', '', 'Insects', 'Frogs', 'Mammals', 'Birds']
const homeOf = ({group, player}) => Math.max(0, AROUND.indexOf(player || group))
// How many parts the ring of a kind has, and how many times the frequencies go around it.
const PARTS = {Insects: [96, 4], 'Weather and water': [96, 3], Frogs: [48, 2], Mammals: [48, 2], Machines: [48, 2], Drums: [48, 2], Bass: [48, 2]}

// The ring is turned so that each plant has a place of its own from left to right: with 4 at the
// corners, two of them hid the other two.
const TURNED = {4: 61, 5: 36, 6: 45, 7: 49}

function places(n) {
  if (n < 2) return [[0, 0]]
  if (n === 2) return [[4, 0], [-4, 0]]
  const mid = n > 5 ? 1 : 0, m = n - mid
  return [...Array.from({length: m}, (_, i) => { const a = (i + .5) / m * TAU + Math.PI / 2 + (TURNED[n] || 0) / 360 * TAU; return [5.6 * Math.cos(a), 3.6 * Math.sin(a)] }), ...(mid ? [[0, .2]] : [])]
}
// The places for `n` sources, the sizes of their rings and the ways out from them. They are
// worked out once.
const waters = []
function waterOf(n) {
  if (waters[n]) return waters[n]
  const P = places(n), c = [0, 1].map(k => P.reduce((a, p) => a + p[k], 0) / n)
  P.forEach(p => { p[0] -= c[0]; p[1] -= c[1] })
  const W = P.map(() => 1 / n), r = sizes(P, W)
  return waters[n] = {P, r, tables: null, work: flow(P, W, r)}
}
// Which place each of `all` has. They are in the order of AROUND, and go around the ring in that
// order, turned so that they are nearest to where their kinds stand. Of more than 5, the first
// is in the middle.
function placed(all) {
  const n = all.length, {P} = waterOf(n), mid = n > 5 ? 1 : 0, m = n - mid, Q = []
  if (mid) Q[0] = m
  const far = k => { let q = 0; for (let i = 0; i < m; i++) { const a = (homeOf(all[i + mid].s) + .5) / AROUND.length * TAU + Math.PI / 2, p = P[(i + k) % m]; q += (p[0] - 5.6 * Math.cos(a)) ** 2 + (p[1] - 3.6 * Math.sin(a)) ** 2 } return q }
  let best = 0
  for (let k = 1; k < m; k++) if (far(k) < far(best) - 1e-6) best = k
  for (let i = 0; i < m; i++) Q[i + mid] = (i + best) % m
  return Q
}

// For each source and direction, the way from its ring outwards: across the lines on
// which the mean of log(distance) has one value.
// `W`: the weight of each, 1 in all. One that is seldom heard bends the lines little.
function sizes(P, W) {
  const n = P.length, near = n < 2 ? 5 : Math.min(...P.flatMap((a, i) => P.slice(i + 1).map(b => Math.hypot(a[0] - b[0], a[1] - b[1]))))
  return P.map((_, i) => Math.min(2.1, near * .36) * (.6 + .4 * Math.min(1, W[i] * n)))
}
// Gives control back from time to time, so that a new source doesn't stop the picture.
function* flow(P, W, r) {
  const n = P.length, rest = P.map((a, i) => P.reduce((m, b, j) => i === j ? m : m + W[j] * Math.log(Math.hypot(a[0] - b[0], a[1] - b[1])), 0))
  // All rings begin at one size. In the first part of the way each comes to the value
  // that all have, so that they meet.
  const first = rest.map((q, i) => q + W[i] * Math.log(r[i])), from = Math.max(...first), to = Math.log(OUT)
  const px = Float64Array.from(P, p => p[0]), pz = Float64Array.from(P, p => p[1]), w = Float64Array.from(W)
  const all = new Float32Array(n * WAYS * FINE * 2), moved = new Float32Array(FINE)
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < WAYS; j++) {
      let x = px[i] + r[i] * Math.cos(j / WAYS * TAU), z = pz[i] + r[i] * Math.sin(j / WAYS * TAU)
      for (let k = 0; k < FINE; k++) {
        const want = from + (to - from) * k / (FINE - 1) + (first[i] - from) * Math.max(0, 1 - k / FINE / .25) ** 2, x0 = x, z0 = z
        for (let q = 0; q < 2; q++) {
          // The value at this point, and the way in which it rises.
          let sum = 0, gx = 0, gz = 0
          for (let s = 0; s < n; s++) { const u = x - px[s], v = z - pz[s], d = u * u + v * v + 1e-9; sum += w[s] * Math.log(d); gx += w[s] * u / d; gz += w[s] * v / d }
          const l = (want - sum / 2) / (gx * gx + gz * gz + 1e-4)
          const m = Math.sqrt(gx * gx + gz * gz) * Math.abs(l), c = m > .3 ? .3 / m : 1
          x += l * gx * c; z += l * gz * c
        }
        const e = ((i * WAYS + j) * FINE + k) * 2
        all[e] = x; all[e + 1] = z
        if (k) moved[k] += Math.sqrt((x - x0) ** 2 + (z - z0) ** 2)
      }
      if (j % 8 === 7) yield
    }
  }
  // The steps are chosen so that the parts go the same way in each, on average.
  for (let k = 1; k < FINE; k++) moved[k] += moved[k - 1]
  const tables = P.map(() => new Float32Array(LABELS * (STEPS + 1) * 2)), per = LABELS / WAYS
  // Two ways that go past another source on its two sides: there is none between them.
  const apart = Array.from({length: n * WAYS}, (_, q) => { const i = Math.floor(q / WAYS), end = j => ((i * WAYS + j % WAYS) * FINE + FINE - 1) * 2, a = end(q), b = end(q % WAYS + 1); return Math.hypot(all[a] - all[b], all[a + 1] - all[b + 1]) > 3 })
  for (let s = 0, k = 0; s <= STEPS; s++) {
    while (k < FINE - 1 && moved[k] < moved[FINE - 1] * s / STEPS) k++
    // Between two of the fine steps, and between two of the ways.
    const f = k ? clamp((moved[FINE - 1] * s / STEPS - moved[k - 1]) / (moved[k] - moved[k - 1] || 1)) : 0
    const at = (i, j, c) => { const e = ((i * WAYS + j % WAYS) * FINE + k) * 2 + c; return k ? lerp(all[e - 2], all[e], f) : all[e] }
    for (let i = 0; i < n; i++) for (let j = 0; j < LABELS; j++) for (let c = 0; c < 2; c++) {
      const a = Math.floor(j / per)
      tables[i][(j * (STEPS + 1) + s) * 2 + c] = lerp(at(i, a, c), at(i, a + 1, c), apart[i * WAYS + a] ? 0 : j / per - a)
    }
    if (s % 16 === 15) yield
  }
  return tables
}

// ---- the sound and what is worked out from it ----

export class Follow {
  // `owner`: who draws it. `begin(f)`: all sound is forgotten, and `f(length, rows)` makes an
  // array that moves along with the window of sound. `dress(b)`, `leave(b)`: a source has come,
  // and will not be drawn any more. `named(b, at)`: it has another name from `at` on.
  // `room(layout)`: the sources have new places. `more(a, b, from, to)`: frames `a` to `b` have
  // their sound, and frames `from` to `to` their starts.
  constructor(owner) { this.owner = owner }

  // Forget all sound. The next part begins `base` seconds into the sound. `slower`: how many
  // times slower than it was the sound is, for bats. `live`: the sound comes in now.
  reset(base = 0, slower = 1, live = false) {
    this.lag = live ? LIVE_LAG_S : LAG_S
    for (const b of this.all || []) this.owner.leave(b)
    this.held = []
    const f = (n, rows = 1) => this.keep(new Float32Array(n * rows), rows), u = (n, rows) => this.keep(new Uint8Array(n * rows), rows)
    this.D = {base, slower, fps: FPS, waveRate: WAVE_RATE, wave: f(HELD_S * WAVE_RATE), level: u(T, ROWS), keys: u(S, KEYS), side: u(S, ROWS), db: u(S, ROWS), bands: [0, 1, 2, 3].map(() => f(S)), regions: Array.from({length: 10}, () => f(T)), low: f(T), names: f(T, 12), section: f(T, SECTION), kinds: KINDS.map(() => [0, 1, 2, 3].map(() => f(T)))}
    this.all = []
    this.events = []
    this.big = []
    // The starts of the sound so far, for the stars.
    this.seen = []
    this.mood = this.D.regions.map(() => f(T)); this.heard = this.D.regions.map(() => f(T))
    this.way = {x: f(S), z: f(S), near: f(S)}
    // Up to where everything is worked out: frames of sound, and of what starts make.
    this.end = 0; this.done = 0
    this.last = {top: .35, time: 0, mean: 0, now: null, only: null, p: {x: 0, z: 0, near: 0}, v: {x: 0, z: 0, near: 0}, to: {x: 0, z: 0, near: 0}, set: null, score: []}
    this.layouts = []
    // The first moment, in seconds of the whole sound, that can still be drawn: `arrange` has
    // dropped the sources, places and names that only the moments before it need.
    this.kept = -Infinity
    this.work = null
    this.drawn = false
    this.owner.begin(f)
  }

  keep(a, rows = 1) { this.held.push([a, rows]); return a }

  // Seconds of the whole sound up to which a picture can be drawn.
  get ready() { return this.D ? this.D.base + this.done / RATE : 0 }

  // Takes the oldest seconds away.
  shift(by) {
    const D = this.D
    for (const [a, rows] of this.held) { const w = a.length / rows, n = Math.round(w / HELD_S * by); for (let r = 0; r < rows; r++) a.copyWithin(r * w, r * w + n, (r + 1) * w).fill(0, (r + 1) * w - n, (r + 1) * w) }
    D.base += by
    this.end -= by * FPS
    this.done -= by * RATE
    this.last.time -= by
    for (const e of this.events) { e[0] -= by; e[2].t -= by; e[2].wave -= by * WAVE_RATE }
    const old = e => e[0] < -BEHIND_S
    this.events = this.events.filter(e => !old(e))
    // The last one is needed for how much the next has to be over it.
    for (const b of this.big) b[0] -= by
    this.big = this.big.filter((b, i) => !old(b) || i === this.big.length - 1)
    for (const l of this.layouts) l.at -= by
    for (const b of this.all) {
      // A stroke that began earlier begins at 0 now. Its end is kept at its beginning.
      const n = by * RATE, L = b.line, w = L.now, held = Math.max(0, L.ends[L.from[n]] - n)
      for (const a of [L.from, L.ends]) { a.copyWithin(0, n).fill(0, S - n); for (let t = 0; t < S - n; t++) a[t] = Math.max(0, a[t] - n) }
      L.ends[0] = held
      w.start = Math.max(0, w.start - n); w.end = Math.max(0, w.end - n)
      b.hits = b.hits.filter(e => !old(e))
      b.events = b.events.filter((e, i) => e.t >= -BEHIND_S || i >= b.events.length - 14)
      b.next -= by * RATE; b.begun -= by * RATE; b.last -= by; b.was -= by; b.heardAt -= by
      if (b.left !== null) b.left -= by
      for (const q of b.alike) q[0] -= by
      for (const q of b.sounds) q.of = q.of.filter(e => e.t >= -BEHIND_S)
      b.sounds = b.sounds.filter(q => q.of.length)
      for (const h of b.todo) h[0] -= by
    }
  }

  // `now`: the moment shown, in seconds of the whole sound.
  add(c, now = Infinity) {
    const D = this.D, n = c.n
    if (this.end + n > T) this.shift(clamp(Math.floor(Math.min(now - D.base - BEHIND_S, this.end / FPS - BEHIND_S)), Math.ceil((this.end + n - T) / FPS), HELD_S))
    const a = this.end, b = a + n
    const put = (to, from, rows, w, at, m) => { for (let r = 0; r < rows; r++) to.set(from.subarray(r * m, (r + 1) * m), r * w + at) }
    D.wave.set(c.wave.subarray(0, Math.min(c.wave.length, D.wave.length - a * WAVE_RATE / FPS)), a * WAVE_RATE / FPS)
    put(D.level, c.level, ROWS, T, a, n)
    put(D.keys, c.keys, KEYS, S, a * 4, n * 4)
    put(D.side, c.side, ROWS, S, a * 4, n * 4)
    put(D.db, c.db, ROWS, S, a * 4, n * 4)
    noteNames(c.keys, n, (i, f, v) => { D.names[i * T + a + f] = v })
    c.bands.forEach((q, i) => D.bands[i].set(q, a * 4))
    c.regions.forEach((q, i) => D.regions[i].set(q, a))
    if (c.section) for (let i = 0; i < SECTION; i++) D.section.set(c.section.subarray(i * n, i * n + n), i * T + a)
    D.low.set(c.low, a)
    c.kinds.forEach((k, i) => k.forEach((q, j) => D.kinds[i][j].set(q, a)))
    for (const s of c.sources) {
      let q = this.all.find(q => q.s.id === s.id)
      if (!q) q = this.come(s, a)
      else {
        // BirdNET can become surer of a name.
        const other = q.names.at(-1)[1] !== s.name
        if (other) q.names.push([D.base + a / FPS, s.name])
        if (other || q.left !== null) { q.left = null; this.changed(a / FPS) }
      }
      for (const k of CURVES) if (s[k]) q.s[k].set(s[k], a)
      put(q.s.mine, s.mine, ROWS, T, a, n)
      q.s.quick.set(s.quick, a * 4)
      for (const [t, ...e] of s.hits) q.todo.push([t - D.base, ...e])
      q.heardAt = b / FPS
    }
    this.end = b
    // What it made is there until the picture is at this moment (`arrange`).
    for (const q of this.all) if (q.left === null && b / FPS - q.heardAt > LEAVES_S) { q.left = a / FPS; this.changed(a / FPS) }
    this.notes(a * 4, b * 4)
    const done = Math.max(this.done, Math.floor((b / FPS - this.lag) * RATE))
    this.stand(done)
    this.moods(a, b)
    this.look(this.done, done)
    for (const [id, t, v] of c.alike || []) this.all.find(q => q.s.id === id)?.alike.push([t - D.base, v])
    this.sounds()
    this.owner.more(a, b, Math.floor(this.done / 4), Math.floor(done / 4))
    this.done = done
  }

  // A source that was not there before.
  come(s, a) {
    const first = this.held.length
    const u = rows => this.keep(new Uint8Array(rows * T), rows), f = (rows = 1) => this.keep(new Float32Array(rows * S), rows)
    const own = {id: s.id, name: s.name, group: s.group, player: s.player, mine: u(ROWS), quick: f()}
    for (const k of CURVES) own[k] = u(1)
    const [count, fold] = PARTS[s.player || s.group] || [72, 3], part = Array.from({length: count}, (_, j) => mirror(j / count * fold)), wide = KEYS / clamp(Math.floor(count / fold / 2), 1, KEYS) / 2 + .5
    const K = f(KEYS), reach = part.map(p => { const c = p * (KEYS - 1); return [Math.max(0, Math.ceil(c - wide)), Math.min(KEYS - 1, Math.floor(c + wide))] })
    const b = {
      s: own, count, fold, part, K, S,
      band: part.map(p => bandOf(hzOfKey(p * (KEYS - 1)))),
      loud: (j, t) => { let m = 0; for (let k = reach[j][0]; k <= reach[j][1]; k++) m = Math.max(m, K[k * S + t]); return m },
      line: {key: f(), loud: f(), from: new Int32Array(S), ends: new Int32Array(S), now: {was: -1, quiet: 99, start: a * 4, end: 0}},
      quick: f(), top: f(), full: f(), mark: f(), pres: f(), focus: f(), heat: f(), level: [f(), f(), f()], used: [f(), f(), f()], turned: f(), usual: f(),
      sums: [0, 1e-6], petals: [0, 0, 0], events: [], hits: [], todo: [], alike: [], sounds: [], next: a * 4, was: a / FPS, begun: a * 4, last: -9, heardAt: 0, left: null, names: [[this.D.base + a / FPS, s.name]],
      x: 0, z: 0, size: 1, side: 1,
    }
    b.kindAt = (j, sec) => { const m = clamp(Math.floor(sec * FPS), 0, T - 1); let q = 0, top = -1; for (let k = 0; k < 4; k++) { const v = (this.slow(this.D.kinds[k][b.band[j]], sec) + own[KINDS[k]][m] / 255) / USUAL[k]; if (v > top) { top = v; q = k } } return q }
    b.arrays = new Set(this.held.slice(first))
    this.all.push(b)
    this.owner.dress(b)
    this.changed(a / FPS)
    return b
  }

  // A value of 25 a second, between two of its frames.
  slow(q, s) { const x = clamp(s * FPS - .5, 0, T - 1.001), k = Math.floor(x); return lerp(q[k], q[k + 1], x - k) }

  // ---- where the sources are ----

  // Places for the sources that are there from `at` on. They depend only on which those are.
  changed(at) {
    const name = b => b.names.at(-1)[1], all = this.all.filter(b => b.left === null).sort((a, b) => homeOf(a.s) - homeOf(b.s) || (name(a) < name(b) ? -1 : 1)), n = all.length, last = this.layouts.at(-1)
    if (last && last.n === n && all.every((b, i) => last.all[i] === b)) return
    // The lines of a layout take some time to work out. Live, it is needed at once.
    if (this.lag < LAG_S && this.drawn) at += SOON_S
    const water = n ? waterOf(n) : {tables: []}, Q = n ? placed(all) : [], of = new Map()
    all.forEach((b, i) => { const k = Q[i], [x, z] = water.P[k]; b.goal = {x, z, size: water.r[k], side: x < -.5 ? -1 : x > .5 || homeOf(b.s) * 2 > AROUND.length ? 1 : -1, get table() { return water.tables[k] }}; of.set(b, b.goal) })
    const l = {at, all, of, n, water}
    // Two that come together move once.
    if (last?.at > at - .1) l.at = this.layouts.pop().at
    this.layouts.push(l)
    this.owner.room(l)
  }

  // Goes on with the lines of a layout that is needed later, for `ms` or until it is needed.
  prepare(s, ms) {
    const from = performance.now()
    for (const l of this.layouts) while (!l.water.tables) {
      const {done, value} = l.water.work.next()
      if (done) { l.water.tables = value; l.water.work = null } else if (l.at > s && performance.now() - from > ms) return
    }
  }

  // Where each source is at `s`. On the way to its place in a new layout, it starts from where
  // it was, which can be on the way too.
  arrange(s) {
    this.drawn = true
    const {base} = this.D, drop = at => { this.kept = Math.max(this.kept, base + at) }
    for (const b of this.all.filter(b => b.left !== null && s > b.left + MOVES_S)) { drop(b.left + MOVES_S); this.all.splice(this.all.indexOf(b), 1); this.held = this.held.filter(a => !b.arrays.has(a)); this.owner.leave(b) }
    if (!this.layouts.length) this.changed(-1e6)
    const L = this.layouts, way = l => smooth((s - l.at) / MOVES_S), i = Math.max(0, L.findLastIndex(l => l.at <= s))
    let from = i
    while (from && way(L[from]) < 1) from--
    if (from) drop(L[from].at + MOVES_S)
    L.splice(0, from)
    this.prepare(s, 2)
    while (!L[0].water.tables) this.prepare(Infinity, 0)
    const now = i - from
    this.lay = L[now]; this.lain = L[now - 1]; this.laid = this.lain ? way(L[now]) : 1
    // How many sources there are, between two layouts too.
    this.count = L[0].n
    for (let k = 1; k <= now; k++) this.count = lerp(this.count, L[k].n, way(L[k]))
    for (const b of this.all) {
      let q = null
      for (let k = 0; k <= now; k++) {
        const to = L[k].of.get(b)
        if (!to) continue
        if (!q) { q = to; b.x = to.x; b.z = to.z; b.size = to.size; b.side = to.side; b.table = to.table; continue }
        const u = way(L[k])
        for (const c of ['x', 'z', 'size', 'side']) b[c] = lerp(b[c], to[c], u)
        const next = to.table, o = b.own ||= new Float32Array(next.length), was = b.table
        for (let e = 0; e < o.length; e++) o[e] = was[e] + (next[e] - was[e]) * u
        b.table = o
      }
      // One that comes later.
      if (!q) {
        const l = L.find(l => l.of.has(b)), to = l?.of.get(b) || b.goal
        while (l && !l.water.tables) this.prepare(Infinity, 0)
        b.x = to.x; b.z = to.z; b.size = to.size; b.side = to.side; b.table = to.table
      }
      // One that is far away is further back.
      b.far = this.afar(b, s); b.back = BACK * b.far; b.z -= b.back
      while (b.names[1]?.[0] <= s + base) { b.names.shift(); drop(b.names[0][0] - base); b.s.name = b.names[0][1]; this.owner.named(b, b.names[0][0]) }
    }
  }

  // A point of a source's flow: `a` its direction in turns, `u` how far, 0 to 1.
  go(b, a, u, out) {
    const Q = b.table, W = STEPS + 1, x = (a - Math.floor(a)) * LABELS, j = Math.floor(x) % LABELS, f = x - Math.floor(x), y = clamp(u) * STEPS, k = Math.min(STEPS - 1, Math.floor(y)), g = y - k
    const p = (j * W + k) * 2, q = ((j + 1) % LABELS * W + k) * 2
    let ax = Q[p] + (Q[p + 2] - Q[p]) * g, az = Q[p + 1] + (Q[p + 3] - Q[p + 1]) * g, bx = Q[q] + (Q[q + 2] - Q[q]) * g, bz = Q[q + 1] + (Q[q + 3] - Q[q + 1]) * g
    // Where the ways of two neighbours part, a point keeps to the nearer one.
    if (Math.hypot(ax - bx, az - bz) > 1.6) { if (f < .5) { bx = ax; bz = az } else { ax = bx; az = bz } }
    out[0] = ax + (bx - ax) * f
    // Its rings begin where it is, and meet the others where they always do.
    out[1] = az + (bz - az) * f - b.back * (1 - clamp(u)) ** 2
  }

  // ---- the notes of each source ----

  notes(a, b) {
    const {keys} = this.D, all = this.all, N = all.length, fall = Math.exp(-1 / RATE / .1), hold = Math.exp(-1 / RATE / .14), hold2 = Math.exp(-1 / RATE / .12)
    for (let t = a; t < b; t++) {
      const m = t >> 2
      for (const q of all) for (let k = 0; k < KEYS; k++) q.K[k * S + t] = t ? q.K[k * S + t - 1] * fall : 0
      // Each source's part of each semitone. What no source has goes to all of them.
      for (let k = 0; k < KEYS; k++) {
        const v = keys[k * S + t]
        if (!v) continue
        let sum = 0
        for (const q of all) sum += q.s.mine[rowOf[k] * T + m]
        for (const q of all) { const w = v / 255 * q.s.here[m] / 255 * (sum > 24 ? q.s.mine[rowOf[k] * T + m] / sum : 1 / N); if (w > q.K[k * S + t]) q.K[k * S + t] = w }
      }
    }
    for (const q of all) {
      const quick = q.s.quick
      for (let t = a; t < b; t++) {
        q.quick[t] = Math.max(quick[t], t ? q.quick[t - 1] * hold : 0)
        q.turned[t] = (t ? q.turned[t - 1] : 0) + q.quick[t] ** 1.5 * 5 / RATE
        for (let r = 0; r < 3; r++) {
          // How much of each register the source has had so far, so that a stem comes up
          // when it is first heard there, and how loud it is there now.
          let m = 0
          for (let k = r * 36; k < Math.min(KEYS, (r + 1) * 36); k++) m = Math.max(m, q.K[k * S + t])
          const u = t ? q.used[r][t - 1] : 0
          q.used[r][t] = m > .3 ? u + (m - u) * .06 : u
          q.level[r][t] = Math.max(this.D.bands[bandOf(hzOfKey(r * 36 + 18))][t] * quick[t], t ? q.level[r][t - 1] * hold2 : 0)
        }
        this.pitch(q, t)
        q.sums[0] += q.line.loud[t] * q.line.key[t]; q.sums[1] += q.line.loud[t]
        q.usual[t] = q.sums[0] / q.sums[1]
        let m = 0
        for (let k = 0; k < KEYS; k++) m = Math.max(m, q.K[k * S + t])
        q.top[t] = m
        // The loudest of the last seconds, which counts less the longer ago it was.
        for (let i = 0; i < FULL_S * RATE && i <= t; i += 4) m = Math.max(m, q.top[t - i] * (1 - i / FULL_S / RATE))
        q.full[t] = m
      }
      if (hasNotes(q.s)) this.begins(q, b)
    }
  }

  // The starts of an instrument's notes, up to frame `b`: a semitone gets louder in the whole
  // sound, and in what the instrument has of it.
  begins(q, b) {
    const {keys} = this.D, {K, full} = q, wait = this.lag < LAG_S ? 2 : 8, rise = (k, t) => K[k * S + t] - K[k * S + t - RISE]
    for (let t = Math.max(q.begun, RISE + 1); t < b - wait; t++) {
      if (t / RATE - q.last < APART_S || full[t] < .06) continue
      let best = -1, much = 0
      for (let k = 0; k < KEYS; k++) {
        const v = K[k * S + t]
        if (v < NEW * full[t] || v < (K[(k - 1) * S + t] || 0) || v < (K[(k + 1) * S + t] || 0) || rise(k, t) < NEW * full[t] || rise(k, t - 1) >= NEW * full[t - 1] || keys[k * S + t] - keys[k * S + t - RISE] < 30) continue
        // How loud it gets.
        let m = v
        for (let i = 1; i <= wait; i++) m = Math.max(m, K[k * S + t + i])
        if (m > much) { much = m; best = k }
      }
      if (best < 0) continue
      const at = Math.max(0, t - 2) / RATE
      q.last = t / RATE
      if (q.todo.some(h => Math.abs(h[0] - at) < APART_S) || q.hits.some(([h, , e]) => !e.soft && Math.abs(h - at) < APART_S)) continue
      q.todo.push([at, clamp(much / full[t]) * lerp(.4, 1, clamp(full[t] / .6)), rowOf[best] / (ROWS - 1), 1])
    }
    q.begun = Math.max(q.begun, b - wait)
  }

  // Where the sound of rows `from` to `to` in columns `a` to `b` is heard, -1 left to 1 right.
  // Null in a mono sound. What sounded before, in the columns from `was` on,
  // is taken away: a soft note beside a loud voice is not where the voice is.
  heardAt(from, to, a, b, was = -1) {
    const {side, db} = this.D, sum = (a, b, out) => {
      for (let t = Math.max(0, a); t < b; t++) for (let r = from; r < to; r++) {
        const q = side[r * S + t]
        if (!q) return null
        const p = (q - 128) / 127, v = 10 ** (db[r * S + t] / 20) / (b - a)
        out[0] += v * (1 - p) ** 2; out[1] += v * (1 + p) ** 2
      }
      return out
    }
    from = Math.max(0, from); to = Math.min(ROWS, to); b = Math.min(b, this.end * 4)
    const now = a < b ? sum(a, b, [0, 0]) : null
    if (!now) return null
    const all = now[0] + now[1], old = was >= 0 && sum(was, was + 3, [0, 0])
    // Only where there is enough left.
    if (old && old[0] + old[1] < .7 * all) for (const i of [0, 1]) now[i] = Math.max(0, now[i] - old[i])
    const [l, r] = now.map(Math.sqrt)
    return l + r ? (r - l) / (r + l) : 0
  }

  // How far a plant leans to the left or right, -1 to 1: to where its starts of the last
  // seconds were heard.
  leans(b, s) {
    let x = 0, sum = .25
    since(b.hits, s, LEANS_S, (age, [, sal, e]) => { if (e.side === null) return; const w = (.1 + sal) * (1 - Math.exp(-age * 9)) * Math.exp(-age / 1.8) * clamp((LEANS_S - age) * 2); x += w * e.side; sum += w })
    return x / sum
  }

  // The strongest semitone, which keeps to a line where it can, with how loud it is.
  pitch(b, t) {
    const {key, loud, from, ends, now: w} = b.line, K = b.K
    from[t] = w.start
    let k = -1, top = .12
    for (let q = 0; q < KEYS; q++) { const v = K[q * S + t]; if (v < .2) continue; const g = v - (w.was >= 0 && w.quiet < 12 ? Math.min(.3, Math.abs(q - w.was) * .025) : 0); if (g > top) { top = g; k = q } }
    if (k < 0) { w.quiet++; key[t] = w.was; return }
    // Between two semitones, by how loud the ones beside it are.
    const a = K[(k - 1) * S + t] || 0, d = K[(k + 1) * S + t] || 0, c = K[k * S + t], fine = k + (d - a) / (a + d + c + .01) * .5
    // It glides to a pitch nearby. A jump begins a new stroke.
    const glide = w.quiet < 5 && Math.abs(fine - w.was) < 3.2
    key[t] = glide ? w.was + (fine - w.was) * .35 : fine
    loud[t] = c
    if (!glide) w.start = t
    from[t] = w.start
    ends[w.start] = w.end = t + 1
    w.was = key[t]
    w.quiet = 0
  }

  // The loudest semitones that are peaks, 6 at most, as [key, level].
  chord(K, t) {
    const out = []
    for (let k = 0; k < KEYS; k++) { const v = K[k * S + t]; if (v > .38 && v >= (K[(k - 1) * S + t] || 0) && v > (K[(k + 1) * S + t] || 0)) out.push([k, v]) }
    return out.sort((a, b) => b[1] - a[1]).slice(0, 6).sort((a, b) => a[0] % 12 - b[0] % 12 || a[0] - b[0])
  }

  // The sample at which a picture of the wave begins: where it goes up through 0 before
  // its highest peak, so that a steady sound stands still.
  trigger(s) {
    const a = this.D.wave, from = clamp(Math.floor(s * WAVE_RATE) - 700, 1, a.length - 2), to = Math.min(a.length - 2, from + 640)
    let top = from
    for (let i = from; i < to; i++) if (a[i] > a[top]) top = i
    while (top > from && a[top] > 0) top--
    return top
  }

  // ---- how much each start stands out ----

  stand(done) {
    const D = this.D, fresh = [], W = this.last
    for (const b of this.all) {
      b.todo.sort((p, q) => p[0] - q[0])
      // A sound that goes on without a new start sends out a faint ring every 0.6 s.
      for (; b.next < done; b.next += 2) {
        const t = b.next / RATE, m = b.next >> 2
        while (b.todo.length && b.todo[0][0] <= t) { const [h, p, place, tonal] = b.todo.shift(); if (h >= 0) fresh.push(this.start(b, h, p, place, tonal, false)); b.was = Math.max(b.was, h) }
        if (t - b.was > .6 && b.s.here[m] > 150 && b.s.quick[b.next] > .22) { fresh.push(this.start(b, t, .3, b.s.place[m] / 255, 0, true)); b.was = t }
      }
    }
    // Next to the strongest of the last seconds, of any source.
    fresh.sort((a, b) => a.t - b.t)
    for (const e of fresh) {
      W.top = Math.max(.35, W.top * Math.exp(-Math.max(0, e.t - W.time) / 6)); W.time = e.t
      e.sal = e.soft ? .1 : clamp(.16 * e.p + clamp(e.raw / Math.max(W.top, e.raw)) ** 1.35 * clamp(.4 + e.raw) * .9)
      W.top = Math.max(W.top, e.raw)
      const one = [e.t, e.sal, e], i = clamp(Math.max(this.done, Math.ceil(e.t * RATE)), 0, S - 1)
      this.events.push(one); e.b.hits.push(one)
      e.b.mark[i] = Math.max(e.b.mark[i], e.sal)
      if (!e.soft && e.sal >= .1) { this.seen.push({at: D.base + e.t, sal: e.sal, place: e.place, tonal: e.tonal, note: e.notes[0]?.[0] ?? 6, x: e.b.goal.x, dye: e.b.dye, b: e.b}); if (this.seen.length > 400) this.seen.shift() }
    }
    this.events.sort((a, b) => a[0] - b[0])
    // How much of the attention each source has. It rises at once.
    const fall = Math.exp(-1 / RATE / 1.1), slow = 1 - Math.exp(-1 / RATE / 2.5), loud = i => (D.bands[0][i] + D.bands[1][i] + D.bands[2][i] + D.bands[3][i]) / 4
    // As if the sound before the first part had been as loud as that is.
    if (!this.done) { for (let i = 0; i < done; i++) W.mean += loud(i) / done }
    let k = fresh.findIndex(e => !e.soft)
    for (let i = this.done; i < done; i++) {
      let sum = .03
      for (const b of this.all) { b.pres[i] = Math.max(b.mark[i], i ? b.pres[i - 1] * fall : 0); sum += b.pres[i] ** 2 }
      for (const b of this.all) { const own = b.pres[i] + .06 * b.quick[i]; b.focus[i] = own * own / sum * Math.min(1, .35 + own) }
      // The big moments: far over the last seconds in loudness, and not soon after another.
      while (k >= 0 && k < fresh.length && Math.ceil(fresh[k].t * RATE) <= i) {
        const e = fresh[k++], at = D.base + e.t, gap = e.t - (this.big.at(-1)?.[0] ?? -99)
        if (e.soft || at < 1.5) continue
        let peak = 0
        for (let j = i; j < Math.min(S, i + 12); j++) peak = Math.max(peak, loud(j))
        const score = (peak - W.mean) * (.4 + .6 * e.sal)
        // The first one in each BIG_S of the sound that is not much under those before it.
        W.score = W.score.filter(q => at - q[0] < BIG_S)
        const over = W.score.every(q => score > .8 * q[1]), turn = q => Math.floor(q / BIG_S)
        W.score.push([at, score])
        if (score > .5 && gap > BIG_S / 2 && over && turn(at) !== turn(at - gap)) this.big.push([e.t, clamp(score * 1.6), e, Array.from({length: ARCHES}, (_, a) => { let m = 0; for (let k = Math.floor(a / ARCHES * KEYS); k < (a + 1) / ARCHES * KEYS; k++) for (const q of this.all) m = Math.max(m, q.K[k * S + Math.min(S - 1, i + 4)]); return m })])
      }
      W.mean += (loud(i) - W.mean) * slow
    }
  }

  // One start, and what it makes.
  start(b, t, p, place, tonal, soft) {
    const f = Math.min(S - 1, Math.ceil(t * RATE) + 3), before = b.events.slice(-14).filter(e => t - e.t < 7 && !e.soft)
    const same = before.reduce((a, e) => a + Math.exp(-(t - e.t) / 2.2) * Math.exp(-Math.abs(place - e.place) * 9) * Math.exp(-Math.max(0, p - e.p) * 3), 0), last = before.at(-1), rest = last ? Math.min(1, (t - last.t) / 2.5) : 1
    const m = Math.min(T - 1, Math.floor(t * FPS) + 1), raw = soft ? .08 : p * (1 / (1 + .36 * same)) * (.75 + .35 * rest) * (.75 + .4 * b.s.stand[m] / 255)
    const L = new Float32Array(b.count), kind = new Uint8Array(b.count), votes = [0, 0, 0, 0], own = [0, 1, 2].map(() => [0, 0, 0, 0])
    for (let j = 0; j < b.count; j++) {
      L[j] = Math.max(b.loud(j, f), b.loud(j, Math.min(S - 1, f + 3)))
      kind[j] = b.kindAt(j, t + .03)
      votes[kind[j]] += L[j]
      own[Math.min(2, Math.floor(b.part[j] * (KEYS - 1) / 36))][kind[j]] += L[j]
    }
    // The shape of the petals of each register: the kind of sound of the last start there.
    if (!soft) b.petals = own.map((v, r) => { const m = Math.max(...v); return m > .2 ? v.indexOf(m) : b.petals[r] })
    // Where it is heard, from 20 to 50 ms after it. Null in a mono sound.
    const c = Math.round(t * RATE), row = Math.round(place * (ROWS - 1)), side = this.heardAt(row - 4, row + 5, c + 2, c + 5, soft ? -1 : Math.max(0, c - 7))
    const e = {t, p, place, tonal, soft, raw, side: side === null ? null : spread(side), sal: 0, L, kind, main: votes.indexOf(Math.max(...votes)), notes: this.chord(b.K, f), wave: this.trigger(t + .015), b, petals: b.petals, turn: last ? clamp((place - last.place) * 2.5, -1, 1) : 0}
    b.events.push(e)
    return e
  }

  // Which of the starts are the same sound again. In live sound that is known later.
  sounds() {
    for (const b of this.all) b.alike = b.alike.filter(([t, v]) => {
      const e = b.events.find(e => !e.soft && Math.abs(e.t - t) < 1e-3)
      if (e && !e.sound) { e.alike = v; again(b, e) }
      return !e && t > this.end / FPS - 3
    })
  }

  // How far away a source is, 0 to 1, and how long its echo is, s. Not known: near, and 0.
  afar(b, s) { const v = this.slow(b.s.near, s); return v < 1 ? 0 : clamp((6 - ((v - 1) / 254 * 24 - 12)) / 14) }
  echo(b, s) { const v = b.s.echo[clamp(Math.floor(s * FPS), 0, T - 1)]; return v ? 2 ** ((v - 1) / 254 * 6 - 4) : 0 }

  // How even the times between the starts of a source are, 0 to 1, how long they are, and how
  // far it is from the last one to the next, 0 to 1. From its starts of the last BEATS_S.
  // A rhythm is one time into which they all fit. With few starts one can always be found, so
  // it has to fit better then.
  rhythm(b, s) {
    // 10 times a second is enough for what it is. Where in it `s` is goes on evenly.
    const now = Math.floor((s + this.D.base) * 10) / 10 - this.D.base
    if (b.beat?.now !== now || b.beat.base !== this.D.base) {
      const on = b.hits.filter(([t, , e]) => t <= now && t > now - BEATS_S && !e.soft), n = on.length, w = on.map(([t, sal]) => (.2 + sal) * Math.exp((t - now) / 12)), sum = w.reduce((a, v) => a + v, 0)
      let even = 0, each = 0, at = 0
      if (n > 4) {
        const low = Math.sqrt(5 * w.reduce((a, v) => a + v * v, 0)) / sum, fit = p => {
          let x = 0, y = 0
          on.forEach(([t], i) => { const a = TAU * (t - now) / p; x += w[i] * Math.cos(a); y += w[i] * Math.sin(a) })
          return [(Math.hypot(x, y) / sum - low) / (.95 - low), Math.atan2(y, x) / TAU]
        }
        // The longest that fits nearly as well as the best: half of it always fits too.
        if (low < .85) for (let p = 2; p > .12; p *= .985) { const [v] = fit(p); if (v > even * 1.12 + .02) { even = v; each = p } }
        for (let k = -8, p = each; p && k <= 8; k++) { const [v, x] = fit(p * (1 + k * .0025)); if (v >= even) { even = v; each = p * (1 + k * .0025); at = x } }
        even = clamp(even)
      }
      b.beat = {now, base: this.D.base, even, each, at}
    }
    const {even, each, at} = b.beat, x = each ? (s - now) / each - at : 0
    return {even, each, at: x - Math.floor(x)}
  }

  // How fast the sound near a semitone rises or falls, octaves a second, and how loud it is,
  // 0 to 1: along which slope the level stays the same.
  slide(k, s) {
    const {keys} = this.D, t = clamp(Math.floor(s * RATE), 6, this.done - 3), v = (k, t) => k < 0 || k >= KEYS ? 0 : keys[k * S + t] / 255
    let tt = 0, tk = 0, kk = 0, loud = 0
    for (let q = Math.max(1, k - 3); q <= Math.min(KEYS - 2, k + 3); q++) for (let i = t - 6; i <= t + 1; i++) {
      // In 1/100 s, and in semitones.
      const dt = (v(q, i + 1) - v(q, i - 1)) / 2, dk = (v(q + 1, i) - v(q - 1, i)) / 2
      tt += dt * dt; tk += dt * dk; kk += dk * dk; loud = Math.max(loud, v(q, i))
    }
    // As if 10 octaves a second were 45 degrees. A click has no slope.
    const g = 120 / RATE, a = tt / g / g, b = tk / g, angle = .5 * Math.atan2(-2 * b, kk - a), clear = Math.hypot(kk - a, 2 * b) / (kk + a + .02)
    return [Math.abs(angle) < 1.2 ? 10 * Math.tan(angle) * clamp((clear - .3) / .5) : 0, loud]
  }

  // ---- the kinds of recording, and where the view is ----

  // `heard`: what BirdNET says of the recording. The sources that are known add their own
  // kind, or a voice and an engine would stand in the same water. A slowed recording has no
  // names.
  moods(a, b) {
    const D = this.D, W = this.last
    W.now ||= D.regions.map(q => { let m = 0; for (let t = a; t < b; t++) m += q[t]; return m / (b - a) + .02 })
    W.only ||= W.now.slice()
    for (let t = a; t < b; t++) for (let i = 0; i < 10; i++) {
      const want = D.regions[i][t] + (i === 3 ? 2 * D.low[t] : 0) + .02
      let own = 0
      if (D.slower === 1) for (const q of this.all) if (OWN[q.s.group] === i) own = Math.max(own, .9 * q.s.here[t] / 255 * clamp(.3 + 1.2 * q.quick[t * 4]))
      W.only[i] += (want - W.only[i]) / FPS / 1.6
      this.heard[i][t] = W.only[i]
      W.now[i] += (want * .6 + own - W.now[i]) / FPS / 1.2
      this.mood[i][t] = W.now[i]
    }
  }

  look(a, b) {
    const dt = 1 / RATE, W = this.last, {p, v} = W, n = this.all.filter(b => b.left === null).length
    for (let i = a; i < b; i++) {
      let h = 0
      for (const q of this.all) h = Math.max(h, q.heat[i] = (i ? q.heat[i - 1] : 0) + (q.focus[i] - (i ? q.heat[i - 1] : 0)) * dt / .5)
      // It chooses at fixed times of the sound, so that they are the same after a jump. Two
      // that stand out as much are both in view.
      const turn = Math.floor((this.D.base + i * dt) / LOOK_S + 1e-6)
      if (turn !== W.set) {
        W.set = turn
        let x = 0, z = 0, sum = 1e-9
        for (const q of this.all) if (q.goal) { const w = (q.heat[i] / (h + 1e-9)) ** 4; x += w * q.goal.x; z += w * q.goal.z; sum += w }
        W.to = h < .15 ? {x: 0, z: 0, near: 0} : {x: x / sum * .88 * h ** .35, z: z / sum * .6 * h ** .5, near: (n > 3 ? .34 : .2) * h}
      }
      for (const q in p) { v[q] += ((W.to[q] - p[q]) * 2.6 - v[q] * 3.2) * dt; p[q] += v[q] * dt; this.way[q][i] = p[q] }
    }
  }
}
