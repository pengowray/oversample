# Sounds dreamed from BirdNET

Work done on 2026-12-23. The question was whether a sound recognition model can
be run backwards: start from noise, or from a place in its latent space that no
recording is near, and make a sound that fits.

It can. The best sounds come from a synthesizer whose settings are searched
until two BirdNET models take the song for the species. Its songs are clean notes,
and some have the shape of the real call: harsh falling calls for the blue jay,
a rising note for the towhee, long hoots for the tawny owl. Perch 2.0, whose
scores no search sees, puts the right species 1st of 14,795 for 16 of 24 songs,
and for 7 of 8 when BirdNET picks the best of three.

There were two rounds. In the first, sounds could be anything, with a price for
a full spectrogram. The owner listened: the free ones all sounded roughly the
same, the sparse ones were still covered by high-pitched noisy texture, and the
synthesizer was promising. The second round has a hard limit for the sparse
sounds and a new synthesizer.

`page/` is a listening page (`page/index.html`; `build_page.py` makes its
sounds, which are not in git).

## How it works

`onnx_torch.py` runs the ONNX file as torch operations, so the gradient of a
score reaches the samples. It gives the scores of onnxruntime to 0.0014
(`check_port.py`).

**Synthesizer** (`song.py`, `sing.py`). A song has up to three kinds of note,
each repeated a few times, and the phrase repeats until 3 s are full. A note has
a pitch and a loudness curve, overtones with a resonance, vibrato, tremolo, breath
and roughness: 76 settings in all. BirdNET scores 9,600 random songs once for
all species. The six best for a species each get a short search, and the winner
a long one (CMA-ES, `cma.py`, no gradient).

**Sparse** (`dream.py`). Adam changes a 4 s loop of noise. The model hears only
the 3% (or 1%) of the spectrogram that it reacts to most (`Gate`), and only
lines of 60 ms or more, so neither specks nor noise get through.

Both kinds hold up better because:

- each step shows the model random 3 s windows with a different speed, tone
  colour, echo and added noise,
- two models have to agree, BirdNET+ V3.0 and BirdNET V2.4,
- faint noise is always behind a song. BirdNET often refuses a sound out of
  complete silence: one song of the first round got 0.002 without noise and 0.91
  with noise 20 dB below it. The scores below have that noise too.

## Known species

Perch's 1st choice is the right species (`compare.txt`), and how much of the
spectrogram above 6 kHz is within 40 dB of the loudest point (`likeness.txt`,
median):

| Sound | Right species 1st | Filled above 6 kHz |
|---|---|---|
| Real recordings | 6 of 6 | not measured |
| **New synthesizer**, best of three by BirdNET (`song`) | 7 of 8 | |
| New synthesizer, each start | 4, 7 and 5 of 8 | 0.1, 0.5 and 0.7% |
| **Sparse, 3%** (`keep3`) | 7 of 8 | 0.7% |
| **Sparse, 1%** (`keep1`) | 5 of 8 | 0.1% |
| First synthesizer, best of three, V3.0 alone (`synth`) | 4 of 8 | 12.5% |
| First sparse version, no hard limit (`clean`) | 8 of 8; repeats 6 and 6 | 5.8% |
| Any sound, V3.0 alone (`plain`) | 4 of 8 | 88% |

- **The two BirdNETs agreeing looks like the best sign of a good song.** When V2.4
  also gives a song more than 0.5, Perch has the right species 1st in 16 of 18
  cases. Otherwise it is 0 of 6, although V3.0 gives five of those six 0.82 or
  more. The limit of 0.5 was chosen after seeing these 24 songs, and the six come
  from three species, so this still has to be tested on others.
- The ovenbird fails every time: V2.4 stays under 0.02. The chickadee and the
  crow work in one start of three.
- The 8 of 8 for `clean` is no result of its own: that method was picked because
  Perch agreed with this run. Its repeats are the fair numbers.
- The sparse dreams of different species still look alike: short level tones,
  mostly below 2.5 kHz. A line may rise or fall by about 4 kHz per second at most
  (one step of the spectrogram per frame), so fast sweeps are cut out.
- V3.0 gives sparse dreams more than real clips (0.93 to 0.99 at 3%, against
  0.81 to 0.94), so a confidence near 1 is no sign of a real call.
- For plain noise the right species is in 53rd to 244th place. Tawny owl is the
  exception: Perch puts it 1st for noise too, with a share of 0.04. The owl
  songs have 0.45 to 0.73.
- The likeness to one real clip of the species (`likeness.txt`) is not better
  than in the first round: a song fits its own species best in 2 of 18 cases, 3
  by chance. The blue jay is the closest (0.20 to 0.40). One clip shows only one
  of a species' calls, so this says little.
