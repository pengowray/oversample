# Scenes in `.batm` and `.batproj` (draft for markup)

Status: draft, 2026-12-08. No code reads or writes any of this yet.

Working names: **scene** (a saved way to show, play and export a recording),
**shot** (one step of a scene), **action** (a saved export). The names are not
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
annotations: [...]          # as now. Every annotation exists once, here.
noise_profile: {...}        # as now
settings: {...}             # P. This recording's own show/hear settings. Optional.
overlays: [...]             # P. Generated marks the user kept: what made them, with which settings.
scenes: [...]               # P. Each scene: show, hear, range, shots, actions.
open_with: <scene id>       # P. The scene a shared file opens on. Optional.
```

`settings`, `overlays`, `scenes` and `open_with` are all optional. A file
without them behaves as it does today.

## 3. Rules

1. **P** Settings apply in one fixed order, and each level states only the keys
   it changes:

   ```
   the format's defaults  →  settings  →  scene  →  shot or action
   ```

   The format's defaults are listed in this spec and belong to the `version`
   number, so a scene gives the same result on every computer.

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

6. **P** Opening a file applies a scene's `show` and `hear` at most. Actions
   run only when the user presses them (section 7).

7. **P** A program that does not know a key keeps it and ignores it. (This
   needs the "keep unknown fields" change, which is being built now.)

8. **P** Every scene, shot and action has a short `id` that never changes and a
   `name` the user can change. Other parts of the file refer to the `id`.

## 4. The three cases

### Case 3: "play my 3D view"

```yaml
scenes:
  - id: k3v9
    name: My 3D view
    range: whole
    show:
      view: spectrogram
      freq_hz: [200, 8000]
      three_d: {on: true, tilt_deg: 45, height: 1.2}
      overview: false
    hear:
      mode: time_expansion
      factor: 1.4
      channels: stereo
      noise: {filter: false}
```

In the app: Scenes menu, "My 3D view", Play. Adding a video export later is one
more key and changes nothing above:

```yaml
    actions:
      - id: yt4k
        name: YouTube 4K
        export: video
        format: {width: 3840, height: 2160, codec: h264}
        to: "{file}-3d.mp4"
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
        export: audio
        each: "#frog"                 # one file per annotation that has the tag
        hear:
          mode: direct
          channels: mono
          high_pass_hz: 100
        format: {type: wav, depth: same_as_file}
        to: "exported/frog-samples/{file}-{n:03}-{species:snake}.wav"
```

`{species}` is the value of the annotation's `#species=` tag. The 50 boxes are
written once, in `annotations`. Five export formats are five actions of about
eight lines each.

### Case 1: a frog and a bat in the same two seconds

```yaml
scenes:
  - id: fb01
    name: Frog and bat
    show:
      view: spectrogram
      overlays: {calls: false}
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
      - {id: v1, name: Video, export: video, to: "{file}-frog-and-bat.mp4"}
      - {id: w1, name: Web page, export: page, to: "{file}-frog-and-bat/"}
```

A shot's range points at an annotation, so moving the box moves the shot. The
device diagram, map and photos need other files, so that version of the scene
lives in a project (section 9).

## 5. Keys

### 5.1 `show`

| Key | Values | Notes |
|---|---|---|
| `view` | `spectrogram`, `waveform`, `dots`, `flow`, `chromagram`, `resonators` | the main view |
| `freq_hz` | `[low, high]` | vertical range |
| `three_d` | `{on, tilt_deg, height}` | |
| `overview` | `true`, `false` | the overview strip |
| `colors` | a colour map name | |
| `fft` | `auto`, `dual`, or a size | |
| `annotations` | `all`, `none`, or a tag pick (5.4) | which annotations are drawn |
| `overlays` | `{<overlay id>: true or false}` | overlays not named keep their own setting |
| `playhead` | `left`, `centre`, `right` | |

### 5.2 `hear`

| Key | Values | Notes |
|---|---|---|
| `mode` | `direct`, `heterodyne`, `time_expansion`, `pitch_shift`, `zero_crossing` | as `play` today |
| `freq_hz`, `factor` | number | the mode's main value, as `play` today |
| `then` | `{pitch_shift: n, time_expansion: n}` | the shift and stretch added after a mode |
| `band_hz` | `[low, high]` | band-pass |
| `high_pass_hz`, `low_pass_hz` | number | |
| `channels` | `mono`, `stereo`, `left`, `right`, or a list of channel numbers | |
| `gain` | `{mode: auto or manual, db: n}` | |
| `noise` | `{filter: bool, notch: bool, denoise: 0 to 1}` | uses the file's `noise_profile` |
| `with_direct` | `true` | **N**: also play the 1:1 sound, averaged with the mode's output |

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

**N**: how the picture moves between two shots (cut, pan, zoom), and whether a
shot can show two things side by side.

### 5.6 Actions

