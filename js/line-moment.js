// What the Line drawing box knows about a moment of the sound: the line that
// the model's readings give it (js/line-regions.js), how far the reading has
// moved, and the strokes and textures of the model's earlier layers. `v` is a
// box (`start` in js/line-drawing.js).
(function () {
  const { BINS, FRAMES, STEP, clamp, detail, lerp, smooth } = window.oversampleLineSound;
  const { MOVES, PLAIN, fading, fromReading, heard } = window.oversampleLineRegions;

  // The parts of the drawings that the box's Show menu turns off (`LinePart` in
  // src/pip/mod.rs), by its names for them.
  const shows = (v, part) => !v.off.has(part);

  // The style at t, without the parts that are off.
  function styleAt(v, t) {
    const st = readingAt(v, t); if (!st || !v.off.size) return st;
    return { ...st, marks: shows(v, 'shapes') ? st.marks : [], apart: shows(v, 'gaps') ? st.apart : 0, rain: shows(v, 'rain') ? st.rain : PLAIN.rain };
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

  // The style of a moment in the past, once its sound is measured.
  const past = (v, t) => (v.sound.measured(t) && v.sound.has(t - 0.35, t) ? styleAt(v, t) : null);
  // Its picture is kept once all of the sound it uses is there. A reading that
  // it uses and that comes later drops it (`readings`).
  const keep = (v, key, t, c) => { if (v.sound.whole(t)) { c.t = t; v.kept.set(key, c); } };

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
  // the first one's are left out. Their `level` is against the levels in use, or
  // with `own` against those of each one's own time.
  function strokesIn(v, t0, t1, own = false) {
    const out = [], S = v.sound;
    for (let m = Math.floor(t0 * 3) - 1; m <= t1 * 3; m++) {
      const l = v.layers.get(m); if (!l) continue; const before = out.length;
      for (let i = 0; i < l.strokes.length; i += STROKE) {
        const [from, p, to, q, sure] = l.strokes.subarray(i, i + STROKE), a = m / 3 + from, b = m / 3 + to, mid = (a + b) / 2, k = Math.floor(mid / STEP);
        if (mid <= t0 || mid > t1) continue;
        const click = b - a < 1e-4, rise = click ? 0 : (q - p) / (b - a), low = Math.min(p, q), high = Math.max(p, q);
        if (mid < m / 3 + 0.06 && out.some((o, n) => n < before && o.click === click && mid - o.mid < 0.03 && low < Math.max(o.p, o.q) + 0.03 && high > Math.min(o.p, o.q) - 0.03)) continue;
        if (own) S.use(mid);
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

  window.oversampleLineMoment = { shows, styleAt, moved, details, past, keep, TEX_BANDS, STACK, PULSES, NOISE, START,
    halfOf, texturesDrawn, texturesAt, strokesIn };
})();
