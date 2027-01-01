# What stands out in a recording: two maps

Made on 2026-12-27, as a first step for a new visualiser. "Salience" here is
what catches attention: sound that differs from the sound just before it. It is
not the NMI score of Nolasco et al. 2026 (arXiv 2606.14662), which is one number
for a feature over a whole labelled data set.

`viewer/` has two pages (`.claude/launch.json`: `salience-maps`, port 21362):
`index.html` plays 15 recordings with their maps, and `features.html` has the
ranked features, the sources and the loom. The clips are not in git, because of
their licences: `python build.py` makes them.

## The maps

- **Surprise**, from the spectrogram: how far the level of each of 96 frequency
  bands is from its mean over the last second, in standard deviations. It is lower
  where all bands within an octave are as surprising.
- **Novelty**, from BirdNET+ V3.0's 2nd or 4th stage: how far the values of a
  cell are from their mean over the last second, compared with the usual distance.
- **Combined**: how far the sound is over its background, times the sum of
  Surprise and the 4th stage's Novelty. Its shapes are those of the spectrogram.

The time to compare with is 0.3, 1 or 4 s. Surprise needs only past sound. The
Novelty here reads windows of 3 s around each moment, so live it would be
different; that is not tested.

## Test: one different note

A note repeats every 0.5 s over a real background and one note is different. The
score is the share of the other notes that a map marks less than the different
one: 0.50 is guessing. 60 sequences for each change, so differences under about
0.1 mean little (`odd.txt`).

| Change | Loudness | Surprise | 2nd stage | 4th stage | Combined |
|---|---|---|---|---|---|
| higher | 0.46 | 0.92 | 0.96 | 0.97 | 0.97 |
| falls instead of rises, or the reverse | 0.57 | 0.54 | 0.72 | 0.80 | 0.83 |
| noise in the same band | 0.67 | 0.40 | 0.37 | 0.84 | 0.89 |
| pulsed | 0.57 | 0.74 | 0.50 | 0.88 | 0.91 |
| longer | 0.81 | 0.78 | 0.76 | 0.64 | 0.85 |
| louder by 6 dB | 0.81 | 0.78 | 0.50 | 0.59 | 0.73 |
| missing | 0.21 | 0.16 | 0.19 | 0.67 | 0.28 |
| no change | 0.47 | 0.60 | 0.43 | 0.54 | 0.54 |

- The 4th stage notices a change in the kind of sound, which Surprise misses. The
  2nd stage is worse at that.
- Surprise times Novelty was worse than the sum (0.75 for a changed direction and
  for noise), because such a note has a normal level.
- For a missing note the 4th stage has a weak but real signal: 0.67, and 0.64 in a
  first run with other sequences. It is lost in the combined map, which needs a
  sound to be there. A prediction of the rhythm would do better.
- In the crowd recording nothing stands out for long. That is right: it is many
  people talking at once, and no voice is clear.

## Features of all models

`features.py` reads 127 features at 25 a second: the signal itself (16), BirdNET's
4th stage in 4 frequency bands (24: novelty, tone, harmonics, pulses, noise,
starts), its 2nd stage (4) and last layer (40), Silero (speech), Whisper's first
layer (speech sounds), Basic Pitch (notes), Beat This! (beats), EfficientAT (25
AudioSet tags) and the Source layers network (3). Each has two scores:

- **Amount**: how much of it there is now, from 0 to 1. It stays up as long as the
  sound goes on.
- **Change**: how rare the change of the last moments is, compared with 165
  excerpts of 10 kinds of recording. 0.33 is the top 10% of changes, 0.67 the top
  1% and 1 the top 0.1%.

The list is in the order of the last change, which fades over 2.5 s. Features that
usually change together share a row. "Tells the kind of sound" is the measure of
the paper: the normalised mutual information of a feature's mean in an excerpt with
the kind of recording. The highest are BirdNET's insect region (0.30), its region
of separate calls (0.28) and EfficientAT's Cricket (0.28). With 165 excerpts, a score
is only good to about 0.05. Loudness scores high too (0.21 to 0.24), which may come
from how each collection was recorded.

