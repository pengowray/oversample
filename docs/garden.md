# Garden box

The Garden is a picture-in-picture box that shows the sound as plants in water,
drawn with three.js. Read this document before you change
`src/components/pip/garden.rs`, `js/garden/`, `css/garden.css`, or the code that
measures the sound for them.

The box works with recordings and with live sound, on computers and phones, and
in an MP4 export. On phones `js/garden/stage.js` starts at a lower quality level.

## Which file does what

The picture, in `js/garden/`:

| File | What it does |
|---|---|
| `app.js` | Says what data is `missing`, and draws a frame |
| `listen.js` | Turns the measurements and what the networks hear into sources and parts |
| `follow.js` | Works out what the picture needs from the parts, also rhythm and slides. The top of the file says what a part of the sound has |
| `scene.js` | Draws the scene. The top of the file says what is drawn |
| `stage.js` | The canvas, the view and the quality levels |
| `plants.js` | The plants, and `swing`, which moves them |
| `players.js` | A plant for each family of instruments |
| `others.js` | Plants for the named sounds that are not animals or music |
| `places.js` | The water and what grows there, such as the hot springs |
| `scale.js` | The horsetail at the left, which is the frequency scale |
| `voice.js` | Moves the flower of people and singing with what a voice says |
| `chords.js` | Finds the chords, which colour the aurora |
| `again.js` | A water lily for each sound that comes back |
| `glints.js` | Draws all levels as light on the water |
| `point.js` | Finds the plant under the pointer, and tilts plants (`tilt`) |
| `kit.js` | Shared code, with the colours for frequencies (`BANDS`, `markOf`) |
| `debug.js` | The debug view |
| `film.js` | The Garden of an MP4 export |
| `parts.glb` | The 3D models |

The app, the measurements and the networks:

| File | What it does |
|---|---|
| `src/components/pip/garden.rs` | The box, its Show menu (`ShowMenu`) and live sound (`Hearing`) |
| `src/components/pip/garden/video.rs` | The Garden of an MP4 export |
| `css/garden.css` | The styles, with the row height of the debug view |
| `oversample-core/src/dsp/garden.rs` | `Beds`, a `Measure`: the levels, the semitones, the exact starts, and the stereo side (`Bed::side`) |
| `oversample-core/src/dsp/garden/live.rs` | `LiveBeds`: the same measurements for live sound |
| `oversample-core/src/dsp/garden_voice.rs` | The voice: pitch, formants, speech sounds, syllables |
| `oversample-ipc/src/who.rs` | The classes that BirdNET hears, by step and frequency band |
| `oversample-ipc/src/salient.rs` | How near a source is, its echo, and whether a sound that starts was heard before |
| `oversample-ipc/src/sound_models.rs` | The layout of the values of `SoundModel::Players` |
| `src/sound_models/players.rs` | Runs `SoundModel::Players`, which hears people and instruments |

## Rules that must hold

- **A picture depends only on its moment and the sound around it.** It must not
  depend on what was drawn before. A jump then gives the same picture as playing
  through, and two exports give the same picture of the same moment. There is one
  known exception: after a jump, some plants can be of another source or have
  another name than after playing from the start of the recording. See "After a
  jump" in `research/salience/README.md`.
- **Clear what was learned from a recording.** One Garden draws all recordings. A
  new field that learns from the sound must be cleared in `reset` (`listen.js`,
  `follow.js`, `places.js`) or in `begin` (`scene.js`). `walk_check.cjs` finds a
  field that is not cleared.
- **Keep the lists of `SoundModel::Players` the same in three files.** See
  "People and instruments".
- **A change to `listen.js` must leave the parts of a recording as they were.**
  Compare the output of `research/salience/listen_check.mjs` before and after.
- **`Follow` calls its owner only through the methods listed at its constructor.**
  In `scene.js`, `this.sound` is the `Follow` object. It has everything that
  `follow.js` works out.
- **Never place a plant by the mean place of its source in the stereo image.** For
  the softer of two sources the mean is wrong (`research/salience/README.md`).
- **Mark frequencies in the colours of resistors**, as on the frequency flags. See
  "Frequency colours".
- **A new measurement that changes the picture needs a row in the debug view.** A
  row never moves to another place.
- **The horsetail stays in the background.** See "The horsetail".

## How sound reaches the picture

1. `Beds` measures the levels, the level of each semitone, and the exact starts. A
   start is the moment at which a sound begins.
2. The worker of the Line drawing box gives the classes that BirdNET hears, by
   step (1/3 s) and frequency band. It gives them only while a `moments::WhoInUse` exists.
3. `SoundModel::Players` hears people and instruments.
4. `listen.js` turns all of this into sources and parts.
5. `follow.js` works out what the picture needs, and `scene.js` draws it.

`app.js` says which data is `missing`, and the app then sends that data.

