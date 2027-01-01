// What the parts of the garden share: time, copies of a modelled part, bars and the water.
import * as T3 from './three-0.188.min.js'

// Values a second of what is quick, rows of the levels (100 Hz to 15 kHz, by octaves), and
// the semitones: how many, and the lowest as a MIDI note number.
export const RATE = 100, ROWS = 96, KEYS = 107, LOW_KEY = 24
export const TAU = Math.PI * 2
export const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x)), lerp = (a, b, t) => a + (b - a) * t
export const V = (x = 0, y = 0, z = 0) => new T3.Vector3(x, y, z)
// Places between left (-1) and right (1) as the picture has them. Most sounds are within a third
// of the middle in a stereo recording.
const WIDE = 1.8
export const spread = x => Math.tanh(WIDE * x) / Math.tanh(WIDE)
export const hzOfKey = k => 440 * 2 ** ((LOW_KEY + k - 69) / 12)

// Colours, one for each source. A kind of source has the same colour in every recording.
// Species of one kind differ a little, and each has its own colour everywhere.
const HUE = {Birds: .125, People: .015, Music: .75, Insects: .37, 'Weather and water': .58, Machines: .065}
// Sounds with a colour of their own: hue, how full and how light.
const OWN_HUE = [
  [/\brain\b/i, [.545, .7, .58]], [/\bwind\b/i, [.56, .22, .74]], [/\bthunder/i, [.655, .8, .6]], [/\b(water|stream)\b/i, [.49, .75, .5]], [/\bfire\b/i, [.045, .95, .54]],
  [/alarm|siren|horn/i, [.985, .9, .54]], [/applause|clapping/i, [.04, .55, .6]], [/footsteps|clicks|tools|hammer|gun|explosion|fireworks/i, [.09, .3, .56]], [/laughter/i, [.99, .85, .62]], [/crying/i, [.6, .45, .62]],
]
// The instruments have the colours of music, blue to rose. Singing is next to people. Hue, then
// how full and how light.
const PLAYER_HUE = {Keys: [.655], Piano: [.655], Organ: [.625, .5, .6], Drums: [.7], Bass: [.72, .7, .48], Synth: [.745, .9, .6], Guitar: [.775], Bells: [.805, .55, .72], Strings: [.83], Woodwind: [.865, .5, .66], Wind: [.89], Brass: [.895, .85, .55], Voice: [.94]}
const ownOf = name => { let h = 7; for (const c of name) h = Math.imul(h ^ c.charCodeAt(0), 0x01000193) >>> 0; h = (h ^ h >>> 15) >>> 0; return [h % 1009 / 1009, (h >>> 12) % 1009 / 1009] }
export const dyeOf = ({group, player, name}) => {
  if (player) { const [h, s = .78, l = .57] = PLAYER_HUE[player]; return new T3.Color().setHSL(h, s, l) }
  const own = OWN_HUE.find(([k]) => k.test(name))
  if (own && ['People', 'Weather and water', 'Machines'].includes(group)) return new T3.Color().setHSL(...own[1])
  if (group === 'Mammals') { const [a, b] = !name || name === group ? [.25, .5] : ownOf(name); return new T3.Color().setHSL(.05 + .07 * a, .5, .5 + .1 * b) }
  const [a, b] = !name || name === group ? [.25, .5] : ownOf(name)
  // With more than this, engines had the gold of birds.
  if (group === 'Machines') return new T3.Color().setHSL(HUE[group] - .012 + .045 * a, .78, .51 + .12 * b)
  return new T3.Color().setHSL(((HUE[group] ?? .48) - .035 + .14 * a + 1) % 1, .78, .51 + .12 * b)
}

// ---- the marks of a frequency ----

