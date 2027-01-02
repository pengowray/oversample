// The garden in an MP4 export (src/components/pip/garden/video.rs). It is out of sight, and
// waits for all that a picture is made from. The one on the screen (app.js) draws what there is.
//
//   const f = await openFilm(box, view)
//   f.sound(ends, slower); f.hears(birdnet, players)
//   f.missing(14.2)          as in app.js. Asked again until nothing is missing
//   f.grow(14.2)             makes the parts up to a moment, and says what else it needs
//   f.picture(14.2, 1.5, true)   a canvas, with 1.5 pixels for each of the box's and the names
import {Box, labels} from './app.js'
import {openGarden} from './garden.js'
import {FPS} from './follow.js'
import {PIECE_S, STEP_S} from './listen.js'

// Sound that is listened to before the first picture, at least: which sources there are, and how
// loud "loud" is, comes from it. It begins at a multiple of WHOLE_S, so that a moment has the
// same picture in most videos of a part of a recording.
const BEFORE_S = 10, WHOLE_S = 8
// The parts are made up to this long after a picture's moment. The last things that are worked
// out of a moment come from the sound up to 0.2 s after it.
const AFTER_S = .4
// How long before a moment there must have been music or a voice for its picture to need the
// notes or the voice: a note leaves the horsetail for 2.4 s, and the petals of what is said stay
// for 9.2 s.
const NOTES_S = 5, VOICE_S = 9.6
const NOTES = 1, VOICE = 2
// Two videos can have a moment with another last digit, and much of the garden changes at whole
// 1/25 s: a moment that is just before one of these in one video has to be so in the other.
const exact = s => Math.round(s * 1e6) / 1e6 + 1e-7

export class Film extends Box {
  start(s) { return Math.max(0, Math.floor((s - BEFORE_S) / WHOLE_S)) * WHOLE_S }
  // Up to where the parts are made for the picture at `s`.
  until(s) { return Math.min(s, this.ends) + AFTER_S }

  missing(s) {
    s = exact(s)
    if (this.first === null) this.begin(s)
    const l = this.listen, last = Object.create(l), sound = [], moments = [], players = []
    if (l.at < this.until(s)) {
      // What the first and the last part need.
      while (last.at + STEP_S < this.until(s)) last.i += STEP_S * FPS
      const {pieces: [p], moments: [m]} = l.needs, {pieces: [, q], moments: [, n]} = last.needs
      for (let k = p; k <= q && k * PIECE_S < this.ends; k++) if (!l.beds.has(k)) sound.push(k)
      if (l.can.birdnet) for (let k = m; k <= n && k / 3 < this.ends - .34; k++) if (!l.readings.has(k)) moments.push(k)
      if (l.can.players) for (let k = Math.floor(l.at / PIECE_S); k * PIECE_S < Math.min(last.at + STEP_S, this.ends); k++) if (!l.told.has(k * PIECE_S * FPS)) players.push(k)
    }
    return Int32Array.of(...sound, -1, ...moments, -1, ...players)
  }

  // Makes the parts for the picture at `s`, also when what BirdNET hears of them is missing.
  // Gives NOTES and VOICE, added, when it needs them, and -1 when some of the sound is missing.
  grow(s) {
    s = exact(s)
    const {g, listen} = this, {scene} = g
    while (listen.at < this.until(s)) {
      const at = listen.at
      let part = listen.next(this.ends)
      if (part === 'readings') part = listen.next(this.ends, true)
      if (typeof part === 'string') return -1
      g.add(part, at)
    }
    listen.forget(listen.at - 8)
    const notes = this.had(s, NOTES_S, b => b.s.group === 'Music'), voice = this.had(s, VOICE_S, b => b.s.group === 'People' || b.s.player === 'Voice')
    if (!notes) scene.notes_ = null
    if (!voice) scene.voice_ = null
    return (notes && NOTES) + (voice && VOICE)
  }
  // A source of a kind is there at `s`, or was in the `secs` before it.
  had(s, secs, kind) {
    const {all, done} = this.g.scene.sound, at = t => Math.floor((t - this.g.base) * FPS), a = Math.max(0, at(s - secs)), b = Math.min(at(s + .1), Math.floor(done / 4))
    return all.some(q => kind(q) && q.s.here.subarray(a, b + 1).some(v => v > 60))
  }

