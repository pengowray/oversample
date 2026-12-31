# What BirdNET+ V3.0's embedding follows, third of a second by third of a second

Work done on 2026-12-23 for a new kind of live visualisation: line drawings
that change shape, colour, detail and motion with what the model hears. To
choose what each part of a drawing should follow, the embedding's principal
components and regions had to be named first.

The prototype is in `prototype/` (`.claude/launch.json` has a `latent-drawings`
server for it). Its 25 recordings are not in git, because most are CC BY-NC-SA:
`tracks.py build prototype` makes them, and `tracks.js` lists their sources and
licences. "10 regions" and the uncommon sounds are drawn by the app's
scripts (`js/line-*.js`, linked into the folder),
"6 axes" by the prototype's own `shapes.js` and `draw.js`.

## A reading every 0.33 s, from the runs the app already makes

The app's embedding is one reading for 3 s of sound. Inside the model it is the
generalised mean (power 6.64, so close to the maximum) of a grid: 1,280 values
x 7 frequency bands x 9 time steps, one step every 0.33 s. Every run computes
the grid (tensor `clamp_4`), so reading it adds no model time.

- A 0.15 s chirp or tone changed the step it was placed in more than any other
  step, in 18 of 18 placements (`steps_check.txt`).
- A step's place in the window changes its reading, whatever the sound (7.4% of
  all variation). `place.py` measures this offset and every script subtracts it.
- Overlapping windows agree about a moment when it falls in their middle steps
  (cosine about 0.6), but not in the two newest steps (0.16 to 0.36). So
  readings here use steps 3 to 7 and average the windows that cover the moment.
- Running the model every 0.67 s instead of every 0.33 s gives nearly the same
  first six axes (correlation 0.90 to 0.96).

## The axes

Principal components of 16,369 moments in 606 recordings (`decode.txt`):

| Axis | Low end | High end | Share of variation |
|---|---|---|---|
| 1 | crowds, static, machines | dawn birdsong | 4.8% |
| 2 | rain, steady hiss | separate sharp sounds | 3.9% |
| 3 | voices, music | insects | 3.1% |
| 4 | running water | crickets | 2.5% |
| 5 | rustles, clicks | whistled calls | 2.2% |
| 6 | low rumble | motors | 2.0% |

The first 12 axes have 27% of the variation, so a drawing made from them shows a
small part of what the model hears.

No axis is a sound measurement. The strongest link to one is 0.49 (rank
correlation, axis 1 with loudness), and part of that is which recordings are
loud: making a clip 12 dB louder or quieter moves no axis at all. All 1,280
values together predict the centre frequency with R² 0.49 and the loudness with
0.37 in recordings that were left out. The slide measured in a real moment can't
be predicted (0.01), but that says more about the measurement: in made sounds the
model tells a rising note from a falling one 98% of the time ("The other layers").

Changing one thing about 90 clips (`alter.txt`; the axis of the first six that
moved most, median clip, in standard deviations of that axis):

| Change | Move |
|---|---|
| 12 dB louder or quieter | 0.00 |
| 1.5 times faster / slower | 0.48 / 0.64 |
| noise 10 dB below the sound / as loud as it | 0.59 / 1.03 |
| echo of 1.2 s | 0.59 |
| played backwards | 0.82 |
| half an octave higher / lower | 0.88 / 0.93 |
| a different clip | 2.02 |

So the axes ignore loudness, react to pitch, speed and noise, and move about
twice as far for a different recording as for the largest of these changes. The
direction of the move differs from clip to clip: the signed medians, in the
first table of `alter.txt`, are at most 0.52.

In the prototype, therefore, the model chooses the kind of line, and the sound
itself sets its size, its pitch position and its fine detail.

## The regions

k-means on the first 12 axes, 10 groups (`regions.txt`): insects; music; rain
and steady hiss; low rumble; clicks and rustles; motors; dawn birdsong;
separate calls; crowds and voices; quiet outdoors. Two halves of the recordings
give groups that agree 0.92. The next moment is in the same region 65% of the
time.

The names are mine, from the recordings nearest each centre and the classes the
model scores highest there. In the prototype the regions give drawings that are
easier to tell apart than the axes do.

## 26 uncommon sounds

The regions and axes describe the common sounds. `more.py` looks for what is
rare: directions on which most moments are near the middle and a few are far
out. It uses 42,866 moments of 631 recordings (`dense.py more`: up to 10
excerpts spread over each recording), the first 40 components scaled to the
same spread, independent components (FastICA) and k-means with 60 groups. Each
search was repeated on two halves of the recordings. 42 directions were found
by both halves and had at least 6 recordings far out (`more.txt`).