### Going back in a recording

After going back, the picture must have the same plants as the first time.
`kept` in `follow.js` is the first moment for which its sources are complete.
When the moment shown is before `kept`, the Garden starts over.

### People and instruments

`SoundModel::Players` is a small network that comes with the app, so it needs no
download. `research/small-models/families.py` trains and exports it. It gives 435
values for each frame:

- The shares of 11 families of instruments and of "other", in 32 bands of
  frequencies (384 values). The voice is one of the 11 families.
- How sure it is that each of the 11 families is there (11 values).
- 24 tags: speech, singing, music, rain, engine, dogs and others.
- 16 numbers for the part of a song.

The layout is written in two files. Change both:

- `oversample-ipc/src/sound_models.rs`: `PLAYERS`, `TAGS`, `SECTION`
- `js/garden/listen.js`: `PLAYERS`, `SOUNDS`, `SECTION`

The test `the_garden_and_the_training_have_the_same_lists` in `sound_models.rs`
compares them with each other and with the lists in `families.py`.

While `SoundModel::Players` can be used, `listen.js` does not use BirdNET for
speech and music, because BirdNET hears "music" in most talking.

### Animals and other sounds

BirdNET names the animals, and hears weather and machines. `SoundModel::Players`
has tags for some of these sounds too, such as rain, engines and dogs.

Without BirdNET, `listen.js` has only these tags. They give general names, such as
"Birds" or "Rain". All sounds that neither network names are one plant without a
name.

### Distance, echo and repeated sounds

`oversample-ipc/src/salient.rs` reads three things from BirdNET's 4th stage: how
near a source is, its echo, and whether a sound that starts was heard before.
`again.js` draws a water lily for each sound that comes back.

The weights are in `research/salience/v3-salient.bin`, made by
`layers_fit.py pack` in the same folder. A change to `salient.rs` or to `who::LEN`
needs new `.f32` files for the check scripts. The example `garden_who` in
`birdnet-worker/examples/` makes them.

### Music

- The app asks for the notes of Basic Pitch only while there is music.
- `chords.js` finds the chords from the semitones. They colour the aurora.
- The 16 numbers for the part of a song shape the hot springs (`places.js`).
- Rhythm and slides are worked out in `follow.js`.

### Voice

`garden_voice.rs` has the pitch, formants, speech sounds and syllables of a voice.
`voice.js` uses them to move the flower of people and singing.

### Stereo

- `Bed::side` says at which side each level is heard.
- The levels follow the Channel menu, so the picture has the sound that is heard. With
  Mono there are no sides.
- Each start has a `side`, from `heardAt` in `follow.js`. It is null in a mono
  sound.
- Each start makes a ring on the water and throws off small pieces. Both go to the
  `side` of the start, and the plant leans to that side (`tilt` in `point.js`).
- `glints.js` draws all levels as light on the water.

## Live sound

- `Hearing` in `src/components/pip/garden.rs` takes the sound of the microphone.
  `LiveBeds` measures it on the page's main thread.
- `listen.js` gets the measurements through `fresh`, and `soon` makes parts of 1 to
  8 frames from them. The picture is about 0.1 s behind the sound.
- `listen.js` takes who is heard from the middle of BirdNET's newest window
  (`SURE_STEP`), because BirdNET is less sure of the ends of a window.

## High sound

With HFR on a band above 15 kHz, the Garden gets the sound 10 times slower, and
nothing has a name.

## What is drawn

### Plants

- Each family of instruments has its own plant (`players.js`). So do the named
  sounds that are not animals or music (`others.js`).
- The plant of each instrument moves with `swing` (`plants.js`). The semitone whose
  level rises most gives the push.
- `TURNED` in `follow.js` has the angle by which the ring of plants is turned for 4
  to 7 sources. The angles were chosen so that few plants stand behind another.
- The plant under the pointer shows its name, also with Labels off (`point.js`).
  After a tap the name stays for 3 s.
- `NIGHT` and `LEAST` in `scene.js` set the least light of the picture in a storm or
  at night.

### Frequency colours

Frequencies always have the colours of resistors, as on the frequency flags
(`BANDS` and `markOf` in `kit.js`):

- Three bands on a petal, a leaf or a string.
- One band on a part of a ring.
- The same colours at the joints of the horsetail (`scale.js`).

The flags use `RESISTOR_BANDS` in `oversample-core/src/canvas/colors.rs`. `BANDS`
has the same ten colours, but lighter, because the picture is dark. `BAND_RGB` in
`js/line-parts.js` has the lighter colours for the Line drawing box. Keep `BANDS`
and `BAND_RGB` the same, and change both when the colours of the flags change.

### The horsetail

The horsetail at the left is the frequency scale. It is meant to stay in the
background, because an earlier version was too prominent. It stands at the
horizon, behind all plants.

## The Show menu and the debug view

