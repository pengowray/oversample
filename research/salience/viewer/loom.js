// A sketch: a loom that weaves a recording. Its parts are modelled by
// ../model_loom.py.
//
// - Across the loom is frequency, low at the left. Towards the viewer is time: the
//   edge of the cloth is now, and the cloth is 6 s long.
// - A source (a species, people, music ...) has a colour and a shuttle. Each hit
//   of the source throws the shuttle to the other side. In the source's pauses the
//   shuttle waits in its box, and when the source has left it is dull. The names
//   are on the lanterns of the hall (hall.js).
// - In the cloth, a source's thread lies on top where its sound is, for as long as
//   it is there. It stands up from the cloth only where the sound stands out.
//   Tone makes it shine, noise makes it dull, harmonics give a diagonal weave, and
//   a hit makes a thick thread.
// - The rest of the sound makes the ground of the cloth lighter.
// - Each warp thread is lifted by the sound at its frequency now, and shivers.
// - The batten beats the cloth on each beat of music, or on each hit of the
//   loudest source.
// - The spools are the features at the top of the list. A spool is as full as the
//   feature is high, and turns as the feature changes. Its thread goes to the
//   feature's frequency.
// - When a feature changes much, its spool drops a charm on the cloth, at the
//   frequency and the moment of the change.
//
// A hit moves things in the frame after it. What follows from that comes later.
// All movement is worked out for the whole recording when it is opened, so a
// moment always has the same picture.
import * as T3 from './vendor/three-0.188.min.js'

import {Hall, since} from './hall.js'

export const RATE = 100, ROWS = 96
const TAU = Math.PI * 2
const LOW = 100, HIGH = 15000
// As in model_loom.py.
const LENGTH = 4.6, ROLL = .34, HEDDLES = -2.9, BACK = -6.2, WIDTH = 8
const PICK_FRAMES = 2, PICKS = 75, STEP = LENGTH / PICKS, SHOWN_PICKS = 88
const SPOOLS = 9, THROW_S = .15, FOOT = -2.35, REST = -2.02
export const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x)), lerp = (a, b, t) => a + (b - a) * t

// Dyes, one for each source, as far apart as they get on a dark ground.
export const DYES = ['#e5553a', '#f0b83c', '#4a78e0', '#35b58c', '#e87fae', '#9a6be0', '#8fc7ea', '#b5c94a']
const LINEN = '#8d8474'
const xOf = hz => (Math.log(hz / LOW) / Math.log(HIGH / LOW) - .5) * WIDTH

// ---- materials ---------------------------------------------------------------

const metal = (color, roughness) => new T3.MeshStandardMaterial({color, metalness: 1, roughness, vertexColors: true})
// Wood with its grain along one axis of the part.
function wood(along) {
  const m = new T3.MeshPhysicalMaterial({color: '#fff', roughness: .42, metalness: 0, clearcoat: .35, clearcoatRoughness: .3, vertexColors: true})
  m.onBeforeCompile = s => {
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nvarying vec3 vWood;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvWood = position;')
    s.fragmentShader = s.fragmentShader.replace('#include <common>', `#include <common>
      varying vec3 vWood;
      float h3(vec3 p){ p = fract(p * .3183 + .1); p *= 17.; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
      float n3(vec3 x){ vec3 i = floor(x), f = fract(x); f = f * f * (3. - 2. * f);
        return mix(mix(mix(h3(i), h3(i + vec3(1,0,0)), f.x), mix(h3(i + vec3(0,1,0)), h3(i + vec3(1,1,0)), f.x), f.y), mix(mix(h3(i + vec3(0,0,1)), h3(i + vec3(1,0,1)), f.x), mix(h3(i + vec3(0,1,1)), h3(i + vec3(1,1,1)), f.x), f.y), f.z); }`)
      .replace('#include <color_fragment>', `#include <color_fragment>
        vec3 w = vWood.${along === 'x' ? 'xyz' : along === 'y' ? 'yxz' : 'zxy'};
        vec3 g = w * vec3(.55, 5., 5.);
        float rings = n3(g + n3(g * .7) * 1.4) * 7.; rings = abs(fract(rings) - .5) * 2.;
        float fine = n3(w * vec3(3., 90., 90.));
        diffuseColor.rgb *= mix(vec3(.105, .043, .02), vec3(.33, .155, .07), .25 + .5 * smoothstep(.1, .95, rings)) * (.72 + .5 * fine);`)
      .replace('#include <roughnessmap_fragment>', '#include <roughnessmap_fragment>\nroughnessFactor += .22 * (fine - .5);')
  }
  m.customProgramCacheKey = () => 'wood' + along
  return m
}
export const MATERIAL = {
  brass: metal('#d9a653', .27), steel: metal('#b9bfca', .24), dark: metal('#30333c', .42),
  yarn: new T3.MeshStandardMaterial({color: '#9b917e', roughness: .9, vertexColors: true}),
  'wood-x': wood('x'), 'wood-y': wood('y'), 'wood-z': wood('z'),
}
export const tint = () => new T3.MeshPhysicalMaterial({color: '#fff', metalness: .1, roughness: .2, clearcoat: 1, clearcoatRoughness: .1, vertexColors: true})
const yarn = () => new T3.MeshStandardMaterial({color: '#fff', metalness: 0, roughness: .75, vertexColors: true})