## Sources

`sources.py` finds who is sounding: each animal species that BirdNET is over half
sure of, and otherwise the group (people, music, weather and water, machines). A
source stays through its own pauses, 2 to 8 s. In the recording mixed from four
others the true times are known:

| Sound | True | Found |
|---|---|---|
| Cricket | 0 to 17 s | 0 to 16.7 s |
| Birds | 5 to 26 s | 5.7 to 30 s, 4 species |
| Speech | 11 to 21 s | 10.8 to 28.9 s |
| Music | 19 to 30 s | 20.2 to 30 s, and wrongly 14 to 17.6 s |

So sources are found quickly, and end late. In a slowed bat recording the names mean
nothing, so the page says "Like birds". Where two sources sound in the same band,
the surer one gets most of it.

## What BirdNET's answers rest on

`tracing.py` hides parts of the 4th stage and measures how far the score falls
(`trace.txt`, 176 windows in which the model is sure):

- Taking out a named kind of sound hurts the groups one would expect: pulses for
  insects (0.57, against 0.07 for the worst of 20 random directions), harmonics for
  people (0.56) and music (0.40), starts (0.46) and noise (0.35) for mammals.
- Tone matters little to birds (0.02), although it is easy to read there.
- The answers are spread out: single channels matter little, 0.1 to 0.7. Channel 79
  is among the first two for all groups but machines. The same channels are
  only partly found from one half of the windows to the other (correlation 0.25 to
  0.58), so don't build on a single channel.
- One stage down, channel 79 rests on lines: it loses 21 to 50% without them.
- People, music and machines have only 8 to 12 windows each.

## The hall and the loom

The page has three scenes, "Echoes", "Bodies" and "Hall".

Echoes (`viewer/echoes.js`, parts by `model_echo.py`, notes by `notes.py`): a water
under a sky. The sound that stands out most at a moment makes the largest and brightest
thing at that moment, and the rest stays calm. How much a start stands out comes from its
strength, less when the same source did the same a moment ago, more after a silence.

| Sound | What it makes |
|---|---|
| Pitch | A vine out of the head of the plant, as high as the pitch. It has a leaf every 0.1 s, as large as it was loud, and larger with harmonics. When the note ends, the vine lets go and its old end winds up |
| Pure tone | In the ring that the start sends out: vertebrae (low) or crystals (high) |
| Harmonics | Horns (low) or antlers (high) in the ring |
| Pulses | Barnacles (low) or poppy seed heads (high) in the ring |
| Noise | Sea urchin spines (low) or moth feelers (high) in the ring, and bits of shell (low) or wings (high) that fly |
| Notes at the same time | In music, an arm with a round end for each, out of the middle of the flower |
| Low start | A swell in the water, and light in the sky |
| Far louder than the last seconds | A big moment over the whole scene (0 to 2 in each example), see below |

**Plants** (`viewer/plants.js`). A source has a plant in the water, another one for each kind:

| Source | Plant | Its notes |
|---|---|---|
| Bird | Spike with 3 stems, one for each register | 12 flowers up each stem |
| People | Hibiscus | 12 wide petals in 2 circles, which overlap, and anthers up a column as long as the voice is loud |
| Music | Passion flower | 24 petals, and 36 pairs of threads |
| Insects | Umbel | 36 rays that end in tufts |
| Weather and water | Agave | 36 thorny leaves, and a spire as high as the sound is loud |
| Mammals, and animals in a slowed recording | Bat flower | 36 whiskers, low at the left, under wings that beat with each start |
| Frogs | 3 arums, one for each register | They swell with the sound |
| Machines | Screw pine | 72 leaves on a spiral that turns, faster when it is louder |

In the app, instruments and some other sounds have plants of their own (`js/garden/players.js`,
`js/garden/others.js`):

