// Turns what is measured in a sound into the parts that the garden takes (follow.js): how
// loud everything is next to the sound before it, and who or what is heard.
//
// `bed`, `window` and `reading` take the measurements in any order. `next` gives the parts
// in the order of the sound, each 0.32 s long. What is in a part depends only on the sound
// up to 0.5 s after it and on the windows of the networks around it, never on how far the
// measuring has got, so a moment looks the same each time. (Until about 10 s after the
// place where it began, how loud "loud" is comes from less sound.)
//
// Live sound is given with `fresh` as it comes in, and `soon` gives parts of 0.04 s or more
// of it. They can't wait for what is after them, so a start can come with a later part than
// the one it is in, and who is heard is what BirdNET heard last.
//
// Who and what is heard comes from two networks. A small one (`players`) tells speech,
// singing, music and instruments apart, and which of them each frequency is of. It also hears
// some other sounds, such as rain, an alarm or a dog. BirdNET+ (`window`, `reading`) names the
// animals and hears weather and machines, but has only one class for all music and hears
// "music" in most of the talking. How near a source is, how
// long its echo is and whether a start is a sound from before come from BirdNET+'s 4th stage.
//
// How it was tried out, on whole recordings: sources.py, maps.py, events.py and notes.py in
// research/salience/.
import {KEYS, RATE, ROWS, clamp} from './kit.js'

export const PIECE_S = 2, STEP_S = .32
const FPS = 25, STEP = STEP_S * FPS, COLS = PIECE_S * RATE, WAVE_RATE = 32000
// Moments of BirdNET in a second, and what it gives of each: 10 kinds of recording, then
// more, of which these are uncommon sounds (`MARKS` in oversample-ipc/src/moments.rs).
// Columns after a live part that it looks at.
const LOOKS = 2
// Live: BirdNET is less sure of the first and last moments of its window, so this is the
// newest one that counts for what comes after it.
const SURE_STEP = 6
const THIRDS = 3, DETAILS = 58, MARK = {talking: 32 + 4, machines: 32 + 8, water: 32 + 12, frogs: 32 + 19, wind: 32 + 23}
// Of the classes of a window (oversample-ipc/src/who.rs), and the textures of a moment
// (oversample-ipc/src/layers.rs): stack, pulses, noise, start.
const TOP = 24, VALUES = 18, STEPS = 9, HEARD = 7, IN_STEP = 2, TEXTURES = 4, TROWS = 12, WCOLS = 18
// Then of how near a sound is, how long its echo is, and which sound it is
// (oversample-ipc/src/salient.rs). A sound is known by its first LONG_S.
const NEAR = TOP * VALUES + WCOLS * TROWS, ECHO = NEAR + WCOLS * TROWS, ALIKE = ECHO + WCOLS * TROWS, SAME = 16, LONG_S = .35
// How far back the sound counts for how near a source is.
const ROOM_S = 1.5
// The voices and instruments of `players` (oversample-ipc/src/sound_models.rs), with "other"
// last, in rows of frequencies, then how sure it is of each, of each kind of sound and of each
// of SOUNDS, and SECTION numbers that are alike in the same part of a song.
export const PLAYERS = [['Drums', 'Drums'], ['Voice', 'Singing'], ['Strings', 'Strings'], ['Guitar', 'Guitar'], ['Bass', 'Bass'], ['Piano', 'Piano'], ['Organ', 'Organ'], ['Bells', 'Bells'], ['Brass', 'Brass'], ['Woodwind', 'Woodwind'], ['Synth', 'Synthesizer']]
export const SECTION = 16
// Its group, where most of it is in the bands of HEARD_HZ, and names that BirdNET has for the
// same sound.
const SOUNDS = [
  ['Rain', 6, [.8, .8, .8, .7, .6, .5, .3]],
  ['Thunder', 6, [0, 0, 0, .05, .2, .5, 1]],
  ['Water', 6, [.5, .6, .8, .8, .8, .8, .6]],
  ['Engine', 7, [0, .05, .1, .2, .4, .7, 1], /^(Engine|Motor vehicle|Boat)$/],
  ['Aircraft', 7, [0, .1, .2, .3, .5, .8, 1], /^Aircraft$/],
  ['Train', 7, [.3, .3, .4, .5, .6, .8, 1], /^Train$/],
  ['Tools', 7, [.7, .8, .9, 1, .9, .8, .5], /^(Chainsaw|Hammer|Power tool|Sawing)$/],
  ['Clicks', 7, [1, 1, .9, .8, .6, .5, .2]],
  ['Alarm', 7, [.2, .5, 1, 1, 1, .8, .1], /^(Siren|Vehicle horn)$/],
  ['Laughter', 4, [.2, .3, .5, .7, .9, 1, .6]],
  ['Applause', 4, [.6, .8, 1, 1, 1, .8, .3]],
  ['Crowd', 4, [.1, .2, .4, .7, .9, 1, .8]],
  ['Crying', 4, [.2, .4, .8, .9, 1, 1, .3]],
  ['Domestic Dog', 3, [0, .1, .4, .7, 1, 1, .6], /^Domestic Dog$/],
  ['Domestic Cat', 3, [.1, .3, .7, 1, 1, .9, .3], /^Domestic Cat$/],
]
const VOICE = 1, OTHER = PLAYERS.length, PROWS = 32, THERE = (OTHER + 1) * PROWS, TAGS = THERE + OTHER, SOUND = TAGS + 9, PARTS = SOUND + SOUNDS.length, TOLD = PARTS + SECTION
const TAG = {speech: 0, singing: 1, music: 2, birds: 3, insects: 4, frogs: 5, mammals: 6, weather: 7, machines: 8}
const THUNDER = SOUND - TAGS + SOUNDS.findIndex(s => s[0] === 'Thunder')
const ALWAYS = new Float32Array(9).fill(1)
// Which tag tells of each group.
const TOLD_BY = [TAG.birds, TAG.insects, TAG.frogs, TAG.mammals, TAG.speech, TAG.music, TAG.weather, TAG.machines]
const NAMES = ['Birds', 'Insects', 'Frogs', 'Mammals', 'People', 'Music', 'Weather and water', 'Machines']
const CLASS = {Aves: 0, Insecta: 1, Amphibia: 2, Mammalia: 3, Music: 5, Geophony: 6, Anthropogenic: 7}
// What else tells of each group, for one that BirdNET has few classes of.
const ALSO = [r => .5 * r[6], r => .6 * r[0], r => .5 * r[MARK.frogs], () => 0, r => .5 * r[MARK.talking], r => .8 * r[1], r => Math.max(.6 * r[2], .6 * r[MARK.water], .6 * r[MARK.wind]), r => Math.max(.8 * r[5], .5 * r[MARK.machines])]
// A source is there from this on. A species has to be surer than ALONE once to be a source
// of its own beside others of its group, and there are at most MOST of a group.
const SURE = .3, ALONE = .5, MOST = 4
// One that has not been heard for this long doesn't count among them.
const GONE_S = 20, ALONE_S = 16
// The first moments of a sound have less sound around them, and BirdNET is less sure. What
// it hears by this one counts for all of them.
const FIRST = 4
// The bands of BirdNET, Hz, and those of the starts.
const HEARD_HZ = [[5000, 15000], [5000, 10000], [3000, 6800], [1900, 4200], [1300, 2700], [500, 2000], [0, 900]], BANDS_HZ = [[100, 500], [500, 2000], [2000, 6000], [6000, 15000]]
const HZ = Array.from({length: ROWS}, (_, r) => 100 * 150 ** ((r + .5) / ROWS))
const PLAYER_ROW = HZ.map(h => clamp(Math.floor(PROWS * Math.log(1 + h / 700) / Math.log(1 + 15000 / 700)), 0, PROWS - 1))
const COVER = HEARD_HZ.map(([a, b]) => Float32Array.from(HZ, h => +(h >= a && h < b))), BANDS = BANDS_HZ.map(([a, b]) => HZ.flatMap((h, r) => h >= a && h < b ? [r] : []))
// How much of each of the 12 rows of the textures is in each of the 4 bands.
const SHARE = BANDS_HZ.map(([a, b]) => { const at = h => Math.log(h / 100) / Math.log(150) * TROWS, w = Array.from({length: TROWS}, (_, i) => Math.max(0, Math.min(i + 1, at(b)) - Math.max(i, at(a)))), sum = w.reduce((p, v) => p + v, 0); return w.map(v => v / sum) })

