// The plants of the scene in scene.js: each kind of source is another plant.
//
//   birds      a spike: 3 stems, one for each register, with 12 flowers up each
//   people     a hibiscus: 12 wide petals, and a long column with anthers up it. What the
//              voice says moves it as a mouth (voice.js)
//   music      a passion flower: petals, a ring of 36 threads, and arms with round ends
//   insects    an umbel: 36 rays that end in tufts
//   weather    an agave: 36 thorny leaves, and a spire that rises with the loudness
//   mammals    a bat flower: two wings and 36 whiskers. Also the animals of a recording
//              that is played slower, which are bats
//   frogs      3 arums, one for each register, which swell like a throat
//   machines   a screw pine: 72 leaves on a spiral that turns, faster when it is louder
//   other      a lotus: 36 petals in 3 circles
//
// The instruments of music, where they are told apart, are in players.js, and those of some
// other sounds, such as rain, fire, alarms and dogs, in others.js.
//
// In all of them a part has one note: its direction is the note's name, or its height is
// the pitch, and it opens, grows and shines while that sounds. The petals have the shape
// of the kind of sound (petal_* in ../model_echo.py). All parts hang on the stem, so what
// moves the stem moves petals and anthers with it: the wave shakes it, a start pushes its
// head up, and it leans to the side when the pitch goes over what is usual for it.
//
// Three bands across a petal or a leaf are the frequency that it has now, in the colours of
// resistors (`BANDS` in kit.js).
import {hasNotes} from './follow.js'
import {KEYS, RATE, ROWS, TAU, clamp, lerp, since} from './kit.js'
import {PLAYER_FORMS, PLAYER_MOST, aim, players} from './players.js'
import {voices} from './voice.js'
import {otherForm, others} from './others.js'
import {Color} from './three-0.188.min.js'

const KINDS = ['tone', 'stack', 'pulses', 'noise'], GOLD = 2.39996
const FORMS = {Birds: 'spike', People: 'hibiscus', Music: 'passion', Insects: 'umbel', 'Weather and water': 'agave', Mammals: 'bat', Frogs: 'arum', Machines: 'screw'}
// How many of each part there can be.
export const MOST = {stem: 7000, floret: 900, tuft: 420, sword: 900, bract: 90, spathe: 24, club: 24, anther: 700, cup: 700, ...PLAYER_MOST}
const green = new Color('#46602c')

export const formOf = (s, slower) => slower > 1 && s.group === 'Birds' ? 'bat' : PLAYER_FORMS[s.player] || otherForm(s) || FORMS[s.group] || 'lotus'

// A frame: a place and 3 sides, with Y along the plant.
const frame = () => ({o: [0, 0, 0], X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1]})
export class Plants {
  // `scene`: the Echoes, for its parts and colours.
  constructor(scene) {
    this.e = scene
    this.roots = Array.from({length: 4}, frame)
    this.p = [0, 0, 0]; this.q = [0, 0, 0]
    // How loud the notes are, by register and name, and the key that is the loudest of each.
    this.val = Array.from({length: 3}, () => new Float32Array(12)); this.key = Array.from({length: 3}, () => new Uint8Array(12)); this.all = [0, 0, 0]
    this.near = new Float32Array(12)
  }

  // Small plants of a chorus or a crowd, round the sources of a layout.
  room(l) {
    const all = [...l.of], spots = l.spots = []
    if (!all.length) all.push([null, {x: 0, z: 99, size: 1}])
    for (let i = 0; i < 90; i++) {
      const a = i * GOLD, r = 2.6 + 13 * Math.sqrt((i + .5) / 90), x = Math.cos(a) * r * 1.2, z = Math.sin(a) * r * .95 - 1.5, own = all.map(([, b]) => Math.hypot(b.x - x, b.z - z) / b.size), k = own.indexOf(Math.min(...own))
      spots.push({x, z, a, b: all[k][0], free: own[k] < 1.5 || z > 4.2 ? 0 : 1, p: clamp(.5 + x / 34), rank: i / 90})
    }
  }

  // World place of a point of a frame.
  at(F, x, y, z, out) { for (let i = 0; i < 3; i++) out[i] = F.o[i] + x * F.X[i] + y * F.Y[i] + z * F.Z[i]; return out }

  // A part that is long along x, in direction `a` round the frame's axis and `open` rad
  // away from it, with its foot at `r0` from the axis and `y0` along it.
  put(kit, F, a, open, r0, y0, long, wide, thick, c, light, mark) {
    const ca = Math.cos(a), sa = Math.sin(a), so = Math.sin(open), co = Math.cos(open), {X, Y, Z, o} = F
    const v = (x, y, z, i) => x * X[i] + y * Y[i] + z * Z[i], ax = ca * so * long, ay = co * long, az = sa * so * long, bx = -ca * co * thick, by = so * thick, bz = -sa * co * thick, cx = -sa * wide, cz = ca * wide, px = ca * r0, pz = sa * r0
    kit.raw(v(ax, ay, az, 0), v(ax, ay, az, 1), v(ax, ay, az, 2), v(bx, by, bz, 0), v(bx, by, bz, 1), v(bx, by, bz, 2), v(cx, 0, cz, 0), v(cx, 0, cz, 1), v(cx, 0, cz, 2), o[0] + v(px, y0, pz, 0), o[1] + v(px, y0, pz, 1), o[2] + v(px, y0, pz, 2), c.r, c.g, c.b, light, mark)
  }

