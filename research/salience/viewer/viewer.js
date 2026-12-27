// The page of build.py's maps: colours them, plays the recording with a line at
// the play position in every map, and gives the values at the pointer.
(() => {
const $ = id => document.getElementById(id), audio = $('audio')
const {hz, range, taus} = MAPS, ROWS = hz.length
const state = {clip: RECORDINGS[0], tau: 1, stage: 's4'}
const STAGE = {s2: '2nd stage', s4: '4th stage'}
const key = c => `<i class="key" style="background:${c}"></i>`

// Colours by value, 0 to 1. `heat` goes from black to white through purple and
// orange. `sides` is dark in the middle, blue below and orange above.
const mix = (stops, v) => {
  const x = v * (stops.length - 1), i = Math.min(stops.length - 2, Math.floor(x)), f = x - i
  return stops[i].map((a, k) => a + (stops[i + 1][k] - a) * f)
}
const heat = v => mix([[0, 0, 0], [50, 18, 92], [140, 41, 129], [222, 73, 104], [254, 159, 109], [252, 253, 220]], v)
const sides = v => mix([[120, 200, 255], [40, 110, 190], [12, 12, 14], [214, 110, 30], [255, 214, 130]], v)
const table = f => Array.from({length: 256}, (_, i) => f(i / 255))
const HEAT = table(heat), SIDES = table(sides)

const kinds = [
  {id: 'level', name: 'Spectrogram', colours: HEAT, file: () => 'level', note: () => '', range: () => state.clip.level, say: v => `${v.toFixed(0).replace('-', '−')} dB`},
  {id: 'surprise', name: 'Surprise', colours: SIDES, file: () => `surprise-${state.tau}`, range: () => range.surprise,
    note: () => `${key('#ffb45a')}louder or ${key('#4f9bdc')}quieter than this frequency was in the last ${state.tau} s`,
    say: v => `${v < 0 ? '−' : '+'}${Math.abs(v).toFixed(1)} SD`},
  {id: 'novelty', name: 'Novelty', colours: HEAT, file: () => `${state.stage}-${state.tau}`, range: () => range[state.stage],
    note: () => `how much the values in BirdNET's ${STAGE[state.stage]} differ from the last ${state.tau} s`,
    say: v => `${v.toFixed(1)} × usual change`},
  {id: 'both', name: 'Combined', colours: HEAT, file: () => `both-${state.tau}`, range: () => range.both,
    note: () => 'only sound above the background: brighter where Surprise or 4th stage Novelty is higher', say: v => v.toFixed(1)},
]

const top = Math.log(hz[ROWS - 1]), bottom = Math.log(hz[0])
const y = f => 1 - (Math.log(f) - bottom) / (top - bottom)
for (const k of kinds) {
  const el = document.createElement('div')
  el.className = 'map'
  el.innerHTML = `<h2>${k.name}<span></span></h2><div class="pic"><canvas></canvas><div class="line"></div><div class="at" hidden></div></div>`
  $('maps').append(el)
  Object.assign(k, {el, about: el.querySelector('h2 span'), pic: el.querySelector('.pic'), canvas: el.querySelector('canvas'), line: el.querySelector('.line'), at: el.querySelector('.at')})
  k.pic.addEventListener('pointermove', e => point(k, e))
  k.pic.addEventListener('pointerleave', () => point(null))
  k.pic.addEventListener('click', e => {
    const r = k.pic.getBoundingClientRect()
    audio.currentTime = (e.clientX - r.left) / r.width * state.clip.seconds
    move()
    audio.play()
  })
}

const images = new Map()
const load = name => {
  if (!images.has(name)) images.set(name, new Promise((ok, bad) => {
    const i = new Image()
    i.onload = () => {
      const c = new OffscreenCanvas(i.width, i.height).getContext('2d')
      c.drawImage(i, 0, 0)
      const d = c.getImageData(0, 0, i.width, i.height).data
      ok({w: i.width, h: i.height, v: Uint8Array.from({length: i.width * i.height}, (_, n) => d[n * 4])})
    }
    i.onerror = () => bad(new Error(`Couldn't load clips/${name}.png. Run build.py.`))
    i.src = `clips/${name}.png`
  }))
  return images.get(name)
}

async function show(k) {
  const name = `${state.clip.id}-${k.file()}`
  k.about.innerHTML = k.note()
  k.want = name
  let m
  try { m = await load(name) } catch (e) { k.about.textContent = e.message; return }
  if (k.want !== name) return
  k.map = m
  k.canvas.width = m.w
  k.canvas.height = m.h
  const c = k.canvas.getContext('2d'), p = c.createImageData(m.w, m.h)
  m.v.forEach((v, i) => { p.data.set(k.colours[v], i * 4); p.data[i * 4 + 3] = 255 })
  c.putImageData(p, 0, 0)
}

const khz = f => f >= 1000 ? `${+(f / 1000).toFixed(f < 9950 ? 1 : 0)} kHz` : `${Math.round(f)} Hz`
function point(k, e) {
  if (!k) {
    $('read').textContent = 'Point at a map to see its values. Click to play from there.'
    kinds.forEach(q => q.at.hidden = true)
    return
  }
  const r = k.pic.getBoundingClientRect()
  const u = Math.min(.9999, Math.max(0, (e.clientX - r.left) / r.width)), v = Math.min(.9999, Math.max(0, (e.clientY - r.top) / r.height))
  const row = Math.floor(v * ROWS)
  const values = kinds.map(q => {
    q.at.hidden = false
    q.at.style.left = `${u * 100}%`
    q.at.style.top = `${v * 100}%`
    if (!q.map) return ''
    const [lo, hi] = q.range(), g = q.map.v[row * q.map.w + Math.floor(u * q.map.w)] / 255
    return `${q.name} <b>${q.say(lo + g * (hi - lo))}</b>`
  })
  $('read').innerHTML = [`<b>${(u * state.clip.seconds).toFixed(2)} s</b>`, `<b>${khz(hz[ROWS - 1 - row] * state.clip.slower)}</b>`, ...values].join(' &nbsp; ')
}

function move() {
  const x = audio.currentTime / state.clip.seconds * 100
  kinds.forEach(k => k.line.style.left = `${Math.min(100, x)}%`)
}
function tick() { move(); if (!audio.paused) requestAnimationFrame(tick) }
audio.addEventListener('play', () => { $('play').textContent = 'Pause'; tick() })
audio.addEventListener('pause', () => { $('play').textContent = 'Play' })
audio.addEventListener('seeked', move)
$('play').onclick = () => audio.paused ? audio.play() : audio.pause()
addEventListener('keydown', e => { if (e.code === 'Space' && e.target.tagName !== 'BUTTON') { e.preventDefault(); $('play').click() } })

function choices(box, list, is, set) {
  for (const [v, text] of list) {
    const b = document.createElement('button')
    b.textContent = text
    b.onclick = () => { set(v); mark(); }
    b.is = () => is(v)
    $(box).append(b)
  }
}
const mark = () => document.querySelectorAll('.set button').forEach(b => b.setAttribute('aria-pressed', b.is()))
choices('clips', RECORDINGS.map(r => [r, r.name]), v => state.clip === v, open)
choices('taus', taus.map(t => [t, `${t} s`]), v => state.tau === v, v => { state.tau = v; kinds.forEach(show) })
choices('stages', Object.entries(STAGE), v => state.stage === v, v => { state.stage = v; kinds.forEach(show) })

// The whole file as a blob: Python's http.server can't send a part of a file, and
// without that a browser can't move the play position.
async function sound(clip, playing) {
  const b = await (await fetch(`clips/${clip.id}.mp3`)).blob()
  if (state.clip !== clip) return
  URL.revokeObjectURL(audio.src)
  audio.src = URL.createObjectURL(b)
  if (playing) audio.play()
}

function open(clip) {
  const playing = !audio.paused
  state.clip = clip
  audio.pause()
  sound(clip, playing)
  point(null)
  kinds.forEach(k => {
    k.pic.querySelectorAll('.hz').forEach(e => e.remove())
    for (const f of [200, 500, 1000, 2000, 5000, 10000]) {
      const t = document.createElement('div')
      t.className = 'hz'
      t.textContent = khz(f * clip.slower)
      t.style.top = `${y(f) * 100}%`
      k.pic.append(t)
    }
    show(k)
  })
  $('secs').innerHTML = [0, 5, 10, 15, 20].map(t => `<span style="left:${t / clip.seconds * 100}%">${t} s</span>`).join('')
  const link = (t, u) => u ? `<a href="${u}">${t}</a>` : t
  const at = clip.source.startsWith('XC') ? `https://xeno-canto.org/${clip.source.slice(2)}` : ''
  $('credit').innerHTML = `Recording: ${clip.by}, ${link(clip.source, at)}, ${link(clip.licence, clip.url)}`
  move()
}
open(state.clip)
mark()
})()
