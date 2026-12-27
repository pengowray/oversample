// The page of build_features.py's results: the features ranked by how rare their
// last change was, the sources, a picture of the sound, and the loom.
import {icon} from './icons.js'
import {Loom, dyesOf} from './loom.js'
import {Bodies} from './bodies.js'
import {Echoes} from './echoes.js'
import {openGarden} from './garden/garden.js'
import {Feed} from './prepared.js'

const $ = id => document.getElementById(id), audio = $('audio')
const {fps, curves, features, together, recordings} = FEATURES, N = features.length, ROWS = 96
const SHOWN = 12, FADE_S = 2.5
const state = {order: 'changed', show: 'level', scene: 'garden'}
let D = null

// ---- a recording's data ----------------------------------------------------

async function read(clip) {
  const about = recordings[clip.id], T = about.moments
  const buf = await (await fetch(`clips/${clip.id}-features.bin`)).arrayBuffer()
  const here = new Uint8Array(buf, 0, N * T), change = new Int8Array(buf, N * T, N * T)
  let at = Math.ceil(2 * N * T / 4) * 4
  const value = new Float32Array(buf, at, N * T)
  at += 4 * N * T
  const sources = about.sources.map(s => {
    // BirdNET's names are for sounds at their own speed.
    const o = {...s, name: clip.slower > 1 ? `Like ${s.name.toLowerCase()}` : s.name}
    curves.forEach((c, i) => o[c] = new Uint8Array(buf, at + i * T, T))
    at += curves.length * T
    o.mine = new Uint8Array(buf, at, ROWS * T)
    at += ROWS * T
    return o
  })
  // At 100 a second: how loud each source is, and each of 4 bands.
  const L = (buf.byteLength - at) / (sources.length + 4)
  const quick = Array.from({length: sources.length + 4}, (_, i) => Float32Array.from(new Uint8Array(buf, at + i * L, L), v => v / 255))
  sources.forEach((s, i) => s.quick = quick[i])
  // The spectrogram's windows are 32 ms long, so a level needs some steps to rise.
  // At a start it has at once the height that it gets to in the next 60 ms.
  const snap = (q, starts) => starts.forEach(([at]) => { const i = Math.ceil(at * 100), top = Math.max(...q.slice(i, i + 7)); for (let j = i; j < Math.min(q.length, i + 6); j++) q[j] = Math.max(q[j], top) })
  sources.forEach(s => snap(s.quick, s.hits))
  about.starts.forEach((e, b) => snap(quick[sources.length + b], e))
  // How rare the last change was, falling as time passes. A feature that went
  // away counts for less than one that came.
  const heat = new Float32Array(N * T), k = Math.exp(-1 / fps / FADE_S)
  for (let i = 0; i < N; i++) for (let t = 0, h = 0; t < T; t++) {
    const c = change[i * T + t] / 127
    h = Math.max(h * k, c >= 0 ? c : -c * .6)
    heat[i * T + t] = h
  }
  const d = {clip, about, T, together, fps: T / clip.seconds, starts: about.starts, bands: quick.slice(sources.length), here, change, value, sources, heat, level: await levels(clip, T, 'level'), stands: await levels(clip, T, 'both-1')}
  d.name = i => /^species\d/.test(features[i].id) ? about.species[+features[i].id.slice(7)] : features[i].name
  // The features at the top 5 times a second. One that usually changes together
  // with a higher one is given with it, so 12 rows are 12 different things.
  d.tops = {}
  for (const order of ['changed', 'telling']) {
    d.tops[order] = []
    for (let t = 0; t < T; t += 5) {
      const before = new Set((d.tops[order].at(-1) || []).map(r => r.i))
      const s = features.map((f, i) => {
        const h = here[i * T + t] / 255
        const v = order === 'changed' ? heat[i * T + t] : f.kind === 'value' ? 0 : h * f.tells
        // One already in the list stays until another is clearly over it.
        return {i, v: v * (before.has(i) ? 1.12 : 1)}
      }).filter(r => r.v > .02).sort((a, b) => b.v - a.v)
      const out = []
      for (const r of s) {
        const over = out.find(o => together[o.i].includes(r.i))
        if (over) over.with.push(r.i)
        else if (out.length < SHOWN) out.push({...r, with: []})
      }
      d.tops[order].push(out)
    }
  }
  return d
}

