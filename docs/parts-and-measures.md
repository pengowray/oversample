# Parts and measures

How the sidebar tabs choose which part of a recording they are about, how they
show it, and how results worked out from the sound are kept.

| Module | What it does |
|---|---|
| `src/region/` | Which part of the sound: one choice for all tabs |
| `src/components/part_bar.rs` | The bar that shows and changes it, and its mark on the spectrogram |
| `oversample-core/src/measure.rs` | `Measure`: the form of a calculation on a part, in pieces. `Scan`: the form of a calculation that reads a recording from start to end |
| `src/measure/` | Runs measures and scans, and has the store of their results |
| `src/forget.rs` | Drops everything that was found in a recording when it is closed, gets another sound or is read at another sample rate |
| `src/kept/measured.rs` | Keep and Regenerate for the results of measures |
| `src/part_of.rs` | A part as samples (`PartOf`: `None` is the whole recording), the tag of a set with its part, and lists of parts that are done |
| `src/classifier/parts.rs`, `asked.rs` | Which parts of a recording the classifiers have scored, and which parts Birds and bats was asked for |

## Adding a kind of result

1. The calculation: a `Measure` in `oversample-core`, with a test that its
   pieces give what the whole gives (`measure::testing::run` and
   `run_in_one`). `dsp/psd.rs` and `dsp/pulse_find.rs` have examples. When the
   calculation has to go over the sound in order, with a state, it is a
   `Scan`: see "Scans".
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
| Detected call | The same for the Calls tab's list |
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

The page measures one piece at a time, in slices after the tiles of the main view:
8 ms while the view is still, up to 5 ms after each frame while it moves or
sound plays, less when tiles are missing. A device that draws few frames gives
it at least 15% of the time. While even the coarsest tiles in view are missing,
it gets one slice in 10 frames. Between two slices a piece lets one with a
higher `Priority` go first:

1. `Asked`: the user pressed something and waits for the answer
2. `TabLast`: the only piece still missing in the part the open tab shows
3. `InView`: the pitch strip, in view or about to be played, and what an open
   picture-in-picture box shows
4. `Tab`: other pieces of the part the open tab shows
5. `Ahead`: the pitch strip, later than the view, and what a
   picture-in-picture box can show next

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

### In a worker

A measure with a `WIRE` can have its pieces measured in a worker, so that the page
keeps its time for drawing. `Pulses`, `PulsePictures`, `VoiceOfPart`,
`SpeechOfPart` and `VoiceTrials` have one. The worker
(`src/measure/worker.rs`, `js/measure-worker.js`) runs the app's own WebAssembly
module, which the page sends to it compiled, with a memory of its own: about 9 MB,
and the samples of the pieces it has (17 MB for a voice piece at 256 kHz). It ends
after a minute without a piece.

- A `Wire::short()` piece takes up to some 50 ms and is made in one go. A
  `Wire::long()` piece, such as 6.4 s of a voice, can take a second or more. It
  pauses every 10 ms, so that a short piece goes first, and so does a long one that
  is more urgent (`Priority`). The worker can have one piece from each task.
- While the worker starts, the page measures short pieces itself, and long ones
  wait. Where it can't start, and for a minute after it crashed or was silent for
  10 s, the page measures all of them. The result is the same.
- The page looks every 100 ms whether a piece is still needed. If not, the worker
  ends it at its next pause.
- A piece from the worker is stored as soon as it comes, also while the page
  measures another one.
- To add a measure: serde derives on its `Settings` and `Piece`,
  `const WIRE: Option<Wire<Self>> = Some(Wire::short())`, and a line in `answer`
  (`oversample-core/src/measure/worker.rs`). It is worth it for pieces that take
  a few milliseconds or more and are needed while sound plays. The samples are
  copied to the worker, and the piece is copied back.
- The settings go with each piece. Those of `SpeechOfPart` are the file of its
  network (0.5 MB), which the worker reads again each time.

### Picture-in-picture boxes

