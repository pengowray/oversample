// The first scene: a dark water under a sky, where each sound that stands out makes one
// thing that stands out, at that moment.
//
// How much a start stands out: how strong it is, less when the same source did much the
// same a moment ago, more after a silence, and next to what else is heard. That sets the
// size, light and life of what it makes. The rest stays calm.
//
// A kind of sound looks and moves in one way, in every recording:
//   a pitch      a blade of kelp in the air, as high as the pitch, drawn as it is heard;
//                it has a vertebra for each part of its ring
//   harmonics    antlers that stand up, and a deeper ruffle in the blade
//   pulses       barnacles that jump up
//   noise        sea urchin spines, and bits of shell that fly and fall
//   a low start  a swell that lifts everything, and light in the sky
//   notes at the same time   arms out of a flower of music (plants.js)
// Low is wide, dark and near the water. High is thin, pale and up in the air. The
// colour is the kind of source: gold birds, coral people, violet music, green insects,
// blue weather.
//
// - Each start sends out one ring of parts, with frequency along it. Rings of different
//   sources join further out: a ring is where the product of the distances to all
//   sources has one value.
// - Each source has a plant in the water while it is there, another one for each kind of
//   source (plants.js). Each part of it has one note.
// - The sky, the light, the haze and how near the view is come from BirdNET's 10 kinds
//   of recording. Each past start leaves a star, as high as its pitch.
// - Rarely, a start far over what came before it raises ferns over the whole scene.
//
// The parts have the shapes and the grain of things that grow. Some are pieces cut out of
// earlier models (../model_echo.py), and the grain is made here, in `surface`.
//
// Everything is worked out from the sound up to the moment shown, and a moment always
// has the same picture.
import * as T3 from './vendor/three-0.188.min.js'
import {Bar, Copies} from './bodies.js'
import {Places} from './places.js'
import {Water, at, hold, nameUnder, since} from './hall.js'
import {icon} from './icons.js'
import {MOST, Plants} from './plants.js'
import {RATE, ROWS, clamp, lerp} from './loom.js'

const TAU = Math.PI * 2, KEYS = NOTES.keys, OUT = 15, LABELS = 192, STEPS = 64, FINE = 700
const KINDS = ['tone', 'stack', 'pulses', 'noise'], TRAIL = 130, TRAIL_S = 2.6, ARCHES = 9, ARCH_S = 6
// How high the 4 kinds usually are when that is the kind of the sound, as in bodies.js.
const USUAL = [.12, .75, .19, .3]
// The part of a ring for each kind, when the sound is low and when it is high.
const PARTS = [['tone', 'tone_high'], ['stack_low', 'stack'], ['pulses', 'pulses_high'], ['noise', 'noise_high']]
const V = (x = 0, y = 0, z = 0) => new T3.Vector3(x, y, z)
const mirror = x => 1 - Math.abs(2 * (x - Math.floor(x)) - 1)
const high = p => .55 + 3.9 * p

// The mood of each of BirdNET's 10 kinds of recording: the top of the sky, the horizon,
// the light and its strength, and how far away the view is.
const MOOD = [
  ['#04070d', '#0f3029', '#bfe8c4', .8, .8], // insects: a warm night, near
  ['#17114a', '#c99a62', '#ffdfae', 1.7, 1], // music: gold under violet
  ['#060b12', '#22394a', '#b9d6e6', .9, 1.1], // rain or hiss: grey blue
  ['#020308', '#171c36', '#9db2ff', .6, 1.3], // low rumble: dark and wide
  ['#0b0b10', '#3b3440', '#e6dccf', .9, .85], // clicks and rustles
  ['#120b08', '#6b3a1c', '#ffc890', 1, 1], // motors: rust
  ['#0d1740', '#a8553f', '#ffc894', 1.5, 1.1], // dawn birdsong: sunrise
  ['#091a2e', '#2f6670', '#fff1d4', 1.3, 1], // separate calls: clear morning
  ['#160c1a', '#7a4030', '#ffcda2', 1.2, .8], // crowd and voices: a warm room
  ['#060c16', '#1d3a48', '#d3e4ea', .9, 1.05], // quiet outdoors
].map(([a, b, c, light, far]) => ({top: new T3.Color(a), low: new T3.Color(b), sun: new T3.Color(c), light, far}))

// ---- surfaces ----------------------------------------------------------------------------

const NOISE = `
float seed(vec3 p){ p = fract(p * .3183099 + .1); p *= 17.; return fract(p.x * p.y * p.z * (p.x + p.y + p.z)); }
float grainAt(vec3 x){ vec3 i = floor(x), f = fract(x); f = f * f * (3. - 2. * f);
  return mix(mix(mix(seed(i), seed(i + vec3(1,0,0)), f.x), mix(seed(i + vec3(0,1,0)), seed(i + vec3(1,1,0)), f.x), f.y), mix(mix(seed(i + vec3(0,0,1)), seed(i + vec3(1,0,1)), f.x), mix(seed(i + vec3(0,1,1)), seed(i + vec3(1,1,1)), f.x), f.y), f.z); }`
const BUMP = `
vec3 bumped(vec3 n, vec3 at, float h, float face){ vec3 sx = dFdx(at), sy = dFdy(at), r1 = cross(sy, n), r2 = cross(n, sx); float det = dot(sx, r1) * face; return normalize(abs(det) * n - sign(det) * (dFdx(h) * r1 + dFdy(h) * r2)); }`
// How the surface of each part is grained: how fine along x, y and z of the part, how
// deep, whether it has the veins of a leaf, and where its bare foot ends. Bone, horn, shell and leaf have their
// grain along the way they grow.
const GRAIN = {
  tone: [[5, 24, 24], .05, 0, [.1, .7]], stack: [[30, 3.5, 30], .06, 0, [.1, .75]], pulses: [[13, 26, 13], .06, 0, [.1, .55]], noise: [[44, 3, 44], .05, 0, [.05, .7]], shard: [[11, 30, 11], .05],
  link: [[9, 4, 4], .16], twig: [[7, 5, 5], .2], cap: [[26, 26, 26], .05], core: [[16, 9, 16], .06, 0, [0, .3]],
  tone_high: [[3, 22, 3], .03, 0, [0, .3]], stack_low: [[7, 26, 7], .06, 0, [0, .8]], pulses_high: [[22, 22, 22], .05, 0, [0, .5]], noise_high: [[24, 5, 24], .06, 0, [0, .5]], wing: [[5, 5, 34], .03],
  pad: [[7, 3, 7], .02, 1], sedge: [[30, 4, 30], .04, 0, [0, .16]], trunk: [[60, 9, 60], .3, 0, [-2, -1]], terrace: [[7, 22, 7], .05, 0, [-2, -1]], anemone: [[13, 5, 13], .03, 0, [.05, .4]], fanworm: [[9, 24, 9], .03, 0, [.1, .5]], seafan: [[26, 14, 26], .05, 0, [0, .3]], lettuce: [[5, 5, 5], .025], cotton: [[20, 20, 20], .02, 0, [.1, .6]], pitcher: [[22, 5, 22], .03], knees: [[12, 5, 12], .12, 0, [-2, -1]], snag: [[26, 7, 26], .16, 0, [-2, -1]], basalt: [[9, 22, 9], .1, 0, [-2, -1]], leaning: [[9, 22, 9], .1, 0, [-2, -1]], pillows: [[8, 14, 8], .12, 0, [-2, -1]], lily: [[7, 7, 7], .02], arrowhead: [[7, 7, 7], .02], strings: [[8, 8, 8], .02, 0, [-2, -1]], starwort: [[9, 9, 9], .02], crystals: [[5, 3, 5], .03, 0, [-2, -1]], rime: [[14, 14, 14], .03, 0, [-2, -1]], geyser: [[9, 16, 9], .06, 0, [-2, -1]], shelf: [[7, 26, 7], .05, 0, [-2, -1]], stair: [[7, 22, 7], .05, 0, [-2, -1]], twin: [[50, 8, 50], .26, 0, [-2, -1]], pads: [[8, 3, 8], .02], floes: [[3, 3, 3], .04, 0, [-2, -1]], spawn: [[8, 8, 8], .03, 0, [-2, -1]], ice: [[3, 3, 3], .04, 0, [-2, -1]],
  petal_tone: [[4, 3, 60], .025, 1, [0, .24]], petal_stack: [[5, 3, 46], .03, 1, [0, .24]], petal_pulses: [[22, 3, 30], .05, 0, [0, .24]], petal_noise: [[3, 3, 70], .04, 1, [0, .2]], broad_tone: [[3, 3, 34], .02, 1, [0, .22]], broad_stack: [[3, 3, 34], .025, 1, [0, .22]], broad_pulses: [[9, 3, 26], .03, 1, [0, .22]], broad_noise: [[2.4, 3, 46], .03, 1, [0, .2]], leaf: [[6, 3, 40], .04, 1], heart: [[5, 3, 26], .03, 1],
  stem: [[5, 9, 9], .04, 0, [-2, -1]], floret: [[5, 26, 26], .025, 0, [0, .3]], tuft: [[9, 9, 9], .02], sword: [[5, 5, 46], .05, 0, [0, .14]], bract: [[4, 3, 34], .035, 1, [0, .1]], spathe: [[26, 4, 26], .03], club: [[26, 40, 26], .06, 0, [-2, -1]], anther: [[9, 26, 26], .05, 0, [-2, -1]], cup: [[22, 4, 22], .03],
}
const surface = (name, leaf) => {
  const [f, deep, veins = 0, bare = [-2, -1]] = GRAIN[name], m = new T3.MeshPhysicalMaterial({color: '#fff', roughness: leaf ? .5 : .46, metalness: 0, clearcoat: leaf ? .25 : .35, clearcoatRoughness: .35, sheen: leaf ? .5 : 0, vertexColors: true, side: leaf ? T3.DoubleSide : T3.FrontSide})
  m.onBeforeCompile = s => {
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nattribute float light; varying float vLight, vBig; varying vec3 vOn;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvLight = light; vOn = position; vBig = min(length(instanceMatrix[0].xyz), length(instanceMatrix[1].xyz));')
    s.fragmentShader = s.fragmentShader.replace('#include <common>', `#include <common>\nvarying float vLight, vBig; varying vec3 vOn; float gGrain, gFine;${NOISE}${BUMP}`)
      .replace('#include <color_fragment>', `#include <color_fragment>
        vec3 g = vOn * vec3(${f.map(x => x.toFixed(2)).join()});
        // Grain finer than a pixel is left out, or it flickers.
        gFine = 1. - smoothstep(.35, 1.1, length(fwidth(g)));
        gGrain = mix(.5, .65 * grainAt(g) + .35 * grainAt(g * 2.3), gFine);
        ${veins ? 'float vein = pow(1. - abs(fract((vOn.x - abs(vOn.z) * 1.2) * 8.) - .5) * 2., 5.) * smoothstep(.0, .05, abs(vOn.z)) + smoothstep(.03, .0, abs(vOn.z)); gGrain = clamp(gGrain * .7 + .5 * vein * gFine, 0., 1.);' : ''}
        // The colour of the source comes in towards the tips. The foot is bare horn, bone or shell.
        float foot = 1. - smoothstep(${bare[0].toFixed(2)}, ${bare[1].toFixed(2)}, vOn.${leaf ? 'x' : 'y'});
        diffuseColor.rgb = mix(diffuseColor.rgb, vec3(.86, .7, .47) * (.25 + .75 * max(diffuseColor.r, max(diffuseColor.g, diffuseColor.b))), foot * .72);
        diffuseColor.rgb *= mix(.42, 1.35, gGrain);`)
      .replace('#include <normal_fragment_maps>', `#include <normal_fragment_maps>\nnormal = bumped(normal, -vViewPosition, gGrain * ${deep.toFixed(3)} * vBig * gFine, faceDirection);`)
      .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vColor.rgb * vLight * (1. - .8 * foot) * mix(.35, 1.45, gGrain);')
  }
  m.customProgramCacheKey = () => 'surface ' + name + leaf
  return m
}