// A picture of build.py as levels [ROWS, T], low frequencies first.
async function levels(clip, T, map) {
  const im = await picture(`clips/${clip.id}-${map}.png`), c = document.createElement('canvas'), g = c.getContext('2d', {willReadFrequently: true})
  c.width = im.width
  c.height = im.height
  g.drawImage(im, 0, 0)
  const p = g.getImageData(0, 0, c.width, c.height).data, out = new Uint8Array(ROWS * T)
  for (let r = 0; r < ROWS; r++) for (let t = 0; t < T; t++) {
    const y = Math.floor((ROWS - .5 - r) / ROWS * im.height)
    let v = 0
    for (let x = Math.floor(t / T * im.width); x < (t + 1) / T * im.width; x++) v = Math.max(v, p[(y * im.width + x) * 4])
    out[r * T + t] = v
  }
  return out
}

// ---- the list ---------------------------------------------------------------

const khz = f => f >= 1000 ? `${(f / 1000).toFixed(f < 9950 ? 1 : 0)} kHz` : `${Math.round(f)} Hz`
const NOTE = ['C', 'C♯', 'D', 'D♯', 'E', 'F', 'F♯', 'G', 'G♯', 'A', 'A♯', 'B']
function say(f, v) {
  if (f.unit === 'Hz') return khz(2 ** v * D.clip.slower)
  if (f.unit === 'note') return NOTE[Math.round(v) % 12] + (Math.floor(Math.round(v) / 12) - 1)
  if (f.unit === '/s') return `${(2 ** v).toFixed(0)} a second`
  if (f.unit === 's') return `${(2 ** v).toFixed(1)} s`
  if (f.unit === 'dB') return `${v.toFixed(0).replace('-', '−')} dB`
  if (f.unit === 'notes') return `${Math.round(v)}`
  if (f.id === 'open') return v < .7 ? 'closed' : v > 1.3 ? 'open' : 'middle'
  if (f.id === 'back') return v < .7 ? 'front' : v > 1.3 ? 'back' : 'middle'
  return f.kind === 'share' ? `${Math.round(v * 100)}%` : ''
}
const bandText = f => f.band ? `, ${khz(f.band[0] * D.clip.slower).replace(/ k?Hz/, m => f.band[1] >= 1000 === f.band[0] >= 1000 ? '' : m)} to ${khz(f.band[1] * D.clip.slower)}` : ''
const label = i => features[i].band ? D.name(i).split(',')[0] + bandText(features[i]) : D.name(i)
const rows = new Map()
function row(i) {
  if (!rows.has(i)) {
    const el = document.createElement('div')
    el.className = 'row'
    el.innerHTML = '<div><b></b><small></small></div><div class="m"><i></i></div><div class="m c"><i></i></div><em></em>'
    $('list').append(el)
    rows.set(i, {el, name: el.querySelector('b'), sub: el.querySelector('small'), here: el.querySelector('.m i'), change: el.querySelector('.c i'), say: el.querySelector('em')})
  }
  return rows.get(i)
}
function list(t) {
  const top = D.tops[state.order][Math.floor(t / 5)] || [], on = new Set(top.map(r => r.i))
  for (const [i, r] of rows) if (!on.has(i)) r.el.classList.remove('on')
  top.forEach((q, k) => {
    const r = row(q.i), f = features[q.i], j = q.i * D.T + t
    const text = label(q.i)
    if (r.name.textContent !== text) r.name.textContent = r.el.title = text
    const sub = f.model + (state.order === 'telling' ? `, tells ${Math.round(f.tells * 100)}% of the kind` : q.with.length ? `, with ${q.with.slice(0, 2).map(label).join(', ')}${q.with.length > 2 ? ` and ${q.with.length - 2} more` : ''}` : '')
    if (r.sub.textContent !== sub) r.sub.textContent = sub
    r.el.style.transform = `translateY(${k * 38}px)`
    r.el.classList.add('on')
    r.here.style.transform = `scaleX(${f.kind === 'value' ? 0 : D.here[j] / 255})`
    const c = D.change[j] / 127
    r.change.className = c < 0 ? 'd' : ''
    r.change.style.transform = `scaleX(${c / 2})`
    r.say.textContent = say(f, D.value[j])
  })
}

