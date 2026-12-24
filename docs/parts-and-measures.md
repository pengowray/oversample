# Parts and measures

How the sidebar tabs choose which part of a recording they are about, how they
show it, and how results worked out from the sound are kept.

| Module | What it does |
|---|---|
| `src/region/` | Which part of the sound: one choice for all tabs |
| `src/components/part_bar.rs` | The bar that shows and changes it, and its mark on the spectrogram |
| `oversample-core/src/measure.rs` | `Measure`: the form of a calculation on a part, in pieces |
| `src/measure/` | Runs measures and caches their pieces |
| `src/kept/measured.rs` | Keep and Regenerate for the results of measures |

## Adding a kind of result

1. The calculation: a `Measure` in `oversample-core`, with a test that its
   pieces give what the whole gives (`measure::testing::run` and
   `run_in_one`). `dsp/psd.rs` and `dsp/pulse_find.rs` have examples.
2. A panel that calls `measure::follow` and draws `Following::shown`, or a
   strip that calls `measure::ahead`.
3. For a new sidebar tab: its `Needs` in `region/tabs.rs`. The compiler asks
   for it. The tab then has the bar.
4. To keep results as annotations that can be made again: a `KeptMeasure`
   and a line in `PROGRAMS`. See "Kept results".

The part, its bar, progress, pausing, streamed files, the play position and
the microphone as the part, the cache, and dropping results when the sound
changes all come with these steps.

## The part

`Pick` is what the user chose, `Kind` what a part is, and `Part` the samples:
`start..end` of a `Sound`, with a frequency range when a selection,
annotation, pulse or call has one. `region::find(state, needs)` is reactive
and is the only code that turns the pick into samples. A panel must not read
the selection or the view for this.

| Kind | What it is |
|---|---|
| Whole file | |
| In view | What the main view shows. Its ends move in steps, so a view that follows playback is not a new part with each frame |
| Selection, Annotation | The selection, or the selected annotations |
| Pulse | The newest pulse while the recording plays, else the one that was clicked or stepped to |
| Detected call | The same for the Call detection tab's list |
| Play position | The last moment before it. `Needs::moment_s` says how long |
| Microphone | The newest sound. It cannot be chosen: it is used while the mic is on |

Rules:

- One choice for all tabs. A tab that cannot show the chosen kind shows its
  own choice (`Auto`), and so does "Selection" or "Annotation" with nothing
  selected. The bar then begins its facts with "Auto" and gives the reason
  (`text::why_auto`), and its menu marks Auto.
- "Lock" keeps the exact samples whatever is selected, shown or played. A
  locked part is of one recording, and has no effect while another is open.
  When the user corrects the file's time expansion, it keeps its samples
  (`region::rate_changed`).
- The channels chosen in the bar are for all tabs and files. Where the open
  file does not have them, they count as not chosen (`Needs::view_with`).
- A search that found nothing is remembered with everything it depended on
  (`NoMore`: the channels and the band too).
- The mouse pointer never changes the sidebar's numbers.
- The numbers a panel shows always have the part they are for
  (`Shown::part`), so one part's numbers cannot stand under another's name.
  A panel dims an old result (`Following::is_old`). When another recording is
  opened the result is removed at once: its buttons would act on the new one.
- A closed sidebar measures nothing (`region::shown_part`).
- Pulses are found a piece of the recording at a time around the moment asked
  for. The arrows search on until there is a pulse or the recording ends, also
  from the play position when no pulse is near it. A click or tap on the
  spectrogram chooses a pulse also while the sidebar is closed: on a phone the
  sidebar covers the spectrogram.
- A zero-crossing file has the times of dots and no waveform, so there is
  nothing to measure. The bar says so (`Why::ZeroCrossing`), except in tabs
  that work with such a file (`Needs::zero_crossing`).

Each kind has a name, an icon and a colour in `region/text.rs` and
`css/part-bar.css`. Use them wherever something says what part it is about:
the bar, the mark along the time axis, the picture-in-picture boxes.

## Measures

`Measure::cut` says how a sound is divided. Pieces are counted from the
sound's first sample, so parts that overlap have pieces in common.

- `Edges::Exact`: a part that ends inside a piece gets a piece of its own
  there, and nothing outside the part is read. For sums (a spectrum, levels).
- `Edges::Whole`: whole pieces are measured, and `join` leaves out what is
  outside. For lists of times (pulses, pitch).

`Settings` is what the pieces depend on. `Join` is what only the joining
depends on, so that changing it needs no new pieces. A piece must not depend
on which part was asked for, except through `PieceSound::alone`.

`piece` is async and calls `Pace::rest` about every millisecond of work.

### Running