// A round vine whose points are given again for each frame, with ridges along it.
const WIDTH = 10
class Frond {
  constructor(scene, points) {
    this.points = points
    const n = points * (WIDTH + 1), g = this.g = new T3.BufferGeometry(), index = []
    for (const [k, w] of [['position', 3], ['normal', 3], ['color', 3], ['on', 2]]) g.setAttribute(k, new T3.BufferAttribute(new Float32Array(n * w), w))
    for (let i = 0; i < points - 1; i++) for (let j = 0; j < WIDTH; j++) { const a = i * (WIDTH + 1) + j, b = a + WIDTH + 1; index.push(a, b, a + 1, a + 1, b, b + 1) }
    g.setIndex(index)
    const m = new T3.MeshPhysicalMaterial({color: '#fff', roughness: .85, vertexColors: true, side: T3.DoubleSide})
    m.onBeforeCompile = s => {
      s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nattribute vec2 on; varying vec2 vOn;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvOn = on;')
      s.fragmentShader = s.fragmentShader.replace('#include <common>', `#include <common>\nvarying vec2 vOn; float gGrain;${NOISE}${BUMP}`)
        .replace('#include <color_fragment>', `#include <color_fragment>
          float turn = vOn.y * 3.14159; gGrain = .5 * grainAt(vec3(vOn.x * 9., cos(turn) * 2.2, sin(turn) * 2.2)) + .5 * (.5 + .5 * sin(turn * 5. + vOn.x * 14.));
          diffuseColor.rgb *= mix(.45, 1.25, gGrain);`)
        .replace('#include <normal_fragment_maps>', '#include <normal_fragment_maps>\nnormal = bumped(normal, -vViewPosition, gGrain * .03, faceDirection);')
        .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += max(vec3(0.), vColor.rgb - .42) * mix(.1, 1.1, gGrain);')
    }
    this.o = new T3.Mesh(g, m)
    this.o.frustumCulled = false
    this.o.castShadow = true
    scene.add(this.o)
  }
  // `P`: points, each `Q` with its time. `wide`: the radius at a point.
  set(P, Q, wide, dye) {
    const A = this.g.attributes, p = A.position.array, q = A.color.array, u = A.on.array, c = this.c ||= new T3.Color(), d = this.d ||= V(), a = this.a ||= V(), b = this.b ||= V()
    let k = 0, h = 0
    for (let i = 0; i < this.points; i++) {
      d.subVectors(P[Math.min(this.points - 1, i + 1)], P[Math.max(0, i - 1)]).normalize()
      a.set(0, 0, 1).cross(d).normalize(); b.crossVectors(d, a)
      const r = wide(i)
      dye(i, c)
      for (let j = 0; j <= WIDTH; j++, k += 3, h += 2) {
        const v = j / WIDTH * 2 - 1, X = Math.cos(v * Math.PI) * r, Y = Math.sin(v * Math.PI) * r
        p[k] = P[i].x + a.x * X + b.x * Y; p[k + 1] = P[i].y + a.y * X + b.y * Y; p[k + 2] = P[i].z + a.z * X + b.z * Y
        q[k] = c.r; q[k + 1] = c.g; q[k + 2] = c.b
        u[h] = Q[i].time; u[h + 1] = v
      }
    }
    for (const x of ['position', 'color', 'on']) A[x].needsUpdate = true
    this.g.computeVertexNormals()
  }
}

// ---- where the rings go ----------------------------------------------------------------

function places(n) {
  if (n < 2) return [[0, 0]]
  if (n === 2) return [[-4, 0], [4, 0]]
  const mid = n > 5 ? 1 : 0, m = n - mid
  return [...(mid ? [[0, .2]] : []), ...Array.from({length: m}, (_, i) => { const a = (i + .5) / m * TAU + Math.PI / 2; return [5.6 * Math.cos(a), 3.6 * Math.sin(a)] })]
}

// For each source and direction, the way from its ring outwards: across the lines on
// which the mean of log(distance) has one value.
// `W`: the weight of each, 1 in all. One that is seldom heard bends the lines little.
function flow(P, W) {
  const n = P.length, near = n < 2 ? 5 : Math.min(...P.flatMap((a, i) => P.slice(i + 1).map(b => Math.hypot(a[0] - b[0], a[1] - b[1]))))
  const rest = P.map((a, i) => P.reduce((m, b, j) => i === j ? m : m + W[j] * Math.log(Math.hypot(a[0] - b[0], a[1] - b[1])), 0))
  // All rings begin at one size. In the first part of the way each comes to the value
  // that all have, so that they meet.
  const r = P.map((_, i) => Math.min(2.1, near * .36) * (.6 + .4 * Math.min(1, W[i] * n))), first = rest.map((q, i) => q + W[i] * Math.log(r[i])), from = Math.max(...first), to = Math.log(OUT)
  const see = (x, z, o) => { let l = 0, gx = 0, gz = 0; for (let i = 0; i < n; i++) { const u = x - P[i][0], v = z - P[i][1], d = u * u + v * v + 1e-9, w = W[i]; l += w * .5 * Math.log(d); gx += w * u / d; gz += w * v / d } o[0] = l; o[1] = gx; o[2] = gz }
  const all = new Float32Array(n * LABELS * FINE * 2), o = [0, 0, 0], moved = new Float32Array(FINE)
  for (let i = 0; i < n; i++) {
    for (let j = 0; j < LABELS; j++) {
      let x = P[i][0] + r[i] * Math.cos(j / LABELS * TAU), z = P[i][1] + r[i] * Math.sin(j / LABELS * TAU)
      for (let k = 0; k < FINE; k++) {
        const want = from + (to - from) * k / (FINE - 1) + (first[i] - from) * Math.max(0, 1 - k / FINE / .25) ** 2, x0 = x, z0 = z
        for (let q = 0; q < 3; q++) { see(x, z, o); const g = o[1] * o[1] + o[2] * o[2] + 1e-4, d = (want - o[0]) / g, m = Math.hypot(d * o[1], d * o[2]), c = m > .25 ? .25 / m : 1; x += d * o[1] * c; z += d * o[2] * c }
        const e = ((i * LABELS + j) * FINE + k) * 2
        all[e] = x; all[e + 1] = z
        if (k) moved[k] += Math.hypot(x - x0, z - z0)
      }
    }
  }
  // The steps are chosen so that the parts go the same way in each, on average.
  for (let k = 1; k < FINE; k++) moved[k] += moved[k - 1]
  const T = new Float32Array(n * LABELS * (STEPS + 1) * 2)
  for (let s = 0, k = 0; s <= STEPS; s++) {
    while (k < FINE - 1 && moved[k] < moved[FINE - 1] * s / STEPS) k++
    for (let q = 0; q < n * LABELS; q++) { T[(q * (STEPS + 1) + s) * 2] = all[(q * FINE + k) * 2]; T[(q * (STEPS + 1) + s) * 2 + 1] = all[(q * FINE + k) * 2 + 1] }
  }
  return {T, radius: r}
}

export class Echoes {
  constructor(loom) {
    this.loom = loom
    const S = this.scene = new T3.Scene()
    S.fog = new T3.Fog('#07080c', 14, 46)
    S.environment = loom.scene.environment
    const sun = this.sun = new T3.DirectionalLight('#fff', 2)
    sun.position.set(-7, 9, -5)
    sun.castShadow = true
    sun.shadow.mapSize.set(2048, 2048)
    Object.assign(sun.shadow.camera, {left: -11, right: 11, top: 11, bottom: -11, near: 1, far: 34})
    sun.shadow.bias = -.0005
    sun.shadow.normalBias = .02
    const front = this.front = new T3.DirectionalLight('#fff', 1)
    front.position.set(4, 6, 12)
    S.add(sun, sun.target, front)
    this.sky = new T3.Mesh(new T3.SphereGeometry(58, 48, 32), new T3.ShaderMaterial({
      side: T3.BackSide, depthWrite: false, fog: false,
      uniforms: {top: {value: new T3.Color()}, low: {value: new T3.Color()}, glow: {value: new T3.Color()}, from: {value: V(0, 0, -1)}, wide: {value: 0}, cloud: {value: 0}, time: {value: 0}},
      vertexShader: 'varying vec3 way; void main(){ way = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.); }',
      fragmentShader: `uniform vec3 top, low, glow, from; uniform float wide, cloud, time; varying vec3 way;${NOISE}
        float bank(vec3 p){ float a = 0., k = .55; for (int i = 0; i < 5; i++) { a += k * grainAt(p); p = p * 2.07 + 3.1; k *= .5; } return a; }
        void main(){
          vec3 d = normalize(way); float h = max(0., d.y);
          vec3 c = mix(low, top, 1. - exp(-h * 5.2));
          // Light over the source, and all along the horizon.
          float a = max(0., dot(normalize(vec3(d.x, 0., d.z)), from));
          // Cloud in long banks, lit from below by the horizon and by the sound.
          vec3 p = vec3(d.x, 0., d.z) / (h + .16) * vec3(1.1, 1., 1.5) + vec3(time * .012, time * .006, 0.);
          float lump = bank(p + .7 * bank(p * 1.7)), thick = smoothstep(.72 - .34 * cloud, 1.02 - .2 * cloud, lump) * smoothstep(0., .1, h);
          c = mix(c, mix(low * 1.25, top * .55, smoothstep(.55, 1.05, lump)) + glow * .5, thick * .8);
          c += glow * (exp(-h * mix(9., 2.2, wide)) * (.25 + .75 * pow(a, 6.))) * (1. + .8 * thick);
          // A dither, or dark skies have steps.
          c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - .5) * .004;
          gl_FragColor = vec4(max(c, 0.), 1.);
        }`,
    }))
    this.sky.renderOrder = -1
    this.sky.frustumCulled = false
    // Larger than the water, or the water far away has no sky to reflect.
    this.sky.scale.setScalar(16)
    S.add(this.sky)
    this.water = new Water(S, 0)
    this.water.mesh.scale.set(16, 1, 16)
    this.stars = new T3.InstancedMesh(new T3.SphereGeometry(1, 8, 6), new T3.MeshBasicMaterial({fog: false}), 400)
    this.stars.frustumCulled = false
    this.stars.setColorAt(0, new T3.Color('#fff'))
    S.add(this.stars)
    this.lights = Array.from({length: 4}, () => { const l = new T3.PointLight('#fff', 0, 16, 1.1); S.add(l); return l })
    this.arches = Array.from({length: ARCHES * 2}, () => ({bar: new Bar(S, 56, 7), P: Array.from({length: 56}, () => V())}))
    this.tags = []
    this.trails = []
    const most = {tone: 2600, stack: 2600, pulses: 2600, noise: 3000, link: 5000, petal_tone: 330, petal_stack: 330, petal_pulses: 330, petal_noise: 330, broad_tone: 60, broad_stack: 60, broad_pulses: 60, broad_noise: 60, core: 12, cap: 900, shard: 2200, wing: 1600, twig: 2400, leaf: 3000, heart: 400, tone_high: 1600, stack_low: 1600, pulses_high: 1600, noise_high: 1600, ...MOST}
    this.ready = new T3.GLTFLoader().loadAsync('echo.glb').then(g => { this.kit = Object.fromEntries(g.scene.children.filter(o => most[o.name]).map(o => [o.name, new Copies(S, o, most[o.name], {tint: surface(o.name, false), petal: surface(o.name, true), pollen: new T3.MeshStandardMaterial({color: '#ffd76a', roughness: .8, emissive: '#5a3a08'})})])); this.places = new Places(S, g.scene.children, surface); this.plants = new Plants(this) })
  }

