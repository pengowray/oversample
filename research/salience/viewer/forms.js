// The abstract parts of the hall (hall.js).
//
// A form of dye stands over each source's vat. It is made of 24 rings, one over the
// other, low sounds at the bottom, and each ring is as wide as the source is loud at
// its frequency. The front of a ring is now, and its back is 0.32 s ago, so the front
// moves with the sound and the rest follows round both sides. A start pushes out the
// whole ring at once. The kind of sound
// decides what the rings are made of:
//   tone       smooth bands, closed and shining
//   harmonics  a lattice: the pieces of every other ring lean the other way
//   pulses     beads, with gaps where the sound pauses
//   noise      pieces that stand off the ring, each by a sample of the sound's own wave
// A quiet source that is still there is a thin column.
//
// The mobile has an emblem for each feature that changed much. The emblem drops at
// the moment of the change and is drawn up again as the change gets older. It is as
// large as the feature is high now, and has the colour of the source it is about.
import * as T3 from './vendor/three-0.188.min.js'
import {ABOUT, MATERIAL, ROWS, clamp, lerp, shapeOf, tint} from './loom.js'

const TAU = Math.PI * 2
// The top tenth of each kind in the recordings here: tone, harmonics, pulses, noise.
export const USUAL = [.1, .85, .3, .5]
const RINGS = 24, PIECES = 132, BACK_S = .32, WAVE = 512
export const ARMS = 8, DROP_S = .06, STAY_S = 5

// ---- forms -------------------------------------------------------------------------

const piece = () => {
  const g = new T3.SphereGeometry(1, 7, 5)
  g.scale(1, .62, .3)
  return g
}
const VERTEX = `
uniform sampler2D mine, quick, wave; uniform vec4 kinds; uniform vec3 hits[4]; uniform vec3 dye; uniform float now, seconds, here, bold, lobes; uniform vec3 stem[13];
varying vec3 vDye; varying float vGlow, vShine;
float quickAt(float t){ return texture2D(quick, vec2(clamp(t / seconds, 0., 1.), .5)).r; }
float loudAt(float row, float t){
  // The pictures have 25 columns a second, so the exact moment comes from the level.
  float a = texture2D(mine, vec2(t / seconds, row)).r, b = texture2D(mine, vec2((t + .06) / seconds, row)).r;
  return t < 0. ? 0. : max(a, b) * smoothstep(.02, .5, quickAt(t));
}
mat3 lean(float a, float b){ float c = cos(a), s = sin(a), d = cos(b), e = sin(b); return mat3(c, s, 0., -s, c, 0., 0., 0., 1.) * mat3(1., 0., 0., 0., d, e, 0., -e, d); }
vec3 at_, normal_;
void build(vec3 p, vec3 n){
  float id = float(gl_InstanceID), ring = floor(id / ${PIECES}.), k = mod(id, ${PIECES}.), row = (ring + .5) / ${RINGS}.;
  float odd = mod(ring, 2.) * 2. - 1.;
  float u = (k + .5 + .25 * odd) / ${PIECES}. * 2. - 1., age = abs(u) * ${BACK_S}, angle = u * 3.14159265;
  float v = loudAt(row, now - age), kick = 0.;
  for (int i = 0; i < 4; i++) { float d = (row - hits[i].x) / .09, a = hits[i].z; kick += hits[i].y * exp(-d * d) * exp(-a * 7.) * step(a, 8.); }
  float w = texture2D(wave, vec2((age / ${BACK_S} * .5 + ring / ${RINGS}. * .5), .5)).r;
  float tone = kinds.x, stack = kinds.y, pulses = kinds.z, noise = kinds.w;
  float r = .1 + 1.15 * v + .4 * min(1., kick) * (.25 + v);
  r += noise * w * (.12 + .5 * v);
  // In the bodies the rings are wider, and harmonics fold them into lobes that turn
  // from ring to ring.
  r *= 1. + bold * (.22 + .42 * stack * cos(angle * lobes + row * 7.) * smoothstep(.1, .5, v));
  float len = r * 3.14159265 / ${PIECES}. * mix(1.05, 1.9, tone), thick = (.028 + .05 * v) * here;
  // A bead is round, and a gap has nothing in it.
  float bead = pulses * smoothstep(.1, .5, v), gap = mix(1., smoothstep(.12, .4, v), pulses * step(.02, v + kick));
  vec3 size = vec3(mix(len, thick * 1.1, bead * .6), thick * mix(1.25, 1., bead), thick * mix(1., 1.6, bead)) * gap;
  size.x *= mix(1., 2.7, stack * (1. - bead)); size.yz *= mix(1., .72, stack * (1. - bead));
  mat3 turned = lean(odd * stack * 1.0 * (1. - tone * .3), noise * (.5 + w) * 1.3);
  vec3 q = turned * (p * size), m = normalize(turned * (n / vec3(1., .62, .3) * vec3(1. / max(size.x, 1e-4), 1. / max(size.y, 1e-4), 1. / max(size.z, 1e-4))));
  vec3 out_ = vec3(sin(angle), 0., cos(angle)), along = vec3(cos(angle), 0., -sin(angle));
  float g = row * 12., i0 = min(11., floor(g));
  vec3 s0 = stem[int(i0)], s1 = stem[int(i0) + 1], way = normalize(s1 - s0), flat_ = out_ * (r + q.z) + along * q.x;
  // Each ring lies across the stem.
  at_ = mix(s0, s1, g - i0) + flat_ + vec3(0., q.y - dot(flat_.xz, way.xz) / max(.3, way.y), 0.);
  normal_ = normalize(out_ * m.z + along * m.x + vec3(0., m.y, 0.));
  float fresh = exp(-age * 5.);
  vDye = mix(dye * (.4 + .6 * row), mix(dye, vec3(1.), .04), clamp(v * .8 + kick * .4, 0., 1.) * (.35 + .65 * row)) * mix(.32, 1., smoothstep(.02, .3, v));
  vGlow = (.05 + .28 * v * v + .4 * min(1., kick)) * (.25 + .75 * fresh);
  vShine = tone * (1. - noise);
}`