// How often each value came, of `n` between 0 and `top`. Old ones count for less.
class Seen {
  constructor(n, top) { this.n = n; this.k = (n - 1) / top; this.of = new Float64Array(n); this.sum = 0 }
  add(v, w = 1) { this.of[clamp(Math.round(v * this.k), 0, this.n - 1)] += w; this.sum += w }
  fade() { this.sum = 0; for (let i = 0; i < this.n; i++) this.sum += this.of[i] *= .5 }
  // The value that a share `q` of them is under.
  at(q) { let left = q * this.sum, i = 0; while (i < this.n - 1 && (left -= this.of[i]) > 0) i++; return i / this.k }
}
const quantile = (list, q) => { const a = [...list].sort((x, y) => x - y), i = q * (a.length - 1), k = Math.floor(i); return a.length ? a[k] + ((a[k + 1] ?? a[k]) - a[k]) * (i - k) : 0 }

export class Listen {
  // As `reset` in follow.js. `base` has to be at one of the parts: a multiple of STEP_S.
  // `live`: parts come from `soon`, and `base` can be any 1/25 s.
  reset(base = 0, slower = 1, same = false, live = false) {
    this.can ||= {birdnet: true, players: false}
    if (!same || !this.usual) {
      this.beds = new Map(); this.windows = new Map(); this.readings = new Map(); this.from = new Map(); this.told = new Map()
      this.toldTo = 0
      // How loud things are in this sound.
      this.usual = {all: new Seen(256, 255), top: new Seen(256, 255), keys: Array.from({length: KEYS}, () => new Seen(256, 255)), bands: BANDS.map(() => new Seen(400, 1)), strong: BANDS.map(() => []), heard: 0}
      this.sources = []
      this.nameless = {id: 0, name: '', group: '', seen: new Seen(400, 1)}
      this.ids = 1
    }
    for (const s of this.sources) { s.on = false; s.sent = -9; s.last = s.born = -99; s.at = new Map(); s.room = null }
    // The starts that are not known yet by what sound they are.
    this.unknown = []
    this.vague = 0
    this.slower = slower
    // The frame that the next part begins with.
    this.i = Math.round(base * FPS)
    this.live = live
    // Live: up to which column there is sound, the starts, and those that a part had.
    this.cols = this.i * 4
    this.found = []
    this.sent = new Map()
    this.newest = this.held = this.before = this.looked = null
    this.floor = null
    this.owned = new Map()
    this.spill = []
  }