They were named from spectrograms of the 12 recordings furthest out
(`sheet.py`) by AI agents: two named each direction without seeing the other's
answer, and a third settled the names. The two agreed on 40 of 42. Nobody has
checked the names by ear. `listen.py` makes a page for that (`listen.html`):
6 clips of each, the 3 furthest out and 3 others that the app would give the
name, with a field for a better name. 26 directions are used:

| Id | Direction | What is furthest out |
|---|---|---|
| `chords` | P22 | Wood Thrush song: several flute-like notes at once |
| `two-notes` | P23 | Black-capped Chickadee's two level whistles |
| `slides` | P3 | Northern Cardinal's sliding whistles |
| `caws` | P44 | American Crows, far away |
| `talking` | D5 | one person talking close to the microphone |
| `rising` | D26 | Eastern Towhee's calls and song |
| `music` | P6 | music with a beat (6 recordings) |
| `low-whistle` | P38 | Tufted Titmouse's repeated low whistle |
| `machines` | P10 | motors and other machines |
| `whistle-buzz` | D34 | White-crowned Sparrow: a level whistle, then a buzz |
| `night-insects` | P35 | insect bands at 4 to 9 kHz that do not stop |
| `hiss` | P42 | snakes hissing |
| `water` | P20 | running water |
| `falling` | P50 | Ovenbird's steep falling notes |
| `clatter` | P13 | shopping malls: knocks over a crowd |
| `rasping` | P1 | grasshoppers: rows of noisy pulses |
| `chirps` | P15 | cricket chirps, 2.5 to 5 kHz |
| `squeaks` | P47 | single notes at 8 to 15 kHz: shrews, hummingbirds |
| `high-buzz` | P2 | bush-crickets: pulses of noise over 8 kHz |
| `frogs` | P52 | trilling frogs |
| `cricket-trill` | P54 | one narrow insect band without a gap |
| `rustling` | P30 | rustling and crackling |
| `click-bursts` | P39 | short bursts of clicks |
| `wind` | P34 | wind and low rumble |
| `level-whistles` | D9 | Black-throated Green Warbler song |
| `long-hiss` | P48 | insects: noise from 5 kHz up, in strokes of 0.25 to 1.5 s |

Left out: 11 that are background noise or a pause between sounds, 4 that are
weaker versions of one of the 26, and one without a clear meaning.

A direction's value is 0 at the 97th percentile of all moments and 1 at the
99.5th, so the values say how uncommon a moment is and can be compared. At
least one is over 0 in 58% of moments, two in 25%.

The names describe the sound, not the species: the bird directions rest mostly
on one site (BirdSet POW, Pennsylvania, or HSN, California), some of them maybe
on a few birds, and other species with a like song get the same value.

## The other layers

Everything above reads the last layer. The model has 6 stages before it, and a
run computes them all, so reading one adds no model time. `layers.py` compares
them (`layers.txt`), each read the same way with a linear fit and scored on
recordings that were left out.

| | 1st | 2nd | 3rd | 4th | 5th | 6th | last |
|---|---|---|---|---|---|---|---|
| one cell | 21 ms | 42 ms | 83 ms | 167 ms | 167 ms | 333 ms | 333 ms |
| a 3 ms click is spread over | 85 ms | 169 ms | 250 ms | 333 ms | 667 ms | 1 s | 1 s |
| real sounds, R²: centre frequency | 0.72 | 0.72 | 0.73 | 0.75 | 0.76 | 0.64 | 0.18 |
| real sounds, R²: tonality | 0.63 | 0.64 | 0.64 | 0.68 | 0.68 | 0.57 | 0.17 |
| real sounds, R²: pulses, 8 to 25 a second | 0.45 | 0.50 | 0.50 | 0.52 | 0.50 | 0.38 | 0.11 |
| made sounds, R²: length of a note | 0.28 | 0.41 | 0.60 | 0.59 | 0.69 | 0.74 | 0.61 |
| made sounds, right: rising or falling | 0.97 | 0.99 | 0.99 | 0.99 | 1.00 | 1.00 | 0.98 |

- **The 2nd and 3rd stages hold strokes.** `patterns.py` groups their cells: a
  click, a level line, a line going up or down, the start of a note, a patch of
  noise. The 4th also has groups for stacks of harmonics (voices) and for the
  holes that MP3 compression leaves.
