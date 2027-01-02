// The chord that sounds: worked out from the 12 names of notes within 0.7 s of a moment. It
// colours the aurora (scene.js) and has a row in the debug view.
//
// The colour is the chord's place on the circle of fifths, so that chords with notes in common
// have colours that are near each other. A minor chord has the colour of the major one with
// the same key signature, darker.
import {KEYS, LOW_KEY, TAU, clamp} from './kit.js'

// Frames (25 a second) on each side of a moment.
export const NEAR = 18
const NAMES = ['C', 'C♯', 'D', 'E♭', 'E', 'F', 'F♯', 'G', 'A♭', 'A', 'B♭', 'B']
export const chordName = k => NAMES[k % 12] + (k >= 12 ? ' minor' : ' major')
// Hue, how full and how light.
export const chordDye = k => { const root = k >= 12 ? k + 3 : k; return [(root * 7 % 12) / 12, k >= 12 ? .62 : .85, k >= 12 ? .42 : .55] }

// How loud each note name is in each frame, for `n` frames of `keys` [KEYS][4 n], 0 to 255.
// `put(name, frame, value)`. What can be an overtone of a lower note counts for less.
export function noteNames(keys, n, put) {
  const v = new Float32Array(KEYS), sum = new Float32Array(12)
  for (let f = 0; f < n; f++) {
    for (let k = 0; k < KEYS; k++) { let m = 0; for (let t = f * 4; t < f * 4 + 4; t++) m = Math.max(m, keys[k * n * 4 + t]); v[k] = m / 255 }
    sum.fill(0)
    for (let k = 0; k < Math.min(KEYS, 72); k++) {
      const over = Math.max(.75 * (v[k - 12] || 0), .7 * (v[k - 19] || 0), .55 * (v[k - 24] || 0), .5 * (v[k - 28] || 0)), own = Math.max(0, v[k] - over)
      // A semitone that is no higher than the one beside it is the edge of that one.
      if (v[k] < (v[k - 1] || 0) || v[k] < (v[k + 1] || 0)) continue
      sum[(k + LOW_KEY) % 12] += own * own * (k < 12 ? .6 : 1)
    }
    for (let i = 0; i < 12; i++) put(i, f, sum[i])
  }
}

// The chord at frame `t` of `names` [12][w], of which `ready` frames are there: [chord, how
// sure, the loudness of each name]. 0 to 11: major on that note, 12 to 23: minor.
export function chordAt(names, w, t, ready) {
  const c = new Float32Array(12)
  for (let f = Math.max(0, t - NEAR); f <= Math.min(ready - 1, t + NEAR); f++) { const near = 1 + Math.cos((f - t) / (NEAR + 1) * TAU / 2); for (let i = 0; i < 12; i++) c[i] += near * names[i * w + f] }
  // Drums and noise are in all names alike: only what is over the fifth lowest one counts.
  for (let i = 0; i < 12; i++) c[i] = Math.sqrt(c[i])
  const floor = Float32Array.from(c).sort()[4]
  let sum = 1e-6, all = 1e-6
  for (let i = 0; i < 12; i++) { all += c[i]; c[i] = Math.max(0, c[i] - floor); sum += c[i] }
  let best = -1, high = -9, next = -9
  for (let k = 0; k < 24; k++) {
    const r = k % 12, third = (r + (k < 12 ? 4 : 3)) % 12, fifth = (r + 7) % 12, other = (r + (k < 12 ? 3 : 4)) % 12
    const v = (1.1 * c[r] + c[third] + .9 * c[fifth] - .5 * c[other]) / sum - .28 * Math.max(0, .12 - Math.min(c[r], c[third], c[fifth]) / sum) / .12
    if (v > high) { next = high; high = v; best = k } else if (v > next) next = v
  }
  return [best, sum < .5 ? 0 : clamp((high - .5) / .25) * clamp((high - next) / .06) * clamp(sum / all / .25), c]
}
