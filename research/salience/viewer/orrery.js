// A sketch: an orrery driven by the features and sources of a recording. Its parts
// are modelled by ../model_orrery.py.
//
// - Each source (a species, people, music ...) has an arm with a body on it. The
//   body stays while the source is there, also in its pauses. When the source has
//   left, the arm slides together and sinks, and the body is small.
// - Each hit of the source pushes its arm round and up. A steady rhythm makes a
//   steady turn, and a source that is quiet coasts to a stop.
// - The arm is long for low sounds and short for high ones.
// - A body has 75 blades. Each blade is the source's own spectrum in one 25th of a
//   second, low frequencies at the bottom. It comes out at the front and is carried
//   round the body for 3 s.
// - The toothed bands of a body turn one tooth with each of its hits. The hoops
//   round it are its harmonics, and its blades are dull where its sound is noise.
// - What hangs under a body swings by the body's movement.
// - The frame leans with every push, so a strong hit moves the other arms too.
// - A moon is a feature from the top of the list. It circles once in 4 times the
//   time that the feature usually lasts, and is as large as the feature is now.
// - The lamp is the loudness. The comb round the foot is the whole spectrum, each
//   tooth one of 96 frequencies. The large wheel turns by one tooth for each beat
//   of music, or each hit of the loudest source, and turns the two others.
//
// The movement is worked out for the whole recording when it is opened, so a
// moment always has the same picture.
import * as T3 from './vendor/three-0.188.min.js'

const TAU = Math.PI * 2, RATE = 100, ROWS = 96, MOONS = 8, NAMED = 5
const BLADES = 75, UP = 72
const LOW = 100, HIGH = 15000, FLOOR = -2.62, FOOT = -2
const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x)), lerp = (a, b, t) => a + (b - a) * t

// The app's colours of frequencies: the resistor colours of the first digit in
// kHz (or in 100 Hz below 1 kHz), with black and brown light enough to see.
const DIGIT = ['#5a5a62', '#a65a2a', '#f0342c', '#ff9f1c', '#ffe03a', '#2fb457', '#3d6bff', '#a44bf0', '#9a9aa4', '#ffffff'].map(c => new T3.Color(c))
export function colourOf(hz) {
  const v = hz < 1000 ? hz / 100 : hz < 10000 ? hz / 1000 : hz / 10000
  const a = Math.floor(v), f = v - a
  return DIGIT[a % 10].clone().lerp(DIGIT[(a + 1) % 10], a + 1 > 9 ? 0 : clamp((f - .3) / .4))
}
const hzOf = p => LOW * (HIGH / LOW) ** p

// ---- materials ---------------------------------------------------------------

const metal = (color, roughness, o = {}) => new T3.MeshStandardMaterial({color, metalness: 1, roughness, vertexColors: true, ...o})
const MATERIAL = {
  brass: metal('#d9a653', .27),
  steel: metal('#b9bfca', .24),
  dark: metal('#30333c', .42),
  enamel: new T3.MeshPhysicalMaterial({color: '#0d1838', metalness: .1, roughness: .35, clearcoat: 1, clearcoatRoughness: .08, vertexColors: true}),
  flame: new T3.MeshStandardMaterial({color: '#fff', emissive: '#ffc678', emissiveIntensity: 1, roughness: .3, vertexColors: true}),
}
const tint = () => new T3.MeshPhysicalMaterial({color: '#fff', metalness: .15, roughness: .18, clearcoat: 1, clearcoatRoughness: .1, vertexColors: true})

// The room that the metal reflects: dark, with a few long lamps.
function room(r) {
  const s = new T3.Scene(), g = new T3.BoxGeometry()
  const add = (c, k, x, y, z, w, h, d) => { const m = new T3.Mesh(g, new T3.MeshBasicMaterial({color: new T3.Color(c).multiplyScalar(k), side: T3.BackSide})); m.position.set(x, y, z); m.scale.set(w, h, d); s.add(m); return m }
  add('#171b26', 1, 0, 0, 0, 30, 20, 30)
  const lamp = (...a) => { add(...a).material.side = 2 }
  lamp('#fff1dc', 22, 5, 9, 3, 7, .2, 1.6)
  lamp('#cfe0ff', 11, -11, 3, 5, .2, 9, 1.6)
  lamp('#ffd9ae', 8, 11, 1, -6, .2, 8, 1.2)
  lamp('#cfe0ff', 7, -3, 4, -13, 8, .7, .2)
  lamp('#ffffff', 5, 2, 2, 13, .8, 7, .2)
  const p = new T3.PMREMGenerator(r), t = p.fromScene(s, .025).texture
  p.dispose()
  return t
}

