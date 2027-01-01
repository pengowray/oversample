// The garden: a dark water under a sky, where each sound that stands out makes one thing
// that stands out, at that moment. research/salience/README.md says how it came about.
//
// How much a start stands out: how strong it is, less when the same source did much the
// same a moment ago, more after a silence, and next to what else is heard. That sets the
// size, light and life of what it makes. The rest stays calm.
//
// A kind of sound looks and moves in one way, in every recording:
//   a pitch      a vine in the air, as high as the pitch, drawn as it is heard, with a
//                leaf every 0.1 s
//   harmonics    antlers that stand up, and larger leaves on the vine
//   pulses       barnacles that jump up
//   noise        sea urchin spines, and bits of shell that fly and fall
//   a low start  a swell that lifts everything, and light in the sky
//   notes at the same time   arms out of a flower of music (plants.js)
//   a sound that comes back   a water lily near the plant, for each such sound (again.js)
//   an even rhythm   the plant sinks before the next sound is due, and comes up with it
//   a slide      the branches of the horsetail at that frequency point up or down (scale.js)
//   far away     further back and in the haze
//   a chord      its colour in the aurora: now in the middle, and the last 8 s to both sides.
//                Chords with notes in common have colours that are near each other (chords.js)
//   an echo      more waves behind each ring on the water, for as long as the echo lasts
//   left or right   where a start is heard in a stereo sound: its ring goes out further and its
//                parts are higher on that side, and its pieces fly there. A plant leans to where
//                its last starts were heard. All frequencies together are the glints on the water
//                (glints.js)
//   a frequency  bands in the colours of resistors: three on a petal, a leaf or a string, one
//                at the foot of a part of a ring (`BANDS` in kit.js). The horsetail at the left
//                (scale.js) has the same colours at its joints
// Low is wide, dark and near the water. High is thin, pale and up in the air. The
// colour is the kind of source: gold birds, coral people, violet music, green insects,
// blue weather. Instruments that are told apart are blue violet to rose (players.js).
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
// earlier models (research/salience/model_echo.py), and the grain is made here, in `surface`.
//
// follow.js works everything out from the sound up to the moment shown, and a moment always
// has the same picture.
import * as T3 from './three-0.188.min.js'
import {BANDS, Bar, Copies, KEYS, LOW_KEY, RATE, ROWS, TAU, V, Water, at, clamp, dyeOf, hzOfKey, lerp, markOf, since} from './kit.js'
import {lilies} from './again.js'
import {NEAR, chordAt, chordDye} from './chords.js'
import {FPS, Follow, S, T, WAVE_RATE, hasNotes} from './follow.js'
import {Glints} from './glints.js'
import {Places} from './places.js'
import {MOST, Plants, formOf} from './plants.js'
import {partsOf, plantAt, tilt} from './point.js'
import {Horsetail} from './scale.js'

// How much of the colour of the haze the farthest source has.
const HAZE = .5
// How far the top of a plant goes to the side for its height, when all its starts are heard there.
const TILT = .5
// How long there is a star for a start.
const STARS_S = 9
// How much of the harmony is in the sky.
const AURORA_S = 8
const TRAIL = 130, TRAIL_S = 2.6, ARCHES = 9, ARCH_S = 6
// The part of a ring for each kind, when the sound is low and when it is high.
const PARTS = [['tone', 'tone_high'], ['stack_low', 'stack'], ['pulses', 'pulses_high'], ['noise', 'noise_high']]
const mirror = x => 1 - Math.abs(2 * (x - Math.floor(x)) - 1)
const high = p => .55 + 3.9 * p