| Source | Plant |
|---|---|
| Drums | Lotus seed heads |
| Bass | 5 canes of bamboo |
| Piano, organ, bells | Cycad, pitcher plants, stems with 12 bells each |
| Guitar, strings | A bough with 12 strings like a harp, a fan of strap leaves |
| Brass, woodwind | Trumpet flowers, bulrushes |
| Synthesizer, other music | Passion flower |
| Singing | Hibiscus |
| Rain | Umbrella plants with drops |
| Wind | Plumes of pampas grass |
| Fire | Red hot pokers with sparks |
| Applause, clicks, tools | Flytraps, one shuts at each start |
| Alarm, siren, horn | A trumpet that turns |
| Dogs, cats | Snapdragon |

A stereo sound has more. `Bed::side` says where each level is heard: the difference of the
amplitudes of the two channels over their sum, -1 left to 1 right.

- A start goes to the side where it is heard, 20 to 50 ms after it: its pieces fly there, and its ring
  goes out further there. What sounded before it is taken away first.
- A plant leans to where its starts of the last 7 s were heard. It is not moved there: see below.
- The glints on the water (`js/garden/glints.js`) are all levels of the last 0.6 s. From left to right is
  where they are heard, and high frequencies are further away. A mono sound is a path of light in the
  middle.

In 12 mixes of a voice at the left (-0.6) and softer music at the right (0.6), half of the 1374 starts of
the voice were measured between -0.60 and -0.59, and four fifths between -0.61 and -0.38. The 794 other
starts are at both sides: the voice is louder, and some of its starts are given to the music. The
mean over all sound of a source is no use: for the music it was between -0.4 and 0.1. So a plant
keeps the place that its kind of sound has. Of 37 songs, 24 have channels that differ, and so do 34
of 40 stereo field recordings.

The sky of music has an aurora in the colours of the chords of the last 8 s (`js/garden/chords.js`).
On two pieces with known notes (a prelude of Bach and "In the Hall of the Mountain King", from MIDI
files), 90% and 97% of the chords that it is sure of are right, and it is sure in 59% and 36% of the
moments. In songs it is sure in about 10 to 60%, and in stories read aloud in 2 to 6%. The height
and colour of each basin at the shore of the hot spring come from one of 16 numbers of the network
of voices and instruments, which are alike when a part of a song comes back.

A part opens, grows and shines while its note sounds. Everything on a plant hangs on its
stem, which shakes with the wave, jumps with a start and leans with the pitch. Where a plant
has petals, their shape is the kind of sound: smooth for a tone, ruffled for harmonics,
toothed for pulses, fringed for noise.

In a dawn chorus or a crowd, up to 90 small plants stand round these. Each has one frequency,
is as tall as that was loud lately, and opens when it sounds.

In fast music and speech, starts that stand out little make a plain line on the water,
without parts.

**Parts go on reacting** after they are made. Later starts push rings outwards, and kick
the vines and the bits of shell that float on the water. Rings and vines have the shape of
the sound's wave at that moment.

**Big moments** by kind of sound: ferns for harmonics, a fan of feathers for a tone, pairs of
ribs that shut with each start for pulses, a swarm of shells and wings for noise.

**What stands out.** The source with the strongest starts now has the largest plant, the
brightest colours and a light of its own. The others, their rings and the plants in the
water get darker, down to about half.

**Eight waters** (`viewer/places.js`) are mixed by BirdNET's 10 kinds of recording and by the
kinds of source, so that a voice, music and an engine do not stand in the same water:

| Water | Kind of recording | What is in it |
|---|---|---|
| Peat bog | insects | Sedge, cotton grass, pitcher plants |
| Hot spring | music | Travertine basins in 3 shapes, geysers |
| Lava shore | motors, machines | Columns of basalt, upright or leaning, and lava in lobes. They glow when their frequency sounds |
| Flooded forest | rain, thunder | Trunks (single, double, broken), cypress knees |
| Tide pool | separate animal calls, clicks | Anemones, fan worms, sea fans, sea lettuce |
| Lily pond | dawn birdsong | Pads (one large, or three small), lilies, arrowhead |
| Spawning pond | crowds | Eggs of frogs, strings of toad eggs, starwort |
| Frozen pond | quiet outdoors | Plates of ice (flat, or pushed over each other), crystals, frosted reeds |

