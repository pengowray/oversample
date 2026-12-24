// The synthesizer of song.py for a web page: Synth(noise).play(z) gives 3 s at
// 32 kHz. play(z, tail) also fills tail, an array of 3 s, with what goes on after
// the 3 s: the echo, and the start of what is cut off from late voices. The
// steps, names and numbers are those of song.py: change both together.
// check_js.py compares them. note() gives one note alone, for the piano keys.
(function (root) {
  // Raise it when a change here changes the sound. It is in the metadata of every file.
  const VERSION = '1.0';
  const RATE = 32000, WIN = 96000, KINDS = 3, PITCH = 5, LOUD = 4, OTHER = 15, NOTE = 24, SIZE = 80, EVENTS = 48, OVERTONES = 14;
  const sig = v => 1 / (1 + Math.exp(-v)), span = (v, lo, hi) => lo * Math.pow(hi / lo, v);
  const smooth = (z, from, points, u) => {
    const k = points - 1, p = Math.min(1, Math.max(0, u)) * k, i = Math.min(k - 1, Math.floor(p));
    let f = p - i;
    f = f * f * (3 - 2 * f);
    return z[from + i] * (1 - f) + z[from + i + 1] * f;
  };
  function power(x) {
    let s = 0;
    for (const v of x) s += v * v;
    return Math.max(1e-8, Math.sqrt(s / x.length));
  }
  function unit(x, s = power(x)) {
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
  // n real values <-> n / 2 + 1 frequencies, with a transform of half the size.
  function half(x) {
    const n = x.length, m = n / 2, re = new Float64Array(m + 1), im = new Float64Array(m + 1);
    for (let i = 0; i < m; i++) { re[i] = x[2 * i]; im[i] = x[2 * i + 1]; }
    fft(re.subarray(0, m), im.subarray(0, m));
    re[m] = re[0];
    im[m] = im[0];
    for (let k = 0; k <= m / 2; k++) {
      const j = m - k, c = Math.cos(2 * Math.PI * k / n), s = Math.sin(2 * Math.PI * k / n);
      const er = (re[k] + re[j]) / 2, ei = (im[k] - im[j]) / 2, or = (im[k] + im[j]) / 2, oi = (re[j] - re[k]) / 2;
      const tr = or * c + oi * s, ti = oi * c - or * s;
      re[k] = er + tr; im[k] = ei + ti; re[j] = er - tr; im[j] = ti - ei;
    }
    return { re, im };
  }
  function whole({ re, im }) {
    const m = re.length - 1, n = 2 * m, a = new Float64Array(m), b = new Float64Array(m), x = new Float64Array(n);
    for (let k = 0; k < m; k++) {
      const j = m - k, c = Math.cos(2 * Math.PI * k / n), s = Math.sin(2 * Math.PI * k / n);
      const er = (re[k] + re[j]) / 2, ei = (im[k] - im[j]) / 2, dr = (re[k] - re[j]) / 2, di = (im[k] + im[j]) / 2;
      a[k] = er - dr * s - di * c;
      b[k] = ei + dr * c - di * s;
    }
    fft(a, b, true);
    for (let i = 0; i < m; i++) { x[2 * i] = a[i]; x[2 * i + 1] = b[i]; }
    return x;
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
    // Pitch, loudness and the levels of the overtones are worked out every STEP
    // samples (2,000 times a second) and run in straight lines between those.
    // Levels that jump from step to step can be heard by the models: without the
    // lines a few songs lose most of their score.
    const STEP = 16;
    let from = new Float64Array(OVERTONES + 1), to = new Float64Array(OVERTONES + 1);
    const slope = new Float64Array(OVERTONES + 1);
    // The notes of `list` in `size` samples, the first of which is sample `from`
    // of the 3 s. The song gets louder or quieter by `ramp`. `key` moves it by so
    // many octaves after its pitch was kept below 14 kHz, `higher` before that.
    function voice(z, higher, list = notes(z), begin = 0, size = WIN, ramp = sig(z[72]) - 0.5, key = 0) {
      const x = new Float64Array(size);
      // The phase runs on from note to note, also through the pauses, where the
      // pitch stays at the end of the last note. `done` is the next sample.
      let phase = 0, done = begin, before = null;
      const shift = 2 ** key;
      for (const { kind, start, length } of list) {
        const first = Math.max(0, Math.ceil(start * RATE)), last = Math.min(WIN, Math.ceil((start + length) * RATE));
        if (first >= WIN) break;
        const at = kind * NOTE, o = [];
        for (let i = 0; i < OTHER; i++) o.push(sig(z[at + PITCH + LOUD + i]));
        const base = span(o[0], 250, 8000), range = span(o[14], 0.03, 0.6), wob = 0.1 * o[8] ** 2, wobRate = span(o[9], 6, 80);
        const roughness = 0.12 * o[13] ** 2, roll = 0.2 + 6 * o[4], peak = Math.log2(span(o[10], 500, 9000)), force = 4 * o[11] ** 2;
        const b = o[5] ** 2, trem = o[6] ** 2, tremRate = span(o[7], 8, 200), level = Math.pow(10, o[12] - 1);
        const pitch = i => {
          const t = i / RATE, u = (t - start) / length;
          return Math.min(14000, shift * Math.min(14000, Math.max(80, base * Math.pow(2, higher + range * smooth(z, at, PITCH, u) + wob * Math.sin(2 * Math.PI * wobRate * t) + roughness * rough[Math.min(i, WIN - 1)]))));
        };
        const pause = before || pitch;
        for (let n; done < first; done += n) {
          n = Math.min(STEP, first - done);
          phase += (pause(done) + pause(done + n)) / 2 * n / RATE;
        }
        before = pitch;
        // A note that would not end within the 3 s is left out.
        if (!(start + length < WIN / RATE - 0.01)) continue;
        const fall = [0], lift = [0];
        for (let h = 1; h <= OVERTONES; h++) { fall.push(Math.pow(h, -roll)); lift.push(Math.log2(h) - peak); }
        const loud = i => {
          const t = i / RATE, u = (t - start) / length;
          return Math.min(1, Math.max(0, Math.min(u, 1 - u) * length / 0.012)) * (1 - trem * (0.5 + 0.5 * Math.sin(2 * Math.PI * tremRate * t))) * Math.exp(0.8 * smooth(z, at + PITCH, LOUD, u)) * level * Math.pow(10, ramp * 2 * t / 3);
        };
        // The levels of the overtones at pitch f; returns the highest that matters.
        const levels = (f, a) => {
          const lf = Math.log2(f);
          let power = 0, top = 0;
          a.fill(0);
          for (let h = 1; h <= OVERTONES && h * f < 14500; h++) {
            const d = lf + lift[h];
            a[h] = fall[h] * Math.exp(-force * d * d);
            power += a[h] * a[h];
            if (a[h] * a[h] > 1e-8 * power) top = h;
          }
          const scale = 1 / Math.max(1e-4, Math.sqrt(power));
          for (let h = 1; h <= top; h++) a[h] *= scale;
          return top;
        };
        phase -= Math.floor(phase);
        let f0 = pitch(first), l0 = loud(first), top0 = levels(f0, from);
        for (; done < last; done += STEP) {
          const f1 = pitch(done + STEP), l1 = loud(done + STEP), top1 = levels(f1, to), top = Math.max(top0, top1), stop = Math.min(last, done + STEP);
          const df = (f1 - f0) / STEP / RATE, dl = (l1 - l0) / STEP;
          for (let h = 1; h <= top; h++) slope[h] = (to[h] - from[h]) / STEP;
          let step = f0 / RATE, l = l0;
          for (let i = done; i < stop; i++) {
            phase += step;
            step += df;
            // sin((h + 1) p) = 2 cos(p) sin(h p) - sin((h - 1) p)
            const p = 2 * Math.PI * phase, turn = 2 * Math.cos(p);
            let s = 0, now = Math.sin(p), prior = 0;
            for (let h = 1; h <= top; h++) {
              s += from[h] * now;
              from[h] += slope[h];
              const next = turn * now - prior;
              prior = now;
              now = next;
            }
            x[i - begin] = s * l * (1 - b + 1.4 * b * breath[i]);
            l += dl;
          }
          phase -= Math.floor(phase);
          f0 = f1;
          l0 = l1;
          top0 = top1;
          [from, to] = [to, from];
        }
        done = last;
      }
      return x;
    }
    // One note of a kind, `key` octaves above its own pitch, with a mean power of 1.
    // level: how loud it was before. up: as for the voices after the first. The noise
    // in it is that of the 3 s from `start` on, so notes with other starts sound a
    // little different, as they do in a song.
    function note(z, kind, length, key, start, up = 0) {
      start = Math.min(start, WIN / RATE - length - 0.02);
      const x = voice(z, up, [{ kind, start, length }], Math.ceil(start * RATE), Math.ceil(length * RATE) + 1, 0, key);
      let s = 0;
      for (const v of x) s += v * v;
      const level = Math.sqrt(s / x.length);
      return { level, samples: Float32Array.from(x, v => v / (level || 1)) };
    }
    // The echo is noise that dies away. Its spectrum is kept for the next song,
    // which often has the same one.
    let kept = null;
    function echo(length) {
      if (kept && kept.length === length) return kept;
      // After 1.4 times its length it is 80 dB down.
      const long = Math.min(WIN, Math.ceil(1.4 * length * RATE)), n = WIN + long > 1 << 17 ? 1 << 18 : 1 << 17, h = new Float64Array(n);
      let s = 0;
      for (let i = 0; i < WIN; i++) { const v = room[i] * Math.exp(-6.9 * i / RATE / length); s += v * v; if (i < long) h[i] = v; }
      s = Math.sqrt(s);
      for (let i = 0; i < long; i++) h[i] /= s;
      return kept = { length, n, ...half(h) };
    }
    // How the voices after the first differ: higher by `up` octaves, `late` by so
    // many samples, `a` times as loud.
    const copy = (o, v) => ({ up: [0, 0.05, -0.08, 0.13][v] * 2 * o[3], late: Math.floor(v * (0.05 + 0.6 * o[3]) * RATE), a: 0.8 ** v });
    const CUT = 0.15 * RATE; // a late voice that is cut off dies away over this time
    function play(z, tail) {
      z = Array.from({ length: SIZE }, (_, k) => k < z.length ? z[k] : -9);
      const o = [76, 77, 78, 79].map(k => sig(z[k]));
      let x = unit(voice(z, 0));
      const voices = Math.floor(1 + 3.99 * o[2] ** 4);
      for (let v = 1; v < voices; v++) {
        const { up, late, a } = copy(o, v), more = unit(voice(z, up));
        for (let i = late; i < WIN; i++) x[i] += a * more[i - late];
        if (tail) for (let i = 0; i < Math.min(CUT, late); i++) tail[i] += a * more[WIN - late + i] * (0.5 + 0.5 * Math.cos(Math.PI * i / CUT));
      }
      const amount = 2 * o[0] ** 2, length = 0.1 * 20 ** o[1];
      if (amount > 1e-4) {
        const e = echo(length), wet = new Float64Array(e.n);
        wet.set(x);
        const w = half(wet);
        for (let k = 0; k < w.re.length; k++) {
          const re = w.re[k] * e.re[k] - w.im[k] * e.im[k];
          w.im[k] = w.re[k] * e.im[k] + w.im[k] * e.re[k];
          w.re[k] = re;
        }
        const y = whole(w);
        for (let i = 0; i < WIN; i++) x[i] += amount * y[i];
        if (tail) for (let i = 0; i < Math.min(WIN, e.n - WIN); i++) tail[i] += amount * y[WIN + i];
      }
      const s = power(x);
      if (tail) unit(tail, s);
      return Float32Array.from(unit(x, s));
    }
    // What a page needs to give single notes the voices and the echo of the song.
    const manner = z => {
      const o = [76, 77, 78, 79].map(k => sig(z[k]));
      return { echo: 2 * o[0] ** 2, long: 0.1 * 20 ** o[1], voices: Array.from({ length: Math.floor(1 + 3.99 * o[2] ** 4) }, (_, v) => copy(o, v)) };
    };
    return { play, note, manner };
  }
  // The mean pitch of a kind of note in octaves above 1 Hz, louder parts count more.
  function pitch(z, kind) {
    const at = kind * NOTE, o = i => sig(z[at + PITCH + LOUD + i]), range = span(o(14), 0.03, 0.6);
    let sum = 0, all = 0;
    for (let i = 0; i <= 40; i++) {
      const w = Math.exp(0.8 * smooth(z, at + PITCH, LOUD, i / 40));
      sum += w * Math.min(Math.log2(14000), Math.max(Math.log2(80), Math.log2(span(o(0), 250, 8000)) + range * smooth(z, at, PITCH, i / 40)));
      all += w;
    }
    return sum / all;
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
  // The noise of noise.js: whole numbers in base64 -> samples. The app has a smaller
  // copy (build_app.py) with only every `step`th sample of a noise. Those in between are
  // on a cubic through the two kept samples on each side, going round at the ends.
  function unpack(N) {
    const out = {};
    for (const k of ['breath', 'rough', 'room']) {
      if (typeof N[k] === 'string') { out[k] = Float32Array.from(new Int16Array(Uint8Array.from(atob(N[k]), c => c.charCodeAt(0)).buffer), v => v / N.scale); continue; }
      const { step, scale, data } = N[k], v = new Int8Array(Uint8Array.from(atob(data), c => c.charCodeAt(0)).buffer), n = v.length, x = out[k] = new Float32Array(n * step);
      for (let i = 0; i < n; i++) {
        const a = v[(i + n - 1) % n], b = v[i], c = v[(i + 1) % n], e = v[(i + 2) % n];
        for (let j = 0; j < step; j++) {
          const t = j / step;
          x[i * step + j] = (b + 0.5 * t * (c - a + t * (2 * a - 5 * b + 4 * c - e + t * (3 * (b - c) + e - a)))) / scale;
        }
      }
    }
    return out;
  }
  root.Synth = Object.assign(Synth, { wav, unpack, notes, pitch, sig, SIZE, NOTE, KINDS, RATE, WIN, VERSION });
})(typeof module === 'object' ? module.exports : globalThis);