- **A drawing can be made from them.** `strokes.py` reads from each cell of the
  2nd stage whether a line, a click or noise is in it, and a line's height and
  slope. It is fitted on made sounds only, and draws real recordings
  recognisably. It finds 96% of the lines that are about as loud as the
  background (`strokes.txt`). For a line's direction it is no better than
  ordinary image processing on the spectrogram (right 98% and 99% of the time).
- **The last layer says when a species is heard.** With one recording in the
  first half of the 3 s and another in the second half, the class scores of the
  0.33 s steps put each species in the right half in 99% of 1,200 cases,
  insects, frogs and mammals included. "When a species is heard" below has the
  rule the app uses.
- **The 4th stage has textures.** `textures.py` reads from each of its cells
  whether a plain tone, a stack of harmonics, pulses or noise is in it, and
  whether a sound starts there. On made sounds each kind is right in 97 to 99%
  of cells, and 98% of the starts are found (`textures.txt`). The 5th stage reads
  the same sounds about as well, but a click there is spread over twice the time. On real
  recordings, checked by looking at 12 spectrograms: speech reads as stacks and
  noise, crickets as pulses, and steady background noise as nothing. Running
  water reads as pulses.

`python bundle.py layers` writes both readings to `v3-layers.bin` (4.5 KB), and
`oversample-ipc/src/layers.rs` uses them in the app. `python bundle.py check`
compares the app's readings with the scripts'.

## When a species is heard

`times.py` puts a sound of 0.4 to 1.5 s, of which the model is sure, at a random
time into 3 s of something else, and scores its class in each of the 9 steps
(`times.txt`, 994 windows):

- The step with the highest score is in the sound in 99% of windows.
- Steps with a score within 2 of the highest (before the sigmoid) are in the
  sound in 91% of cases. With the whole window as the answer it is 34%.
- Those steps cover 46% of the sound, so they say where a species is heard, not
  where its sound starts and ends.
- The first and last step of a window are right in 66% and 46% of cases, so
  they are marked only when one of them has the highest score.

So the app keeps the 3 s windows, marks the steps in the row above the
spectrogram, and measures a box's start and end from the sound: `estimate_heard`
in `oversample-core/src/dsp/sound_box.rs` finds the most prominent sound at the
marked steps, in place of the most prominent one in the window.

## At which frequencies a species is heard

The box of a quiet frog in a loud pond was often round the insects, because they
are more prominent at the same times. `clamp_4` has 7 frequency bands, and the
last layer can be run on each of them. `bands.py` cuts 76 sounds of insects,
frogs, mammals and a few others out of recordings, with all other frequencies filtered out,
and puts them in other recordings, so their frequencies and times are known
(`bands.txt`, 988 windows; the model still names the sound in 363).

- The bands are not equal. The highest one hears about 5 to 15 kHz. The second
  is never the one that changes most, whatever the sound. The others hear 3 to
  6.8 kHz, 1.9 to 4.2, 1.3 to 2.7, 0.5 to 2 and up to 0.9 kHz. These ranges
  overlap, and are a little wider than where tones change each band most.
- The band with the highest score for the class has some of its sound in all 363
  windows, and its loudest frequency in 92%. Four ways to read it give the same
  answer. The rest are sounds with two or more loud parts.
- With a louder background at other frequencies, the box has the sound's loudest
  frequency in 91% of windows when it is chosen by the bands, against 73%
  without them. When the sound goes on through the whole window it is 96% against
  60%. In quiet noise the boxes are the same ones.
- A simpler rule was tried, without the bands: prefer the sound that is louder at
  the marked steps than at the others. With a single call the box has the loudest
  frequency in 85% of windows. When the sound goes on through the whole window it
  is 76%.
- Looking for the sound only in the bands cuts off sounds that reach over their
  edges, so that is done only where nothing else is found there.
- In 279 windows of recordings as they are, 82 boxes are other ones. The list in
  `bands.txt` has them: tree crickets move from 7 to 15 kHz down to 3 kHz, and toads
  from over 7 kHz to under 1. 7 of them (6 trains, a coyote) have no box now: theirs
  were between 3 and 15 kHz, and nothing stands out where the bands heard them.
- In 93 of those windows the range of the species is known from another recording.
  The middle of the box is in that range in 72%, against 57% without the bands.

So when the best class of a window scores 0.05 or more, the worker runs the last
layer once more, on the bands averaged over the marked steps, and marks the bands
within 4 of the best one (before the sigmoid; 0 to 6 give nearly the same). The
box is round the sound that is loudest in a marked band and stands out most there.
9% of the windows have no such sound. In a loud pond this is the usual case: the
bullfrog's call and the insects over it are found as one sound that is loudest at
5 kHz. Then the box is round the part near the bands of a sound that reaches into
them, or else round what stands out when only the bands are looked at. In those
windows the box has the loudest frequency in 94%, against 82% when it is round
the most prominent sound. For results without marked bands, the box is chosen as
before.