Everything in the water has one frequency, low at the left and high at the right. It is as
large as that frequency was loud in the last seconds, and moves when it sounds. Neighbouring
bands of frequency have different things, which stand in threes, a large one and two smaller
ones: when all were copies of one, the user found them strange. The season is how much has
happened lately: bare when little has, in full colour when much has. The time of day is how
high the sound is: night when it is low, noon when it is high.

The mouse wheel moves the view nearer or further away in all three scenes.

A kind of source has one colour in all recordings. The icons before the names are the app's
own (`icons.py` copies them from `src/components/pip/sound_icons.rs`). Some parts are pieces
cut out of earlier models in the `orca-gen` project (`DONORS` in `model_echo.py`); the others
are modelled. The grain of all surfaces is made in the shader.

A reviewer who saw one or two stills of each of 7 recordings, knowing the list of 7, matched
5: thunder (97%), and cricket, Bach, bullfrog and dawn at 50 to 55%. They swapped the story
and the car. (An earlier reviewer matched 4 of a slightly different 7.) They called the vine
"plastic tubing" and the pods on the rings copies. After that the vine got the colour of the
stem, knots and a sag, and a part on a ring is large only where its frequency is louder than
those beside it. Not reviewed again. The petals of the voice (they cut through each other), the
parts on the rings of speech and the distance of the view (it cut off a loud plant at the
edge) were changed after that too.

How many times more the picture changes in the frame of a start than when nothing starts:

| Recording | Times |
|---|---|
| Car starting (2 starts) | 47 |
| Small river (2 starts) | 13.6 |
| Canyon bat | 9.1 |
| Thunder | 5.5 |
| Crowd | 4.8 |
| Red deer | 4.6 |
| Dawn, red squirrel | 3.0 |
| Typewriter | 2.7 |
| Bullfrog, mix | 2.0 |
| Mountain King | 1.8 |
| Story | 1.7 |
| Cricket | 1.6 |
| Bach, where a note starts every 0.2 s | 1.3 |

A frame takes 5 to 9 ms to draw (median), and 95% of them at most 12.4 ms, on the
desktop computer. Not measured on a phone or a laptop.

The names of the sources are often wrong in the newer recordings: BirdNET calls the red deer a
roe deer, and hears a parrotlet in the bullfrog recording and music in the typewriter.
A jaguar, a spider monkey and a hammer-headed fruit bat were tried too, and left out because
they were taken for machines, birds and people.

**In the app:** the box "Garden" in Oversample's picture-in-picture, which can fill the window or
the screen (`src/components/pip/garden.rs`). The scene is in `js/garden/` and this page draws with
the same files (scene "Garden"). The page gives it what the Python scripts measured of the whole
recording. The app measures as it plays, in Rust, and `js/garden/listen.js` works out the sources.
To compare the two, on recordings of 32 kHz in one folder:

    cargo run --release -p oversample-core --example garden_dump ID.wav ID.bin ID.side
    BIRDNET_V3_MODEL=... cargo run --release -p birdnet-worker --example garden_who ID.wav ID.f32
    node listen_check.mjs FOLDER

People and instruments come from a second network (`../small-models/README.md`). `who_set.py`
cuts test sounds from the owner's own music and audiobooks, and `who_check.mjs` says how long
each kind of source is there in them:

    cargo run --release -p birdnet-worker --example garden_players ID.wav ID.tags ID.notes
    node who_check.mjs

