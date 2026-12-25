// The five styles of the Line drawing box: Rings + Traces, Rings, Traces,
// Strokes and Scope. Each draws the moment t of the box `v` in W x H px, and
// `z` is the size of the box for the widths of lines.
(function () {
  const { BINS, FINE, FRAMES, STEP, TAU, clamp, frac, lerp, now, orbit, slowBeat, smooth, wave } = window.oversampleLineSound;
  const { PLAIN } = window.oversampleLineRegions;
  const { NOISE, PULSES, STACK, START, TEX_BANDS, details, halfOf, keep, moved, past, shows,
    strokesIn, styleAt, texturesDrawn } = window.oversampleLineMoment;
  const { GROUND, SLOT_T, STROKES, TALL, aroundRing, css, dash, drawDrops, drawMarks,
    drawParticles, drawStrokes, drawDust, dropPaths, dropsAround, faded, gone, grain, markPaths, ofATime, onGround,
    overtones, particlesAt, softened, strokeFaded, BAND_RGB, bandOf, banded, dashed, strokeKind, texturesAround, twice } = window.oversampleLineParts;

  // The lines of one ring, as paths of radius about 1, its dots and its marks.
  // The textures change the line where they are heard: noise makes it follow the
  // sound's own waveform more, pulses break it in the pauses between them, a
  // stack of harmonics adds lines beside it (`overtones`), and a start is a
  // stroke across it.
  function ringPaths(v, st, t, points) {
    const D = details(v, t, "time"), w = wave(v.sound, t), T = texturesAround(v, t), out = [];
    const over = overtones(D), starts = new Path2D(), xy = (u, r) => { const q = TAU * u + Math.PI / 2; return [Math.cos(q) * r, Math.sin(q) * r]; };
    // Tone or noise: a smooth line, or a faint one in dust.
    const lines = shows(v, 'tone') ? [] : null, S = v.sound, strong = shows(v, 'x-strong'), solid = lines && strong ? dashed(D, 32) : (u) => [u, 0], dashes = [];
    const high = (u) => { const k = Math.max(0, Math.floor((t - frac(3 * t - u) / 3) / STEP)); return S.done[k % FRAMES] === k ? bandOf(S.peak[k % FRAMES]) : -1; }, hued = shows(v, 'x-ring');
    for (let s = 0; s < st.strands; s++) {
      const p = new Path2D(), line = lines && smoothed(st, s, D, T, w, points, strong), list = [], hues = []; let on = false;
      for (let i = 0; i <= points; i++) {
        const u = i / points, r = line ? line[i % points] : 1 + 0.42 * st.f(u, s, D) + 0.22 * (st.wave + 1.2 * smooth(T(NOISE, u))) * D.loud * w(u);
        const pause = T(PULSES, u) > 0.45 && D.grain(u) < -0.05;
        if (line) {
          const cell = pause ? null : solid(u % 1), d = hued ? high(u) : -1, hue = d < 0 ? 0 : D.tidy(u);
          // A dash is as far out as its middle: a dot, not a piece of the wave.
          const q = cell && xy(u, lerp(r, line[Math.round(cell[0] * points) % points], smooth(clamp(cell[1] / 0.3))));
          list.push(cell && !cell[1] ? [...q, strong ? 1 - hue : 1 - 0.7 * D.rough(u)] : null); dashes.push(cell && cell[1] ? [...q, 1] : null);
          if (hued) hues.push(cell ? [...q, hue, d] : null);
        }
        else if (pause) on = false; else { p[on ? "lineTo" : "moveTo"](...xy(u, r)); on = true; }
        if (s) continue;
        if (T(STACK, u) > 0.35) for (const o of over) { o.path.moveTo(...xy((i - 0.6) / points, r + 0.5 * o.up)); o.path.lineTo(...xy((i + 0.6) / points, r + 0.5 * o.up)); }
      }
      out.push(line ? faded(list) : p);
      if (line) lines.push(line);
      if (hued) (out.hues ||= []).push(...banded(hues));
    }
    if (dashes.length) out.dashes = faded(dashes);
    if (lines && shows(v, 'x-dust')) out.dust = dustAround(v, D, lines, t, xy);
    for (let i = 0; i < SLOT_T; i++) { const x = T(START, i / SLOT_T); if (x > 0.5 && x >= T(START, (i - 1) / SLOT_T) && x > T(START, (i + 1) / SLOT_T)) { starts.moveTo(...xy(i / SLOT_T, 1 - 0.16 * x)); starts.lineTo(...xy(i / SLOT_T, 1 + 0.3 * x)); out.starts = starts; } }
    out.overtones = over;
    out.drops = dropPaths(st, D, dropsAround(st));
    out.marks = markPaths(st, D, aroundRing(TALL), TALL / TAU);
    return out;
  }

  // The radius of a ring's line at each of its points. Where the sound is a clean
  // tone, the bends shorter than SOFT_U of the way around are small.
  const SOFT_U = 0.09;
  function smoothed(st, s, D, T, w, points, strong) {
    const r = Float32Array.from({ length: points }, (_, i) => { const u = i / points; return 1 + 0.42 * st.f(u, s, D) + 0.22 * (st.wave + 1.2 * smooth(T(NOISE, u))) * D.loud * (1 - 0.85 * D.tidy(u)) * w(u); });
    const soft = softened(r, Math.round(SOFT_U * points));
    return r.map((x, i) => lerp(x, soft[i], 0.8 * Math.max(D.tidy(i / points), strong ? 0.8 * D.rough(i / points) : 0)));
  }
  // The dust of a ring where the sound is noise: GRAINS samples of the sound (half
  // of them in the older rings), each at its own time and as far from the line as
  // `grainAt` says. A ring of several strands has each grain once.
  const GRAINS = 1440, SPREAD = 0.14;
  function dustAround(v, D, lines, t, xy) {
    const out = [], points = lines[0].length;
    for (let i = 0; i < GRAINS; i += points < 600 ? 2 : 1) {
      const u = i / GRAINS, much = D.rough(u), back = frac(3 * t - u); if (much < 0.05) continue;
      const far = v.sound.grainAt(t - back / 3), r = lines[(i >> 1) % lines.length][Math.floor(u * points)] + (SPREAD * lerp(0.5, 1, much) * far) / (1 + 0.25 * Math.abs(far));
      grain(out, much * clamp((1 - back) / 0.1), xy(u, r), xy(u + 0.0034, r));
    }
    return out;
  }
  // The dust of a line of Traces: a grain for each frequency of each spectrum in
  // the 1/9 s before it, over the line where the sound was louder than its mean in
  // that time, and under it where it was quieter. What the frequencies around it do
  // too is left out: a voice that gets louder is not noise.
  function dustAlong(S, D, line, t) {
    const out = [], much = D.rough(0), rows = [], mean = new Float32Array(BINS); let sum = 1e-6;
    if (much < 0.05) return out;
    for (let k = Math.floor(t / STEP); k > 0 && t - k * STEP < 1 / 9; k--) {
      const age = t - k * STEP, w = smooth(clamp(age / 0.03)) * smooth(clamp((1 / 9 - age) / 0.04));
      if (w > 0 && S.done[k % FRAMES] === k) { rows.push([k, w]); sum += w; for (let b = 0; b < BINS; b++) mean[b] += w * S.level(k, b); }
    }
    for (let b = 0; b < BINS; b++) mean[b] /= sum;
    for (const [k, w] of rows) {
      const d = mean.map((m, b) => S.level(k, b) - m);
      // Low frequencies have the same value at several places: one grain for all.
      for (let b = 6, to; b < BINS - 6; b = to) {
        for (to = b + 1; to < BINS - 6 && d[to] === d[b]; to++);
        const loud = much * w * smooth(clamp((mean[b] - 0.12) / 0.35)); if (loud < 0.05) continue;
        // Within its places it is nearer the side that is louder.
        const u = ((b + to - 1) / 2 + (to - b) * clamp(2 * (d[to] - d[b - 1]), -0.5, 0.5)) / (BINS - 1), at = line[Math.round(u * (line.length - 1))]; if (!at) continue;
        let around = 0; for (let i = -6; i <= 6; i++) around += d[b + i] / 13;
        const y = at[1] - 1.2 * (d[b] - around);
        grain(out, loud, [u, y], [u + 0.0026, y]);
      }
    }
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
      paths.forEach((p, s) => { const a = faint * alpha * (s ? 0.75 : 1); if (Array.isArray(p)) strokeFaded(g, p, st.rgb, a); else { g.strokeStyle = css(st.rgb, a); g.stroke(p); } });
      if (paths.dashes) { g.save(); g.setLineDash([]); g.lineCap = 'round'; g.lineWidth = (Math.max(width, dots ? 2.5 : 0) * z) / r; strokeFaded(g, paths.dashes, st.rgb, faint * alpha); g.restore(); }
      if (dots && paths.hues) { const was = g.lineWidth; g.lineWidth = was * 1.35; for (const [d, p] of paths.hues) strokeFaded(g, p, BAND_RGB[d], faint * alpha); g.lineWidth = was; }
      if (dots && paths.dust) drawDust(g, paths.dust, st.rgb, faint * alpha, (0.6 + 0.5 * z) / r);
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
        // In `both` the rings show tone or noise.
        const clean = !plain && shows(v, 'tone'), calm = clean ? 1 - 0.85 * D.tidy(0) : 1;
        // Pulses break the line, into shorter pieces the faster they are.
        const cuts = clamp(3 * D.throb.humps, 24, 90), over = [], solid = shows(v, 'tone') && shows(v, 'x-strong') && (!plain || shows(v, 'x-both')) ? dashed(D, 90) : () => true;
        // The strongest frequencies: up to 3 peaks that stand out from those around them.
        const peaks = []; if (shows(v, 'x-trace')) {
          for (let b = 2; b < BINS - 2; b++) { const x = S.level(row, b); if (x > 0.35 && x >= S.level(row, b - 1) && x > S.level(row, b + 1)) { let m = 0; for (let i = -16; i <= 16; i++) m += S.level(row, clamp(b + i, 0, BINS - 1)) / 33; const out = smooth(clamp((x - m - 0.12) / 0.2)); if (out > 0.1) peaks.push([x * out, b / (BINS - 1), out]); } }
          peaks.sort((p, q) => q[0] - p[0]); peaks.length = Math.min(3, peaks.length);
        }
        const hues = [], hill = [];
        for (let s = 0; s < (plain ? 1 : Math.min(st.strands, 4)); s++) {
          const p = new Path2D(), fill = s ? null : new Path2D(), list = []; let on = false;
          for (let i = 0; i <= points; i++) {
            const u = i / points, b = u * (BINS - 1), bi = Math.floor(b), sp = lerp(S.level(row, bi), S.level(row, Math.min(BINS - 1, bi + 1)), b - bi), fade = smooth(clamp(Math.min(u, 1 - u) / 0.06));
            const y = -fade * (sp ** 1.6 * lerp(0.35, 1, D.loud) + (plain ? 0 : 0.34 * st.f(u, s, D) * lerp(0.35, 1, sp) * calm) + (0.1 * st.wave + 0.22 * T(NOISE, u) * sp) * D.loud * calm * w(u));
            const pause = (sp > 0.25 && T(PULSES, u) > 0.45 && frac(u * cuts) < 0.4) || !solid(u);
            if (!s && peaks.length) { const much = Math.max(...peaks.map((q) => q[2] * smooth(clamp((0.05 - Math.abs(u - q[1])) / 0.025)))), d = bandOf(u); hues.push([u, y, much, d]); if (much > 0.08 && d >= 0) hill.push([u, y, much, d]); }
            if (clean) list.push(pause ? null : [u, y, 1 - 0.7 * D.rough(0) * smooth(clamp((sp - 0.15) / 0.3))]);
            if (pause) on = false; else { p[on ? "lineTo" : "moveTo"](u, y); on = true; }
            if (!s) { fill.lineTo(u, y); if (sp > 0.25 && T(STACK, u) > 0.4) over.push([u, y]); }
          }
          if (fill) { fill.lineTo(1, 1); fill.lineTo(0, 1); }
          lines.push({ p: clean ? faded(list) : p, fill });
          if (hues.length) { lines.hues = banded(hues); lines.hills = hill; }
          if (clean && !s) lines.dust = dustAlong(S, D, list, tk);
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
        const a = (1 - depth) ** 0.9 * (s ? 0.6 : 1);
        if (Array.isArray(line.p)) strokeFaded(g, line.p, c.st.rgb, a, place); else { g.strokeStyle = css(c.st.rgb, a); g.stroke(place(line.p)); }
      });
      if (c.lines.hills && back < 14) for (const [u, y, much, d] of c.lines.hills) { const n = live ? 360 : 220, p = new Path2D(); p.rect(u - 0.5 / n, y, 1.05 / n, Math.max(0, -y)); g.fillStyle = css(BAND_RGB[d], 0.4 * much * (1 - depth) ** 2); g.fill(place(p)); }
      if (c.lines.hues) { const was = g.lineWidth; g.lineWidth = was * 1.3; for (const [d, p] of c.lines.hues) strokeFaded(g, p, BAND_RGB[d], (1 - depth) ** 0.9, place); g.lineWidth = was; }
      if (c.lines.dust && back < 14) drawDust(g, c.lines.dust, c.st.rgb, clamp((14 - back) / 5) * (1 - depth) ** 1.2, 0.6 + 0.5 * z, place);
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
  // calls, and how far that has moved. The rings are above the traces in a box of
  // any shape (the user's choice), and drawn last: the ground under a trace would
  // cut a piece out of them.
  function both(g, W, H, v, t, z) {
    const size = Math.min(W, H * (shows(v, 'x-size') ? 0.9 : 0.72));
    traces(g, W, H, v, t, z, true, [0, W, H * 0.955, H * 0.36, H * 0.15]);
    rings(g, W, H, v, t, z, [W / 2, size * 0.47, size], true);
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
        const D = details(v, tk, "time"), o = orbit(S, tk, points), p = new Path2D(), list = [];
        for (let i = 0; i < points; i++) {
          const x = o[2 * i], y = o[2 * i + 1], q = 1 + 0.45 * st.f(Math.atan2(y, x) / TAU + 0.5, 0, D);
          list.push([x * q, y * q, 1]); p.lineTo(x * q, y * q);
        }
        // Tone or noise: the figure of a clean tone is a line, that of noise dots. The
        // loudness of a place along it is how far out it is.
        const u = frac(3 * tk), much = shows(v, 'tone') && shows(v, 'x-scope') ? D.rough(u) : 0, far = (f) => { const i = 2 * Math.round(clamp(f) * (points - 1)); return Math.hypot(o[i], o[i + 1]); };
        const solid = dashed({ rough: () => much, env: far, grain: (f) => 0.3 * (far(f) - 0.5) }, 60), dotted = much >= 0.1 ? faded(list.map((q, i) => (solid(i / points) ? q : null))) : null;
        const digit = shows(v, 'x-ring') && S.measured(tk) ? bandOf(S.peak[Math.floor(tk / STEP) % FRAMES]) : -1, rgb = digit < 0 ? st.rgb : st.rgb.map((x, i) => Math.round(lerp(x, BAND_RGB[digit][i], D.tidy(u))));
        c = { st, p, dotted, rgb, size: lerp(0.35, 1, D.loud), spot: D.spot, drops: j ? null : dropPaths(st, D, dropsAround(st)), marks: j ? [] : markPaths(st, D, aroundRing(0.42), 0.42 / TAU) }; if (j) keep(v, `s${k}`, tk, c);
      }
      const { st } = c, age = j ? (t - tk) / (KEEP * GAP) : 0, fade = j ? 0.5 * Math.max(0, 1 - age) ** 1.7 : 1, r = R * c.size * (1 + 0.35 * age);
      twice(st.split, (sx, sy, faint) => {
        g.save(); g.translate(0.8 * sx * r, -0.8 * sy * r);
        g.strokeStyle = css(c.rgb, (faint * fade) / st.copies ** 0.35);
        for (let n = 0; n < st.copies; n++) {
          g.save(); g.rotate((TAU * n) / st.copies + 0.35 * c.spot[0]);
          let q = r; if (st.copies > 1) { g.translate(r * 0.28, 0); q *= 0.78; }
          g.scale(q, q); dash(g, st, z / q); g.lineWidth = (Math.max(c.dotted ? 2.4 : 0, Math.min(4, st.width)) * (j ? 0.7 : 1) * z) / q;
          if (c.dotted) { g.setLineDash([]); g.lineCap = 'round'; for (const p of c.dotted) if (p) g.stroke(p); } else g.stroke(c.p); g.restore();
        }
        if (c.drops) { g.scale(r, r); drawDrops(g, st, c.drops, faint * fade, z / r); drawMarks(g, st, c.marks, faint * fade, z / r); }
        g.restore();
      });
    }
    g.restore();
  }

  window.oversampleLineStyles = { rings, strokes, both, traces, scope };
})();
