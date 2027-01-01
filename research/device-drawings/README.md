# Drawings of recorders and microphones

The Info tab shows a small 3D drawing beside the row that names the recorder or
microphone, so you can see at a glance what a file was recorded with. A click
opens a dialog with every device the file names, larger, with its name and size.
Dragging a drawing, or the left and right arrow keys, turns it. The Original
view of the Info tab has no drawings. The Data analysis tab has the recorder's
drawing beside its Recorder group, and a click opens the same dialog.

A microphone that is part of the recorder ("built-in", "MEMS", "Advanced
electret") has no small drawing. The dialog has a ring around the microphone on
the recorder and, when the text or the recorder's maker says what it is, a drawing
of it. `BUILT_IN_MICS` in `device_drawings.rs` lists the recorders whose maker says.
A file that names no microphone gets the ring and the drawing too, except when the
recorder is a field recorder, because any microphone may be plugged into one. A file
that names another microphone gets neither.

| File | What it does |
|---|---|
| `js/device-kit.js` | Shapes: outlines, slabs with rounded edges, turned parts, bent tubes, lettering |
| `js/device-parts.js` | Colours and parts that several devices share, such as displays, keys and sockets |
| `js/device-models-recorders.js` | Sound recorders: one function per device that puts shapes together, in millimetres |
| `js/device-models-bats.js` | The same for bat detectors and bare circuit boards |
| `js/device-models-outdoors.js` | The same for recorders and microphones left outdoors |
| `js/device-models-kinds.js` | The same for kinds of device, such as a phone or a laptop |
| `js/device-view.js` | Draws a device on a canvas with WebGL 2, and handles turning it |
| `js/earcut-3.3.0.min.js` | Cuts flat shapes into triangles (ISC licence) |
| `oversample-core/src/device_drawings.rs` | Which drawing goes with which metadata text |
| `src/components/device_drawing.rs` | The small pictures in the Info and Data analysis tabs, and the dialog with the captions |

No real lettering or logo is drawn. `text()` turns each printed word into a bar
as long as the word, and a number into a mark for each digit. A logo becomes a
plain shape of about the same size. Real letters, made-up letters, blocks and
squiggles were tried in December 2026; that code is in commit 01a0c5c1.

An earlier set of wireframes was removed because many devices were the wrong
shape. It is in `../batchi-extras/device-drawings`.

## Add or change a drawing

1. Find the maker's width, height and depth, and a photo taken straight on.
2. Measure part positions in the photo as fractions of the body, and turn them
   into millimetres. `y = 0` is the bottom of the device, `x = 0` its middle,
   and the front faces `+z`.
3. Add `D["the-id"] = { size, view, build }` to one of the
   `js/device-models-*.js` files. For a
   device that is not in `oversample-core/src/devices_table.rs`, also add its id
   and names to `device_drawings.rs`, with the page its size came from. Tests
   there fail if either is missing, or if the two sizes differ. A name is found
   anywhere in a text, so try short ones on real texts: "TCM-5000" contains
   "M500". If the device has a microphone of its own that can be seen from the
   front, add where it is: `mic: [x, y, z, radius]`, or `mics: [[...], ...]` for
   more than one. A pair that crosses gets one ring in `mics`.

   Flat prints (`d.ink`) may lie in the same plane. `js/device-kit.js` lifts each
   one slightly above those it overlaps, so the later one is on top.
4. Look at it from several sides, beside a photo:

   ```sh
   node research/device-drawings/shot.mjs out.png "ids=zoom-h5,zoom-f3&w=400&h=400&views=rest,0:0,160:12" 1300
   ```

   A view is `yaw:pitch` in degrees; `rest` is the angle people see first.
   With no `ids`, every device is drawn. In a worktree without `node_modules`,
   set `OVERSAMPLE_MODULES` to the main checkout.
5. Compare the drawn size with the stated one. `e2e/device_drawing.spec.ts`
   fails if a drawing is smaller, or much larger. Parts such as microphones,
   plugs and knobs that the maker's size leaves out make a drawing larger than
   its stated size. For a microphone or plug, use `case_size` in
   `device_drawings.rs`, or `SIZE_IS_CASE` there if the device is in
   `devices_table.rs`. The dialog then says "Case 80 × 170 × 35 mm (W × H × D)":

   ```sh
   node research/device-drawings/shot.mjs --sizes
   ```

## Where the sizes come from

Sizes and their sources are in `../batchi-extras/mic-analysis/09-device-specs.md`
for devices in `devices_table.rs`, and beside each entry in `device_drawings.rs`
for the rest.
Part positions were measured from product photos in December 2026. These are the
drawings to trust least:

- **Song Meter Mini Bat** (first generation) is based on one photo.
- **EM3, Pipistrelle, SMM-U2, SM2 and SM2BAT, Magenta Bat 5, Teensy Active
  Recorder and Zoom H1 XLR** have no stated size that could be found. Theirs is
  estimated from photos, and the dialog gives none.
- **Titley Ranger and Song Meter SM4** have their sizes from dealers and a
  device directory. Those give the SM4 both without its microphones (152 mm
  wide, used here) and with them (186 mm).
- **Song Meter Mini** (first generation) shares the drawing of the Mini Bat.
- **Pettersson u256, and Ultramic 192K to 384K models without BLE in the name,**
  share the drawings of the u384 and the Ultramic 384K. Their own cases were not
  compared.
- **Avisoft UltraSoundGate 116H** shows the 116Hme with a CM16/CMPA microphone,
  the model most Xeno-canto recordings name. The 116H has two knobs on its end.
- **Song Meter SM3BAT** has its size from a dealer's page. The maker's guide was
  not reachable.
- **TASCAM Portacapture X8 and X6** were measured on 1 January 2027 in the photos on
  TASCAM's product pages (front, both sides, top and bottom, and the X6's back). TASCAM
  has no photo of the X8's back, so that was measured in two photos of a real one. Its
  two upper feet were missing in them: their size is from TASCAM's top and side photos.
  The X8 is drawn with the AK-BT1 Bluetooth adapter in its socket.