`walk_check.cjs` draws the Garden for each of these recordings from start to end, a picture every
0.2 s, and stops with an error code if a picture gives an error. Run it after each change in
`js/garden/`: some plants are drawn only with certain sounds, so a few pictures don't show every
error. After each recording it goes back through it, 3 s at a time: a plant that was there the first
time and that a jump to the moment gives too must be there. At the end it draws the first recording
again, and the pictures have to be the same as before the others: one Garden draws all recordings,
and nothing may stay from the one before. It needs a graphics card and takes about 6 s a recording:

    node walk_check.cjs [FOLDER] [ID ...]

`motion_check.cjs` measures how much the plant of each instrument moves in the same recordings, in
plant sizes a second. In 37 songs the tenth of a plant that moves most has a mean of 1.2 (drums) to
2.9 (bass).

    node motion_check.cjs [FOLDER] [ID ...]

**After a jump, or in a video of a part,** the Garden has listened to 10 to 18 s of the sound before
the moment. From there on a moment always gives the same picture. It can still differ from the
picture after listening from the recording's start, because a source keeps its name while it is
heard, and at most a few of a group are there at once: which were first counts. In 79 clips of
speech and music, listened to from 0 s and from 8 s, 5% of the parts after 17.6 s had other sources.
In 10 clips of animals and other sounds it was 18 of 65 parts, mostly another name for the same bird
or insect.

What a voice says moves the flower of people and of singing (`js/garden/voice.js`): the vowel, the
first three formants, hisses, syllables and pitch, all of which the app measures already for the
Voice tab. `oversample-core/src/dsp/garden_voice.rs` joins them on a grid of 20 ms. In two readings
aloud the clearest "ah", "ee" and "oo" have F1 and F2 at 768 and 1422, 306 and 2308, and 450 and
769 Hz, and each gives another flower. Under music the formants are wrong (F1 at 1.2 kHz in a song),
so those outside the range of a voice are left out. At the end of live sound, which the network for
speech sounds hears up to half a second late, the formants give the vowel. To get the file:

    cargo run --release -p birdnet-worker --example garden_speech ID.wav ID.voice

### What else the layers of the models know

`layers_*.py` looked for features that the Garden did not have, in every layer of BirdNET+ V3.0,
mn04, Whisper tiny and Basic Pitch: first on made sounds with known answers, then on real
recordings (`layers_salient.txt` has all figures). Five were worth drawing:

| Feature | From | How good | In the picture |
|---|---|---|---|
| Distance (sound over its echo, dB) | BirdNET's 4th stage | Rank correlation 0.90 for speech, 0.68 for music, 0.69 for animals, all put into made rooms | A far source stands further back, in the haze |
| Length of the echo | BirdNET's 4th stage | 0.94, 0.63, 0.73 | More waves behind each ring on the water, for as long as the echo lasts |
| The same sound again | BirdNET's 4th stage, 16 values for the 0.35 s after a start | Area under the curve 0.89 (plain levels: 0.73). The limit of 0.86 is wrong for 5% of starts of different recordings | A water lily for each sound that came at least twice in 9 s, which opens each time (`js/garden/again.js`) |
| Even rhythm | The starts | Made starts: the period within 1%. In random starts it finds a rhythm in 4% of cases, and in 12% with only 8 starts | The plant sinks before the next sound is due, and comes up with it |
| Slides | The levels of the semitones | Made slides of 0.5 to 8 octaves a second: 1% to 18% too fast. A click gives 0 | The branches of the horsetail at that frequency point up or down |

The first three are sums over the 128 channels of the 4th stage, which the app's BirdNET worker
already reads (`oversample-ipc/src/salient.rs`, `v3-salient.bin`, made by `python layers_fit.py
pack`). Without BirdNET they are missing.

Left out: vibrato and roughness (the pulses of the picture show most of it), clashing chords (the
reading failed on real music), and changes of scene (the water and the sky already change with the
kind of recording).

