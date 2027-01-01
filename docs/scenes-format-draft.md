# Scenes in `.batm` and `.batproj` (draft for markup)

Status: draft, written 2026-12-08, updated 2026-12-23 for the features up to
v0.5.572. Three parts are built: `.batm` and `.batproj` files keep keys the app
does not know (v0.5.494), the `generated` list (section 2.1, v0.5.509), and the
first version of `scenes`, with `open_with` (section 10, v0.5.578). No code
reads or writes `settings`, or a scene's `shots` and `actions`, yet. The owner
read the draft on 2026-12-08: the direction is right, the rules are good
guidelines for now, and a lot is still to design (section 14).

Working names: **scene** (a saved way to show, play and export a recording),
**shot** (one step of a scene), **action** (something a scene can do when
pressed: apply, play, or an export). The names are not
final.

Each rule is marked **D** (the owner decided it), **P** (proposed here) or
**N** (needs design).

## 1. What a scene is for

The rest of a `.batm` marks up a recording: annotations, corrections, noise
profile. A scene takes that mark-up and presents it: what is on screen, what is
heard, in what order, and what gets exported. A scene never changes the
recording or the annotations.

A user who only draws a box and labels it never meets a scene. (**D**)

## 2. Sections of the file

```yaml
version: 4
file_identity: {...}        # as now
audio_metadata: {...}       # as now
annotations: [...]          # as now. Every annotation exists once, here.
lowest_bat_hz: 16000        # as now. "Lowest bat frequency" for this recording only.
time_expansion: {...}       # as now. The time expansion correction.
file_edits: [...]           # as now. Changes the app made to the audio file.
source: {...}               # as now. The site the recording came from.
noise_profile: {...}        # as now
settings: {...}             # P. This recording's own show/hear settings. Optional.
generated: [...]            # D, built in v0.5.509. One record per kept set of generated annotations (2.1).
scenes: [...]               # Each scene: show, hear, range (built in v0.5.578); shots, actions (P).
open_with: <scene id>       # D, built in v0.5.578. The scene a shared file opens on. Optional.
```

`settings`, `generated`, `scenes` and `open_with` are all optional. A file
without them behaves as it does today.

### 2.1 `generated` (built, v0.5.509)

Marks the app generates and the user keeps are ordinary annotations tagged
`auto=<id>`. `generated` holds one record per kept set, saying how the set
was made, so the Annotations tab can show it and Regenerate can run the same
thing again. The marks themselves are stored once, in `annotations`.

```yaml
generated:
  - id: calls-7                # the annotations' tag is auto=calls-7
    made_at: 2026-12-09T10:14:47.942Z
    app_version: 0.5.509
    sample_rate_hz: 48000      # the rate the file was read at
    channels: [1, 2]           # 1-based
    channel_mix: average       # average, stereo_mix, separate or difference; left out for 1 channel
    samples: [480000, 1113600] # the part the set is of, end not included; left out for the whole recording
    kept: {what: calls, bat_calls_only: true}    # the options of Keep
    settings:                  # the program's own settings
      lowest_bat_hz: 16000.0
      threshold_db: 12.0
      # ...
```

- `id` values in use: `calls-<n>` (the in-built detector, `n` is its
  version), `low-gain-1`, `birdnet`, `perch2`, `birdnet-v3`,
  `battybirdnet-<region>`, `birds-and-bats`, `power-peaks-1`, `voice-1`,
  `call-figures-5`.
- `samples` is the part of the recording that a set is of. The samples are then
  also in the id, and in the tag of its annotations:
  `birdnet@480000-1113600`. Both are left out for the whole recording, also
  when several parts make up the whole of it. Three kinds of set can be of a
  part: measured sets (`power-peaks-1`, `voice-1`), a classifier's, and those of Birds
  and bats. The id of a part of BattyBirdNET has an underscore after the name,
  `battybirdnet_uk@480000-1113600`: the versions of the app from before such
  parts take every id that begins with `battybirdnet-` for a set of the whole
  recording.
- Two measured sets can be of parts that overlap: each is a result of its own
  part. Of a classifier (with BattyBirdNET's region) and of Birds and bats, no
  two sets share any sound. Keep replaces every set of the same program that
  has some of the new set's sound, and a set without `samples` counts as the
  whole recording. A merge of two copies of a file keeps the later one of two
  such sets. The parts of two sets can touch. A window or box over the edge is
  in the set that was kept first, if both sets are of the same channels. After a
  merge it can be in both.
- `power-peaks-1` is of the peaks of the power spectrum. Its `settings` are `nfft`,
  `peaks_in_hz` (the range the peaks were looked for in), and `eq`, `notch` or
  `noise_reduction` when the spectrum was measured after those filters. A set
  with `noise_reduction` can't be regenerated: the noise floor is not in the
  record.
- `voice-1` is of the Voice tab's pitch range, formants and pauses. Its
  `settings` are `pitch_hz` (the lowest and highest pitch looked for),
  `formants_up_to_hz` (left out when no formants were looked for),
  `shortest_pause_s`, and `speech_detector: silero-vad-6.3`. Without
  `speech_detector`, the network's file could not be loaded, and the pauses are
  from the loudness.
- A classifier's `settings` are `method` (the same name as its tag),
  `model_urls` (each holds a pinned revision), `step_s` and, for
  BattyBirdNET, `region`. `unfinished: true` is there when some windows of
  that step had no results in the set's part: an Analyse that was stopped, only
  readings of the live view, or a shorter step in some of the part. Regenerate
  is offered for such a set, and can find more. A set without `unfinished` has
  exactly the windows of its `step_s`, which are those that Regenerate scores.
  BirdNET+ V3.0 with "Find bird boxes" on also scores a window every 1.5 s, to
  name the boxes. Then `step_s` is 1.5 in place of 3, and with a step of 1 s the
  windows of the 1.5 s steps are not in the set. This rule came
  after v0.5.604. Sets kept before then can have those windows with `step_s: 3`
  or `1`, and Regenerate then gives fewer annotations. A classifier's `kept` are `min_confidence`,
  `merge_neighbours` and, only when on, `mark_unlikely_here: true`. The
  low-gain scan has no `kept` or `settings`.
- Birds and bats' `kept` is `include_noise`. Its `settings` have one block
  per stage whose results were in the set; a stage that did not run on the
  recording, or had not finished, is left out:
  - `detector` (`calls-<n>`) and `calls` (the detector's settings, as for
    `calls-<n>`).
  - `noise_scan: {finished, low_gain}`: whether the noise scan's results,
    and the low-gain ADC stretches, were in the set. `low_gain` is always
    `false` in a set of a part: the test needs samples from the whole
    recording.
  - `birdnet_v3`: as for the classifier, with `min_confidence` (the sounds
    that are not birds get a box from that score).
  - `bird_boxes: {model_urls, min_confidence, one_box_per: call|phrase}`:
    only when bird boxes had been found.
  - `battybirdnet`: as for the classifier, with `region` and
    `min_confidence` (for naming call trains).
  - `unfinished: true` when a stage had not done all of the set's part: it was
    still running at Keep, or it was stopped, or BirdNET+ V3.0 had no results
    for some of the windows that name the bird boxes.

  In a set of a part, `step_s` is the length of the model's window (3 s, and
  0.5625 s for BattyBirdNET), also when BirdNET+ V3.0 has been run on its own
  with a shorter step.

  The keys from `detector` to `unfinished`, and the `min_confidence` of
  `birdnet_v3`, were added after v0.5.511. A set kept before then loads and shows
  its settings, and the Annotations tab names the settings it is missing
  instead of offering Regenerate.
