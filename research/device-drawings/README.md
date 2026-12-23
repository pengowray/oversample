# Drawings of recorders and microphones

The Info tab shows a small 3D drawing under the row that names the recorder or
microphone, so you can see at a glance what a file was recorded with. Dragging
it, or the left and right arrow keys, turns it.

| File | What it does |
|---|---|
| `js/device-kit.js` | Shapes: outlines, slabs with rounded edges, turned parts, bent tubes, lettering |
| `js/device-models.js` | One function per device that puts shapes together, in millimetres |
| `js/device-view.js` | Draws a device on a canvas with WebGL 2, and handles turning it |
| `js/device-font.js` | The letters on the drawings, as outlines. Written by `font.mjs` from Open Sans Bold (Apache 2.0) |
| `js/earcut-3.3.0.min.js` | Cuts flat shapes into triangles (ISC licence) |
| `oversample-core/src/device_drawings.rs` | Which drawing goes with which metadata text |
| `src/components/device_drawing.rs` | The canvas and its caption in the Info tab |

An earlier set of wireframes was removed because many devices were the wrong
shape. It is in `../batchi-extras/device-drawings`.

## Add or change a drawing

1. Find the maker's width, height and depth, and a photo taken straight on.
2. Measure part positions in the photo as fractions of the body, and turn them
   into millimetres. `y = 0` is the bottom of the device, `x = 0` its middle,
   and the front faces `+z`.
3. Add `D["the-id"] = { size, view, build }` to `js/device-models.js`. For a
   device that is not in `oversample-core/src/devices_table.rs`, also add its id
   and names to `device_drawings.rs`. A test there fails if either is missing.
4. Look at it from several sides, beside a photo:

   ```sh
   node research/device-drawings/shot.mjs out.png "ids=zoom-h5,zoom-f3&w=400&h=400&views=rest,0:0,160:12" 1300
   ```

   A view is `yaw:pitch` in degrees; `rest` is the angle people see first.
   With no `ids`, every device is drawn. In a worktree without `node_modules`,
   set `OVERSAMPLE_MODULES` to the main checkout.
5. Compare sizes. Parts such as microphones, plugs and knobs that the maker's
   size leaves out make a drawing larger than its stated size. For a microphone
   or plug, add the device to `SIZE_IS_CASE` in `device_drawings.rs`, and the
   caption reads "Case 80 × 170 × 35 mm":

   ```sh
   node research/device-drawings/shot.mjs --sizes
   ```

## Where the sizes come from

Sizes and their sources are in `../batchi-extras/mic-analysis/09-device-specs.md`.
Part positions were measured from product photos in December 2026. These are the
drawings to trust least:

- **Echo Meter Touch 2 and 2 Pro** are drawn 40 mm tall without the plug. The
  maker lists 35 mm, but photos on phones of known size show about 48 × 40 mm.
- **Song Meter Mini Bat** (first generation) is based on one photo.
- **EM3 and Pipistrelle** have no size from the maker. Theirs is estimated from
  photos.
- **Avisoft UltraSoundGate 116H** shows the 116Hme with a CM16/CMPA microphone,
  the model most Xeno-canto recordings name. The 116H has two knobs on its end.
- **Phone, shotgun microphone and parabolic microphone** show a kind of device,
  not a model, and the Info tab's caption says "Typical".

Wildlife Acoustics publishes 3D models (.stl) of the Echo Meter Touch 2, Mini
Bat 2 and Micro 2. They were not used here.

## How the picture is made

The device is drawn at three times the final size: first its colours, surface
directions, part numbers and depth, then a line wherever neighbouring pixels
differ enough. Averaging it down smooths the lines. Black plastic is drawn dark
grey, or its edges would not show on the app's black background.
