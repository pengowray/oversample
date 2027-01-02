// The waters of the scene in scene.js. BirdNET's 10 kinds of recording and the sources
// choose between eight of them, and a recording between two kinds is in a mix of two waters:
//
//   peat bog         insects               brown water, sedge, cotton grass, pitcher plants, fireflies
//   hot spring       music                 turquoise water, basins of travertine, geysers, steam
//   lava shore       motors, machines      black water, columns of basalt that glow, sparks
//   flooded forest   rain, thunder         rough water, trunks, knees of cypress, moss, rain
//   tide pool        separate calls,       clear green water, anemones and fan worms that open
//                    clicks                sea fans, sea lettuce
//   lily pond        dawn birdsong         still water, lily pads, lilies, arrowhead, pollen
//   spawning pond    crowds and voices     olive water, spawn of frogs and toads, starwort, midges
//   frozen pond      quiet outdoors        ice with cracks, plates and crystals of ice, frosted reeds, snow
//
// What grows there is a part of the picture of the sound: each plant has one frequency,
// low at the left and high at the right. It is as large as that frequency has been loud in
// the last seconds, and it moves when the frequency sounds. The air moves with the loudness.
//
// Music has one more thing: how high each basin is and its colour are those of one of the 16
// numbers that say which part of the song it is, so a chorus brings its own shore back.
//
// The season is how much has happened in the last seconds: bare and pale when little has,
// then rust, then green, and in full colour when much has. The time of day is how high the
// sound is: night when it is low, noon when it is high.
import * as T3 from './three-0.188.min.js'
import {Copies, RATE, ROWS, TAU, at, clamp, lerp} from './kit.js'

