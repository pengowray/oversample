# What stands out in a recording: two maps

Made on 2026-12-27, as a first step for a new visualiser. "Salience" here is
what catches attention: sound that differs from the sound just before it. It is
not the NMI score of Nolasco et al. 2026 (arXiv 2606.14662), which is one number
for a feature over a whole labelled data set.

`viewer/` plays six recordings with their maps (`.claude/launch.json`:
`salience-maps`, port 21362). Its clips are not in git, because of their
licences: `python build.py` makes them.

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
- No map notices a missing note well. That needs a prediction of the rhythm.
- In speech every syllable stands out, so the maps say little about which one matters.

## Running it

Python: `~/.cache/oversample-research/small-models/venv/bin/python`, with
`OMP_NUM_THREADS=1`. `../latent-decode/layers.py expose` must have run.

| Script | What it does |
|---|---|
| `maps.py reference` | the usual values of each cell, from 367 recordings; run it first |
| `odd.py > odd.txt` | the test above, about 5 minutes |
| `build.py` | the viewer's clips and maps |
