// The second scene: one body for each source, and everything in it is joined.
//
// - A body stands in its vat of dye. Its middle is the form of dye (forms.js), here
//   with a stem that bends: a higher note leans it to the right, a lower one to the
//   left, and the bend travels up. Everything on the stem moves with it.
// - The stem has 5 collars, for 5 bands of frequency, low at the bottom. A start of
//   the source plugs a part into the collar at its frequency. What part it is comes
//   from the kind of sound:
//     harmonics  a fan, which opens as its band gets louder
//     tone       three rings, which turn in each other while the band sounds
//     pulses     a drum, whose skin gives way at each hit
//     noise      a burr, each needle as long as a sample of the sound's own wave
//     a slide    wings, thrown up at the hit
// - Each part has sockets of its own. A sound that goes on in the same way plugs the
//   next part into the last ones, so a body is made of what the source did, and a
//   source that repeats itself builds large. A branch ends in a lamp, as bright as its
//   band is loud. A branch that has no sound for 7 s is drawn in again.
// - A hit moves the first part of its branch in the same frame, and each part after it
//   45 ms later.
// - Each start sends a ring over the water from the source's own vat. When it gets to
//   another body, it rocks it. Cords join each body to the next, and swing with both.
//
// The parts are modelled by ../model_bodies.py. All of it is worked out from the
// starts when a recording is opened, and only from sound before the moment shown.
import * as T3 from './vendor/three-0.188.min.js'
import {Forms} from './forms.js'
import {Water, at, hold, nameUnder, since, skin, swing} from './hall.js'
import {MATERIAL, RATE, ROWS, clamp, lerp} from './loom.js'

const TAU = Math.PI * 2, WATER = -3.45, TALL = 4.9
const BANDS = 5, PORTS = 5, STEM = 13, LINKS = 26, REST_S = 7, STEP_S = .045
const MOST = 200, IN_BRANCH = 7, DEEP = 3, SMALLER = .76
const V = (x = 0, y = 0, z = 0) => new T3.Vector3(x, y, z)

// ---- matrices, from a store so that none are made while it plays --------------------------

const STORE = Array.from({length: 6000}, () => new T3.Matrix4())
let used = 0
const fresh = () => STORE[used = (used + 1) % STORE.length]
const move = (m, x, y, z) => fresh().copy(m).multiply(fresh().makeTranslation(x, y, z))
const turnX = (m, a) => fresh().copy(m).multiply(fresh().makeRotationX(a))
const turnY = (m, a) => fresh().copy(m).multiply(fresh().makeRotationY(a))
const turnZ = (m, a) => fresh().copy(m).multiply(fresh().makeRotationZ(a))
const size = (m, x, y = x, z = x) => fresh().copy(m).multiply(fresh().makeScale(x, y, z))

// ---- materials that take a colour and a light from each copy --------------------------------

const lit = m => {
  m.onBeforeCompile = s => {
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nattribute float light; varying float vLight;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvLight = light;')
    s.fragmentShader = s.fragmentShader.replace('#include <common>', '#include <common>\nvarying float vLight;').replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vColor.rgb * vLight;')
  }
  m.customProgramCacheKey = () => 'lit' + m.side + m.type
  return m
}
const LIT = {
  tint: lit(new T3.MeshPhysicalMaterial({color: '#fff', roughness: .22, metalness: .1, clearcoat: 1, clearcoatRoughness: .1, vertexColors: true})),
  petal: lit(new T3.MeshPhysicalMaterial({color: '#fff', roughness: .38, metalness: .15, clearcoat: .7, clearcoatRoughness: .2, vertexColors: true, side: T3.DoubleSide})),
}

