// The plants of the instruments in music, a part of `Plants` (plants.js). Each has a form and a
// way to move of its own. When its notes start they push the part that they are on, which then
// swings (`swing` in plants.js), and what they were a moment ago goes up a stem to its tip
// (`was`). The rest of the plant shakes along with it (`all`):
//
//   Drums        seed heads of a lotus on stalks, large ones for low drums. The ones that are
//                struck go down and throw their seeds
//   Strings      a fan of strap leaves, low notes at the left. A note pushes its leaf to the side
//                and goes up it as a wave, and a flower opens at its tip
//   Guitar       a bough like a harp with 12 strings. A plucked one swings, less and less
//   Bass         5 canes of bamboo, the thickest for the lowest notes. A note pulls its cane to
//                the side and goes up it as a thicker part, and its leaves stand up
//   Keys         a cycad: a frond for each octave with 12 leaflets, the sharps short as on a
//                piano. A leaflet goes down while its note sounds
//   Organ        8 pitcher plants in a row, one for each octave, tall ones for low notes. They
//                fill with their note and stay full as long as it is held, and breathe it out
//   Bells        5 stems that bend over, one for each octave, with 12 bells hanging from each. A
//                struck one swings and shines, less and less
//   Brass        9 trumpet flowers, long ones for low notes. They lift and open with a note, and
//                blow seeds out as long as it sounds
//   Woodwind     9 bulrushes, tall ones for low notes. The breath bends them and blows the down
//                off their heads, and the leaves at a stem say which note of its octave it is
//
// Singing has the flower of a voice, and a synthesizer that of music (plants.js).
import {KEYS, RATE, TAU, clamp, lerp, since} from './kit.js'
import {Color} from './three-0.188.min.js'

const green = new Color('#46602c')
export const PLAYER_FORMS = {Drums: 'drums', Voice: 'hibiscus', Strings: 'strings', Guitar: 'guitar', Bass: 'bass', Keys: 'keys', Piano: 'keys', Organ: 'organ', Bells: 'bells', Wind: 'wind', Brass: 'wind', Woodwind: 'reeds', Synth: 'passion'}
export const PLAYER_MOST = {pitcher: 24, pod: 40, seed: 1500, penny: 60, blade: 900, pinna: 320, trumpet: 40, cane: 60, sheath: 60, needle: 260}
const PODS = [[-.62, .3, .95, .5], [.6, .2, .78, .8], [-.05, -.4, .66, 1.15], [1.15, -.25, .54, .55], [-1.15, -.3, .46, 1.05], [.3, .75, .38, .5], [.42, -.65, .32, 1.6]]
// The key of each octave that a leaflet has, and its place among the long or short ones.
const SHARP = [0, 1, 0, 1, 0, 0, 1, 0, 1, 0, 1, 0]