  // The picture of the moment `s`. `scale`: its pixels for each of the box's.
  picture(s, scale, names) {
    const {g} = this, {stage} = g, {box, r} = stage, c = this.canvas ||= document.createElement('canvas'), w = Math.round(box.clientWidth * scale), h = Math.round(box.clientHeight * scale)
    if (r.getContext().isContextLost()) throw new Error('the graphics card stopped')
    if (this.size !== `${w} ${h}`) { this.size = `${w} ${h}`; c.width = w; c.height = h; stage.ratio = scale; stage.size() }
    g.film(Math.min(exact(s), this.ends, g.ready))
    const ctx = c.getContext('2d')
    ctx.setTransform(1, 0, 0, 1, 0, 0)
    ctx.drawImage(r.domElement, 0, 0, w, h)
    ctx.scale(scale, scale)
    if (names) for (const e of stage.names_.children) write(ctx, e, stage.names_.getBoundingClientRect())
    return c
  }
}

// A shadow of the page's styles: "rgb(0, 0, 0) 0px 0px 3px". Its colour, how soft it is, and how
// far it goes out.
const shadowOf = text => { const [, colour, soft, out] = text.match(/^(\w+\([^)]*\)) \S+ \S+ ([\d.]+)px(?: ([\d.]+)px)?/) || []; return {colour, soft: +soft, out: +(out || 0)} }

// Draws a name as the page has it (`.garden-name` in css/garden.css).
function write(ctx, e, from) {
  const style = getComputedStyle(e), on = +style.opacity, at = q => { const r = q.getBoundingClientRect(); return [r.left - from.left, r.top - from.top, r.width, r.height] }
  if (on < .01) return
  const [x, y, w, h] = at(e), round = parseFloat(style.borderRadius) || 0, k = ctx.getTransform().a
  ctx.save()
  ctx.globalAlpha = on
  const box = (out = 0) => { const p = new Path2D(); p.roundRect(x - out, y - out, w + 2 * out, h + 2 * out, round + out); return p }, around = shadowOf(style.boxShadow), under = shadowOf(style.textShadow)
  if (around.colour) {
    // As in a page, only outside the name's own background. The shape that has the shadow is
    // out of the picture.
    const far = 1e4, all = box(), shape = new Path2D()
    all.rect(x - 99, y - 99, w + 198, h + 198)
    shape.addPath(box(around.out), new DOMMatrix([1, 0, 0, 1, far, 0]))
    ctx.save()
    ctx.clip(all, 'evenodd')
    // The canvas doesn't scale a shadow with the rest.
    Object.assign(ctx, {shadowColor: around.colour, shadowBlur: around.soft * k, shadowOffsetX: -far * k, fillStyle: '#000'})
    ctx.fill(shape)
    ctx.restore()
  }
  ctx.fillStyle = style.backgroundColor
  ctx.fill(box())
  ctx.fillStyle = ctx.strokeStyle = style.color
  for (const q of e.querySelectorAll('svg')) {
    const [x, y, w] = at(q)
    ctx.save()
    ctx.translate(x, y)
    ctx.scale(w / q.viewBox.baseVal.width, w / q.viewBox.baseVal.width)
    Object.assign(ctx, {lineWidth: +q.getAttribute('stroke-width'), lineCap: 'round', lineJoin: 'round'})
    for (const p of q.querySelectorAll('path')) { const d = new Path2D(p.getAttribute('d')); p.hasAttribute('fill') ? ctx.fill(d, 'evenodd') : ctx.stroke(d) }
    ctx.restore()
  }
  ctx.font = `${style.fontWeight} ${style.fontSize} ${style.fontFamily}`
  if (under.colour) Object.assign(ctx, {shadowColor: under.colour, shadowBlur: under.soft * k})
  for (const q of e.childNodes) {
    if (q.nodeType !== Node.TEXT_NODE) continue
    const range = document.createRange()
    range.selectNode(q)
    const [x, y] = at(range)
    ctx.fillText(q.data, x, y + ctx.measureText(q.data).fontBoundingBoxAscent)
  }
  ctx.restore()
}

// `view`: from where the garden is seen (`view` in stage.js).
export async function openFilm(box, view) {
  const [garden, text] = await Promise.all([openGarden(box, 1), labels()])
  if (view) garden.stage.view = view
  return new Film(garden, text)
}