  // A part that stands along the frame's axis.
  stand(kit, F, x, y, z, wide, high, c, light, mark) {
    const p = this.at(F, x, y, z, this.q), {X, Y, Z} = F
    kit.raw(X[0] * wide, X[1] * wide, X[2] * wide, Y[0] * high, Y[1] * high, Y[2] * high, Z[0] * wide, Z[1] * wide, Z[2] * wide, p[0], p[1], p[2], c.r, c.g, c.b, light, mark)
  }

  // A thread through points (x, y, z in turn) of the scene, thinner to its end.
  thread(P, n, w, c, light, tip = .4) { for (let i = 1; i < n; i++) { const a = i * 3 - 3; this.e.limb(this.e.kit.stem, P[a], P[a + 1], P[a + 2], P[a + 3], P[a + 4], P[a + 5], w * (1 - (1 - tip) * i / n), c.r, c.g, c.b, light) } }

  // A stem from the root to its head, bent by (x, z) at the head. Gives the frame of the
  // head, which looks `face` towards the view. `each(u, place)`: called along it.
  stem(b, F, high, x, z, w, face, c, light, each) {
    const n = 9, P = this.P ||= new Float32Array(3 * 12), foot = b.foot
    for (let i = 0; i < n; i++) { const u = i / (n - 1), k = u * u * (1.5 - .5 * u); P[i * 3] = b.x + x * k; P[i * 3 + 1] = foot + high * u; P[i * 3 + 2] = b.z + z * k }
    this.thread(P, n, w, c, light, .6)
    F.o[0] = b.x + x; F.o[1] = foot + high; F.o[2] = b.z + z
    aim(F, x * 1.5, high, z * 1.5 + face * high)
    if (each) each(P, n)
    return F
  }

  leafy(b, v) { return (this.g ||= new Color()).copy(this.e.tint(b, .1, .12 + .3 * v)).lerp(green, .55).multiplyScalar(1.35) }

  // Draws the plant of source `b`.
  draw(b, s, now, here, focus, wave) {
    b.foot = .02 + this.e.swell(b.x, b.z)
    if (here < .04) return
    const loud = b.loudNow, V = this.val, {K, S} = b
    // The notes stand out from their overtones in music.
    this.noted = b.s.group === 'Music' && b.s.player !== 'Drums' ? this.e.noted : null
    // In a song each instrument has a part of the sound only. Its plant shows its notes next to
    // the loudest that it played just now.
    this.gain = hasNotes(b.s) ? 1 / Math.max(.12, b.full[now]) ** .8 : 1
    this.k = k => Math.min(1, K[k * S + now] * this.gain) * (this.noted ? this.noted[k] : 1)
    // Between two steps of the notes.
    this.part = clamp(s * RATE - now, -.5, .5)
    this.kinds = (b.events.findLast(e => e.t <= s) || {petals: [0, 0, 0]}).petals
    this.most = 0
    for (let r = 0; r < 3; r++) {
      this.all[r] = clamp(b.level[r][now] * 1.5)
      for (let n = 0; n < 12; n++) { let m = 0; for (let k = n + r * 36; k < Math.min(KEYS, (r + 1) * 36); k += 12) { const v = this.k(k); if (v >= m) { m = v; this.key[r][n] = k } } V[r][n] = m }
    }
    this.main = this.all.indexOf(Math.max(...this.all))
    let pop = 0
    since(b.hits, s, .7, (age, [, sal, e]) => { if (!e.soft) pop += sal * Math.exp(-age * 8) })
    // It keeps the time of an even rhythm: it sinks before the next sound is due, and comes up
    // when it is. Not for sounds that come too fast to see that.
    const {even, each, at} = this.e.sound.rhythm(b, s), nod = clamp(even * 1.5 - .4) * clamp((each - .16) / .12) * (at < .12 ? -1 + 2 * at / .12 : 1 - 2 * ((at - .12) / .88) ** 1.6)
    const usual = b.usual[now], key = b.line.loud[now] > .1 ? b.line.key[now] : usual
    Object.assign(this, {b, s, now, loud, focus, wave, pop: Math.min(1, pop), size: b.size * lerp(1, 1.4, clamp(this.e.sound.count - 3)) * lerp(.5 + .42 * focus + .1 * loud, (b.s.player ? .54 + .44 * focus : .36 + .62 * focus) + .08 * loud, clamp(this.e.sound.count - 1)) * clamp(here * 1.5) * (1 + .08 * nod), lean: clamp((key - usual) / 30, -.5, .5) * loud})
    this[b.form]()
    // Where the ribbon of its pitch comes out.
    const o = this.roots[b.form === 'agave' ? 1 : 0].o, y = {lotus: .6, passion: .3, hibiscus: .9, umbel: .5, bat: .1, arum: .5}[b.form] || 0
    b.head = [o[0], o[1] + y * this.size, o[2]]
  }

  // The marks of the loudest of some notes, [register, name] each.
  marks(...of) { const [r, n] = of.reduce((p, q) => this.val[q[0]][q[1]] > this.val[p[0]][p[1]] ? q : p); return this.e.mark(this.key[r][n], this.val[r][n]) }

  // How far a note of a register is on, with a part of the notes beside it and of a noise.
  on(r, n) { const v = this.val[r]; return clamp(Math.max(v[n], .4 * v[(n + 1) % 12], .4 * v[(n + 11) % 12], .6 * this.all[r])) }
  shake(i) { return this.wave[(i * 23) % 512] * this.loud }