// The blades of a body as one shape. `spot`: blade, height 0 to 1, side -1 or 1,
// and 0 at the core or 1 at the edge. `face`: 0 for the two sides, 1 for the edge.
const BLADE = (() => {
  const spot = [], face = [], index = []
  for (let b = 0; b < BLADES; b++) for (const [f, a, c] of [[0, [-1, 0], [-1, 1]], [1, [-1, 1], [1, 1]], [0, [1, 1], [1, 0]]]) {
    const at = face.length
    for (let i = 0; i <= UP; i++) for (const q of [a, c]) { spot.push(b, i / UP, ...q); face.push(f) }
    for (let i = 0; i < UP; i++) { const k = at + 2 * i; index.push(k, k + 1, k + 2, k + 1, k + 3, k + 2) }
  }
  const g = new T3.BufferGeometry()
  g.setAttribute('spot', new T3.BufferAttribute(new Float32Array(spot), 4))
  g.setAttribute('face', new T3.BufferAttribute(new Float32Array(face), 1))
  g.setAttribute('position', new T3.BufferAttribute(new Float32Array(face.length * 3), 3))
  g.setAttribute('normal', new T3.BufferAttribute(new Float32Array(face.length * 3), 3))
  g.setIndex(index)
  return g
})()
const BLADE_HEAD = `
attribute vec4 spot; attribute float face;
uniform sampler2D mine; uniform float now, count, open;
varying float vLevel, vUp, vOut, vAge;
float bladeAge(){ float k = mod(floor(now) - spot.x, ${BLADES}.); return k + fract(now); }
float bladeSound(float y, float age){
  float t = floor(now) - floor(age);
  if (t < 0.) return 0.;
  // It comes out with a small overshoot, and goes back in at the end of its turn.
  float grow = 1. - exp(-age * .9) * cos(age * 1.1), sink = 1. - smoothstep(${BLADES - 14}., ${BLADES}., age);
  return texture2D(mine, vec2((t + .5) / count, y)).r * grow * sink;
}
float bladeEdge(float y, float s){ return .8 + .05 * open + .5 * open * s * s * (3. - 2. * s); }
vec3 bladeAt(float y, float r, float side, float a){
  float b = (y - .5) * 2.62;
  vec3 out_ = vec3(sin(a), 0., cos(a)), along = vec3(cos(a), 0., -sin(a));
  return (out_ * cos(b) + vec3(0., sin(b), 0.)) * r + along * side * .013 * (.45 + .55 * cos(b));
}`
const BLADE_PLACE = `
float age = bladeAge(), turnA = spot.x / ${BLADES}. * 6.2831853, sl = bladeSound(spot.y, age);
float edge = bladeEdge(spot.y, sl), rr = mix(.6, edge, spot.w);
float next = bladeEdge(spot.y + .014, bladeSound(spot.y + .014, age));
vec3 here = bladeAt(spot.y, rr, spot.z, turnA);
vec3 alongEdge = bladeAt(spot.y + .014, next, 0., turnA) - bladeAt(spot.y, edge, 0., turnA);
vec3 across = vec3(cos(turnA), 0., -sin(turnA));
vec3 objectNormal = face > .5 ? normalize(cross(alongEdge, across)) : across * spot.z;
if (face > .5 && dot(objectNormal, here) < 0.) objectNormal = -objectNormal;
vLevel = sl; vUp = spot.y; vOut = clamp((rr - .6) / .7, 0., 1.); vAge = age / ${BLADES}.;`
function bladeMaterial(tex, colours, count) {
  const m = new T3.MeshStandardMaterial({color: '#fff', metalness: .85, roughness: .3, side: 2})
  m.own = {mine: {value: tex}, colours: {value: colours}, now: {value: 0}, count: {value: count}, open: {value: 1}}
  m.onBeforeCompile = s => {
    Object.assign(s.uniforms, m.own)
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>' + BLADE_HEAD).replace('#include <beginnormal_vertex>', BLADE_PLACE).replace('#include <begin_vertex>', 'vec3 transformed = here;')
    s.fragmentShader = s.fragmentShader
      .replace('#include <common>', '#include <common>\nuniform sampler2D colours; varying float vLevel, vUp, vOut, vAge;')
      .replace('#include <color_fragment>', `
        vec3 own = texture2D(colours, vec2(vUp, .5)).rgb;
        float lit = smoothstep(.06, .62, vLevel);
        // Darker towards the core, where the blades are close together.
        diffuseColor.rgb = mix(vec3(.30, .31, .36), own, .1 + .8 * lit) * mix(.12, 1., smoothstep(.1, .75, vOut));`)
      .replace('#include <emissivemap_fragment>', `
        totalEmissiveRadiance += own * lit * lit * mix(.05, .85, smoothstep(.25, 1., vOut)) * (.35 + 1.1 * exp(-vAge * 7.));`)
  }
  return m
}

