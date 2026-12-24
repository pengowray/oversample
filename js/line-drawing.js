// The Line drawing box (src/components/pip/drawing.rs): moving line
// drawings of what BirdNET+ V3.0 hears. Made in research/latent-decode, where
// the README has what the regions are and why each has its shape.
//
// The box calls, each with its element:
//   oversampleLineDrawing.start(el, key, rate, first, late)
//                                                   another sound: forget the last one. `first`
//                                                   is the first piece there will be. A moment
//                                                   without a reading uses the last one of the
//                                                   `late` moments before it
//   oversampleLineDrawing.sound(el, piece, samples) 0.1 s of sound, the piece'th from the start
//   oversampleLineDrawing.readings(el, first, w)    VALUES numbers for each 1/3 s from `first` on
//                                                   (Table::details in oversample-ipc/src/
//                                                   moments.rs): NaN not read yet, all 0
//                                                   no sound
//   oversampleLineDrawing.layers(el, m, strokes, textures)
//                                                   what the model's earlier layers have of
//                                                   the 1/3 s number m: STROKE numbers for each
//                                                   stroke, and TEX for each half
//   oversampleLineDrawing.frame(el, t, style, off)  draw the moment t, in seconds, without
//                                                   the parts named in `off` (`shows`)
//   oversampleLineDrawing.picture(el, t, style, scale, off)
//                                                   the canvas with the moment t, for a video
//   oversampleLineDrawing.dispose(el)
// Every drawing is a function of t, so a moment looks the same however the
// play position came to it: nothing here may depend on what was drawn or
// measured before (e2e/line_drawing.spec.ts). It uses the sound from 8.7 s
// before t to 0.1 s after, and the readings from 13 moments before to 2 after.
//
// The region says which kind of line is drawn. Its details are never random:
//   the sound itself     clicks, loudness, pitch, partials, bands, throb (`detail`)
//   the two traits       how the moment differs from others of its region: the
//                        lean and spacing of the lines, and their hue
//   the movement         how far the reading has moved: older lines lie that far
//                        to the side, and the strands come apart while it moves
// One trip around in Rings and Scope is 1/3 s, so a click has its spike at its
// own time. Along a line of Traces it is frequency.
(function () {
  const TAU = Math.PI * 2;
  const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
  const lerp = (a, b, t) => a + (b - a) * t;
  const smooth = (t) => t * t * (3 - 2 * t);
  const frac = (x) => x - Math.floor(x);
  const sin = (u, n, ph = 0) => Math.sin(TAU * (n * u + ph));

  // A wave with `n` humps along the line, any number of them, joined at the ends.
  const lobes = (u, n, ph) => (u < 0.1 ? lerp(sin(1 + u, n, ph), sin(u, n, ph), smooth(u / 0.1)) : sin(u, n, ph));
  // Distance along the line from `at` to u, -0.5 to 0.5: past it is positive.
  const from = (u, at) => frac(u - at + 0.5) - 0.5;

  // width: line width; strands: lines drawn side by side; dots: 0 solid, 1 dotted;
  // wave: how much of the sound's own waveform shows; copies: copies around the middle in Scope.
  // f: the height at u along strand s. D is `detail`, and z the region's two traits, -1 to 1.
  // After them: how far out the moment is towards each of the marks' kinds of sound.
  const { MARKS, SHAPES } = window.oversampleLineMarks, PARTICLE = window.oversampleLineParticles;
  const N = 10, MOVES = N + 2 * N, FAR = MOVES + 2, VALUES = FAR + MARKS.length;
  const REGIONS = [
    { id: "insects", colour: "#b4e33d", width: 1.3, strands: 2, dots: 0, wave: 0.35, copies: 5,
      // Teeth, more of them the higher the pitch, as tall as the sound is loud
      // at that time: chirps are bunches of teeth. Trait 1 (dark to bright)
      // leans them, trait 2 sets the second strand's place between them.
      f: (u, s, D, z) => {
        const x = frac(D.teeth * u + s * (0.5 + 0.3 * z[1])), top = 0.5 + 0.42 * z[0];
        return (0.1 + 0.95 * D.env(u)) * (2 * (x < top ? x / top : (1 - x) / (1 - top)) - 1);
      } },
    { id: "music", colour: "#ad8bff", width: 1.5, strands: 5, dots: 0, wave: 0.5, copies: 3,
      // A strand for each of the strongest partials: twice the frequency has
      // twice the humps, and a stronger partial has higher ones.
      f: (u, s, D, z) => {
        const p = D.partials[s];
        return p ? 0.75 * p.level * lobes(u, p.humps, s * (0.2 + 0.1 * z[1]) + 0.15 * z[0]) : 0;
      } },
    { id: "rain", colour: "#63b4dc", width: 1.2, strands: 1, dots: 0, wave: 0.15, copies: 1,
      // A thin line with a dot around it for each drop (`dropPaths`).
      f: (u, s, D) => 0.4 * D.grain(u) },
    { id: "rumble", colour: "#4d79ff", width: 5.5, strands: 1, dots: 0, wave: 0.12, copies: 1,
      // One thick bend: 2 humps for 100 to 200 Hz, 3 for the octave above, 4
      // and 5 for the next ones, each as high as its octave is loud. The
      // traits turn them against each other.
      f: (u, s, D, z) => {
        let y = 0;
        for (let i = 0; i < 4; i++) y += D.lows[i] * sin(u, i + 2, (i % 2 ? -0.2 : 0.2) * z[0] + 0.12 * i * z[1]);
        return (0.45 + 0.65 * D.loud) * y;
      } },
    { id: "clicks", colour: "#ffd23a", width: 1.6, strands: 1, dots: 0, wave: 0.25, copies: 2,
      // A spike for each click: louder and more sudden is taller, lower is
      // blunter, and the line falls behind it as slowly as the click fades. A
      // click of many frequencies also points inwards. Between them the line
      // is as rough as the sound.
      f: (u, s, D, z) => {
        let y = -0.12 - 0.06 * z[0] + 0.5 * D.grain(u);
        for (const c of D.clicks) {
          const d = from(u, c.at), w = lerp(0.026, 0.008, c.pitch);
          y += c.size * (1.5 * Math.max(0, 1 - Math.abs(d) / w) - 0.8 * c.wide * Math.max(0, 1 - Math.abs(d + 2 * w) / w));
          if (d > 0 && d < 0.5) y += 0.5 * c.size * Math.exp((-3 * d) / (w + c.fade)) * smooth(clamp((0.5 - d) / 0.1));
        }
        return y;
      } },
    { id: "motors", colour: "#ff6a45", width: 2.4, strands: 3, dots: 0, wave: 0.3, copies: 4,
      // A cog with a tooth for each throb, as deep as the throb. A steady
      // whine has shallow teeth, more of them the higher it is. The cog turns
      // as the reading moves.
      f: (u, s, D, z) => (0.16 + 0.42 * D.throb.depth) * clamp((2 + 2.5 * D.throb.depth) * sin(u, D.throb.humps, 0.4 * D.spot[0] + s * 0.05), -1, 1) - s * (0.15 + 0.05 * z[0]) },
    { id: "dawn", colour: "#3fd3a4", width: 1.6, strands: 4, dots: 0, wave: 0.4, copies: 2,
      // Ribbons, each following one band of the birds' range, so birds at
      // different pitches move different ribbons. In this region the traits
      // change within a recording, so they make the ribbons drift.
      f: (u, s, D, z) => 2.2 * D.band(0.4 + s * 0.18, u) + (0.26 + 0.1 * z[1]) * sin(u, 3 + s, 0.25 * z[0] * (s % 2 ? 1 : -1) + s * 0.3) },
    { id: "calls", colour: "#fff4dc", width: 3, strands: 1, dots: 0, wave: 0.7, copies: 1,
      // The call's own pitch curve: higher is further out, and where there is
      // no call the line is at rest. Trait 2 (clean to noisy) roughens it. The
      // whole figure is drawn twice, as in double vision: the larger this
      // region's share, the further apart. Trait 1 (close to far) tilts the pair.
      f: (u, s, D, z) => 1.5 * D.tone(u) - 0.1 + (0.25 + 0.2 * z[1]) * D.grain(u) },
    { id: "crowd", colour: "#ff86bd", width: 1.2, strands: 7, dots: 0, wave: 0.35, copies: 3,
      // A tangle: each line follows one band of the voices, every second one
      // the other way round so that they cross. Trait 2 (separate voices to a
      // steady murmur) draws them together.
      f: (u, s, D, z) => (2.6 - 0.7 * z[1]) * (s % 2 ? 1 : -1) * D.band(0.15 + s * 0.11, u) + (s - 3) * (0.07 - 0.03 * z[1]) },
    { id: "quiet", colour: "#8b909e", width: 1, strands: 1, dots: 0, wave: 0.12, copies: 1,
      // A thin line with a small bump where something is heard.
      f: (u, s, D) => 0.35 * D.tone(u) + 0.12 * D.grain(u) },
  ];

  const [RAIN, CALLS] = ["rain", "calls"].map((id) => REGIONS.findIndex((r) => r.id === id));

  // Colour mixing in OKLab, so mixes stay as bright as their parts.
  const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const gam = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);
  const toLab = (hex) => {
    const [r, g, b] = [1, 3, 5].map((i) => lin(parseInt(hex.slice(i, i + 2), 16) / 255));
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  };
  const toRgb = ([L, a, b]) => {
    const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3, m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3, s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
    return [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s]
      .map((c) => Math.round(255 * clamp(gam(clamp(c)))));
  };
  const mix = (labs, w) => toRgb([0, 1, 2].map((i) => labs.reduce((v, l, k) => v + l[i] * w[k], 0)));
  for (const r of REGIONS) r.lab = toLab(r.colour);

  // A region's colour, turned up to 11 degrees by its first trait: motors stay
  // apart from people talking.
  const turned = ([L, a, b], z) => { const q = 0.2 * z, c = Math.cos(q), d = Math.sin(q); return [L, a * c - b * d, a * d + b * c]; };

  // The two marks that stand out most, as [index, how strongly]. A value is 0
  // for the 97% of all moments that are nearest the middle on that direction and
  // 1 at the 99.5th percentile, so the values of different marks compare how
  // uncommon the moment is. The second one goes as the third catches up, so
  // nothing jumps when they change places.
  function standouts(v) {
    const all = MARKS.map((_, i) => [i, v[FAR + i] || 0]).filter((m) => m[1] > 0).sort((a, b) => b[1] - a[1]), next = (k) => (all[k] ? all[k][1] : 0);
    return all.slice(0, 2).map(([i, x]) => [i, smooth(clamp(x)) * clamp((x - next(2)) / 0.12)]).filter((m) => m[1] > 0.02);
  }

  // The style of the line for the VALUES of a moment.
  function fromReading(v) {
    const w = v.slice(0, N);
    let c = w.map((x) => x ** 1.6);
    const sum = c.reduce((a, b) => a + b, 0) || 1;
    c = c.map((x) => x / sum);
    const traits = REGIONS.map((_, i) => [0, 1].map((k) => clamp(v[N + 2 * i + k] / 2, -1, 1)));
    const avg = (k) => REGIONS.reduce((x, r, i) => x + r[k] * c[i], 0);
    const on = REGIONS.map((r, i) => [r.f, w[i], traits[i]]).filter((x) => x[1] > 0.03);
    const strands = Math.max(1, Math.round(avg("strands"))), middle = (strands - 1) / 2;
    const apart = clamp((w[CALLS] - 0.05) / 0.9), tilt = 0.5 * traits[CALLS][0];
    const lab = [0, 1, 2].map((i) => REGIONS.reduce((x, r, k) => x + turned(r.lab, traits[k][0])[i] * c[k], 0));
    return { rgb: toRgb(lab), width: avg("width"), strands, dots: avg("dots"), wave: avg("wave"), copies: Math.max(1, Math.round(avg("copies"))),
      // Half of the way between the two figures, against the radius.
      split: [0.5 * apart * Math.cos(tilt), 0.5 * apart * Math.sin(tilt)],
      rain: { much: smooth(clamp((w[RAIN] - 0.05) / 0.5)), spread: 0.55 + 0.25 * traits[RAIN][0], rgb: toRgb(turned(REGIONS[RAIN].lab, traits[RAIN][0])) },
      marks: standouts(v), light: toRgb([lerp(lab[0], 1, 0.6), 0.55 * lab[1], 0.55 * lab[2]]),
      // The strands come apart while the reading moves.
      f: (u, s, D) => { let y = 0.16 * D.stir * (s - middle); for (const [f, x, z] of on) y += x * f(u, s, D, z); return y; } };
  }

  // ---- the sound --------------------------------------------------------
  // The last KEEP_S seconds, by time from the sound's start. For every 10 ms
  // the loudness, the loudest frequency, and a spectrum of BINS values from
  // LOW to HIGH Hz (BirdNET hears up to 15 kHz), spaced by octaves.
  const FFT = 1024, STEP = 0.01, BINS = 160, LOW = 100, HIGH = 15000, KEEP_S = 16, PIECE_S = 0.1;
  const FRAMES = KEEP_S / STEP, PIECES = KEEP_S / PIECE_S;
  // Loudness every 2 ms, for single clicks: of the change from sample to
  // sample, so that a hum does not hide them.
  const FINE = 0.002, FINES = KEEP_S / FINE, FINE_IN_PIECE = PIECE_S / FINE;
  const cos = new Float32Array(FFT / 2), sine = new Float32Array(FFT / 2), hann = new Float32Array(FFT);
  for (let i = 0; i < FFT / 2; i++) { cos[i] = Math.cos((2 * Math.PI * i) / FFT); sine[i] = -Math.sin((2 * Math.PI * i) / FFT); }
  for (let i = 0; i < FFT; i++) hann[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / FFT);
  const rev = Uint16Array.from({ length: FFT }, (_, i) => { let r = 0; for (let b = 1; b < FFT; b <<= 1) { r = (r << 1) | (i & 1); i >>= 1; } return r; });
  const re = new Float32Array(FFT), im = new Float32Array(FFT);
  function power(S, at, out) {
    for (let i = 0; i < FFT; i++) { re[rev[i]] = S.at(at + i) * hann[i]; im[i] = 0; }
    for (let n = 2; n <= FFT; n <<= 1) {
      const h = n >> 1, st = FFT / n;
      for (let i = 0; i < FFT; i += n) for (let j = 0, k = 0; j < h; j++, k += st) {
        const a = i + j, b = a + h, xr = re[b] * cos[k] - im[b] * sine[k], xi = re[b] * sine[k] + im[b] * cos[k];
        re[b] = re[a] - xr; im[b] = im[a] - xi; re[a] += xr; im[a] += xi;
      }
    }
    for (let i = 0; i < FFT / 2; i++) out[i] = re[i] * re[i] + im[i] * im[i];
  }

  const pct = (a, p) => a.sort()[Math.floor(p * (a.length - 1))];
  const pos = (f) => clamp(Math.log(f / LOW) / Math.log(HIGH / LOW));

  // Loudness and spectrum at a time are shown against the levels of the SCALE_S
  // before it, so a quiet recording moves as much as a loud one. The levels
  // are worked out every GRID_S.
  const SCALE_S = 5, GRID_S = 0.25;

  class Sound {
    constructor(rate, first) {
      this.rate = rate;
      // The first time that can be measured: a frame needs sound on both sides.
      this.start = first ? first * PIECE_S + FFT / 2 / rate : 0;
      this.x = new Float32Array(Math.round(KEEP_S * rate));
      this.have = new Int32Array(PIECES).fill(-1);
      this.done = new Int32Array(FRAMES).fill(-1);
      this.db = new Float32Array(FRAMES);
      this.peak = new Float32Array(FRAMES); // the loudest frequency
      this.wide = new Float32Array(FRAMES); // share of the spectrum within 15 dB of it
      this.fine = new Float32Array(FINES).fill(-120);
      this.spec = new Float32Array(FRAMES * BINS);
      this.edge = Array.from({ length: BINS + 1 }, (_, i) => (LOW * (HIGH / LOW) ** (i / BINS) * FFT) / rate);
      this.P = new Float32Array(FFT / 2);
      this.kept = new Map(); // levels, by GRID_S
      this.part = new Map(); // the same with sound missing, until more comes
      this.rounds = new Map(); // `roundAt`, by frame
      this.to = Infinity; // `at` gives no sound from here on
      this.scale = null; // the levels in use: see `use`
    }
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
      return [Math.ceil(Math.max(this.start, t0 - SCALE_S - 2 * GRID_S - 0.1) / STEP), Math.floor(Math.max(t1, this.start + 1) / STEP) + 1];
    }
    // Measures the frames that a picture at `t` uses, the newest first and at
    // most 150 a call: a seek needs about 860, 40 ms of work.
    measure(t) {
      let left = 150;
      this.part.clear(); this.to = Infinity;
      const half = FFT / 2 / this.rate, [first, last] = this.span(t - 3, t);
      for (let k = last; k >= first && left; k--) {
        const j = k % FRAMES;
        if (this.done[j] === k) continue;
        const mid = (k + 0.5) * STEP;
        if (!this.has(mid - half, mid + half)) continue;
        left--;
        const P = this.P; power(this, Math.round(mid * this.rate) - FFT / 2, P);
        let sum = 1e-12, top = 0, ti = 3;
        const high = Math.min(FFT / 2, Math.ceil(this.edge[BINS]));
        for (let i = 3; i < high; i++) { sum += P[i]; if (P[i] > top) { top = P[i]; ti = i; } }
        this.db[j] = 10 * Math.log10(sum);
        for (let b = 0; b < BINS; b++) {
          const a = Math.min(FFT / 2 - 1, Math.floor(this.edge[b])), z = Math.min(FFT / 2, Math.max(a + 1, Math.ceil(this.edge[b + 1])));
          let v = 0; for (let i = a; i < z; i++) v = Math.max(v, P[i]);
          this.spec[j * BINS + b] = 10 * Math.log10(v + 1e-9);
        }
        let near = 0; const line = 10 * Math.log10(top + 1e-9) - 15;
        for (let b = 0; b < BINS; b++) if (this.spec[j * BINS + b] > line) near++;
        this.wide[j] = near / BINS; this.peak[j] = pos((ti * this.rate) / FFT);
        this.done[j] = k;
      }
      return left > 0;
    }
    // All that pictures at t0 to t1 use is there and measured.
    whole(t0, t1 = t0) {
      const [first, last] = this.span(t0, t1);
      if (!this.has(first * STEP, last * STEP + 0.07)) return false;
      for (let k = first; k <= last; k++) if (this.done[k % FRAMES] !== k) return false;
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
        if (k % 4 === 0) for (let b = k % 7; b < BINS; b += 7) sp.push(this.spec[j * BINS + b]);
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
    // How well the sound of frame k repeats (js/line-particles.js), kept once all of
    // that sound is there.
    roundAt(k) {
      const old = this.rounds.get(k); if (old !== undefined) return old;
      const mid = (k + 0.5) * STEP, from = Math.round(mid * this.rate) - PARTICLE.WINDOW / 2, half = PARTICLE.WINDOW / 2 / this.rate;
      const x = PARTICLE.roundness((i) => this.at(from + i), this.rate);
      if (this.has(mid - half, mid + half)) { this.rounds.set(k, x); if (this.rounds.size > 300) this.rounds.delete(this.rounds.keys().next().value); }
      return x;
    }
    measured(t) { const k = Math.max(0, Math.floor(t / STEP)); return this.done[k % FRAMES] === k; }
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
    const hz = LOW * (HIGH / LOW) ** now(s, t).pitch, len = Math.max(48, Math.min(6000, ((4 * Math.sqrt(hz / 100)) / hz) * s.rate));
    let i0 = Math.round(t * s.rate);
    for (let i = 0; i < s.rate / Math.max(hz, 80); i++) if (s.at(i0 + i) <= 0 && s.at(i0 + i + 1) > 0) { i0 += i; break; }
    let top = 1e-4; for (let i = 0; i < len; i += 2) top = Math.max(top, Math.abs(s.at(i0 + i)));
    const get = (v) => { const k = i0 + v * len, i = Math.floor(k); return lerp(s.at(i), s.at(i + 1), k - i) / top; };
    return (u) => (u < u0 ? lerp(get(1 + u), get(u), u / u0) : get(u));
  }
  // x against x a quarter wave later, for about 5 waves: a pure tone is a circle, a
  // call that slides in pitch is a spiral, noise is a loose knot. Only the sound around
  // the loudest frequency is used, or the figure fills in.
  function orbit(s, t, points) {
    const per = s.rate / (LOW * (HIGH / LOW) ** now(s, t).pitch), len = Math.min(5.2 * per, 0.03 * s.rate);
    const n = Math.ceil(len + per / 4) + 4, i0 = Math.round(t * s.rate - len / 2) - 1, near = Math.max(0, Math.round(per / 10)), far = Math.max(2, Math.round(per * 1.5)), y = new Float32Array(n);
    const mean = (i, h) => { let v = 0; const st = Math.max(1, Math.floor(h / 12)); let c = 0; for (let k = -h; k <= h; k += st) { v += s.at(i + k); c++; } return v / c; };
    for (let i = 0; i < n; i++) y[i] = mean(i0 + i, near) - mean(i0 + i, far);
    // Curved steps between samples, since a high sound has only a few samples a wave.
    const get = (k) => { const i = Math.floor(k), f = k - i, p = y[Math.max(0, i - 1)], a = y[i], b = y[Math.min(n - 1, i + 1)], q = y[Math.min(n - 1, i + 2)]; return a + 0.5 * f * (b - p + f * (2 * p - 5 * a + 4 * b - q + f * (3 * (a - b) + q - p))); };
    const out = new Float32Array(points * 2); let top = 1e-6;
    for (let i = 0; i < points; i++) { const k = (i / points) * len; out[2 * i] = get(k); out[2 * i + 1] = get(k + per / 4); top = Math.max(top, Math.hypot(out[2 * i], out[2 * i + 1])); }
    for (let i = 0; i < out.length; i++) out[i] /= top;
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
        const from = Math.round(BINS * pos(800));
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

  // ---- the model's earlier layers -----------------------------------------
  // For each moment: its strokes, 5 numbers each (time from its start and place on the
  // frequency axis of both ends, how sure), a click being one that takes no time;
  // and for both halves of the moment how much of each texture is in each of
  // TEX_BANDS bands of the axis (oversample-ipc/src/layers.rs).
  const TEX_BANDS = 12, TEX = TEX_BANDS * 4, [STACK, PULSES, NOISE, START] = [0, 1, 2, 3], STROKE = 5;
  const halfOf = (v, i) => { const l = v.layers.get(i >> 1); return l && l.tex.subarray((i & 1) * TEX, ((i & 1) + 1) * TEX); };
  // The textures at t, as a function of the kind and the place on the axis, 0 to 1.
  // `texturesDrawn` is what the drawings have of them.
  const texturesDrawn = (v, t) => (shows(v, 'textures') ? texturesAt(v, t) : () => 0);
  function texturesAt(v, t) {
    const k = t * 6 - 0.5, i = Math.floor(k), a = halfOf(v, i), b = halfOf(v, i + 1), one = a && b ? null : a || b;
    if (!a && !b) return () => 0;
    return (kind, q) => {
      const x = clamp(q * TEX_BANDS - 0.5, 0, TEX_BANDS - 1), j = Math.floor(x), n = kind * TEX_BANDS + j, m = Math.min(n + 1, kind * TEX_BANDS + TEX_BANDS - 1);
      const get = (h) => lerp(h[n], h[m], x - j);
      return one ? get(one) : lerp(get(a), get(b), k - i);
    };
  }
  // The strokes whose middle is after t0 and up to t1, oldest first. `next` is the
  // stroke that goes on from this one: the nearest that starts where it ends.
  // Where two windows meet, both can have a column at about the same time (the
  // columns of one window are 42 ms apart): the second one's strokes that are on
  // the first one's are left out.
  function strokesIn(v, t0, t1) {
    const out = [], S = v.sound;
    for (let m = Math.floor(t0 * 3) - 1; m <= t1 * 3; m++) {
      const l = v.layers.get(m); if (!l) continue; const before = out.length;
      for (let i = 0; i < l.strokes.length; i += STROKE) {
        const [from, p, to, q, sure] = l.strokes.subarray(i, i + STROKE), a = m / 3 + from, b = m / 3 + to, mid = (a + b) / 2, k = Math.floor(mid / STEP);
        if (mid <= t0 || mid > t1) continue;
        const click = b - a < 1e-4, rise = click ? 0 : (q - p) / (b - a), low = Math.min(p, q), high = Math.max(p, q);
        if (mid < m / 3 + 0.06 && out.some((o, n) => n < before && o.click === click && mid - o.mid < 0.03 && low < Math.max(o.p, o.q) + 0.03 && high > Math.min(o.p, o.q) - 0.03)) continue;
        out.push({ a, p, b, q, sure, mid, at: (p + q) / 2, rise, click, level: S.done[((k % FRAMES) + FRAMES) % FRAMES] === k ? S.level(k, Math.round(clamp((p + q) / 2) * (BINS - 1))) : 0 });
      }
    }
    out.sort((x, y) => x.mid - y.mid || x.at - y.at);
    out.forEach((x, i) => {
      if (x.click) return;
      let best = 0.045;
      for (let j = i + 1; j < out.length && out[j].mid < x.mid + 0.1; j++) {
        const y = out[j], gap = y.mid - x.mid; if (y.click || y.after || gap < 0.02) continue;
        const off = Math.abs(y.at - x.at - ((x.rise + y.rise) / 2) * gap) + 0.2 * (gap - 0.04);
        if (off < best) { best = off; x.next = y; }
      }
      if (x.next) x.next.after = true;
    });
    return out;
  }
  // `xy` places a time and a frequency, `look` gives a stroke's colour and width.
  // Joined strokes are one curve with the slope of each at its middle.
  function drawStrokes(g, list, xy, look) {
    g.setLineDash([]); g.lineCap = 'round';
    for (const s of list) {
      const { colour, width } = look(s), n = s.next, line = (t, p) => g.lineTo(...xy(t, p, s));
      g.strokeStyle = colour; g.lineWidth = width; g.beginPath();
      if (s.click) { g.moveTo(...xy(s.a, s.p, s)); line(s.b, s.q); g.stroke(); continue; }
      g.moveTo(...xy(s.after ? s.mid : s.a, s.after ? s.at : s.p, s)); line(s.mid, s.at);
      if (n) { const d = (n.mid - s.mid) / 3; g.bezierCurveTo(...xy(s.mid + d, s.at + s.rise * d, s), ...xy(n.mid - d, n.at - n.rise * d, n), ...xy(n.mid, n.at, n)); }
      else line(s.b, s.q);
      g.stroke();
    }
    g.lineCap = 'butt';
  }
  // By direction. Under an octave in a second is level.
  const STROKES = { up: [255, 179, 71], down: [92, 200, 255], level: [236, 236, 240], click: [255, 107, 139] };
  const strokeKind = (s) => (s.click ? 'click' : s.rise > 0.14 ? 'up' : s.rise < -0.14 ? 'down' : 'level');
  // Mixed with the ground, not see-through: joined strokes lie over each other.
  const onGround = (rgb, a) => css(rgb.map((c) => lerp(16, c, clamp(a))), 1);

  // The parts of the drawings that the box's Show menu turns off (`LinePart` in
  // src/pip/mod.rs), by its names for them.
  const shows = (v, part) => !v.off.has(part);

  // ---- the readings -----------------------------------------------------
  // Not read yet, or no sound: a plain grey line.
  const PLAIN = { rgb: [139, 144, 158], width: 1.2, strands: 1, dots: 0, wave: 0.5, copies: 1, split: [0, 0], rain: { much: 0 }, marks: [], light: [139, 144, 158], f: () => 0 };

  // The style at t, without the parts that are off.
  function styleAt(v, t) {
    const st = readingAt(v, t); if (!st || !v.off.size) return st;
    return { ...st, marks: shows(v, 'shapes') ? st.marks : [], split: shows(v, 'double') ? st.split : [0, 0], rain: shows(v, 'rain') ? st.rain : PLAIN.rain };
  }
  // Between the readings at the middles of the two nearest
  // moments. `null` when neither is there, nor one of the `late` moments
  // before them.
  function readingAt(v, t) {
    const k = t * 3 - 0.5, i = Math.floor(k), a = v.shares.get(i), b = v.shares.get(i + 1);
    if (a && b) {
      const f = smooth(k - i), p = heard(a), q = heard(b);
      if (p && q) return fromReading(a.map((x, j) => lerp(x, b[j], f)));
      return p || q ? fading(fromReading(p ? a : b), p ? 1 - f : f) : PLAIN;
    }
    let w = a || b;
    for (let m = i - 1; !w && m > i - v.late; m--) w = v.shares.get(m);
    return w && (heard(w) ? fromReading(w) : PLAIN);
  }
  // Between the plain line of no sound and a style: `much` 1 is the style.
  const fading = (st, much) => ({
    ...st,
    rgb: st.rgb.map((c, i) => Math.round(lerp(PLAIN.rgb[i], c, much))),
    width: lerp(PLAIN.width, st.width, much),
    wave: lerp(PLAIN.wave, st.wave, much),
    split: st.split.map((x) => x * much),
    rain: { ...st.rain, much: st.rain.much * much },
    marks: st.marks.map(([i, x]) => [i, x * much]),
    f: (u, s, D) => much * st.f(u, s, D),
  });
  const heard = (v) => v[0] + v[1] + v[2] + v[3] + v[4] + v[5] + v[6] + v[7] + v[8] + v[9] > 0;

  // Where the reading is on the two directions of movement at t, averaged
  // over about a second. `null` when none is in.
  function spotAt(v, t) {
    const k = t * 3 - 0.5; let x = 0, y = 0, n = 0;
    for (let i = Math.ceil(k - 2); i < k + 2; i++) {
      const r = v.shares.get(i); if (!r || !heard(r)) continue;
      const w = 1 - Math.abs(k - i) / 2; x += w * r[MOVES]; y += w * r[MOVES + 1]; n += w;
    }
    return n > 0 ? [x / n, y / n] : null;
  }
  // How far the reading had moved from its place at t0 to its place at t, up to 1.
  function moved(v, t0, t) {
    const a = spotAt(v, t0), b = spotAt(v, t); if (!a || !b) return [0, 0];
    const x = a[0] - b[0], y = a[1] - b[1], far = Math.hypot(x, y) + 1.5;
    return [x / far, y / far];
  }
  // `detail` with the movement at t: `stir` is 0 while the reading holds still.
  // Its 2/3 s end 1/6 s after t: later than that would need a reading that the
  // app has not sent.
  function details(v, t, along) {
    const D = detail(v.sound, t, along);
    D.spot = spotAt(v, t) || [0, 0];
    D.stir = clamp(Math.hypot(...moved(v, t - 1 / 2, t + 1 / 6)) * 1.4);
    return D;
  }

  // ---- the drawings -----------------------------------------------------
  // `z` is the box's size against the 420 px the line widths were chosen at.
  const css = (rgb, a) => `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${a})`;
  const dash = (g, st, k) => { g.setLineDash(st.dots > 0.25 ? [lerp(14, 0.4, st.dots) * k, lerp(3, 5.5, st.dots) * k] : []); g.lineCap = st.dots > 0.25 ? 'round' : 'butt'; };
  // The style of a moment in the past, once its sound is measured.
  const past = (v, t) => (v.sound.measured(t) && v.sound.has(t - 0.35, t) ? styleAt(v, t) : null);
  // Its picture is kept once all of the sound it uses is there. A reading that
  // it uses and that comes later drops it (`readings`).
  const keep = (v, key, t, c) => { if (v.sound.whole(t)) { c.t = t; v.kept.set(key, c); } };

  // Calls `one` with where to draw the figure and how strongly: once in the
  // middle, or twice and fainter, `x`, `y` to either side of it.
  const twice = ([x, y], one) => { if (Math.hypot(x, y) < 0.01) one(0, 0, 1); else for (const k of [-1, 1]) one(k * x, k * y, lerp(1, 0.75, clamp(8 * Math.hypot(x, y)))); };

  // ---- particles --------------------------------------------------------
  // Small shapes that come off the strokes, each from a peak of the spectrum in
  // one frame of a stroke. js/line-particles.js has the shapes. They go with the
  // line that they came from and fade LASTS after their frequency stops sounding:
  // they support the drawing's own movement.
  //   kind, way     the stroke: rising, falling, level or click
  //   speed         how suddenly the sound comes up at that frequency
  //   aside         how far the peak is from the stroke: a clean note has a thin
  //                 trail, a noisy one a wide cloud
  const LASTS = 0.5, OLDEST = 1.4, GROUP_S = 0.1;
  // The particles that start in the 0.1 s number c, up to t. Everything about them
  // is measured against the levels of their own time, so it does not depend on t.
  function born(v, c, t) {
    const S = v.sound, end = (c + 1) * GROUP_S - 0.001, old = v.kept.get(`p${c}`); if (old) return old.list;
    const list = [], first = Math.round((c * GROUP_S) / STEP), last = Math.min(first + GROUP_S / STEP - 1, Math.floor(t / STEP)), at = new Map();
    const ok = (k) => k >= 0 && S.done[k % FRAMES] === k, db = (k, b) => S.spec[(k % FRAMES) * BINS + b];
    // In digital silence the drawing is a plain line.
    const silent = (k) => { const r = v.shares.get(Math.floor(3 * k * STEP)); return r && !heard(r); };
    // What all particles of frame k have.
    const frameAt = (k) => {
      let f = at.get(k); if (f) return f;
      const fine = Math.round((k * STEP) / FINE) - PARTICLE.BEAT + 1;
      let partials = 0; for (let b = 2; b < BINS - 2; b++) if (S.level(k, b) > 0.4 && db(k, b) >= db(k, b - 1) && db(k, b) > db(k, b + 1) && S.level(k, b) > Math.min(S.level(k, b - 2), S.level(k, b + 2)) + 0.04) partials++;
      const beat = PARTICLE.beat((i) => S.fineLoud(fine + i));
      f = { T: texturesAt(v, k * STEP), round: S.roundAt(k), beat, loud: S.loud(k % FRAMES), wide: S.wide[k % FRAMES],
        partials: clamp(Math.round(partials / 3), 2, 3), bars: beat.depth > 0.1 ? clamp(Math.round(beat.hz / 12), 2, 5) : 3 };
      at.set(k, f); return f;
    };
    for (const s of strokesIn(v, c * GROUP_S - 0.4, (c + 1) * GROUP_S + 0.05)) {
      const k0 = Math.ceil(s.a / STEP), k1 = Math.max(k0, Math.floor(s.b / STEP));
      for (let k = k0; k <= Math.min(k1, last); k += s.click ? 1 : 3) {
        if (k < first || !ok(k) || silent(k)) continue;
        S.use(k * STEP);
        const on = s.click ? s.at : lerp(s.p, s.q, clamp((k * STEP - s.a) / (s.b - s.a))), mid = Math.round(on * BINS), reach = s.click ? Math.abs(s.q - s.p) / 2 * BINS : 20, tops = [];
        for (let b = Math.max(1, Math.ceil(mid - reach)); b <= Math.min(BINS - 2, mid + reach); b++) if (S.level(k, b) > (s.click ? 0.2 : 0.33) && db(k, b) >= db(k, b - 1) && db(k, b) > db(k, b + 1)) tops.push(b);
        // The 3 loudest, so that a dense sound has no more than a clear one. A click has all.
        tops.sort((a, b) => db(k, b) - db(k, a) || a - b); if (!s.click) tops.length = Math.min(3, tops.length);
        for (const [rank, b] of tops.entries()) {
          const q = b / BINS, { T, ...f } = frameAt(k), level = S.level(k, b);
          list.push({ ...f, k, b, rank, born: k * STEP, at: q, off: q - on, level, click: s.click, kind: strokeKind(s), way: s.click ? 0 : Math.sign(s.rise) * Math.sqrt(clamp(Math.abs(s.rise) / 1.5)),
            sudden: ok(k - 3) ? clamp(2.5 * (level - S.level(k - 3, b))) : 0, shape: PARTICLE.shapeOf({ stack: T(STACK, q), pulses: T(PULSES, q), noise: T(NOISE, q), start: T(START, q) }, f.round, s.click) });
        }
      }
    }
    S.use(t);
    if (t >= end) keep(v, `p${c}`, end, { list });
    return list;
  }
  // Those there are at t, with their `age` and how much of each is left (`fade`).
  function particlesAt(v, t, lasts = LASTS) {
    // `both` asks twice for one picture.
    const same = v.there; if (same && same.t === t && same.lasts === lasts && same.picture === v.picture) return same.out;
    const S = v.sound, now = Math.floor(t / STEP), out = [];
    for (let c = Math.max(0, Math.floor((t - OLDEST) / GROUP_S)); c * GROUP_S <= t; c++) for (const m of born(v, c, t)) {
      const age = t - m.born; if (age < 0) continue;
      // How long its frequency goes on sounding, no more than 12 dB weaker.
      const db = (k) => { const j = (k % FRAMES) * BINS + m.b; return S.done[k % FRAMES] === k ? Math.max(S.spec[j - 1], S.spec[j], S.spec[j + 1]) : -Infinity; };
      let held = 0; for (let k = m.k + 2, least = db(m.k) - 12; k <= now && k < m.k + 60 && db(k) > least; k += 2) held += 2 * STEP;
      const fade = clamp(1 - (age - held) / lasts) ** 0.8 * clamp((OLDEST - age) * 5);
      if (fade > 0) out.push({ ...m, age, fade });
    }
    v.there = { t, lasts, picture: v.picture, out };
    return out;
  }
  // How far one has gone: fast at first, then slowly on.
  const gone = (age, tau) => 1 - Math.exp(-age / tau) + 0.3 * age;
  // `place` gives the x and y of one at an age. The tail goes back to where it was
  // TAIL_S before, so that a still picture shows which way it goes.
  const TAIL_S = 0.09, CROWD = 80;
  function drawParticles(g, v, list, place, z, big, strong) {
    if (!shows(v, 'particles')) return;
    const sets = new Map();
    // A small box has only the loudest of each 10 ms, large enough for their shapes
    // to be seen.
    if (z < 0.7) list = list.filter((m) => m.rank < (m.click ? 3 : 1));
    z = Math.max(z, 0.8);
    for (const m of list) {
      const a = Math.ceil(5 * clamp(m.fade * (0.35 + 0.65 * m.level))) / 5, fill = PARTICLE.FILLED.has(m.shape), key = `${m.kind}|${a}|${fill}`;
      if (!sets.has(key)) sets.set(key, { colour: STROKES[m.kind], a, fill, shapes: new Path2D(), tails: new Path2D() });
      const set = sets.get(key), r = z * big * (1.3 + 3.2 * m.level * m.level) * lerp(1.45, 0.8, m.at);
      const [x, y] = place(m, m.age), [x0, y0] = place(m, Math.max(0, m.age - TAIL_S)), dx = x - x0, dy = y - y0, d = Math.hypot(dx, dy) || 1;
      // The shiver is across the way it goes.
      const shake = (1.6 * r * m.beat.depth * Math.sin((TAU * m.beat.hz * m.age) / 6)) / d, sx = -dy * shake, sy = dx * shake;
      PARTICLE.SHAPES[m.shape](set.shapes, x + sx, y + sy, r, m);
      if (d > 1.6 * r) { const f = 1 - (1.5 * r) / d; set.tails.moveTo(x0 + sx, y0 + sy); set.tails.lineTo(x0 + sx + dx * f, y0 + sy + dy * f); }
    }
    // Many at a time are each fainter.
    strong *= clamp(Math.sqrt(CROWD / Math.max(1, list.length)), 0.5, 1);
    g.save(); g.setLineDash([]); g.lineCap = 'round';
    for (const { colour, a, fill, shapes, tails } of sets.values()) {
      g.strokeStyle = css(colour, 0.4 * a * strong); g.lineWidth = 0.9 * z * big; g.stroke(tails);
      g.fillStyle = g.strokeStyle = css(colour, a * strong); g.lineWidth = 1.15 * z * Math.min(1, big);
      if (fill) g.fill(shapes); else g.stroke(shapes);
    }
    g.restore();
  }
  // Where Rings and Traces are both drawn, each has its own particles: the ring,
  // whose angle is the time, those of a time (clicks, starts, pulses), and the
  // traces, along the frequencies, those of a pitch or a width (tones, harmonics,
  // noise and the rest).
  const ofATime = (m) => m.click || m.shape === 'start' || m.shape === 'pulses';

  // The dots of the drops, in three sizes. `place` gives a drop's x and y. A
  // dot is a line of no length with round ends, so it has its size in px.
  function dropPaths(st, D, place) {
    const out = [new Path2D(), new Path2D(), new Path2D()];
    if (st.rain.much > 0) for (const d of D.drops()) {
      const [x, y] = place(d), p = out[Math.min(2, Math.floor(d.size * 3))];
      p.moveTo(x, y); p.lineTo(x + 1e-4, y);
    }
    return out;
  }
  function drawDrops(g, st, drops, alpha, z) {
    if (!(st.rain.much > 0)) return;
    g.save(); g.setLineDash([]); g.lineCap = 'round'; g.strokeStyle = css(st.rain.rgb, alpha * st.rain.much);
    drops.forEach((p, i) => { g.lineWidth = [2.6, 4.2, 6.4][i] * z; g.stroke(p); });
    g.restore();
  }
  // The marks of a moment as paths, by line width. `place` gives x and y of a
  // point u, h of the shape (js/line-marks.js), `flat` how far along u is as
  // long as 1 of h, and `round` whether circles stay circles in these
  // coordinates.
  function markPaths(st, D, place, flat) {
    return st.marks.map(([i, much]) => {
      const lines = new Map(), at = (w) => { const k = Math.round(w * 5) / 5; if (!lines.has(k)) lines.set(k, new Path2D()); return lines.get(k); };
      const pen = {
        flat,
        // In steps of 0.02 along u, so that it bends with the line it is over.
        line(points, width = 1.4, straight = false) {
          const p = at(width); p.moveTo(...place(...points[0]));
          for (let n = 1; n < points.length; n++) {
            const [a, b] = [points[n - 1], points[n]], steps = straight ? 1 : Math.max(1, Math.ceil(Math.abs(b[0] - a[0]) / 0.02));
            for (let k = 1; k <= steps; k++) p.lineTo(...place(lerp(a[0], b[0], k / steps), lerp(a[1], b[1], k / steps)));
          }
        },
        dot(u, h, size) { const p = at(1.5 + 6 * size), [x, y] = place(u, h); p.moveTo(x, y); p.lineTo(x + 1e-4, y); },
        circle(u, h, r, width = 1.3) { const p = at(width); for (let n = 0; n <= 20; n++) { const q = (TAU * n) / 20; p[n ? "lineTo" : "moveTo"](...place(u + r * flat * Math.cos(q), h + r * Math.sin(q))); } },
      };
      SHAPES[MARKS[i].shape](D, pen);
      return { much, lines };
    });
  }
  function drawMarks(g, st, marks, alpha, z, path = (p) => p) {
    if (!marks.length) return;
    g.save(); g.setLineDash([]); g.lineCap = g.lineJoin = 'round';
    for (const { much, lines } of marks) { g.strokeStyle = css(st.light, alpha * much); for (const [w, p] of lines) { g.lineWidth = 1.5 * w * z; g.stroke(path(p)); } }
    g.restore();
  }
  // Around a figure of radius 1.
  const aroundRing = (tall) => (u, h) => { const q = TAU * u + Math.PI / 2, r = 1 + tall * h; return [Math.cos(q) * r, Math.sin(q) * r]; };

  // Around a figure of radius 1: at the drop's own time, further out the
  // higher it is. Trait 1 (loud and splashing to faint and wide) spreads them.
  const dropsAround = (st) => (d) => { const q = TAU * d.at + Math.PI / 2, r = 1.14 + st.rain.spread * d.pitch; return [Math.cos(q) * r, Math.sin(q) * r]; };

  // How high 1 of a mark's height is against the radius.
  const TALL = 0.62;
  // The textures around the ring, in SLOT_T places: each at its own time, over
  // the frequencies by how loud they are then.
  const SLOT_T = 48;
  function texturesAround(v, t) {
    const S = v.sound, out = [0, 1, 2, 3].map(() => new Float32Array(SLOT_T));
    for (let i = 0; i < SLOT_T; i++) {
      const at = t - frac(3 * t - i / SLOT_T) / 3, k = Math.max(0, Math.floor(at / STEP)), get = texturesDrawn(v, at); let sum = 1e-3;
      for (let b = 0; b < TEX_BANDS; b++) {
        const q = (b + 0.5) / TEX_BANDS, w = S.done[k % FRAMES] === k ? S.level(k, Math.floor(q * BINS)) ** 2 : 0; sum += w;
        for (const o of [0, 1, 2, 3]) out[o][i] += w * get(o, q);
      }
      for (const o of out) o[i] /= sum;
    }
    return (kind, u) => { const x = frac(u) * SLOT_T, i = Math.floor(x); return lerp(out[kind][i], out[kind][(i + 1) % SLOT_T], x - i); };
  }
  // What a stack of harmonics adds to a line: a thin one for each partial of the
  // sound over the lowest, as far out as it is higher and as strong as it is.
  const overtones = (D) => D.partials.slice(1).map((p) => ({ up: p.at - D.partials[0].at, much: p.level, path: new Path2D() })).filter((o) => o.much > 0.05);
  // The lines of one ring, as paths of radius about 1, its dots and its marks.
  // The textures change the line where they are heard: noise makes it follow the
  // sound's own waveform more, pulses break it in the pauses between them, a
  // stack of harmonics adds lines beside it (`overtones`), and a start is a
  // stroke across it.
  function ringPaths(v, st, t, points) {
    const D = details(v, t, "time"), w = wave(v.sound, t), T = texturesAround(v, t), out = [];
    const over = overtones(D), starts = new Path2D(), xy = (u, r) => { const q = TAU * u + Math.PI / 2; return [Math.cos(q) * r, Math.sin(q) * r]; };
    for (let s = 0; s < st.strands; s++) {
      const p = new Path2D(); let on = false;
      for (let i = 0; i <= points; i++) {
        const u = i / points, r = 1 + 0.42 * st.f(u, s, D) + 0.22 * (st.wave + 1.2 * smooth(T(NOISE, u))) * D.loud * w(u);
        const pause = T(PULSES, u) > 0.45 && D.grain(u) < -0.05;
        if (pause) on = false; else { p[on ? "lineTo" : "moveTo"](...xy(u, r)); on = true; }
        if (s) continue;
        if (T(STACK, u) > 0.35) for (const o of over) { o.path.moveTo(...xy((i - 0.6) / points, r + 0.5 * o.up)); o.path.lineTo(...xy((i + 0.6) / points, r + 0.5 * o.up)); }
      }
      out.push(p);
    }
    for (let i = 0; i < SLOT_T; i++) { const x = T(START, i / SLOT_T); if (x > 0.5 && x >= T(START, (i - 1) / SLOT_T) && x > T(START, (i + 1) / SLOT_T)) { starts.moveTo(...xy(i / SLOT_T, 1 - 0.16 * x)); starts.lineTo(...xy(i / SLOT_T, 1 + 0.3 * x)); out.starts = starts; } }
    out.overtones = over;
    out.drops = dropPaths(st, D, dropsAround(st));
    out.marks = markPaths(st, D, aroundRing(TALL), TALL / TAU);
    return out;
  }

  const SWELL = 0.1;
  // Rings: the newest third of a second in the middle, the 3 s before it
  // around it. A ring lies to the side by how far the reading has moved since.
  // `at` is the middle and the size of the square it is in, `shared` whether
  // Traces are drawn too.
  function rings(g, W, H, v, t, z, at = [W / 2, H / 2, Math.min(W, H)], shared = false) {
    // In a small box the newest ring is larger, and the older ones grow less, so
    // that the outermost has the same size.
    const [X, Y, least] = at, part = lerp(0.25, 0.165, clamp((least - 60) / 140)), grown = 0.404 / part - 1;
    // A slow beat makes the whole figure larger and smaller: all rings at once,
    // and what lies on them.
    const S = v.sound, swell = shows(v, 'beats') ? slowBeat(S, t) : 0; S.use(t);
    const R = least * part * (1 + SWELL * swell), m0 = Math.floor(t * 3), KEEP = shows(v, 'older') ? 9 : 0;
    const ring = (paths, st, r, alpha, width, [dx, dy] = [0, 0], dots = true, marks = 0) => twice(st.split, (sx, sy, faint) => {
      g.save(); g.translate(X + (dx * 0.9 + sx) * R, Y - (dy * 0.9 + sy) * R); g.scale(r, r); g.lineJoin = 'round'; dash(g, st, z / r); g.lineWidth = (width * z) / r;
      paths.forEach((p, s) => { g.strokeStyle = css(st.rgb, faint * alpha * (s ? 0.75 : 1)); g.stroke(p); });
      if (dots) for (const o of paths.overtones) { g.lineWidth = z / r; g.strokeStyle = css(st.rgb, (0.25 + 0.6 * o.much) * faint * alpha); g.stroke(o.path); }
      if (dots && paths.starts) { g.lineWidth = (1.6 * z) / r; g.strokeStyle = css(st.light, faint * alpha); g.stroke(paths.starts); }
      if (dots) drawDrops(g, st, paths.drops, faint * alpha, z / r);
      if (marks) drawMarks(g, st, paths.marks, faint * marks, z / r);
      g.restore();
    });
    // The older rings lie where the marks are: they are fainter under a strong mark.
    const st = styleAt(v, t) || PLAIN, under = 1 - 0.6 * Math.max(0, ...st.marks.map((m) => m[1]));
    for (let j = KEEP; j >= 1; j--) {
      const m = m0 - j, end = (m + 1) / 3 - 0.001, age = t - end;
      if (m < 0 || age > 3) continue;
      let c = v.kept.get(`r${m}`);
      if (!c) { const st = past(v, end); if (!st) continue; c = { st, paths: ringPaths(v, st, end, 360) }; keep(v, `r${m}`, end, c); }
      const k = age / 3;
      ring(c.paths, c.st, R * (1 + grown * k ** 0.8), 0.72 * under * (1 - k) ** 1.5, c.st.width * (1 - 0.45 * k), moved(v, end, t), true, 0.45 * (1 - k) ** 3);
    }
    const a = now(S, t), paths = ringPaths(v, st, t, 600), r = R * lerp(0.86, 1.06, a.loud);
    // The particles go out with their ring: rising ones ahead of it, falling ones
    // behind it, level ones along it, clicks straight out. Where separate calls
    // have two rings, those of the left half go with the left one.
    const ringOf = new Map(), withRing = (m) => {
      const i = Math.floor(3 * m.born), end = (i + 1) / 3 - 0.001; let o = ringOf.get(i); if (o) return o;
      o = { shift: end < t ? moved(v, end, t) : [0, 0], split: ((end < t && styleAt(v, end)) || st).split }; ringOf.set(i, o); return o;
    };
    drawParticles(g, v, particlesAt(v, t).filter((m) => !shared || ofATime(m)), (m, age) => {
      const { shift, split } = withRing(m), e = gone(age, 0.45), far = 0.5 + 0.5 * m.sudden, along = m.click ? 0 : 1 - Math.abs(m.way);
      const q0 = TAU * frac(3 * m.born) + Math.PI / 2, q = q0 + TAU * 0.1 * e * along * far, side = Math.cos(q0) * split[0] - Math.sin(q0) * split[1] < 0 ? -1 : 1;
      const out = R * (1 + grown * (age / 3) ** 0.8 + e * ((m.click ? 0.45 : 0.42 * m.way) * far + 0.8 * m.off));
      return [X + (0.9 * shift[0] + side * split[0]) * R + Math.cos(q) * out, Y - (0.9 * shift[1] + side * split[1]) * R + Math.sin(q) * out];
    }, z, 1.1, 0.75);
    g.globalCompositeOperation = 'lighter'; ring(paths, st, r, 0.1 + 0.14 * a.loud, st.width * 4 + 3, [0, 0], false); g.globalCompositeOperation = 'source-over';
    ring(paths, st, r, 1, st.width + 0.4, [0, 0], true, 1);
  }

  // Traces: the spectrum nine times a second, the newest in front, bent by
  // the shape. Older lines lie to the side as in Rings. Separate calls give no
  // second line here: a place along the line is a frequency, so it would show
  // a call that is not there.
  // The textures change the line at their own frequencies as they do in Rings.
  // The strokes join the tops of the lines: a level note runs straight back, a
  // sliding one across.
  // `plain`: without the shape of the region and the marks, for `both`, where the
  // ring has them. `at` is the left side, the width, the line in front, how far
  // the oldest is over it, and the height of a line.
  function traces(g, W, H, v, t, z, plain = false, at = [0, W, H * 0.92, H * 0.66, H * 0.22]) {
    const [left, across, front, far, tall] = at;
    const RATE = 9, S = v.sound, KEEP = Math.round(clamp(far / 6, 9, 27)), k0 = Math.floor(t * RATE), pad = Math.max(8, across * 0.05), step = far / KEEP;
    for (let j = shows(v, 'older') ? KEEP : 0; j >= 0; j--) {
      const k = k0 - j, live = j === 0, tk = live ? t : (k + 1) / RATE - 0.001, back = live ? 0 : (t - tk) * RATE;
      if (k < 0 || back > KEEP) continue;
      let c = live ? null : v.kept.get(`t${k}`);
      if (!c) {
        const st = live ? styleAt(v, t) || PLAIN : past(v, tk);
        if (!st || !S.measured(tk)) continue;
        const D = details(v, tk, "frequency"), w = wave(S, tk), T = texturesDrawn(v, tk), row = Math.floor(tk / STEP), points = live ? 360 : 220, lines = [];
        // Pulses break the line, into shorter pieces the faster they are.
        const cuts = clamp(3 * D.throb.humps, 24, 90), over = [];
        for (let s = 0; s < (plain ? 1 : Math.min(st.strands, 4)); s++) {
          const p = new Path2D(), fill = s ? null : new Path2D(); let on = false;
          for (let i = 0; i <= points; i++) {
            const u = i / points, b = u * (BINS - 1), bi = Math.floor(b), sp = lerp(S.level(row, bi), S.level(row, Math.min(BINS - 1, bi + 1)), b - bi), fade = smooth(clamp(Math.min(u, 1 - u) / 0.06));
            const y = -fade * (sp ** 1.6 * lerp(0.35, 1, D.loud) + (plain ? 0 : 0.34 * st.f(u, s, D) * lerp(0.35, 1, sp)) + (0.1 * st.wave + 0.22 * T(NOISE, u) * sp) * D.loud * w(u));
            if (sp > 0.25 && T(PULSES, u) > 0.45 && frac(u * cuts) < 0.4) on = false; else { p[on ? "lineTo" : "moveTo"](u, y); on = true; }
            if (!s) { fill.lineTo(u, y); if (sp > 0.25 && T(STACK, u) > 0.4) over.push([u, y]); }
          }
          if (fill) { fill.lineTo(1, 1); fill.lineTo(0, 1); }
          lines.push({ p, fill });
        }
        // A stack of harmonics: more lines over this one.
        lines.overtones = overtones(D);
        for (const o of lines.overtones) over.forEach(([u, y], i) => { const next = i && u - over[i - 1][0] < 1.5 / points; o.path[next ? "lineTo" : "moveTo"](u, y - 0.8 * o.up); });
        // A start: a short line up from this one, at its frequency.
        lines.starts = new Path2D();
        for (let b = 0; b < TEX_BANDS; b++) { const u = (b + 0.5) / TEX_BANDS, x = T(START, u), y = S.level(row, Math.floor(u * BINS)); if (x > 0.5 && y > 0.2) { const top = y ** 1.6 * lerp(0.35, 1, D.loud); lines.starts.moveTo(u, -top - 0.08); lines.starts.lineTo(u, -top - 0.08 - 0.4 * x); } }
        // A dot over the line for each drop, at its frequency: a sudden one is higher.
        lines.drops = plain ? null : dropPaths(st, D, (d) => [d.pitch, -0.3 - (0.4 + 0.5 * st.rain.spread) * d.size]);
        const flat = (0.8 * tall) / (across - 2 * pad);
        lines.marks = plain ? [] : markPaths(st, D, (u, h) => [u, -0.12 - 0.8 * h], flat);
        c = { st, lines, row }; if (!live) keep(v, `t${k}`, tk, c);
      }
      const depth = back / KEEP, squeeze = 1 - 0.3 * depth, x0 = left + across / 2 - (across / 2 - pad) * squeeze + (live || plain ? 0 : moved(v, tk, t)[0] * across * 0.07), wide = (across - 2 * pad) * squeeze, y0 = front - back * step, high = tall * (1 - 0.35 * depth);
      // The paths are 1 wide and 1 high; placing them here, not with g.scale,
      // keeps the line the same thickness in both directions.
      const place = (path) => { const q = new Path2D(); q.addPath(path, new DOMMatrix([wide, 0, 0, high, x0, y0])); return q; };
      dash(g, c.st, z); g.lineWidth = (Math.min(4, c.st.width) * (1 - 0.4 * depth) + (live ? 0.6 : 0)) * z;
      c.lines.forEach((line, s) => {
        if (s > (back < 6 ? 3 : back < 14 ? 2 : 1)) return;
        // The fill hides the older lines behind this one.
        if (line.fill) { g.save(); g.beginPath(); g.rect(x0, 0, wide, y0 + step * 1.2); g.clip(); g.fillStyle = GROUND; g.fill(place(line.fill)); g.restore(); }
        g.strokeStyle = css(c.st.rgb, (1 - depth) ** 0.9 * (s ? 0.6 : 1)); g.stroke(place(line.p));
      });
      if (back < 10) {
        g.setLineDash([]);
        g.lineWidth = 0.9 * z;
        for (const o of c.lines.overtones) { g.strokeStyle = css(c.st.rgb, (0.2 + 0.6 * o.much) * (1 - depth) ** 2); g.stroke(place(o.path)); }
        g.lineWidth = 1.8 * z; g.strokeStyle = css(c.st.light, 0.8 * (1 - depth) ** 3); g.stroke(place(c.lines.starts));
      }
      if (c.lines.drops) drawDrops(g, c.st, c.lines.drops.map(place), (1 - depth) ** 0.9, z);
      drawMarks(g, c.st, c.lines.marks, live ? 1 : 0.7 * (1 - depth) ** 4, z, place);
    }
    g.setLineDash([]);
    // Over them the strokes, on the tops of the lines: each at its time and
    // frequency, as high as the lines are there and as far to the side.
    S.use(t);
    const light = (styleAt(v, t) || PLAIN).light, list = shows(v, 'notes') ? strokesIn(v, t - KEEP / RATE, t).filter((s) => !s.click) : [];
    for (const s of list) { s.high = 0.9 * lerp(0.35, 1, now(S, s.mid).loud) * s.level ** 1.6; s.aside = plain ? 0 : moved(v, s.mid, t)[0] * across * 0.07 * smooth(clamp((t - s.mid) * RATE)); }
    S.use(t);
    drawStrokes(g, list, (at, p, s) => {
      const back = clamp((t - at) * RATE, 0, KEEP), depth = back / KEEP;
      return [left + across / 2 + (across - 2 * pad) * (clamp(p) - 0.5) * (1 - 0.3 * depth) + s.aside, front - back * step - tall * (1 - 0.35 * depth) * s.high];
    }, (s) => { const age = clamp((t - s.mid) * RATE / KEEP); return { colour: css(light, (0.35 + 0.65 * s.sure) * (0.35 + 0.65 * s.level) * (1 - age) ** 1.1), width: 2.4 * (1 - 0.6 * age) * z }; });
    // The particles go back with their line and up off it, at their own frequency:
    // rising ones to the right, where the higher frequencies are, falling ones to the left.
    drawParticles(g, v, particlesAt(v, t).filter((m) => !plain || !ofATime(m)), (m, age) => {
      const back = clamp(age * RATE, 0, KEEP), depth = back / KEEP, e = gone(age, 0.6), u = m.at + e * (0.05 * m.way + 0.5 * m.off) - 0.5, aside = plain ? 0 : moved(v, m.born, t)[0] * across * 0.07 * smooth(clamp(back));
      return [left + across / 2 + (across - 2 * pad) * u * (1 - 0.3 * depth) + aside, front - back * step - tall * (1 - 0.35 * depth) * (0.9 * lerp(0.35, 1, m.loud) * m.level ** 1.6 + e * (0.25 + 0.5 * m.sudden))];
    }, z, 0.95, 0.75);
  }

  // Rings over Traces. The traces show the sound itself, as the model's first
  // layers have it: frequencies, strokes and textures. The rings show what its
  // last layer takes it for: the kind of sound, the uncommon sounds, separate
  // calls, and how far that has moved.
  function both(g, W, H, v, t, z) {
    if (W > 1.7 * H) {
      const side = Math.min(H, W * 0.42);
      traces(g, W, H, v, t, z, true, [side, W - side, H * 0.92, H * 0.66, H * 0.22]);
      rings(g, W, H, v, t, z, [side / 2, H / 2, side], true);
      return;
    }
    const size = Math.min(W, H * 0.72);
    rings(g, W, H, v, t, z, [W / 2, size * 0.47, size], true);
    traces(g, W, H, v, t, z, true, [0, W, H * 0.955, H * 0.36, H * 0.15]);
  }

  // Strokes: the last 3 s from left to right, frequency upwards, with only what
  // the model's first layers make of them. The textures say what is drawn where
  // the sound is: lines on the partials of a stack of harmonics, upright ticks on
  // pulses, dots on noise.
  function strokes(g, W, H, v, t, z) {
    const S = v.sound, SPAN = 3, pad = 8 * z, X = (at) => W - pad - ((t - at) / SPAN) * (W - 2 * pad), Y = (p) => H - pad - clamp(p) * (H - 2 * pad);
    const frame = (k) => S.done[((k % FRAMES) + FRAMES) % FRAMES] === k, seen = (at) => at > t - SPAN && at <= t, dot = 1.1 * z;
    for (let i = Math.floor((t - SPAN) * 6); i <= t * 6; i++) {
      const h = shows(v, 'textures') && halfOf(v, i), a = i / 6; if (!h || a < 0) continue;
      const st = past(v, Math.min(t, a + 1 / 12)) || PLAIN, age = clamp((t - a) / SPAN); S.use(t);
      const first = Math.ceil(a / STEP), last = Math.ceil((a + 1 / 6) / STEP), ticks = [];
      // A pulse: louder than the 10 ms on both sides.
      for (let q = Math.ceil(a / FINE); q < (a + 1 / 6) / FINE; q++) {
        const l = S.fineLoud(q); let top = l > 0.4 && seen(q * FINE);
        for (let d = 1; d <= 5 && top; d++) top = l >= S.fineLoud(q - d) && l > S.fineLoud(q + d);
        if (top) ticks.push([X(q * FINE), l]);
      }
      for (let b = 0; b < TEX_BANDS; b++) {
        const b0 = Math.floor((b / TEX_BANDS) * BINS), b1 = Math.floor(((b + 1) / TEX_BANDS) * BINS), much = (kind) => smooth(clamp((h[kind * TEX_BANDS + b] - 0.25) / 0.5));
        const draw = (kind, width, add) => { const m = much(kind); if (m < 0.05) return; const p = new Path2D(); add(p); g.strokeStyle = g.fillStyle = css(st.rgb, (0.35 + 0.6 * m) * (1 - 0.5 * age)); g.lineWidth = width * z; if (kind === NOISE) g.fill(p); else g.stroke(p); };
        draw(STACK, 1.1, (p) => {
          for (let k = first; k < last; k++) if (frame(k) && seen(k * STEP)) for (let n = Math.max(1, b0); n < Math.min(b1, BINS - 1); n++) {
            const l = S.level(k, n); if (l < 0.3 || l < S.level(k, n - 1) || l <= S.level(k, n + 1)) continue;
            p.moveTo(X(k * STEP), Y((n + 0.5) / BINS)); p.lineTo(X(Math.min(t, (k + 1) * STEP)), Y((n + 0.5) / BINS));
          }
        });
        draw(PULSES, 1.4, (p) => { let l = 0; for (let k = first; k < last; k++) if (frame(k)) for (let n = b0; n < b1; n++) l = Math.max(l, S.level(k, n)); if (l > 0.3) for (const [x, loud] of ticks) { p.moveTo(x, Y((b + 0.5 - 0.5 * loud) / TEX_BANDS)); p.lineTo(x, Y((b + 0.5 + 0.5 * loud) / TEX_BANDS)); } });
        draw(NOISE, 1, (p) => { for (let k = first + (first & 1); k < last; k += 2) if (frame(k) && seen(k * STEP)) for (let n = b0; n < b1; n += 2) { const l = S.level(k, n); if (l > 0.35) p.rect(X(k * STEP), Y((n + 0.5) / BINS), dot * (0.6 + l), dot * (0.6 + l)); } });
      }
    }
    S.use(t);
    // A faint puff of particles close to the newest strokes.
    drawParticles(g, v, particlesAt(v, t, 0.35).filter((m) => shows(v, m.kind) && (m.click || Math.abs(m.off) < 0.05)), (m, age) => {
      const e = gone(age, 0.35), far = 0.45 + 0.55 * m.sudden;
      return [X(m.born) + 0.02 * (1 - Math.abs(m.way)) * (W - 2 * pad) * e * far, Y(m.at) - (H - 2 * pad) * e * (0.1 * m.way * far + 0.6 * m.off)];
    }, z, 0.6, 0.5);
    // The newest are the thickest, and louder ones thicker.
    drawStrokes(g, strokesIn(v, t - SPAN, t).filter((s) => shows(v, strokeKind(s))), (at, p) => [clamp(X(at), pad, W - pad), Y(p)], (s) => {
      const age = clamp((t - s.mid) / SPAN);
      return { colour: onGround(STROKES[strokeKind(s)], (0.55 + 0.45 * s.sure) * (1 - 0.45 * age)), width: (s.click ? 1.4 : lerp(5.5, 3, age) * (0.55 + 0.45 * s.level)) * z };
    });
  }

  // Scope: the waveform against itself a quarter wave later, as an
  // oscilloscope in XY mode draws it, bent by the shape and repeated around
  // the middle. Older figures grow and fade, and the figure turns as the
  // reading moves.
  function scope(g, W, H, v, t, z) {
    const R = Math.min(W, H) * 0.33, KEEP = 9, GAP = 0.05, S = v.sound, k0 = Math.floor(t / GAP), points = 360;
    g.save(); g.translate(W / 2, H / 2); g.lineJoin = 'round';
    for (let j = shows(v, 'older') ? KEEP : 0; j >= 0; j--) {
      const k = k0 - j + 1, tk = j ? k * GAP : t; if (tk < 0) continue;
      let c = j ? v.kept.get(`s${k}`) : null;
      if (!c) {
        const st = j ? past(v, tk) : styleAt(v, t) || PLAIN; if (!st) continue;
        const D = details(v, tk, "time"), o = orbit(S, tk, points), p = new Path2D();
        for (let i = 0; i < points; i++) {
          const x = o[2 * i], y = o[2 * i + 1], q = 1 + 0.45 * st.f(Math.atan2(y, x) / TAU + 0.5, 0, D);
          p.lineTo(x * q, y * q);
        }
        c = { st, p, size: lerp(0.35, 1, D.loud), spot: D.spot, drops: j ? null : dropPaths(st, D, dropsAround(st)), marks: j ? [] : markPaths(st, D, aroundRing(0.42), 0.42 / TAU) }; if (j) keep(v, `s${k}`, tk, c);
      }
      const { st } = c, age = j ? (t - tk) / (KEEP * GAP) : 0, fade = j ? 0.5 * Math.max(0, 1 - age) ** 1.7 : 1, r = R * c.size * (1 + 0.35 * age);
      twice(st.split, (sx, sy, faint) => {
        g.save(); g.translate(0.8 * sx * r, -0.8 * sy * r);
        g.strokeStyle = css(st.rgb, (faint * fade) / st.copies ** 0.35);
        for (let n = 0; n < st.copies; n++) {
          g.save(); g.rotate((TAU * n) / st.copies + 0.35 * c.spot[0]);
          let q = r; if (st.copies > 1) { g.translate(r * 0.28, 0); q *= 0.78; }
          g.scale(q, q); dash(g, st, z / q); g.lineWidth = (Math.min(4, st.width) * (j ? 0.7 : 1) * z) / q; g.stroke(c.p); g.restore();
        }
        if (c.drops) { g.scale(r, r); drawDrops(g, st, c.drops, faint * fade, z / r); drawMarks(g, st, c.marks, faint * fade, z / r); }
        g.restore();
      });
    }
    g.restore();
  }

  // ---- the box ----------------------------------------------------------
  const GROUND = '#101010'; // .pip-box: also in `onGround`
  const DRAW = { 'rings-traces': both, rings, traces, strokes, scope };
  const views = new WeakMap();
  // Drawn at most this often, so the spectrogram's own work keeps its share.
  const GAP_MS = 30;

  const NONE = new Set();
  // The drawing of `style` without the parts named in `off`.
  function choose(v, style, off) {
    if (style === v.style && off === v.offText) return;
    Object.assign(v, { style, offText: off, off: new Set(off.split(' ').filter(Boolean)), there: null, dirty: true });
    v.kept.clear();
  }

  function start(el, key, rate, first = 0, late = 6) {
    let v = views.get(el);
    if (v && v.key === key) return;
    if (!v) {
      const canvas = document.createElement('canvas');
      el.append(canvas);
      v = { canvas, seen: new ResizeObserver(() => { v.dirty = true; }) };
      v.seen.observe(el);
      views.set(el, v);
    }
    v.canvas.width = 0;
    Object.assign(v, { key, sound: new Sound(rate, first), shares: new Map(), layers: new Map(), kept: new Map(), late, t: -1, style: '', off: NONE, offText: '', drawnAt: 0, dirty: true });
  }

  function sound(el, piece, samples) {
    const v = views.get(el);
    if (v) { v.sound.add(piece, samples); v.dirty = true; }
  }

  function readings(el, first, w) {
    const v = views.get(el);
    if (!v) return;
    for (let i = 0; i * VALUES < w.length; i++) {
      const row = Array.from(w.subarray(i * VALUES, (i + 1) * VALUES));
      if (Number.isNaN(row[0])) continue;
      const m = first + i, old = v.shares.get(m);
      // Put in again at the end: the ones not sent for longest go first.
      v.shares.delete(m); v.shares.set(m, row);
      if (old && row.every((x, j) => x === old[j])) continue;
      // The pictures that use it are drawn again.
      for (const [k, c] of v.kept) if (m > 3 * c.t - 3 - v.late && m < 3 * c.t + 3) v.kept.delete(k);
      v.dirty = true;
    }
    for (const m of v.shares.keys()) { if (v.shares.size <= 200) break; v.shares.delete(m); }
  }

  function layers(el, m, strokes, tex) {
    const v = views.get(el);
    if (!v) return;
    v.layers.delete(m); v.layers.set(m, { strokes, tex });
    for (const [k, c] of v.kept) if (m > 3 * c.t - 3 && m < 3 * c.t + 2) v.kept.delete(k);
    for (const m of v.layers.keys()) { if (v.layers.size <= 200) break; v.layers.delete(m); }
    v.dirty = true;
  }

  function frame(el, t, style, off = '') {
    const v = views.get(el);
    if (!v) return;
    choose(v, style, off);
    const dpr = Math.min(2, devicePixelRatio || 1), clock = performance.now();
    if (dpr !== v.dpr) { v.dpr = dpr; v.dirty = true; }
    if ((t === v.t && !v.dirty) || clock - v.drawnAt < GAP_MS) return;
    if (!el.clientWidth || !el.clientHeight) return;
    v.t = t; v.drawnAt = clock;
    // Again next frame while not all that the picture uses is measured.
    v.sound.measure(t);
    v.dirty = !v.sound.whole(t - 3, t);
    draw(el, v, t, style, dpr);
  }

  // The canvas with the picture at t, whatever is measured already and however
  // long it takes, with `scale` px for each px of the element. For a video.
  function picture(el, t, style, scale, off = '') {
    const v = views.get(el);
    if (!v || !el.clientWidth || !el.clientHeight) return null;
    choose(v, style, off);
    for (let i = 0; i < 20 && !v.sound.measure(t); i++);
    // Drawn by the CPU: every picture is read back for the video, and a browser
    // with software graphics needs a second for these lines.
    draw(el, v, t, style, scale, { willReadFrequently: true });
    return v.canvas;
  }

  // The last picture stays while the sound at t is on its way.
  // `context` is for getContext: the canvas keeps those of the first call.
  function draw(el, v, t, style, dpr, context) {
    if (!v.sound.measured(t)) return;
    const c = v.canvas, W = el.clientWidth, H = el.clientHeight, w = Math.round(W * dpr), h = Math.round(H * dpr);
    // The marks of Traces are made for the box's shape.
    if (c.width !== w || c.height !== h) { c.width = w; c.height = h; v.kept.clear(); }
    const g = c.getContext('2d', context);
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, W, H);
    v.picture = (v.picture || 0) + 1;
    DRAW[style](g, W, H, v, t, clamp(Math.min(W, H) / 420, 0.45, 1.2));
    for (const k of v.kept.keys()) { if (v.kept.size <= 100) break; v.kept.delete(k); }
  }

  function dispose(el) {
    const v = views.get(el);
    if (v) { v.seen.disconnect(); v.canvas.remove(); views.delete(el); }
  }

  window.oversampleLineDrawing = { start, sound, readings, layers, frame, picture, dispose };
})();
