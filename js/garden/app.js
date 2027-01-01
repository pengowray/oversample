// The garden in Oversample's Garden box (src/components/pip/garden.rs). The app asks what is
// missing, gives it, and calls `frame` in each of the browser's frames. The one in an MP4
// export is in film.js.
import {openGarden} from './garden.js'
import {Debug} from './debug.js'
import {Listen, PIECE_S, STEP_S} from './listen.js'
import {Voice} from './voice.js'

// How much sound before a moment its picture is made from, and how far ahead of it the
// parts are made. Sound that is given slower comes faster than it would be heard.
const BEFORE_S = 9.6, AHEAD_S = 5
// The play position can go back by a little while a recording plays. After it has gone back by
// more, and then not for `SETTLES_MS`, the garden starts over if its picture lacks something:
// that takes too long to do at each step while the play bar is dragged.
const JITTER_S = .1, SETTLES_MS = 150
// Work on parts in one frame, ms, once there is a picture. A part takes a few ms.
const SLICE_MS = 7

export class Box {
  constructor(garden, labels) { this.g = garden; this.listen = new Listen(); if (labels) this.listen.labels = labels; this.ends = 0; this.first = null; this.was = this.back = 0 }
  get ahead() { return AHEAD_S * Math.min(3, this.slower) }
  // Where the parts for the picture at `s` begin.
  start(s) { return Math.max(0, Math.floor((s - BEFORE_S) / STEP_S)) * STEP_S }

  // Another sound, `ends` s long. `slower`: how many times slower than it was it is given.
  sound(ends, slower) { this.g.scene.notes_ = this.g.scene.voice_ = null; this.live = false; this.ends = ends; this.slower = slower; this.first = null; this.known = false; this.was = 0 }

  // Sound from the microphone, which `fresh` gives from `from` seconds on, a whole number of
  // 1/25 s. `frame` then shows the newest of it.
  hear(from, slower) {
    this.live = true; this.ends = Infinity; this.slower = slower; this.known = false; this.first = from
    this.listen.reset(from, slower, false, true)
    this.g.reset(from, slower, false, true)
    this.g.scene.notes_ = this.g.scene.voice_ = null
    this.shown = null
  }
  // `first`: the first column, 100 a second, from `from`.
  fresh(first, cols, level, keys, starts, wave, side) { this.listen.fresh(Math.round(this.first * 100) + first, cols, level, keys, starts, wave, side) }

  // The newest live sound. It comes in blocks, and the picture goes on at an even speed: just
  // so far behind that it seldom has to wait for a block.
  newest() {
    const {g, listen, slower} = this, t0 = performance.now(), dt = this.shown === null ? 0 : (t0 - this.when) / 1000 * slower
    for (let part; (part = listen.soon());) { g.add(part, this.shown ?? g.ready); if (performance.now() - t0 > (this.shown === null ? 60 : 12)) break }
    if (g.ready < this.first + .3 || this.shown === null && listen.cols / 100 - g.ready > .5) return 0
    this.when = t0
    let s = (this.shown ?? g.ready) + dt, room = g.ready - s
    if (room < 0 || room > .5 * slower) { s = g.ready; room = 0 }
    // The least that there was in about the last second.
    this.room = Math.min((this.room || 0) + dt * .06, room)
    s += this.room * .08
    this.shown = s
    listen.forget(s - BEFORE_S - 3)
    g.draw(s, true)
    this.debug?.draw(s)
    return 2
  }

  // Goes to `s` seconds: the parts before it are made again.
  begin(s) {
    this.aim = s
    this.first = this.start(s)
    this.listen.reset(this.first, this.slower, this.known)
    this.g.reset(this.first, this.slower, this.known)
    this.known = true
    // From where to where the parts were made without what BirdNET hears.
    this.without = null
  }

  // What is not here yet of what the picture at `s` and the next ones need: numbers of
  // pieces of sound, -1, moments of BirdNET, -1, then pieces whose voices and instruments are
  // missing. The first of each is needed first.
  missing(s) {
    if (this.live) return Int32Array.of(-1, -1)
    this.at(s)
    const l = this.listen, a = l.at, b = Math.min(this.ends, Math.max(a, s + this.ahead)), out = []
    for (let k = Math.max(0, Math.floor((a - .1) / PIECE_S)); k <= Math.floor((b + .5) / PIECE_S) && k * PIECE_S < this.ends; k++) if (!l.beds.has(k)) out.push(k)
    out.push(-1)
    const from = this.without ? this.without[0] : a
    for (let m = Math.max(0, Math.floor(from * 3 - .5)); m <= Math.floor(b * 3 + .5) && m / 3 < this.ends - .34; m++) if (!l.readings.has(m)) out.push(m)
    out.push(-1)
    for (let k = Math.max(0, Math.floor(from / PIECE_S)); k <= Math.floor(b / PIECE_S) && k * PIECE_S < this.ends; k++) if (!l.told.has(k * PIECE_S * 25)) out.push(k)
    return Int32Array.from(out)
  }
  // The app's lists are only there during the call.
  bed(k, cols, level, keys, starts, wave, side) { this.listen.bed(k, cols, level.slice(), keys.slice(), starts.slice(), wave, side.slice()) }
  // `who` is of the window that starts at moment `window`.
  reading(m, details, textures, window, who) {
    if (!this.listen.windows.has(window)) this.listen.window(window, who)
    this.listen.reading(m, details, textures, window)
  }