// A frequency is three bands in the colours of resistors, as `freq_resistor_bands` in
// oversample-core/src/canvas/colors.rs: its first two digits, then how many zeros follow. 440 Hz
// is yellow, yellow, brown. The first is the colour of the spectrogram's own marks. Light
// enough for a dark picture, as `BAND_RGB` in js/line-parts.js.
export const BANDS = [[118, 118, 118], [186, 112, 56], [255, 62, 56], [255, 160, 20], [255, 238, 40], [48, 196, 76], [72, 124, 255], [190, 88, 255], [168, 168, 168], [255, 255, 255]].map(c => new T3.Color().setRGB(...c.map(v => v / 255), T3.SRGBColorSpace))
export const digitsOf = hz => { let v = Math.round(hz), zeros = 0; while (v >= 100) { v = Math.floor(v / 10); zeros++ } return v * 10 + zeros }
// As one number for a part: the three digits, and how much of the marks there is.
export const markOf = (hz, on) => on < .05 ? 0 : digitsOf(hz) + clamp(on, .02, .98)

// ---- time ----

// Calls fn(age, event) for the starts of the last `life` seconds.
export function since(events, s, life, fn) {
  let a = 0, b = events.length
  while (a < b) { const m = (a + b) >> 1; events[m][0] <= s ? a = m + 1 : b = m }
  for (let i = a - 1; i >= 0 && s - events[i][0] < life; i--) fn(s - events[i][0], events[i], i)
}
export const at = (a, s) => { const x = clamp(s * RATE, 0, a.length - 1.001), i = Math.floor(x); return a[i] + (a[i + 1] - a[i]) * (x - i) }

// ---- copies of a part ----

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
      const own = dress[m.material.name] || LIT[m.material.name], o = new T3.InstancedMesh(m.geometry.clone(), own || (this.plain ||= new T3.MeshStandardMaterial({color: '#6b665c', roughness: .8})), n)
      o.castShadow = o.receiveShadow = true
      o.frustumCulled = false
      o.count = 0
      // Its two lists of triangles: see `Garden.passesFor`.
      o.lists = [o.geometry.index, m.geometry.userData.lite || o.geometry.index]
      if (own) { o.setColorAt(0, new T3.Color('#fff')); for (const k of ['light', 'mark']) { o[k] = new T3.InstancedBufferAttribute(new Float32Array(n), 1); o.geometry.setAttribute(k, o[k]) } }
      scene.add(o)
      this.all.push(o)
    })
  }
  put(m, colour, light = 0) {
    if (this.n >= this.most) return
    for (const o of this.all) { o.setMatrixAt(this.n, m); if (o.light) { o.setColorAt(this.n, colour); o.light.array[this.n] = light; o.mark.array[this.n] = 0 } }
    this.n++
  }
  // The same from the 3 sides of the part and its place, without a matrix. `mark`: markOf().
  raw(ax, ay, az, bx, by, bz, cx, cy, cz, x, y, z, r, g, b, light, mark = 0) {
    if (this.n >= this.most) return
    const i = this.n * 16, j = this.n * 3
    for (const o of this.all) {
      const a = o.instanceMatrix.array
      a[i] = ax; a[i + 1] = ay; a[i + 2] = az; a[i + 3] = 0; a[i + 4] = bx; a[i + 5] = by; a[i + 6] = bz; a[i + 7] = 0
      a[i + 8] = cx; a[i + 9] = cy; a[i + 10] = cz; a[i + 11] = 0; a[i + 12] = x; a[i + 13] = y; a[i + 14] = z; a[i + 15] = 1
      if (o.light) { const q = o.instanceColor.array; q[j] = r; q[j + 1] = g; q[j + 2] = b; o.light.array[this.n] = light; o.mark.array[this.n] = mark }
    }
    this.n++
  }
  done() {
    // Only the copies there are go to the graphics card, and a part without any isn't drawn.
    for (const o of this.all) {
      o.count = this.n
      o.visible = this.n > 0
      if (this.n) for (const a of o.light ? [o.instanceMatrix, o.instanceColor, o.light, o.mark] : [o.instanceMatrix]) { a.clearUpdateRanges(); a.addUpdateRange(0, this.n * a.itemSize); a.needsUpdate = true }
    }
    this.n = 0
  }
}