// All copies of one part.
export class Copies {
  // `dress`: materials by name that are used in place of the ones here.
  constructor(scene, part, n, dress = {}) {
    this.n = 0
    this.most = n
    this.all = []
    part.traverse(m => {
      if (!m.isMesh) return
      const own = dress[m.material.name] || LIT[m.material.name], o = new T3.InstancedMesh(m.geometry.clone(), own || MATERIAL[m.material.name], n)
      o.castShadow = o.receiveShadow = true
      o.frustumCulled = false
      o.count = 0
      if (own) { o.setColorAt(0, new T3.Color('#fff')); o.light = new T3.InstancedBufferAttribute(new Float32Array(n), 1); o.geometry.setAttribute('light', o.light) }
      scene.add(o)
      this.all.push(o)
    })
  }
  put(m, colour, light = 0) {
    if (this.n >= this.most) return
    for (const o of this.all) { o.setMatrixAt(this.n, m); if (o.light) { o.setColorAt(this.n, colour); o.light.array[this.n] = light } }
    this.n++
  }
  // The same from the 3 sides of the part and its place, without a matrix.
  raw(ax, ay, az, bx, by, bz, cx, cy, cz, x, y, z, r, g, b, light) {
    if (this.n >= this.most) return
    const i = this.n * 16, j = this.n * 3
    for (const o of this.all) {
      const a = o.instanceMatrix.array
      a[i] = ax; a[i + 1] = ay; a[i + 2] = az; a[i + 3] = 0; a[i + 4] = bx; a[i + 5] = by; a[i + 6] = bz; a[i + 7] = 0
      a[i + 8] = cx; a[i + 9] = cy; a[i + 10] = cz; a[i + 11] = 0; a[i + 12] = x; a[i + 13] = y; a[i + 14] = z; a[i + 15] = 1
      if (o.light) { const q = o.instanceColor.array; q[j] = r; q[j + 1] = g; q[j + 2] = b; o.light.array[this.n] = light }
    }
    this.n++
  }
  done() {
    for (const o of this.all) { o.count = this.n; o.instanceMatrix.needsUpdate = true; if (o.light) o.instanceColor.needsUpdate = o.light.needsUpdate = true }
    this.n = 0
  }
}

