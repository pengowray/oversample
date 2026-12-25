// The models in tract built for wasm32 (the app's browser target), run by node:
//
//   RUSTFLAGS="-C target-feature=+simd128" wasm-pack build --release --target nodejs --out-dir PKG --no-typescript
//   node bench.mjs PKG FOLDER_OF_EXPORT_PY
import { readFileSync } from 'node:fs';
import { createRequire } from 'node:module';
import { resolve } from 'node:path';

const [pkg, dir] = process.argv.slice(2);
const { Model } = createRequire(import.meta.url)(resolve(pkg, 'small_models_engine.js'));
const floats = (f) => new Float32Array(new Uint8Array(readFileSync(f)).buffer);
const notes = ['StatefulPartitionedCall:1', 'StatefulPartitionedCall:2'];
for (const [name, shape, out, s] of [
  ['notes', [1, 43844, 1], notes, 2],
  ['beats', [1, 500, 128], [], 10],
  ['tags', [1, 1, 128, 300], [], 3],
  ['speech1-2s', [1, 80, 200], [], 2],
]) {
  const t0 = performance.now();
  const m = new Model(readFileSync(`${dir}/${name}.onnx`), new Uint32Array(shape), out);
  const load = performance.now() - t0;
  const x = floats(`${dir}/${name}.in.f32`), want = floats(`${dir}/${name}.out.f32`);
  const times = [];
  let got;
  for (let i = 0; i < 12; i++) {
    const t = performance.now();
    got = m.run(x);
    times.push(performance.now() - t);
  }
  times.sort((a, b) => a - b);
  let off = 0;
  want.forEach((v, i) => { off = Math.max(off, Math.abs(v - got[i])); });
  console.log(`${name.padEnd(10)} load ${load.toFixed(0)} ms, ${times[0].toFixed(0)} ms (fastest) ${times[6].toFixed(0)} ms (middle) for ${s} s of sound, largest difference ${off.toFixed(4)}`);
}