// A round bar whose points, width and colour are given again for each frame.
export class Bar {
  constructor(scene, points, sides) {
    this.points = points
    this.sides = sides
    this.around = Array.from({length: sides + 1}, (_, j) => [Math.cos(j / sides * TAU), Math.sin(j / sides * TAU)])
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
        const [x, y] = this.around[j]
        n[k] = a.x * x + b.x * y; n[k + 1] = a.y * x + b.y * y; n[k + 2] = a.z * x + b.z * y
        p[k] = P[i].x + n[k] * r; p[k + 1] = P[i].y + n[k + 1] * r; p[k + 2] = P[i].z + n[k + 2] * r
        q[k] = c.r; q[k + 1] = c.g; q[k + 2] = c.b
      }
    }
    for (const x of ['position', 'normal', 'color']) this.g.attributes[x].needsUpdate = true
  }
}

// ---- the water ----

// It mirrors the scene. `RINGS` rings run over it.
const RINGS = 28
export class Water {
  constructor(scene, y = 0) {
    this.y = y
    // How large the mirror is next to the picture.
    this.fine = .6
    this.haze = new T3.Color(.0044, .0048, .0075)
    // The ones in use are first.
    this.rings = Array.from({length: RINGS}, () => new T3.Vector4(0, 0, 9, 0))
    this.dyes = Array.from({length: RINGS}, () => new T3.Color())
    this.tones = new Float32Array(RINGS)
    // How long the echo is that follows each, s.
    this.echoes = new Float32Array(RINGS)
    this.eye = new T3.PerspectiveCamera()
    this.target = new T3.WebGLRenderTarget(4, 4, {type: T3.HalfFloatType, samples: 2})
    this.through = new T3.Matrix4()
    this.mesh = new T3.Mesh(new T3.CircleGeometry(60, 96).rotateX(-Math.PI / 2), new T3.ShaderMaterial({
      uniforms: {mirror: {value: this.target.texture}, through: {value: this.through}, rings: {value: this.rings}, dyes: {value: this.dyes}, tones: {value: this.tones}, echoes: {value: this.echoes}, fog: {value: new T3.Vector4()}, haze: {value: this.haze}, glow: {value: this.glow = new T3.Color(0, 0, 0)}, from: {value: this.from = V(0, 0, -1)}, body: {value: this.body = new T3.Color(.004, .0065, .011)}, rough: {value: 0}, ice: {value: 0}, time: {value: 0}},
      vertexShader: 'varying vec3 at; void main(){ vec4 w = modelMatrix * vec4(position, 1.); at = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }',
      fragmentShader: `
        uniform sampler2D mirror; uniform mat4 through; uniform vec4 rings[${RINGS}]; uniform vec3 dyes[${RINGS}]; uniform float tones[${RINGS}], echoes[${RINGS}]; uniform vec4 fog; uniform vec3 haze, glow, from, body; uniform float rough, ice, time; varying vec3 at;
        vec2 spot(vec2 p){ return fract(sin(vec2(dot(p, vec2(127.1, 311.7)), dot(p, vec2(269.5, 183.3)))) * 43758.5453); }
        // How near a crack is: the edges between the cells of ice.
        float crack(vec2 p){ vec2 n = floor(p), f = fract(p); float a = 8., b = 8.; for (int j = -1; j <= 1; j++) for (int i = -1; i <= 1; i++) { vec2 g = vec2(float(i), float(j)), r = g + spot(n + g) - f; float d = dot(r, r); if (d < a) { b = a; a = d; } else if (d < b) b = d; } return sqrt(b) - sqrt(a); }
        void main(){
          vec2 slope = vec2(0.); vec3 lit = vec3(0.);
          for (int i = 0; i < ${RINGS}; i++) {
            float age = rings[i].z, p = rings[i].w; if (p <= 0.) break;
            vec2 d = at.xz - rings[i].xy; float r = length(d), edge = .35 + age * 3.4, x = r - edge;
            // Behind it the waves of the echo, which get lower as the echo does.
            float hem = exp(-x * x * (x > 0. ? 9. : mix(5., .9, tones[i])));
            if (x < 0. && echoes[i] > 0.) hem = max(hem, exp(x / 3.4 * 3.2 / echoes[i]));
            float w = p * exp(-age * 1.1) * hem / (1. + .22 * edge);
            slope += d / max(r, .05) * sin(x * mix(5., 15., tones[i])) * w;
            lit += dyes[i] * w * (.35 * exp(-x * x * 14.) + 2.2 * exp(-age * 14.) * exp(-r * r * 3.));
          }
          float away = length(cameraPosition - at), split = 0.;
          if (rough > .001) { vec2 p = at.xz + .6 * sin(at.zx * .7 + time * .4); float k = rough * exp(-away * .028);
            slope += k * (vec2(.8, .5) * sin(dot(p, vec2(1.7, 1.1)) - time * 2.1) + vec2(-.5, .9) * sin(dot(p, vec2(-1.9, 2.9)) - time * 3.) + .6 * vec2(.3, -1.) * sin(dot(p, vec2(1.3, -5.1)) - time * 4.3) + .4 * vec2(1., .2) * sin(dot(p, vec2(7.3, 1.9)) - time * 5.2)); }
          if (ice > .001) { float e = crack(at.xz * .42 + .15 * sin(at.zx * 1.3)), f = fwidth(e) + .004; split = ice * (smoothstep(.03 + f, .0, e) + .4 * smoothstep(.012 + f, .0, crack(at.xz * 1.3))) * exp(-away * .03); slope *= 1. - .8 * ice; }
          vec3 eye = normalize(cameraPosition - at), n = normalize(vec3(-slope.x, 3.2, -slope.y));
          vec4 q = through * vec4(at + vec3(n.x, 0., n.z) * 2.6, 1.);
          float fres = .1 + .9 * pow(1. - max(0., dot(eye, n)), 3.);
          vec3 c = body + texture2D(mirror, q.xy / q.w).rgb * min(1., fres * 1.15) * (1. - .45 * ice) + lit * (1. - .5 * ice) + split * (body * 2.2 + .03 + lit * 2.5);
          float far = smoothstep(fog.x, fog.y, away);
          gl_FragColor = vec4(c, 1.);
          #include <tonemapping_fragment>
          // The background's colour, which has no tone mapping.
          gl_FragColor.rgb = mix(gl_FragColor.rgb, haze + glow * (.25 + .75 * pow(max(0., dot(normalize(vec3(at.x - cameraPosition.x, 0., at.z - cameraPosition.z)), from)), 6.)), far);
          #include <colorspace_fragment>
        }`,
    }))
    this.mesh.position.y = y
    scene.add(this.mesh)
  }