// A round bar whose points, width and colour are given again for each frame.
export class Bar {
  constructor(scene, points, sides) {
    this.points = points
    this.sides = sides
    const n = points * (sides + 1), g = this.g = new T3.BufferGeometry(), index = []
    for (const k of ['position', 'normal', 'color']) g.setAttribute(k, new T3.BufferAttribute(new Float32Array(n * 3), 3))
    for (let i = 0; i < points - 1; i++) for (let j = 0; j < sides; j++) { const a = i * (sides + 1) + j, b = a + sides + 1; index.push(a, a + 1, b, a + 1, b + 1, b) }
    g.setIndex(index)
    const m = new T3.MeshStandardMaterial({color: '#fff', roughness: .35, metalness: .2, vertexColors: true, side: T3.DoubleSide})
    m.onBeforeCompile = s => { s.fragmentShader = s.fragmentShader.replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += max(vec3(0.), vColor.rgb - .25) * .9;') }
    this.o = new T3.Mesh(g, m)
    this.o.frustumCulled = false
    this.o.castShadow = true
    scene.add(this.o)
  }
  // `P`: points, `wide(i)`: radius, `dye(i, c)`: sets c.
  set(P, wide, dye) {
    const p = this.g.attributes.position.array, n = this.g.attributes.normal.array, q = this.g.attributes.color.array, c = this.c ||= new T3.Color(), d = this.d ||= V(), a = this.a ||= V(), b = this.b ||= V()
    let k = 0
    for (let i = 0; i < this.points; i++) {
      d.subVectors(P[Math.min(this.points - 1, i + 1)], P[Math.max(0, i - 1)]).normalize()
      a.set(0, 0, 1).cross(d).normalize()
      b.crossVectors(d, a)
      const r = wide(i)
      dye(i, c)
      for (let j = 0; j <= this.sides; j++, k += 3) {
        const x = Math.cos(j / this.sides * TAU), y = Math.sin(j / this.sides * TAU)
        n[k] = a.x * x + b.x * y; n[k + 1] = a.y * x + b.y * y; n[k + 2] = a.z * x + b.z * y
        p[k] = P[i].x + n[k] * r; p[k + 1] = P[i].y + n[k + 1] * r; p[k + 2] = P[i].z + n[k + 2] * r
        q[k] = c.r; q[k + 1] = c.g; q[k + 2] = c.b
      }
    }
    for (const x of ['position', 'normal', 'color']) this.g.attributes[x].needsUpdate = true
  }
}

// ---- how a body grows --------------------------------------------------------------------------

const KINDS = ['rings', 'fan', 'drum', 'burr']
// How high tone, harmonics, pulses and noise usually are at a start whose sound is of
// that kind, measured in the 8 recordings.
const USUAL = [.12, .75, .19, .3]
// Where a part's own sockets are: the way out from its middle, and how far. A fan's are
// at the ends of its blades, so they go with it as it opens.
const SOCKETS = {rings: 3, fan: 3, drum: 3, burr: 3, wings: 2, lamp: 0}

function grow(D, s, most) {
  const parts = [], branches = []
  let last = null
  for (const [t, p, place, tonal] of s.hits) {
    const f = Math.min(D.T - 1, Math.floor(t * D.fps) + 1), band = Math.min(BANDS - 1, Math.floor(place * BANDS))
    const v = ['tone', 'stack', 'pulses', 'noise'].map((k, i) => s[k][f] / 255 / USUAL[i])
    v[0] += tonal * .9
    // A slide: the pitch is another one than at the start before, but not far away.
    const slide = last && t - last.t < .35 && Math.abs(place - last.place) > .03 && Math.abs(place - last.place) < .1
    const kind = slide ? 'wings' : KINDS[v.indexOf(Math.max(...v))]
    last = {t, place}
    const live = branches.filter(b => t - b.last < REST_S), here = live.filter(b => b.band === band)
    let b = here.find(b => t - b.last < .6) || here.find(b => b.kind === kind)
    if (!b && here.length < PORTS - 1) {
      const taken = here.map(b => b.port), want = ['rings', 'fan', 'drum', 'burr', 'wings'].indexOf(kind)
      const port = [0, 1, 4, 2, 3].map(q => (want + q) % PORTS).find(q => !taken.includes(q))
      branches.push(b = {band, kind, port, parts: [], hits: [], last: t, at: t})
    }
    b ||= here.reduce((x, y) => y.last > x.last ? y : x)
    b.last = t
    b.hits.push([t, p])
    if (b.parts.length >= IN_BRANCH || parts.filter(q => t - q.branch.last < REST_S).length >= most) continue
    // The first free socket, those near the stem first.
    let parent = null, socket = 0
    if (b.parts.length) {
      const free = b.parts.filter(q => q.deep < DEEP && q.children.length < SOCKETS[q.kind]).sort((x, y) => x.deep - y.deep || x.born - y.born)[0]
      if (!free) continue
      parent = free
      socket = free.children.length
    }
    const q = {kind, branch: b, parent, socket, deep: parent ? parent.deep + 1 : 0, born: t, children: [], turned: 0}
    parent?.children.push(q)
    b.parts.push(q)
    parts.push(q)
  }
  return branches
}

// ---- the scene -----------------------------------------------------------------------------------

export class Bodies {
  // `loom`: has the renderer, the camera and the drag. `hall`: has the vat.
  constructor(loom) {
    this.loom = loom
    this.scene = new T3.Scene()
    this.scene.fog = new T3.Fog('#0e0f15', 20, 60)
    this.scene.environment = loom.scene.environment
    this.scene.environmentIntensity = .55
    const sun = new T3.DirectionalLight('#ffeedd', 2)
    sun.position.set(-7, 14, 12)
    sun.castShadow = true
    sun.shadow.mapSize.set(4096, 4096)
    Object.assign(sun.shadow.camera, {left: -13, right: 13, top: 11, bottom: -11, near: 1, far: 40})
    sun.shadow.bias = -.0004
    sun.shadow.normalBias = .015
    const back = new T3.DirectionalLight('#9db8ff', 1.3)
    back.position.set(6, 5, -12)
    this.scene.add(sun, sun.target, back)
    this.water = new Water(this.scene)
    this.lights = Array.from({length: 4}, () => { const l = new T3.PointLight('#fff', 0, 13, 1.5); this.scene.add(l); return l })
    this.forms = new Forms(this.scene, true)
    this.mine = []
    this.ready = new T3.GLTFLoader().loadAsync('bodies.glb').then(g => {
      const n = {collar: 40, arm: MOST * 2, blade: 900, hub: MOST, bowl: MOST, ring0: MOST, ring1: MOST, ring2: MOST, burr: MOST, needle: 3200, wing: MOST * 2, lamp: MOST, glow: MOST + 80}
      this.kit = Object.fromEntries(g.scene.children.map(o => [o.name, new Copies(this.scene, o, n[o.name])]))
      const skins = new T3.Group(), m = new T3.Mesh(new T3.SphereGeometry(1, 28, 8, 0, TAU, 0, Math.PI / 2), new T3.MeshStandardMaterial({name: 'petal'}))
      m.geometry.setAttribute('color', new T3.BufferAttribute(new Float32Array(m.geometry.attributes.position.count * 3).fill(1), 3))
      skins.add(m)
      this.kit.skin = new Copies(this.scene, skins, MOST)
    })
  }