// The room that the metal and the varnish reflect: dark, with a few long lamps.
function room(r) {
  const s = new T3.Scene(), g = new T3.BoxGeometry()
  const add = (c, k, x, y, z, w, h, d, side = 2) => { const m = new T3.Mesh(g, new T3.MeshBasicMaterial({color: new T3.Color(c).multiplyScalar(k), side})); m.position.set(x, y, z); m.scale.set(w, h, d); s.add(m) }
  add('#1b1f2b', 1, 0, 0, 0, 30, 20, 30, T3.BackSide)
  add('#fff1dc', 22, 5, 9, 3, 7, .2, 1.6)
  add('#cfe0ff', 11, -11, 3, 5, .2, 9, 1.6)
  add('#ffd9ae', 8, 11, 1, -6, .2, 8, 1.2)
  add('#cfe0ff', 7, -3, 4, -13, 8, .7, .2)
  add('#ffffff', 5, 2, 2, 13, .8, 7, .2)
  const p = new T3.PMREMGenerator(r), t = p.fromScene(s, .025).texture
  p.dispose()
  return t
}

// ---- threads -------------------------------------------------------------------

// A tube of `n` pieces and `sides` sides: position.x from 0 to 1 along it, and yz
// on a circle.
function tube(n, sides) {
  const p = [], index = []
  for (let i = 0; i <= n; i++) for (let j = 0; j <= sides; j++) p.push(i / n, Math.cos(j / sides * TAU), Math.sin(j / sides * TAU))
  for (let i = 0; i < n; i++) for (let j = 0; j < sides; j++) { const a = i * (sides + 1) + j, b = a + sides + 1; index.push(a, a + 1, b, a + 1, b + 1, b) }
  const g = new T3.BufferGeometry()
  g.setAttribute('position', new T3.BufferAttribute(new Float32Array(p), 3))
  g.setAttribute('normal', new T3.BufferAttribute(new Float32Array(p.length), 3))
  g.setIndex(index)
  return g
}