// The mood of each of BirdNET's 10 kinds of recording: the top of the sky, the horizon,
// the light and its strength, and how far away the view is.
const MOOD = [
  ['#04070d', '#0f3029', '#bfe8c4', .8, .8], // insects: a warm night, near
  ['#17114a', '#c99a62', '#ffdfae', 1.7, 1], // music: gold under violet
  ['#060b12', '#22394a', '#b9d6e6', .9, 1.1], // rain or hiss: grey blue
  ['#070b1f', '#2b3767', '#a9bbff', 1.15, 1.2], // low rumble: a deep blue night, wide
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
// How much cloud there is in a direction of the sky, `h` high.
const LUMP = `
float bank(vec3 p){ float a = 0., k = .55; for (int i = 0; i < 5; i++) { a += k * grainAt(p); p = p * 2.07 + 3.1; k *= .5; } return a; }
float lumpAt(vec3 d, float h){ vec3 p = vec3(d.x, 0., d.z) / (h + .16) * vec3(1.1, 1., 1.5) + vec3(time * .012, time * .006, 0.); return bank(p + .7 * bank(p * 1.7)); }`
// A surface seen from its edge has no slope: a division by 0 there would be one pixel that
// the bloom spreads over the picture.
const BUMP = `
vec3 bumped(vec3 n, vec3 at, float h, float face){ vec3 sx = dFdx(at), sy = dFdy(at), r1 = cross(sy, n), r2 = cross(n, sx); float det = dot(sx, r1) * face; vec3 q = abs(det) * n - sign(det) * (dFdx(h) * r1 + dFdy(h) * r2); float l = dot(q, q); return l > 1e-24 && l < 1e24 ? q / sqrt(l) : n; }`
// A pixel without a value (a glint on a surface seen from its edge can divide by 0) gets that
// of one beside it, and none is brighter than 40. The bloom would spread it over the picture.
const whole = shader => {
  const read = /texture2D\(\s*tDiffuse,\s*vUv\s*\)/, out = shader.replace(read, 'wholeAt()')
  if (out === shader) console.error('garden: the pass has another shader now')
  return out.replace('void main', `
    bool isWhole(vec4 c){ return c.r >= 0. && c.g >= 0. && c.b >= 0. && c.r < 6e4 && c.g < 6e4 && c.b < 6e4; }
    vec4 wholeAt(){ vec4 c = texture2D(tDiffuse, vUv); if (!isWhole(c)) c = texture2D(tDiffuse, vUv + vec2(.0016, .0009)); if (!isWhole(c)) c = texture2D(tDiffuse, vUv - vec2(.0032, .0018)); return isWhole(c) ? min(c, vec4(40.)) : vec4(0., 0., 0., 1.); }
    void main`)
}
// How the surface of each part is grained: how fine along x, y and z of the part, how
// deep, whether it has the veins of a leaf, and where its bare foot ends. Bone, horn, shell and leaf have their
// grain along the way they grow.
// Where a part has the marks of its frequency, from its foot (0) to its tip (1), and how many
// of the three. A part of a ring is too small for more than the first. The last number: 0 for
// a part that is long along x, 1 along y.
const MARKS = {
  ...Object.fromEntries(['tone', 'stack', 'pulses', 'noise', 'tone_high', 'stack_low', 'pulses_high', 'noise_high'].map(k => [k, [.04, .3, 1]])),
  ...Object.fromEntries(['tone', 'stack', 'pulses', 'noise'].flatMap(k => [['petal_' + k, [.6, .86, 3]], ['broad_' + k, [.62, .84, 3]]])),
  floret: [.1, .52, 3], sword: [.58, .84, 3], stem: [.1, .9, 3, 0], anther: [-.4, .4, 3, 0], pod: [-.6, -.2, 3], blade: [.08, .92, 3], pinna: [.5, .84, 3], trumpet: [.34, .64, 3], sheath: [0, .62, 1, 1], bract: [.6, .8, 3], pitcher: [.34, .6, 3, 1], club: [.4, .75, 3, 1], cup: [.5, .8, 1, 1],
}
const GRAIN = {
  tone: [[5, 24, 24], .05, 0, [.1, .7]], stack: [[30, 3.5, 30], .06, 0, [.1, .75]], pulses: [[13, 26, 13], .06, 0, [.1, .55]], noise: [[44, 3, 44], .05, 0, [.05, .7]], shard: [[11, 30, 11], .05],
  link: [[9, 4, 4], .16], twig: [[7, 5, 5], .2], cap: [[26, 26, 26], .05], core: [[16, 9, 16], .06, 0, [0, .3]],
  tone_high: [[3, 22, 3], .03, 0, [0, .3]], stack_low: [[7, 26, 7], .06, 0, [0, .8]], pulses_high: [[22, 22, 22], .05, 0, [0, .5]], noise_high: [[24, 5, 24], .06, 0, [0, .5]], wing: [[5, 5, 34], .03],
  pad: [[7, 3, 7], .02, 1], sedge: [[30, 4, 30], .04, 0, [0, .16]], trunk: [[60, 9, 60], .3, 0, [-2, -1]], terrace: [[7, 22, 7], .05, 0, [-2, -1]], anemone: [[13, 5, 13], .03, 0, [.05, .4]], fanworm: [[9, 24, 9], .03, 0, [.1, .5]], seafan: [[26, 14, 26], .05, 0, [0, .3]], lettuce: [[5, 5, 5], .025], cotton: [[20, 20, 20], .02, 0, [.1, .6]], pitcher: [[22, 5, 22], .03], knees: [[12, 5, 12], .12, 0, [-2, -1]], snag: [[26, 7, 26], .16, 0, [-2, -1]], basalt: [[9, 22, 9], .1, 0, [-2, -1]], leaning: [[9, 22, 9], .1, 0, [-2, -1]], pillows: [[8, 14, 8], .12, 0, [-2, -1]], lily: [[7, 7, 7], .02], arrowhead: [[7, 7, 7], .02], strings: [[8, 8, 8], .02, 0, [-2, -1]], starwort: [[9, 9, 9], .02], crystals: [[5, 3, 5], .03, 0, [-2, -1]], rime: [[14, 14, 14], .03, 0, [-2, -1]], geyser: [[9, 16, 9], .06, 0, [-2, -1]], shelf: [[7, 26, 7], .05, 0, [-2, -1]], stair: [[7, 22, 7], .05, 0, [-2, -1]], twin: [[50, 8, 50], .26, 0, [-2, -1]], pads: [[8, 3, 8], .02], floes: [[3, 3, 3], .04, 0, [-2, -1]], spawn: [[8, 8, 8], .03, 0, [-2, -1]], ice: [[3, 3, 3], .04, 0, [-2, -1]],
  petal_tone: [[4, 3, 60], .025, 1, [0, .24]], petal_stack: [[5, 3, 46], .03, 1, [0, .24]], petal_pulses: [[22, 3, 30], .05, 0, [0, .24]], petal_noise: [[3, 3, 70], .04, 1, [0, .2]], broad_tone: [[3, 3, 34], .02, 1, [0, .22]], broad_stack: [[3, 3, 34], .025, 1, [0, .22]], broad_pulses: [[9, 3, 26], .03, 1, [0, .22]], broad_noise: [[2.4, 3, 46], .03, 1, [0, .2]], leaf: [[6, 3, 40], .04, 1], heart: [[5, 3, 26], .03, 1],
  stem: [[5, 9, 9], .04, 0, [-2, -1]], floret: [[5, 26, 26], .025, 0, [0, .3]], tuft: [[9, 9, 9], .02], sword: [[5, 5, 46], .05, 0, [0, .14]], bract: [[4, 3, 34], .035, 1, [0, .1]], pod: [[22, 6, 22], .05, 0, [-.74, -.45]], seed: [[9, 20, 9], .05], penny: [[5, 3, 5], .025], blade: [[2, 9, 40], .03], pinna: [[4, 3, 40], .03, 1, [0, .1]], trumpet: [[4, 24, 24], .025, 0, [0, .22]], cane: [[34, 3, 34], .06, 0, [-2, -1]], sheath: [[30, 5, 30], .04], needle: [[14, 9, 9], .04, 0, [-2, -1]],
  spathe: [[26, 4, 26], .03], club: [[26, 40, 26], .06, 0, [-2, -1]], anther: [[9, 26, 26], .05, 0, [-2, -1]], cup: [[22, 4, 22], .03],
}
// All surfaces have the same two shaders, and their numbers as uniforms: a shader for each
// took the page 4 s to compile.
const surface = (name, leaf) => {
  const [f, deep, veins = 0, bare = [-2, -1]] = GRAIN[name], marks = MARKS[name] || [0, 1, 0], along = marks[3] ?? (leaf ? 0 : 1), m = new T3.MeshPhysicalMaterial({color: '#fff', roughness: leaf ? .5 : .46, metalness: 0, clearcoat: leaf ? .25 : .35, clearcoatRoughness: .35, sheen: leaf ? .5 : 0, vertexColors: true, ...(leaf && {side: T3.DoubleSide})})
  m.onBeforeCompile = s => {
    Object.assign(s.uniforms, {uFine: {value: new T3.Vector3(...f)}, uDeep: {value: new T3.Vector2(deep, veins)}, uBare: {value: new T3.Vector2(...bare)}, uMark: {value: new T3.Vector4(...marks.slice(0, 3), along)}, uBands: {value: BANDS}})
    s.vertexShader = s.vertexShader.replace('#include <common>', '#include <common>\nattribute float light, mark; varying float vLight, vBig, vMark; varying vec3 vOn;').replace('#include <begin_vertex>', '#include <begin_vertex>\nvLight = light; vMark = mark; vOn = position; vBig = min(length(instanceMatrix[0].xyz), length(instanceMatrix[1].xyz));')
    s.fragmentShader = s.fragmentShader.replace('#include <common>', `#include <common>\nvarying float vLight, vBig, vMark; varying vec3 vOn; uniform vec4 uMark; uniform vec3 uFine, uBands[10]; uniform vec2 uDeep, uBare; float gGrain, gFine, gMark; vec3 gBand;${NOISE}${BUMP}`)
      .replace('#include <color_fragment>', `#include <color_fragment>
        vec3 g = vOn * uFine;
        // Grain finer than a pixel is left out, or it flickers.
        gFine = 1. - smoothstep(.35, 1.1, length(fwidth(g)));
        gGrain = mix(.5, .65 * grainAt(g) + .35 * grainAt(g * 2.3), gFine);
        if (uDeep.y > 0.) { float vein = pow(1. - abs(fract((vOn.x - abs(vOn.z) * 1.2) * 8.) - .5) * 2., 5.) * smoothstep(.0, .05, abs(vOn.z)) + 1. - smoothstep(.0, .03, abs(vOn.z)); gGrain = clamp(gGrain * .7 + .5 * vein * gFine, 0., 1.); }
        // The colour of the source comes in towards the tips. The foot is bare horn, bone or shell.
        float foot = 1. - smoothstep(uBare.x, uBare.y, vOn.${leaf ? 'x' : 'y'});
        diffuseColor.rgb = mix(diffuseColor.rgb, vec3(.86, .7, .47) * (.25 + .75 * max(diffuseColor.r, max(diffuseColor.g, diffuseColor.b))), foot * .72);
        diffuseColor.rgb *= mix(.42, 1.35, gGrain);
        // The marks of the frequency, across the part. They don't glow with it, so that
        // their colours stay as they are.
        gMark = 0.; gBand = vec3(0.);
        if (vMark >= 1. && uMark.z > 0.) {
          float u = (mix(vOn.x, vOn.y, uMark.w) - uMark.x) / (uMark.y - uMark.x), edge = .5 * fwidth(u) + .01, code = floor(vMark), on = min(1., fract(vMark) * 1.6);
          for (int i = 0; i < 3; i++) {
            if (float(i) >= uMark.z) break;
            float w = uMark.z > 1. ? .13 : .5, mid = uMark.z > 1. ? .13 + .37 * float(i) : .5, k = on * (1. - smoothstep(w - edge, w + edge, abs(u - mid)));
            if (k > gMark) { gMark = k; gBand = uBands[int(mod(floor(code / (i == 0 ? 100. : i == 1 ? 10. : 1.) + .001), 10.))]; }
          }
          diffuseColor.rgb = mix(diffuseColor.rgb, gBand * mix(.75, 1.1, gGrain), gMark * .94);
        }`)
      .replace('#include <normal_fragment_maps>', `#include <normal_fragment_maps>\nnormal = bumped(normal, -vViewPosition, gGrain * uDeep.x * vBig * gFine, faceDirection);`)
      .replace('#include <emissivemap_fragment>', 'totalEmissiveRadiance += vColor.rgb * vLight * (1. - .8 * foot) * (1. - gMark) * mix(.35, 1.45, gGrain) + gBand * gMark * .22;')
  }
  m.customProgramCacheKey = () => 'surface ' + leaf
  return m
}

// A round vine whose points are given again for each frame, with ridges along it.
const WIDTH = 10, AROUND = Array.from({length: WIDTH + 1}, (_, j) => { const v = j / WIDTH * 2 - 1; return [v, Math.cos(v * Math.PI), Math.sin(v * Math.PI)] })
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
    const A = this.g.attributes, p = A.position.array, n = A.normal.array, q = A.color.array, u = A.on.array, c = this.c ||= new T3.Color(), d = this.d ||= V(), a = this.a ||= V(), b = this.b ||= V()
    let k = 0, h = 0
    for (let i = 0; i < this.points; i++) {
      d.subVectors(P[Math.min(this.points - 1, i + 1)], P[Math.max(0, i - 1)]).normalize()
      a.set(0, 0, 1).cross(d).normalize(); b.crossVectors(d, a)
      const r = wide(i)
      dye(i, c)
      for (let j = 0; j <= WIDTH; j++, k += 3, h += 2) {
        const [v, X, Y] = AROUND[j]
        n[k] = a.x * X + b.x * Y; n[k + 1] = a.y * X + b.y * Y; n[k + 2] = a.z * X + b.z * Y
        p[k] = P[i].x + n[k] * r; p[k + 1] = P[i].y + n[k + 1] * r; p[k + 2] = P[i].z + n[k + 2] * r
        q[k] = c.r; q[k + 1] = c.g; q[k + 2] = c.b
        u[h] = Q[i].time; u[h + 1] = v
      }
    }
    for (const x in A) A[x].needsUpdate = true
  }
}