A louder sound beside a band can leave a thin edge of its own in the band. An edge
is loudest where it touches the louder sound, so it is not taken for the call
(`is_edge` in `oversample-core/src/dsp/sound_box.rs`). Two other rules for this were
tried: taking the sound that stands out most in the bands, wherever it is loudest,
and the same with those that are loudest elsewhere counted for less. Both made
narrow boxes of crickets in the real recordings too wide.

The second run adds about 15 ms to the 320 ms of a window (native, on a busy
computer, `v3_timing` in `birdnet-worker/src/v3.rs`). It is not measured in the
browser.

Hardly measured: named sounds such as engines and trains. Only two vehicle sounds
could be cut out. In the recordings as they are, 16 of their boxes are other
ones or gone, and all of the others are lower.

## Bird boxes on other animals

Just-Bird, which finds the bird boxes, also marks crickets and frogs. Such a box has no
bird's name ("Bird sp."). `bird_boxes.py` compares rules that hide it
(`bird_boxes.txt`). The app hides one when BirdNET+ V3.0 names another animal in a
window over it, and such an animal is the best match of each of the box's own
windows (`is_other_animal` in `src/classifier/boxes.rs`).

- In 179 recordings of animals, 241 of 404 boxes without a name are hidden. Some
  of them are on real birds in the background.
- In mixtures of a marked bird and an animal, 316 of 430 on the animal are hidden,
  and 102 of 190 on the bird. That is 10% of all 980 boxes on birds there: those
  with a bird's name stay. The mixtures have only animals that the model names on
  their own, and half of the birds are ones it is not sure of, so other recordings
  lose fewer. In a second set, with animals and birds taken as they came (94
  pairs), it was 45 of 89 on the animal and 13 of 48 on the bird, 3% of all boxes
  on birds.
- The best bird of a hidden box is still in the list, as a low match.

## Limits

- Axes 1, 3, 4 and 7 differ mostly between recordings (15 to 24% of their
  variation is within a recording). They say which kind of recording is playing
  more than what changes inside it.
- The dawn birdsong region and the high end of axis 1 come mostly from one data
  set (BirdSet POW, Pennsylvania), so they may partly follow its recorder.
- The music region comes from 11 recordings.
- The model hears up to 15 kHz. In files with a sample rate of 64 kHz or more,
  the app also removes sound above about 15 kHz from the drawing, unless HFR is on (see
  "Bats and other high sound").
- A file can be read ahead. A microphone can't: the newest usable step ends
  0.67 s before the newest sound, and the model's run time comes on top.
- The GPU gives slightly different embeddings from the CPU (cosine 0.98 or more
  on 16 windows). The fits used the GPU, the prototype's readings the CPU.

## In the app

The Line drawing box (Overlays menu, "Picture in picture") uses these readings
while a file plays or is paused, or the microphone is on:

- `bundle.py` writes `v3-moments.bin` (121 KB): place offsets plus mean, 12 axes,
  10 centres, the traits and movement of `inside.py`, and the 26 directions of
  `more.py`. Run it again after any of these scripts.
- `birdnet-worker/src/v3.rs` runs the last layer as a model of its own. The rest
  gives the embedding, `clamp_4`, whose 7 bands of each step it reduces
  (`run_steps`), and the two earlier layers `add_550` and `add_1260`.
- `oversample-ipc/src/moments.rs` turns a reading into a place, and that into
  58 values: the regions' shares, two traits for each region, the place on the
  two directions of movement, and the 26 uncommon sounds.
- `src/classifier/moments.rs` chooses which windows to read, ahead of the play
  position, and averages the readings of a moment.
- `js/line-*.js` draw, and measure the details below in the sound itself. The
  top of `js/line-drawing.js` says what is in each file. `js/line-marks.js` has
  a shape for each uncommon sound. Its list,
  `MARKS` in `moments.rs` and `MARKS` in `bundle.py` have the same ids in the
  same order; a unit test compares them.
- `ForVideo` in `src/components/pip/drawing.rs` draws the box in an MP4 export.
  A drawing depends only on its moment, so the video has the same pictures as
  the screen, and going back to a moment draws it as before
  (`e2e/line_drawing.spec.ts`). Loudness is shown against the quietest and
  loudest parts of the 5 s before the moment.