The Formants and Pulse close-up boxes use the kept pieces of a recording
(`VoiceOfPart`, `Pulses`): those of the Voice tab, the pitch strip and the parts
"This pulse" and "Pulses". `components/pip/near.rs` says which part `ahead`
measures for a box: up to 10 s round the pointer and in view, or the next few seconds
while the recording plays. While a piece is missing, the box measures the moment
itself, and shows the kept result when it is there. In live sound, and in a
recording that is not complete yet, a box always measures the moment itself (the
picture of a live pulse is made in the worker too).

- `measure::stored` gives the pieces of a part when all are there, and measures
  nothing. `measure::pieces` waits for the missing ones: an MP4 export uses it,
  so that a video never has a first, rougher result.
- The spectrogram of one pulse is a measure too (`PulsePictures`), with one piece
  for each picture. The box first has it made for the next pulse of a playing
  recording, or for the pulses in view while nothing plays (48 at most). It takes
  10 to 40 ms, so a pulse whose picture is not there gets a quick one with one
  FFT window first.

`Sound::read` gives all the samples asked for, or `None`. A calculation never
gets fewer samples than its piece has.

## Bat calls

The in-built detector's calls are a `Measure`, `DetectedCalls`
(`oversample-core/src/dsp/call_detect/pieces.rs`), with pieces of 8 s. Each piece
also reads the 8 s before it, because the detector's noise level and kinds depend
on them. Everything that lists calls gets them from these pieces:

- the detection boxes, the call trains, their Keep and Regenerate, through
  `call_scan::read`;
- the list in the Calls tab, the marks, CSV, its Keep and the MP4 export, through
  `CallsOfPart` (`dsp/call_shape/`). Its pieces are 2 s, because the figures take
  20 times as long as finding the calls, but each searches the whole 8 s piece
  around it. The boxes and the list therefore have the same calls. Measuring never adds, removes,
  joins or splits a call: change the detector for that, and raise `DETECTOR_ID`
  and the number in `CallsOfPart::ID`.

`CallsOfPart` also has sounds under the detector's band, from `pulse_find`. In a
lossy file the search stops at the encoder's cutoff: take the settings from
`call_scan::settings_of` or `call_figures::settings`, which are `None` until the
cutoff is known.

## Scans

A `Scan` reads the sound from start to end, in blocks of 262,144 frames (one
chunk of a streamed file), and can read it more than once. A test must show that the result does not depend on
the blocks (`measure::testing::scan_in_blocks`).

| Scan | Where | Settings | When |
|---|---|---|---|
| Levels, waveform envelopes and Spectrogram overview | `src/level_pass.rs` | None | Every recording that is opened. One made in the app: when it is played 1:1 at more than 48 kHz, for the "Playing 1:1" card |
| Low-gain ADC | `dsp/float_grid/low_gain.rs`, `src/low_gain_scan.rs` | None | Data analysis, Birds and bats, Regenerate |
| Noise and digital signals | `src/classifier/noise_scan.rs` | The part | Birds and bats, Regenerate |
| Encoder cutoff of lossy files | `src/call_scan.rs` | None | Before a lossy file is searched for bat calls |
| Levels for quiet windows | `LevelScan` in `src/classifier/quiet.rs` | The classifier's method | Sound clusters, after a classifier's run |

- `next` says what to read next: which channels, which samples, and how much of
  the progress that reading is. Several results that need the same samples
  belong in one scan, because each scan reads the file again. That is why the
  levels, the envelopes and the overview are one scan: a streamed FLAC, MP3 or
  Ogg file is decoded once for all of them.
- `block` gets the samples of one block and calls `Pace::rest` about every
  millisecond of work. Samples that could not be read are counted in
  `Block::view`.
- `so_far` gives the result of what was read so far. The levels use it: the
  overview fills while the file is read.
- `STAYS` is for small results that need the whole file read again. They are
  in the store until the recording is closed. The levels for quiet windows of a
  long recording take megabytes, so they count for the 96 MB like the pieces.

