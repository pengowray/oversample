// The parts that the styles of the Line drawing box have in common: strokes,
// particles, drops, marks and textures.
(function () {
  const PARTICLE = window.oversampleLineParticles;
  const { MARKS, SHAPES } = window.oversampleLineMarks;
  const { BINS, FINE, FRAMES, STEP, TAU, clamp, frac, lerp, now, smooth } = window.oversampleLineSound;
  const { heard } = window.oversampleLineRegions;
  const { NOISE, PULSES, STACK, START, TEX_BANDS, keep, shows, strokesIn, texturesAt,
    texturesDrawn } = window.oversampleLineMoment;

  // ---- lines ------------------------------------------------------------
  const css = (rgb, a) => `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${a})`;
  const dash = (g, st, k) => { g.setLineDash(st.dots > 0.25 ? [lerp(14, 0.4, st.dots) * k, lerp(3, 5.5, st.dots) * k] : []); g.lineCap = st.dots > 0.25 ? 'round' : 'butt'; };

  const GROUND = '#101010'; // .pip-box: also in `onGround`
  // Mixed with the ground, not see-through: joined strokes lie over each other.
  const onGround = (rgb, a) => css(rgb.map((c) => lerp(16, c, clamp(a))), 1);

  // ---- strokes ----------------------------------------------------------
  // By direction. Under an octave in a second is level.
  // Clicks and falling strokes have the colours of Clicks and Tones in Echo separation (`STYLE` in
  // source_layers/overlay.rs). Rising ones are not violet, because that is the colour of echo there.
  const STROKES = { up: [255, 95, 190], down: [0, 229, 255], level: [236, 236, 240], click: [255, 205, 50] };
  const strokeKind = (s) => (s.click ? 'click' : s.rise > 0.14 ? 'up' : s.rise < -0.14 ? 'down' : 'level');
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
  // Which particles a small box has (`few`): in each 0.2 s and each 1/16 of the
  // frequency axis the first one, so that they don't cover each other. It is chosen
  // where they start, not where they are now, or some would blink.
  const FEW_BANDS = 16;
  const ofATime = (m) => m.click || m.shape === 'start' || m.shape === 'pulses';
  function markFew(v, c, t, list) {
    const cell = (m) => `${Math.floor(m.at * FEW_BANDS)}|${ofATime(m)}`, taken = new Set(c % 2 ? born(v, c - 1, t).filter((m) => m.few).map(cell) : []);
    for (const m of [...list].sort((p, q) => p.k - q.k || q.level - p.level)) { const at = cell(m); m.few = !taken.has(at); taken.add(at); }
  }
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
      f = { T: texturesAt(v, k * STEP), round: S.cleanAt((k + 0.5) * STEP) || 0, beat, loud: S.loud(k % FRAMES), wide: S.wide[k % FRAMES],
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
        for (const b of tops) {
          const q = b / BINS, { T, ...f } = frameAt(k), level = S.level(k, b);
          list.push({ ...f, k, b, born: k * STEP, at: q, off: q - on, level, click: s.click, kind: strokeKind(s), way: s.click ? 0 : Math.sign(s.rise) * Math.sqrt(clamp(Math.abs(s.rise) / 1.5)),
            sudden: ok(k - 3) ? clamp(2.5 * (level - S.level(k - 3, b))) : 0, shape: PARTICLE.shapeOf({ stack: T(STACK, q), pulses: T(PULSES, q), noise: T(NOISE, q), start: T(START, q) }, f.round, s.click) });
        }
      }
    }
    markFew(v, c, t, list); S.use(t);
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
    // A small box has fewer, large enough for their shapes to be seen.
    if (z < 0.7) list = list.filter((m) => m.few);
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
  // noise and the rest): see `ofATime`.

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
      return { much, lines, music: MARKS[i].id === 'music' };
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

  // ---- tone and noise ---------------------------------------------------
  // Lines that are not equally strong everywhere, and dots, are drawn in LEVELS
  // strengths, the faintest first: a list with a path for each strength that is
  // used, and gaps for the others.
  const LEVELS = 6, pathOf = (list, k) => (list[k] ||= new Path2D());
  // A line through points [x, y, how strong]. It is broken where there is `null`.
  function faded(points) {
    const out = []; let was = -1;
    points.forEach((q, i) => {
      if (!q) { was = -1; return; }
      const [x, y, much] = q, k = Math.min(LEVELS - 1, Math.floor(clamp(much) * LEVELS));
      const p = pathOf(out, k);
      if (k !== was) { const o = points[i - 1]; if (was >= 0 && o) p.moveTo(o[0], o[1]); else p.moveTo(x, y); }
      p.lineTo(x, y); was = k;
    });
    return out;
  }
  const strokeFaded = (g, paths, rgb, alpha, path = (p) => p) => paths.forEach((p, k) => { g.strokeStyle = css(rgb, (alpha * (k + 1)) / LEVELS); g.stroke(path(p)); });
  // A dot at x, y, `long` along x. Below half a level there is none.
  const grain = (paths, much, [x, y], [x1, y1]) => { const k = Math.min(LEVELS, Math.round(much * LEVELS)) - 1; if (k >= 0) { const p = pathOf(paths, k); p.moveTo(x, y); p.lineTo(x1, y1); } };
  // ---- the sound's own frequencies --------------------------------------
  // The colours of the app's frequency flags (`RESISTOR_BANDS` in colors.rs), one for
  // each digit, here light enough for a thin line on the ground.
  const BAND_RGB = [[118, 118, 118], [186, 112, 56], [255, 62, 56], [255, 160, 20], [255, 238, 40], [48, 196, 76], [72, 124, 255], [190, 88, 255], [168, 168, 168], [255, 255, 255]];
  // The digit of the recording's frequency where the sound S has `hz`, or -1 below the
  // first flag. The spectrogram has a flag for each kHz, and for each 10 kHz of high sound.
  const bandOf = (S, hz) => { const n = Math.floor((S.slower * hz) / (S.axis * S.slower > 1 ? 10000 : 1000)); return n < 1 ? -1 : n % 10; };
  // Every peak of the spectrum from t0 to t1, joined to the one it goes on as: a held
  // pitch is one line, a voice has a line for each harmonic, and noise is short pieces,
  // each at the time and frequency where the sound had it and as long as it lasted.
  // `place(time, p)` gives x and y. `strength(share, level, time)` is 0 to 1. The result
  // has paths by flag colour (-1 for all without `flags`) and strength.
  function heardPaths(S, t0, t1, flags, place, strength) {
    const out = new Map(), add = (hz, much, a, b) => { const k = Math.min(LEVELS, Math.round(much * LEVELS)) - 1; if (k < 0) return; const d = flags ? bandOf(S, hz) : -1; if (!out.has(d)) out.set(d, []); const path = pathOf(out.get(d), k); path.moveTo(...a); path.lineTo(...b); };
    const first = Math.max(0, Math.floor(t0 / STEP) - 1), last = Math.floor(t1 / STEP), came = new Map();
    for (let k = first; k <= last; k++) {
      const from = S.peaks(k), to = S.peaks(k + 1), on = S.links(k), next = new Map();
      from.forEach(([b, , share, hz], i) => {
        const level = S.level(k, Math.round(b)), p = b / BINS;
        if (on[i] >= 0) {
          next.set(on[i], true); const q = to[on[i]], p1 = q[0] / BINS, level1 = S.level(k + 1, Math.round(q[0]));
          // In pieces of 2 ms, as strong as the sound was then.
          for (let n = 0; n < 5; n++) {
            const a = (k + 0.5 + n / 5) * STEP, z = a + STEP / 5; if (a < t0 || z > t1) continue;
            const f = (n + 0.5) / 5, much = strength(lerp(share, q[2], f), lerp(level, level1, f), (a + z) / 2); if (much > 0.08) add(lerp(hz, q[3], f), much, place(a, lerp(p, p1, n / 5)), place(z, lerp(p, p1, (n + 1) / 5)));
          }
        } else if (!came.has(i)) {
          // Heard in this frame alone: a dot in its loudest 2 ms.
          let at = 0, most = -200; for (let n = 0; n < 5; n++) { const v = S.fineAt(Math.round((k * STEP) / FINE) + n); if (v > most) { most = v; at = n; } }
          const a = k * STEP + at * FINE, z = a + FINE; if (a < t0 || z > t1) return;
          const much = strength(share, level, a); if (much > 0.08) add(hz, much, place(a, p), place(z, p));
        }
      });
      came.clear(); for (const i of next.keys()) came.set(i, true);
    }
    return out;
  }
  // The flag with most of the sound at time t, and how far it leads the next one, 0 to
  // 1. It is of the last frames, the newest and loudest most, as `pitch` is. When two
  // frequencies are equally strong the lead is 0, so a colour that is as strong as
  // the lead fades out and the next one fades in.
  function strongest(S, t) {
    const x = Math.max(0, t / STEP - 0.5), i = Math.floor(x), sum = new Float64Array(11); let first = 10, lead = 0;
    for (const [k, part] of [[i, 1 - x + i], [i + 1, x - i]]) {
      const own = new Float64Array(11); let w = 1e-9;
      for (let a = 0; part > 0 && a < 25 && k >= a && S.done[(k - a) % FRAMES] === k - a; a++) {
        const q = (S.loud((k - a) % FRAMES) ** 2 + 0.003) * 0.78 ** a; w += q;
        for (const [, , share, hz] of S.peaks(k - a)) own[(bandOf(S, hz) + 11) % 11] += q * share * share;
      }
      for (let d = 0; d < 11; d++) sum[d] += (part * own[d]) / w;
    }
    for (let d = 0; d < 11; d++) if (sum[d] > sum[first]) first = d;
    lead = sum[first]; for (let d = 0; d < 11; d++) if (d !== first) lead = Math.min(lead, sum[first] - sum[d]);
    return [first === 10 ? -1 : first, smooth(clamp(lead / 0.6))];
  }
  // The stronger a piece is, the more it has of its flag's colour.
  const flagged = (rgb, d, much) => (d < 0 ? rgb : rgb.map((x, i) => Math.round(lerp(x, BAND_RGB[d][i], much))));
  // `from`: only those of this strength and more.
  const strokeHeard = (g, heard, rgb, alpha, from = 0) => { for (const [d, paths] of heard) paths.forEach((p, k) => { if (k + 1 <= from) return; g.strokeStyle = css(flagged(rgb, d, smooth((k + 1) / LEVELS)), (alpha * (k + 1)) / LEVELS); g.stroke(p); }); };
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

  window.oversampleLineParts = { css, dash, GROUND, onGround, STROKES, strokeKind, drawStrokes, particlesAt,
    gone, drawParticles, ofATime, dropPaths, drawDrops, markPaths, drawMarks, aroundRing,
    dropsAround, faded, pathOf, LEVELS, strokeFaded, BAND_RGB, bandOf, strongest, heardPaths, strokeHeard, flagged, grain, TALL, SLOT_T, texturesAround, overtones };
})();