  // How a part swings that hangs on semitones `a` to `b`, every `step`: each time their sound gets
  // louder it is pushed, and then it swings `hz` times a second, less and less in about `fade`
  // seconds. -1 to 1. `this.turn` is the same a quarter of a swing later.
  swing(a, b, hz, fade, step = 1) {
    const {K, S} = this.b, now = this.now, n = Math.min(now, Math.ceil(fade * 3 * RATE)), w = TAU * hz / RATE, go = Math.exp(-1 / RATE / fade), cw = Math.cos(w), sw = Math.sin(w)
    a = Math.max(0, Math.floor(a)); b = Math.min(KEYS, b)
    let x = 0, y = 0
    for (let t = now - n + 1; t <= now; t++) {
      // How much louder a semitone got: also when the note before it was as loud, as in a tune
      // that is played without gaps.
      let m = 0
      for (let k = a; k < b; k += step) { const v = K[k * S + t] - K[k * S + t - 1]; if (v > m) m = v }
      // Turned by one step, and pushed.
      const u = (x * cw + y * sw) * go
      y = (y * cw - x * sw) * go + m
      x = u
    }
    const f = w * this.part, c = Math.cos(f), s = Math.sin(f)
    this.turn = Math.tanh((y * c - x * s) * this.gain * 1.3)
    return Math.tanh((x * c + y * s) * this.gain * 1.3)
  }

  // Bits that the sound of semitones `a` to `b` blows out: one every 1/12 s, as large as it was
  // loud then. They leave point `o` in direction D, `far` sizes a second, and go up by `rise`.
  blow(a, b, o, D, far, rise, life, c, big = 1) {
    const {s, size, e} = this, base = e.sound.D.base, id = Math.floor((s + base) * 12), G = this.gain
    for (let j = 0; j < life * 12; j++) {
      // Fixed to its moment, not to the picture's.
      const t = (id - j) / 12 - base, age = s - t, then = Math.round(t * RATE)
      if (then < 0 || age > life) continue
      let v = 0
      for (let k = Math.max(0, a); k < Math.min(KEYS, b); k += 2) v = Math.max(v, this.b.K[k * this.b.S + then])
      v = Math.min(1, v * G) * this.b.s.here[Math.min(this.b.s.here.length - 1, Math.floor(then / 4))] / 255
      if (v < .25) continue
      const q = (id - j) * GOLD + a, g = size * .06 * big * v * clamp((life - age) * 3) * clamp(age * 9), r = age * 3 + q, cr = Math.cos(r), sr = Math.sin(r), out = size * far * v * (1 - Math.exp(-age * 2.2)) / 2.2 * 2, w = size * .22 * (.2 + age)
      const y = o[1] + D[1] * out + size * rise * age + w * .6 * Math.sin(q * 1.7)
      if (y > 0) e.kit.seed.raw(cr * g, sr * g, 0, -sr * g, cr * g, 0, 0, 0, g, o[0] + D[0] * out + w * Math.cos(q), y, o[2] + D[2] * out + w * Math.sin(q), c.r, c.g, c.b, .1 + .6 * v * clamp(1.2 - age))
    }
  }

  petal(r, kind = 'petal_') { return this.e.kit[kind + KINDS[this.kinds[r]]] }

  // The notes that sound together or did so just now: an arm for each, out of the
  // middle of the flower, with a round end. It fades in 2.6 s and stands up again with its note.
  arms(F, y0, long) {
    const {b, s, now, size, e} = this, done = this.done ||= new Map()
    done.clear()
    since(b.hits, s, 2.6, (age, [, sal, q]) => { if (q.soft || q.main === 3 || sal < .1) return; const fade = clamp((2.6 - age - .5 * e.push(b, q.t, s)) / 1.7); for (const [k, v] of q.notes) if (fade > (done.get(k)?.fade || 0)) done.set(k, {fade, age, sal, v}) })
    for (const [k, {fade, age, sal, v}] of done) {
      const p = k / KEYS, on = Math.max(this.k(k), Math.exp(-age * 8)), a = (k % 12 + Math.floor(k / 12 % 3) / 3) / 12 * TAU, L = long * (.55 + .6 * p) * (.6 + .4 * on) * (.6 + .4 * sal) * fade ** .5, open = 1.15 - .75 * p + .5 * (1 - on), P = this.T ||= new Float32Array(3 * 12), sh = .16 * this.shake(k * 5) * long
      for (let i = 0; i < 5; i++) { const u = i / 4, o = open * (.35 + .75 * u), l = L * u; this.at(F, Math.cos(a) * Math.sin(o) * l - Math.sin(a) * sh * u, y0 + Math.cos(o) * l, Math.sin(a) * Math.sin(o) * l + Math.cos(a) * sh * u, this.p); P[i * 3] = this.p[0]; P[i * 3 + 1] = this.p[1]; P[i * 3 + 2] = this.p[2] }
      this.thread(P, 5, size * (.03 + .014 * sal * v) * fade ** .5, e.tint(b, p, .4), .05 + .5 * sal * on)
      const q = size * (.05 + .14 * v * sal) * (1.25 - .6 * p) * fade ** .6 * (.6 + .65 * on), G = this.roots[3]
      G.o[0] = P[12]; G.o[1] = P[13] - q * .1; G.o[2] = P[14]
      aim(G, P[12] - P[9], P[13] - P[10], P[14] - P[11])
      this.stand(e.kit.cap, G, 0, 0, 0, q, q, e.accent(b, p, .5), .08 + .8 * sal * on)
    }
  }

