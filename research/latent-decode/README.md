# What BirdNET+ V3.0's embedding follows, third of a second by third of a second

Work done on 2026-12-23 for a new kind of live visualisation: line drawings
that change shape, colour, detail and motion with what the model hears. To
choose what each part of a drawing should follow, the embedding's principal
components and regions had to be named first.

The prototype is in `prototype/` (`.claude/launch.json` has a `latent-drawings`
server for it). Its 14 recordings are not in git, because most are CC BY-NC-SA:
`tracks.py build prototype` makes them, and `tracks.js` lists their sources and
licences.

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
- The model hears up to 15 kHz. Bat calls above that move only the parts of a
  drawing that follow the sound itself.
- A file can be read ahead. A microphone can't: the newest usable step ends
  0.67 s before the newest sound, and the model's run time comes on top.
- The GPU gives slightly different embeddings from the CPU (cosine 0.98 or more
  on 16 windows). The fits used the GPU, the prototype's readings the CPU.

## What the app would need

`birdnet-worker/src/v3.rs` picks the model's outputs by name (`embeddings`,
`predictions`). It would also pick `clamp_4`, reduce each of the 9 steps over
the 7 bands, subtract the place offsets and send 12 axis values or 10 region
weights per step. The bundled numbers (offsets, mean, 12 axes, 10 centres) are
about 28,000 values. tract may rename or fuse that tensor while it optimises the
model; this has not been tried.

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
| `alter.py > alter.txt` | moves when one thing about a clip changes |
| `tracks.py look`, `tracks.py build prototype` | picks and writes the prototype's clips and `tracks.js` |

The recordings are not in this repository. Some (Sonniss, commercial music) may
not be shared; the prototype has none of those.
