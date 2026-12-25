// The five styles of the Line drawing box: Rings + Traces, Rings, Traces,
// Strokes and Scope. Each draws the moment t of the box `v` in W x H px, and
// `z` is the size of the box for the widths of lines.
(function () {
  const { BINS, FINE, FRAMES, STEP, TAU, clamp, frac, lerp, now, orbit, smooth, wave } = window.oversampleLineSound;
  const { PLAIN } = window.oversampleLineRegions;
  const { NOISE, PULSES, STACK, START, TEX_BANDS, details, halfOf, keep, moved, past, shows,
    strokesIn, styleAt, texturesDrawn } = window.oversampleLineMoment;
  const { isNote, noteBumps, noteLines, swellAt } = window.oversampleLineMusic;
  const { GROUND, SLOT_T, STROKES, TALL, aroundRing, css, dash, drawDrops, drawMarks,
    drawParticles, drawStrokes, dropPaths, dropsAround, faded, gone, grain, markPaths, ofATime, onGround,
    overtones, particlesAt, strokeFaded, BAND_RGB, bandOf, strongest, heardPaths, strokeHeard, flagged, pathOf, LEVELS, strokeKind, texturesAround } = window.oversampleLineParts;

  const offNotes = (v, particles) => particles.filter((m) => !isNote(v, m.born, m.at));

  // The lines of one ring, as paths of radius about 1, its dots and its marks.
  // The textures change the line where they are heard: noise makes it follow the
  // sound's own waveform more, pulses break it in the pauses between them, a
  // stack of harmonics adds lines beside it (`overtones`), and a start is a
  // stroke across it. With "Tone or noise" the first two are only where it is quiet:
  // the sound's own frequencies have its noise and its pauses.
  function ringPaths(v, st, t, points) {
    const D = details(v, t, "time"), w = wave(v.sound, t), T = texturesAround(v, t), out = [];
    const over = overtones(D), starts = new Path2D(), xy = (u, r) => { const q = TAU * u + Math.PI / 2; return [Math.cos(q) * r, Math.sin(q) * r]; };
    // With the sound's own frequencies ("Tone or noise") the line is only there where
    // it is quiet. In separate calls it fades there, so each call is an arc.
    const S = v.sound, tone = shows(v, 'tone'), flags = shows(v, 'flags'), rest = (u) => 1 - 0.94 * st.apart * (1 - D.loudAt(u)), part = tone || st.apart > 0.01, plain = [];
    for (let s = 0; s < st.strands; s++) {
      const p = new Path2D(), list = []; let on = false; if (flags && !tone) plain.push(list);
      for (let i = 0; i <= points; i++) {
        const u = i / points, r = 1 + 0.42 * st.f(u, s, D) + 0.22 * (st.wave + 1.2 * smooth(T(NOISE, u))) * D.loud * w(u);
        const pause = T(PULSES, u) > 0.45 && D.grain(u) < -0.05;
        if (part || flags) list.push(pause ? null : [...xy(u, r), (tone ? 1 - D.loudAt(u) : 1) * rest(u)]);
        if (!part) { if (pause) on = false; else { p[on ? "lineTo" : "moveTo"](...xy(u, r)); on = true; } }
        if (s) continue;
        if (T(STACK, u) > 0.35) for (const o of over) { o.path.moveTo(...xy((i - 0.6) / points, r + 0.5 * o.up)); o.path.lineTo(...xy((i + 0.6) / points, r + 0.5 * o.up)); }
      }
      out.push(part ? faded(list.map((q) => (q && q[2] < 0.05 ? null : q))) : p);
    }
    // The region's shape without its small waves, which are not in the sound.
    const coarse = []; if (tone) for (let i = 0; i < 60; i++) { let v = 0; for (let n = -7; n <= 7; n++) v += st.bend(frac((i + n * 0.9) / 60 + 1), D) * (8 - Math.abs(n)); coarse.push(v / 64); }
    const shape = (u) => { const x = frac(u) * 60, i = Math.floor(x); return lerp(coarse[i % 60], coarse[(i + 1) % 60], x - i); };
    // Each frequency is as far out as it is over the pitch of the last quarter
    // second: a steady tone is a circle, a rising one goes out. Between two frames the
    // pitch is of the louder one most: a call after a silence starts with its own.
    const pitch = new Map(), pitchOf = (k) => { if (!pitch.has(k)) pitch.set(k, S.pitch(k)); return pitch.get(k); };
    const middle = (at) => { const x = Math.max(0, at / STEP - 0.5), k = Math.floor(x), a = (1 - x + k) * (S.loud(k % FRAMES) ** 2 + 0.003), b = (x - k) * (S.loud((k + 1) % FRAMES) ** 2 + 0.003); return (a * pitchOf(k) + b * pitchOf(k + 1)) / (a + b); };
    const teeth = tone ? pulseShape(S, st, t - 1 / 3, t) : null;
    if (tone) out.heard = heardPaths(S, t - 1 / 3, t, flags, (at, p) => { const u = frac(3 * at); return xy(u, 1 + 0.42 * shape(u) + teeth(at) + OCTAVES * (p - middle(at))); },
      (share, level, at) => smooth(clamp((share - 0.15) / 0.25)) * level ** 0.5 * D.loudAt(frac(3 * at)) * smooth(clamp(1.6 * S.fineLoud(Math.floor(at / FINE)) - 0.25)) * clamp((1 - 3 * (t - at)) / 0.1) * 1.25);
    // Without them the region's line has the colours, at each time that of the strongest.
    else if (flags) {
      out.heard = new Map(); const colour = Array.from({ length: 48 }, (_, i) => { const u = (i + 0.5) / 48; return D.loudAt(u) > 0.05 ? strongest(S, t - frac(3 * t - u) / 3) : [-1, 0]; });
      for (const line of plain) for (let i = 1; i <= points; i++) {
        const u = (i - 0.5) / points, [d, lead] = colour[Math.floor(u * 48)], k = Math.round(lead * D.loudAt(u) * rest(u) * LEVELS) - 1;
        if (d < 0 || k < 0 || !line[i] || !line[i - 1]) continue;
        if (!out.heard.has(d)) out.heard.set(d, []); const p = pathOf(out.heard.get(d), k); p.moveTo(line[i - 1][0], line[i - 1][1]); p.lineTo(line[i][0], line[i][1]);
      }
    }
    for (let i = 0; i < SLOT_T; i++) { const x = T(START, i / SLOT_T); if (x > 0.5 && x >= T(START, (i - 1) / SLOT_T) && x > T(START, (i + 1) / SLOT_T)) { starts.moveTo(...xy(i / SLOT_T, 1 - 0.16 * x)); starts.lineTo(...xy(i / SLOT_T, 1 + 0.3 * x)); out.starts = starts; } }
    out.overtones = over;
    out.drops = dropPaths(st, D, dropsAround(st));
    out.marks = markPaths(st, D, aroundRing(TALL), TALL / TAU);
    return out;
  }

  // How far out each time of the ring is, 0 to about 0.5, from the pulses of the sound:
  // an insect's are teeth, a motor's are cogs, and clicks are spikes. Each is at the time
  // of its pulse, as long as the pulse and as high as the pulse is loud over its sides.
  function pulseShape(S, st, t0, t1) {
    if (st.teeth + st.cogs + st.spikes < 0.05) return () => 0;
    const list = S.pulses(t0, t1); let i = 0;
    return (at) => {
      while (i > 0 && at < list[i].a) i--;
      while (i < list.length - 1 && at > list[i].b) i++;
      const p = list[i]; if (!p || at <= p.a || at >= p.b) return 0;
      const h = clamp(p.size / 24), x = at < p.at ? (at - p.a) / (p.at - p.a) : (p.b - at) / (p.b - p.at);
      return h * (0.34 * st.teeth * x + 0.26 * st.cogs * smooth(clamp(4 * x - 1)) + 0.6 * st.spikes * x ** 3);
    };
  }

  // How surely each place of a line of Traces is a frequency that goes on, 0 to 1, from
  // the peaks of the spectrum over the 1/9 s before it: 1 where a peak goes back over all
  // of that time, or as far as the sound does, and where it has most of the sound, as a
  // call has from its start. A peak of noise is new every 20 or 30 ms. Places between two
  // peaks go with the peak on their side of the lowest place between them.
  function heldAlong(S, row, points) {
    const LONG = 11, last = S.peaks(row), life = last.map(() => 1), db = (b) => S.spec[(row % FRAMES) * BINS + b]; let on = last.map((_, i) => i), back = 1;
    // In dB, not in `loud`: that is 0 for all quiet sound, also for a hum that goes on.
    for (let k = row - 1; back < LONG && k >= 0 && S.done[k % FRAMES] === k && S.db[k % FRAMES] > S.db[row % FRAMES] - 12; k--) {
      back++; const links = S.links(k); on = on.map((i) => (i < 0 ? -1 : links.indexOf(i))); on.forEach((i, n) => { if (i >= 0) life[n]++; });
    }
    const held = new Float32Array(BINS).fill(1), order = last.map(([b, , share], i) => [Math.round(b), Math.max(clamp(life[i] / Math.max(5, back)), smooth(clamp((share - 0.5) / 0.3)))]).sort((p, q) => p[0] - q[0]);
    let from = 0; order.forEach(([b, much], i) => {
      const next = order[i + 1]; let cut = BINS; if (next) { cut = b; for (let n = b; n < next[0]; n++) if (db(n) < db(cut)) cut = n; }
      held.fill(much, from, cut); from = cut;
    });
    return Array.from({ length: points + 1 }, (_, i) => { const x = (i / points) * (BINS - 1), n = Math.min(BINS - 2, Math.floor(x)); return lerp(held[n], held[n + 1], x - n); });
  }
  // The tips of all peaks in the 1/9 s up to frame `row`, 3 dB high, each at its own
  // frequency and as high as it was: those of noise are loose pieces over and under the
  // line, and those of a tone lie on it. Of every second frame: two next to each other
  // have half of their sound in common.
  function looseTips(S, row) {
    const out = [], at = (k, b) => S.spec[(k % FRAMES) * BINS + b];
    for (let k = row - (row % 2); k > row - 11 && k >= 0; k -= 2) {
      if (S.done[k % FRAMES] !== k) continue;
      const high = lerp(0.35, 1, S.loud(k % FRAMES)), xy = (b) => [b / (BINS - 1), -high * smooth(clamp(Math.min(b, BINS - 1 - b) / (0.06 * BINS))) * S.level(k, b) ** 1.6];
      for (const [mid, db, share] of S.peaks(k)) {
        const top = Math.round(mid), much = smooth(clamp((share - 0.06) / 0.25)) * smooth(clamp((S.level(k, top) - 0.2) / 0.3)) * clamp((11 - row + k) / 4), n = Math.min(LEVELS, Math.round(0.9 * much * LEVELS)) - 1; if (n < 0) continue;
        let a = top, z = top; while (a > 0 && top - a < 8 && at(k, a - 1) > db - 3) a--; while (z < BINS - 1 && z - top < 8 && at(k, z + 1) > db - 3) z++;
        const path = pathOf(out, n); path.moveTo(...xy(a)); if (a === z) path.lineTo(xy(a)[0] + 1e-4, xy(a)[1]); for (let b = a + 1; b <= z; b++) path.lineTo(...xy(b));
      }
    }
    return out;
  }

  // How much further out than the ring the highest frequency is than the lowest.
  const OCTAVES = 0.9;
  const SWELL = 0.1;
  // Rings: the newest third of a second in the middle, the 3 s before it
  // around it. A ring lies to the side by how far the reading has moved since.
  // `at` is the middle and the size of the square it is in, `shared` whether
  // Traces are drawn too.
  function rings(g, W, H, v, t, z, at = [W / 2, H / 2, Math.min(W, H)], shared = false) {
    // In a small box the newest ring is larger, and the older ones grow less, so
    // that the outermost has the same size.
    const [X, Y, least] = at, part = lerp(0.25, 0.165, clamp((least - 60) / 140)), grown = 0.404 / part - 1;
    // The beat makes the whole figure larger and smaller: all rings at once,
    // and what lies on them.
    const S = v.sound, st = styleAt(v, t) || PLAIN, swell = swellAt(v, st, t); S.use(t);
    const R = least * part * (1 + SWELL * swell), m0 = Math.floor(t * 3), KEEP = shows(v, 'older') ? 9 : 0;
    const ring = (paths, st, r, alpha, width, [dx, dy] = [0, 0], dots = true, marks = 0) => {
      g.save(); g.translate(X + dx * 0.9 * R, Y - dy * 0.9 * R); g.scale(r, r); g.lineJoin = 'round'; dash(g, st, z / r); g.lineWidth = (width * z) / r;
      paths.forEach((p, s) => { const a = alpha * (s ? 0.75 : 1); if (Array.isArray(p)) strokeFaded(g, p, st.rgb, a); else { g.strokeStyle = css(st.rgb, a); g.stroke(p); } });
      if (dots && paths.heard) { g.save(); g.setLineDash([]); g.lineCap = 'round'; g.lineWidth = (clamp(width, 2.3, 3.2) * z) / r; strokeHeard(g, paths.heard, st.rgb, alpha); g.restore(); }
      if (dots) for (const o of paths.overtones) { g.lineWidth = z / r; g.strokeStyle = css(st.rgb, (0.25 + 0.6 * o.much) * alpha); g.stroke(o.path); }
      if (dots && paths.starts) { g.lineWidth = (1.6 * z) / r; g.strokeStyle = css(st.light, alpha); g.stroke(paths.starts); }
      if (dots) drawDrops(g, st, paths.drops, alpha, z / r);
      if (marks) drawMarks(g, st, paths.marks, marks, z / r);
      g.restore();
    };
    // The older rings lie where the marks are: they are fainter under a strong mark.
    const under = 1 - 0.6 * Math.max(0, ...st.marks.map((m) => m[1]));
    for (let j = KEEP; j >= 1; j--) {
      const m = m0 - j, end = (m + 1) / 3 - 0.001, age = t - end;
      if (m < 0 || age > 3) continue;
      let c = v.kept.get(`r${m}`);
      if (!c) { const st = past(v, end); if (!st) continue; c = { st, paths: ringPaths(v, st, end, 360) }; keep(v, `r${m}`, end, c); }
      const k = age / 3;
      const r = R * (1 + grown * k ** 0.8), [dx, dy] = moved(v, end, t);
      ring(c.paths, c.st, r, 0.72 * under * (1 - k) ** 1.5, c.st.width * (1 - 0.45 * k), [dx, dy], true, 0.45 * (1 - k) ** 3);
      g.save(); g.translate(X + dx * 0.9 * R, Y - dy * 0.9 * R); noteBumps(g, v, end, r, z, 0.8 * (1 - k) ** 1.5); g.restore(); S.use(t);
    }
    const a = now(S, t), paths = ringPaths(v, st, t, 600), r = R * lerp(0.86, 1.06, a.loud);
    // The particles go out with their ring: rising ones ahead of it, falling ones
    // behind it, level ones along it, clicks straight out.
    const ringOf = new Map(), withRing = (m) => {
      const i = Math.floor(3 * m.born), end = (i + 1) / 3 - 0.001; let o = ringOf.get(i); if (o) return o;
      o = end < t ? moved(v, end, t) : [0, 0]; ringOf.set(i, o); return o;
    };
    drawParticles(g, v, offNotes(v, particlesAt(v, t)).filter((m) => !shared || ofATime(m)), (m, age) => {
      const shift = withRing(m), e = gone(age, 0.45), far = 0.5 + 0.5 * m.sudden, along = m.click ? 0 : 1 - Math.abs(m.way);
      const q0 = TAU * frac(3 * m.born) + Math.PI / 2, q = q0 + TAU * 0.1 * e * along * far;
      const out = R * (1 + grown * (age / 3) ** 0.8 + e * ((m.click ? 0.45 : 0.42 * m.way) * far + 0.8 * m.off));
      return [X + 0.9 * shift[0] * R + Math.cos(q) * out, Y - 0.9 * shift[1] * R + Math.sin(q) * out];
    }, z, 1.1, 0.75);
    g.globalCompositeOperation = 'lighter'; ring(paths, st, r, 0.1 + 0.14 * a.loud, st.width * 4 + 3, [0, 0], false); g.globalCompositeOperation = 'source-over';
    ring(paths, st, r, 1, st.width + 0.4, [0, 0], true, 1);
    g.save(); g.translate(X, Y); noteBumps(g, v, t, r, z); g.restore();
  }

  // Traces: the spectrum nine times a second, the newest in front, bent by
  // the shape. Older lines lie to the side as in Rings.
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
        // Tone or noise: the line is there where its frequency goes on, and noise is loose
        // pieces around it. In `both` the rings show it.
        const clean = !plain && shows(v, 'tone'), held = clean ? heldAlong(S, row, points) : null;
        // Pulses break the line, into shorter pieces the faster they are.
        const cuts = clamp(3 * D.throb.humps, 24, 90), over = [], first = [];
        for (let s = 0; s < (plain ? 1 : Math.min(st.strands, 4)); s++) {
          const p = new Path2D(), fill = s ? null : new Path2D(), list = []; let on = false;
          for (let i = 0; i <= points; i++) {
            const u = i / points, b = u * (BINS - 1), bi = Math.floor(b), sp = lerp(S.level(row, bi), S.level(row, Math.min(BINS - 1, bi + 1)), b - bi), fade = smooth(clamp(Math.min(u, 1 - u) / 0.06));
            // Where a frequency goes on, the line is the sound's alone, and the waveform is
            // on it only at the frequencies that sound.
            const here = clean ? smooth(clamp((sp - 0.15) / 0.3)) : 1, calm = clean ? 1 - 0.85 * here * held[i] : 1;
            const y = -fade * (sp ** 1.6 * lerp(0.35, 1, D.loud) + (plain ? 0 : 0.34 * st.f(u, s, D) * lerp(0.35, 1, sp) * calm) + (0.1 * st.wave + 0.22 * T(NOISE, u) * sp) * D.loud * calm * here * w(u));
            const pause = sp > 0.25 && T(PULSES, u) > 0.45 && frac(u * cuts) < 0.4;
            if (clean) list.push(pause ? null : [u, y, 1 - here * (1 - smooth(held[i]))]);
            if (pause) on = false; else { p[on ? "lineTo" : "moveTo"](u, y); on = true; }
            if (!s) { first.push([u, y]); fill.lineTo(u, y); if (sp > 0.25 && T(STACK, u) > 0.4) over.push([u, y]); }
          }
          if (fill) { fill.lineTo(1, 1); fill.lineTo(0, 1); }
          lines.push({ p: clean ? faded(list) : p, fill });
          if (clean && !s) lines.loose = looseTips(S, row);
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
        // The tip of each clear peak, in the colour of its frequency: the clearer the
        // peak is over the rest of the sound, the stronger the colour.
        lines.tips = [];
        if (shows(v, 'flags')) for (const [b, , share] of S.peaks(row).slice(0, 4)) {
          const much = smooth(clamp((share - 0.3) / 0.4)), d = bandOf(b), at = Math.round((b / (BINS - 1)) * points), y = (i) => (first[i] ? first[i][1] : 0), p = new Path2D();
          if (much < 0.1 || d < 0) continue;
          let top = at; for (let i = at - 3; i <= at + 3; i++) if (y(i) < y(top)) top = i;
          let a = top, z = top; const reach = Math.ceil(0.014 * points); while (a > top - reach && y(a - 1) < 0.6 * y(top)) a--; while (z < top + reach && y(z + 1) < 0.6 * y(top)) z++;
          // From where the line comes over 0.6 of the peak to where it goes under it.
          const cut = (i, way) => { const n = i + way, x = Math.abs(i - top) < reach && y(n) > 0.6 * y(top) ? clamp((0.6 * y(top) - y(i)) / (y(n) - y(i))) : 0; return [(i + way * x) / points, lerp(y(i), y(n), x)]; };
          p.moveTo(...cut(a, -1)); for (let i = a; i <= z; i++) p.lineTo(i / points, y(i)); p.lineTo(...cut(z, 1));
          lines.tips.push({ p, d, much });
        }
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
      if (c.lines.loose && back < 14) { g.save(); g.setLineDash([]); g.lineCap = 'round'; g.lineWidth = 0.6 + 0.7 * z; strokeFaded(g, c.lines.loose, c.st.rgb, clamp((14 - back) / 5) * (1 - depth) ** 1.2, place); g.restore(); }
      if (c.lines.tips.length) { g.save(); g.setLineDash([]); g.lineCap = 'round'; g.lineWidth = Math.max(1.8 * z, g.lineWidth * 1.2); for (const o of c.lines.tips) { g.strokeStyle = css(BAND_RGB[o.d], o.much * (1 - depth) ** 0.9); g.stroke(place(o.p)); } g.restore(); }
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
    const light = (styleAt(v, t) || PLAIN).light, list = shows(v, 'notes') ? strokesIn(v, t - KEEP / RATE, t).filter((s) => !s.click && !isNote(v, s.mid, s.at)) : [];
    for (const s of list) { s.high = 0.9 * lerp(0.35, 1, now(S, s.mid).loud) * s.level ** 1.6; s.aside = plain ? 0 : moved(v, s.mid, t)[0] * across * 0.07 * smooth(clamp((t - s.mid) * RATE)); }
    S.use(t);
    drawStrokes(g, list, (at, p, s) => {
      const back = clamp((t - at) * RATE, 0, KEEP), depth = back / KEEP;
      return [left + across / 2 + (across - 2 * pad) * (clamp(p) - 0.5) * (1 - 0.3 * depth) + s.aside, front - back * step - tall * (1 - 0.35 * depth) * s.high];
    }, (s) => { const age = clamp((t - s.mid) * RATE / KEEP); return { colour: css(light, (0.35 + 0.65 * s.sure) * (0.35 + 0.65 * s.level) * (1 - age) ** 1.1), width: 2.4 * (1 - 0.6 * age) * z }; });
    // The particles go back with their line and up off it, at their own frequency:
    // rising ones to the right, where the higher frequencies are, falling ones to the left.
    drawParticles(g, v, offNotes(v, particlesAt(v, t)).filter((m) => !plain || !ofATime(m)), (m, age) => {
      const back = clamp(age * RATE, 0, KEEP), depth = back / KEEP, e = gone(age, 0.6), u = m.at + e * (0.05 * m.way + 0.5 * m.off) - 0.5, aside = plain ? 0 : moved(v, m.born, t)[0] * across * 0.07 * smooth(clamp(back));
      return [left + across / 2 + (across - 2 * pad) * u * (1 - 0.3 * depth) + aside, front - back * step - tall * (1 - 0.35 * depth) * (0.9 * lerp(0.35, 1, m.loud) * m.level ** 1.6 + e * (0.25 + 0.5 * m.sudden))];
    }, z, 0.95, 0.75);
    // The notes go back as the strokes do, over all the rest.
    noteLines(g, v, Math.max(0, t - KEEP / RATE), t, (at, p, high) => {
      const back = clamp((t - at) * RATE, 0, KEEP), depth = back / KEEP, aside = plain ? 0 : moved(v, at, t)[0] * across * 0.07 * smooth(clamp(back));
      return [left + across / 2 + (across - 2 * pad) * (p - 0.5) * (1 - 0.3 * depth) + aside, front - back * step - tall * (1 - 0.35 * depth) * 0.9 * high];
    }, z, 4.5);
  }

  // Rings over Traces. The traces show the sound itself, as the model's first
  // layers have it: frequencies, strokes and textures. The rings show what its
  // last layer takes it for: the kind of sound, the uncommon sounds, separate
  // calls, and how far that has moved. The rings are above the traces in a box of
  // any shape (the user's choice), and drawn last: the ground under a trace would
  // cut a piece out of them.
  function both(g, W, H, v, t, z) {
    const size = Math.min(W, H * 0.9);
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
    drawParticles(g, v, offNotes(v, particlesAt(v, t, 0.35)).filter((m) => shows(v, m.kind) && (m.click || Math.abs(m.off) < 0.05)), (m, age) => {
      const e = gone(age, 0.35), far = 0.45 + 0.55 * m.sudden;
      return [X(m.born) + 0.02 * (1 - Math.abs(m.way)) * (W - 2 * pad) * e * far, Y(m.at) - (H - 2 * pad) * e * (0.1 * m.way * far + 0.6 * m.off)];
    }, z, 0.6, 0.5);
    // The notes are wide bands under the strokes, which have the colours of their direction.
    noteLines(g, v, Math.max(0, t - SPAN), t, (at, p) => [clamp(X(at), pad, W - pad), Y(p)], z, 9);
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
        const D = details(v, tk, "time"), o = orbit(S, tk, points), p = new Path2D(), list = [], solid = [], tone = shows(v, 'tone');
        for (let i = 0; i < points; i++) {
          const x = o[2 * i], y = o[2 * i + 1], q = 1 + 0.45 * st.f(Math.atan2(y, x) / TAU + 0.5, 0, D);
          p.lineTo(x * q, y * q); list.push([x * q, y * q, o.again[i]]); solid.push(o.again[i] > 0.1 ? list[i] : null);
        }
        // Tone or noise: the samples of the sound, joined where the sound repeats.
        // A tone is a line, and in a noise the samples are loose.
        const dots = []; if (tone) for (const i of o.samples) grain(dots, 0.9 * (1 - o.again[i]), list[i], [list[i][0] + 1e-4, list[i][1]]);
        const [flag, lead] = shows(v, 'flags') ? strongest(S, tk) : [-1, 0], rgb = flagged(st.rgb, flag, lead * D.loudNow);
        c = { st, p, line: tone ? faded(solid) : null, dots, rgb, rest: 1 - 0.9 * st.apart * (1 - D.loudNow), size: lerp(0.35, 1, D.loud), spot: D.spot, drops: j ? null : dropPaths(st, D, dropsAround(st)), marks: j ? [] : markPaths(st, D, aroundRing(0.42), 0.42 / TAU) }; if (j) keep(v, `s${k}`, tk, c);
      }
      const { st } = c, age = j ? (t - tk) / (KEEP * GAP) : 0, fade = c.rest * (j ? 0.5 * Math.max(0, 1 - age) ** 1.7 : 1), r = R * c.size * (1 + 0.35 * age);
      const much = fade / st.copies ** 0.35; g.strokeStyle = css(c.rgb, much);
      for (let n = 0; n < st.copies; n++) {
        g.save(); g.rotate((TAU * n) / st.copies + 0.35 * c.spot[0]);
        let q = r; if (st.copies > 1) { g.translate(r * 0.28, 0); q *= 0.78; }
        g.scale(q, q); dash(g, st, z / q); g.lineWidth = (Math.min(4, st.width) * (j ? 0.7 : 1) * z) / q;
        if (c.line) { strokeFaded(g, c.line, c.rgb, much); g.setLineDash([]); g.lineCap = 'round'; g.lineWidth = Math.max(g.lineWidth, ((j ? 1.8 : 3) * z) / q); strokeFaded(g, c.dots, c.rgb, much); } else g.stroke(c.p);
        g.restore();
      }
      if (c.drops) { g.save(); g.scale(r, r); drawDrops(g, st, c.drops, fade, z / r); drawMarks(g, st, c.marks, fade, z / r); g.restore(); }
    }
    g.restore();
  }

  window.oversampleLineStyles = { rings, strokes, both, traces, scope };
})();
