// The horsetail at the left of the picture: how loud every frequency is now, of the whole
// sound. It is a plant with one jointed stem, low frequencies at the water and high ones at the
// top. A joint is at each first digit (100, 200 ... 900 Hz, 1, 2 ... 10 kHz), with a sheath in
// its colour of the resistors (`BANDS` in kit.js), which all other marks in the picture have
// too. The branches of a joint are as long as its frequencies are loud, and have the colour of
// the source that they come from. They point up while the sound there rises, and down while it
// falls, more so the faster it does.
//
// It is there all the time, so it stands back: small, far to the side, in the haze and behind all
// plants, and its branches never shine as the plants do. It can be turned off (`on`).
//
// A note of music leaves it as a pod at the height of its pitch. The pod is as long as the note
// lasts, and has the marks of its frequency.
import {BANDS, KEYS, LOW_KEY, RATE, ROWS, TAU, clamp, hzOfKey, lerp, markOf} from './kit.js'
import {FPS, S, T} from './follow.js'
import {Color, Vector3} from './three-0.188.min.js'

// How much of the haze's colour is over it.
const HAZE = .42
// How high in the picture its foot is, -1 to 1: just under the horizon, which is behind the plants.
const FOOT = -.16
const LOW = 100, TOP = 15000, NEEDLES = 12, GONE_S = 2.4
const JOINTS = [...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(d => d * 100), ...[1, 2, 3, 4, 5, 6, 7, 8, 9].map(d => d * 1000), 10000]
const up = hz => Math.log(hz / LOW) / Math.log(TOP / LOW)
const green = new Color('#5d7a3c')

export class Horsetail {
  constructor(scene) { this.e = scene; this.on = true; this.q = new Vector3(); this.c = new Color(); this.long = new Float32Array(JOINTS.length); this.dyes = JOINTS.map(() => new Color()) }

  // Between two joints: how loud it is there at frame `t`, and whose sound that is.
  level(j, t, top, out) {
    const {D, all} = this.e.sound, from = j ? (up(JOINTS[j - 1]) + up(JOINTS[j])) / 2 : 0, to = j < JOINTS.length - 1 ? (up(JOINTS[j]) + up(JOINTS[j + 1])) / 2 : 1, a = Math.round(from * (ROWS - 1)), b = Math.max(a + 1, Math.round(to * (ROWS - 1)))
    let m = 0, row = a
    for (let r = a; r < b; r++) { const v = D.level[r * T + t]; if (v > m) { m = v; row = r } }
    let own = null, most = 12
    for (const s of all) { const v = s.s.mine[row * T + t] * s.s.here[t] / 255; if (v > most) { most = v; own = s } }
    out.copy(green)
    if (own) out.copy(own.dye)
    return clamp((m / top - .3) / .7)
  }

  // How fast the sound at a joint rises or falls, -1 to 1: at the loudest semitone there.
  slide(j, s) {
    const {D} = this.e.sound, key = hz => 12 * Math.log2(hz / 440) + 69 - LOW_KEY, hz = JOINTS[j], a = Math.max(1, Math.round(key(j ? Math.sqrt(hz * JOINTS[j - 1]) : hz))), b = Math.min(KEYS - 2, Math.max(a, Math.round(key(j < JOINTS.length - 1 ? Math.sqrt(hz * JOINTS[j + 1]) : TOP)))), t = clamp(Math.floor(s * RATE), 0, S - 1)
    let k = a
    for (let q = a; q <= b; q++) if (D.keys[q * S + t] > D.keys[k * S + t]) k = q
    const [v, loud] = this.e.sound.slide(k, s)
    return Math.tanh(v / 3) * clamp(loud * 3 - .3)
  }

