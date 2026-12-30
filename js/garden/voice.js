// What a voice does, in the flower of people and of singing. The app measures it
// (oversample-core/src/dsp/garden_voice.rs) and gives it with `Box.voice` (app.js):
//
//   the vowel        the flower is a mouth: open for "ah", wide and flat for "ee", small and
//                    round for "oo", closed for m, n, p and t
//   the formants     three collars on the column, each at the height of its frequency and in
//                    its colour of the resistors, the same as the joints of the horsetail
//   s, sh and f      pollen from the tip of the column, thrown as far as the samples of the
//                    sound are high
//   the syllables    petals that stand on the water. Each comes up as it is spoken, is as wide as
//                    it is long, and as high as its vowel is open. They go round the plant at an
//                    even speed, further out where the pitch is higher, so that a pause is a gap
//   the pitch        the vine follows it (`ribbon` in scene.js)
import {BANDS, KEYS, LOW_KEY, RATE, TAU, clamp, digitsOf, lerp, markOf} from './kit.js'
import {WAVE_RATE} from './follow.js'
import {aim} from './players.js'

export const SAID = 50, VALUES = 9, VOWEL = 1, HISS = 2, STOP = 3, NASAL = 4, GLIDE = 5
// How open the mouth is for each kind of speech sound. A vowel says so itself.
const OPEN = [.3, 0, .22, 0, .04, .34]
// Where the first three formants of a voice can be, Hz. What is outside of it is noise or
// an instrument.
const USUAL = [[180, 1100], [650, 3200], [1500, 4300]]
const DRIFT_S = 9.2

const keyOf = hz => 69 + 12 * Math.log2(hz / 440) - LOW_KEY

export class Voice {
  // `readings`: VALUES numbers for each 20 ms from `from` s on. `syllables`: when each is
  // loudest, begins and ends.
  constructor(from, to, heard, readings, syllables) { Object.assign(this, {from, to, heard, readings, syllables, count: readings.length / VALUES}) }

  // Around the moment `s`, as a mean of 5 readings that goes on evenly.
  at(s) {
    const R = this.readings, x = (s - this.from) * SAID - .5
    if (x < -1 || x > this.count) return null
    const q = this.said ||= {f: [0, 0, 0], on: [0, 0, 0]}
    let all = 0, open = 0, known = 0, vowel = 0, spread = 0, hiss = 0, pitch = 0, voiced = 0
    const f = [0, 0, 0], on = [0, 0, 0]
    for (let i = Math.max(0, Math.ceil(x - 2.5)); i <= Math.min(this.count - 1, x + 2.5); i++) {
      const w = 1 - Math.abs(i - x) / 2.6, r = i * VALUES, kind = R[r + 5], sure = R[r + 6]
      all += w
      if (kind) known += w
      open += w * (kind === VOWEL ? .38 + .62 * clamp((R[r + 7] - .08) * 1.35) : OPEN[kind])
      if (kind === VOWEL) { vowel += w; spread += w * (1 - R[r + 8]) }
      if (kind === HISS) hiss += w * sure
      if (R[r + 1]) { pitch += w * Math.log2(R[r + 1]); voiced += w }
      for (let k = 0; k < 3; k++) { const hz = R[r + 2 + k]; if (R[r + 1] && hz > USUAL[k][0] && hz < USUAL[k][1]) { f[k] += w * Math.log2(hz); on[k] += w } }
    }
    if (!all) return null
    q.known = known / all; q.open = open / all; q.hiss = hiss / all
    q.vowel = vowel / all; q.spread = vowel ? spread / vowel : .5
    q.pitch = voiced > .4 * all ? 2 ** (pitch / voiced) : 0
    for (let k = 0; k < 3; k++) { q.on[k] = on[k] / all; q.f[k] = on[k] ? 2 ** (f[k] / on[k]) : 0 }
    return q
  }

  // The pitch at `s` as a key, and 0 where there is none.
  key(s) {
    const i = Math.floor((s - this.from) * SAID), hz = i >= 0 && i < this.count ? this.readings[i * VALUES + 1] : 0
    return hz ? Math.max(.01, keyOf(hz)) : 0
  }
  knows(s) { return s >= this.from && s < this.from + this.count / SAID }

  // The mean over a syllable: how open, how far to the front, and the pitch.
  sum(n) {
    const kept = this.sums ||= new Map()
    if (kept.has(n)) return kept.get(n)
    const [peak, start, end] = this.syllables.subarray(n * 3, n * 3 + 3), R = this.readings
    let vowels = 0, open = 0, front = 0, pitch = 0, voiced = 0
    for (let i = Math.max(0, Math.floor((start - this.from) * SAID)); i <= Math.min(this.count - 1, (end - this.from) * SAID); i++) {
      const r = i * VALUES
      if (R[r + 5] === VOWEL) { vowels++; open += R[r + 7]; front += 1 - R[r + 8] }
      if (R[r + 1]) { voiced++; pitch += keyOf(R[r + 1]) }
    }
    const q = {peak, start, end, open: vowels ? open / vowels : .2, front: vowels ? front / vowels : .5, key: voiced ? pitch / voiced : 0}
    kept.set(n, q)
    return q
  }
}

