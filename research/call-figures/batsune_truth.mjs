// Calls from the bat voice synthesizer with the pitch its larynx had, to test the app's
// call figures on. The synthesizer is the repository bat-voice-synth.
//
//   node research/call-figures/batsune_truth.mjs <bat-voice-synth> <out folder>
//   python3 research/call-figures/batsune_score.py <out folder>
import { mkdirSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';

const [from, out] = process.argv.slice(2).map((p) => resolve(p));
const { SPECIES } = await import(join(from, 'engine/species.js'));
const { renderCall } = await import(join(from, 'engine/synth.js'));
const FS = 500000, QUIET_S = 0.3;
mkdirSync(out, { recursive: true });
const truth = [];
for (const sp of SPECIES) {
  for (const [name, call] of Object.entries(sp.calls)) {
    if (call.source === 'ventricular' || /growl|song|chirp|trill/i.test(name)) continue;
    const r = renderCall(sp, call, FS);
    if (!r.info.sounding) continue;
    const quiet = QUIET_S * FS, x = new Float32Array(r.x.length + 2 * quiet);
    let peak = 0;
    for (const v of r.x) peak = Math.max(peak, Math.abs(v));
    // Noise 50 dB under the call, the same each time.
    let seed = 12345;
    for (let i = 0; i < x.length; i++) {
      seed = (seed * 1103515245 + 12345) % 2147483648;
      x[i] = (seed / 2147483648 - 0.5) * 0.003;
    }
    for (let i = 0; i < r.x.length; i++) x[quiet + i] += r.x[i] / peak * 0.5;
    const file = `${sp.id}--${name.replace(/\W+/g, '_')}.wav`;
    writeFileSync(join(out, file), wav(x));
    truth.push({ file, start_s: QUIET_S + r.preMs / 1e3, length_ms: call.durationMs, f0: r.info.f0, h2: r.info.h2Db });
  }
}
writeFileSync(join(out, 'truth.json'), JSON.stringify(truth));
console.log(truth.length, 'calls');

function wav(x) {
  const b = Buffer.alloc(44 + 4 * x.length);
  b.write('RIFF', 0); b.writeUInt32LE(36 + 4 * x.length, 4); b.write('WAVEfmt ', 8);
  b.writeUInt32LE(16, 16); b.writeUInt16LE(3, 20); b.writeUInt16LE(1, 22);
  b.writeUInt32LE(FS, 24); b.writeUInt32LE(4 * FS, 28); b.writeUInt16LE(4, 32); b.writeUInt16LE(32, 34);
  b.write('data', 36); b.writeUInt32LE(4 * x.length, 40);
  x.forEach((v, i) => b.writeFloatLE(v, 44 + 4 * i));
  return b;
}
