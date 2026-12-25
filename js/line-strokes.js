// What the model's first layers make of the sound, over time and frequency: its
// strokes, and textures where the sound is (lines on the partials of a stack of
// harmonics, upright ticks on pulses, dots on noise). Two pictures are made of
// it: the Strokes style of the Line drawing box, the last 3 s in a small box, and
// the Abstract view, a recording on the main view's own axes.
//
// A picture's `axes` has X(time in s) and Y(place on the frequency axis, 0 to 1).
(function () {
  const { BINS, FINE, FRAMES, HIGH, LOW, STEP, clamp, lerp, smooth } = window.oversampleLineSound;
  const { NOISE, PULSES, STACK, TEX_BANDS, halfOf, shows, strokesIn } = window.oversampleLineMoment;
  const { STROKES, css, drawParticles, drawStrokes, gone, onGround, particlesAt, strokeKind } = window.oversampleLineParts;
  const { noteLines, offNotes } = window.oversampleLineMusic;

  // Textures are grey, as in the Show menu (`LINE` in drawing_parts.rs).
  const TEXTURE = [185, 189, 201];

  // The textures from t0 to t1. `use(a)` sets the sound's levels for the 1/6 s from
  // a on, `fade(a)` is how much of its colour is left, and `apart` the least px
  // between two lines or dots over each other.
  function drawTextures(g, v, t0, t1, { X, Y }, z, { use, fade, apart = 0 }) {
    if (!shows(v, 'textures')) return;
    const S = v.sound, frame = (k) => S.done[((k % FRAMES) + FRAMES) % FRAMES] === k, seen = (at) => at > t0 && at <= t1, dot = 1.1 * z;
    for (let i = Math.floor(t0 * 6); i <= t1 * 6; i++) {
      const h = halfOf(v, i), a = i / 6; if (!h || a < 0) continue;
      const left = fade(a); use(a);
      const first = Math.ceil(a / STEP), last = Math.ceil((a + 1 / 6) / STEP), ticks = [];
      // A pulse: louder than the 10 ms on both sides.
      for (let q = Math.ceil(a / FINE); q < (a + 1 / 6) / FINE; q++) {
        const l = S.fineLoud(q); let top = l > 0.4 && seen(q * FINE);
        for (let d = 1; d <= 5 && top; d++) top = l >= S.fineLoud(q - d) && l > S.fineLoud(q + d);
        if (top) ticks.push([X(q * FINE), l]);
      }
      for (let b = 0; b < TEX_BANDS; b++) {
        const b0 = Math.floor((b / TEX_BANDS) * BINS), b1 = Math.floor(((b + 1) / TEX_BANDS) * BINS), much = (kind) => smooth(clamp((h[kind * TEX_BANDS + b] - 0.25) / 0.5));
        const draw = (kind, width, add) => { const m = much(kind); if (m < 0.05) return; const p = new Path2D(); add(p); g.strokeStyle = g.fillStyle = css(TEXTURE, (0.35 + 0.6 * m) * left); g.lineWidth = width * z; if (kind === NOISE) g.fill(p); else g.stroke(p); };
        const y = (n) => Y((n + 0.5) / BINS);
        draw(STACK, 1.1, (p) => {
          for (let k = first; k < last; k++) if (frame(k) && seen(k * STEP)) for (let n = Math.max(1, b0), was = Infinity; n < Math.min(b1, BINS - 1); n++) {
            const l = S.level(k, n); if (l < 0.3 || l < S.level(k, n - 1) || l <= S.level(k, n + 1) || was - y(n) < apart) continue;
            was = y(n); p.moveTo(X(k * STEP), was); p.lineTo(X(Math.min(t1, (k + 1) * STEP)), was);
          }
        });
        draw(PULSES, 1.4, (p) => { let l = 0; for (let k = first; k < last; k++) if (frame(k)) for (let n = b0; n < b1; n++) l = Math.max(l, S.level(k, n)); if (l > 0.3) for (const [x, loud] of ticks) { p.moveTo(x, Y((b + 0.5 - 0.5 * loud) / TEX_BANDS)); p.lineTo(x, Y((b + 0.5 + 0.5 * loud) / TEX_BANDS)); } });
        draw(NOISE, 1, (p) => { for (let k = first + (first & 1); k < last; k += 2) if (frame(k) && seen(k * STEP)) for (let n = b0, was = Infinity; n < b1; n += 2) { const l = S.level(k, n); if (l > 0.35 && was - y(n) >= apart) { was = y(n); p.rect(X(k * STEP), was, dot * (0.6 + l), dot * (0.6 + l)); } } });
      }
    }
  }

  // The box: the last 3 s from left to right, frequency upwards.
  function strokes(g, W, H, v, t, z) {
    const S = v.sound, SPAN = 3, pad = 8 * z, X = (at) => W - pad - ((t - at) / SPAN) * (W - 2 * pad), Y = (p) => H - pad - clamp(p) * (H - 2 * pad), old = (at) => clamp((t - at) / SPAN);
    drawTextures(g, v, t - SPAN, t, { X, Y }, z, { use: () => S.use(t), fade: (a) => 1 - 0.5 * old(a) });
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
      const age = old(s.mid);
      return { colour: onGround(STROKES[strokeKind(s)], (0.55 + 0.45 * s.sure) * (1 - 0.45 * age)), width: (s.click ? 1.4 : lerp(5.5, 3, age) * (0.55 + 0.45 * s.level)) * z };
    });
  }

  // The Abstract view from t0 to t1, `wide` px from x on, in a picture that is
  // `high` px high and goes from `lo` to `hi` Hz. Nothing in it is older or newer
  // than the rest: each part is drawn against the levels of its own time, so
  // that it does not depend on where one picture ends and the next one starts.
  // MARGIN_S of the sound on both sides is drawn too, for the lines that go over
  // the edges.
  const MARGIN_S = 0.2;
  function abstract(g, v, t0, t1, { x, wide, high, lo, hi, z }) {
    const S = v.sound, from = t0 - MARGIN_S, to = t1 + MARGIN_S;
    const axes = { X: (at) => x + ((at - t0) / (t1 - t0)) * wide, Y: (p) => high * (1 - (LOW * (HIGH / LOW) ** clamp(p) - lo) / (hi - lo)) };
    g.save(); g.beginPath(); g.rect(x, 0, wide, high); g.clip();
    // The ground is opaque where the model hears.
    const top = Math.max(0, axes.Y(1)); g.clearRect(x, 0, wide, high); g.fillStyle = onGround([0, 0, 0], 0); g.fillRect(x, top, wide, high - top);
    drawTextures(g, v, from, to, axes, z, { use: (a) => S.use(a + 1 / 6), fade: () => 0.8, apart: 2.2 * z });
    // Clicks first: a bat's call has both, and its sweep must stay visible.
    const list = strokesIn(v, from, to, true).filter((s) => shows(v, strokeKind(s))).sort((a, b) => b.click - a.click);
    drawStrokes(g, list, (at, p) => [axes.X(at), axes.Y(p)], (s) => (
      { colour: onGround(STROKES[strokeKind(s)], 0.5 + 0.5 * s.sure), width: (s.click ? 1.4 : 4.4 * (0.45 + 0.55 * s.level)) * z }));
    g.restore();
  }

  window.oversampleLineStrokes = { strokes, abstract, MARGIN_S };
})();
