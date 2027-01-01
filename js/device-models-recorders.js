// Drawings of sound recorders held in the hand, or used in a bag or on a table.
//
// Each drawing is made to its real size in millimetres, with part positions measured
// off product photos or the maker's 3D files. In a `build`, y = 0 is the bottom of the
// device, x = 0 its middle, and z = 0 the middle of its thickness unless a comment says
// otherwise. research/device-drawings/README.md says how to add one.
(function () {
  const { poly, rect, circle, sector, mirrored, inset, slab, loft, box, lathe, cyl, knob, gripKnob, tube, text, sheet } = window.oversampleDeviceKit;
  const { BLACK, DEEP, GREY, PALE, SILVER, STEEL, WHITE, RED, GOLD, PRINT, hole, speaker, slots, capsule, display, pad, ringPad, redCapsule, key, onLeft, onRight, onTop, onBottom, backOf, combo, xlr, stroke, ring } = window.oversampleDeviceParts;
  const D = window.oversampleDeviceModels;

  // ---- Hand-held recorders ----

  D["sony-pcm-d100"] = { size: [72, 156.8, 32.7], mics: [[-32, 149, 4, 12], [32, 149, 4, 12]], build(d) {
    backOf(d, 16.3, 60, 4, 28, 72);
    // Silver middle, black front plate, black battery side.
    d.add(slab(rect(70, 130, [5, 5, 7, 7], 0, 65), 13, 1).at(0, 0, 1), SILVER);
    d.add(slab(rect(68, 116, [2, 2, 7, 7], 0, 58), 11, { f: 0, b: 3 }).at(0, 0, -10.8), BLACK);
    d.add(slab(rect(71, 114, [2.5, 2.5, 7, 7], 0, 57), 8.8, { f: 2, b: 0.5 }).at(0, 0, 11.9), BLACK);
    const z = 16.4;
    d.label("SONY", 4.6, 0, 108, z, WHITE, { wide: 1.45 });
    display(d, 52, 36, 0, 81, z, "recorder", { frame: 2.5 });
    pad(d, 11, -15.5, 41, z - 0.2);
    for (const [x, y, c] of [[9.5, 48, GREY], [9.5, 34, GREY], [23, 34, GREY]]) d.add(knob(4.3, 1.4, 0.5).at(x, y, z - 0.2), c);
    d.add(knob(5, 0.9, 0.3).at(23, 48, z - 0.2), RED);
    d.add(knob(3.8, 1.5, 0.5).at(23, 48, z - 0.2), DEEP);
    d.label("PCM-D100", 2.2, -3, 14, z, PALE);
    d.ink(sheet(rect(6, 6, 0.4, 27, 11)).at(0, 0, z), GOLD);
    // Shoulder with the peak lamps.
    d.add(slab(rect(70, 17, [6, 6, 1, 1], 0, 122), 20, 2).at(0, 0, 5), SILVER);
    for (const x of [-20, -14, 14, 20]) d.ink(sheet(circle(0.9, x, 119)).at(0, 0, 15.1), x === 20 || x === -14 ? RED : "#4a4e54");
    // Guard bar over the capsules, held by a clamp at each side.
    d.add(tube([[-37.5, 118, 6], [-37.5, 154.5, 6, 21], [37.5, 154.5, 6, 21], [37.5, 118, 6]], 2.2), STEEL, { mat: "metal" });
    for (const s of [-1, 1]) d.add(box(7, 11, 12, 2.5, 1.5).at(s * 37.5, 123, 6), SILVER);
    // Capsules, turned outwards on their pivots.
    for (const s of [-1, 1]) {
      d.add(cyl(6.5, 14, 1).at(s * 13, 136, -3), SILVER);
      d.in((m) => m.at(0, -15, 0).rz(-s * 52).at(s * 21, 140, 4), () => capsule(d, 9.6, 30, { bands: 2, n: 18 }));
    }
    // Level dials in the sides.
    d.add(gripKnob(15, 7, 30).ry(90).at(33, 79, 0), DEEP);
    d.add(tube([[35, 97, 0], [42, 95, 0, 5], [42, 63, 0, 5], [35, 61, 0]], 1.8), SILVER, { mat: "metal" });
    d.add(gripKnob(8.5, 4, 24).ry(-90).at(-34, 80, 1), DEEP);
  } };

  D["olympus-ls5"] = { size: [48, 131.5, 22.4], mics: [[-23, 133, 0, 9], [23, 133, 0, 9]], build(d) {
    backOf(d, 10.7, 38, 6, 62, 84, "#a4a8ad");
    const NAVY = "#3d4766";
    d.add(slab(poly([[-22, 0, 9], [22, 0, 9], [24, 60, 60], [22.5, 131.5, 7], [-22.5, 131.5, 7], [-24, 60, 60]]), 15, { f: 0.5, b: 2 }).at(0, 0, -3.2), SILVER);
    d.add(slab(poly([[-20, 1.5, 9], [20, 1.5, 9], [22, 60, 60], [20.5, 130, 6], [-20.5, 130, 6], [-22, 60, 60]]), 7.4, { f: 1.6, b: 0 }).at(0, 0, 7.5), NAVY);
    const z = 11.3;
    d.label("OLYMPUS", 3.4, 0, 115.5, z, WHITE, { wide: 1.35 });
    display(d, 34, 29, 0, 96, z, "recorder", { back: "#e08a2c", ink: "#3a1d06", frame: 1.4 });
    for (const [x, c] of [[-10.5, PALE], [11, RED]]) { d.add(knob(5, 0.8, 0.3).at(x, 67, z - 0.2), SILVER, { mat: "metal" }); d.add(knob(3.9, 1.5, 0.5).at(x, 67, z - 0.2), c); }
    d.ink(sheet(rect(3, 3, 0, -10.5, 67)).at(0, 0, z + 1.36), DEEP);
    pad(d, 12.5, 0, 52, z - 0.2, { body: SILVER, centre: PALE, mark: DEEP });
    d.add(knob(2.5, 1, 0.4).at(-12.5, 39.5, z - 0.2), GOLD);
    for (const x of [-13, -4.3, 4.3, 13]) d.add(knob(3, 1.1, 0.4).at(x, 30, z - 0.2), DEEP);
    d.label("LINEAR PCM RECORDER", 1.7, 0, 15, z, PRINT);
    d.label("LS-5", 2, 0, 11, z, PRINT);
    // Capsules at the top corners, leaning outwards.
    for (const s of [-1, 1]) d.in((m) => m.at(0, -8, 0).rz(-s * 42).at(s * 17, 126, 0), () => capsule(d, 8.6, 17, { bands: 1, n: 16 }));
    d.add(gripKnob(8, 3, 22).ry(90).at(22, 82, -3), GREY);
  } };


  D["sony-pcm-m10"] = { size: [62, 114, 21.8], view: { yaw: -24, pitch: 13 }, mics: [[-18.6, 102, 11, 9], [18.6, 102, 11, 9]], build(d) {
    backOf(d, 10.9, 40, 8, 58, 84);
    const BODY = "#5f646b", z = 10.96;
    d.add(slab(rect(62, 113, 11, 0, 57), 14, { f: 0, b: 3 }).at(0, 0, -3.9), PALE);
    d.add(slab(rect(60, 113, 10.5, 0, 57), 7.8, { f: [2.5, 2], b: 0 }).at(0, 0, 7), BODY);
    // Microphones behind black domes in the top corners.
    for (const s of [-1, 1]) {
      d.add(lathe([[7.6, 0], [7.4, 1], [5.4, 2], [0, 2.5]], 32).rx(90).at(s * 18.6, 102, z - 0.6), "#1c1d21");
      d.label(s < 0 ? "L" : "R", 3, s * 18.6, 103.4, z + 1.96, s < 0 ? PRINT : "#e2683a");
    }
    d.label("SONY", 3.6, 0, 101.6, z, WHITE, { wide: 1.4 });
    d.add(slab(rect(50, 42.5, 1.5, 0, 72.8), 1.2, 0.4).at(0, 0, z), "#17181b");
    display(d, 45.4, 28.6, 0, 77.4, z + 0.66, "recorder", { back: "#e58d35", ink: "#3a1d06" });
    for (const [t, x] of [["MENU", -9], ["DELETE", 1], ["DISPLAY", 17]]) d.label(t, 2, x, 59.4, z + 0.66, t === "DELETE" ? "#e2683a" : PRINT);
    for (const x of [-16.6, 0, 16.6]) d.add(box(16, 4.4, 1.6, 0.6, 0.4).at(x, 54.4, z + 0.5), "#33363b");
    // Two pairs of buttons joined by a groove.
    for (const x of [-14.3, 14.3]) d.ink(sheet([[x - 2, 42], [x + 2, 42], [x - 5, 28.6], [x - 9, 28.6]]).at(0, 0, z), "#474b52");
    key(d, 4.2, -14.3, 42, z, "play"); key(d, 4.2, 0, 42, z, "stop"); key(d, 3.8, 14.3, 42, z, "rec", { ring: STEEL });
    key(d, 4.2, -21, 28.6, z, "play"); key(d, 4.2, -7, 28.6, z, "stop"); key(d, 4.2, 7, 28.6, z, "play"); key(d, 4.2, 21.4, 28.6, z, null, { body: SILVER });
    for (const [t, x, y] of [["FF", -14.3, 49], ["PAUSE", 0, 49], ["REC", 14.3, 49], ["FR", -21, 21.6], ["STOP", -7, 21.6], ["PLAY", 7, 21.6], ["MARK", 21, 21.6]]) d.label(t, 1.7, x, y, z, PRINT);
    // The recording level wheel in its metal frame.
    onRight(d, 31, () => { d.add(slab(rect(13, 26, 3, 1, 75), 3, 1).at(0, 0, 0.6), SILVER, { mat: "metal" }); });
    d.add(gripKnob(6.4, 8, 26).rx(90).at(29.6, 75.5, 3), STEEL, { mat: "metal" });
  } };
  D["olympus-ls14"] = { size: [52.5, 138.7, 23.5], view: { yaw: 24, pitch: 13 }, mics: [[-28, 135, -1, 9], [28, 135, -1, 9]], build(d) {
    backOf(d, 11.7, 40, 6, 62, 92);
    const z = 11.86;
    d.add(slab(rect(52.5, 125, [7, 7, 5, 5], 0, 62.5), 21, { f: 1, b: 3 }).at(0, 0, -1.4), "#4b4f56");
    d.add(slab(rect(50, 122, [6, 6, 4, 4], 0, 62.4), 2.8, 0.8).at(0, 0, 10.4), "#2b2d32");
    // The hump between the microphones.
    d.add(slab(poly([[-20, 122], [20, 122], [13, 138.7, 5], [-13, 138.7, 5]]), 16, 2.5).at(0, 0, -2), "#4b4f56");
    for (const s of [-1, 1]) d.in((m) => m.at(0, -5, 0).rz(-s * 50).at(s * 17, 126, -1), () => capsule(d, 8.2, 19, { bands: 1, n: 14 }));
    for (const [x, y] of [[-21.5, 118], [21.5, 118], [-21.5, 5.5], [21.5, 5.5]]) { d.add(knob(1.8, 0.8, 0.2).at(x, y, z - 0.2), STEEL, { mat: "metal" }); d.ink(sheet(rect(2, 0.5, 0, x, y)).at(0, 0, z + 0.66), DEEP); }
    d.label("OLYMPUS", 3.3, 0, 113, z, WHITE, { wide: 1.35 });
    display(d, 34, 27, 0, 94, z, "recorder", { back: "#7f95da", ink: "#1d2547", frame: 1.4 });
    for (const x of [-13, 0, 13]) d.add(box(8.4, 3, 1.4, 1, 0.4).at(x, 75.6, z), "#1b1c20");
    key(d, 4.8, -15, 65, z, "play", { ink: "#6f8dff" }); key(d, 4.8, 0, 65.6, z, "stop"); key(d, 4, 15.4, 66, z, "rec", { ring: "#d98a4a" });
    pad(d, 12, -5, 44, z - 0.2, { body: "#1b1c20", centre: DEEP });
    d.add(knob(3.8, 1.5, 0.5).at(16.4, 53, z - 0.2), "#1b1c20");
    d.add(gripKnob(6.6, 3, 24).at(17, 34, z - 0.2), "#6b7076");
    for (const [i, t] of ["SMART", "MANUAL", "QUICK"].entries()) d.label(t, 1.7, 5.4, 29.4 - i * 4, z, PRINT);
    d.add(knob(2.4, 1, 0.4).at(-15.4, 25.6, z - 0.2), "#e6d24a");
    d.label("LINEAR PCM RECORDER", 1.7, 0, 9.6, z, PRINT);
  } };
  D["olympus-lsp5"] = { size: [39.6, 112.2, 16.1], view: { yaw: 24, pitch: 13 }, mics: [[-18, 107, 0, 8], [0, 96, 8, 7], [18, 107, 0, 8]], build(d) {
    backOf(d, 8, 28, 0, 0, 52);
    const z = 8.06, BODY = "#34383f";
    d.add(slab(poly([[-19.8, 0, 4], [19.8, 0, 4], [19.8, 100, 2], [13, 108, 3], [-13, 108, 3], [-19.8, 100, 2]]), 16, 1.6), BODY);
    // Two microphones on the corners and a third in the middle.
    for (const s of [-1, 1]) d.in((m) => m.at(0, -4, 0).rz(-s * 48).at(s * 13.6, 102.6, 0), () => {
      d.add(lathe([[5.4, 0], [6.2, 1], [6.2, 7]], 30), "#24272c");
      d.add(lathe([[5.6, 7], [5.6, 10.4]], 30), "#7d8288", { mat: "mesh" });
      d.add(lathe([[6.2, 10], [6.4, 10.4], [6.4, 12], [5.4, 13]], 30), "#4b4f56");
      onTop(d, 13.06, () => d.ink(sheet(circle(4.9, 0, 0, 26)), "#7d8288", "mesh"));
    });
    d.label("3MIC", 2, 0, 103.6, z, WHITE);
    for (const y of [98.4, 93.8]) d.ink(sheet(rect(11, 3, 0.8, 0, y)).at(0, 0, z), "#7d8288", "mesh");
    d.label("OM SYSTEM", 2.9, 0, 88, z, WHITE, { wide: 1.2 });
    d.label("LINEAR PCM RECORDER", 1.3, 0, 83.6, z, PRINT);
    d.ink(sheet(rect(31, 32, 1, 0, 64.4)).at(0, 0, z), "#15161a");
    display(d, 27, 25, 0, 67, z + 0.06, "recorder", { back: "#9fb4cd", ink: "#1e2836" });
    for (const x of [-10, 0, 10]) d.add(box(9, 3, 1.2, 0.8, 0.4).at(x, 49.6, z), "#1f2126");
    key(d, 3.8, -8.4, 39.6, z, "stop"); key(d, 3.6, 8.6, 40, z, "rec", { ring: "#d98a4a" });
    pad(d, 9.6, 0.4, 23.6, z - 0.2, { body: "#1f2126", centre: DEEP });
    d.add(knob(2.2, 1, 0.4).at(-9.6, 8.4, z - 0.2), "#e6d24a"); d.add(knob(2.8, 1, 0.4).at(10, 9, z - 0.2), "#1f2126");
    onLeft(d, -19.86, () => { d.add(box(5, 14, 1.6, 1, 0.5).at(0, 74, 0), "#24272c"); d.add(box(4, 8, 1.4, 1, 0.5).at(0, 54, 0), "#24272c"); });
  } };
  D["sony-pcm-a10"] = { size: [39.2, 109.5, 16], view: { yaw: 24, pitch: 13 }, mics: [[-10, 102, 3, 6], [10, 102, 3, 6]], build(d) {
    backOf(d, 7.8, 28, 0, 0, 56);
    d.add(slab(rect(39.2, 96, [1, 1, 4, 4], 0, 48), 15.6, 1.4), BLACK);
    // The capsules sit in an opening under the top of the frame.
    d.add(slab(poly([[-19.6, 90], [19.6, 90], [21.4, 104, 4], [18, 109.5, 5], [-18, 109.5, 5], [-21.4, 104, 4]]), 9, 1.6, { holes: [poly([[-15, 95, 1.5], [15, 95, 1.5], [17.4, 103, 2.4], [15, 106.6, 3], [-15, 106.6, 3], [-17.4, 103, 2.4]])] }).at(0, 0, -2.6), BLACK);
    for (const s of [-1, 1]) d.in((m) => m.rx(66).ry(s * 24).at(s * 8.4, 100, -2), () => {
      d.add(lathe([[5, -3], [5.6, -2.4], [5.6, 4.6], [5, 5.2]], 28), DEEP);
      d.add(lathe([[5.9, 1.8], [6.2, 2], [6.2, 4.6], [5.4, 5.4]], 28), GOLD, { mat: "metal" });
      d.add(lathe([[4.6, 5.2], [4.4, 5.8], [2.4, 6.6], [0, 6.8]], 24), "#6b7076", { mat: "mesh" });
    });
    const z = 7.86;
    d.label("SONY", 3.4, 0, 87.6, z, WHITE, { wide: 1.4 });
    display(d, 30, 27, 0, 70, z, "recorder", { back: "#c6cbbf", ink: "#262a26", frame: 1.4 });
    for (const x of [-11, 0, 11]) d.add(box(8, 2.6, 1.4, 1, 0.4).at(x, 50.5, z), DEEP);
    d.add(knob(3.2, 1.2, 0.4).at(-9, 40.5, z - 0.2), GREY);
    d.add(knob(4, 0.8, 0.3).at(9, 40.5, z - 0.2), PALE); d.add(knob(2.9, 1.2, 0.4).at(9, 40.5, z - 0.2), RED);
    pad(d, 11.4, 0, 23.6, z - 0.2);
    d.ink(sheet(rect(5, 5, 0.3, 13.4, 7)).at(0, 0, z), GOLD);
    onRight(d, 19.62, () => { d.add(box(4, 13, 1.6, 1, 0.5).at(0, 68, 0), DEEP); d.add(box(4, 9, 1.6, 1, 0.5).at(0, 42, 0), DEEP); });
  } };

  // What the two Portacaptures share: the case without its back. The screen's panel
  // stands out from the front and ends above the keys.
  // `half` is half the width, `deck` the front face at the keys, `face` that of the panel.
  // The back of each joins the case at z = SEAM.
  const SEAM = -7;
  // The bottom is a shallow curve.
  const arc = (x) => 0.0038 * x * x;
  // From the middle of the bottom edge to the side, around a corner of radius r.
  const lowerEdge = (w, low, r) => {
    const y = (x) => low + arc(x), flat = w - r;
    return [...[0, 1, 2, 3, 4, 5].map((i) => [(flat * i) / 5, y((flat * i) / 5)]), ...[1, 2, 3, 4, 5, 6].map((i) => { const a = (i * Math.PI) / 12; return [flat + r * Math.sin(a), y(flat) + (y(w) - y(flat)) * (i / 6) + r * (1 - Math.cos(a))]; })];
  };
  const bothSides = (p) => [...p, ...p.slice(1).reverse().map(([x, y]) => [-x, y])];
  function portacapture(d, { half, top, deck, panel, face, ledge, strap, pocket }) {
    const low = lowerEdge(half, 0, 8), up = [[half, 15], ...[0, 1, 2, 3, 4].map((i) => { const a = (i * Math.PI) / 8; return [half - 4 * (1 - Math.cos(a)), top - 4 * (1 - Math.sin(a))]; })];
    // The strap goes around a bar in each bottom corner, which is open to the side and
    // below. The X8 also has a pocket in the bottom for a Bluetooth adapter.
    const { z: [z0, z1], wide, high, bar, colour, mat } = strap, x = half - wide, whole = bothSides([...low, ...up]);
    const open = bothSides([...low.slice(0, 6), [x, arc(x)], [x, high - 1.5], [x + 0.44, high - 0.44], [x + 1.5, high], [x + 3, high], [half, high], ...up]);
    for (const s of [-1, 1]) d.add(tube([[s * (half - 3.9), 7.6, z0], [s * (half - 3.9), 7.6, z1]], bar), colour, { mat });
    const cut = (o, deep) => {
      if (!pocket) return o;
      const [a, b] = pocket.x, i = o.findIndex(([x, y]) => x < 0 && x > -b && y < 6), j = o.findIndex(([x], k) => k > i && x > -a), at = ([x]) => [x, deep ?? arc(x)];
      return [...o.slice(0, i), [-b, arc(b)], ...[[0.01 - b], ...o.slice(i, j), [-a - 0.01]].map(at), [-a, arc(a)], ...o.slice(j)];
    };
    const levels = [[cut(whole, 7), SEAM], [cut(whole, 7), z0], [cut(open, 7), z0]];
    if (pocket) {
      const [a, b] = pocket.x;
      levels.push([cut(open, 7), pocket.z], [cut(open), pocket.z]);
      onBottom(d, 6.9, () => d.ink(sheet(rect(b - a, pocket.z - SEAM, 0, -(a + b) / 2, (pocket.z + SEAM) / 2)), "#0d0e10"));
    }
    levels.push([cut(open), z1], [cut(whole), z1]);
    levels.push([cut(whole), deck - 3.4], ...[1, 2, 3, 4].map((i) => { const a = (i * Math.PI) / 8; return [inset(cut(whole), 5 * (1 - Math.cos(a))), deck - 3.4 * (1 - Math.sin(a))]; }));
    d.add(loft(levels), BLACK);
    // The panel's lower edge slopes back to the keys.
    d.add(slab(rect(panel * 2, top - ledge, [3, 3, 1.5, 1.5], 0, (top + ledge) / 2), face - deck + 2, { f: 1, b: 0 }).map(([x, y, z]) => [x, z < 0 && y < ledge + 4 ? y - 6 : y, z]).at(0, 0, (face + deck) / 2 - 1), "#42454b");
    // The wheel, with a red ring.
    d.add(gripKnob(14, face - deck - 1.4, 64, 0.4, 0.8).at(0, 14.2, deck - 0.2), DEEP);
    const disc = face - 1.6;
    d.ink(sheet(circle(11.9, 0, 14.2, 44), [circle(11.1, 0, 14.2, 44)]).at(0, 0, disc), RED);
  }
  const RUBBER = "#54585f";
  // A round or wide key in its hollow, and a small square one.
  const roundKey = (d, x, y, z, w, h, mark) => {
    d.ink(sheet(rect(w + 2.2, h + 2.2, h / 2 + 1.1, x, y)).at(0, 0, z), "#17181b");
    d.add(slab(rect(w, h, h / 2, x, y), 1.6, 0.6).at(0, 0, z + 0.6), DEEP);
    const t = z + 1.46, put = (o, c) => d.ink(sheet(o).at(0, 0, t), c);
    if (mark === "rec") put(circle(2, x, y), RED);
    else if (mark === "stop") put(rect(2.2, 2.2, 0, x, y), WHITE);
    else { put([[x - 2.6, y - 1.2], [x - 0.4, y], [x - 2.6, y + 1.2]], WHITE); for (const k of [0.9, 2.3]) put(rect(0.7, 2.4, 0, x + k, y), WHITE); }
  };
  const smallKey = (d, x, y, z) => { d.ink(sheet(rect(8.2, 5, 0.8, x, y)).at(0, 0, z), "#17181b"); d.add(box(7.2, 4, 1.4, 0.6, 0.4).at(x, y, z + 0.4), DEEP); };
  // Parts of the sides. On either side `f` is the direction of the front.
  const socketPad = (d, f, ys, r) => { const [a, b] = ys; for (const y of ys) d.add(slab(circle(r, f * -1, y, 40), 1.6, 0.5).at(0, 0, 0.4), BLACK, { same: y === b }); d.add(slab(rect(r * 1.3, a - b, 0, f * -1, (a + b) / 2), 1.6, 0.5).at(0, 0, 0.4), BLACK, { same: true }); };
  const socket = (d, f, y, draw) => {
    d.in((m) => m.rz(-90 * f).at(f * -1, y, 1.1), () => draw());
    d.add(box(3, 6, 2.4, 0.4).at(f * 11.6, y, 1.6), STEEL, { mat: "metal" });
    d.add(slab(rect(5.6, 10.6, 2.4, f * 12.8, y), 0.9, 0.3).at(0, 0, 3), STEEL, { mat: "metal" });
  };
  const jack = (d, x, y) => { d.add(knob(3, 0.5, 0.2).at(x, y, 0), GREY); hole(d, 1.9, x, y, 0.56); };
  const slider = (d, x, y, w, h) => { d.ink(sheet(rect(w + 1.2, h + 1.2, (w + 1.2) / 2, x, y)).at(0, 0, 0.04), "#101113"); d.add(slab(rect(w - 0.4, h * 0.55, w * 0.4, x, y), 1.4, 0.5).at(0, 0, 0.5), GREY); };
  const cardDoor = (d, x, y, w, h) => { d.ink(sheet(rect(w + 0.9, h + 0.9, 1.2, x, y)).at(0, 0, 0.04), "#101113"); d.add(box(w, h, 1, 0.9, 0.4).at(x, y, 0), DEEP); };
  const usbSocket = (d, x, y) => { d.ink(sheet(rect(4, 9.8, 2, x, y)).at(0, 0, 0.04), PALE, "metal"); d.ink(sheet(rect(2.8, 8.6, 1.4, x, y)).at(0, 0, 0.1), "#0d0e10"); };

  // The X8's back, measured in two photos of one. It is raised in the middle, to nearly
  // the full width above and narrower over the batteries, and slopes down to the case
  // all round. [height over the seam, half the width above, half the width below,
  // bottom edge, top edge]
  const X8_BACK = [[0, 37, 37.2, 0.8, 153.7], [1.2, 37, 36.8, 1.2, 153.7], [3.5, 36.9, 34.9, 2.7, 153.7], [6.2, 36.8, 32.7, 5.5, 153.7], [8.4, 36.5, 30.5, 8.4, 153.7], [9.2, 36.3, 29.6, 9.7, 153.7], [10.5, 35.6, 27.9, 11.8, 153.6], [11.5, 34.4, 26, 14.2, 153.2], [11.9, 33.4, 24.9, 15.6, 152.8], [12, 32.6, 24.2, 16.6, 152.3]];
  function x8Back(d) {
    const HIGH = 12, WAIST = [81, 99], SPLIT = 76, shoe = { w: 11.4, y: 133.9, floor: 9.2 };
    // Half the width at a height y, in a level of the back.
    const across = ([, u, l], y) => { const t = Math.min(1, Math.max(0, (y - WAIST[0]) / (WAIST[1] - WAIST[0]))); return l + (u - l) * t * t * (3 - 2 * t); };
    const outline = (level, open) => {
      const [h, u, l, low, top] = level, p = lowerEdge(l, low, 8.5 - (2.5 * h) / HIGH);
      for (let i = 0; i <= 16; i++) { const at = WAIST[0] + ((WAIST[1] - WAIST[0]) * i) / 16; p.push([across(level, at), at]); }
      for (let i = 0; i <= 5; i++) { const a = (i * Math.PI) / 10; p.push([u - 3.5 * (1 - Math.cos(a)), top - 3.5 * (1 - Math.sin(a))]); }
      p.push([shoe.w, top], [shoe.w, open ? shoe.y : top]);
      return bothSides(p);
    };
    // The case reaches back around the sockets, which are wider than its side.
    for (const [on, f] of [[onLeft, 1], [onRight, -1]]) on(d, f * -38.5, () => {
      const round = (y, a, b) => Array.from({ length: 11 }, (_, i) => { const t = ((a + ((b - a) * i) / 10) * Math.PI) / 180; return [-1.4 - 15 * Math.cos(t), y + 15 * Math.sin(t)]; });
      const edge = [[SEAM, 77.8], [-7.5, 81.5], [-9, 84.6], [-12.4, 89.5], [-15, 94.6], ...round(104.6, -20, 42), ...round(130.6, -42, 68), [SEAM, 144.5]].map(([z, y]) => [f * z, y]);
      d.add(slab(f > 0 ? edge.reverse() : edge, 2.4).at(0, 0, -1.2), BLACK);
    });
    d.in((m) => m.ry(180).at(0, 0, SEAM - HIGH), () => {
      const levels = X8_BACK.flatMap((l) => (l[0] === shoe.floor ? [[outline(l), l[0] - HIGH], [outline(l, true), l[0] - HIGH]] : [[outline(l, l[0] > shoe.floor), l[0] - HIGH]]));
      d.add(loft(levels), BLACK);
      // The edge of the battery cover, and its two ridges.
      const over = X8_BACK.map((l) => [across(l, SPLIT), SPLIT, l[0] - HIGH]);
      d.add(tube([...over, ...over.map(([x, y, z]) => [-x, y, z]).reverse()], 0.22, { n: 6 }), "#0d0e10");
      for (const y of [73.7, 71.7]) d.add(slab(rect(8.1, 0.9, 0.45, 0, y), 0.5, 0.2), DEEP);
      // One wide foot below, and a round one in each corner above.
      const foot = (e) => mirrored([...[0, 4, 8, 12, 16].map((x) => [x, 18.2 - e + 0.0075 * x * x]), [21.6 + e, 21.7 - e, 1 + e], [21.6 + e, 25.6 + e, 0.8 + e]]);
      d.ink(sheet(foot(0.7)), "#0d0e10"); d.add(slab(foot(0), 2.4, { f: 0.5, b: 0 }).at(0, 0, 0.3), RUBBER);
      for (const s of [-1, 1]) { d.ink(sheet(circle(3.9, s * 30.1, 147.9)), "#0d0e10"); d.add(knob(3.3, 1.7, 0.6).at(s * 30.1, 147.9, 0), RUBBER); }
      d.add(knob(4.2, 0.4, 0.15).at(0, 107.6, 0), PALE, { mat: "metal" }); hole(d, 3, 0, 107.6, 0.46);
      // The camera shoe: a bent plate, held by a screw.
      const z = shoe.floor - HIGH;
      d.add(box(20.6, 18.6, 0.5, 0.3, 0.1).at(0, 143.6, z + 0.25), DEEP, { mat: "metal" });
      for (const s of [-1, 1]) { d.add(box(0.9, 17.5, 3.7, 0.2).at(s * 10.7, 143.2, z + 1.9), DEEP, { mat: "metal" }); d.add(box(3.9, 17.5, 0.9, 0.3, 0.25).at(s * 9.2, 143.2, 0.5), DEEP, { mat: "metal" }); }
      d.add(knob(2.9, 0.7, 0.4).at(0, 139.7, z + 0.4), GREY, { mat: "metal" }); for (const [w, h] of [[2.8, 0.6], [0.6, 2.8]]) d.ink(sheet(rect(w, h, 0, 0, 139.7)).at(0, 0, z + 1.1), "#0d0e10");
      hole(d, 0.9, 0, 148, z + 0.56);
    });
  }

  D["tascam-x8"] = { size: [77, 205.6, 40], view: { yaw: 26, pitch: 14 }, mics: [[-31, 193, -9, 14], [31, 193, 9, 14]], build(d) {
    const deck = 15.2, face = 19.9;
    portacapture(d, { half: 38.5, top: 155.2, deck, panel: 33.8, face, ledge: 46, strap: { z: [-3.2, 9], wide: 6.8, high: 10.3, bar: 0.7, colour: STEEL, mat: "metal" }, pocket: { x: [13.1, 28.7], z: 1.3 } });
    x8Back(d);
    // The small speaker in the bottom.
    d.in((m) => m.rz(6).at(14.1, arc(14.1) - 0.05, -2.3), () => onBottom(d, 0, () => d.ink(sheet(rect(6.3, 1.7, 0.5)), "#7d8288")));
    // The Bluetooth adapter (AK-BT1) in its socket, with its lamp on.
    d.in((m) => m.at(-20.9, 0.9, -2.85), () => {
      d.add(box(14.6, 9, 5.9, 0.9, 0.6).at(0, 4.5, 0), DEEP);
      onBottom(d, 0, () => d.ink(sheet(circle(0.7, -3.3, 1.2)), "#4a90ff", "screen"));
    });
    const z = face + 0.06;
    d.label("TASCAM", 4.2, 0, 150, z, WHITE, { wide: 1.3 }); d.label("Portacapture X8", 2.8, 0, 144, z, WHITE);
    for (const s of [-1, 1]) d.label(s < 0 ? "1" : "2", 2.2, s * 24.6, 151, z, WHITE);
    d.ink(sheet(poly([[-30.8, 52, 1.5], [30.8, 52, 1.5], [30.8, 142.4, 1.5], [24, 142.4, 1], [21.4, 139.6, 1], [-21.4, 139.6, 1], [-24, 142.4, 1], [-30.8, 142.4, 1.5]])).at(0, 0, z), "#0b0c0e");
    const put = (o, c) => d.ink(sheet(o).at(0, 0, z), c, "screen"), word = (t, h, x, y, c = WHITE, o) => d.ink(text(t, h, o).at(x, y, z), c, "screen");
    put(rect(50.4, 74.2, 0, 0, 96), "#15171a");
    put(rect(50.4, 6.8, 0, 0, 129.7), "#0b479c"); word("MANUAL", 2.4, 0, 129.7); put(rect(4.4, 1.8, 0.4, 21.6, 131), WHITE);
    put(rect(45, 8.2, 0.6, 0, 120.6), "#e8202c"); word("00:00:00", 4, 21, 121.6, WHITE, { align: 1 }); put(rect(6, 3.6, 1, -18, 122), WHITE); put(circle(1.1, -18, 122), "#e8202c"); word("TASCAM_0001", 1.6, -20.6, 118, WHITE, { align: -1 });
    for (const [y, w] of [[111.6, 10.6], [106.6, 15]]) { put(rect(20, 1.6, 0, -9.4, y), "#14b53a"); put(rect(w, 1.6, 0, 0.6 + w / 2, y), "#f2e21f"); }
    [14.2, 22.6, 20.4, 24.6, 19, 14.2].forEach((h, i) => { const x = -20.7 + i * 8.2; put(rect(3.2, 13.4, 0, x, 82.3), "#14b53a"); put(rect(3.2, h - 13.4, 0, x, 89 + (h - 13.4) / 2), "#f2e21f"); if (h > 21) put(rect(3.2, 2, 0, x, 74.6 + h), "#f29a1f"); });
    for (const [x, w, t] of [[-16.7, 15, "MIC"], [-4.3, 7, "3"], [3.8, 7, "4"], [12, 7, "5"], [20.2, 7, "6"]]) { put(rect(w, 3.8, 0.7, x, 68.8), "#c2262e"); put(rect(w - 0.8, 3, 0.4, x, 68.8), "#101113"); word(t, 1.9, x, 68.8); }
    for (const [x, t] of [[-16.9, "MIXER"], [0, "HOME"], [16.9, "INPUT"]]) { put(rect(16.4, 6.8, 0, x, 62.3), x ? "#33363b" : "#777b80"); word(t, 2, x, 62.3); }
    roundKey(d, -22.1, 32, deck, 9.4, 9.4, "stop"); roundKey(d, 20.5, 32, deck, 11, 8.2, "rec");
    for (const s of [-1, 1]) { smallKey(d, s * 23.1, 17.8, deck); d.label(s < 0 ? "HOME" : "REC", 2, s < 0 ? -11.4 : 9.6, 35.2, deck, WHITE);  d.add(box(1.5, 5, 4, 0.3).at(s * 24.4, 4.9, deck - 2.1), s < 0 ? PALE : RED); }
    d.label("MARK", 2, 23.1, 21.6, deck, WHITE);
    d.ink(sheet([[-25.6, 21.4], [-23.6, 22.4], [-25.6, 23.4]]).at(0, 0, deck), WHITE); for (const x of [-22.2, -20.9]) d.ink(sheet(rect(0.6, 2, 0, x, 22.4)).at(0, 0, deck), WHITE);
    // The plate between the microphones, which stand one behind the other so that they can cross.
    onTop(d, 155.2, () => d.add(slab(rect(43, 30, 3), 3.4, { f: 0.6, b: 0 }).at(0, 0, -0.4), "#7f848a"));
    for (const q of [-1, 1]) d.in((m) => m.at(q * 18.9, 155.2, q * 4.3), () => {
      d.add(cyl(12.8, 4.2, 0.3).at(0, 0.5, 0), "#8d9298", { mat: "metal" });
      d.add(gripKnob(13.6, 5.6, 40, 0.6, 0.6).rx(-90).at(0, 2.6, 0), DEEP);
      d.add(lathe([[10, 8], [9.6, 10], [8.4, 16]], 34), BLACK);
      // The joint lies front to back, with a silver cap at the front.
      d.add(slab(circle(8.7, 0, 0, 36), 25.4, 1).at(0, 21, q), BLACK);
      d.add(knob(6.6, 0.9, 0.4).at(0, 21, q + 12.6), STEEL, { mat: "metal" });
      d.in((m) => m.at(-q * 4.4, 0, q * 4.7).rz(-q * 48).at(0, 21, 0), () => {
        d.add(lathe([[5, 1.5], [7.4, 4.5], [7.6, 9.8]], 32), DEEP);
        d.add(lathe([[7.9, 9.7], [8.6, 10.2], [8.6, 29.4], [8.1, 30]], 40), STEEL, { mat: "metal" });
        for (const y of [14.6, 20.8]) slots(d, 8.6, y, y + 4.6, 8, 4.9, "#8c8674");
        onTop(d, 30.06, () => d.ink(sheet(circle(7.3, 0, 0, 36)), "#7d8288", "mesh"));
      });
    });
    for (const [on, s] of [[onLeft, -1], [onRight, 1]]) on(d, s * 38.5, () => {
      const f = -s;
      socketPad(d, f, [131, 105], 14.6);
      for (const y of [131, 105]) socket(d, f, y, () => combo(d, 10.8, 0, 0, 0));
      if (s < 0) {
        for (const y of [77, 61.6, 44.1]) jack(d, 6.5, y);
        d.add(box(8.8, 18, 1, 1, 0.4).at(4.6, 26.3, 0.1), DEEP); d.add(slab(rect(4, 11.4, 0.6, 5.6, 26.3), 1.6, 0.4).at(0, 0, 0.5), "#101113");
      } else { slider(d, -2.9, 76, 3.7, 20); cardDoor(d, -1.4, 50.6, 12, 21.4); usbSocket(d, -2.9, 30.8); }
    });
  } };

  D["tascam-x6"] = { size: [75, 174.3, 37.2], view: { yaw: 26, pitch: 14 }, mics: [[-30, 163, -9, 13], [30, 163, 9, 13]], build(d) {
    const deck = 14.6, face = 18.6;
    portacapture(d, { half: 37.5, top: 136.8, deck, panel: 35, face, ledge: 56, strap: { z: [-4.4, 8.7], wide: 6.2, high: 10.3, bar: 1.4, colour: BLACK } });
    // The back is rounded at the sides and the bottom, and its lower half is the battery cover.
    const top = 136.8, deep = 18.1, split = 68.6, round = 7;
    const outline = (w, y0, y1) => mirrored([...(y0 ? [[w, y0]] : [...[6, 12, 18, 24].map((x) => [x, arc(x)]), [w, arc(w), 8]]), y1 === top ? [w, top, 8] : [w, y1]]);
    for (const [y0, y1] of [[split, top], [0, split]]) {
      const back = slab(outline(36.5, y0, y1), deep + SEAM, { f: 0, b: [round, 8] }).at(0, 0, (SEAM - deep) / 2);
      d.add(back.map(([x, y, z]) => [x, y0 && y < y0 + round + 1 ? y0 : y1 === split && y > y1 - round - 1 ? y1 : y1 === top && y > top - 9 ? top - (top - y) * 0.2 : y, z]), BLACK);
    }
    d.in((m) => m.ry(180).at(0, 0, -deep), () => {
      for (const [x, y] of [[26, 130.3], [20, 21.2]]) for (const s of [-1, 1]) d.add(box(9.3, 5, 1, 2.4, 0.4).at(s * x, y, 0.3), RUBBER);
      for (let i = 0; i < 3; i++) d.ink(sheet(rect(7.5, 0.7, 0.3, 0, split - 3 - i * 1.5)), "#191a1d");
      d.add(knob(4.4, 0.7, 0.2).at(0, 90.8, 0), PALE, { mat: "metal" }); hole(d, 2.7, 0, 90.8, 0.76);
    });
    // The plate over the socket for a Bluetooth adapter.
    d.in((m) => m.rz(-9).at(-21.4, arc(21.4) + 0.3, 5.4), () => onBottom(d, 0, () => d.add(box(15.2, 8.8, 1, 1, 0.4), "#33363b")));
    const z = face + 0.06;
    // The hollow at the top edge, and the slot under it.
    d.ink(sheet([[-23.6, 135.8], [-14.4, 128.2], [14.4, 128.2], [23.6, 135.8]]).at(0, 0, z), "#2c2e33");
    stroke(d, [[-23.6, 135.8], [-14.4, 128.2], [14.4, 128.2], [23.6, 135.8]], 0.8, z, "#6b7076");
    d.ink(sheet(rect(6, 1.8, 0.5, 0, 123.7)).at(0, 0, z), "#0d0e10");
    for (const s of [-1, 1]) d.label(s < 0 ? "1" : "2", 2.2, s * 27.3, 131, z, WHITE);
    d.label("TASCAM", 4, 0, 117.4, z, WHITE, { wide: 1.3 }); d.label("Portacapture X6", 2.7, 0, 111.3, z, WHITE);
    d.add(slab(rect(64.5, 43.8, 2.5, 0, 86), 1, 0.4).at(0, 0, face), "#33363b");
    const s = face + 0.56;
    d.ink(sheet(rect(61, 40.4, 1.6, 0, 86)).at(0, 0, s), "#0b0c0e");
    const put = (o, c) => d.ink(sheet(o).at(0, 0, s), c, "screen"), word = (t, h, x, y, c = WHITE, o) => d.ink(text(t, h, o).at(x, y, s), c, "screen");
    put(rect(49.8, 36.8, 0, 0, 85.2), "#15171a");
    put(rect(49.8, 3.6, 0, 0, 101.8), "#0b479c"); word("MANUAL", 1.7, -23.8, 101.8, WHITE, { align: -1 }); put(rect(3.8, 1.5, 0.3, 22, 101.8), WHITE);
    put(rect(38, 7.2, 0.5, -5.2, 95.8), "#e8202c"); word("00:00:00", 3.6, 12.6, 96.8, WHITE, { align: 1 }); put(rect(5.4, 3.2, 0.9, -20, 97), WHITE); put(circle(1, -20, 97), "#e8202c"); word("TASCAM_0001", 1.4, -22.4, 93.4, WHITE, { align: -1 });
    for (const [y, t] of [[94.2, "HOME"], [83.4, "INPUT"], [72.6, "MIXER"]]) { put(rect(9.8, 10.2, 0, 19.9, y), y > 90 ? "#777b80" : "#33363b"); word(t, 1.9, 19.9, y); }
    [8.8, 14, 12.4, 14.7].forEach((h, i) => { const x = -21.1 + i * 6.2; put(rect(3, 8.2, 0, x, 76.6), "#14b53a"); put(rect(3, h - 8.2, 0, x, 80.7 + (h - 8.2) / 2), "#f2e21f"); if (h > 13) put(rect(3, 1.6, 0, x, 71.7 + h), "#f29a1f"); });
    for (const [x, h] of [[4.9, 12.2], [10, 14]]) { put(rect(1.6, 8, 0, x, 73.8), "#14b53a"); put(rect(1.6, h - 8, 0, x, 77.8 + (h - 8) / 2), "#f2e21f"); }
    for (const [x, w, t] of [[-18, 11.2, "MIC"], [-8.8, 5, "3"], [-2.4, 5, "4"]]) { put(rect(w, 3.6, 0.6, x, 70), "#c2262e"); put(rect(w - 0.8, 2.8, 0.3, x, 70), "#101113"); word(t, 1.7, x, 70); }
    roundKey(d, -21.4, 41, deck, 9.2, 9.2, "stop"); roundKey(d, 0, 41, deck, 9.2, 9.2, "play"); roundKey(d, 20.7, 41, deck, 12.4, 9.2, "rec");
    d.label("HOME", 2, -21.4, 48.2, deck, WHITE); d.label("REC", 2, 20.7, 48.2, deck, WHITE);
    for (const q of [-1, 1]) {
      smallKey(d, q * 22.8, 28, deck); smallKey(d, q * 22.8, 16.9, deck);
      for (const k of [-0.8, 1.2]) d.ink(sheet([[q * (22.8 + k - 0.9), 31.2], [q * (22.8 + k + 0.9), 32.1], [q * (22.8 + k - 0.9), 33]]).at(0, 0, deck), WHITE);
      d.label(q < 0 ? "MENU" : "MARK", 1.9, q * 22.8, 21.2, deck, WHITE);
      d.add(box(1.5, 4.6, 4, 0.3).at(q < 0 ? 19.6 : 26.6, q < 0 ? 4 : 5.2, deck - 2.1), q < 0 ? PALE : RED);
    }
    onTop(d, 136.8, () => d.add(slab(rect(43.8, 29, 3), 1.8, 0.6).at(0, 0, 0.5), "#7f848a"));
    for (const q of [-1, 1]) d.in((m) => m.at(q * 17.9, 136.8, q * 4.3), () => {
      d.add(cyl(11.8, 3.4, 0.3).at(0, 1.7, 0), "#8d9298", { mat: "metal" });
      d.add(gripKnob(12.4, 6.6, 36, 0.6, 0.6).rx(-90).at(0, 3.4, 0), DEEP);
      // A neck that bends outwards, and the can with three open rings.
      d.add(lathe([[10.8, 9.9], [10.4, 11], [8, 13.4], [4, 14.6]], 34), BLACK);
      d.add(tube([[0, 7, q * 3.4], [-q * 2.6, 13.4, q * 4.6, 5], [q * 4.8, 19.9, q * 4.6]], 6.5, { n: 26 }), BLACK);
      d.in((m) => m.rz(-q * 49).at(q * 4.6, 19.7, q * 4.6), () => {
        d.add(lathe([[6.6, -0.6], [7.5, 0.4], [7.5, 5.4], [6.9, 5.4], [6.9, 5.5]], 38), STEEL, { mat: "metal" });
        d.add(lathe([[6.8, 5.4], [6.8, 15]], 38), "#57534a", { mat: "mesh" });
        for (const [a, b] of [[7.2, 9], [10.8, 12.6], [14.4, 19]]) d.add(lathe([[7.1, a], [7.5, a + 0.2], [7.5, b - 0.3], [7.1, b]], 38), STEEL, { mat: "metal" });
        for (let i = 0; i < 4; i++) d.in((m) => m.at(0, 0, 7).ry(45 + i * 90), () => d.add(box(1.8, 10, 0.9, 0.2).at(0, 10, 0), STEEL, { mat: "metal" }));
        onTop(d, 19.06, () => d.ink(sheet(circle(6.2, 0, 0, 34)), "#7d8288", "mesh"));
      });
    });
    onLeft(d, -37.5, () => {
      socketPad(d, 1, [114, 88.3], 13.6);
      for (const y of [114, 88.3]) socket(d, 1, y, () => xlr(d, 10.6, 0, 0, 0));
      for (const y of [67.3, 51.7, 36.4]) jack(d, 7.7, y);
      d.ink(sheet(rect(7.4, 17, 3.7, 1.1, 22.6)).at(0, 0, 0.04), "#101113");
      for (const k of [-1, 1]) d.add(box(5.8, 7.4, 1.6, 2, 0.5).at(1.1, 22.6 + k * 3.9, 0.5), GREY);
    });
    onRight(d, 37.5, () => { cardDoor(d, -2.4, 92, 11.7, 21.9); usbSocket(d, -4.2, 71.6); slider(d, -4.2, 50, 3.1, 18); });
  } };

  D["tascam-dr100mk3"] = { size: [80, 155.7, 35], view: { yaw: 24, pitch: 14 }, mics: [[-29, 146, 0, 12], [29, 146, 0, 12]], build(d) {
    backOf(d, 16.5, 58, 10, 66, 92);
    d.add(slab(poly([[-37, 0, 4], [37, 0, 4], [40, 8, 4], [40, 126, 4], [35, 132, 3], [-35, 132, 3], [-40, 126, 4], [-40, 8, 4]]), 33, { f: 2, b: 3 }), BLACK);
    d.add(slab(rect(37, 30, [3, 3, 0, 0], 0, 139), 31, 2), BLACK);
    const z = 16.56;
    speaker(d, 0, 142, 15.56, 9, 7, 2.6, 0.72);
    // Directional microphones standing at the corners.
    for (const s of [-1, 1]) d.in((m) => m.at(s * 29, 130, 0), () => {
      d.add(lathe([[10, 0], [10.6, 1], [10.6, 4], [9.8, 5]], 36), DEEP);
      d.add(lathe([[9.8, 5], [9.8, 21]], 36), "#a7abb0", { mat: "mesh" });
      d.add(lathe([[10.2, 20.6], [10.4, 21], [10.4, 23.4], [9.6, 24.4], [9, 24.4]], 36), STEEL, { mat: "metal" });
      onTop(d, 24.5, () => d.ink(sheet(circle(8.8, 0, 0, 36)), "#a7abb0", "mesh"));
      for (const a of [20, 140, 260]) d.in((m) => m.at(0, 0, 9.9).ry(a), () => d.add(box(2.4, 17, 1, 0.3).at(0, 13, 0), STEEL, { mat: "metal" }));
    });
    d.label("TASCAM", 4.8, 0, 125.4, z, WHITE, { wide: 1.2 });
    d.ink(sheet(rect(54, 57, 1.5, 0, 93.4)).at(0, 0, z), "#1a1b1f");
    display(d, 45, 46, 0, 92.6, z + 0.06, "recorder", { back: "#a9c9c4", ink: "#1f2c2c" });
    d.label("DR-100mkIII", 2, 0, 118.7, z + 0.06, PALE);
    const key = (x, y, r = 4, c = GREY) => d.add(knob(r, 1.8, 0.7).at(x, y, z - 0.2), c);
    key(-26, 59, 3.6);
    for (const x of [-11, 4.6, 22]) { d.ink(sheet(rect(8, 3.8, 1.9, x, 59)).at(0, 0, z), "#0e0f12"); d.add(knob(1.8, 1.6, 0.4).at(x - 1.8, 59, z), PALE); }
    for (const x of [-25.5, -9]) for (const y of [45, 30]) key(x, y);
    key(-25.5, 14.6); key(-9, 14.6);
    d.add(gripKnob(14, 2.6, 12, 1, 0.8).at(15.6, 38, z - 0.2), DEEP); d.add(knob(6.4, 3.2, 0.6).at(15.6, 38, z - 0.2), GREY);
    d.add(slab(rect(12.6, 7.6, 3.8, 14, 14.6), 1.2, 0.4).at(0, 0, z), RED); d.add(slab(rect(10.6, 5.6, 2.8, 14, 14.6), 2.2, 0.6).at(0, 0, z + 0.4), DEEP);
    d.add(gripKnob(15, 4.4, 34).ry(90).at(37.4, 101, 1), DEEP); d.add(lathe([[13, 0], [13, 0.8], [10.8, 0.8], [10.8, 0]], 36).rz(-90).at(41.7, 101, 1), RED);
    onBottom(d, -0.05, () => { for (const x of [-20, 20]) combo(d, 12, x, 0, 0); });
  } };

  D["tascam-dr05x"] = { size: [61, 141, 26], view: { yaw: 24, pitch: 13 }, mics: [[-24, 130, 0, 9], [24, 130, 0, 9]], build(d) {
    backOf(d, 12.5, 40, 12, 72, 92);
    d.add(slab(poly([[-25.4, 0, 7], [25.4, 0, 7], [26, 60, 60], [26, 119, 5], [15, 134, 3], [-15, 134, 3], [-26, 119, 5], [-26, 60, 60]]), 25, { f: 2.5, b: 4 }), BLACK);
    const z = 12.56;
    // Capsules set in the cut corners, behind guards.
    for (const s of [-1, 1]) d.in((m) => m.at(0, -4, 0).rz(-s * 48).at(s * 18.6, 125, 0), () => {
      d.add(lathe([[6.6, 0], [7, 0.6], [7, 6]], 32), DEEP);
      d.add(lathe([[7.2, 5.6], [7.6, 6], [7.6, 7.6], [7.2, 8]], 32), "#a3262a", { mat: "metal" });
      d.add(lathe([[6.8, 8], [6.8, 12]], 32), PALE, { mat: "mesh" });
      d.add(lathe([[7, 11.6], [7.2, 12], [7.2, 13.2], [6.4, 14]], 32), STEEL, { mat: "metal" });
      onTop(d, 14.06, () => d.ink(sheet(circle(5.8, 0, 0, 30)), "#7d8288", "mesh"));
    });
    for (const s of [-1, 1]) d.add(slab(poly([[s * 11, 130], [s * 15, 141, 2], [s * 19, 141, 2], [s * 17, 130]]), 18, 1.2), BLACK);
    for (const s of [-1, 1]) { d.ink(sheet(rect(4, 3.6, 0.8, s * 5.6, 128)).at(0, 0, z), PRINT); d.label(s < 0 ? "L" : "R", 2.2, s * 5.6, 128, z + 0.06, DEEP); }
    d.label("TASCAM", 4.4, 0, 117.6, z, WHITE, { wide: 1.2 });
    d.add(slab(rect(43, 39, 2, 0, 93.5), 1, 0.4).at(0, 0, z), "#141519");
    for (const [x, c] of [[-7.5, PALE], [7.5, RED]]) d.ink(sheet(rect(3.6, 1.6, 0.6, x, 108)).at(0, 0, z + 0.56), c);
    display(d, 39.5, 20.5, 0, 92, z + 0.56, "recorder", { back: "#bcd8e6", ink: "#27324f" });
    d.label("DR-05X", 2.6, 0, 78, z + 0.56, WHITE, { slant: 0.2 });
    d.add(knob(5, 1.8, 0.8).at(-12.4, 62.4, z - 0.2), DEEP); d.ink(sheet(rect(2.6, 2.6, 0, -12.4, 62.4)).at(0, 0, z + 1.66), PALE);
    d.add(knob(5.6, 1.8, 0.8).at(12.4, 62.4, z - 0.2), DEEP); d.ink(sheet(circle(2, 12.4, 62.4)).at(0, 0, z + 1.66), RED);
    ringPad(d, 0, 33.4, z);
    d.label("LINEAR PCM RECORDER", 1.6, 0, 7.6, z, PRINT);
  } };

  D["tascam-dr07x"] = { size: [68, 158, 26], view: { yaw: 24, pitch: 13 }, mics: [[0, 149, 0, 24]], build(d) {
    backOf(d, 12.5, 40, 12, 72, 92);
    const z = 12.56;
    d.add(slab(mirrored([[26.5, 0, 8], [27.5, 60, 60], [25.6, 112, 22], [34, 130, 7], [31.4, 143, 3], [23, 145, 2], [8, 135, 8]]), 25, { f: 2.5, b: 4 }), BLACK);
    d.add(box(18, 8, 12, 2, 1).at(0, 136, -4), "#565b62");
    // The microphones turned inwards, one in front of the other.
    for (const s of [-1, 1]) d.in((m) => m.rz(s * 50).at(s * 21.5, 142, -s * 1.5), () => redCapsule(d, 7.4));
    d.label("TASCAM", 4.4, 0, 120.6, z, WHITE, { wide: 1.2 });
    d.add(slab(rect(47, 40, 2, 0, 94), 1, 0.4).at(0, 0, z), "#141519");
    for (const [x, c] of [[-7.4, PALE], [7.4, RED]]) d.ink(sheet(rect(3.8, 1.6, 0.6, x, 109)).at(0, 0, z + 0.56), c);
    display(d, 41, 21.4, 0, 92.6, z + 0.56, "recorder", { back: "#bcd8e6", ink: "#27324f" });
    d.label("DR-07X", 2.6, 0, 77.6, z + 0.56, WHITE, { slant: 0.2 });
    d.label("HOME", 1.7, -12.2, 69.6, z, PRINT); d.label("RECORD", 1.7, 12.2, 69.6, z, PRINT);
    key(d, 5, -12.2, 62, z, "stop", { high: 1.8 }); key(d, 5.6, 12.2, 62, z, "rec", { high: 1.8 });
    ringPad(d, 0, 33.6, z);
    d.label("LINEAR PCM RECORDER", 1.6, 0, 8, z, PRINT);
  } };
  D["tascam-dr40"] = { size: [70, 155, 35], view: { yaw: 24, pitch: 13 }, mics: [[0, 140, 0, 23]], build(d) {
    backOf(d, 17, 48, 10, 74, 96);
    const z = 17.06, o = (k) => mirrored([[35 - k, k * 0.4, 3], [35 - k, 128, 3], [30 - k * 0.6, 135, 2], [22, 135, 3], [9, 126, 14]]);
    d.add(slab(o(0), 25, { f: 1, b: 4 }).at(0, 0, -4.5), BLACK);
    d.add(slab(o(1), 9.4, { f: 2, b: 0 }).at(0, 0, 12.3), "#42454b");
    // The microphones turned inwards, each with a guard on its outer side.
    for (const s of [-1, 1]) {
      d.in((m) => m.rz(s * 48).at(s * 21.5, 133, -s * 1.5), () => redCapsule(d, 7.2));
      for (const y of [-9, 7]) d.add(tube([[s * 25, 133, y], [s * 24, 141, y, 4], [s * 13, 154, y]], 1.3), DEEP);
      d.add(tube([[s * 13, 154, -9], [s * 13, 154, 7]], 1.3), DEEP);
      d.add(knob(1.6, 0.8, 0.2).at(s * 27, 131, z - 0.2), "#23252a");
    }
    d.label("TASCAM", 4.6, 0, 118, z, WHITE, { wide: 1.2 });
    d.add(slab(rect(54, 45, 2, 0, 91), 1, 0.4).at(0, 0, z), "#141519");
    d.label("DR-40X LINEAR PCM RECORDER", 2.1, 0, 109, z + 0.56, WHITE);
    display(d, 48, 24.4, 0, 92.6, z + 0.56, "recorder", { back: "#a9dbe0", ink: "#233a5c" });
    for (const x of [-17, 0, 17]) d.add(box(15.4, 5, 1.4, 0.8, 0.4).at(x, 72.6, z + 0.4), "#26282d");
    for (const [y, c] of [[108, PALE], [100, RED], [92.4, PALE]]) d.ink(sheet(rect(3.2, 1.8, 0.4, -30.6, y)).at(0, 0, z), c);
    for (const [t, x] of [["HOME", -15], ["PLAY", 0], ["RECORD", 16]]) d.label(t, 1.7, x, 66, z, PRINT);
    key(d, 4.2, -15, 58.8, z, "stop", { high: 1.8 }); key(d, 4.2, 0, 58.8, z, "play", { high: 1.8 });
    d.add(slab(rect(14.6, 10.6, 5, 16, 58.8), 1.4, 0.4).at(0, 0, z), RED); d.add(slab(rect(12.4, 8.4, 4, 16, 58.8), 1.8, 0.5).at(0, 0, z + 0.4), DEEP); d.ink(sheet(circle(2, 16, 58.8)).at(0, 0, z + 1.36), RED);
    ringPad(d, 0, 30.4, z);
  } };
  D["zoom-h4n-pro"] = { size: [73, 157.2, 37], view: { yaw: 24, pitch: 14 }, mics: [[0, 151, -1, 13]], build(d) {
    backOf(d, 15, 48, 14, 72, 92);
    d.add(slab(rect(68, 121, 5, 0, 60.5), 30, 2), BLACK);
    // Rubber armour down both sides, open over the front.
    for (const s of [-1, 1]) d.add(slab(poly([[36.5, 0, 5], [36.5, 121, 6], [26, 121, 3], [30, 108, 4], [30, 18, 4], [24, 0, 3]].map(([x, y, r]) => [s * x, y, r])), 35, { f: 2, b: 3 }), "#2b2e33");
    d.add(slab(rect(60, 12, 2, 0, 6), 34, 2), "#2b2e33");
    // The head, with a horn at each side holding a capsule.
    d.add(slab(mirrored([[0, 130, 24], [13, 131.5, 10], [22, 145, 2.5], [28.5, 147.5, 2.5], [36.4, 139, 3], [29.5, 125, 7], [31, 118]]), 25, 2.4), BLACK);
    const z = 15.06;
    d.label("ZOOM", 4.8, 0, 126, 12.56, PRINT, { wide: 1.7 });
    for (const [x, c] of [[-9, RED], [0, DEEP], [9, DEEP]]) d.ink(sheet(circle(1, x, 120.6)).at(0, 0, 12.56), c);
    d.add(slab(rect(52, 52, 2.5, 0, 89), 1.2, 0.5).at(0, 0, z), "#24262a");
    display(d, 45, 32, 0, 88, z + 0.66, "recorder", { back: "#a9b8e8", ink: "#232c66" });
    d.label("STEREO  4CH  MTR", 2, 0, 110.4, z + 0.66, PRINT);
    for (const x of [-20, -9, 2, 13]) d.add(box(7, 3, 1.8, 0.8, 0.5).at(x, 60.6, z + 0.4), GREY);
    d.add(slab(poly([[-25, 21, 4], [25, 21, 4], [27, 45, 5], [27, 57, 2], [-27, 57, 2], [-27, 45, 5]]), 1.2, 0.5).at(0, 0, z), "#24262a");
    for (const [x, y] of [[-14, 50], [0, 50], [-14, 39], [0, 39]]) d.add(box(9.6, 6, 1.8, 1.4, 0.6).at(x, y, z + 1), GREY);
    d.add(knob(6.6, 1, 0.4).at(17, 48.6, z + 0.5), "#e0484c"); d.add(knob(4.6, 1.8, 0.6).at(17, 48.6, z + 0.5), DEEP);
    d.label("H4n Pro", 4.6, 0, 29, z + 0.66, WHITE);
    for (const [x, y] of [[-32.6, 115], [32.6, 115], [-32.6, 13], [32.6, 13]]) d.add(knob(1.8, 0.8, 0.3).at(x, y, 17.4), GREY);
    for (const [s, dz] of [[-1, 4.8], [1, -6.6]]) d.in((m) => m.rz(s * 60).at(s * 25, 139.5, dz), () => {
      d.add(cyl(6.2, 9, 0.6).at(0, 1, 0), DEEP);
      capsule(d, 5.7, 31, { bands: 3, n: 12, body: "#5e6369", face: "#5e6369" });
    });
    onLeft(d, -36.56, () => { for (const y of [84, 66, 48]) d.ink(sheet(rect(7, 13, 3, 0, y)), "#141518"); });
    onRight(d, 36.56, () => { d.add(gripKnob(7, 2.4, 20).at(0, 92, 0), GREY); d.ink(sheet(rect(7, 13, 3, 0, 66)), "#141518"); });
    onBottom(d, -0.05, () => { for (const x of [-18, 18]) combo(d, 11, x, 0, 0); });
  } };

  D["zoom-h5"] = { size: [66.8, 135.2, 42.1], view: { yaw: 24, pitch: 14 }, mics: [[0, 184, -1, 18]], build(d) {
    backOf(d, 21, 50, 10, 76, 100);
    d.add(slab(poly([[-31, 0, 6], [31, 0, 6], [33.4, 14, 14], [31.5, 72, 40], [33.4, 110, 30], [32.6, 135, 5], [-32.6, 135, 5], [-33.4, 110, 30], [-31.5, 72, 40], [-33.4, 14, 14]]), 38, { f: 3, b: 5 }).at(0, 0, -2), "#3a3f4a");
    const z = 17.06;
    d.add(slab(rect(46, 41, 5, 0, 108.6), 1.4, 0.6).at(0, 0, z), "#17181c");
    display(d, 38, 31, 0, 109, z + 0.76, "recorder", { back: "#c3cadb", ink: "#2a2f55" });
    // Two gain knobs under a guard bar.
    for (const s of [-1, 1]) d.add(gripKnob(9.4, 7, 28).at(s * 15.6, 77, z - 0.4), DEEP);
    d.add(tube([[-31, 75, z - 3], [-31, 75, z + 10, 4], [31, 75, z + 10, 4], [31, 75, z - 3]], 1.9), STEEL, { mat: "metal" });
    const key = (x, y, r = 4, c = DEEP) => d.add(knob(r, 1.8, 0.7).at(x, y, z - 0.2), c);
    for (const x of [-18, -6, 6, 18]) { key(x, 55, 3.4); d.ink(sheet(circle(0.6, x, 60.6)).at(0, 0, z), RED); }
    key(-18, 40.6); key(0, 40.6); key(18, 40.6, 4.8); d.ink(sheet(circle(2, 18, 40.6)).at(0, 0, z + 1.66), RED); key(-18, 28); key(0, 28);
    d.label("H5", 4.4, 0, 17.6, z, PRINT); d.label("ZOOM", 4.8, 0, 7, z, PRINT, { wide: 1.7 });
    onBottom(d, -0.05, () => { for (const x of [-16, 16]) combo(d, 11.6, x, -2, 0); });
    // The XY capsule block, with its own knob and bar.
    d.add(slab(poly([[-28, 134], [28, 134], [30.5, 138, 2], [30.5, 154, 5], [25, 159, 4], [-25, 159, 4], [-30.5, 154, 5], [-30.5, 138, 2]]), 34, 3).at(0, 0, -2), "#a9aba6");
    d.add(gripKnob(9, 6, 28).at(0, 146, 14.6), DEEP);
    d.add(tube([[-23, 148.6, 13], [-23, 148.6, 24, 4], [23, 148.6, 24, 4], [23, 148.6, 13]], 1.8), STEEL, { mat: "metal" });
    for (const [s, dz] of [[-1, 5.4], [1, -7]]) d.in((m) => m.rz(s * 42).at(s * 23, 165, dz), () => {
      d.add(lathe([[7, -5], [11, -4], [11.4, -3], [11.4, 0], [10.6, 1], [8, 1.4]], 32), DEEP);
      capsule(d, 7.6, 32, { bands: 2, n: 14 });
    });
    for (const s of [-1, 1]) d.add(tube([[s * 25, 156, -8], [s * 31, 164, -10, 5], [s * 30, 172, -8, 5], [s * 24, 172, -4]], 1.6), DEEP);
  } };

  D["zoom-h1n"] = { size: [50, 137.5, 32], view: { yaw: 24, pitch: 14 }, mics: [[0, 122, 0, 14]], build(d) {
    backOf(d, 13.5, 28, 8, 66, 80);
    d.add(slab(mirrored([[23, 104, 10], [21.5, 92, 20], [19, 62, 60], [18.6, 0, 3]]), 27, { f: [3, 2.4], b: [4, 4] }), "#474b51");
    // The cage: ribs rising from the shoulders to a ring round the top.
    for (const [a, r] of [[0, 25], [180, 25], [48, 19], [132, 19], [228, 19], [312, 19]]) d.in((m) => m.ry(a), () => d.add(tube([[r * 0.78, 98, 0], [r * 0.98, 114, 0, 14], [r * 0.94, 128, 0, 12], [r * 0.5, 136, 0]], 2.1, { n: 10 }).scale(1, 1, 2.3), "#3f4349"));
    d.add(lathe([[11, 134], [13.6, 134], [14, 135.4], [13, 137], [11, 137]], 36), "#3f4349");
    onTop(d, 137.05, () => d.ink(sheet(circle(10.6, 0, 0, 32)), "#17181b"));
    for (const [s, dz] of [[-1, 4], [1, -4]]) d.in((m) => m.rz(s * 45).at(s * 10.5, 109, dz), () => capsule(d, 5.6, 22, { bands: 2, n: 12, body: "#84898f" }));
    const z = 13.56;
    d.add(gripKnob(7.4, 4, 26).at(0, 106.4, z - 2), DEEP);
    d.label("ZOOM", 2.8, 0, 96, z, PRINT, { wide: 1.7 });
    d.add(slab(rect(34, 25, 2.4, 0, 81.4), 1, 0.4).at(0, 0, z), "#1a1b1f");
    display(d, 29, 17.6, 0, 83, z + 0.56, "recorder", { back: "#d5dade", ink: "#2b2e33" });
    for (const x of [-12.4, -4.2, 4.2, 12.4]) d.add(box(6.8, 2.8, 1.4, 0.6, 0.4).at(x, 63, z), DEEP);
    d.add(knob(5, 1, 0.4).at(0, 53.6, z - 0.2), WHITE); d.add(knob(2.2, 1.6, 0.5).at(0, 53.6, z - 0.2), RED);
    for (const x of [-6, 6]) for (const y of [43.6, 35.4]) d.add(box(8, 5, 1.6, 1.2, 0.5).at(x, y, z), DEEP);
    speaker(d, 0, 21.6, z, 6, 6, 1.5, 0.42);
    d.label("H1n", 4.8, 0, 11.4, z, WHITE);
    onRight(d, 19.4, () => d.add(box(5, 8, 2, 1, 0.5).at(0, 84, 1.6), RED));
  } };

  // Stood up with its display to the viewer, sockets on the top end.
  D["zoom-f3"] = { size: [75, 77.3, 47.8], view: { yaw: 28, pitch: 26 }, build(d) {
    const CASE = "#4b4f55", half = [[17, 26, 3], [27, 37, 1.5], [31.3, 38.6, 1.5], [37.5, 33, 1.5], [37.5, 28.6, 1.5], [25.8, 17, 4], [25.8, -17, 4], [37.5, -28.6, 1.5], [37.5, -33, 1.5], [31.3, -38.6, 1.5], [27, -37, 1.5], [17, -26, 3]];
    // The dark core, then the frame: four corner legs that run front to back.
    d.add(slab(rect(63, 64, 2), 42, { f: 5, b: 1 }).at(0, 0, -1), "#2a2c31");
    const plate = mirrored(half);
    d.add(slab(plate, 13, { f: [3.4, 3], b: 0.6 }).at(0, 0, 17.4), CASE);
    for (const x of [-1, 1]) for (const y of [-1, 1]) d.add(slab(poly([[20, 29], [27, 36.8, 1.5], [31.3, 38.4, 1.5], [37.3, 33, 1.5], [37.3, 28.6, 1.5], [28, 19]].map(([a, b, r]) => [a * x, b * y, r])), 40, { f: 0, b: 3 }).at(0, 0, -3.9), CASE);
    const z = 23.96;
    d.label("ZOOM", 4.4, 0, 18.6, z, PRINT, { wide: 1.7 }); d.label("F3", 3, -8, 13.6, z, PRINT); d.label("Field Recorder", 1.7, 6, 13.6, z, PRINT);
    d.add(slab(rect(37.4, 25.2, 2, 0, -1.8), 1.2, 0.4).at(0, 0, z), "#17181c");
    display(d, 31, 19.6, 0, -1.6, z + 0.66, "wave", { back: "#cfd6e6", ink: "#36418c" });
    for (const x of [-13.2, -4.4, 4.4, 13.2]) d.add(box(8, 3.2, 2, 0.8, 0.5).at(x, -19.4, z), DEEP);
    d.add(box(4, 2.4, 2, 0.6, 0.4).at(23.6, 8.6, 22.6), "#e2683a");
    // Bars at the back between the legs, sockets, side keys.
    for (const s of [-1, 1]) d.add(cyl(2, 58, 0).at(s * 35, 0, -19), STEEL, { mat: "metal" });
    onTop(d, 32.05, () => { for (const x of [-12.2, 12.2]) xlr(d, 10.4, x, 2, 0); });
    onLeft(d, -31.56, () => { for (const y of [10, 0, -10]) d.add(box(7, 7, 1.6, 1, 0.5).at(-4, y, 0.4), GREY); });
    onBottom(d, -32.05, () => { for (const x of [-16, -3]) { d.add(knob(4.4, 1, 0.3).at(x, 0, 0), GREY); hole(d, 2.2, x, 0, 1.06); } d.add(box(16, 6, 1.4, 1, 0.4).at(15, 0, 0.4), GREY); });
  } };

  D["olympus-lsp4"] = { size: [39.6, 108.9, 14.4], view: { yaw: 24, pitch: 13 }, mics: [[-18, 102, 0, 8], [18, 102, 0, 8]], build(d) {
    backOf(d, 7, 28, 0, 0, 52);
    const z = 7.06, BODY = "#2c313a";
    d.add(slab(poly([[-19.8, 0, 3], [19.8, 0, 3], [19.8, 97, 3], [9, 108.9, 9], [-9, 108.9, 9], [-19.8, 97, 3]]), 14, 1.8), BODY);
    // Two large microphones on the shoulders, and a third behind the dome.
    for (const s of [-1, 1]) d.in((m) => m.at(0, -4, 0).rz(-s * 52).at(s * 14.6, 99, 0), () => {
      d.add(lathe([[6, 0], [6.9, 0.8], [6.9, 5]], 32), "#3d4552");
      d.add(lathe([[6.4, 5], [6.4, 8]], 32), "#8d9298", { mat: "mesh" });
      d.add(lathe([[6.9, 7.6], [7.1, 8], [7.1, 9.6], [6.2, 10.4]], 32), STEEL, { mat: "metal" });
      onTop(d, 10.46, () => d.ink(sheet(circle(5.8, 0, 0, 28)), "#a7abb0", "mesh"));
    });
    d.label("3MIC", 1.9, 0, 103.6, z, WHITE); d.label("OLYMPUS", 3.2, 0, 94.6, z, WHITE, { wide: 1.35 });
    d.ink(sheet(rect(31.5, 37, 1.4, 0, 73.6)).at(0, 0, z), "#15161a"); d.label("LINEAR PCM RECORDER", 1.3, 0, 89.6, z + 0.06, PRINT);
    display(d, 27, 23.4, 0, 74.6, z + 0.06, "recorder", { back: "#a8c0c6", ink: "#22303a" });
    for (const x of [-10, 0, 10]) d.add(box(9.4, 3.4, 1, 0.6, 0.3).at(x, 57.6, z), "#1d2025");
    key(d, 4, -8.6, 47.6, z, "stop", { body: "#1d2025" }); key(d, 4, 8.6, 47.6, z, "rec", { body: "#1d2025", ring: "#8d6a4a" });
    pad(d, 11, 0, 30.4, z - 0.2, { body: "#1d2025", centre: "#2c313a" }); d.ink(sheet(circle(11.6, 0, 30.4, 40), [circle(11, 0, 30.4, 40)]).at(0, 0, z + 0.1), PALE);
    d.add(knob(2.5, 1, 0.4).at(-9.4, 12.6, z - 0.2), "#a9cf4a"); d.add(knob(2.7, 1, 0.4).at(9.6, 12.6, z - 0.2), "#1d2025");
    onLeft(d, -19.86, () => { for (const y of [82, 47]) d.add(box(4.4, 10, 1.4, 1, 0.5).at(0, y, 0), "#1d2025"); });
  } };
  D["olympus-ls11"] = { size: [48, 131.5, 22.4], view: { yaw: 24, pitch: 13 }, mics: [[-23, 130, 0, 10], [23, 130, 0, 10]], build(d) {
    backOf(d, 10.7, 38, 6, 62, 84, "#8d9298");
    const FACE = "#b4b8bd", INK = "#33363b", z = 11.36;
    d.add(slab(poly([[-22, 0, 9], [22, 0, 9], [24, 60, 60], [22.5, 131.5, 7], [-22.5, 131.5, 7], [-24, 60, 60]]), 14, { f: 0.5, b: 3 }).at(0, 0, -3.7), "#4a4e55");
    d.add(slab(poly([[-21, 0.8, 9], [21, 0.8, 9], [23, 60, 60], [21.5, 130.8, 6], [-21.5, 130.8, 6], [-23, 60, 60]]), 8, { f: 2.4, b: 0 }).at(0, 0, 7.3), FACE);
    // Capsules at the top corners, leaning out, each with an orange band.
    for (const s of [-1, 1]) d.in((m) => m.at(0, -8, 0).rz(-s * 45).at(s * 16.6, 124, 0), () => {
      capsule(d, 8.4, 18, { bands: 1, n: 16 });
      d.ink(lathe([[8.5, 5], [8.5, 6.4]], 32), "#e0672c");
    });
    d.label("OLYMPUS", 3.4, 0, 112.6, z, INK, { wide: 1.35 });
    display(d, 34, 30, 0, 92, z, "recorder", { back: "#e08a2c", ink: "#3a1d06", frame: 1.2 });
    key(d, 4.2, -11.4, 62.4, z, "stop", { body: "#d5d8db", ink: DEEP, ring: INK }); key(d, 4.2, 11.8, 62.4, z, "rec", { body: "#d5d8db", ring: "#d8432f" });
    d.ink(sheet(rect(2, 2.6, 0.4, 0, 64)).at(0, 0, z), INK);
    pad(d, 12, 0, 46.8, z - 0.2, { body: "#cfd2d5", centre: "#e3e5e7", mark: INK });
    d.add(knob(2.9, 1, 0.4).at(-14, 33.6, z - 0.2), "#c9a24a");
    for (const x of [-13.2, -4.4, 4.4, 13.2]) d.add(knob(3.3, 1.2, 0.5).at(x, 23.4, z - 0.2), "#1f2126");
    d.label("LINEAR PCM RECORDER", 1.7, 0, 10.4, z, INK); d.label("LS-11", 1.9, 0, 7, z, INK);
    onRight(d, 23.4, () => { d.add(gripKnob(7, 3, 22).at(-1, 88, -0.6), GREY); d.add(box(5, 14, 1.4, 1, 0.5).at(0, 66, 0), "#33363b"); });
  } };
  D["sony-pcm-d50"] = { size: [72, 154.5, 32.7], view: { yaw: -24, pitch: 13 }, mics: [[0, 146, -4, 18]], build(d) {
    backOf(d, 14.5, 58, 6, 40, 70);
    const FACE = "#666a71", z = 14.06;
    // Dark lower body, silver top section.
    d.add(slab(poly([[-34, 0, 5], [34, 0, 5], [35.6, 6, 3], [35.6, 116, 2], [-35.6, 116, 2], [-35.6, 6, 3]]), 28, { f: 1.4, b: 3 }), FACE);
    d.add(slab(rect(71, 14.6, [3, 3, 1, 1], 0, 122.6), 28, { f: 1.4, b: 2 }), SILVER);
    d.label("SONY", 4, 0, 121, z, DEEP, { wide: 1.5 });
    for (const x of [-30, 30]) for (const y of [111, 10]) { d.add(knob(2, 0.6, 0.2).at(x, y, z - 0.1), "#26282c"); }
    for (const x of [-19, -12, 12, 19]) d.ink(sheet(circle(0.8, x, 111)).at(0, 0, z), x === 12 || x === -12 ? RED : "#3a3d42");
    // Two flat discs that turn, each with its capsule; they point inwards here.
    for (const s of [-1, 1]) {
      d.add(knob(10.4, 6, 0.8, 48).at(s * 14, 134, 2), SILVER, { mat: "metal" });
      d.ink(sheet(circle(8.6, s * 14, 134, 40)).at(0, 0, 8.06), "#dfe2e4", "metal"); d.ink(sheet(rect(0.6, 4, 0, s * 14 + s * 4, 139)).at(0, 0, 8.12), RED);
      d.add(cyl(6.4, 12, 1).at(s * 14, 128, -5), SILVER);
      d.in((m) => m.rz(s * 40).at(s * 15.4, 133, -4), () => capsule(d, 7.4, 22, { bands: 2, n: 16 }));
    }
    // The double wire guard and its fixings.
    for (const gz of [3, -9]) d.add(tube([[-33.6, 126, gz], [-34.6, 152.6, gz, 12], [34.6, 152.6, gz, 12], [33.6, 126, gz]], 1.5), STEEL, { mat: "metal" });
    for (const s of [-1, 1]) d.add(knob(4, 3, 0.8).at(s * 33.4, 126, 13), STEEL, { mat: "metal" });
    display(d, 45, 26, -1.6, 85, z + 0.04, "recorder", { back: "#e08a2c", ink: "#3a1d06", frame: 3 });
    for (const x of [-28, 28]) d.add(box(6, 3, 1.4, 0.6, 0.4).at(x, 62, z), "#1a1b1f");
    [-21, -7.4, 7, 21].forEach((x, i) => { d.add(knob(4.5, 0.8, 0.3).at(x, 48, z - 0.2), "#3d4046"); d.add(knob(3.8, 1.9, 0.9).at(x, 48, z - 0.2), i ? "#17181b" : "#d5d8db"); }); d.ink(sheet(circle(1.5, 21, 48)).at(0, 0, z + 1.76), RED);
    [-28, -14, 0, 14, 28].forEach((x, i) => { d.add(knob(4.5, 0.8, 0.3).at(x, 35, z - 0.2), "#3d4046"); d.add(knob(3.8, 1.9, 0.9).at(x, 35, z - 0.2), i < 4 ? "#17181b" : "#d5d8db"); });
    d.label("PCM-D50", 2.2, 0, 19, z, PRINT); d.label("LINEAR PCM RECORDER", 1.7, 0, 14.6, z, PRINT);
    // Level wheel on the right, in its metal frame.
    d.add(gripKnob(11, 6, 28).ry(90).at(33, 88, 0), DEEP); d.add(tube([[33.4, 104, 0], [38.6, 101, 0, 4], [38.6, 75, 0, 4], [33.4, 72, 0]], 1.8), STEEL, { mat: "metal" });
    onLeft(d, -35.6, () => { d.add(knob(6, 3, 0.8).at(0, 88, 0), SILVER, { mat: "metal" }); d.add(box(6, 14, 1.4, 1, 0.5).at(0, 60, 0), "#3a3d42"); });
  } };
  D["marantz-pmd661"] = { size: [93, 165, 36], view: { yaw: -24, pitch: 13 }, mics: [[-37, 152, 17, 8], [37, 152, 17, 8]], build(d) {
    backOf(d, 17, 60, 14, 70, 96);
    const BODY = "#3b3e44", z = 17.06, oval = (w, h, x, y, c = "#1b1c1f") => d.add(slab(rect(w, h, h / 2 - 0.05, x, y), 1.8, 0.6).at(0, 0, z + 0.3), c);
    d.add(slab(rect(93, 146, 3, 0, 89), 34, { f: 1.6, b: 3 }), BODY);
    d.add(slab(rect(93, 13, 2, 0, 9), 32, { f: 1.4, b: 3 }), "#1d1e22"); for (let i = 0; i < 12; i++) for (const y of [7, 10.6]) d.ink(sheet(circle(0.7, -33 + i * 6, y, 8)).at(0, 0, 16.1), i > 8 ? RED : i > 5 ? "#e0a13a" : "#c98a3c");
    // Built-in microphones in the top corners.
    for (const s of [-1, 1]) { d.ink(sheet(rect(12, 16, 2, s * 37, 152)).at(0, 0, z), "#17181b"); d.ink(sheet(rect(9.4, 13.4, 1, s * 37, 152)).at(0, 0, z + 0.05), "#6b7076", "mesh"); }
    d.label("marantz", 5.4, 0, 154.6, z, PRINT, { wide: 1.2 }); d.label("PROFESSIONAL", 2.2, 9, 148.6, z, PRINT);
    d.ink(sheet(rect(69, 54, 3, 0, 110)).at(0, 0, z), "#2a2c31");
    const { put } = display(d, 53, 29, 0, 118, z + 0.06, "none", { back: "#0b0d11", frame: 1.6 });
    put(rect(26, 2.4, 0, -11, 11), WHITE); d.ink(text("00:00:00", 7.4).at(-5, 118.6, z + 0.14), WHITE, "screen"); put(rect(18, 2.2, 0, -15, -5), WHITE); for (const x of [-18, 0, 18]) put(rect(11, 3.4, 0, x, -11), "#b9c4cc");
    for (const x of [-22, 0, 22]) oval(12, 6, x, 91); for (const x of [-34, 34]) oval(9, 5, x, 74);
    // The round pad, then stop, pause and record.
    d.add(knob(15, 1.2, 0.4).at(0, 61, z - 0.2), "#1b1c1f"); for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(0, 61, z + 0.9), () => d.add(slab(sector(6.8, 13.8, -40, 40), 1.4, 0.5), BODY));
    d.add(knob(5.4, 2.6, 0.8).at(0, 61, z - 0.2), BODY);
    for (const [x, r, c] of [[-25.6, 8.4, "#4a4e55"], [0, 8.4, "#4a4e55"], [25.6, 9.4, RED]]) { d.add(knob(r, 0.8, 0.3).at(x, 32, z - 0.1), c); d.add(knob(r - 1.4, 2.2, 0.8).at(x, 32, z - 0.2), "#1b1c1f"); }
    d.ink(sheet(rect(3, 3, 0, -25.6, 32)).at(0, 0, z + 2.06), PRINT); for (const x of [-1, 1]) d.ink(sheet(rect(1, 3.4, 0, x, 32)).at(0, 0, z + 2.06), PRINT); d.ink(sheet(circle(2, 25.6, 32)).at(0, 0, z + 2.06), PRINT);
    d.label("SOLID STATE RECORDER", 1.8, 0, 19, z, PRINT);
    // Wire feet, and the sockets on the right.
    for (const x of [-32, 32]) d.add(tube([[x - 7, 3, 4], [x - 7, -3, 4, 2], [x + 7, -3, 4, 2], [x + 7, 3, 4]], 1.2), STEEL, { mat: "metal" });
    for (const x of [-15, 12]) d.add(tube([[x - 6, 161, 0], [x - 6, 165, 0, 1.6], [x + 6, 165, 0, 1.6], [x + 6, 161, 0]], 1.2), STEEL, { mat: "metal" });
    onRight(d, 46.56, () => { for (const [y, c] of [[134, "#c23a34"], [120, WHITE]]) { d.add(knob(4.4, 2, 0.4).at(0, y, 0), c); hole(d, 1.8, 0, y, 2.06); } hole(d, 2.6, 0, 150, 0.06); for (const y of [92, 66]) d.add(box(7, 13, 1.6, 2, 0.5).at(0, y, 0.2), "#1b1c1f"); speaker(d, 0, 36, 0.06, 5, 5, 3, 0.8); });
    onLeft(d, -46.56, () => { for (const y of [130, 104]) d.add(gripKnob(6, 2.4, 20).at(0, y, 0), "#1b1c1f"); });
  } };
  // The two DR-07 cases that turn their microphones outwards at rest.
  D["tascam-dr07mk2"] = { size: [68, 158, 26], view: { yaw: 24, pitch: 13 }, mics: [[-35, 147, 0, 11], [35, 147, 0, 11]], build(d) {
    backOf(d, 12.5, 40, 12, 72, 92);
    const z = 12.56;
    d.add(slab(mirrored([[26, 0, 7], [27, 60, 60], [26, 114, 24], [34, 130, 4], [29, 140, 4], [16, 131, 10], [10, 133, 3]]), 25, { f: 2.5, b: 4 }), "#33363b");
    d.add(slab(poly([[-11, 130], [11, 130], [8, 138, 3], [-8, 138, 3]]), 16, 2).at(0, 0, -1), "#7d8288");
    for (const s of [-1, 1]) d.in((m) => m.rz(-s * 38).at(s * 27.6, 138.4, 0), () => {
      d.add(lathe([[6, -2], [7.2, 0], [7.2, 5]], 32), PALE, { mat: "metal" }); d.add(lathe([[6.4, 5], [6.4, 13]], 32), "#5b5f66", { mat: "mesh" });
      for (const y of [7.4, 11]) d.add(lathe([[7, y], [7.4, y + 0.3], [7.4, y + 1.5], [7, y + 1.8]], 32), STEEL, { mat: "metal" });
      d.add(lathe([[7, 13], [7.4, 13.4], [7.4, 16.4], [6.4, 17.4]], 32), STEEL, { mat: "metal" }); onTop(d, 17.46, () => d.ink(sheet(circle(6, 0, 0, 28)), "#a7abb0", "mesh"));
    });
    d.label("TASCAM", 4.4, 0, 118, z, WHITE, { wide: 1.2 });
    for (const [x, c] of [[-7.4, PALE], [7.4, RED]]) d.ink(sheet(rect(4, 1.6, 0.6, x, 107)).at(0, 0, z), c);
    d.add(slab(rect(47, 32, 2, 0, 88), 1, 0.4).at(0, 0, z), "#141519");
    display(d, 41, 22, 0, 90.6, z + 0.56, "recorder", { back: "#e59a45", ink: "#3a1d06" }); d.label("DR-07mkII", 2.6, 0, 75.6, z + 0.56, WHITE, { slant: 0.2 });
    d.label("HOME", 1.7, -12.3, 68.6, z, PRINT); d.label("RECORD", 1.7, 12.3, 68.6, z, PRINT);
    key(d, 4.6, -12.3, 61.6, z, "stop", { high: 1.8 }); d.add(slab(rect(13, 9, 4.4, 12.3, 61.6), 2, 0.7).at(0, 0, z + 0.4), DEEP); d.ink(sheet(circle(2, 12.3, 61.6)).at(0, 0, z + 1.46), RED);
    // One round pad with a key at each side and one in the middle.
    d.add(knob(18.4, 1.4, 0.6, 52).at(0, 33.8, z - 0.2), "#1a1b1f"); d.add(knob(6, 2, 0.7).at(0, 33.8, z - 0.2), BLACK); d.ink(sheet([[-1.6, -2.2], [2.4, 0], [-1.6, 2.2]]).at(0, 33.8, z + 1.86), PRINT);
    for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(0, 33.8, z + 1.16), () => { d.add(knob(4.8, 0.9, 0.4).at(12.6, 0, 0), BLACK); d.ink(sheet(k % 2 ? rect(0.8, 3, 0, 12.6, 0) : [[11.4, -1.5], [14.2, 0], [11.4, 1.5]]).at(0, 0, 0.96), PRINT); });
    d.label("LINEAR PCM RECORDER", 1.8, 0, 8, z, PRINT);
  } };
  // Total width includes the two XLR sockets on the left.
  D["tascam-fr-av2"] = { size: [99, 80.4, 40.3], view: { yaw: 26, pitch: 16 }, build(d) {
    const X = 6.2, z = 18.06, GREEN = "#6cc04a";
    backOf(d, 20, 58, 12, 62);
    d.add(slab(rect(86.6, 78, 9, X, 39), 38, { f: [6, 5], b: 3 }).at(0, 0, -1), "#34363a");
    d.add(slab(rect(6, 26, 2, X + 43.4, 56), 24, 1.6), "#2a2c30");
    d.add(slab(poly([[X - 30.6, 71, 5], [X + 30.6, 71, 5], [X + 30.6, 30, 5], [X + 26, 26, 2], [X - 26, 26, 2], [X - 30.6, 30, 5]]), 1, 0.3).at(0, 0, z), "#0e0f12");
    for (const s of [-1, 1]) stroke(d, [[X + s * 25, 70], [X + s * 29.6, 70], [X + s * 29.6, 31], [X + s * 25, 26.8]], 0.9, z + 0.56, "#d6312a");
    d.label("TASCAM", 4.6, X, 66.4, z + 0.56, WHITE, { wide: 1.2 });
    const { put } = display(d, 41, 31, X, 46.4, z + 0.56, "none", { back: "#15171c" });
    put(rect(41, 3, 0, 0, 14), "#3b57b8"); put(rect(41, 8, 0, 0, 8.4), "#c9302c"); d.ink(text("00:00:00", 4.6).at(X - 2, 54.8, z + 0.7), WHITE, "screen");
    for (const [w, y] of [[13, 1.6], [21, -3], [14, -6.6], [20, -9.4]]) put(rect(w, y > -4 ? 2.4 : 1.4, 0, w / 2 - 9, y), GREEN); for (let i = 0; i < 4; i++) put(rect(9.4, 3.2, 0.3, -15.4 + i * 10.3, -13.6), "#6b7076");
    d.label("FR-AV2", 2.3, X, 28.4, z + 0.56, WHITE);
    d.ink(sheet(rect(54, 3.6, 0.8, X, 22.8)).at(0, 0, z), "#0e0f12");
    for (let i = 0; i < 4; i++) { d.label("F1", 1.9, X - 19.4 + i * 12.8, 22.8, z + 0.06, PRINT); d.add(box(9.6, 5.4, 2, 1, 0.5).at(X - 25 + i * 12.6, 12.8, z), "#232529"); d.label("STOP", 1.5, X - 25 + i * 12.6, 18, z, PRINT); }
    d.add(knob(5, 1, 0.3).at(X + 26, 13, z - 0.2), "#17181b"); d.add(knob(4, 2, 0.6).at(X + 26, 13, z - 0.2), "#3a2a2a"); d.ink(sheet(circle(1.8, X + 26, 13)).at(0, 0, z + 1.86), RED); d.label("REC", 1.9, X + 31, 20, z, PRINT);
    onTop(d, 78, () => { d.add(box(21, 19, 2.4, 1, 0.5).at(X, 0, 1.2), "#17181b"); d.add(box(14, 19.4, 1.4, 0, 0).at(X, 0, 1.8), "#4a4e55"); });
    onLeft(d, X - 43.3, () => { for (const y of [59, 24]) { d.add(slab(circle(15, 0, y, 40), 9, 1.4).at(0, 0, 4), "#26282c"); combo(d, 12, 0, y, 8.4); d.add(box(7, 4, 5, 1, 0.5).at(0, y + 12.6, 9.6), PALE, { mat: "metal" }); } });
    onBottom(d, -0.05, () => { for (const x of [-18, -6]) hole(d, 2, X + x, 6, 0.06); d.ink(sheet(rect(12, 5, 1, X + 14, 6)).at(0, 0, 0.06), "#17181b"); });
  } };
  D["zoom-h1"] = { size: [44, 136, 31], view: { yaw: -24, pitch: 13 }, mics: [[0, 121, -1, 12]], build(d) {
    backOf(d, 13, 27, 8, 62, 78);
    const BODY = "#3a3e47", z = 13.06, ellipse = (a, b) => Array.from({ length: 52 }, (_, i) => [a * Math.cos((i / 52) * 2 * Math.PI), b * Math.sin((i / 52) * 2 * Math.PI)]);
    d.add(slab(mirrored([[17.4, 0, 4], [17.6, 92, 30], [21.4, 113, 6], [19, 116, 3], [11, 105, 12]]), 26, { f: 3.4, b: 4 }), BODY);
    // The cage: a silver ring in front, and bars curving back from it.
    d.in((m) => m.rx(-12).at(0, 119, 9), () => {
      d.add(slab(ellipse(22, 16.4), 6, 1.4, { holes: [ellipse(18.4, 13)] }), BODY);
      d.add(slab(ellipse(21.2, 15.7), 1.4, 0.5, { holes: [ellipse(18.8, 13.4)] }).at(0, 0, 3), STEEL, { mat: "metal" });
    });
    for (const [x, y] of [[0, 15], [-17, 9.4], [17, 9.4]]) d.add(tube([[x, 119 + y, 8], [x * 1.02, 118 + y, -8, 9], [x * 0.94, 104, -11]], 2), BODY);
    for (const [s, dz] of [[-1, 2], [1, -5]]) d.in((m) => m.rz(s * 50).at(s * 14, 109.6, dz), () => capsule(d, 5.8, 21, { bands: 3, n: 12 }));
    d.ink(sheet(rect(4, 1.8, 0.6, 0, 101)).at(0, 0, z), RED); d.label("REC MIC", 1.4, 0, 97.6, z, PRINT);
    d.add(slab(rect(30.6, 31, 2, 0, 76.6), 1, 0.4).at(0, 0, z), "#121316");
    d.label("ZOOM", 3, 0, 88.6, z + 0.56, PRINT, { wide: 1.7 }); display(d, 26, 19, 0, 76.6, z + 0.56, "recorder", { back: "#f0785a", ink: "#40120a" }); d.label("H1 Handy Recorder", 1.8, 0, 64, z + 0.56, PRINT);
    d.add(knob(11.4, 0.8, 0.3, 44).at(0, 50.4, z - 0.2), "#2a2d34"); d.add(knob(9.4, 1.4, 0.5, 40).at(0, 50.4, z - 0.2), BODY); d.add(knob(5.2, 1.9, 0.5).at(0, 50.4, z - 0.2), WHITE); d.ink(sheet(circle(1.3, 0, 50.4)).at(0, 0, z + 1.76), RED);
    d.label("H1", 6.4, 0, 18, z, "#565b66"); d.label("ZOOM", 5.6, 0, 8.4, z, "#565b66", { wide: 1.5 });
    onRight(d, 17.6, () => { hole(d, 2.2, 0, 92, 0.12); for (const y of [80, 68, 56, 44, 32]) d.add(slab(rect(4.6, 8, 2.2, 0, y), 1.8, 0.6).at(0, 0, 0.2), "#24262b"); });
    onLeft(d, -17.6, () => d.add(box(6, 14, 1.4, 1, 0.5).at(0, 40, 0), "#24262b"));
  } };
  // The front of the H1essential and the H1 XLR: screen, blue keys, record key.
  function zoomEssentialFront(d, z, { screen, blue, rec }) {
    d.label("ZOOM", 3.4, 0, screen + 12.6, z, PRINT, { wide: 1.7 });
    d.add(slab(rect(27, 19, 1.4, 0, screen), 0.9, 0.3).at(0, 0, z), "#0f1012"); display(d, 23.4, 15.4, 0, screen, z + 0.5, "wave", { back: "#e6ebee", ink: "#22262c" });
    for (const x of [-11.6, -3.9, 3.9, 11.6]) { d.add(box(6, 4.6, 1.6, 0.8, 0.4).at(x, blue, z), "#2f48b0"); d.ink(sheet(rect(2.6, 1.2, 0, x, blue)).at(0, 0, z + 0.86), "#a9b8f0"); }
    d.ink(sheet(circle(0.8, 0, rec + 8.4)).at(0, 0, z), RED);
    d.add(knob(5, 1, 0.3).at(0, rec, z - 0.2), "#17181b"); d.add(knob(4.2, 1.9, 0.6).at(0, rec, z - 0.2), "#33363b"); d.ink(sheet(circle(1.8, 0, rec)).at(0, 0, z + 1.76), RED);
    for (const x of [-9.4, 9.4]) for (const y of [4.8, -4.8]) { d.add(knob(3.3, 1.6, 0.5).at(x, rec + y, z - 0.2), "#1b1c1f"); d.ink(sheet(rect(2.2, 1, 0.3, x, rec + y)).at(0, 0, z + 1.46), PRINT); }
  }
  D["zoom-h1essential"] = { size: [53.9, 136.6, 29], view: { yaw: 24, pitch: 13 }, mics: [[0, 128, 0, 15]], build(d) {
    backOf(d, 13, 30, 10, 56, 78);
    const BODY = "#35373c", z = 14.06;
    d.add(slab(mirrored([[16, 0], [21, 5.6], [21, 27], [19, 54], [21, 99], [15, 110], [8, 113]]), 28, { f: [3.4, 3], b: 3 }, { flat: true }), BODY);
    // Two square shoulders, each holding a capsule that crosses the other.
    for (const [s, dz] of [[-1, 4], [1, -5]]) d.in((m) => m.rz(s * 45).at(s * 16, 113.4, 0), () => {
      d.add(slab(rect(16, 18, 1.4, 0, -1), 25, 2, { flat: true }), BODY);
      d.in((m) => m.at(0, 7, dz), () => capsule(d, 6.2, 19, { bands: 3, n: 12 }));
    });
    zoomEssentialFront(d, z, { screen: 83, blue: 67.6, rec: 51.6 });
    d.ink(sheet(rect(8.4, 8.4, 1, 0, 24)).at(0, 0, z), "#4a56d8"); d.ink(sheet(rect(5, 1.2, 0, 0, 25.6)).at(0, 0, z + 0.05), "#d5daf8"); d.ink(sheet(rect(5, 1.2, 0, 0, 22.6)).at(0, 0, z + 0.05), "#d5daf8");
    d.label("H1 essential", 4, 0, 10.6, z, PRINT); d.label("Handy Recorder", 1.9, 0, 6, z, PRINT);
    onLeft(d, -20.4, () => { d.add(box(6, 12, 1.6, 1, 0.5).at(0, 78, 0), "#1b1c1f"); d.add(box(6, 8, 1.6, 1, 0.5).at(0, 60, 0), "#1b1c1f"); });
  } };
  D["zoom-h1xlr"] = { view: { yaw: 24, pitch: 18 }, build(d) {
    backOf(d, 15, 34, 8, 40, 58);
    const BODY = "#35373c", z = 16.06;
    d.add(slab(mirrored([[20, 0], [24.6, 6], [24.6, 32], [21.6, 54], [30.6, 70], [30.6, 97], [28.6, 100]]), 32, { f: [3.4, 3], b: 3 }, { flat: true }), BODY);
    d.label("1   INPUT   2", 2.8, 0, 90, z, PRINT);
    zoomEssentialFront(d, z, { screen: 50, blue: 36.6, rec: 18 }); d.add(box(9, 4, 1.6, 0.8, 0.4).at(0, 30, z), "#2f48b0");
    d.label("H1 XLR", 4, 0, 6, z, PRINT, { wide: 1.1 });
    onTop(d, 100, () => { for (const x of [-14.4, 14.4]) { d.add(slab(circle(12.6, x, 0, 40), 5, 0.8).at(0, 0, 2), DEEP); combo(d, 11, x, 0, 4); d.add(box(6, 4, 3, 0.6, 0.4).at(x, 11.4, 5), PALE, { mat: "metal" }); } });
    onLeft(d, -24, () => { d.add(box(7, 12, 1.6, 1, 0.5).at(0, 26, 0), "#1b1c1f"); });
  } };
  D["zoom-h2n"] = { size: [67.6, 113.8, 42.7], view: { yaw: -24, pitch: 13 }, mics: [[0, 90, 0, 30]], build(d) {
    d.in((m) => m.ry(180).at(0, 0, -20.56), () => { d.label("H2n", 7, 0, 18, 0, PRINT); d.label("Handy Recorder", 3, 0, 11, 0, PRINT); for (let i = 0; i < 16; i++) for (let j = 0; j < 4; j++) d.ink(sheet(rect(1, 1, 0, (i - 7.5) * 1.9, 52 - j * 1.9)), PALE); });
    const BODY = "#303237", z = 20.46;
    d.add(slab(rect(66, 62, [2, 2, 5, 5], 0, 32), 41, 6), BODY);
    d.add(slab(rect(65, 49, [12, 12, 1, 1], 0, 87.6), 40, 7), "#4a4d53", { mat: "mesh" });
    d.add(slab(rect(66.6, 7, 1, 0, 62), 41.4, { f: 5, b: 5 }), "#26282c"); d.label("ZOOM", 4.4, 0, 62, 20.78, WHITE, { wide: 1.8 });
    d.add(slab(rect(51, 38, 2.4, 0, 28), 1, 0.4).at(0, 0, z), "#0f1012"); display(d, 40, 27, 0, 30.6, z + 0.56, "recorder", { back: "#d9dee2", ink: "#22262c" });
    for (const [x, c] of [[-14.6, "#3d4046"], [0, "#5a2a28"], [14.6, "#3d4046"]]) d.add(box(13.4, 3.6, 1.4, 0.8, 0.4).at(x, 11.4, z + 0.6), c); d.ink(sheet(circle(1.1, 0, 11.4)).at(0, 0, z + 1.36), RED);
    // The dial that picks the pattern, on top, and the level wheel on the right.
    onTop(d, 112, () => { d.add(slab(rect(26, 15, 4, 0, 0), 2.6, 0.8).at(0, 0, 0.6), "#26282c"); d.add(box(9, 7, 2, 1, 0.5).at(0, 0, 2.2), RED); });
    onRight(d, 33, () => { d.add(gripKnob(9, 3.6, 26).at(-2, 41, -1), GREY); for (const y of [64, 24, 14]) d.add(box(6, 6, 1.4, 1, 0.5).at(0, y, 0), "#17181b"); });
    for (const x of [-18, 18]) d.add(cyl(3, 2, 0.4).at(x, 1, 0), DEEP);
  } };
  D["zoom-h6"] = { size: [77.8, 152.8, 47.8], view: { yaw: 26, pitch: 12 }, mics: [[0, 196, -1, 22]], build(d) {
    backOf(d, 24, 54, 16, 84, 104);
    const BODY = "#3a404b", z = 24.06, side = [[24, 5, 3], [20, 0, 3], [-8, 0, 3], [-24, 42, 4], [-24, 152.8, 3], [24, 152.8, 5]];
    // Its lower end leans back, so that the screen faces whoever holds it.
    d.add(slab(poly(side), 70, 1.6).ry(90), BODY);
    for (const s of [-1, 1]) d.add(slab(poly(side), 5, s < 0 ? { f: 0, b: 1.8 } : { f: 1.8, b: 0 }).ry(90).at(s * 36.4, 0, 0), "#24272d");
    for (const [i, [x, y]] of [[-17.4, 135.6], [17.4, 135.6], [-17.4, 107], [17.4, 107]].entries()) {
      d.add(knob(11, 0.8, 0.3).at(x, y, z - 0.2), "#24272d"); d.add(gripKnob(9.4, 7, 26).at(x, y, z), "#17181b"); d.ink(sheet(rect(1, 4.4, 0, x, y + 5)).at(0, 0, z + 7.06), WHITE);
      d.ink(sheet(circle(0.9, x < 0 ? -31 : 31, y + 8)).at(0, 0, z), i ? "#5b6067" : RED); d.add(box(6, 4, 1.4, 0.6, 0.4).at(x < 0 ? -3.6 : 3.6, y > 120 ? 129 : 113, z), "#24272d");
    }
    d.label("H6 Handy Recorder", 2.4, 0, 92.4, z, PRINT);
    for (let i = 0; i < 6; i++) { d.add(box(5.4, 7, 1.6, 1, 0.5).at(-24.5 + i * 9.8, 82, z), "#17181b"); d.ink(sheet(rect(1, 2.4, 0, -24.5 + i * 9.8, 82)).at(0, 0, z + 0.86), PRINT); d.ink(sheet(circle(0.6, -24.5 + i * 9.8, 87.6)).at(0, 0, z), RED); }
    for (const [x, w] of [[-20, 11], [-3, 11], [18, 13]]) d.add(box(w, 8, 1.8, 1.6, 0.6).at(x, 67.4, z), "#17181b"); d.ink(sheet(rect(2.6, 2.6, 0, -20, 67.4)).at(0, 0, z + 0.96), PRINT); d.ink(sheet([[-4.6, 65.4], [-0.8, 67.4], [-4.6, 69.4]]).at(0, 0, z + 0.96), PRINT); d.ink(sheet(circle(1.8, 18, 67.4)).at(0, 0, z + 0.96), RED);
    for (const x of [-20, -3]) d.add(box(11, 5, 1.6, 1.2, 0.5).at(x, 56, z), "#17181b"); d.label("ZOOM", 4.4, 10, 47.6, z, WHITE, { wide: 1.7 });
    d.in((m) => m.rx(20.85).at(0, 21.4, 16.2), () => { d.add(slab(rect(56, 37, 2), 1.2, 0.4).at(0, 0, 0), "#101113"); display(d, 45, 31, 0, 0, 0.66, "recorder", { back: "#d5dade", ink: "#22262c" }); });
    onLeft(d, -39, () => { for (const y of [134, 106]) combo(d, 11.4, 0, y, 0); d.add(box(8, 12, 1.4, 1, 0.5).at(2, 74, 0), "#17181b"); }); onRight(d, 39, () => { for (const y of [134, 106]) combo(d, 11.4, 0, y, 0); d.add(gripKnob(7, 3, 22).at(0, 74, 0), "#17181b"); });
    // The silver microphone head: a block with a level knob, and crossed capsules.
    d.add(box(40, 5, 26, 1).at(0, 154, -2), "#6b7076");
    d.add(slab(rect(50, 24, 3, 0, 168), 32, 2.4).at(0, 0, -2), "#c9ccc9"); d.add(knob(11.4, 1.6, 0.5).at(0, 168.4, 13.8), "#8d9298"); d.add(gripKnob(9.4, 8, 28).at(0, 168.4, 14.4), "#17181b");
    for (const [s, dz] of [[-1, 5.6], [1, -9]]) d.in((m) => m.rz(s * 45).at(s * 29, 180, dz), () => { d.add(slab(rect(17, 19, 5, 0, -1), 17, 2), "#c9ccc9"); d.in((m) => m.at(0, 6, 0), () => capsule(d, 7.6, 30, { bands: 3, n: 14 })); });
  } };

  // ---- On a bag or a table ----

  D["mixpre-3-ii"] = { size: [144, 36, 110], view: { yaw: 26, pitch: 26 }, build(d) {
    const COAL = "#303338";
    // Seen from above: corner posts, with the sides cut back between them.
    const o = [[-72, -55, 3], [-55, -55, 3], [-51, -49.5, 3], [51, -49.5, 3], [55, -55, 3], [72, -55, 3], [72, -42, 3], [61, -30, 8], [61, 30, 8], [72, 42, 3], [72, 55, 3], [55, 55, 3], [51, 49.5, 3], [-51, 49.5, 3], [-55, 55, 3], [-72, 55, 3], [-72, 42, 3], [-61, 30, 8], [-61, -30, 8], [-72, -42, 3]];
    const layer = (h, y, e) => slab(poly(o), h, e).rx(-90).at(0, y, 0);
    d.add(layer(9, 4.5, { f: 0.6, b: 1.6 }), COAL);
    d.add(layer(10, 31, { f: 2.4, b: 0.6 }), COAL);
    d.add(box(119, 20, 98, 1).at(0, 18, 0), "#24262a");
    d.add(box(101, 30, 4, 1.4).at(0, 18, 49), "#24262a");
    for (const x of [-1, 1]) for (const z of [-1, 1]) {
      d.add(cyl(6.4, 18, 0).at(x * 64.6, 18, z * 48.4), COAL);
      d.add(lathe([[6.8, 12], [7, 12.3], [7, 23.7], [6.8, 24]], 30).at(x * 64.6, 0, z * 48.4), STEEL, { mat: "metal" });
    }
    const z = 51.2;
    for (const x of [-41, -20, 1]) {
      d.add(knob(9.6, 1.2, 0.3).at(x, 12.6, z), "#4fd05a", { mat: "ink" });
      d.add(gripKnob(7.6, 12, 26).at(x, 12.6, z), DEEP); d.ink(sheet(rect(1, 4, 0, x, 16.4)).at(0, 0, z + 12.06), WHITE);
    }
    for (const x of [-30.5, -9.5, 11.5]) d.add(knob(4.6, 2, 0.6).at(x, 26.6, z), WHITE);
    d.ink(sheet([[-32, 24.6], [-28.4, 26.6], [-32, 28.6]]).at(0, 0, z + 2.06), DEEP); d.ink(sheet(rect(3.2, 3.2, 0, -9.5, 26.6)).at(0, 0, z + 2.06), DEEP); d.label("REC", 2, 11.5, 26.6, z + 2.06, DEEP);
    d.add(knob(2.6, 1.4, 0.4).at(-47.5, 26.6, z), RED);
    display(d, 32, 25, 37, 18.6, z + 0.1, "none", { back: "#eef1f2", frame: 1.6 });
    for (const [i, y] of [24, 18, 12].entries()) { d.ink(sheet(rect(12 - i * 2, 3.6, 0, 28.5 - i, y)).at(0, 0, z + 0.2), "#36b449", "screen"); d.ink(sheet(rect(8, 3.6, 0, 40 - i * 3, y)).at(0, 0, z + 0.2), "#e6c62e", "screen"); }
    onTop(d, 36.06, () => { d.in((m) => m.at(0, 24, 0), () => d.label("MixPre-3", 13, 0, 0, 0, PALE)); d.ink(sheet(circle(4, 0, -6)), "#1a1b1f"); d.ink(sheet(circle(2.4, 0, -6)).at(0, 0, 0.05), PALE); });
    onLeft(d, -59.8, () => { for (const x of [-21, 5]) xlr(d, 9.4, x, 17, 0); });
    onRight(d, 59.8, () => { d.add(gripKnob(6, 5, 20).at(-24, 14, 0), DEEP); xlr(d, 9.4, 18, 17, 0); for (const x of [-10, 0]) { d.add(knob(3.4, 1, 0.3).at(x, 24, 0), PALE, { mat: "metal" }); hole(d, 1.8, x, 24, 1.06); } });
  } };

  D["zoom-f6"] = { size: [100, 62.9, 119.8], view: { yaw: 26, pitch: 24 }, build(d) {
    // Seen from above: a corner piece at each end, with the sides cut back.
    const CASE = "#474a51", o = poly(mirrored([[36, 53], [42, 59.9, 3], [50, 59.9, 3], [50, 45, 3], [43, 33, 6], [43, -33, 6], [50, -45, 3], [50, -59.9, 3], [42, -59.9, 3], [36, -53]]));
    const layer = (h, y, e) => slab(o, h, e).rx(-90).at(0, y, 0);
    d.add(layer(6, 10.6, { f: 1, b: 2 }), CASE); d.add(layer(8, 56, { f: 2.6, b: 1 }), CASE);
    d.add(box(85, 42, 104, 1).at(0, 33, 0), "#2c2e33"); d.add(box(84, 40, 4, 2).at(0, 33.4, 52), "#3a3d43");
    for (const x of [-1, 1]) for (const z of [-1, 1]) {
      d.add(slab(poly([[37, 53], [42, 59.4, 3], [49.4, 59.4, 3], [49.4, 46, 3], [43, 40]].map(([a, b, r]) => [a * x, b * z, r])), 42, 0).rx(-90).at(0, 33, 0), CASE);
      d.add(cyl(4.4, 3, 0.6).at(x * 45, 61.4, z * 54), "#8d9298", { mat: "metal" });
      d.add(tube([[x * 43, 9, z * 51], [x * 47, 3, z * 56]], 3.4), DEEP);
    }
    const z = 54.06;
    d.add(slab(rect(35.4, 34, 1.4, 0, 36.6), 1.2, 0.4).at(0, 0, z), "#0d0e11"); const { put } = display(d, 31, 29, 0, 36.6, z + 0.66, "none", { back: "#0a0c10" });
    d.ink(text("00:00:00", 4.4, { wide: 0.9 }).at(-1.4, 48, z + 0.76), "#ff3b30", "screen"); put(rect(14, 1.4, 0, -6, 7.6), "#c3c7cb"); [9, 6.4, 8, 5.4, 7, 6, 11, 12.6].forEach((h, i) => { put(rect(2.6, h, 0, -12.4 + i * 3.3, -9.4 + h / 2), "#58d13c"); put(rect(2.6, 1.6, 0, -12.4 + i * 3.3, -10.6), "#ff6a4a"); }); put(rect(24, 1.6, 0, 1, -13), WHITE);
    for (const s of [-1, 1]) {
      for (const y of [48, 34.6, 21]) { d.add(gripKnob(5.8, 6, 24).at(s * 33, y, z), "#17181b"); d.ink(sheet(circle(0.9, s * 26.6, y - 6.4)).at(0, 0, z), RED); d.ink(sheet(rect(1.2, 3.6, 0, s * 24.8, y + 1)).at(0, 0, z), PRINT); }
      for (const y of [40.6, 27.2]) d.add(knob(2.6, 1.8, 0.5).at(s * 21.4, y, z - 0.2), "#17181b");
    }
    for (const [x, c] of [[-15.4, "#17181b"], [0, "#e8726e"], [15.4, "#5b6067"]]) d.add(box(12.6, 4.6, 1.8, 1, 0.4).at(x, 14.6, z), c); d.ink(sheet(circle(1, 0, 14.6)).at(0, 0, z + 0.96), WHITE);
    onTop(d, 60.06, () => { d.label("ZOOM", 12, 0, 20, 0, PRINT, { wide: 1.8 }); d.ink(sheet(rect(56, 0.6, 0, 0, 10)), PALE); d.label("F6", 10, 0, 0, 0, PRINT); });
    // Three XLR sockets and a rail on each side.
    for (const [on, x] of [[onLeft, -42.5], [onRight, 42.5]]) { on(d, x, () => { for (const a of [-24, 0, 24]) xlr(d, 10, a, 32, 0); }); d.add(tube([[Math.sign(x) * 47, 14, -42], [Math.sign(x) * 47, 14, 42]], 1.6), STEEL, { mat: "metal" }); }
  } };
})();