export class Forms {
  constructor(scene, bold = false) { this.scene = scene; this.bold = bold; this.all = []; this.g = piece() }

  async open(D, vats, dyes, scale) {
    this.all.forEach(f => { f.o.removeFromParent(); f.o.material.dispose(); f.own.mine.value.dispose(); f.own.quick.value.dispose() })
    this.D = D
    const data = (a, w, h, type) => { const t = new T3.DataTexture(a, w, h, T3.RedFormat, type); t.magFilter = t.minFilter = T3.LinearFilter; t.unpackAlignment = 1; t.needsUpdate = true; return t }
    this.waves ||= new Float32Array(WAVE)
    this.wave ||= data(this.waves, WAVE, 1, T3.FloatType)
    this.all = D.sources.map((s, k) => {
      const own = {mine: {value: data(new Uint8Array(s.mine), D.T, ROWS, T3.UnsignedByteType)}, quick: {value: data(Float32Array.from(s.quick), s.quick.length, 1, T3.FloatType)}, wave: {value: this.wave}, kinds: {value: new T3.Vector4()}, hits: {value: Array.from({length: 4}, () => new T3.Vector3())}, dye: {value: dyes[k]}, now: {value: 0}, seconds: {value: D.clip.seconds}, here: {value: 0}, bold: {value: this.bold ? 1 : 0}, lobes: {value: 3}, stem: {value: Array.from({length: 13}, (_, i) => new T3.Vector3(0, .22 + i / 12 * 4.1, 0))}}
      const m = new T3.MeshStandardMaterial({color: '#fff', roughness: .5, metalness: 0})
      m.onBeforeCompile = q => {
        Object.assign(q.uniforms, own)
        q.vertexShader = q.vertexShader.replace('#include <common>', '#include <common>' + VERTEX)
          .replace('#include <beginnormal_vertex>', 'build(position, normal); vec3 objectNormal = normal_;')
          .replace('#include <begin_vertex>', 'vec3 transformed = at_;')
        q.fragmentShader = q.fragmentShader.replace('#include <common>', '#include <common>\nvarying vec3 vDye; varying float vGlow, vShine;')
          .replace('#include <color_fragment>', 'diffuseColor.rgb = vDye;')
          .replace('#include <roughnessmap_fragment>', 'float roughnessFactor = mix(.62, .16, vShine);')
          .replace('#include <metalnessmap_fragment>', 'float metalnessFactor = .45 * vShine;')
          .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vDye * vGlow;')
      }
      m.customProgramCacheKey = () => 'form'
      const o = new T3.InstancedMesh(this.g, m, RINGS * PIECES), i = new T3.Matrix4()
      for (let q = 0; q < o.count; q++) o.setMatrixAt(q, i)
      o.frustumCulled = false
      // Not in the water, where the deck hides it.
      o.layers.set(1)
      o.position.copy(vats[k].top)
      o.scale.setScalar(scale)
      this.scene.add(o)
      return {s, o, own}
    })
  }