// `middle(u)`: a thread's middle at u from 0 to 1, in x, height and distance from
// the cloth's edge; `size(u)`: its radius. The cloth goes round the roll at its end.
const THREAD = `
uniform sampler2D cloth, weave, sound, lifts; uniform float now, picks;
varying vec3 vDye; varying vec2 vTwist; varying float vShine, vDull, vGlow, vDeep;
vec4 dyeAt(float col, float pick){ return pick < 0. ? vec4(0.) : textureLod(cloth, vec2((col + .5) / ${ROWS}., (pick + .5) / picks), 0.); }
vec4 weaveAt(float col, float pick){ return pick < 0. ? vec4(0.) : textureLod(weave, vec2((col + .5) / ${ROWS}., (pick + .5) / picks), 0.); }
float onTop(vec4 d){ return smoothstep(.07, .3, d.a); }
// The weave: 1 where the pick is over the warp thread, -1 where it is under. A
// plain one, and a diagonal one for harmonics.
float cross_(float col, float pick, float diag){ return mix(cos(3.14159265 * (col + pick)), cos(1.5707963 * (col + pick)), diag); }
vec3 bend(vec3 p){
  float over = p.z - ${LENGTH.toFixed(3)};
  if (over <= 0.) return p;
  float a = min(over / ${ROLL.toFixed(3)}, 3.6), r = ${ROLL.toFixed(3)} + p.y;
  return vec3(p.x, r * cos(a) - ${ROLL.toFixed(3)}, ${LENGTH.toFixed(3)} + r * sin(a));
}`
function thread(middle, o = {}) {
  const m = new T3.MeshStandardMaterial({color: '#fff', roughness: .8, metalness: 0})
  m.onBeforeCompile = s => {
    Object.assign(s.uniforms, m.own)
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>' + THREAD + middle)
      .replace('#include <beginnormal_vertex>', `
        float u = position.x, e = ${o.e || '.002'};
        vec3 m0 = middle(u), m1 = middle(u + e) - middle(u - e);
        float r = size(u);
        vec3 along = normalize(m1), side = normalize(cross(along, vec3(0., 1., 0.))), up = cross(side, along);
        vec3 out_ = side * position.y + up * position.z;
        vec3 at0 = bend(m0), at1 = bend(m0 + out_ * r);
        vec3 objectNormal = normalize(at1 - at0 + 1e-6 * out_);
        paint(u);
        vDeep = position.z;`)
      .replace('#include <begin_vertex>', 'vec3 transformed = at1; vTwist = vec2(twist(u), atan(position.z, position.y) / 6.2831853);')
    s.fragmentShader = s.fragmentShader
      .replace('#include <common>', '#include <common>\nvarying vec3 vDye; varying vec2 vTwist; varying float vShine, vDull, vGlow, vDeep;')
      .replace('#include <color_fragment>', `
        // Three strands twisted together, and their fibres.
        float strand = fract(vTwist.x + vTwist.y * 3.), fibre = fract(vTwist.x * 5. + vTwist.y * 9.);
        float far = clamp(fwidth(vTwist.x) * 2.5, 0., 1.);
        float ply = mix(sqrt(max(0., 1. - pow(2. * strand - 1., 2.))), .78, far), hair = mix(abs(fibre - .5) * 2., .5, far);
        diffuseColor.rgb = vDye * (.42 + .68 * ply) * (.86 + .28 * hair) * (.62 + .38 * smoothstep(-.9, .5, vDeep));`)
      .replace('#include <roughnessmap_fragment>', 'float roughnessFactor = mix(mix(.72, .3, vShine), .98, vDull);')
      .replace('#include <metalnessmap_fragment>', 'float metalnessFactor = .75 * vShine * (1. - vDull);')
      .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vDye * vGlow * (.5 + .5 * ply);')
  }
  m.customProgramCacheKey = () => middle
  return m
}
const GROUND = 'vec3(.115, .12, .15)', UNDYED = 'vec3(.30, .265, .21)'
const WEFT = thread(`
float pickOf(){ return floor(now) - float(gl_InstanceID); }
vec3 middle(float u){
  float col = u * ${ROWS}. - .5, k = pickOf(), age = now - k;
  vec4 d = dyeAt(col, k), w = weaveAt(col, k);
  float top = onTop(d), born = smoothstep(-.6, .5, age);
  float y = mix(.018 * cross_(col, k, 0.), .03 + .012 * cross_(col, k, w.b), top) + (.27 * w.r * w.r) * top * born;
  return vec3((u - .5) * ${WIDTH.toFixed(1)}, y, (age - .5) * ${STEP.toFixed(5)});
}
float size(float u){ float col = u * ${ROWS}. - .5, k = pickOf(); vec4 d = dyeAt(col, k), w = weaveAt(col, k); return k < 0. ? 0. : mix(.021, .031 + .02 * w.r, onTop(d)); }
float twist(float u){ return u * 210.; }
void paint(float u){
  float col = u * ${ROWS}. - .5, k = pickOf(), age = now - k; vec4 d = dyeAt(col, k), w = weaveAt(col, k); float top = onTop(d);
  vDye = mix(mix(${GROUND}, vec3(.62, .55, .43), textureLod(sound, vec2((col + .5) / ${ROWS}., (k + .5) / picks), 0.).r), d.rgb, top); vShine = w.g * top; vDull = w.a * top;
  vGlow = top * (.1 + .9 * w.r) * (.12 + 1.1 * exp(-age * .16));
}`, {e: '.0026'})
const WARP = thread(`
vec3 middle(float u){
  float col = float(gl_InstanceID), z = u * ${(SHOWN_PICKS * STEP).toFixed(4)}, k = now - .5 - z / ${STEP.toFixed(5)};
  vec4 d = dyeAt(col, k), w = weaveAt(col, k);
  float top = onTop(d);
  return vec3((col + .5) / 12. - 4., mix(-.02 * cross_(col, k, 0.), -.03, top), z);
}
float size(float u){ return .02; }
float twist(float u){ return u * 90. - now * ${(1 / SHOWN_PICKS).toFixed(6)} * 90.; }
void paint(float u){ vDye = ${UNDYED}; vShine = 0.; vDull = .6; vGlow = 0.; }`)
// From the cloth's edge to the beam at the back. Of the two threads of a
// frequency one goes up and one a little down.
const SHED = thread(`
uniform float seconds;
float liftAt(float col){ return textureLod(lifts, vec2((floor(col) + .5) / ${ROWS}., .5), 0.).r; }
vec3 middle(float u){
  float n = float(gl_InstanceID), col = n * .5, half_ = mod(n, 2.), v = liftAt(col);
  float z = u * ${BACK.toFixed(2)}, k = z > ${HEDDLES.toFixed(2)} ? z / ${HEDDLES.toFixed(2)} : (z - ${BACK.toFixed(2)}) / ${(HEDDLES - BACK).toFixed(2)};
  float lift = half_ < .5 ? v * 1.3 : -.3 * v;
  // It shivers as a string does, a higher one quicker and with more waves.
  float waves = 2. + floor(n / 48.), shiver = .055 * v * sin(u * 3.14159265 * waves * 2.) * sin(seconds * (34. + n * .35) + n);
  return vec3((n + .5) / 24. - 4., lift * k + shiver - .3 * u * u * (1. - .0 * k), z);
}
float size(float u){ return .0125; }
float twist(float u){ return u * 160.; }
void paint(float u){
  float n = float(gl_InstanceID), v = liftAt(n * .5); vec4 d = dyeAt(n * .5, floor(now));
  float near = exp(-u * 5.);
  vDye = mix(vec3(.5, .45, .36), d.rgb, onTop(d) * exp(-u * 1.5)); vShine = 0.; vDull = .5; vGlow = min(1., 1.6 * v) * (.12 + .5 * near);
}`)
WEFT.own = WARP.own = SHED.own = {cloth: {value: null}, weave: {value: null}, sound: {value: null}, lifts: {value: null}, now: {value: 0}, picks: {value: 1}, seconds: {value: 0}}