- The text under the drawing names the mean reading of each whole second. A
  name for each reading changed 104 times a minute in the prototype's 25
  recordings, too fast to read; with the mean it is 24.
- The text names the uncommon sound that stands out most, at 0.3 or more. The
  line follows the region, so the region is named too ("rain and steady insect
  noise") where the uncommon sound is rarely in it: less than 10% of its moments
  (`python bundle.py regions`). "Faint outdoor noise" is never named beside an
  uncommon sound. Both are named in 1.6% of the seconds in the
  recordings used here, and an uncommon sound in 40%.

### People and music, and the box without BirdNET

The model has one class for all music, and hears it in most talking. In 30
audiobooks the text said "music" in 52% of the seconds and "people" in 32%.
`SoundModel::Players` (`research/small-models/README.md`), which comes with the
app, has 24 tags, and `tell_apart` in `oversample-ipc/src/moments.rs` moves the
shares of people and music by its "Speech" and "Music". The table has the
seconds in which the text names each (`oversample-ipc/examples/talk_music.rs`,
79 recordings of 20 s):

| Recordings | People, before and after | Music, before and after |
|---|---|---|
| reading aloud | 32% → 88% | 52% → 0% |
| talking with music behind it | 5% → 83% | 90% → 67% |
| songs | 1% → 1% | 90% → 90% |
| tunes | 0% → 0% | 89% → 88% |

The mark "one person talking" is only ever lowered by it, not raised. Notes are
left out where someone talks without music (`talks` in `js/line-music.js`).

Without BirdNET on the device, `from_tags` makes the regions' shares from the
tags: a colour and a kind of line, but no traits, movement, uncommon sounds,
strokes or textures. In the recordings above and 15 of animals and weather it
gives the same first region as the model for speech, music, a canary, crickets,
frogs, rain and a car. For wind, a squirrel and distant birds it mostly gives
the quiet region, which the text then doesn't name.

### Bats and other high sound

With HFR on, on a band above 15 kHz, the model gets the sound 10 times slower. Its names
are then of the slower sound: a bat is "animal calls", "insects" or "trilling frogs".

- **Playback about 3 times slower or more** (TE): the drawing has the slower sound too, with
  the usual axis, 100 Hz to 15 kHz, which is 1 to 150 kHz of the recording.
- **Normal speed, and live sound**: the drawing is in real time, with an axis from 1 to
  150 kHz. A spectrum of 10 ms is then the highest of 3 to 8 short ones, because a call of
  2 ms can lie between two of them. A line of Traces, which stands for 1/9 s, and a figure of
  Scope, for 1/20 s, have the loudest spectrum in that time, of the sound over 8 kHz: with
  wind louder than the calls, most lines had no call. Each spectrum is in one line and one
  figure.

In real time each 1/3 s is 10 steps of the slower sound. Reading them all would take 6 windows
for each second, 2.3 times as long as the sound lasts in a browser on a desktop computer (one
window: 0.39 s). `src/components/pip/drawing/bats.rs` reads one for each 1/3 s, the one with the
loudest sound above 12 kHz, and none where it is quiet: 1.6 to 2.9 windows a second in three
recordings of a serotine, a horseshoe bat and a Nathusius' pipistrelle. Loud is 7 dB or more over
the background of the last 4 s, without digital silence before the first sound. A live moment waits until the last
window that can have it is whole: when it was read at once, a later window often had louder
sound, and about a third of the calls had no reading. A moment's reading is the mean of that window's steps, weighted
by how loud each is, with the quiet region in place of what is missing to a loud sound. It has
the two surest strokes at most, because more are only short dashes. Without BirdNET, loud
sound is "animal calls", and the text says nothing.

### The five styles

| Style | What it draws |
|---|---|
| Rings + Traces (first) | Rings with the shape of the region and the uncommon sounds, and Traces with the frequencies over time. Rings are above Traces |
| Rings | One closed line for each moment, the newest inside |
| Traces | A line across the frequencies for each moment, the newest in front |
| Strokes | The last 3 s with time across and frequency up: the 2nd stage's lines (rising pink, falling cyan, level white) and clicks (gold). Textures of the 4th stage are drawn in grey at the sound's own partials, pulses and noise |
| Scope | The sound against itself a moment earlier |

The Abstract view, a kind of spectrogram in the app's main view, has the same
strokes and textures as Strokes, on the recording's own time and frequency axes
(`js/line-strokes.js`). It has no particles, and no part is drawn as older than
another. For sound above 15 kHz the model gets the recording 10 times slower.

The earlier layers also add to Rings and Traces: a stack of harmonics gives a
thin line beside the line for each of the sound's partials over the lowest (as
far from it as the partial is higher, and as strong), pulses break it, noise
roughens it, and the start of a sound is a short line across it. With "Tone or
noise" on, pulses and noise change the ring's line only where the sound is quiet:
where it is loud, the ring has the sound's own frequencies. In Traces each is at its own frequency, and the
2nd stage's strokes lie over the tops of the lines. Scope uses none of them.