  async open(D, dyes) {
    await Promise.all([this.ready, this.loom.hall.ready])
    this.mine.forEach(o => o.removeFromParent())
    this.mine = []
    this.D = null
    const N = D.sources.length, gap = N < 2 ? 0 : Math.min(5.6, 19.5 / (N - 1)), fit = clamp(gap ? gap / 4.7 : 1.12, .68, 1.12), S = D.bands[0].length
    this.fit = fit
    // Those at the sides are nearer, and every other one stands back, for room.
    this.all = D.sources.map((s, k) => {
      const u = k - (N - 1) / 2, x = u * gap, z = -.9 + (N > 3 ? (k % 2 ? -2.3 : 1.3) : 0) + Math.abs(u) * .25
      const o = new T3.Group()
      o.position.set(x, WATER - .22 * fit, z)
      o.scale.setScalar(1.25 * fit)
      this.scene.add(o)
      this.mine.push(o)
      this.loom.hall.part('vat', o)
      const m = new T3.MeshPhysicalMaterial({color: dyes[k].clone().multiplyScalar(.55), roughness: .15, clearcoat: .4, envMapIntensity: .35, emissive: dyes[k].clone(), emissiveIntensity: .1}), dye = skin(m)
      dye.scale.set(.6, .6, .6)
      dye.position.y = .8
      o.add(dye)
      const tag = this.loom.tag(s.name, false, dyes[k])
      tag.classList.add('body')
      // How loud each band is, at 100 a second.
      const loud = Array.from({length: BANDS}, (_, b) => {
        const q = new Float32Array(S), lo = Math.floor(b / BANDS * ROWS), hi = Math.floor((b + 1) / BANDS * ROWS)
        const top = new Float32Array(D.T)
        for (let t = 0; t < D.T; t++) for (let r = lo; r < hi; r++) top[t] = Math.max(top[t], s.mine[r * D.T + t] / 255)
        for (let i = 0; i < S; i++) { const t = Math.min(D.T - 1, Math.floor(i / RATE * D.fps)); q[i] = Math.max(top[t], top[Math.min(D.T - 1, t + 1)]) * s.quick[i] }
        return hold(q, .16)
      })
      // How far each start leans the stem: by the step from the pitch before.
      let place = .5, before = null
      const leans = s.hits.map(([t, p, y]) => { const step = before === null ? 0 : y - before; before = y; place = lerp(place, y, .25); return [t, p, clamp((y - place) * 3.2 + step * 2.2, -1, 1) || .3 * p, y] })
      const turn = new Float32Array(S), quick = hold(s.quick, .2)
      for (let i = 1; i < S; i++) turn[i] = turn[i - 1] + (.05 + .55 * quick[i]) * (s.here[Math.min(D.T - 1, Math.floor(i / RATE * D.fps))] / 255) / RATE
      const spin = loud.map(q => { const a = new Float32Array(S); for (let i = 1; i < S; i++) a[i] = a[i - 1] + q[i] * 6 / RATE; return a })
      // Low bands are darker and to one side of the source's colour, high ones lighter
      // and to the other.
      const dyes5 = Array.from({length: BANDS}, (_, i) => dyes[k].clone().offsetHSL((i - 2) * .035, .05, (i - 2) * .045))
      return {s, k, o, dye, m, tag, dyes: dyes5, loud, leans, turn, quick, spin, size: 1.25 * fit, dyeAt: V(x, WATER - .22 * fit + 1 * fit, z), branches: grow(D, s, Math.floor(MOST * .8 / N)), stem: Array.from({length: STEM}, () => V()), bar: this.bar(STEM, 9)}
    })
    this.cords = this.all.slice(1).map((_, i) => ({a: this.all[i], b: this.all[i + 1], bar: this.bar(LINKS, 5), P: Array.from({length: LINKS}, () => V())}))
    await this.forms.open(D, this.all.map(b => ({top: b.dyeAt})), dyes, fit)
    this.way = this.frame(D)
    this.dyes = dyes
    this.starts = this.all.flatMap(b => b.s.hits.map(e => [e[0], e[1], e[2], e[3], b.k])).sort((a, b) => a[0] - b[0])
    this.D = D
  }