  async open(D, dyes) {
    await this.ready
    this.D = null
    const keys = new Uint8Array(await (await fetch(`clips/${D.clip.id}-notes.bin`)).arrayBuffer()), S = keys.length / KEYS
    const N = Math.max(1, D.sources.length), ids = FEATURES.features.map(f => f.id)
    this.f = id => { const i = ids.indexOf(id) * D.T; return s => { const x = clamp(s * D.fps - .5, 0, D.T - 1.001), k = Math.floor(x); return lerp(D.here[i + k], D.here[i + k + 1], x - k) / 255 } }
    // A recording without a source has one for all its sound.
    const list = D.sources.length ? D.sources : [{name: '', group: '', hits: D.starts.flat().sort((a, b) => a[0] - b[0]), quick: D.bands[0].map((_, i) => Math.max(...D.bands.map(b => b[i]))), here: new Uint8Array(D.T).fill(255), mine: D.level, place: new Uint8Array(D.T).fill(100), stand: new Uint8Array(D.T), tone: [], stack: [], pulses: [], noise: []}]
    // What is heard most is nearest to the middle.
    const share = list.map(q => .04 + q.quick.reduce((a, v, i) => a + v * (q.here[Math.min(D.T - 1, Math.floor(i / RATE * D.fps))] > 127), 0) / q.quick.length), sum = share.reduce((a, b) => a + b, 0), W = share.map(v => v / sum), P = places(N)
    for (const k of [0, 1]) { const mid = P.reduce((a, p, i) => a + p[k] * W[i], 0) * (N === 2 ? 1 : .6); P.forEach(p => p[k] -= mid) }
    const {T, radius} = flow(P, W)
    this.T = T
    const rows = Array.from({length: KEYS}, (_, k) => clamp(Math.round(Math.log(440 * 2 ** ((NOTES.low + k - 69) / 12) / 100) / Math.log(150) * (ROWS - 1)), 0, ROWS - 1))
    const count = N < 2 ? 96 : N < 4 ? 72 : 48, fold = N < 2 ? 4 : N < 4 ? 3 : 2
    const kinds = KINDS.map(k => [0, 1, 2, 3].map(b => this.f(k + b)))
    this.trails.forEach(t => t.o.removeFromParent())
    this.trails = []
    this.all = list.map((s, i) => {
      // This source's part of each semitone. What no source has goes to all of them.
      const K = new Float32Array(KEYS * S)
      for (let t = 0; t < S; t++) {
        const m = Math.min(D.T - 1, Math.floor(t / RATE * D.fps)), there = s.here[m] / 255
        for (let k = 0; k < KEYS; k++) {
          const v = keys[k * S + t]
          if (!v) continue
          let all = 0
          for (const q of list) all += q.mine[rows[k] * D.T + m]
          K[k * S + t] = v / 255 * there * (all > 24 ? s.mine[rows[k] * D.T + m] / all : 1 / N)
        }
      }
      // It rises at once and falls in a tenth of a second.
      const fall = Math.exp(-1 / RATE / .1)
      for (let k = 0; k < KEYS; k++) for (let t = 1; t < S; t++) K[k * S + t] = Math.max(K[k * S + t], K[k * S + t - 1] * fall)
      const part = Array.from({length: count}, (_, j) => mirror(j / count * fold)), own = clamp(Math.floor(count / fold / 2), 1, KEYS)
      const loud = (j, t) => { const c = part[j] * (KEYS - 1), w = KEYS / own / 2 + .5; let m = 0; for (let k = Math.max(0, Math.ceil(c - w)); k <= Math.min(KEYS - 1, c + w); k++) m = Math.max(m, K[k * S + t]); return m }
      const band = part.map(p => { const f = 440 * 2 ** ((NOTES.low + p * (KEYS - 1) - 69) / 12); return f < 500 ? 0 : f < 2000 ? 1 : f < 6000 ? 2 : 3 })
      const kindAt = (j, sec) => { const m = Math.min(D.T - 1, Math.floor(sec * D.fps)); let b = 0, top = -1; for (let k = 0; k < 4; k++) { const v = (kinds[k][band[j]](sec) + (s[KINDS[k]][m] || 0) / 255) / USUAL[k]; if (v > top) { top = v; b = k } } return b }
      const [x, z] = P[i], dye = dyes[i] || new T3.Color('#b8c4d8'), hsl = dye.getHSL({}), tag = loom_tag(this.loom, s, dye)
      this.tags.push(tag)
      const line = this.follow(K, S), frond = new Frond(this.scene, TRAIL)
      this.trails.push(frond)
      return {s, i, x, z, size: radius[i], K, S, count, fold, part, loud, band, kindAt, hsl, dye, tag, line, frond, quick: hold(s.quick, .14), o: {position: V(x, 0, z)}, points: Array.from({length: TRAIL}, () => V()), side: x < -.5 ? Math.PI : x > .5 ? 0 : i % 2 ? 0 : Math.PI}
    })
    this.tags = this.tags.filter(t => this.all.some(b => b.tag === t) || t.remove())
    this.salience(D, S)
    this.moods(D, S)
    this.places.open(D, S, this.mood, this.all, this.events)
    this.plants.open(D, S, this.all)
    this.D = D
  }

  // The sample at which a picture of the wave begins: where it goes up through 0 before
  // its highest peak, so that a steady sound stands still.
  trigger(D, s) {
    const a = D.wave, from = Math.max(1, Math.floor(s * D.waveRate) - 700), to = Math.min(a.length - 2, from + 640)
    let top = from
    for (let i = from; i < to; i++) if (a[i] > a[top]) top = i
    while (top > from && a[top] > 0) top--
    return top
  }

  // The loudest semitones that are peaks, 6 at most, as [key, level].
  chord(K, S, t) {
    const out = []
    for (let k = 0; k < KEYS; k++) { const v = K[k * S + t]; if (v > .38 && v >= (K[(k - 1) * S + t] || 0) && v > (K[(k + 1) * S + t] || 0)) out.push([k, v]) }
    return out.sort((a, b) => b[1] - a[1]).slice(0, 6).sort((a, b) => a[0] % 12 - b[0] % 12 || a[0] - b[0])
  }

  // The strongest semitone at each moment, which keeps to a line where it can, with how
  // loud it is.
  follow(K, S) {
    const key = new Float32Array(S), loud = new Float32Array(S)
    const from = new Int32Array(S), to = new Int32Array(S)
    let was = -1, quiet = 99, start = 0
    for (let t = 0; t < S; t++) {
      from[t] = start
      let k = -1, top = .12
      for (let q = 0; q < KEYS; q++) { const v = K[q * S + t]; if (v < .2) continue; const g = v - (was >= 0 && quiet < 12 ? Math.min(.3, Math.abs(q - was) * .025) : 0); if (g > top) { top = g; k = q } }
      if (k < 0) { quiet++; key[t] = was; continue }
      // Between two semitones, by how loud the ones beside it are.
      const a = K[(k - 1) * S + t] || 0, b = K[(k + 1) * S + t] || 0, c = K[k * S + t], fine = k + (b - a) / (a + b + c + .01) * .5
      // It glides to a pitch nearby. A jump begins a new stroke.
      const glide = quiet < 5 && Math.abs(fine - was) < 3.2
      key[t] = glide ? was + (fine - was) * .35 : fine
      loud[t] = c
      if (!glide) start = t
      from[t] = start
      was = key[t]
      quiet = 0
    }
    // Where each stroke ends: at the next one, or after its last sound.
    let end = S, next = -1
    for (let t = S - 1; t >= 0; t--) { if (from[t] !== next) { next = from[t]; end = 0 } if (loud[t] && !end) end = t + 1; to[t] = end || t }
    return {key, loud, from, to}
  }