const SHAPE = [
  [/^(tone|flat|tonal|lines|pitch|strongest|centre|top|bottom)/, 'ring'], [/^(stack|note|say0|say3|say4|open|back)/, 'rings'],
  [/^(pulses|throb|repeat|period|beat|bar)/, 'gear'], [/^(noise|entropy|say1|echo)/, 'rough'],
  [/^(start|onset|strike|click|transients|say2|new)/, 'shard'], [/^rising/, 'up'], [/^falling/, 'down'],
]
const shapeOf = f => (SHAPE.find(([r]) => r.test(f.id)) || [0, 'ball'])[1]
// The source that a feature is about, where its model says so.
const ABOUT = [[/^(speech|say|open|back|tag[012]$|mark-talking)/, 4], [/^(note|strike|top|bottom|beat|bar|tag[34567]$|mark-music|region1$)/, 5], [/^(tag8$|region6|region7)/, 0], [/^(tag9$|tag10$|region0)/, 1], [/^(tag1[3456]$|region2|mark-(wind|water))/, 6], [/^(tag1[78]$|region5|mark-machines)/, 7]]

export class Orrery {
  constructor(box, features) {
    this.box = box
    this.features = features
    const r = this.r = new T3.WebGLRenderer({antialias: true})
    r.setPixelRatio(Math.min(2, devicePixelRatio))
    r.toneMapping = T3.ACESFilmicToneMapping
    r.shadowMap.enabled = true
    r.shadowMap.type = T3.PCFSoftShadowMap
    r.setClearColor('#0c0e14')
    box.append(r.domElement)
    this.scene = new T3.Scene()
    this.scene.fog = new T3.Fog('#0c0e14', 14, 30)
    this.scene.environment = room(r)
    this.scene.environmentIntensity = .75
    this.camera = new T3.PerspectiveCamera(30, 1, .1, 80)
    const sun = new T3.DirectionalLight('#fff0d8', 1.7)
    sun.position.set(4, 8, 4)
    sun.castShadow = true
    sun.shadow.mapSize.set(2048, 2048)
    Object.assign(sun.shadow.camera, {left: -5.5, right: 5.5, top: 5.5, bottom: -5.5, near: 1, far: 20})
    sun.shadow.bias = -.0006
    sun.shadow.normalBias = .02
    this.scene.add(sun)
    const ground = new T3.Mesh(new T3.CircleGeometry(40, 64).rotateX(-Math.PI / 2), new T3.MeshStandardMaterial({color: '#14161d', roughness: .62, metalness: .2}))
    ground.position.y = FLOOR
    ground.receiveShadow = true
    this.scene.add(ground)
    this.frame = new T3.Group()
    this.scene.add(this.frame)
    this.colours = [1, 10].reduce((o, slower) => {
      const a = new Uint8Array(ROWS * 4)
      for (let i = 0; i < ROWS; i++) { const c = colourOf(hzOf(i / (ROWS - 1)) * slower).convertLinearToSRGB(); a.set([c.r * 255, c.g * 255, c.b * 255, 255], i * 4) }
      const t = new T3.DataTexture(a, ROWS, 1)
      t.colorSpace = T3.SRGBColorSpace
      t.magFilter = t.minFilter = T3.LinearFilter
      t.needsUpdate = true
      o[slower] = t
      return o
    }, {})
    // The view turns with a drag.
    this.turn = .5
    this.lift = .3
    let from
    r.domElement.onpointerdown = e => { from = [e.clientX, e.clientY, this.turn, this.lift]; r.domElement.setPointerCapture(e.pointerId) }
    r.domElement.onpointermove = e => { if (from && e.buttons) { this.turn = from[2] - (e.clientX - from[0]) / 200; this.lift = clamp(from[3] + (e.clientY - from[1]) / 250, -.05, 1.3) } }
    new ResizeObserver(() => this.size()).observe(box)
    this.size()
    this.ready = new T3.GLTFLoader().loadAsync('orrery.glb').then(g => this.stand(g))
  }