  // Voices and instruments, from frame `first` on, 25 a second.
  players(first, readings) { this.listen.players(first, readings.slice()) }
  // Which of the networks can be used: BirdNET, and the one for voices and instruments.
  hears(birdnet, players) {
    const old = this.listen.can
    this.listen.hears(birdnet, players)
    // One that can be used now gives more for the parts that are made.
    if (!this.live && this.first !== null && (birdnet && !old.birdnet || players && !old.players)) this.without = [this.without?.[0] ?? this.first, this.listen.at]
  }
  // The notes that are known between two times: start, end, MIDI number and how sure, of each.
  notes(from, to, list) {
    const old = this.g.scene.notes_
    this.g.scene.notes_ = {from, to, all: list.slice()}
    // A picture that stands still is drawn again with them.
    if (!old || old.from !== from || old.to !== to) this.g.stage.moved = true
  }
  // The notes between these two times are here.
  noted(from, to) { const N = this.g.scene.notes_; return !!N && N.from === from && N.to === to }
  // What is known of a voice between two times: see `Voice`.
  // `heard`: how many pieces of it have speech sounds, which come later than the rest.
  voice(from, to, heard, readings, syllables) {
    if (!this.voiced(from, to, heard)) this.g.stage.moved = true
    this.g.scene.voice_ = new Voice(from, to, heard, readings.slice(), syllables.slice())
  }
  voiced(from, to, heard) { const V = this.g.scene.voice_; return !!V && V.from === from && V.to === to && V.heard === heard }
  get speaks() { const {all, done} = this.g.scene.sound; return !!done && all.some(b => (b.s.group === 'People' || b.s.player === 'Voice') && b.s.here[Math.max(0, Math.floor(done / 4) - 1)] > 60) }

  get music() { const {all, D, done} = this.g.scene.sound; return !!done && all.some(b => b.s.group === 'Music' && b.s.here[Math.max(0, Math.floor(done / 4) - 1)] > 60) }

  at(s) {
    const {g} = this
    if (s < this.was - JITTER_S) this.back = performance.now()
    this.was = s
    // The garden forgets its oldest seconds and the sources that have gone as it goes on, so
    // where it began doesn't say what it still has.
    const lacks = () => (s < g.kept - JITTER_S || g.base > 0 && s < g.base + BEFORE_S - JITTER_S) && performance.now() - this.back > SETTLES_MS
    if (this.first === null || s > Math.max(this.aim, this.listen.at) + 3 * this.slower || g.base > 0 && s < g.base + 3 || lacks()) this.begin(s)
    // What BirdNET hears has come for parts that were made without it.
    else if (this.without) {
      // Parts that are no longer in the picture stay as they are.
      const [a, b] = this.without = [Math.max(this.without[0], s - BEFORE_S), this.without[1]]
      if (a >= b) { this.without = null; return }
      if (this.listen.heard(a, b, this.ends)) this.begin(s)
    }
  }

  // Draws the moment `s`. Returns 0 while the sound is not here yet, 1 when the picture is
  // made without what a network hears, 2 when it has all.
  frame(s, playing) {
    if (this.live) return this.newest()
    if (!this.ends) return 0
    s = Math.min(s, this.ends)
    this.at(s)
    const {g, listen} = this, t0 = performance.now(), need = Math.min(s + .1, this.ends + .2)
    while (listen.at < s + this.ahead && listen.at < this.ends + .4) {
      if (g.ready > need && performance.now() - t0 > SLICE_MS || performance.now() - t0 > 60) break
      let part = listen.next(this.ends)
      if (part === 'readings' && g.ready < s + .35) { const a = listen.at; part = listen.next(this.ends, true); if (typeof part !== 'string') this.without = [this.without?.[0] ?? a, a + STEP_S] }
      if (typeof part === 'string') break
      g.add(part, s)
    }
    // Enough stays to make the parts of this moment again.
    listen.forget(Math.min(listen.at, s, this.without?.[0] ?? s) - BEFORE_S - 3)
    if (g.ready < Math.min(need, this.ends) - .3) return 0
    if (g.draw(Math.min(s, g.ready), playing)) this.debug?.draw(Math.min(s, g.ready))
    return this.without ? 1 : 2
  }

  // Shows the horsetail with the frequencies (scale.js), or leaves it out.
  reed(on) { const {scene, stage} = this.g; if (scene.scale.on !== on) { scene.scale.on = on; stage.moved = true } }

  // Shows the debug view (debug.js) in an element, or no longer without one.
  watch(el) {
    if (this.debug?.el === (el || undefined)) return
    this.debug?.close()
    this.debug = el ? new Debug(this.g, el) : undefined
  }

  // The view as it was at the start.
  view() { const s = this.g.stage; s.turn = 0; s.lift = .3; s.zoomTo = 1; s.moved = true }
  dispose() { this.watch(null); this.g.dispose(); if (onScreen === this) onScreen = null }
}

export const labels = () => fetch('birdnet-v3-labels.tsv').then(r => r.ok ? r.text() : '', () => '')
// The box is also given to the tests.
let onScreen = null
export const openBox = async el => { const [garden, text] = await Promise.all([openGarden(el), labels()]); return globalThis.__oversample_garden = onScreen = new Box(garden, text) }
// A garden for a video, seen from where the one on the screen is seen now.
export const openFilm = async el => { const view = onScreen?.g.stage.view, {openFilm} = await import('./film.js'); return openFilm(el, view) }