  // How much each start stands out, and what it makes.
  salience(D, S) {
    const all = []
    for (const b of this.all) {
      const make = (t, p, place, tonal, soft) => {
        const f = Math.min(S - 1, Math.ceil(t * RATE) + 3), before = b.events.slice(-14).filter(e => t - e.t < 7 && !e.soft)
        const same = before.reduce((a, e) => a + Math.exp(-(t - e.t) / 2.2) * Math.exp(-Math.abs(place - e.place) * 9) * Math.exp(-Math.max(0, p - e.p) * 3), 0), last = before.at(-1), rest = last ? Math.min(1, (t - last.t) / 2.5) : 1
        const m = Math.min(D.T - 1, Math.floor(t * D.fps) + 1), raw = soft ? .08 : p * (1 / (1 + .36 * same)) * (.75 + .35 * rest) * (.75 + .4 * b.s.stand[m] / 255)
        const L = new Float32Array(b.count), kind = new Uint8Array(b.count), votes = [0, 0, 0, 0]
        for (let j = 0; j < b.count; j++) { L[j] = Math.max(b.loud(j, f), b.loud(j, Math.min(S - 1, f + 3))); kind[j] = b.kindAt(j, t + .03); votes[kind[j]] += L[j] }
        b.events.push({t, p, place, tonal, soft, raw, L, kind, main: votes.indexOf(Math.max(...votes)), notes: this.chord(b.K, S, f), wave: this.trigger(D, t + .015), b, turn: last ? clamp((place - last.place) * 2.5, -1, 1) : 0})
      }
      b.events = []
      // A sound that goes on without a new start sends out a faint ring every 0.6 s.
      const hits = [...b.s.hits]
      let next = 0, was = 0
      for (let i = 0; i < S; i += 2) {
        const t = i / RATE
        while (next < hits.length && hits[next][0] <= t) { const [h, p, place, tonal] = hits[next++]; make(h, p, place, tonal, false); was = h }
        if (t - was > .6 && b.s.here[Math.min(D.T - 1, Math.floor(t * D.fps))] > 150 && b.s.quick[Math.min(b.s.quick.length - 1, i)] > .22) { make(t, .3, b.s.place[Math.min(D.T - 1, Math.floor(t * D.fps))] / 255, 0, true); was = t }
      }
      all.push(...b.events)
    }
    // The shape of the petals of each register: the kind of sound of the last start there.
    for (const b of this.all) {
      let was = [0, 0, 0]
      for (const e of b.events) {
        const votes = [0, 1, 2].map(() => [0, 0, 0, 0])
        if (!e.soft) b.part.forEach((p, j) => votes[Math.min(2, Math.floor(p * (KEYS - 1) / 36))][e.kind[j]] += e.L[j])
        e.petals = was = votes.map((v, r) => { const m = Math.max(...v); return m > .2 ? v.indexOf(m) : was[r] })
      }
      // How loud the source is in each register, of any kind of sound.
      b.level = [0, 1, 2].map(r => { const f = 440 * 2 ** ((NOTES.low + r * 36 + 18 - 69) / 12), k = f < 500 ? 0 : f < 2000 ? 1 : f < 6000 ? 2 : 3; return hold(Float32Array.from({length: S}, (_, i) => (D.bands[k][Math.min(D.bands[k].length - 1, i)] || 0) * (b.s.quick[Math.min(b.s.quick.length - 1, i)] || 0)), .12) })
    }
    // Next to the strongest of the last seconds, of any source.
    all.sort((a, b) => a.t - b.t)
    let top = .35, time = 0
    for (const e of all) { top = Math.max(.35, top * Math.exp(-(e.t - time) / 6)); time = e.t; e.sal = e.soft ? .1 : clamp(.16 * e.p + clamp(e.raw / Math.max(top, e.raw)) ** 1.35 * clamp(.4 + e.raw) * .9); top = Math.max(top, e.raw) }
    this.events = all.map(e => [e.t, e.sal, e])
    for (const b of this.all) b.hits = b.events.map(e => [e.t, e.sal, e])
    // How much of the attention each source has. It rises at once.
    const pres = this.all.map(b => { const q = new Float32Array(S); for (const e of b.events) q[Math.min(S - 1, Math.ceil(e.t * RATE))] = Math.max(q[Math.min(S - 1, Math.ceil(e.t * RATE))], e.sal); return hold(q, 1.1) })
    this.all.forEach((b, k) => { b.focus = new Float32Array(S); for (let i = 0; i < S; i++) { const own = pres[k][i] + .06 * b.quick[Math.min(b.quick.length - 1, i)]; b.focus[i] = own * own / (.03 + pres.reduce((a, q) => a + q[i] * q[i], 0)) * Math.min(1, .35 + own) } })
    // The big moments: far over the last seconds in loudness, and not soon after another.
    const loud = Float32Array.from({length: S}, (_, i) => D.bands.reduce((a, b) => a + b[Math.min(b.length - 1, i)], 0) / 4), mean = new Float32Array(S)
    for (let i = 1; i < S; i++) mean[i] = mean[i - 1] + (loud[i - 1] - mean[i - 1]) * (1 - Math.exp(-1 / RATE / 2.5))
    this.big = []
    for (const e of all) {
      if (e.soft || e.t < 1.5) continue
      const i = Math.min(S - 1, Math.ceil(e.t * RATE)), peak = Math.max(...loud.slice(i, i + 12)), jump = peak - mean[i], gap = e.t - (this.big.at(-1)?.[0] ?? -9)
      const score = jump * (.4 + .6 * e.sal)
      if (score > .5 && gap > 6 && score > .8 * (this.big.at(-1)?.[1] ?? 0) * Math.exp(-gap / 14)) this.big.push([e.t, clamp(score * 1.6), e, Array.from({length: ARCHES}, (_, a) => { let m = 0; for (let k = Math.floor(a / ARCHES * KEYS); k < (a + 1) / ARCHES * KEYS; k++) for (const q of this.all) m = Math.max(m, q.K[k * S + Math.min(S - 1, i + 4)]); return m })])
    }
  }

  // The kinds of recording, slowly, and where the view is.
  moods(D, S) {
    const F = MOOD.map((_, i) => this.f('region' + i)), low = this.f('tag15')
    this.mood = MOOD.map(() => new Float32Array(D.T))
    // `heard`: what BirdNET says of the recording. The sources that are known add their own
    // kind, or a voice and an engine would stand in the same water. A slowed recording has no names.
    this.heard = MOOD.map(() => new Float32Array(D.T))
    const OWN = {Insects: 0, Music: 1, 'Weather and water': 2, Mammals: 4, Machines: 5, Birds: 6, People: 8, Frogs: 8}, now = MOOD.map((_, i) => F[i](.3) + .02), only = now.slice()
    for (let t = 0; t < D.T; t++) { for (let i = 0; i < 10; i++) { const want = F[i](t / D.fps) + (i === 3 ? 2 * low(t / D.fps) : 0) + .02; only[i] += (want - only[i]) / D.fps / 1.6; this.heard[i][t] = only[i]
      const own = D.clip.slower > 1 ? 0 : .9 * this.all.reduce((a, b) => OWN[b.s.group] === i ? Math.max(a, b.s.here[t] / 255 * clamp(.3 + 1.2 * b.quick[Math.min(b.quick.length - 1, Math.floor(t / D.fps * RATE))])) : a, 0)
      now[i] += (want * .6 + own - now[i]) / D.fps / 1.2; this.mood[i][t] = now[i] } }
    const dt = 1 / RATE, keys = ['x', 'z', 'near'], way = this.way = Object.fromEntries(keys.map(k => [k, new Float32Array(S)])), p = {x: 0, z: 0, near: 0}, v = {x: 0, z: 0, near: 0}
    let to = {...p}, set = -9
    const heat = this.all.map(() => 0)
    for (let i = 0; i < S; i++) {
      this.all.forEach((b, k) => { heat[k] += (b.focus[i] - heat[k]) * dt / .5; (b.heat ||= new Float32Array(S))[i] = heat[k] })
      if (i * dt - set > 2.2) { const k = heat.indexOf(Math.max(...heat)), h = heat[k], b = this.all[k], next = h < .15 ? {x: 0, z: 0, near: 0} : {x: b.x * .88 * h ** .35, z: b.z * .6 * h ** .5, near: (this.all.length > 3 ? .34 : .2) * h}; if (Math.hypot(next.x - to.x, next.z - to.z) > .6 || Math.abs(next.near - to.near) > .1) { to = next; set = i * dt } }
      for (const k of keys) { v[k] += ((to[k] - p[k]) * 2.6 - v[k] * 3.2) * dt; p[k] += v[k] * dt; way[k][i] = p[k] }
    }
  }

  // A point of a source's flow: `a` its direction in turns, `u` how far, 0 to 1.
  go(i, a, u, out) {
    const T = this.T, W = STEPS + 1, x = (a - Math.floor(a)) * LABELS, j = Math.floor(x) % LABELS, f = x - Math.floor(x), y = clamp(u) * STEPS, k = Math.min(STEPS - 1, Math.floor(y)), g = y - k
    const p = ((i * LABELS + j) * W + k) * 2, q = ((i * LABELS + (j + 1) % LABELS) * W + k) * 2
    let ax = T[p] + (T[p + 2] - T[p]) * g, az = T[p + 1] + (T[p + 3] - T[p + 1]) * g, bx = T[q] + (T[q + 2] - T[q]) * g, bz = T[q + 1] + (T[q + 3] - T[q + 1]) * g
    // Where the ways of two neighbours part, a point keeps to the nearer one.
    if (Math.hypot(ax - bx, az - bz) > 1.6) { if (f < .5) { bx = ax; bz = az } else { ax = bx; az = bz } }
    out[0] = ax + (bx - ax) * f
    out[1] = az + (bz - az) * f
  }

  // A colour of a source: low is dark and full, high is pale. `dim`: less of it for a
  // source that does not stand out now.
  tint(b, p, v) { return this.c.setHSL((b.hsl.h + (p - .4) * .16 + 1) % 1, clamp(b.hsl.s * (1.12 - .35 * p) * (.55 + .45 * this.dim)), clamp(.2 + .26 * p + .22 * v)).multiplyScalar(this.dim) }

  // The other colour of a source, across the wheel, for the heads of its stamens.
  accent(b, p, v) { return this.c.setHSL((b.hsl.h + .4 + p * .14) % 1, clamp(b.hsl.s * .72 * (.55 + .45 * this.dim)), clamp(.3 + .16 * p + .22 * v)).multiplyScalar(this.dim) }

