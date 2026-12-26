// Drawings of recorders and microphones that are left outdoors, on a tree or a post.
//
// Each drawing is made to its real size in millimetres, with part positions measured
// off product photos or the maker's 3D files. In a `build`, y = 0 is the bottom of the
// device, x = 0 its middle, and z = 0 the middle of its thickness unless a comment says
// otherwise. research/device-drawings/README.md says how to add one.
(function () {
  const { poly, rect, circle, sector, slab, box, lathe, cyl, knob, gripKnob, ball, tube, text, sheet } = window.oversampleDeviceKit;
  const { DEEP, GREY, PALE, WHITE, PRINT, hole, slots, display, onLeft, onRight, camouflage, stroke, bat, bird, wildlifeLabel } = window.oversampleDeviceParts;
  const D = window.oversampleDeviceModels;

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

  // The foam windscreen of a microphone in the case's side, standing on z = 0.
  function windscreen(d) {
    d.add(knob(8, 3, 0.4), OLIVE_DARK);
    d.add(lathe([[8, 2.5], [11, 3.5], [11.6, 6.5], [11, 10.5], [8.4, 11.6]], 36).rx(90), "#2a2c31", { mat: "foam" });
    d.add(lathe([[8, 11.8], [12.4, 13.4], [14.2, 18], [14.4, 24], [13.2, 30.5], [9.6, 34.2], [0, 35.4]], 36).rx(90), "#2a2c31", { mat: "foam" });
  }

  // The case of the Song Meter Mini 2 and Mini Bat 2.
  function mini2Case(d, animal) {
    d.add(slab(rect(135, 88, 8, 0, 57), 28, { f: 0.8, b: 2 }).at(0, 0, -6), OLIVE);
    d.add(slab(rect(130, 84, 6, 0, 57), 12.4, { f: 2.4, b: 0 }).at(0, 0, 13.8), OLIVE);
    wildlifeLabel(d, 49, 20, -32, 30.5, 20.06, animal);
    for (const s of [-1, 1]) strapLoop(d, s * 52.2, 15.5, 100, 115.5, -12);
    lever(d, -43.5, -6, 99, 119.6, -1, 3); lever(d, 5.5, 43, 99, 119.6, -1, 3);
    clasp(d, 19, 12.4, 101, 7);
    tab(d, 16, 98, 116.5, -18.6, 111);
    hinge(d, -60, 7, 7.25, 15, 7.5, 3); hinge(d, 8.5, 7, 7.25, 15, 7.5, 3);
    d.add(slab(poly([[-8, 0, 4], [8, 0, 4], [8, 14], [-8, 14]]), 2.6, 0.5, { holes: [rect(10.6, 5, 2.4, 0, 6)] }).at(0, 0, -18.6), OLIVE);
    // The plug in the second microphone's port.
    onRight(d, 67.5, () => { d.add(cyl(8, 1.6, 0.2, 24).rx(90).at(8.5, 85, 0.8), OLIVE_DARK); d.add(slab(circle(9.2, 0, 0, 6), 5, 0.6).at(8.5, 85, 3.8), OLIVE_DARK); });
  }
  D["sm-mini-2"] = { size: [177, 120, 40], view: { yaw: 26, pitch: 9 }, mic: [-86, 85, -8, 19], build(d) {
    mini2Case(d, bird);
    onLeft(d, -67.5, () => d.in((m) => m.at(-8.5, 85, 0), () => windscreen(d)));
  } };
  D["sm-mini-bat-2"] = { size: [142, 120, 40], view: { yaw: 26, pitch: 9 }, mic: [-67.6, 57, -8, 6], build(d) {
    mini2Case(d, bat);
    // The ultrasonic microphone in the left end.
    onLeft(d, -67.56, () => { d.ink(sheet(rect(21.5, 24, 1.5, -8, 57)), "#6b4a3c"); d.ink(sheet(circle(4, -8, 57)).at(0, 0, 0.05), PALE, "mesh"); for (const y of [49, 65]) d.ink(text("ULTRASONIC", 1.8).at(-8, y, 0.05), WHITE); });
  } };
  D["sm-micro-2"] = { size: [71, 102, 35], view: { yaw: 26, pitch: 9 }, mic: [-26.4, 19.7, 12.9, 4], build(d) {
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
  D["sm-mini-bat"] = { size: [134.6, 124.4, 35.5], view: { yaw: 26, pitch: 9 }, mic: [-67.4, 58, -4, 6], build(d) {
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
  D["sm3bat"] = { size: [200, 324, 65], view: { yaw: -26, pitch: 8 }, mics: [[-117, 284, -6, 17], [117, 284, -6, 17]], build(d) {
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
  // The case of both SM4 models.
  function sm4Case(d, animal) {
    const GREEN = "#5b6a3a", SHADE = "#47532e", o = rect(128, 182, 8, -4, 109);
    d.add(slab(o, 40, { f: 0, b: 5 }).at(0, 0, -19), SHADE);
    d.add(slab(rect(126, 180, 8, -4, 109), 3, 0).at(0, 0, 2), DEEP);
    d.add(slab(o, 34, { f: 6, b: 1 }).at(0, 0, 21), GREEN);
    wildlifeLabel(d, 58, 23, -26, 38, 38.06, animal);
    // Mounting flanges with their slots, at both ends of the back half.
    const flange = (y, s) => d.add(slab(poly([[-52, 0], [49, 0], [49, s * 19, 11], [-52, s * 19, 11]]), 6, 1, { holes: [
      ...[-37, 34].map((x) => rect(15.5, 11.5, 4.5, x, s * 6.9)), ...[-20, 17].map((x) => circle(2.9, x, s * 7)),
      ...[-10.7, 7.7].map((x) => rect(5, 12.5, 2.4, x, s * 7.8)), ...[12.2, 3.4].map((y) => circle(2.7, -1.5, s * y))] }).at(0, y, -26), GREEN);
    flange(199, 1); flange(19, -1);
    // Hinges on the left, the wide latch on the right, and the lock tab.
    for (const y of [160, 59]) { d.add(box(8, 55, 14, 1.5, 1).at(-70, y, 4), SHADE); for (const k of [-15, 14]) d.add(box(5, 3.4, 14.6, 0.6, 0.3).at(-72, y + k, 4), DEEP); }
    d.add(slab(rect(21, 66, [2, 9, 9, 2], 69, 124), 26, 4).at(0, 0, 12), GREEN);
    d.add(box(7, 60, 34, 2, 1.2).at(60, 124, 9), SHADE);
    d.add(knob(7, 6, 1).ry(90).at(60, 47, -14), DEEP);
  }
  D["sm4bat-fs"] = { size: [152, 218, 78], view: { yaw: -28, pitch: 7 }, build: (d) => sm4Case(d, bat) };
  D["sm4"] = { size: [152, 218, 78], view: { yaw: 26, pitch: 7 }, mic: [-88, 172, -12, 18], build(d) {
    sm4Case(d, bird);
    // A foam-covered microphone on each side, and the sockets on the left.
    for (const [on, x, front] of [[onLeft, -68, 1], [onRight, 60, -1]]) on(d, x, () => {
      d.add(lathe([[7, 0], [9, 1], [9, 11], [7, 12]], 28).rx(90).at(-12 * front, 172, 0), DEEP);
      d.add(lathe([[8, 9], [12.4, 13], [13.4, 20], [12.4, 28], [8, 33], [0, 34.4]], 32).rx(90).at(-12 * front, 172, 0), "#1f2023", { mat: "foam" });
    });
    onLeft(d, -68, () => { for (const y of [130, 92, 52]) { d.add(lathe([[8, 0], [8, 5], [6.6, 5.6], [6.6, 14], [5.6, 15], [0, 15]], 28).rx(90).at(-14, y, 0), DEEP); d.add(gripKnob(7.6, 5, 16).at(-14, y, 7), "#17181b"); } });
  } };
  // The older metal box. Drawn 200 mm square. That is an estimate: no size was found.
  D["sm2bat"] = { view: { yaw: 30, pitch: 14 }, mics: [[-145, 158, -6, 18], [145, 158, -6, 18]], build(d) {
    const TEAL = "#3f6c70", o = rect(200, 200, 5, 0, 100);
    d.add(slab(o, 50, { f: 0, b: 3 }).at(0, 0, -9), "#386064");
    d.add(slab(rect(197, 197, 5, 0, 100), 1.6, 0).at(0, 0, 16.6), DEEP);
    d.add(slab(o, 15, { f: 2.4, b: 0.4 }).at(0, 0, 24.8), TEAL);
    const z = 32.36;
    for (const x of [-90, 90]) for (const y of [10, 190]) { d.ink(sheet(circle(6.4, x, y)).at(0, 0, z), "#284649"); d.add(knob(4, 0.9, 0.3).at(x, y, z), PALE, { mat: "metal" }); d.ink(sheet(rect(5.6, 1, 0, x, y)).at(0, 0, z + 0.96), DEEP); }
    // Sockets and the microphones screwed into them.
    const mic = (x, y) => {
      d.add(lathe([[11, 0], [11, 5], [9, 6], [9, 22], [7, 24], [7, 34]], 30).rx(90).at(x, y, 0), DEEP);
      d.add(lathe([[7, 32], [12, 35], [13, 43], [12, 52], [7, 57], [0, 58]], 32).rx(90).at(x, y, 0), "#1f2023", { mat: "foam" });
    };
    onLeft(d, -100, () => {
      mic(-6, 158);
      d.add(knob(10, 5, 1).at(-6, 104, 0), DEEP); d.add(gripKnob(8, 9, 14).at(-6, 104, 4), "#17181b");
      d.ink(sheet(circle(10, -6, 52, 36)).at(0, 0, 0.06), WHITE); d.label("SM2", 4, -6, 52, 0.12, GREY);
    });
    onRight(d, 100, () => mic(6, 158));
  } };
  // The case of the SM5 and SM5BAT, measured in the maker's 3D models.
  function sm5Case(d, animal) {
    d.add(slab(rect(105, 165, 8, 0, 93), 47, { f: 0.4, b: 2 }).at(0, 0, -6.5), OLIVE);
    d.add(slab(rect(105, 165, 8, 0, 93), 7.6, { f: 1, b: 0.4 }).at(0, 0, 21.2), OLIVE);
    d.add(slab(rect(101, 157, 6, 0, 93), 6.8, { f: 1.6, b: 0 }).at(0, 0, 28.4), OLIVE);
    // The brown label, and the outline of an oval pressed into the lid.
    d.ink(sheet(rect(67, 36.5, 1, 0, 153.5)).at(0, 0, 31.86), "#6b4a3c");
    wildlifeLabel(d, 60, 22, 0, 160, 31.88, animal);
    d.ink(sheet(circle(2.4, 24, 146.5), [circle(1.7, 24, 146.5)]).at(0, 0, 31.94), PALE);
    d.ink(sheet(rect(47, 20.5, 10.2, -0.5, 112.5), [rect(45.6, 19.1, 9.5, -0.5, 112.5)]).at(0, 0, 31.86), "#2b301f");
    // Hinges on the left, and on the right the hinges of the latch: a long plate
    // that leans back towards the tree.
    d.in((m) => m.rz(-90).at(-52.5, 0, 0), () => { hinge(d, -155, 7, 7.4, 2.5, -5.3, 18); hinge(d, -80.5, 7, 7.4, 2.5, -5.3, 18); });
    d.in((m) => m.rz(90).at(52.5, 0, 0), () => { hinge(d, 33, 4, 7, 2.5, -4, 18); hinge(d, 122, 4, 7, 2.5, -4, 18); });
    d.in((m) => m.ry(16).at(56, 0, 14), () => d.add(slab(poly([[0, 25], [16.5, 25, 8], [16.5, 67, 3], [22.8, 67, 5], [22.8, 119, 5], [16.5, 119, 3], [16.5, 161.5, 8], [0, 161.5]]), 3, 0.7), OLIVE));
    d.add(box(8, 136, 4, 0.6, 0.5).at(55.5, 93.2, 13), OLIVE_DARK);
    // Two loops for a strap and a ring for a screw on top, and a bracket on each side.
    for (const x of [-24.5, 24.5]) strapLoop(d, x, 15, 175, 191, -20);
    d.add(slab(circle(6.5, 0, 182.6, 28), 5, 0.6, { holes: [circle(2.6, 0, 182.6, 20)] }).at(0, 0, -24), OLIVE_DARK);
    for (const s of [-1, 1]) d.add(slab(rect(13, 33, 2.4, s * 53, 96.5), 3, 0.5, { holes: [rect(4, 26, 0.8, s * 55, 96.5)] }).at(0, 0, -28.4), OLIVE_DARK);
    // Three capped sockets underneath.
    for (const [x, z] of [[-23.5, -16.4], [0, -2], [23.5, -16.4]]) d.in((m) => m.rx(90).at(x, 10.5, z), () => {
      d.add(slab(circle(11.4, 0, 0, 6), 4, 0.5).at(0, 0, 2), DEEP);
      d.add(knob(8, 8, 0.4), DEEP); d.add(knob(9.8, 2.2, 0.6).at(0, 0, 8.2), "#2f3237");
    });
  }
  D["sm5"] = { size: [175, 191, 64], view: { yaw: -20, pitch: 9 }, mic: [74, 25, -16, 20], build(d) {
    sm5Case(d, bird);
    onLeft(d, -52, () => d.in((m) => m.at(-16.4, 25, 0), () => windscreen(d)));
    onRight(d, 52, () => d.in((m) => m.at(16.4, 25, 0), () => windscreen(d)));
  } };
  D["sm5bat"] = { size: [134, 191, 64], view: { yaw: -20, pitch: 9 }, mics: [[-7.3, 146.5, 32, 4.5], [5.6, 146.5, 32, 4.5]], build(d) {
    sm5Case(d, bat);
    // The acoustic and the ultrasonic microphone, in the label.
    for (const x of [-7.3, 5.6]) { d.ink(sheet(circle(3.4, x, 146.5)).at(0, 0, 31.94), "#9c8781", "mesh"); d.ink(text("MICROPHONE", 1.3).at(x, 140.8, 31.94), WHITE); }
  } };
  D["titley-ranger"] = { size: [123, 194, 50], view: { yaw: 26, pitch: 9 }, mics: [[-76, 32, 0, 20], [8, 134, 40, 12], [66, 32, 0, 20]], build(d) {
    const o = rect(101, 178, 14, -5, 97), z = 23.06;
    for (const y of [10, 184]) d.add(slab(rect(64, 20, 5, -5, y), 5, 1, { holes: [rect(8, 5, 2, -5, y > 90 ? 189.5 : 4.5), circle(2, -28, y > 90 ? 189.5 : 4.5), circle(2, 18, y > 90 ? 189.5 : 4.5)] }).at(0, 0, -16), "#7d7336");
    d.add(slab(o, 22, { f: 0, b: 5 }).at(0, 0, -14), "#7d7336");
    d.add(slab(o, 26, { f: 7, b: 0 }).at(0, 0, 10), "#8f8340");
    camouflage(d, 62, 41, 62, 146, -5, 97, z);
    onLeft(d, -55.56, () => camouflage(d, 14, 9, 24, 140, 0, 97, 0));
    // The ridges on the lid.
    for (const line of [[[-45, 16], [-5, 86], [35, 16]], [[-49, 40], [-27, 84], [-49, 84]], [[39, 40], [17, 84], [39, 84]], [[-46, 178], [-30, 160], [20, 160], [36, 178]]]) stroke(d, line, 1.3, z + 0.3, "#3a3519");
    // Label plate: a small microphone, a large one, and the mark under them.
    d.add(slab(rect(58, 50, 4, -5, 127), 1.6, 0.6).at(0, 0, z), "#7a703a");
    camouflage(d, 9, 5, 34, 26, -5, 126, z + 0.84);
    d.label("Ranger", 5.6, -7, 147, z + 1, "#1d1b10");
    d.add(knob(5, 1.6, 0.5).at(-19, 134, z + 0.6), DEEP);
    d.add(lathe([[9, 0], [9, 5], [7.6, 6], [7.6, 13], [9.4, 14], [9.4, 19], [8, 20]], 32).rx(90).at(8, 134, z + 0.6), DEEP);
    d.ink(sheet(circle(6.6, 8, 134, 30)).at(0, 0, z + 20.66), "#5b6067", "mesh");
    for (let k = 0; k < 5; k++) d.ink(sheet(sector(8, 19, 204 + k * 27, 226 + k * 27, -7, 127)).at(0, 0, z + 1), "#1d1b10");
    // Hinge, latch, and the two sound microphones low on the sides.
    for (let i = 0; i < 7; i++) d.add(box(7, 15, 16, 2, 1.2).at(-58, 41 + i * 16.6, -2), "#6f6632");
    d.add(slab(rect(16, 100, [6, 2, 2, 6], 53, 97), 30, 4).at(0, 0, 0), "#8a7e3d");
    d.add(box(6, 10, 12, 2, 1.2).at(62, 76, 4), "#5a5229");
    for (const [on, x] of [[onLeft, -55], [onRight, 45]]) on(d, x, () => {
      d.add(lathe([[8, 0], [10, 1], [10, 8], [8, 9]], 28).rx(90).at(0, 32, 0), DEEP);
      d.add(lathe([[9, 7], [14, 10], [15, 18], [14, 28], [10, 33], [0, 34]], 32).rx(90).at(0, 32, 0), "#1f2023", { mat: "foam" });
    });
  } };

  // The microphone of the SM4BAT FS and SM3BAT, on its cable. Drawn 60 mm wide.
  // That is an estimate: no size was found.
  D["smm-u2"] = { view: { yaw: 34, pitch: 14 }, build(d) {
    const GREEN = "#5b6a3a", SHADE = "#4f5c33", z = 12.06, arch = (w, h) => poly([[-w / 2, 0, 3], [w / 2, 0, 3], ...Array.from({ length: 41 }, (_, i) => { const a = (i / 40) * Math.PI; return [(w / 2) * Math.cos(a), h - w / 2 + (w / 2) * Math.sin(a)]; })]);
    d.add(slab(arch(59, 67), 11, { f: 1, b: 2 }).at(0, 0, -9), SHADE); d.add(slab(arch(56, 65), 3, 0).at(0, 0, -3.4), DEEP); d.add(slab(arch(60, 68), 15, { f: 4, b: 1 }).at(0, 0, 4.5), GREEN);
    // The brown label fills most of the front, the microphone in its middle.
    d.ink(sheet(circle(25, 0, 36, 56)).at(0, 0, z), "#4e3a30");
    d.label("SMM-U2", 6, 0, 53.4, z + 0.06, "#e8562c"); d.label("ULTRASONIC MICROPHONE", 2.5, 0, 47.6, z + 0.06, WHITE);
    d.ink(sheet(circle(7, 0, 36.6, 32)).at(0, 0, z + 0.06), "#17181b"); d.ink(sheet(circle(5.8, 0, 36.6, 32)).at(0, 0, z + 0.1), "#4a4e54", "mesh");
    for (const s of [-1, 1]) for (let i = 0; i < 5; i++) d.ink(sheet(rect(4, 0.9, 0.3, s * 12.4, 31.4 + i * 2.6)).at(0, 0, z + 0.06), WHITE);
    d.label("wildlife", 5, -6, 22.6, z + 0.06, WHITE); d.ink(bat(7, 10, 23.4).at(0, 0, z), WHITE); d.label("ACOUSTICS", 2.4, 0, 16.4, z + 0.06, "#e8562c");
    // The foot it stands on, and the cable out of the back.
    d.add(slab(rect(58, 32, 3, 0, -28), 5, 1, { holes: [rect(9, 20, 1.6, -18, -30), rect(9, 20, 1.6, 18, -30)] }).rx(90).at(0, 2.5, 0), SHADE);
    d.add(box(34, 24, 22, 2, 1.4).at(0, 13, -24), SHADE);
    d.add(tube([[0, 15, -32], [0, 15, -62, 20], [-44, 13, -66, 26], [-70, 4, -34]], 3.6, { n: 16 }), DEEP);
  } };
})();
