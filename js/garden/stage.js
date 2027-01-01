// The canvas of the garden, its view, and the names of the sources over it.
import * as T3 from './three-0.188.min.js'
import {clamp, room} from './kit.js'
import {icon} from './icons.js'

// `most`: the largest number of pixels in the picture. `mirror`: how large the picture in
// the water is next to it. `gap`: the least time between two pictures, ms. The last is for
// phones: 30 pictures a second, no glow round what shines, and the picture in the water is
// made for `half` of them. `lite`: with the lighter copies of the models, and with clouds that
// are worked out for a picture a quarter as wide.
const LEVELS = [
  {ratio: 2, most: 3.2e6, shadow: 2048, mirror: .6, samples: 4, bloom: true, gap: 14},
  {ratio: 1.5, most: 9e5, shadow: 1024, mirror: .3, samples: 0, bloom: true, gap: 14, lite: true},
  {ratio: 1.25, most: 4e5, shadow: 512, mirror: .25, samples: 0, bloom: false, gap: 30, half: true, lite: true},
]
const isPhone = () => matchMedia('(pointer: coarse)').matches && Math.min(screen.width, screen.height) < 500
const spot = new T3.Vector3()
// How long the name of a plant is there after a tap on it.
const TAPPED_MS = 3000
// After this long without playing, a phone that was too hot has cooled enough for the fuller
// picture.
const RESTED_MS = 120000
// A phone draws level 0 only in a box of at most this size, in the page's own pixels.
const SMALL = 1e5

export class Stage {
  // `ratio`: for a video, pixels of the picture for each of the page. It is always drawn in full.
  constructor(box, ratio) {
    this.box = box
    this.ratio = ratio
    const r = this.r = new T3.WebGLRenderer({antialias: false, powerPreference: 'high-performance'})
    r.toneMapping = T3.ACESFilmicToneMapping
    r.shadowMap.enabled = true
    r.shadowMap.autoUpdate = false
    r.setClearColor('#0e0f15')
    box.append(r.domElement)
    this.names_ = document.createElement('div')
    this.names_.className = 'garden-names'
    box.append(this.names_)
    this.light = room(r)
    this.camera = new T3.PerspectiveCamera(34, 1, 1, 1000)
    this.level = this.first = isPhone() && !ratio ? 1 : 0
    // The levels that were tried once more.
    this.tried = new Set()
    this.lift = .3
    this.turn = 0
    this.follow = !matchMedia('(prefers-reduced-motion: reduce)').matches
    // How far away the view is, 1 is usual. The wheel sets where it goes to.
    this.zoomTo = this.zoomAt = 1
    // Something about the view has changed since the last picture.
    this.moved = true
    const c = r.domElement
    // One finger or the mouse turns the view, and two fingers zoom it. In the phone's strip a
    // finger scrolls to the other boxes (css/garden.css).
    const on = new Map(), apart = () => { const [p, q] = [...on.values()]; return Math.max(20, Math.hypot(p[0] - q[0], p[1] - q[1])) }
    let from
    const begin = () => { const [p] = on.values(); from = on.size === 1 ? [...p, this.turn, this.lift] : on.size === 2 ? [apart(), this.zoomTo] : null }
    c.addEventListener('pointerdown', e => {
      if (e.button || e.pointerType === 'touch' && getComputedStyle(c).touchAction !== 'none') return
      on.set(e.pointerId, [e.clientX, e.clientY]); c.setPointerCapture(e.pointerId); begin()
    })
    c.addEventListener('pointermove', e => {
      if (!on.has(e.pointerId)) return
      on.set(e.pointerId, [e.clientX, e.clientY])
      if (on.size === 2) this.zoomTo = clamp(from[1] * from[0] / apart(), .5, 1.5)
      else if (on.size === 1) { this.turn = clamp(from[2] - (e.clientX - from[0]) / 300, -1.2, 1.2); this.lift = clamp(from[3] + (e.clientY - from[1]) / 300, .08, 1.4); this.moved = true }
    })
    // Where the pointer is, and until when: the plant there has its name (scene.js). After a
    // tap that is for a few seconds.
    this.point = null
    const point = (e, until = Infinity) => { const q = c.getBoundingClientRect(); this.point = [e.clientX - q.x, e.clientY - q.y, until]; this.moved = true }
    c.addEventListener('pointermove', e => { if (e.pointerType !== 'touch') point(e) })
    c.addEventListener('pointerleave', e => { if (e.pointerType !== 'touch' && this.point) { this.point = null; this.moved = true } })
    c.addEventListener('click', e => { if (e.pointerType === 'touch') point(e, performance.now() + TAPPED_MS) })
    for (const end of ['pointerup', 'pointercancel', 'lostpointercapture']) c.addEventListener(end, e => { if (on.delete(e.pointerId)) begin() })
    // The browser can take the graphics card's memory away. three.js fills it again, but for the
    // light around, which was drawn there.
    c.addEventListener('webglcontextrestored', () => { this.light.dispose(); this.light = room(r); this.moved = true })
    c.addEventListener('wheel', e => { e.preventDefault(); e.stopPropagation(); this.zoomTo = clamp(this.zoomTo * Math.exp(clamp(e.deltaY * [1, 33, 400][e.deltaMode], -120, 120) * (e.ctrlKey ? .008 : .0012)), .5, 1.5) }, {passive: false})
    c.addEventListener('dblclick', () => { this.turn = 0; this.lift = .3; this.zoomTo = 1; this.moved = true })
    this.watch = new ResizeObserver(() => this.size())
    this.watch.observe(box)
    this.size()
  }

  get quality() { return LEVELS[this.level] }