const C = c => new T3.Color(c)
// `from`: the weight of each kind of recording. `dye`: the plants in the 4 seasons.
// `parts`: what grows there: its size, height, change of colour (hue, light), and how it moves.
// Each band of frequency has the next one of them, so neighbours differ.
// `glow`: how much they shine when their frequency sounds.
// `spots`: how many, nearest and furthest, all round or only behind, and the room each needs.
// `air`: how many, how fast up and to the side, size, a streak or a soft spot, colour.
export const WATERS = [
  {name: 'Peat bog', from: {0: 1}, parts: [['sedge', 3.4, 3.1], ['cotton', 2.7, 2.9, .02, .22], ['sedge', 2.5, 2.3, -.03], ['pitcher', 1.9, 1.9, -.12, .04]], body: C('#1a0c03'), rough: .03, ice: 0, dye: ['#6d6350', '#8a4d1c', '#5d7a26', '#8fae3a'], spots: [44, 5.2, 17, 1, 3.0], air: [70, .1, .12, .1, 0, '#e4ff8a', 1]},
  {name: 'Hot spring', from: {1: 1}, parts: [['terrace', 3.2, 1.35, 0, 0, 'still'], ['shelf', 3.6, 1.1, .02, .04, 'still'], ['geyser', 1.6, 1.8, -.02, .05, 'still'], ['stair', 2.7, 1.9, -.015, -.03, 'still']], body: C('#0b6f78'), rough: .1, ice: 0, dye: ['#b9ada0', '#c98a55', '#e2b98a', '#ffd9b0'], spots: [21, 9, 22, 1, 3.4], air: [46, .95, .2, 2.4, 0, '#fff4ea', .055]},
  {name: 'Lava shore', from: {5: 1}, parts: [['basalt', 2.6, 3.4, 0, 0, 'still'], ['pillows', 2.5, 1.7, .01, .02, 'still'], ['leaning', 2.4, 2.9, -.01, .01, 'still'], ['pillows', 1.6, 1.0, .02, -.02, 'still']], body: C('#0d0807'), rough: .16, ice: 0, dye: ['#3a3432', '#46302a', '#5a3022', '#7a3216'], spots: [33, 6, 19, 1, 2.4], air: [110, 1.0, .3, .05, 0, '#ff9a40', 1], glow: 1.5},
  {name: 'Flooded forest', from: {2: 1, 3: 1}, parts: [['trunk', 9, 13, 0, 0, 'still'], ['knees', 1.7, 2.3, .02, 0, 'still'], ['snag', 5.5, 6.5, -.02, .05, 'still'], ['twin', 8.5, 11, .02, .03, 'still']], body: C('#04130f'), rough: .42, ice: 0, dye: ['#3b4145', '#4d4036', '#3f4d3a', '#56694a'], spots: [36, 8, 27, 1, 5], air: [380, -13, -1.6, .95, 1, '#cfe2ee', .34]},
  {name: 'Tide pool', from: {4: 1, 7: 1}, parts: [['anemone', 1.15, 1.1, 0, 0, 'opens'], ['seafan', 2.0, 2.0, .09, .05], ['fanworm', 1.3, 1.5, -.13, .12, 'opens'], ['lettuce', 1.0, 1.0, .3, -.05]], body: C('#04383a'), rough: .2, ice: 0, dye: ['#8c8f94', '#a8553f', '#4fa58c', '#ff7d92'], spots: [42, 4, 14, 0, 1.0], air: [40, .35, .3, .045, 0, '#dffcff', .4]},
  {name: 'Lily pond', from: {6: 1}, parts: [['pad', 1.0, 1, 0, 0, 'flat'], ['lily', 1.0, 1.0, -.2, .26], ['pads', 1.05, 1, .02, .03, 'flat'], ['arrowhead', 1.1, 1.25, .03, .02]], body: C('#08150a'), rough: .05, ice: 0, dye: ['#8c8456', '#a8642c', '#4f8a3c', '#6fc24e'], spots: [66, 3, 19, 0, .9], air: [120, .16, .2, .042, 0, '#fff0b8', .8]},
  {name: 'Spawning pond', from: {8: 1}, parts: [['spawn', 1.0, .9], ['starwort', 1.0, 1.0, .06, -.32], ['strings', .95, 1.0], ['starwort', .7, .7, .1, -.36]], body: C('#1c1b06'), rough: .16, ice: 0, dye: ['#c9ccc0', '#d8cdae', '#dfe6c0', '#f6f0cc'], spots: [33, 3.6, 13, 0, .9], air: [130, .05, .1, .04, 0, '#ffe2b0', .7]},
  {name: 'Frozen pond', from: {9: 1}, parts: [['ice', 1.6, 1.3, 0, 0, 'flat'], ['crystals', 1.0, 1.4, .03, 0, 'still'], ['floes', 1.3, 1.3, 0, 0, 'flat'], ['rime', 1.7, 2.0, -.04, .05]], body: C('#2c4a5e'), rough: 0, ice: 1, dye: ['#dcecf5', '#b8d4e6', '#a9dcd8', '#e6fbff'], spots: [39, 4, 21, 0, 1.2], air: [170, -.55, .25, .05, 0, '#ffffff', .9]},
]
// Frames and hundredths of a second in the window of sound (follow.js).
const T = 1000, S = 4000
const FAR = 16, HIGH = 10, FPS = 25
const SPOTS = WATERS.map(w => {
  const [n, near, far, behind, size] = w.spots
  return Array.from({length: n}, (_, i) => {
    // In threes that stand close together, a large one and two smaller ones.
    const g = Math.floor(i / 3), m = i % 3, u = (g * .618034) % 1, a = behind ? Math.PI * (1.0 + u) : u * TAU, r = near + (far - near) * Math.sqrt((g + .5) / (n / 3)), turn = i * 2.39996, off = m * size * (.62 + .2 * Math.cos(g * 1.7))
    const x = Math.cos(a) * r * 1.15 + Math.cos(turn) * off * 1.3, z = Math.sin(a) * r * (behind ? 1 : .9) - (behind ? 1.5 : 0) + Math.sin(turn) * off, p = clamp(.5 + x / far / 2)
    return {x, z, p, turn, big: [1, .72, .5][m], kind: Math.floor(p * w.parts.length * 3.99) % w.parts.length}
  })
})