| Key | Values |
|---|---|
| `export` | `audio`, `video`, `page` (a web page with the shots and a player), `annotations` (Annota-JSON), `upload_pack` (**N**: file plus metadata for iNaturalist, xeno-canto, Wikimedia Commons) |
| `each` | a pick: one output per matching annotation. Without it, one output for the scene. |
| `show`, `hear` | changes for this export only |
| `format` | depends on `export`: for audio `{type, depth, normalize_dbfs}`; for video `{width, height, codec}` |
| `to` | a file name template (section 6) |

## 6. File name templates

Two candidates. The examples in section 4 use the first; section 13
recommends the second.

**A. Braces with a format** (written for this app, about 100 lines of code).
Borrowed from Python's and Rust's format strings: a name in braces, and an
optional format after a colon.

**B. Jinja expressions** (the `minijinja` library):
`{{ file }}-{{ n | pad(3) }}-{{ species | default("unknown") | snake }}.wav`.
The fields are the same as in the table below. Only `{{ }}` expressions are
accepted; `{% %}` blocks (loops, conditions, includes) are refused.

| Field | Meaning |
|---|---|
| `{file}` | the recording's file name without its extension |
| `{n}`, `{n:03}` | the output's number, starting at 1; `03` pads with zeros to 3 digits |
| `{label}` | the annotation's label |
| `{species}`, `{xc:sound_type}`, any tag name | the value of that tag on the annotation |
| `{scene}`, `{action}` | their names |
| `{start}`, `{end}` | the range in seconds |

Formats: `snake` (`Litoria ewingii` becomes `litoria_ewingii`), `kebab`,
`lower`, and zero padding for numbers. A tag the annotation does not have gives
`unknown`. Characters that a file system does not allow are replaced with `_`.

## 7. Files from other people

- A scene holds values and nothing that is run: no scripts, no expressions,
  no formulas.
- Nothing is fetched when a file opens. Pictures are files in the project
  folder, never web addresses.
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

## 10. The smallest first version

"Save this view as a scene" in a Scenes menu, a list of scenes, press one to
apply it, rename, delete, "Update from the current view". That is case 3, and
it needs `scenes` with `show`, `hear` and `range` only. Actions come second,
shots third.

## 11. How this answers the list of concerns

| Concern | Answer |
|---|---|
| Reuse | Annotations, the noise profile and overlay records are written once and picked by scenes. `show` and `hear` are one structure everywhere. |
| Not repeating 50 boxes | Rule 3. An export format is one action. |
| Cycles | Rule 2: nothing refers sideways. |
| Copy-on-write questions | None, because nothing is copied (rule 3). |
| Future uses | Unknown keys are kept (rule 7); new `export` kinds and `show`/`hear` keys can be added without a new structure. |
| Git and merge conflicts | Section 8. |
| Simple start | No scene is needed for anything the app does today. |
| Redundant data | Scenes store settings, never results. Defaults are left out. |
| Existing formats | YAML, the app's hashtags, Markdown captions, Python/Rust format strings, unit suffixes in key names. |
| Boilerplate | Case 3 is 12 lines. |
| Ambiguity | One fixed order (rule 1); every number has its unit in the key name. |
| Sharing and safety | Section 7. |
| UI to build | Section 10 for the first version. |

## 12. Questions for markup

1. The names: scene, shot, action.
2. Rule 1: should a scene start from the format's defaults plus `settings`
   (the same result everywhere), or from whatever the app is showing when it is
   applied (fewer keys, different results)?
3. Should a shared file open on a scene (`open_with`), or always on the plain
   view with the scenes listed?
4. The **N** items in sections 5 and 9.
5. File name templates: A (braces, home-made) or B (Jinja expressions)?
6. Section 13: which outside formats are worth building an export for first?

## 13. Outside formats and libraries

Facts checked against each project's own repository and licence on
2026-12-08.

### 13.1 Text and conditions: Jinja expressions, no scripting language

**P** Use `minijinja` (Rust, Apache-2.0, no dependencies, builds to
WebAssembly) for file name templates, and later for annotation picks that
hashtags cannot say ("either tag", "without this tag", "longer than 0.5 s").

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

**P** Two more `export` kinds for annotations:

- Raven selection table: tab-separated text with the columns Selection, View,
  Channel, Begin Time (s), End Time (s), Low Freq (Hz), High Freq (Hz), and
  any further columns to the right.
- Audacity labels: `start<TAB>end<TAB>label`, then an optional line
  `\<TAB>low<TAB>high` in Hz.

### 13.7 Ideas taken from Rive

| Rive has | Scenes could have | Mark |
|---|---|---|
| Named properties (text, number, colour, picture, switch) that the host sets while the file plays | **Controls**: a scene lists the settings a viewer of the exported page may change, each tied to one `show` or `hear` key. Example: a switch "Noise filter" tied to `hear.noise.filter`, a choice "Speed" tied to `hear.factor` with the values 1 and 10. Everything not listed is fixed. | **P** |
| The same properties feeding text in the design | **Fields in captions**: a caption can use the recording's own values, such as `{{ species }}` or `{{ recordist }}`, with the same expressions as file names (13.1). | **P** |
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
      - {id: nf, name: Noise filter, sets: hear.noise.filter, type: switch}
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

- **P** An export kind, `export: timeline`, writing `.otioz`. The user finishes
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
