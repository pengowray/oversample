// Settings -> samples and picture. explore.html runs this file as a worker, so
// that sliders keep moving while a song is made, or as a plain script where a
// page may not start a worker (a page opened from disk).
(function (root) {
  const n = 1024, win = Float64Array.from({ length: n }, (_, i) => 0.5 - 0.5 * Math.cos(2 * Math.PI * i / n));
  const cs = Float64Array.from({ length: n / 2 }, (_, k) => Math.cos(2 * Math.PI * k / n)), sn = Float64Array.from({ length: n / 2 }, (_, k) => -Math.sin(2 * Math.PI * k / n));
  const rev = Uint16Array.from({ length: n }, (_, i) => { let r = 0; for (let b = 0; b < 10; b++) r |= (i >> b & 1) << (9 - b); return r; });
  // Levels 0 to 255 over 60 dB, 0 to 15 kHz, the first row is the highest pitch.
  function picture(x, cols, rows) {
    const S = new Float32Array(cols * rows), re = new Float64Array(n), im = new Float64Array(n);
    let max = -200;
    const H = n / 2, level = [new Float64Array(H), new Float64Array(H)];
    // Two columns in one transform: the first as real, the second as imaginary part.
    for (let c = 0; c < cols; c += 2) {
      for (let i = 0; i < n; i++) {
        const j = rev[i], p = Math.round(c * (x.length - 1) / (cols - 1)) - H + i, q = Math.round((c + 1) * (x.length - 1) / (cols - 1)) - H + i;
        re[j] = p >= 0 && p < x.length ? x[p] * win[i] : 0;
        im[j] = q >= 0 && q < x.length ? x[q] * win[i] : 0;
      }
      for (let len = 2; len <= n; len *= 2) {
        const h = len / 2, st = n / len;
        for (let i = 0; i < n; i += len) for (let k = 0; k < h; k++) {
          const p = i + k, q = p + h, a = re[q] * cs[k * st] - im[q] * sn[k * st], b = re[q] * sn[k * st] + im[q] * cs[k * st];
          re[q] = re[p] - a; im[q] = im[p] - b; re[p] += a; im[p] += b;
        }
      }
      for (let k = 0; k < H; k++) {
        const j = (n - k) % n, a = re[k] + re[j], b = im[k] - im[j], d = im[k] + im[j], e = re[j] - re[k];
        level[0][k] = (a * a + b * b) / 4;
        level[1][k] = (d * d + e * e) / 4;
      }
      for (let v = 0; v < 2 && c + v < cols; v++) for (let r = 0; r < rows; r++) {
        const lo = Math.floor((rows - 1 - r) * 480 / rows), hi = Math.max(lo + 1, Math.floor((rows - r) * 480 / rows));
        let m = 0;
        for (let k = lo; k < hi; k++) m = Math.max(m, level[v][k]);
        const db = S[r * cols + c + v] = 10 * Math.log10(m + 1e-9);
        if (db > max) max = db;
      }
    }
    return Uint8Array.from(S, v => Math.min(255, Math.max(0, Math.round((v - max + 60) / 60 * 255))));
  }
  let synth;
  // Answers twice: with the samples, then with the picture of them.
  const render = ({ id, z, cols, rows }, answer) => {
    synth ??= Synth(Synth.unpack(NOISE));
    const tail = new Float32Array(Synth.WIN), wave = synth.play(z, tail);
    answer({ id, wave, tail });
    answer({ id, picture: picture(wave, cols, rows), cols, rows });
  };
  if (typeof document === 'undefined' && typeof importScripts === 'function') {
    importScripts('synth.js?v=7d331fa9', 'noise.js?v=99b4610a');
    onmessage = e => render(e.data, a => postMessage(a));
  } else root.render = render;
})(globalThis);
