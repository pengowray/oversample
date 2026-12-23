// The synthesizer of song.py for a web page: Synth(noise).play(z) gives 3 s at
// 32 kHz. The steps, names and numbers are those of song.py: change both
// together. check_js.py compares them.
(function (root) {
  const RATE = 32000, WIN = 96000, KINDS = 3, PITCH = 5, LOUD = 4, OTHER = 15, NOTE = 24, SIZE = 80, EVENTS = 48, OVERTONES = 14;
  const sig = v => 1 / (1 + Math.exp(-v)), span = (v, lo, hi) => lo * Math.pow(hi / lo, v);
  const smooth = (z, from, points, u) => {
    const k = points - 1, p = Math.min(1, Math.max(0, u)) * k, i = Math.min(k - 1, Math.floor(p));
    let f = p - i;
    f = f * f * (3 - 2 * f);
    return z[from + i] * (1 - f) + z[from + i + 1] * f;
  };
  function unit(x) {
    let s = 0;
    for (const v of x) s += v * v;
    s = Math.max(1e-8, Math.sqrt(s / x.length));
    for (let i = 0; i < x.length; i++) x[i] /= s;
    return x;
  }
  const turns = {}; // cosines and sines for each length, made once
  function fft(re, im, back) {
    const n = re.length, sign = back ? -1 : 1;
    for (let i = 1, j = 0; i < n; i++) {
      let b = n >> 1;
      for (; j & b; b >>= 1) j ^= b;
      j ^= b;
      if (i < j) { let t = re[i]; re[i] = re[j]; re[j] = t; t = im[i]; im[i] = im[j]; im[j] = t; }
    }
    for (let len = 2; len <= n; len <<= 1) {
      const h = len >> 1, a = -2 * Math.PI / len;
      const [c, s] = turns[len] ??= [Float64Array.from({ length: h }, (_, k) => Math.cos(a * k)), Float64Array.from({ length: h }, (_, k) => Math.sin(a * k))];
      for (let i = 0; i < n; i += len) for (let k = 0; k < h; k++) {
        const p = i + k, q = p + h, w = sign * s[k], x = re[q] * c[k] - im[q] * w, y = re[q] * w + im[q] * c[k];
        re[q] = re[p] - x; im[q] = im[p] - y; re[p] += x; im[p] += y;
      }
    }
    if (back) for (let i = 0; i < n; i++) { re[i] /= n; im[i] /= n; }
  }
  // The list of notes: [{kind, start, length, gap}], in seconds; gap follows the note.
  function notes(z) {
    const song = [72, 73, 74, 75].map(k => sig(z[k])), o = (k, i) => sig(z[k * NOTE + PITCH + LOUD + i]);
    const length = [], gap = [], times = [];
    let any = false;
    for (let k = 0; k < KINDS; k++) any = any || o(k, 12) > 0.25;
    for (let k = 0; k < KINDS; k++) {
      length.push(span(o(k, 1), 0.03, 0.9));
      gap.push(span(o(k, 2), 0.01, 0.6));
      times.push(o(k, 12) > 0.25 || (!any && k === 0) ? Math.floor(1 + 7.99 * o(k, 3) ** 2) : 0);
    }
    const order = [];
    times.forEach((n, k) => { for (let j = 0; j < n; j++) order.push(k); });
    const out = [], step = span(song[1], 0.94, 1.06), pause = span(song[2], 0.01, 1.2);
    let at = 0.3 * song[3];
    for (let e = 0; e < EVENTS; e++) {
      const p = e % order.length, k = order[p], tempo = Math.pow(step, e), l = length[k] * tempo;
      out.push({ kind: k, start: at, length: l, gap: gap[k] * tempo });
      at += l + gap[k] * tempo + (p === order.length - 1 ? pause : 0);
    }
    return out;
  }
  function Synth(noise) {
    const { breath, rough, room } = noise;
    function voice(z, higher) {
      const x = new Float64Array(WIN), ramp = sig(z[72]) - 0.5;
      for (const { kind, start, length } of notes(z)) {
        if (!(start + length < WIN / RATE - 0.01)) continue;
        const at = kind * NOTE, o = [];
        for (let i = 0; i < OTHER; i++) o.push(sig(z[at + PITCH + LOUD + i]));
        const base = span(o[0], 250, 8000), range = span(o[14], 0.03, 0.6), wob = 0.1 * o[8] ** 2, wobRate = span(o[9], 6, 80);
        const roughness = o[13] ** 2, roll = 0.2 + 6 * o[4], peak = Math.log2(span(o[10], 500, 9000)), force = 4 * o[11] ** 2;
        const b = o[5] ** 2, trem = o[6] ** 2, tremRate = span(o[7], 8, 200), level = Math.pow(10, o[12] - 1);
        const fall = [], lift = [];
        for (let h = 1; h <= OVERTONES; h++) { fall.push(Math.pow(h, -roll)); lift.push(Math.log2(h) - peak); }
        let phase = 0;
        for (let i = Math.max(0, Math.ceil(start * RATE)); i < WIN; i++) {
          const t = i / RATE, u = (t - start) / length;
          if (u >= 1) break;
          const octaves = higher + range * smooth(z, at, PITCH, u) + wob * Math.sin(2 * Math.PI * wobRate * t) + 0.12 * roughness * rough[i];
          const f = Math.min(14000, Math.max(80, base * Math.pow(2, octaves))), lf = Math.log2(f);
          phase += f / RATE;
          phase -= Math.floor(phase);
          // sin((h + 1) p) = 2 cos(p) sin(h p) - sin((h - 1) p)
          const turn = 2 * Math.cos(2 * Math.PI * phase);
          let s = 0, power = 0, now = Math.sin(2 * Math.PI * phase), before = 0;
          for (let h = 1; h <= OVERTONES && h * f < 14500; h++) {
            const d = lf + lift[h - 1], a = fall[h - 1] * Math.exp(-force * d * d), next = turn * now - before;
            s += a * now;
            power += a * a;
            before = now; now = next;
          }
          s /= Math.max(1e-4, Math.sqrt(power));
          s *= 1 - b + 1.4 * b * breath[i];
          s *= 1 - trem * (0.5 + 0.5 * Math.sin(2 * Math.PI * tremRate * t));
          s *= Math.min(1, Math.max(0, Math.min(u, 1 - u) * length / 0.012));
          x[i] = s * Math.exp(0.8 * smooth(z, at + PITCH, LOUD, u)) * level * Math.pow(10, ramp * 2 * t / 3);
        }
      }
      return unit(x);
    }
    function play(z) {
      z = Array.from({ length: SIZE }, (_, k) => k < z.length ? z[k] : -9);
      const o = [76, 77, 78, 79].map(k => sig(z[k]));
      let x = voice(z, 0);
      const voices = Math.floor(1 + 3.99 * o[2] ** 4);
      for (let v = 1; v < voices; v++) {
        const more = voice(z, [0, 0.05, -0.08, 0.13][v] * 2 * o[3]), late = Math.floor(v * (0.05 + 0.6 * o[3]) * RATE), a = 0.8 ** v;
        for (let i = late; i < WIN; i++) x[i] += a * more[i - late];
      }
      const amount = 2 * o[0] ** 2, length = 0.1 * 20 ** o[1];
      if (amount > 1e-4) {
        const n = 1 << 18, re = new Float64Array(n), im = new Float64Array(n);
        let s = 0;
        // Two real signals in one transform: the song and the echo.
        for (let i = 0; i < WIN; i++) { re[i] = x[i]; im[i] = room[i] * Math.exp(-6.9 * i / RATE / length); s += im[i] * im[i]; }
        s = Math.sqrt(s);
        for (let i = 0; i < WIN; i++) im[i] /= s;
        fft(re, im);
        const pr = new Float64Array(n), pi = new Float64Array(n);
        for (let k = 0; k < n; k++) {
          const j = (n - k) & (n - 1), ar = (re[k] + re[j]) / 2, ai = (im[k] - im[j]) / 2, br = (im[k] + im[j]) / 2, bi = (re[j] - re[k]) / 2;
          pr[k] = ar * br - ai * bi;
          pi[k] = ar * bi + ai * br;
        }
        fft(pr, pi, true);
        for (let i = 0; i < WIN; i++) x[i] += amount * pr[i];
      }
      return Float32Array.from(unit(x));
    }
    return { play };
  }
  // Samples -> address of a 16-bit WAV, as loud as the other sounds of the page.
  function wav(x) {
    let peak = 0, s = '';
    for (const v of x) peak = Math.max(peak, Math.abs(v));
    const g = Math.min(0.1, 0.8 / peak) * 32767, b = new Uint8Array(44 + x.length * 2), d = new DataView(b.buffer);
    const put = (p, t) => [...t].forEach((c, i) => { b[p + i] = c.charCodeAt(0); });
    put(0, 'RIFF'); d.setUint32(4, b.length - 8, true); put(8, 'WAVEfmt '); d.setUint32(16, 16, true);
    d.setUint16(20, 1, true); d.setUint16(22, 1, true); d.setUint32(24, RATE, true); d.setUint32(28, RATE * 2, true);
    d.setUint16(32, 2, true); d.setUint16(34, 16, true); put(36, 'data'); d.setUint32(40, x.length * 2, true);
    for (let i = 0; i < x.length; i++) d.setInt16(44 + i * 2, x[i] * g, true);
    for (let i = 0; i < b.length; i += 32768) s += String.fromCharCode(...b.subarray(i, i + 32768));
    return 'data:audio/wav;base64,' + btoa(s);
  }
  // The noise of noise.js: whole numbers in base64 -> samples.
  function unpack(N) {
    const out = {};
    for (const k of ['breath', 'rough', 'room']) out[k] = Float32Array.from(new Int16Array(Uint8Array.from(atob(N[k]), c => c.charCodeAt(0)).buffer), v => v / N.scale);
    return out;
  }
  root.Synth = Object.assign(Synth, { wav, unpack, notes, sig, SIZE, NOTE, KINDS, RATE, WIN });
})(typeof module === 'object' ? module.exports : globalThis);