  // `bodies`: the stems that the forms go round, or none.
  draw(s, since, bodies) {
    const D = this.D, x = clamp(s * D.fps, 0, D.T - 1.001), t = Math.floor(x), f = x - t, get = a => lerp(a[t], a[t + 1], f) / 255
    // The wave just before now, as high as it was loud.
    if (D.wave) {
      const end = Math.floor(s * D.waveRate), a = D.wave
      let top = .002
      for (let i = 0; i < WAVE; i++) { const v = a[end - i] || 0; this.waves[i] = v; top = Math.max(top, Math.abs(v)) }
      for (let i = 0; i < WAVE; i++) this.waves[i] /= top
      this.wave.needsUpdate = true
    }
    for (const [n, {s: q, o, own}] of this.all.entries()) {
      if (bodies) own.stem.value.forEach((p, i) => p.copy(bodies[n].stem[i]).sub(o.position).divideScalar(o.scale.x))
      own.lobes.value = 2 + Math.round(q.place[t] / 255 * 6)
      const here = get(q.here)
      o.visible = here > .02
      own.now.value = s
      own.here.value = here
      // Each kind against how high it usually gets, and the highest leads.
      const kind = ['tone', 'stack', 'pulses', 'noise'].map((k, i) => clamp(get(q[k]) / USUAL[i])), top = Math.max(...kind, .001)
      own.kinds.value.set(...kind.map(v => (v / top) ** 2 * Math.sqrt(top)))
      own.hits.value.forEach(h => h.set(0, 0, 9))
      let i = 0
      since(q.hits, s, 1.2, (age, e) => { if (i < 4) own.hits.value[i++].set(e[2], e[1], age) })
    }
  }
}

// ---- the mobile ----------------------------------------------------------------------

const SHAPES = ['ring', 'rings', 'gear', 'rough', 'shard', 'up', 'down', 'ball']
export class Mobile {
  // `arms`: groups that hang from the hoop.
  constructor(loom, arms) {
    this.loom = loom
    this.arms = arms.map(hang => {
      const m = tint(), turn = new T3.Group(), cable = new T3.Mesh(new T3.CylinderGeometry(.014, .014, 1, 8).translate(0, -.5, 0), MATERIAL.steel)
      const all = Object.fromEntries(SHAPES.map(n => { const o = loom.part(`charm-${n}`, turn, m); o.visible = false; return [n, o] }))
      hang.add(cable, turn)
      hang.traverse(q => q.layers.set(1))
      return {hang, m, turn, cable, all, tag: loom.tag('', true)}
    })
  }