  // A piece of PIECE_S: `level` [ROWS][cols] and `keys` [KEYS][cols], in half dB over -100
  // and -120, `starts` [time in s, strength, place, how tonal, band] one after another,
  // times from the piece's start, `wave` whole numbers up to 32767. The last piece of a
  // sound can be shorter. `side` [ROWS][cols]: where each level is heard, 1 left, 128 in the
  // middle, 255 right, or nothing for a mono sound.
  bed(k, cols, level, keys, starts, wave, side) { this.beds.set(k, {cols, level, keys, starts, wave, side: side?.length ? side : null}) }
  // Live sound: the columns from `first` on, of any length, in the form of a piece. The times
  // of its starts are from the first column.
  fresh(first, cols, level, keys, starts, wave, side) {
    for (let c = 0; c < cols;) {
      const k = Math.floor((first + c) / COLS), at = first + c - k * COLS, n = Math.min(cols - c, COLS - at)
      let b = this.beds.get(k)
      if (!b) this.beds.set(k, b = {cols: 0, wide: COLS, level: new Uint8Array(ROWS * COLS), keys: new Uint8Array(KEYS * COLS), wave: new Int16Array(COLS * WAVE_RATE / RATE)})
      for (let r = 0; r < ROWS; r++) b.level.set(level.subarray(r * cols + c, r * cols + c + n), r * COLS + at)
      for (let r = 0; r < KEYS; r++) b.keys.set(keys.subarray(r * cols + c, r * cols + c + n), r * COLS + at)
      if (side?.length) { b.side ||= new Uint8Array(ROWS * COLS).fill(128); for (let r = 0; r < ROWS; r++) b.side.set(side.subarray(r * cols + c, r * cols + c + n), r * COLS + at) }
      b.wave.set(wave.subarray(c * WAVE_RATE / RATE, (c + n) * WAVE_RATE / RATE), at * WAVE_RATE / RATE)
      b.cols = at + n
      c += n
    }
    for (let i = 0; i < starts.length; i += 5) {
      const t = first / RATE + starts[i], key = Math.floor(t / PIECE_S) * 4096 + (this.count = ((this.count || 0) + 1) % 4096)
      this.found.push({key, t, strength: starts[i + 1], place: starts[i + 2], tonal: starts[i + 3], band: starts[i + 4]})
    }
    this.cols = first + cols
  }
  // The model's classes, from birdnet-v3-labels.tsv: number, scientific name, English name
  // and group, with tabs between them. Without them there are only sources without a name.
  set labels(text) { this.classes = text.trim().split('\n').map(l => { const f = l.split('\t'); return {name: f[2]?.trim() || f[1], group: f[3]?.trim()} }) }
  // The classes heard in the window that starts at moment `w` (oversample-ipc/src/who.rs).
  window(w, who) { this.windows.set(w, {who}) }
  // What there is of moment `m`: DETAILS values, and the textures. `window`: the one that it
  // is among the middle of.
  reading(m, details, textures, window) {
    this.readings.set(m, {details, textures}); this.from.set(m, window)
    if (m === window + SURE_STEP && !(m < this.newest?.m)) this.newest = {m, r: this.readings.get(m), w: window}
  }
  // Voices and instruments: TOLD bytes for each frame from number `first` on.
  players(first, values) {
    for (let i = 0; i < values.length; i += TOLD) this.told.set(first + i / TOLD, values.subarray(i, i + TOLD))
    this.toldTo = Math.max(this.toldTo, first + values.length / TOLD)
  }
  // Which of the networks can be used. `next` doesn't wait for the others.
  hears(birdnet, players) { this.can = {birdnet, players} }
  // What is before `s` seconds isn't needed any more.
  forget(s) {
    for (const k of this.beds.keys()) if ((k + 1) * PIECE_S < s) this.beds.delete(k)
    for (const m of this.readings.keys()) if ((m + 2) / THIRDS < s) { this.readings.delete(m); this.from.delete(m) }
    for (const w of this.windows.keys()) if (w / THIRDS + 4 < s && w !== this.newest?.w) this.windows.delete(w)
    for (const f of this.told.keys()) if (f / FPS < s - 1.1) this.told.delete(f)
    this.found = this.found.filter(e => e.t > s)
  }

  // Where the next part begins.
  get at() { return this.i / FPS }
  // Which pieces and moments the next part needs.
  get needs() { const a = this.at, b = a + STEP_S; return {pieces: [Math.max(0, Math.floor((a - .1) / PIECE_S)), Math.floor((b + .12) / PIECE_S)], moments: [Math.max(0, Math.floor(a * THIRDS - .5)), Math.max(FIRST + 1, Math.floor((b + LONG_S) * THIRDS))]} }
  // `ends`: where the sound ends. 'sound' or 'readings' when these are missing, or a part.
  next(ends = Infinity, without = false) {
    const {pieces: [p, q], moments: [m, n]} = this.needs
    for (let k = p; k <= q; k++) if (!this.beds.has(k) && k * PIECE_S < ends - 1e-6) return 'sound'
    if (!without && !this.hasAll(this.at, m, n, ends)) return 'readings'
    return this.part(STEP)
  }
  // The networks have been given for all parts from `a` to `b` seconds.
  heard(a, b, ends) {
    const m = Math.max(0, Math.floor(a * THIRDS - .5)), n = Math.floor((b + LONG_S) * THIRDS)
    if (this.can.birdnet) for (let k = m; k <= n; k++) if (!this.readings.has(k) && k / THIRDS < ends - .34) return false
    if (this.can.players) for (let f = Math.floor(a * FPS); f < b * FPS && (f + 1) / FPS < ends; f += FPS) if (!this.told.has(f)) return false
    return true
  }
  // Moments `m` to `n` of BirdNET, and the frames of the part at `s`.
  hasAll(s, m, n, ends) {
    if (this.can.birdnet) for (let k = m; k <= n; k++) if (!this.readings.has(k) && k / THIRDS < ends - .34) return false
    if (this.can.players) for (let f = Math.round(s * FPS), i = 0; i < STEP; i++) if (!this.told.has(f + i) && (f + i + 1) / FPS < ends) return false
    return true
  }
  // What the second network says of frame `f`. Live, the last there is counts for what comes
  // after it.
  tells(f) { return this.told.get(f) || (this.live || f >= this.toldTo ? this.told.get(this.toldTo - 1) : null) || null }
  // Live: a part of what has come in since the last one, or null. The first is 0.32 s long.
  soon() {
    const n = Math.min(STEP, Math.floor((this.cols - LOOKS) / 4) - this.i)
    if (n < (this.floor ? 1 : STEP)) return null
    if (this.newest) this.held = this.newest
    return this.part(n)
  }

  // The value of a column, `t` of 100 a second. Before and after the sound it is silent.
  cell(what, row, t) { const b = this.beds.get(Math.floor(t / COLS)), c = t - Math.floor(t / COLS) * COLS; return b && t >= 0 && c < b.cols ? b[what][row * (b.wide || b.cols) + c] : 0 }
  near(m) { return this.readings.get(m) || (this.held && m > this.held.m ? this.held.r : null) }