export class Places {
  constructor(scene, parts, surface) {
    this.kit = WATERS.map(w => w.parts.map(([name]) => new Copies(scene, parts.find(o => o.name === name), w.spots[0], {tint: surface(name, false), petal: surface(name, true), dark: new T3.MeshStandardMaterial({color: '#120a08', roughness: .4}), pool: new T3.MeshPhysicalMaterial({color: '#2fb4bd', roughness: .06, emissive: '#0b3a40'}), jelly: new T3.MeshPhysicalMaterial({color: '#eef2d6', roughness: .06, transparent: true, opacity: .34, depthWrite: false, clearcoat: 1})})))
    this.water = {body: C('#000'), rough: 0, ice: 0}
    // How light the plants are: less while a source stands out.
    this.calm = 1
    this.w = new Float32Array(WATERS.length)
    this.c = C('#000'); this.d = C('#000')
    // The air: one cloud of squares that face the view, for all waters.
    const n = WATERS.reduce((a, w) => a + w.air[0], 0), g = this.g = new T3.BufferGeometry(), index = [], corner = new Float32Array(n * 8)
    for (const [k, q] of [['position', 3], ['dye', 4], ['form', 2]]) g.setAttribute(k, new T3.BufferAttribute(new Float32Array(n * 4 * q), q))
    for (let i = 0; i < n; i++) { corner.set([-1, -1, 1, -1, 1, 1, -1, 1], i * 8); const a = i * 4; index.push(a, a + 1, a + 2, a, a + 2, a + 3) }
    g.setAttribute('corner', new T3.BufferAttribute(corner, 2))
    g.setIndex(index)
    this.air = new T3.Mesh(g, new T3.ShaderMaterial({
      transparent: true, depthWrite: false, fog: false, side: T3.DoubleSide,
      // A streak is thin and leans.
      vertexShader: 'attribute vec4 dye; attribute vec2 form, corner; varying vec4 vDye; varying vec3 vOn; void main(){ vDye = dye; vOn = vec3(corner, form.y); vec4 q = modelViewMatrix * vec4(position, 1.); q.xy += form.y > .5 ? vec2(corner.x * .009 + corner.y * form.x * .11, corner.y * form.x) : corner * form.x; gl_Position = projectionMatrix * q; }',
      fragmentShader: 'varying vec4 vDye; varying vec3 vOn; void main(){ float a = vOn.z > .5 ? (1. - vOn.x * vOn.x) * (1. - vOn.y * vOn.y) : exp(-dot(vOn.xy, vOn.xy) * 4.5) - .012; if (a <= 0. || vDye.a < .002) discard; gl_FragColor = vec4(vDye.rgb, a * vDye.a); }',
    }))
    this.air.frustumCulled = false
    scene.add(this.air)
  }

  // `f(length, rows)` makes an array that the sound's window moves along with.
  reset(f) {
    this.own = WATERS.map(() => f(T))
    // How loud each row has been, the loudest that any row was, and the largest of `slow`.
    this.slow = f(T, ROWS); this.top = f(T); this.most = f(T)
    this.season = f(T); this.day = f(T)
    // How far the air has moved: fast while it is loud. It is slower after that, so that it
    // is at the same place whether the sound before was played or not.
    this.gone = f(S)
    this.now = {top: 40, most: .05, busy: 0, high: null, gone: 0, k: 0}
  }

