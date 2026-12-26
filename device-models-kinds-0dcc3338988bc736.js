// Drawings of kinds of device, such as a phone or a shotgun microphone, where files
// name many makes. They show no particular model.
//
// Each drawing is made to its real size in millimetres, with part positions measured
// off product photos or the maker's 3D files. In a `build`, y = 0 is the bottom of the
// device, x = 0 its middle, and z = 0 the middle of its thickness unless a comment says
// otherwise. research/device-drawings/README.md says how to add one.
(function () {
  const { poly, rect, circle, sector, mirrored, slab, box, lathe, cyl, knob, gripKnob, tube, sheet, Mesh } = window.oversampleDeviceKit;
  const { BLACK, DEEP, GREY, PALE, SILVER, STEEL, WHITE, RED, GOLD, PRINT, hole, speaker, slots, display, pad, key, onLeft, onRight, onTop, onBottom, backOf, stroke, ring } = window.oversampleDeviceParts;
  const D = window.oversampleDeviceModels;

  // ---- Kinds of device, where files name many makes ----

  // A phone or tablet with a recording app open, w x h mm with corners of radius r.
  function slate(d, w, h, r, border, k) {
    d.add(slab(rect(w, h, r, 0, h / 2), 8, 2.2), GREY);
    d.add(slab(rect(w - 3, h - 3, r - 1, 0, h / 2), 0.8, 0.3).at(0, 0, 3.8), "#0c0d10");
    const s = 4.26, put = (o, c, up = 0) => d.ink(sheet(o).at(0, 0, s + up), c, "screen"), wide = w - 2 * border;
    put(rect(wide, h - 2 * border, Math.max(2, r - border + 1), 0, h / 2), "#191c24", -0.05);
    for (let i = 0; i < 25; i++) { const a = Math.abs(Math.sin(i * 1.3) * Math.sin(i * 0.37 + 0.5)); put(rect(wide * 0.02, (4 + 44 * a) * k, 0.6, wide * (i - 12) * 0.0354, h * 0.587), i < 15 ? "#ff6a5c" : "#5b6067"); }
    put(circle(10 * k, 0, h * 0.18, 36), WHITE); put(circle(8.4 * k, 0, h * 0.18, 36), "#191c24", 0.12); put(rect(8.4 * k, 8.4 * k, 1.8 * k, 0, h * 0.18), "#ff4b3c", 0.24);
    put(rect(wide * 0.37, 1.2, 0.6, 0, border + 3.5), "#aeb3b9");
    return put;
  }
  D["phone"] = { view: { yaw: 26, pitch: 12 }, build(d) {
    slate(d, 72, 150, 11, 3.5, 1)(rect(18, 5, 2.5, 0, 141), "#050506");
    onRight(d, 36, () => d.add(box(2.6, 16, 0.8, 0.8, 0.3).at(0, 98, 0.2), PALE)); onLeft(d, -36, () => { for (const y of [112, 96]) d.add(box(2.6, 11, 0.8, 0.8, 0.3).at(0, y, 0.2), PALE); });
  } };
  D["tablet"] = { view: { yaw: 26, pitch: 12 }, build(d) {
    slate(d, 178, 248, 14, 9, 1.8);
    d.ink(sheet(circle(1.6, 0, 243.4)).at(0, 0, 4.26), "#33363b");
    onRight(d, 89, () => { for (const y of [214, 200]) d.add(box(2.6, 11, 0.8, 0.8, 0.3).at(0, y, 0.2), PALE); });
  } };

  // A slotted tube in a shock mount on a pistol grip.
  D["shotgun-mic"] = { view: { yaw: -52, pitch: 14 }, build(d) {
    // The tube lies along z, its front towards the viewer.
    const r = 10.5;
    d.in((m) => m.rx(90), () => {
      d.add(lathe([[r - 0.6, -100], [r, -99.4], [r, 159.4], [r - 0.6, 160]], 40), BLACK);
      for (let k = 0; k < 14; k++) slots(d, r, -6 + k * 11.6, 3 + k * 11.6, 14, 1.7, "#0f1012");
      onTop(d, 160.05, () => d.ink(sheet(circle(8.4, 0, 0, 32)), "#8d9298", "mesh"));
      d.ink(lathe([[r + 0.05, -30], [r + 0.05, -28.6]], 40), GOLD);
      d.add(lathe([[7.5, -150], [9.6, -146], [9.6, -112], [8.4, -108], [8.4, -100]], 32), DEEP);
    });
    d.add(tube([[0, 0, -146], [0, 0, -176, 30], [0, -60, -196, 40], [0, -108, -150]], 3), DEEP);
    // Mount: two hoops on a rail, and the grip.
    for (const z of [-66, 14]) {
      d.add(lathe([[19, -3], [22, -3], [22, 3], [19, 3], [19, -3]], 44).rx(90).at(0, 0, z), DEEP);
      for (let i = 0; i < 4; i++) d.in((m) => m.rz(45 + i * 90).at(0, 0, z), () => d.add(cyl(1.2, 11, 0, 8).at(0, 15, 0), RED));
      d.add(box(9, 14, 8, 1.5).at(0, -27, z), DEEP);
    }
    d.add(box(13, 7, 112, 2, 1.4).at(0, -35, -26), BLACK);
    d.in((m) => m.at(0, -52, 0).rx(14).at(0, -36, -30), () => d.add(slab(mirrored([[13, 54, 2], [12, 40, 6], [14.5, 28, 8], [12, 14, 8], [14.5, 0, 8], [12.5, -14, 8], [15, -34, 4]]), 24, 5).ry(90), "#2b2e33"));
  } };

  // A clear dish with the microphone at its focus, held by a handle.
  D["parabolic-mic"] = { view: { yaw: -38, pitch: 12 }, build(d) {
    // The dish opens towards +z. 560 mm across, as Telinga's is.
    const R = 280, deep = 150, bowl = [];
    for (let i = 0; i <= 16; i++) { const q = 28 + ((R - 28) * i) / 16; bowl.push([q, (deep * q * q) / (R * R)]); }
    const m = new Mesh(), n = 64, rows = bowl.map(([q, h]) => Array.from({ length: n + 1 }, (_, i) => m.vert(q * Math.cos((2 * Math.PI * i) / n), q * Math.sin((2 * Math.PI * i) / n), h)));
    for (let j = 1; j < rows.length; j++) for (let i = 0; i < n; i++) { m.tri(rows[j - 1][i], rows[j - 1][i + 1], rows[j][i]); m.tri(rows[j - 1][i + 1], rows[j][i + 1], rows[j][i]); }
    d.add(m, "#dbe6f0", { mat: "glass" });
    d.add(tube(Array.from({ length: 72 }, (_, i) => [R * Math.cos((2 * Math.PI * i) / 72), R * Math.sin((2 * Math.PI * i) / 72), deep]), 4, { closed: true, n: 10 }), PALE);
    d.add(tube(Array.from({ length: 36 }, (_, i) => [29 * Math.cos((2 * Math.PI * i) / 36), 29 * Math.sin((2 * Math.PI * i) / 36), 2]), 3, { closed: true, n: 8 }), PALE);
    // Foam cover, collar, and the grip behind the dish.
    d.add(lathe([[36, 12], [40, 16], [40, 122], [34, 132], [20, 134]], 44).rx(90), "#33363b", { mat: "foam" });
    d.add(lathe([[41, 0], [41, 12]], 44).rx(90), PALE);
    d.add(lathe([[26, -50], [28, -48], [28, 0]], 36).rx(90), GREY);
    d.add(box(44, 60, 44, 6, 3).at(0, -20, -48), BLACK);
    d.add(cyl(17, 118, 5).at(0, -106, -50), DEEP);
    d.add(tube([[0, 4, -66], [0, 10, -110, 40], [0, -120, -120, 50], [30, -190, -60, 40], [70, -215, -40]], 4), DEEP);
  } };

  // A pocket dictation recorder: dark above, a silver loudspeaker below.
  D["voice-recorder"] = { view: { yaw: 24, pitch: 13 }, build(d) {
    backOf(d, 9, 30, 6, 52, 0);
    const z = 9.56;
    d.add(slab(rect(38.6, 108, [5, 5, 3, 3], 0, 54), 16, { f: 1, b: 3 }).at(0, 0, -1), "#33363b");
    d.add(slab(rect(38, 74, [5, 5, 0.5, 0.5], 0, 70.4), 4, { f: 1.6, b: 0 }).at(0, 0, 7.5), "#1b1c20"); d.add(slab(rect(38, 32.6, [0.5, 0.5, 3, 3], 0, 16.6), 4, { f: 1.6, b: 0 }).at(0, 0, 7.5), SILVER);
    d.label("OLYMPUS", 3.2, 0, 101.6, z, WHITE, { wide: 1.3 }); display(d, 29, 31, 0, 81.6, z, "recorder", { back: "#cdd3d3", ink: "#22262c", frame: 1 });
    key(d, 3.4, -10.6, 57, z, "stop", { body: "#33363b", ring: "#5b6067" }); key(d, 3.4, 10.6, 57, z, "rec", { body: "#33363b", ring: "#5b6067" });
    pad(d, 10, 0, 45.4, z - 0.2, { body: "#33363b", centre: "#1b1c20" }); d.add(knob(2.1, 1, 0.4).at(-12.6, 36.6, z - 0.2), "#c9cf4a"); d.add(knob(2.1, 1, 0.4).at(12.6, 36.6, z - 0.2), "#33363b");
    speaker(d, 0, 17, z, 13, 12, 2.1, 0.5, "#33363b");
    onTop(d, 108.05, () => { for (const x of [-10, 10]) d.ink(sheet(circle(2.2, x, 1)), "#8d9298", "mesh"); hole(d, 1.8, 0, 1, 0.05); });
    onRight(d, 19.3, () => d.add(box(4, 14, 1.4, 1, 0.5).at(1, 74, 0), SILVER));
  } };
  // A camera with a long lens, as used for birds.
  D["camera"] = { view: { yaw: 30, pitch: 14 }, build(d) {
    const BODY = "#33363b", SKIN = "#232529";
    d.add(slab(poly([[-66, 0, 5], [66, 0, 5], [66, 70, 14], [40, 78, 8], [-44, 78, 8], [-66, 74, 10]]), 42, 5), BODY);
    d.add(slab(rect(120, 48, 4, 0, 33), 43.4, 1), SKIN);
    // Grip, with the shutter button on top and a red mark on it.
    d.in((m) => m.at(-50, 0, 0), () => { d.add(slab(poly([[-17, 0, 6], [15, 0, 8], [15, 76, 10], [-17, 76, 10]]), 58, { f: 13, b: 0 }).at(0, 0, 14), SKIN); d.ink(sheet([[2, 66], [9, 66], [9, 58]]).at(0, 0, 43.1), RED); d.in((m) => m.at(0, 76, 26), () => { d.add(cyl(8, 4, 1).at(0, 0.6, 0), BODY); d.add(cyl(5, 3, 1).at(0, 3.4, 0), SILVER, { mat: "metal" }); }); });
    // Viewfinder hump with the flash, the shoe and the mode dial.
    d.add(slab(poly([[-18, 74], [34, 74], [26, 100, 6], [-10, 100, 6]]), 46, { f: 8, b: 3 }).at(0, 0, 2), BODY); d.label("CAMERA", 5, 8, 88, 25.06, WHITE, { wide: 1.3 });
    onTop(d, 100, () => d.add(box(18, 16, 2, 0.6, 0.4).at(8, 6, 1), "#8d9298", { mat: "metal" })); d.add(gripKnob(11, 9, 26).rx(-90).at(50, 74, -2), BODY); onTop(d, 83.1, () => d.ink(sheet(circle(8, 50, 2, 28), [circle(6.4, 50, 2, 28)]), PRINT));
    // The lens, along z.
    d.in((m) => m.rx(90).at(8, 40, 0), () => {
      d.add(lathe([[33, 20], [35, 22], [35, 34], [33, 36], [33, 40]], 56), "#26282c"); d.add(lathe([[34, 40], [35.4, 41], [35.4, 66], [34, 67]], 56), "#1b1c1f"); for (let i = 0; i < 40; i++) d.in((m) => m.at(0, 0, 35.5).ry(i * 9), () => d.ink(sheet(rect(1.6, 22, 0.6, 0, 53.5)), "#3d4046"));
      d.add(lathe([[31, 67], [31, 92], [33.6, 94], [33.6, 112], [31, 113.4], [29.4, 113.4], [28.4, 102]], 56), BODY); d.ink(lathe([[33.7, 97], [33.7, 98.4]], 56), GOLD);
      onTop(d, 104, () => { d.ink(sheet(circle(28.4, 0, 0, 56)), "#12141c"); d.ink(sheet(circle(20, 0, 0, 44)).at(0, 0, 0.1), "#1d2740", "screen"); d.ink(sheet(circle(12, 0, 0, 36)).at(0, 0, 0.2), "#0a0c14"); d.ink(sheet(circle(6, 9, -10, 24)).at(0, 0, 0.3), "#8fa6e0", "screen"); });
    });
    d.add(tube([[-62, 66, -8], [-76, 60, -8, 8], [-80, 26, -18, 16], [-70, 8, -28]], 2.6), DEEP);
  } };
  // An open laptop showing a waveform over a spectrogram.
  D["laptop"] = { view: { yaw: 26, pitch: 20 }, build(d) {
    d.add(slab(rect(310, 212, 10), 13, { f: 2, b: 4 }).rx(-90).at(0, 6.5, 0), "#8d9298");
    onTop(d, 13.06, () => {
      d.ink(sheet(rect(278, 104, 4, 0, 36)), "#3a3d42"); d.ink(sheet(rect(98, 62, 4, 0, -62)), "#7a7f86");
      for (let r = 0; r < 5; r++) { const wide = r === 4; for (let i = 0; i < (wide ? 7 : 14); i++) d.ink(sheet(wide ? rect(i === 3 ? 96 : 24, 15.6, 2, [-122, -96, -70, 0, 70, 96, 122][i], -4) : rect(16.6, 15.6, 2, -126 + i * 19.4, 76 - r * 20)).at(0, 0, 0.06), "#17181b"); }
    });
    d.in((m) => m.rx(-18).at(0, 13, -100), () => {
      d.add(slab(rect(310, 202, 9, 0, 103), 7, 2), "#8d9298"); d.ink(sheet(rect(300, 192, 6, 0, 103)).at(0, 0, 3.56), "#0c0d10");
      const { put } = display(d, 286, 176, 0, 104, 3.62, "none", { back: "#1b1e26" });
      put(rect(286, 12, 0, 0, 82), "#3a3f4b"); for (const [x, c] of [[-134, "#ff5f57"], [-124, "#febc2e"], [-114, "#28c840"]]) put(circle(3, x, 82, 12), c);
      put(rect(270, 58, 2, 0, 42), "#11131a"); put(rect(270, 86, 2, 0, -38), "#0b0a1c");
      for (let i = 0; i < 60; i++) { const a = Math.abs(Math.sin(i * 1.3) * Math.sin(i * 0.31 + 0.5)); put(rect(2.6, 4 + 48 * a, 1, -130.6 + i * 4.42, 42), "#58a6ff"); }
      for (let i = 0; i < 9; i++) for (let k = 0; k < 7; k++) put(rect(3.6, 7 + 2.2 * (6 - k), 1.6, -118 + i * 29 + k * (1 + k * 0.42), -10 - k * 9 - (i % 2) * 5), ["#ffe26a", "#ffb347", "#ff8a3c", "#f0567a", "#c44bd0", "#8a4be0", "#5a4be0"][k]);
    });
  } };
  // A compact cassette recorder lying flat, keys towards the viewer.
  D["cassette-recorder"] = { view: { yaw: -24, pitch: 42 }, build(d) {
    d.add(slab(rect(240, 46, 4, 0, 23), 148, 2), "#2e3035");
    onTop(d, 46, () => {
      d.add(slab(rect(126, 104, 4, -50, 18), 3, 1).at(0, 0, 1), "#1b1c20"); d.label("CASSETTE RECORDER", 5, -50, 62, 2.56, "#c23a6a");
      d.ink(sheet(rect(86, 46, 3, -50, 26)).at(0, 0, 2.56), "#0d0e10");
      // The cassette behind the window.
      d.ink(sheet(rect(80, 40, 2, -50, 26)).at(0, 0, 2.6), "#3a3d43"); d.ink(sheet(rect(70, 9, 1, -50, 38)).at(0, 0, 2.64), "#e4e1d6"); d.ink(sheet(rect(26, 11, 1, -50, 24)).at(0, 0, 2.64), "#8a5a34");
      for (const x of [-71, -29]) { d.ink(sheet(circle(8, x, 24, 28)).at(0, 0, 2.68), "#e4e1d6"); d.ink(sheet(circle(5.4, x, 24, 6)).at(0, 0, 2.72), "#1b1c20"); }
      d.label("AUTO SHUT OFF", 3.4, -50, -8, 2.56, PRINT); d.label("STOP  PLAY", 2.6, -50, -20, 2.56, PRINT);
      for (let i = 0; i < 6; i++) { d.add(slab(rect(18, 22, 1.4, -100 + i * 19.6, -52), 7, 1).at(0, 0, 2.4), "#3a3d43"); d.ink(sheet(rect(9, 1.6, 0, -100 + i * 19.6, -47)).at(0, 0, 5.96), i === 5 ? RED : PALE); }
      d.ink(sheet(rect(16, 3.4, 0, -2, -37)).at(0, 0, 0.06), RED);
      d.add(slab(rect(98, 118, 4, 66, 10), 2, 0.8).at(0, 0, 0.6), "#5b5f66", { mat: "mesh" }); d.ink(sheet(rect(28, 9, 0.6, 98, -60)).at(0, 0, 0.06), PALE); d.label("SONY", 5, 98, -60, 0.12, DEEP, { wide: 1.3 });
    });
    // Knobs and the level meter on the front edge.
    const z = 74.06;
    for (const x of [-78, -54]) { d.add(gripKnob(8, 9, 22).at(x, 24, z), "#c3c7cb"); d.ink(sheet(rect(1.2, 5, 0, x, 28)).at(0, 0, z + 9.06), DEEP); }
    for (const x of [-24, -10]) { d.ink(sheet(rect(5, 14, 1, x, 24)).at(0, 0, z), "#0d0e10"); d.add(box(4, 5, 3, 0.6, 0.4).at(x, 27, z + 1), PALE); }
    d.add(gripKnob(14, 12, 30).at(24, 24, z), "#17181b"); d.add(gripKnob(8, 5, 24).at(24, 24, z + 12), "#c3c7cb");
    d.add(slab(circle(14, 62, 24, 40), 3, 0.8).at(0, 0, z + 1), "#8d9298", { mat: "metal" }); d.ink(sheet(circle(11.6, 62, 24, 36)).at(0, 0, z + 2.56), "#efe6c8"); stroke(d, [[62, 17], [56, 31]], 0.9, z + 2.62, DEEP); stroke(d, [[54, 28], [58, 31], [62, 32], [66, 31], [70, 28]], 0.8, z + 2.62, RED);
    d.ink(sheet(circle(2, 82, 14)).at(0, 0, z), "#58d13c"); for (const x of [92, 106]) { d.add(knob(4.4, 1, 0.3).at(x, 24, z), PALE, { mat: "metal" }); hole(d, 2.2, x, 24, z + 1.06); }
  } };
  // An open-reel instrumentation recorder lying flat, after the Racal Store 4.
  D["tape-recorder"] = { view: { yaw: -22, pitch: 44 }, build(d) {
    d.add(slab(rect(384, 96, 5, 0, 48), 330, 3), "#4a4438"); d.add(slab(rect(390, 8, 2, 0, 96), 336, 1), PALE, { mat: "metal" });
    onTop(d, 100.06, () => {
      d.ink(sheet(rect(380, 326, 3)), "#c4b196"); const z = 0.06;
      // Reels: a clear flange with openings, tape wound under it.
      for (const [s, tape] of [[-1, 66], [1, 44]]) d.in((m) => m.at(s * 94, 62, 0), () => {
        d.add(knob(tape, 8, 0.6, 56).at(0, 0, 0), "#5a3a26"); const openings = Array.from({ length: 6 }, (_, i) => sector(34, 74, i * 60 + 9, i * 60 + 51));
        d.add(slab(circle(88, 0, 0, 64), 2.4, 0.6, { holes: openings }).at(0, 0, 10), "#e2ddd0"); d.add(knob(24, 13, 1).at(0, 0, 0), SILVER, { mat: "metal" }); d.add(knob(9, 19, 1).at(0, 0, 0), STEEL, { mat: "metal" });
      });
      // The tape's path past the black head block.
      stroke(d, [[-156, 38], [-150, -58], [-40, -40], [40, -40], [150, -58], [138, 60]], 4, 6, "#5a3a26");
      for (const x of [-150, 150]) d.add(knob(9, 14, 1).at(x, -56, 0), STEEL, { mat: "metal" });
      d.add(slab(poly([[-42, -12, 6], [42, -12, 6], [34, -66, 6], [-34, -66, 6]]), 30, 3).at(0, 0, 15), "#1b1c1f"); d.add(knob(12, 3, 0.6).at(-12, -36, 30), STEEL, { mat: "metal" }); d.add(knob(7, 3, 0.6).at(16, -36, 30), STEEL, { mat: "metal" });
      // Orange keys, then the silver panel with a knob for each channel.
      for (let i = 0; i < 4; i++) d.add(box(14, 12, 6, 1, 0.6).at(-124 + i * 16, -86, 3), "#f0a02a"); d.add(knob(9, 8, 1).at(70, -84, 0), "#33363b"); for (const x of [102, 118]) d.add(box(12, 12, 6, 1, 0.6).at(x, -86, 3), "#f0a02a"); d.label("RACAL", 9, 156, -86, z, "#4a4438");
      d.add(slab(rect(376, 58, 2, 0, -130), 2, 0.5).at(0, 0, 0.6), "#d2d0ca", { mat: "metal" });
      for (const x of [-148, -62, 24, 110, 156]) { d.add(gripKnob(11, 12, 22).at(x, -128, 1.6), "#1b1c1f"); d.ink(sheet(rect(1.8, 8, 0, x, -122)).at(0, 0, 13.7), WHITE); d.ink(sheet(circle(2.6, x + 20, -146)).at(0, 0, 1.66), RED); d.label("CH", 4, x, -108, 1.66, DEEP); }
    });
  } };
  const DARK = "#26282c", CORD = "#33363b";
  // One or two small microphones on clips. Two share one 3.5 mm plug, or have an
  // XLR or mini-XLR plug each.
  const plugs = {
    // Each lies along +y from where its cable ends.
    jack(d) {
      d.add(lathe([[2.2, 0], [4.2, 4], [4.2, 18], [3.4, 19]], 28), "#26282c"); d.add(lathe([[1.75, 18], [1.75, 30], [1.3, 31], [1.6, 32], [0, 34]], 22), GOLD, { mat: "metal" });
      for (const y of [23, 27]) d.ink(lathe([[1.8, y], [1.8, y + 0.7]], 22), DEEP);
    },
    xlr(d) {
      cannon(d, 9.4, 26, 58, 12);
      for (const [x, z] of [[-3.8, 1.8], [3.8, 1.8], [0, -4]]) d.add(cyl(1.3, 11.5, 0.5).at(x, 51.5, z), GOLD, { mat: "metal" });
    },
    // The kind at the end of a microphone cable has holes, and a button that lets go.
    "mini-xlr"(d) {
      cannon(d, 5.4, 16, 35, 0.6);
      onTop(d, 34.5, () => { for (const [x, y] of [[-1.9, -0.9], [1.9, -0.9], [0, 1.9]]) { d.ink(sheet(circle(1.05, x, y, 20)).at(0, 0, 0.05), GOLD, "metal"); hole(d, 0.55, x, y, 0.1); } });
      d.add(box(2.6, 7, 1.6, 0.6, 0.3).at(0, 25, 5.2), DARK);
    },
  };
  // The sleeve and metal shell of an XLR plug of radius r, up to y = long. Its dark
  // inside is `deep` mm down from there.
  function cannon(d, r, sleeve, long, deep) {
    const at = (y) => r * (0.4 + (0.36 * y) / sleeve);
    d.add(lathe([[r * 0.3, 0], [at(1), 1], [at(sleeve), sleeve]], 32), DARK);
    for (let k = 1; k < 5; k++) { const y = sleeve * k * 0.19; d.ink(lathe([[at(y) + 0.06, y], [at(y + 1) + 0.06, y + 1]], 32), "#0f1012"); }
    d.add(lathe([[r * 0.8, sleeve], [r, sleeve + r * 0.15], [r, long * 0.68], [r * 0.95, long * 0.69], [r * 0.95, long - 0.8], [r, long - 0.6], [r, long], [r * 0.88, long], [r * 0.88, long - deep], [0, long - deep]], 40), SILVER, { mat: "metal" });
    d.add(lathe([[r * 0.87, long - deep - 0.5], [r * 0.87, long - 0.5], [r * 0.86, long - 0.5], [r * 0.86, long - deep + 0.1], [0, long - deep + 0.1]], 40), "#17181b");
  }
  function clipMic(d, x, y, lean) {
    d.in((m) => m.rz(lean).at(x, y, 0), () => {
      d.add(lathe([[1.8, -14], [2.6, -13], [2.6, -4], [4, -3], [4, 4], [5.4, 5], [5.4, 9], [5, 9.4], [5, 11], [5.8, 11.6], [5.8, 26], [5.2, 26.8]], 34), CORD); d.add(lathe([[5.2, 26.4], [4, 27.6], [0, 28]], 30), "#a7abb0", { mat: "mesh" });
      // The clip, holding the stem.
      d.add(slab(poly([[-6, -11, 1.4], [6, -11, 1.4], [30, -7, 3], [31, -3, 2], [14, -5, 6], [-6, -5, 1.4]]), 8, 1), DARK); d.add(slab(poly([[-5, -12, 1], [8, -12.4, 1], [30, -14, 2], [30, -11.6, 1], [8, -10.6, 1]]), 7, 0.8), CORD);
    });
  }
  const cord = (d, points, r = 1.3) => d.add(tube(points, r, { n: 10 }), DARK);
  function miniature(count, plug) {
    return { view: { yaw: 24, pitch: 12 }, build(d) {
      if (count === 2 && plug === "jack") {
        clipMic(d, -30, 62, 6); clipMic(d, 24, 50, -4);
        const join = (x, y, side) => cord(d, [[x, y, 0], [x + side, y - 20, 0, 12], [side * 3, 14, 0, 14], [side * 0.2, -2, 0, 8], [side * 0.15, -12, 0]]);
        join(-28.6, 48.6, -6); join(23, 36.4, 7);
        d.add(cyl(2.6, 8, 0.8).at(0, -13, 0), DARK); cord(d, [[0, -16, 0], [0, -30, 0, 14], [26, -36, 0, 10], [34, -36, 0]], 1.6);
        d.in((m) => m.rz(-90).at(34, -36, 0), () => plugs.jack(d));
        return;
      }
      // The cable loops, and the plug's end faces the viewer.
      const one = (x, y) => {
        clipMic(d, x, y, 5);
        cord(d, [[x + 1.2, y - 14, 0], [x + 1, y - 46, 0, 14], [x - 16, y - 62, 2, 10], [x - 24, y - 50, 3, 9], [x - 14, y - 38, 4, 9], [x + 4, y - 58, 2, 12], [x + 13, y - 64, 0]]);
        d.in((m) => m.rz(-58).ry(-46).at(x + 12, y - 64, 0), () => plugs[plug](d));
      };
      if (count === 1) one(0, 60);
      else { one(-42, 68); one(42, 52); }
    } };
  }
  D["miniature-mic"] = miniature(1, "jack");
  D["miniature-mic-pair"] = miniature(2, "jack");
  D["miniature-mic-xlr"] = miniature(1, "xlr");
  D["miniature-mic-xlr-pair"] = miniature(2, "xlr");
  D["miniature-mic-mini-xlr"] = miniature(1, "mini-xlr");
  D["miniature-mic-mini-xlr-pair"] = miniature(2, "mini-xlr");
  // The kinds of microphone built into recorders. The first is about 10 mm wide, with
  // the leads it is soldered by, and the second is a 5 mm chip on a small board.
  D["electret-capsule"] = { view: { yaw: 28, pitch: 34 }, build(d) {
    d.add(lathe([[4.4, 0], [4.85, 0.4], [4.85, 6.2], [4.4, 6.7]], 48), SILVER, { mat: "metal" });
    onTop(d, 6.72, () => d.ink(sheet(circle(3.9, 0, 0, 40)), "#1b1c20", "mesh"));
    d.add(tube([[-1.4, 0, 0], [-1.4, -4, 0, 2], [-3, -9, 1]], 0.35), "#d23a30");
    d.add(tube([[1.4, 0, 0], [1.4, -4, 0, 2], [2.6, -9, 1]], 0.35), "#33363b");
  } };
  D["mems-chip"] = { view: { yaw: 30, pitch: 38 }, build(d) {
    d.add(slab(rect(9, 7, 0.6), 0.8, 0.1).rx(-90), "#1f7a55");
    d.add(slab(rect(4.7, 3.7, 0.4), 1.2, 0.25).rx(-90).at(0, 1, 0), SILVER, { mat: "metal" });
    onTop(d, 1.62, () => d.ink(sheet(circle(0.55, -1.2, 0, 28)), "#0d0e10"));
    onTop(d, 0.42, () => { for (const x of [-3.6, 3.6]) for (const y of [-2, 0, 2]) d.ink(sheet(circle(0.45, x, y, 16)), GOLD, "metal"); });
  } };

  // Two parts that recorders have, from photos of them. They are built ten times too
  // large and shrunk, so that the mesh pattern is fine enough.
  const tenths = (d, build) => d.in((m) => m.scale(0.1), () => build());
  // Knowles SPU0410LR5H, with the side that is soldered down towards the viewer: the
  // sound goes in there, through a hole in the recorder's circuit board.
  D["knowles-spu0410"] = { size: [3, 3.76, 1.1], view: { yaw: 32, pitch: -26 }, build(d) {
    tenths(d, () => {
      const GILT = "#d8bd7a";
      d.add(slab(rect(30, 37.6, 0.8, 0, 18.8), 2.6, 0).at(0, 0, 4.2), "#4c6b4a");
      d.add(slab(rect(28.4, 36, 3, 0, 18.8), 1.6, 0.4).at(0, 0, 2.2), SILVER, { mat: "metal" });
      d.add(slab(rect(26.4, 34, 4, 0, 18.8), 7.4, { f: 0, b: 2.4 }).at(0, 0, -1.8), GILT, { mat: "metal" });
      const pad = (r, x, y, c = GOLD, up = 0) => d.ink(sheet(circle(r, x, y, 40)).at(0, 0, 5.52 + up), c, "metal");
      for (const [r, x, y] of [[4.1, -10.1, 32.4], [3.3, 0, 32.7], [4.1, 9.9, 32.9], [3.1, 10.9, 6.1], [3.1, -10.5, 5.3]]) pad(r, x, y);
      pad(7, 0.3, 12.9); pad(2.8, 0.3, 12.9, "#8a5a34", 0.1);
      d.ink(sheet(circle(1.5, 0.3, 12.9, 28)).at(0, 0, 5.72), "#0d0e10");
    });
  } };
  // Knowles FG series: a can of two parts, with the sound hole on top and three solder
  // pads underneath.
  D["knowles-fg"] = { size: [2.57, 2.57, 2.57], view: { yaw: 28, pitch: 36 }, build(d) {
    tenths(d, () => {
      d.add(lathe([[12.2, 0], [12.2, 1.4]], 56), "#6b6a35");
      d.add(lathe([[12.1, 1], [12.5, 1.4], [12.5, 12.6]], 56), SILVER, { mat: "metal" });
      d.add(lathe([[12.6, 12.2], [12.85, 12.5], [12.85, 23.4], [12.4, 24.7], [11.4, 25.5], [10.6, 25.7]], 56), STEEL, { mat: "metal" });
      onTop(d, 25.76, () => { d.ink(sheet(circle(4.1, 0, 0, 40)), "#24262a"); d.ink(sheet(circle(3.8, 0, 0, 40)).at(0, 0, 0.1), "#7d8288", "mesh"); });
      onBottom(d, -0.06, () => { for (const [x, y] of [[-6, 3], [0, -5], [6, 3]]) d.ink(sheet(rect(4.6, 7, 2.2, x, y)), SILVER, "metal"); });
    });
  } };

  // A slim condenser microphone, its grille towards the viewer.
  D["condenser-mic"] = { view: { yaw: 0, pitch: 34, roll: 122 }, build(d) {
    const r = 10.5;
    d.add(lathe([[8, -14], [9.4, -13], [9.4, 0], [r, 1], [r, 112], [r - 0.6, 113]], 48), BLACK); d.ink(lathe([[r + 0.05, 106], [r + 0.05, 107.6]], 48), PALE, "metal");
    d.add(lathe([[r - 0.7, 113], [r - 0.7, 114.4], [r, 115], [r, 146], [r - 0.8, 147.4]], 48), "#55595f"); for (const y of [118, 128.6]) slots(d, r, y, y + 8.6, 14, 2.4, "#111215");
    onTop(d, 147.4, () => { d.ink(sheet(circle(9.6, 0, 0, 40)).at(0, 0, 0.06), DEEP); d.ink(sheet(circle(8.6, 0, 0, 40)).at(0, 0, 0.12), "#a7abb0", "mesh"); });
    d.in((m) => m.at(0, 0, r - 0.2).rz(-90).at(0, 62, 0), () => { d.label("CONDENSER", 3.4, 0, 1.6, 0, PRINT); d.label("cardioid", 2.4, 0, -2.6, 0, PALE); });
    d.add(lathe([[9.6, -40], [10.4, -38], [10.4, -16], [9, -14]], 40), DEEP); d.add(tube([[0, -38, 0], [0, -62, 0, 20], [10, -84, -4]], 3), DEEP);
  } };
})();