  // The next `n` frames.
  part(n) {
    const a = this.i * 4, N = n * 4, U = this.usual, AHEAD = this.live ? LOOKS : 8
    // ---- the level of each row, and how far it is over the sound before ----
    const L = new Float32Array(ROWS * (N + AHEAD))
    for (let r = 0; r < ROWS; r++) for (let t = 0; t < N + AHEAD; t++) L[r * (N + AHEAD) + t] = this.cell('level', r, a + t) / 2
    if (!this.floor) {
      const first = r => { const v = []; for (let t = 0; t < 50; t++) v.push(this.cell('level', r, a + t) / 2); return v }
      this.floor = Float32Array.from({length: ROWS}, (_, r) => quantile(first(r).slice(0, N + AHEAD), .2))
      this.mean = Float32Array.from(this.floor); this.vary = new Float32Array(ROWS).fill(9)
    }
    const W = N + AHEAD, P = new Float32Array(ROWS * W), Z = new Float32Array(ROWS * W), down = 1 - Math.exp(-1 / RATE / .2), up = 1 - Math.exp(-1 / RATE / 4), follow = 1 - Math.exp(-1 / RATE)
    let kept
    for (let t = 0; t < W; t++) {
      // What is after this part is only looked at.
      if (t === N) kept = [this.floor.slice(), this.mean.slice(), this.vary.slice()]
      for (let r = 0; r < ROWS; r++) {
        const v = L[r * W + t], d = v - this.floor[r], e = v - this.mean[r]
        P[r * W + t] = clamp((d - 5) / 10)
        this.floor[r] += (d < 0 ? down : up) * d
        Z[r * W + t] = Math.max(0, e / Math.sqrt(this.vary[r] + 9))
        this.mean[r] += follow * e
        this.vary[r] += follow * (e * e - this.vary[r])
      }
    }
    ;[this.floor, this.mean, this.vary] = kept
    // The levels' windows see a sound 20 ms before it starts.
    const late = (r, t) => t >= 2 ? P[r * W + t - 2] : this.before ? this.before[r * 2 + t] : P[r * W]

    // ---- as follow.js wants it ----
    const level = new Uint8Array(ROWS * n), keys = new Uint8Array(KEYS * N), wave = new Float32Array(N * WAVE_RATE / RATE)
    const loudest = new Float32Array(N)
    for (let k = 0; k < KEYS; k++) for (let t = 0; t < N; t++) { const v = keys[k * N + t] = this.cell('keys', k, a + t); loudest[t] = Math.max(loudest[t], v); U.keys[k].add(v) }
    for (let t = 0; t < N; t++) U.top.add(loudest[t])
    for (let r = 0; r < ROWS; r += 2) for (let t = 0; t < N; t += 2) U.all.add(L[r * W + t] * 2)
    U.heard += n / FPS
    if (U.heard > 20) { for (const s of [U.all, U.top, ...U.keys, ...U.bands, this.nameless.seen, ...this.sources.map(s => s.seen)]) s.fade(); U.heard = 10; }
    // Half dB. A tone that goes on from the sound's start is not what is usual yet.
    const low = U.all.at(.1) / 2, high = Math.max(U.all.at(.9998) / 2, low + 25), top = U.top.at(.99), old = clamp((U.heard - 2) / 8)
    for (let r = 0; r < ROWS; r++) for (let f = 0; f < n; f++) { let m = 0; for (let t = f * 4; t < f * 4 + 4; t++) m = Math.max(m, L[r * W + t]); level[r * n + f] = 255 * clamp((m - low) / (high - low)) }
    const base = U.keys.map(s => Math.max(Math.min(s.at(.25), top - 120 * (1 - old)), top - 120)), row = new Float32Array(KEYS)
    for (let t = 0; t < N; t++) {
      for (let k = 0; k < KEYS; k++) row[k] = keys[k * N + t]
      for (let k = 0; k < KEYS; k++) {
        const v = row[k], over = clamp((v - base[k] - 10) / 56) ** .7, loud = clamp((v - top + 96) / 88)
        // A semitone beside a stronger one is the same tone.
        keys[k * N + t] = 255 * over * loud * clamp(1 - (Math.max(row[k - 1] || 0, row[k + 1] || 0) - v) / 18)
      }
    }
    for (let t = 0; t < N; t++) { const b = this.beds.get(Math.floor((a + t) / COLS)), c = ((a + t) % COLS) * 320; if (b && c < b.wave.length) for (let i = 0; i < 320; i++) wave[t * 320 + i] = (b.wave[c + i] || 0) / 32768 }

    // Where each level is heard, and the level itself. 0: the sound is mono.
    const side = new Uint8Array(ROWS * N), db = new Uint8Array(ROWS * N)
    for (let t = 0; t < N; t++) if (this.beds.get(Math.floor((a + t) / COLS))?.side) for (let r = 0; r < ROWS; r++) side[r * N + t] = this.cell('side', r, a + t)
    for (let r = 0; r < ROWS; r++) for (let t = 0; t < N; t++) db[r * N + t] = L[r * W + t] * 2

    // ---- what BirdNET says ----
    const mid = f => (this.i + f + .5) / FPS * THIRDS - .5
    const between = (of, f) => { const x = Math.max(0, mid(f)), m = Math.floor(x); return of(m) * (1 - x + m) + of(m + 1) * (x - m) }
    const regions = Array.from({length: 10}, (_, i) => Float32Array.from({length: n}, (_, f) => between(m => this.near(m)?.details[i] || 0, f)))
    const told = Array.from({length: n}, (_, f) => this.tells(this.i + f)), thunder = new Float32Array(n)
    told.forEach((q, f) => {
      if (!q) return
      const tag = k => q[TAGS + k] / 255
      thunder[f] = tag(THUNDER)
      regions[1][f] = tag(TAG.music)
      regions[8][f] = Math.max(regions[8][f], .8 * tag(TAG.speech))
      if (!this.near(Math.max(0, Math.floor(mid(f))))) { regions[0][f] = tag(TAG.insects); regions[2][f] = tag(TAG.weather); regions[4][f] = tag(TAG.mammals); regions[5][f] = tag(TAG.machines); regions[6][f] = tag(TAG.birds) }
    })
    // Which part of a song it is. It comes once a second, and goes from one to the next.
    const section = new Float32Array(SECTION * n)
    told.forEach((q, f) => {
      if (!q) return
      const was = this.tells(this.i + f - FPS) || q, x = ((this.i + f) % FPS + 1) / FPS
      for (let k = 0; k < SECTION; k++) section[k * n + f] = (was[PARTS + k] * (1 - x) + q[PARTS + k] * x) / 25.5 - 5
    })
    // Tone, stack, pulses, noise of each of 12 rows, 6 times a second.
    const texture = (k, y, c) => {
      const m = Math.floor(c / IN_STEP), at = c - m * IN_STEP
      if (k) return this.near(m)?.textures?.[(at * TEXTURES + k - 1) * TROWS + y] || 0
      const w = this.from.get(m) ?? this.held?.w, who = this.windows.get(w)?.who
      return who?.[TOP * VALUES + clamp((m - w) * IN_STEP + at, 0, WCOLS - 1) * TROWS + y] || 0
    }
    const cells = [0, 1, 2, 3].map(k => { const o = new Float32Array(TROWS * n); for (let f = 0; f < n; f++) { const x = Math.max(0, (this.i + f + .5) / FPS * 6 - .5), c = Math.floor(x); for (let y = 0; y < TROWS; y++) o[y * n + f] = texture(k, y, c) * (1 - x + c) + texture(k, y, c + 1) * (x - c) } return o })
    const kinds = cells.map(c => SHARE.map(w => Float32Array.from({length: n}, (_, f) => w.reduce((s, v, y) => s + v * c[y * n + f], 0))))
    const m0 = Math.max(0, Math.floor(mid(0)))
    for (let m = m0; m <= Math.floor(mid(n - 1)) + 1; m++) this.moment(m)

    // ---- the sources ----
    const here = this.sources.map(s => { const o = new Uint8Array(n); for (let f = 0; f < n; f++) { const v = between(m => s.at.get(m)?.sure || 0, f); this.hold(s, v, (this.i + f) / FPS, s.at.get(Math.floor(Math.max(0, mid(f))))?.over); o[f] = s.on ? 255 : 0; s.now[f] = v } return o })
    const active = this.sources.filter((s, i) => here[i].some(v => v)), all = [...active, this.nameless], H = [...active.map(s => here[this.sources.indexOf(s)]), Uint8Array.from({length: n}, (_, f) => here.some(h => h[f]) ? 0 : 255)]
    const share = all.map(() => new Float32Array(ROWS * n))
    for (let f = 0; f < n; f++) {
      const sum = new Float32Array(ROWS).fill(.02)
      const own = this.belongs(told[f], active)
      active.forEach((s, i) => { const v = Math.max(s.now[f], s.on ? .15 : 0) ** 2, w = HEARD_HZ.map((_, b) => between(m => s.at.get(m)?.bands[b] ?? s.bands[b], f)); for (let r = 0; r < ROWS; r++) { let c = s.k > 5 ? s.own ? .15 : .5 : 0; for (let b = 0; b < HEARD; b++) if (COVER[b][r] && w[b] > c) c = w[b]; sum[r] += share[i][r * n + f] = own ? own(s, r, c * v) : c * v } })
      active.forEach((s, i) => { for (let r = 0; r < ROWS; r++) share[i][r * n + f] /= sum[r] })
      if (H.at(-1)[f]) for (let r = 0; r < ROWS; r++) share.at(-1)[r * n + f] = 1
    }
    const starts = this.live ? this.late(a, N + AHEAD) : this.starts(a, N + AHEAD), bands = BANDS.map((rows, b) => this.quick(U.bands[b], starts.filter(e => e.band === b), N, W, a, t => { let s = 0; for (const r of rows) s += late(r, t); return s / rows.length }))
    // Each start is of the source with the most of the sound at its frequency.
    const mine = all.map(() => [])
    for (const e of starts) {
      const f = clamp(Math.floor((e.t * RATE - a + 3) / 4), 0, n - 1), r = Math.floor(e.place * 95)
      let best = this.owned.get(e.key), much = .05
      if (!all.includes(best)) { best = null; all.forEach((s, i) => { let v = 0; for (let q = Math.max(0, r - 3); q < Math.min(ROWS, r + 4); q++) v += share[i][q * n + f] / 7; if (H[i][f] && v > much) { much = v; best = s } }) }
      if (!best) continue
      this.owned.set(e.key, best)
      // The same start in two bands is one, the stronger.
      const list = mine[all.indexOf(best)], old = list.at(-1)
      if (this.live && e.t * RATE < a + N) {
        const last = best.sent ?? -9
        this.sent.set(e.key, e.t)
        if (Math.abs(e.t - last) < .04) continue
        best.sent = e.t
      }
      if (!old || e.t - old.t > .04) list.push(e)
      else if (e.p > old.p && old.t * RATE >= a) list[list.length - 1] = {...e, t: old.t}
    }
    const sources = all.map((s, i) => {
      const o = {id: s.id, name: s.name, group: s.group, player: s.player === undefined ? '' : PLAYERS[s.player][0], here: H[i], mine: new Uint8Array(ROWS * n)}, hits = mine[i]
      for (const k of ['stand', 'place', 'tone', 'stack', 'pulses', 'noise', 'near', 'echo']) o[k] = new Uint8Array(n)
      for (let f = 0; f < n; f++) {
        let sum = 1e-3, where = 0, much = 1e-9
        const k4 = [0, 0, 0, 0], news = [], own = this.column((this.i + f + .5) / FPS) || this.lately(), R = s.room ||= {near: 0, echo: 0, sum: 0}
        const go = Math.exp(-1 / FPS / ROOM_S)
        R.near *= go; R.echo *= go; R.sum *= go
        for (let r = 0; r < ROWS; r++) {
          let p = 0, z = 0
          for (let t = f * 4; t < f * 4 + 4; t++) { p = Math.max(p, P[r * W + t]); z = Math.max(z, P[r * W + t] * Math.min(1.5, Z[r * W + t] / 3)) }
          const q = share[i][r * n + f], v = p * q, w = (z * q) ** 2
          o.mine[r * n + f] = 255 * clamp(v)
          sum += v; where += r / 95 * w; much += w
          news.push(z * q)
          const y = Math.floor(r / ROWS * TROWS)
          for (let k = 0; k < 4; k++) k4[k] += cells[k][y * n + f] * v
          if (own) { R.near += v * own.who[NEAR + own.c * TROWS + y]; R.echo += v * own.who[ECHO + own.c * TROWS + y]; R.sum += v }
        }
        news.sort((p, q) => q - p)
        o.stand[f] = 255 * clamp((news[0] + news[1] + news[2] + news[3] + news[4] + news[5]) / 6 / 1.5)
        if (much > 1e-3) s.where = where / much
        o.place[f] = 255 * clamp(s.where ?? .4)
        ;['tone', 'stack', 'pulses', 'noise'].forEach((k, j) => o[k][f] = 255 * clamp(k4[j] / sum))
        // 0: not known. -12 to 12 dB, and 1/16 to 4 s, in even steps of octaves.
        if (R.sum > 1) { o.near[f] = 1 + 254 * clamp((R.near / R.sum + 12) / 24); o.echo[f] = 1 + 254 * clamp((R.echo / R.sum + 4) / 6) }
      }
      o.quick = this.quick(s.seen, hits, N, W, a, t => { const f = Math.min(n - 1, t >> 2); if (!H[i][f]) return 0; let v = 0; for (let r = 0; r < ROWS; r++) v += late(r, t) * share[i][r * n + f]; return v / ROWS })
      o.hits = hits.filter(e => (this.live || e.t * RATE >= a) && e.t * RATE < a + N).map(e => [e.t, e.p, e.place, e.tonal])
      for (const [t] of o.hits) this.unknown.push([s.id, t])
      return o
    }).filter(o => o.here.some(v => v))

    this.before = new Float32Array(ROWS * 2)
    for (let r = 0; r < ROWS; r++) for (let t = 0; t < 2; t++) this.before[r * 2 + t] = P[r * W + N - 2 + t]
    const last = Math.floor(mid(n - 1))
    if (!this.live && this.readings.has(last)) this.held = {m: last, r: this.readings.get(last), w: this.from.get(last)}
    this.i += n
    return {n, wave, level, keys, side, db, bands, regions, section, low: thunder, kinds, sources, alike: this.alike()}
  }

