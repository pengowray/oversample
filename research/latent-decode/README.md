# What BirdNET+ V3.0's embedding follows, third of a second by third of a second

Work done on 2026-12-23 for a new kind of live visualisation: line drawings
that change shape, colour, detail and motion with what the model hears. To
choose what each part of a drawing should follow, the embedding's principal
components and regions had to be named first.

The prototype is in `prototype/` (`.claude/launch.json` has a `latent-drawings`
server for it). Its 14 recordings are not in git, because most are CC BY-NC-SA:
`tracks.py build prototype` makes them, and `tracks.js` lists their sources and
licences. "10 regions" is drawn by the app's script (`js/line-drawing.js`, linked
into the folder), "6 axes" by the prototype's own `shapes.js` and `draw.js`.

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
0.37 in recordings that were left out, and the direction of a pitch sweep not
at all (0.01).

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

## Limits

- Axes 1, 3, 4 and 7 differ mostly between recordings (15 to 24% of their
  variation is within a recording). They say which kind of recording is playing
  more than what changes inside it.
- The dawn birdsong region and the high end of axis 1 come mostly from one data
  set (BirdSet POW, Pennsylvania), so they may partly follow its recorder.
- The music region comes from 11 recordings.
- The model hears up to 15 kHz. In files with a sample rate of 64 kHz or more,
  the app also removes sound above about 15 kHz from the drawing.
- A file can be read ahead. A microphone can't: the newest usable step ends
  0.67 s before the newest sound, and the model's run time comes on top.
- The GPU gives slightly different embeddings from the CPU (cosine 0.98 or more
  on 16 windows). The fits used the GPU, the prototype's readings the CPU.

## In the app

The Line drawing box (Overlays menu, "Picture in picture") uses these readings
while a file plays or is paused, or the microphone is on:

- `bundle.py` writes `v3-moments.bin` (55 KB): place offsets plus mean, 12 axes,
  10 centres, and the traits and movement of `inside.py`. Run it again after
  `decode.py`, `regions.py` or `inside.py`.
- `birdnet-worker/src/v3.rs` takes `clamp_4` as a third output and reduces the
  7 bands of each step (`run_steps`).
- `oversample-ipc/src/moments.rs` turns a reading into a place, and that into
  32 values: the regions' shares, two traits for each region, and the place on
  the two directions of movement.
- `src/classifier/moments.rs` chooses which windows to read, ahead of the play
  position, and averages the readings of a moment.
- `js/line-drawing.js` draws. It
  measures the details below in the sound itself.
- `ForVideo` in `src/components/pip/drawing.rs` draws the box in an MP4 export.
  A drawing depends only on its moment, so the video has the same pictures as
  the screen, and going back to a moment draws it as before
  (`e2e/line_drawing.spec.ts`). Loudness is shown against the quietest and
  loudest parts of the 5 s before the moment.

### What the details of each shape follow

The region chooses the kind of line. Nothing in a line is random: its details
come from the sound of the same moment, or from where the reading lies.

| Region | Line | From the sound | From the two traits |
|---|---|---|---|
| insects | teeth | number: pitch; height: loudness at that time, so chirps are bunches of teeth | lean of the teeth; place of the second strand |
| music | 5 strands | a strand for each of the 5 strongest partials: humps from its frequency, height from its level | turn of the strands against each other |
| rain | a thin line with dots around it | a dot for each drop: a sudden sound in one of 20 frequency bands. Its place along the line is its time (Traces: its frequency), its distance its frequency (Traces: how sudden it is), its size how sudden it is | how far the dots spread |
| rumble | one thick bend | 2, 3, 4 and 5 humps for the 4 octaves from 100 Hz, each as high as its octave's share | turn of the humps against each other |
| clicks | spikes | a spike for each click, at its time (Traces: at its frequency). Height: loudness and suddenness; width: frequency; slope behind it: how slowly it fades; a part that points inwards: how many frequencies it has | height of the line between the spikes |
| motors | cog | a tooth for each throb, as deep as the throb | space between the strands |
| dawn | 4 ribbons | each ribbon follows one frequency band | drift and height of the ribbons |
| calls | one line; the figure is drawn twice, side by side, further apart the larger this region's share (Rings and Scope) | the call's pitch curve | roughness; tilt of the pair |
| crowd | 7 crossing lines | each line follows one frequency band of the voices | how close together the lines are |
| quiet | a thin line | a small bump where something is heard | |

A region's first trait also turns its colour by up to 11 degrees of hue. Traces
draws at most 4 of a region's lines, and Scope only the first.

For all regions, an older line (Rings, Traces) lies to the side by how far the
reading has moved since, so a steady sound gives rings with one centre and a
changing one a trail. Scope turns by the same movement. The strands come apart
while the reading moves.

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
| `alter.py > alter.txt` | moves when one thing about a clip changes |
| `bundle.py` | the app's `v3-moments.bin`; `bundle.py check DIR` compares the worker's readings with these scripts |
| `tracks.py look`, `tracks.py build prototype` | picks and writes the prototype's clips and `tracks.js` |

The recordings are not in this repository. Some (Sonniss, commercial music) may
not be shared; the prototype has none of those.