export const players = {
  // The loudest of keys `a` to `b` now, and which it is.
  top(a, b, t = this.now) {
    const {K, S} = this.b, on = t === this.now && this.noted, G = this.gain
    let m = 0, k = a
    for (let q = Math.max(0, Math.floor(a)); q < Math.min(KEYS, b); q++) { const v = Math.min(1, K[q * S + t] * G) * (on ? on[q] : 1); if (v > m) { m = v; k = q } }
    this.loudest = k
    return m
  },

  // The same `ago` seconds earlier.
  was(a, b, ago) { return this.top(a, b, Math.max(0, this.now - Math.round(ago * RATE))) },

  // A leaf from (x, y, z) in direction D, whose wide side is to the view.
  strap(kit, x, y, z, D, long, wide, thick, c, light, mark) {
    const l = Math.hypot(...D) || 1, [dx, dy, dz] = D.map(v => v / l)
    // Across it and level with the picture, then the way it faces.
    let wx = dy, wy = -dx, wz = 0
    const h = Math.hypot(wx, wy)
    if (h > 1e-3) { wx /= h; wy /= h } else { wx = 1; wy = 0 }
    const nx = wy * dz - wz * dy, ny = wz * dx - wx * dz, nz = wx * dy - wy * dx, f = nz < 0 ? -1 : 1
    kit.raw(dx * long, dy * long, dz * long, nx * thick * f, ny * thick * f, nz * thick * f, wx * wide * f, wy * wide * f, wz * wide * f, x, y, z, c.r, c.g, c.b, light, mark)
  },

  // Leaves on the water or at the foot, so that a plant stands on something.
  foot(kit, n, long, wide) {
    const {b, size} = this, G = this.roots[1]
    G.X = [1, 0, 0]; G.Y = [0, 1, 0]; G.Z = [0, 0, 1]; G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < n; i++) { const v = this.all[i % 3]; this.put(kit, G, i / n * TAU + .4, 1.2 + .15 * v, size * .04, 0, size * long * (.9 + .3 * v), size * wide, size * .7, this.leafy(b, v), .02) }
  },

  drums() {
    const {b, s, size, focus, e, now} = this, N = PODS.length
    PODS.forEach(([px, pz, wide, high], i) => {
      const a = i / N * KEYS, z = (i + 1) / N * KEYS, own = this.top(a, z), k = this.loudest, p = (i + .5) / N, w = size * wide * .82
      // Struck: down at once, then it swings out.
      let dip = 0, tip = 0
      since(b.hits, s, 1.1, (age, [t, sal, q]) => { if (q.soft) return; const v = sal * this.top(a, z, Math.min(b.S - 1, Math.round(t * 100) + 4)); dip += v * Math.exp(-age * 5.5) * Math.cos(age * 21); tip += v * Math.exp(-age * 4) * Math.sin(age * 17) })
      const F = this.roots[2], x = b.x + px * size, y = b.foot + size * high * (1 - .42 * clamp(dip, -.4, 1)), Z = b.z + pz * size * .8, P = this.T ||= new Float32Array(3 * 12)
      F.o[0] = x; F.o[1] = y; F.o[2] = Z
      aim(F, .22 * tip + .1 * px, 1, .55 + .3 * tip)
      const root = [b.x + px * size * .55, b.foot - .04, b.z + pz * size * .5], neck = this.at(F, 0, -.68 * w, 0, this.p)
      for (let j = 0; j < 6; j++) { const u = j / 5; P[j * 3] = lerp(root[0], neck[0], u) + .12 * size * Math.sin(Math.PI * u) * (px > 0 ? 1 : -1) * (1 + .8 * Math.max(0, dip)); P[j * 3 + 1] = lerp(root[1], neck[1], u); P[j * 3 + 2] = lerp(root[2], neck[2], u) }
      this.thread(P, 6, w * .1, this.leafy(b, own), .02, .8)
      this.stand(e.kit.pod, F, 0, 0, 0, w, w, e.tint(b, .1 + .7 * p, .16 + .4 * own), .03 + .6 * own * own * focus, e.mark(k, own))
      // Its leaf on the water, which the low drums push down.
      const G = this.roots[3], c = this.leafy(b, .3 * own)
      G.o[0] = root[0]; G.o[1] = b.foot + .03 + .02 * i; G.o[2] = root[2]
      aim(G, .06 * tip, 1, .06 * tip)
      this.stand(e.kit.penny, G, 0, 0, 0, w * (.85 + .3 * own), w * (.6 + 1.2 * Math.max(0, dip)), c, .02)
      // The seeds, each as high as a sample of the stroke.
      since(b.hits, s, 1.5, (age, [t, sal, q]) => {
        if (q.soft) return
        const v = sal * this.top(a, z, Math.min(b.S - 1, Math.round(t * 100) + 4))
        if (v < .12) return
        const n = Math.round(16 * v), top = Math.max(.02, e.peak(e.sound.D, q.wave, 900)), d = e.tint(b, .3 + .6 * p, .5)
        for (let j = 0; j < n; j++) {
          const h = Math.abs(e.sound.D.wave[q.wave + j * 53 + i * 17] || 0) / top, turn = j * 2.39996 + i, up = size * (1.6 + 3.4 * h) * (.5 + .7 * v), out = size * (.25 + 1.1 * h) * v, Y = y + up * age - 4.6 * age * age
          if (Y < 0) continue
          const g = size * (.07 + .05 * wide) * clamp((1.5 - age) * 3), r = age * (6 + 9 * h) + j, cr = Math.cos(r), sr = Math.sin(r)
          e.kit.seed.raw(cr * g, sr * g, 0, -sr * g, cr * g, 0, 0, 0, g, x + Math.cos(turn) * out * age * 2, Y, Z + Math.sin(turn) * out * age * 2, d.r, d.g, d.b, .1 + .8 * v * Math.exp(-age * 3))
        }
      })
    })
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * .7; this.roots[0].o[2] = b.z
  },

  strings() {
    const {b, size, loud, focus, e} = this, N = 27, B = 11, P = this.T ||= new Float32Array(3 * 12), all = this.swing(0, KEYS, 1.4, .6), after = this.turn
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), own = this.top(i * 4, i * 4 + 4), k = this.loudest, on = Math.max(own, .5 * this.all[Math.min(2, Math.floor(p * 3))]), back = i % 2, side = lerp(-1, 1, p), long = size * (3 - 1.3 * p) * (.72 + .12 * on + .16 * own + .06 * after) * (back ? .86 : 1)
      // It bends over with its length, less while it sounds. It swings between its foot and
      // its tip in as many parts as its register is high.
      const push = this.swing(i * 4, i * 4 + 4, 1.3 + 1.5 * p, .75), late = this.turn, lean = side * (.8 - .16 * own + .2 * all) + .1 * this.lean + .38 * push + .12 * after, parts = 1 + Math.floor(p * 2.99), swing = size * .17 * own / parts ** .5, droop = (1.25 - .75 * own) * Math.sign(side || 1) * Math.abs(side) ** .6 * (back ? .7 : 1)
      let x = b.x + side * size * .16, y = b.foot, z = b.z + (back ? -.12 : .1) * size
      for (let j = 0; j < B; j++) {
        // Its tip comes after its foot.
        const u = j / (B - 1), a = lean * (.55 + .3 * u) + droop * u * u - .7 * late * u, f = swing * Math.sin(Math.PI * parts * u) * this.wave[(i * 19 + Math.floor(u * 90)) % 512]
        P[j * 3] = x + Math.cos(a) * f; P[j * 3 + 1] = Math.max(b.foot, y - Math.sin(a) * f); P[j * 3 + 2] = z
        x += Math.sin(a) * long / (B - 1); y += Math.cos(a) * long / (B - 1); z += .1 * size * u * (back ? -.4 : 1)
      }
      const c = e.tint(b, p, .1 + .55 * own + .14 * back).clone()
      for (let j = 1; j < B; j++) {
        const q = j * 3, u = (j - .5) / (B - 1), D = [P[q] - P[q - 3], P[q + 1] - P[q - 2], P[q + 2] - P[q - 1]], up = this.was(i * 4, i * 4 + 4, .3 * u), w = size * (.125 - .045 * p) * Math.sin(Math.PI * (.2 + .78 * u)) ** .8 * (.9 + .55 * up)
        this.strap(e.kit.blade, P[q - 3], P[q - 2], P[q - 1], D, Math.hypot(...D) * 1.04, w, w * .5, c, .02 + .6 * up * up * (.4 + .6 * focus), j === 3 ? e.mark(k, own) : 0)
      }
      // The flower at its tip.
      const q = (B - 1) * 3, H = this.roots[2], open = this.was(i * 4, i * 4 + 4, .3), f = size * (.1 + .38 * open)
      H.o[0] = P[q]; H.o[1] = P[q + 1]; H.o[2] = P[q + 2]
      aim(H, P[q] - P[q - 3], P[q + 1] - P[q - 2] + .001, .3 * size * open)
      if (open > .1) this.stand(e.kit.cup, H, 0, -.02 * size, 0, f * (.5 + .9 * open), f, e.accent(b, p, .3 + .35 * open), .05 + .8 * open * open)
    }
    this.foot(e.kit.bract, 5, .6, .5)
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * (1.1 + .3 * loud); this.roots[0].o[2] = b.z
  },

  guitar() {
    const {b, size, loud, focus, e} = this, N = 12, P = this.T ||= new Float32Array(3 * 12), strum = this.swing(0, KEYS, 1.9, .5), sway = size * (.05 * this.shake(3) + .1 * this.lean + .13 * strum), bob = size * .1 * this.turn
    // The bough goes up at the left and bends over to the right, and comes back under the strings.
    const over = u => [b.x + size * lerp(-.86, 1.02, u) + sway, b.foot + size * (1.95 - 1.25 * u ** 1.7 + .32 * Math.sin(Math.PI * u)) + bob * u, b.z - size * .06]
    const under = u => [b.x + size * lerp(-.86, 1.02, u) + sway * .3, b.foot + size * (.2 + .42 * u ** 1.4), b.z + size * .1]
    const bough = (at, w, tip, n = 11) => { for (let j = 0; j < n; j++) { const q = at(j / (n - 1)); P[j * 3] = q[0]; P[j * 3 + 1] = q[1]; P[j * 3 + 2] = q[2] } this.thread(P, n, w, this.leafy(b, .4 * loud), .02, tip) }
    bough(over, size * .13, .45)
    bough(under, size * .11, .6)
    // Its trunk, from the water to the upper bough, and one that holds the end.
    bough(u => [b.x + size * (-.62 - .3 * Math.sin(Math.PI * u * .8)) + sway * u, b.foot - .05 + size * 2.0 * u, b.z - size * .1 * u], size * .17, .75, 8)
    bough(u => { const q = over(1), r = under(1); return [lerp(r[0], q[0], u) + size * .1 * Math.sin(Math.PI * u), lerp(r[1], q[1], u), lerp(r[2], q[2], u)] }, size * .08, .9, 5)
    bough(u => { const q = under(.55); return [lerp(b.x + size * .3, q[0], u), lerp(b.foot - .05, q[1], u), q[2]] }, size * .09, .9, 3)
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), own = this.top(i * 9, i * 9 + 9), k = this.loudest, a = over(.05 + .9 * p), z = under(.05 + .9 * p), w = size * (.034 - .016 * p) * (1 + .5 * own), swing = size * .2 * own ** .8 * (1 - .5 * p), pluck = size * (.3 - .12 * p) * this.swing(i * 9, i * 9 + 9, 3 + 2.5 * p, .45), J = 10
      for (let j = 0; j < J; j++) {
        const u = j / (J - 1), f = swing * (Math.sin(Math.PI * u) * this.wave[(i * 31) % 90] + .45 * Math.sin(TAU * u) * this.wave[(i * 31 + 140) % 512])
        for (let q = 0; q < 3; q++) P[j * 3 + q] = lerp(z[q], a[q], u)
        P[j * 3] += f + pluck * Math.sin(Math.PI * u); P[j * 3 + 2] += .5 * f
      }
      this.thread(P, J, w, own > .12 ? e.accent(b, p, .3 + .4 * own) : e.tint(b, .8, .35), .04 + .9 * own * own * (.4 + .6 * focus), 1)
      // A collar with the marks at its foot, a leaf at its top.
      const c = e.tint(b, .3 + .5 * p, .3), h = .17 + .05 * own, q = [0, 1, 2].map(n => lerp(z[n], a[n], h))
      e.limb(e.kit.stem, z[0], z[1], z[2], q[0], q[1], q[2], size * .1 * (1 - .3 * p), c.r, c.g, c.b, .02, e.mark(k, own))
      this.strap(e.kit.heart, a[0], a[1], a[2], [.5 + .25 * this.shake(i) + 2.4 * pluck / size, .75 + .5 * own, .35], size * (.24 + .3 * own), size * (.26 + .3 * own), size * .26, e.tint(b, .25 + .6 * p, .15 + .5 * own), .03 + .5 * own * own, 0)
    }
    this.roots[0].o[0] = b.x + size * .1; this.roots[0].o[1] = b.foot + size * 1.75; this.roots[0].o[2] = b.z
  },

  keys() {
    const {b, size, loud, focus, e} = this, O = 8, J = 8, P = this.T ||= new Float32Array(3 * 12), foot = b.foot + size * .34
    // The trunk of a cycad is short and thick.
    const G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot - .05; G.o[2] = b.z
    this.stand(e.kit.sheath, G, 0, 0, 0, size * .42, size * .4, this.leafy(b, .3 * loud), .02)
    this.stand(e.kit.cane, G, 0, 0, 0, size * .3, size * .42, this.leafy(b, .2), .02)
    const all = this.swing(0, KEYS, 2, .4)
    for (let o = 0; o < O; o++) {
      const p = o / (O - 1), side = lerp(-1, 1, p), here = this.top(o * 12, o * 12 + 12), long = size * (2.15 - .95 * p) * (.72 + .3 * Math.max(here, .5 * this.all[Math.min(2, Math.floor(p * 3))])), spring = this.swing(o * 12, o * 12 + 12, 2.1 + .8 * p, .5) + .25 * all, a = side * (1.22 + .1 * spring) + .08 * this.lean, front = .35 + .25 * (o % 2)
      const at = u => { const r = long * u, turn = a * (.75 + .45 * u); return [b.x + side * size * .06 + Math.sin(turn) * r, foot + long * (Math.cos(turn) * .95 * u - (.1 + .24 * spring) * u * u + .06 * Math.sin(Math.PI * u)), b.z + size * front * u * u] }
      for (let j = 0; j < J; j++) { const q = at(j / (J - 1)); P[j * 3] = q[0]; P[j * 3 + 1] = q[1]; P[j * 3 + 2] = q[2] }
      this.thread(P, J, size * .055, this.leafy(b, here), .02, .5)
      for (let n = 0; n < 12; n++) {
        const k = o * 12 + n
        if (k >= KEYS) break
        const own = this.k(k), u = .2 + .78 * (n + .5) / 12, q = at(u), r = at(u + .02), l = Math.hypot(r[0] - q[0], r[1] - q[1]) || 1, tx = (r[0] - q[0]) / l, ty = (r[1] - q[1]) / l, sharp = SHARP[n], m = (sharp ? -1 : 1) * (side < 0 ? 1 : -1)
        // Out of the frond to one side, and down and towards the view when it is pressed. It comes
        // back up as a spring does.
        const back = .7 * this.swing(k, k + 1, 3.4, .22), D = [ty * -m * .92 + tx * .4, tx * m * .92 + ty * .4 - .5 * own - back, .22 + .75 * own], w = long * .78 / 12 * (sharp ? .8 : 1.05)
        this.strap(e.kit.pinna, q[0], q[1], q[2], D, size * (sharp ? .3 : .48) * (1.05 - .3 * p) * (1 + .3 * own), w * (1 + .2 * own), size * .3, e.tint(b, .1 + .75 * p, (sharp ? .1 : .28) + .52 * own), .02 + .95 * own * own * (.4 + .6 * focus), e.mark(k, own))
      }
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = foot + size * .2; this.roots[0].o[2] = b.z
  },

  bass() {
    const {b, size, loud, focus, e} = this, N = 5, P = this.T ||= new Float32Array(3 * 12), J = 9
    this.foot(e.kit.bract, 5, .55, .5)
    const all = this.swing(3, 60, 1.7, .5)
    for (let i = 0; i < N; i++) {
      // 8 semitones each, from the E of a double bass to the notes of a cello.
      const p = i / (N - 1), a = 3 + i * 8, own = this.top(a, i === N - 1 ? 60 : a + 8), k = this.loudest, side = [-.1, .62, -.7, 1.1, -1.2][i], high = size * [2.9, 2.45, 2.2, 1.8, 1.55][i], w = size * lerp(.2, .1, p), swing = size * .3 * own ** .7, pull = size * ((.72 - .2 * p) * this.swing(a, i === N - 1 ? 60 : a + 8, 1.5 + 1.3 * p, .6) + .14 * all * (i % 2 ? 1 : -1)), late = size * .3 * this.turn, up = u => this.was(a, i === N - 1 ? 60 : a + 8, .32 * u)
      // Its foot stays where it is. It swings as a whole, as the lowest tone of a string.
      const at = u => [b.x + side * size * (.5 + .32 * u) + swing * Math.sin(Math.PI * Math.min(1, u * .8)) * this.wave[(i * 61 + Math.floor(u * 24)) % 512] + this.lean * size * .3 * u * u + pull * u ** 1.4 - late * u ** 3, b.foot - .05 + high * u * (1 + .04 * own), b.z + size * ([.1, .3, .22, -.1, -.05][i] + .1 * u)]
      for (let j = 0; j < J; j++) { const q = at(j / (J - 1)); P[j * 3] = q[0]; P[j * 3 + 1] = q[1]; P[j * 3 + 2] = q[2] }
      const c = e.tint(b, .35 + .4 * p, .42 + .3 * own).clone().lerp(green, .3 * (1 - own)), m = e.mark(k, own)
      for (let j = 1; j < J; j++) {
        const q = j * 3, on = up(j / (J - 1)), wide = w * (1 - .3 * j / J) * (.9 + .75 * on)
        e.limb(e.kit.stem, P[q - 3], P[q - 2], P[q - 1], P[q], P[q + 1], P[q + 2], wide, c.r, c.g, c.b, .02 + .6 * on * on * (.4 + .6 * focus), j === 3 ? m : 0)
        // The joint, a ring that is a little wider.
        const G = this.roots[2], r = wide * .78
        G.o[0] = P[q]; G.o[1] = P[q + 1]; G.o[2] = P[q + 2]
        aim(G, P[q] - P[q - 3], P[q + 1] - P[q - 2], P[q + 2] - P[q - 1])
        this.stand(e.kit.cap, G, 0, -r * .3, 0, r, r * .5, this.leafy(b, .3 + .5 * on), .02 + .4 * on * on)
        if (j < 3) continue
        // Three leaves on one side of each joint, the next three on the other. They hang, and
        // stand up while the cane sounds.
        for (let m = 0; m < 3; m++) {
          const out = (j + i) % 2 ? 1 : -1, rise = .25 - .5 * m + (1.1 + .2 * m) * on + .25 * this.shake(i * 7 + j * 3 + m), l = size * (.54 - .06 * m + .14 * own) * (1.15 - .5 * p)
          this.strap(e.kit.leaf, P[q], P[q + 1], P[q + 2], [out * (.9 - .15 * m) - 1.1 * pull / size, rise, .5 - .35 * m], l, l * .62, l * .5, e.tint(b, .35 + .4 * p, .42 + .06 * m + .3 * own).lerp(green, .5 - .35 * own), .03 + .3 * own * own, 0)
        }
      }
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * (1.2 + .3 * loud); this.roots[0].o[2] = b.z
  },

  organ() {
    const {b, size, loud, focus, e} = this, N = 8
    this.foot(e.kit.bract, 6, .7, .5)
    const all = this.swing(0, KEYS, 1.1, .7)
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), own = this.top(i * 12, i * 12 + 12), k = this.loudest, side = lerp(-1, 1, p), high = size * lerp(2.1, .85, p), F = this.roots[2], x = b.x + side * size * 1.12
      F.o[0] = x; F.o[1] = b.foot - .06; F.o[2] = b.z + size * .22 * (i % 2 ? 1 : -.6)
      aim(F, .1 * side + .05 * this.lean + .012 * this.shake(i * 13) + .34 * this.swing(i * 12, i * 12 + 12, .9 + .7 * p, .9) + .12 * all * (i % 2 ? 1 : -1), 1, .05 + .16 * this.turn)
      // The air in it: it is wider in the part that sounds, and stands straight.
      const wide = size * lerp(.95, .6, p) * (.7 + .6 * own - .08 * all)
      this.stand(e.kit.pitcher, F, 0, 0, 0, wide, high * (.86 + .24 * own + .06 * all), e.tint(b, .5 + .4 * p, .5 + .3 * own), .1 + .1 * p + .65 * own * own * (.4 + .6 * focus), e.mark(k, own))
      // Its breath, slowly up from its mouth.
      this.blow(i * 12, i * 12 + 12, this.at(F, 0, high * (.86 + .2 * own) * .96, 0, this.p), F.Y, .15, .55 + .3 * p, 1.7, e.accent(b, p, .5), .9)
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * (1 + .3 * loud); this.roots[0].o[2] = b.z
  },

  bells() {
    const {b, size, loud, focus, e} = this, O = 5, P = this.T ||= new Float32Array(3 * 12), J = 9
    this.foot(e.kit.bract, 5, .8, .6)
    const all = this.swing(0, KEYS, 1.5, .5)
    for (let o = 0; o < O; o++) {
      // The octaves from 130 Hz up. What is under them is in the first one.
      const p = o / (O - 1), k0 = 24 + o * 12, side = [-1, 1, -1, 1, -1][o] * (o < 2 ? 1 : .8), high = size * [1.75, 2.05, 1.3, 1.5, .9][o], long = size * [1.5, 1.4, 1.15, 1.0, .75][o], front = size * [-.25, -.05, .2, .32, .55][o]
      const nod = this.swing(k0, k0 + 12, 1.2 + .4 * p, .6) + .5 * all, at = u => { const a = u * (1.95 + .16 * nod); return [b.x + side * long * (.12 + (1 - Math.cos(a)) * .66) + this.lean * size * .2 * u, b.foot + high * Math.sin(Math.min(a, 1.7)) * (1 - .3 * Math.max(0, u - .8)), b.z + front * u] }
      for (let j = 0; j < J; j++) { const q = at(j / (J - 1)); P[j * 3] = q[0]; P[j * 3 + 1] = q[1]; P[j * 3 + 2] = q[2] }
      this.thread(P, J, size * .07, this.leafy(b, .4 * loud), .02, .4)
      for (let n = 0; n < 12; n++) {
        const k = k0 + n
        if (k >= KEYS) break
        const own = o || n ? this.k(k) : Math.max(this.k(k), this.top(0, 24)), q = at(.3 + .7 * n / 11), G = this.roots[2]
        // Struck, it swings as a pendulum, a small one faster.
        const swing = this.swing(o || n ? k : 0, k + 1, 1.4 + .7 * p, .6)
        const r = size * lerp(.3, .17, p) * (.7 + .5 * own), drop = size * .1
        const x = q[0], y = q[1] - drop, a = clamp(swing * 1.7, -1.3, 1.3)
        e.limb(e.kit.stem, q[0], q[1], q[2], x, y, q[2], size * .018, .3, .4, .2, .02)
        G.o[0] = x; G.o[1] = y; G.o[2] = q[2]
        aim(G, a, -1, .3)
        this.stand(e.kit.cup, G, 0, 0, 0, r, r * 1.35, e.tint(b, .25 + .6 * p, .22 + .55 * own), .04 + 1.1 * own * own * (.4 + .6 * focus), e.mark(k, own))
      }
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * 1.2; this.roots[0].o[2] = b.z
  },

  reeds() {
    const {b, size, loud, focus, e} = this, N = 9, P = this.T ||= new Float32Array(3 * 12), J = 8
    this.foot(e.kit.bract, 4, .5, .4)
    const all = this.swing(0, KEYS, 1.1, .7)
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), a = i * 12, own = this.top(a, a + 12), k = this.loudest, side = lerp(-1, 1, p), back = i % 2, high = size * lerp(2.5, 1.15, p) * (back ? .9 : 1), push = this.swing(a, a + 12, 1.2 + .9 * p, .75), after = this.turn, before = this.was(a, a + 12, .12), bend = size * ((.55 * own + .1 * this.lean) * (.6 + .4 * Math.abs(side)) + .85 * push) * (side < 0 ? -1 : 1) + .3 * size * all, tremble = size * .06 * own
      const at = u => [b.x + side * size * (.3 + .55 * u) + bend * u * u - .5 * size * after * Math.sin(Math.PI * u) * u + tremble * u * this.wave[(i * 47 + Math.floor(u * 60)) % 512], b.foot - .04 + high * (u - .1 * own * u * u + .09 * after * u * u), b.z + size * (back ? -.28 : .16) * (.4 + .6 * u)]
      for (let j = 0; j < J; j++) { const q = at(j / (J - 1)); P[j * 3] = q[0]; P[j * 3 + 1] = q[1]; P[j * 3 + 2] = q[2] }
      this.thread(P, J, size * lerp(.075, .05, p), this.leafy(b, own), .02, .6)
      // Two long leaves from the foot.
      const c = this.leafy(b, .3 * own).clone()
      for (const m of [1, -1]) {
        let x = P[0], y = P[1], z = P[2]
        const l = high * (.72 + .12 * m) / 5
        for (let j = 0; j < 5; j++) {
          // It bends over to its tip, the way the breath goes.
          const a = m * (.1 + (.05 + .035 * before + .03 * after) * j * j) + .25 * side + .16 * bend / size * j, D = [Math.sin(a), Math.cos(a), .06 * m]
          this.strap(e.kit.blade, x, y, z, D, l * 1.03, size * .085 * (1 - .2 * j), size * .03, c, .02, 0)
          x += D[0] * l; y += D[1] * l; z += D[2] * l
        }
      }
      // Six pairs of small leaves, as the holes of a flute: those above the note are open.
      const hole = own > .1 ? (k - a) / 12 * 6 : -1
      for (let h = 0; h < 6; h++) {
        const q = at(.3 + .075 * h), open = hole >= h ? own : 0
        for (const m of [1, -1]) this.strap(e.kit.leaf, q[0], q[1], q[2], [m * (.25 + .9 * open), .8 - .5 * open, .3], size * (.1 + .16 * open), size * (.05 + .1 * open), size * .06, open ? e.accent(b, p, .3 + .4 * own) : this.leafy(b, .1), .03 + .8 * open * open, 0)
      }
      // The head: brown and closed when silent, and full of down with its colour in it.
      const T = (J - 1) * 3, G = this.roots[2], w = size * lerp(1.05, .7, p) * (.6 + .85 * own + .25 * push), L = size * lerp(.62, .36, p) * (.9 + .2 * own + .1 * push)
      G.o[0] = P[T]; G.o[1] = P[T + 1]; G.o[2] = P[T + 2]
      aim(G, P[T] - P[T - 3], P[T + 1] - P[T - 2], P[T + 2] - P[T - 1])
      this.stand(e.kit.club, G, 0, -.06 * size, 0, w, L * 1.5, e.tint(b, .1 + .7 * p, .06 + .55 * own), .03 + .65 * own * own * (.4 + .6 * focus), e.mark(k, own))
      // The down that its breath blows off.
      this.blow(a, a + 12, [P[T], P[T + 1] + L * .6, P[T + 2]], [side < 0 ? -1 : 1, .1, .2], 1.7, .34, 1.5, e.tint(b, .55 + .4 * p, .75), 1.25)
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * (1.1 + .3 * loud); this.roots[0].o[2] = b.z
  },

  wind() {
    const {b, size, loud, pop, focus, e} = this, N = 9, P = this.T ||= new Float32Array(3 * 12)
    this.foot(e.kit.bract, 6, .75, .65)
    const all = this.swing(0, KEYS, 1.9, .4)
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), own = this.top(i * 12, i * 12 + 12), k = this.loudest, on = Math.max(own, .45 * this.all[Math.min(2, Math.floor(p * 3))]), side = lerp(-1, 1, p), back = i % 2, toot = this.swing(i * 12, i * 12 + 12, 1.6 + 1.1 * p, .45), late = this.turn, high = size * (back ? 1.05 : .5) * (.85 + .25 * own + .42 * toot + .16 * all + .06 * pop), long = size * (1.4 - .75 * p) * (.7 + .1 * on + .38 * own + .22 * toot)
      // It lifts with its breath, and trembles.
      const a = side * (1 - .3 * own - .5 * toot - .14 * all) + .1 * this.shake(i * 11) * own + .16 * late * (i % 2 ? 1 : -1), x = b.x + size * side * (back ? .62 : .8), z = b.z + size * (back ? -.3 : .22), y = b.foot + high
      for (let j = 0; j < 6; j++) { const u = j / 5; P[j * 3] = lerp(b.x + side * size * .1, x, u ** 1.5); P[j * 3 + 1] = b.foot + high * u ** .8; P[j * 3 + 2] = lerp(b.z, z, u) }
      this.thread(P, 6, size * .07, this.leafy(b, on), .02, .7)
      const D = [Math.sin(a), Math.cos(a) * (.5 + .6 * own + .3 * toot), .8 - .35 * own], w = long * (.58 + .7 * own + .15 * late), l = Math.hypot(...D)
      this.strap(e.kit.trumpet, x, y, z, D, long, w, w, e.tint(b, .12 + .75 * p, .22 + .48 * own), .03 + .6 * own * own * (.4 + .6 * focus), e.mark(k, own))
      this.blow(i * 12, i * 12 + 12, [0, 1, 2].map(q => [x, y, z][q] + D[q] / l * long * .92), D.map(v => v / l), 2.3 - .8 * p, -.25, 1.2, e.accent(b, p, .5), 1.2 - .4 * p)
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * (.9 + .3 * loud); this.roots[0].o[2] = b.z
  },
}

// Y of a frame towards (x, y, z). Z stays towards the view.
export function aim(F, x, y, z) {
  const l = Math.hypot(x, y, z) || 1
  x /= l; y /= l; z /= l
  const h = Math.hypot(x, y) || 1e-6, X = F.X, Y = F.Y, Z = F.Z
  Y[0] = x; Y[1] = y; Y[2] = z
  X[0] = y / h; X[1] = -x / h; X[2] = 0
  Z[0] = X[1] * z; Z[1] = -X[0] * z; Z[2] = X[0] * y - X[1] * x
  return F
}
