// The debug view: what is measured and heard in the sound, beside the picture that is made
// from it. Every row has one place, so that the eye can stay on it. All rows share one time
// axis, the last 10 s with the newest at the right. A row's own words change 3 times a second.
import {BANDS, KEYS, LOW_KEY, RATE, clamp, digitsOf, dyeOf, hzOfKey} from './kit.js'
import {FPS, S, T} from './follow.js'
import {PLAYERS, SECTION} from './listen.js'
import {chordDye, chordName} from './chords.js'
import {icon} from './icons.js'
import {SAID, VALUES} from './voice.js'
import {nth} from './again.js'

const LAST_S = 10, WORDS_MS = 330
const KINDS = [['Tone', '#79b8ff'], ['Harmonics', '#f0b550'], ['Pulses', '#ee86b7'], ['Noise', '#a9adb3']]
const PLAYED = [...PLAYERS, ['', 'Other music']].map(([player, name]) => ({group: 'Music', player, name}))
const OTHERS = ['People', 'Birds', 'Insects', 'Frogs', 'Mammals', 'Weather and water', 'Machines'].map(group => ({group, player: '', name: group}))
// BirdNET's kinds of recording, in its order.
const SCENERY = ['Insects', 'Music', 'Rain', 'Low rumble', 'Clicks', 'Motor', 'Many birds', 'Animal calls', 'People talking', 'Faint outdoor noise']
// In the order of the numbers in `Voice`, from 1 on. Each is higher than the one after it, so
// that they can be told apart without the colours.
const SPOKEN = [['Vowel', '#f0b550', 1], ['Hiss', '#a9adb3', .8], ['Stop', '#ee86b7', .45], ['Nasal', '#79b8ff', .6], ['Glide', '#8fcf9b', .7]]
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
    this.part('Music', [...PLAYED.map(q => ({...q, draw: this.source})), {name: 'Notes', tall: true, draw: this.notes}, {name: 'Chord', draw: this.chord}, {name: 'Song section', draw: this.section}], [['A sound starts', '#fff']])
    this.part('Other sounds', [...OTHERS, {group: '', player: '', name: 'Not identified'}].map(q => ({...q, draw: this.source})))
    this.part('Voice', [{name: 'Pitch', tall: true, draw: this.pitch}, {name: 'Formants', tall: true, draw: this.formants}, {name: 'Speech sounds', draw: this.spoken}, {name: 'Syllables', draw: this.syllables}], SPOKEN)
    this.part('Loudness', ['6 to 15 kHz', '2 to 6 kHz', '500 Hz to 2 kHz', '100 to 500 Hz'].map((name, i) => ({name, band: 3 - i, draw: this.band})), KINDS)
    this.part('Moments', [{name: 'Loudest moments', big: true, draw: this.moments}, {name: 'Bass hits', draw: this.moments}], 'Make arches and waves')
    this.part('Patterns', [{name: 'Rhythm', draw: this.rhythm}, {name: 'Repeated sounds', draw: this.repeats}, {name: 'Rising or falling', draw: this.slides}])
    this.part('Space', [{name: 'Distance', draw: this.distance}, {name: 'Echo', draw: this.echo}, {name: 'Left / right', tall: true, draw: this.sides}])
    this.part('Kind of recording', SCENERY.map((name, region) => ({name, region, half: true, draw: this.region})), 'Changes the water and sky')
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
      e.className = `garden-debug-row${r.tall ? ' tall' : ''}${r.half ? ' half' : ''}`
      const [name, strip, now] = ['b', 'i', 'span'].map(t => e.appendChild(document.createElement(t)))
      name.textContent = r.name
      if (r.group !== undefined) { r.dye = css(dyeOf({group: r.group, player: r.player})); name.insertAdjacentHTML('afterbegin', icon({name: '', group: r.group, player: r.player})); name.style.setProperty('--dye', r.dye) }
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
    canvas.width = Math.round(el.clientWidth * r); canvas.height = Math.round(high * r)
    canvas.style.width = `${el.clientWidth}px`; canvas.style.height = `${high}px`; canvas.style.left = 0
    for (const q of this.rows) { q.x = q.strip.offsetLeft; q.w = q.strip.offsetWidth; q.y = q.strip.offsetTop; q.h = q.strip.offsetHeight }
    this.w = w; this.high = high
    this.sized = true
    return !!h
  }

  // `time`: the moment of the picture.
  draw(time) {
    if (time === undefined || time === null) return
    this.at = time
    if (!this.sized && !this.size()) return
    const {scene} = this.g, {D, all} = scene.sound, c = this.c = this.canvas.getContext('2d'), r = devicePixelRatio, words = !(performance.now() - this.wrote < WORDS_MS)
    if (words) this.wrote = performance.now()
    c.setTransform(r, 0, 0, r, 0, 0)
    c.clearRect(0, 0, this.el.clientWidth, this.high)
    this.D = D; this.all = all; this.s = clamp(time - D.base, 0, Math.max(0, scene.sound.done - 1) / RATE)
    for (const q of this.rows) {
      c.setTransform(r, 0, 0, r, q.x * r, 0)
      this.w = q.w
      c.fillStyle = '#1b1c20'
      c.fillRect(0, q.y, q.w, q.h)
      const [on, said] = q.draw.call(this, q, c)
      // A line every 2 s.
      c.fillStyle = 'rgba(255, 255, 255, .16)'
      if (!q.half) for (let k = 1; k < 5; k++) c.fillRect(Math.round(q.w * k / 5), q.y, 1, q.h)
      if (on !== q.on) { q.on = on; q.e.classList.toggle('on', on) }
      if (words && said !== q.said) q.now.textContent = q.said = said
    }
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
    // In live sound the notes come up to about half a second after the sound, later on a slow
    // device. The newest ones that are known count as those of now.
    if (!N || !(D.base + s >= N.from && D.base + s <= N.to + 2)) return [false, '']
    const last = Math.min(s, N.to - D.base)
    for (let i = 0; i < N.all.length; i += 4) {
      const [from, to, midi] = N.all.subarray(i, i + 3), a = (from - D.base - s + LAST_S) / LAST_S * w, b = (Math.min(to - D.base, s) - s + LAST_S) / LAST_S * w, k = midi - LOW_KEY
      if (b < 0 || a > w || k < 0 || k >= KEYS || from - D.base > s) continue
      c.fillStyle = css(BANDS[Math.floor(digitsOf(hzOfKey(k)) / 100)])
      c.fillRect(Math.max(0, a), q.y + (q.h - 3) * (1 - clamp((midi - 28) / 72)), Math.max(1.5, b - Math.max(0, a)), 3)
      if (to - D.base >= last - .02) now.push(midi)
    }
    return [now.length > 0, now.sort((a, b) => a - b).slice(-4).map(nameOf).join(' ')]
  }

  // In the colours of the aurora, as high as how sure it is.
  chord(q) {
    const {scene} = this.g, {D, s} = this, music = s => D.regions[1][clamp(Math.floor(s * FPS), 0, T - 1)] > .25, of = s => scene.harmony(clamp(Math.floor(s * FPS), 0, T - 1), scene.sound.end)
    this.hill(q, s => music(s) ? of(s)[1] : 0, s => css(of(s)[3]))
    const now = of(s), on = music(s) && now[1] > .4
    return [on, on ? chordName(now[0]) : '']
  }

  // Three of the numbers that say which part of a song it is, as red, green and blue: parts
  // that are alike have one colour.
  section(q) {
    const {D} = this, at = (i, s) => D.section[i * T + clamp(Math.floor(s * FPS), 0, T - 1)], music = s => D.regions[1][clamp(Math.floor(s * FPS), 0, T - 1)] > .25
    const part = k => s => { let v = 0; for (let i = k; i < SECTION; i += 3) v += at(i, s) * (i % 2 ? 1 : -1); return Math.round(255 * clamp(.5 + .1 * v)) }, [r, g, b] = [0, 1, 2].map(part)
    this.hill(q, s => music(s) ? 1 : 0, s => `rgb(${r(s)}, ${g(s)}, ${b(s)})`)
    return [music(this.s), '']
  }

  // Draws the readings of the voice in these 10 s: `each(x, w, i)` for reading `i`, which is `w`
  // wide. Returns the voice and the number of the reading that is now, while it is known.
  voice(each) {
    const V = this.g.scene.voice_, {D, s, w} = this, now = V ? Math.floor((D.base + s - V.from) * SAID) : -1, wide = w / LAST_S / SAID
    if (!V || now < 0 || now >= V.count) return null
    for (let i = Math.max(0, now - LAST_S * SAID); i <= now; i++) each((V.from + i / SAID - D.base - s + LAST_S) / LAST_S * w, Math.max(1, wide), V.readings.subarray(i * VALUES, i * VALUES + VALUES))
    return V.readings.subarray(now * VALUES, now * VALUES + VALUES)
  }
  // From 60 Hz to 600 Hz, and from 200 Hz to 4 kHz. Both are even in octaves.
  pitch(q, c) {
    c.fillStyle = '#8fd8ff'
    const R = this.voice((x, w, r) => { if (r[1]) c.fillRect(x, q.y + (q.h - 2) * (1 - clamp(Math.log(r[1] / 60) / Math.log(10))), w, 2) })
    return [!!R?.[1], R?.[1] ? `${Math.round(R[1])} Hz` : '']
  }
  formants(q, c) {
    const R = this.voice((x, w, r) => { if (r[1]) for (let k = 2; k < 5; k++) if (r[k]) { c.fillStyle = css(BANDS[Math.floor(digitsOf(r[k]) / 100)]); c.fillRect(x, q.y + (q.h - 2) * (1 - clamp(Math.log(r[k] / 200) / Math.log(20))), w, 2) } }), f = R?.[1] ? [...R.subarray(2, 5)].filter(Boolean) : []
    return [f.length > 0, f.length ? `${f.map(hz => (hz / 1000).toFixed(1)).join(' ')} kHz` : '']
  }
  spoken(q, c) {
    const R = this.voice((x, w, r) => { const k = SPOKEN[r[5] - 1]; if (!k) return; c.fillStyle = k[1]; c.globalAlpha = .35 + .65 * r[6]; c.fillRect(x, q.y + q.h * (1 - k[2]), w + .3, q.h * k[2]) })
    c.globalAlpha = 1
    return [!!R?.[5], R?.[5] ? SPOKEN[R[5] - 1][0] : '']
  }
  syllables(q) {
    const V = this.g.scene.voice_, {D, s} = this, now = D.base + s
    if (!V?.knows(now)) return [false, '']
    const list = []
    for (let i = 0; i < V.syllables.length; i += 3) list.push([V.syllables[i + 1] - D.base, .9])
    this.ticks(q, list)
    const n = list.filter(([t]) => t <= s && t > s - 3).length
    return [n > 0, n ? `${(n / 3).toFixed(1)} a second` : '']
  }

  moments(q) {
    const {scene} = this.g, list = q.big ? scene.sound.big.map(b => [b[0], b[1]]) : scene.sound.events.filter(e => !e[2].soft).map(e => [e[0], e[1] * clamp(1 - e[2].place * 2.6)]).filter(e => e[1] > .05)
    this.ticks(q, list)
    return [list.some(e => e[0] <= this.s && this.s - e[0] < .4), '']
  }

  // The sources that are heard now, the loudest first.
  here() { const t = clamp(Math.floor(this.s * FPS), 0, T - 1), k = clamp(Math.floor(this.s * RATE), 0, S - 1); return this.all.filter(b => b.s.here[t] > 127).sort((a, b) => b.s.quick[k] - a.s.quick[k]) }

  // The starts of the source with the most even rhythm, and between them where it expects them.
  rhythm(q, c) {
    const {scene} = this.g, {s, w} = this, own = this.all.map(b => [b, scene.sound.rhythm(b, s)]).filter(([, r]) => r.even > .3).sort((a, b) => b[1].even - a[1].even)[0]
    if (!own) return [false, '']
    const [b, {each, at}] = own
    c.fillStyle = css(b.dye); c.globalAlpha = .45
    for (let t = s - at * each; t > s - 5; t -= each) { const x = (t - s + LAST_S) / LAST_S * w; c.fillRect(Math.floor(x) - 1, q.y, 3, q.h) }
    c.globalAlpha = 1
    this.ticks(q, b.hits.filter(h => !h[2].soft))
    return [true, `every ${(each / this.D.slower).toFixed(2)} s`]
  }

  // The starts of sounds that were heard before, higher the more often.
  repeats(q, c) {
    const {s, w} = this
    let last = null
    for (const b of this.all) for (const e of b.events) {
      if (!e.sound || e.t > s || e.t < s - LAST_S) continue
      const k = nth(e)
      if (k < 2) continue
      c.fillStyle = css(b.dye)
      const h = q.h * clamp(.35 + k * .08)
      c.fillRect((e.t - s + LAST_S) / LAST_S * w - 1, q.y + q.h - h, 2, h)
      if (!last || e.t > last[0]) last = [e.t, k]
    }
    return last && s - last[0] < 1 ? [true, `${last[1]} times`] : [false, '']
  }

  // Up from the middle: how fast the loudest frequency rises. Down: how fast it falls.
  slides(q, c) {
    const {scene} = this.g, {w} = this, at = s => { const t = clamp(Math.floor(s * RATE), 0, S - 1); let k = 0; for (let i = 1; i < KEYS; i++) if (this.D.keys[i * S + t] > this.D.keys[k * S + t]) k = i; const [v, loud] = scene.sound.slide(k, s); return loud > .2 ? v : 0 }
    c.fillStyle = '#8fd8ff'
    for (let x = 0; x < w; x += 2) { const s = this.when(x); if (s < .1) continue; const h = Math.tanh(at(s) / 3) * q.h / 2; if (Math.abs(h) > .4) c.fillRect(x, q.y + q.h / 2 - Math.max(0, h), 2, Math.abs(h)) }
    const v = at(this.s)
    return [Math.abs(v) > .6, v > .6 ? 'Rising' : v < -.6 ? 'Falling' : '']
  }

  // A line for each source, higher the nearer it is.
  distance(q) {
    const {scene} = this.g, near = (b, s) => { const v = b.s.near[clamp(Math.floor(s * FPS), 0, T - 1)]; return v ? (v - 1) / 254 : null }
    for (const b of this.all) this.line(q, b, s => near(b, s))
    const b = this.here().find(b => near(b, this.s) !== null), v = b ? scene.sound.afar(b, this.s) : 0
    return b ? [true, v < .3 ? 'Near' : v < .65 ? 'Further away' : 'Far away'] : [false, '']
  }
  echo(q) {
    const {scene} = this.g
    for (const b of this.all) this.line(q, b, s => { const v = scene.sound.echo(b, s); return v ? (Math.log2(v) + 4) / 6 : null })
    const b = this.here().find(b => scene.sound.echo(b, this.s)), v = b ? scene.sound.echo(b, this.s) / this.D.slower : 0
    return b ? [true, `${v.toFixed(v < 1 ? 2 : 1)} s`] : [false, '']
  }
  // The starts of sounds: left is up, right is down. Larger the more they stand out.
  sides(q, c) {
    const {s, w} = this
    let last = null, mono = false
    c.fillStyle = 'rgba(255, 255, 255, .16)'
    c.fillRect(0, q.y + q.h / 2, w, 1)
    for (const [t, sal, e] of this.g.scene.sound.events) {
      if (e.soft || t > s || t < s - LAST_S) continue
      mono = e.side === null
      if (mono) continue
      const r = 1 + 1.5 * clamp(sal)
      c.fillStyle = css(e.b.dye)
      c.fillRect(clamp((t - s + LAST_S) / LAST_S * w - r, 0, w - 2 * r), q.y + r + (q.h - 2 * r) * (1 + e.side) / 2 - r, 2 * r, 2 * r)
      if (!last || t > last[0]) last = [t, e.side]
    }
    if (!last || mono) return [false, mono ? 'Mono' : '']
    return s - last[0] < 1 ? [true, last[1] < -.25 ? 'Left' : last[1] > .25 ? 'Right' : 'Middle'] : [false, '']
  }
  // A line of a source, where it is heard. `level(seconds)`: 0 to 1, null where not known.
  line(q, b, level) {
    const {c, w} = this
    c.fillStyle = css(b.dye)
    for (let x = 0; x < w; x++) {
      const s = this.when(x), v = s < 0 || b.s.here[clamp(Math.floor(s * FPS), 0, T - 1)] < 128 ? null : level(s)
      if (v !== null) c.fillRect(x, q.y + (q.h - 2) * (1 - clamp(v)), 1, 2)
    }
  }

  region(q) {
    const a = this.g.scene.sound.heard[q.region], level = s => a[clamp(Math.floor(s * FPS), 0, T - 1)], v = level(this.s)
    this.hill(q, level, () => '#8fae9b')
    return [v > .25, `${Math.round(clamp(v) * 100)}%`]
  }

  // The frequencies at the horsetail.
  places() {
    const {stage, scene} = this.g, at = scene.scale.at, w = stage.box.clientWidth, h = stage.box.clientHeight
    for (const [hz, e] of this.heights) {
      const real = hz * scene.sound.D.slower, text = real < 1000 ? `${real} Hz` : `${real / 1000} kHz`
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