// ---- what a feature's charm looks like, and the source it is about ---------------

const SHAPE = [
  [/^(tone|flat|tonal|lines|pitch|strongest|centre|top|bottom)/, 'ring'], [/^(stack|note|say0|say3|say4|open|back)/, 'rings'],
  [/^(pulses|throb|repeat|period|beat|bar)/, 'gear'], [/^(noise|entropy|say1|echo)/, 'rough'],
  [/^(start|onset|strike|click|transients|say2|new)/, 'shard'], [/^rising/, 'up'], [/^falling/, 'down'],
]
const shapeOf = f => (SHAPE.find(([r]) => r.test(f.id)) || [0, 'ball'])[1]
const ABOUT = [[/^(speech|say|open|back|tag[012]$|mark-talking)/, 4], [/^(note|strike|top|bottom|beat|bar|tag[34567]$|mark-music|region1$)/, 5], [/^(tag8$|region6|region7)/, 0], [/^(tag9$|tag10$|region0)/, 1], [/^(tag1[3456]$|region2|mark-(wind|water))/, 6], [/^(tag1[78]$|region5|mark-machines)/, 7]]

export class Loom {
  constructor(box, features) {
    this.box = box
    this.features = features
    const r = this.r = new T3.WebGLRenderer({antialias: true})
    r.setPixelRatio(Math.min(2, devicePixelRatio))
    r.toneMapping = T3.ACESFilmicToneMapping
    r.shadowMap.enabled = true
    r.shadowMap.autoUpdate = false
    r.setClearColor('#0e0f15')
    box.append(r.domElement)
    this.scene = new T3.Scene()
    this.scene.fog = new T3.Fog('#0e0f15', 13, 26)
    this.scene.environment = room(r)
    this.scene.environmentIntensity = .5
    this.camera = new T3.PerspectiveCamera(34, 1, 1, 120)
    this.camera.layers.enable(1)
    const sun = new T3.DirectionalLight('#ffe9cc', 1.7)
    sun.position.set(-10, 16, 9)
    sun.target.position.set(0, 0, 0)
    sun.castShadow = true
    sun.shadow.mapSize.set(4096, 4096)
    Object.assign(sun.shadow.camera, {left: -12, right: 12, top: 12, bottom: -12, near: 1, far: 40})
    sun.shadow.bias = -.0004
    sun.shadow.normalBias = .012
    this.scene.add(sun, sun.target)
    this.lamp = new T3.PointLight('#ffc98a', 10, 12, 1.6)
    this.lamp.position.set(0, 1.7, -.6)
    this.scene.add(this.lamp)
    this.hall = new Hall(this)
    const threads = (g, m, n, shadow = true) => { const o = new T3.InstancedMesh(g, m, n), i = new T3.Matrix4(); for (let k = 0; k < n; k++) o.setMatrixAt(k, i); o.frustumCulled = false; o.receiveShadow = shadow; o.layers.set(1); this.scene.add(o); return o }
    threads(tube(ROWS * 4, 6), WEFT, SHOWN_PICKS)
    threads(tube(SHOWN_PICKS * 3, 5), WARP, ROWS)
    threads(tube(90, 5), SHED, ROWS * 2)
    this.lifts = new T3.DataTexture(new Float32Array(ROWS), ROWS, 1, T3.RedFormat, T3.FloatType)
    WEFT.own.lifts.value = this.lifts
    // The view turns a little with a drag.
    this.turn = 0
    this.lift = .3
    let from
    r.domElement.onpointerdown = e => { from = [e.clientX, e.clientY, this.turn, this.lift]; r.domElement.setPointerCapture(e.pointerId) }
    r.domElement.onpointermove = e => { if (from && e.buttons) { this.turn = clamp(from[2] - (e.clientX - from[0]) / 300, -1.2, 1.2); this.lift = clamp(from[3] + (e.clientY - from[1]) / 300, .08, 1.4) } }
    new ResizeObserver(() => this.size()).observe(box)
    this.size()
    this.ready = new T3.GLTFLoader().loadAsync('loom.glb').then(g => this.stand(g))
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
    o.traverse(m => { if (m.isMesh) { m.material = m.material.name === 'tint' ? own : MATERIAL[m.material.name]; m.castShadow = m.receiveShadow = true } })
    to?.add(o)
    return o
  }

