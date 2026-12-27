// The hall around the loom. Its parts are modelled by ../model_hall.py.
//
// What each part shows:
// - Lanterns, one for each source, in its colour: as bright as the source is loud
//   now, and dim but lit while it is there and quiet.
// - Vats of dye, one for each source: each start of the source throws dye up. The
//   drops leave in a ring, and each is thrown as high as the sound at its frequency.
// - Drums, one for each of 4 bands of frequency, the lowest the largest. Each start
//   in the band hits the skin, and the beads on it jump.
// - Bells, low to high around the hoop: struck by a start with a clear tone.
// - The stone: a piece moves out as the sound at its height does (low at the
//   bottom), and all near a start are pushed out by it.
// - Fans: how loud the two lower bands (left) and the two higher ones (right) are.
//   Each leaf is a frequency.
// - The concertina: how loud the loudest band is, and each start pulls it out.
// - Rings on the water: every start, low at the left.
//
// Timing. What a start hits moves in the first frame after it, to its full extent
// or near it. What hangs on that, or was thrown by it, goes on afterwards: swings,
// drops, beads, rings, the outer leaves and the pleats. Everything is a function of
// the time since the starts, so a moment always has the same picture.
import * as T3 from './vendor/three-0.188.min.js'
import {MATERIAL, RATE, ROWS, clamp, lerp, tint} from './loom.js'

const TAU = Math.PI * 2, FLOOR = -2.6, WATER = -3.45
const BELLS = 12, LEAVES = 24, FOLDS = 18, DROPS = 28, BEADS = 44, RINGS = 28, LIGHTS = 4
const V = (x, y, z) => new T3.Vector3(x, y, z)

// Where the lantern of each source stands, and which way its hook points.
const POSTS = [[-6.6, -8.2, 1.1], [6.6, -8.2, 1.1], [10.4, 1.4, 1], [-12.6, -3.6, 1], [12.6, -1.6, 1], [-9.3, 5.3, .78], [9.5, 5.5, .78], [0, -12, 1.9]]
const DRUMS = [[6.95, 1.0, 1.32], [6.55, 3.85, .95], [-6.75, 1.2, .8], [-6.35, 3.3, .6]]

// ---- time -----------------------------------------------------------------------

// Calls fn(age, event) for the starts of the last `life` seconds.
export function since(events, s, life, fn) {
  let a = 0, b = events.length
  while (a < b) { const m = (a + b) >> 1; events[m][0] <= s ? a = m + 1 : b = m }
  for (let i = a - 1; i >= 0 && s - events[i][0] < life; i--) fn(s - events[i][0], events[i], i)
}
// A level that rises at once and falls in `release` seconds.
export function hold(q, release) {
  const out = new Float32Array(q.length), k = Math.exp(-1 / RATE / release)
  for (let i = 0, h = 0; i < q.length; i++) out[i] = h = Math.max(q[i], h * k)
  return out
}
const at = (a, s) => { const x = clamp(s * RATE, 0, a.length - 1.001), i = Math.floor(x); return a[i] + (a[i + 1] - a[i]) * (x - i) }
// A swing that is already out when it begins.
const swing = (age, turns, fade) => Math.cos(age * turns * TAU - .5) * Math.exp(-age / fade)

// ---- skins and dye ---------------------------------------------------------------

