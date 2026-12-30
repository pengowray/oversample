// The debug view: what is measured and heard in the sound, beside the picture that is made
// from it. Every row has one place, so that the eye can stay on it. All rows share one time
// axis, the last 10 s with the newest at the right. A row's own words change 3 times a second.
import {BANDS, KEYS, LOW_KEY, RATE, clamp, digitsOf, dyeOf, hzOfKey} from './kit.js'
import {FPS, S, T} from './follow.js'
import {icon} from './icons.js'

const LAST_S = 10, WORDS_MS = 330
const KINDS = [['Tone', '#79b8ff'], ['Harmonics', '#f0b550'], ['Pulses', '#ee86b7'], ['Noise', '#a9adb3']]
const PLAYED = [['Drums', 'Drums'], ['Voice', 'Singing'], ['Strings', 'Strings'], ['Guitar', 'Guitar'], ['Keys', 'Keyboard'], ['Wind', 'Wind instruments'], ['Synth', 'Synthesizer'], ['', 'Other music']].map(([player, name]) => ({group: 'Music', player, name}))
const OTHERS = ['People', 'Birds', 'Insects', 'Frogs', 'Mammals', 'Weather and water', 'Machines'].map(group => ({group, player: '', name: group}))
// BirdNET's kinds of recording, in its order.
const SCENERY = ['Insects', 'Music', 'Rain', 'Low rumble', 'Clicks', 'Motor', 'Many birds', 'Animal calls', 'People talking', 'Faint outdoor noise']
const NOTE = ['C', 'C♯', 'D', 'D♯', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'A♯', 'B']
const nameOf = midi => NOTE[midi % 12] + (Math.floor(midi / 12) - 1)
const css = c => `#${c.getHexString()}`

export class Debug {
  // `g`: the garden (garden.js). `el`: the element that gets the rows.
  constructor(g, el) {
    this.g = g; this.el = el
    el.innerHTML = '<div class="garden-debug-axis"><span></span><span>10 s ago</span><span>Now</span></div>'
    this.canvas = document.createElement('canvas')
    this.rows = []
    this.part('Music', [...PLAYED.map(q => ({...q, draw: this.source})), {name: 'Notes', tall: true, draw: this.notes}], [['A sound starts', '#fff']])
    this.part('Other sounds', [...OTHERS, {group: '', player: '', name: 'Not identified'}].map(q => ({...q, draw: this.source})))
    this.part('Loudness', ['6 to 15 kHz', '2 to 6 kHz', '500 Hz to 2 kHz', '100 to 500 Hz'].map((name, i) => ({name, band: 3 - i, draw: this.band})), KINDS)
    this.part('Moments', [{name: 'Loudest moments', big: true, makes: 'Arches', draw: this.moments}, {name: 'Bass hits', makes: 'Waves', draw: this.moments}])
    this.part('Kind of recording', SCENERY.map((name, region) => ({name, region, draw: this.region})), 'Changes the water and sky')
    el.append(this.canvas)
    this.watch = new ResizeObserver(() => { this.sized = false; this.draw(this.at) })
    this.watch.observe(el)
    // The heights of the horsetail's joints, in the picture.
    this.heights = [100, 1000, 10000].map(hz => { const e = document.createElement('div'); e.className = 'garden-height'; g.stage.names_.append(e); return [hz, e] })
    g.scene.debug = true
    g.stage.moved = true
  }

  // `key`: the colours in the strips, or what the rows change in the picture.
  part(title, rows, key) {
    const h = document.createElement('h3')
    h.textContent = title
    if (typeof key === 'string') h.append(Object.assign(document.createElement('em'), {textContent: key}))
    else for (const [name, colour] of key || []) { const e = document.createElement('span'); e.textContent = name; e.style.setProperty('--dye', colour); h.append(e) }
    this.el.append(h)
    for (const r of rows) {
      const e = document.createElement('div')
      e.className = r.tall ? 'garden-debug-row tall' : 'garden-debug-row'
      const [name, strip, now] = ['b', 'i', 'span'].map(t => e.appendChild(document.createElement(t)))
      name.textContent = r.name
      if (r.group !== undefined) { r.dye = css(dyeOf(r, 0)); name.insertAdjacentHTML('afterbegin', icon({name: '', group: r.group, player: r.player})); name.style.setProperty('--dye', r.dye) }
      this.el.append(e)
      this.rows.push(Object.assign(r, {e, strip, now, on: null, said: ''}))
    }
  }