### What the details of each shape follow

The region chooses the kind of line. Nothing in a line is random: its details
come from the sound of the same moment, or from where the reading lies.

| Region | Line | From the sound | From the two traits |
|---|---|---|---|
| insects | teeth | number: pitch; height: loudness at that time, so chirps are bunches of teeth | lean of the teeth; place of the second strand |
| music | 5 strands, and an outline inside the ring with a corner for each note name that sounds, 4 at most (C at the top): the surest notes, then the lowest | a strand for each of the 5 strongest partials: humps from its frequency, height from its level | turn of the strands against each other |
| rain | a thin line with dots around it | a dot for each drop: a sudden sound in one of 20 frequency bands. Its place along the line is its time (Traces: its frequency), its distance its frequency (Traces: how sudden it is), its size how sudden it is | how far the dots spread |
| rumble | one thick bend | 2, 3, 4 and 5 humps for the 4 octaves from 100 Hz, each as high as its octave's share | turn of the humps against each other |
| clicks | spikes | a spike for each click, at its time (Traces: at its frequency). Height: loudness and suddenness; width: frequency; slope behind it: how slowly it fades; a part that points inwards: how many frequencies it has | height of the line between the spikes |
| motors | cog | a tooth for each throb, as deep as the throb | space between the strands |
| dawn | 4 ribbons | each ribbon follows one frequency band | drift and height of the ribbons |
| calls | one line that fades in the silence between calls, more the larger this region's share, so each call is an arc of its own (Rings). In Scope the figure fades in the silence | the call's pitch curve; the gaps are where the sound is quiet | roughness |
| crowd | 7 crossing lines | each line follows one frequency band of the voices | how close together the lines are |
| quiet | a thin line | a small bump where something is heard | |

With "Tone or noise" on, this line is on the rings only where the sound is quiet.
Where it is loud, the ring has the sound's own frequencies. They follow the large
bends of the line, and the pulses of the sound give them the shape of three regions
(`pulseShape` in `js/line-styles.js`, `pulses` in `js/line-sound.js`): a pointed tooth
for each pulse of an insect, a cog with a flat top for each throb of a motor, and a
spike for each click. A pulse is a rise and fall of 3 dB or more in the loudness of
2 ms steps. Its tooth is at the pulse's own time, as long as the pulse, and higher the
more dB the pulse is over its sides, up to 24 dB. The newest tooth grows as its pulse
fades. The region's share in the reading
says how much of the shape there is. So a steady tone has no teeth, also when the
reading says "insects". In 0.33 s of a Large Conehead's song there are 29 pulses, and
29 teeth.

A region's first trait also turns its colour by up to 11 degrees of hue. Traces
draws at most 4 of a region's lines, and Scope only the first.

For all regions, an older line (Rings, Traces) lies to the side by how far the
reading has moved since, so a steady sound gives rings with one centre and a
changing one a trail. Scope turns by the same movement. The strands come apart
while the reading moves.

### What the uncommon sounds add

The region's line stays. The two uncommon sounds with the highest values each
add a shape on it, in a lighter version of the line's colour, so the colour
says which region and the shape which uncommon sound. A shape is fainter near 0
and fades out as a third one comes near it, so nothing jumps when they change
places. Rings and Traces also show the shapes of the moments before, fainter.

Each part of a shape is something in the sound: `chords`, `two-notes`,
`slides`, `whistle-buzz`, `falling` and `level-whistles` follow the pitch of
the frequency that stands out over 800 Hz (its bends drawn 3.5 times as large
as they are); `clatter`, `rustling` and `click-bursts` have a part for each
click, `water` and `squeaks` for each sudden sound in a frequency band,
`rasping`, `chirps` and `long-hiss` for each pulse, `caws`, `talking`,
`low-whistle` and `rising` for each syllable; `night-insects` has a ring for
each band that goes on.

### Slow beats