- Regenerate is built for every program. A classifier's Regenerate uses
  the model the app has now: when a `model_urls` entry differs, the
  Annotations tab says the results may differ, and the new record has the
  new URL. Birds and bats' Regenerate runs each stage in its record, in
  turn, apart from the Call detection tab's results, and makes the boxes
  from them as the tab does. It is not offered for a set with
  `unfinished: true`.
- A record belongs to the annotations whose `created_at` equals its
  `made_at`. A record with no such annotations is dropped on save.
- Unknown keys in a record are kept. A record the app cannot read is kept
  and shown without Regenerate.
- Values are in the units of the rate in `sample_rate_hz`. Regenerate is
  not offered while the file is read at another rate.
- The format version did not change for this: versions from 0.5.494 keep
  the list, and older ones drop it.
- Code: `src/kept/`.

## 3. Rules

1. **D** (2026-12-23) Settings apply in one fixed order, and each level states
   only the keys it changes:

   ```
   the format's defaults  →  settings  →  scene  →  shot  →  action
   ```

   A setting that no level states has the format's default, whatever the app
   was showing before the scene was applied.

   The format's defaults belong to the `version` number, so a scene gives the
   same result on every computer. For version 4 they are the values in the
   Default column of `docs/settings-inventory.md` at the time version 4 is
   released, and they do not change after that.

   **P** An action comes last. A video export with `hear: {channels: mono}` is
   mono in every shot, and each shot keeps its own mode, because the action
   does not state a mode.

2. **P** A scene never refers to another scene, and a shot never refers to
   another shot. There is no inheritance to define and no cycle can exist. To
   reuse a scene, the user duplicates it.

3. **P** A scene never contains annotations. It picks them from `annotations`
   by tag or by id (section 5.4). Editing an annotation changes it in every
   scene that picks it. Because no copies exist, the app never has to ask
   "this is used in 5 places, make a copy?".

4. **P** `show` and `hear` have the same keys wherever they appear: in
   `settings`, a scene, a shot, an action, and in an annotation's existing
   `play` key. An annotation's `play: {mode: heterodyne, freq_hz: 45000}`
   stays valid as written.

5. **P** Seconds and Hz are in the recording's own units, as annotations are
   (after a time-expansion correction that came from the file, before one the
   user set). When the user corrects for time expansion, the app converts the
   numbers in scenes together with the annotations.

6. **D** (2026-12-23) A shared file opens on the scene named in `open_with`.
   Without `open_with` it opens on the plain view. Opening a file applies that
   scene's `show` and `hear` at most. Actions run only when the user presses
   them (section 7).

7. **P** A program that does not know a key keeps it and ignores it. (Built in
   v0.5.494.)

8. **P** Every scene, shot and action has a short `id` that never changes and a
   `name` the user can change. Other parts of the file refer to the `id`.

9. **P** When a later version of the app adds a key, the key's format default
   is the value that gives the same picture and sound as before the key
   existed. The app's own start value can be different. Example: version 4
   will include `smear`, with the default `smooth`. If Smear had been added to
   the app after version 4, its format default would have to be `plain`, or
   every older scene would look different after the update.

10. **P** No key is named `on` or `off`, and no value is a bare `on`, `off`,
    `yes` or `no`. Some YAML readers, such as Python's PyYAML, load those
    words as true or false, also when the word is a key. A switch has the value
    `true` or `false`. When a block of settings has a switch for the whole
    block, that switch's key is `enabled`. A choice of nothing is `none`.

### 3.1 Room to bend the rules later

**D** The rules above keep the first version simple. A later version may need
more reuse, so the format reserves the space for it now. Nothing below is
built; it only stops today's files from getting in the way.