  stand(g) {
    this.parts = Object.fromEntries(g.scene.children.map(o => [o.name, o]))
    this.part('frame', this.scene)
    this.part('boxes', this.scene)
    this.roll = this.part('roll', this.scene)
    this.roll.position.set(0, -ROLL, LENGTH)
    this.batten = this.part('batten', this.scene)
    this.batten.position.set(0, FOOT, REST)
    // The wheels that turn the roll, on its right end.
    this.wheels = [['wheel60', 60, 0, 0], ['wheel30', 30, .9, 1.9], ['wheel20', 20, .8, .75]].map(([name, teeth, r, way]) => {
      const o = this.part(name, this.scene), hold = new T3.Group()
      hold.rotation.z = -Math.PI / 2
      hold.position.set(4.95, -ROLL, LENGTH)
      hold.add(o)
      o.position.set(Math.cos(way) * r, 0, -Math.sin(way) * r)
      this.scene.add(hold)
      return {o, teeth, way}
    })
    // A cord with its eye and weight for each frequency, as copies.
    this.cords = []
    this.parts.heddle.traverse(m => {
      if (!m.isMesh) return
      const own = m.material.name === 'tint', c = new T3.InstancedMesh(m.geometry, own ? tint() : MATERIAL[m.material.name], ROWS)
      c.castShadow = own
      c.frustumCulled = false
      c.own = own
      this.scene.add(c)
      this.cords.push(c)
    })
    this.spools = Array.from({length: SPOOLS}, (_, k) => {
      const m = yarn(), group = new T3.Group(), reel = this.part('spool', group), pack = this.part('pack', reel, m)
      group.position.set((k - (SPOOLS - 1) / 2) * .98, 2.75, HEDDLES + .42)
      this.scene.add(group)
      return {k, m, group, reel, pack, line: this.wire(m, .009)}
    })
  }

  // A straight thread between two points that move.
  wire(m, r) {
    const o = new T3.Mesh(new T3.CylinderGeometry(r, r, 1, 6).translate(0, .5, 0), new T3.MeshStandardMaterial({roughness: .8}))
    o.material.color = m.color
    o.castShadow = true
    this.scene.add(o)
    return o
  }

  string(o, a, b) {
    const d = this.d1 ||= new T3.Vector3(), up = this.d2 ||= new T3.Vector3(0, 1, 0)
    d.subVectors(b, a)
    const l = d.length()
    o.visible = l > .02
    o.position.copy(a)
    o.scale.set(1, l, 1)
    o.quaternion.setFromUnitVectors(up, d.divideScalar(l || 1))
  }

  async open(D, label) {
    await this.ready
    this.shuttles?.forEach(a => { a.o.removeFromParent(); a.line.removeFromParent() })
    this.charms?.forEach(c => c.o.removeFromParent())
    this.box.querySelectorAll('.tag').forEach(e => e.remove())
    this.D = D
    this.label = label
    this.dyes = D.sources.map((s, k) => new T3.Color(DYES[k % DYES.length]))
    this.cloth()
    this.shuttles = D.sources.map((s, k) => {
      const m = yarn()
      m.color.copy(this.dyes[k])
      return {s, k, m, o: this.part('shuttle', this.scene, m), line: this.wire(m, .008), tag: this.tag(s.name, false, this.dyes[k])}
    })
    this.move()
    this.choose()
    await this.hall.open(D, this.dyes)
  }

  tag(text, small, dye) {
    const e = document.createElement('div')
    if (dye) e.style.color = `#${dye.clone().lerp(new T3.Color('#fff'), .35).getHexString()}`
    e.className = small ? 'tag small' : 'tag'
    e.textContent = text
    this.box.append(e)
    return e
  }

  // Pictures of the whole recording, a pixel for each frequency and pick: the dye
  // with how much of it is there, how it is woven, and all sound.
  cloth() {
    const D = this.D, P = Math.ceil(D.T / PICK_FRAMES), a = new Float32Array(ROWS * P * 4), b = new Float32Array(ROWS * P * 4), g = new Float32Array(ROWS * P * 4)
    const hit = D.sources.map(s => { const h = new Float32Array(P); s.hits.forEach(([t, p]) => { const k = Math.floor(t * D.fps / PICK_FRAMES); h[k] = Math.max(h[k], p) }); return h })
    for (let r = 0; r < ROWS; r++) for (let p = 0; p < P; p++) {
      let own = -1, most = 0, out = 0, all = 0
      for (let q = 0; q < PICK_FRAMES; q++) {
        const j = r * D.T + Math.min(D.T - 1, p * PICK_FRAMES + q)
        D.sources.forEach((s, k) => { if (s.mine[j] > most) { most = s.mine[j]; own = k } })
        out = Math.max(out, D.stands[j])
        all = Math.max(all, D.level[j])
      }
      const i = (p * ROWS + r) * 4, t = Math.min(D.T - 1, p * PICK_FRAMES), c = own < 0 ? new T3.Color(LINEN) : this.dyes[own], s = D.sources[own]
      a.set([c.r, c.g, c.b, most / 255], i)
      g[i] = (all / 255) ** 1.3
      if (s) b.set([clamp(out / 255 * 1.25 + .35 * hit[own][p] * (most / 255)), s.tone[t] / 255, clamp(s.stack[t] / 255 * 2), clamp(s.noise[t] / 255 * 1.4)], i)
    }
    for (const [k, v] of [['cloth', a], ['weave', b], ['sound', g]]) {
      WEFT.own[k].value?.dispose()
      const t = new T3.DataTexture(v, ROWS, P, T3.RGBAFormat, T3.FloatType)
      t.magFilter = t.minFilter = T3.LinearFilter
      t.needsUpdate = true
      WEFT.own[k].value = t
    }
    WEFT.own.picks.value = P
  }

