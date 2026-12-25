// The app finds beats in pieces of 10 s (`src/beats.rs`). This tries aubio on the made
// music with other lengths, and with more or less sound before each piece.
//   node beat_leads.cjs > beat-leads.txt   (needs beats.py's sounds and the npm package
//   aubiojs in ~/.cache/oversample-research/small-models/aubiojs)
const { execFileSync } = require('child_process'), fs = require('fs');
const C = process.env.HOME + '/.cache/oversample-research/small-models', aubio = require(C + '/aubiojs/package/build/aubio.js');
const f = (found, truth) => { const left = [...truth]; let ok = 0; for (const a of found) { let k = -1; left.forEach((b, i) => { if (Math.abs(a - b) <= 0.07 && (k < 0 || Math.abs(b - a) < Math.abs(left[k] - a))) k = i; }); if (k >= 0) { left.splice(k, 1); ok++; } } return (2 * ok) / Math.max(1, found.length + truth.length); };
const either = (g, t) => { const tw = [...t, ...t.slice(1).map((v, i) => (v + t[i]) / 2)].sort((a, b) => a - b); return Math.max(f(g, t), f(g, tw), f(g, t.filter((_, i) => i % 2 === 0)), f(g, t.filter((_, i) => i % 2))); };
(async () => {
  const { Tempo } = await aubio(), HOP = 512, R = 44100;
  const run = (x, from, to, keep) => { const t = new Tempo(1024, HOP, R), out = []; for (let i = from; i + HOP <= to; i += HOP) { const v = t.do(x.subarray(i, i + HOP)); if (v) { const at = (i + v * HOP) / R; if (at >= keep) out.push(at); } } t.delete(); return out; };
  const names = fs.readdirSync(C + '/made/music').filter((n) => n.endsWith('.json')), sum = {};
  for (const n of names) {
    const p = C + '/made/music/' + n, beats = JSON.parse(fs.readFileSync(p)).beats, raw = execFileSync('ffmpeg', ['-v', 'error', '-i', p.replace('.json', '.wav'), '-ac', '1', '-ar', '44100', '-f', 'f32le', '-'], { maxBuffer: 1 << 30 }), x = new Float32Array(raw.buffer, raw.byteOffset, raw.length >> 2);
    const end = beats.at(-1) + 0.3, inside = (b) => b.filter((v) => v > 5 && v < end), truth = inside(beats), whole = run(x, 0, x.length, 0);
    const row = { whole };
    for (const [len, lead] of [[10, 3], [10, 4], [10, 5], [10, 6], [10, 7], [10, 8], [5, 5], [5, 6], [5, 7], [20, 6], [3, 6]]) { const out = []; for (let s = 0; s * R < x.length; s += len) for (const b of run(x, Math.max(0, Math.floor(((s - lead) * R) / HOP) * HOP), Math.min(x.length, (s + len) * R), s)) if (!out.length || b - out.at(-1) > 0.2) out.push(b); row[`${len} s after ${lead} s`] = out; }
    for (const [k, g] of Object.entries(row)) { const s = (sum[k] ||= [0, 0, 0]); s[0] += f(inside(g), truth) / names.length; s[1] += either(inside(g), truth) / names.length; s[2] += f(inside(g), inside(whole)) / names.length; }
  }
  for (const [k, s] of Object.entries(sum)) console.log(k.padEnd(18), 'F', s[0].toFixed(2), ' half or double too', s[1].toFixed(2), ' same as one run', s[2].toFixed(2));
})();