`Ask::new(sound, settings, progress)` asks for a result, and `Ask::scan` or
`Ask::scan_opened` waits for it. When there is a result, it comes at once. When
the same scan is under way, for example for the tab when Regenerate is pressed,
both get the result of the one reading, and the reading goes on as long as one
of them wants it. A scan that nobody wants any more stops, and what it had
found is dropped. `look` gives what there is of a result, `finished` all
finished results of a sound with their settings, and `going` the progress for a
status line.

Scans have two queues of their own beside the one for pieces
(`measure/queue.rs`): one for the scan that every opened recording gets, and one
for the scans that a tab or a button asks for. In each, one scan is read at a
time, the most urgent first, and between two slices it lets a more urgent one
go first. They do not wait for pieces: a piece works 5 ms after a frame at most
while the view moves, and a scan can use the rest of the time.

The priority of a scan is worked out again at each slice (`Urgency::worked_out`).
It is `Ahead` while another recording is on screen, whatever the caller gave,
and `measure::of_tab` gives `Ahead` while another tab is open. So a search of a
long recording does not hold up the recording or the tab that the user went to.

A slice of a scan (`tile_work::next_scan_slice`) is 12 ms while the view is
still. While the view moves or sound plays it is the time that the frame leaves,
at least 4 ms, and 4 ms while tiles are being computed. Reading a block counts
as part of the slice. Decoding a chunk can take longer than a frame leaves, so
when frames have begun 20 ms too late in all, a scan leaves the next one free.
A tab's scan with the priority `Ahead` works 4 ms between two timers while the
view is still, and 4 ms in 100 while pieces are being measured.

Regenerate can scan any part, so the store can have scans of parts that the tab
did not ask for. Birds and bats shows those of `combined::parts_asked` only.

## The store

One store for the results of all measures and scans. Pieces, and results of
scans without `STAYS`, have 96 MB together, and those used longest ago are
dropped first. The key is the sound (file, rate, channels, and the samples
themselves), the settings, and for a piece its samples.

A recording's results at one sample rate stay when it is read at another one
("Correct for ×10 time expansion"), and are there again when the correction is
removed.

`src/forget.rs` is the only code that drops what was found in a recording:
`closed`, `new_sound` and `new_rate`. It calls `measure::forget_file`, and the
stores that are not part of this. A new store of results for a file needs a
line there, and the file's id in its key, not its place in the list. Pictures
are dropped in `canvas/tile_cache.rs` and `canvas/spectral_store.rs`.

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
| `Extra`, `extra` | What the annotations need from another measure, and how Regenerate makes it again. The voice needs to know where there is speech. `()` for nothing |
| `annotate` | The result as annotations |

With a line in `PROGRAMS` it then has the record, undo, replacing an earlier
set, the settings list, Regenerate with progress and Cancel, Remove, and the
merge of two copies of the file. The tab's button calls
`kept::measured::keep_shown` with the result it shows.

A recording has one set for each part. The tag has the part's samples after
the id (`auto=power-peaks-1@480000-1113600`), and the id alone for the whole
file. The record's `samples` has them too. The record is in section 2.1 of
`scenes-format-draft.md`. `src/power_spectrum.rs` has an
example, and `src/voice/keep.rs` one with an `Extra`.

`part_of::part_of` is the only code that decides whether samples are the whole
file. Use it when you make a part and when you join parts, so that a part from
the first to the last sample has the id of the whole file.

### Classifiers and Birds and bats

They are not measures, and keep their results in `classifier.results`, but
Keep writes the same `samples` and tag for them. Regenerate then reads only
the set's part. The tag of a part of BattyBirdNET begins with
`battybirdnet_<region>`, with an underscore (`part_of::set_id`): the versions
before classifiers had sets of parts read everything after `battybirdnet-` as
the region, and would take the part for a set of the whole recording.

- A run and Birds and bats each have a list of what Analyse was pressed for
  (`Asked`), from the start of the run. A part that was stopped is in it, so it
  is kept as a part, and never as the whole recording. The whole recording
  counts as analysed only when every step has done all of it
  (`combined::analysed`).

