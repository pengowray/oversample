// The stereo image, as light on the water. A glint is one row of the levels at one moment of
// 1/25 s. From left to right it is where that was heard, and low sounds are near the view, high
// ones far away. It is as long and as bright as its frequency is over those beside it and next
// to the loudest. So a mono sound is a narrow path of light, a voice in the middle of a wide
// mix is a path with light at both sides of it, and a stereo sound without places, such as
// rain, is all over the water.
import * as T3 from './three-0.188.min.js'
import {RATE, ROWS, clamp, lerp, spread} from './kit.js'

// How long a glint is there, s, and how many moments that is.
const LIFE_S = .6, FPS = 25, MOMENTS = Math.ceil(LIFE_S * FPS) + 1, MOST = ROWS * MOMENTS
const S = 4000, T = 1000
// three.js's AdditiveBlending, which the small build of it leaves out.
const ADD = 2
// How far from the view the lowest and the highest row are, next to what it looks at, and how
// much of the picture's width there is for the sound.
const NEAR = .6, FAR = 1.95, WIDE = .84
const awayOf = Float32Array.from({length: ROWS}, (_, r) => lerp(NEAR, FAR, (r / (ROWS - 1)) ** 1.15))
// Each is a little off its place, so that they are not lines: a number from 0 to 1 for each
// row and moment, always the same.
const odd = (r, t, k) => { const v = Math.sin(r * 12.9898 + t * 78.233 + k * 37.719) * 43758.5453; return v - Math.floor(v) }

export class Glints {
  constructor(scene) {
    const g = new T3.BufferGeometry()
    g.setAttribute('position', new T3.BufferAttribute(new Float32Array([-1, 0, 1, 1, 0, 1, 1, 0, -1, -1, 0, -1]), 3))
    g.setIndex([0, 1, 2, 0, 2, 3])
    g.setAttribute('light', this.light = new T3.InstancedBufferAttribute(new Float32Array(MOST), 1))
    this.o = new T3.InstancedMesh(g, new T3.ShaderMaterial({
      uniforms: {dye: {value: this.dye = new T3.Color('#fff')}}, transparent: true, depthWrite: false, fog: false, blending: ADD,
      vertexShader: 'attribute float light; varying vec2 vOn; varying float vLight; void main(){ vOn = position.xz; vLight = light; gl_Position = projectionMatrix * modelViewMatrix * instanceMatrix * vec4(position, 1.); }',
      // A lens with soft ends.
      fragmentShader: 'uniform vec3 dye; varying vec2 vOn; varying float vLight; void main(){ float x = 1. - vOn.x * vOn.x, a = x * exp(-vOn.y * vOn.y * 5. / max(x, .05)) * smoothstep(1., .7, abs(vOn.y)); gl_FragColor = vec4(dye * a * vLight, 1.); }',
    }), MOST)
    this.o.instanceMatrix.array.fill(0)
    this.o.frustumCulled = false
    scene.add(this.o)
  }

  // `top`: the loudest level lately. `swell`: how high the water is at a place. `calm`: less
  // light while one source stands out. `cam`: the camera, which looks at `to`.
  // The small number is for a moment right at the start of a 1/25 s: `s` counts from `D.base`, and
  // is a little less or more with another base.
  draw(D, s, top, sun, swell, calm, cam, to) {
    const {level, side} = D, M = this.o.instanceMatrix, P = M.array, L = this.light.array, last = Math.min(T - 1, Math.floor(s * FPS + 1e-3)), first = Math.round(D.base * FPS)
    // Away from the view, and to its right.
    const ax = to.x - cam.position.x, az = to.z - cam.position.z, d = Math.hypot(ax, az), fx = ax / d, fz = az / d, half = Math.tan(cam.fov / 2 * Math.PI / 180) * cam.aspect * WIDE
    this.dye.copy(sun)
    let n = 0
    for (let t = Math.max(0, last - MOMENTS + 1); t <= last; t++) {
      const age = s - t / FPS
      if (age >= LIFE_S) continue
      const fade = (1 - Math.exp(-(Math.max(0, age) + .02) * 60)) * Math.exp(-age * 5) * clamp((LIFE_S - age) * 8)
      for (let r = 0; r < ROWS; r++) {
        const at = k => level[clamp(k, 0, ROWS - 1) * T + t] / top, own = at(r)
        if (own < .35) continue
        // A frequency of its own, or one of many in a noise.
        const over = own - (at(r - 2) + at(r + 2)) / 2, v = clamp((own - .35) / .6) ** 1.6 * clamp(.4 + 5 * over, .2, 1), light = v * fade
        if (light < .02) continue
        const heard = side[r * S + Math.min(S - 1, t * (RATE / FPS) + 1)], u = first + t, away = d * awayOf[r] * (1 + .05 * (odd(r, u, 1) - .5)), wide = half * away
        const x = (heard ? spread((heard - 128) / 127) * wide : 0) + (odd(r, u, 2) - .5) * .05 * away, px = cam.position.x + fx * away - fz * x, pz = cam.position.z + fz * away + fx * x
        const long = (.006 + .022 * v) * (.6 + .8 * odd(r, u, 3)) * away * (1 + .8 * age), thick = (.004 + .005 * v) * away, i = n * 16
        P[i] = -fz * long; P[i + 2] = fx * long; P[i + 5] = 1; P[i + 8] = -fx * thick; P[i + 10] = -fz * thick
        P[i + 12] = px; P[i + 13] = swell(px, pz) + .035; P[i + 14] = pz; P[i + 15] = 1
        // A mono sound has all of them in one place.
        L[n++] = (heard ? 1.6 : 1.1) * light * calm
      }
    }
    this.o.count = n
    this.o.visible = n > 0
    for (const a of [M, this.light]) { a.clearUpdateRanges(); a.addUpdateRange(0, n * a.itemSize); a.needsUpdate = true }
  }
}