  size() {
    const w = this.box.clientWidth || 1, h = this.box.clientHeight || 1
    this.r.setSize(w, h, false)
    this.camera.aspect = w / h
    this.camera.updateProjectionMatrix()
  }

  // A copy of a modelled part. `own`: the material for what is coloured by the sound.
  part(name, to, own) {
    const o = this.parts[name].clone(true)
    o.position.set(0, 0, 0)
    o.traverse(m => { if (m.isMesh) { const k = m.material.name; m.material = k === 'tint' ? own : MATERIAL[k]; m.castShadow = k !== 'flame'; m.receiveShadow = true } })
    to?.add(o)
    return o
  }

  stand(g) {
    this.parts = Object.fromEntries(g.scene.children.map(o => [o.name, o]))
    const base = this.part('base', this.scene)
    base.position.y = FOOT
    this.part('column', this.frame)
    const y = FOOT + .2
    this.wheels = [['wheel60', 60, 0, 0], ['wheel30', 30, .9, 0], ['wheel20', 20, .8, 2.3]].map(([name, teeth, r, way]) => {
      const o = this.part(name, this.scene)
      o.position.set(Math.cos(way) * r, y, -Math.sin(way) * r)
      return {o, teeth, way}
    })
    const lamp = this.part('lamp', this.frame)
    lamp.position.y = 1.8
    this.flame = this.part('flame', lamp)
    this.light = new T3.PointLight('#ffce8c', 10, 12, 1.7)
    this.light.position.y = .35
    lamp.add(this.light)
    // The comb: one tooth for each frequency, copies of two shapes.
    this.comb = []
    this.parts.tine.traverse(m => {
      if (!m.isMesh) return
      const own = m.material.name === 'tint'
      const c = new T3.InstancedMesh(m.geometry, own ? tint() : MATERIAL.steel, ROWS)
      c.castShadow = c.receiveShadow = true
      c.frustumCulled = false
      c.own = own
      this.scene.add(c)
      this.comb.push(c)
    })
  }

  async open(D, label) {
    await this.ready
    this.arms?.forEach(a => { a.pivot.removeFromParent(); a.drop.removeFromParent(); a.tex.dispose(); a.m.dispose() })
    this.moons?.forEach(m => { m.group.removeFromParent(); m.m.dispose() })
    this.box.querySelectorAll('.tag').forEach(e => e.remove())
    this.D = D
    this.arms = D.sources.map((s, k) => this.arm(s, k, D.sources.length))
    this.move()
    this.choose(label)
  }

  tag(text, small) {
    const e = document.createElement('div')
    e.className = small ? 'tag small' : 'tag'
    e.textContent = text
    this.box.append(e)
    return e
  }