  // `wave`: the wave now. It stands at one place of the picture, however the view moves.
  draw(s, wave) {
    const {e} = this, {stage} = e, {D} = e.sound, cam = stage.camera, w = stage.box.clientWidth, h = stage.box.clientHeight, x = s * FPS - .5, t = clamp(Math.floor(x), 0, T - 2), f = clamp(x - t), top = e.places.top[t]
    // Where the way from the eye through that place meets the water, but not so far that it is
    // lost in the fog.
    const most = e.scene.fog.near + 8
    const q = this.q.set(-1 + 2 * Math.max(.045, 26 / w), FOOT, .5).unproject(cam).sub(cam.position).normalize(), far = q.y < -.02 ? Math.min(-cam.position.y / q.y, most) : most, X = cam.position.x + q.x * far, Z = cam.position.z + q.z * far
    const flat = Math.hypot(cam.position.x - X, cam.position.z - Z), high = .96 * Math.hypot(flat, cam.position.y) * Math.tan(cam.fov * Math.PI / 360), foot = e.swell(X, Z), r = high * .013
    this.at = null
    if (!this.on || w < 260 || h < 170) return
    const c = this.c, K = e.kit, haze = e.scene.fog.color, h_ = [haze.r, haze.g, haze.b].map(v => v * HAZE), k_ = 1 - HAZE
    for (let j = 0; j < JOINTS.length; j++) {
      const a = this.level(j, t, top, c), b = this.level(j, t + 1, top, this.dyes[j])
      this.long[j] = lerp(a, b, f)
      if (f < .5) this.dyes[j].copy(c)
    }
    // It bends with the wave, more towards its tip.
    const bend = u => high * .012 * u * u * wave[Math.floor(u * 160)], y = u => foot + high * u
    // Which way is right in the picture.
    const rx = (cam.position.z - Z) / flat, rz = -(cam.position.x - X) / flat, at = u => [X + rx * bend(u), y(u), Z + rz * bend(u)]
    const all = [0, ...JOINTS.map(hz => .045 + .955 * up(hz) * .97), 1]
    for (let j = 1; j < all.length; j++) {
      const u0 = all[j - 1], u1 = all[j], A = at(u0), B = at(u1), k = r * (1.25 - .75 * u0)
      c.copy(green).multiplyScalar(.8)
      K.cane.raw(k * 2, 0, 0, B[0] - A[0], B[1] - A[1], B[2] - A[2], 0, 0, k * 2, A[0], A[1], A[2], c.r * k_ + h_[0], c.g * k_ + h_[1], c.b * k_ + h_[2], .02)
      if (j > JOINTS.length) break
      const hz = JOINTS[j - 1], v = this.long[j - 1], first = String(hz)[0], dye = BANDS[first], g = k * (first === '1' ? 3.6 : 2.9), tall = Math.min(high * (first === '1' ? .03 : .021), (u1 - u0) * high * .8), space = Math.min(1, (all[j + 1] - u1) * 26)
      K.sheath.raw(g, 0, 0, 0, tall, 0, 0, 0, g, B[0], B[1] - tall * .4, B[2], dye.r * .8 * k_ + h_[0], dye.g * .8 * k_ + h_[1], dye.b * .8 * k_ + h_[2], .05 + .12 * v * v)
      // The branches, thinner where the joints are close.
      const d = this.dyes[j - 1], turned = v > .05 ? this.slide(j - 1, s) : 0, long = high * (.018 + .125 * v), wide = high * .13 * (.45 + .55 * space)
      for (let i = 0; i < NEEDLES; i++) {
        const turn = (i + .5 * (j % 2)) / NEEDLES * TAU, L = long * (1 + .12 * v * wave[(i * 41 + j * 13) % 512]), rise = .3 + .35 * v + (turned > 0 ? 1.5 : 1.3) * turned, ca = Math.cos(turn), sa = Math.sin(turn), n = Math.hypot(1, rise), ax = ca / n, ay = rise / n, az = sa / n
        const [r, g, b] = ['r', 'g', 'b'].map((q, i) => lerp(green[q], d[q], clamp(v * 2.5)) * (.4 + .5 * v) * k_ + h_[i])
        K.needle.raw(ax * L, ay * L, az * L, -ca * rise / n * wide, wide / n, -sa * rise / n * wide, -sa * wide, 0, ca * wide, B[0], B[1], B[2], r, g, b, .02 + .2 * v * v)
      }
    }
    this.at = {x: X, z: Z, y: hz => y(.045 + .955 * up(hz) * .97), high}
    // The pods, to the right.
    const N = e.notes_, now = s + D.base, go = high * .15
    if (N) for (let i = 0; i < N.all.length; i += 4) {
      const [from, to, midi, sure] = N.all.subarray(i, i + 4), k = midi - LOW_KEY, age = now - from
      if (age < 0 || now - to > GONE_S || k < 0 || k >= KEYS) continue
      let own = null, most = .02
      for (const b of e.sound.all) { if (b.s.group !== 'Music') continue; const v = b.K[k * b.S + clamp(Math.round((from - D.base + .06) * 100), 0, b.S - 1)]; if (v > most) { most = v; own = b } }
      if (!own) continue
      const a = Math.max(0, now - to) * go, L = Math.max(.12, Math.min(age, to - from)) * go, on = now <= to ? 1 : 0, fade = clamp((GONE_S - (now - to)) / .9), mid = high * .03 + a + L / 2, wide = high * (.022 + .026 * most + .006 * on) * fade ** .6 * (.6 + .4 * sure), hz = hzOfKey(k), Y = y(.045 + .955 * Math.max(-.03, up(hz)) * .97) + high * .004 * on * wave[(k * 29) % 512]
      c.copy(own.dye)
      K.anther.raw(rx * L, 0, rz * L, 0, wide, 0, -rz * wide, 0, rx * wide, X + rx * mid, Y, Z + rz * mid, c.r * k_ + h_[0], c.g * k_ + h_[1], c.b * k_ + h_[2], .03 + .25 * on * most, markOf(hz, .6 * fade))
    }
  }
}
