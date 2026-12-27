// Compares what js/garden/listen.js makes of the sound as it comes in with what the Python
// scripts make of the whole recording.
//
//   node listen_check.mjs <folder with ID.bin and ID.f32> [id ...]
import fs from 'node:fs'
import {Listen} from '../../js/garden/listen.js'
import {give} from './viewer/heard.js'

const here = new URL('.', import.meta.url).pathname, clips = here + 'viewer/clips/', [dir, ...only] = process.argv.slice(2)
globalThis.window = {}
await import(clips + 'features.js')
await import(clips + 'recordings.js')
const labels = fs.readFileSync(here + '../birdnet-v3-bench/birdnet-v3-labels.tsv', 'utf8'), F = window.FEATURES, buf = f => { const b = fs.readFileSync(f); return b.buffer.slice(b.byteOffset, b.byteOffset + b.length) }
const corr = (a, b) => { const m = v => v.reduce((s, x) => s + x, 0) / v.length, x = m(a), y = m(b); let p = 0, q = 1e-9, r = 1e-9; a.forEach((v, i) => { p += (v - x) * (b[i] - y); q += (v - x) ** 2; r += (b[i] - y) ** 2 }); return (p / Math.sqrt(q * r)).toFixed(2) }
const spans = (h, off) => { const o = []; h.forEach((v, i) => { if (v && !h[i - 1]) o.push([i]); if (!v && h[i - 1]) o.at(-1).push(i) }); return o.map(([a, b = h.length]) => `${(a / 25 - off).toFixed(1)}-${(b / 25 - off).toFixed(1)}`).join(' ') }
for (const r of window.RECORDINGS.filter(r => F.recordings[r.id] && (!only.length || only.includes(r.id)))) {
  const l = new Listen(), about = F.recordings[r.id], T = about.moments, off = {prelude: 0, story: 0, mix: 0, king: 0, deer: 0, squirrel: 0, river: 0, typewriter: 2}[r.id] ?? 3
  l.reset(0, r.slower)
  const end = give(l, buf(`${dir}/${r.id}.bin`), buf(`${dir}/${r.id}.f32`), labels), parts = []
  let slow = 0
  // Only what the app would have by then.
  while (l.at < end) { const t = performance.now(), p = l.next(end); if (typeof p === 'string') { console.log(r.id, 'waits for', p, 'at', l.at); break } slow = Math.max(slow, performance.now() - t); parts.push(p) }
  const got = new Map()
  parts.forEach((p, i) => p.sources.forEach(s => { const q = got.get(s.id) || {name: s.name, here: new Uint8Array(parts.length * 8), hits: 0}; q.name = s.name || '(no name)'; q.here.set(s.here, i * 8); q.hits += s.hits.length; got.set(s.id, q) }))
  const N = F.features.length, b = buf(`${clips}${r.id}-features.bin`)
  let at = Math.ceil(2 * N * T / 4) * 4 + 4 * N * T
  console.log(`\n${r.name}: ${parts.length} parts, the slowest took ${slow.toFixed(1)} ms`)
  about.sources.forEach(s => { console.log(`   Python  ${s.name.padEnd(28)} ${String(s.hits.length).padStart(4)} starts  ${spans(new Uint8Array(b, at + T, T).map(v => v > 127), 0)}`); at += (F.curves.length + 96) * T })
  for (const q of got.values()) console.log(`   here    ${q.name.padEnd(28)} ${String(q.hits).padStart(4)} starts  ${spans(q.here, off)}`)
  const L = (b.byteLength - at) / (about.sources.length + 4)
  console.log('   bands, correlation:', [0, 1, 2, 3].map(k => corr([...new Uint8Array(b, at + (about.sources.length + k) * L, L)].slice(100), Array.from({length: L}, (_, t) => { const u = t + off * 100; return parts[Math.floor(u / 32)]?.bands[k][u % 32] || 0 }).slice(100))).join(' '))
}
