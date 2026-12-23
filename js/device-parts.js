// Colours and parts that several drawings share: jacks, displays, keys, sockets,
// labels. The drawings are in js/device-models-*.js, and the shapes they are all
// built from in js/device-kit.js.
//
// Screens show 00:00:00 or 88.8, so that nobody takes them for the file's own
// values. Black plastic is drawn as dark grey so its edges show on the app's black
// background.
(function () {
  const { poly, rect, circle, sector, mirrored, slab, box, lathe, cyl, knob, text, sheet } = window.oversampleDeviceKit;

  const BLACK = "#3b3e44", DEEP = "#24262a", GREY = "#5b6067", PALE = "#aeb3b9", SILVER = "#c3c7cb";
  const STEEL = "#cfd3d7", WHITE = "#e9ebed", RED = "#d23a30", GOLD = "#d9b04c", PRINT = "#d5d9dd";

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

  // Blots of camouflage print: n of them over w x h mm around x0, y0. `seed`
  // picks where they fall.
  function camouflage(d, n, seed, w, h, x0, y0, z) {
    let s = seed; const rnd = () => (s = (s * 16807) % 2147483647) / 2147483647;
    for (let i = 0; i < n; i++) {
      const x = x0 + (rnd() - 0.5) * w, y = y0 + (rnd() - 0.5) * h, r = 4 + rnd() * 7, a = rnd() * 180, k = 7;
      const pts = Array.from({ length: k }, (_, j) => { const t = (j / k) * 2 * Math.PI, q = r * (0.5 + 0.7 * rnd()); return [q * 1.5 * Math.cos(t), q * 0.75 * Math.sin(t)]; });
      d.ink(sheet(poly(pts, 1)).rz(a).at(x, y, z + i * 0.004), ["#4a4320", "#2e2b18", "#b5a55a", "#5f6b2f", "#3a3519"][i % 5]);
    }
  }
  // A thin line through points, printed on a face.
  const stroke = (d, points, width, z, colour) => points.slice(1).forEach(([x, y], i) => { const [a, b] = points[i]; d.ink(sheet(rect(Math.hypot(x - a, y - b) + width * 0.6, width, width / 2)).rz((Math.atan2(y - b, x - a) * 180) / Math.PI).at((a + x) / 2, (b + y) / 2, z), colour); });

  // Logos are only suggested too, each by a plain shape about as large.
  // For a flying bat: a wide shape, `half` mm from its middle to a tip.
  const bat = (half, x, y) => sheet(mirrored([[0, 0.2], [0.3, 0.34], [0.62, 0.3], [1, -0.06], [0.6, 0], [0.3, -0.06], [0, -0.26]].map(([a, b]) => [a * half, b * half])).map((p) => [p[0] + x, p[1] + y])).at(0, 0, 0.06);
  // For a perched bird, about as wide.
  const bird = (half, x, y) => sheet(poly([[-1, -0.5], [-0.35, 0.02], [0.05, 0.42], [0.42, 0.6], [0.95, 0.42], [0.62, 0.3], [0.5, -0.12], [0.12, -0.42], [-0.35, -0.4]].map(([a, b]) => [a * half + x, b * half + y]))).at(0, 0, 0.06);
  // For Wildlife Acoustics' mark: a ring.
  const ring = (d, x, y, z, r, colour) => d.ink(sheet(circle(r * 0.8, x, y, 32), [circle(r * 0.42, x, y, 32)]).at(0, 0, z), colour);
  // Their brown label, w x h, around x, y on the face at z, with a bat or bird.
  function wildlifeLabel(d, w, h, x, y, z, animal = bat) {
    d.ink(sheet(rect(w, h, 0.8, x, y)).at(0, 0, z), "#6b4a3c");
    ring(d, x - w * 0.22, y + h * 0.18, z + 0.06, h * 0.24, WHITE);
    d.label("WILDLIFE", h * 0.17, x - w * 0.22, y - h * 0.24, z + 0.06, WHITE);
    d.ink(sheet(rect(0.35, h * 0.7, 0, x + w * 0.07, y)).at(0, 0, z + 0.06), PALE);
    d.ink(animal(w * 0.16, x + w * 0.28, y + h * 0.12).at(0, 0, z), WHITE);
    d.label("Song Meter", h * 0.1, x + w * 0.28, y - h * 0.26, z + 0.06, WHITE);
  }

  // Every drawing, by its id. The js/device-models-*.js files add to it.
  window.oversampleDeviceModels = {};
  window.oversampleDeviceParts = { BLACK, DEEP, GREY, PALE, SILVER, STEEL, WHITE, RED, GOLD, PRINT, hole, speaker, slots, capsule, display, pad, ringPad, redCapsule, key, onLeft, onRight, onTop, onBottom, backOf, cells, combo, xlr, usbC, camouflage, stroke, bat, bird, ring, wildlifeLabel };
})();