  arm(s, k, n) {
    const D = this.D, pivot = new T3.Group(), tilt = new T3.Group(), body = new T3.Group()
    pivot.position.y = n > 1 ? lerp(1, -.95, k / (n - 1)) : .3
    this.part('hub', pivot)
    pivot.add(tilt)
    const tubes = [0, 1, 2].map(i => this.part(`tube${i}`, tilt)), weight = this.part('weight', tilt)
    this.part('yoke', body)
    this.part('axis', body)
    const hoops = [1.32, 1.4, 1.48].map(r => { const h = this.part('hoop', body); h.scale.set(r, r, r); return h })
    const bands = [-1, 1].map(q => { const o = this.part('ratchet', body); o.position.y = q * .8; o.scale.setScalar(.66); return o })
    const tex = new T3.DataTexture(s.mine, D.T, ROWS, T3.RedFormat, T3.UnsignedByteType)
    tex.magFilter = tex.minFilter = T3.LinearFilter
    tex.unpackAlignment = 1
    tex.needsUpdate = true
    const m = bladeMaterial(tex, this.colours[D.clip.slower], D.T), blades = new T3.Mesh(BLADE, m)
    blades.frustumCulled = false
    body.add(blades)
    tilt.add(body)
    this.frame.add(pivot)
    const own = tint(), drop = this.part('drop', null, own)
    this.frame.add(drop)
    return {s, k, pivot, tilt, tubes, weight, body, hoops, bands, blades, m, drop, own, tex, tag: this.tag(s.name)}
  }

  // The movement of the whole recording, RATE steps a second.
  move() {
    const D = this.D, fps = D.T / D.clip.seconds, S = Math.ceil(D.clip.seconds * RATE) + 1, dt = 1 / RATE
    const at = (a, i) => { const x = Math.min(D.T - 1.001, i / RATE * fps), j = Math.floor(x); return lerp(a[j], a[j + 1], x - j) / 255 }
    const A = this.arms
    A.forEach((a, k) => {
      for (const c of ['angle', 'up', 'out', 'big', 'push', 'tooth', 'dx', 'dz']) a[c] = new Float32Array(S)
      a.s.hits.forEach(([t, p]) => { const i = Math.round(t / fps * RATE); if (i < S) a.push[i] += p * (at(a.s.sure, i) > .15 ? 1 : 0) })
      const h = at(a.s.here, 0)
      // Arms start evenly round the shaft.
      a.now = {angle: k / A.length * TAU, w: 0, up: lerp(-.42, .05, h), vu: 0, out: lerp(1.75, this.reach(at(a.s.place, 0)), h), vo: 0, big: lerp(.15, .36, h), vb: 0, tooth: 0, teeth: 0}
    })
    this.leanX = new Float32Array(S)
    this.leanZ = new Float32Array(S)
    this.cog = new Float32Array(S)
    let x = 0, z = 0, vx = 0, vz = 0, cog = 0, cogTo = 0, last = -1
    const beat = this.features.findIndex(f => f.id === 'beat'), music = A.find(a => a.s.id === 5)
    for (let i = 0; i < S; i++) {
      let fx = 0, fz = 0
      for (const a of A) {
        const n = a.now, here = at(a.s.here, i), p = a.push[i] * (.35 + .65 * at(a.s.loud, i))
        n.w += p * 1.3
        n.w *= Math.exp(-1.1 * dt)
        n.angle += n.w * dt
        // A spring to where the arm rests: level while the source is there. The
        // frame's lean pulls at it too.
        const rest = lerp(-.42, .05, here), pull = vx * Math.cos(n.angle) - vz * Math.sin(n.angle)
        n.vu += ((rest - n.up) * 42 - n.vu * 4.2 - pull * 9) * dt + p * 1.35
        n.up += n.vu * dt
        const o = lerp(1.75, this.reach(at(a.s.place, i)), here)
        n.vo += ((o - n.out) * 55 - n.vo * 10) * dt
        n.out += n.vo * dt
        const b = lerp(.15, .32 + .16 * Math.sqrt(at(a.s.loud, i)), here)
        n.vb += ((b - n.big) * 160 - n.vb * 15) * dt
        n.big += n.vb * dt
        if (a.push[i]) n.teeth++
        n.tooth += (n.teeth - n.tooth) * (1 - Math.exp(-dt / .04))
        fx += p * Math.cos(n.angle)
        fz -= p * Math.sin(n.angle)
        a.angle[i] = n.angle
        a.up[i] = n.up
        a.big[i] = Math.max(.1, n.big)
        a.out[i] = Math.max(1.36 + 1.98 * a.big[i], n.out)
        a.tooth[i] = n.tooth
      }
      vx += (-x * 30 - vx * 2.4) * dt + fx * .13
      vz += (-z * 30 - vz * 2.4) * dt + fz * .13
      x += vx * dt
      z += vz * dt
      this.leanX[i] = x
      this.leanZ[i] = z
      const t = Math.min(D.T - 1, Math.floor(i / RATE * fps))
      if (t !== last && t > 0 && t < D.T - 1) {
        last = t
        const v = j => D.value[beat * D.T + j]
        if (music && music.s.here[t] > 127) { if (v(t) > .4 && v(t) >= v(t - 1) && v(t) > v(t + 1)) cogTo += 1 }
        else if (A.length) { const l = A.reduce((p, q) => at(q.s.stand, i) > at(p.s.stand, i) ? q : p); if (l.s.hits.some(h => h[0] === t)) cogTo += 1 }
      }
      cog += (cogTo - cog) * (1 - Math.exp(-dt / .05))
      this.cog[i] = cog
    }
    // What hangs under the bodies: a pendulum whose hook is moved.
    for (const a of A) {
      const X = i => (a.out[i] * Math.cos(a.up[i])) * Math.cos(a.angle[i]) + this.leanX[i], Z = i => -(a.out[i] * Math.cos(a.up[i])) * Math.sin(a.angle[i]) + this.leanZ[i]
      let p = 0, q = 0, vp = 0, vq = 0
      for (let i = 1; i < S - 1; i++) {
        const ax = (X(i + 1) - 2 * X(i) + X(i - 1)) / dt / dt, az = (Z(i + 1) - 2 * Z(i) + Z(i - 1)) / dt / dt
        vp += (-p * 46 - vp * 1.6 - clamp(ax, -60, 60) * .55) * dt
        vq += (-q * 46 - vq * 1.6 - clamp(az, -60, 60) * .55) * dt
        p = clamp(p + vp * dt, -1.1, 1.1)
        q = clamp(q + vq * dt, -1.1, 1.1)
        a.dx[i] = p
        a.dz[i] = q
      }
    }
  }