  // Each large rise of a feature, on the arm that has been still for longest.
  open(D, features, together) {
    const T = D.T, L = this.loom, found = []
    this.D = D
    for (let i = 0; i < features.length; i++) for (let t = 1, last = -99; t < T - 1; t++) {
      const v = D.change[i * T + t] / 127
      if (v < .45 || v < D.change[i * T + t - 1] / 127 || v <= D.change[i * T + t + 1] / 127 || t - last < 20) continue
      last = t
      // The features look at some of the sound before and after a moment, so the
      // change belongs to the start beside it.
      found.push({i, t, v, at: L.near(t / D.fps - .04, .16)})
    }
    found.sort((a, b) => b.v - a.v)
    const kept = [], name = i => (features[i].band ? D.name(i).split(',')[0] : D.name(i)).replace(/ \(.*$/, '')
    // Not more than 3 in a second, and one for those that change together.
    for (const e of found) {
      const close = kept.filter(k => Math.abs(k.at - e.at) < 1)
      if (close.length >= 3 || close.some(k => k.name === name(e.i) || Math.abs(k.at - e.at) < .25 || k.i === e.i || together[k.i].includes(e.i) || shapeOf(features[k.i]) === shapeOf(features[e.i]))) continue
      e.name = name(e.i)
      kept.push(e)
    }
    kept.sort((a, b) => a.at - b.at)
    this.arms.forEach(a => a.drops = [])
    for (const e of kept) {
      const same = this.arms.find(a => a.drops.at(-1)?.i === e.i && e.at - a.drops.at(-1).at < STAY_S)
      const arm = same || this.arms.reduce((x, y) => (y.drops.at(-1)?.at ?? -99) < (x.drops.at(-1)?.at ?? -99) ? y : x)
      const f = features[e.i], p = L.placeOf(e.i, e.t)
      e.colour = p.k < 0 ? new T3.Color('#d9cdb4') : L.dyes[p.k]
      e.shape = shapeOf(f)
      e.value = f.kind === 'value'
      arm.drops.push(e)
    }
    this.kept = kept
  }

  draw(s) {
    const D = this.D, L = this.loom, t = Math.min(D.T - 1, Math.floor(s * D.fps)), p = this.p ||= new T3.Vector3(), narrow = L.box.clientWidth < 700
    const names = []
    for (const a of this.arms) {
      let e = null
      for (const d of a.drops) if (d.at <= s) e = d
      const age = e ? s - e.at : 99, on = age < STAY_S
      a.turn.visible = a.cable.visible = on
      a.tag.style.opacity = 0
      if (!on) continue
      const fall = clamp(.35 + age / DROP_S * .65), up = clamp((age - 1.2) / (STAY_S - 1.2)) ** 1.6
      const long = lerp(.25, 1.1 + 2 * e.v, fall * (1 - up)) + .13 * Math.exp(-age * 5) * Math.sin(age * 26)
      const high = e.value ? .5 : D.here[e.i * D.T + t] / 255, size = (.3 + .34 * Math.sqrt(high)) * (1 - .6 * up) * (1 + .5 * Math.exp(-age * 9))
      for (const n in a.all) a.all[n].visible = n === e.shape
      a.cable.scale.set(1, long, 1)
      a.turn.position.y = -long - size
      a.turn.scale.setScalar(size)
      // It turns towards the viewer, and rocks until it is still.
      a.turn.rotation.set(.5 + .5 * Math.exp(-age * 1.6) * Math.sin(age * 9), .8 * Math.exp(-age) * Math.sin(age * 5), 0)
      a.hang.rotation.z = .16 * Math.exp(-age * .9) * Math.cos(age * 4 + .4)
      a.m.color.copy(e.colour).lerp(L.white ||= new T3.Color('#fff'), .15)
      a.m.emissive.copy(e.colour)
      a.m.emissiveIntensity = .1 + 1.8 * Math.exp(-age * 3.5)
      if (a.tag.textContent !== e.name) { a.tag.textContent = e.name; a.tag.style.fontSize = '18px'; a.tag.wide = a.tag.offsetWidth }
      a.tag.style.fontSize = `${Math.round(lerp(13, 18, Math.exp(-age * 1.2)))}px`
      a.turn.getWorldPosition(p)
      p.y -= size + .28
      names.push({a, age, up, p: p.clone()})
    }
    // The newest names, where they cover no newer one.
    const used = []
    names.sort((x, y) => x.age - y.age).slice(0, narrow ? 2 : 4).forEach(({a, up, p}) => {
      const q = p.clone().project(L.camera), x = (q.x + 1) / 2 * L.box.clientWidth, y = (1 - q.y) / 2 * L.box.clientHeight, wide = a.tag.wide + 12
      if (used.some(u => Math.abs(u.x - x) < (u.wide + wide) / 2 && Math.abs(u.y - y) < 22)) return
      used.push({x, y, wide})
      L.put(a.tag, p, 1 - up)
    })
  }
}