`ShowMenu` in `src/components/pip/garden.rs` has three switches:

| Switch | What it shows |
|---|---|
| Labels | The names of the sounds |
| Frequency scale | The horsetail, and the notes that drift from it. On at the start |
| Debug view | What the picture reacts to (`debug.js`). Large sizes only |

The debug view has 49 rows. When you add a row, also change:

- the number of rows in `e2e/garden.spec.ts`
- the number that `--row` in `css/garden.css` divides by, which sets the row height.
  Add 1 for a row, or 2.5 for a `tall` row. This number is the height of all rows
  together, so it can differ from the number of rows.

## Speed and heat on phones

Measured on a Pixel 6a on 2027-01-01, with the Garden filling the window and a song
playing:

- From a cool phone, level 1 runs at about 50 pictures a second. After about a minute
  the phone's surface is at 41 °C, and Android lowers the clock of the graphics chip
  from 760 to about 500 MHz. The Garden then goes to level 2, which has at most 30
  pictures a second, and stays there. Nothing builds up in the app.
- The hot phone can use about 4 W. The app without the Garden uses 2.7 W of that, and
  with level 2 it uses 3.8 W. Level 1 uses 7 W, or 6 W at 30 pictures a second.
- At 30 pictures a second, fewer pixels (424 wide, not 616) save 1.4 W, no picture in
  the water 1.1 W, the glow 0.5 W and the shadows 0.5 W. These are single
  measurements.
- With level 1 limited to 30 pictures a second, it lasts about 150 s, not 65 s.

After 2 minutes without playing, `Stage.time` goes back to the first level, because the
phone has cooled. Compare speeds only from the same temperature (`VIRTUAL-SKIN` in
`adb shell dumpsys thermalservice`).

The levels for phones and slow computers (`lite` in `js/garden/stage.js`) therefore draw
the lighter copies of the models, and work out the clouds for a picture a quarter as wide
and high (`clouds` in `scene.js`). Before, a picture had 2.5 million triangles. Measured on a
Samsung A55, where the old and the new drawing were switched in the same app:

| | Before | With `lite` |
|---|---|---|
| Level 1, pictures a second over 4 minutes | about 39 | about 53 |
| Level 1 at most 30 a second, load of the graphics chip (clock times busy) | 554 MHz | 386 MHz |
| Level 2, the same load | 340 MHz | 257 MHz |

At full speed the A55 draws more pictures and so uses more power than before: 1.6 A, not
1.3 A, and its surface is 2 °C warmer after 4 minutes. It didn't get slower in that time.

The same on the Pixel 6a, each from a surface of 32 °C:

| | Before | With `lite` |
|---|---|---|
| Level 2 for good after | about 65 s | about 105 s |
| Level 1 at 30 pictures a second | 6.3 W | 5.0 W |
| Level 2 | 3.9 W | 3.6 W |

Each level is tried once more after 15 s without trouble. A phone doesn't try level 0 in a
large box: it is too slow there.

The figures in the list above are from before `lite`. Level 0, which computers and MP4
exports use, has the full models and clouds.

## MP4 export

An export has a Garden of its own (`js/garden/film.js`,
`src/components/pip/garden/video.rs`). It waits for all data that a picture needs.
It starts to listen 10 to 18 s before its first frame.

`e2e/video_panes.spec.ts` compares the picture of the same moment in two exports.
There must be no difference.

## The 3D models and the research page

- The models are in `js/garden/parts.glb`. `model_echo.py` and `model_players.py`
  (instruments and the horsetail) in `research/salience/` make them in Blender, and
  `pack_models.py` there packs them into that file. Then `lighten_models.mjs` adds a
  lighter copy of each model, with a third of the triangles in all. Without them, a
  phone draws the full models.
- The research page draws with the same files as the app:
  `research/salience/viewer/garden` is a link to `js/garden/`.

## What to run after a change

The scripts are in `research/salience/`. Its `README.md` says how to make the files
that they read.

| After a change to | Run or do |
|---|---|
| Anything in `js/garden/` | `node research/salience/walk_check.cjs` |
| `listen.js` | `listen_check.mjs` before and after, and compare the output. It also compares `listen.js` with the Python results |
| What is heard as which source, `players.js`, `others.js` | `who_check.mjs` |
| How plants move | `motion_check.cjs`, which measures how much each plant moves |
| `salient.rs` or `who::LEN` | The example `garden_who`, to make new `.f32` files, then the scripts above |
| The lists of `SoundModel::Players` | The Rust tests of `oversample-ipc` |
| The export, or anything that a picture is made from | `e2e/video_panes.spec.ts` |
| Anything that you can see | Look at several kinds of recording: speech, music, birds, frogs and rain |

`walk_check.cjs` draws whole recordings and finds errors that only some sounds
give. It also goes back through each recording and finds plants that are missing
then.