- **Kinds of device**, such as a phone, laptop, camera, voice recorder or shotgun
  microphone, show no particular model, and the dialog says "Typical". The voice recorder is based on the Olympus VN-8600PC, the cassette
  recorder on the Sony TCM-5000EV and the reel-to-reel on the Racal Store 4.
  "Raspberry Pi" covers WURB recorders, which often have a Pettersson
  microphone plugged in.
- **Knowles SPU0410LR5H and FG** (the microphones inside the AudioMoth 1.2.0 and
  some bat detectors) were measured in dealers' photos on 25 December 2026, and
  their sizes are from DigiKey. The
  solder pads under the FG are simplified: they have a hooked shape. Other MEMS and
  electret microphones have one typical drawing each.
- **Miniature microphones** (Clippy, Primo EM272, lavaliers) have six drawings:
  one or two microphones, with a 3.5 mm, XLR or mini-XLR plug. A text that does
  not say gets one microphone with a 3.5 mm plug. The plugs are to scale.

The Echo Meter Touch 2 and 2 Pro, Mini 2, Mini Bat 2, Micro 2, SM5 and SM5BAT were
measured in the
3D models (.stl) that Wildlife Acoustics publishes on its "Downloadable 3D
Models" pages. Its model of the USB-C Echo Meter Touch 2 is 45 × 38 mm without
the plug, though the user guide says 48 × 35 mm. Its SM5BAT is
140 mm wide with the latch, though dealers say 134 mm. The files themselves are
not in this repository.

## How the picture is made

The device is drawn at three times the final size: first its colours, surface
directions, part numbers and depth, then a line wherever neighbouring pixels
differ enough. Averaging it down smooths the lines. Black plastic is drawn dark
grey, or its edges would not show on the app's black background.