- Parts that touch, or that are so near that a window reaches from one into
  the other, make one set (`parts::sets_of`). So each window is in one set
  only. The set's step is the finest one used in it. A set with all windows of
  that step has only those: a window between them, scored to name a bird box or
  at the play position, is left out, because Regenerate would not score it
  (`parts::finished`). When some windows of the step have not been scored, the
  set has all there are, its record has `unfinished`, and the panel says beside
  Keep, and the Annotations tab later, what Regenerate can do with the set.
  Two parts with a gap of a few seconds can have windows end to end over the
  whole recording, but not those of their shorter step in the gap. They stay two
  sets.
- BirdNET+ V3.0 with bird boxes scores a window every 1.5 s to name them. With
  its whole window, 3 s, as the step, the set's step is then 1.5 s.
- A part that is kept later can touch the part of a set that is there already.
  A window or a box over the edge is then left out when the other set has it
  and is of the same channels, in Keep and in Regenerate (`kept/beside.rs`). It
  must be the same window: it reaches into the other set's part, is of its
  step, and has an annotation there. An unfinished set can lack windows of its
  step, so its annotation must have the window's name too. A set from before a
  time expansion correction does not count. Known limit: when the other set is
  replaced, removed or made again later, the window or box that was only there
  is in neither set, until this one is regenerated. A box is left out when the other set's box
  has all of its time but half a second. A longer one is kept whole, so the two
  overlap. A box that the set has already stays in it at a Regenerate. A merge
  of two copies of a file does not look for this: two parts that touch, kept on
  two computers, both have the window over the edge until one is regenerated.
- Keep replaces every set of the same program that has some of the new set's
  sound (`kept::replaced_by`). The panel says so before Keep, also when some of
  the annotations to replace are outside the times that have results. A set
  without `samples` counts as the whole file, also one that an earlier version
  made after "Analyse this part". A merge of two copies of a file has the same
  rule (`cloud/rules/merge.rs`).
- Measured sets do not have this rule: the spectrum of a part is another
  result than the spectrum of the whole file.