  reach(place) { return lerp(4.1, 2.25, clamp((place - .12) / .8)) }

  // Which features have a moon when, on which arm, and in which orbit.
  choose(label) {
    const D = this.D, T = D.T, F = this.features, use = new Map()
    D.tops.changed.forEach((top, q) => top.slice(0, MOONS).forEach(r => {
      if (!use.has(r.i)) use.set(r.i, new Float32Array(Math.ceil(T / 5) + 1))
      use.get(r.i)[q] = 1
    }))
    this.moons = []
    if (!this.arms.length) return
    for (const [i, on] of use) {
      const f = F[i], id = (ABOUT.find(([r]) => r.test(f.id)) || [])[1]
      const own = /^species/.test(f.id) ? this.arms.filter(a => a.s.name === D.name(i)) : id === undefined ? this.arms : this.arms.filter(a => a.s.id === id)
      if (!own.length) continue
      let arm = own.length === 1 ? own[0] : null
      // Otherwise the source with the most sound in the feature's band while it
      // is in the list.
      if (!arm) {
        const lo = f.band ? Math.round(Math.log(f.band[0] / LOW) / Math.log(HIGH / LOW) * 95) : 0, hi = f.band ? Math.round(Math.log(f.band[1] / LOW) / Math.log(HIGH / LOW) * 95) : 95
        const sum = own.map(a => { let s = 0; on.forEach((v, q) => { if (v) for (let r = lo; r <= hi; r += 3) s += a.s.mine[r * T + Math.min(T - 1, q * 5)] || 0 }); return s })
        arm = own[sum.indexOf(Math.max(...sum))]
      }
      const size = new Float32Array(T)
      for (let t = 0, v = 0; t < T; t++) {
        const much = on[Math.floor(t / 5)] * (.45 + .55 * (f.kind === 'value' ? .6 : D.here[i * T + t] / 255)) * Math.min(1, D.heat[i * T + t] * 1.6)
        v += (much - v) * (much > v ? .45 : .09)
        size[t] = v
      }
      const m = tint(), group = new T3.Group(), inner = this.part(`moon-${shapeOf(f)}`, group, m)
      // The bent wire that carries it, from the top of the body's axis.
      const wire = () => { const w = new T3.Mesh(WIRE, WIRE_METAL); w.castShadow = true; group.add(w); return w }
      this.scene.add(group)
      this.moons.push({i, f, arm, size, group, inner, m, bar: wire(), stem: wire(), hz: f.band ? Math.sqrt(f.band[0] * f.band[1]) : 0, slot: new Uint8Array(T), every: clamp((f.lasts || .5) * 4, 1.6, 12), tag: this.tag(label(i), true)})
    }
    // Each takes the innermost free orbit of its body when it appears.
    const held = new Map()
    for (let t = 0; t < T; t++) for (const m of this.moons) {
      if (m.size[t] < .05) held.delete(m)
      else if (!held.has(m)) {
        const taken = [...held].filter(([o]) => o.arm === m.arm).map(e => e[1])
        let k = 0
        while (taken.includes(k)) k++
        held.set(m, k)
      }
      m.slot[t] = held.get(m) ?? 0
    }
  }