function sources(t, fresh) {
  if (fresh) {
    const dyes = dyesOf(D.sources)
    $('sources').innerHTML = D.sources.length ? '' : '<span style="color:var(--soft)">No source over 30% in this recording</span>'
    D.sources.forEach((s, k) => {
      const el = document.createElement('div')
      el.className = 'src'
      el.innerHTML = `<b></b><span></span><div class="m"><i></i></div><em></em>`
      el.children[0].innerHTML = `<i class="dye" style="background:#${dyes[k].getHexString()}"></i>${icon(s)}`
      el.children[0].append(s.name)
      el.children[1].textContent = el.children[1].title = s.group && s.group !== s.name && D.clip.slower === 1 ? s.group : ''
      $('sources').append(el)
      s.el = el
    })
  }
  D.sources.forEach(s => {
    const on = s.here[t] > 127, sure = s.sure[t] / 255
    let q = 0
    while (t - q >= 0 && s.sure[t - q] < 77) q++
    s.el.classList.toggle('off', !on)
    s.el.querySelector('.m i').style.transform = `scaleX(${sure})`
    s.el.lastChild.textContent = !on ? '' : q / fps < .5 ? 'now' : `quiet ${(q / fps).toFixed(0)} s`
  })
}

// ---- the picture under the loom -------------------------------------------

const mix = (stops, v) => {
  const x = v * (stops.length - 1), i = Math.min(stops.length - 2, Math.floor(x))
  return stops[i].map((a, k) => a + (stops[i + 1][k] - a) * (x - i))
}
const HEAT = Array.from({length: 256}, (_, i) => mix([[0, 0, 0], [50, 18, 92], [140, 41, 129], [222, 73, 104], [254, 159, 109], [252, 253, 220]], i / 255))
const picture = src => new Promise((ok, bad) => { const i = new Image(); i.onload = () => ok(i); i.onerror = bad; i.src = src })
const swatch = (c, t) => `<i class="key" style="background:${c}"></i>${t}`
const shows = () => [
  ['level', 'Spectrogram', ''],
  ['both-1', 'What stands out', ''],
  ['kinds', '4th stage', swatch('#e8e8ee', 'tone') + swatch('#c08bff', 'harmonics') + swatch('#b4e33d', 'pulses') + swatch('#5cc8ff', 'noise')],
  ...[0, 1].filter(j => D.about.sure[j] >= .3).map(j => [`why${j}`, `Why ${D.about.species[j]}`, `Bright: BirdNET is less sure of ${D.about.species[j]} without this part of the picture`]),
]
async function strip() {
  const all = shows(), own = all.find(s => s[0] === state.show) || all[0]
  state.show = own[0]
  $('key').innerHTML = own[2]
  const im = await picture(`clips/${D.clip.id}-${own[0]}.png`)
  const c = $('strip').querySelector('canvas'), g = c.getContext('2d')
  c.width = im.width
  c.height = im.height
  g.drawImage(im, 0, 0)
  c.style.imageRendering = own[0] === 'level' || own[0] === 'both-1' ? 'pixelated' : 'auto'
  if (own[0] === 'kinds') return
  const p = g.getImageData(0, 0, c.width, c.height)
  for (let i = 0; i < p.data.length; i += 4) { const v = HEAT[p.data[i]]; p.data[i] = v[0]; p.data[i + 1] = v[1]; p.data[i + 2] = v[2] }
  g.putImageData(p, 0, 0)
}
$('strip').onclick = e => {
  const r = $('strip').getBoundingClientRect()
  audio.currentTime = (e.clientX - r.left) / r.width * D.clip.seconds
  audio.play()
}

// ---- the page ----------------------------------------------------------------

