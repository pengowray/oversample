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
    for (let c = 0; c < cols; c++) {
      const from = Math.round(c * (x.length - 1) / (cols - 1)) - n / 2;
      for (let i = 0; i < n; i++) { const j = rev[i], p = from + i; re[j] = p >= 0 && p < x.length ? x[p] * win[i] : 0; im[j] = 0; }
      for (let len = 2; len <= n; len *= 2) {
        const h = len / 2, st = n / len;
        for (let i = 0; i < n; i += len) for (let k = 0; k < h; k++) {
          const p = i + k, q = p + h, a = re[q] * cs[k * st] - im[q] * sn[k * st], b = re[q] * sn[k * st] + im[q] * cs[k * st];
          re[q] = re[p] - a; im[q] = im[p] - b; re[p] += a; im[p] += b;
        }
      }
      for (let r = 0; r < rows; r++) {
        const lo = Math.floor((rows - 1 - r) * 480 / rows), hi = Math.max(lo + 1, Math.floor((rows - r) * 480 / rows));
        let m = 0;
        for (let k = lo; k < hi; k++) m = Math.max(m, re[k] * re[k] + im[k] * im[k]);
        S[r * cols + c] = 10 * Math.log10(m + 1e-9);
        if (S[r * cols + c] > max) max = S[r * cols + c];
      }
    }
    return Uint8Array.from(S, v => Math.min(255, Math.max(0, Math.round((v - max + 60) / 60 * 255))));
  }
  let synth;
  const render = ({ z, cols, rows }) => {
    synth ??= Synth(Synth.unpack(NOISE));
    const wave = synth.play(z);
    return { wave, picture: picture(wave, cols, rows), cols, rows };
  };
  if (typeof document === 'undefined' && typeof importScripts === 'function') {
    importScripts('synth.js', 'noise.js');
    onmessage = e => { const r = render(e.data); postMessage({ id: e.data.id, ...r }, [r.wave.buffer, r.picture.buffer]); };
  } else root.render = render;
})(globalThis);
