// The plants of sounds that are neither music nor speech, a part of `Plants` (plants.js):
//
//   rain         5 umbrella plants, the lowest sound at the left. Where a frequency is louder
//                than just before and after it, a drop falls from the leaf that it belongs to
//   wind         11 plumes of pampas grass, one for each part of the frequencies. How far a stem
//                is bent at each height is how loud its part was a moment ago, so that a gust
//                goes up it
//   fire         7 red hot pokers, which flare with their frequencies. Each crackle throws sparks
//                from the one with its frequency
//   traps        a rosette of flytraps: hands that clap, steps, clicks and tools. A trap shuts at
//                once when there is a start at its frequency, and opens slowly
//   snap         3 snapdragons: dogs, cats and other animals with a voice. The flowers with the
//                frequencies of a bark open their mouths
//   beacon       6 trumpets around a mast: sirens, horns and bells that warn. It turns with the
//                pitch, once for each octave, and is as high as the pitch
import {KEYS, TAU, clamp, lerp, since} from './kit.js'
import {aim} from './players.js'

// Which names have a plant other than the one of their group.
const SOUNDS = [
  [/\brain\b/i, 'rain'], [/\bwind\b/i, 'gusts'], [/\bfire\b/i, 'fire'],
  [/applause|clapping|footsteps|clicks|tools|hammer|gun|explosion|fireworks/i, 'traps'],
  [/alarm|siren|horn/i, 'beacon'],
], ANIMALS = [[/^(?!.*flying).*\b(dogs?|cats?|wildcat|bobcat|wolf|coyote|jackal|fox)$/i, 'snap']]
const NAMED = {'Weather and water': SOUNDS, Machines: SOUNDS, People: SOUNDS, Mammals: ANIMALS}
export const otherForm = s => NAMED[s.group]?.find(([k]) => k.test(s.name))?.[1] || null

const unit = v => { const l = Math.hypot(...v) || 1; return v.map(x => x / l) }
// `v` without its part along `m`.
const minus = (v, m) => { const d = v[0] * m[0] + v[1] * m[1] + v[2] * m[2]; return v.map((x, i) => x - d * m[i]) }

