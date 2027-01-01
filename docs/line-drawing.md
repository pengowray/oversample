# Line drawing box

The Line drawing box is a picture-in-picture box with moving line drawings of
what BirdNET+ V3.0 hears and of the sound itself. Read this before you change
the box, its scripts, its Show menu, its text, or its picture in an MP4 export.

`research/latent-decode/README.md` has the research behind it: what the
regions are, and what each detail of a shape follows.

## Which file does what

| File | What it does |
|---|---|
| `src/components/pip/drawing.rs` | The box, and the text under the drawing (`NAMES`, `MARK_NAMES`) |
| `src/components/pip/drawing/video.rs` | The drawing in an MP4 export |
| `src/components/pip/drawing/voices.rs` | Tells people from music |
| `src/components/pip/drawing/bats.rs` | Sound above 15 kHz |
| `src/components/pip/drawing/parts.rs` | The Show menu |
| `src/components/pip/sound_icons.rs` | The icons in the text |
| `src/pip/mod.rs` | `LineStyle` (the five styles) and `LinePart` (the parts that can be turned off) |
| `src/classifier/moments.rs` | Which windows BirdNET reads, and the readings of each moment |
| `src/line_feed.rs` | `Feed`: sends the sound and the readings to the script |
| `oversample-ipc/src/moments.rs` | Turns a reading into regions and marks. `MARKS`, `tell_apart`, `from_tags` |
| `oversample-ipc/src/layers.rs` | Strokes and textures from two earlier layers of the model |
| `js/line-*.js` | Measure the sound and draw |

The top of `js/line-drawing.js` says what is in each script. `index.html` has
the order in which they are loaded.

## Rules that must hold

- **A picture depends only on its moment, the sound around it and the
  readings.** It never depends on what was drawn before. So an MP4 export, and
  going back in a recording, give the same picture.
- **Every detail of a shape comes from the sound or from the latent place**
  (the reading's position in the model's latent space). It never comes from a
  random or fixed number. `research/latent-decode/README.md` says which detail
  comes from what.
- **A new measurement must be added to `Sound.whole`.** The scripts keep a
  picture to use it again (`keep` in `js/line-moment.js`), but only when
  `Sound.whole` finds every measurement that the picture uses.
- **Particles are secondary to the lines.**
- **There is no second ring.** It was tried and removed.

### Lists that must match

| What | Where |
|---|---|
| The ids of the marks, in the same order | `MARKS` in `oversample-ipc/src/moments.rs`, in `research/latent-decode/bundle.py` and in `js/line-marks.js` |
| The order of the values of strokes and textures | `Layers::flat` in `oversample-ipc/src/layers.rs`; `strokesIn` and `texturesAt` in `js/line-moment.js` |
| The keys of the parts | `LinePart` in `src/pip/mod.rs`; `shows` in `js/line-moment.js` and its callers |
| The order of the icons | `src/components/pip/sound_icons.rs`; `NAMES` and `MARK_NAMES` in `src/components/pip/drawing.rs` |

## What BirdNET gives

BirdNET+ V3.0 is read every 1/3 s, in a worker of its own (`Lane::Drawing`).
Each user of the readings holds an `InUse`. The worker stops 15 s after the
last `InUse` is dropped.

A reading gives:

- the shares of 10 regions, which choose the kind of line
- 26 "marks" (uncommon sounds). The two highest add their shape to the line.

Two earlier layers of the model add:

- strokes: rising, falling, level, click
- textures: stack (of harmonics), pulses, noise, start (of a sound)

The worker reads these two layers with `oversample-ipc/src/layers.rs` and
`research/latent-decode/v3-layers.bin`.

`research/latent-decode/bundle.py` makes both tables that the app uses.
`python bundle.py` writes `v3-moments.bin` (for the regions and marks), and
`python bundle.py layers` writes `v3-layers.bin`.

### People and music

BirdNET hears "music" in most talking. So another network,
`SoundModel::Players`, tells people and music apart: `tell_apart` in
`oversample-ipc/src/moments.rs`, called from
`src/components/pip/drawing/voices.rs`.
`oversample-ipc/examples/talk_music.rs` measures how often each is named,
before and after this step.

### Without BirdNET on the device

- The regions come from the tags of `SoundModel::Players` alone
  (`moments::from_tags`). They give a colour and a kind of line, and no
  strokes, textures or marks.
- A row under the drawing (`.pip-offer`) offers the download.
- Only the Strokes style needs BirdNET.

## The five styles

`LineStyle` has them in this order:

1. Rings + Traces. The ring shows the kind of sound, and the traces show its
   frequencies.
2. Rings
3. Traces
4. Strokes
5. Scope

## How the sound is drawn

### Tone or noise

This part draws the sound itself:

- **On the rings**: the peaks of each 10 ms spectrum, joined where they go on
  into the next spectrum (`heardPaths`, `Sound.peaks`, `Sound.links`). The
  region's own line is drawn only where the sound is quiet.
- **In Scope**: a line where the wave repeats, and a dot for each sample where
  it doesn't (`orbit`).
- **In the Traces style alone** (not in Rings + Traces): the line is solid
  where a frequency goes on (`heldAlong`). The tips of all peaks of the last
  1/9 s are loose pieces beside it (`looseTips`).

### Teeth, cogs and spikes on the ring

The ring has a tooth for each pulse of an insect, a cog for each pulse of a
motor and a spike for each click (`Sound.pulses`, `pulseShape`). Each is at the
time of its pulse. It is higher the more dB the pulse is over the sound around
it.

### Frequency colours

