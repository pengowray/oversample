// The Line drawing box (src/components/pip/drawing.rs): moving line
// drawings of what BirdNET+ V3.0 hears. Made in research/latent-decode, where
// the README has what the regions are and why each has its shape.
//
// The files, in the order they are loaded in (index.html). Each puts what the
// later ones use in a `window.oversampleLine...` of its own:
//   line-marks.js      a shape for each uncommon kind of sound
//   line-particles.js  the shapes of the particles
//   line-sound.js      what is measured in the sound
//   line-regions.js    the kinds of line, and the one that a reading gives
//   line-moment.js     what is known about a moment: its line, movement, strokes
//                      and textures
//   line-parts.js      strokes, particles, drops, marks and textures, drawn
//   line-music.js      notes and beats
//   line-strokes.js    strokes and textures over time and frequency: the Strokes
//                      style, and the picture of the Abstract view
//   line-styles.js     the other four styles
//   line-drawing.js    the box
//
// The Abstract view (src/abstract_view) is a main view, not a box. It sends sound
// and readings the same way, with an object of its own as `el`, and calls:
//   oversampleLineDrawing.abstract(el, g, t0, t1, place, off)
//                                                   draw t0 to t1, 2.5 s at most, with `g`
//                                                   (`abstract` in js/line-strokes.js)
//
// The box calls, each with its element:
//   oversampleLineDrawing.start(el, key, rate, first, late, axis, slower)
//                                                   another sound: forget the last one. `first`
//                                                   is the first piece there will be. A moment
//                                                   without a reading uses the last one of the
//                                                   `late` moments before it. The axis of
//                                                   frequencies is 100 Hz to 15 kHz, times
//                                                   `axis`, and the sound is `slower` times
//                                                   slower than the recording
//   oversampleLineDrawing.sound(el, piece, samples) 0.1 s of sound, the piece'th from the start
//   oversampleLineDrawing.readings(el, first, w)    VALUES numbers for each 1/3 s from `first` on
//                                                   (Table::details in oversample-ipc/src/
//                                                   moments.rs): NaN not read yet, all 0
//                                                   no sound
//   oversampleLineDrawing.layers(el, m, strokes, textures)
//                                                   what the model's earlier layers have of
//                                                   the 1/3 s number m: STROKE numbers for each
//                                                   stroke, and TEX for each half
//   oversampleLineDrawing.music(el, notes, beats)   the notes around the moment, 4 numbers
//                                                   each: MIDI number, start and end in s, how
//                                                   sure; and 2 numbers for each beat: when, and
//                                                   1 for the first of a bar. null: not known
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
  const { Sound, clamp } = window.oversampleLineSound;
  const { VALUES } = window.oversampleLineRegions;
  const { both, rings, scope, traces } = window.oversampleLineStyles;
  const { strokes, abstract: drawAbstract, MARGIN_S } = window.oversampleLineStrokes;

  // ---- the box ----------------------------------------------------------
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

  function start(el, key, rate, first = 0, late = 6, axis = 1, slower = 1) {
    let v = views.get(el);
    if (v && v.key === key) return;
    if (!v) views.set(el, (v = {}));
    if (v.canvas) v.canvas.width = 0;
    Object.assign(v, { key, sound: new Sound(rate, first, axis, slower), shares: new Map(), layers: new Map(), notes: null, beats: null, kept: new Map(), late, t: -1, style: '', off: NONE, offText: '', drawnAt: 0, dirty: true });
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

  // Only the newest lines have them, which are not kept.
  function music(el, notes, beats) {
    const v = views.get(el);
    if (!v) return;
    v.notes = notes && Array.from({ length: notes.length / 4 }, (_, i) => { const [midi, a, b, sure] = notes.subarray(4 * i, 4 * i + 4); return { midi, a, b, sure }; });
    // aubio doesn't know the first beats of the bars: its beats are all the same.
    const bars = beats && beats.some((x, i) => i % 2 && x);
    v.beats = beats && Array.from({ length: beats.length / 2 }, (_, i) => ({ at: beats[2 * i], size: !bars ? 1 : beats[2 * i + 1] ? 1.25 : 0.7 }));
    v.dirty = true;
  }

  // The box's own canvas, from its first picture on.
  function addCanvas(el, v) {
    if (v.canvas) return;
    v.canvas = document.createElement('canvas');
    el.append(v.canvas);
    v.seen = new ResizeObserver(() => { v.dirty = true; });
    v.seen.observe(el);
  }

  function frame(el, t, style, off = '') {
    const v = views.get(el);
    if (!v) return;
    addCanvas(el, v);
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
    addCanvas(el, v);
    choose(v, style, off);
    for (let i = 0; i < 20 * v.sound.windows.length && !v.sound.measure(t); i++);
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
    v.now = t;
    DRAW[style](g, W, H, v, t, clamp(Math.min(W, H) / 420, 0.45, 1.2));
    for (const k of v.kept.keys()) { if (v.kept.size <= 100) break; v.kept.delete(k); }
  }

  // Draws a part of the Abstract view. False while the sound for it is not all
  // measured: each call measures a slice (js/line-sound.js), and the last one
  // draws.
  function abstract(el, g, t0, t1, place, off = '') {
    const v = views.get(el);
    if (!v) return false;
    choose(v, 'abstract', off);
    if (!v.sound.measure(t1 + MARGIN_S, false)) return false;
    drawAbstract(g, v, t0, t1, place);
    return true;
  }

  function dispose(el) {
    const v = views.get(el);
    if (v?.canvas) { v.seen.disconnect(); v.canvas.remove(); }
    views.delete(el);
  }

  window.oversampleLineDrawing = { start, sound, readings, layers, music, frame, picture, abstract, dispose };
})();