const loom = new Loom($('sky'), features), bodies = new Bodies(loom), echoes = new Echoes(loom)
let shown = -1, garden = null, feed = null
// The garden has a canvas of its own over the other scenes' one.
const plot = document.createElement('div')
plot.style.cssText = 'position:absolute;inset:0'
// The sound's time goes on in steps of some ms, so the time between them is counted
// here. A picture is seen about a frame after it is drawn.
const FRAME_S = 1 / 60
let was = [0, 0]
function clock() {
  const now = performance.now() / 1000, t = audio.currentTime
  if (audio.paused || audio.seeking) { was = [t, now]; return t }
  let s = was[0] + (now - was[1]) * audio.playbackRate
  const off = t - s
  s = Math.abs(off) > .08 ? t : s + off * .05
  was = [s, now]
  return s + FRAME_S
}
function draw() {
  if (!D) return
  const s = Math.min(clock(), D.clip.seconds - .001), t = Math.min(D.T - 1, Math.floor(s * fps))
  if (state.scene === 'garden') { feed?.to(s); if (feed?.p) garden.draw(s) }
  else if (state.scene === 'echoes') echoes.draw(s)
  else if (state.scene === 'bodies') bodies.draw(s)
  else loom.draw(s)
  $('strip').querySelector('.line').style.left = `${s / D.clip.seconds * 100}%`
  if (t !== shown) { shown = t; list(t); sources(t) }
}
function loop() { draw(); requestAnimationFrame(loop) }

function choices(box, list, is, set) {
  $(box).replaceChildren(...list.map(([v, text]) => {
    const b = document.createElement('button')
    b.textContent = text
    b.onclick = () => { set(v); mark() }
    b.is = () => is(v)
    return b
  }))
}
const mark = () => document.querySelectorAll('.set button').forEach(b => b.setAttribute('aria-pressed', b.is()))

const openGarden_ = async () => { $('sky').append(plot); window.garden = garden ||= await openGarden(plot) }
let wanted
async function open(clip) {
  const playing = !audio.paused
  audio.pause()
  wanted = clip
  mark()
  const [d, b] = await Promise.all([read(clip), fetch(`clips/${clip.id}.mp3`).then(r => r.blob())])
  // The wave itself, for the noise in the forms.
  const sound = await new OfflineAudioContext(1, 1, 32000).decodeAudioData(await b.arrayBuffer())
  d.wave = sound.getChannelData(0)
  d.waveRate = sound.sampleRate
  if (wanted !== clip) return
  D = d
  URL.revokeObjectURL(audio.src)
  audio.src = URL.createObjectURL(b)
  rows.forEach(r => r.el.remove())
  rows.clear()
  shown = -1
  openGarden_().then(() => feed = new Feed(garden, d, features))
  loom.open(D, label).then(() => { if (D === d) return Promise.all([echoes.open(D, loom.dyes), bodies.open(D, loom.dyes)]) })
  sources(0, true)
  choices('shows', shows(), v => state.show === v, v => { state.show = v; strip() })
  strip().then(mark)
  mark()
  const link = (t, u) => u ? `<a href="${u}">${t}</a>` : t
  const at = clip.source.startsWith('XC') ? `https://xeno-canto.org/${clip.source.slice(2)}` : ''
  $('credit').innerHTML = 'Recording: ' + [clip.by, link(clip.source, at), link(clip.licence, clip.url)].filter(Boolean).join(', ')
  if (playing) audio.play()
}
audio.onplay = () => $('play').textContent = 'Pause'
audio.onpause = () => $('play').textContent = 'Play'
$('play').onclick = () => audio.paused ? audio.play() : audio.pause()
addEventListener('keydown', e => { if (e.code === 'Space' && e.target.tagName !== 'BUTTON') { e.preventDefault(); $('play').click() } })
choices('clips', RECORDINGS.filter(r => recordings[r.id]).map(r => [r, r.name]), v => wanted === v, open)
choices('orders', [['changed', 'Just changed'], ['telling', 'Tells the kind of sound']], v => state.order === v, v => { state.order = v; shown = -1 })
$('follow').onclick = () => { loom.follow = !loom.follow; $('follow').setAttribute('aria-pressed', loom.follow) }
$('follow').setAttribute('aria-pressed', loom.follow)
const setScene = v => { state.scene = v; $('sky').className = v; plot.style.display = v === 'garden' ? '' : 'none' }
setScene(state.scene)
choices('scenes', [['garden', 'Garden'], ['echoes', 'Echoes'], ['bodies', 'Bodies'], ['hall', 'Hall']], v => state.scene === v, setScene)
window.page = {get feed() { return feed }, audio, loom, bodies, echoes, state, get data() { return D }}
open(RECORDINGS.find(r => recordings[r.id]))
loop()