  // The window with the sound at `t` s among its middle, and which of its columns that is.
  column(t) {
    const c = Math.floor(t * THIRDS * IN_STEP), m = Math.floor(c / IN_STEP), w = this.from.get(m), who = this.windows.get(w)?.who
    return who && c >= 0 ? {who, c: clamp(c - w * IN_STEP, 0, WCOLS - 1)} : null
  }

  // The same for live sound that no window has yet: the newest column that BirdNET is sure of.
  lately() { const who = this.live && this.windows.get(this.held?.w)?.who; return who ? {who, c: SURE_STEP * IN_STEP + 1} : null }

  // What sound each start is, of those that can be known now: [source, time, SAME values].
  alike() {
    const out = [], each = 1 / THIRDS / IN_STEP
    this.unknown = this.unknown.filter(([id, t]) => {
      const v = new Float32Array(SAME), a = Math.floor(t / each), b = Math.floor((t + LONG_S) / each)
      for (let c = a; c <= b; c++) {
        const q = this.column((c + .5) * each)
        // It ends with the sound.
        if (!q && c > a && !this.live) break
        if (!q) return t > this.at - 6
        for (let i = 0; i < SAME; i++) v[i] += q.who[ALIKE + q.c * SAME + i]
      }
      out.push([id, t, v])
      return false
    })
    return out
  }

