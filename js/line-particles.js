// The particles of the Line drawing box: small shapes that come off the strokes
// (`strokesIn` in js/line-drawing.js), which also says where each starts and
// where it goes. This file says what the sound is like where one starts, and
// the shape for it.
//
// Nothing about a particle is random or the same for all:
//   shape    what the sound is like at that time and frequency (`shapeOf`)
//   parts    how many harmonics or how fast the pulses are, how wide the noise
//            is, how sudden the start is
//   size     how loud it is, and larger for a lower sound
//   shiver   the regular beat in the loudness, 9 to 100 a second: as deep as it
//            is, and 6 times slower so that it can be seen
(function () {
  const TAU = Math.PI * 2;
  const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));

  // Each adds a shape around x, y to the path p, about `r` in radius.
  // A particle m has: partials 2 or 3, bars 2 to 5, wide, sudden and at (its
  // place on the frequency axis), each 0 to 1.
  const SHAPES = {
    // One clean tone: a ring.
    clean: (p, x, y, r) => { p.moveTo(x + r, y); p.arc(x, y, r, 0, TAU); },
    // A stack of harmonics: rings in each other.
    stack: (p, x, y, r, m) => { for (let n = m.partials; n >= 1; n--) { const q = (1.35 * r * n) / m.partials; p.moveTo(x + q, y); p.arc(x, y, q, 0, TAU); } },
    // Pulses: upright bars, more of them the faster the pulses are.
    pulses: (p, x, y, r, m) => { for (let i = 0; i < m.bars; i++) { const a = (2 * i) / (m.bars - 1) - 1, h = 1.25 * r * (1 - 0.35 * a * a); p.moveTo(x + 1.5 * r * a, y - h); p.lineTo(x + 1.5 * r * a, y + h); } },
    // Noise: 5 specks, as far apart as the noise is wide. Where the first one is
    // comes from the frequency.
    noise: (p, x, y, r, m) => { for (let i = 0; i < 5; i++) { const q = TAU * (0.382 * i + 7 * m.at), d = r * (0.5 + 1.9 * m.wide) * Math.sqrt((i + 0.3) / 5), a = x + Math.cos(q) * d, b = y + Math.sin(q) * d, s = 0.26 * r; p.moveTo(a + s, b); p.arc(a, b, s, 0, TAU); } },
    // A sudden start: a star with longer rays the more sudden it is, and more of
    // them the wider the sound.
    start: (p, x, y, r, m) => { const n = 4 + 2 * Math.round(2 * m.wide), long = r * (1.2 + 1.2 * m.sudden); for (let i = 0; i < n; i++) { const q = (TAU * i) / n + 0.3, c = Math.cos(q), s = Math.sin(q); p.moveTo(x + 0.3 * long * c, y + 0.3 * long * s); p.lineTo(x + long * c, y + long * s); } },
    // None of these: a dot.
    plain: (p, x, y, r) => { p.moveTo(x + 0.7 * r, y); p.arc(x, y, 0.7 * r, 0, TAU); },
  };
  // Drawn filled. The others are lines.
  const FILLED = new Set(["noise", "plain"]);

  // The name in SHAPES: the texture there is most of, each against how much of it
  // is usual where it is heard, or `clean` where the wave repeats.
  function shapeOf({ stack, pulses, noise, start }, round, click) {
    const [[name, much]] = [["stack", stack / 0.45], ["pulses", pulses / 0.45], ["noise", noise / 0.5], ["start", Math.max(click ? 0.9 : 0, start / 0.62)]].sort((a, b) => b[1] - a[1]);
    if (much >= 1 || (click && name === "start")) return name;
    return round > 0.72 ? "clean" : much > 0.75 ? name : "plain";
  }

  // How well a short piece of sound repeats, 0 to 1, whatever its pitch from 90 Hz
  // to 4 kHz: the highest peak of its autocorrelation after the first dip.
  const LONG = 2048, WINDOW = 1024;
  const re = new Float32Array(LONG), im = new Float32Array(LONG);
  const cos = Float32Array.from({ length: LONG / 2 }, (_, i) => Math.cos((TAU * i) / LONG)), sine = Float32Array.from({ length: LONG / 2 }, (_, i) => -Math.sin((TAU * i) / LONG));
  const rev = Uint16Array.from({ length: LONG }, (_, i) => { let r = 0; for (let b = 1; b < LONG; b <<= 1) { r = (r << 1) | (i & 1); i >>= 1; } return r; });
  const hann = Float32Array.from({ length: WINDOW }, (_, i) => 0.5 - 0.5 * Math.cos((TAU * i) / WINDOW));
  // The window's own autocorrelation, which that of the sound is divided by.
  let own = null;
  function fft() {
    for (let n = 2; n <= LONG; n <<= 1) {
      const h = n >> 1, st = LONG / n;
      for (let i = 0; i < LONG; i += n) for (let j = 0, k = 0; j < h; j++, k += st) {
        const a = i + j, b = a + h, xr = re[b] * cos[k] - im[b] * sine[k], xi = re[b] * sine[k] + im[b] * cos[k];
        re[b] = re[a] - xr; im[b] = im[a] - xi; re[a] += xr; im[a] += xi;
      }
    }
  }
  // `get(i)` is sample i of WINDOW.
  function roundness(get, rate) {
    own ??= Float32Array.from({ length: WINDOW }, (_, l) => { let s = 0; for (let i = 0; i + l < WINDOW; i++) s += hann[i] * hann[i + l]; return s; });
    let mean = 0; for (let i = 0; i < WINDOW; i++) mean += get(i) / WINDOW;
    for (let i = 0; i < LONG; i++) { re[rev[i]] = i < WINDOW ? (get(i) - mean) * hann[i] : 0; im[i] = 0; }
    fft();
    // Without what is under 90 Hz: wind and hum repeat too slowly to be a tone here.
    const least = Math.ceil((90 * LONG) / rate), P = Float32Array.from(re, (x, i) => (i < least || i > LONG - least ? 0 : x * x + im[i] * im[i]));
    for (let i = 0; i < LONG; i++) { re[rev[i]] = P[i]; im[i] = 0; }
    fft();
    const all = re[0] / own[0] + 1e-20; let best = 0, dip = false;
    for (let l = Math.floor(rate / 4000); l < Math.min(0.75 * WINDOW, rate / 90); l++) {
      const r = re[l] / own[l] / all;
      if (r < 0.3) dip = true; else if (dip && r > best) best = r;
    }
    return clamp(best);
  }

  // The regular beat in the loudness of 0.25 s: `get(i)` is the loudness, 0 to 1,
  // of 2 ms number i of BEAT. How deep it is, 0 to 1, and how many a second.
  const BEAT = 125, FINE = 0.002;
  function beat(get) {
    const e = Float32Array.from({ length: BEAT }, (_, i) => get(i)), mean = e.reduce((a, b) => a + b) / BEAT;
    let all = 1e-6; for (let i = 0; i < BEAT; i++) { e[i] -= mean; all += e[i] * e[i]; }
    let best = 0, lag = 0, before = 1, falling = true;
    for (let l = 3; l <= 50; l++) {
      let c = 0; for (let i = l; i < BEAT; i++) c += e[i] * e[i - l];
      c /= all * (1 - l / BEAT);
      if (falling && c > before) falling = false;
      // A longer one only when it is clearly better: twice the time repeats as well.
      if (!falling && c > best + 0.08) { best = c; lag = l; }
      before = c;
    }
    return lag ? { depth: clamp((best - 0.25) / 0.5) * clamp(Math.sqrt(all / BEAT) / 0.18), hz: 1 / (lag * FINE) } : { depth: 0, hz: 0 };
  }

  window.oversampleLineParticles = { SHAPES, FILLED, WINDOW, BEAT, shapeOf, roundness, beat };
})();