  bar(points, sides) { const b = new Bar(this.scene, points, sides); this.mine.push(b.o); return b }

  // What the view has in it: the sources that are there, from the left one to the right
  // one, or the one that stands out alone. For 2.5 s at least, on a slow spring, but a
  // source that comes in outside the view is let in at once.
  frame(D) {
    const S = this.all[0]?.quick.length || 1, dt = 1 / RATE, out = 3.9 * this.fit, X = this.all.map(b => b.dyeAt.x), whole = [Math.min(...X, 0) - out, Math.max(...X, 0) + out]
    const now = [...whole], speed = [0, 0], way = [new Float32Array(S), new Float32Array(S)], heat = X.map(() => 0), there = X.map(() => 0)
    let to = whole, set = -9
    for (let i = 0; i < S; i++) {
      const s = i / RATE, t = Math.min(D.T - 1, Math.floor(s * D.fps))
      this.all.forEach((b, k) => { const h = b.s.here[t] / 255; there[k] += (h - there[k]) * dt / (h > there[k] ? .12 : 1.5); heat[k] += (b.s.stand[t] / 255 * h - heat[k]) * dt / .5 })
      const missed = X.some((x, k) => there[k] > .35 && heat[k] > .1 && (x - out < to[0] - .01 || x + out > to[1] + .01))
      if (s - set > 2.5 || missed && s - set > .5) {
        const order = heat.map((h, k) => [h, k]).sort((a, b) => b[0] - a[0]), alone = order[0] && order[0][0] > .15 && order[0][0] > .1 + .6 * (order[1]?.[0] || 0)
        const x = alone && !missed ? [X[order[0][1]]] : X.filter((_, k) => there[k] > .35)
        const next = x.length ? [Math.min(...x) - out, Math.max(...x) + out] : whole
        if (next[0] !== to[0] || next[1] !== to[1]) { to = next; set = s }
      }
      // It widens in about 0.6 s, and closes in slowly.
      for (const k of [0, 1]) { const wider = k ? to[1] > now[1] + .02 : to[0] < now[0] - .02; speed[k] += ((to[k] - now[k]) * (wider ? 22 : 3.2) - speed[k] * (wider ? 9.4 : 3.6)) * dt; now[k] += speed[k] * dt; way[k][i] = now[k] }
    }
    return {way, whole}
  }