export const others = {
  // The strongest start near key `k` in the last `long` s: how strong it was and how long ago.
  struck(k, long, wide = 6) {
    let much = 0, ago = 9
    since(this.b.hits, this.s, long, (age, [t, sal, q]) => {
      if (q.soft) return
      const v = sal * this.top(k - wide, k + wide, Math.min(this.b.S - 1, Math.round(t * 100) + 4))
      if (v * Math.exp(-age * 3) > much * Math.exp(-ago * 3)) { much = v; ago = age }
    })
    return [much, ago]
  },

  rain() {
    const {b, s, now, size, focus, e} = this, N = 5, LEAVES = 14, {K, S} = b, P = this.T ||= new Float32Array(3 * 12), H = this.roots[2]
    this.foot(e.kit.bract, 5, .6, .5)
    // Drops: [key, column, how much louder it was than what is around it].
    const drops = []
    for (let k = 1; k < KEYS; k += 3) for (let t = Math.max(6, now - 95); t <= now - 1; t++) {
      const v = K[k * S + t]
      if (v < .3 || v < K[k * S + t - 1] || v <= K[k * S + t + 1]) continue
      const over = v - Math.max(K[k * S + t - 5], K[k * S + Math.min(now, t + 5)])
      if (over > .1) drops.push([k, t, clamp(over * 2.2) * v])
    }
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), a = i / N * KEYS, own = this.top(a, a + KEYS / N), k = this.loudest, side = [-1.05, .75, -.2, 1.35, -.62][i], z = [-.2, -.35, .25, .1, .5][i], high = size * [2.15, 1.9, 1.6, 1.35, 1.15][i], x1 = b.x + size * (side + .1 * this.lean + .03 * this.shake(i * 9)), z1 = b.z + size * z
      for (let j = 0; j < 6; j++) { const u = j / 5; P[j * 3] = lerp(b.x + side * size * .25, x1, u ** 1.4); P[j * 3 + 1] = b.foot + high * u; P[j * 3 + 2] = lerp(b.z, z1, u) }
      this.thread(P, 6, size * .075, this.leafy(b, own), .02, .7)
      H.o[0] = x1; H.o[1] = b.foot + high; H.o[2] = z1
      aim(H, .06 * side, 1, .28)
      const long = size * lerp(.95, .6, p), tip = []
      for (let l = 0; l < LEAVES; l++) {
        // A leaf goes down under the drops on it.
        const kk = a + (l + .5) / LEAVES * KEYS / N, v = this.k(Math.floor(kk)), turn = l / LEAVES * TAU + i, open = 1.28 + .3 * v + .06 * (l % 3)
        this.put(e.kit.sword, H, turn, open, size * .03, 0, long * (.82 + .1 * (l % 3) + .1 * v), size * .62, size * .3, e.tint(b, .2 + .4 * p, .25 + .06 * (l % 2) + .45 * v), .04 + .5 * v * v * (.4 + .6 * focus), l === 3 ? e.mark(k, own) : 0)
        const so = Math.sin(open) * long * .9
        tip.push(this.at(H, Math.cos(turn) * so, Math.cos(open) * long * .9, Math.sin(turn) * so, []))
      }
      for (const [k2, t, much] of drops) {
        if (k2 < a || k2 >= a + KEYS / N) continue
        const age = s - t / 100, l = Math.floor((k2 - a) / (KEYS / N) * LEAVES) % LEAVES, q = tip[l], y = q[1] - 5.2 * age * age, land = Math.sqrt(Math.max(0, q[1] - b.foot) / 5.2), g = size * (.06 + .09 * much), c = e.tint(b, .9, .6)
        if (age < land) e.kit.seed.raw(g * .55, 0, 0, 0, g * (1 + 2.2 * age), 0, 0, 0, g * .55, q[0], y, q[2], c.r, c.g, c.b, .25 + .6 * much)
        else if (age < land + .3) {
          // What it throws up where it hits the water.
          const u = (age - land) / .3
          H.o[0] = q[0]; H.o[1] = b.foot; H.o[2] = q[2]
          const w = g * (1.2 + 3 * u), F = aim(this.roots[3], 0, 1, 0)
          F.o[0] = q[0]; F.o[1] = b.foot - .02; F.o[2] = q[2]
          this.stand(e.kit.cup, F, 0, 0, 0, w, g * 2.6 * (1 - u), c, .2 * (1 - u))
        }
      }
      H.o[0] = x1; H.o[1] = b.foot + high; H.o[2] = z1
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * 1.2; this.roots[0].o[2] = b.z
  },

  gusts() {
    const {b, now, size, focus, e} = this, N = 11, J = 9, P = this.T ||= new Float32Array(3 * 12), H = this.roots[2]
    // A tuft of long leaves at the foot.
    const G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 22; i++) { const v = this.top(i * 4.9, i * 4.9 + 5); this.put(e.kit.sword, G, i * 2.39996, .35 + .035 * i + .3 * v, size * .05, 0, size * (.95 + .3 * ((i * .618) % 1)), size * .55, size * .4, this.leafy(b, v), .02) }
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), a = i / N * KEYS, z = a + KEYS / N, side = lerp(-1, 1, p), back = i % 3 - 1, high = size * (2.3 - .75 * p) * [.86, 1, .93][i % 3], own = this.top(a, z), k = this.loudest
      let x = b.x + side * size * .22, y = b.foot, z0 = b.z + back * size * .16, lean = .34 * side
      P[0] = x; P[1] = y; P[2] = z0
      for (let j = 1; j < J; j++) {
        // 45 ms for each piece of the stem.
        const v = this.top(a, z, Math.max(0, now - Math.round(j * 4.5)))
        lean += .035 * side + .2 * v * (.4 + .12 * j)
        x += Math.sin(lean) * high / J; y += Math.cos(lean) * high / J; z0 += back * size * .035
        P[j * 3] = x; P[j * 3 + 1] = Math.max(b.foot + .05, y); P[j * 3 + 2] = z0
      }
      this.thread(P, J, size * .05, this.leafy(b, own), .02, .5)
      // The plume, of bunches that get smaller to the tip.
      for (let j = 4; j < J; j++) {
        const q = j * 3, u = (j - 4) / (J - 5), v = this.top(a, z, Math.max(0, now - Math.round(j * 4.5))), w = size * lerp(.42, .16, u) * (.75 + .5 * v)
        H.o[0] = P[q]; H.o[1] = P[q + 1]; H.o[2] = P[q + 2]
        aim(H, P[q] - P[q - 3], P[q + 1] - P[q - 2], P[q + 2] - P[q - 1] + .01)
        this.stand(e.kit.tuft, H, 0, -w * .3, 0, w * .62, w * 1.35, e.tint(b, .55 + .35 * p, .5 + .1 * (j % 2) + .3 * v), .08 + .45 * v * v * (.4 + .6 * focus))
      }
      if (own > .2) e.limb(e.kit.stem, P[6], P[7], P[8], P[9], P[10], P[11], size * .1, .3, .35, .2, .03, e.mark(k, own))
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * 1.3; this.roots[0].o[2] = b.z
  },

  fire() {
    const {b, s, size, focus, e} = this, N = 7, P = this.T ||= new Float32Array(3 * 12), H = this.roots[2]
    const G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 16; i++) { const v = this.all[i % 3]; this.put(e.kit.sword, G, i * 2.39996, .5 + .045 * i + .12 * v, size * .05, 0, size * (.9 + .25 * v), size * .6, size * .5, this.leafy(b, v), .02) }
    for (let i = 0; i < N; i++) {
      const p = i / (N - 1), a = i / N * KEYS, z = a + KEYS / N, own = this.top(a, z), k = this.loudest, side = lerp(-1, 1, p), high = size * (1.75 - .7 * p + .12 * own) * (i % 2 ? .82 : 1), x = b.x + side * size * .95, zz = b.z + size * (i % 2 ? .3 : -.12)
      for (let j = 0; j < 6; j++) { const u = j / 5; P[j * 3] = lerp(b.x + side * size * .2, x, u ** 1.3) + .05 * size * this.shake(i * 7) * u; P[j * 3 + 1] = b.foot + high * u; P[j * 3 + 2] = lerp(b.z, zz, u) }
      this.thread(P, 6, size * .08, this.leafy(b, own), .02, .75)
      // The head: flowers in rings, that hang at the foot and stand at the tip. They flare up.
      const long = size * lerp(.75, .5, p) * (.8 + .5 * own), n = 7
      H.o[0] = P[15]; H.o[1] = P[16]; H.o[2] = P[17]
      aim(H, P[15] - P[12], P[16] - P[13], .05)
      for (let r = 0; r < n; r++) for (let q = 0; q < 7; q++) {
        const u = r / (n - 1), v = this.k(Math.min(KEYS - 1, Math.floor(a + (r * 7 + q) / (n * 7) * (z - a)))), hot = Math.max(own * .7, v), wide = size * lerp(.3, .1, u) * (.75 + .55 * hot)
        this.put(e.kit.leaf, H, (q + r * .5) / 7 * TAU, lerp(2.3, .35, u) - .5 * hot, size * .02, long * u * .9, wide * 1.5, wide * 1.1, wide, this.c2(e, .02 + .1 * (1 - u) + .05 * hot, .95, .3 + .16 * (1 - u) + .26 * hot), .16 + .95 * hot * hot * (.4 + .6 * focus), 0)
      }
      if (own > .15) e.limb(e.kit.stem, P[9], P[10], P[11], P[12], P[13], P[14], size * .1, .3, .3, .15, .03, e.mark(k, own))
      since(b.hits, s, 1.3, (age, [t, sal, q]) => {
        if (q.soft) return
        const v = sal * this.top(a, z, Math.min(b.S - 1, Math.round(t * 100) + 4))
        if (v < .1) return
        const m = Math.round(3 + 12 * v), top = Math.max(.02, e.peak(e.sound.D, q.wave, 900))
        for (let j = 0; j < m; j++) {
          // As high as a sample of the crackle. It goes up, and drifts as smoke does.
          const h = Math.abs(e.sound.D.wave[q.wave + j * 53 + i * 17] || 0) / top, turn = j * 2.39996 + i, up = size * (.7 + 2.6 * h) * (1 - Math.exp(-age * 2.4)), out = size * (.1 + .5 * h) * age, g = size * (.022 + .03 * v) * clamp((1.3 - age) * 2), c = this.c2(e, .03 + .09 * (1 - age), 1, .55)
          e.kit.seed.raw(g, 0, 0, 0, g * 1.6, 0, 0, 0, g, P[15] + Math.cos(turn + age * 2) * out, P[16] + long * .6 + up, P[17] + Math.sin(turn + age * 2) * out, c.r, c.g, c.b, 1.6 * clamp(1.2 - age))
        }
      })
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size; this.roots[0].o[2] = b.z
  },
  // A colour that isn't the source's, as dim as it is.
  c2(e, h, l, v) { return e.c.setHSL(h, l, v).multiplyScalar(e.dim) },

  traps() {
    const {b, now, size, focus, e} = this, COUNT = 15, P = this.T ||= new Float32Array(3 * 12)
    this.foot(e.kit.bract, 9, .5, .42)
    for (let i = 0; i < COUNT; i++) {
      const p = i / (COUNT - 1), key = Math.floor(p * (KEYS - 1)), own = this.top(key - 4, key + 4), k = this.loudest, a = Math.PI * (1.04 - 1.08 * p), row = i % 3, long = size * [1.28, .95, 1.5][row], up = [.62, .32, 1.15][row]
      const [much, ago] = this.struck(key, 1.6)
      // Also what gets louder now without being a start of its own, as in applause.
      const was = this.top(key - 4, key + 4, Math.max(0, now - 7)), shut = clamp(Math.max(much * 1.5 * Math.exp(-ago * 2.6), 1.7 * (own - was)))
      const x = b.x + Math.cos(a) * long, z = b.z + Math.sin(a) * long * .55 + [-.05, .3, -.35][row] * size, y = b.foot + size * up * (1 + .12 * shut)
      for (let j = 0; j < 5; j++) { const u = j / 4; P[j * 3] = lerp(b.x, x, u); P[j * 3 + 1] = lerp(b.foot + .02, y, u ** .7); P[j * 3 + 2] = lerp(b.z, z, u) }
      const stalk = this.leafy(b, .3 + .5 * own).clone()
      for (let j = 1; j < 5; j++) { const q = j * 3, D = [P[q] - P[q - 3], P[q + 1] - P[q - 2], P[q + 2] - P[q - 1]]; this.strap(e.kit.blade, P[q - 3], P[q - 2], P[q - 1], D, Math.hypot(...D) * 1.04, size * (.02 + .018 * j), size * .012, stalk, .02, j === 2 ? e.mark(k, own) : 0) }
      // The two halves of a trap, with a hinge between them that goes on from the stalk: 75
      // degrees from the middle, or together. M: along the hinge, N: out of the open trap,
      // A: across it.
      const w = size * lerp(.4, .27, p) * (.92 + .2 * own), half = lerp(1.3, .1, shut), M = unit([Math.cos(a), .75, .12]), N = unit(minus([-.25 * Math.cos(a), .32, .9], M)), A = [M[1] * N[2] - M[2] * N[1], M[2] * N[0] - M[0] * N[2], M[0] * N[1] - M[1] * N[0]], ch = Math.cos(half), sh = Math.sin(half)
      for (const m of [1, -1]) {
        const L = [0, 1, 2].map(q => ch * N[q] + m * sh * A[q]), T = [0, 1, 2].map(q => m * sh * N[q] - ch * A[q]), c = e.accent(b, p, .3 + .35 * own + .2 * shut)
        e.kit.heart.raw(L[0] * w, L[1] * w, L[2] * w, T[0] * w * .6 * m, T[1] * w * .6 * m, T[2] * w * .6 * m, M[0] * w * 1.5, M[1] * w * 1.5, M[2] * w * 1.5, x + M[0] * w * .55, y + M[1] * w * .55, z + M[2] * w * .55, c.r, c.g, c.b, .08 + .9 * Math.max(own * own, shut * shut) * (.4 + .6 * focus), 0)
        // The teeth go on from the edge and bend to the other half.
        for (let q = 0; q < 6; q++) {
          const f = (q - 2.5) / 2.5, r = w * (.96 - .3 * f * f), h = w * (.55 + .58 * f), D = [0, 1, 2].map(g => L[g] + .35 * f * M[g] + .45 * N[g] - .2 * m * A[g])
          this.strap(e.kit.needle, x + L[0] * r + M[0] * h, y + L[1] * r + M[1] * h, z + L[2] * r + M[2] * h, D, w * .42, w * .8, w * .3, e.tint(b, .75, .6 + .3 * shut), .06 + .4 * shut, 0)
        }
      }
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * .8; this.roots[0].o[2] = b.z
  },

  snap() {
    const {b, now, size, loud, pop, focus, e} = this, H = this.roots[2], G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 7; i++) { const v = this.all[i % 3]; this.put(e.kit.bract, G, i / 7 * TAU + .3, .95 + .1 * v, 0, 0, size * (.8 + .25 * v), size * .5, size * .6, this.c2(e, .28, .4, .17 + .1 * v), .02) }
    for (let r = 0; r < 3; r++) {
      const used = clamp(.5 + b.used[r][now]), high = size * [2.05, 1.65, 1.3][r] * used, w = size * .1
      // It jerks up with a bark.
      this.stem(b, this.roots[0], high * (1 + .07 * pop), size * ([-.75, .02, .8][r] + this.lean * .3 + .06 * this.shake(r * 9)), size * [-.05, .32, .05][r], w, .06, this.leafy(b, this.all[r]), .02, (Q, n) => {
        // Six flowers, of two notes each, from low at the foot to high at the tip.
        for (let i = 0; i < 6; i++) {
          const first = this.val[r][i * 2] >= this.val[r][i * 2 + 1], note = i * 2 + (first ? 0 : 1), u = .36 + .6 * i / 5, own = this.val[r][note], on = this.on(r, note), x = u * (n - 1), j = Math.min(n - 2, Math.floor(x)), f = x - j, m = i % 2 ? .62 : -.62, long = size * (.8 - .36 * i / 5) * used * (.72 + .15 * on + .35 * own)
          for (let q = 0; q < 3; q++) H.o[q] = lerp(Q[j * 3 + q], Q[j * 3 + 3 + q], f)
          // Mouth: how far the lower lip is from the upper one. It opens at once.
          const mouth = clamp(1.3 * own + .4 * on * loud), fx = Math.sin(m), fz = Math.cos(m), light = .1 + .6 * own * own * (.4 + .6 * focus), c = e.tint(b, .5 + .15 * r + .2 * own, .5 + .3 * own).clone()
          const [px, py, pz] = H.o, tx = px + fx * long * .4, ty = py + long * .16, tz = pz + fz * long * .4
          e.limb(e.kit.stem, px, py, pz, tx, ty, tz, long * .42, c.r, c.g, c.b, light, e.mark(this.key[r][note], own))
          for (const g of [-1, 1]) this.strap(e.kit.heart, tx, ty, tz, [fx * .5 + g * .5 * fz, .8 + .5 * mouth, fz * .5 - g * .5 * fx], long * .62, long * .72, long * .5, c, light, 0)
          for (const g of [-1, 0, 1]) this.strap(e.kit.heart, tx, ty - long * .03, tz, [fx + g * .6 * fz, .4 - 1.5 * mouth - .15 * Math.abs(g), fz - g * .6 * fx], long * (.6 - .1 * Math.abs(g)), long * .6, long * .5, this.c2(e, .11 - .03 * r, .75, .6 + .2 * own), light + .06, 0)
          // The tongue, as long as the mouth is open.
          if (mouth > .15) this.strap(e.kit.leaf, tx, ty, tz, [fx, -.25 - .5 * mouth, fz], long * .75 * mouth, long * .55, long * .3, this.c2(e, .97, .7, .5), light + .1, 0)
        }
      })
    }
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + size * 1.1; this.roots[0].o[2] = b.z
  },

  beacon() {
    const {b, now, size, loud, focus, e} = this, on = b.line.loud[now], key = on > .08 ? b.line.key[now] : b.usual[now], high = size * (1.1 + 1.5 * clamp(key / KEYS) + .1 * loud), turned = key / 12 * TAU, G = aim(this.roots[1], 0, 1, 0)
    G.o[0] = b.x; G.o[1] = b.foot; G.o[2] = b.z
    for (let i = 0; i < 6; i++) this.put(e.kit.bract, G, i / 6 * TAU + .3, 1.1, 0, 0, size * (.8 + .2 * this.all[i % 3]), size * .6, size * .6, this.leafy(b, this.all[i % 3]), .02)
    this.stem(b, this.roots[0], high, size * (.12 * this.lean + .06 * this.shake(3)), size * .05, size * .17, .1, this.leafy(b, loud), .03, (P, n) => {
      for (let i = 0; i < 6; i++) {
        // Each is an overtone of the pitch, the lowest at the top.
        const k = Math.min(KEYS - 1, Math.round(key + 12 * Math.log2(i + 1))), own = this.top(k - 1.5, k + 2.5), a = turned + i / 6 * TAU, u = .96 - .09 * i, x = u * (n - 1), j = Math.min(n - 2, Math.floor(x)), o = [0, 1, 2].map(q => lerp(P[j * 3 + q], P[j * 3 + 3 + q], x - j)), long = size * (1.75 - .13 * i) * (.62 + .5 * own)
        this.strap(e.kit.trumpet, o[0], o[1], o[2], [Math.cos(a), .32 - .12 * i + .3 * own, Math.sin(a)], long, long * (.62 + .5 * own), long * (.62 + .5 * own), e.tint(b, .35 + .1 * i, .3 + .45 * own), .08 + 1.1 * own * own * (.4 + .6 * focus), e.mark(k, own))
      }
    })
    this.roots[0].o[0] = b.x; this.roots[0].o[1] = b.foot + high; this.roots[0].o[2] = b.z
  },
}