The rings swell and shrink together with 2 to 8 sounds a second, such as
syllables or one call after another (`slowBeat`). It is measured in the
loudness of the 2 s before the moment, over 120 ms at a time: how far its
autocorrelation comes up again at 120 to 500 ms. An even beat gives 2 and
sounds at uneven distances 0.8; under 0.7 the rings stay still. The size
changes by 10% at most. How fast the loudness turns ends it between 8 and 9.5 a
second: the autocorrelation comes up again at two of the faster beats, too.
Faster beats are the teeth of the cog and the shiver of
the particles. In the 9 s recordings used for the particles, the canary has a
beat over 0.3 in 15% of the time, music 6%, speech 5%, nightjar and bullfrog
4%; rain, the typewriter and the otter have none.

### Tone or noise

The drawing is of the sound itself: a tone gives a long line, and noise gives short
pieces or loose dots.

- **Rings** (`heardPaths` in `js/line-parts.js`): the peaks of each 10 ms spectrum,
  16 at most, each joined to the peak it goes on as in the next spectrum (`peaks`
  and `links` in `js/line-sound.js`). The angle is the time. The distance is the
  frequency over or under the pitch of the last quarter second, so a steady tone is a
  circle and a rising one goes outwards. A piece is as strong as its peak's part of
  the sound and the loudness of its 2 ms. A peak that is in one spectrum only is a
  dot at that spectrum's loudest 2 ms. The region's line is drawn only where the sound
  is quiet. Where it is loud, the lines of the peaks are drawn instead, with the large
  bends of the region's line and the teeth, cogs or spikes of the sound's own pulses.
- **Scope** (`orbit`): a line where the figure comes near itself one wave before or
  after, and a dot for each sample of the sound, 120 at most, where it doesn't. The wave is as long as fits
  the whole figure best.
- **Traces** alone: at each frequency the line is as strong as its peak has gone on
  (`heldAlong`): fully if the peak goes back over the whole 1/9 s, or as far back as the
  sound does, or has most of the sound, as a call has from its start. A peak of noise lasts 20 to 30 ms, so the line is faint there. Over it are
  the tips of all peaks of every second spectrum in the 1/9 s (`looseTips`), each at its
  own frequency and height. Those of a tone lie on the line, and those of noise lie
  loose around it. A bird stays a solid line while the hiss beside it breaks up. In
  Rings + Traces only the rings show tone or noise.

Strokes is without it: noise is dots there.

### Frequency colours

The strongest frequencies have the colours of the app's frequency flags
(`RESISTOR_BANDS` in `oversample-core/src/canvas/colors.rs`): red for 2 to 3 kHz,
orange for 3 to 4, and so on. The colour goes by the last digit of the kHz, so 12 to
13 kHz is red again. Below 1 kHz there is no flag, and the line keeps the region's
colour. For high sound ("Bats and other high sound") each 10 kHz has a colour, as in the
spectrogram: red for 20 to 30 kHz, and the region's colour below 10 kHz. On a ring the stronger a piece is, the more it has of the colour. Without
"Tone or noise" the ring's line has the colour of the strongest frequency at each
time. In Traces only the tip of a clear peak has it. Scope has the colour of the
strongest frequency of the moment (`strongest`), fainter the nearer another flag's
share is to it, so it does not switch between two that are equally strong. The colours here are lighter than the flags, for thin lines
on a dark ground.

### The Show menu

Each part of a drawing can be turned off (`LinePart` in `src/pip/mod.rs`,
`shows` in the script). The menu has the mark and the colours of each part, so
the drawings have no key of their own. In a box of 235 px or less it has the
styles too. What is off is off in all styles and in
an MP4 export. The line of the moment itself has no switch.

### Particles

Small shapes that come off the 2nd stage's strokes (`born` in
`js/line-parts.js`; the shapes are in `js/line-particles.js`). A particle
starts at a peak of the spectrum on a stroke, at most 3 for each 10 ms, moves
with the line it came from, and fades half a second after its frequency stops
sounding. In Rings + Traces a particle is in one of the two: clicks, sudden
starts and pulses around the rings, where the angle is the time, and tones,
harmonics, noise and the rest on the traces, along the frequencies. In Strokes
they are faint and stay close to the newest strokes. Scope has none. A small box
(under 290 px on its shorter side) has at most one for each 0.2 s and each 1/16
of the frequency axis, or they cover each other. It is the first one there
(`markFew`), chosen where the particles start: a choice by where they are now
would make some of them blink.