  draw(s) {
    const D = this.D, L = this.loom, K = this.kit
    if (!D) return
    this.c ||= new T3.Color()
    this.dim = 1
    const now = Math.min(this.all[0].S - 1, Math.floor(s * RATE + .5)), t = Math.min(D.T - 1, Math.floor(s * D.fps))
    // A low start lifts what is near it, and the swell runs outwards.
    const swells = []
    since(this.events, s, 1.8, (age, [, sal, e]) => { const low = clamp(1 - e.place * 2.6); if (low * sal > .05 && swells.length < 5) swells.push([e.b.x, e.b.z, age * 6.5, low * sal * 1.1 * Math.exp(-age * 1.9)]) })
    this.swell = (x, z) => { let y = 0; for (const [a, b, r, p] of swells) { const d = (Math.hypot(x - a, z - b) - r) / 1.3; if (d < 3 && d > -3) y += p * Math.exp(-d * d) } return y }
    const big = this.big.findLast(b => b[0] <= s), after = big ? s - big[0] : 99
    this.water.body.copy(this.places.mix(s).body).multiplyScalar(.55)
    this.place(s, t, big, after)
    // The wave as it is now, from where it last went up through 0. Its highest point is 1.
    const from = this.trigger(D, s), most = Math.max(.02, this.peak(D, from, 512)), wave = this.now ||= new Float32Array(512)
    for (let i = 0; i < 512; i++) wave[i] = (D.wave[from + i] || 0) / most
    // The same as a smooth line of `n` points over some cycles of a source's pitch.
    const near = x => { const i = Math.floor(x), f = x - i, W = D.wave, a = W[i - 1] || 0, b = W[i] || 0, c = W[i + 1] || 0, d = W[i + 2] || 0; return b + .5 * f * (c - a + f * (2 * a - 5 * b + 4 * c - d + f * (3 * (b - c) + d - a))) }
    const line = (out, n, hz, cycles) => { const w = cycles * D.waveRate / hz / n; for (let i = 0; i < n; i++) { let v = 0; for (let k = -2; k <= 2; k++) v += near(from + (i + k * .4) * w); out[i] = v / 5 / most } }
    for (const b of this.all) {
      const here = b.s.here[t] / 255, focus = b.focus[now]
      b.loudNow = at(b.quick, s)
      b.live ||= new Float32Array(b.count)
      for (let j = 0; j < b.count; j++) b.live[j] = b.loud(j, now)
      const key = Math.max(0, b.line.key[now]), hz = Math.min(D.waveRate / 5, 440 * 2 ** ((NOTES.low + key - 69) / 12))
      line(b.shake ||= new Float32Array(b.count / b.fold + 1), b.count / b.fold + 1, hz, 2)
      line(b.run ||= new Float32Array(TRAIL), TRAIL, hz, 9)
      this.dim = this.all.length > 1 ? .5 + .5 * clamp(focus * 1.6) : 1
      since(b.hits, s, 5, (age, [, sal, e]) => { this.ring(b, e, sal, age, s); this.spray(b, e, sal, age, s) })
      this.plants.draw(b, s, now, here, focus, wave)
      this.ribbon(b, s, focus)
    }
    // The 4 sources that stand out most have a light, in front of the plant and over it, or it
    // burns out the parts near it.
    this.all.map(b => { const q = at(b.quick, s); return [q * q * b.focus[now], b] }).sort((a, b) => b[0] - a[0]).slice(0, 4).forEach(([f, b], k) => { const l = this.lights[k]; l.position.set(b.x, 1.6 + b.size * 1.7, b.z + 1.2 + b.size * 1.7); l.color.copy(b.dye); l.intensity = (this.all.length > 3 ? 48 : 30) * f })
    // The rest is darker while a source stands out.
    this.dim = this.places.calm = 1 - .45 * clamp(1.5 * Math.max(...this.all.map(b => b.focus[now] * b.loudNow)))
    for (let k = this.all.length; k < 4; k++) this.lights[k].intensity = 0
    this.plants.field(s, t, clamp(this.heard[6][t] * 1.5 - .15), clamp(this.heard[8][t] * 1.5 - .15), this.places.slow, this.places.most)
    this.arch(big, after, s, now)
    this.night(s)
    this.places.draw(s, wave, this.swell)
    for (const k in K) K[k].done()
    // A name is there for 3 s after its source comes in.
    nameUnder(this.all, L, D, s, 1.2)
    for (const b of this.all) { let n = 0; while (n < 3.4 * D.fps && t - n >= 0 && b.s.here[t - n] > 127) n++; b.tag.style.opacity *= n && t - n >= 0 ? clamp(3.4 - n / D.fps) : n ? clamp(4 - s) : 0 }
    const W = this.water
    let r = 0
    since(this.events, s, 4, (age, [, sal, e]) => { if (r >= W.rings.length || sal < .04) return; W.rings[r].set(e.b.x, e.b.z, age, 1.5 * sal); W.tones[r] = clamp(e.tonal * 1.5); W.dyes[r++].copy(e.b.dye).multiplyScalar(.8) })
    for (; r < W.rings.length; r++) W.rings[r].w = 0
    W.mirror(L.r, this.scene, L.camera)
    this.render()
  }

  // How far later starts of the same source have pushed what start `e` made. Each pushes at
  // once and then lets go.
  push(b, t, s) {
    let q = 0
    since(b.hits, s, s - t - .001, (age, [, sal, o]) => { if (!o.soft) q += sal * (1 - Math.exp(-age * 11)) })
    return q
  }

  // What one start sends out: a ring that goes out fast, slows down, and sinks.
  // Later starts push it on, so that few are left in fast music. Its parts rise where the
  // source has sound now, and its line shakes with the wave.
  ring(b, e, sal, age, s) {
    const pushed = this.push(b, e.t, s), old = age + .42 * pushed, life = 1 - old / (.9 + 3.6 * sal)
    if (life <= 0) return
    // In fast music and speech only the starts that stand out carry parts. The others are lines.
    let many = 0
    since(b.hits, e.t + .001, 2, (_, q) => { if (!q[2].soft) many++ })
    const bare = e.soft || sal < (b.s.group === 'People' ? .6 : .3) * clamp((many / 2 - (b.s.group === 'People' ? 1 : 2)) / 3)
    const K = this.kit, N = b.count, pts = this.pts ||= new Float32Array(97 * 4), q = [0, 0], u0 = (.1 + .5 * sal) * (1 - Math.exp(-age * 6.5)) + .012 * age + .05 * pushed, spin = .1 + e.place * .45 + e.turn * .09 * (1 - Math.exp(-age * 1.6))
    const span = (2 + e.place * 7) * this.D.waveRate / (100 * 150 ** e.place), top = 1 / Math.max(.02, this.peak(this.D, e.wave, span)), sway = b.size * .16 * (.3 + sal), wave = this.D.wave
    const rise = 1 + .35 * Math.exp(-age * 8) * Math.cos(age * 26), sink = clamp(life * 1.7) ** 1.5, fire = Math.exp(-age * 5)
    for (let j = 0; j <= N; j++) {
      const a = (j % N) / N, x0 = Math.floor(e.wave + mirror(a) * span), m = Math.max(1, Math.round(span * 2 / N / 4))
      // The mean of the samples round it, or the line has corners.
      let v = 0
      for (let i = -3; i <= 3; i++) v += (wave[x0 + i * m] || 0) * (4 - Math.abs(i)) / 16
      v *= top * sway * (1 - Math.exp(-age * 60) * .2)
      this.go(b.i, a + spin, u0, q)
      const dx = q[0] - b.x, dz = q[1] - b.z, d = Math.hypot(dx, dz) || 1, k = j * 4
      pts[k] = q[0] + dx / d * v; pts[k + 2] = q[1] + dz / d * v
      pts[k + 1] = .03 + this.swell(q[0], q[1]) + b.size * .5 * b.loudNow * (.25 + sal) * (.5 + .5 * b.shake[Math.round(mirror((j % N) / N * b.fold) * (b.shake.length - 1))]) * sink
      pts[k + 3] = e.L[j % N]
    }
    // Each point goes a little towards the middle of its neighbours, so that the line has
    // no corners.
    for (let turn = 0; turn < 4; turn++) for (let q = 0; q < 3; q++) {
      let was = pts[(N - 1) * 4 + q]
      const start = pts[q]
      for (let j = 0; j < N; j++) { const k = j * 4 + q, v = pts[k], next = j === N - 1 ? start : pts[k + 4], d = (was + next) / 2 - v; was = v; if (Math.abs(was - next) < 2.2 && Math.abs(d) < 1) pts[k] = v + d * .5 }
      pts[N * 4 + q] = pts[q]
    }
    const near = 3.2 * TAU * b.size / N * (1 + 3.4 * u0), thick = (.012 + .035 * sal) * sink * (.8 + .7 * b.loudNow)
    for (let j = 0; j < N; j++) {
      const k = j * 4, x = pts[k], y = pts[k + 1], z = pts[k + 2], v = pts[k + 3], tx = pts[k + 4] - x, ty = pts[k + 5] - y, tz = pts[k + 6] - z, long = Math.hypot(tx, ty, tz)
      if (long > near || long < 1e-4) continue
      const ix = tx / long, iy = ty / long, iz = tz / long, ol = Math.hypot(ix, iz) || 1, nx = -iz / ol, nz = ix / ol, ux = -nz * iy, uy = nz * ix - nx * iz, uz = nx * iy, p = b.part[j]
      let c = this.tint(b, p, .2)
      K.link.raw(tx, ty, tz, ux * thick, uy * thick, uz * thick, nx * thick, 0, nz * thick, x, y, z, c.r, c.g, c.b, (.1 + 1.2 * fire + .9 * b.live[j]) * sal)
      if (v < .08 || bare) continue
      // Low parts are wide and heavy, high ones thin. A frequency that is louder than those
      // beside it has a large part, the others small ones, so that they stand in uneven groups.
      const L0 = e.L[(j + N - 1) % N], L1 = e.L[(j + 1) % N], peak = clamp(.5 + (v - (L0 + L1) / 2) * 5 + (v >= L0 && v >= L1 ? .35 : -.15), .12, 1.25), tip = (wave[Math.floor(e.wave + mirror(j / N) * span)] || 0) * top
      const kind = e.kind[j], h = peak * b.size * (.12 + 1.15 * v) * (.12 + 1.05 * sal) * sink * rise * (.4 + .8 * Math.max(fire, b.live[j])) * (1 - .82 * clamp((z - b.z - .4) / 2)), wide = Math.min(long * .98, .7) * (1.05 - .35 * p), flat = kind === 0 ? Math.min(h, wide * 1.4) : kind === 2 && p > .5 ? Math.min(h, long * 1.5) : h, deep = kind === 0 ? flat : wide
      const jump = kind === 2 ? b.size * .8 * sal * v * Math.max(0, age * 3.4 - age * age * 5.6) : 0
      c = this.tint(b, p, v)
      const lean = kind === 1 || kind === 3 ? clamp((e.L[(j + N - 1) % N] - e.L[(j + 1) % N]) * 1.6 + .4 * tip, -.6, .6) * h : .35 * tip * h, out = kind === 1 || kind === 3 ? (v - .5) * .5 * h : .25 * (L0 - L1) * h
      const w = kind === 1 ? Math.min(h * .85, long * 1.9) : kind === 2 ? Math.min(h * 1.05, long * (p > .5 ? 1.25 : 2.4)) : kind === 3 ? Math.min(h, long * 1.5) : wide, broad = kind === 0 ? wide : w
      K[PARTS[kind][p > .5 ? 1 : 0]].raw(ix * w, iy * w, iz * w, ux * flat + ix * lean + nx * out, uy * flat + iy * lean, uz * flat + iz * lean + nz * out, nx * (kind ? broad : deep), 0, nz * (kind ? broad : deep), x + tx / 2, y + ty / 2 + jump, z + tz / 2, c.r, c.g, c.b, .02 + .6 * v * sal * Math.max(fire, .8 * b.live[j] ** 2))
    }
  }

