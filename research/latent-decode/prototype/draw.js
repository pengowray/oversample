// Three drawings of the same readings. Each is a function of the time only, so a
// paused or moved play position shows exactly what playing shows.
{
  const { clamp, lerp, smooth } = Shapes;
  const TAU = Math.PI * 2;
  const css = (rgb, a) => `rgba(${rgb[0]},${rgb[1]},${rgb[2]},${a})`;
  const dash = (g, st, k = 1) => { g.setLineDash(st.dots > 0.25 ? [lerp(14, 0.4, st.dots) * k, lerp(3, 5.5, st.dots) * k] : []); g.lineCap = st.dots > 0.25 ? "round" : "butt"; };

  // One line of a ring drawing, as a path of radius about 1.
  function ringPath(clip, st, t, m, points) {
    const a = Sound.now(clip.sound, t), w = Sound.wave(clip.sound, t), out = [];
    for (let s = 0; s < st.strands; s++) {
      const p = new Path2D();
      for (let i = 0; i <= points; i++) {
        const u = i / points, r = 1 + 0.42 * st.f(u, s, m, t, a) + 0.3 * st.wave * a.loud * w(u);
        const q = TAU * u + Math.PI / 2, x = Math.cos(q) * r, y = Math.sin(q) * r;
        i ? p.lineTo(x, y) : p.moveTo(x, y);
      }
      out.push(p);
    }
    return out;
  }

  // Rings: the newest third of a second in the middle, the 3 s before it around it.
  function rings(g, W, H, clip, t, style, cache) {
    const R = Math.min(W, H) * 0.165, cx = W / 2, cy = H / 2, now = Math.floor(t * 3), KEEP = 9;
    const ring = (paths, st, r, alpha, width) => {
      g.save(); g.translate(cx, cy); g.scale(r, r); g.lineJoin = "round"; dash(g, st, 1 / r);
      paths.forEach((p, s) => { g.strokeStyle = css(st.rgb, alpha * (s ? 0.75 : 1)); g.lineWidth = width / r; g.stroke(p); });
      g.restore();
    };
    for (let j = KEEP; j >= 1; j--) {
      const m = now - j; if (m < 0) continue;
      const end = (m + 1) / 3 - 0.001, age = t - end; if (age > 3) continue;
      const key = m; let c = cache.get(key);
      if (!c) { const st = style(end); cache.set(key, (c = { st, paths: ringPath(clip, st, end, m, 480) })); }
      const k = age / 3;
      ring(c.paths, c.st, R * (1 + 1.45 * k ** 0.8), 0.72 * (1 - k) ** 1.5, c.st.width * (1 - 0.45 * k));
    }
    const st = style(t), a = Sound.now(clip.sound, t), paths = ringPath(clip, st, t, now, 900), r = R * lerp(0.86, 1.06, a.loud);
    g.globalCompositeOperation = "lighter"; ring(paths, st, r, 0.1 + 0.14 * a.loud, st.width * 4 + 3); g.globalCompositeOperation = "source-over";
    ring(paths, st, r, 1, st.width + 0.4);
  }

  // Traces: the spectrum nine times a second, the newest in front, bent by the shape.
  function traces(g, W, H, clip, t, style, cache, ground) {
    const RATE = 9, KEEP = 27, S = clip.sound, B = Sound.BINS, now = Math.floor(t * RATE), pad = Math.max(10, W * 0.05);
    const front = H * 0.9, step = (H * 0.66) / KEEP, tall = H * 0.2;
    for (let j = KEEP; j >= 0; j--) {
      const k = now - j; if (k < 0) continue;
      const live = j === 0, tk = live ? t : (k + 1) / RATE - 0.001, age = live ? 0 : t - tk, back = age * RATE; if (back > KEEP) continue;
      const m = Math.floor(tk * 3), key = "t" + k; let c = live ? null : cache.get(key);
      if (!c) {
        const st = style(tk), a = Sound.now(S, tk), w = Sound.wave(S, tk), row = Math.min(S.n - 1, Math.floor(tk / Sound.STEP)) * B, N = live ? 420 : 280, lines = [];
        for (let s = 0; s < Math.min(st.strands, 4); s++) {
          const p = new Path2D(); let fill = null;
          for (let i = 0; i <= N; i++) {
            const u = i / N, b = u * (B - 1), bi = Math.floor(b), sp = lerp(S.spec[row + bi], S.spec[row + Math.min(B - 1, bi + 1)], b - bi), fade = smooth(clamp(Math.min(u, 1 - u) / 0.06));
            const y = fade * (sp ** 1.6 * lerp(0.35, 1, a.loud) + 0.34 * st.f(u, s, m, tk, a) * lerp(0.35, 1, sp) + 0.1 * st.wave * a.loud * w(u));
            p.lineTo(u, -y);
          }
          if (!s) { fill = new Path2D(p); fill.lineTo(1, 1); fill.lineTo(0, 1); }
          lines.push({ p, fill });
        }
        c = { st, lines }; if (!live) cache.set(key, c);
      }
      const depth = back / KEEP, squeeze = 1 - 0.3 * depth, x0 = W / 2 - (W / 2 - pad) * squeeze, wide = (W - 2 * pad) * squeeze, y0 = front - back * step, high = tall * (1 - 0.35 * depth);
      // The paths are 1 wide and 1 high; placing them here, not with g.scale,
      // keeps the line the same thickness in both directions.
      const place = (path) => { const q = new Path2D(); q.addPath(path, new DOMMatrix([wide, 0, 0, high, x0, y0])); return q; };
      dash(g, c.st); g.lineWidth = Math.min(4, c.st.width) * (1 - 0.4 * depth) + (live ? 0.6 : 0);
      c.lines.forEach((line, s) => {
        if (s > (back < 6 ? 3 : back < 14 ? 2 : 1)) return;
        // The fill hides the older lines behind this one.
        if (line.fill) { g.save(); g.beginPath(); g.rect(x0, 0, wide, y0 + step * 1.2); g.clip(); g.fillStyle = ground; g.fill(place(line.fill)); g.restore(); }
        g.strokeStyle = css(c.st.rgb, (1 - depth) ** 0.9 * (s ? 0.6 : 1)); g.stroke(place(line.p));
      });
    }
    g.setLineDash([]);
  }

  // Scope: the waveform against itself a quarter wave later, as an oscilloscope in
  // XY mode draws it, bent by the shape and repeated around the middle. Older figures
  // grow and fade.
  function scope(g, W, H, clip, t, style) {
    const R = Math.min(W, H) * 0.33, KEEP = 9, GAP = 0.05, S = clip.sound, k0 = Math.floor(t / GAP);
    g.save(); g.translate(W / 2, H / 2); g.lineJoin = "round";
    for (let j = KEEP; j >= 0; j--) {
      const tk = j ? (k0 - j + 1) * GAP : t; if (tk < 0) continue;
      const st = style(tk), a = Sound.now(S, tk), N = 420, o = Sound.orbit(S, tk, N), m = Math.floor(tk * 3), age = j ? (t - tk) / (KEEP * GAP) : 0;
      const r = R * lerp(0.35, 1, a.loud) * (1 + 0.35 * age), fade = j ? 0.5 * Math.max(0, 1 - age) ** 1.7 : 1, p = new Path2D();
      for (let i = 0; i < N; i++) {
        const x = o[2 * i], y = o[2 * i + 1], u = Math.atan2(y, x) / TAU + 0.5, k = r * (1 + 0.45 * st.f(u, 0, m, tk, a));
        i ? p.lineTo(x * k, y * k) : p.moveTo(x * k, y * k);
      }
      dash(g, st); g.strokeStyle = css(st.rgb, fade / st.copies ** 0.35); g.lineWidth = Math.min(4, st.width) * (j ? 0.7 : 1);
      for (let c = 0; c < st.copies; c++) { g.save(); g.rotate((TAU * c) / st.copies + tk * 0.2); if (st.copies > 1) { g.translate(r * 0.28, 0); g.scale(0.78, 0.78); } g.stroke(p); g.restore(); }
    }
    g.restore();
  }

  window.Draw = { rings, traces, scope };
}
