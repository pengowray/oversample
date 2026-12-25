// Drawings of bat detectors: those that plug into a phone or computer, those with a
// case of their own, and bare circuit boards. Boxes left outdoors are in
// js/device-models-outdoors.js.
//
// Each drawing is made to its real size in millimetres, with part positions measured
// off product photos or the maker's 3D files. In a `build`, y = 0 is the bottom of the
// device, x = 0 its middle, and z = 0 the middle of its thickness unless a comment says
// otherwise. research/device-drawings/README.md says how to add one.
(function () {
  const { poly, rect, circle, sector, mirrored, slab, box, lathe, cyl, knob, gripKnob, ball, tube, mound, drape, text, sheet } = window.oversampleDeviceKit;
  const { BLACK, DEEP, GREY, PALE, SILVER, STEEL, WHITE, RED, GOLD, PRINT, hole, speaker, slots, display, key, onLeft, onRight, onTop, backOf, cells, usbC, camouflage, bat } = window.oversampleDeviceParts;
  const D = window.oversampleDeviceModels;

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
      // The horn's slots, wider towards the top. Rounded corners would leave thin
      // triangles, which show as marks once laid over the curve.
      [[36.3, 6.7], [33.7, 5.4], [31.1, 4.6], [28.5, 3.8], [25.9, 3.2], [23.4, 2.4]].forEach(([y, w]) => on(sheet(rect(w * 2, 1.35, 0, 0, y)), "#3d0d0c"));
      if (pro) { on(bat(9.5, 0, 11.5), WHITE); on(text("PRO", 2.4).at(17, 7.5), WHITE); }
      else { on(sheet(circle(4.6, 0, 16, 32), [circle(2.4, 0, 16, 32)]), WHITE); on(text("ECHO METER TOUCH 2", 2.2).at(0, 8), WHITE); }
    });
    d.in((m) => m.at(0, 0, -1), () => usbC(d, 7.4));
  }
  D["emt2"] = { size: [45, 38, 16], view: { yaw: 22, pitch: 20 }, mic: [0, 31, 7, 10], build: (d) => echoMeter(d, false) };
  D["emt2-pro"] = { size: [45, 38, 16], view: { yaw: 22, pitch: 20 }, mic: [0, 31, 7, 10], build: (d) => echoMeter(d, true) };

  D["pettersson-u384"] = { size: [43, 35, 13], view: { yaw: 26, pitch: 24 }, mic: [-9, 35, 0, 5], build(d) {
    d.add(slab(rect(43, 32, 1.2, 0, 17.5), 13, 1.2), BLACK);
    for (const y of [0.9, 34.1]) d.add(slab(rect(43, 1.8, 0.5, 0, y), 13, 0.4), DEEP);
    d.label("Pettersson", 2.7, 0, 20, 6.56, PRINT);
    // The microphone opening and the end's screws.
    onTop(d, 35, () => { hole(d, 3.6, -9, 0, 0.1); for (const x of [-18.5, 18.5]) d.ink(sheet(circle(1.5, x, 0)).at(0, 0, 0.1), PALE); });
    usbC(d, 7);
  } };

  D["pettersson-m500-384"] = { size: [43, 114, 13], view: { yaw: 26, pitch: 12 }, mic: [0, 111, 0, 8], build(d) {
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
  D["ultramic-384k-evo"] = { size: [117, 30, 18], view: { yaw: 24, pitch: 24 }, mic: [22, 0, 0, 14], build(d) {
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

  D["ultramic-384k"] = { size: [25.4, 160, 25.4], view: { yaw: 0, pitch: 34, roll: 122 }, mic: [0, 160, 0, 11], build(d) {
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

  D["pettersson-d1000x"] = { size: [80, 170, 35], view: { yaw: 24, pitch: 12 }, mic: [0, 223, 0, 18], build(d) {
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

  D["pettersson-d500x"] = { size: [165, 170, 53], view: { yaw: 26, pitch: 16 }, mic: [-20, 214, 0, 17], build(d) {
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

  D["pettersson-d980"] = { size: [100, 170, 65], view: { yaw: 24, pitch: 13 }, mic: [0, 216, 0, 18], build(d) {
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
  D["pettersson-d240x"] = { size: [60, 119, 25], view: { yaw: 24, pitch: 13 }, mic: [10, 120, 0, 6], build(d) {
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
  D["batlogger-m"] = { size: [80, 155, 38], view: { yaw: 24, pitch: 14 }, mic: [12, 172, -2, 9], build(d) {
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
  D["batlogger-m2"] = { size: [70, 220, 46], view: { yaw: 24, pitch: 12 }, mic: [0, 214, -21, 14], build(d) {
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

  D["anabat-walkabout"] = { size: [100, 180, 28], view: { yaw: 24, pitch: 13 }, mic: [0, 179, 0, 14], build(d) {
    backOf(d, 13, 70, 0, 0, 90);
    const YELLOW = "#f0b92e";
    // Straight sides, but for a shallow hollow at the buttons on the left.
    d.add(slab(poly([[0, 167], [19, 166.3], [38, 163.4], [49.8, 160.8, 1], [49.8, 0, 17], [-49.8, 0, 17], [-49.8, 112, 8], [-47.7, 119, 8], [-47.7, 130, 8], [-49.8, 137, 8], [-49.8, 160.8, 1], [-38, 163.4], [-19, 166.3]]), 26, { f: [5, 4], b: [5, 5] }), YELLOW);
    onLeft(d, -48.4, () => { d.add(slab(rect(6, 7, 1.2, 0, 124.5), 1.6, 0.5), "#33363b"); for (const k of [-1, 1]) d.add(slab(poly([[-3.2, 124.5 + k * 5, 0.8], [3.2, 124.5 + k * 5, 0.8], [0, 124.5 + k * 12, 1.5]]), 1.8, 0.4), "#33363b"); });
    // The grey end cap, measured in the manual's photo: a cone with the microphone
    // at its bottom, and slots beside it.
    const cap = [[11.6, 179.4], [12.8, 180, 1], [19, 179.3, 8], [25.5, 177.9, 8], [31.7, 175.9, 8], [38, 173.4, 8], [44.2, 170.5, 8], [49.6, 167.4, 1], [49.6, 161, 0.5], [38, 163.6], [19, 166.5], [0, 167.2]];
    d.add(slab(mirrored(cap), 27, { f: [1.5, 1], b: [1.5, 1] }), "#50565e");
    onTop(d, 179.45, () => { d.ink(sheet(circle(11.6, 0, 0, 40)), "#2b2e34"); d.ink(sheet(circle(7.5, 0, 0, 32)).at(0, 0, 0.05), "#191b1f"); d.ink(sheet(circle(2.4)).at(0, 0, 0.1), GOLD); });
    d.in((m) => m.rx(-90).rz(-21.6).at(35.5, 174.4, 0), () => { for (let i = -2; i <= 2; i++) d.ink(sheet(rect(12, 1.5, 0.7, 0, i * 3.4)).at(0, 0, 0.35), "#0d0e10"); });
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

  D["anabat-swift"] = { size: [119, 182, 43], view: { yaw: 28, pitch: 14 }, mic: [-14, 120, 46, 16], build(d) {
    // Upright, latches on the right, as it hangs on a tree. Camouflage print.
    const o = rect(104, 164, 14, -6, 82);
    d.add(slab(o, 20, { f: 0, b: 6 }).at(0, 0, -11.5), "#7d7336");
    d.add(slab(o, 22, { f: 7, b: 0 }).at(0, 0, 10.5), "#8f8340");
    camouflage(d, 46, 77, 76, 136, -6, 82, 21.55);
    onLeft(d, -58.05, () => camouflage(d, 14, 9, 22, 130, 2, 82, 0));
    // A raised panel, the hinge side and the latches.
    d.add(slab(poly([[-46, 10, 4], [16, 10, 4], [16, 72, 4], [2, 72, 3], [2, 84, 3], [-46, 84, 4]]), 1.4, 0.6).at(0, 0, 21.4), "#867a3b");
    camouflage(d, 16, 31, 46, 58, -16, 42, 22.16);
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

  D["anabat-scout"] = { size: [74, 150, 38], view: { yaw: 24, pitch: 13 }, mic: [0, 150, -2, 6], build(d) {
    const YELLOW = "#f2c31b", side = [[37, 150, 7], [37, 120, 40], [31, 0, 6]], front = [[30, 148.6, 6], [30.4, 120, 40], [25, 1.4, 5]];
    backOf(d, 19, 44, 12, 62);
    d.add(slab(mirrored(side), 33, { f: 5, b: 5 }).at(0, 0, -2.5), "#4a4e55");
    d.add(slab(mirrored(front), 6, { f: 2, b: 0 }).at(0, 0, 16), YELLOW);
    const z = 19.06;
    // Grey area around the screen, cut in two wedges at its lower edge.
    d.ink(sheet(poly([[-27.4, 142, 2], [27.4, 142, 2], [28, 108], [18, 114, 2], [-18, 114, 2], [-28, 108]])).at(0, 0, z), "#4a4e55");
    const { put } = display(d, 34, 21, 0, 121, z + 0.1, "none", { back: "#0a0a08", frame: 1.4 });
    put(rect(31, 2.6, 0, 0, 8), YELLOW); for (const [w, y] of [[22, 3.6], [26, 0], [18, -3.6]]) put(rect(w, 1.6, 0, w / 2 - 15.5, y), YELLOW); for (const x of [-11, 11]) put(rect(8, 2.4, 0, x, -8.4), YELLOW);
    for (const x of [-13, 13]) d.add(slab(rect(11, 5.6, 2.6, x, 101), 2, 0.7).at(0, 0, z + 0.4), DEEP);
    // Five keys in a cross, then the two keys with marks.
    for (const [x, y, a] of [[0, 94, 90], [-10.5, 83.6, 180], [10.5, 83.6, 0], [0, 73.2, 270], [0, 83.6, null]]) { d.add(knob(3.9, 2, 0.8).at(x, y, z - 0.4), DEEP); if (a !== null) d.ink(sheet([[-1.2, -1.5], [1.7, 0], [-1.2, 1.5]]).rz(a).at(x, y, z + 1.66), PRINT); }
    for (let r = 0; r < 4; r++) for (let i = 0; i < 1 + r * 5; i++) { const a = (i / (1 + r * 5)) * 2 * Math.PI; d.ink(sheet(circle(0.75, r * 2.9 * Math.cos(a), 56 + r * 2.9 * Math.sin(a), 8)).at(0, 0, z), "#3a3208"); }
    for (const x of [-16, 16]) { d.add(knob(6, 2.2, 0.8).at(x, 42, z - 0.4), DEEP); d.ink(sheet(circle(3, x, 42), [circle(1.8, x, 42)]).at(0, 0, z + 1.86), PRINT); }
    d.ink(sheet(rect(47, 19, 2, 0, 21)).at(0, 0, z), WHITE);
    d.ink(sheet([[-20, 27], [-13, 15.6], [-6, 27], [-9.6, 26], [-13, 20], [-16.4, 26]]).at(0, 0, z + 0.06), "#e8a01c"); d.label("ANABAT", 5.4, 7, 23.6, z + 0.06, "#e8a01c"); d.label("SCOUT", 2.6, 9, 17, z + 0.06, GREY);
    // Microphones in the top end.
    onTop(d, 150.05, () => { d.ink(sheet(circle(5, 0, 2)), "#15161a"); d.ink(sheet(circle(3.6, 0, 2)).at(0, 0, 0.05), "#7d8288", "mesh"); });
  } };
  // A black box lying on its back, its microphone at one end.
  D["teensy-active-recorder"] = { view: { yaw: -26, pitch: 38 }, mic: [109, 19, 0, 20], build(d) {
    d.add(slab(rect(150, 36, 1.4, 0, 19), 80, 0.8), "#2e3035");
    d.add(slab(rect(149, 1, 0, 0, 1.2), 79, 0), DEEP);
    onTop(d, 37.06, () => {
      for (const x of [-69, 69]) for (const y of [-34, 34]) { d.add(knob(3.2, 1, 0.3).at(x, y, 0), STEEL, { mat: "metal" }); hole(d, 1.4, x, y, 1.06); }
      for (const y of [-26, 26]) for (let i = 0; i < 3; i++) d.ink(sheet(rect(22, 1.6, 0.8, -48, y + (i - 1) * 4)), "#0f1012");
      const { put } = display(d, 27, 21, -52, 0, 0.1, "none", { back: "#0a0d14", frame: 1 });
      for (const [w, y] of [[14, 7], [10, 4], [12, 1]]) put(rect(w, 1.6, 0, w / 2 - 12, y), "#7fc4f0"); d.ink(bat(9, -47, -5).at(0, 0, 0.16), "#7fc4f0", "screen");
      d.ink(sheet(rect(11, 24, 0.6, -14, 4)), WHITE); qr(d, -14, -2.6, 0.06, 8); d.ink(sheet(rect(4, 9, 0, -14, 9)).at(0, 0, 0.06), "#c2453a");
      d.ink(sheet(circle(20.5, 22, 0, 48)), "#e8642c"); d.ink(bat(16, 22, 1).at(0, 0, 0.02), "#17181b");
      d.in((m) => m.rz(90), () => { d.label("TEENSY ACTIVE RECORDER", 3, 0, -52, 0, PRINT); d.label("bat detector project", 2.4, 0, -57.4, 0, PRINT); });
    });
    // Switches, wheels and buttons on the long side.
    d.ink(sheet(rect(8, 3, 0.4, -60, 28)).at(0, 0, 40.06), "#c2453a"); d.add(knob(3.6, 1.2, 0.3).at(-60, 14, 40), GREY); hole(d, 2, -60, 14, 41.26);
    d.add(box(17, 20, 2, 1, 0.5).at(-37, 18, 40.6), "#141518"); d.in((m) => m.rx(-9).at(-37, 18, 41.4), () => d.add(box(13, 15, 4, 0.8, 0.6), "#e02a20"));
    for (const x of [-10, 41]) { d.ink(sheet(rect(18, 6, 1, x, 22)).at(0, 0, 40.06), "#0f1012"); d.add(gripKnob(7, 3, 24).rx(90).at(x, 22, 38.4), "#4a4e54"); d.label("VOLUME", 2, x, 29, 40.06, PRINT); }
    for (const [x, y] of [[-15, 11], [-4, 11], [9, 11], [9, 22], [24, 22]]) { d.add(knob(2.4, 2, 0.5).at(x, y, 40), "#17181b"); }
    d.label("Mode", 2, 9, 29, 40.06, PRINT); d.label("Rec", 2, 24, 29, 40.06, PRINT); d.ink(sheet(rect(8, 3, 0.4, 62, 14)).at(0, 0, 40.06), "#0f1012");
    onRight(d, 75, () => {
      d.add(slab(circle(9, 0, 0, 6), 5, 0.6).at(0, 19, 2.5), STEEL, { mat: "metal" });
      d.add(lathe([[7, 0], [7, 11], [5, 12], [5, 20]], 28).rx(90).at(0, 19, 4), PALE, { mat: "metal" });
      d.add(lathe([[7, 18], [13, 21], [14.5, 32], [13, 46], [8, 52], [0, 53]], 34).rx(90).at(0, 19, 0), "#1c1d20", { mat: "foam" });
    });
  } };
  // Drawn 120 mm tall. That is an estimate: no size was found.
  D["magenta-bat5"] = { view: { yaw: 24, pitch: 13 }, mic: [17, 121, 0, 6], build(d) {
    const OLIVE = "#8a9444", z = 14.06;
    backOf(d, 14, 42, 8, 52);
    d.add(slab(rect(66, 118, 4, 0, 59), 28, { f: 2.4, b: 3 }), BLACK);
    d.add(slab(rect(60, 4, 1.5, 0, 119), 22, 1), DEEP);
    d.ink(sheet(poly([[-15, 113, 1.5], [28.6, 113, 1.5], [28.6, 42, 1.5], [-15, 50, 1.5]])).at(0, 0, z), OLIVE);
    d.ink(sheet(rect(29, 17, 1, 9, 101)).at(0, 0, z + 0.04), "#2a1512");
    d.add(sheet(rect(26, 14, 0.5, 9, 101)).at(0, 0, z + 0.08), "#ee5a48", { mat: "screen" }); d.ink(text("88.8", 10.5, { wide: 0.86 }).at(9, 101, z + 0.16), "#3a0f0b", "screen");
    d.label("Magenta", 5.6, 11, 88.6, z + 0.06, WHITE); d.label("Bat5", 4.4, 20.4, 82, z + 0.06, WHITE); d.ink(bat(8, 19, 75).at(0, 0, z), "#1f2210");
    d.label("Digital", 3.6, 20.4, 57.4, z + 0.06, WHITE); d.label("Precision", 3.6, 18.4, 52.2, z + 0.06, WHITE);
    // The large tuning dial, with its pointer on the right.
    d.add(knob(20.5, 5, 1.2, 56).at(-13.5, 68, z - 0.4), "#1b1c1f"); d.add(knob(4, 4, 1).at(8.4, 68, z - 0.4), "#1b1c1f");
    d.in((m) => m.at(-13.5, 68, z + 4.66), () => {
      d.ink(sheet(circle(17, 0, 0, 48)), OLIVE);
      for (let i = 0; i < 44; i++) d.ink(sheet(rect(0.5, i % 4 ? 1.4 : 2.6, 0, 0, 16.4 - (i % 4 ? 0.7 : 1.3))).rz(i * 8.2).at(0, 0, 0.05), "#1f2210");
      d.label("Frequency", 3, 0, 7.6, 0.05, "#1f2210"); d.ink(bat(7, 0, 0.6), "#1f2210"); d.label("kHz", 3, 0, -7, 0.05, "#1f2210");
    });
    speaker(d, 0, 23, z, 9, 8, 4.3, 0.85);
    onRight(d, 33, () => { d.add(box(6, 9, 2.4, 1, 0.5).at(0, 88, 0.8), DEEP); d.add(box(7, 34, 1, 1, 0.4).at(0, 74, 0), DEEP); });
    onTop(d, 121, () => { for (const x of [-16, 0]) hole(d, 2.6, x, 0, 0.06); d.ink(sheet(circle(4.4, 17, 0)).at(0, 0, 0.06), PALE, "mesh"); });
  } };

  // ---- Bare circuit boards ----

  D["audiomoth"] = { size: [58, 48, 15], view: { yaw: 28, pitch: 26 }, mic: [-23.6, 44.8, 7.5, 4], build(d) {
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
  D["pippyg"] = { size: [50, 60, 24], view: { yaw: -26, pitch: 16 }, mic: [-18, 53, 12, 4], build(d) {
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
  D["pipistrelle"] = { view: { yaw: -26, pitch: 16 }, mic: [-20.5, 54, 10, 4], build(d) {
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

  // A Raspberry Pi with an ultrasonic microphone plugged in, as WURB recorders are.
  D["raspberry-pi"] = { view: { yaw: -22, pitch: 30 }, build(d) {
    const z = 0.86, part = (w, h, up, x, y, c, mat = "metal") => d.add(slab(rect(w, h, 0.5, x, y), up, 0.3).at(0, 0, z + up / 2 - 0.05), c, { mat });
    d.add(slab(rect(85, 56, 3, 0, 28), 1.6, 0), "#1f7a45");
    for (const x of [-39, 19]) for (const y of [3.5, 52.5]) { d.ink(sheet(circle(2.9, x, y)).at(0, 0, z), GOLD); hole(d, 1.5, x, y, z + 0.05); }
    // Header pins along the top edge.
    part(51, 5.2, 2.6, -10, 52.6, DEEP, "plastic");
    for (let i = 0; i < 20; i++) for (const y of [51.4, 53.9]) d.add(box(0.9, 0.9, 6.4, 0, 0).at(-34.2 + i * 2.54, y, z + 5.4), GOLD, { mat: "metal", same: i > 0 });
    // Processor, memory, radio and small chips.
    part(15, 15, 2.6, -13, 25, SILVER); part(10, 14, 1.2, 1.6, 26, "#1a1b1f", "plastic"); part(12, 10, 1.6, -34, 41, STEEL);
    part(7, 7, 1, -32, 24, "#1a1b1f", "plastic"); part(8, 8, 1, 14, 38, "#1a1b1f", "plastic"); part(5, 5, 1, -27, 12, "#1a1b1f", "plastic");
    part(3, 16, 2.4, -39, 27, "#e8e2d2", "plastic"); part(3, 16, 2.4, 6, 9, "#e8e2d2", "plastic");
    d.label("Raspberry Pi", 2.6, -13, 38, z + 0.05, WHITE); d.ink(sheet(circle(3.2, 6, 43)).at(0, 0, z + 0.05), WHITE);
    for (let i = 0; i < 9; i++) d.ink(sheet(rect(1.6, 0.9, 0, -20 + (i % 3) * 4, 12 + Math.floor(i / 3) * 2)).at(0, 0, z + 0.05), i % 2 ? "#c9b58a" : "#17181b");
    // Power, two video sockets and the audio jack on the lower edge.
    for (const [x, w] of [[-31.3, 9], [-16.5, 7], [-3, 7]]) { part(w, 7.4, 3.2, x, 2.6, STEEL); d.in((m) => m.rx(90).at(0, -1.16, 0), () => hole(d, 1.1, x, 2.4, 0.06)); }
    part(7, 12, 6, 11.5, 4.6, DEEP, "plastic");
    // Ethernet and two pairs of USB sockets on the right edge.
    for (const [y, h, up, inner] of [[45.8, 15.6, 13.4, DEEP], [27, 13.4, 15.6, "#3a6fd0"], [9, 13.4, 15.6, "#26282c"]]) {
      part(18, h, up, 36.5, y, STEEL);
      onRight(d, 45.56, () => { for (const k of h > 14 ? [0.5] : [0.27, 0.73]) { d.ink(sheet(rect(h > 14 ? 9 : 5, h - 2.2, 0.3, -(z + up * k), y)), "#111215"); d.ink(sheet(rect(h > 14 ? 1 : 1.8, h - 4, 0, -(z + up * k), y)).at(0, 0, 0.05), inner); } });
    }
    // The microphone on its cable.
    d.add(box(15, 8, 6, 1, 0.6).at(52, 27, z + 4.2), DEEP);
    d.add(tube([[58, 27, z + 4.2], [84, 27, 5, 16], [84, 50, 2, 10], [84, 58, 0]], 2), DEEP);
    d.add(slab(rect(12, 14, 2, 84, 62), 6.6, 1), DEEP);
    d.in((m) => m.at(84, 73, 0), () => D["pettersson-u384"].build(d));
  } };
})();