- `imitate.py` fits the synthesizer to the spectrogram of the real clips, with
  no model. BirdNET gives those imitations 0.002 or less, although the likeness
  is up to 0.86. The fits are rough (the ovenbird
  becomes three blobs instead of a dozen notes), so this only shows that a fit
  on such a blurred measure is not recognised.
- All three models learned mostly from the same public recordings, so Perch is
  a second opinion, not an independent one.

## Places in the latent space

`sing.py places` and `spots.py keep3`, on the grid of V3.0 that
`../latent-decode` reads. Closeness is the cosine, measured from the mean of all
moments. `build_page.py` takes the mean of 12 shifted windows with faint noise,
because one window says little: the same song can have 0.79 with one noise and
0.06 with another.

| Place | Synthesizer | Sparse, 3% | Real moments there, median |
|---|---|---|---|
| Insects | 0.50 | 0.59 | 0.29 |
| Music | 0.63 | 0.74 | 0.61 |
| Rain | 0.21 | 0.67 | 0.56 |
| Rumble | 0.50 | 0.53 | 0.29 |
| Clicks | 0.71 | 0.41 | 0.48 |
| Motors | 0.53 | 0.56 | 0.53 |
| Dawn birds | 0.53 | 0.68 | 0.42 |
| Single calls | 0.47 | 0.38 | 0.17 |
| Crowd | 0.29 | 0.62 | 0.55 |
| Quiet | 0.58 | 0.60 | 0.41 |
| Between two regions (2) | 0.38, 0.29 | 0.54, 0.30 | |
| Opposite of a region (2) | 0.28, 0.27 | 0.24, 0.43 | |
| Far from every recording (4) | 0.50 to 0.62 | 0.60 to 0.79 | |

- Places far from every recording are defined on 12 axes only and measured
  there. Their nearest real moment is at 0.58 to 0.60, against 0.84 for a random
  place.
- The synthesizer is weak on rain and crowd. A song of three kinds of note can't
  be a dense texture.
- Only V3.0 is in the search, and Perch's names rarely fit the region. For
  species, the agreement of two models made the difference, so the next thing to
  try is a V2.4 or Perch reading of the same regions.

## Control: rebuilding a real clip

`control.py` asks for a sound with the same inner values as a real clip. It
finds one at 0.82 to 0.99, but the spectrogram has only traces of the original:
the pattern of notes correlates at -0.01 to 0.19, and the own original is the
best match for 5 of 8 clips (1 by chance). From the embedding alone it is 2 of
8. So the model's last layers keep what kind of sound it is and little of how
it went, and the constraints decide how a dream sounds.

## Limits

- Judged by models and by looking at spectrograms. The owner has listened to the
  first round only.
- Eight species, chosen because six have CC0 recordings in BirdSet's POW set.
- The synthesizer's search is random and depends on its start: make three songs
  and take the one with the lowest loss.

## What could come next

- A generator trained on recordings (a decoder or a diffusion model steered by
  BirdNET). It would give natural sounds for a place in the latent space, and
  is a training job of its own.
- In the app: tract has no gradients, so only the synthesizer's way could run
  there. A song takes about 6,300 runs of both models.
- Find out why no ovenbird song convinces V2.4. The synthesizer can make a row
  of 12 notes that get louder, so the cause is not known.

## Running it

Python with torch (CUDA), onnx, onnxruntime, soundfile, matplotlib and Pillow,
`OMP_NUM_THREADS=1`. Results go to `~/.cache/oversample-research/latent-dream`.
Needs the files of `../latent-decode`. About 5 GB of GPU memory.

| Script | What it does | Time |
|---|---|---|
| `check_port.py` | compares the torch copy with onnxruntime | 10 s |
| `real.py` | picks the real clips | 30 s |
| `species.py METHOD` | dreams of the eight species | 1 to 2 min |
| `sing.py pool` | random songs, needed once before the next two | 80 s |
| `sing.py species 0 8 [seed]` | songs for the eight species | about 8 min |
| `sing.py places 0 18` | songs for the 18 places | not timed alone |
| `spots.py keep3 0 18` | sparse dreams of the 18 places | not timed alone |
| `imitate.py` | the synthesizer fitted to real clips | 1 min |
| `compare.py > compare.txt` | three models on every sound | 30 s |
| `likeness.py > likeness.txt` | dreams beside real clips, and how full they are | 10 s |
| `control.py grid\|embedding` | rebuilds real clips | 1 min |
| `build_page.py` | sounds, pictures and numbers of the page | 1 min |