  // The starts from 60 ms before column `a` to `n` after it, in the order of time.
  starts(a, n) {
    const out = []
    for (let k = Math.max(0, Math.floor((a - 6) / COLS)); k * COLS < a + n; k++) {
      const s = this.beds.get(k)?.starts || []
      for (let i = 0; i < s.length; i += 5) {
        const t = k * PIECE_S + s[i]
        if (t * RATE >= a - 6 && t * RATE < a + n) out.push(this.start({key: k * 4096 + i, t, strength: s[i + 1], place: s[i + 2], tonal: s[i + 3], band: s[i + 4]}))
      }
    }
    for (const k of this.owned.keys()) if (k < (Math.floor(a / COLS) - 1) * 4096) this.owned.delete(k)
    return out.sort((p, q) => p.t - q.t)
  }
  // Live: those from 0.4 s before column `a` that no part had.
  late(a, n) {
    for (const [k, t] of this.sent) if (t * RATE < a - 100) this.sent.delete(k)
    for (const k of this.owned.keys()) if (k < (Math.floor(a / COLS) - 1) * 4096) this.owned.delete(k)
    return this.found.filter(e => e.t * RATE >= a - 40 && e.t * RATE < a + n && !this.sent.has(e.key)).map(e => this.start(e)).sort((p, q) => p.t - q.t)
  }
  // A full start is as strong as the strongest of the last ones in its band.
  start({key, t, strength, place, tonal, band}) {
    const list = this.usual.strong[band]
    if (!list.some(q => q[0] === key)) { list.push([key, strength]); if (list.length > 40) list.shift() }
    return {key, t, band, place, tonal, p: clamp(strength / Math.max(1, quantile(list.filter(q => q[0] <= key).map(q => q[1]), .9)))}
  }