One piece is measured at a time, in slices after the tiles of the main view:
8 ms while the view is still, up to 5 ms after each frame while it moves or
sound plays, less when tiles are missing. A device that draws few frames gives
it at least 15% of the time. While even the coarsest tiles in view are missing,
it gets one slice in 10 frames. Between two slices a piece lets one with a
higher `Priority` go first:

1. `Asked`: the user pressed something and waits for the answer
2. `TabLast`: the only piece still missing in the part the open tab shows
3. `InView`: the pitch strip, in view or about to be played
4. `Tab`: other pieces of the part the open tab shows
5. `Ahead`: the pitch strip, later than the view

A piece can become more urgent while it waits or is half done
(`queue::Urgency`): when it comes into view, or when another panel needs the
same piece. That panel then waits for it instead of measuring it again, and
the piece is finished even if the panel that began it does not need it any
more. When the part or the view has changed, a waiting piece that is not needed
any more ends, so that the new part does not wait for the old one's turn.

`tile_work::set_playing` and `note_other_view_moved` tell the queue that the
main view moves, for all main views. While the page is hidden there are no
frames, and slices are 30 ms.

`follow` shows a part whose pieces are all there at once. Otherwise it waits
until the part has not changed for 120 ms (300 ms at most), measures from the
part's start, and shows what it has every 500 ms. When the part moves on
during a measurement, as "In view" does while the recording plays, that
measurement is finished and shown first, unless the view has jumped to another
place. After a minute of work on
one part it pauses, and the bar offers "Measure the rest". The play position
and the microphone's sound are measured as one piece, at once, and not kept.
Between two blocks of the microphone the part stays the same but the browser
has newer left and right channels. A panel that reads those tracks
`region.live_tick` (`stereo_image_panel.rs`).

`ahead` measures the pieces in view and then the ones after it.

`Sound::read` gives all the samples asked for, or `None`. A calculation never
gets fewer samples than its piece has.

### The cache

One store for all measures, 96 MB, which drops the pieces used longest ago.
The key is the sound (file, rate, channels, and the `AudioSource` itself), the
settings, and the samples. `measure::forget_file` drops a file's pieces when it
is closed or gets another sound.

## Kept results

The cache is for the session. Keep writes a result into the recording's
`.batm` file as annotations, with a record of what made them, so that they can
be made again after a reload or on another computer.

`KeptMeasure` (`src/kept/measured.rs`) is what a measure needs for this:

| Item | What it is |
|---|---|
| `ID` | The start of the annotations' `auto` tag, with a version number: `power-peaks-1` |
| `TITLE` | The name in the Annotations tab |
| `Saved`, `save`, `load` | The settings as they are in the file. `load` can refuse, with the reason |
| `rows` | The settings with names and units |
| `annotate` | The result as annotations |

With a line in `PROGRAMS` it then has the record, undo, replacing an earlier
set, the settings list, Regenerate with progress and Cancel, Remove, and the
merge of two copies of the file. The tab's button calls
`kept::measured::keep_shown` with the result it shows.

A recording has one set for each part. The tag has the part's samples after
the id (`auto=power-peaks-1@480000-1113600`), and the id alone for the whole
file. The record's `samples` has them too. The record is in section 2.1 of
`scenes-format-draft.md`. `src/power_spectrum.rs` has an example.

## The tabs

| Tab | With "Auto" | Notes |
|---|---|---|
| Power spectrum | Selection, else whole file | Looks for peaks in the part's frequency range when it has one |
| Voice | Selection, else in view | The strip under the spectrogram uses the same pieces (`ahead`) |
| Stereo image | Play position while playing, else selection, else in view | |
| Data analysis | Whole file | See below |
| Call detection | Whole file | See below |

Data analysis has three measures (`oversample-core/src/dsp/data_tests.rs`):

- `Tally`: bit counts, levels and the highest sound. They add up over pieces,
  so a part of any length can have them.
- `Quality`: wSNR, which needs its samples in one buffer, so it is of the
  part's first 15 million samples at most. Its group says so.
- `FileTests`: firmware, low bits, float steps. They are about the file, not
  about a part, and always read the start of the file: 30 s, or less at
  sample rates over 500 kHz and for 32-bit float files with many channels
  (`file_test_samples`). While
  another part is chosen, their groups say what they were measured on.

It reads one channel, never a mix: a mean of two channels has sample values
that are in neither.

The part filters the lists of Call detection
(`call_detection_panel/listed.rs`), and Keep says that it includes results
outside the part. While a part is chosen a classifier has the button "Analyse
this part" beside "Analyse whole file"; windows that have been scored are not
scored again. "Birds and bats" and the in-built detector always read the whole
recording. The bar is left out where the tab works without a
part: with the mic on, and in a timeline (`Needs::works_without`).

## Not part of this

- `level_pass` and `low_gain_scan` read a file once from start to end for
  several readers and have stores of their own.
- The classifiers' results are in `classifier.results`: their windows are kept
  for the session and joined with live readings.