  // The stem's points now. A bend is at its foot at once and goes up it in 0.2 s.
  bend(b, s, here) {
    const others = []
    for (const q of this.all) if (q !== b) {
      const d = Math.hypot(q.dyeAt.x - b.dyeAt.x, q.dyeAt.z - b.dyeAt.z), late = d / 3.4
      since(q.s.hits, s - late, 1.6, (age, e) => others.push([age, e[1] / (1 + .16 * d), Math.sign(b.dyeAt.x - q.dyeAt.x)]))
    }
    const tall = TALL * this.fit * (.35 + .65 * here)
    let x = 0, y = 0, z = 0
    for (let i = 0; i < STEM; i++) {
      const u = i / (STEM - 1), t = s - u * .2
      let lean = 0, front = 0
      // It stays leaning at the last start's pitch, and swings about that. In the first
      // 20 ms or so of a start it still has some of the lean from the one before.
      let n = 0, rest = 0
      since(b.leans, t, 5, (age, e, i) => {
        if (n < 2) { const held = e[2] * .55 * Math.exp(-age * .7); lean += n ? held * rest : held * (1 - (rest = Math.exp(-age / .02))) }
        n++
        lean += e[2] * .4 * swing(age, .9, .55)
        front += .3 * e[1] * swing(age, 1.3, .4) * (i % 2 ? 1 : -1)
      })
      for (const [age, p, side] of others) lean += side * .16 * p * Math.sin(age * 7 - u) * Math.exp(-age * 2)
      // It leans over more towards the top.
      const a = clamp(lean, -1.15, 1.15) * (.3 + .7 * u), f = clamp(front, -.6, .6) * (.2 + .8 * u), step = tall / (STEM - 1)
      if (i) { x += Math.sin(a) * step; z += Math.sin(f) * step; y += Math.cos(a) * Math.cos(f) * step }
      b.stem[i].set(b.dyeAt.x + x, b.dyeAt.y + y, b.dyeAt.z + z)
    }
  }

  // The frame of a collar: y along the stem.
  collar(b, u, s) {
    const i = Math.min(STEM - 2, Math.floor(u * (STEM - 1))), f = u * (STEM - 1) - i, p = this.p1 ||= V(), d = this.p2 ||= V(), q = this.q1 ||= new T3.Quaternion()
    p.lerpVectors(b.stem[i], b.stem[i + 1], f)
    d.subVectors(b.stem[i + 1], b.stem[i]).normalize()
    q.setFromUnitVectors(this.up ||= V(0, 1, 0), d)
    return turnY(fresh().compose(p, q, this.one ||= V(1, 1, 1)), at(b.turn, s))
  }