// A round surface of radius 1 whose heights come from uniforms: a dent, a wobble in
// the shape of a drum's skin, and rings that run out from the middle.
function skin(m) {
  const own = {dent: {value: 0}, wobble: {value: 0}, rings: {value: [new T3.Vector4(), new T3.Vector4(), new T3.Vector4()]}}
  m.onBeforeCompile = s => {
    Object.assign(s.uniforms, own)
    s.vertexShader = s.vertexShader.replace('#include <common>', `#include <common>
      uniform float dent, wobble; uniform vec4 rings[3];
      float high(vec2 p){
        float r = length(p), y = -dent * (1. - r * r) + wobble * cos(r * 5.52) * (1. - r * r);
        for (int i = 0; i < 3; i++) { float d = r - rings[i].x; y += rings[i].y * cos(d * 26.) * exp(-d * d * 30.) * (1. - r * r * r); }
        return y; }`)
      .replace('#include <beginnormal_vertex>', 'float e_ = .012; float y0 = high(position.xz); vec3 objectNormal = normalize(vec3(y0 - high(position.xz + vec2(e_, 0.)), e_, y0 - high(position.xz + vec2(0., e_))));')
      .replace('#include <begin_vertex>', 'vec3 transformed = vec3(position.x, y0, position.z);')
  }
  m.customProgramCacheKey = () => 'skin'
  const o = new T3.Mesh(new T3.RingGeometry(0, 1, 56, 22).rotateX(-Math.PI / 2), m)
  o.receiveShadow = true
  o.own = own
  return o
}

// ---- the water --------------------------------------------------------------------

// It mirrors the hall, but not the loom's threads: those are on layer 1.
class Water {
  constructor(scene) {
    this.rings = Array.from({length: RINGS}, () => new T3.Vector4(0, 0, 9, 0))
    this.dyes = Array.from({length: RINGS}, () => new T3.Color())
    this.eye = new T3.PerspectiveCamera()
    this.target = new T3.WebGLRenderTarget(4, 4, {type: T3.HalfFloatType, samples: 2})
    this.through = new T3.Matrix4()
    this.mesh = new T3.Mesh(new T3.CircleGeometry(60, 96).rotateX(-Math.PI / 2), new T3.ShaderMaterial({
      uniforms: {mirror: {value: this.target.texture}, through: {value: this.through}, rings: {value: this.rings}, dyes: {value: this.dyes}, fog: {value: new T3.Vector4()}},
      vertexShader: 'varying vec3 at; void main(){ vec4 w = modelMatrix * vec4(position, 1.); at = w.xyz; gl_Position = projectionMatrix * viewMatrix * w; }',
      fragmentShader: `
        uniform sampler2D mirror; uniform mat4 through; uniform vec4 rings[${RINGS}]; uniform vec3 dyes[${RINGS}]; uniform vec4 fog; varying vec3 at;
        void main(){
          vec2 slope = vec2(0.); vec3 lit = vec3(0.);
          for (int i = 0; i < ${RINGS}; i++) {
            float age = rings[i].z, p = rings[i].w; if (p <= 0.) continue;
            vec2 d = at.xz - rings[i].xy; float r = length(d), edge = .35 + age * 3.4, x = r - edge;
            float w = p * exp(-age * 1.1) * exp(-x * x * (x > 0. ? 9. : 1.6)) / (1. + .22 * edge);
            slope += d / max(r, .05) * sin(x * 9.) * w;
            lit += dyes[i] * w * (.35 * exp(-x * x * 14.) + 2.2 * exp(-age * 14.) * exp(-r * r * 3.));
          }
          vec3 eye = normalize(cameraPosition - at), n = normalize(vec3(-slope.x, 3.2, -slope.y));
          vec4 q = through * vec4(at + vec3(n.x, 0., n.z) * 2.6, 1.);
          float fres = .1 + .9 * pow(1. - max(0., dot(eye, n)), 3.);
          vec3 c = vec3(.004, .0065, .011) + texture2D(mirror, q.xy / q.w).rgb * min(1., fres * 1.15) + lit;
          float far = smoothstep(fog.x, fog.y, length(cameraPosition - at));
          gl_FragColor = vec4(c, 1.);
          #include <tonemapping_fragment>
          // The background's colour, which has no tone mapping.
          gl_FragColor.rgb = mix(gl_FragColor.rgb, vec3(.0044, .0048, .0075), far);
          #include <colorspace_fragment>
        }`,
    }))
    this.mesh.position.y = WATER
    scene.add(this.mesh)
  }

