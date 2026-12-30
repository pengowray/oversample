// How long each kind of source is in the Garden, for the test sounds of who_set.py. It runs
// js/garden/listen.js on what the app would measure.
//
//   node who_check.mjs [folder with ID.bin and ID.f32] [names]
import fs from 'node:fs'
import os from 'node:os'
import {Listen} from '../../js/garden/listen.js'
import {give} from './viewer/heard.js'

const here = new URL('.', import.meta.url).pathname, dir = process.argv[2] || os.homedir() + '/.cache/oversample-research/salience/who', each = process.argv[3] === 'names'
const labels = fs.readFileSync(here + '../birdnet-v3-bench/birdnet-v3-labels.tsv', 'utf8'), buf = f => { const b = fs.readFileSync(f); return b.buffer.slice(b.byteOffset, b.byteOffset + b.length) }
const sums = new Map()
for (const f of fs.readdirSync(dir).filter(f => f.endsWith('.f32')).sort()) {
  const id = f.slice(0, -4), kind = id.replace(/-\d+$/, ''), l = new Listen(), on = new Map(), tags = `${dir}/${id}.tags`
  l.reset(0, 1)
  const end = give(l, buf(`${dir}/${id}.bin`), buf(`${dir}/${f}`), labels, fs.existsSync(tags) ? buf(tags) : null)
  let n = 0
  while (l.at < end - .4) {
    const p = l.next(end)
    if (typeof p === 'string') { console.log(id, 'waits for', p, 'at', l.at); break }
    n += p.n
    // Not the first 2 s, in which little is known.
    for (const s of p.sources) on.set(s.group === 'Music' && s.name ? s.name : s.group || 'no name', (on.get(s.group === 'Music' && s.name ? s.name : s.group || 'no name') || 0) + s.here.reduce((a, v) => a + (v > 127), 0))
  }
  if (each) console.log(id.padEnd(9), [...on].sort((a, b) => b[1] - a[1]).map(([k, v]) => `${k} ${(100 * v / n).toFixed(0)}%`).join(', '))
  const S = sums.get(kind) || {n: 0, on: new Map()}
  S.n++
  for (const [k, v] of on) S.on.set(k, (S.on.get(k) || 0) + v / n)
  sums.set(kind, S)
}
for (const [k, S] of sums) console.log(`${k} (${S.n}):`, [...S.on].sort((a, b) => b[1] - a[1]).map(([q, v]) => `${q} ${(100 * v / S.n).toFixed(0)}%`).join(', '))