  draw(s) {
    const D = this.D
    if (!D || !this.moons || D !== this.D) return
    const fps = D.T / D.clip.seconds, i = Math.min(this.cog.length - 1, Math.round(s * RATE)), t = Math.min(D.T - 1, Math.floor(s * fps))
    const cam = this.camera, half = Math.tan(cam.fov / 2 * Math.PI / 180), d = Math.max(2.95 / half, 4.5 / (half * cam.aspect))
    cam.position.set(Math.sin(this.turn) * Math.cos(this.lift) * d, Math.sin(this.lift) * d, Math.cos(this.turn) * Math.cos(this.lift) * d)
    cam.lookAt(0, -.05, 0)
    cam.updateMatrixWorld()
    this.frame.rotation.set(this.leanZ[i] * .5, 0, -this.leanX[i] * .5)
    this.frame.updateMatrixWorld()
    const loud = D.here[t] / 255
    MATERIAL.flame.emissiveIntensity = .5 + 4.5 * loud
    this.flame.scale.setScalar(.8 + .3 * loud)
    this.light.intensity = 1.5 + 13 * loud
    const turn = this.cog[i] / 60 * TAU
    this.wheels.forEach(({o, teeth, way}, k) => o.rotation.y = k ? way + Math.PI - TAU / teeth * (.5 - 60 * (way - turn) / TAU) : turn)
    this.drawComb(s * fps)
    const p = new T3.Vector3(), q = new T3.Vector3()
    for (const a of this.arms) {
      const u = a.m.own, big = a.big[i], here = a.s.here[t] / 255, k = c => a.s[c][t] / 255, out = a.out[i]
      a.pivot.rotation.y = a.angle[i]
      a.tilt.rotation.z = a.up[i]
      const slide = (out - 1.98 * big - 1.3) / 2
      a.tubes[1].position.x = slide
      a.tubes[2].position.x = 2 * slide
      a.weight.position.x = -.42 - .13 * out
      a.body.position.x = out
      a.body.scale.setScalar(big)
      // The newest blade faces the view, and is carried round from there.
      u.now.value = s * fps
      u.open.value = here
      a.blades.rotation.y = this.turn - a.angle[i] - (s * fps % BLADES) / BLADES * TAU
      a.m.roughness = .2 + .65 * k('noise')
      a.m.metalness = .55 + .4 * k('tone')
      a.hoops.forEach((r, j) => { const v = clamp(k('stack') * 4 - j) * here; r.visible = v > .02; r.scale.setScalar((1.32 + .08 * j) * (.8 + .2 * v)); r.rotation.set(a.up[Math.max(0, i - 6 * (j + 1))] * 2.2 + .5 * j, 0, .35 * (j - 1) + a.tooth[i] / 24 * TAU) })
      a.bands.forEach((r, j) => { r.rotation.y = (j ? -1 : 1) * a.tooth[i] / 24 * TAU; r.scale.setScalar(.6 + .16 * clamp(k('pulses') * 1.5)) })
      a.pivot.updateMatrixWorld()
      // The end of the body's axis, in the frame.
      a.drop.position.set(0, -1.96, 0).applyMatrix4(a.body.matrixWorld)
      this.frame.worldToLocal(a.drop.position)
      a.drop.rotation.set(-a.dz[i], 0, a.dx[i])
      a.drop.scale.setScalar(.35 + .75 * big)
      a.own.color.copy(colourOf(hzOf(a.s.place[t] / 255) * D.clip.slower))
      a.own.emissive.copy(a.own.color)
      a.own.emissiveIntensity = .7 * k('stand') * here
      this.put(a.tag, p.setFromMatrixPosition(a.body.matrixWorld), -big * 2 - .62, .45 + .55 * here)
    }
    const named = new Set((D.tops.changed[Math.floor(t / 5)] || []).slice(0, NAMED).map(r => r.i))
    for (const m of this.moons) {
      const v = m.size[t], a = m.arm, big = a.big[i]
      m.group.visible = v > .04
      if (!m.group.visible) { m.tag.style.opacity = 0; continue }
      const n = m.slot[t], r = big * 1.75 + .26 + .2 * n, top = big * 1.96 + .07 + .055 * n, y = big * (.9 - .45 * (n % 4))
      // Its wire turns a little later than the arm does.
      const w = s / m.every * TAU + n * 2.4 + a.angle[Math.max(0, i - 12)]
      m.group.position.setFromMatrixPosition(a.body.matrixWorld)
      m.group.rotation.y = w
      m.inner.position.set(r, y, 0)
      m.inner.scale.setScalar(.17 * v)
      m.inner.rotation.set(.35, w * 1.5, 0)
      m.bar.position.set(0, top, 0)
      m.bar.rotation.z = -Math.PI / 2
      m.bar.scale.set(1, r, 1)
      m.stem.position.set(r, y + .1 * v, 0)
      m.stem.scale.set(.8, Math.max(.01, top - y - .1 * v), .8)
      const hz = (m.hz || hzOf(a.s.place[t] / 255)) * D.clip.slower, c = D.change[m.i * D.T + t] / 127
      m.m.color.copy(colourOf(hz))
      m.m.emissive.copy(m.m.color)
      m.m.emissiveIntensity = .12 + 1.6 * Math.max(0, c)
      q.set(r * Math.cos(w), y, -r * Math.sin(w)).add(m.group.position)
      this.put(m.tag, q, -.27, named.has(m.i) ? clamp((v - .25) * 4) : 0)
    }
    this.r.render(this.scene, cam)
  }