  // Circles of petals round the frame's axis. `n`: how many in each, `long`, `wide`,
  // and `rest`: how far each circle is open when silent.
  petals(F, n, long, wide, rest, most) {
    const {b, size, focus} = this
    for (let r = 0; r < rest.length; r++) for (let i = 0; i < n; i++) {
      const step = 12 / n
      let own = 0, w = 0
      for (let k = 0; k < step; k++) { own = Math.max(own, this.val[r][i * step + k]); w = Math.max(w, this.on(r, i * step + k)) }
      const sh = this.shake(i * 3 + r * 7), open = Math.min(most - .2 * r + .1, rest[r] + (most - .2 * r - rest[r]) * w ** .7 + .14 * sh) + (n < 12 ? (i % 2 - .5) * .2 : 0), a = (i + r / rest.length) / n * TAU + .06 * sh
      this.put(this.petal(r), F, a, open, size * .07, size * (.05 * r + (n < 12 ? .05 * (1 - i % 2) : 0)), size * long[r] * (.72 + .3 * w + .3 * own), size * wide[r] * (.8 + .2 * w + .2 * own), size, this.e.tint(b, .12 + r * (n < 12 ? .17 : .28) + .12 * own, (i % 2 ? 0 : .18) + .42 * own + .12 * w), .03 + (n < 12 ? .26 : .5) * own * own * (.35 + .65 * focus), this.marks(...Array.from({length: step}, (_, k) => [r, i * step + k])))
    }
  }

  lotus() {
    const {b, size, loud, e} = this, F = this.roots[0]
    F.o[0] = b.x; F.o[1] = b.foot; F.o[2] = b.z
    aim(F, this.lean * .5 + .05 * this.shake(3), 1, 0)
    this.petals(F, 12, [.98, .83, .68], [.9, .76, .62], [.74, .5, .24], 1.3)
    this.stand(e.kit.core, F, 0, 0, 0, size * (.36 + .3 * loud), size * (.62 + .34 * loud), e.accent(b, .3, .2 + .5 * loud), .04 + .5 * loud * loud * this.focus)
    this.arms(F, size * .5, size * 1.7)
  }

  passion() {
    const {b, size, loud, pop, focus, e} = this, nod = b.s.player === 'Voice' ? 0 : this.swing(0, KEYS, 1.5, .55), high = size * (1.12 + .25 * pop + .1 * this.turn * !!nod), F = this.stem(b, this.roots[0], high, size * (this.lean + .1 * this.shake(2) + .3 * nod), size * .25, size * .15, .8 - .25 * pop, this.leafy(b, loud), .02)
    // Two leaves on the stem, open with the lower registers.
    const G = aim(this.roots[1], 0, 1, 0)
    for (const m of [0, 1]) { G.o[0] = b.x; G.o[1] = b.foot + high * (.12 + .15 * m); G.o[2] = b.z; this.put(e.kit.bract, G, m ? 2.8 : .3, 1.2 + .3 * this.all[m], 0, 0, size * .85, size * .8, size * .8, this.leafy(b, this.all[m]), .03) }
    // Outer petals: all registers of a note's name. Between them the darker ones under it.
    const v = this.near
    for (let n = 0; n < 12; n++) v[n] = Math.max(this.on(0, n), this.on(1, n), this.on(2, n))
    // They beat when their note starts.
    const beat = Array.from({length: 12}, (_, n) => this.swing(n, KEYS, 2.3, .4, 12))
    for (let i = 0; i < 24; i++) {
      const under = i % 2, n = i >> 1, w = under ? Math.max(v[n], v[(n + 1) % 12]) * .7 : v[n], sh = this.shake(i * 3)
      this.put(this.petal(this.main), F, i / 24 * TAU, 1.2 + .38 * w + .1 * sh - .5 * beat[n], size * .06, under ? -size * .05 : 0, size * (under ? .8 : .86) * (.8 + .4 * w), size * (.62 + .2 * w), size * .7, e.tint(b, under ? .1 : .3, (under ? .05 : .3) + .45 * w), .03 + (under ? .1 : .45) * w * w * focus, under ? 0 : this.marks([0, n], [1, n], [2, n]))
    }
    // The threads: dark, then pale, then the other colour. Each is one note and trembles with it.
    const P = this.T ||= new Float32Array(3 * 12)
    for (let i = 0; i < 72; i++) {
      const k = i >> 1, r = k % 3, n = Math.floor(k / 3), own = this.val[r][n], on = this.on(r, n), a = i / 72 * TAU, L = size * (.42 + .1 * r + .34 * own + .1 * on), lift = .3 + .45 * own + .25 * this.wave[(i * 37) % 512] * own
      for (let j = 0; j < 4; j++) { const u = .16 + .84 * j / 3; this.at(F, Math.cos(a) * L * u, size * .16 + L * lift * u * u, Math.sin(a) * L * u, this.p); P[j * 3] = this.p[0]; P[j * 3 + 1] = this.p[1]; P[j * 3 + 2] = this.p[2] }
      for (let j = 1; j < 4; j++) { const c = j === 1 ? e.tint(b, 0, .02) : j === 2 ? e.tint(b, 1, .75) : e.accent(b, r / 3, .35 + .3 * own), q = j * 3; e.limb(e.kit.stem, P[q - 3], P[q - 2], P[q - 1], P[q], P[q + 1], P[q + 2], size * (.04 - .005 * j) * (1 + .2 * own), c.r, c.g, c.b, .05 + .9 * own * own) }
      const H = this.roots[2], q = size * .05 * (1 + .4 * own)
      H.o[0] = P[9]; H.o[1] = P[10]; H.o[2] = P[11]
      aim(H, P[9] - P[6], P[10] - P[7], P[11] - P[8] + .001)
      this.stand(e.kit.cap, H, 0, -q * .5, 0, q, q, e.accent(b, r / 3, .4 + .3 * own), .05 + .8 * own * own)
    }
    // The column, five anthers that hang from it, and the arms of the chord.
    const up = size * (.26 + .16 * loud), c = e.accent(b, .2, .3 + .3 * loud), top = this.at(F, 0, up, 0, this.p)
    e.limb(e.kit.stem, F.o[0], F.o[1], F.o[2], top[0], top[1], top[2], size * .085, c.r, c.g, c.b, .05 + .3 * loud)
    for (let i = 0; i < 5; i++) { const a = (i + .5) / 5 * TAU, o = 1.35 + .5 * loud; this.put(e.kit.stem, F, a, o, 0, up * .75, size * .26, size * .03, size * .03, c, .05); this.put(e.kit.anther, F, a, o + .2, size * .26, up * .75 + Math.cos(o) * size * .26, size * .2, size * .2, size * .2, e.accent(b, .7, .5), .1 + .4 * loud) }
    this.arms(F, up, size * 1.15)
  }