  // A part that is 1 long along x, from one point to another.
  limb(kit, x, y, z, X, Y, Z, w, r, g, b, light) {
    const dx = X - x, dy = Y - y, dz = Z - z, l = Math.hypot(dx, dy, dz) || 1, h = Math.hypot(dx, dz)
    // Its other two sides: one level, and one upright.
    const sx = h > 1e-4 ? -dz / h : 0, sz = h > 1e-4 ? dx / h : 1, ux = -(sz * dy) / l, uy = (sz * dx - sx * dz) / l, uz = sx * dy / l
    kit.raw(dx, dy, dz, ux * w, uy * w, uz * w, sx * w, 0, sz * w, x, y, z, r, g, b, light)
  }

  // Pulses and noise throw pieces, each as far as a sample of the sound is high: shell
  // when low, wings when high. A later start of any source pushes them up again and away
  // from it, in the air or on the water.
  spray(b, e, sal, age, s) {
    if (e.soft || e.main !== 3 && e.main !== 2 || age > 3.6) return
    const kicks = []
    since(this.events, s, Math.max(0, age - .04), (a, [, p, o]) => { if (!o.soft && p > .12 && kicks.length < 7) kicks.push([a, p, o.b.x, o.b.z]) })
    kicks.reverse()
    const n = Math.round((e.main === 3 ? 100 : 26) * (.25 + sal)), a0 = Math.floor(e.t * this.D.waveRate) + 30, top = Math.max(.02, this.peak(this.D, a0, 1400)), kit = e.place > .5 ? this.kit.wing : this.kit.shard, go = clamp((3.6 - age) / 1.2)
    for (let i = 0; i < n; i++) {
      const w = Math.abs(this.D.wave[a0 + i * 29] || 0) / top, a = i * .381966, wing = e.place > .5, G = wing ? 5.5 : 9.2
      let vy = b.size * (1.2 + 4.2 * w) * (.35 + .9 * sal), y = .15, vx = Math.cos(a * TAU) * (.25 + 1.5 * w) * b.size * (.5 + sal), vz = Math.sin(a * TAU) * (.25 + 1.5 * w) * b.size * (.5 + sal), x = b.x + Math.cos(a * TAU) * b.size * .3, z = b.z + Math.sin(a * TAU) * b.size * .3, left = age, turns = age * (5 + 9 * w), hit = 0
      // From one push to the next.
      for (let k = 0; k <= kicks.length; k++) {
        const t = left - (k < kicks.length ? kicks[k][0] : 0), lands = (vy + Math.sqrt(vy * vy + 2 * G * y)) / G, air = Math.min(t, lands), drag = (1 - Math.exp(-1.4 * Math.max(0, t - air))) / 1.4 * .35
        x += vx * (air + drag); z += vz * (air + drag); y = t < lands ? Math.max(0, y + vy * t - G / 2 * t * t) : 0
        if (t < lands) vy -= G * t; else { vy = 0; vx *= .3 * Math.exp(-1.4 * (t - air)); vz *= .3 * Math.exp(-1.4 * (t - air)) }
        left -= t
        if (k === kicks.length) break
        const [ago, p, kx, kz] = kicks[k], dx = x - kx, dz = z - kz, d = Math.hypot(dx, dz) || 1, f = p * (.35 + w) * 4.2 / (1 + .3 * d)
        vy = Math.max(vy, 0) + f; vx += dx / d * f * .55; vz += dz / d * f * .55; hit = Math.max(hit, p * Math.exp(-ago * 5))
      }
      y += this.swell(x, z) + .03
      const h = Math.min(.26, b.size * (.05 + .12 * w) * (.4 + sal)) * go * (1 + .4 * hit) * (wing ? 1.35 : 1) * clamp((b.z + 6.5 - z) / 2.5), flat = clamp(y * 2.5), r = turns * flat + i, cr = Math.cos(r * flat), sr = Math.sin(r * flat), q = wing ? i + .9 * Math.sin(age * (22 + 20 * w)) * flat : r * .7, co = Math.cos(q), si = Math.sin(q), c = this.tint(b, .4 + .6 * w, .4 + .4 * hit)
      kit.raw(cr * h, sr * h * co, sr * h * si, -sr * h, cr * h * co, cr * h * si, 0, -si * h, co * h, x, y, z, c.r, c.g, c.b, .16 * sal * Math.exp(-age * 3) + .5 * hit * w)
    }
  }

  // The pitch, as strokes that are drawn at their head and drift away. A stroke is one
  // note or one glide. It is a vine: its leaves are as large as it was loud, and larger for
  // sound with harmonics.
  ribbon(b, s, focus) {
    const {key, loud, from, to} = b.line, P = b.points, now = Math.min(b.S - 1, Math.floor(s * RATE)), first = Math.ceil(s * 50 - .01), Q = this.at ||= Array.from({length: TRAIL}, () => ({age: 0, v: 0, p: 0, w: 0, f: 0, o: 0}))
    let any = false
    for (let i = 0; i < TRAIL; i++) {
      // The places along it are fixed in time, or its ends would shake.
      const q = Q[i], time = i ? (first - i) / 50 : s, t = clamp(Math.round(time * RATE), 0, now)
      q.age = s - time
      q.p = Math.max(0, key[t]) / KEYS
      q.v = time < 0 ? 0 : loud[t]
      q.f = b.focus[t]
      q.w = q.v < .1 ? 0 : clamp((t - from[t]) / 2) * (to[t] <= now ? clamp((to[t] - 1 - t) / 6) : 1)
      q.o = b.s.stack.length ? b.s.stack[Math.min(this.D.T - 1, Math.floor(t / RATE * this.D.fps))] / 255 : 0
      any ||= q.w > 0
      q.time = time
      q.from = from[t]
      // Two strokes are never joined.
      if (i && Q[i - 1].from !== q.from) Q[i - 1].w = q.w = 0
    }
    const side = Math.cos(b.side) > 0 ? 1 : -1
    b.frond.o.visible = any
    if (!any) return
    // Fast at the head, so that a short note is a long stroke.
    // What is drawn already goes on: each start pushes it out, the wave runs along it, and
    // it is wide again where its pitch sounds now.
    const kicks = []
    since(b.hits, s, TRAIL_S, (age, [t, sal, e]) => { if (!e.soft) kicks.push([t, sal * (1 - Math.exp(-age * 11)) * Math.exp(-age * 1.1)]) })
    Q.forEach((q, i) => {
      let kick = 0
      for (const [t, f] of kicks) if (t > q.time + .02) kick += f
      q.on = b.K[Math.min(KEYS - 1, Math.round(q.p * KEYS)) * b.S + now]
      const out = b.size * .25 + 3.4 * (1 - Math.exp(-q.age * 1.5)) + .5 * q.age + .55 * kick, a = .5 * q.age, wave = b.run[i] * b.loudNow * b.size * .26 * clamp(q.age * 5)
      P[i].set(b.x + side * Math.cos(a) * out, high(q.p) + .1 * q.age + .22 * kick + wave, b.z - Math.sin(a) * out * .9)
      // It grows out of the head of the plant, and lets go when its note ends.
      const held = Q[0].w > 0 && q.from === Q[0].from
      if (b.head && held) { const u = 1 - Math.exp(-q.age * 5); P[i].y -= .3 * b.size * Math.sin(Math.PI * clamp(q.age / .9)) * (1 - q.v * .5); P[i].set(lerp(b.head[0], P[i].x, u), lerp(b.head[1], P[i].y, u), lerp(b.head[2], P[i].z, u)) }
    })
    // A smooth way through its points, and a smooth width.
    const V3 = this.v3 ||= V()
    for (let k = 0; k < 9; k++) for (let i = 1; i < TRAIL - 1; i++) {
      if (Q[i - 1].from !== Q[i].from || Q[i + 1].from !== Q[i].from) continue
      P[i].lerp(V3.addVectors(P[i - 1], P[i + 1]).multiplyScalar(.5), .5)
      Q[i].v += ((Q[i - 1].v + Q[i + 1].v) / 2 - Q[i].v) * .5; Q[i].on += ((Q[i - 1].on + Q[i + 1].on) / 2 - Q[i].on) * .5
    }
    // Each stroke has a point at both ends, like a leaf.
    for (let i = 0; i < TRAIL;) {
      if (Q[i].w <= 0) { Q[i].tip = 0; i++; continue }
      const i0 = i
      let long = 0
      for (; i < TRAIL && Q[i].w > 0 && Q[i].from === Q[i0].from; i++) Q[i].far = i > i0 ? long += P[i].distanceTo(P[i - 1]) : 0
      const end = Math.min(3.2, long * .75) || 1
      for (let k = i0; k < i; k++) Q[k].tip = Math.sin(Math.PI / 2 * clamp(Math.min(Q[k].from === Q[0].from ? 9 : Q[k].far * 2, long - Q[k].far) / end)) ** .8
      // The old end winds up like a tendril.
      const turns = 5.5, coil = Math.min(1.1, long * .4)
      if (coil > .15) {
        let k0 = i - 1
        while (k0 > i0 && long - Q[k0].far < coil) k0--
        const O = P[k0], dir = this.dir ||= V(); dir.subVectors(P[k0], P[Math.max(i0, k0 - 2)])
        let a = Math.atan2(dir.y, dir.x), x = O.x, y = O.y, z = O.z, last = Q[k0].far
        for (let k = k0 + 1; k < i; k++) { const u = 1 - (long - Q[k].far) / coil, d = Q[k].far - last; last = Q[k].far; a += turns * 2 * u * d / coil; x += Math.cos(a) * d * (1 - .45 * u); y += Math.sin(a) * d * (1 - .45 * u); P[k].set(x, y, z + .12 * u) }
      }
      // Its leaves, one to each side in turn, fixed to their moment.
      for (let k = Math.max(i0 + 2, 1); k < i - 1; k++) {
        const q = Q[k], n = Math.round(q.time * 50)
        if (k === 0 || n % 5 || long - q.far < coil * .8) continue
        const m = n / 5 % 2 ? 1 : -1, dx = P[k - 1].x - P[k + 1].x, dy = P[k - 1].y - P[k + 1].y, l = Math.hypot(dx, dy) || 1, ux = -dx / l, uy = -dy / l
        let size = q.w * clamp(q.age * 7) * b.size * (.1 + .42 * q.v) * (.55 + .6 * q.o) * (.45 + .7 * q.f) * (.75 + .5 * q.on)
        // No longer than the way to the next leaf on its side, or a short note is a knot.
        size = Math.min(size, 1.1 * P[k - 1].distanceTo(P[k + 1]) * 5)
        if (size < .05) continue
        const X = ux * .55 - uy * m * .8, Y = uy * .55 + ux * m * .8, c = this.tint(b, clamp(q.p + .15), .3 + .4 * q.v)
        this.limb(this.kit.heart, P[k].x, P[k].y, P[k].z, P[k].x + X * size, P[k].y + Y * size, P[k].z + .25 * size, size, c.r, c.g, c.b, .03 + .5 * q.on * q.v * q.f)
      }
    }
    b.frond.set(P, Q, i => { const q = Q[i]; return q.tip * q.w * b.size * (.01 + .032 * q.v * (1.3 - .7 * q.p)) * (Math.abs(Math.round(q.time * 50) % 5) ? 1 : 1.5) * (.35 + .9 * q.f) * (.7 + .75 * q.on) * (1 - i / TRAIL) ** .8 }, (i, c) => { const q = Q[i], held = q.from === Q[0].from; const stem = this.stemDye ||= new T3.Color(); stem.copy(this.plants.leafy(b, q.v)); c.copy(this.tint(b, q.p, .3 + .5 * q.v)).lerp(stem, .3 + .65 * (held ? Math.exp(-q.far * 1.1) : 0)).multiplyScalar(.45 + 1.1 * q.v * Math.max(Math.exp(-q.age * 2), .7 * q.on) * (.3 + .7 * q.f)) })
  }