The strongest frequencies have the colours of the frequency flags:

- on the rings, the pieces of the ring
- in Traces, the tips of clear peaks
- in Scope, the whole figure (`strongest`, which fades from one colour to the
  next)

### Slow beats and gaps

- The rings swell with 2 to 8 sounds a second (`slowBeat`).
  In music they swell with the beat instead (`swellAt` in `js/line-music.js`).
- "Gaps between calls": the ring's line fades in the silences.

### Music notes

- Notes are left out where someone talks without music (`talks` in
  `js/line-music.js`).
- In music, the names of the notes that sound have an outline in the ring,
  with 4 corners at most (`noteShape`, `namesAt`). This outline was chosen over
  other shapes.
- The outline takes the place of the mark of music (`outlined`).

### Particles

Particles come off the strokes. `born` in `js/line-parts.js` makes them, and
`js/line-particles.js` has their shapes and the measurements for the shapes.

- In Rings + Traces, each particle is on the rings or on the traces, never on
  both.
- A small box draws only the particles that `markFew` chose. It chooses them
  by where they start, not by where they are now.

## Bats and other high sound

`src/components/pip/drawing/bats.rs` is for when HFR is on, on a band above
15 kHz. `Hears` says how the box gets the sound:

| `Hears` | When | What the picture has |
|---|---|---|
| `Hears::High` | HFR is on, on a band above 15 kHz, and playback is less than about 3 times slower | Real time, with an axis from 1 to 150 kHz |
| `Hears::Slowed` | HFR is on, on a band above 15 kHz, and playback is about 3 times slower or more | The sound 10 times slower, on the usual axis |
| `Hears::Low` | Everything else | The sound as it is, on the usual axis |

The usual axis is from 100 Hz to 15 kHz.

The script gets this as `axis` and `slower` in `start` (`Feed::set_high`).

What BirdNET reads:

- It always gets high sound 10 times slower.
- For `Hears::High` it reads one window for each 1/3 s: the one with the
  loudest sound over 12 kHz (`Bats::window`). Only the readings of that window
  are used (`moments::details_in`, `layers_in`), so that the picture doesn't
  depend on what else was read.
- The loudness of a sound is measured against the 4 s before it (`Bats::loud`).
  So a steady sound counts as background, however loud it is.

What is drawn for `Hears::High`:

- A 10 ms spectrum has, at each frequency, the highest level of several short
  spectra (`Sound.windows`).
- Each line of Traces and each figure of Scope shows the loudest spectrum of its
  time (`Sound.loudest`). A spectrum is in only one line of Traces and only one
  figure of Scope.

For high sound, there is one frequency colour for each 10 kHz, in the drawing
and in its key in the Show menu.

## Live sound

- Live sound is never slowed: high sound from the microphone is `Hears::High`.
- The drawing runs at least 0.2 s behind the newest sound (`LIVE_BEHIND_S`,
  `live_behind` in `src/components/pip/drawing.rs`).
- For `Hears::High`, BirdNET reads a live moment only when all windows that
  contain the moment are complete (`Bats::wanted`). Before that, a later window
  can turn out to have louder sound.

## MP4 export

`ForVideo` in `src/components/pip/drawing/video.rs` draws the box for a video,
with the same scripts as the screen. What is turned off in the Show menu is off
in the video too. The icons are path data, so that the page and the export's
canvas draw the same ones.

## The Show menu

The Show menu (`src/components/pip/drawing/parts.rs`) turns off parts of the
drawing. It is also the key of the drawing's colours.

In a box 290 px wide or less (`NARROW`, and the same width in `style.css`), the
list of styles is in this menu too. The `PopupPanel` of a box with no room over
it opens beside the box (`src/components/popup.rs`).

### To add a part

1. Add a `LinePart` in `src/pip/mod.rs`, and use its key with `shows` in the
   scripts.
2. Give it a mark in the Show menu (`mark` in
   `src/components/pip/drawing/parts.rs`).
3. Add a word for it to `ADDED` in `src/scenes/keys/show.rs` (the list
   `line_drawing_added` in a scene).
4. Add it to the default in `src/scenes/defaults.rs` (`view.pip.drawing_off`,
   the parts that are off). Steps 3 and 4 make older scenes open without the
   new part.

## The text and its icons

- The text names the mean reading of each whole second.
- If there is an uncommon sound, the text names it. Where the uncommon sound and
  the region rarely go together, the name of the region is in front.
  `MARK_NAMES` has the usual regions of each uncommon sound, and
  `bundle.py regions` measures them.
- Each kind of sound has one icon, or two when its name says who makes the
  sound and how: a bird, then a rising arrow. One icon never shows both.
- `src/components/pip/sound_icons.rs` has the icons as path data, in the order
  of `NAMES` and `MARK_NAMES`.
- Boxes 180 px wide or less have no icons.

## Tests and scripts to run after a change

| After a change to | Run |
|---|---|
| Anything in the box, its scripts, or the sound or readings it gets | `e2e/line_drawing.spec.ts` and `e2e/line_bats.spec.ts`. The first tests the scripts on their own, also that a moment has the same picture however it is reached. The second tests the box in the app, with high sound |
| The drawing without BirdNET | `e2e/line_without_birdnet.spec.ts` |
| The MP4 export | `e2e/video_panes.spec.ts` |
| `MARKS` | The unit tests of `oversample-ipc`, which compare the three lists |
| `tell_apart` | `oversample-ipc/examples/talk_music.rs` |
| The usual regions in `MARK_NAMES` | `bundle.py regions` in `research/latent-decode` |