  // The hall as seen from under the water, cut off at its surface.
  mirror(r, scene, cam) {
    const e = this.eye, w = Math.max(4, Math.floor(r.domElement.width * .6)), h = Math.max(4, Math.floor(r.domElement.height * .6))
    if (this.target.width !== w || this.target.height !== h) this.target.setSize(w, h)
    const to = cam.getWorldDirection(this.d ||= V()).add(cam.position)
    e.position.set(cam.position.x, 2 * WATER - cam.position.y, cam.position.z)
    e.up.set(0, -1, 0)
    e.lookAt(to.x, 2 * WATER - to.y, to.z)
    e.updateMatrixWorld()
    e.projectionMatrix.copy(cam.projectionMatrix)
    this.through.set(.5, 0, 0, .5, 0, .5, 0, .5, 0, 0, .5, .5, 0, 0, 0, 1).multiply(e.projectionMatrix).multiply(e.matrixWorldInverse)
    const p = (this.p ||= new T3.Plane()).set(V(0, 1, 0), -WATER).applyMatrix4(e.matrixWorldInverse), c = new T3.Vector4(p.normal.x, p.normal.y, p.normal.z, p.constant), m = e.projectionMatrix.elements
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

// ---- the hall ----------------------------------------------------------------------

export class Hall {
  constructor(loom) {
    this.loom = loom
    this.scene = loom.scene
    this.water = new Water(this.scene)
    this.mine = []
    this.lights = Array.from({length: LIGHTS}, () => { const l = new T3.PointLight('#fff', 0, 15, 1.5); this.scene.add(l); return l })
    this.core = new T3.PointLight('#fff', 0, 12, 1.5)
    this.scene.add(this.core)
    this.ready = new T3.GLTFLoader().loadAsync('hall.glb').then(g => this.stand(g))
  }

  part(name, to, own = {}) {
    const o = this.parts[name].clone(true)
    o.position.set(0, 0, 0)
    o.traverse(m => { if (m.isMesh) { m.material = own[m.material.name] || MATERIAL[m.material.name]; m.castShadow = m.receiveShadow = true } })
    to?.add(o)
    return o
  }

  // `n` copies of one part, each with a colour of its own for `coloured`.
  copies(name, n, own = {}, coloured = '') {
    const out = []
    this.parts[name].traverse(m => {
      if (!m.isMesh) return
      const c = new T3.InstancedMesh(m.geometry, own[m.material.name] || MATERIAL[m.material.name], n)
      c.castShadow = c.receiveShadow = true
      c.frustumCulled = false
      c.dyed = m.material.name === coloured
      if (c.dyed) for (let i = 0; i < n; i++) c.setColorAt(i, new T3.Color('#fff'))
      this.scene.add(c)
      out.push(c)
    })
    return out
  }

  stand(g) {
    this.parts = Object.fromEntries(g.scene.children.map(o => [o.name, o]))
    const S = this.scene, group = (x, y, z, k = 1) => { const o = new T3.Group(); o.position.set(x, y, z); o.scale.setScalar(k); S.add(o); return o }
    const deck = this.part('deck', S)
    deck.scale.setScalar(1.78)
    deck.position.y = FLOOR - .08

    this.drums = DRUMS.map(([x, z, k]) => {
      const o = group(x, FLOOR + 1.27 * k, z, k), body = this.part('drum', o)
      const m = new T3.MeshPhysicalMaterial({color: '#d9c7a2', roughness: .55, emissive: '#000', side: T3.DoubleSide}), s = skin(m)
      s.scale.set(.925, 1, .925)
      s.position.y = .9
      o.add(s)
      return {o, body, s, m, k}
    })
    this.beads = new T3.InstancedMesh(new T3.SphereGeometry(1, 14, 10), new T3.MeshPhysicalMaterial({color: '#f3e6c8', roughness: .25, clearcoat: 1}), BEADS * DRUMS.length)
    this.beads.castShadow = true
    this.beads.frustumCulled = false
    S.add(this.beads)

    this.hoop = group(0, 6.1, -2.6)
    this.part('hoop', this.hoop).scale.setScalar(4.3)
    this.bells = Array.from({length: BELLS}, (_, i) => {
      // Low at the left, round the back to the right, and the front ones between.
      const a = i / BELLS * TAU + Math.PI, k = lerp(.62, .25, (i / (BELLS - 1)) ** .8), hang = new T3.Group(), m = new T3.MeshPhysicalMaterial({color: '#b98548', metalness: 1, roughness: .24, clearcoat: .5, vertexColors: true, emissive: '#000'})
      hang.position.set(Math.cos(a) * 4.3, -.2, Math.sin(a) * 4.3)
      this.hoop.add(hang)
      const bell = this.part('bell', hang, {bell: m}), tongue = this.part('clapper', hang)
      bell.scale.setScalar(k)
      tongue.scale.setScalar(k)
      return {hang, bell, tongue, m, k, a}
    })

    this.stone = group(0, 6.3, -2.6, 1.35)
    this.stoneMat = new T3.MeshPhysicalMaterial({color: '#7d8190', roughness: .5, metalness: .15, clearcoat: .4, clearcoatRoughness: .35, vertexColors: true, flatShading: true})
    this.pieces = Object.keys(this.parts).filter(n => n.startsWith('piece-')).map(n => {
      const c = this.parts[n].position.clone(), o = this.part(n, this.stone, {stone: this.stoneMat})
      o.position.copy(c)
      return {o, c, out: c.clone().normalize(), row: clamp(Math.round((c.y / 1.15 * .5 + .5) * (ROWS - 1)), 0, ROWS - 1)}
    })
    this.glow = new T3.MeshBasicMaterial({color: '#fff'})
    this.stone.add(new T3.Mesh(new T3.SphereGeometry(.34, 32, 20), this.glow))
    this.core.position.copy(this.stone.position)

    // Paper that the light comes through.
    const paper = new T3.MeshStandardMaterial({color: '#fff', roughness: .85, side: T3.DoubleSide, vertexColors: true})
    paper.onBeforeCompile = s => { s.fragmentShader = s.fragmentShader.replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vColor.rgb * vColor.rgb * .55;') }
    this.leaves = this.copies('leaf', LEAVES * 2, {paper}, 'paper')
    this.fans = [-1, 1].map(side => { const o = this.part('pivot', S); o.position.set(side * 8.9, -.72, -5.2); o.scale.setScalar(4.4); return {side, o} })

    this.box = group(-10.1, WATER + .15, .9, 1.1)
    this.low = this.part('end', this.box)
    this.low.rotation.x = Math.PI
    this.high = this.part('end', this.box)
    const corners = 6, quads = FOLDS * 2 * corners, p = new Float32Array(quads * 6 * 3), c = new Float32Array(quads * 6 * 3)
    const geo = new T3.BufferGeometry()
    geo.setAttribute('position', new T3.BufferAttribute(p, 3))
    geo.setAttribute('normal', new T3.BufferAttribute(new Float32Array(p.length), 3))
    geo.setAttribute('color', new T3.BufferAttribute(c, 3))
    this.pleatMat = new T3.MeshStandardMaterial({color: '#fff', roughness: .75, flatShading: true, vertexColors: true, side: T3.DoubleSide, emissive: '#000'})
    this.pleats = new T3.Mesh(geo, this.pleatMat)
    this.pleats.castShadow = this.pleats.receiveShadow = true
    this.pleats.frustumCulled = false
    this.box.add(this.pleats)

    this.drops = new T3.InstancedMesh(new T3.SphereGeometry(1, 12, 9), new T3.MeshPhysicalMaterial({color: '#fff', roughness: .12, clearcoat: 1}), DROPS * 8 * 4)
    this.drops.material.onBeforeCompile = s => { s.fragmentShader = s.fragmentShader.replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vColor.rgb * .3;') }
    this.drops.setColorAt(0, new T3.Color('#fff'))
    this.drops.castShadow = true
    this.drops.frustumCulled = false
    S.add(this.drops)
  }

  async open(D, dyes) {
    await this.ready
    this.D = D
    this.dyes = dyes
    this.mine.forEach(o => o.removeFromParent())
    this.mine = []
    const keep = o => { this.mine.push(o); this.scene.add(o); return o }, N = D.sources.length
    this.all = D.starts.flat().sort((a, b) => a[0] - b[0])
    // Those within 30 ms are one sound that starts in several bands.
    this.starts = []
    for (const e of this.all) { const l = this.starts.at(-1); if (l && e[0] - l[0] < .03) { if (e[1] > l[1]) this.starts[this.starts.length - 1] = [l[0], e[1], e[2], e[3]] } else this.starts.push(e) }
    this.posts = D.sources.map((s, k) => {
      const [x, z, size] = POSTS[k % POSTS.length], post = keep(new T3.Group()), hang = new T3.Group()
      post.position.set(x, WATER + 4.5 * size, z)
      post.scale.setScalar(size)
      const way = Math.abs(x) < 9 ? 0 : x < 0 ? Math.PI : 0
      const pole = this.part('post', post)
      pole.rotation.y = way
      post.add(hang)
      const m = new T3.MeshStandardMaterial({color: dyes[k].clone().multiplyScalar(.25), emissive: dyes[k].clone(), roughness: 1})
      const lamp = this.part('lantern', hang, {tint: m})
      lamp.position.y = -.05
      lamp.scale.setScalar(1.12)
      return {s, k, hang, m, post, quick: hold(s.quick, .16), place: V(x, WATER + 4.5 * size - .9 * size, z)}
    })
    this.vats = D.sources.map((s, k) => {
      const a = (k - (N - 1) / 2) * Math.min(.21, 1.35 / N), size = .84, o = keep(new T3.Group())
      o.position.set(Math.sin(a) * 7.15, FLOOR, Math.cos(a) * 7.15)
      o.scale.setScalar(size)
      this.part('vat', o)
      const m = new T3.MeshPhysicalMaterial({color: dyes[k].clone().multiplyScalar(.55), roughness: .08, clearcoat: 1, emissive: dyes[k].clone(), emissiveIntensity: .1}), dye = skin(m)
      dye.scale.set(.6, .6, .6)
      dye.position.y = .8
      o.add(dye)
      return {s, k, o, dye, m, size, top: V(o.position.x, FLOOR + .8 * size, o.position.z)}
    })
    this.bandUp = D.bands.map(b => hold(b, .12))
    const loud = new Float32Array(D.bands[0].length)
    D.bands.forEach(b => b.forEach((v, i) => loud[i] = Math.max(loud[i], v)))
    this.loud = hold(loud, .2)
    this.glowing = hold(loud, .1)
    // Each leaf falls back more slowly than the one inside it.
    this.open_ = [0, 1].map(f => {
      const q = D.bands[f * 2].map((v, i) => Math.max(v, D.bands[f * 2 + 1][i]))
      return Array.from({length: LEAVES}, (_, j) => hold(q, .1 + .75 * j / LEAVES))
    })
    const rise = r => { const q = new Float32Array(loud.length); for (let i = 0; i < q.length; i++) { const j = r * D.T + Math.min(D.T - 1, Math.floor(i / RATE * D.fps)); q[i] = D.level[j] / 255 * (.3 + .7 * D.stands[j] / 255) } return hold(q, .3) }
    this.pieces.forEach(p => p.up = rise(p.row))
  }

  // The colour of what sounds now: each source's, by how loud it is.
  colour(s, to) {
    let sum = .02
    to.setRGB(.02 * .8, .02 * .72, .02 * .6)
    for (const p of this.posts) { const v = at(p.quick, s) ** 2; sum += v; to.r += this.dyes[p.k].r * v; to.g += this.dyes[p.k].g * v; to.b += this.dyes[p.k].b * v }
    return to.multiplyScalar(1 / sum)
  }

  draw(s) {
    const D = this.D
    if (!D || !this.posts) return
    const t = Math.min(D.T - 1, Math.floor(s * D.fps)), hue = this.colour(s, this.hue ||= new T3.Color()), m4 = this.m4 ||= new T3.Matrix4(), c = this.c ||= new T3.Color(), o3 = this.o3 ||= new T3.Object3D()
    const row = (r, j) => D.level[r * D.T + Math.min(D.T - 1, j)] / 255

    for (const p of this.posts) {
      const here = p.s.here[t] / 255, q = at(p.quick, s)
      let sway = 0
      since(p.s.hits, s, 5, (age, e, i) => sway += (i % 2 ? 1 : -1) * .17 * e[1] * swing(age, .85, 1.3))
      p.hang.rotation.z = clamp(sway, -.5, .5)
      p.lit = .05 + .3 * here + 2.6 * here * q * q
      p.m.emissiveIntensity = p.lit
      const l = this.lights[p.k]
      if (l) { l.position.copy(p.place); l.position.z += .8; l.color.copy(this.dyes[p.k]); l.intensity = 14 * p.lit }
    }
    for (let k = this.posts.length; k < LIGHTS; k++) this.lights[k].intensity = 0

    // Drops: thrown at the start, then they fall back.
    let n = 0
    const G = 9
    for (const v of this.vats) {
      const rings = v.dye.own.rings.value
      rings.forEach(r => r.set(0, 0, 0, 0))
      let i = 0, flash = 0, dent = 0
      since(v.s.hits, s, 1.7, (age, e) => {
        flash += e[1] * Math.exp(-age * 9)
        dent += .2 * e[1] * Math.exp(-age * 11)
        if (i < 3) rings[i].set(age * 1.7, .1 * e[1] * Math.exp(-age * 2.4), 0, 0)
        if (i++ >= 4) return
        const j = Math.floor(e[0] * D.fps) + 1
        for (let d = 0; d < DROPS && n < this.drops.count; d++) {
          const r = Math.floor((d + .5) / DROPS * ROWS), own = Math.max(v.s.mine[r * D.T + Math.min(D.T - 1, j)], v.s.mine[r * D.T + Math.min(D.T - 1, j + 1)]) / 255
          const p = e[1] * (.25 + .75 * own), up = 1.6 + 4.6 * p * own + .8 * e[1], a = d / DROPS * TAU + Math.PI / 2, y = .1 + up * age - G / 2 * age * age, x = .2 + (.12 + .34 * own) * age * 1.6
          if (y < -.02 || own < .04) continue
          o3.position.set(v.top.x + Math.cos(a) * x, v.top.y + y, v.top.z + Math.sin(a) * x)
          const vy = up - G * age, size = (.022 + .05 * p)
          o3.rotation.set(0, 0, 0)
          o3.scale.set(size, size * (1 + Math.min(1.4, Math.abs(vy) * .22)), size)
          o3.updateMatrix()
          this.drops.setMatrixAt(n, o3.matrix)
          this.drops.setColorAt(n++, this.dyes[v.k])
        }
      })
      v.dye.own.dent.value = Math.min(.3, dent)
      v.m.emissiveIntensity = .06 + .18 * v.s.here[t] / 255 + 1.3 * Math.min(1, flash)
    }
    m4.makeScale(0, 0, 0)
    for (let i = n; i < (this.dropped ?? this.drops.count); i++) this.drops.setMatrixAt(i, m4)
    this.dropped = n
    this.drops.instanceMatrix.needsUpdate = this.drops.instanceColor.needsUpdate = true

    this.drums.forEach((d, b) => {
      let dent = 0, wob = 0, flash = 0, last = null, rings = d.s.own.rings.value, i = 0
      rings.forEach(r => r.set(0, 0, 0, 0))
      since(D.starts[b], s, 1.6, (age, e) => {
        last ||= [age, e]
        dent += .24 * e[1] * Math.exp(-age * 16)
        wob += .1 * e[1] * Math.sin(age * TAU * (7 + 3 * b)) * Math.exp(-age * 5)
        flash += e[1] * Math.exp(-age * 10)
        if (i < 3) rings[i++].set(age * 2.6, .035 * e[1] * Math.exp(-age * 4), 0, 0)
      })
      d.s.own.dent.value = Math.min(.36, dent)
      d.s.own.wobble.value = wob
      d.m.emissive.copy(hue).multiplyScalar(.9 * Math.min(1, flash))
      d.o.position.y = FLOOR + 1.27 * d.k - .06 * d.k * Math.min(1, flash)
      // Each bead is a frequency of the band, and jumps as high as that was loud.
      const lo = [0, 31, 57, 78][b], hi = [31, 57, 78, 96][b]
      for (let k = 0; k < BEADS; k++) {
        const r = .84 * Math.sqrt((k + .5) / BEADS), a = k * 2.39996, size = .034 + .014 * (k % 3) / 2
        let y = 0
        if (last) {
          const [age, e] = last, j = Math.floor(e[0] * D.fps), v = Math.max(row(lo + Math.floor(k / BEADS * (hi - lo)), j), row(lo + Math.floor(k / BEADS * (hi - lo)), j + 1))
          // It jumps, and lands twice more, each time with a third of the speed.
          let up = (1.4 + 3.4 * v) * Math.sqrt(e[1]) * (1.1 - .5 * r), a_ = age
          for (let q = 0; q < 3; q++) { const long = 2 * up / G; if (a_ < long) { y = Math.max(0, up * a_ - G / 2 * a_ * a_) + (q ? 0 : .05); break } a_ -= long; up *= .36 }
        }
        const base = -d.s.own.dent.value * (1 - r * r) * (y ? 0 : 1)
        o3.position.set(d.o.position.x + Math.cos(a) * r * d.k * .92, d.o.position.y + (.9 + size + base) * d.k + y * .75, d.o.position.z + Math.sin(a) * r * d.k * .92)
        o3.rotation.set(0, 0, 0)
        o3.scale.setScalar(size * Math.max(.75, d.k))
        o3.updateMatrix()
        this.beads.setMatrixAt(b * BEADS + k, o3.matrix)
      }
    })
    this.beads.instanceMatrix.needsUpdate = true

    let tilt = 0, roll = 0
    this.bells.forEach((b, i) => {
      let x = 0, y = 0, flash = 0
      since(this.starts, s, 6, (age, e) => {
        if (e[3] < .25 || Math.min(BELLS - 1, Math.floor(e[2] * BELLS)) !== i) return
        const p = Math.sqrt(e[1]) * (.5 + .5 * e[3]), f = .75 + .055 * i
        x += .5 * p * swing(age, f, 1.5)
        y += .62 * p * Math.sin(age * f * TAU - .2) * Math.exp(-age / 1.1)
        flash += p * Math.exp(-age * 5)
      })
      x = clamp(x, -.9, .9)
      b.hang.rotation.set(0, -b.a, 0)
      b.bell.rotation.z = x
      b.tongue.rotation.z = clamp(y, x - .3, x + .3)
      b.m.emissive.copy(hue).multiplyScalar(1.5 * Math.min(1, flash))
      tilt += x * Math.cos(b.a) * b.k
      roll += x * Math.sin(b.a) * b.k
    })
    this.hoop.rotation.set(roll * .05, 0, -tilt * .05)

    this.pieces.forEach(p => {
      let push = 0
      since(this.starts, s, 1.5, (age, e) => { const d = (p.row / (ROWS - 1) - e[2]) / .2; push += e[1] * Math.exp(-d * d) * Math.exp(-age * 3.6) })
      const u = at(p.up, s), far = .75 * u * u + .8 * Math.min(1.2, push)
      p.o.position.copy(p.c).addScaledVector(p.out, far)
      // It turns away as it goes, about an axis across its way out.
      const a = far * 1.1
      p.o.rotation.set(p.out.z * a, a * .5 * p.out.y, -p.out.x * a)
    })
    const g = at(this.glowing, s)
    this.stone.rotation.y = s * .12
    this.glow.color.copy(hue).multiplyScalar(.12 + 3.2 * g * g)
    this.core.color.copy(hue)
    this.core.intensity = 2 + 60 * g * g

    this.fans.forEach(({side, o}, f) => {
      const lo = f ? 57 : 0, hi = f ? 96 : 57
      for (let j = 0; j < LEAVES; j++) {
        const q = j / (LEAVES - 1), a = side * (-.16 + q * (.2 + 1.75 * at(this.open_[f][j], s)))
        o3.position.set(o.position.x, o.position.y, o.position.z + .1 + j * .012)
        o3.rotation.set(0, 0, -a)
        o3.scale.setScalar(4.4)
        o3.updateMatrix()
        // The inner leaf is the lowest frequency on the right, the highest on the left.
        const w = f ? q : 1 - q, r = Math.min(ROWS - 1, Math.floor(lo + w * (hi - lo - 1)))
        const v = Math.max(row(r, t), row(Math.min(ROWS - 1, r + 1), t))
        c.setRGB(.3, .26, .2).lerp(hue, .25 + .75 * v).multiplyScalar(.22 + 1.5 * v * v)
        for (const l of this.leaves) { l.setMatrixAt(f * LEAVES + j, o3.matrix); if (l.dyed) l.setColorAt(f * LEAVES + j, c) }
      }
    })
    for (const l of this.leaves) { l.instanceMatrix.needsUpdate = true; if (l.dyed) l.instanceColor.needsUpdate = true }

    // The top goes with the sound. The pleats under it follow, the lowest last.
    const kick = q => { let k = 0; since(this.starts, q, 1, (age, e) => k = Math.max(k, e[1] * Math.exp(-age * 7))); return k }
    const long = q => .55 + 2 * at(this.loud, Math.max(0, q)) + .9 * kick(q), lean = q => .7 * (at(this.bandUp[3], Math.max(0, q)) + at(this.bandUp[2], Math.max(0, q)) - at(this.bandUp[0], Math.max(0, q)) - at(this.bandUp[1], Math.max(0, q)))
    const L = 2 * FOLDS, pos = this.pleats.geometry.attributes.position.array, col = this.pleats.geometry.attributes.color.array
    const ys = [], xs = []
    for (let i = 0; i <= L; i++) { const f = i / L, q = s - (1 - f) * .16; ys.push(.1 + long(q) * f); xs.push(lean(q - .05) * f * f) }
    this.high.position.set(xs[L], ys[L], 0)
    this.high.rotation.z = -Math.atan2(xs[L] - xs[L - 4], ys[L] - ys[L - 4]) * .8
    let i = 0
    for (let k = 0; k < L; k++) {
      const gap = ys[k + 1] - ys[k], deep = Math.max(.72, .9 - gap * .9), ra = k % 2 ? 1 : deep, rb = k % 2 ? deep : 1
      for (let j = 0; j < 6; j++) {
        const a = j / 6 * TAU, b = (j + 1) / 6 * TAU, P = [[ra, a, k], [ra, b, k], [rb, b, k + 1], [ra, a, k], [rb, b, k + 1], [rb, a, k + 1]]
        for (const [r, w, q] of P) {
          pos[i] = Math.cos(w) * r + xs[q]; pos[i + 1] = ys[q]; pos[i + 2] = Math.sin(w) * r
          const inner = r < .95 ? 1 : .28
          col[i] = lerp(.32, hue.r, .8) * inner; col[i + 1] = lerp(.12, hue.g, .8) * inner; col[i + 2] = lerp(.1, hue.b, .8) * inner
          i += 3
        }
      }
    }
    this.pleats.geometry.attributes.position.needsUpdate = this.pleats.geometry.attributes.color.needsUpdate = true

    // Rings on the water in front, low at the left.
    let r = 0
    since(this.starts, s, 3.2, (age, e) => {
      if (r >= RINGS) return
      const a = lerp(1.35, -1.35, e[2])
      this.water.rings[r].set(-Math.sin(a) * 10.2, Math.cos(a) * 9.6 + .6, age, e[1])
      this.water.dyes[r++].copy(this.colour(e[0] + .03, c))
    })
    for (; r < RINGS; r++) this.water.rings[r].w = 0
  }
}