  hibiscus() {
    const {b, size, loud, pop, focus, e} = this, V = e.said, high = size * (.5 + .2 * pop), F = this.stem(b, this.roots[0], high, size * (this.lean * .7 + .08 * this.shake(2)), size * .2, size * .12, .38 - .1 * pop, this.leafy(b, loud), .02)
    const G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 5; i++) this.put(e.kit.bract, G, i / 5 * TAU + .5, 1.25 + .08 * this.shake(i), 0, 0, size * (.8 + .3 * this.all[i % 3]), size * .75, size * .6, this.leafy(b, this.all[i % 3]), .02)
    // Two circles of wide petals that overlap. A circle opens as one, so that its petals
    // don't cut through each other. The longest petals are the notes that sound.
    for (let r = 0; r < 2; r++) {
      const R = r * 2, on = [0, 1, 2, 3, 4, 5].map(i => Math.max(this.on(R, i * 2), this.on(R, i * 2 + 1))), w = on.reduce((a, v) => a + v, 0) / 6, open = [1.12, .7][r] + [.3, .34][r] * Math.max(w, this.all[R]) ** .7 + .05 * this.shake(r * 7)
      for (let i = 0; i < 6; i++) {
        const own = Math.max(this.val[R][i * 2], this.val[R][i * 2 + 1]), a = (i + r * .5) / 6 * TAU, [wide, longer] = this.lips(V, a, r, open)
        this.put(this.petal(R, 'broad_'), F, a, wide, size * .06, size * .07 * r, size * [1.12, .8][r] * (.76 + .14 * w + .24 * own) * longer, size * [1.12, .84][r] * (.85 + .15 * w), size * .9, e.tint(b, .1 + .26 * r + .12 * own, .12 + .06 * (i % 2) + .42 * own + .12 * on[i]), .03 + .26 * own * own * (.35 + .65 * focus), this.marks([R, i * 2], [R, i * 2 + 1]))
      }
    }
    // The column is as long as the voice is loud, and bends with its wave.
    const L = size * (.85 + .65 * loud), P = this.T ||= new Float32Array(3 * 12), bend = u => size * .16 * this.wave[Math.floor(u * 170)] * loud * u
    for (let i = 0; i < 9; i++) { const u = i / 8; this.at(F, bend(u), L * u, size * .12 * u * u, this.p); P[i * 3] = this.p[0]; P[i * 3 + 1] = this.p[1]; P[i * 3 + 2] = this.p[2] }
    this.thread(P, 9, size * .1, e.tint(b, .9, .5), .05 + .14 * loud * loud * focus, .55)
    this.collars(V, F, L, u => [bend(u), size * .12 * u * u])
    // Anthers up the column, low pitches at its foot.
    for (let i = 0; i < 30; i++) {
      const u = .28 + .66 * i / 29, k = Math.floor((.12 + .7 * i / 29) * KEYS), own = Math.max(b.K[k * b.S + this.now], b.K[(k + 1) * b.S + this.now], b.K[(k + 2) * b.S + this.now]), a = i * GOLD, out = size * (.09 + .2 * own), y = L * u, x = bend(u), z = size * .12 * u * u
      const G2 = this.roots[2]
      this.at(F, x, 0, z, G2.o); G2.X = F.X; G2.Y = F.Y; G2.Z = F.Z
      this.put(e.kit.stem, G2, a, 1.15, 0, y, out, size * .022, size * .022, e.tint(b, .8, .5), .05 + .4 * own)
      this.put(e.kit.anther, G2, a, 1.15, out * .912, y + out * .41, size * (.1 + .12 * own), size * (.14 + .14 * own), size * (.14 + .14 * own), e.accent(b, i / 30, .4 + .15 * own), .06 + .5 * own * own)
    }
    this.roots[2] = frame()
    for (let i = 0; i < 5; i++) { const a = i / 5 * TAU, d = size * .09, q = size * (.05 + .035 * loud); this.stand(e.kit.cap, F, bend(1) + Math.cos(a) * d, L + size * .04, size * .12 + Math.sin(a) * d, q, q, e.accent(b, .1, .5), .1 + .5 * loud) }
    if (e.voice_) { this.pollen(e.voice_, F, this.at(F, bend(1), L, size * .12, [0, 0, 0])); this.petalsAfloat(e.voice_) }
  }

  spike() {
    const {b, size, loud, pop, focus, now, e} = this, G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 8; i++) { const v = this.all[i % 3]; this.put(this.petal(i % 3), G, i * GOLD, .6 + .09 * i + .2 * v + .1 * this.shake(i), size * .05, 0, size * (1.05 + .3 * v), size * .55, size, this.leafy(b, v), .03 + .15 * v) }
    for (let r = 0; r < 3; r++) {
      const used = clamp(.3 + 1.1 * b.used[r][now]), side = [.9, -.75, .12][r] * size * (1 - .3 * pop), high = size * [1.25, 1.75, 2.35][r] * used * (1 + .1 * pop), w = size * .075 * (.5 + .5 * used)
      this.stem(b, this.roots[0], high, side + size * (this.lean * .6 + .12 * this.shake(r * 9)), size * (.25 + .1 * r), w, 0, this.leafy(b, this.all[r]), .02, (P, n) => {
        for (let k = 0; k < 12; k++) {
          // From low at the foot to high at the tip. A flower is a bud until its note sounds.
          const u = .3 + .68 * k / 11, own = this.val[r][k], on = this.on(r, k), x = u * (n - 1), i = Math.min(n - 2, Math.floor(x)), f = x - i, H = this.roots[2]
          for (let j = 0; j < 3; j++) H.o[j] = lerp(P[i * 3 + j], P[i * 3 + 3 + j], f)
          aim(H, .1 * this.shake(k * 3 + r), 1, 0)
          const long = size * (.62 - .28 * (k / 11)) * used * (.62 + .45 * on + .4 * own), wide = long * (.5 + .75 * on ** .7), a = Math.PI / 2 + (k % 2 ? 1 : -1) * (.85 - .25 * (k % 3)), droop = 1.5 - .5 * u - .3 * own
          this.put(e.kit.floret, H, a, droop, w * .3, 0, long, wide, wide, e.tint(b, .35 + .2 * r + .2 * own, .4 + .5 * own + .1 * (k % 2)), .1 + .7 * own * own * (.4 + .6 * focus), this.marks([r, k]))
        }
      })
    }
  }

  umbel() {
    const {b, size, loud, pop, focus, e} = this, high = size * (1.3 + .16 * pop), F = this.stem(b, this.roots[0], high, size * (this.lean * .5 + .1 * this.shake(2)), size * .15, size * .085, .22, this.leafy(b, loud), .02), G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 9; i++) { const v = this.all[i % 3]; this.put(e.kit.sword, G, i * GOLD, .5 + .1 * i + .15 * v, 0, 0, size * (.75 + .3 * v), size * .5, size * .7, this.leafy(b, v), .03) }
    // The collar under the rays has the petals of the kind of sound.
    for (let i = 0; i < 9; i++) { const v = this.on(this.main, Math.floor(i * 4 / 3)); this.put(this.petal(this.main), F, i / 9 * TAU, 1.95 - .5 * v, 0, 0, size * (.42 + .2 * v), size * .4, size * .5, e.tint(b, .2, .1 + .4 * v), .04 + .3 * v * v) }
    const P = this.T ||= new Float32Array(3 * 12), H = this.roots[2]
    for (let r = 0; r < 3; r++) for (let n = 0; n < 12; n++) {
      const own = this.val[r][n], on = this.on(r, n), a = (n + r / 3) / 12 * TAU, open = [1.38, .92, .42][r] - .12 * loud, L = size * [1.0, .98, .95][r] * (.7 + .25 * on + .25 * own), sh = .2 * this.wave[(n * 41 + r * 17) % 512] * on
      for (let i = 0; i < 4; i++) { const u = i / 3, o = open * (.55 + .45 * u) + sh * u, l = L * u; this.at(F, Math.cos(a) * Math.sin(o) * l, Math.cos(o) * l, Math.sin(a) * Math.sin(o) * l, this.p); P[i * 3] = this.p[0]; P[i * 3 + 1] = this.p[1]; P[i * 3 + 2] = this.p[2] }
      this.thread(P, 4, size * .035, this.leafy(b, on), .03 + .3 * own, .5)
      H.o[0] = P[9]; H.o[1] = P[10]; H.o[2] = P[11]
      aim(H, P[9] - P[6], P[10] - P[7], P[11] - P[8] + .001)
      const q = size * (.3 + .2 * on + .3 * own)
      this.stand(e.kit.tuft, H, 0, -q * .05, 0, q, q, own > .3 ? e.accent(b, r / 3, .3 + .4 * own) : e.tint(b, .3 + .25 * r, .3 + .3 * on), .06 + 1.1 * own * own * (.4 + .6 * focus))
    }
  }

  agave() {
    const {b, size, loud, focus, e} = this, F = aim(this.roots[0], this.lean * .3 + .05 * this.shake(2), 1, 0)
    F.o[0] = b.x; F.o[1] = b.foot; F.o[2] = b.z
    for (let r = 0; r < 3; r++) for (let n = 0; n < 12; n++) {
      const own = this.val[r][n], w = this.on(r, n), sh = this.shake(n * 5 + r)
      this.put(e.kit.sword, F, (n + r / 3) / 12 * TAU + .04 * sh, [1.02, .66, .3][r] + .32 * w + .1 * sh, size * .1, size * .04 * r, size * [1.45, 1.3, 1.1][r] * (.72 + .3 * w + .25 * own), size * (1.5 + .4 * w), size, e.tint(b, .15 + .28 * r, (n % 2 ? .05 : .2) + .5 * own), .03 + .5 * own * own + .12 * w, this.marks([r, n]))
    }
    // The spire, with small flowers up it that open by pitch.
    const high = size * (.6 + 1.9 * loud), G = this.stem(b, this.roots[1], high, size * (this.lean * .5 + .16 * this.shake(5)), 0, size * .1, 0, e.tint(b, .3, .15), .03 + .2 * loud, (P, n) => {
      for (let i = 0; i < 20; i++) {
        const u = .38 + .6 * i / 19, x = u * (n - 1), j = Math.min(n - 2, Math.floor(x)), H = aim(this.roots[2], 0, 1, 0), v = Math.max(b.K[Math.floor(i / 20 * KEYS) * b.S + this.now], .7 * this.all[Math.floor(i / 7)]), a = i * GOLD, q = size * (.12 + .26 * v) * (1.2 - .6 * u)
        for (let k = 0; k < 3; k++) H.o[k] = lerp(P[j * 3 + k], P[j * 3 + 3 + k], x - j)
        aim(H, Math.cos(a), .55, Math.sin(a) + .01)
        this.stand(e.kit.cup, H, 0, 0, 0, q * (.6 + .7 * v), q, e.accent(b, i / 20, .35 + .3 * v), .05 + .8 * v * v * focus)
      }
    })
    this.stand(e.kit.club, G, 0, 0, 0, size * .3, size * .3, e.accent(b, .8, .4), .05 + .4 * loud)
  }

  bat() {
    const {b, size, loud, pop, focus, now, e} = this, high = size * (1.3 + .25 * pop), F = this.stem(b, this.roots[0], high, size * (this.lean + .1 * this.shake(2)), size * .3, size * .09, .95, this.leafy(b, loud), .02), G = aim(this.roots[1], 0, 1, 0), up = -Math.PI / 2
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 6; i++) { const v = this.all[i % 3]; this.put(e.kit.bract, G, i / 6 * TAU + .3, .75 + .2 * v + .05 * (i % 2), 0, 0, size * (1 + .3 * v), size * .6, size * .8, this.leafy(b, v), .02) }
    // The wings beat with each start, the left one larger for low sound and the right one
    // for high: two large ones up, two small ones down.
    for (const m of [-1, 1]) {
      this.put(e.kit.bract, F, up + m * (.62 + .25 * pop), 1.42 - .75 * pop + .1 * this.shake(3 + m), size * .04, 0, size * (1.1 + .25 * loud + .25 * this.all[m < 0 ? 0 : 2]), size * (1.2 + .3 * this.all[m < 0 ? 0 : 2]), size, e.tint(b, .12, .05 + .25 * pop), .03 + .1 * pop * focus)
      this.put(e.kit.bract, F, -up + m * .75, 1.5 - .4 * pop, size * .04, size * .02, size * .62, size * .75, size * .6, e.tint(b, .3, .1 + .3 * pop), .04 + .2 * pop)
    }
    // The whiskers, low notes at the left. They hang down, and stand out with their note.
    const P = this.T ||= new Float32Array(3 * 12)
    for (let i = 0; i < 36; i++) {
      const own = Math.max(...[0, 1, 2].map(k => b.K[Math.min(KEYS - 1, i * 3 + k) * b.S + now])), a = Math.PI - (i + .5) / 36 * Math.PI, L = size * (.85 + .25 * Math.sin(i * 1.7) ** 2 + 1.3 * own), tremble = size * .12 * own
      const x0 = Math.cos(a), z0 = Math.sin(a) * .7, at = this.at(F, x0 * size * .06, size * .06, z0 * size * .06, this.p), [px, py, pz] = at
      for (let j = 0; j < 7; j++) {
        const u = j / 6, out = L * u * (1 - .3 * u * (1 - own)), fall = L * u * u * (.85 - .95 * own), y = size * .3 * Math.sin(u * 2)
        const q = this.at(F, x0 * out, y, z0 * out * .6, this.q)
        P[j * 3] = q[0] - F.o[0] + px + tremble * this.wave[(i * 13 + j * 40) % 512] * u; P[j * 3 + 1] = Math.max(b.foot + .03, q[1] - F.o[1] + py - fall); P[j * 3 + 2] = q[2] - F.o[2] + pz
      }
      this.thread(P, 7, size * (.022 + .02 * own), e.tint(b, i / 36, .25 + .5 * own), .05 + .8 * own * own, .5)
      if (own > .15) { const H = this.roots[2]; H.o[0] = P[18]; H.o[1] = P[19]; H.o[2] = P[20]; aim(H, 0, 1, 0); this.stand(e.kit.cap, H, 0, -size * .05 * own, 0, size * .13 * own, size * .13 * own, e.accent(b, i / 36, .5), .1 + own) }
    }
    // Its flowers, in a bunch.
    for (let i = 0; i < 9; i++) { const v = this.on(Math.floor(i / 3), i % 12), a = i * GOLD, d = size * .055 * Math.sqrt(i), H = this.roots[2]; this.at(F, Math.cos(a) * d * 2, size * .08, Math.sin(a) * d * 2, H.o); aim(H, F.Y[0] + .5 * Math.cos(a), F.Y[1] - .3 * Math.sin(a), F.Y[2]); this.stand(e.kit.cup, H, 0, 0, 0, size * (.16 + .2 * v), size * (.24 + .16 * v), e.accent(b, i / 9, .15 + .35 * v), .05 + .28 * v * v) }
  }

  arum() {
    const {b, size, loud, pop, focus, now, e} = this, G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 7; i++) { const v = this.all[i % 3]; this.put(e.kit.bract, G, i / 7 * TAU, .85 + .12 * (i % 3) + .15 * v, 0, 0, size * (.95 + .25 * v), size * .85, size * .8, this.leafy(b, v), .02) }
    for (let r = 0; r < 3; r++) {
      const used = clamp(.45 + b.used[r][now]), v = Math.max(this.all[r], ...this.val[r]), F = this.stem(b, this.roots[0], size * [.55, .95, 1.3][r] * used, size * ([-.62, .6, -.05][r] + this.lean * .4 + .1 * this.shake(r * 11)), size * [.5, .35, .05][r], size * .11 * used, .28, this.leafy(b, v), .02)
      // It swells and shines like a throat.
      const high = size * [1.15, 1, .85][r] * used * (.85 + .2 * v), wide = size * [1.25, 1, .8][r] * used * (.6 + .95 * v + .1 * this.shake(r * 5))
      this.stand(e.kit.spathe, F, 0, 0, 0, wide, high, e.tint(b, .2 + .3 * r, .25 + .4 * v), .04 + .6 * v * v * focus)
      this.stand(e.kit.club, F, 0, high * .12, 0, size * .75 * used * (.7 + .5 * v), high * (.72 + .22 * v + .1 * pop), e.accent(b, r / 3, .4 + .25 * v), .08 + 1.0 * v * v)
    }
  }

  screw() {
    const {b, size, loud, focus, now, e} = this, high = size * (1.9 + .35 * loud), turned = b.turned[now], G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    // Roots like stilts, that stand wider when it is low and loud.
    for (let i = 0; i < 7; i++) { const a = i / 7 * TAU + .3, r = size * (.3 + .16 * this.all[0] + .05 * this.shake(i * 7)), c = this.leafy(b, .5 * this.all[0]); e.limb(e.kit.stem, b.x, b.foot + high * (.16 + .02 * i), b.z, b.x + Math.cos(a) * r, b.foot - .05, b.z + Math.sin(a) * r, size * .055, c.r, c.g, c.b, .02) }
    // 72 leaves on a spiral up the stem, from low to high. The spiral turns.
    this.stem(b, this.roots[0], high, size * (this.lean * .5 + .2 * this.shake(2)), size * .1, size * .13, .1, this.leafy(b, loud), .03, (P, n) => {
      for (let i = 0; i < 72; i++) {
        const u = i / 71, x = (.2 + .79 * u) * (n - 1), j = Math.min(n - 2, Math.floor(x)), H = this.roots[2], k = Math.floor(u * (KEYS - 2)), own = Math.max(b.K[k * b.S + now], b.K[(k + 1) * b.S + now]), v = Math.max(own, .6 * this.all[Math.min(2, Math.floor(u * 3))])
        for (let q = 0; q < 3; q++) H.o[q] = lerp(P[j * 3 + q], P[j * 3 + 3 + q], x - j)
        aim(H, P[j * 3 + 3] - P[j * 3], P[j * 3 + 4] - P[j * 3 + 1], .001)
        this.put(e.kit.sword, H, i * TAU / 12.6 + turned, 1.75 - 1.35 * u - .4 * v + .12 * this.shake(i), size * .05, 0, size * (1.15 - .35 * u) * (.62 + .3 * v + .25 * own), size * (.75 + .3 * own), size * .8, e.tint(b, u, .12 + .55 * own + .1 * (i % 2)), .03 + .8 * own * own * (.4 + .6 * focus), e.mark(k, own))
      }
    })
  }

  // A chorus or a crowd: many small plants round the sources. Each has one frequency, low
  // at the left, is as tall as that was loud lately, and opens when it sounds. `birds` and
  // `people`: how much of each kind there is, 0 to 1. `slow`: how loud each row was lately.
  field(t, birds, people, slow, most, top) {
    const much = Math.max(birds, people), e = this.e, {D, lay, lain, laid} = e.sound, T = slow.length / ROWS
    if (much < .05) return
    const n = clamp(much * 1.15), wave = e.now
    lay.spots.forEach((q, i) => {
      const grown = clamp((n - q.rank * .85) * 5) * (lain ? lerp(lain.spots[i].free, q.free, laid) : q.free)
      if (grown <= 0) return
      const row = Math.round(q.p * (ROWS - 1)), v = clamp(D.level[row * T + t] / top * 1.15), was = clamp(slow[row * T + t] / most), high = grown * (.6 + .95 * was + .3 * v + .3 * q.p), foot = e.swell(q.x, q.z), sway = .22 * v * wave[(i * 31) % 512], b = q.b, H = this.roots[2], stem = this.leafy(b, v), P = this.T ||= new Float32Array(3 * 12)
      for (let k = 0; k < 4; k++) { const u = k / 3; P[k * 3] = q.x + (sway + .16 * Math.cos(q.a * 3)) * u * u; P[k * 3 + 1] = foot + high * u; P[k * 3 + 2] = q.z + .1 * u * u }
      this.thread(P, 4, .035 * grown, stem, .02, .6)
      const G = aim(this.roots[1], 0, 1, 0)
      G.o[0] = q.x; G.o[1] = foot; G.o[2] = q.z
      for (let k = 0; k < 3; k++) this.put(e.kit.bract, G, q.a + k * 2.1, .8 + .2 * v, 0, 0, high * .55, high * .3, high * .4, stem, .02)
      if (birds > people) for (let k = 0; k < 5; k++) {
        const u = .5 + .125 * k, j = Math.min(2, Math.floor(u * 3)), f = u * 3 - j, on = clamp(v * 1.4 - .12 * k), long = grown * (.42 - .045 * k) * (.6 + .7 * on)
        for (let m = 0; m < 3; m++) H.o[m] = lerp(P[j * 3 + m], P[j * 3 + 3 + m], f)
        aim(H, 0, 1, 0)
        this.put(e.kit.floret, H, Math.PI / 2 + (k % 2 ? .9 : -.9), 1.3 - .3 * u, 0, 0, long, long * (.45 + .8 * on), long * (.45 + .8 * on), e.tint(b, q.p, .35 + .5 * on), .08 + .7 * on * on)
      } else {
        H.o[0] = P[9]; H.o[1] = P[10] - .02; H.o[2] = P[11]
        aim(H, sway * 1.5 + .12 * Math.cos(q.a * 3), 1, .28)
        const r = grown * (.34 + .26 * was)
        this.stand(e.kit.cup, H, 0, 0, 0, r * (.6 + 1.3 * v), r * (1.25 - .25 * v), e.tint(b, q.p, .25 + .5 * v), .06 + .7 * v * v)
      }
    })
  }
}

Object.assign(Plants.prototype, players, voices, others)