  // The size in the page's own pixels.
  size() {
    const w = this.box.clientWidth || 1, h = this.box.clientHeight || 1, q = this.quality
    this.r.setPixelRatio(Math.min(this.ratio || Math.min(q.ratio, devicePixelRatio), Math.sqrt(q.most / w / h)))
    this.r.setSize(w, h, false)
    this.camera.aspect = w / h
    this.camera.updateProjectionMatrix()
    // A pixel of the page, for something 1 away.
    this.pixel = 2 * Math.tan(this.camera.fov * Math.PI / 360) / h
    this.moved = true
    // A larger box can be too much, and a smaller one no longer.
    this.gaps = []
  }

  // A device that can't draw the full picture gets the next lighter one. The computer can also
  // have been busy for a moment, so each level is tried once more after 15 s without
  // trouble. A hot phone runs its graphics slower (docs/garden.md), so after a rest the Garden
  // starts at its first level again. `gap`: ms since the picture before.
  time(gap) {
    const now = performance.now()
    if (now - this.played > RESTED_MS && this.level > this.first) { this.level = this.first; this.tried.clear(); this.good = 0; this.size() }
    this.played = now
    if (gap > 1000) return
    const best = this.first && this.box.clientWidth * this.box.clientHeight > SMALL ? this.first : 0, light = this.level > best && !this.tried.has(this.level - 1)
    this.gaps.push(gap)
    this.took = (this.gaps.length > 1 ? this.took : 0) + gap
    if (this.gaps.length < 90 && (this.gaps.length < 12 || this.took < 3000)) return
    const mid = this.gaps.sort((a, b) => a - b)[this.gaps.length >> 1], {gap: least} = this.quality
    this.good = mid < least + 5 ? (this.good || 0) + this.took : 0
    this.gaps = []
    if (mid > least + 13 && this.level < LEVELS.length - 1) this.slow()
    else if (light && this.good > 15000) { this.tried.add(this.level - 1); this.slow(false) }
  }
  slow(yes = true) { this.level = clamp(this.level + (yes ? 1 : -1), 0, LEVELS.length - 1); this.good = 0; this.size() }

  // The view gets to its new distance in about a quarter of a second.
  zoom() {
    const now = performance.now(), dt = Math.min(.1, (now - (this.zoomed || now)) / 1000)
    this.zoomed = now
    return this.zoomAt += (this.zoomTo - this.zoomAt) * (1 - Math.exp(-dt * 14))
  }
  // From where the garden is seen.
  get view() { const {turn, lift, zoomTo} = this; return {turn, lift, zoomTo} }
  set view(v) { Object.assign(this, v); this.moved = true }
  get still() {
    if (this.point && performance.now() > this.point[2]) { this.point = null; this.moved = true }
    return !this.moved && Math.abs(this.zoomTo - this.zoomAt) < .001
  }

  tag(s, dye) {
    const e = document.createElement('div')
    e.className = 'garden-name'
    this.dye(e, dye)
    this.write(e, s)
    this.names_.append(e)
    return e
  }

  dye(e, dye) { e.style.color = `#${dye.clone().lerp(new T3.Color('#fff'), .35).getHexString()}` }

  write(e, s) {
    e.textContent = e.name_ = s.name
    e.insertAdjacentHTML('afterbegin', icon(s))
  }

  // The names at the feet of the plants. One that would cover another goes to the nearest
  // free place, below or beside it. `b.named`: how much of it is there. A small box has no
  // room for them. `pointed`: the one that the pointer is on, which has its name in any case.
  names(all, front, pointed) {
    const w = this.box.clientWidth, h = this.box.clientHeight, used = [], small = w < 260
    for (const b of pointed ? [pointed, ...all.filter(b => b !== pointed)] : all) {
      const e = b.tag
      e.classList.toggle('pointed', b === pointed)
      if (e.name_ !== b.s.name || b.tagFor !== w) { this.write(e, b.s); b.tagWide = b.tagHigh = 0; b.tagFor = w }
      if (small || b.named <= 0) { e.style.opacity = 0; continue }
      const q = spot.set(b.x, 0, b.z + front * b.size).project(this.camera)
      if (b !== pointed && Math.abs(q.x) > 1.02) { e.style.opacity = 0; continue }
      const wide = (b.tagWide ||= e.offsetWidth) + 6, high = (b.tagHigh ||= e.offsetHeight) + 3, X = (q.x + 1) / 2 * w, Y = (1 - q.y) / 2 * h
      let x = X, y = Y, far = Infinity
      // Beside each name that is there already, or under it.
      for (const [u, v] of [[X, Y], ...used.flatMap(u => [[X, u.y + u.high], [u.x - (u.wide + wide) / 2, Y], [u.x + (u.wide + wide) / 2, Y]])]) {
        const x1 = clamp(u, wide / 2, Math.max(wide / 2, w - wide / 2)), y1 = Math.min(v, h - high), d = Math.hypot(x1 - X, y1 - Y)
        if (d < far && !used.some(q => Math.abs(q.x - x1) < (q.wide + wide) / 2 - .5 && Math.abs(q.y - y1) < high - .5)) { x = x1; y = y1; far = d }
      }
      if (b !== pointed && far > 55) { e.style.opacity = 0; continue }
      used.push({x, y, wide, high})
      e.style.opacity = b.named
      e.style.transform = `translate(${x.toFixed(1)}px, ${y.toFixed(1)}px) translateX(-50%)`
    }
  }

  dispose() {
    this.watch.disconnect()
    this.light.dispose()
    this.r.dispose()
    this.r.forceContextLoss()
    this.r.domElement.remove()
    this.names_.remove()
  }
}
