// The marks of the Line drawing box: one shape for each of the uncommon kinds
// of sound that research/latent-decode/more.py found in BirdNET+ V3.0's latent
// space. js/line-parts.js draws the two that stand out most at a moment on
// top of the region's line, so any two can come together on any line.
//
// Each shape is a function of `detail` (js/line-sound.js), so where its parts
// are, how many and how large comes from the sound itself. It draws with a pen
// in the line's own coordinates: `u` is the place along the line, 0 to 1 (a
// third of a second in Rings and Scope, frequency in Traces), and `h` the
// height over the line, 1 being the ring's radius:
//   pen.line(points, width, straight)   points are [u, h]; straight: no bend with the line
//   pen.dot(u, h, size)       size 0 to 1
//   pen.circle(u, h, r)       r as h
//   pen.flat                  how far along u is as long as 1 of h
(function () {
  const TAU = Math.PI * 2;
  const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
  const lerp = (a, b, t) => a + (b - a) * t;
  const range = (n) => Array.from({ length: n }, (_, i) => i);

  // The stretches of the line where get(u) is over `least`: { from, to, top, at,
  // whole }, with its highest value and where that is. On a closed line one can
  // go over the end: then its `to` is over 1. `whole` goes from 0 to 1 as one
  // comes to go all the way around, where it has no ends and no middle: a shape
  // with a middle goes over to an even height with it.
  function humps(D, get, least, n = 80) {
    const out = []; let run = null, i0 = 0;
    if (D.closed) while (i0 < n && get(i0 / n) > least) i0++;
    if (i0 === n) i0 = 0;
    for (let i = i0; i <= i0 + n; i++) {
      const u = i / n, v = i < i0 + n ? get(u) : 0;
      if (v > least) {
        run = run || { from: u, to: u, top: 0, at: u };
        run.to = (i + 1) / n; if (v > run.top) { run.top = v; run.at = u; }
      } else if (run) { run.whole = D.closed ? clamp((run.to - run.from - 0.65) / 0.3) : 0; out.push(run); run = null; }
    }
    return out;
  }
  // Loudness without its fastest changes: syllables, not pulses.
  const slow = (D) => (u) => (D.env(u - 0.05) + D.env(u - 0.025) + D.env(u) + D.env(u + 0.025) + D.env(u + 0.05)) / 5;
  // The syllables: where the loudness is over `part` of the loudest in the span.
  const syllables = (D, part = 0.6) => { const e = slow(D); let top = 0; for (let i = 0; i < 40; i++) top = Math.max(top, e(i / 40)); return top < 0.12 ? [] : humps(D, e, part * top); };
  // The single pulses: the highest points of the loudness.
  const pulses = (D, least = 0.3) => range(160).filter((i) => { const v = D.env(i / 160); return v > least && v >= D.env((i - 1) / 160) && v > D.env((i + 1) / 160); }).map((i) => [i / 160, D.env(i / 160)]);
  // The point `by` beside [u, h] of a pitch curve. In Traces u is the frequency
  // and a level note goes up, so beside it is along u.
  const across = (D, pen) => (u, h, by) => (D.closed ? [u, h + by] : [u + by * pen.flat, h]);

  const SHAPES = {
    // Fine hairs all around, as long as the sound is loud at their time, and
    // leaning more the higher it is.
    hairs: (D, pen) => { for (const i of range(110)) { const u = i / 110, e = D.env(u); if (e > 0.08) pen.line([[u, 0.1], [u + 0.012 * D.pitch, 0.1 + (i % 2 ? 0.34 : 0.5) * e]], 0.9); } },
    // Nested arcs over each syllable, more of them the louder it is.
    arcs: (D, pen) => {
      for (const s of syllables(D)) {
        const half = Math.max(0.03, (s.to - s.from) / 2), mid = (s.from + s.to) / 2, n = 1 + Math.round(3 * s.top);
        for (const k of range(n)) { const w = half * (1 - 0.17 * k * (1 - s.whole)), h = 0.24 + 0.15 * k; pen.line(range(13).map((i) => { const x = i / 6 - 1; return [mid + w * x, h + 0.1 * lerp(1 - x * x, 1, s.whole)]; }), 1.8 - 0.25 * k); }
      }
    },
    // A bubble for each drop: larger for a lower one, as real bubbles are.
    bubbles: (D, pen) => { for (const d of D.drops().slice(0, 45)) pen.circle(d.at, 0.18 + 0.75 * d.pitch, lerp(0.13, 0.025, d.pitch) * (0.5 + 0.7 * d.size)); },
    // A small triangle for each click, pointing by its pitch: larger for a
    // louder one, longer for one that fades slowly.
    shards: (D, pen) => {
      for (const c of D.clicks) {
        const h = 0.22 + 0.7 * c.pitch, q = TAU * c.pitch, a = 0.05 + 0.09 * c.size, long = 1 + 2 * Math.min(1, 4 * c.fade);
        const at = (r, w) => [c.at + r * pen.flat * Math.cos(w), h + r * Math.sin(w)];
        pen.line([at(a * long, q), at(a, q + 2.3), at(a, q - 2.3), at(a * long, q)], 1.3);
      }
    },
    // A stack of lines, one for each partial, wherever the sound is loud: a
    // hoarse voice has many partials at once.
    stack: (D, pen) => {
      for (const s of syllables(D)) for (const k of range(D.partials.length)) pen.line(range(17).map((i) => { const u = lerp(s.from, s.to, i / 16); return [u, 0.2 + 0.13 * k + 0.25 * D.grain(u)]; }), 2.2 - 0.2 * k);
    },
    // The pitch curve, away from the line, drawn as a curl: wider where it is louder.
    curls: (D, pen) => { for (const run of D.contour()) { const n = run.length * 6; pen.line(range(n).map((i) => { const x = i / 6, a = run[Math.floor(x)], b = run[Math.min(run.length - 1, Math.floor(x) + 1)], f = x - Math.floor(x), r = 0.03 + 0.06 * lerp(a[2], b[2], f), q = TAU * 0.55 * (run[0][4] + x); return [lerp(a[0], b[0], f) + r * pen.flat * Math.cos(q), lerp(a[1], b[1], f) + r * Math.sin(q)]; }), 1.5); } },
    // The pitch curve as one clean line with a dot at both ends.
    whistle: (D, pen) => { for (const run of D.contour()) { pen.line(run.map(([u, h]) => [u, h]), 2.6); for (const p of [run[0], run[run.length - 1]]) pen.dot(p[0], p[1], 0.6); } },
    // The pitch curve as a tail: lines that start together and spread.
    sweep: (D, pen) => { const beside = across(D, pen); for (const run of D.contour()) for (const k of [-2, -1, 0, 1, 2]) pen.line(run.map(([u, h], i) => beside(u, h, (0.07 * k * i) / run.length)), k ? 1 : 2.2); },
    // The pitch curve with teeth across it: none in a pure tone, tall ones
    // where the sound is spread over many frequencies.
    saw: (D, pen) => {
      const beside = across(D, pen);
      for (const run of D.contour()) {
        pen.line(range(run.length * 3 - 2).map((i) => { const x = Math.min(run.length - 1.001, i / 3), a = run[Math.floor(x)], b = run[Math.floor(x) + 1], f = x - Math.floor(x); return beside(lerp(a[0], b[0], f), lerp(a[1], b[1], f), ((3 * run[0][4] + i) % 2 ? 1 : -1) * 0.5 * Math.max(0, lerp(a[3], b[3], f) - 0.08)); }), 1.7);
      }
    },
    // The pitch curve with strings from it down to the line.
    harp: (D, pen) => { for (const run of D.contour()) { pen.line(run.map(([u, h]) => [u, h]), 2); for (const [u, h, , , k] of run) if (k % 2) pen.line([[u, 0.06], [u, h]], 0.8); } },
    // The pitch curve in steps: each note held flat, with a second line under it.
    // A step ends where the pitch goes over to the next third of an octave.
    stairs: (D, pen) => {
      const beside = across(D, pen), held = D.closed ? 1 : 0, note = (p) => Math.round(p[5] / 0.035);
      for (const run of D.contour()) {
        const pts = []; let from = 0;
        run.forEach((p, i) => {
          if (i < run.length - 1 && note(run[i + 1]) === note(p)) return;
          const mean = run.slice(from, i + 1).reduce((a, r) => a + r[held], 0) / (i + 1 - from);
          for (const q of [run[from], run[Math.min(run.length - 1, i + 1)]]) pts.push(held ? [q[0], mean] : [mean, q[1]]);
          from = i + 1;
        });
        for (const k of [0, 1]) pen.line(pts.map(([u, h]) => beside(u, h, -0.13 * k)), k ? 1 : 2.4);
      }
    },
    // A petal for each pulse of a chirp, as long as it is loud.
    petals: (D, pen) => { for (const [u, e] of pulses(D)) for (const k of [-1, 1]) pen.line(range(9).map((i) => { const x = i / 8; return [u + k * 0.09 * pen.flat * Math.sin(Math.PI * x), 0.1 + 0.62 * e * x]; }), 1.2); },
    // A star for each sudden sound, further out the higher it is.
    stars: (D, pen) => { for (const d of D.drops().slice(0, 18)) { const r = 0.05 + 0.12 * d.size, h = 0.15 + 0.8 * d.pitch; for (const q of range(3)) { const a = (Math.PI * q) / 3 + d.pitch * 3; pen.line([[d.at - r * pen.flat * Math.cos(a), h - r * Math.sin(a)], [d.at + r * pen.flat * Math.cos(a), h + r * Math.sin(a)]], 1.3); } } },
    // A bar for each pulse of a chirp.
    bars: (D, pen) => { for (const [u, e] of pulses(D)) pen.line([[u, 0.16], [u, 0.16 + 0.55 * e]], 2.4); },
    // A second line of teeth, two for each of the insects' teeth.
    teeth: (D, pen) => { const n = 4 * D.teeth; pen.line(range(n + 1).map((i) => { const u = i / n; return [u, 0.34 + (i % 2 ? 0.22 : -0.06) * D.env(u)]; }), 1); },
    // A coil with three turns for each throb, as wide as the sound is loud.
    coil: (D, pen) => { const loops = 3 * D.throb.humps, n = loops * 12, long = Math.max(0.9, 14 / loops); pen.line(range(n + 1).map((i) => { const u = i / n, q = TAU * loops * u, r = 0.03 + 0.13 * D.env(u); return [u + long * r * pen.flat * Math.cos(q), 0.3 + r * Math.sin(q)]; }), 1.1); },
    // Rings on water around each knock: more of them the louder it is.
    ripples: (D, pen) => { for (const c of D.clicks.slice(0, 7)) for (const k of range(2 + Math.round(3 * c.size))) pen.circle(c.at, 0.12, 0.09 * (k + 1)); },
    // Long slack lines far out, each following one low octave.
    veils: (D, pen) => { for (const k of range(4)) pen.line(range(61).map((i) => { const u = i / 60; return [u, 0.42 + 0.15 * k + 0.32 * D.lows[k] * Math.sin(TAU * (u * (k + 2) + 0.17 * k + 0.4 * D.spot[0]))]; }), 1.6 - 0.2 * k); },
    // Lightning up from each click: steps back and forth, taller for a higher one.
    bolts: (D, pen) => { for (const c of D.clicks.slice(0, 14)) { const top = 0.3 + 0.7 * c.pitch; pen.line(range(6).map((i) => [c.at + (i % 2 ? 0.012 : -0.012) * (1 - i / 6), 0.08 + (top * i) / 5]), 1.6); } },
    // Bundles of fast waves, one for each twitter.
    flutter: (D, pen) => { for (const s of syllables(D)) { const n = 260, i0 = Math.ceil(s.from * n); pen.line(range(Math.floor(s.to * n) - i0 + 1).map((i) => { const u = (i0 + i) / n, x = (u - s.from) / (s.to - s.from); return [u, 0.32 + 0.3 * D.pitch + 0.17 * s.top * lerp(Math.sin(Math.PI * x), 1, s.whole) * ((i0 + i) % 2 ? 1 : -1)]; }), 1.1); } },
    // Beads on a thread, one for each pulse of a steady trill, larger for a
    // louder one.
    beads: (D, pen) => { for (const [u, e] of pulses(D, 0.15)) pen.dot(u, 0.3 + 0.08 * e, clamp(e)); pen.line(range(61).map((i) => [i / 60, 0.3 + 0.08 * D.env(i / 60)]), 0.7); },
    // Battlements: up where the sound is louder than around it, down where it
    // is quieter.
    steps: (D, pen) => { const pts = [], n = 48; for (const i of range(n)) { const h = 0.3 + (D.grain((i + 0.5) / n) > 0 ? 0.2 : 0) + 0.1 * D.loud; pts.push([i / n, h], [(i + 1) / n, h]); } if (D.closed) pts.push([1, pts[0][1]]); pen.line(pts, 1.4); },
    // A dome over each low note, as wide as it is long.
    domes: (D, pen) => { for (const s of syllables(D)) { const w = Math.max(0.04, (s.to - s.from) / 2), mid = (s.from + s.to) / 2; for (const k of [1, 0.72, 0.44]) pen.line(range(17).map((i) => { const q = (Math.PI * i) / 16; return [mid - w * lerp(k, 1, s.whole) * Math.cos(q), 0.14 + 0.5 * k * s.top * lerp(Math.sin(q), 1, s.whole)]; }), 1 + 1.6 * k); } },
    // Rays: long thin lines out from the loudest places.
    rays: (D, pen) => { for (const [u, e] of pulses(D, 0.4)) pen.line([[u, 0.5], [u, 0.6 + 0.75 * e]], 0.9); },
    // A cage of straight lines from place to place around the ring, by the
    // strongest partials.
    // Along frequencies: a line from each partial to each of the others.
    chords: (D, pen) => { if (!D.closed) { for (const a of D.partials) for (const b of D.partials) if (a.at < b.at) pen.line([[a.at, 0.3 + 0.5 * a.level], [b.at, 0.3 + 0.5 * b.level]], 1.2); return; } for (const p of D.partials) { const n = Math.max(3, Math.round(p.humps)); pen.line(range(n + 1).map((i) => [i / n + 0.1 * p.level, 0.25 + 0.5 * p.level]), 1.2, true); } },
    // Rails: a line for each frequency that sounds all the time, higher ones
    // further out, thicker for a stronger one and broken where it is quiet.
    // Along frequencies: a post at each of them.
    rails: (D, pen) => { for (const p of D.partials) if (!D.closed) pen.line([[p.at, 0], [p.at, 0.4 + 0.7 * p.level]], 0.8 + 2.4 * p.level); else for (const s of humps(D, (u) => D.env(u) + 0.5 * p.level, 0.45, 60)) pen.line([[s.from, 0.12 + 0.8 * p.at], [s.to, 0.12 + 0.8 * p.at]], 0.8 + 2.4 * p.level); },
  };
  // In the order of `MARKS` in oversample-ipc/src/moments.rs and
  // research/latent-decode/bundle.py. A shape was chosen for what the sounds
  // have in common: a pitch curve for whistles, one part for each click, pulse
  // or drop, whole lines for what goes on without a break.
  const MARKS = [
    { id: "chords", shape: "curls" }, // several flute-like notes at once: Wood Thrush
    { id: "two-notes", shape: "whistle" }, // two thin level whistles: chickadees
    { id: "slides", shape: "sweep" }, // whistles that slide far: Northern Cardinal
    { id: "caws", shape: "arcs" },
    { id: "talking", shape: "stack" }, // one voice close to the microphone
    { id: "rising", shape: "flutter" }, // a rising call or a trill: Eastern Towhee
    { id: "music", shape: "chords" }, // on the rings the outline of its notes: `noteShape` in line-music.js
    { id: "low-whistle", shape: "domes" }, // the same low note again and again: Tufted Titmouse
    { id: "machines", shape: "steps" },
    { id: "whistle-buzz", shape: "saw" }, // White-crowned Sparrow
    { id: "night-insects", shape: "rails" }, // bands that never stop, 4 to 9 kHz
    { id: "hiss", shape: "hairs" }, // snakes
    { id: "water", shape: "bubbles" },
    { id: "falling", shape: "harp" }, // steep falling notes, 4 phrases a second: Ovenbird
    { id: "clatter", shape: "ripples" }, // knocks over a crowd
    { id: "rasping", shape: "bars" }, // grasshoppers
    { id: "chirps", shape: "petals" }, // crickets, 2.5 to 5 kHz
    { id: "squeaks", shape: "stars" }, // single notes, 9 to 15 kHz: shrews, hummingbirds
    { id: "high-buzz", shape: "teeth" }, // pulses of noise over 8 kHz: bush-crickets
    { id: "frogs", shape: "coil" },
    { id: "cricket-trill", shape: "beads" }, // one narrow band without a break
    { id: "rustling", shape: "shards" },
    { id: "click-bursts", shape: "bolts" },
    { id: "wind", shape: "veils" },
    { id: "level-whistles", shape: "stairs" }, // Black-throated Green Warbler
    { id: "long-hiss", shape: "rays" }, // noise over 5 kHz in bursts of half a second
  ];
  window.oversampleLineMarks = { MARKS, SHAPES };
})();