  // A big moment, by its kind of sound: ferns for harmonics, a fan of feathers for a clear
  // tone, ribs that shut over the scene for pulses, and a swarm for noise.
  arch(big, age, s, now) {
    const kind = big ? big[2].main : 1, on = big && age < ARCH_S
    if (!on || kind !== 1) for (const {bar} of this.arches) bar.o.visible = false
    if (!on) return
    if (kind === 1) this.ferns(big, age)
    else [this.fan, 0, this.ribs, this.swarm][kind].call(this, big, age, s, now)
  }

  // The loudness now of a ninth of the scale.
  ninth(n, now) { let m = 0; for (const b of this.all) for (let k = Math.floor(n / ARCHES * KEYS); k < (n + 1) / ARCHES * KEYS; k += 2) m = Math.max(m, b.K[k * b.S + now]); return m }

  // Feathers spread from behind the source, low sounds at the sides. Each has an eye.
  fan(big, age, s, now) {
    const b = big[2].b, fade = clamp((ARCH_S - age) / 2.2), g = this.kit.leaf, spread = (1 - Math.exp(-age * 8)) * (.35 + .65 * fade)
    this.arches.forEach(({bar, P}, i) => {
      const at = (i - (ARCHES * 2 - 1) / 2) / ARCHES, n = Math.min(ARCHES - 1, Math.floor((1 - Math.abs(at)) * ARCHES)), v = big[3][n], live = this.ninth(n, now), size = big[1] * (.5 + .5 * v) * fade ** .6
      bar.o.visible = size > .06
      if (!bar.o.visible) return
      const L = (6 + 5.5 * v + 1.2 * live) * (.3 + .7 * fade), ds = L / (P.length - 1), p = n / ARCHES, light = .25 + .8 * v * Math.exp(-age * 1.4) + .5 * live
      let x = b.x * .5 + at * 1.2, y = -.1
      P.forEach((q, k) => { const u = k / (P.length - 1), h = at * spread * (1.05 + .55 * u * u) + .05 * live * this.now[(i * 29 + k * 3) % 512] * u; q.set(x, y, b.z * .3 - 5.5 - .06 * Math.abs(i - 8.5) * u); x += Math.sin(h) * ds; y += Math.cos(h) * ds })
      bar.set(P, k => (.075 - .06 * k / P.length) * size, (k, c) => c.setRGB(.8, .7, .5).multiplyScalar(.5 + .3 * light))
      const c = this.tint(b, p, .45).clone(), e = this.accent(b, p, .5).clone(), a0 = Math.floor(big[2].wave)
      for (let k = 10; k < P.length - 1; k++) {
        const u = k / (P.length - 1), q = P[k], o = P[k + 1], l = Math.hypot(o.x - q.x, o.y - q.y) || 1, ax = (o.x - q.x) / l, ay = (o.y - q.y) / l, w = Math.abs(this.D.wave[a0 + k * 11] || 0), long = (.25 + .75 * Math.sin(Math.PI * clamp(u * .8 + .16)) ** 1.5) * (.8 + .5 * live) * size * (.85 + .3 * w), d = u > .86 ? e : c
        for (const m of [1, -1]) { const lx = (ax * .82 - ay * .57 * m) * long, ly = (ay * .82 + ax * .57 * m) * long, r = long * .62; g.raw(lx, ly, .12 * long, 0, 0, r, ly / long * r * 1.25, -lx / long * r * 1.25, 0, q.x, q.y, q.z, d.r, d.g, d.b, light * (.1 + .4 * u)) }
      }
      const q = P[P.length - 4], r = (.24 + .2 * v + .2 * live) * size
      this.kit.cap.raw(r, 0, 0, 0, 0, r * .6, 0, -r, 0, q.x, q.y, q.z + .06, e.r, e.g, e.b, light)
    })
  }

  // Ribs in pairs from the back to the front. Each new start shuts them a little more.
  ribs(big, age, s, now) {
    const b = big[2].b, fade = clamp((ARCH_S - age) / 2)
    let shut = 0
    since(this.events, s, Math.min(age + .01, 1.2), (a, [, sal, e]) => { if (!e.soft) shut += sal * Math.exp(-a * 5) })
    shut = Math.min(1, shut)
    this.arches.forEach(({bar, P}, i) => {
      const n = i >> 1, side = i % 2 ? 1 : -1, v = big[3][n], live = this.ninth(n, now), size = big[1] * (.55 + .45 * v) * fade ** .5
      bar.o.visible = size > .06
      if (!bar.o.visible) return
      const p = n / ARCHES, R = 9.2 - 4.2 * p, L = R * (1.62 + .1 * shut) * (.4 + .6 * fade), ds = L / (P.length - 1), z = -10 + n * 1.25, light = .12 + .5 * v * Math.exp(-age * 2) + .5 * live
      let x = side * R, y = -.4
      P.forEach((q, k) => { const u = k / (P.length - 1), h = Math.PI / 2 - side * .28 + side * (1.35 + .5 * shut + .12 * live) * u ** 1.15; q.set(x, y, z + .7 * Math.sin(u * 2)); x += Math.cos(h) * ds; y += Math.sin(h) * ds })
      const c = this.tint(b, p * .5, .3).clone()
      bar.set(P, k => { const u = k / (P.length - 1); return (.3 - .1 * p) * size * (1 - .75 * u ** 1.5) * (1 + .25 * Math.exp(-u * 14)) }, (k, o) => { const u = k / (P.length - 1); o.setRGB(.82, .74, .58).lerp(c, .15 + .75 * u).multiplyScalar(.35 + light) })
      if (side > 0) { const r = 1.15 * size, q = P[P.length - 1]; this.kit.tone.raw(0, 0, r * 1.1, 0, r, 0, -r, 0, 0, 0, q.y + .25, q.z, c.r, c.g, c.b, light * .4) }
    })
  }

  // A swarm of shells and wings turns over the source, low ones far out and near the water.
  // Loud sound throws it wider.
  swarm(big, age, s, now) {
    const b = big[2].b, fade = clamp((ARCH_S - 1 - age) / 2.2), a0 = Math.floor(big[2].t * this.D.waveRate), top = Math.max(.02, this.peak(this.D, a0, 6000)), turn = at(this.places.gone, s) - at(this.places.gone, big[2].t), live = Array.from({length: ARCHES}, (_, n) => this.ninth(n, now)), grown = 1 - Math.exp(-age * 5), n = fade ? Math.round(620 * big[1]) : 0
    for (let i = 0; i < n; i++) {
      const j1 = (this.D.wave[a0 + i * 13] || 0) / top, j2 = (this.D.wave[a0 + i * 17 + 5] || 0) / top, p = clamp((i + .5) / n + .16 * j2), m = Math.min(ARCHES - 1, Math.floor(p * ARCHES)), w = Math.abs(this.D.wave[a0 + i * 7] || 0) / top, v = .3 + .7 * big[3][m], wing = i % 3 === 0
      const a = p * 19 + (i % 3) * 2.09 + j1 * .9 + turn * (2.3 - 1.2 * p), r = (1.1 + 5.2 * p ** 1.3 + 1.1 * j2) * (.35 + .65 * grown) * (1 + .3 * live[m] * w + .7 * (1 - fade)), y = (.3 + 9.5 * p ** .85) * grown * (.75 + .3 * v) * (.35 + .65 * fade) + .8 * w * live[m] + .4 * Math.sin(a * 2 + turn)
      const x = b.x * .7 + Math.cos(a) * r, z = b.z * .5 - 3 + Math.sin(a) * r * .7, h = (.08 + .24 * w) * (.5 + .6 * v) * fade ** .5 * (1 + .5 * live[m]) * (1.25 - .5 * p), f = Math.sin(turn * 9 + i) * (wing ? .9 : .4), ca = Math.cos(a), sa = Math.sin(a), cf = Math.cos(f), sf = Math.sin(f), c = this.tint(b, .15 + .75 * p, .2 + .5 * live[m])
      // Along the way it goes, and beating.
      ;(wing ? this.kit.wing : this.kit.shard).raw(-sa * h * 1.4, 0, ca * h * 1.4, ca * sf * h, cf * h, sa * sf * h, -ca * cf * h, sf * h, -sa * cf * h, x, y, z, c.r, c.g, c.b, .1 * v * Math.exp(-age * 2) + .5 * live[m] ** 2 * w)
    }
  }

