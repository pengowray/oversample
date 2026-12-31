// Notes and beats in the Line drawing box: the notes that a network hears, and
// the beats of another network, if the user has downloaded it, or of aubio
// (src/sound_models/, src/beats.rs). `v.notes` has { midi, a, b, sure } for each
// note, from a to b s, and `v.beats` { at, size }: the first beat of a bar is
// larger than the others. Either is null while the app has not sent it.
(function () {
  const { BINS, FINE, FRAMES, LOW, HIGH, STEP, TAU, clamp, lerp, now, slowBeat, smooth } = window.oversampleLineSound;
  const { css, faded, strokeFaded } = window.oversampleLineParts;
  const { shows } = window.oversampleLineMoment;
  const { MUSIC, PEOPLE } = window.oversampleLineRegions;

  // The Chromagram's colours of the note names, from C (`note_colour` in
  // oversample-core/src/canvas/note_picture.rs).
  const NOTE_RGB = [[254, 155, 146], [253, 166, 103], [227, 182, 80], [186, 199, 95], [133, 211, 136], [73, 216, 185], [42, 213, 229], [92, 202, 254], [148, 187, 254], [196, 172, 254], [232, 159, 235], [254, 153, 193]];

  // Where a note is on the frequency axis: 0 is LOW and 1 is HIGH.
  const placeOf = (midi) => Math.log((440 * 2 ** ((midi - 69) / 12)) / LOW) / Math.log(HIGH / LOW);
  // Someone talks without music at t, or no reading says so yet. The network finds notes
  // in talking too, and they are not drawn. The picture at `v.now` has the readings of
  // the 13 moments before it (`moments::around`), and of older ones only when it has
  // played through, so those don't count.
  const SENT = 13;
  function talks(v, t) {
    const last = Math.floor(3 * v.now) - SENT, i = Math.max(Math.floor(3 * t), last + 1); let r;
    for (let m = i; !r && m > i - v.late && m >= last; m--) r = v.shares.get(m);
    return !r || (r[PEOPLE] > 0.45 && r[MUSIC] < 0.15);
  }
  // The notes that sound between t0 and t1.
  const notesIn = (v, t0, t1) => (shows(v, 'played') && v.notes ? v.notes.filter((n) => n.b > t0 && n.a <= t1 && !talks(v, n.a)) : []);
  // How loud the sound is at a note's frequency at frame k, over 50 ms. Below the
  // axis it is the loudness of the whole sound. Only one frame after k: later ones
  // are not measured for the picture of k's moment.
  function levelOf(S, n, k) {
    const b = Math.round(placeOf(n.midi) * BINS - 0.5); let sum = 0, many = 0;
    for (let i = k - 3; i <= k + 1; i++) {
      const j = ((i % FRAMES) + FRAMES) % FRAMES; if (i < 0 || S.done[j] !== i) continue;
      sum += b < 0 ? S.loud(j) : Math.max(S.level(i, clamp(b - 1, 0, BINS - 1)), S.level(i, clamp(b, 0, BINS - 1)), S.level(i, clamp(b + 1, 0, BINS - 1))); many++;
    }
    return many ? sum / many : 0;
  }
  // A note that the network is less sure of is fainter: 0.5 is the least there is.
  const surely = (n) => clamp(0.3 + (0.7 * (n.sure - 0.5)) / 0.3, 0.3, 1);

  // The notes from t0 to t as lines along time, each with a ring where it starts:
  // as thick as the note is loud. `xy(at, place, height)` gives the x and y of a time
  // and a frequency, and `height` is how high the line of Traces is there.
  function noteLines(g, v, t0, t, xy, z, wide) {
    // The ends of the pieces are flat: round ones overlap, and look like dots.
    const S = v.sound; g.save(); g.setLineDash([]); g.lineCap = 'butt';
    for (const n of notesIn(v, t0, t)) {
      const p = placeOf(n.midi), rgb = NOTE_RGB[n.midi % 12]; if (p < 0 || p > 1) continue;
      const a = Math.max(n.a, t0), b = Math.min(n.b, t), steps = Math.max(1, Math.ceil((b - a) / 0.04)), at = [];
      for (let i = 0; i <= steps; i++) {
        const s = lerp(a, b, i / steps), loud = now(S, s).loud, level = levelOf(S, n, Math.floor(s / STEP));
        at.push({ xy: xy(s, p, lerp(0.35, 1, loud) * level ** 1.6), level, age: (t - s) / (t - t0) });
      }
      for (let i = 1; i <= steps; i++) {
        const q = at[i], o = at[i - 1], level = (q.level + o.level) / 2;
        g.strokeStyle = css(rgb, surely(n) * (0.25 + 0.75 * level) * (1 - 0.75 * q.age)); g.lineWidth = wide * z * (0.35 + 0.65 * level) * (1 - 0.5 * q.age);
        g.beginPath(); g.moveTo(...o.xy); g.lineTo(...q.xy); g.stroke();
      }
      if (n.a < t0) continue;
      const first = at[0], since = t - n.a, r = z * (2.2 + 3.2 * n.sure + 6 * n.sure * Math.exp(-6 * since)) * (1 - 0.5 * first.age);
      g.strokeStyle = css(rgb, surely(n) * (1 - 0.8 * first.age)); g.lineWidth = 1.4 * z; g.beginPath(); g.arc(...first.xy, r, 0, TAU); g.stroke();
    }
    g.restore(); S.use(t);
  }

  // The notes that sound at t, on the ring of radius r around the origin: a bump at
  // the place of the note's name, C at the top and then clockwise, wide for a low note
  // and narrow for a high one, and as high as the note is loud. It is higher where the
  // note starts, and goes in 0.15 s when it ends. `strong`: less for an older ring.
  const END_S = 0.15;
  function noteBumps(g, v, t, r, z, strong = 1) {
    const S = v.sound; S.use(t); g.save(); g.setLineDash([]); g.lineCap = 'round';
    for (const n of notesIn(v, t - END_S, t)) {
      const last = Math.min(t, n.b), left = 1 - clamp((t - n.b) / END_S), level = levelOf(S, n, Math.floor(last / STEP)) * left, high = 0.4 * level + 0.25 * n.sure * Math.exp(-5 * (t - n.a)) * left;
      const mid = (TAU * (n.midi % 12)) / 12, wide = lerp(0.36, 0.1, clamp((n.midi - 30) / 60)), list = [];
      for (let i = -30; i <= 30; i++) { const x = i / 12, bump = Math.exp(-0.5 * x * x), q = mid + x * wide, out = r * (1.04 + high * bump); list.push([Math.sin(q) * out, -Math.cos(q) * out, bump ** 0.7]); }
      g.lineWidth = (0.6 + strong + 2.8 * level * strong) * z; strokeFaded(g, faded(list), NOTE_RGB[n.midi % 12], surely(n) * clamp(0.4 + level) * left * strong);
    }
    g.restore();
  }

  // The outline around the notes that sound at t, in the ring of radius r: a corner for
  // each note name, at its place as in `noteBumps`, near the ring when the note is loud.
  // A chord keeps its shape in every octave, and a major one is the turned shape of
  // another. `st.tune` is how surely this is music. `strong`: less for an older ring.
  const HOLD_S = 0.4, CORNERS = 4;
  // How far a note is there at t, 0 to 1: it comes in 0.07 s and goes in `hold` s after it.
  const there = (n, t, hold) => smooth(clamp((t - n.a) / 0.07)) * smooth(1 - clamp((t - n.b) / hold));
  // How strong each note name is at t, 0 to 1. After a note it goes in HOLD_S, so that the
  // notes of a broken chord have an outline too.
  function namesAt(v, t) {
    const S = v.sound, most = Array(12).fill(0), notes = notesIn(v, t - HOLD_S, t).map((n) => ({ n, name: n.midi % 12, much: there(n, t, HOLD_S) }));
    // With more than CORNERS names the surest notes have the corners, and of equally sure
    // ones the lowest. Their loudness doesn't choose: it changes all the time, and corners
    // would come and go in a held chord.
    notes.sort((p, q) => surely(q.n) - surely(p.n) || p.n.midi - q.n.midi || p.n.a - q.n.a);
    const before = Array(12).fill(0);
    for (const { n, name, much } of notes) {
      // A corner fades as the note that takes its place comes. The others count against this
      // note's own strength: when all notes of a chord fade together, none gets a corner.
      const taken = before.reduce((sum, x, i) => (i === name ? sum : sum + Math.min(1, x / Math.max(much, 1e-3))), 0), left = smooth(clamp(CORNERS - taken));
      const level = levelOf(S, n, Math.floor(Math.min(t, n.b - 0.02) / STEP));
      most[name] = Math.max(most[name], (0.25 + surely(n) * (0.3 + 0.9 * level)) * much * left);
      before[name] = Math.max(before[name], much);
    }
    // The strongest is 1: a quiet chord is as clear as a loud one, down to a level. After the
    // last note all of it fades.
    const top = Math.max(0.3, ...most), left = Math.max(0, ...notes.map((n) => n.much)); return most.map((x) => (left * x) / top);
  }
  // How far the outline has the place of the mark of music at t, 0 to 1. Music without notes
  // has the mark: drums, or before the notes are known. Between two notes it stays away.
  const outlined = (v, t) => Math.max(0, ...notesIn(v, t - 2, t).map((n) => there(n, t, 2)));
  function noteShape(g, v, st, t, r, z, strong = 1) {
    const all = strong * st.tune; if (all < 0.02) return;
    v.sound.use(t); const w = namesAt(v, t), on = w.map((_, name) => name).filter((name) => w[name] > 0.02);
    const at = w.map((x, name) => { const q = (TAU * name) / 12, out = r * lerp(0.55, 0.97, smooth(clamp(x / 0.7))); return [Math.sin(q) * out, -Math.cos(q) * out]; });
    g.save(); g.setLineDash([]); g.lineCap = 'round';
    on.forEach((a, i) => on.slice(i + 1).forEach((b) => {
      // A side is between two neighbours. It fades as a corner comes between them.
      const open = (inside) => on.reduce((left, c) => (c !== a && c !== b && (c > a && c < b) === inside ? left * (1 - smooth(clamp(w[c] / 0.4))) : left), 1);
      const much = smooth(clamp(Math.min(w[a], w[b]) / 0.75)) * (on.length > 2 ? Math.max(open(true), open(false)) : 1); if (all * much < 0.02) return;
      g.strokeStyle = css(st.light, all * much); g.lineWidth = (0.7 + 2.4 * much) * lerp(0.6, 1, strong) * z; g.beginPath(); g.moveTo(...at[a]); g.lineTo(...at[b]); g.stroke();
    }));
    if (strong === 1) for (const name of on) { g.fillStyle = css(NOTE_RGB[name], all * w[name]); g.beginPath(); g.arc(...at[name], (1 + 3 * w[name]) * z, 0, TAU); g.fill(); }
    g.restore();
  }

  // How much larger the rings are at t, -1 to 2. In music they follow the beat: each
  // one is as strong as the sound gets louder at it. In other sound they follow
  // sounds that repeat evenly (`slowBeat`). `st.tune` is how surely this is music.
  function swellAt(v, st, t) {
    const S = v.sound; if (!shows(v, 'beats')) return 0;
    const tune = v.beats ? st.tune : 0, other = tune < 1 ? slowBeat(S, t) : 0; if (!tune) return other;
    S.use(t); let beat = 0;
    for (const { at: b, size } of v.beats) {
      const since = t - b; if (since < -0.04) break; if (since > 1) continue;
      const k = Math.floor(b / FINE), loudest = (from, to) => { let most = 0; for (let i = from; i < to; i += 2) most = Math.max(most, (S.fineLoud(k + i) + S.fineLoud(k + i + 1)) / 2); return most; };
      const hit = clamp((loudest(-10, 40) - loudest(-70, -20)) / 0.3);
      beat = Math.max(beat, size * (0.35 + 1.25 * hit) * (since < 0 ? smooth(1 + since / 0.04) : Math.exp(-5 * since)));
    }
    return lerp(other, beat, tune);
  }

  // Whether what is at the time s and the frequency p is one of the notes. A stroke
  // of a note is not drawn, and has no particles, so that the note can be seen.
  const isNote = (v, s, p) => notesIn(v, s, s).some((n) => Math.abs(placeOf(n.midi) - p) < 0.014);

  const offNotes = (v, particles) => particles.filter((m) => !isNote(v, m.born, m.at));

  window.oversampleLineMusic = { isNote, noteBumps, noteLines, noteShape, offNotes, outlined, swellAt };
})();