  part(b, q, m, s, small) {
    const age = s - q.born
    if (age < 0) return
    const K = this.kit, branch = q.branch, late = q.deep * STEP_S, t = s - late, dye = b.dyes[branch.band], c = this.c1 ||= new T3.Color()
    // In at once, a little too far, and still after half a second. Out in a second.
    const gone = clamp((s - branch.last - REST_S) / 1), into = 1 - .28 * Math.exp(-age * 7) * Math.cos(age * 30)
    let hit = 0, sway = 0
    since(branch.hits, t, 1.8, (a, e, i) => { hit += e[1] * Math.exp(-a * 7); sway += e[1] * swing(a, 2.1, .4) * (i % 2 ? 1 : -1) })
    hit = Math.min(1.3, hit)
    const loud = at(b.loud[branch.band], Math.max(0, t)), k = small * into * (1 - gone) * (1 + .2 * hit)
    if (k < .02) return
    // The joint gives: its ball turns in the socket.
    let j = turnX(turnZ(m, .26 * clamp(sway, -1.4, 1.4)), .3 * hit)
    j = size(j, k)
    K.arm.put(j, dye)
    const head = move(j, 0, .58, 0), light = .04 + .9 * loud * loud + .9 * hit, outs = []
    c.copy(dye)
    if (q.kind === 'fan') {
      const open = .22 + 2.5 * Math.min(1, loud + .5 * hit), n = 9
      K.hub.put(head, dye)
      for (let i = 0; i < n; i++) {
        const a = (i / (n - 1) - .5) * open, x = move(turnZ(head, -a), 0, 0, (i - n / 2) * .012)
        K.blade.put(size(x, 1.25), c.copy(dye).lerp(this.white ||= new T3.Color('#fff'), .12 * (i % 2)), light * .8)
      }
      for (const a of [0, -.5, .5]) outs.push(turnZ(move(turnZ(head, -a * open), 0, 1.3, .09), a * .5))
    } else if (q.kind === 'rings') {
      const a = at(b.spin[branch.band], Math.max(0, t)) + 1.1 * hit, mid = move(head, 0, .66, 0)
      let r = turnX(turnY(mid, a * .4), Math.PI / 2)
      K.ring0.put(r, c, light)
      r = turnX(r, a)
      K.ring1.put(r, c, light * 1.2)
      r = turnX(turnY(r, Math.PI / 2), a * 1.3)
      K.ring2.put(r, c, light * 1.5)
      for (const w of [0, -1.2, 1.2]) outs.push(move(turnZ(mid, w), 0, .66, 0))
    } else if (q.kind === 'drum') {
      const x = size(head, 1.25, 1.25 * (1 - .18 * hit), 1.25)
      K.bowl.put(x, c, light * .5)
      // The skin stands out a little, and goes in at the hit.
      K.skin.put(size(move(x, 0, .415, 0), .485, (.07 - .3 * Math.min(1, hit)) || .001, .485), this.hide ||= new T3.Color('#f0dfbd'), .05 + .8 * hit)
      for (const w of [0, 1, 2]) outs.push(turnZ(move(turnY(head, w / 3 * TAU + .5), .66, .5, 0), -.75))
    } else if (q.kind === 'burr') {
      const mid = move(head, 0, .32, 0), n = 26
      K.burr.put(size(mid, 1 + .35 * hit), c, light)
      for (let i = 0; i < n; i++) {
        const y = 1 - 2 * (i + .5) / n, w = this.forms.waves[(i * 17 + q.deep * 31) % this.forms.waves.length] || 0, long = .3 + .45 * loud + .5 * hit * (.4 + .6 * Math.abs(w)) + .5 * loud * w
        K.needle.put(size(turnZ(turnY(mid, i * 2.39996), -Math.acos(y)), 1, Math.max(.22, long), 1), c, light * 1.4)
      }
      for (const w of [0, -1.25, 1.25]) outs.push(move(turnZ(mid, w), 0, .42, 0))
    } else if (q.kind === 'wings') {
      const flap = .25 - 1.05 * hit + .35 * Math.sin(age * 9) * Math.exp(-age * 1.5), mid = move(head, 0, .06, 0)
      K.hub.put(size(mid, .8), dye)
      for (const side of [1, -1]) {
        const x = turnZ(side > 0 ? mid : turnY(mid, Math.PI), -flap + .35)
        K.wing.put(size(x, 1.25), c, light * .8)
        outs.push(turnZ(move(x, 1.3, .32, 0), -1.1))
      }
    }
    // The sockets with nothing in them yet: the first has the branch's lamp.
    q.children.forEach((e, i) => this.part(b, e, outs[i], s, SMALLER))
    if (q.children.filter(e => e.born <= s).length === 0) {
      const x = size(outs[0], .85)
      K.lamp.put(x, dye)
      K.glow.put(size(x, 1 + .25 * hit), c.copy(dye), .25 + 3.4 * loud * loud + 1.6 * hit)
    }
  }

