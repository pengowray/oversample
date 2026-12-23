// The shapes: how each region of BirdNET's latent space, or each axis, bends a line.
// u is the place along the line, 0 to 1, and every shape joins up at the ends, so the
// same shape works as a ring and as an open line. Values are about -1 to 1.
{
  const TAU = Math.PI * 2;
  const clamp = (x, a = 0, b = 1) => Math.min(b, Math.max(a, x));
  const lerp = (a, b, t) => a + (b - a) * t;
  const smooth = (t) => t * t * (3 - 2 * t);
  const frac = (x) => x - Math.floor(x);
  const hash = (n) => frac(Math.sin(n * 127.1 + 311.7) * 43758.5453);
  // Smooth noise with `n` bumps along the line, joined at the ends.
  const noise = (u, n, seed) => {
    const x = frac(u) * n, i = Math.floor(x), f = smooth(x - i);
    return lerp(hash((i % n) + seed * 57.3), hash(((i + 1) % n) + seed * 57.3), f) * 2 - 1;
  };
  const sin = (u, n, ph = 0) => Math.sin(TAU * (n * u + ph));

  // width: line width; strands: lines drawn side by side; dots: 0 solid, 1 dotted;
  // wave: how much of the sound's own waveform shows; copies: copies around the middle in Scope.
  const REGIONS = [
    { id: "insects", name: "Insects", colour: "#b4e33d", width: 1.3, strands: 2, dots: 0, wave: 0.35, copies: 5,
      typical: "bush-crickets, grasshoppers, crickets", drawn: "teeth: more of them for a higher pitch, and taller where the sound is louder",
      f: (u, s, m, t, a) => (0.35 + 0.5 * a.loud) * (frac(48 * u + s * 0.5 + t * 0.6) * 2 - 1) },
    { id: "music", name: "Music", colour: "#ad8bff", width: 1.5, strands: 5, dots: 0, wave: 0.5, copies: 3,
      typical: "songs, instruments", drawn: "a strand for each of the 5 strongest frequencies",
      f: (u, s, m, t) => 0.55 * sin(u, 5, s / 5 + t * 0.07) + 0.3 * sin(u, 8, -s / 5 + t * 0.05) },
    { id: "rain", name: "Rain, hiss", colour: "#63b4dc", width: 1.7, strands: 6, dots: 1, wave: 0.15, copies: 2,
      typical: "rain, rivers, steady background hiss", drawn: "a thin line with a dot around it for each drop",
      f: (u, s, m, t) => (s - 2.5) * 0.16 + 0.3 * noise(u, 97, s * 7 + m) },
    { id: "rumble", name: "Low rumble", colour: "#4d79ff", width: 5.5, strands: 1, dots: 0, wave: 0.12, copies: 1,
      typical: "thunder, wind, bumps to the microphone", drawn: "one thick bend, with more humps for higher frequencies",
      f: (u, s, m, t) => 0.6 * sin(u, 2, t * 0.11) + 0.3 * sin(u, 3, -t * 0.17) },
    { id: "clicks", name: "Clicks, rustles", colour: "#ffd23a", width: 1.6, strands: 1, dots: 0, wave: 0.25, copies: 2,
      typical: "rustling leaves, chewing, splashes, impacts", drawn: "a spike for each click: taller for a louder one, wider for a lower one",
      f: (u, s, m) => {
        let y = -0.12;
        for (let i = 0; i < 11; i++) {
          const at = hash(i * 3.7 + m * 11.1), h = 0.25 + 1.1 * hash(i * 9.1 + m * 5.3) ** 2;
          let d = Math.abs(frac(u) - at); d = Math.min(d, 1 - d);
          y += h * Math.max(0, 1 - d / 0.012);
        }
        return y;
      } },
    { id: "motors", name: "Motors", colour: "#ff6a45", width: 2.4, strands: 3, dots: 0, wave: 0.3, copies: 4,
      typical: "engines, chainsaws, mowers", drawn: "a cog with a tooth for each throb of the motor",
      f: (u, s, m, t) => 0.42 * clamp(3.2 * sin(u, 14, t * 2.2 + s * 0.04), -1, 1) - s * 0.16 },
    { id: "dawn", name: "Dawn birdsong", colour: "#3fd3a4", width: 1.6, strands: 4, dots: 0, wave: 0.4, copies: 2,
      typical: "many birds singing at once, outdoors", drawn: "4 ribbons, one for each of 4 frequency bands",
      f: (u, s, m, t) => 0.45 * sin(u, 3 + s, t * 0.13 * (s % 2 ? 1 : -1) + s * 0.3) + 0.4 * sin(u, 7 - s, t * 0.19 + s * 0.17) },
    { id: "calls", name: "Separate calls", colour: "#fff4dc", width: 3, strands: 1, dots: 0, wave: 0.9, copies: 1,
      typical: "one animal calling, with gaps between calls", drawn: "the pitch curve of the call, drawn twice: the longer this region’s bar, the further apart (Rings and Scope)",
      f: (u, s, m, t, a) => {
        const d = u - lerp(0.12, 0.88, a.pitch);
        return 1.7 * a.loud * Math.exp(-((d / 0.075) ** 2)) - 0.1;
      } },
    { id: "crowd", name: "Crowds, voices", colour: "#ff86bd", width: 1.2, strands: 7, dots: 0, wave: 0.35, copies: 3,
      typical: "shops, conversations, street noise", drawn: "7 crossing lines, one for each of 7 frequency bands",
      f: (u, s, m, t) => 0.75 * lerp(noise(u, 9, s + Math.floor(t * 1.5) * 13), noise(u, 9, s + Math.floor(t * 1.5 + 1) * 13), smooth(frac(t * 1.5))) },
    { id: "quiet", name: "Quiet outdoors", colour: "#8b909e", width: 1, strands: 1, dots: 0, wave: 0.12, copies: 1,
      typical: "background between calls", drawn: "a thin line with a small bump for each faint sound",
      f: () => 0 },
  ];

  const AXES = [
    { low: "Crowds, machines", high: "Dawn birdsong", lowDrawn: "6 orange lines", highDrawn: "1 green line" },
    { low: "Rain, hiss", high: "Separate sharp sounds", lowDrawn: "shallow, dotted", highDrawn: "deep waves" },
    { low: "Voices, music", high: "Insects", lowDrawn: "3 waves", highDrawn: "33 waves" },
    { low: "Running water", high: "Crickets", lowDrawn: "irregular waves", highDrawn: "regular waves" },
    { low: "Clicks, rustles", high: "Whistled calls", lowDrawn: "spikes", highDrawn: "smooth curves" },
    { low: "Low rumble", high: "Motors", lowDrawn: "no teeth", highDrawn: "turning square teeth" },
  ];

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
  const mix = (labs, w) => toRgb([0, 1, 2].map((i) => labs.reduce((v, l, k) => v + l[i] * w[k], 0)));
  for (const r of REGIONS) r.lab = toLab(r.colour);
  const AXIS_LABS = ["#ff7d5c", "#f0c96a", "#4fd0b0"].map(toLab);

  // The style of the line for a set of region weights: { rgb, width, strands, dots, wave, copies, f }.
  function fromRegions(w) {
    let c = w.map((v) => v ** 1.6);
    const sum = c.reduce((a, b) => a + b, 0) || 1;
    c = c.map((v) => v / sum);
    const avg = (k) => REGIONS.reduce((v, r, i) => v + r[k] * c[i], 0);
    const on = REGIONS.map((r, i) => [r.f, w[i]]).filter((x) => x[1] > 0.03);
    return { rgb: mix(REGIONS.map((r) => r.lab), c), width: avg("width"), strands: Math.max(1, Math.round(avg("strands"))), dots: avg("dots"), wave: avg("wave"), copies: Math.max(1, Math.round(avg("copies"))),
      f: (u, s, m, t, a) => { let y = 0; for (const [f, v] of on) y += v * f(u, s, m, t, a); return y; } };
  }

  // The same from the first six axes (each 0 to 1).
  function fromAxes(p) {
    const [p1, p2, p3, p4, p5, p6] = p;
    const n = 3 * 11 ** p3, lo = Math.floor(n), k = smooth(n - lo);
    const even = smooth(clamp((p4 - 0.15) / 0.7)), round = smooth(clamp((p5 - 0.1) / 0.7)), square = smooth(clamp((p6 - 0.6) / 0.4));
    // The cog has a phase of its own, so its turning does not drag the other shapes along.
    const one = (n, v, t) => {
      const x = n * v, spike = (1 - Math.abs(frac(x) * 2 - 1)) ** 4 * 2.2 - 0.5;
      return lerp(lerp(spike, Math.sin(TAU * x), round), clamp(3 * Math.sin(TAU * (x + t * 2)), -1, 1), square);
    };
    const depth = lerp(0.12, 0.85, p2), rough = (1 - p2) ** 2 * 0.35;
    const w = p1 < 0.5 ? [1 - 2 * p1, 2 * p1, 0] : [0, 2 - 2 * p1, 2 * p1 - 1];
    return { rgb: mix(AXIS_LABS, w), width: lerp(1.3, 2.6, 1 - Math.abs(p2 - 0.5) * 2), strands: Math.round(lerp(6, 1, p1)), dots: clamp((0.4 - p2) / 0.3), wave: lerp(0.2, 0.8, p5), copies: Math.round(lerp(1, 5, p3)),
      f: (u, s, m, t, a) => {
        const v = u + t * 0.03 + s * 0.012;
        const regular = lerp(one(lo, v, t), one(lo + 1, v, t), k);
        const wild = lerp(noise(u + s * 0.04, lo, m), noise(u + s * 0.04, lo + 1, m), k);
        return depth * (0.45 + 0.75 * a.loud) * lerp(wild, regular, even) + rough * noise(u, 90, s * 7 + m) + (s - 1) * 0.05;
      } };
  }

  // The uncommon sounds, in the order of js/line-marks.js: name, and what is drawn.
  const MARKS = [
    ["Fluting bird song", "curls along the pitch"],
    ["Two-note whistle", "a line that follows each whistle"],
    ["Sliding whistles", "a widening line that follows each slide"],
    ["Cawing crows", "nested arcs over each caw"],
    ["One person talking", "a stack of lines, one for each harmonic"],
    ["Rising bird call", "a row of strokes that follows the call"],
    ["Music", "polygons, one for each strong note"],
    ["Short low whistles", "domes over each whistle"],
    ["Machinery", "square steps, up where it is louder"],
    ["A whistle, then a buzz", "a saw along each note"],
    ["Steady insect noise", "a closed ring for each band"],
    ["A steady hiss", "fine hairs"],
    ["Running water", "a bubble for each drop"],
    ["Fast falling notes", "a line for each note, with strings to the ring"],
    ["Noisy indoor crowd", "ripples around each knock"],
    ["Rasping grasshoppers", "a bar for each pulse"],
    ["Chirping crickets", "a petal for each pulse"],
    ["Very high squeaks", "a star for each squeak"],
    ["High insect buzz", "a band of teeth"],
    ["Trilling frogs", "a coil, with three turns for each pulse"],
    ["Steady cricket trill", "a bead for each pulse"],
    ["Rustling", "a triangle for each crackle"],
    ["Bursts of clicks", "a jagged bolt for each click"],
    ["Wind", "slow veils around the ring"],
    ["High whistles", "a stair with a step for each note"],
    ["Bursts of hissing", "long rays"],
  ];

  window.Shapes = { REGIONS, MARKS, AXES, fromRegions, fromAxes, clamp, lerp, smooth, hash };
}