  move() {
    const D = this.D, fps = D.T / D.clip.seconds, S = Math.ceil(D.clip.seconds * RATE) + 1, dt = 1 / RATE
    // Each throw goes to the other side. One that comes while the shuttle is still
    // on its way is left out.
    for (const a of this.shuttles) {
      a.throws = []
      let free = -1
      a.s.hits.forEach(([at, p]) => { if (at >= free) { a.throws.push({at, p}); free = at + THROW_S } })
    }
    // The beats: of music while it is there, or the hits of the loudest source. A
    // beat of the model is read 25 times a second, so it takes the time of the start
    // beside it.
    const beat = this.features.findIndex(f => f.id === 'beat'), music = D.sources.find(s => s.id === 5), knocks = []
    const all = D.starts.flat().map(e => e[0]).sort((x, y) => x - y)
    this.near = (at, far) => { let best = at, d = far; for (const q of all) if (Math.abs(q - at) < d) { d = Math.abs(q - at); best = q } return best }
    for (let t = 1; t < D.T - 1; t++) {
      const v = j => D.value[beat * D.T + j]
      if (music && music.here[t] > 127 && v(t) > .4 && v(t) >= v(t - 1) && v(t) > v(t + 1)) knocks.push([this.near(t / fps, .08), .85])
    }
    for (const s of D.sources) if (s !== music) for (const [at, p] of s.hits) {
      const t = Math.min(D.T - 1, Math.floor(at * fps))
      if (!(music && music.here[t] > 127) && D.sources.every(o => o.stand[t] <= s.stand[t])) knocks.push([at, .4 + .6 * p])
    }
    this.knocks = knocks.sort((x, y) => x[0] - y[0])
    // How far each frequency's cord is lifted: at once up, slowly down, on a spring.
    this.up = new Float32Array(ROWS * S)
    for (let r = 0; r < ROWS; r++) for (let i = 0, x = 0, v = 0, held = 0; i < S; i++) {
      const j = r * D.T + Math.min(D.T - 1, Math.floor(i / RATE * fps)), now = (D.level[j] / 255) * (.35 + .65 * D.stands[j] / 255)
      held = Math.max(now, held * Math.exp(-dt / .22))
      if (now > x) { x = now; v = Math.max(v, 0) }
      v += ((held - x) * 420 - v * 19) * dt
      x += v * dt
      this.up[r * S + i] = x
    }
    this.S = S
  }

  // Which spool is which feature when, and the charms.
  choose() {
    const D = this.D, T = D.T, F = this.features, tops = D.tops.changed
    const place = (i, t) => {
      const f = F[i], id = (ABOUT.find(([r]) => r.test(f.id)) || [])[1]
      const lo = f.band ? xOf(f.band[0]) : -4, hi = f.band ? xOf(f.band[1]) : 4
      // The source it is about, or the one that is most in its band at that time.
      const own = D.sources.map((s, k) => {
        if (/^species/.test(f.id) ? s.name !== D.name(i) : id !== undefined && s.id !== id) return -1
        let sum = 0
        for (let r = Math.round((lo + 4) * 12); r < Math.min(ROWS, (hi + 4) * 12); r += 2) sum += s.mine[r * T + t]
        return sum
      })
      const k = own.length && Math.max(...own) > 0 ? own.indexOf(Math.max(...own)) : -1
      const x = k >= 0 ? (D.sources[k].place[t] / 255 - .5) * WIDTH : f.band ? (lo + hi) / 2 : 0
      return {k, x: clamp(f.band ? clamp(x, lo + .2, hi - .2) : x, -3.8, 3.8)}
    }
    this.pegs = []
    let held = Array(SPOOLS).fill(null)
    tops.forEach((top, q) => {
      const t = Math.min(T - 1, q * 5), want = top.slice(0, SPOOLS).map(r => r.i)
      held = held.map(h => h && want.includes(h.i) ? h : null)
      for (const i of want) {
        if (held.some(h => h?.i === i)) continue
        const p = place(i, t)
        // The free peg nearest to its frequency.
        const free = held.map((h, k) => h ? 1e9 : Math.abs((k - (SPOOLS - 1) / 2) * .98 - p.x)), k = free.indexOf(Math.min(...free))
        held[k] = {i, from: t, ...p, turn: 0, tag: null}
      }
      this.pegs.push([...held])
    })
    // The spools' turns: as fast as their features change.
    this.spin = new Float32Array(SPOOLS * T)
    for (let k = 0; k < SPOOLS; k++) for (let t = 0, a = 0; t < T; t++) {
      const h = this.pegs[Math.floor(t / 5)]?.[k]
      if (h) a += D.change[h.i * T + t] / 127 * .55 + .012
      this.spin[k * T + t] = a
    }
    // A charm for each large rise of a feature on a peg.
    this.charms = []
    const last = new Map()
    for (let t = 1; t < T - 1; t++) for (let k = 0; k < SPOOLS; k++) {
      const h = this.pegs[Math.floor(t / 5)]?.[k]
      if (!h) continue
      const c = q => D.change[h.i * T + q] / 127, v = c(t)
      if (v < .5 || v < c(t - 1) || v <= c(t + 1) || t - (last.get(h.i) ?? -99) < 38) continue
      last.set(h.i, t)
      const p = place(h.i, t), at = this.near(t * D.clip.seconds / T, .14)
      // One without a frequency has no place on the cloth.
      if (p.k < 0 && !F[h.i].band) continue
      if (this.charms.some(e => Math.abs(e.at - at) < .12 || Math.abs(e.at - at) < .6 && Math.abs(e.x - p.x) < .5)) continue
      const m = tint()
      m.color.copy(p.k < 0 ? new T3.Color('#d8cdb6') : this.dyes[p.k]).lerp(new T3.Color('#fff'), .18)
      m.emissive.copy(m.color)
      const o = this.part(`charm-${shapeOf(F[h.i])}`, this.scene, m)
      o.visible = false
      this.charms.push({o, m, at, x: p.x, k, size: .085 + .075 * clamp((v - .5) / .4), v})
    }
    this.names = this.spools.map(() => ({text: '', e: this.tag('', true)}))
  }