| Of the particle | From the sound |
|---|---|
| shape | the texture that the 4th stage has most of at that time and frequency: rings in each other for harmonics, bars for pulses, specks for noise, a star for a sudden start. Without one: a ring where the wave repeats, else a dot |
| parts of the shape | number of harmonics (2 or 3 rings), speed of the pulses (2 to 5 bars), width of the noise, how sudden the start is |
| colour, way it goes | the stroke. Rising: ahead of its ring, or to the right on the traces. Falling: behind its ring, or to the left. Level: along the ring. Click: straight out |
| size | loudness, and larger for lower sounds |
| speed | how suddenly the sound comes up at that frequency |
| distance from the stroke | how far the peak is from the stroke's own frequency, so noise is a wider cloud |
| shiver | the regular beat in the loudness, 9 to 100 a second, shown 6 times slower |

`particles/` has the measurements behind this, and `render.cjs`, which draws
the box from what the app gave it for a recording.

### Traits and movement (`inside.txt`)

A trait is one of the two directions that a region's moments spread along most,
in standard deviations from the region's mean. "Agree" compares the directions
of two halves of the recordings: 1 is the same direction.

| Region | Trait 1, from low to high | Agree | Trait 2, from low to high | Agree |
|---|---|---|---|---|
| insects | lower to higher pitch | 0.99 | tonal to fast pulses | 0.72 |
| music | dense, loud music to single struck sounds | 0.73 | dark and tonal to bright | 0.38 |
| rain | loud and splashing to faint and wide | 0.85 | not used | 0.87 |
| rumble | lower to higher | 0.93 | fainter to louder | 0.78 |
| clicks | steady water or rustling to separate clicks | 0.87 | not used | 0.42 |
| motors | steady to uneven | 0.50 | not used | 0.55 |
| dawn | few and far birds to many and close ones | 1.00 | harmonic to loud and high | 0.99 |
| calls | close and abrupt to far and long | 0.97 | tonal to less tonal | 0.96 |
| crowd | one voice to many people | 0.60 | separate voices to a steady murmur | 0.68 |
| quiet | uneven to faint and steady | 0.99 | not used | 0.99 |

The words are the measurements that go with each direction most (`inside.txt`),
and most of those links are weak (rank correlation 0.2 to 0.6). Traits below
0.7 only set the space between strands, their turn and the hue.

Movement is the place on the two directions that sounds move along most inside
a recording. They hold 26% and 17% of the movement and are the same in both
halves of the recordings (1.00). The first goes with loudness (0.40); no
measurement here explains the second.

## Running it

Python with torch and onnxruntime, `OMP_NUM_THREADS=1`. Data goes to
`~/.cache/oversample-research/latent-decode` (about 800 MB). In this order:

| Script | What it does |
|---|---|
| `expose_grid.py` | writes a copy of the model with the grid as an output |
| `extract.py birdset`, `extract.py mixed` | runs it over the recordings and measures the sound of each step |
| `steps_check.py > steps_check.txt` | checks that steps line up with their moment |
| `place.py` | offsets of the 9 places in the window |
| `dense.py` | averaged readings of 1,333 excerpts of 9 s |
| `decode.py > decode.txt` | axes, and what each follows |
| `regions.py 10 > regions.txt` | regions |
| `inside.py > inside.txt` | traits inside each region, and movement |
| `dense.py more`, `more.py > more.txt` | the uncommon sounds |
| `sheet.py DIR PART` | spectrograms of the moments furthest out on each |
| `layers.py expose`, then `layers.py blur`, `known`, `real`, `when` (`layers.txt`) | what each layer holds |
| `patterns.py DIR` | pieces of sound that one cell of a middle layer answers to |
| `textures.py fit > textures.txt`, `textures.py draw OUT.png FILE:START:TITLE` | textures read from the 4th or 5th stage |
| `times.py > times.txt` | when in a window a species is heard |
| `bands.py clips DIR`, then `sounds`, `read`, `cases`, `real`, the test its notes name, `report DIR > bands.txt` | at which frequencies a species is heard, and the boxes that gives |
| `bird_boxes.py run`, `sounds PROGRAM`, then `bird_boxes.py > bird_boxes.txt` | which boxes without a bird's name to hide |
| `strokes.py fit > strokes.txt`, `strokes.py draw OUT.png FILE:START:TITLE` | a drawing read from the 2nd stage |
| `alter.py > alter.txt` | moves when one thing about a clip changes |
| `bundle.py`, `bundle.py layers` | the app's `v3-moments.bin` and `v3-layers.bin`; `bundle.py check DIR` compares the worker's readings with these scripts |
| `tracks.py look`, `tracks.py build prototype` | picks and writes the prototype's clips and `tracks.js` |

The recordings are not in this repository. Some (Sonniss, commercial music) may
not be shared; the prototype has none of those.