  size() {
    const {el, canvas} = this, first = this.rows[0].strip, w = first.offsetWidth, h = el.scrollHeight, r = devicePixelRatio
    if (!w) return false
    canvas.style.display = 'none'
    const high = el.scrollHeight
    canvas.style.display = ''
    canvas.width = Math.round(w * r); canvas.height = Math.round(high * r)
    canvas.style.width = `${w}px`; canvas.style.height = `${high}px`; canvas.style.left = `${first.offsetLeft}px`
    for (const q of this.rows) { q.y = q.strip.offsetTop; q.h = q.strip.offsetHeight }
    this.w = w; this.high = high
    this.sized = true
    return !!h
  }

  // `time`: the moment of the picture.
  draw(time) {
    if (time === undefined || time === null) return
    this.at = time
    if (!this.sized && !this.size()) return
    const {scene} = this.g, {D, all} = scene, c = this.c = this.canvas.getContext('2d'), r = devicePixelRatio, words = !(performance.now() - this.wrote < WORDS_MS)
    if (words) this.wrote = performance.now()
    c.setTransform(r, 0, 0, r, 0, 0)
    c.clearRect(0, 0, this.w, this.high)
    this.D = D; this.all = all; this.s = clamp(time - D.base, 0, Math.max(0, scene.done - 1) / RATE)
    for (const q of this.rows) {
      c.fillStyle = '#1b1c20'
      c.fillRect(0, q.y, this.w, q.h)
      const [on, said] = q.draw.call(this, q, c)
      if (on !== q.on) { q.on = on; q.e.classList.toggle('on', on) }
      if (words && said !== q.said) q.now.textContent = q.said = said
    }
    // A line every 2 s.
    c.fillStyle = 'rgba(255, 255, 255, .16)'
    for (const q of this.rows) for (let k = 1; k < 5; k++) c.fillRect(Math.round(this.w * k / 5), q.y, 1, q.h)
    this.places()
  }

  // The time at `x` of a strip, in seconds as the scene has them.
  when(x) { return this.s - LAST_S * (1 - (x + .5) / this.w) }
  // A strip as high as `level(seconds)`, 0 to 1, is.
  hill(q, level, colour) {
    const {c, w} = this
    let was = null
    for (let x = 0; x < w; x++) {
      const s = this.when(x)
      if (s < 0) continue
      const v = clamp(level(s)), dye = colour(s)
      if (v < .02) continue
      if (dye !== was) c.fillStyle = was = dye
      c.fillRect(x, q.y + q.h * (1 - v), 1, q.h * v)
    }
  }
  // White lines for what starts at these times, as high as how much it does in the picture.
  ticks(q, list) {
    this.c.fillStyle = '#fff'
    for (const [s, v] of list) { const x = (s - this.s + LAST_S) / LAST_S * this.w; if (x >= 0 && s <= this.s) this.c.fillRect(Math.floor(x), q.y + q.h * (1 - clamp(v)), 1, q.h * clamp(v)) }
  }