  // A tooth springs up with its frequency and falls back.
  drawComb(x) {
    const D = this.D, o = this.tooth ||= new T3.Object3D(), c = this.toothColour ||= new T3.Color()
    o.rotation.order = 'YXZ'
    for (let r = 0; r < ROWS; r++) {
      let v = 0
      for (let k = 0; k < 8; k++) { const j = Math.floor(x) - k; if (j >= 0) v = Math.max(v, D.level[r * D.T + Math.min(D.T - 1, j)] / 255 * Math.exp(-(k + x % 1) * .28)) }
      // The lowest and the highest are apart, at the back.
      const a = (r + 1.5) / (ROWS + 2) * TAU
      o.position.set(Math.cos(a) * 1.43, FOOT + .075, -Math.sin(a) * 1.43)
      o.rotation.set(0, a, .75 * v * v)
      o.updateMatrix()
      for (const m of this.comb) {
        m.setMatrixAt(r, o.matrix)
        if (m.own) m.setColorAt(r, c.copy(colourOf(hzOf(r / (ROWS - 1)) * D.clip.slower)).multiplyScalar(.12 + 1.5 * v * v))
      }
    }
    for (const m of this.comb) { m.instanceMatrix.needsUpdate = true; if (m.own) m.instanceColor.needsUpdate = true }
  }

  put(tag, p, up, o) {
    const v = p.clone()
    v.y += up
    v.project(this.camera)
    tag.style.opacity = o
    tag.style.transform = `translate(${(v.x + 1) / 2 * this.box.clientWidth}px, ${(1 - v.y) / 2 * this.box.clientHeight}px) translate(-50%, -50%)`
  }
}
const WIRE = new T3.CylinderGeometry(.009, .009, 1, 8).translate(0, .5, 0), WIRE_METAL = new T3.MeshStandardMaterial({color: '#b9bfca', metalness: 1, roughness: .25})