The levels of the four bands correlate with Python's by 0.83 to 1.00 in 58 of 60 cases. The others
are a warbler's highest band (0.78) and the bat's, which has nothing in it. The app hears fewer
sources that aren't there: no people in the Bach, no insects in the bullfrog recording. These
figures are without the network for people and instruments.

Live sound is measured by `LiveBeds` (`oversample-core/src/dsp/garden/live.rs`), each 10 ms once
there is 26 ms of sound after it. Its levels are those of a recording within 0.5 dB, and it finds
a start under 0.09 s after it. The script then makes parts of 0.04 s or more (`soon` in
`listen.js`), and a start can come with a later part than the one it is in. With HFR on, a
500 kHz microphone gives 17 pictures a second on a desktop computer (27 with the Garden closed),
where other microphones give 60.

Bodies (`viewer/bodies.js`, parts by `model_bodies.py`): each source grows one large
body of parts that plug into each other. A start plugs in a part at the collar of its
frequency: a fan for harmonics, turning rings for a tone, a drum for pulses, a burr for
noise, wings for a small slide in pitch. Parts of a branch pass a hit on to the next
after 45 ms. The stem leans with the pitch. Rings on the water and cords carry a hit
from one body to the others. A branch without sound for 7 s is drawn in again.

Hall: `viewer/hall.js`, `viewer/forms.js` and `viewer/loom.js` draw a scene in which every
moving part is driven by the recording. In the middle, each source has a vat of dye
with a form over it: 24 rings by frequency, each as wide as the source is loud there.
Tone, harmonics, pulses and noise (from BirdNET's 4th stage) change what the rings are
made of. Over them hangs a mobile, whose emblems drop when a feature changes much. The top of each file says what each part shows. Their parts
are modelled in Blender by `model_hall.py`, `model_loom.py`, `model_bodies.py` and `model_echo.py` (shared code in
`parts.py`), and the `.glb` files are not in git. An earlier orrery is in commit
cb1d6865: it left most of the frame empty. A larger loom, with bells, is in c8be9998.

**Timing.** What a sound hits moves in the first frame after it. What hangs on that or
is thrown by it (swinging emblems and lanterns, drops, beads, rings on the water, the
outer leaves of the fans) goes on afterwards. This needs exact times, and the features
have only 25 values a second. So `events.py` finds the start of each sound in the
spectrogram and times it in the waveform. For tones with known starts in noise
(`python events.py test`):

| Tone over the noise in its band | Found | Error, 90% within |
|---|---|---|
| 30 dB | 86 of 86, 0 false | 0.6 ms |
| 15 dB | 78 of 79, 1 false | 1.7 ms |
| 6 dB | 0 of 78 | |

Steady noise gives no starts. Faint sounds and slow fades have none either, so they
only show in the parts that follow loudness. A start goes to the source that has most
of the sound at its frequency.

## Running it

Python: `~/.cache/oversample-research/small-models/venv/bin/python`, with
`OMP_NUM_THREADS=1`. `../latent-decode/layers.py expose` must have run.

| Script | What it does |
|---|---|
| `maps.py reference` | the usual values of each cell, from 367 recordings; run it first |
| `odd.py > odd.txt` | the test above, about 5 minutes |
| `make_prelude.py`, `make_king.py` | the music, before `build.py` |
| `build.py` | the clips and maps |
| `icons.py` | `viewer/icons.js`, the icons before the names |
| `features.py reference` | how high and how changeable each feature usually is, about 15 minutes |
| `tracing.py cut`, `tracing.py > trace.txt` | the model cut at its 4th stage, and the tables above |
| `build_features.py` | the features and sources of the clips, after the three above |
| `notes.py` | the level of each semitone, after `build_features.py` |
| `layers_known.py`, `layers_novel.py`, `layers_again.py`, `layers_fit.py`, `layers_real.py` | what the layers of all models know; the command is at the top of each file |
| `model_loom.py`, `model_hall.py`, `model_bodies.py`, `model_echo.py`, `model_players.py` | the parts, with Blender: the command is at the top of each file |
