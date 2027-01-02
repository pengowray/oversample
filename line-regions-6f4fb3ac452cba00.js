// The kinds of line of the Line drawing box: one for each of the 10 regions of
// BirdNET+ V3.0's latent space, and the line that a reading of the model gives.
// The README in research/latent-decode has what the regions are and why each
// has its shape.
(function () {
  const { MARKS } = window.oversampleLineMarks;
  const { clamp, frac, lerp, sin, smooth } = window.oversampleLineSound;

  // A wave with `n` humps along the line, any number of them, joined at the ends.
  const lobes = (u, n, ph) => (u < 0.1 ? lerp(sin(1 + u, n, ph), sin(u, n, ph), smooth(u / 0.1)) : sin(u, n, ph));
  // Distance along the line from `at` to u, -0.5 to 0.5: past it is positive.
  const from = (u, at) => frac(u - at + 0.5) - 0.5;

  // What is in a reading (VALUES numbers): the share of each of the N regions, two
  // traits for each, two directions of movement, and how far out the moment is
  // towards each of the marks' kinds of sound.
  const N = 10, MOVES = N + 2 * N, FAR = MOVES + 2, VALUES = FAR + MARKS.length;

  // width: line width; strands: lines drawn side by side; dots: 0 solid, 1 dotted;
  // wave: how much of the sound's own waveform shows; copies: copies around the middle in Scope.
  // f: the height at u along strand s. D is `detail`, and z the region's two traits, -1 to 1.
  const REGIONS = [
    { id: "insects", colour: "#b4e33d", width: 1.3, strands: 2, dots: 0, wave: 0.35, copies: 5,
      // Teeth, more of them the higher the pitch, as tall as the sound is loud
      // at that time: chirps are bunches of teeth. Trait 1 (dark to bright)
      // leans them, trait 2 sets the second strand's place between them.
      f: (u, s, D, z) => {
        const x = frac(D.teeth * u + s * (0.5 + 0.3 * z[1])), top = 0.5 + 0.42 * z[0];
        return (0.1 + 0.95 * D.env(u)) * (2 * (x < top ? x / top : (1 - x) / (1 - top)) - 1);
      } },
    { id: "music", colour: "#ad8bff", width: 1.5, strands: 5, dots: 0, wave: 0.5, copies: 3,
      // A strand for each of the strongest partials: twice the frequency has
      // twice the humps, and a stronger partial has higher ones.
      f: (u, s, D, z) => {
        const p = D.partials[s];
        return p ? 0.75 * p.level * lobes(u, p.humps, s * (0.2 + 0.1 * z[1]) + 0.15 * z[0]) : 0;
      } },
    { id: "rain", colour: "#63b4dc", width: 1.2, strands: 1, dots: 0, wave: 0.15, copies: 1,
      // A thin line with a dot around it for each drop (`dropPaths`).
      f: (u, s, D) => 0.4 * D.grain(u) },
    { id: "rumble", colour: "#4d79ff", width: 5.5, strands: 1, dots: 0, wave: 0.12, copies: 1,
      // One thick bend: 2 humps for 100 to 200 Hz, 3 for the octave above, 4
      // and 5 for the next ones, each as high as its octave is loud. The
      // traits turn them against each other.
      f: (u, s, D, z) => {
        let y = 0;
        for (let i = 0; i < 4; i++) y += D.lows[i] * sin(u, i + 2, (i % 2 ? -0.2 : 0.2) * z[0] + 0.12 * i * z[1]);
        return (0.45 + 0.65 * D.loud) * y;
      } },
    { id: "clicks", colour: "#ffd23a", width: 1.6, strands: 1, dots: 0, wave: 0.25, copies: 2,
      // A spike for each click: louder and more sudden is taller, lower is
      // blunter, and the line falls behind it as slowly as the click fades. A
      // click of many frequencies also points inwards. Between them the line
      // is as rough as the sound.
      f: (u, s, D, z) => {
        let y = -0.12 - 0.06 * z[0] + 0.5 * D.grain(u);
        for (const c of D.clicks) {
          const d = from(u, c.at), w = lerp(0.026, 0.008, c.pitch);
          y += c.size * (1.5 * Math.max(0, 1 - Math.abs(d) / w) - 0.8 * c.wide * Math.max(0, 1 - Math.abs(d + 2 * w) / w));
          if (d > 0 && d < 0.5) y += 0.5 * c.size * Math.exp((-3 * d) / (w + c.fade)) * smooth(clamp((0.5 - d) / 0.1));
        }
        return y;
      } },
    { id: "motors", colour: "#ff6a45", width: 2.4, strands: 3, dots: 0, wave: 0.3, copies: 4,
      // A cog with a tooth for each throb, as deep as the throb. A steady
      // whine has shallow teeth, more of them the higher it is. The cog turns
      // as the reading moves.
      f: (u, s, D, z) => (0.16 + 0.42 * D.throb.depth) * clamp((2 + 2.5 * D.throb.depth) * sin(u, D.throb.humps, 0.4 * D.spot[0] + s * 0.05), -1, 1) - s * (0.15 + 0.05 * z[0]) },
    { id: "dawn", colour: "#3fd3a4", width: 1.6, strands: 4, dots: 0, wave: 0.4, copies: 2,
      // Ribbons, each following one band of the birds' range, so birds at
      // different pitches move different ribbons. In this region the traits
      // change within a recording, so they make the ribbons drift.
      f: (u, s, D, z) => 2.2 * D.band(0.4 + s * 0.18, u) + (0.26 + 0.1 * z[1]) * sin(u, 3 + s, 0.25 * z[0] * (s % 2 ? 1 : -1) + s * 0.3) },
    { id: "calls", colour: "#fff4dc", width: 3, strands: 1, dots: 0, wave: 0.7, copies: 1,
      // The call's own pitch curve: higher is further out, and where there is
      // no call the line is at rest, and fades the larger this region's share
      // (`apart`): each call is an arc of its own. Trait 2 (clean to noisy)
      // roughens it.
      f: (u, s, D, z) => 1.5 * D.tone(u) - 0.1 + (0.25 + 0.2 * z[1]) * D.grain(u) },
    { id: "crowd", colour: "#ff86bd", width: 1.2, strands: 7, dots: 0, wave: 0.35, copies: 3,
      // A tangle: each line follows one band of the voices, every second one
      // the other way round so that they cross. Trait 2 (separate voices to a
      // steady murmur) draws them together.
      f: (u, s, D, z) => (2.6 - 0.7 * z[1]) * (s % 2 ? 1 : -1) * D.band(0.15 + s * 0.11, u) + (s - 3) * (0.07 - 0.03 * z[1]) },
    { id: "quiet", colour: "#8b909e", width: 1, strands: 1, dots: 0, wave: 0.12, copies: 1,
      // A thin line with a small bump where something is heard.
      f: (u, s, D) => 0.35 * D.tone(u) + 0.12 * D.grain(u) },
  ];

  const [RAIN, CALLS, INSECTS, MOTORS, CLICKS, MUSIC, PEOPLE] = ["rain", "calls", "insects", "motors", "clicks", "music", "crowd"].map((id) => REGIONS.findIndex((r) => r.id === id));
  const MUSIC_MARK = FAR + MARKS.findIndex((m) => m.id === "music");

  // Colour mixing in OKLab, so mixes stay as bright as their parts.
  const lin = (c) => (c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4);
  const gam = (c) => (c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055);
  const toLab = (hex) => {
    const [r, g, b] = [1, 3, 5].map((i) => lin(parseInt(hex.slice(i, i + 2), 16) / 255));
    const l = Math.cbrt(0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b);
    const m = Math.cbrt(0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b);
    const s = Math.cbrt(0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b);
    return [0.2104542553 * l + 0.793617785 * m - 0.0040720468 * s, 1.9779984951 * l - 2.428592205 * m + 0.4505937099 * s, 0.0259040371 * l + 0.7827717662 * m - 0.808675766 * s];
  };
  const toRgb = ([L, a, b]) => {
    const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3, m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3, s = (L - 0.0894841775 * a - 1.291485548 * b) ** 3;
    return [4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s, -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s, -0.0041960863 * l - 0.7034186147 * m + 1.707614701 * s]
      .map((c) => Math.round(255 * clamp(gam(clamp(c)))));
  };
  for (const r of REGIONS) r.lab = toLab(r.colour);

  // A region's colour, turned up to 11 degrees by its first trait: motors stay
  // apart from people talking.
  const turned = ([L, a, b], z) => { const q = 0.2 * z, c = Math.cos(q), d = Math.sin(q); return [L, a * c - b * d, a * d + b * c]; };

  // The two marks that stand out most, as [index, how strongly]. A value is 0
  // for the 97% of all moments that are nearest the middle on that direction and
  // 1 at the 99.5th percentile, so the values of different marks compare how
  // uncommon the moment is. The second one goes as the third catches up, so
  // nothing jumps when they change places.
  function standouts(v) {
    const all = MARKS.map((_, i) => [i, v[FAR + i] || 0]).filter((m) => m[1] > 0).sort((a, b) => b[1] - a[1]), next = (k) => (all[k] ? all[k][1] : 0);
    return all.slice(0, 2).map(([i, x]) => [i, smooth(clamp(x)) * clamp((x - next(2)) / 0.12)]).filter((m) => m[1] > 0.02);
  }

  // The style of the line for the VALUES of a moment.
  function fromReading(v) {
    const w = v.slice(0, N);
    let c = w.map((x) => x ** 1.6);
    const sum = c.reduce((a, b) => a + b, 0) || 1;
    c = c.map((x) => x / sum);
    const traits = REGIONS.map((_, i) => [0, 1].map((k) => clamp(v[N + 2 * i + k] / 2, -1, 1)));
    const avg = (k) => REGIONS.reduce((x, r, i) => x + r[k] * c[i], 0);
    const on = REGIONS.map((r, i) => [r.f, w[i], traits[i]]).filter((x) => x[1] > 0.03);
    const strands = Math.max(1, Math.round(avg("strands"))), middle = (strands - 1) / 2;
    const lab = [0, 1, 2].map((i) => REGIONS.reduce((x, r, k) => x + turned(r.lab, traits[k][0])[i] * c[k], 0));
    return { rgb: toRgb(lab), width: avg("width"), strands, dots: avg("dots"), wave: avg("wave"), copies: Math.max(1, Math.round(avg("copies"))),
      // How far the line fades in the silence between calls.
      apart: smooth(clamp((w[CALLS] - 0.05) / 0.6)),
      rain: { much: smooth(clamp((w[RAIN] - 0.05) / 0.5)), spread: 0.55 + 0.25 * traits[RAIN][0], rgb: toRgb(turned(REGIONS[RAIN].lab, traits[RAIN][0])) },
      // How surely it is music: from the region, or the mark of that name.
      tune: smooth(clamp((Math.max(w[MUSIC], v[MUSIC_MARK] || 0) - 0.15) / 0.3)),
      marks: standouts(v), light: toRgb([lerp(lab[0], 1, 0.6), 0.55 * lab[1], 0.55 * lab[2]]),
      // The strands come apart while the reading moves.
      f: (u, s, D) => { let y = 0.16 * D.stir * (s - middle); for (const [f, x, z] of on) y += x * f(u, s, D, z); return y; },
      // For the sound's own lines (`heardPaths`): the slow bends of the other regions, and
      // how much of the three whose shape is the pulses of the sound.
      bend: (u, D) => { let y = 0; REGIONS.forEach((r, i) => { if (w[i] > 0.03 && i !== INSECTS && i !== MOTORS && i !== CLICKS) y += w[i] * r.f(u, 0, D, traits[i]); }); return y; },
      teeth: w[INSECTS], cogs: w[MOTORS], spikes: w[CLICKS] };
  }

  // Not read yet, or no sound: a plain grey line.
  const PLAIN = { rgb: [139, 144, 158], width: 1.2, strands: 1, dots: 0, wave: 0.5, copies: 1, apart: 0, tune: 0, rain: { much: 0 }, marks: [], light: [139, 144, 158], f: () => 0, bend: () => 0, teeth: 0, cogs: 0, spikes: 0 };

  // Between the plain line of no sound and a style: `much` 1 is the style.
  const fading = (st, much) => ({
    ...st,
    rgb: st.rgb.map((c, i) => Math.round(lerp(PLAIN.rgb[i], c, much))),
    width: lerp(PLAIN.width, st.width, much),
    wave: lerp(PLAIN.wave, st.wave, much),
    apart: st.apart * much, tune: st.tune * much,
    rain: { ...st.rain, much: st.rain.much * much },
    marks: st.marks.map(([i, x]) => [i, x * much]),
    f: (u, s, D) => much * st.f(u, s, D),
    bend: (u, D) => much * st.bend(u, D),
    teeth: st.teeth * much, cogs: st.cogs * much, spikes: st.spikes * much,
  });
  const heard = (v) => v[0] + v[1] + v[2] + v[3] + v[4] + v[5] + v[6] + v[7] + v[8] + v[9] > 0;

  window.oversampleLineRegions = { MUSIC, PEOPLE, MOVES, VALUES, heard, fromReading, PLAIN, fading };
})();