  // How loud something is, 100 times a second, next to how loud it usually gets. At a start
  // it has at once the height that it gets to in the next 60 ms.
  quick(seen, starts, N, W, a, of) {
    const q = Float32Array.from({length: W}, (_, t) => of(t))
    for (let t = 0; t < N; t++) seen.add(q[t])
    const full = Math.max(.03, seen.at(.98)), out = new Float32Array(N)
    for (let t = 0; t < N; t++) out[t] = clamp(q[t] / full)
    for (const e of starts) {
      const i = Math.ceil(e.t * RATE) - a
      let top = 0
      for (let j = Math.max(0, i); j < Math.min(W, i + 7); j++) top = Math.max(top, clamp(q[j] / full))
      for (let j = Math.max(0, i); j < Math.min(N, i + 6); j++) out[j] = Math.max(out[j], top)
    }
    return out
  }

  // It is there while it is heard and stays through its own pauses: until it has been silent
  // 2.5 times as long as its pauses usually are, 2 to 8 s. The last one there is stays longer:
  // sound that goes on is more likely still its own than of nobody. `over`: others have it now.
  hold(s, v, t, over) {
    if (v >= SURE) {
      if (t - s.last > .3 && s.on) { s.gaps.push(t - s.last); if (s.gaps.length > 6) s.gaps.shift() }
      s.last = t; s.on = true
    } else if (over && t - s.last > .5) s.on = false
    else if (s.on && t - s.last > clamp(2.5 * (s.gaps.length ? quantile(s.gaps, .5) : 3), 2, 8) && (t - s.last > ALONE_S || this.sources.some(q => q !== s && q.on))) s.on = false
  }

  // ---- who is heard in a moment ----

  // How sure BirdNET is of each source in moment `m`, and in which bands. New sources come
  // from here.
  moment(m) {
    const r = this.near(m), w = this.from.get(m) ?? this.held?.w, W = this.windows.get(w), until = Math.max(m, FIRST), told = this.tells(Math.floor((m + .5) / THIRDS * FPS)), tag = k => told[TAGS + k] / 255
    if (!r && !told || this.sources.some(s => s.at.has(m)) || this.looked === m) return
    this.looked = m
    // In live sound the last 1.7 s of the newest window count for now.
    const found = [], last = clamp(m - w, 0, STEPS - 1), step = this.live ? Math.max(0, last - 4) : last, then = clamp(until - w, last, STEPS - 1)
    for (let i = 0; W && this.classes && i < TOP; i++) {
      const at = i * VALUES, c = W.who[at]
      if (c < 0) break
      const {name, group} = this.classes[c], k = /human/i.test(name) ? 4 : CLASS[group] ?? -1
      if (k < 0) continue
      const near = W.who.subarray(at + 2, at + 2 + STEPS), bands = W.who.subarray(at + 2 + STEPS, at + VALUES)
      found.push({c, k, name, most: W.who[at + 1], sure: W.who[at + 1] * Math.max(...near.subarray(step, then + 1)), near, bands})
    }
    if (told) this.band(m, told)
    const voice = told && this.shares(m, 8), doubt = told && (Math.max(tag(TAG.music), 2 * tag(TAG.singing)) > .5 || voice.part[VOICE] > .6 * voice.all) ? .55 : 1
    const sounds = told && this.slower === 1 ? SOUNDS.flatMap(([name, k, bands, same], i) => {
      // Instruments and voices can sound like any of them.
      const v = told[SOUND + i] / 255 * doubt, known = same ? found.filter(q => same.test(q.name)).sort((p, q) => q.most - p.most) : []
      // One that BirdNET hears too is one sound, by BirdNET's name. It can have several names for
      // it: a boat is an engine, and sawing a power tool.
      for (const q of known.slice(1)) found.splice(found.indexOf(q), 1)
      for (const q of known.slice(0, 1)) { q.most = Math.max(q.most, v); q.sure = Math.max(q.sure, .6 * v); if (k > 5) q.c = name }
      // BirdNET knows more animals: a deer that barks is no dog.
      return v < .1 || known.length || k < 4 && found.some(q => q.k === k && q.most > ALONE) ? [] : [{c: this.classes?.findIndex(q => q.name === name) ?? -1, k, name, most: v, sure: .6 * v, near: ALWAYS, bands}]
    }) : []
    for (const q of sounds) if (q.c < 0) q.c = q.name
    for (let k = 0; k < 8; k++) {
      if (told && k === 5) continue
      // BirdNET hears birds in flutes and people in songs.
      if (told && (k === 4 || k !== 5 && tag(TAG.music) > .5 && tag(TOLD_BY[k]) < .05)) for (let i = found.length; i--;) if (found[i].k === k) found.splice(i, 1)
      const of = [...found.filter(q => q.k === k), ...sounds.filter(q => q.k === k)], own = this.sources.filter(s => s.k === k), now = m / THIRDS
      // Talking is a source of its own beside laughter, applause and so on.
      const talk = k === 4
      // One moment alone can sound like anything, more so when BirdNET hears nothing of the group.
      let also = 0
      // The tag is of 3 s, so the sound of a voice says when. Someone reading over loud music is
      // a quarter of the sound or more, and a piano is up to a tenth like a voice.
      if (told && k === 4) { also = tag(TAG.speech) * (1 - .35 * tag(TAG.music)) * clamp((voice.part[VOICE] / voice.all - .08) / .2) }
      else if (told && !r) also = tag(TOLD_BY[k])
      else for (let q = this.live ? w + 2 : m; q <= (this.live ? w + SURE_STEP : until); q++) also = Math.max(also, [q - 1, q, q + 1].reduce((sum, n) => sum + ALSO[k]((this.near(n) || r).details), 0) / (of.length ? 3 : 6))
      let live = own.filter(s => now - Math.max(s.last, s.born) < GONE_S)
      const back = s => { s.born = now; if (!live.includes(s)) live.push(s) }
      // A species or sound that is surer than a half gets the source of its group when that has
      // no name yet.
      if (this.slower === 1) for (const q of talk ? of.filter(q => sounds.includes(q)) : of) {
        if (q.most <= ALONE || live.some(s => s.c === q.c)) continue
        const plain = !talk && live.find(s => s.c === null), known = own.find(s => s.c === q.c)
        if (plain && !known) { plain.c = q.c; plain.name = q.name; plain.own = true; continue }
        const as = live.map(s => of.find(p => p.c === s.c)).filter(Boolean)
        if (live.length >= MOST || as.some(p => alike(p, q) > .6)) continue
        back(known || Object.assign(this.come(k, q.c, q.name), {own: true}))
      }
      const best = of.reduce((p, q) => talk && sounds.includes(q) || p && p.sure >= q.sure ? p : q, null)
      // Whether a source has everything that is heard of the group.
      const whole = s => talk ? s.c === null : live.length === 1
      if (!(talk ? live.some(whole) : live.length) && Math.max(best?.sure || 0, also) >= SURE) back(own.find(s => s.c === null || !talk && s.c === best?.c) || this.come(k, null, this.slower === 1 ? NAMES[k] : ''))
      for (const s of live) {
        const q = s.c === null || live.length === 1 && k < 4 ? best : of.find(p => p.c === s.c)
        const sure = Math.max(q?.sure || 0, whole(s) ? also : 0)
        if (q && q.sure > .1) s.bands = q.bands
        s.at.set(m, {sure, bands: s.bands})
        for (const old of s.at.keys()) if (old < m - 12) s.at.delete(old)
      }
    }
  }

