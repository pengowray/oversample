// The sound itself: loudness, loudest frequency, spectrum and waveform at a moment.
{
  const { clamp, lerp } = Shapes;
  const FFT = 1024, STEP = 0.01, BINS = 160, LOW = 100, HIGH = 15000;

  const cos = new Float32Array(FFT / 2), sine = new Float32Array(FFT / 2), hann = new Float32Array(FFT);
  for (let i = 0; i < FFT / 2; i++) { cos[i] = Math.cos((2 * Math.PI * i) / FFT); sine[i] = -Math.sin((2 * Math.PI * i) / FFT); }
  for (let i = 0; i < FFT; i++) hann[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FFT);
  const rev = Uint16Array.from({ length: FFT }, (_, i) => { let r = 0; for (let b = 1; b < FFT; b <<= 1) { r = (r << 1) | (i & 1); i >>= 1; } return r; });
  const re = new Float32Array(FFT), im = new Float32Array(FFT);
  function power(x, at, out) {
    for (let i = 0; i < FFT; i++) { re[rev[i]] = (x[at + i] || 0) * hann[i]; im[i] = 0; }
    for (let n = 2; n <= FFT; n <<= 1) {
      const h = n >> 1, st = FFT / n;
      for (let i = 0; i < FFT; i += n) for (let j = 0, k = 0; j < h; j++, k += st) {
        const a = i + j, b = a + h, xr = re[b] * cos[k] - im[b] * sine[k], xi = re[b] * sine[k] + im[b] * cos[k];
        re[b] = re[a] - xr; im[b] = im[a] - xi; re[a] += xr; im[a] += xi;
      }
    }
    for (let i = 0; i < FFT / 2; i++) out[i] = re[i] * re[i] + im[i] * im[i];
  }
  const pct = (a, p) => Float32Array.from(a).sort()[Math.floor(p * (a.length - 1))];

  // Measures a clip once: every 10 ms its loudness and pitch (0 to 1) and a
  // spectrum of 160 values from 100 Hz to 15 kHz, spaced by octaves.
  function measure(x, rate) {
    const n = Math.floor(x.length / rate / STEP), spec = new Float32Array(n * BINS), db = new Float32Array(n), hz = new Float32Array(n);
    const edge = Array.from({ length: BINS + 1 }, (_, i) => (LOW * (HIGH / LOW) ** (i / BINS) * FFT) / rate), P = new Float32Array(FFT / 2);
    for (let k = 0; k < n; k++) {
      power(x, Math.round((k + 0.5) * STEP * rate) - FFT / 2, P);
      let sum = 1e-12, top = 0, ti = 3;
      for (let i = 3; i < FFT / 2; i++) { sum += P[i]; if (P[i] > top) { top = P[i]; ti = i; } }
      db[k] = 10 * Math.log10(sum); hz[k] = (ti * rate) / FFT;
      for (let b = 0; b < BINS; b++) {
        const a = Math.floor(edge[b]), z = Math.max(a + 1, Math.ceil(edge[b + 1]));
        let v = 0; for (let i = a; i < z; i++) v = Math.max(v, P[i]);
        spec[k * BINS + b] = 10 * Math.log10(v + 1e-9);
      }
    }
    const top = pct(db, 0.985), low = Math.min(top - 14, pct(db, 0.1)), loud = db.map((v) => clamp((v - low) / (top - low)));
    // Pitch follows the loud parts and holds still in the quiet ones.
    const pitch = new Float32Array(n); let p = 0, seen = false;
    const pos = (f) => clamp(Math.log(f / LOW) / Math.log(HIGH / LOW));
    for (let k = 0; k < n; k++) { const q = pos(hz[k]); if (!seen) { p = q; seen = true; } p = lerp(p, q, 0.45 * loud[k] ** 1.5); pitch[k] = p; }
    const st = pct(spec.filter((_, i) => i % 7 === 0), 0.997), sl = Math.max(st - 65, pct(spec.filter((_, i) => i % 7 === 0), 0.3));
    for (let i = 0; i < spec.length; i++) spec[i] = clamp((spec[i] - sl) / (st - sl));
    return { x, rate, n, loud, pitch, spec, BINS };
  }

  const at = (s, a, t) => { const k = clamp(t / STEP - 0.5, 0, s.n - 1), i = Math.floor(k); return lerp(a[i], a[Math.min(s.n - 1, i + 1)], k - i); };
  // Loudness and pitch at t, 0 to 1.
  const now = (s, t) => ({ loud: at(s, s.loud, t), pitch: at(s, s.pitch, t) });

  // About 4 to 45 waves of the sound at t, as a function of the place along the
  // line that joins up at the ends. Starts where the wave rises through zero, so a
  // steady tone stands still, as on an oscilloscope.
  function wave(s, t, u0 = 0.08) {
    const hz = LOW * (HIGH / LOW) ** at(s, s.pitch, t), len = Math.max(48, Math.min(6000, ((4 * Math.sqrt(hz / 100)) / hz) * s.rate));
    let i0 = Math.round(t * s.rate); const x = s.x;
    for (let i = 0; i < s.rate / Math.max(hz, 80); i++) if (x[i0 + i] <= 0 && x[i0 + i + 1] > 0) { i0 += i; break; }
    let top = 1e-4; for (let i = 0; i < len; i += 2) top = Math.max(top, Math.abs(x[i0 + i] || 0));
    const get = (v) => { const k = i0 + v * len, i = Math.floor(k); return lerp(x[i] || 0, x[i + 1] || 0, k - i) / top; };
    return (u) => (u < u0 ? lerp(get(1 + u), get(u), u / u0) : get(u));
  }
  // x against x a quarter wave later, for about 5 waves: a pure tone is a circle, a
  // call that slides in pitch is a spiral, noise is a loose knot. Only the sound around
  // the loudest frequency is used, or the figure fills in.
  function orbit(s, t, points) {
    const per = s.rate / (LOW * (HIGH / LOW) ** at(s, s.pitch, t)), len = Math.min(5.2 * per, 0.03 * s.rate), x = s.x;
    const n = Math.ceil(len + per / 4) + 4, i0 = Math.round(t * s.rate - len / 2) - 1, near = Math.max(0, Math.round(per / 10)), far = Math.max(2, Math.round(per * 1.5)), y = new Float32Array(n);
    const mean = (i, h) => { let v = 0; const st = Math.max(1, Math.floor(h / 12)); let c = 0; for (let k = -h; k <= h; k += st) { v += x[i + k] || 0; c++; } return v / c; };
    for (let i = 0; i < n; i++) y[i] = mean(i0 + i, near) - mean(i0 + i, far);
    // Curved steps between samples, since a high sound has only a few samples a wave.
    const get = (k) => { const i = Math.floor(k), f = k - i, p = y[Math.max(0, i - 1)], a = y[i], b = y[Math.min(n - 1, i + 1)], q = y[Math.min(n - 1, i + 2)]; return a + 0.5 * f * (b - p + f * (2 * p - 5 * a + 4 * b - q + f * (3 * (a - b) + q - p))); };
    const out = new Float32Array(points * 2); let top = 1e-6;
    for (let i = 0; i < points; i++) { const k = (i / points) * len; out[2 * i] = get(k); out[2 * i + 1] = get(k + per / 4); top = Math.max(top, Math.hypot(out[2 * i], out[2 * i + 1])); }
    for (let i = 0; i < out.length; i++) out[i] /= top;
    return out;
  }

  window.Sound = { measure, now, wave, orbit, BINS, STEP };
}