// A part of `Plants` (plants.js).
export const voices = {
  // The mouth: how far a petal at `a` round the flower is open, and how much longer it is.
  // `was`: how far it would be open without the speech.
  lips(V, a, r, was) {
    if (!V) return [was, 1]
    const wide = clamp((V.spread - .5) * 2.2) * V.vowel, round = clamp((.5 - V.spread) * 2.2) * V.vowel, flat = Math.cos(a) ** 2, m = V.open
    return [lerp(was, lerp([.5, .22][r], [1.52, 1.12][r], m) + wide * .3 * (flat - .45) - .22 * round, V.known), lerp(1, (1 + .42 * wide * (flat - .5) * 1.3) * (1 - .24 * round) * lerp(.86, 1.08, m), V.known)]
  },

  // The formants, on a column that goes from `F` along `place(u)`, `L` long.
  collars(V, F, L, place) {
    if (!V) return
    const {b, size, e} = this
    for (let k = 0; k < 3; k++) {
      if (V.on[k] < .15) continue
      const key = keyOf(V.f[k]), u = clamp(.28 + .66 * (key / KEYS - .12) / .7, .1, 1), on = V.on[k], dye = BANDS[Math.floor(digitsOf(V.f[k] * e.sound.D.slower) / 100)], g = size * (.3 - .03 * k) * on ** .5 * (1 + .25 * this.all[Math.min(2, k + 1)]), c = e.c.copy(dye).multiplyScalar(e.dim), H = this.roots[2], [x, z] = place(u)
      this.at(F, x, L * u, z, H.o)
      H.X = F.X; H.Y = F.Y; H.Z = F.Z
      this.stand(e.kit.sheath, H, 0, -size * .07, 0, g, size * .2, c, .25 + .35 * on)
      // Its anthers stand out all round, with the marks of the whole frequency.
      const mark = markOf(V.f[k] * e.sound.D.slower, on)
      for (let i = 0; i < 9; i++) this.put(e.kit.anther, H, i / 9 * TAU + k, 1.2, g * .5, size * .03, size * .26 * on, size * .15, size * .15, e.accent(b, k / 3, .5), .12 + .4 * on, i % 3 ? 0 : mark)
    }
    this.roots[2] = {o: [0, 0, 0], X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1]}
  },

  // Pollen for the hisses of the last second, from the point `tip`, thrown along `F`.
  pollen(voice, F, tip) {
    const {b, e, s, size} = this, D = e.sound.D, R = voice.readings, now = s + D.base, last = Math.min(voice.count - 1, Math.floor((now - voice.from) * SAID))
    for (let i = Math.max(0, last - 62); i <= last; i++) {
      const r = i * VALUES
      if (R[r + 5] !== HISS || R[r + 6] < .45) continue
      const t = voice.from + i / SAID - D.base, age = s - t, at = Math.round(t * RATE)
      if (age < 0 || at < 0) continue
      const loud = clamp(Math.max(D.bands[3][at], .8 * D.bands[2][at]) * 1.4)
      if (loud < .1) continue
      const from = Math.round(t * WAVE_RATE), top = Math.max(.004, e.peak(D, from, 640)), fade = clamp((1.25 - age) * 1.6), c = e.accent(b, .75, .75)
      for (let j = 0; j < 14; j++) {
        const h = (D.wave[from + j * 45] || 0) / top, side = (D.wave[from + j * 45 + 22] || 0) / top, go = 1 - Math.exp(-age * 3.2), out = size * go * (.7 + 1.5 * Math.abs(h)) * (.6 + .6 * loud), w = size * .75 * go, y = Math.max(.03, tip[1] + F.Y[1] * out + w * h - .55 * age * age), g = size * .03 * (.6 + .7 * loud) * fade
        e.kit.seed.raw(g, 0, 0, 0, g, 0, 0, 0, g, tip[0] + F.Y[0] * out + F.X[0] * w * side, y, tip[2] + F.Y[2] * out + F.X[2] * w * side, c.r, c.g, c.b, .12 + .7 * Math.exp(-age * 4))
      }
    }
  },

  // The syllables, on the water round the plant.
  petalsAfloat(voice) {
    const {b, e, s, size} = this, base = e.sound.D.base, now = s + base, usual = b.usual[this.now] || 45, F = this.sail ||= {o: [0, 0, 0], X: [1, 0, 0], Y: [0, 1, 0], Z: [0, 0, 1]}
    // They begin in front of it at the right and go to the left, so that they can be read as
    // a line of text, then round it on a spiral.
    const speed = size * .8, r0 = size * 1.3, grow = size * .34
    for (let n = voice.syllables.length / 3 - 1; n >= 0; n--) {
      const [peak, start, end] = voice.syllables.subarray(n * 3, n * 3 + 3)
      if (start > now) continue
      if (now - end > DRIFT_S) break
      const q = voice.sum(n), long = Math.max(.09, Math.min(now, end) - start), age = now - start - long / 2, on = now <= end ? 1 : Math.exp(-(now - end) * 3)
      const way = (Math.sqrt(r0 * r0 + 2 * grow * speed * age) - r0) / grow, r = r0 + grow * way + size * .03 * clamp(q.key - usual, -12, 12), turn = .22 * Math.PI + way, x = b.x + Math.cos(turn) * r, z = b.z + Math.sin(turn) * r * .8
      const at = Math.round((peak - base) * RATE), loud = at >= 0 && at < b.S ? clamp(b.quick[at]) : .5, fade = clamp((DRIFT_S - (now - end)) / 1.6), front = q.front > .55
      // An instrument's, or of someone else.
      if (loud < .12) continue
      F.o[0] = x; F.o[1] = e.swell(x, z) - .02; F.o[2] = z
      // The inside of the petal is to the view.
      this.put(front ? e.kit.petal_tone : e.kit.broad_tone, F, turn + Math.PI, .45 * on - .75, 0, 0, size * (.16 + .42 * q.open + .2 * loud + .1 * on) * fade ** .5, (speed * long * (front ? 1.7 : 1.05) + size * .06) * fade ** .5, size * .4, e.tint(b, .1 + .75 * q.front, .25 + .35 * q.open + .3 * on), .06 + .5 * on, q.key ? e.mark(Math.round(q.key), .95 * fade) : 0)
    }
  },
}