  // The share of the sound that each family has, louder parts more, in moment `m` and `by`
  // frames before and after it.
  shares(m, by) {
    const mid = Math.floor((m + .5) / THIRDS * FPS), part = new Float32Array(OTHER + 1)
    let all = 1e-6
    for (let f = mid - by; f <= mid + by; f += 2) {
      const q = this.tells(f)
      if (!q || f < 0) continue
      for (let r = 0; r < ROWS; r += 2) { const w = 10 ** (.015 * this.cell('level', r, f * 4 + 2)), y = PLAYER_ROW[r]; for (let p = 0; p <= OTHER; p++) { const v = w * q[p * PROWS + y] / 255; part[p] += v; all += v } }
    }
    return {part, all}
  }

  // Singing and the instruments, in moment `m`. When none can be named for a second, it is "Music".
  band(m, told) {
    const music = Math.max(told[TAGS + TAG.music], told[TAGS + TAG.singing] * 2) / 255, {part, all} = this.shares(m, 12)
    const talks = told[TAGS + TAG.speech] > 2.5 * told[TAGS + TAG.singing]
    let any = false
    for (let p = 0; p < OTHER; p++) {
      const sure = music * (p === VOICE && talks ? 0 : clamp((told[THERE + p] / 255 - .3) / .35) * clamp(part[p] / all / .16))
      let s = this.sources.find(s => s.player === p)
      if (!s && sure >= SURE) { s = this.come(5, 'player' + p, PLAYERS[p][1]); s.player = p }
      if (!s) continue
      // A voice that talks now, with hardly any music, doesn't sing any more.
      s.at.set(m, {sure, bands: s.bands, over: p === VOICE && talks && told[TAGS + TAG.speech] > 1.5 * told[TAGS + TAG.music] && part[p] > .3 * all})
      // One that is held on through a quieter moment counts too.
      any ||= s.on || sure >= SURE
    }
    this.vague = any || music < SURE ? 0 : (this.vague || 0) + 1
    any ||= this.vague < THIRDS
    let s = this.sources.find(s => s.k === 5 && s.player === undefined)
    if (!s && music >= SURE && !any) s = this.come(5, null, NAMES[5])
    if (s) s.at.set(m, {sure: any ? 0 : music, bands: s.bands, over: any})
    for (const s of this.sources) if (s.k === 5) for (const old of s.at.keys()) if (old < m - 12) s.at.delete(old)
  }

  // How the sound of each row is divided among `active`: what the second network says of the
  // row, times what is known of each source. What it gives to one that is not there goes to
  // those that are.
  belongs(told, active) {
    if (!told || !active.some(s => s.k === 4 || s.k === 5)) return null
    const here = new Set(active.map(s => s.player)), people = active.some(s => s.k === 4), plain = active.some(s => s.k === 5 && s.player === undefined), v = (p, r) => told[p * PROWS + PLAYER_ROW[r]] / 255
    return (s, r, usual) => {
      if (s.k === 4) return usual * (.03 + (s.own ? .5 * v(VOICE, r) + v(OTHER, r) : v(VOICE, r)))
      if (s.player !== undefined) return usual * (.02 + v(s.player, r))
      let own = v(OTHER, r)
      for (let p = 0; p < OTHER; p++) if (!here.has(p) && !(p === VOICE && people)) own += v(p, r)
      return usual * (.02 + (s.k === 5 || !plain ? own : v(OTHER, r)))
    }
  }

  come(k, c, name) {
    const s = {id: this.ids++, k, c, name, group: NAMES[k], at: new Map(), now: new Float32Array(STEP), bands: new Float32Array(HEARD).fill(1), seen: new Seen(400, 1), gaps: [], last: -99, born: -99, on: false}
    this.sources.push(s)
    return s
  }
}

// How alike two classes are in when and at which frequencies they are heard, -1 to 1. Two
// species that BirdNET hears at the same places are one sound.
function alike(p, q) {
  const a = [], b = []
  for (let i = 0; i < STEPS; i++) for (let j = 0; j < HEARD; j++) { a.push(p.near[i] * p.bands[j]); b.push(q.near[i] * q.bands[j]) }
  const mean = v => v.reduce((s, x) => s + x, 0) / v.length, x = mean(a), y = mean(b)
  let xy = 0, xx = 1e-9, yy = 1e-9
  a.forEach((v, i) => { xy += (v - x) * (b[i] - y); xx += (v - x) ** 2; yy += (b[i] - y) ** 2 })
  return xy / Math.sqrt(xx * yy)
}