  draw(s) {
    const D = this.D, L = this.loom
    if (!D) return
    const cam = L.camera, half = Math.tan(cam.fov / 2 * Math.PI / 180), [x0, x1] = L.follow ? this.way.way.map(q => at(q, s)) : this.way.whole
    // As near as the height of a body and the width of those in view let it be.
    const x = (x0 + x1) / 2, high = TALL * this.fit + 3.7, wide = Math.max(high / 2 / half, (x1 - x0) / 2 / (half * cam.aspect)) + 1.6
    const d = wide * L.zoom(), turn = L.turn - x * .02, lift = L.lift * .62, mid = WATER + high / 2 - .85
    cam.position.set(x + Math.sin(turn) * Math.cos(lift) * d, mid + Math.sin(lift) * d, Math.cos(turn) * Math.cos(lift) * d)
    cam.lookAt(x, mid, 0)
    cam.updateMatrixWorld()
    this.scene.fog.near = wide + 7
    this.scene.fog.far = wide + 38
    this.water.mesh.material.uniforms.fog.value.set(wide + 6, wide + 36, 0, 0)
    const t = Math.min(D.T - 1, Math.floor(s * D.fps)), c = this.c2 ||= new T3.Color()

    for (const b of this.all) {
      const here = b.s.here[t] / 255, dye = this.dyes[b.k], quick = at(b.quick, s)
      this.bend(b, s, here)
      // Dye goes up the stem at each sound.
      b.bar.set(b.stem, i => (.055 + .07 * at(b.quick, Math.max(0, s - i * .018))) * this.fit * (1.2 - .5 * i / STEM), (i, c) => c.copy(dye).multiplyScalar(.14 + .75 * at(b.quick, Math.max(0, s - i * .018)) ** 2))
      const alive = b.branches.filter(q => q.at <= s && s < q.last + REST_S + 1)
      for (let k = 0; k < BANDS; k++) {
        const m = this.collar(b, (k + .75) / BANDS * .96, s)
        this.kit.collar.put(size(m, this.fit * (1 + .25 * at(b.loud[k], s))), dye)
        for (const q of alive) if (q.band === k) this.part(b, q.parts[0], turnZ(move(turnY(m, (q.port + k * .5) / PORTS * TAU), .3 * this.fit, 0, 0), -1.02), s, this.fit * 1.06)
      }
      let flash = 0, dent = 0, i = 0
      const rings = b.dye.own.rings.value
      rings.forEach(r => r.set(0, 0, 0, 0))
      since(b.s.hits, s, 1.7, (age, e) => { flash += e[1] * Math.exp(-age * 9); dent += .2 * e[1] * Math.exp(-age * 11); if (i < 3) rings[i++].set(age * 1.7, .1 * e[1] * Math.exp(-age * 2.4), 0, 0) })
      b.dye.own.dent.value = Math.min(.3, dent)
      b.m.emissiveIntensity = .06 + .18 * here + 1.3 * Math.min(1, flash)
      const l = this.lights[b.k]
      if (l) { l.position.copy(b.stem[STEM >> 1]); l.position.z += 1.6; l.color.copy(dye); l.intensity = 2 * here + 46 * quick * quick }
    }
    for (let k = this.all.length; k < 4; k++) this.lights[k].intensity = 0
    this.forms.draw(s, since, this.all)

    // The cords hang between the tops, and carry each side's hits to the other.
    for (const {a, b, bar, P} of this.cords) {
      const A = a.stem[STEM - 2], B = b.stem[STEM - 2], shake = [0, 0, 0]
      for (const [q, side] of [[a, 1], [b, -1]]) since(q.s.hits, s, 2, (age, e) => shake.forEach((_, n) => shake[n] += e[1] * [.34, .2 * side, .12][n] * swing(age, 1.1 * (n + 1), .5)))
      P.forEach((p, i) => { const u = i / (LINKS - 1); p.lerpVectors(A, B, u); p.y += -1.5 * this.fit * 4 * u * (1 - u) + shake.reduce((x, v, n) => x + v * Math.sin(Math.PI * (n + 1) * u), 0) })
      const seen = i => { const u = i / (LINKS - 1); return [at(a.quick, Math.max(0, s - u * .3)), at(b.quick, Math.max(0, s - (1 - u) * .3))] }
      bar.set(P, () => .022 * this.fit + .008, (i, c) => { const [x, y] = seen(i), u = i / (LINKS - 1); c.setRGB(.13, .11, .09).lerp(this.dyes[a.k], x * x * (1 - u * .4)).lerp(this.dyes[b.k], y * y * (.6 + .4 * u)) })
      for (let i = 2; i < LINKS - 2; i += 3) { const [x, y] = seen(i); this.kit.glow.put(size(move(fresh().identity(), P[i].x, P[i].y + .2 * this.fit, P[i].z), .55 * this.fit, -.7 * this.fit, .55 * this.fit), c.copy(x > y ? this.dyes[a.k] : this.dyes[b.k]), .08 + 2.2 * Math.max(x, y) ** 2) }
    }
    for (const k in this.kit) this.kit[k].done()

    let r = 0
    const W = this.water
    since(this.starts, s, 4, (age, e) => {
      if (r >= W.rings.length) return
      const b = this.all[e[4]]
      W.rings[r].set(b.dyeAt.x, b.dyeAt.z, age + .22 * this.fit, e[1] * 1.5)
      W.tones[r] = clamp(e[3] * 1.6)
      W.dyes[r++].copy(this.dyes[b.k])
    })
    for (; r < W.rings.length; r++) W.rings[r].w = 0
    nameUnder(this.all, L, D, s, 1.1)
    W.mirror(L.r, this.scene, cam)
    L.r.shadowMap.needsUpdate = true
    L.r.render(this.scene, cam)
  }
}