  draw(s) {
    const D = this.D
    if (!D || !this.names) return
    const T = D.T, fps = D.fps, i = Math.min(this.S - 1, Math.round(s * RATE)), t = Math.min(T - 1, Math.floor(s * fps))
    // All of the hall in a wide picture. In a narrow one its sides are cut off.
    const cam = this.camera, half = Math.tan(cam.fov / 2 * Math.PI / 180), d = Math.max(7.4 / half, 11.3 / (half * cam.aspect)) + 2, mid = 1.6
    cam.position.set(Math.sin(this.turn) * Math.cos(this.lift) * d, mid + Math.sin(this.lift) * d, Math.cos(this.turn) * Math.cos(this.lift) * d)
    cam.lookAt(0, mid, 0)
    cam.updateMatrixWorld()
    this.scene.fog.near = d + 8
    this.scene.fog.far = d + 34
    this.hall.water.mesh.material.uniforms.fog.value.set(d + 6, d + 34, 0, 0)
    const own = WEFT.own, now = s * fps / PICK_FRAMES
    own.now.value = now
    own.seconds.value = s
    const loud = D.here[t] / 255
    this.lamp.intensity = 6 + 20 * loud
    // The cloth moves on, and the roll and its wheels with it.
    const turn = now * STEP / ROLL
    this.roll.rotation.x = turn
    this.wheels.forEach(({o, teeth, way}, k) => o.rotation.y = k ? way + Math.PI - TAU / teeth * (.5 - 60 * (way + turn) / TAU) : -turn)
    // The batten is at the cloth in the frame of the hit, then falls back and rocks.
    let knock = 0, shake = 0
    since(this.knocks, s, 1.2, (age, [, p]) => {
      knock = Math.max(knock, p * (age < .03 ? 1 : Math.exp(-(age - .03) * 9)))
      shake += .05 * p * Math.sin(age * 34 + .6) * Math.exp(-age * 5)
    })
    const reach = Math.atan2(-REST - .02, -FOOT)
    this.batten.rotation.x = (knock + shake * .5) * reach * .93
    const up = this.lifts.image.data, m4 = this.m4 ||= new T3.Matrix4(), c = this.c ||= new T3.Color()
    for (let r = 0; r < ROWS; r++) {
      const v = up[r] = this.up[r * this.S + i]
      m4.makeTranslation((r + .5) / 12 - 4, v * 1.3 - .07 + shake, HEDDLES)
      const p = Math.min(own.picks.value - 1, Math.floor(now)), j = (p * ROWS + r) * 4, a = own.cloth.value.image.data
      c.setRGB(a[j], a[j + 1], a[j + 2]).multiplyScalar(.12 + 1.6 * clamp(v))
      for (const q of this.cords) { q.setMatrixAt(r, m4); if (q.own) q.setColorAt(r, c) }
    }
    this.lifts.needsUpdate = true
    for (const q of this.cords) { q.instanceMatrix.needsUpdate = true; if (q.own) q.instanceColor.needsUpdate = true }

    const p = this.p ||= new T3.Vector3(), q = this.q ||= new T3.Vector3()
    for (const a of this.shuttles) {
      let n = 0
      while (n < a.throws.length && a.throws[n].at <= s) n++
      const e = a.throws[n - 1], side = (a.k + n) % 2 ? 1 : -1, far = 4.95, here = a.s.here[t] / 255
      // It has left its box in the first frame, and is half way after 15 ms.
      const w = e ? 1 - .7 * (1 - clamp((s - e.at) / THROW_S)) ** 3 : 1, x = lerp(-side, side, n ? w : 1) * far
      // It knocks on the end of its box.
      const rest = e ? s - e.at - THROW_S : 9, back = rest > 0 && n ? .16 * Math.exp(-rest * 9) * Math.abs(Math.sin(rest * 26)) : 0
      const z = -.31 - .22 * a.k
      a.o.position.set(x - side * back, -.02 + .1 * Math.sin(Math.PI * w) + .006 * Math.sin(rest * 60) * Math.exp(-Math.max(0, rest) * 8), z)
      a.o.rotation.set(0, side * .05 * Math.sin(Math.PI * w), 0)
      a.m.color.copy(this.dyes[a.k]).multiplyScalar(.22 + .78 * here)
      a.m.emissive.copy(this.dyes[a.k])
      a.m.emissiveIntensity = .55 * a.s.stand[t] / 255 * here
      // Its thread, to the side of the cloth that it left.
      this.string(a.line, p.set(-side * 4 * (n && w < 1 ? 1 : -1), .01, .02), q.set(a.o.position.x + (w < 1 ? -side * .2 : 0), a.o.position.y + .05, z + .08))
    }
    const pegs = this.pegs[Math.min(this.pegs.length - 1, Math.floor(t / 5))]
    this.spools.forEach((o, k) => {
      const h = pegs[k], n = this.names[k], f = h && this.features[h.i]
      o.pack.visible = !!h
      o.line.visible = !!h
      o.reel.rotation.x = this.spin[k * T + t]
      if (!h) { n.e.style.opacity = 0; return }
      const v = f.kind === 'value' ? .5 : D.here[h.i * T + t] / 255, come = clamp((t - h.from + 1) / 2), r = lerp(.062, .15, Math.sqrt(v)) * come + .001
      o.pack.scale.set(1, r, r)
      o.m.color.copy(h.k < 0 ? c.set('#b8ab92') : this.dyes[h.k])
      o.m.emissive.copy(o.m.color)
      o.m.emissiveIntensity = .7 * Math.max(0, D.change[h.i * T + t] / 127)
      const row = clamp(Math.round((h.x + 4) * 12), 0, ROWS - 1)
      this.string(o.line, p.set(o.group.position.x, 2.75 - r, HEDDLES + .42 + r * .6), q.set(h.x, 2.05, HEDDLES + .1))
      const text = (f.band ? D.name(h.i).split(',')[0] : D.name(h.i)).replace(/ \(.*$/, '')
      if (n.text !== text) n.e.textContent = n.text = text
      n.come = .7 + .3 * come
    })
    // Their names in the order of the list, as far as there is room.
    const used = []
    for (const {i: f} of D.tops.changed[Math.floor(t / 5)] || []) {
      const k = pegs.findIndex(h => h?.i === f)
      if (k < 0) continue
      const x = this.spools[k].group.position.x, wide = this.names[k].e.offsetWidth / this.box.clientWidth * 31
      const row = [0, 1].find(n => !used.some(u => u.row === n && Math.abs(u.x - x) < (u.wide + wide) / 2))
      // On a phone they would cover the names of the sources.
      if (row === undefined || this.box.clientWidth < 700) { this.names[k].e.style.opacity = 0; continue }
      used.push({row, x, wide})
      this.put(this.names[k].e, p.set(x, 3, HEDDLES + .42), this.names[k].come, -16 * row)
    }

    // A charm is on the cloth at the moment of the change. Then it hops and swings
    // until it lies still.
    for (const o of this.charms) {
      const age = s - o.at, z = age * fps / PICK_FRAMES * STEP
      o.o.visible = age >= 0 && z < LENGTH + .5
      if (!o.o.visible) continue
      const over = Math.max(0, z - LENGTH) / ROLL, hop = .55 * o.v * Math.exp(-age * 4.5) * Math.abs(Math.sin(age * 9 + .25)), lie = o.size * .95 + .1
      o.o.position.set(o.x, over ? (ROLL + lie) * Math.cos(over) - ROLL : lie + hop, over ? LENGTH + (ROLL + lie) * Math.sin(over) : z)
      o.o.rotation.set(.5 + over + .9 * Math.exp(-age * 2.2) * Math.sin(age * 11), .9 * Math.exp(-age * 1.6) * Math.sin(age * 8), .6 * Math.exp(-age * 2) * Math.cos(age * 9))
      o.o.scale.setScalar(o.size * (1 + .9 * Math.exp(-age * 12)))
      o.m.emissiveIntensity = .12 + 2.4 * o.v * Math.exp(-age * 5)
    }
    this.hall.draw(s)
    this.shuttles.forEach(a => {
      const post = this.hall.posts?.[a.k]
      if (post) this.put(a.tag, p.copy(post.place).setY(post.place.y + 1.35), a.shown)
    })
    this.hall.water.mirror(this.r, this.scene, cam)
    this.r.shadowMap.needsUpdate = true
    this.r.render(this.scene, cam)
  }

  put(tag, p, o, down = 0) {
    const v = p.project(this.camera), w = this.box.clientWidth, h = this.box.clientHeight, half = tag.offsetWidth / 2 + 6
    tag.style.opacity = o
    tag.style.transform = `translate(${clamp((v.x + 1) / 2 * w, half, w - half)}px, ${(1 - v.y) / 2 * h + down}px) translate(-50%, -50%)`
  }
}