  // Ferns as high as the sky stand up on both sides and meet over the scene, low
  // sounds in the largest pair. Their leaflets are as long as the sound's
  // wave was high at that moment. They uncoil, and coil up again when they go.
  ferns(big, age) {
    const on = true
    this.arches.forEach(({bar, P}, i) => {
      const n = i >> 1, side = i % 2 ? 1 : -1, v = on ? big[3][n] : 0
      bar.o.visible = v > .08
      if (!bar.o.visible) return
      const b = big[2].b, p = n / ARCHES, r = 14.5 - 9.3 * p, fade = clamp((ARCH_S - age) / 3), size = big[1] * (.45 + .55 * v), L0 = r * 1.32 * (.86 + .14 * (1 - Math.exp(-age * 9))), curl = 5.5 * Math.exp(-age * 1.7) + 6 * (1 - fade) ** 2 + .7, a0 = Math.floor(big[2].wave), span = (3 + 16 * p) * this.D.waveRate / (130 * 60 ** p), top = 1 / Math.max(.02, this.peak(this.D, a0, span)), light = .3 + .9 * v * Math.exp(-age * 1.2)
      // On the right what is above 0 in the wave, on the left what is below.
      let own = 0
      for (let k = 0; k < 40; k++) own += Math.max(0, side * (this.D.wave[Math.floor(a0 + k / 40 * span)] || 0)) * top / 40
      own = clamp(own * 3)
      const L = L0 * (.72 + .42 * own), ds = L / (P.length - 1), bend = 1.6 - .55 * own
      let x = b.x * .4 + side * r, y = -.2, z = -5.5 - 3.5 * (1 - p), h = Math.PI / 2
      P.forEach((q, k) => { const u = k / (P.length - 1); q.set(x, y, z); h = Math.PI / 2 + side * (bend * u + curl * u ** 5); x += Math.cos(h) * ds; y += Math.sin(h) * ds; z += .02 * ds })
      const thick = (.05 + .16 * (1 - p)) * size * fade ** .7
      bar.set(P, k => { const u = k / (P.length - 1); return thick * (1 - .82 * u) * (1 + .13 * Math.cos(k * 2.1)) }, (k, c) => c.copy(this.tint(b, p * .5, .05)).multiplyScalar(.5 + .4 * light))
      const c = this.tint(b, p, .45), g = this.kit.leaf
      for (let k = 6; k < P.length - 2; k++) {
        const u = k / (P.length - 1), q = P[k], o = P[k + 1], tx = o.x - q.x, ty = o.y - q.y, tl = Math.hypot(tx, ty) || 1, ax = tx / tl, ay = ty / tl, w = Math.max(0, side * (this.D.wave[Math.floor(a0 + u * span)] || 0), side * (this.D.wave[Math.floor(a0 + u * span * .5)] || 0) * .7) * top
        const long = r * (.05 + .17 * w) * Math.sin(Math.PI * clamp(u * .92 + .06)) ** .7 * size * fade ** .6 / (1 + .25 * curl * u ** 3), m = long * 1.1
        // Out from the stem to both sides, and a little forward.
        for (const s of [1, -1]) { const lx = (ax * .5 - ay * .8 * s) * long, ly = (ay * .5 + ax * .8 * s) * long, lz = .35 * long, ll = Math.hypot(lx, ly, lz), nx = -lz * lx / ll / ll, ny = -lz * ly / ll / ll, nz = (lx * lx + ly * ly) / ll / ll, nl = Math.hypot(nx, ny, nz), X = lx / ll, Y = ly / ll, Z = lz / ll, A = nx / nl, B = ny / nl, C = nz / nl; g.raw(lx, ly, lz, A * m, B * m, C * m, (Y * C - Z * B) * m * 1.5, (Z * A - X * C) * m * 1.5, (X * B - Y * A) * m * 1.5, q.x, q.y, q.z, c.r, c.g, c.b, light * (.12 + .5 * w)) }
      }
    })
  }

  // A star for each start so far. It shines again when a start has its pitch.
  night(s) {
    const S = this.stars, c = this.c, m = this.m ||= new T3.Matrix4(), now = []
    since(this.events, s, .8, (age, [, sal, e]) => { if (!e.soft) now.push([e, sal * Math.exp(-age * 5)]) })
    let n = 0
    for (let i = this.events.length - 1; i >= 0 && n < 400; i--) {
      const [t, sal, e] = this.events[i], age = s - t
      if (age < 0 || e.soft || sal < .1) continue
      let shine = 0
      for (const [q, v] of now) if (q.b === e.b && Math.abs(q.place - e.place) < .02) shine = Math.max(shine, v)
      const a = -Math.PI / 2 + clamp(e.b.x * .06, -.5, .5) + ((e.notes[0]?.[0] ?? 6) % 12 / 12 - .46) * 1.5 + (e.tonal - .5) * .3, h = .1 + e.place * .62, r = 50, z = (.045 + .16 * sal) * (1 + 1.4 * shine) * clamp(age * 5)
      m.makeScale(z, z, z).setPosition(Math.cos(a) * Math.cos(h) * r, Math.sin(h) * r, Math.sin(a) * Math.cos(h) * r)
      S.setMatrixAt(n, m)
      S.setColorAt(n++, c.copy(e.b.dye).lerp(this.white ||= new T3.Color('#fff'), .55).multiplyScalar((.35 + .65 * Math.exp(-age / 14)) * (.4 + .6 * sal) + 2 * shine))
    }
    S.count = n
    S.instanceMatrix.needsUpdate = S.instanceColor.needsUpdate = true
  }

  // Sky, light, haze and view.
  place(s, t, big, after) {
    const L = this.loom, cam = L.camera, U = this.sky.material.uniforms, m = this.mood, sum = m.reduce((a, q) => a + q[t], 0), mix = (k, c) => { c.setRGB(0, 0, 0); MOOD.forEach((q, i) => { const w = m[i][t] / sum; c.r += q[k].r * w; c.g += q[k].g * w; c.b += q[k].b * w }); return c }
    let light = 0, far = 0
    MOOD.forEach((q, i) => { light += q.light * m[i][t] / sum; far += q.far * m[i][t] / sum })
    mix('top', U.top.value); mix('low', U.low.value); mix('sun', this.sun.color)
    // A start lights the sky over its source, a low or a big one all of it.
    const glow = U.glow.value.setRGB(0, 0, 0)
    let wide = 0, x = 0
    since(this.events, s, 1.2, (age, [, sal, e]) => { const v = sal * sal * Math.exp(-age * 4.5) * (.08 + .42 * clamp(1 - e.place * 2.6)); glow.r += e.b.dye.r * v; glow.g += e.b.dye.g * v; glow.b += e.b.dye.b * v; if (v > wide) { wide = v; x = e.b.x } })
    const flood = big ? big[1] * Math.exp(-after * .75) * (1 - Math.exp(-after * 60)) : 0
    if (flood > .01) { const d = big[2].b.dye; glow.r += d.r * flood * .34; glow.g += d.g * flood * .34; glow.b += d.b * flood * .34 }
    // Dark and blue while the sound is low, light while it is high.
    const day = this.places.day[t], water = this.places.water, loud = Math.max(...this.D.bands.slice(0, 2).map(b => b[Math.min(b.length - 1, Math.floor(s * RATE))] || 0))
    light *= .6 + .65 * day
    U.top.value.multiplyScalar(.6 + .7 * day); U.low.value.multiplyScalar(.7 + .5 * day)
    Object.assign(this.water.mesh.material.uniforms.rough, {value: water.rough * (.35 + .9 * loud)})
    this.water.mesh.material.uniforms.ice.value = water.ice
    this.water.mesh.material.uniforms.time.value = at(this.places.gone, s) * 1.4
    U.from.value.set(x * .08, 0, -1).normalize()
    U.time.value = s
    U.cloud.value = clamp(.25 + .6 * (m[2][t] + m[3][t]) / sum + .3 * m[6][t] / sum)
    U.wide.value = clamp(wide * 1.6 + flood)
    this.sun.intensity = 2.1 * light * (1 + .5 * flood)
    this.front.intensity = .75 * light
    this.front.color.copy(this.sun.color)
    this.scene.environmentIntensity = .3 * light + .3 * flood
    const haze = this.scene.fog.color.copy(U.low.value)
    haze.r += glow.r * .3; haze.g += glow.g * .3; haze.b += glow.b * .3
    this.water.haze.copy(U.low.value)
    this.water.glow.copy(glow)
    this.water.from.copy(U.from.value)
    const half = Math.tan(cam.fov / 2 * Math.PI / 180), w = this.way, f = L.follow ? {x: at(w.x, s), z: at(w.z, s), near: at(w.near, s)} : {x: 0, z: 0, near: 0}, pull = L.follow && big ? .3 * big[1] * (1 - Math.exp(-after / .6)) * Math.exp(-after / 3) : 0
    let d
    const room = this.all.length < 2 ? 4.6 : this.all.length === 2 ? 5.6 : 6.2, d0 = Math.max(room * .85 / half, room / half / cam.aspect) * (L.follow ? far : 1) * (1 - f.near) * (1 + pull), up = clamp(.27 + (L.lift - .3) + .1 * pull, .05, 1.5), turn = L.turn + f.x * .02
    // Further away while a source that stands out would be cut off at the side.
    d = d0
    if (L.follow) for (const b of this.all) {
      const need = (Math.abs(b.x - f.x) + b.size * 1.05) / (half * cam.aspect * .94) + (b.z - f.z) * Math.cos(up)
      d = Math.max(d, lerp(d0, need, clamp(at(b.heat, s) * 6)))
    }
    d *= L.zoom()
    cam.position.set(f.x + Math.sin(turn) * Math.cos(up) * d, Math.sin(up) * d + .3, f.z + Math.cos(turn) * Math.cos(up) * d)
    cam.lookAt(f.x, 1.9 + 1.4 * pull, f.z)
    // As far as the water goes, or the horizon is cut off.
    if (cam.far !== 1000) { cam.far = 1000; cam.updateProjectionMatrix() }
    cam.updateMatrixWorld()
    this.sky.position.set(cam.position.x, 0, cam.position.z)
    this.stars.position.set(cam.position.x, cam.position.y, cam.position.z)
    this.scene.fog.near = d + 2
    this.scene.fog.far = d + 34
    this.water.mesh.material.uniforms.fog.value.set(d + 10, 170, 0, 0)
  }

  peak(D, a, span) { let m = 0; const step = Math.max(1, Math.floor(span / 60)); for (let i = a; i < a + span; i += step) m = Math.max(m, Math.abs(D.wave[i] || 0)); return m }

  // A bar from one point to another.
  bar(kit, a, b, w, r = 1, g = 1, bl = 1, light = 0, h = w) {
    const x = b.x - a.x, y = b.y - a.y, z = b.z - a.z, l = Math.hypot(x, y, z) || 1, o = Math.hypot(x, z) || 1, nx = -z / o, nz = x / o
    kit.raw(x, y, z, -nz * y / l * h, (nz * x - nx * z) / l * h, nx * y / l * h, nx * w, 0, nz * w, a.x, a.y, a.z, r, g, bl, light)
  }

  render() {
    const r = this.loom.r, w = r.domElement.width, h = r.domElement.height
    if (!this.show) {
      this.show = new T3.EffectComposer(r, new T3.WebGLRenderTarget(w, h, {type: T3.HalfFloatType, samples: 4}))
      this.show.setPixelRatio(1)
      this.show.addPass(new T3.RenderPass(this.scene, this.loom.camera))
      this.show.addPass(this.bloom = new T3.UnrealBloomPass(new T3.Vector2(w, h), .16, .35, 1))
      this.show.addPass(new T3.OutputPass())
    }
    if (this.w !== w || this.h !== h) { this.w = w; this.h = h; this.show.setSize(w, h) }
    r.shadowMap.needsUpdate = true
    this.show.render()
  }
}

function loom_tag(loom, s, dye) {
  const t = loom.tag(s.name, false, dye)
  t.insertAdjacentHTML('afterbegin', icon(s))
  t.classList.add('echo')
  return t
}
