// Gives a recording that ../build_features.py has measured to the garden (js/garden/), in
// parts of `STEP` frames, as the app gives it what it measures.
const ROWS = 96, STEP = 8, RATE = 32000

export async function prepare(D, features) {
  const {clip, T, sources, fps} = D, KEYS = 107, N = Math.floor(T / STEP)
  const keys = new Uint8Array(await (await fetch(`clips/${clip.id}-notes.bin`)).arrayBuffer()), S = keys.length / KEYS
  const wave = D.wave, row = id => { const i = features.findIndex(f => f.id === id); return i < 0 ? new Uint8Array(T) : D.here.subarray(i * T, (i + 1) * T) }
  const f = (a, from, n) => Float32Array.from({length: n}, (_, i) => (a[Math.min(a.length - 1, from + i)] || 0) / 255), g = (a, from, n) => Float32Array.from({length: n}, (_, i) => a[from + i] || 0)
  const cut = (a, rows, w, from, n) => { const o = new Uint8Array(rows * n); for (let r = 0; r < rows; r++) o.set(a.subarray(r * w + from, Math.min((r + 1) * w, r * w + from + n)), r * n); return o }
  const regions = Array.from({length: 10}, (_, i) => row('region' + i)), low = row('tag15'), kinds = ['tone', 'stack', 'pulses', 'noise'].map(k => [0, 1, 2, 3].map(b => row(k + b)))
  const all = sources.length ? sources : [{id: 99, name: '', group: '', hits: D.starts.flat().sort((a, b) => a[0] - b[0]), quick: D.bands[0].map((_, i) => Math.max(...D.bands.map(b => b[i]))), here: new Uint8Array(T).fill(255), mine: D.level, place: new Uint8Array(T).fill(100), stand: new Uint8Array(T), tone: new Uint8Array(T), stack: new Uint8Array(T), pulses: new Uint8Array(T), noise: new Uint8Array(T)}]
  // Part `i` begins i * STEP frames into the recording.
  return {step: STEP / fps, parts: N, part(i) {
    const a = i * STEP, n = STEP, t0 = a / fps, t1 = (a + n) / fps
    return {n, wave: wave.slice(Math.round(t0 * RATE), Math.round(t1 * RATE)), level: cut(D.level, ROWS, T, a, n), keys: cut(keys, KEYS, S, a * 4, n * 4), bands: D.bands.map(b => g(b, a * 4, n * 4)), regions: regions.map(q => f(q, a, n)), low: f(low, a, n), kinds: kinds.map(k => k.map(q => f(q, a, n))), sources: all.map((s, k) => ({id: k, name: s.name, group: s.group, mine: cut(s.mine, ROWS, T, a, n), quick: g(s.quick, a * 4, n * 4), hits: s.hits.filter(h => h[0] >= t0 && h[0] < t1), ...Object.fromEntries(['here', 'stand', 'place', 'tone', 'stack', 'pulses', 'noise'].map(c => [c, cut(s[c], 1, T, a, n)]))})) }
  }}
}

// Keeps the garden `AHEAD_S` ahead of the moment shown, and starts again after a jump.
const AHEAD_S = 8, BEFORE_S = 8
export class Feed {
  constructor(garden, D, features) { this.g = garden; this.ready = prepare(D, features).then(p => { this.p = p; this.i = -1; this.slower = D.clip.slower || 1 }) }
  to(s) {
    const {g, p} = this
    if (!p) return
    if (this.i < 0 || s > g.ready + 3 || s < g.base + 5 && this.first > 0 && s < g.base + 5) { this.i = this.first = Math.max(0, Math.floor((s - BEFORE_S) / p.step)); g.reset(this.i * p.step, this.slower, this.busy) }
    while (this.i < p.parts && (this.i * p.step < s + AHEAD_S)) { g.add(p.part(this.i++), s); if (this.i * p.step > s + .6 && g.ready > s + .4 && this.busy) break }
    this.busy = true
  }
}