  // The hall as seen from under the water, cut off at its surface.
  mirror(r, scene, cam) {
    const e = this.eye, w = Math.max(4, Math.floor(r.domElement.width * this.fine)), h = Math.max(4, Math.floor(r.domElement.height * this.fine))
    if (this.target.width !== w || this.target.height !== h) this.target.setSize(w, h)
    const to = cam.getWorldDirection(this.d ||= V()).add(cam.position)
    e.position.set(cam.position.x, 2 * this.y - cam.position.y, cam.position.z)
    e.up.set(0, -1, 0)
    e.lookAt(to.x, 2 * this.y - to.y, to.z)
    e.updateMatrixWorld()
    e.projectionMatrix.copy(cam.projectionMatrix)
    this.through.set(.5, 0, 0, .5, 0, .5, 0, .5, 0, 0, .5, .5, 0, 0, 0, 1).multiply(e.projectionMatrix).multiply(e.matrixWorldInverse)
    const p = (this.p ||= new T3.Plane()).set(V(0, 1, 0), -this.y).applyMatrix4(e.matrixWorldInverse), c = new T3.Vector4(p.normal.x, p.normal.y, p.normal.z, p.constant), m = e.projectionMatrix.elements
    const q = new T3.Vector4((Math.sign(c.x) + m[8]) / m[0], (Math.sign(c.y) + m[9]) / m[5], -1, (1 + m[10]) / m[14])
    c.multiplyScalar(2 / c.dot(q))
    m[2] = c.x; m[6] = c.y; m[10] = c.z + 1; m[14] = c.w
    this.mesh.visible = false
    r.setRenderTarget(this.target)
    r.clear()
    r.render(scene, e)
    r.setRenderTarget(null)
    this.mesh.visible = true
  }
}

// ---- the light around ----

export function room(r) {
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
  g.dispose()
  s.children.forEach(m => m.material.dispose())
  return t
}