  source(q) {
    const {D, s} = this, own = this.all.filter(b => b.s.group === q.group && (b.s.player || '') === q.player), t = clamp(Math.floor(s * FPS), 0, T - 1), here = own.filter(b => b.s.here[t] > 127)
    for (const b of own) {
      const dye = css(b.dye)
      this.hill(q, s => { const t = clamp(Math.floor(s * FPS), 0, T - 1); return b.s.quick[Math.min(S - 1, Math.floor(s * RATE))] * b.s.here[t] / 255 }, () => dye)
      this.ticks(q, b.hits.filter(h => !h[2].soft))
    }
    if (!here.length) return [false, '']
    // A species' own name, or else what kind of sound it is.
    const names = here.map(b => b.s.name).filter(n => n && n !== q.name && n !== q.group)
    if (names.length) return [true, names.join(', ')]
    const b = here[0], v = ['tone', 'stack', 'pulses', 'noise'].map((k, i) => b.s[k][t] / [.12, .75, .19, .3][i])
    return [true, D && Math.max(...v) > 0 ? KINDS[v.indexOf(Math.max(...v))][0] : '']
  }

  band(q) {
    const {D, s} = this, kind = s => { const t = clamp(Math.floor(s * FPS), 0, T - 1); let top = .02, k = -1; D.kinds.forEach((a, i) => { const v = a[q.band][t] / [.12, .75, .19, .3][i]; if (v > top) { top = v; k = i } }); return k }, level = s => D.bands[q.band][Math.min(S - 1, Math.floor(s * RATE))]
    // Without BirdNET the kind is not known.
    this.hill(q, level, s => KINDS[kind(s)]?.[1] || '#7c828c')
    const on = level(s) > .12
    return [on, on && KINDS[kind(s)]?.[0] || '']
  }

  notes(q) {
    const {c, D, s, w} = this, N = this.g.scene.notes_, now = []
    if (!N || !(D.base + s >= N.from && D.base + s <= N.to + .3)) return [false, '']
    for (let i = 0; i < N.all.length; i += 4) {
      const [from, to, midi] = N.all.subarray(i, i + 3), a = (from - D.base - s + LAST_S) / LAST_S * w, b = (Math.min(to - D.base, s) - s + LAST_S) / LAST_S * w, k = midi - LOW_KEY
      if (b < 0 || a > w || k < 0 || k >= KEYS || from - D.base > s) continue
      c.fillStyle = css(BANDS[Math.floor(digitsOf(hzOfKey(k)) / 100)])
      c.fillRect(Math.max(0, a), q.y + (q.h - 3) * (1 - clamp((midi - 28) / 72)), Math.max(1.5, b - Math.max(0, a)), 3)
      if (to - D.base >= s) now.push(midi)
    }
    return [now.length > 0, now.sort((a, b) => a - b).slice(-4).map(nameOf).join(' ')]
  }

  moments(q) {
    const {scene} = this.g, list = q.big ? scene.big.map(b => [b[0], b[1]]) : scene.events.filter(e => !e[2].soft).map(e => [e[0], e[1] * clamp(1 - e[2].place * 2.6)]).filter(e => e[1] > .05)
    this.ticks(q, list)
    return [list.some(e => e[0] <= this.s && this.s - e[0] < .4), q.makes]
  }

  region(q) {
    const a = this.g.scene.heard[q.region], level = s => a[clamp(Math.floor(s * FPS), 0, T - 1)], v = level(this.s)
    this.hill(q, level, () => '#8fae9b')
    return [v > .25, `${Math.round(clamp(v) * 100)}%`]
  }

  // The frequencies at the horsetail.
  places() {
    const {stage, scene} = this.g, at = scene.scale.at, w = stage.box.clientWidth, h = stage.box.clientHeight
    for (const [hz, e] of this.heights) {
      const real = hz * scene.D.slower, text = real < 1000 ? `${real} Hz` : `${real / 1000} kHz`
      if (e.textContent !== text) e.textContent = text
      if (!at) { e.style.opacity = 0; continue }
      const v = scene.scale.q.set(at.x, at.y(hz), at.z).project(stage.camera)
      e.style.opacity = 1
      e.style.transform = `translate(${((v.x + 1) / 2 * w).toFixed(1)}px, ${((1 - v.y) / 2 * h).toFixed(1)}px) translate(9px, -50%)`
    }
  }

  close() {
    this.watch.disconnect()
    this.el.replaceChildren()
    for (const [, e] of this.heights) e.remove()
    this.g.scene.debug = false
    this.g.stage.moved = true
  }
}