  // Frames `a` to `b` have a sound, and frames `from` to `to` have their starts.
  add(e, a, b, from, to) {
    const {D, mood, events} = e, N = this.now, keep = Math.exp(-1 / FPS / 5), {slow} = this
    for (let t = a; t < b; t++) {
      let sum = 0
      WATERS.forEach((w, i) => { let v = 0; for (const k in w.from) v += Math.max(0, mood[k][t] - .03); this.own[i][t] = v ** 1.7; sum += v ** 1.7 })
      for (const o of this.own) o[t] /= sum || 1
      // Next to the loudest of the last minute or so.
      N.top = Math.max(40, N.top * .9995)
      for (let r = 0; r < ROWS; r++) N.top = Math.max(N.top, D.level[r * T + t])
      this.top[t] = N.top
      N.most = Math.max(.05, N.most * .9995)
      let p = 0, q = 1e-6
      for (let r = 0; r < ROWS; r++) {
        const now = D.level[r * T + t] / N.top, was = t ? slow[r * T + t - 1] : now, v = slow[r * T + t] = Math.max(was * keep + (1 - keep) * now, was * keep)
        N.most = Math.max(N.most, v)
        p += v * v * r / (ROWS - 1); q += v * v
      }
      this.most[t] = N.most
      N.high = N.high === null ? p / q : N.high + (p / q - N.high) * (1 - Math.exp(-1 / FPS / 2.5))
      // The time of day.
      this.day[t] = clamp((N.high - .15) * 1.7)
      for (let i = t * 4; i < t * 4 + 4; i++) { let v = 0; for (const o of D.bands) v = Math.max(v, o[i]); N.gone += (.9 * v - N.gone / 5) / RATE; this.gone[i] = .9 * (D.base + i / RATE) + N.gone }
    }
    // The season.
    let k = events.findIndex(q => q[0] > (from - 1) / FPS)
    for (let t = from; t < to; t++) {
      for (; k >= 0 && k < events.length && events[k][0] <= t / FPS; k++) { const [, sal, q] = events[k]; if (!q.soft) N.busy += .1 + .5 * sal }
      N.busy *= Math.exp(-1 / FPS / 3.5)
      this.season[t] = 1 - Math.exp(-N.busy * .55)
    }
  }

  // Which spots are free in a layout of the sources. Nothing stands between the view and one.
  room(l) {
    const all = [...l.of.values()]
    l.free = SPOTS.map((spots, i) => spots.map(({x, z}) => { const [, , , behind, size] = WATERS[i].spots, free = Math.min(...all.map(b => Math.hypot(b.x - x, b.z - z) - b.size * 1.15)); return free < size * .9 || z > 7.5 || !behind && z > 2.5 && Math.abs(x) < 3 && size > .8 ? 0 : 1 }))
  }

  // The waters at one moment, before they are drawn.
  mix(s) {
    const t = this.t = clamp(Math.floor(s * FPS), 0, T - 1), W = this.water
    W.body.setRGB(0, 0, 0); W.rough = W.ice = 0
    WATERS.forEach((w, i) => { const q = this.w[i] = this.own[i][t]; W.body.r += w.body.r * q; W.body.g += w.body.g * q; W.body.b += w.body.b * q; W.rough += w.rough * q; W.ice += w.ice * q })
    return W
  }