- The Annotations tab has the part in the heading of a set ("Birds and bats ·
  6s–12s"), so sets of one program can be told apart. A set of the whole
  recording has only the program's name, but a measured one has "Whole file",
  because it can be beside sets of parts (`kept_set::part_of_title`).

## The tabs

| Tab | With "Auto" | Notes |
|---|---|---|
| Power spectrum | Selection, else whole file | Looks for peaks in the part's frequency range when it has one |
| Voice | Selection, else in view | The strip under the spectrogram and the Formants box use the same pieces (`ahead`) |
| Calls, in-built method | Selection, else in view | The marks over the spectrogram use the same pieces (`ahead`). A selection or annotation of 0.5 s or less with no call in it is measured as one sound (`MarkedSound`) |
| Stereo image | Play position while playing, else selection, else in view | |
| Data analysis | Whole file | See below |
| Calls, other methods | Whole file | See below |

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

The Calls tab has a different `Needs` for the in-built method than for the
others (`region/tabs.rs`). With a classifier, the part filters the lists
(`call_detection_panel/listed.rs`), and Keep says that it includes results
outside the part. While a part is chosen a classifier has the button "Analyse
this part" beside "Analyse whole file"; windows that have been scored are not
scored again. The search behind the in-built method's boxes and trains
always reads the whole recording, in the channel that the list is of
(`channel_choice::searched`). The classifiers and "Birds and bats" read the choice
of the Ch menu (`channel_choice::measured`), and keep the results of each choice.

Until the user picks a method, `detection_method.rs` chooses it for each
recording that is opened: in-built from 96 kHz, otherwise BirdNET+ V3.0, as for
live sound. To set a method for the user, call `detection_method::pick`.

The bar is left out where the tab works without a
part: with the mic on, and in a timeline (`Needs::works_without`).

"Birds and bats" has the button too, and then every step keeps to the part:

| Step | In a part |
|---|---|
| In-built detector | Reads from 3 s before the part to 1 s after it, and keeps the calls with some of the part. A train of calls that goes on outside the part has only its calls in the part |
| Noise scan | Reads 10 s more on each side. The noise floor and the usual level come from short pieces of the whole recording (`content_top::sample_plan`), so that wind that lasts longer than the part is found |
| Low-gain ADC | Left out: the test needs samples from the whole recording |
| BirdNET+ V3.0, BattyBirdNET | Score the windows with some of the part, and the windows that name a bird box which reaches out of it |
| BirdBox | Reads 60 s more before the part, because a window's picture depends on the sound before it, and looks only at the windows of the part |

- The detector and the noise scan read each part on its own, as it was asked
  for (`Scans::parts`). A second part leaves the first one's results as they
  are. Parts that touch are one set in Keep (`Scans::sets`).
- Parts that together are the whole recording count as the whole: nothing is
  scanned again, and "Analyse this part" goes.
- "Analyse whole file" after a part does not score the part's windows again.
  The detector and the noise scan do read the recording from its start.
- A whole Analyse with a longer step than a part had removes the part's
  windows between those of the longer step, so that the whole recording has
  one step.
- When "Analyse this part" was stopped, the panel says so while some of what is
  listed was asked for and has no results (`part_way` in `combined.rs` and
  `parts.rs`), and the button is there again. Another part that is finished does
  not get that line.
- One line under the settings says how much of the recording a part's run reads
  (`ClassifierState::run_part`), and after it how much has results:
  "Results for 6.3 s of the 20 s recording.", or "Results for 6.3 s of this
  13 s part." when that is only some of the part (`call_detection_panel/coverage.rs`).
  The length is that of the parts, not of the windows, which reach out of them.
  For a part that has no results the line is "This part is not analysed."
- A bird that BirdNET+ V3.0 names in a window over the edge of the part is
  listed by "Birds and bats" only when the window heard it in the part
  (`Score::heard`), or, when that is not known, when no box with its name says
  that it was outside (`birds_in_part` in `call_detection_panel/combined.rs`).
- Nothing under the progress moves when a run starts or ends, or during it. The
  progress is over the buttons and the settings line, and both always have their
  room (`parts::action_block`). A text that changes there keeps the width of its
  longest value (`progress_text.rs`, `steady_text`), and the bar's share is of
  all passes of the run or of the step. Only a press changes how many buttons
  and lines there are. The scrollbar has its room from the start.
- What the detector found in a part stays in the store while another recording
  is open, or other settings are used, as long as there is room for it.

## Not part of this

- The classifiers' results (`classifier.results`, `embeddings`, `boxes`) and
  the percentiles made from them. A worker scores the windows, not the main
  thread in slices. Analyse and playing the recording
  both add windows to one run, while a scan has one producer. Choosing another
  region changes the scores of all windows from the stored embeddings, without
  the model (`classifier::rescore`), while the result of a scan never changes.
  The windows must not be dropped to make room, because scoring them again
  takes seconds to minutes. Their key is `run_key`, and `src/forget.rs` drops
  them with everything else.
- The frequencies and times of the sounds that BirdNET+ V3.0 names
  (`classifier/sound_boxes.rs`). They are measured on the main thread, from up to
  30 s of samples for each stretch of windows with the same class. Which
  stretches there are changes with each window that is scored, and a stretch is
  measured again only when its windows, or the times or frequency bands it is
  heard in, have changed. It could become a `Measure` with the stretch as its
  part.
- The clusters of windows (`components/sound_groups.rs`). They are made from the
  embeddings, not from the sound, and belong to a run. The levels that say which
  windows are quiet are a scan.
- The peaks for the gain (`audio/peak.rs`). They are measured only while nothing
  plays, so that the gain does not change during playback.
- The classifiers' runs and their progress. A model runs in a worker of its
  own and takes seconds or minutes, so it does not need the turns that `queue`
  gives to work on the main thread, and it has Stop where a measure pauses.
- `AppState::call_detection` has the detections that the Calls tab
  shows, with their trains and the row that is selected. The list of calls is
  the same one as in the store (an `Arc`), not a copy.