1. **Three kinds of key.**
   - A plain key (`show`, `range`) belongs to the format, now or in a later
     version.
   - A key that starts with `$` is an instruction to the reader, not data.
     None is defined yet. This version keeps such a key and does not act on
     it.
   - A key that starts with `x-` belongs to another program or to the user.
     The format will never define one. (The convention is OpenAPI's.)
2. **Reserved for reuse: `$defs` and `$ref`**, with the meaning they have in
   JSON Schema. `$defs` at the top of the file would hold named `show` or
   `hear` blocks, and `{$ref: "#/$defs/quiet"}` would stand for one. The bend
   that keeps rule 2's guarantee: a `$ref` may point only into `$defs`, and
   nothing inside `$defs` may contain a `$ref`. One level of reuse, and a
   cycle still cannot be written.
3. **Reserved for more than one file: `$include`**, a relative path to another
   file of the project (section 9).
4. **YAML's own anchors and aliases (`&name`, `*name`, `<<`)** are not used.
   A file that has them loads, because the YAML reader expands them, and is
   saved without them. They are the wrong tool here: they depend on the order
   of the file, cannot cross files, and a merge in git can separate an alias
   from its anchor.
5. **Reserved in text values: `{{ }}`.** Only captions and file name templates
   read it (section 6). In any other text value it is kept as written. In a
   caption or a template, literal braces are written `{{ "{{" }}`.
6. **`needs:`**, a list of feature names at the top of the file. A file that
   uses a feature older versions would show wrongly names it here, and a
   version that does not know the name says so before showing the scene. This
   is how glTF (`extensionsRequired`) and PNG (critical chunks) let a format
   grow.
7. **Where each rule could bend, and what must stay true:**

   | Rule | Possible bend | Must stay true |
   |---|---|---|
   | 1. Fixed order of settings | a scene that starts from what is on screen instead of from the defaults (`based_on: current`) | the order is written in the scene, never guessed |
   | 2. No scene refers to another | `$defs` and `$ref`, one level | no cycle can be written |
   | 3. Annotations are never copied | a scene restyles an annotation it picks (colour, label shown or hidden) | geometry and text exist once |
   | 4. One `show` and `hear` shape | `hear.chain`, an ordered list (13.5) | a file using the flat keys keeps its meaning |
   | 6. Actions run only when pressed | a batch run from the command line | never on open, never from a file alone |

## 4. The three cases

The cases are illustrations. Section 4.1 says what they have in common.

### Case 3: "play my 3D view"

```yaml
scenes:
  - id: k3v9
    name: My 3D view
    range: whole
    show:
      view: spectrogram
      freq_hz: [200, 8000]
      three_d: {enabled: true, tilt_deg: 45, height_pct: 40}
      overview: none
    hear:
      mode: time_expansion
      factor: 1.4
      channels: stereo
      noise: {notch: false, reduction: false}
```

Every scene can be applied and played without writing an action for it
(section 5.6). Adding a video export later is one more key and changes
nothing above:

```yaml
    actions:
      - id: yt4k
        name: YouTube 4K
        do: export
        as: video
        format: {width: 3840, height: 2160, fps: 60, codec: h264}
        to: "{{ file }}-3d.mp4"
```

### Case 2: export every frog annotation

```yaml
scenes:
  - id: fr0g
    name: Frogs
    show:
      annotations: "#frog"
    actions:
      - id: fx01
        name: frog export
        do: export
        as: audio
        each: "#frog"                 # one file per annotation that has the tag
        hear:
          mode: direct
          channels: mono
          band_hz: [100, none]        # only the sound above 100 Hz
        format: {type: wav, depth: same_as_file}
        to: "exported/frog-samples/{{ file }}-{{ n | pad(3) }}-{{ species | snake }}.wav"
```

`{{ species }}` is the value of the annotation's `#species=` tag. The 50 boxes are
written once, in `annotations`. Five export formats are five actions of about
eight lines each.

### Case 1: a frog and a bat in the same two seconds

```yaml
scenes:
  - id: fb01
    name: Frog and bat
    show:
      view: spectrogram
      overlays: {detections: false}
    hear:
      mode: direct
    shots:
      - id: s1
        range: {annotation: 558fd75f}          # the box around the frog call
        caption: "A frog calling, at normal speed."
      - id: s2
        range: {annotation: 558fd75f}
        show: {freq_hz: [0, 90000]}
        caption: "The same 2 seconds. The faint marks at the top are a bat."
        play: false                            # hold the picture, no sound
        hold_secs: 4
      - id: s3
        range: {annotation: 9c1e02aa}          # the box around the bat pass
        hear: {mode: time_expansion, factor: 10}
        caption: "The bat, slowed down 10 times."
      - id: s4
        range: {annotation: 558fd75f}
        hear: {mode: heterodyne, freq_hz: 45000, with_direct: true}
        caption: "Both together: the frog as recorded, the bat through a heterodyne detector."
    actions:
      - {id: v1, name: Video, do: export, as: video, to: "{{ file }}-frog-and-bat.mp4"}
      - {id: w1, name: Web page, do: export, as: page, to: "{{ file }}-frog-and-bat/"}
```

A shot's range points at an annotation, so moving the box moves the shot. The
device diagram, map and photos need other files, so that version of the scene
lives in a project (section 9).

### 4.1 What the cases have in common

A scene answers four questions, and an action is a verb applied to the
answers:

| Question | Key | Left out means |
|---|---|---|
| What is on screen? | `show` | the file's `settings`, then the defaults |
| What is heard? | `hear` | the same |
| Which part of the recording? | `range` | the whole recording |
| In what order, with what words? | `shots` | one shot covering `range` |

| Verb | What it does |
|---|---|
| apply | puts the scene on screen and keeps it there until the user leaves it |
| play | applies the scene, plays its range or shots, then puts back what was there |
| export | writes files from the scene: audio, video, a web page, tables, a timeline |

**P** Anything the app can put on screen or play should be savable as a
scene. So the keys of `show` and `hear` must come from one list of the app's
settings (name, type, range, default, unit) that the app itself is built on,
not from a table kept by hand in this document. That list is
`src/setting_table`, built in v0.5.508 (section 14, item 1).

## 5. Keys

`docs/settings-inventory.md` has a proposed key for every setting that can be
in a scene. Sections 5.1 and 5.2 explain the main ones. The inventory also has
the keys for picture levels, clock time, the Flow, Chromagram and Resonators
views, XForm and the band-pass.

### 5.1 `show`

| Key | Values | Notes |
|---|---|---|
| `view` | `spectrogram`, `waveform`, `dots`, `abstract`, `flow`, `chromagram`, `resonators` | the main view |
| `freq_hz` | `[low, high]` or `full` | vertical range |
| `three_d` | `{enabled, tilt_deg, height_pct, see_through_pct, front_opacity_pct}` | tilt 20 to 70 degrees. `height_pct` is how high the loudest sound stands, 5 to 80 % of the spectrogram's height. `see_through_pct` is how far up the kHz range in view the low frequencies are see-through, 0 (off) to 100 %. `front_opacity_pct` is how solid they are at the front edge, 0 to 90 %, 10 when left out. |
| `overview` | `spectrogram`, `waveform`, `none` | what the overview strip shows. `none` hides the strip, which the app cannot do yet. |
| `colors`, `colors_hfr` | a colour map name | `colors_hfr` is used while HFR is on |
| `fft` | `dual`, `adaptive_xs`, `adaptive_s`, `adaptive_m`, `adaptive_l`, or a size | the size is in samples, a power of two from 32 to 8192 |
| `smear` | `plain`, `rose`, `smooth` | only with `fft: dual` |
| `wave` | `{mode, overlay_lr, same_gain, gain_db, below}` | the waveform, in the Wave view and below the spectrogram. `mode` is `simple`, `band`, `triple` or `stacked`. |
| `wave.below` | `{enabled, height_pct}` | the waveform below the spectrogram; height 10 to 75 % of the view's height. Spectrogram, Abstract, Flow and Resonators views. |
| `abstract` | `{hidden, top_khz}` | the Abstract view. `hidden` is a list of the parts that are turned off: `rising`, `falling`, `level`, `clicks`, `textures`. `top_khz` is `15`, `150` or `auto` (150 when more than half of the frequencies in view are above 15 kHz). |
| `picture_in_picture` | `{pulse_close_up, power_spectrum, formants, latent_space, line_drawing, garden, typical_call, line_drawing_style, line_drawing_hidden, line_drawing_added}` | the small boxes over the main view (5.1.1). The first five are `true` or `false`. |
| `annotations` | `all`, `none`, or a tag pick (5.4) | which annotations are drawn |
| `overlays` | `{<overlay id>: true or false}` | ids: `cue_points`, `detections`, `low_gain`, `call_figures`, `voice`, `notch_bands`, `loudest_line`, `bat_book`. Overlays not named keep the value from the level before (rule 1). |
| `detections`, `voice`, `bat_book` | each a block of settings | the settings of the overlay with the same id, such as `bat_book: {species: [...], call_form: ...}` |
| `playhead` | `left`, `centre`, `right` | |

Example: the spectrogram with the waveform below it and two boxes over it.

```yaml
    show:
      view: spectrogram
      fft: dual
      smear: rose
      wave:
        mode: band
        below: {enabled: true, height_pct: 30}
      picture_in_picture:
        pulse_close_up: true
        typical_call: on_top
        power_spectrum: true
```

#### 5.1.1 Picture in picture

- **P** The boxes have their own key, separate from `overlays`. An overlay is
  marks drawn on the spectrogram. A box is a picture of its own.
- **P** The keys are the names on screen, not the names in the code: the code
  calls the Latent space box `map`.
- **P** A scene stores which boxes are shown. It does not store where they are
  or how big they are, because that depends on the window, and on phones the
  boxes are in a strip under the time axis.
- `typical_call` is `beside` or `on_top`: where the Pulse close-up box draws
  the Bat book's typical call. The box draws no typical call when the Bat book
  has none for the species. The app has no setting that hides the typical
  call.
- `line_drawing_style` is `rings_and_traces`, `rings`, `traces`, `strokes` or
  `scope`: what the Line drawing
  box draws.
- `line_drawing_hidden` is a list of the parts that the box's Show menu has
  turned off, in all styles: `rising`, `falling`, `level`, `clicks`,
  `older_lines`, `shapes`, `textures`, `note_lines`, `particles`, `rain_dots`,
  `call_gaps`, `slow_beats`. The default is an empty list. `double_image` and
  `split_rings` are older words for `call_gaps`, used up to v0.5.605, when
  separate calls were drawn as two rings.
- `line_drawing_added` is a list of the parts that came after v0.5.605 and are
  turned on: `tone_or_noise`, `frequency_colours`. The default is an empty list,
  so an older scene opens without them, as it looked when it was saved.
- The Latent space box needs BirdNET. The Line drawing box needs BirdNET+ V3.0
  (section 7), and so does the Abstract view.

**P** The Source layers overlay is only in development builds, so its keys
(`show.overlays.source_layers`, `show.source_layers.detail`) are in the
inventory but are not part of the format until the overlay is in a released
version.

### 5.2 `hear`

| Key | Values | Notes |
|---|---|---|
| `mode` | `direct`, `heterodyne`, `time_expansion`, `pitch_shift`, `zero_crossing` | as `play` today |
| `freq_hz`, `factor` | a number or `auto` | the main value of the scene's mode, as `play` today. Heterodyne has `freq_hz` (the carrier). Time expansion and pitch shift have `factor`. Zero crossing has `factor`, a number only. |
| `het` | `{carriers, range_hz, spacing_hz, comb}` | heterodyne only. `carriers` is 1 to 5 or `comb`. `range_hz` is one number, the range either side of a carrier. `comb` is `{band_width_hz, edge_hz, heard_low_hz, step_hz, left_to_right}`. |
| `ps` | `{offset_hz}` | pitch shift only: Hz added after the division |
| `then` | `{pitch_shift: n, time_expansion: n}` | the pitch shift and time expansion added after the scene's mode. Both are factors; 1 is no change. |
| `band_hz` | `[low, high]`, or `none` | band-pass. `none` in place of one edge leaves that side unfiltered: `[100, none]` is a high-pass at 100 Hz and `[none, 20000]` a low-pass at 20 kHz. |
| `band_pass_follows`, `formants` | `hfr_band`, `locked` or `formants`; `{picks, width_hz, gaps}` | with `formants`, the band-pass has a band around each formant in `picks` (numbers from 1 to 4) and moves with it. `width_hz` is 100 to 3000. `gaps` is what is heard where no formants are found: `last_band`, `silence` or `all_sound`. The formants are those that `show.voice` measures. |
| `hfr_mark_hz` | a number, or `none` | the peak in the power spectrum that `hfr_band_hz` was set around, drawn as a line in the band. Inside `hfr_band_hz`. Default: `none`. |
| `channels` | `stereo`, `mono`, `left`, `right`, `difference`, `stereo_mix`, a pair `[a, b]`, or one channel number | channel numbers start at 1, as in `generated`. Also changes the picture. |
| `gain` | `{mode, db, peak_from}` | `mode` is `none`, `manual`, `peak` or `agc` |
| `noise` | `{notch, reduction, reduction_strength}` | `notch` and `reduction` are `true` or `false`; strength is 0 to 2. Uses the file's `noise_profile`. |
| `with_direct` | `true` | **N**: also play the 1:1 sound, averaged with the mode's output |

#### 5.2.1 Auto values

**P** A key whose control in the app has an Auto takes `auto` or a number.

- `auto` means the app works out the number when the scene is applied, from the
  recording and from the scene's own settings, such as its HFR band. It never
  uses what was on screen before. When a formula needs the lowest bat
  frequency, it uses the recording's `lowest_bat_hz` or the format's default,
  not the user's own setting. So the same scene on the same recording gives
  the same number on every computer.
- A number turns Auto off for that key only.
- Saving the current view as a scene writes `auto` for each control that is on
  Auto, and the number for each control that is not.
- The formula behind each `auto` belongs to the format version, like the
  defaults (rule 1). When the app gets a better formula, that is a new format
  version, and the app keeps the old formula for older files. This is the cost
  of the proposal.
- The other way, storing the number that Auto gave when the scene was saved,
  was not chosen: a scene copied to another recording would keep a number that
  was worked out for the first one.

### 5.3 `range`

`whole`, or `[start_secs, end_secs]`, or `{annotation: <id>}`.

### 5.4 Picking annotations

A pick is a string of hashtags in the syntax the app already uses for tags.
An annotation matches when it has all of them:

```yaml
annotations: "#frog"
each: "#call #species=Litoria_ewingii"
```

A list of ids also works: `annotations: {ids: [558fd75f, 9c1e02aa]}`.

**N**: "either of these tags" and "without this tag" are not in this draft.

**N**: boxes that belong to one scene only, such as an arrow drawn for a
presentation. Proposal: an ordinary annotation with the tag `#scene=<scene id>`
is drawn only in that scene.

### 5.5 Shots

A shot has `id`, an optional `name`, `range`, optional `show` and `hear` (which
change only the keys they state, for that shot), `caption`, `play`
(default `true`) and `hold_secs`. The caption is Markdown, limited to what the
app's Remarks field already accepts (no HTML).

A scene with no shots is one shot covering the scene's `range`.

**P** How the app writes shots (the next version to build):

- A scene gets `shots` when it gets its second shot or its first caption. The
  scene's own `show` and `hear` stay as they are then. Each shot states every
  key in which it differs from them, also when the shot's value is the format's
  default. Saving a change to one shot therefore never changes another.
- A shot always states its own position: `show.time_secs`, and `range` when
  there is a selection. It does not take these from the scene.
- A shot plays its `range`. With no `range`, it plays the time on screen.
- `play: false` and `hold_secs` have no control in the app yet. A file that has
  them keeps them.
- A caption is plain text for now. Literal braces are written as in rule 5 of
  section 3.1.
- When two copies of a file are merged, the shots of a scene stay together with
  the rest of the scene: the copy that was changed last is kept whole.

**P** The picture and the sound change at once between two shots: no pan, zoom
or fade.

Two more keys are ideas for later and are not in the first version: `move` on
a shot (13.2) and `controls` on a scene (13.7).

**N**: whether a shot can show two things side by side.

### 5.6 Actions

| Key | Values |
|---|---|
| `do` | `apply`, `play` or `export` |
| `as` | for an export: `audio`, `video`, `page` (a web page with the shots and a player), `annotations` (Annota-JSON), `labels` (13.6), `timeline` (13.8), `upload_pack` (**N**: file plus metadata for iNaturalist, xeno-canto, Wikimedia Commons) |
| `each` | a pick: one output per matching annotation. Without it, one output for the scene. |
| `show`, `hear` | changes for this action only |
| `format` | depends on `as`: for audio `{type, depth, normalize_dbfs}`; for video `{width, height, fps, view, codec, audio_codec}`, where `view` is `fixed` or `scrolling` |
| `to` | a file name template (section 6) |

A video export in 3D needs no key of its own: the action uses the scene's
`show.three_d`, or states its own.

**D** (2026-12-23) A video of a scene has the picture-in-picture boxes and the
waveform below the spectrogram when the scene shows them. (The app's own MP4
export draws both since v0.5.574, when the main view shows them.)

**N** The app's MP4 export does not draw overlays other than annotations and
source layers. Either the export learns to draw them, or the app lists what
the video leaves out before the export starts.

**D** Every scene has the actions Apply and Play without writing them. A
written action with `do: apply` or `do: play` is a variant with its own name
and changes, such as "Play slowed down" with a different `hear`.

### 5.7 Applying a scene, and getting back

**D** Applying a scene is temporary. What the user had before comes back when
they leave the scene, and a Play action puts it back by itself when playback
ends or is stopped. None of this is in the file: it is how the app behaves.

**P** The model:

- The app has the user's own settings. An applied scene sits over them. The
  user's own settings are not changed while it is there.
- At most one scene is applied. Applying another replaces it. There is no
  stack of scenes.
- An applied scene ends in one of two ways: **Close scene** (the user's own
  settings come back) or **Close scene and keep these settings** (what is on screen
  becomes the user's own settings). **Save changes** writes a change into the
  scene and the scene stays applied.
- Applying and leaving are each one step of Undo.
- The app already does a small version of this: an annotation's "Play with"
  setting changes how that one annotation plays and nothing else.

**D** (picked by the owner on 2026-12-23 from three mockups; the other two
were a player with the controls hidden, and one tab per scene) The scene bar:

- While a scene is applied, a violet bar with the scene's name and **Close
  scene** replaces the "Overview" row above the View and Hear controls, and
  the backgrounds of the View and Hear bars are violet too.
- All controls stay on screen. A scene sets every control (rule 1), so no mark
  separates controls that the scene set from others.
- A control that the user changes gets a violet outline, and the bar shows
  **Save changes** and **Undo**. The change is lost if the scene is closed
  without saving it.
- While the scene plays, the bar shows which shot is playing, and the shot's
  caption is under the picture.

**P** The rest of the screens, from a second mockup:

- With no scene applied, the "Overview" label is a **Scenes** button. Its menu
  lists the recording's scenes and has "Save these settings as a scene", which
  saves at once, applies the new scene and puts the cursor in its name in the
  bar.
- The scene's name in the bar opens the same list, with "Rename scene",
  "Delete scene", "Save as a new scene" and "Close scene and keep these
  settings" below it.
- **Play scene** in the bar plays the scene's shots from the first one. The
  app's own Play button still plays the recording from the play position, with
  the scene's settings. While a scene plays, both buttons stop it.
- On screen a shot is called a part ("Part 1 of 3").
- The caption of the part on screen is under the picture also when the scene is
  not playing, so the picture keeps its size when Play starts.
- Closing a scene with an unsaved change shows a notice with **Reopen scene**,
  which applies the scene again with the change in it.
- A shared file opens with its scene applied (rule 6), so it opens with the
  bar on screen.

**D** (picked by the owner on 2026-12-23) The parts of a scene are in a row
under the picture, with the caption above the row. A **List** button opens the
same parts as a list at the side, or in a sheet on phones, for long scenes. (The
third mockup had the parts as bars over the overview.) When the last part has
played, playback stops and that part stays on screen.

**P** The rest, as drawn in `../batchi-extras/ui-mockup/play-scene-2026-12-23/`
(the owner saw the pictures and said to build them):

- **Add part** saves the settings and the time on screen as a new part after
  the one on screen, opens it, and puts the cursor in its caption. If the part
  on screen has an unsaved change, the change goes into the new part and the old
  part stays as it was saved.
- A scene with one part and no caption has no row: **Add part** is in the scene
  bar. The row and the caption appear with the second part.
- Each part in the row has its number, the time it plays and its mode
  ("2  0.3–1.6s  TE ×10"). Pressing it opens the part. The open part has a menu:
  "Move left", "Move right", "Duplicate part", "Delete part".
- The **List** button is there when the parts do not fit in the row. The list
  has each part's whole caption, and parts are dragged to another place in it.
  While the list is open at the side, the row is hidden.
- **Save changes** and **Undo** in the bar are for the part on screen.
- Adding, moving, duplicating and deleting a part and changing a caption are
  each one step of Undo.
- While a scene plays, the bar shows "Part 2 of 3" and **Stop**, and the part's
  button in the row fills as it plays.
- The card "Playback is very quiet" must not cover the caption. On phones it
  does in the place it has now.

**P** A phone held sideways has no "Overview" row. The bar is a thin row at the
top there while a scene is open, and no scene can be opened or saved from that
position (turn the phone upright for the Scenes button).

## 6. Fields in file names and captions

**P** A file name template and a caption can contain fields. A field is a name
in double braces, with optional filters after it:

```
{{ file }}-{{ n | pad(3) }}-{{ species | default("unknown") | snake }}.wav
```

The syntax is Jinja's, but only this part of it: a field name or a quoted
text, then any number of filters from the list below. There is no arithmetic,
no comparison, no condition and no loop, so a field can only insert a value.
The app needs about 100 lines of code to read this, and no library. If a later
version needs more, the same files work with a full Jinja library (13.1).

| Field | Meaning |
|---|---|
| `file` | the recording's file name without its extension |
| `n` | the output's number, starting at 1. File names only. |
| `label` | the annotation's label |
| `species`, `xc:sound_type`, any tag name | the value of that tag on the annotation |
| `scene`, `action` | their names |
| `start`, `end` | the range in seconds |
| `recordist`, `date`, `place` | from the recording's metadata |

| Filter | Result |
|---|---|
| `snake`, `kebab`, `lower` | `Litoria ewingii` becomes `litoria_ewingii`, `litoria-ewingii`, `litoria ewingii` |
| `pad(3)` | a number padded with zeros to 3 digits |
| `default("text")` | the text when the field has no value |

A field with no value and no `default` gives `unknown`. In a file name,
characters that a file system does not allow, and `/` inside a value, are
replaced with `_`. In a caption a value is inserted as plain text, so Markdown
or HTML inside it has no effect. A template with an unknown field or filter is
reported, and its export does not start.

## 7. Files from other people

- A scene holds values and nothing that is run: no scripts, no formulas and no
  conditions. Fields in captions and file names (section 6) insert a value from
  the recording, the annotation or the scene, and can do nothing else.
- Nothing is fetched when a file opens. Pictures are files in the project
  folder, never web addresses.
- **P** Applying a scene never downloads an AI model. When a scene shows
  something that needs a model that is not on the device, the app shows a
  download button in its place. The Latent space box (BirdNET, 67 MB) and the
  Line drawing box (BirdNET+ V3.0, 72 MB) have such a button, but when the
  model is on the device, turning the box on starts it. As of v0.5.579 a scene
  shows each of these boxes only when the user has it on already. The Source
  layers switch does not: turning it on starts a
  55 MB download, so applying a scene must not use that switch.
- Actions never run by themselves. The first time an action from a file runs,
  the app shows the folder it will write to and the list of files.
- A template is a relative path with `/` between folders. A template that
  starts with `/`, contains `..`, a drive letter or `~` is refused. The folder
  it is relative to is chosen by the user when the action runs.
- Limits, so that a bad file cannot hang the app: 200 scenes, 500 shots a
  scene, 50 actions a scene, 10,000 characters a caption. Numbers outside a
  setting's range are moved to the nearest allowed value. A scene or shot with
  a value of the wrong type is skipped and reported, and the rest of the file
  loads.

## 8. Git and merging

- Scenes, shots and actions are lists in the user's order, each item with its
  own `id`, like annotations. Keys are always written in the same order, and
  defaults are left out, so a small change is a small diff.
- Google Drive merge: scene by scene, by `id`. If both sides changed the same
  scene, the later one is kept whole. **N**: merging key by key.

## 9. Recording or project

- **P** A scene in a `.batm` uses one recording and nothing else.
- **P** A project file has the same `scenes` list. In a project a shot can also
  name which recording or timeline it shows (`file:`, `timeline:`), or be a
  still picture (`image:`) from the project folder.
- **P** Shots do not replace timelines. A timeline says when each recording
  plays. A shot says which part of a recording or timeline is shown and how.
- **P** The app offers to make a project at the moment a scene needs a second
  recording or a picture.
- **N** A project keeps its own copy of each recording's annotations today, so
  the same box can exist in the `.batm` and in the project. Scenes make this
  worse. Should a project refer to the `.batm` instead of copying it?
- **N** A project folder on disk (recordings, pictures, the project file) does
  not exist yet; projects are stored inside the app.
- **N** A new extension for project files. `.oversample` is taken (the
  per-folder settings file). Old `.batproj` files would always still open.

## 10. The first version (built, v0.5.578)

**D** (2026-12-23) Save, open, change, rename, delete and close a scene, with
the scene bar (5.7). That is case 3. It has `scenes` with `show`, `hear` and
`range`, and `open_with`. Play scene, captions, shots and actions come later.
The code is `src/scenes/` and `src/components/scene_bar.rs`.

```yaml
version: 4
scenes:
- id: 5413d833
  name: Calls in 3D
  modified_at: 2026-12-23T00:39:39.178Z
  show:
    three_d: {enabled: true}
    time_secs: [0, 3.101333333]
  hear:
    mode: time_expansion
    hfr: true
    hfr_band_hz: [16000, 96000]
    band_pass: auto
    gain: {mode: peak}
  range: whole
open_with: 5413d833
```

**P** What it does where the rules above leave a choice:

- **Version.** A file gets `version: 4` when it gets its first scene, and 3
  again when its last scene is deleted. Files without scenes stay at version 3.
- **Only differences are written.** A setting equal to the format's default is
  left out of the scene. The defaults are in `src/scenes/defaults.rs` and stay
  as they are when the app's own start values change.
- **`modified_at`** is the time of the last change. The Google Drive merge needs
  it (section 8).
- **The position is not a setting.** The position is the time shown
  (`show.time_secs`) and the selection (`range`). Moving the view, zooming in
  time or selecting does not count as a change, and **Save changes** leaves the
  scene's position as it was. The menu item "Save this position in the scene"
  is there when the position on screen differs from the scene's. A selection's
  frequencies are not saved.
- **One mode's values.** A scene has the values of its own playback mode, its
  own call detection method, and the gain for its own HFR state. The others are
  at their defaults while the scene is open.
- **`open_with`** is set with a menu item on the scene, "Open the file with
  this scene". The scene opens once, when the recording is first shown.
  Importing a `.batm` also opens the scene it names, unless the recording
  already had an `open_with` of its own.
- **A scene belongs to its file.** Opening another file, a timeline or the
  mic, and a time-expansion correction, close the scene first.
- **Stored preferences.** Some settings are remembered between sessions. A
  scene does not change the remembered values, unless the user chooses "Close
  scene and keep these settings".
- **Undo.** Saving a change, renaming and deleting are each one step of Undo
  (Ctrl+Z), as changes to annotations are.

**N** Left out of this version:

- The species shown in the Bat book is not in the settings table, so a scene
  does not keep it.
- The Latent space box (section 7).

## 11. How this answers the list of concerns

| Concern | Answer |
|---|---|
| Reuse | Annotations, the noise profile and overlay records are written once and picked by scenes. `show` and `hear` are one structure everywhere. |
| Not repeating 50 boxes | Rule 3. An export format is one action. |
| Cycles | Rule 2: nothing refers sideways. |
| Copy-on-write questions | None, because nothing is copied (rule 3). |
| Future uses | Unknown keys are kept (rule 7); new kinds of export and new `show`/`hear` keys can be added without a new structure; section 3.1 reserves the syntax for reuse; a new key does not change how older scenes look (rule 9). |
| Git and merge conflicts | Section 8. |
| Simple start | No scene is needed for anything the app does today. |
| Redundant data | Scenes store settings, never results. Defaults are left out. |
| Existing formats | YAML, the app's hashtags, Markdown captions, Jinja's field syntax, unit suffixes in key names. |
| Boilerplate | Case 3 is 12 lines. |
| Ambiguity | One fixed order (rule 1); every number has its unit in the key name. |
| Sharing and safety | Section 7. |
| UI to build | Section 10 for the first version. |

## 12. Questions for markup

Answered by the owner on 2026-12-23:

- A setting that a scene does not state has the format's default, not what was
  on screen (rule 1).
- A shared file opens on the scene its author named (`open_with`, rule 6).
- The MP4 export should draw the picture-in-picture boxes and the waveform
  below the spectrogram (5.6).
- An applied scene is shown by a violet bar above the controls, and the controls
  stay on screen (5.7).

Open:

1. The names: scene, shot, action.
2. The **N** items in sections 5 and 9.
3. The proposals for Auto values (5.2.1), the open band edge (`none` in
   `band_hz`, 5.2) and fields in captions and file names (section 6).
4. Section 13: which outside formats are worth building an export for first?

## 13. Outside formats and libraries

Facts checked against each project's own repository and licence on
2026-12-08.

### 13.1 Conditions: Jinja expressions, no scripting language

Fields in file names and captions need no library (section 6). This section is
about a later need: annotation picks that hashtags cannot say ("either tag",
"without this tag", "longer than 0.5 s").

**P** Use `minijinja` (Rust, Apache-2.0, no dependencies, builds to
WebAssembly) for those.

- The app accepts only the text inside `{{ }}` and evaluates each one with
  `compile_expression`. An expression has no loops, no assignment and no file
  or network access, so a template cannot become a program. minijinja has no
  switch that refuses `{% %}` blocks, so the app must split the template
  itself and never pass the whole text to the template renderer.
- `fuel` limits how much work and memory one expression may use.
- Size: at most about 800 KB of WebAssembly before compression (the figure
  for a build with more features than this needs).
- Alternative: CEL (crate `cel`, MIT), which is not Turing-complete by
  specification. It is stronger on conditions and weaker on shaping text.
- Not Lua, not JavaScript, not Faust: each is a full language.
- Naming syntaxes audio people know (beets, MusicBrainz Picard, foobar2000,
  REAPER render wildcards) were considered. None has a maintained Rust
  library except foobar2000's, and each is tied to one program.

### 13.2 The picture moving between shots: no library

**P** Moving from one shot to the next is the app changing its own view
numbers (time range, frequency range, tilt) over time. The keys borrow CSS's
names and values: `move: {duration_secs: 1.5, easing: ease-in-out}`.

### 13.3 Animated pictures in a shot: animated SVG first, Lottie second

A project could place an animation in a shot: a device diagram, an arrow, a
title.

| Format | Made with | Played by | Risk in a file from someone else |
|---|---|---|---|
| Animated SVG (SMIL) | Glaxnimate, Friction, Synfig (all GPL-3.0, all released in 2026) | the browser, no library | none when shown as an image: scripts in an SVG do not run there |
| Lottie (`.json`, `.lottie`) | Glaxnimate, Synfig, After Effects | `lottie-web` light build (MIT), or `dotlottie-rs` (MIT) | some files contain expressions, which are JavaScript. `lottie-web`'s full build runs them with `eval`, and `dotlottie-rs` runs them by default. The app must use a build with expressions off. |
| Rive (`.riv`) | Rive's own editor | Rive's MIT runtimes | files can carry scripts; no formal open specification |

**P** Animated SVG first. Lottie only if SVG proves too limited.

**N** Rive as a layer for the look of an exported page or video (title cards,
caption styles, buttons that animate between states). Checked 2026-12-08:

- A Rive file has artboards, timeline animations and state machines, and the
  host app can set its text, numbers, colours and pictures while it plays
  (the picture is passed as encoded image bytes). The host can advance it by
  its own clock, so it can follow the audio.
- Rive cannot draw a spectrogram. Oversample would draw it and pass it in as
  a picture, or draw it underneath.
- Rive now has a text source form, RML, which its command-line tool compiles
  to `.riv`. The headless build needs a Rive sign-in, is limited to 50 a
  month on the free plan, and adds a Rive splash screen on the free plan. So
  Oversample cannot write `.riv` files by itself in a browser.
- Web runtime: MIT, 0.8 to 1.1 MB compressed. The only build without
  scripting also has no text, layouts or audio.
- Editor: proprietary, needs an account. Paid plans from $9 a seat a month.
  Files exported on the free plan show a Rive splash screen.
- The fitting use: a few templates made once in Rive and shipped with the
  app. A recordist picks one and never opens Rive.

**D** (2026-12-08) Rive is a design to learn from, not an output format.
Section 13.7 lists what to take from it.

MLT XML (the project format of Kdenlive and Shotcut) was also checked as an
export target: both editors open a plain MLT file only as a single clip. An
editable project needs each editor's own extra properties, and MLT does not
run in a browser. OpenTimelineIO (13.4) is the better hand-off.

### 13.4 More than shots can do: export to an editor

**P** Shots stay simple, and a scene exports to formats that video editors and
DAWs open. This is how the app avoids becoming a DAW. Shots are shaped so the
conversion is direct: a shot becomes a clip with a source range, time
expansion becomes a time warp, annotations become markers, captions go in
metadata.

| Format | Opens in | Notes |
|---|---|---|
| OpenTimelineIO (`.otio`, Apache-2.0) | DaVinci Resolve 18 and later, Kdenlive 25.04 and later, Premiere | JSON. Has clips with a source range, markers, transitions, a time-warp effect and free metadata on every object. No usable Rust library; the app writes the JSON. `.otioz` is the same with the media included. |
| DAWproject (MIT) | Bitwig, Studio One, Cubase, Cubasis, n-Track | XML in a zip. Has markers and time-stretch warps. Rust crate `dawproject` (2026). REAPER only through a converter. |
| REAPER `.rpp` | REAPER | Plain text, no official specification. |

**P** These are export only. None is the app's own format, because none can
say what a spectrogram shows.

### 13.5 A chain of processors

**N** `hear` is a fixed set of keys today. If the order of processing ever
needs to be the user's choice, `hear.chain` would be an ordered list of the
app's own processors.

Plugin formats: CLAP (MIT), LV2 (ISC) and VST3 (MIT since October 2025) can
only be hosted by the desktop app. In a browser, WebCLAP is active but has no
licence file, and Web Audio Modules 2 has been at an alpha release since
2023. Faust compiles DSP text to WebAssembly in the browser (LGPL-2.1,
about 7 MB to download): possible, and a large thing to take on.

### 13.6 Tables other bioacoustics tools read

**P** Two tables for `do: export, as: labels`:

- Raven selection table: tab-separated text with the columns Selection, View,
  Channel, Begin Time (s), End Time (s), Low Freq (Hz), High Freq (Hz), and
  any further columns to the right.
- Audacity labels: `start<TAB>end<TAB>label`, then an optional line
  `\<TAB>low<TAB>high` in Hz.

### 13.7 Ideas taken from Rive

| Rive has | Scenes could have | Mark |
|---|---|---|
| Named properties (text, number, colour, picture, switch) that the host sets while the file plays | **Controls**: a scene lists the settings a viewer of the exported page may change, each tied to one `show` or `hear` key. Example: a switch "Noise reduction" tied to `hear.noise.reduction`, a choice "Speed" tied to `hear.factor` with the values 1 and 10. Everything not listed is fixed. | **P** |
| The same properties feeding text in the design | **Fields in captions**: a caption can use the recording's own values, such as `{{ species }}` or `{{ recordist }}`, with the same syntax as file names (section 6). | **P** |
| State machines: states, and transitions fired by a press or a value | Shots are the states and play in order. A caption or an annotation can carry a link to another shot ("Hear the bat"). No general state diagram. | **N** |
| Keyframes with easing between them | Already the plan: a shot is a keyframe of the view, with `move` between shots (13.2). | **P** |
| Events on the timeline that the host answers | A shot can start a sound that is not its own range, such as a short clip under a still picture. | **N** |
| Assets that are either inside the file or referred to and loaded by the host | Project pictures and recordings are referred to by relative path and content hash, as recordings are now. Never embedded in the YAML. | **P** |
| RML: the source is a folder of text files with a small manifest | A project on disk as a folder: one small text file per scene beside the recordings and pictures, so that two people's changes rarely touch the same file. | **N** |
| Components: an artboard nested in another, with its own properties | Not taken. It is the reuse-by-reference that rule 2 leaves out, and Rive needs a "this is used in N places" notion to support it. | **P** |

A controls example:

```yaml
scenes:
  - id: fb01
    name: Frog and bat
    controls:
      - {id: nr, name: Noise reduction, sets: hear.noise.reduction, type: switch}
      - {id: sp, name: Speed, sets: hear.factor, choices: [1, 10]}
```

### 13.8 How a scene maps to OpenTimelineIO, and what MLT adds

OpenTimelineIO describes an edit: which piece of which media file plays when.
An editor that opens a timeline needs media it can play, and no editor plays
a 384 kHz recording or draws a spectrogram. So the export renders one video
file for each shot (the picture and the sound as Oversample plays them) and
writes a timeline that puts those files in order. `.otioz` holds the timeline
and the rendered files in one zip.

| Scene | OpenTimelineIO | Survives in an editor |
|---|---|---|
| scene | `Timeline` with one video `Track` and one audio `Track` | yes |
| shot | `Clip` whose `media_reference` is the shot's rendered file, with a `source_range` | yes |
| `hold_secs` with `play: false` | a `Clip` of a still frame, or a `Gap` on the audio track | yes |
| `move` between shots | `Transition` | as a cross-dissolve; the editor does not know about pan or zoom |
| caption | `Marker` on the clip (name and comment), and a subtitle file beside the timeline | markers yes; subtitles depend on the editor |
| annotation inside a shot | `Marker` with a `marked_range` | yes, without its frequency range |
| time expansion | already in the rendered file; also written as `LinearTimeWarp` with `time_scalar` for reference | the rendered result yes |
| `show`, `hear`, annotation ids, the recording's identity | `metadata: {oversample: {...}}` on each object | kept by editors that keep metadata; ignored otherwise |

What this does and does not give:

- **P** An export, `do: export, as: timeline`, writing `.otioz`. The user finishes
  the piece in DaVinci Resolve, Kdenlive or Premiere: titles, music, a voice
  track, cuts. That is the work Oversample should not grow into.
- **P** Shots keep these shapes so the mapping stays direct: a shot is one
  range of one source, shots do not overlap, and anything between two shots
  is a transition with a duration.
- **P** Not the app's own format. Every time in OpenTimelineIO is a
  `RationalTime` object (a value and a rate), every object carries its schema
  name, and what makes a shot a shot (the spectrogram view, the listening
  mode) would sit in `metadata` where the format gives it no meaning. Case 3,
  12 lines of YAML in section 4, is about 60 lines of `.otio`.
- **N** Reading a timeline back. An edit made in an editor cannot be turned
  into shots again, except for the order and length of the clips.

MLT (Kdenlive's and Shotcut's engine) is a design to learn from for one
thing OpenTimelineIO leaves blank: processing. In MLT a filter is a named
service with properties, attached to a clip or a track with an in and out
point, and a property can change over time with keyframes written as text
(`0=1.0; 25=0.5`). That is the shape `hear.chain` (13.5) should take if it is
ever built, and the keyframe text is a ready-made way to write a setting that
changes during a shot. MLT itself stays out: it is native only, and Kdenlive
opens OpenTimelineIO directly since 25.04.

## 14. Still to design

In the order each one blocks the next.

1. **The list of settings.** The inventory is written:
   `docs/settings-inventory.md` (166 rows, with each setting's name on
   screen, allowed values, default, where it is kept today, and a proposed
   scene key). What it changes here:
   - **The keys in sections 5.1 and 5.2 match the app** since 2026-12-23,
     except `overview: none` and `with_direct`, which the app cannot do yet.
     The app keeps a separate value for each mode. A scene has one mode, so
     `freq_hz` and `factor` are that mode's values, and the other modes have
     the format's defaults while the scene is applied.
   - **Applying by writing the app's state is fragile.** The mode and HFR
     are one choice in two fields, nine kinds of Auto value are recomputed by
     Effects, and a correct apply is a 14-step order (inventory, 5.1).
   - **The app already has the safer model for `hear`.** An annotation's
     "Play with" setting is laid over the app's settings at the moment
     playback parameters are made, and writes no state, so nothing has to be
     restored. A Play action should work the same way. `show` has no such
     place yet: nothing lists what the picture is drawn from.
   - **Per-file and app-wide settings are mixed.** A value a scene writes
     becomes the open file's own, and its linked files', at the next file
     switch. Another reason not to write state when applying.
   - **Built in v0.5.508: `src/setting_table`**, 161 settings in v0.5.574, each with
     how to read and write it, its start value, per file or app-wide, its
     unit and its place in the apply order, and `snapshot` and `apply` on
     top. Its keys are working names, not this format's keys. What running
     it showed:
     - Applying a snapshot taken earlier puts back every setting it writes,
       and matches `FileSettings` exactly with HFR off and on.
     - Only two parts of the 14-step order matter in practice: HFR before
       the mode and the values saved beside it, and each Auto switch before
       its value.
     - A value whose Auto is on is not written, so it does not come back:
       after a round trip the TE and PS factors were 8 where they had been
       10. A scene stores `auto` for such a value (5.2.1), so this matters
       only on leaving: the number the user had must be put back after the
       Auto switch.
   - `FileSettings` (the per-file gain, noise and band-pass settings)
     reads and writes through the table's entries
     (`src/setting_table/file_fields.rs`).
   - Still to do: decide which other lists of the app the table replaces
     (the file-switch Effect, the Reset buttons).
2. **Applying and leaving a scene on screen** (5.7): built in v0.5.578. It
   writes the app's state through the settings table and puts the user's own
   settings back on closing.
3. **Play scene** in the scene bar, and making parts: designed (5.5, 5.7), to
   be built next. The rest of the Scenes menu (save, open, change, rename,
   delete) is built.
4. **Actions on screen**: where they are pressed, where an export writes on
   the web and on the desktop, and what is shown before a file from someone
   else writes anything.
5. **Shots**: a move, zoom or fade between two shots, and controls for
   `play: false` and `hold_secs`. Making and reordering them is item 3.
6. **Annotations that belong to one scene**, and restyling a picked
   annotation (3.1, rule 3).
7. **Projects**: a folder on disk, a project that refers to each recording's
   `.batm` instead of copying it, pictures, the new extension.
8. **The exported web page**: its player, viewer controls, how it looks.
9. **Reuse** (`$defs`), only if real files show the need.