  // `wave`: the wave now, 512 values. `swell`: how high the water is at a place.
  draw(e, s, wave, swell) {
    const {t} = this, {D, lay, lain, laid} = e.sound, top = this.top[t], most = this.most[t], c = this.c, d = this.d, season = this.season[t] * 2.999, turn = Math.floor(season), part = season - turn
    const level = (p, a, k = 1) => { const r = clamp(p) * (ROWS - 1), i = Math.min(ROWS - 2, Math.floor(r)); return lerp(a[i * T + t], a[(i + 1) * T + t], r - i) * k }
    WATERS.forEach((w, i) => {
      const own = clamp(this.w[i] * 2.2 - .15), kit = this.kit[i]
      if (own > .01) {
        SPOTS[i].forEach((q, n) => {
          const free = lain ? lerp(lain.free[i][n], lay.free[i][n], laid) : lay.free[i][n]
          if (!free) return
          const [name, wide0, high0, hue = 0, lift = 0, moves = 'sways'] = w.parts[q.kind], part16 = i === 1 ? clamp(.5 + .4 * D.section[(n * 7) % 16 * T + t]) - .5 : 0, size = wide0 * q.big * (1 + .3 * part16), high = high0 * q.big ** .8 * (1 + 1.3 * part16), flat = moves === 'flat', opens = moves === 'opens', still = moves === 'still'
          d.set(w.dye[turn]).lerp(c.set(w.dye[turn + 1]), part).offsetHSL(hue + .07 * part16, 0, lift)
          const now = level(q.p, D.level, 1 / top), was = clamp(level(q.p, this.slow, 1 / most)), grown = free * own ** .5 * (.5 + .75 * was), sway = (still ? .02 : flat ? .1 : .16) * now * wave[(n * 41) % 512] + .05 * was * Math.sin(this.gone[Math.min(this.gone.length - 1, Math.floor(s * RATE))] * 2 + q.x), 
            // The basins look towards the view.
            way = w.parts[0][0] === 'terrace' ? .7 * Math.sin(q.turn) : q.turn, ca = Math.cos(way), sa = Math.sin(way)
          // Wider when it opens, taller when it sounds.
          const wide = size * grown * (opens ? .6 + 1.0 * now : flat ? 1 + .1 * now : still ? 1 : 1 + .16 * now), up = high * grown * (still ? 1 + .08 * now : flat ? .7 + 1.5 * now : opens ? .75 + .5 * now : .85 + .4 * now), y = swell(q.x, q.z) - (flat ? .02 : .06) + (flat ? .16 * now : 0), k = (.65 + .55 * was + .7 * now) * this.calm
          kit[q.kind].raw(ca * wide, flat ? sway * wide : 0, sa * wide, sway * up, up, sway * up * .5, -sa * wide, flat ? -sway * wide : 0, ca * wide, q.x, y, q.z, d.r * k, d.g * k, d.b * k, (name === 'trunk' || name === 'twin' ? .05 : w.glow || .28) * now * now)
        })
      }
      for (const K of kit) K.done()
    })
    // The air.
    const A = this.g.attributes, P = A.position.array, Q = A.dye.array, F = A.form.array, gone = at(this.gone, s)
    let m = 0
    WATERS.forEach((w, i) => {
      const [n, rise, side, size, line, dye, bright] = w.air, own = this.w[i]
      c.set(dye)
      for (let k = 0; k < n; k++, m++) {
        const a = (k * .754878) % 1, b = (k * .569840) % 1, e = (k * .819173) % 1, fast = .7 + .6 * e, now = own > .02 ? level(b, D.level, 1 / top) : 0
        const y = (((a * HIGH + rise * fast * gone) % HIGH) + HIGH) % HIGH, x = ((b * 2 * FAR + side * fast * gone + (line ? 0 : .5 * Math.sin(gone * 1.3 * fast + k))) % (2 * FAR) + 2 * FAR) % (2 * FAR) - FAR
        // Each has a frequency too, and shines when that sounds. It fades at the top and the water.
        const v = own < .02 ? 0 : clamp(own * 1.4) * bright * (line ? .08 + .5 * now : size > 1 ? .35 + .9 * now : .1 + 1.3 * now) * clamp(line ? 1 : y * 1.5) * clamp((HIGH - y) * .6)
        const wide = v > .002 ? size * (line ? .6 + 1.1 * now : .7 + .9 * now) * (size > 1 ? .6 + .12 * y : 1) : 0, k0 = 1 + 1.5 * now, z = e * 20 - 17
        for (let q = m * 4; q < m * 4 + 4; q++) { P[q * 3] = x; P[q * 3 + 1] = y; P[q * 3 + 2] = z; Q[q * 4] = c.r * k0; Q[q * 4 + 1] = c.g * k0; Q[q * 4 + 2] = c.b * k0; Q[q * 4 + 3] = v; F[q * 2] = wide; F[q * 2 + 1] = line }
      }
    })
    for (const k of ['position', 'dye', 'form']) A[k].needsUpdate = true
  }
}
