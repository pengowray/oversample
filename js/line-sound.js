// What the Line drawing box measures in the sound: loudness, spectrum, pitch,
// clicks, partials, bands and beats. js/line-drawing.js says how the files of
// the box fit together. Nothing here depends on what was measured before.
(function () {
  const TAU = Math.PI * 2;
  const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
  const lerp = (a, b, t) => a + (b - a) * t;
  const smooth = (t) => t * t * (3 - 2 * t);
  const frac = (x) => x - Math.floor(x);
  const sin = (u, n, ph = 0) => Math.sin(TAU * (n * u + ph));

  // ---- the sound --------------------------------------------------------
  // The last KEEP_S seconds, by time from the sound's start. For every 10 ms
  // the loudness, the loudest frequency, and a spectrum of BINS values from
  // LOW to HIGH Hz (BirdNET hears up to 15 kHz), spaced by octaves. For bats in real
  // time both are 10 times as high (`Sound.axis`), and all that is measured of a wave is
  // for waves 10 times as short.
  const FFT = 1024, STEP = 0.01, BINS = 160, LOW = 100, HIGH = 15000, KEEP_S = 16, PIECE_S = 0.1;
  const FRAMES = KEEP_S / STEP, PIECES = KEEP_S / PIECE_S;
  // Loudness every 2 ms, for single clicks: of the change from sample to
  // sample, so that a hum does not hide them.
  const PULSE_DB = 3;
  const FINE = 0.002, FINES = KEEP_S / FINE, FINE_IN_PIECE = PIECE_S / FINE;
  // A Fourier transform of n values: `run(get)` leaves that of get(0) to get(n - 1) in
  // `re` and `im`.
  function transform(n) {
    const re = new Float32Array(n), im = new Float32Array(n), cos = Float32Array.from({ length: n / 2 }, (_, i) => Math.cos((TAU * i) / n)), sine = Float32Array.from({ length: n / 2 }, (_, i) => -Math.sin((TAU * i) / n));
    const rev = Uint16Array.from({ length: n }, (_, i) => { let r = 0; for (let b = 1; b < n; b <<= 1) { r = (r << 1) | (i & 1); i >>= 1; } return r; });
    const run = (get) => {
      for (let i = 0; i < n; i++) { re[rev[i]] = get(i); im[i] = 0; }
      for (let m = 2; m <= n; m <<= 1) {
        const h = m >> 1, st = n / m;
        for (let i = 0; i < n; i += m) for (let j = 0, k = 0; j < h; j++, k += st) {
          const a = i + j, b = a + h, xr = re[b] * cos[k] - im[b] * sine[k], xi = re[b] * sine[k] + im[b] * cos[k];
          re[b] = re[a] - xr; im[b] = im[a] - xi; re[a] += xr; im[a] += xi;
        }
      }
    };
    return { re, im, run };
  }
  const hann = Float32Array.from({ length: FFT }, (_, i) => 0.5 - 0.5 * Math.cos((TAU * i) / FFT)), short = transform(FFT);
  function power(S, at, out) {
    const { re, im, run } = short; run((i) => S.at(at + i) * hann[i]);
    for (let i = 0; i < FFT / 2; i++) out[i] = re[i] * re[i] + im[i] * im[i];
  }

  // How much of the 32 ms of sound around the time `mid` repeats, 0 to 1: the highest
  // peak of its autocorrelation after the first dip, for pitches of 95 Hz to 4 kHz
  // (a higher tone repeats at one of those, too), times S.axis. 1 for a clean tone or voice, 0.9
  // with noise 10 dB under it, 0.5 with as much noise as tone, 0 for wide noise. What is
  // under 250 Hz counts for little: a rumble looks like a tone in so short a time,
  // and a voice repeats in its harmonics too.
  const LONG = 2048, REPEAT_S = 0.032, there = transform(LONG), back = transform(LONG), P2 = new Float32Array(LONG);
  let own = null; // the window, and its own autocorrelation, which that of the sound is divided by
  function repeats(S, mid) {
    const n = Math.min(1536, Math.round(REPEAT_S * S.rate)), at = Math.round(mid * S.rate) - (n >> 1);
    if (own?.n !== n) {
      const w = Float32Array.from({ length: n }, (_, i) => 0.5 - 0.5 * Math.cos((TAU * i) / n));
      own = { n, w, r: Float32Array.from({ length: LONG - n + 1 }, (_, l) => { let s = 0; for (let i = 0; i + l < n; i++) s += w[i] * w[i + l]; return s; }) };
    }
    there.run((i) => (i < n ? S.at(at + i) * own.w[i] : 0));
    for (let i = 1; i < LONG / 2; i++) { const r = (i * S.rate) / LONG / (250 * S.axis); P2[i] = P2[LONG - i] = (there.re[i] ** 2 + there.im[i] ** 2) / (1 + r ** -8); }
    back.run((i) => P2[i]);
    const c = back.re, all = c[0] / own.r[0] + 1e-20; let best = 0, dip = false;
    for (let l = Math.max(2, Math.floor(S.rate / (4000 * S.axis))); l <= Math.min(LONG - n, S.rate / (95 * S.axis)); l++) {
      const r = c[l] / own.r[l] / all;
      if (r < 0.3) dip = true; else if (dip && r > best) best = r;
    }
    return clamp(best);
  }

  const pct = (a, p) => a.sort()[Math.floor(p * (a.length - 1))];

  // Loudness and spectrum at a time are shown against the levels of the SCALE_S
  // before it, so a quiet recording moves as much as a loud one. The levels
  // are worked out every GRID_S.
  const SCALE_S = 5, GRID_S = 0.25;
  // The oldest sound in a picture.
  const DRAWN_S = 3.4;

  class Sound {
    // `axis`: the lowest and highest frequency are LOW and HIGH times this. `slower`: how
    // many times slower than the recording the sound is.
    constructor(rate, first, axis = 1, slower = 1) {
      this.rate = rate; this.axis = axis; this.slower = slower;
      // The first time that can be measured: a frame needs sound on both sides.
      this.start = first ? first * PIECE_S + Math.max(FFT / 2 / rate, REPEAT_S / 2) : 0;
      this.x = new Float32Array(Math.round(KEEP_S * rate));
      this.have = new Int32Array(PIECES).fill(-1);
      this.done = new Int32Array(FRAMES).fill(-1);
      this.db = new Float32Array(FRAMES);
      this.peak = new Float32Array(FRAMES); // the loudest frequency
      this.wide = new Float32Array(FRAMES); // share of the spectrum within 15 dB of it
      this.fine = new Float32Array(FINES).fill(-120);
      this.spec = new Float32Array(FRAMES * BINS);
      this.exact = new Float32Array(FRAMES * BINS); // where in the FFT each of those is
      this.tops = new Map(); // the peaks of the frames that were asked for
      // How much of the sound repeats, for every second frame that can be drawn.
      this.clean = new Float32Array(FRAMES / 2);
      this.cleanOf = new Int32Array(FRAMES / 2).fill(-1);
      this.edge = Array.from({ length: BINS + 1 }, (_, i) => (this.hz(i / BINS) * FFT) / rate);
      // Of high sound the axis can go on over half the sample rate, where the recording has
      // nothing: those bins stay empty.
      const under = axis > 1 || slower > 1 ? this.edge.findIndex((e) => e >= FFT / 2) : -1;
      this.bins = under < 0 ? BINS : Math.min(BINS, under);
      this.P = new Float32Array(FFT / 2);
      // At a high rate a window is shorter than a frame, and a bat's call would be between
      // two of them. A frame then has the highest of several: `windows` has how long after
      // its middle each is, and `most` which of them is the loudest.
      const n = axis > 1 ? Math.ceil((STEP * rate) / (0.65 * FFT)) : 1;
      this.windows = Array.from({ length: n }, (_, i) => ((i + 0.5) / n - 0.5) * STEP);
      this.Q = new Float32Array(FFT / 2);
      this.most = new Int8Array(FRAMES);
      this.high = Math.ceil((8000 * FFT) / rate); // wind and hum are under it
      this.kept = new Map(); // levels, by GRID_S
      this.part = new Map(); // the same with sound missing, until more comes
      this.to = Infinity; // `at` gives no sound from here on
      this.scale = null; // the levels in use: see `use`
    }
    // The frequency at the place p on the axis, and the place of a frequency.
    hz(p) { return this.axis * LOW * (HIGH / LOW) ** p; }
    place(hz) { return clamp(Math.log(hz / (this.axis * LOW)) / Math.log(HIGH / LOW)); }
    at(i) { return i < 0 || i >= this.to ? 0 : this.x[i % this.x.length]; }
    add(piece, samples) {
      this.part.clear();
      const n = this.x.length;
      let to = Math.round(piece * PIECE_S * this.rate) % n;
      for (let i = 0; i < samples.length; i++) { this.x[to] = samples[i]; if (++to === n) to = 0; }
      this.have[piece % PIECES] = piece;
      for (let k = 0; k < FINE_IN_PIECE; k++) {
        const a = Math.round((k * samples.length) / FINE_IN_PIECE), z = Math.round(((k + 1) * samples.length) / FINE_IN_PIECE);
        let sum = 1e-12;
        for (let i = Math.max(1, a); i < z; i++) sum += (samples[i] - 0.95 * samples[i - 1]) ** 2 / (z - a);
        this.fine[(piece * FINE_IN_PIECE + k) % FINES] = 10 * Math.log10(sum);
      }
    }
    has(s0, s1) {
      for (let p = Math.max(0, Math.floor(s0 / PIECE_S)); p * PIECE_S < s1; p++) if (this.have[p % PIECES] !== p) return false;
      return true;
    }
    // The first and last frame whose levels and sound pictures at t0 to t1 use.
    span(t0, t1) {
      const last = Math.floor(Math.max(t1, this.start + 1) / STEP) + 1;
      // With more windows, what repeats is measured where its frame is loudest: that of the
      // last even frame needs the frame.
      return [Math.ceil(Math.max(this.start, t0 - SCALE_S - 2 * GRID_S - 0.1) / STEP), this.windows.length > 1 ? last + (last % 2) : last];
    }
    // Measures the frames that a picture at `t` uses, the newest first and at
    // most 150 windows a call: a seek needs about 860 frames, 40 ms of work. Without `clean` not
    // how much of the sound repeats, for pictures with no use for it.
    measure(t, clean = true) {
      let left = Math.floor(150 / this.windows.length);
      this.part.clear(); this.to = Infinity;
      const half = FFT / 2 / this.rate - this.windows[0], [first, last] = this.span(t - 3, t);
      for (let k = last; k >= first && left; k--) {
        const j = k % FRAMES;
        if (this.done[j] === k) continue;
        const mid = (k + 0.5) * STEP;
        if (!this.has(mid - half, mid + half)) continue;
        left--;
        const P = this.P; this.spectrum(j, mid);
        // Of a bat in real time only the sound over `high` counts: wind can be louder.
        const low = this.axis > 1 ? this.high : 3; let sum = 1e-12, top = 0, ti = low;
        const high = Math.min(FFT / 2, Math.ceil(this.edge[BINS]));
        for (let i = low; i < high; i++) { sum += P[i]; if (P[i] > top) { top = P[i]; ti = i; } }
        this.db[j] = 10 * Math.log10(sum);
        for (let b = 0; b < BINS; b++) {
          const a = Math.min(FFT / 2 - 1, Math.floor(this.edge[b])), z = Math.min(FFT / 2, Math.max(a + 1, Math.ceil(this.edge[b + 1])));
          let v = 0, at = a; for (let i = a; i < z && b < this.bins; i++) if (P[i] > v) { v = P[i]; at = i; }
          // The top is between two of the FFT's bins.
          const l = P[at - 1], r = P[at + 1], top = v > l && v > r && l > 0 && r > 0;
          this.exact[j * BINS + b] = at + (top ? (0.5 * Math.log(l / r)) / Math.log((l * r) / (v * v)) : 0); this.spec[j * BINS + b] = 10 * Math.log10(v + 1e-9);
        }
        let near = 0; const line = 10 * Math.log10(top + 1e-9) - 15;
        for (let b = 0; b < this.bins; b++) if (this.spec[j * BINS + b] > line) near++;
        this.wide[j] = near / this.bins; this.peak[j] = this.place((ti * this.rate) / FFT);
        this.done[j] = k;
      }
      // And at most 40 of these a call, each as long as 4 frames. They don't wait for
      // the frames: until a tone has its value its line is wrong.
      let more = 40;
      for (let k = last + (last % 2); clean && k >= Math.max(first, (t - DRAWN_S) / STEP) && more; k -= 2) {
        const j = (k % FRAMES) / 2, mid = (k + 0.5) * STEP; if (this.cleanOf[j] === k || !this.has(mid - REPEAT_S / 2, mid + REPEAT_S / 2)) continue;
        // Where the frame is loudest, once it is measured.
        if (this.windows.length > 1 && this.done[k % FRAMES] !== k) continue;
        more--; this.clean[j] = repeats(this, mid + this.windows[this.most[k % FRAMES]]); this.cleanOf[j] = k;
      }
      return left > 0 && more > 0;
    }
    // The power spectrum around the time `mid`, of frame place j, to `P`.
    spectrum(j, mid) {
      const { P, Q, windows } = this; let loudest = -1; P.fill(0);
      for (let w = 0; w < windows.length; w++) {
        power(this, Math.round((mid + windows[w]) * this.rate) - FFT / 2, Q); let all = 0;
        for (let i = 0; i < FFT / 2; i++) { if (i >= this.high) all += Q[i]; P[i] = Math.max(P[i], Q[i]); }
        if (all > loudest) { loudest = all; this.most[j] = w; }
      }
    }
    // All that pictures at t0 to t1 use is there and measured.
    whole(t0, t1 = t0) {
      const [first, last] = this.span(t0, t1);
      if (!this.has(first * STEP, last * STEP + 0.07)) return false;
      for (let k = first; k <= last; k++) if (this.done[k % FRAMES] !== k) return false;
      // One picture goes back 1/3 s or less from its moment, and `cleanAt` to the
      // frame before that.
      for (let k = Math.max(2 * Math.ceil(first / 2), 2 * Math.floor(((t0 - 1 / 3) / STEP - 1) / 2)); k <= last + (last % 2); k += 2) if (this.cleanOf[(k % FRAMES) / 2] !== k) return false;
      return true;
    }
    // The levels at q * GRID_S. The first second has those at its end.
    levels(q) {
      const old = this.kept.get(q) || this.part.get(q); if (old) return old;
      const end = Math.max(q * GRID_S, this.start + 1), from = Math.max(this.start, end - SCALE_S);
      const db = [], sp = [], fine = []; let all = this.has(from, end);
      for (let k = Math.ceil(from / STEP); k < Math.floor(end / STEP); k++) {
        const j = k % FRAMES;
        if (this.done[j] !== k) { all = false; continue; }
        // Digital silence is not a level of the recording.
        if (this.db[j] < -115) continue;
        db.push(this.db[j]);
        if (k % 4 === 0) for (let b = k % 7; b < this.bins; b += 7) sp.push(this.spec[j * BINS + b]);
      }
      for (let i = 5 * Math.ceil(from / FINE / 5); i < end / FINE; i += 5) { const v = this.fineAt(i); if (v > -115) fine.push(v); }
      const D = Float32Array.from(db.length ? db : [-120]), S = Float32Array.from(sp.length ? sp : [-90]), E = Float32Array.from(fine.length ? fine : [-120]);
      // -45 dB here is the noise of a 16-bit file: anything under it stays small.
      const top = Math.max(-45, pct(D, 0.985)), st = Math.max(-60, pct(S, 0.997)), et = Math.max(-90, pct(E, 0.99));
      const c = { top, low: Math.min(top - 14, pct(D, 0.1)), st, sl: Math.max(st - 65, pct(S, 0.3)), et, el: Math.min(et - 14, pct(E, 0.1)) };
      if (!all) this.part.set(q, c);
      else { this.kept.set(q, c); if (this.kept.size > 200) this.kept.delete(this.kept.keys().next().value); }
      return c;
    }
    // Sets the levels that `loud`, `fineLoud`, `level` and `pitch` go by to
    // those of time t, and `to` to the end of the sound there is after t: past
    // it the buffer has the sound of 16 s before. Every picture starts with it.
    use(t) {
      let p = Math.floor(Math.max(0, t) / PIECE_S);
      for (const most = p + 3; p < most && this.have[p % PIECES] === p; p++);
      this.to = Math.round(p * PIECE_S * this.rate);
      const x = Math.max(0, t) / GRID_S, q = Math.floor(x), a = this.levels(q - 1), b = this.levels(q);
      this.scale = {}; for (const k in a) this.scale[k] = lerp(a[k], b[k], x - q);
    }
    loud(j) { const c = this.scale; return clamp((this.db[j] - c.low) / (c.top - c.low)); }
    fineAt(i) { const p = Math.floor(i / FINE_IN_PIECE); return i >= 0 && this.have[p % PIECES] === p ? this.fine[i % FINES] : -120; }
    fineLoud(i) { const c = this.scale; return clamp((this.fineAt(i) - c.el) / (c.et - c.el)); }
    level(k, b) { const c = this.scale; return clamp((this.spec[(k % FRAMES) * BINS + b] - c.sl) / (c.st - c.sl)); }
    // Pitch at frame k: it follows the loud parts and holds still in the quiet
    // ones after them.
    pitch(k) {
      let v = 0, w = 0;
      for (let a = 0; a < 25 && this.done[(k - a) % FRAMES] === k - a; a++) { const j = (k - a) % FRAMES, q = (this.loud(j) ** 2 + 0.003) * 0.78 ** a; v += q * this.peak[j]; w += q; }
      return w ? v / w : 0.5;
    }
    // The peaks of frame k's spectrum, 16 at most: [bin, dB, share, Hz]. `share` is the
    // square root of the peak's part of the power of these peaks: 1 for a clean tone,
    // 0.7 for each of two equal ones, 0.2 to 0.3 for those of hiss. The bin is not a
    // whole number: it is where the top is between two bins. At 100 kHz a bin of a bat's
    // axis is 3 kHz wide, so the frequency is that of the FFT.
    peaks(k) {
      const j = k % FRAMES, old = this.tops.get(j); if (old && old.k === k) return old;
      const e = (b) => this.spec[j * BINS + b], out = []; out.k = k; let top = -200, all = 1e-12;
      if (this.done[j] !== k) return out;
      for (let b = 0; b < BINS; b++) top = Math.max(top, e(b));
      // The first and the last bin can be a peak too: a hum of 50 Hz is in the first.
      for (let b = 0, to; b < BINS; b = to + 1) {
        for (to = b; to < BINS - 1 && e(to + 1) === e(b); to++);
        const l = b ? e(b - 1) : -200, r = to < BINS - 1 ? e(to + 1) : -200, bend = l - 2 * e(b) + r;
        if (to - b === BINS - 1 || e(b) < top - 30 || e(b) <= l || e(b) <= r) continue;
        out.push([(b + to) / 2 + (bend < 0 && to === b && b && b < BINS - 1 ? clamp((0.5 * (l - r)) / bend, -0.5, 0.5) : 0), e(b), 0, (this.exact[j * BINS + b] * this.rate) / FFT]);
      }
      out.sort((p, q) => q[1] - p[1]); out.length = Math.min(16, out.length);
      for (const p of out) all += 10 ** ((p[1] - top) / 10);
      for (const p of out) p[2] = Math.sqrt(10 ** ((p[1] - top) / 10) / all);
      this.tops.set(j, out); return out;
    }
    // Which peak of frame k + 1 each peak of frame k goes on as, or -1. The strongest
    // choose first. A peak that has most of the sound may move further: a fast slide
    // is up to half an octave in a frame, and nothing else is near it.
    links(k) {
      const from = this.peaks(k), to = this.peaks(k + 1); if (from.on && from.to === to) return from.on;
      const taken = new Set();
      from.on = from.map(([b, db, share]) => {
        let best = -1, least = 1;
        to.forEach((q, i) => { const off = Math.abs(q[0] - b) / (1.6 + 9 * clamp((Math.min(share, q[2]) - 0.6) / 0.4)) + Math.abs(q[1] - db) / 30; if (off < least && !taken.has(i)) { least = off; best = i; } });
        taken.add(best); return best;
      });
      from.to = to; return from.on;
    }
    // How much of the sound at time t repeats (`repeats`), between the two nearest
    // frames that have it. For the newest sound it can be up to 60 ms old.
    cleanAt(t) {
      const x = Math.max(0, t / STEP - 0.5) / 2, i = Math.floor(x), half = FRAMES / 2, has = (i) => i >= 0 && this.cleanOf[i % half] === 2 * i;
      if (has(i) && has(i + 1)) return lerp(this.clean[i % half], this.clean[(i + 1) % half], x - i);
      for (let k = i + 1; k > i - 3; k--) if (has(k)) return this.clean[k % half];
      return null;
    }
    // When the sound is loudest from t0 to t1. A bat's call in real time takes a few ms: a
    // picture of one time in a while would have none of most calls. A frame is of the time that
    // its middle is in, so that no frame is in two pictures. A time that has just begun has no
    // middle yet: it has the frame of t0.
    loudest(t0, t1) {
      const first = Math.max(0, Math.round(t0 / STEP)), last = Math.max(0, Math.floor(t0 / STEP), Math.round(t1 / STEP) - 1), db = (i) => (this.done[i % FRAMES] === i ? this.db[i % FRAMES] : -Infinity);
      let k = last; for (let i = first; i < last; i++) if (db(i) > db(k)) k = i;
      return Math.max(0, (k + 0.5) * STEP + this.windows[this.most[k % FRAMES]]);
    }
    measured(t) { const k = Math.max(0, Math.floor(t / STEP)); return this.done[k % FRAMES] === k; }
    // The pulses in the loudness from t0 to t1, each with the time of its loudest 2 ms,
    // its size, how many dB it is over the higher of the lowest places on both sides,
    // and where it begins and ends: where a fifth of its rise and of its fall is left.
    // Changes under PULSE_DB, and all that is as quiet as the background, are none. The
    // newest one is there from its loudest place on, and its size grows as it falls.
    pulses(t0, t1) {
      const out = [], floor = this.scale.el, end = Math.floor(t1 / FINE), at = (i) => Math.max(floor, this.fineAt(i));
      const add = (low, high, after) => {
        const most = high[1], size = most - Math.max(low[1], after[1]); if (size <= 0) return;
        const left = low[1] + (most - low[1]) / 5, right = after[1] + (most - after[1]) / 5; let a = high[0], b = high[0];
        while (a > low[0] && at(a) > left) a--; while (b < after[0] && at(b) > right) b++;
        out.push({ a: (a + 0.5) * FINE, at: (high[0] + 0.5) * FINE, b: (b + 0.5) * FINE, size });
      };
      // From a little earlier, so that the first ones don't depend on t0.
      let i = Math.max(0, Math.floor(t0 / FINE) - 60), up = true, best = [i, at(i)], low = best, high = null, v = best[1];
      for (; i <= end; i++) {
        v = at(i);
        if (up ? v > best[1] : v < best[1]) best = [i, v];
        else if (Math.abs(v - best[1]) >= PULSE_DB) {
          if (up) high = best; else { if (high) add(low, high, best); low = best; }
          up = !up; best = [i, v];
        }
      }
      if (!up) add(low, high, best); else if (best[1] - low[1] >= PULSE_DB) add(low, best, [end, v]);
      return out.filter((p) => p.b > t0);
    }
  }

  // Loudness and pitch at t, 0 to 1. Sets the levels to those of t.
  function now(s, t) {
    s.use(t);
    const k = Math.max(0, t / STEP - 0.5), i = Math.floor(k), a = i % FRAMES, b = (i + 1) % FRAMES, f = s.done[b] === i + 1 ? k - i : 0;
    if (s.done[a] !== i) return { loud: 0, pitch: 0.5 };
    return { loud: lerp(s.loud(a), f ? s.loud(b) : 0, f), pitch: lerp(s.pitch(i), f ? s.pitch(i + 1) : 0, f) };
  }
  // About 4 to 45 waves of the sound at t, as a function of the place along the
  // line that joins up at the ends. Starts where the wave rises through zero, so a
  // steady tone stands still, as on an oscilloscope.
  function wave(s, t, u0 = 0.08) {
    const hz = s.hz(now(s, t).pitch), len = Math.max(48, Math.min(6000, ((4 * Math.sqrt(hz / s.axis / 100)) / hz) * s.rate));
    let i0 = Math.round(t * s.rate);
    for (let i = 0; i < s.rate / Math.max(hz, 80 * s.axis); i++) if (s.at(i0 + i) <= 0 && s.at(i0 + i + 1) > 0) { i0 += i; break; }
    let top = 1e-4; for (let i = 0; i < len; i += 2) top = Math.max(top, Math.abs(s.at(i0 + i)));
    const get = (v) => { const k = i0 + v * len, i = Math.floor(k); return lerp(s.at(i), s.at(i + 1), k - i) / top; };
    return (u) => (u < u0 ? lerp(get(1 + u), get(u), u / u0) : get(u));
  }
  // x against x a quarter wave later, for about 5 waves: a pure tone is a circle, a
  // call that slides in pitch is a spiral, noise is a loose knot. Only the sound around
  // the loudest frequency is used, or the figure fills in.
  function orbit(s, t, points) {
    const per = s.rate / s.hz(now(s, t).pitch), len = Math.min(5.2 * per, (0.03 * s.rate) / s.axis);
    const n = Math.ceil(len + per / 4) + 4, i0 = Math.round(t * s.rate - len / 2) - 1, near = Math.max(0, Math.round(per / 10)), far = Math.max(2, Math.round(per * 1.5)), y = new Float32Array(n);
    const mean = (i, h) => { let v = 0; const st = Math.max(1, Math.floor(h / 12)); let c = 0; for (let k = -h; k <= h; k += st) { v += s.at(i + k); c++; } return v / c; };
    for (let i = 0; i < n; i++) y[i] = mean(i0 + i, near) - mean(i0 + i, far);
    // Curved steps between samples, since a high sound has only a few samples a wave.
    const get = (k) => { const i = Math.floor(k), f = k - i, p = y[Math.max(0, i - 1)], a = y[i], b = y[Math.min(n - 1, i + 1)], q = y[Math.min(n - 1, i + 2)]; return a + 0.5 * f * (b - p + f * (2 * p - 5 * a + 4 * b - q + f * (3 * (a - b) + q - p))); };
    const out = new Float32Array(points * 2); let top = 1e-6;
    for (let i = 0; i < points; i++) { const k = (i / points) * len; out[2 * i] = get(k); out[2 * i + 1] = get(k + per / 4); top = Math.max(top, Math.hypot(out[2 * i], out[2 * i + 1])); }
    for (let i = 0; i < out.length; i++) out[i] /= top;
    // How near each point comes to the figure one wave before or after it: 1 for a
    // sound that repeats, less the more it changed, and near 0 for most of a noise.
    // The wave is as long as fits the whole figure best, not as "the loudest
    // frequency" says: in a fast slide that is a little old. Getting louder or
    // quieter counts little.
    const size = (i) => Math.hypot(out[2 * i], out[2 * i + 1]), apart = (i, q) => { const d = (out[2 * q] - out[2 * i]) ** 2 + (out[2 * q + 1] - out[2 * i + 1]) ** 2, louder = size(q) - size(i); return Math.sqrt(Math.max(0, d - 0.8 * louder * louder)); };
    const turn = (points * per) / len; let wave = 0, best = 9;
    for (let lag = Math.ceil(0.45 * turn); lag <= Math.min(2.3 * turn, 0.6 * points); lag += Math.max(1, Math.round(turn / 40))) {
      let sum = 0, n = 0; for (let i = 0; i + lag < points; i += 4) { sum += apart(i, i + lag); n++; }
      if (sum / n < best - 0.01) { best = sum / n; wave = lag; }
    }
    out.again = new Float32Array(points).fill(wave ? 0 : 1);
    if (wave) for (let i = 0; i < points; i++) {
      let least = 9;
      for (const way of [-1, 1]) for (let j = Math.round(0.88 * wave); j <= 1.12 * wave; j++) { const q = i + way * j; if (q >= 0 && q < points) least = Math.min(least, apart(i, q)); }
      out.again[i] = smooth(clamp(1.3 - least / 0.11));
    }
    // One place for each sample of the sound, 120 at most.
    out.samples = []; for (let q = 0, by = Math.max(1, len / 120); q < len; q += by) out.samples.push(Math.min(points - 1, Math.round((q / len) * points)));
    return out;
  }


  // ---- what the sound does ----------------------------------------------
  // What the shapes use of the sound in the 1/3 s before t (`along` "time") or
  // the 1/9 s before it (`along` "frequency"). `u` is the place along the line:
  //   env(u)      loudness there, 0 to 1
  //   grain(u)    how far the loudness there is over or under its surroundings
  //   band(q, u)  the same for the band around q (0 to 1, by octaves), against its mean
  //   tone(u)     pitch curve: 0 with no sound, up to 1 for a loud high one
  //   clicks      { at, pitch, size, fade, wide } of each sudden rise in loudness
  //   partials    { at, level, humps } of the 5 strongest partials, lowest first
  //   lows        share of each of the 4 octaves from 100 Hz
  //   throb       { depth, humps } of the regular beat in the loudness, 9 to 100 Hz
  //   teeth       12 to 60, by pitch
  //   loudAt(u), loudNow  along "time" only: how loud it is there and at t, 0 to 1,
  //               and 0 for sound that is only quiet or before the recording
  //   drops()     { at, pitch, size } of each sudden sound in one frequency
  //               band: many at once, where `clicks` has one
  const SLOTS = 160, BANDS = 12;
  function detail(S, t, along) {
    const time = along === "time", span = time ? 1 / 3 : 1 / 9, a = now(S, t);
    const last = Math.max(0, Math.floor(t / STEP)), frames = Math.round(span / STEP);
    const ok = (k) => k >= 0 && S.done[k % FRAMES] === k;
    const D = { loud: a.loud, pitch: a.pitch, spot: [0, 0], closed: time };

    // The mean spectrum, and from it the partials and the low octaves.
    const mean = new Float32Array(BINS); let n = 0;
    for (let k = last - frames + 1; k <= last; k++) if (ok(k)) { n++; for (let b = 0; b < BINS; b++) mean[b] += S.level(k, b); }
    for (let b = 0; b < BINS; b++) mean[b] /= n || 1;
    const tops = [];
    for (let b = 2; b < BINS - 2; b++) if (mean[b] > 0.3 && mean[b] >= mean[b - 1] && mean[b] > mean[b + 1] && mean[b] > Math.max(Math.min(mean[b - 2], mean[b + 2]), 0) + 0.02) tops.push([mean[b], b]);
    tops.sort((p, q) => q[0] - p[0]); tops.length = Math.min(5, tops.length); tops.sort((p, q) => p[1] - q[1]);
    const octave = BINS / Math.log2(HIGH / LOW);
    D.partials = tops.map(([level, b]) => ({ at: b / BINS, level: clamp((level - 0.2) / 0.7), humps: Math.min(18, 2 * 2 ** ((b - tops[0][1]) / octave)) }));
    const low = [0, 1, 2, 3].map((o) => { let v = 0; for (let b = Math.floor(o * octave); b < (o + 1) * octave; b++) v += mean[b] ** 2; return v + 1e-6; }), all = low.reduce((p, q) => p + q);
    D.lows = low.map((v) => v / all);

    // Pitch over the last second, weighted by loudness: too slow for the
    // number of teeth to flicker.
    let sum = 0, weight = 1e-6;
    for (let k = last - 99; k <= last; k += 2) if (ok(k)) { const w = S.loud(k % FRAMES) ** 2; sum += w * S.peak[k % FRAMES]; weight += w; }
    D.teeth = 2 * Math.round(lerp(6, 30, sum / weight));

    // Slot i of the line is at u = i / SLOTS. In time, that is the newest
    // moment whose place in its third of a second is u; the oldest tenth
    // fades into the newest, so the line has no step where they meet.
    const back = (u) => frac(3 * t - u) / 3;
    const around = (get, size) => {
      const v = new Float32Array(size);
      for (let i = 0; i < size; i++) {
        const b = back(i / size), f = smooth(clamp((b * 3 - 0.9) / 0.1));
        v[i] = f ? lerp(get(t - b), get(t), f) : get(t - b);
      }
      return v;
    };
    const look = (v) => (u) => { const x = frac(u) * v.length, i = Math.floor(x); return lerp(v[i % v.length], v[(i + 1) % v.length], x - i); };
    const frame = (s) => Math.max(0, Math.floor(s / STEP));
    let env;
    if (time) env = around((s) => S.fineLoud(Math.floor(s / FINE)), SLOTS);
    else env = Float32Array.from({ length: SLOTS }, (_, i) => mean[Math.min(BINS - 1, Math.round((i / SLOTS) * BINS))]);
    D.env = look(env);
    const grain = env.map((v, i) => { let m = 0; for (let k = -6; k <= 6; k++) m += env[(i + k + SLOTS) % SLOTS]; return v - m / 13; });
    D.grain = look(grain);
    const bands = [];
    D.band = (q, u) => {
      const k = Math.round(clamp(q) * (BANDS - 1));
      if (!bands[k]) {
        let v;
        if (time) {
          const from = Math.floor((k * BINS) / BANDS), to = Math.floor(((k + 1) * BINS) / BANDS);
          v = around((s) => { const j = frame(s); if (!ok(j)) return 0; let m = 0; for (let b = from; b < to; b++) m += S.level(j, b); return m / (to - from); }, 40);
        } else {
          // The spectrum at one time in the span: the lines are its changes.
          const j = Math.max(0, last - Math.round((1 - q) * (frames - 1)));
          v = Float32Array.from({ length: 80 }, (_, i) => (ok(j) ? S.level(j, i * 2) : 0));
        }
        let m = 0; for (const x of v) m += x / v.length;
        bands[k] = look(v.map((x) => x - m));
      }
      return bands[k](u);
    };
    if (time) D.tone = look(around((s) => { const j = frame(s); return ok(j) ? S.loud(j % FRAMES) ** 1.5 * lerp(0.2, 1, S.peak[j % FRAMES]) : 0; }, 48));
    else {
      const v = new Float32Array(SLOTS);
      for (let k = last - frames + 1; k <= last; k++) if (ok(k)) {
        const j = k % FRAMES, h = S.loud(j) ** 1.5;
        for (let i = 0; i < SLOTS; i++) v[i] = Math.max(v[i], h * Math.exp(-(((i / SLOTS - S.peak[j]) / 0.04) ** 2)));
      }
      D.tone = look(v);
    }

    // How loud it is there, 0 to 1: 0 where the sound is only quiet.
    if (time) {
      const hear = (s) => {
        const x = Math.max(0, s / STEP - 0.5), k = Math.floor(x), h = ok(k) ? S.loud(k % FRAMES) : 0, l = ok(k + 1) ? lerp(h, S.loud((k + 1) % FRAMES), x - k) : h;
        return s < 0 ? 0 : smooth(clamp((l - 0.12) / 0.3));
      };
      D.loudAt = look(around(hear, 60)); D.loudNow = hear(t);
    }

    // Clicks: 8 dB or more over the 16 ms before, and the highest for 8 ms on
    // both sides.
    D.clicks = [];
    const end = Math.floor(t / FINE), first = Math.max(8, end - Math.round(span / FINE)), x = (i) => S.fineAt(i);
    for (let i = first; i <= end; i++) {
      const v = x(i), size = S.fineLoud(i); if (size < 0.2) continue;
      let least = v, top = true;
      for (let k = 1; k <= 8; k++) least = Math.min(least, x(i - k));
      for (let k = 1; k <= 4 && top; k++) top = v >= x(i + k) && v > x(i - k);
      if (!top || v - least < 8 || !S.has((i - 8) * FINE, (i + 4) * FINE)) continue;
      let fade = 0; while (fade < 30 && x(i + fade + 1) > v - 12) fade++;
      const j = frame(i * FINE) % FRAMES;
      // New at the front of the span and gone at its end, not all at once.
      const age = (t - i * FINE) / span, edge = smooth(clamp((1 - age) / 0.1));
      D.clicks.push({ at: time ? frac(3 * i * FINE) : S.peak[j], pitch: S.peak[j], wide: S.wide[j], size: edge * lerp(0.35, 1, size) * clamp((v - least) / 24, 0.35), fade: time ? 3 * fade * FINE : 0.4 * S.wide[j] });
    }
    D.clicks.sort((p, q) => q.size - p.size); D.clicks.length = Math.min(24, D.clicks.length);

    // Pitch curves: runs of [u, h, loudness, width, frame, pitch] while one
    // frequency over 800 Hz stands out and does not jump, the oldest first. The
    // bends are drawn 3.5 times as large as they are, since a third of an octave
    // is a clear one to the ear. A run loses its oldest point every frame once
    // it is longer than the span: count parts by the frame number, not from the
    // run's start, or they jump.
    D.contour = () => {
      const out = []; let run = [];
      const end = () => {
        if (run.length > 4) {
          const mid = run.reduce((a, p) => a + p[1], 0) / run.length;
          out.push(run.map(([k, p, e], i) => {
            const near = run.slice(Math.max(0, i - 1), i + 2), q = near.reduce((a, r) => a + r[1], 0) / near.length;
            return time ? [3 * k * STEP - Math.floor(3 * run[0][0] * STEP), clamp(0.2 + 0.5 * mid + 3.5 * (q - mid), 0.08, 1.15), e, S.wide[k % FRAMES], k, q] : [q, 0.15 + (0.9 * (k - last + frames)) / frames, e, S.wide[k % FRAMES], k, q];
          }));
        }
        run = [];
      };
      for (let k = last - frames + 1; k <= last; k++) {
        let e = 0, p = 0, sum = 0;
        const from = Math.round((BINS * Math.log(800 / LOW)) / Math.log(HIGH / LOW));
        if (ok(k)) for (let b = from; b < BINS; b++) { const x = S.level(k, b); sum += x; if (x > e) { e = x; p = b / BINS; } }
        const on = e > 0.4 && e - sum / (BINS - from) > 0.22;
        if (!on || (run.length && Math.abs(p - run[run.length - 1][1]) > 0.06)) end();
        if (on) run.push([k, p, e]);
      }
      end();
      return out;
    };

    // Drops: a peak in time in one of 20 frequency bands, 12% of the levels'
    // range or more over the 40 ms before. The newest frame has none, since
    // the one after it may not be measured yet.
    D.drops = () => {
      const out = [], GROUP = BINS / 20;
      const top = (k, g) => { let v = 0, at = g; if (ok(k)) for (let b = g; b < g + GROUP; b++) { const x = S.level(k, b); if (x > v) { v = x; at = b; } } return [v, at]; };
      for (let g = 0; g < BINS; g += GROUP) {
        const v = Array.from({ length: frames + 5 }, (_, i) => top(last - frames - 4 + i, g));
        for (let i = 5; i < frames + 4; i++) {
          const x = v[i][0], over = x - Math.min(v[i - 1][0], v[i - 2][0], v[i - 3][0], v[i - 4][0]);
          if (over < 0.12 || x < 0.2 || x <= v[i - 1][0] || x < v[i + 1][0]) continue;
          const k = last - frames - 4 + i, age = (t - k * STEP) / span, edge = smooth(clamp((1 - age) / 0.1));
          out.push({ at: time ? frac(3 * k * STEP) : v[i][1] / BINS, pitch: v[i][1] / BINS, size: edge * clamp((over - 0.05) / 0.4) });
        }
      }
      out.sort((p, q) => q.size - p.size); out.length = Math.min(90, out.length);
      return out;
    };

    // Throb: how well the loudness of the last 0.5 s repeats after 10 to 110 ms.
    const M = 250, e = new Float32Array(M); let avg = 0;
    for (let i = 0; i < M; i++) { e[i] = S.fineLoud(end - M + 1 + i); avg += e[i] / M; }
    let own = 1e-6; for (let i = 0; i < M; i++) { e[i] -= avg; own += e[i] * e[i]; }
    let best = 0, lag = 0, before = 1, falling = true;
    for (let l = 3; l <= 55; l++) {
      let c = 0; for (let i = l; i < M; i++) c += e[i] * e[i - l];
      c /= own * (1 - l / M);
      if (falling && c > before) falling = false;
      if (!falling && c > best + 0.08) { best = c; lag = l; }
      before = c;
    }
    const swing = clamp(Math.sqrt(own / M) / 0.18), depth = lag ? clamp((best - 0.2) / 0.5) * swing : 0;
    D.throb = { depth, humps: depth > 0.15 ? Math.max(3, Math.round(1 / (lag * FINE) / 3)) : 2 * Math.round(D.teeth / 3) };
    return D;
  }

  // The slow beat in the loudness of the last 2 s, 2 to 8 a second: one call or
  // syllable after another. -1 to 1 is where in the beat t is, against how
  // regular and how deep it is: 0 without a beat.
  const BEAT_N = 200, SOFT = 12;
  function slowBeat(S, t) {
    S.use(t);
    // Every 10 ms, over the 120 ms around it: a trill is one sound, not many beats.
    const x = t / STEP + SOFT / 2, last = Math.floor(x), f = x - last;
    const at = (k) => { let v = 0; for (let i = 0; i < 5; i++) v += S.fineLoud(5 * k + i) / 5; return v; };
    const raw = Float32Array.from({ length: BEAT_N + SOFT + 1 }, (_, i) => at(last - BEAT_N - SOFT + i)), e = new Float32Array(BEAT_N);
    for (let i = 0; i < BEAT_N; i++) for (let j = 0; j < SOFT; j++) e[i] += (lerp(raw[i + j], raw[i + j + 1], f) * (1 - Math.cos((TAU * (j + 0.5)) / SOFT))) / SOFT;
    let mean = 0, near = 0; for (let i = 0; i < BEAT_N; i++) { mean += e[i] / BEAT_N; if (i >= BEAT_N - 50) near += e[i] / 50; }
    const here = e[BEAT_N - 1] - near; let own = 1e-6;
    for (let i = 0; i < BEAT_N; i++) { e[i] -= mean; own += e[i] * e[i]; }
    // How far the autocorrelation comes up again after its lowest place, 120 to
    // 500 ms on: 2 for an even beat, 0.8 for sounds at uneven distances.
    let least = 1, again = 0;
    for (let l = 1; l <= 50; l++) {
      let c = 0; for (let i = l; i < BEAT_N; i++) c += e[i] * e[i - l];
      c /= own * (1 - l / BEAT_N); least = Math.min(least, c); if (l >= 12) again = Math.max(again, c - least);
    }
    // Beats faster than 9 a second: how fast the loudness turns. The autocorrelation
    // comes up again at two of them, too.
    let turn = 0; for (let i = 1; i < BEAT_N; i++) turn += (e[i] - e[i - 1]) ** 2;
    const size = Math.sqrt(own / BEAT_N), hz = Math.sqrt(turn / own) / (TAU * STEP);
    return smooth(clamp((again - 0.7) / 0.5)) * smooth(clamp((9.5 - hz) / 1.2)) * clamp((size - 0.03) / 0.09) * clamp(here / (1.5 * size), -1, 1);
  }

  window.oversampleLineSound = { LOW, HIGH, TAU, clamp, lerp, smooth, frac, sin, BINS, STEP, FRAMES, FINE, Sound, now, wave,
    orbit, detail, slowBeat };
})();
