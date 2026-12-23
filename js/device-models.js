// The recorders and microphones drawn in the Info tab, built from the shapes in
// js/device-kit.js. Each one is made to its real size in millimetres, with part
// positions measured off product photos; research/device-drawings/README.md
// says how, and lists the size each drawing is checked against.
//
// In a `build`, y = 0 is the bottom of the device, x = 0 its middle, and z = 0
// the middle of its thickness unless a comment says otherwise. Black plastic is
// drawn as dark grey so its edges show on the app's black background. Screens
// show 00:00:00 or 88.8, so that nobody takes them for the file's own values.
(function () {
  const { poly, rect, circle, sector, mirrored, shift, slab, box, lathe, cyl, knob, gripKnob, ball, tube, mound, drape, text, sheet, Mesh } = window.oversampleDeviceKit;

  const BLACK = "#3b3e44", DEEP = "#24262a", GREY = "#5b6067", PALE = "#aeb3b9", SILVER = "#c3c7cb";
  const STEEL = "#cfd3d7", WHITE = "#e9ebed", RED = "#d23a30", GOLD = "#d9b04c", PRINT = "#d5d9dd";

  // ---- Parts that several devices share ----

  // The black hollow of a jack or hole.
  const hole = (d, r, x, y, z) => d.ink(sheet(circle(r, x, y)).at(0, 0, z), "#0d0e10");
  // Rows of small holes: a loudspeaker.
  function speaker(d, x, y, z, cols, rows, step, r = step * 0.28, colour = "#0f1012") {
    for (let i = 0; i < cols; i++) for (let j = 0; j < rows; j++) d.ink(sheet(circle(r, x + (i - (cols - 1) / 2) * step, y + (j - (rows - 1) / 2) * step, 8)).at(0, 0, z), colour);
  }
  // Dark slots around an upright turned part of radius r, from y0 to y1.
  function slots(d, r, y0, y1, n, width, colour = "#17181b") {
    for (let i = 0; i < n; i++) d.in((m) => m.at(0, 0, r + 0.06).ry((i * 360) / n), () => d.ink(sheet(rect(width, y1 - y0, width * 0.3, 0, (y0 + y1) / 2)), colour));
  }
  // A microphone capsule standing on y: a metal can with a mesh face on top.
  function capsule(d, r, h, { body = STEEL, mat = "metal", bands = 1, n = 14, face = "#8d9298" } = {}) {
    d.add(lathe([[r * 0.8, 0], [r, r * 0.12], [r, h - r * 0.18], [r * 0.9, h]]), body, { mat });
    const top = h - r * 0.45, low = h * 0.34, gap = r * 0.22, each = (top - low - gap * (bands - 1)) / bands;
    for (let b = 0; b < bands; b++) slots(d, r, low + b * (each + gap), low + b * (each + gap) + each, n, (2 * Math.PI * r) / n * 0.55);
    d.add(lathe([[r * 0.86, h - 0.3], [r * 0.86, h + r * 0.05], [r * 0.5, h + r * 0.13], [0, h + r * 0.16]]), face, { mat: "mesh" });
  }
  // A backlit display with its picture. `kind` picks what is shown.
  function display(d, w, h, x, y, z, kind, { back = "#a9c4cc", ink = "#23333c", frame = 0 } = {}) {
    if (frame) d.ink(sheet(rect(w + 2 * frame, h + 2 * frame, 1.2, x, y)).at(0, 0, z - 0.05), "#101113");
    d.add(sheet(rect(w, h, 0.5, x, y)).at(0, 0, z), back, { mat: "screen" });
    const put = (o, colour = ink) => d.ink(sheet(o).at(x, y, z + 0.08), colour, "screen");
    const word = (s, size, px, py, colour = ink, opts) => d.ink(text(s, size, opts).at(x + px, y + py, z + 0.08), colour, "screen");
    if (kind === "recorder") {
      const digits = Math.min(h * 0.2, w * 0.115);
      word("REC", digits * 0.62, -w * 0.45, h * 0.33, ink, { align: -1 }); word("00:00:00", digits, w * 0.45, h * 0.33, ink, { align: 1 });
      put(rect(w * 0.88, h * 0.02, 0, 0, h * 0.16));
      put(rect(w * 0.6, h * 0.11, 0, -w * 0.13, 0)); put(rect(w * 0.5, h * 0.11, 0, -w * 0.18, -h * 0.17));
      for (let i = 0; i < 9; i++) put(rect(w * 0.012, h * 0.05, 0, w * (-0.42 + i * 0.1), -h * 0.29));
      put(rect(w * 0.88, h * 0.1, 0, 0, -h * 0.41));
    } else if (kind === "wave") {
      for (let i = 0; i < 26; i++) { const a = Math.abs(Math.sin(i * 1.7) * Math.sin(i * 0.43 + 0.6)); put(rect(w * 0.022, h * (0.05 + 0.6 * a), 0, w * (-0.44 + i * 0.0352), -h * 0.06)); }
      word("00:00:00", h * 0.13, -w * 0.12, h * 0.4);
    } else if (kind === "text") {
      [0.8, 0.62, 0.72, 0.5].forEach((f, i) => put(rect(w * f, h * 0.11, 0, -w * (0.45 - f / 2), h * (0.33 - i * 0.22))));
    } else if (kind === "spectrogram") {
      for (let i = 0; i < 5; i++) for (let k = 0; k < 5; k++) put(rect(w * 0.02, h * (0.05 + 0.06 * (4 - k)), 0, w * (-0.36 + i * 0.17 + k * 0.012 * (1 + k * 0.4)), h * (0.24 - k * 0.1 - (i % 2) * 0.05)), ["#5be0ff", "#58c8ff", "#7a7cff", "#b14bff", "#ff8a3c"][k]);
      put(rect(w * 0.9, h * 0.012, 0, 0, -h * 0.36), "#5a5f66");
    }
    return { put, word };
  }
  // The five arrows and centre of a round pad.
  function pad(d, r, x, y, z, { body = DEEP, centre = GREY, mark = PRINT, high = 1.2 } = {}) {
    d.add(knob(r, high, 0.5).at(x, y, z), body);
    for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(x, y, z + high + 0.06), () => d.ink(sheet([[r * 0.6, -r * 0.12], [r * 0.82, 0], [r * 0.6, r * 0.12]]), mark));
    d.add(knob(r * 0.42, high + 0.7, 0.4).at(x, y, z), centre);
    d.ink(sheet([[-r * 0.1, -r * 0.15], [r * 0.17, 0], [-r * 0.1, r * 0.15]]).at(x, y, z + high + 0.77), mark);
  }
  // TASCAM's pad: four wide keys around a centre one.
  function ringPad(d, x, y, z) {
    d.add(knob(19, 0.9, 0.4).at(x, y, z - 0.2), "#1b1c20");
    for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(x, y, z + 0.9), () => { d.add(slab(sector(8.4, 17.6, -32, 32), 1.4, 0.5), BLACK); d.ink(sheet([[12, -1.6], [15, 0], [12, 1.6]]).at(0, 0, 0.76), PRINT); });
    d.add(knob(6.6, 1.9, 0.7).at(x, y, z), BLACK); d.ink(sheet([[-1.6, -2.2], [2.4, 0], [-1.6, 2.2]]).at(x, y, z + 1.96), PRINT);
  }
  // Their microphones that turn, standing on y = 0: a can with a red band.
  function redCapsule(d, r) {
    d.add(lathe([[r * 0.8, -3], [r * 0.95, 0], [r * 0.95, 4]], 30), DEEP);
    d.add(lathe([[r * 0.86, 4], [r * 0.86, 13]], 30), "#4a4640", { mat: "mesh" });
    for (const [y, c] of [[4, STEEL], [8, "#c23a34"], [12.4, STEEL]]) d.add(lathe([[r * 0.95, y], [r, y + 0.4], [r, y + 1.8], [r * 0.95, y + 2.2]], 30), c, { mat: "metal" });
    onTop(d, 14.66, () => d.ink(sheet(circle(r * 0.84, 0, 0, 28)), "#7d8288", "mesh"));
  }
  // A round button with a mark: "stop", "play" or "rec".
  function key(d, r, x, y, z, mark, { body = DEEP, ring = null, ink = PRINT, high = 1.5 } = {}) {
    if (ring) d.add(knob(r * 1.25, high * 0.6, 0.3).at(x, y, z - 0.2), ring);
    d.add(knob(r, high, 0.5).at(x, y, z - 0.2), body);
    const o = mark === "stop" ? rect(r * 0.8, r * 0.8, 0, x, y) : mark === "play" ? [[x - r * 0.34, y - r * 0.46], [x + r * 0.5, y], [x - r * 0.34, y + r * 0.46]] : circle(r * 0.46, x, y);
    if (mark) d.ink(sheet(o).at(0, 0, z + high - 0.14), mark === "rec" ? RED : ink);
  }
  // Puts what `body` adds on another face: the group's own +z then looks that
  // way, with x and y along the face.
  const onLeft = (d, x, body) => d.in((m) => m.ry(-90).at(x, 0, 0), body); // front is +x
  const onRight = (d, x, body) => d.in((m) => m.ry(90).at(x, 0, 0), body); // front is -x
  const onTop = (d, y, body) => d.in((m) => m.rx(-90).at(0, y, 0), body); // back is +y
  const onBottom = (d, y, body) => d.in((m) => m.rx(90).at(0, y, 0), body); // front is +y
  // The back of a hand-held device, whose back face is at z = -depth: a battery
  // door from y0 to y1, w wide, and a tripod thread at height `thread`.
  function backOf(d, depth, w, y0, y1, thread, colour = "#33363b") {
    d.in((m) => m.ry(180).at(0, 0, -depth), () => {
      if (y1) {
        d.add(slab(rect(w, y1 - y0, 2, 0, (y0 + y1) / 2), 0.8, 0.4).at(0, 0, 0.2), colour);
        for (let i = 0; i < 4; i++) d.ink(sheet(rect(w * 0.3, 0.9, 0.4, 0, y1 - 5 - i * 2)).at(0, 0, 0.66), "#191a1d");
      }
      if (thread) { d.add(knob(4.4, 0.7, 0.2).at(0, thread, 0), PALE, { mat: "metal" }); hole(d, 2.9, 0, thread, 0.76); }
    });
  }
  // AA or AAA cells of radius r lying side by side along x, their backs showing.
  function cells(d, n, r, long, step, y, z) {
    for (let i = 0; i < n; i++) d.in((m) => m.at((i - (n - 1) / 2) * step, y, z), () => {
      const up = i % 2 ? 1 : -1;
      d.in((m) => m.scale(1, up, 1), () => {
        d.add(cyl(r, long, 0.5, 26), "#2f3238");
        d.ink(lathe([[r + 0.05, long * 0.22], [r + 0.05, long * 0.5 - 0.5]], 26), "#c98a3c", "metal");
        d.add(cyl(r * 0.36, 1.6, 0.2, 14).at(0, long / 2 + 0.6, 0), STEEL, { mat: "metal" });
      });
    });
  }
  // A combined XLR and jack socket, facing +z.
  function combo(d, r, x, y, z) {
    d.add(slab(circle(r, 0, 0, 30), 1.2, 0.3).at(x, y, z + 0.4), "#1c1d20");
    d.ink(sheet(circle(r * 0.32, x, y)).at(0, 0, z + 1.1), "#6b7076");
    hole(d, r * 0.2, x, y, z + 1.16);
    for (const a of [90, 210, 330]) hole(d, r * 0.13, x + r * 0.62 * Math.cos((a * Math.PI) / 180), y + r * 0.62 * Math.sin((a * Math.PI) / 180), z + 1.1);
  }
  // A three-pin XLR socket with its release tab, facing +z.
  function xlr(d, r, x, y, z) {
    d.add(slab(circle(r, 0, 0, 32), 1.4, 0.3).at(x, y, z + 0.5), GREY);
    d.ink(sheet(circle(r * 0.78, x, y, 28)).at(0, 0, z + 1.26), "#141518");
    for (const a of [30, 150, 270]) d.ink(sheet(circle(r * 0.14, x + r * 0.42 * Math.cos((a * Math.PI) / 180), y + r * 0.42 * Math.sin((a * Math.PI) / 180))).at(0, 0, z + 1.32), PALE);
    d.add(box(r * 0.5, r * 0.32, 2, 0.4).at(x, y + r * 0.92, z + 1), SILVER, { mat: "metal" });
  }
  // A USB plug pointing down from y = 0.
  function usbC(d, long = 6.6) {
    d.add(slab(rect(8.3, 2.5, 1.2), long, 0.2).rx(90).at(0, -long / 2, 0), STEEL, { mat: "metal" });
  }

  // Logos are only suggested too, each by a plain shape about as large.
  // For a flying bat: a wide shape, `half` mm from its middle to a tip.
  const bat = (half, x, y) => sheet(mirrored([[0, 0.2], [0.3, 0.34], [0.62, 0.3], [1, -0.06], [0.6, 0], [0.3, -0.06], [0, -0.26]].map(([a, b]) => [a * half, b * half])).map((p) => [p[0] + x, p[1] + y])).at(0, 0, 0.06);
  // For Wildlife Acoustics' mark: a ring.
  const ring = (d, x, y, z, r, colour) => d.ink(sheet(circle(r * 0.8, x, y, 32), [circle(r * 0.42, x, y, 32)]).at(0, 0, z), colour);
  // Their brown label, w x h, around x, y on the face at z.
  function wildlifeLabel(d, w, h, x, y, z) {
    d.ink(sheet(rect(w, h, 0.8, x, y)).at(0, 0, z), "#6b4a3c");
    ring(d, x - w * 0.22, y + h * 0.18, z + 0.06, h * 0.24, WHITE);
    d.label("WILDLIFE", h * 0.17, x - w * 0.22, y - h * 0.24, z + 0.06, WHITE);
    d.ink(sheet(rect(0.35, h * 0.7, 0, x + w * 0.07, y)).at(0, 0, z + 0.06), PALE);
    d.ink(bat(w * 0.16, x + w * 0.28, y + h * 0.12).at(0, 0, z), WHITE);
    d.label("Song Meter", h * 0.1, x + w * 0.28, y - h * 0.26, z + 0.06, WHITE);
  }

  const D = (window.oversampleDeviceModels = {});

  // ---- Hand-held recorders ----

  D["sony-pcm-d100"] = { size: [72, 156.8, 32.7], build(d) {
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

  D["olympus-ls5"] = { size: [48, 131.5, 22.4], build(d) {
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

  // ---- Detectors that plug into a phone ----

  // Both Echo Meter Touch 2 models have this case. Drawn 40 mm tall: the maker
  // lists 35, but photos on phones of known size show about 40.
  // Measured in the maker's 3D model of the USB-C module.
  function echoMeter(d, pro) {
    // The front rises to the horn: a ridge that is highest at the top edge.
    const front = (x, y) => 9.5 + 0.035 * y + 5.1 * Math.max(0, y / 37.5) ** 2 * Math.exp(-((x / 7.2) ** 2));
    d.in((m) => m.at(0, 0, -7), () => {
      const o = rect(45.1, 38.4, 2.8, 0, 19.2);
      d.add(slab(o, 4.7, { b: 2, f: 0.3 }).at(0, 0, 2.35), "#c9332c");
      d.in((m) => m.at(0, 0, 4.7), () => d.add(mound(o, (x, y) => front(x, y) - 4.7, 1.1, 0.3), "#c9332c", { crease: 60 }));
      onTop(d, 38.56, () => d.ink(sheet(circle(1, 0, 0, 32).map(([x, y]) => [x * 5.2, y * 2.4 - 9.6])), "#8a211c"));
      const on = (mesh, colour, up = 0.3) => d.ink(drape(mesh, (x, y) => front(x, y) + up), colour);
      // The horn's slots, wider towards the top.
      [[36.3, 6.7], [33.7, 5.4], [31.1, 4.6], [28.5, 3.8], [25.9, 3.2], [23.4, 2.4]].forEach(([y, w]) => on(sheet(rect(w * 2, 1.35, 0.3, 0, y)), "#3d0d0c"));
      if (pro) { on(bat(9.5, 0, 11.5), WHITE); on(text("PRO", 2.4).at(17, 7.5), WHITE); }
      else { on(sheet(circle(4.6, 0, 16, 32), [circle(2.4, 0, 16, 32)]), WHITE); on(text("ECHO METER TOUCH 2", 2.2).at(0, 8), WHITE); }
    });
    d.in((m) => m.at(0, 0, -1), () => usbC(d, 7.4));
  }
  D["emt2"] = { size: [45, 38, 16], view: { yaw: 22, pitch: 20 }, build: (d) => echoMeter(d, false) };
  D["emt2-pro"] = { size: [45, 38, 16], view: { yaw: 22, pitch: 20 }, build: (d) => echoMeter(d, true) };

  D["pettersson-u384"] = { size: [43, 35, 13], view: { yaw: 26, pitch: 24 }, build(d) {
    d.add(slab(rect(43, 32, 1.2, 0, 17.5), 13, 1.2), BLACK);
        for (const y of [0.9, 34.1]) d.add(slab(rect(43, 1.8, 0.5, 0, y), 13, 0.4), DEEP);
    d.label("Pettersson", 2.7, 0, 20, 6.56, PRINT);
    // The microphone opening and the end's screws.
    onTop(d, 35, () => { hole(d, 3.6, -9, 0, 0.1); for (const x of [-18.5, 18.5]) d.ink(sheet(circle(1.5, x, 0)).at(0, 0, 0.1), PALE); });
    usbC(d, 7);
  } };

  D["pettersson-m500-384"] = { size: [43, 114, 13], view: { yaw: 26, pitch: 12 }, build(d) {
    d.add(slab(rect(43, 88, [1, 1, 1.5, 1.5], 0, 44), 13, 1.2), BLACK);
    d.add(slab(rect(37, 82, 0.5, 0, 42), 1, 0.3).at(0, 0, 6.3), "#34373c");
    d.add(slab(poly([[-21.5, 88], [21.5, 88], [4.5, 100.5, 2], [-4.5, 100.5, 2]]), 12.6, { f: [0.6, 0.6], b: [0.6, 0.6] }), "#303338");
    d.add(lathe([[4.4, 99], [2.6, 102], [2.8, 103], [5.4, 114], [4.6, 114], [2.4, 107]], 28), BLACK);
    const z = 6.85;
    d.ink(sheet(circle(1.4, 0, 74)).at(0, 0, z), RED);
    d.label("Pettersson", 3.3, 0, 67, z, WHITE);
    d.label("USB ULTRASOUND MICROPHONE", 1.3, 0, 61.5, z, PRINT);
    d.label("Pettersson Elektronik", 1.7, 0, 13.5, z, PALE); d.label("www.batsound.com", 1.7, 0, 10, z, PALE);
  } };

  // The black USB stick with its horn clipped on. Lettering reads across, so it lies on its side.
  D["ultramic-384k-evo"] = { size: [117, 30, 18], view: { yaw: 24, pitch: 24 }, build(d) {
    d.in((m) => m.at(-18, 0, 0), () => {
      d.add(slab(rect(67, 30, 2.5), 16, 1), BLACK);
      d.add(slab(rect(12, 26, 1), 14, 0.6).at(31, 0, 0), "#33363b");
      d.add(slab(rect(14, 12, 0.4), 4.5, 0.2).at(-40, 0, 0), STEEL, { mat: "metal" });
      for (const y of [-2.5, 2.5]) d.ink(sheet(rect(2, 2.2, 0, -42, y)).at(0, 0, 2.3), "#33363b");
      const z = 8.06;
      d.label("DODOTRONIC", 4.6, 0, 8.4, z, RED, { wide: 1.35 });
      d.label("ULTRAMIC384K_EVO", 3.5, 0, 0.8, z, WHITE, { wide: 1.35 });
      d.ink(sheet(rect(9.5, 7, 0.3, -23, -7.8)).at(0, 0, z), PALE); d.label("CE", 3.6, -23, -7.8, z + 0.06, DEEP);
      d.label("GAIN", 3.4, -8, -8.6, z, WHITE, { wide: 1.3 });
      [1.6, 3, 4.6, 6.4].forEach((h, i) => d.ink(sheet(rect(3.4, h, 0, 6 + i * 6, -11 + h / 2)).at(0, 0, z), WHITE));
      for (const [x, y] of [[-31, 12.4], [31, -12.4]]) d.ink(sheet(circle(1.2, x, y)).at(0, 0, z), "#141518");
    });
    d.add(slab(rect(9, 25, 4), 18, 1.2).at(21, 0, 0), DEEP);
    d.in((m) => m.rz(-90).at(25, 0, 0), () => d.add(lathe([[4.2, 0], [4.4, 3], [10.5, 33], [10.5, 35], [9.3, 35], [3, 6]], 36), DEEP));
  } };

  D["ultramic-384k"] = { size: [25.4, 160, 25.4], view: { yaw: 0, pitch: 34, roll: 122 }, build(d) {
    // The microphone end is at the top, turned towards the viewer.
    const r = 12.7;
    d.add(lathe([[r - 0.4, 16], [r - 0.4, 144]], 48), SILVER, { mat: "metal" });
    const cap = (y0, y1) => d.add(lathe([[r - 1, y0], [r, y0 + 1], [r, y0 + 5], [r - 0.5, y0 + 5.4], [r - 0.5, y0 + 6.2], [r, y0 + 6.6], [r, y1 - 1], [r - 1, y1]], 48), BLACK);
    cap(0, 16); cap(144, 160);
    onTop(d, 160, () => { d.ink(sheet(circle(9, 0, 0, 40)).at(0, 0, 0.1), DEEP); d.ink(sheet(circle(7.4, 0, 0, 40)).at(0, 0, 0.16), WHITE); });
    d.add(lathe([[3, -14], [4.5, -10], [6, 0]], 24), BLACK);
    d.add(tube([[0, -12, 0], [0, -20, 0, 8], [4, -27, 0]], 2), DEEP);
    d.in((m) => m.at(0, 0, r - 0.3), () => d.in((m) => m.rz(-90).at(0, 92, 0), () => d.label("ULTRAMIC384 BLE", 2.4, 0, 0, 0, "#4a4e54")));
  } };

  // ---- Detectors with their own case ----

  D["pettersson-d1000x"] = { size: [80, 170, 35], view: { yaw: 24, pitch: 12 }, build(d) {
    backOf(d, 16.5, 58, 12, 60, 0);
    d.add(slab(rect(76, 164, 3, 0, 85), 33, 1.5), BLACK);
    for (const y of [2.5, 167.5]) d.add(slab(rect(80, 35, 4), 5, 0.8).rx(90).at(0, y, 0), DEEP);
    // Ribs down the sides of the aluminium body.
    for (const s of [-1, 1]) for (let i = -3; i <= 3; i++) d.add(slab(rect(1.4, 158, 0, 0, 85), 2, 0).ry(90).at(s * 38, 0, i * 4), "#2d3035");
    const z = 16.56;
    for (const x of [-17.5, 0, 17.5]) { d.ink(sheet(rect(8, 3, 0.4, x, 153)).at(0, 0, z), "#15161a"); d.add(box(4, 2.6, 1.6, 0.4).at(x + 1.4, 153, z + 0.4), WHITE); }
    d.label("Pettersson", 4, 0, 143, z, WHITE);
    const lcd = display(d, 31, 58, -7, 107, z, "none", { back: "#a7b93d", ink: "#2c3410" });
    [13, 23, 17, 25].forEach((w, i) => lcd.put(rect(w, 2.4, 0, w / 2 - 13.5, 23 - i * 7)));
    for (const y of [-6, -10.5]) lcd.put(rect(26, 3, 0, 0, y)); lcd.word("88.8", 8, 0, -20);
    const key = (x, y) => d.add(slab(rect(10, 10, 1.8), 1.8, 0.6).at(x, y, z + 0.6), WHITE);
    d.ink(sheet(rect(14.4, 60, 6, 23.5, 107), [rect(13.6, 59.2, 5.6, 23.5, 107)]).at(0, 0, z), PRINT);
    for (const y of [130, 114.7, 99.3, 84]) key(23.5, y);
    for (let i = 0; i < 9; i++) d.ink(sheet(circle(1, -24 + i * 4.1, 66)).at(0, 0, z), i < 5 ? "#4fb84a" : i < 7 ? GOLD : RED);
    for (const [x, y] of [[23.5, 62], [-23.5, 45], [0, 45], [23.5, 45], [-23.5, 28], [23.5, 28]]) key(x, y);
    speaker(d, 0, 26, z, 5, 4, 3.4, 0.9);
    // The microphone in its socket on the top.
    d.in((m) => m.at(0, 170, 0), () => {
      d.add(box(26, 5, 26, 2, 0.8).at(0, 2.5, 0), PALE, { mat: "metal" });
      d.add(lathe([[10, 5], [11, 6], [11, 12], [10, 13], [10, 15], [11.5, 16], [11.5, 24], [10, 25], [10, 29]], 40), PALE, { mat: "metal" });
      d.add(lathe([[12.8, 29], [13.4, 29.6], [13.4, 40], [13, 40.3], [13, 41], [13.4, 41.3], [13.4, 66.4], [12.6, 67.2], [11, 67.2]], 44), BLACK);
      onTop(d, 67.3, () => d.ink(sheet(circle(10.4, 0, 0, 40)), PALE, "mesh"));
      d.add(cyl(3.6, 9, 0.8).at(-24, 4, 0), DEEP);
    });
    onRight(d, 38.8, () => { for (const y of [128, 104]) d.add(gripKnob(8.5, 4, 22).at(2, y, 0), DEEP); });
  } };

  D["pettersson-d500x"] = { size: [165, 170, 53], view: { yaw: 26, pitch: 16 }, build(d) {
    d.add(slab(rect(162, 146, 3, 0, 88), 51, 2), BLACK);
    for (const y of [17.5, 157.5]) d.add(slab(rect(165, 53, 6), 9, 1.5).rx(90).at(0, y, 0), DEEP);
    d.add(slab(rect(150, 44, 5), 14, 2).rx(90).at(0, 7, 0), "#303338");
    for (const s of [-1, 1]) for (let i = -4; i <= 4; i++) d.add(slab(rect(1.8, 134, 0, 0, 88), 2, 0).ry(90).at(s * 80.8, 0, i * 5), "#2d3035");
    const z = 25.56;
    d.label("Pettersson", 6, 0, 141, z, WHITE);
    display(d, 57, 32, 0, 113, z, "text", { back: "#17170d", ink: "#e3cf35", frame: 1.5 });
    for (const x of [-12, 12]) d.ink(sheet(circle(1.6, x, 84)).at(0, 0, z), x < 0 ? RED : PALE);
    const key = (x, y) => d.add(slab(rect(12, 12, 1.6), 2.4, 0.8).at(x, y, z + 0.8), WHITE);
    for (const y of [64, 47, 30]) key(-55, y);
    for (const [x, y] of [[0, 64], [-17, 47], [0, 47], [17, 47], [0, 30]]) key(x, y);
    for (const y of [64, 30]) key(55, y);
    for (const a of [0, 90, 180, 270]) d.in((m) => m.rz(a).at(0, 47, z + 2.06), () => d.ink(sheet([[15, -2.6], [19.4, 0], [15, 2.6]]), DEEP));
    // Sockets, and the plug-in microphone with its horn.
    d.in((m) => m.at(0, 162, 0), () => {
      d.add(gripKnob(8, 9, 26).rx(-90).at(-56, 0, 0), DEEP);
      for (const x of [14, 42]) d.add(cyl(12, 4, 1).at(x, 2, 0), GREY);
      d.in((m) => m.at(-20, 0, 0), () => {
        d.add(lathe([[8.5, 0], [8.5, 5], [6.5, 5.5], [7, 6], [7.4, 24], [6, 28], [3.4, 40], [2.6, 46], [2.8, 48], [6.4, 64], [5.6, 64], [2.4, 52]], 32), BLACK);
        d.ink(lathe([[7.52, 12], [7.52, 14]], 32), PALE);
      });
    });
  } };

  D["pettersson-d980"] = { size: [100, 170, 65], view: { yaw: 24, pitch: 13 }, build(d) {
    backOf(d, 27, 60, 6, 60, 0);
    d.add(slab(rect(90, 168, 3, 0, 85), 47, 2.5).at(0, 0, -3.5), BLACK);
    for (const y of [3, 167]) d.add(slab(rect(91, 6, 2, 0, y), 50, 1.5).at(0, 0, -3.5), DEEP);
    const z = 20.06;
    d.add(slab(rect(63, 28, 1.5, 0, 145), 5, 1.2).at(0, 0, z), DEEP);
    display(d, 47, 16.6, 0, 145, z + 2.56, "none", { back: "#b4bba6" });
    d.ink(text("888.8", 11).at(0, 145, z + 2.64), "#20261a", "screen");
    // The white panel, the big tuning dial, and four small knobs.
    d.ink(sheet(rect(80, 91, 0.5, 1, 57)).at(0, 0, z), "#d9dadb");
    d.add(knob(17.4, 14, 1.2).at(-1, 111, z - 0.2), "#dfe1e3"); d.ink(sheet(circle(1.4, -1, 123)).at(0, 0, z + 13.9), DEEP);
    for (const [x, y] of [[-28.5, 85], [28.5, 85], [-28.5, 60], [28.5, 60]]) { d.add(gripKnob(7, 8, 20).at(x, y, z), "#4a4e55"); d.ink(sheet(rect(1, 5, 0, x, y + 3.5)).at(0, 0, z + 8.06), PALE); }
    for (const [x, y] of [[-9.5, 85], [9, 85], [-9.5, 60], [9, 60], [-9, 45], [9, 45], [-28, 35], [-9, 35], [9, 35], [28, 35]]) d.add(knob(2.1, 1.6, 0.4).at(x, y, z - 0.2), x === 9 || y === 60 ? STEEL : "#33363b", { mat: "metal" });
    d.add(knob(2.2, 1.4, 0.4).at(-28.5, 111, z - 0.2), "#33363b");
    for (const [t, x, y] of [["RANGE", -28.5, 75], ["LEVEL", 28.5, 75], ["LEVEL", -28.5, 50], ["VOLUME", 28.5, 50], ["LOCKED", -9.5, 78], ["AUTO MAN", 9, 78]]) d.label(t, 1.7, x, y, z, DEEP);
    d.label("ULTRASOUND DETECTOR", 1.9, 0, 23, z, DEEP); d.label("Pettersson Elektronik AB", 3.4, 0, 17.4, z, DEEP);
    // Sockets down the right side.
    onRight(d, 45, () => { for (const y of [93, 77, 61, 45, 29]) { d.add(knob(5, 8, 0.8).at(0, y, 0), DEEP); hole(d, 2.4, 0, y, 8.06); } });
    // The microphone, with its cap on, and a knob and switch beside it.
    d.add(lathe([[9, 170], [12, 171], [12, 175], [10, 176], [12, 177], [12, 183], [10, 184]], 36), DEEP);
    d.add(lathe([[12.4, 184], [12.4, 209]], 36), STEEL, { mat: "metal" });
    d.add(lathe([[15, 207], [15.8, 209], [15.2, 227], [14, 228.4]], 36), DEEP);
    d.add(gripKnob(5, 15, 18).rx(-90).at(-21, 170, 0), DEEP);
    d.add(cyl(1.2, 8, 0.4).rz(-12).at(21, 174, 0), STEEL, { mat: "metal" });
  } };
  D["pettersson-d240x"] = { size: [60, 119, 25], view: { yaw: 24, pitch: 13 }, build(d) {
    backOf(d, 12.5, 46, 4, 40, 0);
    d.add(slab(rect(58, 119, 3, 0, 59.5), 11, 1.5).at(0, 0, -7), BLACK);
    d.add(slab(rect(58, 119, 3, 0, 59.5), 13.6, { f: [2.5, 2], b: 0 }).at(0, 0, 5.4), "#42454b");
    // The middle is a little wider, with ribbed grips.
    d.add(slab(rect(60, 56, 1.5, 0, 58), 20, 1.5), BLACK);
    for (const s of [-1, 1]) for (let i = 0; i < 9; i++) d.add(box(2, 2.2, 17, 0.5, 0.4).at(s * 29.6, 35 + i * 3.4, 0), "#2d3035");
    const z = 12.26;
    display(d, 48, 17, 0, 101, z, "none", { back: "#b9c79c", frame: 1.6 });
    d.ink(text("88.8", 11).at(5, 101, z + 0.08), "#20261a", "screen");
    d.ink(sheet(rect(49, 52, 1, 0, 59)).at(0, 0, z), "#232529");
    d.add(ball(1.9).at(0, 86.8, z), RED);
    d.add(knob(2.4, 1.2, 0.3).at(0, 80, z), PALE, { mat: "metal" });
    for (const y of [74.5, 69.5]) { d.ink(sheet(rect(7, 3, 0.3, 0, y)).at(0, 0, z + 0.06), "#0d0e10"); d.add(box(3.2, 3.2, 2.6, 0.4).at(-1.8, y, z + 1), "#e8b53a"); }
    d.ink(sheet(rect(3, 7, 0.3, -17, 55)).at(0, 0, z + 0.06), "#0d0e10"); d.add(box(3.2, 3.2, 2.6, 0.4).at(-17, 53.4, z + 1), "#e8b53a");
    d.add(ball(1.6).at(-17, 43, z), RED);
    for (const [x, y] of [[-3, 63], [3, 63], [-9, 57], [-3, 57], [3, 57], [9, 57], [-9, 51], [-3, 51], [3, 51], [9, 51], [-3, 45], [3, 45]]) d.ink(sheet(circle(0.85, x, y)).at(0, 0, z + 0.06), "#0b0c0d"), d.ink(sheet(circle(1.1, x, y)).at(0, 0, z + 0.03), "#4a4e54");
    d.label("Pettersson", 3.4, 0, 37.6, z + 0.06, WHITE);
    d.ink(sheet(rect(54, 0.5, 0, 0, 29)).at(0, 0, z), "#1a1b1e");
    onTop(d, 119, () => { d.add(lathe([[5, 0], [5, 1.4], [3.4, 1.4], [3.2, 0.6]], 28).rx(90).at(10, 0, 0), DEEP); });
    for (const s of [-1, 1]) d.add(gripKnob(7.5, 5, 26).ry(s * 90).at(s * 27, 73, -1), DEEP);
    onRight(d, 31, () => { for (const y of [58, 46]) { d.add(knob(2.8, 0.8, 0.2).at(0, y, 0), STEEL, { mat: "metal" }); hole(d, 1.7, 0, y, 0.86); } });
  } };

  // The interface box with the condenser microphone plugged into its front,
  // which faces the viewer.
  D["avisoft-usg-116h"] = { size: [65, 32, 160], view: { yaw: 40, pitch: 24 }, build(d) {
    const ORANGE = "#e9992a";
    d.add(slab(rect(60, 28, 1.5, 0, 16), 150, 0.6), SILVER);
    for (const s of [-1, 1]) {
      d.add(slab(rect(65, 32, 6, 0, 16), 13, 1.4, { holes: [rect(54, 23, 2, 0, 16)] }).at(0, 0, s * 73.5), "#454b57");
      for (const x of [-1, 1]) for (const y of [-1, 1]) d.in((m) => m.at(x * 0.3, 16 + y * 0.3, s * 73.5), () => {
        const o = poly([[32.5, 5], [32.5, 16, 6], [19, 16], [19, 11.4], [27, 11.4, 2], [27, 5]]).map((p) => [p[0] * x, p[1] * y]);
        d.add(slab(o, 14, 1.2), ORANGE);
      });
    }
    d.add(slab(rect(54, 23, 1.5, 0, 16), 1, 0.2).at(0, 0, 76), "#d7dadd");
    const z = 76.56;
    for (const x of [8, 17]) { d.add(knob(3.5, 2, 0.4, 6).at(x, 16, z), PALE, { mat: "metal" }); hole(d, 1.9, x, 16, z + 2.06); }
    for (const x of [-23.5, 24]) d.add(knob(2.2, 0.7, 0.3).at(x, 16, z), PALE, { mat: "metal" });
    d.label("MICROPHONE", 1.6, -14, 25, z, DEEP); d.label("TRIGGER", 1.6, 8, 25, z, DEEP); d.label("DIN", 1.6, 17, 25, z, DEEP);
    onTop(d, 30.06, () => {
      d.add(knob(9, 1.4, 0.5).at(-12, -48, 0), GREY); d.add(knob(7.4, 3, 0.8).at(-12, -48, 0), STEEL, { mat: "metal" });
      for (let i = 0; i < 5; i++) d.add(box(4, 3, 3, 0.4).at(18, -56 + i * 3.8, 1), DEEP), d.ink(sheet(circle(0.9, 18, -56 + i * 3.8)).at(0, 0, 2.56), i === 4 ? RED : i > 2 ? GOLD : "#4fb84a");
      d.in((m) => m.rz(-90).at(18, 14, 0), () => { d.label("UltraSoundGate 116Hme", 4.6, 0, 0, 0.05, "#a8323a"); });
      d.in((m) => m.rz(-90).at(-12, 20, 0), () => d.ink(bat(11, 0, 0), DEEP));
    });
    // CM16/CMPA: XLR plug, body, and the wide head with its honeycomb guard.
    d.in((m) => m.rx(90).at(-13, 15, z), () => {
      d.add(lathe([[11, 0], [11, 7], [9.6, 8], [9.6, 20], [10.4, 21], [10.4, 27], [9, 28]], 36), DEEP);
      d.add(lathe([[9, 28], [9, 48], [8.4, 48.4], [8.4, 50], [9, 50.4], [9, 70]], 36), STEEL, { mat: "metal" });
      d.add(lathe([[10, 70], [17.4, 71], [18, 71.6], [18, 75.6], [17, 76], [17, 77], [18, 77.4], [18, 81.4], [17.4, 82]], 48), STEEL, { mat: "metal" });
    });
    d.in((m) => m.at(-13, 15, z + 82.05), () => {
      d.ink(sheet(circle(12.6, 0, 0, 40)), "#4b4f55");
      for (const [x, y] of [[0, 0], [7, 0], [-7, 0], [3.5, 6.06], [-3.5, 6.06], [3.5, -6.06], [-3.5, -6.06]]) d.ink(sheet(circle(3.45, x, y, 6).map(([a, b]) => [x - (b - y), y + (a - x)])).at(0, 0, 0.06), "#a5a9ae");
      for (let i = 0; i < 6; i++) d.add(knob(1.8, 1.6, 0.5, 14).at(15.2 * Math.cos((i * Math.PI) / 3 + 0.5), 15.2 * Math.sin((i * Math.PI) / 3 + 0.5), 0), GOLD, { mat: "metal" });
    });
  } };

  // For Elekon's mark: three slanted stripes.
  function stripes(d, x, y, z, s, colour) {
    for (let i = 0; i < 3; i++) d.ink(sheet([[-0.3, -0.36], [-0.12, -0.36], [0.28, 0.3], [0.1, 0.3]].map(([a, b]) => [x + (a + (i - 1) * 0.27) * s, y + b * s])).at(0, 0, z), colour);
  }
  D["batlogger-m"] = { size: [80, 155, 38], view: { yaw: 24, pitch: 14 }, build(d) {
    backOf(d, 19, 40, 0, 0, 100);
    const side = [[40, 0, 5], [39.5, 30, 60], [35, 78, 70], [40, 124, 60], [38, 155, 8]];
    d.add(slab(mirrored([...side].reverse()), 34, { f: [4, 3], b: [5, 5] }).at(0, 0, -2), "#565b62");
    d.add(slab(mirrored([[30.5, 153, 5], [32.5, 124, 60], [28, 78, 70], [31.5, 30, 60], [32, 3, 4]]), 4, 1.2).at(0, 0, 16), "#2f3237");
    const z = 18.06;
    stripes(d, -8, 137, z, 20, PRINT);
    display(d, 52, 15, 0, 115.5, z, "text", { back: "#0c0e16", ink: "#6d8dff", frame: 1.2 });
    d.label("BATLOGGER", 3.6, 0, 100, z, WHITE, { wide: 1.15 });
    for (const [x, s] of [[-17, "<<"], [0, "MENU"], [17, ">>"]]) { d.add(slab(rect(14, 13, 1), 1.6, 0.4).at(x, 81, z + 0.6), WHITE); d.label(s, 2.4, x, 81, z + 1.46, DEEP); }
    d.ink(sheet([[-17, 71], [17, 71], [17, 73], [16.5, 73], [16.5, 71.5], [-16.5, 71.5], [-16.5, 73], [-17, 73]]).at(0, 0, z), PRINT);
    speaker(d, -17, 26, z, 3, 3, 4, 1.1);
    // Microphone on its stem.
    d.in((m) => m.at(12, 153, -2), () => {
      d.add(lathe([[7, 0], [7, 2], [4.4, 3], [4.4, 9]], 24), DEEP);
      d.add(lathe([[4.8, 9], [5, 9.4], [5, 25], [4.4, 25.6]], 24), BLACK);
      for (const y of [13, 15]) d.ink(lathe([[5.05, y], [5.05, y + 1]], 24), PALE);
      onTop(d, 25.66, () => d.ink(sheet(circle(3.6, 0, 0)), PALE, "mesh"));
    });
  } };
  D["batlogger-m2"] = { size: [70, 220, 46], view: { yaw: 24, pitch: 12 }, build(d) {
    backOf(d, 13, 40, 0, 0, 150);
    const o = mirrored([[33.5, 220, 9], [34, 116, 14], [21.5, 84, 26], [20.5, 40, 60], [22, 2, 9]]);
    d.add(slab(o, 26, { f: [3, 2.5], b: [5, 5] }), "#4d5157");
    // The microphone module on the back of the head.
    d.add(slab(rect(52, 34, 5, 0, 199), 18, 2).at(0, 0, -21), BLACK);
    d.add(slab(mirrored([[30, 217, 7], [30, 119, 5]]), 1.6, 0.6).at(0, 0, 13), "#34373c");
    const z = 13.86;
    stripes(d, 2, 206, z, 13, PRINT);
    display(d, 45, 59, 0, 163, z, "spectrogram", { back: "#0f1116", frame: 1 });
    d.label("BATLOGGER", 3.6, 0, 125.5, z, WHITE, { wide: 1.1 });
    for (const x of [-15.5, 15.5]) d.add(slab(rect(12, 6.4, 3.1), 2, 0.7).at(x, 109, 13.6), WHITE);
    d.add(knob(3.2, 1.2, 0.5).at(0, 109, 13), WHITE);
    for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(0, 87, 13.4), () => d.add(slab(sector(6.4, 12.4, -37, 37), 2.2, 0.5), WHITE));
    d.add(knob(4.6, 1.4, 0.5).at(0, 87, 13), WHITE);
    for (const s of [-1, 1]) for (let i = 0; i < 9; i++) d.add(box(2, 3, 14, 0.5, 0.4).at(s * (20.6 + Math.abs(i - 4) * 0.1), 18 + i * 5.4, -1), DEEP);
    d.add(box(3, 34, 9, 1, 0.8).at(34, 172, -2), DEEP); for (const y of [189, 160, 148]) d.add(box(2.4, 10, 5, 1, 0.8).at(-34, y, 0), DEEP);
  } };

  D["em3"] = { view: { yaw: 24, pitch: 13 }, build(d) {
    backOf(d, 15.5, 74, 14, 74, 110);
    d.add(slab(rect(98, 158, 5, 0, 79), 31, 2.5), "#4f5358");
    d.add(slab(rect(90, 150, 3, 0, 79), 1.6, 0.5).at(0, 0, 15.6), "#26282c");
    const z = 16.46;
    d.label("Echo Meter", 4, -23, 148, z, "#e2683a"); d.label("EM3+", 4, 32, 148, z, "#e2683a");
    display(d, 66, 42, 0, 119, z, "none", { back: "#c4ccc0", frame: 2.5 });
    for (let i = 0; i < 6; i++) d.ink(sheet(poly([[-27 + i * 10, 134 - (i % 2) * 4], [-26 + i * 10, 134 - (i % 2) * 4], [-24 + i * 10, 112], [-20 + i * 10, 106], [-21 + i * 10, 105.5], [-26 + i * 10, 112]])).at(0, 0, z + 0.08), "#3a4238", "screen");
    for (const [x, c] of [[-31, GREY], [-15, RED], [0, PALE], [15, GREY], [32, GREY]]) d.add(knob(4.4, 1.6, 0.5).at(x, 88, z - 0.2), c);
    for (const x of [-32, -18, -4, 10]) d.add(knob(3.6, 1.4, 0.5).at(x, 75, z - 0.2), GREY);
    const arrows = (x, y, r) => { for (let k = 0; k < 4; k++) d.in((m) => m.rz(k * 90).at(x, y, z + 0.4), () => d.add(slab(poly([[r * 0.45, -r * 0.18], [r * 0.62, -r * 0.18], [r * 0.62, -r * 0.42], [r, 0], [r * 0.62, r * 0.42], [r * 0.62, r * 0.18], [r * 0.45, r * 0.18]], 0.6), 1.6, 0.4), GREY)); d.add(knob(r * 0.34, 1.6, 0.4).at(x, y, z - 0.2), GREY); };
    arrows(-20, 43, 20); 
    for (const y of [58, 28]) d.add(slab(poly([[7, y > 43 ? 52 : 34], [23, y > 43 ? 52 : 34], [15, y > 43 ? 62 : 24]], 1.5), 1.6, 0.4).at(0, 0, z + 0.4), GREY);
    d.add(knob(6.6, 1.6, 0.4).at(15, 43, z - 0.2), GREY);
    for (const [i, y] of [62, 49, 36, 23].entries()) { d.add(knob(4.4, 1.6, 0.4).at(36, y, z - 0.2), GREY); d.label("abcd"[i], 3.6, 36, y, z + 1.46, WHITE); }
    for (const x of [8, 22]) d.add(knob(4.2, 1.6, 0.4).at(x, 11, z - 0.2), "#e2683a");
    d.label("wildlife", 4.6, -22, 12, z, WHITE);
    // Wrist cord.
    d.add(tube([[-8, 2, -12], [-14, -12, -8, 10], [-52, -18, 4, 10], [-60, -26, 10, 8], [-30, -32, 14, 14], [6, -20, 4, 14], [2, 2, -12]], 1.5), "#c8322b");
  } };

  D["anabat-walkabout"] = { size: [100, 180, 28], view: { yaw: 24, pitch: 13 }, build(d) {
    backOf(d, 13, 70, 0, 0, 90);
    const YELLOW = "#f0b92e";
    d.add(slab(mirrored([[49, 160, 4], [50, 140, 8], [46.5, 126, 14], [47.5, 60, 60], [50, 30, 30], [48, 0, 16]]), 26, { f: [5, 4], b: [5, 5] }), YELLOW);
    d.add(slab(mirrored([[0, 180, 90], [34, 176, 60], [49.5, 167, 5], [49, 158, 1]]), 27, 3), "#50565e");
    const z = 13.06;
    d.ink(sheet([[-42, 151], [-39, 149.5], [-36, 151], [-39, 145]]).at(0, 0, z), "#50565e");
    d.label("ANABAT", 3.6, -31, 149.6, z, "#50565e", { align: -1 }); d.label("WALKABOUT", 2, -31, 145.6, z, "#50565e", { align: -1 });
    d.add(slab(circle(3.2).map(([x, y]) => [x, y * (y < 0 ? 1.7 : 1)]), 1.6, 0.6).at(-1, 150, z), PALE);
    d.ink(sheet(circle(2, 13, 153)).at(0, 0, z), "#6b5a2a");
    for (const y of [150, 153, 156]) d.ink(sheet(rect(5, 1.1, 0.4, 43, y)).at(0, 0, z), "#6b3a1e");
    d.add(slab(rect(74, 122, 5, 0, 74), 1.6, 0.8).at(0, 0, 13), "#ffcf4a");
    d.add(slab(rect(66, 111, 1, 0, 74), 0.8, 0.2).at(0, 0, 13.8), "#121317");
    const s = 14.26, put = (o, c) => d.ink(sheet(o).at(0, 0, s), c, "screen");
    put(rect(66, 5, 0, 0, 127), "#1f6f9c");
    put(rect(58, 0.7, 0, 3, 119), "#a88a2c");
    for (let i = 0; i < 6; i++) { put(rect(56, 0.35, 0, 4, 58 + i * 10), "#2c3440"); put(rect(3, 1.2, 0, -28, 58 + i * 10), "#8d949c"); }
    for (const [x, y] of [[-10, 57], [2, 60], [12, 56], [22, 58]]) { put([[x, y], [x + 1.4, y], [x - 1.8, y + 12], [x - 2.8, y + 12]], "#5f6cff"); put(rect(6, 1.6, 0.6, x + 2, y), "#ff9b38"); }
    put(rect(66, 9, 0, 0, 33), "#2a2d33"); for (let i = 0; i < 6; i++) put(rect(7, 6, 0.8, -26 + i * 10.4, 33), i === 0 ? GOLD : "#5b6067");
    d.ink(sheet(circle(1, 0, 7)).at(0, 0, z), "#6b3a1e");
    d.add(box(3, 34, 12, 1.4, 1).at(49, 122, -2), "#50565e");
  } };

  D["anabat-swift"] = { size: [119, 182, 43], view: { yaw: 28, pitch: 14 }, build(d) {
    // Upright, latches on the right, as it hangs on a tree. Camouflage print.
    const o = rect(104, 164, 14, -6, 82);
    d.add(slab(o, 20, { f: 0, b: 6 }).at(0, 0, -11.5), "#7d7336");
    d.add(slab(o, 22, { f: 7, b: 0 }).at(0, 0, 10.5), "#8f8340");
    const blot = (n, seed, w, h, x0, y0, z) => {
      let s = seed; const rnd = () => (s = (s * 16807) % 2147483647) / 2147483647;
      for (let i = 0; i < n; i++) {
        const x = x0 + (rnd() - 0.5) * w, y = y0 + (rnd() - 0.5) * h, r = 4 + rnd() * 7, a = rnd() * 180, k = 7;
        const pts = Array.from({ length: k }, (_, j) => { const t = (j / k) * 2 * Math.PI, q = r * (0.5 + 0.7 * rnd()); return [q * 1.5 * Math.cos(t), q * 0.75 * Math.sin(t)]; });
        d.ink(sheet(poly(pts, 1)).rz(a).at(x, y, z + i * 0.004), ["#4a4320", "#2e2b18", "#b5a55a", "#5f6b2f", "#3a3519"][i % 5]);
      }
    };
    blot(46, 77, 76, 136, -6, 82, 21.55);
    onLeft(d, -58.05, () => blot(14, 9, 22, 130, 2, 82, 0));
    // A raised panel, the hinge side and the latches.
    d.add(slab(poly([[-46, 10, 4], [16, 10, 4], [16, 72, 4], [2, 72, 3], [2, 84, 3], [-46, 84, 4]]), 1.4, 0.6).at(0, 0, 21.4), "#867a3b");
    blot(16, 31, 46, 58, -16, 42, 22.16);
    d.in((m) => m.rz(90).at(6, 40, 0), () => d.label("ANABAT", 6, 0, 0, 22.3, "#2a2716"));
    for (const y of [124, 46]) { d.add(box(12, 34, 26, 4, 2).at(50, y, 2), "#8a7e3d"); d.add(box(5, 26, 30, 2, 1.4).at(56.5, y, 3), "#6f6632"); }
    d.add(tube([[-36, 160, -8], [-36, 178, -8, 7], [20, 178, -8, 7], [20, 160, -8]], 4), "#7d7336");
    // Sockets, and the microphone in one of them.
    for (const [x, y] of [[4, 130], [16, 122], [-28, 134]]) { d.add(knob(4.6, 1.6, 0.5).at(x, y, 21.4), DEEP); }
    d.in((m) => m.at(-14, 120, 21), () => {
      d.add(lathe([[8, 0], [8, 4], [6.4, 5], [6.4, 16], [7, 17]], 28).rx(90), BLACK);
      d.add(lathe([[7, 17], [15, 25], [15, 29], [13.4, 29], [5, 20]], 40).rx(90), DEEP);
    });
    // Magnet on its cord.
    d.add(tube([[-38, 172, -8], [-66, 168, -4, 14], [-70, 120, 4, 30], [-68, 104, 4]], 1.8), DEEP);
    d.add(cyl(5, 18, 2).at(-68, 95, 4), DEEP);
  } };

  // ---- Bare circuit boards ----

  D["audiomoth"] = { size: [58, 48, 15], view: { yaw: 28, pitch: 26 }, build(d) {
    const GREEN = "#1f7a55", INK = "#eef3ee";
    // The battery box behind the board, with the cells' end contacts showing.
    d.add(slab(rect(57, 46, 1.5, 0, 23.6), 9, 0.8).at(0, 0, 0.6), "#2b2d31");
    d.in((m) => m.rz(90).at(0, 23.6, 0), () => cells(d, 3, 6.9, 49, 14.6, 0, -0.8));
    for (const x of [-27.2, 27.2]) d.add(box(2.6, 45, 8, 0.6).at(x, 23.6, -3.4), "#2b2d31");
    onLeft(d, -28.55, () => { for (const y of [8.5, 23.5, 38.5]) { d.ink(sheet(circle(5.4, -1.2, y)), "#141518"); d.ink(sheet(circle(2.2, -1.2, y)).at(0, 0, 0.05), PALE); } });
    d.add(slab(poly([[-29, 0, 0.8], [-8.5, 0], [-8.5, 1.4, 0.4], [7, 1.4, 0.4], [7, 0], [29, 0, 0.8], [29, 48, 0.8], [-29, 48, 0.8]]), 1.6, 0).at(0, 0, 6.6), GREEN);
    d.add(box(10, 3, 3, 0.4).at(-0.6, 0.6, 5), SILVER, { mat: "metal" });
    const z = 7.46, cx = -24.2, cy = 41;
    for (const [a, b] of [[5.6, 11.2], [21, 27.4], [34.4, 40.4]]) d.ink(sheet(sector(a, b, -90, 0, cx, cy)).at(0, 0, z), INK);
    for (let i = 0; i < 6; i++) d.ink(sheet(rect(1.6, 4.4, 0.2, 15.5 + i * 2.5, 45.3)).at(0, 0, z), GOLD);
    for (let i = 0; i < 6; i++) d.ink(sheet(rect(4.4, 1.6, 0.2, -26.3, 1.8 + i * 2.5)).at(0, 0, z), GOLD);
    d.label("AudioMoth", 2.7, 16, 12.2, z, INK); d.label("1.2.0", 1.4, 10, 15.4, z, INK);
    d.ink(sheet(rect(14.6, 9, 2.4, 14.6, 5.8)).at(0, 0, z), INK);
    for (const [t, x, y] of [["CUSTOM", 0.2, 9.8], ["USB/OFF", 2.2, 7], ["DEFAULT", 4.4, 4.2]]) d.in((m) => m.rz(32).at(x, y, 0), () => d.label(t, 1.2, 0, 0, z, INK));
    for (const [x, y] of [[26.6, 39], [26.6, 27]]) d.ink(sheet(circle(1.5, x, y)).at(0, 0, z), PALE);
    for (const [x, y] of [[18, 22], [24, 22], [18, 17], [24, 17]]) d.ink(sheet(rect(1.8, 1.8, 0, x, y)).at(0, 0, z), INK);
    d.ink(sheet(rect(4, 4.4, 0.6, -23.6, 44.8)).at(0, 0, z), INK);
    hole(d, 0.7, 26.4, 3, z);
  } };

  // A holder for n upright cells, open at the back, with sprung contacts along its top.
  function cellHolder(d, w, h, deep, n, z) {
    d.add(slab(rect(w, h, 1.4, 0, h / 2), deep * 0.6, 0.8).at(0, 0, z + deep * 0.2), "#26282c");
    for (const y of [2, h - 2]) d.add(box(w, 4, deep, 1).at(0, y, z), "#26282c");
    cells(d, n, (w / n) * 0.46, h - 9, w / n, h / 2, z - deep * 0.06);
    onTop(d, h + 0.06, () => { for (let i = 0; i < n; i++) { const x = (i - (n - 1) / 2) * (w / n); d.ink(sheet(rect((w / n) * 0.62, deep * 0.6, 1.4, x, -z)), "#101113"); d.ink(sheet(circle(deep * 0.2, x, -z)).at(0, 0, 0.05), GOLD); } });
  }
  // For the bat printed on Omenie's boards: two wings, one of them raised.
  const boardBat = (d, x, y, z, s, colour) => d.ink(sheet([[0.02, -0.02], [0.2, 0.42], [0.62, 1.28], [0.7, 0.8], [0.74, 0.42], [0.46, 0.06], [0.14, -0.28], [-0.14, -0.28], [-0.46, 0], [-1.02, 0.68], [-0.5, 0.36]].map(([a, b]) => [x + a * s, y + b * s])).at(0, 0, z), colour);
  const qr = (d, x, y, z, s) => {
    d.ink(sheet(rect(s, s, 0, x, y)).at(0, 0, z), WHITE);
    for (let i = 0; i < 7; i++) for (let j = 0; j < 7; j++) if ((i * 5 + j * 3 + i * j) % 3 === 0 || ((i < 2 || i > 4) && (j < 2 && i < 2 || j > 4))) d.ink(sheet(rect(s * 0.12, s * 0.12, 0, x + (i - 3) * s * 0.13, y + (j - 3) * s * 0.13)).at(0, 0, z + 0.03), "#17181b");
  };
  D["pippyg"] = { size: [50, 60, 24], view: { yaw: -26, pitch: 16 }, build(d) {
    cellHolder(d, 48, 58, 15, 3, -4.5);
    d.add(slab(rect(50, 60, 1.2, 0, 30), 1.6, 0).at(0, 0, 11.2), "#2a2c30");
    for (const [x, y] of [[-20, 6], [20, 6], [-20, 54], [20, 54]]) d.add(cyl(1.8, 7.5, 0).rx(90).at(x, y, 6.7), PALE, { mat: "metal" });
    const z = 12.06;
    boardBat(d, 5, 13, z, 21, "#8d9298");
    d.ink(sheet(circle(2.6, -18, 53)).at(0, 0, z), PALE); hole(d, 1.1, -18, 53, z + 0.05);
    qr(d, 18.5, 53, z, 9.5);
    d.label("APODEMUS", 2.6, -9, 46.6, z, WHITE); d.label("pippyg", 6, 9, 40.6, z + 0.1, WHITE); d.label("passive bat detector", 1.7, -9, 35, z + 0.1, WHITE);
    d.ink(sheet(poly([[-21, 4, 0.8], [-10, 4, 0.8], [-10, 15], [-12.5, 18], [-21, 18, 0.8]])).at(0, 0, z + 0.03), WHITE); for (let k = 0; k < 4; k++) d.ink(sheet(rect(1.3, 3.4, 0.2, -19 + k * 2, 15)).at(0, 0, z + 0.07), DEEP);
    for (const [x, y] of [[22, 30], [22, 24]]) d.label(y > 25 ? "ON" : "OFF", 1.5, x, y, z, WHITE);
    d.add(box(8, 4, 3, 0.5).at(0, 58.6, 8.6), STEEL, { mat: "metal" });
  } };
  D["pipistrelle"] = { view: { yaw: -26, pitch: 16 }, build(d) {
    cellHolder(d, 46, 56, 12, 3, -4);
    d.add(slab(rect(50, 62, 2, 0, 31), 1.6, 0).at(0, 0, 9.4), "#b3282b");
    for (const [x, y] of [[-21, 26], [21, 26], [-21, 55]]) d.add(cyl(1.8, 7, 0).rx(90).at(x, y, 5.4), PALE, { mat: "metal" });
    const z = 10.26;
    boardBat(d, -3, 20, z, 19, "#e0a9a6");
    d.label("pipistrelle", 4.2, -3, 49, z + 0.06, WHITE); d.label("scanning bat detector", 1.6, -1, 44.6, z + 0.06, WHITE);
    for (let i = 0; i < 10; i++) { d.ink(sheet(rect(3.2, 2, 0.2, 19.5, 24 + i * 2.7)).at(0, 0, z + 0.05), i < 3 ? "#ff5f4a" : WHITE); d.label(String((i + 1) * 10), 1.2, 15, 24 + i * 2.7, z + 0.05, WHITE); }
    for (const x of [-15, 15]) d.ink(sheet(circle(5.4, x, 8.5, 30), [circle(4.3, x, 8.5, 30)]).at(0, 0, z + 0.05), WHITE);
    qr(d, -18.5, 21, z + 0.05, 7.5);
    d.ink(sheet(circle(2.4, -20.5, 54)).at(0, 0, z), PALE); hole(d, 1, -20.5, 54, z + 0.05);
    d.add(box(7, 13, 5.4, 0.6).at(15.5, 57, 5.6), DEEP); d.add(cyl(2.9, 3, 0.3).at(15.5, 64.4, 5.6), DEEP);
  } };

  // ---- Boxes left outdoors ----

  const OLIVE = "#606a48", OLIVE_DARK = "#4a5238";
  // The fittings of the Song Meter Mini 2 and Micro 2 cases, measured in the
  // maker's 3D models. They hang from the lid's join with the case, at z.
  // Hinge knuckles along x, by turns part of the lid and of the case.
  function hinge(d, x0, n, step, top, y, z) {
    d.add(cyl(1.7, n * step - 1, 0).rz(90).at(x0 + (n * step) / 2, y, z), PALE, { mat: "metal" });
    for (let i = 0; i < n; i++) {
      const lid = i % 2 === 0, arm = poly([[-4.1, y, 4], [-4.1, y - 4.2, 4.1], [4.1, y - 4.2, 4.1], [4.1, y, 1], [lid ? 5.5 : 3, top], [lid ? -1 : -6, top]]);
      // Drawn from the side, then turned to face along x.
      d.add(slab(arm, step * 0.74, 0.3).ry(-90).at(x0 + (i + 0.5) * step + (lid ? -0.6 : 0.6), 0, z), OLIVE_DARK);
    }
  }
  // A latch's thumb plate, standing up behind the join.
  function lever(d, x0, x1, y0, y1, z, ribs) {
    d.add(slab(poly([[x0, y0], [x1, y0], [x1, y1, 6], [x0, y1, 6]]), 3, 0.6).at(0, 0, z), OLIVE);
    for (let i = 0; i < ribs; i++) d.ink(sheet(rect((x1 - x0) * 0.5, 0.9, 0.4, (x0 + x1) / 2, y1 - 2.8 - i * 2.4)).at(0, 0, z + 1.56), OLIVE_DARK);
  }
  // A loop for a strap at the back of the case: two uprights and a bar.
  function strapLoop(d, x, w, y0, y1, z) {
    for (const s of [-1, 1]) d.add(slab(poly([[-7, y0], [7, y0], [7, y1, 6.8], [-7, y1, 6.8]]), w * 0.32, 0.4, { holes: [poly([[-4.8, y0 + 1.6, 1], [4.8, y0 + 1.6, 1], [4.8, y1 - 2.4, 4.6], [-4.8, y1 - 2.4, 4.6]])] }).ry(90).at(x + s * w * 0.34, 0, z), OLIVE_DARK);
    d.add(box(w, 2.4, 4, 0.8, 0.5).at(x, y1 - 1.2, z), OLIVE_DARK);
  }
  // The blocks and bar in front of the levers that pull the lid shut.
  function clasp(d, bar, block, y, z) {
    d.add(slab(poly([[-bar, y], [bar, y], [bar, y + 8, 2], [bar * 0.55, y + 8.6, 1], [bar * 0.5, y + 7, 1], [-bar * 0.5, y + 7, 1], [-bar * 0.55, y + 8.6, 1], [-bar, y + 8, 2]]), 6, 1.2).at(0, 0, z), OLIVE);
    d.ink(sheet(rect(bar * 0.6, 3.4, 0.4, 0, y + 3.8)).at(0, 0, z + 3.06), "#2b301f");
    for (const s of [-1, 1]) {
      d.add(box(block, 9.4, 8, 1, 0.6).at(s * (bar + block / 2), y + 3, z), OLIVE);
      for (const x of [-0.24, 0.24]) d.ink(sheet(rect(block * 0.24, 3.4, 0.4, s * (bar + block / 2) + x * block, y + 4)).at(0, 0, z + 4.06), "#2b301f");
    }
  }
  // A tab at the case's back, for a screw or a strap.
  const tab = (d, w, y0, y1, z, hole) => d.add(slab(poly([[-w / 2, y0, y0 < hole ? 4 : 0], [w / 2, y0, y0 < hole ? 4 : 0], [w / 2, y1, 4], [-w / 2, y1, 4]]), 2.6, 0.5, { holes: [rect(w * 0.66, 5, 2.4, 0, hole)] }).at(0, 0, z), OLIVE);

  D["sm-mini-bat-2"] = { size: [142, 120, 40], view: { yaw: 26, pitch: 9 }, build(d) {
    d.add(slab(rect(135, 88, 8, 0, 57), 28, { f: 0.8, b: 2 }).at(0, 0, -6), OLIVE);
    d.add(slab(rect(130, 84, 6, 0, 57), 12.4, { f: 2.4, b: 0 }).at(0, 0, 13.8), OLIVE);
    wildlifeLabel(d, 49, 20, -32, 30.5, 20.06);
    for (const s of [-1, 1]) strapLoop(d, s * 52.2, 15.5, 100, 115.5, -12);
    lever(d, -43.5, -6, 99, 119.6, -1, 3); lever(d, 5.5, 43, 99, 119.6, -1, 3);
    clasp(d, 19, 12.4, 101, 7);
    tab(d, 16, 98, 116.5, -18.6, 111);
    hinge(d, -60, 7, 7.25, 15, 7.5, 3); hinge(d, 8.5, 7, 7.25, 15, 7.5, 3);
    d.add(slab(poly([[-8, 0, 4], [8, 0, 4], [8, 14], [-8, 14]]), 2.6, 0.5, { holes: [rect(10.6, 5, 2.4, 0, 6)] }).at(0, 0, -18.6), OLIVE);
    // The plug in the second microphone's port, and the ultrasonic microphone in the left end.
    onRight(d, 67.5, () => { d.add(cyl(8, 1.6, 0.2, 24).rx(90).at(8.5, 85, 0.8), OLIVE_DARK); d.add(slab(circle(9.2, 0, 0, 6), 5, 0.6).at(8.5, 85, 3.8), OLIVE_DARK); });
    onLeft(d, -67.56, () => { d.ink(sheet(rect(21.5, 24, 1.5, -8, 57)), "#6b4a3c"); d.ink(sheet(circle(4, -8, 57)).at(0, 0, 0.05), PALE, "mesh"); for (const y of [49, 65]) d.ink(text("ULTRASONIC", 1.8).at(-8, y, 0.05), WHITE); });
  } };
  D["sm-micro-2"] = { size: [71, 102, 35], view: { yaw: 26, pitch: 9 }, build(d) {
    d.add(slab(rect(71, 78, 5, 0, 48.8), 23, { f: 0, b: 1.6 }).at(0, 0, -5.8), OLIVE);
    d.add(slab(rect(71, 78, 5, 0, 48.8), 5, { f: 0.8, b: 0.3 }).at(0, 0, 8.4), OLIVE);
    // The lid, cut away at one corner around the microphone.
    d.add(slab(poly([[-33.5, 24.2, 3], [-23.6, 24.2, 3], [-23.6, 11.5, 2.6], [33.5, 11.5, 4], [33.5, 86, 4], [-33.5, 86, 4]]), 6.4, { f: 2, b: 0 }).at(0, 0, 14.1), OLIVE);
    d.add(slab(rect(12, 14, [0, 0, 0, 3], -27.4, 18.6), 2, { f: 0.3, b: 0 }).at(0, 0, 11.8), OLIVE_DARK);
    for (const [x, y] of [[-26.4, 20.8], [-27.3, 19.2], [-25.5, 19.2]]) hole(d, 0.55, x, y, 12.86);
    d.label("MIC", 2, -29, 15.2, 12.86, PRINT);
    wildlifeLabel(d, 51, 20.4, 0, 68, 17.36);
    for (const s of [-1, 1]) strapLoop(d, s * 30.3, 9.6, 87, 102, -8.6);
    lever(d, -24.6, -4.4, 86, 101.8, 2, 2); lever(d, 4.4, 24.6, 86, 101.8, 2, 2);
    clasp(d, 12.6, 12.4, 88, 8);
    tab(d, 14, 86, 101.8, -16, 97);
    hinge(d, -25.4, 7, 7.25, 12, 4.2, 6);
  } };
  D["sm-mini-bat"] = { size: [134.6, 124.4, 35.5], view: { yaw: 26, pitch: 9 }, build(d) {
    const [GREEN, GREEN_DARK] = ["#667a45", "#4c5c34"]; // brighter than the later models
    const o = rect(134.6, 100, 7, 0, 61);
    d.add(slab(o, 23, { f: 0, b: 3 }).at(0, 0, -6.2), GREEN_DARK);
    d.add(slab(rect(132, 98, 6, 0, 61), 12.4, { f: 3, b: 0.6 }).at(0, 0, 11.4), GREEN);
    // The brown label with the maker's swift.
    d.ink(sheet(rect(38, 19, 1, -18, 27)).at(0, 0, 17.66), "#5a3d2e"); d.label("wildlife", 4.4, -23, 27.5, 17.72, WHITE);
    d.ink(sheet([[-7, 33], [-9, 28], [-3, 22], [-5.5, 27.5], [1, 31], [-5.6, 30]]).at(0, 0, 17.72), WHITE);
    // A bail loop on top and a slotted bracket below.
    d.add(tube([[-50, 109, -6], [-50, 121.6, -6, 6], [50, 121.6, -6, 6], [50, 109, -6]], 2.8), GREEN_DARK);
    for (const s of [-1, 1]) d.add(box(12, 6, 10, 1.5, 0.8).at(s * 50, 112, -6), GREEN_DARK);
    d.add(slab(poly([[-46, 12], [46, 12], [40, 0, 3], [-40, 0, 3]]), 5, 0.8, { holes: [-28, -10, 10, 28].map((x) => rect(11, 4.6, 1.6, x, 5.5)) }).at(0, 0, -8), GREEN_DARK);
    onRight(d, 67.3, () => d.add(knob(7, 3, 0.8).at(6, 90, 0), GREEN_DARK));
    onLeft(d, -67.36, () => { d.ink(sheet(rect(13, 46, 1, -4, 58)), "#5a3d2e"); d.ink(sheet(circle(3.8, -4, 58)).at(0, 0, 0.05), PALE, "mesh"); });
  } };
  D["sm3bat"] = { size: [200, 324, 65], view: { yaw: -26, pitch: 8 }, build(d) {
    const BODY = "#85796f", SHADE = "#5f564f", PLATE = "#6a5346", z = 28.06;
    // One metal cover over a flat back plate with slots at both ends.
    const slots = (y, s) => [rect(20, 6, 3, -78, y), rect(20, 6, 3, 78, y), rect(4, 12, 2, -13, y), rect(4, 12, 2, 13, y), circle(2.4, 0, y + s * 5), circle(2.4, 0, y - s * 5), circle(2, -22, y), circle(2, 22, y)];
    d.add(slab(rect(192, 324, 6, 0, 162), 4, 0.8, { holes: [...slots(313, 1), ...slots(11, 1)] }).at(0, 0, -30), BODY);
    // Its outline from the side, z against y, stretched along x: the lower cover
    // stands out, and the top edge curves back.
    d.add(slab(poly([[-29, 24], [32, 24, 4], [32, 193, 3], [27, 193], [27, 272, 16], [4, 304, 14], [-29, 304]]), 200, 1).ry(-90), BODY);
    // The control panel above the cover.
    d.add(slab(rect(183, 74, 3, 0, 233), 1.4, 0.4).at(0, 0, 27), PLATE);
    d.ink(sheet(rect(80, 32, 1, -4, 234)).at(0, 0, z - 0.3), "#1b1c18");
    display(d, 72, 25, -4, 234, z - 0.2, "text", { back: "#4f9a45", ink: "#173417" });
    d.label("Song Meter SM3", 4, -62, 260, z - 0.3, "#d2543f"); d.label("BIOACOUSTICS RECORDER", 1.8, -64, 254, z - 0.3, PALE);
    d.ink(sheet(circle(7.4, 60, 238, 30), [circle(6, 60, 238, 30)]).at(0, 0, z - 0.3), WHITE);
    for (let k = 0; k < 4; k++) d.ink(sheet(circle(2.2, 60 + 16 * Math.cos((k * Math.PI) / 2), 238 + 16 * Math.sin((k * Math.PI) / 2), 14)).at(0, 0, z - 0.3), PALE);
    for (const [x, y] of [[-79, 239], [-79, 206], [44, 206], [62, 206]]) d.ink(sheet(circle(2.4, x, y, 14)).at(0, 0, z - 0.3), PALE);
    d.ink(sheet(rect(52, 22, 1, -66, 74)).at(0, 0, 32.06), PLATE); d.label("wildlife", 6, -72, 74, 32.12, WHITE); d.ink(bat(8, -50, 75).at(0, 0, 32.06), "#d2543f");
    // Foam-covered microphones at the top and sockets down both sides.
    for (const s of [-1, 1]) { d.add(cyl(6, 8, 0.4).rz(90).at(s * 103, 284, -6), DEEP); d.add(ball(14, 28).scale(1.05, 1, 1).at(s * 117, 284, -6), "#33363b"); }
    onRight(d, 100, () => {
      for (const y of [259, 231, 198, 182]) d.add(knob(5, 6, 0.8).at(6, y, 0), DEEP);
      for (const y of [139, 116, 90, 66]) { d.add(knob(9.5, 5, 0.8).at(6, y, 0), DEEP); d.add(knob(7, 11, 1).at(6, y, 0), "#33363b"); }
    });
    onLeft(d, -100, () => { d.add(knob(7, 4, 0.8).at(-6, 180, 0), DEEP); for (const y of [126, 72]) d.add(knob(15, 9, 3).at(-6, y, 0), "#33363b"); });
  } };
  D["sm4bat-fs"] = { size: [152, 218, 78], view: { yaw: -28, pitch: 7 }, build(d) {
    const GREEN = "#5b6a3a", SHADE = "#47532e", o = rect(128, 182, 8, -4, 109);
    d.add(slab(o, 40, { f: 0, b: 5 }).at(0, 0, -19), SHADE);
    d.add(slab(rect(126, 180, 8, -4, 109), 3, 0).at(0, 0, 2), DEEP);
    d.add(slab(o, 34, { f: 6, b: 1 }).at(0, 0, 21), GREEN);
    wildlifeLabel(d, 58, 23, -26, 38, 38.06);
    // Mounting flanges with their slots, at both ends of the back half.
    const flange = (y, s) => d.add(slab(poly([[-52, 0], [44, 0], [44, s * 12, 3], [34, s * 20, 6], [-42, s * 20, 6], [-52, s * 12, 3]]), 6, 1, { holes: [circle(3.2, -37, s * 10), rect(5, 11, 2.4, -23, s * 10), circle(2.6, -4, s * 14), circle(2.6, -4, s * 6), rect(5, 11, 2.4, 15, s * 10), circle(3.2, 29, s * 10)] }).at(0, y, -26), GREEN);
    flange(199, 1); flange(19, -1);
    // Hinges on the left, the wide latch on the right, and the lock tab.
    for (const y of [160, 58]) for (let i = 0; i < 5; i++) d.add(box(8, 6.4, 14, 1.5, 1).at(-70, y + (i - 2) * 9, 4), SHADE);
    d.add(slab(rect(21, 66, [2, 9, 9, 2], 69, 124), 26, 4).at(0, 0, 12), GREEN);
    d.add(box(7, 60, 34, 2, 1.2).at(60, 124, 9), SHADE);
    d.add(knob(7, 6, 1).ry(90).at(60, 47, -14), DEEP);
  } };

  // ---- More hand-held recorders ----

  D["sony-pcm-m10"] = { size: [62, 114, 21.8], view: { yaw: -24, pitch: 13 }, build(d) {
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
  D["olympus-ls14"] = { size: [52.5, 138.7, 23.5], view: { yaw: 24, pitch: 13 }, build(d) {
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
  D["olympus-lsp5"] = { size: [39.6, 112.2, 16.1], view: { yaw: 24, pitch: 13 }, build(d) {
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
  D["sony-pcm-a10"] = { size: [39.2, 109.5, 16], view: { yaw: 24, pitch: 13 }, build(d) {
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

  D["tascam-x8"] = { size: [77, 205.6, 40], view: { yaw: 26, pitch: 14 }, build(d) {
    backOf(d, 19, 60, 14, 82, 112);
    d.add(slab(poly([[-34, 0, 7], [34, 0, 7], [38.5, 12, 8], [38.5, 151, 5], [34, 157, 4], [-34, 157, 4], [-38.5, 151, 5], [-38.5, 12, 8]]), 34, { f: 2, b: 3 }).at(0, 0, -2), BLACK);
    d.add(slab(poly([[-34, 47, 2], [34, 47, 2], [35.5, 150, 4], [32, 154, 3], [-32, 154, 3], [-35.5, 150, 4]]), 6, 1.4).at(0, 0, 16), "#46494f");
    const z = 19.06;
    d.label("TASCAM", 4.6, 0, 149.4, z, WHITE, { wide: 1.2 }); d.label("Portacapture X8", 2.4, 0, 143.6, z, PRINT);
    d.add(slab(rect(62, 90, 2, 0, 95), 1.2, 0.4).at(0, 0, z), "#0e0f12");
    const s = z + 0.7, put = (o, c) => d.ink(sheet(o).at(0, 0, s), c, "screen"), word = (t, h, x, y, c) => d.ink(text(t, h).at(x, y, s + 0.06), c, "screen");
    put(rect(54, 7, 0, 0, 130), "#1c4fb0"); word("MANUAL", 3, 0, 130, WHITE);
    put(rect(52, 12, 0, 0, 119), "#d02a2e"); word("00:00:00", 5.4, 6, 119, WHITE);
    for (const y of [109.6, 106.4]) { put(rect(34, 2, 0, -8, y), "#36b449"); put(rect(9, 2, 0, 13.5, y), "#e6c62e"); }
    [22, 27, 25, 30, 24, 21].forEach((h, i) => { const x = -21 + i * 8.4; put(rect(5, h * 0.72, 0, x, 70 + h * 0.36), "#36b449"); put(rect(5, h * 0.28, 0, x, 70 + h * 0.86), "#e6c62e"); put(rect(7, 3.6, 0.4, x, 65.4), i > 1 ? "#5a2024" : "#7d2a2e"); });
    for (const x of [-18, 0, 18]) put(rect(17, 6, 0, x, 57.6), x ? "#3b3f46" : "#6b7076");
    // The lower deck: wheel and keys.
    const low = 15.06;
    d.add(gripKnob(14.4, 5, 40, 0.5, 1).at(0, 17, low - 0.6), DEEP);
    d.add(lathe([[11.6, 0], [11.6, 0.7], [10.8, 0.7], [10.8, 0]], 40).rx(90).at(0, 17, low + 4.2), RED);
    for (const x of [-24, 24]) for (const [y, w] of [[34, 5], [23, 6]]) d.add(knob(w / 2 + 0.9, 1.4, 0.5).at(x * (y > 30 ? 0.9 : 1.02), y, low - 0.2), x > 0 && y > 30 ? RED : GREY);
    // Microphones on swivels, spread outwards.
    for (const q of [-1, 1]) d.in((m) => m.at(q * 19.5, 156, -2), () => {
      d.add(gripKnob(12, 8, 26, 0.7, 0.8).rx(-90), DEEP);
      d.add(slab(circle(9), 14, 1.4).at(0, 18, 0), BLACK);
      d.add(knob(6.6, 2.6, 0.8).at(0, 18, 7), STEEL, { mat: "metal" }); d.ink(sheet(rect(8, 1.6, 0.6, 0, 0)).rz(q * 40).at(0, 18, 9.66), GREY);
      d.in((m) => m.at(0, 6, 0).rz(-q * 38).at(0, 18, 0), () => { d.add(cyl(7.4, 8, 0.6).at(0, 1, 0), DEEP); capsule(d, 9, 27, { bands: 2, n: 14 }); });
    });
    for (const [on, s] of [[onLeft, -1], [onRight, 1]]) on(d, s * 38.5, () => { for (const y of [128, 102]) { combo(d, 11.4, 0, y, 0); d.add(box(6, 3, 2.4, 0.8).at(0, y + 11.6, 0.8), SILVER, { mat: "metal" }); } });
  } };

  D["tascam-dr100mk3"] = { size: [80, 155.7, 35], view: { yaw: 24, pitch: 14 }, build(d) {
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

  D["tascam-dr05x"] = { size: [61, 141, 26], view: { yaw: 24, pitch: 13 }, build(d) {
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

  D["tascam-dr07x"] = { size: [68, 158, 26], view: { yaw: 24, pitch: 13 }, build(d) {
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
  D["tascam-dr40"] = { size: [70, 155, 35], view: { yaw: 24, pitch: 13 }, build(d) {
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
  D["zoom-h4n-pro"] = { size: [73, 157.2, 37], view: { yaw: 24, pitch: 14 }, build(d) {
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

  D["zoom-h5"] = { size: [66.8, 135.2, 42.1], view: { yaw: 24, pitch: 14 }, build(d) {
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

  D["zoom-h1n"] = { size: [50, 137.5, 32], view: { yaw: 24, pitch: 14 }, build(d) {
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
    const CASE = "#4b4f55", half = [[14, 32, 5], [22, 38.6, 2], [32, 38.6, 2.5], [37.5, 33, 2.5], [37.5, 23, 2], [31.5, 14, 5], [31.5, -14, 5], [37.5, -23, 2], [37.5, -33, 2.5], [32, -38.6, 2.5], [22, -38.6, 2], [14, -32, 5]];
    // The dark core, then the frame: four corner legs that run front to back.
    d.add(slab(rect(63, 64, 2), 42, 1).at(0, 0, -1), "#2a2c31");
    const plate = mirrored(half);
    d.add(slab(plate, 13, { f: [3.4, 3], b: 0.6 }).at(0, 0, 17.4), CASE);
    for (const x of [-1, 1]) for (const y of [-1, 1]) d.add(slab(poly([[20, 32], [22, 38.4, 2], [32, 38.4, 2.5], [37.3, 33, 2.5], [37.3, 23, 2], [30, 20]].map(([a, b, r]) => [a * x, b * y, r])), 40, { f: 0, b: 3 }).at(0, 0, -3.9), CASE);
    const z = 23.96;
    d.label("ZOOM", 4.8, 0, 22.4, z, PRINT, { wide: 1.7 }); d.label("F3", 3.4, -8, 16, z, PRINT); d.label("Field Recorder", 1.7, 6, 15.7, z, PRINT);
    d.add(slab(rect(39, 28, 2, 0, -1), 1.2, 0.4).at(0, 0, z), "#17181c");
    display(d, 32, 21, 0, -1, z + 0.66, "wave", { back: "#cfd6e6", ink: "#36418c" });
    for (const x of [-13.2, -4.4, 4.4, 13.2]) d.add(box(8, 3.4, 2, 0.8, 0.5).at(x, -21, z), DEEP);
    d.add(box(3, 5, 3, 0.8, 0.5).at(31.4, 5.5, 20), "#e2683a");
    // Bars at the back between the legs, sockets, side keys.
    for (const s of [-1, 1]) d.add(cyl(2, 50, 0).at(s * 35, 0, -19), STEEL, { mat: "metal" });
    onTop(d, 32.05, () => { for (const x of [-13.6, 13.6]) xlr(d, 11.6, x, 2, 0); });
    onLeft(d, -31.56, () => { for (const y of [10, 0, -10]) d.add(box(7, 7, 1.6, 1, 0.5).at(-4, y, 0.4), GREY); });
    onBottom(d, -32.05, () => { for (const x of [-16, -3]) { d.add(knob(4.4, 1, 0.3).at(x, 0, 0), GREY); hole(d, 2.2, x, 0, 1.06); } d.add(box(16, 6, 1.4, 1, 0.4).at(15, 0, 0.4), GREY); });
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
})();