// How light the sky at the horizon and what stands in the water are at least, about.
const NIGHT = .05, LEAST = 1
// How much of the light of a start there is for someone who wants less motion.
const CALM = .3

// ---- the scene ----

export class Garden {
  // `stage`: the canvas and the view (stage.js). `parts`: the models, from parts.glb.
  constructor(stage, parts) {
    // What is worked out from the sound (follow.js).
    this.sound = new Follow(this)
    this.stage = stage
    const S = this.scene = new T3.Scene()
    S.fog = new T3.Fog('#07080c', 14, 46)
    S.environment = stage.light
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
      uniforms: {top: {value: new T3.Color()}, low: {value: new T3.Color()}, glow: {value: new T3.Color()}, from: {value: V(0, 0, -1)}, wide: {value: 0}, cloud: {value: 0}, time: {value: 0}, chords: {value: null}, music: {value: 0}, lumps: {value: null}, soft: {value: V()}},
      vertexShader: 'varying vec3 way; void main(){ way = position; gl_Position = projectionMatrix * modelViewMatrix * vec4(position, 1.); }',
      fragmentShader: `uniform vec3 top, low, glow, from; uniform float wide, cloud, time, music; uniform sampler2D chords, lumps; uniform vec3 soft; varying vec3 way;${NOISE}
        ${LUMP}
        void main(){
          vec3 d = normalize(way); float h = max(0., d.y);
          vec3 c = mix(low, top, 1. - exp(-h * 5.2));
          // Light over the source, and all along the horizon.
          float a = max(0., dot(normalize(vec3(d.x, 0., d.z)), from));
          // Cloud in long banks, lit from below by the horizon and by the sound.
          float lump = h > 0. ? soft.z > 0. ? texture2D(lumps, gl_FragCoord.xy * soft.xy).r : lumpAt(d, h) : 0., thick = smoothstep(.72 - .34 * cloud, 1.02 - .2 * cloud, lump) * smoothstep(0., .1, h);
          c = mix(c, mix(low * 1.25, top * .55, smoothstep(.55, 1.05, lump)) + glow * .5, thick * .8);
          c += glow * (exp(-h * mix(9., 2.2, wide)) * (.25 + .75 * pow(a, 6.))) * (1. + .8 * thick);
          // The aurora: now in the middle, and ${AURORA_S} s ago at the sides. Its foot is as high as the
          // bass, and each ray as bright and as long as that moment was loud.
          if (music > .01) {
            float u = abs(atan(d.x, -d.z) + .02 * sin(h * 21.)) / .82;
            if (u < 1.) {
              vec4 q = texture2D(chords, vec2(u, .5)), w = texture2D(chords, vec2(u + .012, .5));
              float foot = .01 + .045 * mix(q.a, w.a, .5), up = h - foot, l = max(q.r, max(q.g, q.b));
              float on = music * (1. - u * u) * smoothstep(-.007, .007, up) * exp(-max(0., up) / (.02 + .1 * l));
              // Over a bright sky it would be white: it takes some of that away.
              c = c * (1. - .6 * on * min(1., l * 2.)) + 1.25 * q.rgb * on;
            }
          }
          // A dither, or dark skies have steps.
          c += (fract(sin(dot(gl_FragCoord.xy, vec2(12.9898, 78.233))) * 43758.5453) - .5) * .004;
          gl_FragColor = vec4(max(c, 0.), 1.);
        }`,
    }))
    // One pixel for each frame: the colour of its chord, as bright as it is loud, and how high
    // the lowest note is.
    this.rays = new T3.DataTexture(new Float32Array(AURORA_S * FPS * 4), AURORA_S * FPS, 1, T3.RGBAFormat, T3.FloatType)
    this.rays.magFilter = this.rays.minFilter = T3.LinearFilter
    this.sky.material.uniforms.chords.value = this.rays
    this.chords_ = new Map()
    // After all that hides it, as the water: what is hidden takes no work then.
    this.sky.renderOrder = 2
    this.sky.frustumCulled = false
    // Larger than the water, or the water far away has no sky to reflect.
    this.sky.scale.setScalar(16)
    S.add(this.sky)
    // The same sky with the amount of cloud only, for a small picture (`lumps`).
    const u = this.sky.material.uniforms, veil = new T3.Mesh(this.sky.geometry, new T3.ShaderMaterial({
      side: T3.BackSide, depthWrite: false, depthTest: false, fog: false, uniforms: {time: u.time}, vertexShader: this.sky.material.vertexShader,
      fragmentShader: `uniform float time; varying vec3 way;${NOISE}${LUMP} void main(){ vec3 d = normalize(way); gl_FragColor = vec4(d.y > -.02 ? lumpAt(d, max(0., d.y)) : 0., 0., 0., 1.); }`,
    }))
    veil.frustumCulled = false
    veil.scale.copy(this.sky.scale)
    this.veil = new T3.Scene()
    this.veil.add(veil)
    this.lumps = new T3.WebGLRenderTarget(4, 4, {type: T3.HalfFloatType, depthBuffer: false})
    this.water = new Water(S, 0)
    this.water.mesh.scale.set(16, 1, 16)
    this.water.mesh.renderOrder = 1
    this.stars = new T3.InstancedMesh(new T3.SphereGeometry(1, 8, 6), new T3.MeshBasicMaterial({fog: false}), 400)
    this.stars.frustumCulled = false
    this.stars.setColorAt(0, new T3.Color('#fff'))
    S.add(this.stars)
    this.lights = Array.from({length: 4}, () => { const l = new T3.PointLight('#fff', 0, 16, 1.1); S.add(l); return l })
    this.arches = Array.from({length: ARCHES * 2}, () => ({bar: new Bar(S, 56, 7), P: Array.from({length: 56}, () => V())}))
    const most = {tone: 2600, stack: 2600, pulses: 2600, noise: 3000, link: 5000, petal_tone: 520, petal_stack: 520, petal_pulses: 520, petal_noise: 520, broad_tone: 160, broad_stack: 60, broad_pulses: 60, broad_noise: 60, core: 12, cap: 900, shard: 2200, wing: 1600, twig: 2400, leaf: 3000, heart: 400, pad: 24, tone_high: 1600, stack_low: 1600, pulses_high: 1600, noise_high: 1600, ...MOST}
    this.kit = Object.fromEntries(parts.filter(o => most[o.name]).map(o => [o.name, new Copies(S, o, most[o.name], {tint: surface(o.name, false), petal: surface(o.name, true), pollen: new T3.MeshStandardMaterial({color: '#ffd76a', roughness: .8, emissive: '#5a3a08'})})]))
    this.places = new Places(S, parts, surface)
    this.plants = new Plants(this)
    this.scale = new Horsetail(this)
    this.glints = new Glints(S)
    this.sound.reset()
  }

  // What follow.js calls.
  begin(f) { this.places.reset(f); this.chords_.clear() }
  more(a, b, from, to) { this.places.add(this.sound, a, b, from, to) }
  room(l) { this.places.room(l); this.plants.room(l) }

  // What a new source has in the scene, and what goes with it.
  dress(b) {
    b.dye = dyeOf(b.s)
    b.hsl = b.dye.getHSL({})
    b.other = null
    b.form = formOf(b.s, this.sound.D.slower)
    b.frond = new Frond(this.scene, TRAIL)
    b.points = Array.from({length: TRAIL}, () => V())
    b.o = {position: V()}
    b.tag = this.stage.tag(b.s, b.dye)
  }

  // It has another name from `at` on, in s of the whole sound, and gets its colour. A plant of
  // another form comes up where the old one goes down.
  named(b, at) { const form = formOf(b.s, this.sound.D.slower); b.other = {at, from: {...b.hsl}, to: dyeOf(b.s).getHSL({}), form, was: b.other?.form || b.form}; b.tag && this.stage.dye(b.tag, dyeOf(b.s)) }

  leave(b) {
    b.frond.o.removeFromParent()
    b.frond.g.dispose()
    b.frond.o.material.dispose()
    b.tag?.remove()
  }

  // A colour of a source: low is dark and full, high is pale. `dim`: less of it for a
  // source that does not stand out now.
  // One that is far away is in the haze.
  tint(b, p, v) { return this.c.setHSL((b.hsl.h + (p - .4) * .16 + 1) % 1, clamp(b.hsl.s * (1.12 - .35 * p) * (.55 + .45 * this.dim)), clamp(.2 + .26 * p + .22 * v)).multiplyScalar(this.dim).lerp(this.scene.fog.color, HAZE * (b.far || 0)) }

  // The other colour of a source, across the wheel, for the heads of its stamens.
  accent(b, p, v) { return this.c.setHSL((b.hsl.h + .4 + p * .14) % 1, clamp(b.hsl.s * .72 * (.55 + .45 * this.dim)), clamp(.3 + .16 * p + .22 * v)).multiplyScalar(this.dim).lerp(this.scene.fog.color, HAZE * (b.far || 0)) }

  // How far each semitone is on as a note, while the notes are known (`notes_`, see app.js).
  // Between them is what the instruments sound like: the overtones of each note.
  sounding(s) {
    const N = this.notes_, t = s + this.sound.D.base, on = this.on_ ||= new Float32Array(KEYS)
    this.noted = null
    if (!N || t < N.from || t > N.to + .3) return
    let any = 0
    on.fill(0)
    for (let i = 0; i < N.all.length; i += 4) {
      const [from, to, midi] = N.all.subarray(i, i + 3), k = midi - LOW_KEY
      if (k < 0 || k >= KEYS || from > t + .02 || to < t - .6) continue
      on[k] = Math.max(on[k], t <= to ? 1 : Math.exp((to - t) / .12))
      any = Math.max(any, on[k])
    }
    if (any > .2) { for (let k = 0; k < KEYS; k++) on[k] = lerp(1, .3 + .7 * on[k], any); this.noted = on }
  }

  // The marks of a semitone, as much of them as it is loud.
  mark(k, on) { return markOf(hzOfKey(k) * this.sound.D.slower, on) }

  // `time`: seconds into the whole sound, `ready` at most.
  draw(time) {
    const D = this.sound.D, L = this.stage, K = this.kit
    if (!this.sound.done) return
    this.c ||= new T3.Color()
    this.scene.environment = L.light
    this.dim = 1
    const s = clamp(time - D.base, 0, (this.sound.done - 1) / RATE), now = Math.min(this.sound.done - 1, Math.floor(s * RATE + .5)), t = Math.min(T - 1, Math.floor(s * FPS))
    this.sound.arrange(s)
    for (const b of this.sound.all) b.o.position.set(b.x, 0, b.z)
    for (const b of this.sound.all) if (b.other) { const {at, from, to} = b.other, u = clamp((time - at) / 1.4); for (const k of ['h', 's', 'l']) b.hsl[k] = lerp(from[k], to[k], u); b.dye.setHSL(b.hsl.h, b.hsl.s, b.hsl.l); b.form = b.other.form === b.other.was || u > .3 ? b.other.form : b.other.was; b.turns = b.other.form === b.other.was ? 1 : u < .3 ? 1 - u / .3 : (u - .3) / .7; if (u >= 1) { b.other = null; b.turns = 1 } }
    this.sounding(s)
    this.said = this.voice_?.at(s + D.base)
    // A low start lifts what is near it, and the swell runs outwards.
    const swells = []
    since(this.sound.events, s, 1.8, (age, [, sal, e]) => { const low = clamp(1 - e.place * 2.6); if (low * sal > .05 && swells.length < 5) swells.push([e.b.x, e.b.z, age * 6.5, low * sal * 1.1 * Math.exp(-age * 1.9)]) })
    this.swell = (x, z) => { let y = 0; for (const [a, b, r, p] of swells) { const d = (Math.hypot(x - a, z - b) - r) / 1.3; if (d < 3 && d > -3) y += p * Math.exp(-d * d) } return y }
    const big = this.sound.big.findLast(b => b[0] <= s), after = big ? s - big[0] : 99
    this.water.body.copy(this.places.mix(s).body).multiplyScalar(.55)
    this.place(s, t, big, after)
    // The wave as it is now, from where it last went up through 0. Its highest point is 1.
    const from = this.sound.trigger(s), most = Math.max(.02, this.peak(D, from, 512)), wave = this.now ||= new Float32Array(512)
    for (let i = 0; i < 512; i++) wave[i] = (D.wave[from + i] || 0) / most
    // The same as a smooth line of `n` points over some cycles of a source's pitch.
    const near = x => { const i = Math.floor(x), f = x - i, W = D.wave, a = W[i - 1] || 0, b = W[i] || 0, c = W[i + 1] || 0, d = W[i + 2] || 0; return b + .5 * f * (c - a + f * (2 * a - 5 * b + 4 * c - d + f * (3 * (b - c) + d - a))) }
    const line = (out, n, hz, cycles) => { const w = cycles * WAVE_RATE / hz / n; for (let i = 0; i < n; i++) { let v = 0; for (let k = -2; k <= 2; k++) v += near(from + (i + k * .4) * w); out[i] = v / 5 / most } }
    for (const b of this.sound.all) {
      const here = b.s.here[t] / 255, focus = b.focus[now]
      b.loudNow = at(b.quick, s)
      b.live ||= new Float32Array(b.count)
      for (let j = 0; j < b.count; j++) b.live[j] = b.loud(j, now)
      const key = Math.max(0, b.line.key[now]), hz = Math.min(WAVE_RATE / 5, hzOfKey(key))
      line(b.shake ||= new Float32Array(b.count / b.fold + 1), b.count / b.fold + 1, hz, 2)
      line(b.run ||= new Float32Array(TRAIL), TRAIL, hz, 9)
      if (!b.table) continue
      // An instrument that plays under others is not dark.
      this.dim = lerp(1, .5 + .5 * clamp(focus * 1.6 + (hasNotes(b.s) ? .5 * b.loudNow : 0)), clamp(this.sound.count - 1))
      since(b.hits, s, 5, (age, [, sal, e]) => { this.ring(b, e, sal, age, s); this.spray(b, e, sal, age, s) })
      const plant = () => this.plants.draw(b, s, now, here * (b.turns ?? 1), focus, wave)
      partsOf(b, K, plant)
      tilt(b, TILT * this.sound.leans(b, s))
      lilies(this.plants, b, s)
      this.ribbon(b, s, focus)
    }
    // The 4 sources that stand out most have a light, in front of the plant and over it, or it
    // burns out the parts near it.
    this.sound.all.map(b => { const q = at(b.quick, s); return [q * q * b.focus[now], b] }).sort((a, b) => b[0] - a[0]).slice(0, 4).forEach(([f, b], k) => { const l = this.lights[k]; l.position.set(b.x, 1.6 + b.size * 1.7, b.z + 1.2 + b.size * 1.7); l.color.copy(b.dye); l.intensity = lerp(30, 48, clamp(this.sound.count - 3)) * f })
    // The rest is darker while a source stands out.
    this.dim = this.places.calm = 1 - .45 * clamp(1.5 * Math.max(...this.sound.all.map(b => b.focus[now] * b.loudNow)))
    for (let k = this.sound.all.length; k < 4; k++) this.lights[k].intensity = 0
    this.plants.field(t, clamp(this.sound.heard[6][t] * 1.5 - .15), clamp(this.sound.heard[8][t] * 1.5 - .15), this.places.slow, this.places.most[t], this.places.top[t])
    this.arch(big, after, s, now)
    this.night(s)
    this.places.draw(this, s, wave, this.swell)
    this.scale.draw(s, wave)
    this.glints.draw(D, s, this.places.top[t], this.sun.color, this.swell, this.dim, L.camera, this.to)
    for (const k in K) K[k].done()
    // A name is there for 3 s after its source comes in, in the debug view as long as the
    // source is, and while the pointer is on the plant.
    for (const b of this.sound.all) { let n = 0; while (n < 3.4 * FPS && t - n >= 0 && b.s.here[t - n] > 127) n++; b.named = !n || !b.s.name ? 0 : this.debug ? 1 : t - n >= 0 ? clamp(3.4 - n / FPS) : clamp(4 - s - D.base) }
    // A pointer that rests in a large box is hidden with the bars.
    const pointed = L.point && !L.box.closest('.bars-hidden') && plantAt(this.sound.all.filter(b => b.s.name && b.s.here[t] > 127), L.point[0], L.point[1], L)
    if (pointed) pointed.named = 1
    L.names(this.sound.all, .3, pointed)
    const W = this.water
    let r = 0
    since(this.sound.events, s, 4, (age, [, sal, e]) => { if (r >= W.rings.length || sal < .04) return; W.rings[r].set(e.b.x, e.b.z, age, 1.5 * sal); W.tones[r] = clamp(e.tonal * 1.5); W.echoes[r] = this.sound.echo(e.b, e.t + .3); W.dyes[r++].copy(e.b.dye).multiplyScalar(.8) })
    for (; r < W.rings.length; r++) W.rings[r].w = 0
    // A star over the top of the picture would be a pale spot in the water, from nowhere.
    this.stars.visible = false
    // On a slow device in every second picture: what it shows is waves.
    // The shadows are drawn once, by the first of the two that is drawn.
    this.passesFor()
    L.r.shadowMap.needsUpdate = true
    // The glints lie on the water, and are not seen from under it.
    const glints = this.glints.o.visible
    this.glints.o.visible = false
    if (!L.quality.half || (this.odd = !this.odd) || L.moved) W.mirror(L.r, this.scene, L.camera)
    this.glints.o.visible = glints
    this.stars.visible = true
    this.clouds()
    this.show.render()
    this.sky.material.uniforms.soft.value.z = 0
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
    const span = (2 + e.place * 7) * WAVE_RATE / (100 * 150 ** e.place), top = 1 / Math.max(.02, this.peak(this.sound.D, e.wave, span)), sway = b.size * .16 * (.3 + sal), wave = this.sound.D.wave
    const rise = 1 + .35 * Math.exp(-age * 8) * Math.cos(age * 26), sink = clamp(life * 1.7) ** 1.5, fire = Math.exp(-age * 5)
    for (let j = 0; j <= N; j++) {
      const a = (j % N) / N, x0 = Math.floor(e.wave + mirror(a) * span), m = Math.max(1, Math.round(span * 2 / N / 4))
      // The mean of the samples round it, or the line has corners.
      let v = 0
      for (let i = -3; i <= 3; i++) v += (wave[x0 + i * m] || 0) * (4 - Math.abs(i)) / 16
      v *= top * sway * (1 - Math.exp(-age * 60) * .2)
      // Further out, and higher, on the side where it was heard.
      this.sound.go(b, a + spin, u0, q)
      let to = 0
      if (e.side) { to = e.side * (q[0] - b.x) / (Math.hypot(q[0] - b.x, q[1] - b.z + b.back) || 1); this.sound.go(b, a + spin, u0 * (1 + .45 * to), q) }
      const dx = q[0] - b.x, dz = q[1] - b.z, d = Math.hypot(dx, dz) || 1, k = j * 4
      pts[k] = q[0] + dx / d * v; pts[k + 2] = q[1] + dz / d * v
      pts[k + 1] = .03 + this.swell(q[0], q[1]) + b.size * .5 * b.loudNow * (.25 + sal) * (.5 + .5 * b.shake[Math.round(mirror((j % N) / N * b.fold) * (b.shake.length - 1))]) * sink
      pts[k + 3] = e.L[j % N] * (1 + .6 * to)
    }
    // Each point goes a little towards the middle of its neighbours, so that the line has
    // no corners.
    for (let turn = 0; turn < 4; turn++) for (let q = 0; q < 3; q++) {
      let was = pts[(N - 1) * 4 + q]
      const start = pts[q]
      for (let j = 0; j < N; j++) { const k = j * 4 + q, v = pts[k], next = j === N - 1 ? start : pts[k + 4], d = (was + next) / 2 - v; was = v; if (Math.abs(was - next) < 2.2 && Math.abs(d) < 1) pts[k] = v + d * .5 }
      pts[N * 4 + q] = pts[q]
    }
    const near = 3.2 * TAU * b.size / N * (1 + 3.4 * u0), full = (.02 + .045 * sal) * sink * (.8 + .7 * b.loudNow)
    // How many parts of the line there are to its next end. It comes to a point there.
    const ends = this.ends_ ||= new Uint8Array(97), cam = this.stage.camera.position, px = this.stage.pixel
    for (let j = 0; j < N; j++) { const k = j * 4; ends[j] = Math.hypot(pts[k + 4] - pts[k], pts[k + 5] - pts[k + 1], pts[k + 6] - pts[k + 2]) > near ? 0 : 9 }
    for (let j = 1; j < 2 * N; j++) { const p = (j - 1) % N, q = j % N, P = (2 * N - j) % N, Q = (2 * N - j - 1) % N; ends[q] = Math.min(ends[q], ends[p] + 1); ends[Q] = Math.min(ends[Q], ends[P] + 1) }
    for (let j = 0; j < N; j++) {
      const k = j * 4, x = pts[k], y = pts[k + 1], z = pts[k + 2], v = pts[k + 3], tx = pts[k + 4] - x, ty = pts[k + 5] - y, tz = pts[k + 6] - z, long = Math.hypot(tx, ty, tz)
      if (!ends[j] || long < 1e-4) continue
      // At least 2 pixels wide while it is there, however far away.
      const thick = Math.max(full, 1.8 * px * Math.hypot(x - cam.x, y - cam.y, z - cam.z) * clamp(sink * 4)) * clamp((ends[j] - .4) / 7) ** .8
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
      K[PARTS[kind][p > .5 ? 1 : 0]].raw(ix * w, iy * w, iz * w, ux * flat + ix * lean + nx * out, uy * flat + iy * lean, uz * flat + iz * lean + nz * out, nx * (kind ? broad : deep), 0, nz * (kind ? broad : deep), x + tx / 2, y + ty / 2 + jump, z + tz / 2, c.r, c.g, c.b, .02 + .6 * v * sal * Math.max(fire, .8 * b.live[j] ** 2), this.mark(p * (KEYS - 1), v * sink * 1.4))
    }
  }

  // A part that is 1 long along x, from one point to another.
  limb(kit, x, y, z, X, Y, Z, w, r, g, b, light, mark = 0) {
    const dx = X - x, dy = Y - y, dz = Z - z, l = Math.hypot(dx, dy, dz) || 1, h = Math.hypot(dx, dz)
    // Its other two sides: one level, and one upright.
    const sx = h > 1e-4 ? -dz / h : 0, sz = h > 1e-4 ? dx / h : 1, ux = -(sz * dy) / l, uy = (sz * dx - sx * dz) / l, uz = sx * dy / l
    kit.raw(dx, dy, dz, ux * w, uy * w, uz * w, sx * w, 0, sz * w, x, y, z, r, g, b, light, mark)
  }

  // Pulses and noise throw pieces, each as far as a sample of the sound is high: shell
  // when low, wings when high. A later start of any source pushes them up again and away
  // from it, in the air or on the water.
  spray(b, e, sal, age, s) {
    if (e.soft || e.main !== 3 && e.main !== 2 || age > 3.6) return
    const kicks = []
    since(this.sound.events, s, Math.max(0, age - .04), (a, [, p, o]) => { if (!o.soft && p > .12 && kicks.length < 7) kicks.push([a, p, o.b.x, o.b.z]) })
    kicks.reverse()
    const n = Math.round((e.main === 3 ? 100 : 26) * (.25 + sal)), a0 = Math.floor(e.t * WAVE_RATE) + 30, top = Math.max(.02, this.peak(this.sound.D, a0, 1400)), kit = e.place > .5 ? this.kit.wing : this.kit.shard, go = clamp((3.6 - age) / 1.2)
    for (let i = 0; i < n; i++) {
      const w = Math.abs(this.sound.D.wave[a0 + i * 29] || 0) / top, a = i * .381966, wing = e.place > .5, G = wing ? 5.5 : 9.2
      let vy = b.size * (1.2 + 4.2 * w) * (.35 + .9 * sal), y = .15, vx = Math.cos(a * TAU) * (.25 + 1.5 * w) * b.size * (.5 + sal), vz = Math.sin(a * TAU) * (.25 + 1.5 * w) * b.size * (.5 + sal), x = b.x + Math.cos(a * TAU) * b.size * .3, z = b.z + Math.sin(a * TAU) * b.size * .3, left = age, turns = age * (5 + 9 * w), hit = 0
      if (e.side) { vx = (vx + e.side * (1 + 2.2 * w) * b.size * (.5 + sal)) * (1 - .3 * Math.abs(e.side)); vz *= 1 - .5 * Math.abs(e.side) }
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
    const {key, loud, from, ends} = b.line, P = b.points, now = Math.min(b.S - 1, Math.floor(s * RATE)), first = Math.ceil(s * 50 - .01), Q = this.at ||= Array.from({length: TRAIL}, () => ({age: 0, v: 0, p: 0, w: 0, f: 0, o: 0}))
    const voice = b.s.group === 'People' ? this.voice_ : null, own = (k, t) => Math.max(...[0, 12, 19, 24].map(o => b.K[Math.min(KEYS - 1, Math.round(k) + o) * b.S + t])) > .12
    let any = false
    for (let i = 0; i < TRAIL; i++) {
      // The places along it are fixed in time, or its ends would shake.
      const q = Q[i], time = i ? (first - i) / 50 : s, t = clamp(Math.round(time * RATE), 0, now)
      q.age = s - time
      q.p = Math.max(0, key[t]) / KEYS
      q.v = time < 0 ? 0 : loud[t]
      q.f = b.focus[t]
      q.w = q.v < .1 ? 0 : clamp((t - from[t]) / 2) * (ends[from[t]] <= now ? clamp((ends[from[t]] - 1 - t) / 6) : 1)
      q.o = b.s.stack[t >> 2] / 255
      // A voice's own pitch, not its loudest overtone. Without one it draws nothing.
      if (voice?.knows(time + this.sound.D.base)) {
        const k = voice.key(time + this.sound.D.base), there = k && own(k, t)
        if (there) q.p = k / KEYS
        q.w *= there ? 1 : 0
      }
      any ||= q.w > 0
      q.time = time
      q.from = from[t]
      // Two strokes are never joined.
      if (i && Q[i - 1].from !== q.from) Q[i - 1].w = q.w = 0
    }
    const {side} = b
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
  ninth(n, now) { let m = 0; for (const b of this.sound.all) for (let k = Math.floor(n / ARCHES * KEYS); k < (n + 1) / ARCHES * KEYS; k += 2) m = Math.max(m, b.K[k * b.S + now]); return m }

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
        const u = k / (P.length - 1), q = P[k], o = P[k + 1], l = Math.hypot(o.x - q.x, o.y - q.y) || 1, ax = (o.x - q.x) / l, ay = (o.y - q.y) / l, w = Math.abs(this.sound.D.wave[a0 + k * 11] || 0), long = (.25 + .75 * Math.sin(Math.PI * clamp(u * .8 + .16)) ** 1.5) * (.8 + .5 * live) * size * (.85 + .3 * w), d = u > .86 ? e : c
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
    since(this.sound.events, s, Math.min(age + .01, 1.2), (a, [, sal, e]) => { if (!e.soft) shut += sal * Math.exp(-a * 5) })
    shut = Math.min(1, shut)
    this.arches.forEach(({bar, P}, i) => {
      const n = i >> 1, side = i % 2 ? 1 : -1, v = big[3][n], live = this.ninth(n, now), size = big[1] * (.55 + .45 * v) * fade ** .5
      bar.o.visible = size > .06
      if (!bar.o.visible) return
      const p = n / ARCHES, R = 9.2 - 4.2 * p, L = R * (1.62 + .1 * shut) * (.4 + .6 * fade) + 1.3, ds = L / (P.length - 1), z = -10 + n * 1.25, light = .12 + .5 * v * Math.exp(-age * 2) + .5 * live
      let x = side * R, y = -1.7
      P.forEach((q, k) => { const u = k / (P.length - 1), h = Math.PI / 2 - side * .28 + side * (1.35 + .5 * shut + .12 * live) * u ** 1.15; q.set(x, y, z + .7 * Math.sin(u * 2)); x += Math.cos(h) * ds; y += Math.sin(h) * ds })
      const c = this.tint(b, p * .5, .3).clone()
      bar.set(P, k => { const u = k / (P.length - 1); return (.3 - .1 * p) * size * (1 - .75 * u ** 1.5) * (1 + .25 * Math.exp(-u * 14)) }, (k, o) => { const u = k / (P.length - 1); o.setRGB(.82, .74, .58).lerp(c, .15 + .75 * u).multiplyScalar(.35 + light) })
      if (side > 0) { const r = 1.15 * size, q = P[P.length - 1]; this.kit.tone.raw(0, 0, r * 1.1, 0, r, 0, -r, 0, 0, 0, q.y + .25, q.z, c.r, c.g, c.b, light * .4) }
    })
  }

  // A swarm of shells and wings turns over the source, low ones far out and near the water.
  // Loud sound throws it wider.
  swarm(big, age, s, now) {
    const b = big[2].b, fade = clamp((ARCH_S - 1 - age) / 2.2), a0 = Math.floor(big[2].t * WAVE_RATE), top = Math.max(.02, this.peak(this.sound.D, a0, 6000)), turn = at(this.places.gone, s) - at(this.places.gone, big[2].t), live = Array.from({length: ARCHES}, (_, n) => this.ninth(n, now)), grown = 1 - Math.exp(-age * 5), n = fade ? Math.round(620 * big[1]) : 0
    for (let i = 0; i < n; i++) {
      const j1 = (this.sound.D.wave[a0 + i * 13] || 0) / top, j2 = (this.sound.D.wave[a0 + i * 17 + 5] || 0) / top, p = clamp((i + .5) / n + .16 * j2), m = Math.min(ARCHES - 1, Math.floor(p * ARCHES)), w = Math.abs(this.sound.D.wave[a0 + i * 7] || 0) / top, v = .3 + .7 * big[3][m], wing = i % 3 === 0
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
      const b = big[2].b, p = n / ARCHES, r = 14.5 - 9.3 * p, fade = clamp((ARCH_S - age) / 3), size = big[1] * (.45 + .55 * v), L0 = r * 1.32 * (.86 + .14 * (1 - Math.exp(-age * 9))), curl = 5.5 * Math.exp(-age * 1.7) + 6 * (1 - fade) ** 2 + .7, a0 = Math.floor(big[2].wave), span = (3 + 16 * p) * WAVE_RATE / (130 * 60 ** p), top = 1 / Math.max(.02, this.peak(this.sound.D, a0, span)), light = .3 + .9 * v * Math.exp(-age * 1.2)
      // On the right what is above 0 in the wave, on the left what is below.
      let own = 0
      for (let k = 0; k < 40; k++) own += Math.max(0, side * (this.sound.D.wave[Math.floor(a0 + k / 40 * span)] || 0)) * top / 40
      own = clamp(own * 3)
      const L = L0 * (.72 + .42 * own), ds = L / (P.length - 1), bend = 1.6 - .55 * own
      let x = b.x * .4 + side * r, y = -.2, z = -5.5 - 3.5 * (1 - p), h = Math.PI / 2
      P.forEach((q, k) => { const u = k / (P.length - 1); q.set(x, y, z); h = Math.PI / 2 + side * (bend * u + curl * u ** 5); x += Math.cos(h) * ds; y += Math.sin(h) * ds; z += .02 * ds })
      const thick = (.05 + .16 * (1 - p)) * size * fade ** .7
      bar.set(P, k => { const u = k / (P.length - 1); return thick * (1 - .82 * u) * (1 + .13 * Math.cos(k * 2.1)) }, (k, c) => c.copy(this.tint(b, p * .5, .05)).multiplyScalar(.5 + .4 * light))
      const c = this.tint(b, p, .45), g = this.kit.leaf
      for (let k = 6; k < P.length - 2; k++) {
        const u = k / (P.length - 1), q = P[k], o = P[k + 1], tx = o.x - q.x, ty = o.y - q.y, tl = Math.hypot(tx, ty) || 1, ax = tx / tl, ay = ty / tl, w = Math.max(0, side * (this.sound.D.wave[Math.floor(a0 + u * span)] || 0), side * (this.sound.D.wave[Math.floor(a0 + u * span * .5)] || 0) * .7) * top
        const long = r * (.05 + .17 * w) * Math.sin(Math.PI * clamp(u * .92 + .06)) ** .7 * size * fade ** .6 / (1 + .25 * curl * u ** 3), m = long * 1.1
        // Out from the stem to both sides, and a little forward.
        for (const s of [1, -1]) { const lx = (ax * .5 - ay * .8 * s) * long, ly = (ay * .5 + ax * .8 * s) * long, lz = .35 * long, ll = Math.hypot(lx, ly, lz), nx = -lz * lx / ll / ll, ny = -lz * ly / ll / ll, nz = (lx * lx + ly * ly) / ll / ll, nl = Math.hypot(nx, ny, nz), X = lx / ll, Y = ly / ll, Z = lz / ll, A = nx / nl, B = ny / nl, C = nz / nl; g.raw(lx, ly, lz, A * m, B * m, C * m, (Y * C - Z * B) * m * 1.5, (Z * A - X * C) * m * 1.5, (X * B - Y * A) * m * 1.5, q.x, q.y, q.z, c.r, c.g, c.b, light * (.12 + .5 * w)) }
      }
    })
  }

  // A star for each start of the last STARS_S. It shines again when a start has its pitch.
  night(s) {
    const M = this.stars, c = this.c, m = this.m ||= new T3.Matrix4(), now = [], {base} = this.sound.D
    since(this.sound.events, s, .8, (age, [, sal, e]) => { if (!e.soft) now.push([e, sal * Math.exp(-age * 5)]) })
    let n = 0
    for (let i = this.sound.seen.length - 1; i >= 0; i--) {
      const e = this.sound.seen[i], age = s + base - e.at
      if (age < 0) continue
      if (age > STARS_S) break
      let shine = 0
      for (const [q, v] of now) if (q.b === e.b && Math.abs(q.place - e.place) < .02) shine = Math.max(shine, v)
      const a = -Math.PI / 2 + clamp(e.x * .06, -.5, .5) + (e.note % 12 / 12 - .46) * 1.5 + (e.tonal - .5) * .3, h = .1 + e.place * .62, r = 50, z = (.045 + .16 * e.sal) * (1 + 1.4 * shine) * clamp(age * 5) * clamp((STARS_S - age) / 2.5)
      m.makeScale(z, z, z).setPosition(Math.cos(a) * Math.cos(h) * r, Math.sin(h) * r, Math.sin(a) * Math.cos(h) * r)
      M.setMatrixAt(n, m)
      M.setColorAt(n++, c.copy(e.dye).lerp(this.white ||= new T3.Color('#fff'), .55).multiplyScalar((.35 + .65 * Math.exp(-age / 14)) * (.4 + .6 * e.sal) + 2 * shine))
    }
    M.count = n
    M.instanceMatrix.needsUpdate = M.instanceColor.needsUpdate = true
  }

  // The chord at frame `t`, how sure it is, the lowest note and the colour, from the sound up to
  // frame `to`. Kept once all sound around it is there.
  harmony(t, to) {
    const id = Math.round(this.sound.D.base * FPS) + t, old = this.chords_.get(id)
    if (old) return old
    const {D} = this.sound, [chord, sure] = chordAt(D.names, T, t, to), n = [chord, sure, 0, new T3.Color()]
    // The lowest note that is held, 0 to 1 over 4 octaves.
    let low = 0, sum = 1e-3
    for (let f = Math.max(0, t - 6); f <= Math.min(to - 1, t + 6); f++) for (let k = 0, top = 1; k < 60 && top > .05; k++) { const v = (D.keys[k * S + f * 4 + 2] / 255) ** 2 * top; low += v * k; sum += v; top *= 1 - v }
    n[2] = clamp(low / sum / 48)
    // Pale where there is no clear chord.
    const [h, l1, l2] = chordDye(chord)
    n[3].setHSL(h, l1 * sure, l2).multiplyScalar(.05 + .95 * sure)
    if (t + NEAR < to) { if (this.chords_.size > 1200) this.chords_.clear(); this.chords_.set(id, n) }
    return n
  }

  // The harmony of the last seconds in the sky, while there is music.
  aurora(s, U) {
    const {D} = this.sound, {rays} = this, now = Math.min(s * FPS, this.sound.done / 4 - 1), t = Math.floor(now), music = clamp(D.regions[1][clamp(t, 0, T - 1)] * 1.6 - .3), to = Math.min(this.sound.end, t + 1 + Math.floor(this.sound.lag * FPS))
    U.music.value = music
    if (music < .01) return
    const p = rays.image.data, n = p.length / 4, f = now - t
    for (let i = 0; i < n; i++) {
      const a = t - i, o = i * 4
      if (a < 0) { p.fill(0, o); break }
      // Between two frames, so that it flows.
      const q = this.harmony(a, to), w = a ? this.harmony(a - 1, to) : q, l = D.bands, v = Math.max(l[0][a * 4], l[1][a * 4], l[2][a * 4]), g = (1 - f) * (.15 + .85 * v ** 1.5)
      const v2 = a ? Math.max(l[0][a * 4 - 4], l[1][a * 4 - 4], l[2][a * 4 - 4]) : v, e = f * (.15 + .85 * v2 ** 1.5)
      p[o] = q[3].r * g + w[3].r * e; p[o + 1] = q[3].g * g + w[3].g * e; p[o + 2] = q[3].b * g + w[3].b * e; p[o + 3] = lerp(q[2], w[2], f)
    }
    rays.needsUpdate = true
  }

  // Sky, light, haze and view.
  place(s, t, big, after) {
    const L = this.stage, cam = L.camera, U = this.sky.material.uniforms, m = this.sound.mood, sum = m.reduce((a, q) => a + q[t], 0), mix = (k, c) => { c.setRGB(0, 0, 0); MOOD.forEach((q, i) => { const w = m[i][t] / sum; c.r += q[k].r * w; c.g += q[k].g * w; c.b += q[k].b * w }); return c }
    let light = 0, far = 0
    MOOD.forEach((q, i) => { light += q.light * m[i][t] / sum; far += q.far * m[i][t] / sum })
    mix('top', U.top.value); mix('low', U.low.value); mix('sun', this.sun.color)
    // A start lights the sky over its source, a low or a big one all of it.
    const glow = U.glow.value.setRGB(0, 0, 0)
    let wide = 0, x = 0
    const calm = L.follow ? 1 : CALM
    since(this.sound.events, s, 1.2, (age, [, sal, e]) => { const v = calm * sal * sal * Math.exp(-age * 4.5) * (.08 + .42 * clamp(1 - e.place * 2.6)); glow.r += e.b.dye.r * v; glow.g += e.b.dye.g * v; glow.b += e.b.dye.b * v; if (v > wide) { wide = v; x = e.b.x } })
    const flood = big ? calm * big[1] * Math.exp(-after * .75) * (1 - Math.exp(-after * 60)) : 0
    if (flood > .01) { const d = big[2].b.dye; glow.r += d.r * flood * .34; glow.g += d.g * flood * .34; glow.b += d.b * flood * .34 }
    // Dark and blue while the sound is low, light while it is high.
    const day = this.places.day[t], water = this.places.water, loud = Math.max(...this.sound.D.bands.slice(0, 2).map(b => b[Math.floor(s * RATE)]))
    // What is lit must be seen, also at night.
    light = Math.hypot(LEAST, light * (.6 + .65 * day))
    U.top.value.multiplyScalar(.6 + .7 * day); U.low.value.multiplyScalar(.7 + .5 * day)
    // A night with weather or machines was nearly black. The darker the sky is, the more it is
    // lifted, so that one night can still be darker than another.
    const {r, g, b} = U.low.value, dark = .2126 * r + .7152 * g + .0722 * b, lift = Math.hypot(dark, NIGHT) / Math.max(dark, 1e-4)
    U.low.value.multiplyScalar(lift); U.top.value.multiplyScalar(lift)
    Object.assign(this.water.mesh.material.uniforms.rough, {value: water.rough * (.35 + .9 * loud)})
    this.water.mesh.material.uniforms.ice.value = water.ice
    this.water.mesh.material.uniforms.time.value = at(this.places.gone, s) * 1.4
    U.from.value.set(x * .08, 0, -1).normalize()
    U.time.value = s + this.sound.D.base
    U.cloud.value = clamp(.25 + .6 * (m[2][t] + m[3][t]) / sum + .3 * m[6][t] / sum)
    U.wide.value = clamp(wide * 1.6 + flood)
    this.aurora(s, U)
    this.sun.intensity = 2.1 * light * (1 + .5 * flood)
    this.front.intensity = .75 * light
    this.front.color.copy(this.sun.color)
    this.scene.environmentIntensity = .3 * light + .3 * flood
    const haze = this.scene.fog.color.copy(U.low.value)
    haze.r += glow.r * .3; haze.g += glow.g * .3; haze.b += glow.b * .3
    this.water.haze.copy(U.low.value)
    this.water.glow.copy(glow)
    this.water.from.copy(U.from.value)
    const half = Math.tan(cam.fov / 2 * Math.PI / 180), w = this.sound.way, f = L.follow ? {x: at(w.x, s), z: at(w.z, s), near: at(w.near, s)} : {x: 0, z: 0, near: 0}, pull = L.follow && big ? .3 * big[1] * (1 - Math.exp(-after / .6)) * Math.exp(-after / 3) : 0
    let d
    const room = this.sound.count < 2 ? lerp(4.6, 5.6, this.sound.count - 1) : lerp(5.6, 6.2, clamp(this.sound.count - 2)), d0 = Math.max(room * .85 / half, room / half / cam.aspect) * (L.follow ? far : 1) * (1 - f.near) * (1 + pull), up = clamp(.27 + (L.lift - .3) + .1 * pull, .05, 1.5), turn = L.turn + f.x * .02
    // Further away while a source that stands out would be cut off at the side.
    d = d0
    if (L.follow) for (const b of this.sound.all) {
      const need = (Math.abs(b.x - f.x) + b.size * 1.05) / (half * cam.aspect * .94) + (b.z - f.z) * Math.cos(up)
      d = Math.max(d, lerp(d0, need, clamp(at(b.heat, s) * 6)))
    }
    d *= L.zoom()
    cam.position.set(f.x + Math.sin(turn) * Math.cos(up) * d, Math.sin(up) * d + .3, f.z + Math.cos(turn) * Math.cos(up) * d)
    cam.lookAt(f.x, 1.9 + 1.4 * pull, f.z)
    this.to = f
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

  // Everything is made ready before the first picture, in short steps: the shaders beside the
  // page's other work, where the browser can, and then a few models at a time go to the
  // graphics card. In one frame it held up the whole app for 4 s.
  async warm() {
    const {r, camera} = this.stage, all = []
    this.passesFor()
    r.setRenderTarget(this.target)
    const made = r.compileAsync(this.scene, camera)
    r.setRenderTarget(null)
    await made
    this.scene.traverse(o => { if (o.isMesh) all.push([o, o.visible, o.count]) })
    const pause = () => new Promise(f => setTimeout(f, 4))
    for (const [o] of all) o.visible = false
    let from = performance.now()
    for (const [o, , count] of all) {
      // One copy, of no size.
      o.visible = true
      if (o.isInstancedMesh) o.count = 1
      r.shadowMap.needsUpdate = true
      r.setRenderTarget(this.target)
      r.render(this.scene, camera)
      r.setRenderTarget(null)
      o.visible = false
      o.count = count
      if (performance.now() - from > 8) { await pause(); from = performance.now() }
    }
    for (const [o, visible] of all) o.visible = visible
    await pause()
    r.shadowMap.needsUpdate = true
    this.show.render()
  }

  // The clouds change slowly across the picture, and are the costliest part of the sky.
  clouds() {
    const L = this.stage, r = L.r
    if (!L.quality.lite) return
    const w = Math.ceil(this.w / 4), h = Math.ceil(this.h / 4), u = this.sky.material.uniforms
    if (this.lumps.width !== w || this.lumps.height !== h) this.lumps.setSize(w, h)
    r.setRenderTarget(this.lumps)
    r.render(this.veil, L.camera)
    r.setRenderTarget(null)
    u.lumps.value = this.lumps.texture
    u.soft.value.set(1 / this.w, 1 / this.h, 1)
  }

  passesFor() {
    const L = this.stage, r = L.r, w = r.domElement.width, h = r.domElement.height, q = L.quality
    if (this.made !== q) {
      this.made = q
      this.show?.dispose(); this.target?.dispose(); this.passes?.forEach(p => p.dispose())
      this.target = new T3.WebGLRenderTarget(w, h, {type: T3.HalfFloatType, samples: q.samples})
      this.show = new T3.EffectComposer(r, this.target)
      this.show.setPixelRatio(1)
      const bloom = q.bloom && new T3.UnrealBloomPass(new T3.Vector2(w, h), .16, .35, 1), out = new T3.OutputPass()
      this.passes = [new T3.RenderPass(this.scene, L.camera), ...(bloom ? [bloom] : []), out]
      for (const m of [bloom?.materialHighPassFilter, out.material]) if (m) m.fragmentShader = whole(m.fragmentShader)
      this.passes.forEach(p => this.show.addPass(p))
      this.w = 0
      this.sun.shadow.mapSize.set(q.shadow, q.shadow)
      this.sun.shadow.map?.dispose()
      this.sun.shadow.map = null
      this.water.fine = q.mirror
      this.scene.traverse(o => { if (o.lists) o.geometry.setIndex(o.lists[q.lite ? 1 : 0]) })
    }
    if (this.w !== w || this.h !== h) { this.w = w; this.h = h; this.show.setSize(w, h) }
  }

  // Frees what the graphics card holds.
  dispose() {
    for (const b of this.sound.all) this.leave(b)
    this.scene.traverse(o => { o.geometry?.dispose(); for (const m of [o.material].flat()) m?.dispose?.(); o.dispose?.() })
    this.passes?.forEach(p => p.dispose())
    this.show?.dispose(); this.target?.dispose(); this.water.target.dispose(); this.lumps.dispose(); this.veil.children[0].material.dispose()
  }
}
