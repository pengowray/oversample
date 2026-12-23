# Sounds dreamed from BirdNET

Work done on 2026-12-23. The question was whether a sound recognition model can
be run backwards: start from noise, or from a place in its latent space that no
recording is near, and make a sound that fits.

It can. The best sounds come from a synthesizer whose settings are searched
until two BirdNET models take the song for the species. Its songs are clean notes,
and some have the shape of the real call: harsh falling calls for the blue jay,
a rising note for the towhee, long hoots for the tawny owl. Perch 2.0, whose
scores no search sees, puts the right species 1st of 14,795 for 26 of 28
species when BirdNET picks the better of two songs.

There were three rounds, and the owner listened after each of the first two.

1. Sounds could be anything, with a price for a full spectrogram. The free ones
   all sounded roughly the same, the sparse ones were still covered by
   high-pitched noisy texture, and the synthesizer was promising.
2. A hard limit for the sparse sounds and a new synthesizer. Sparse was much
   better, but like "a nightmarish music box" that mostly has the same shape.
3. The synthesizer got echo and up to four voices, 20 more species, places that
   two models agree on, and a page with sliders.

`page/index.html` is a listening page, which also shows step by step how one song
is found and what is thrown out. `page/explore.html` has the synthesizer itself
with sliders for its settings and for six axes of the latent space. The data of
both is not in git: `build_page.py` and `build_explore.py` make it.

## How it works

`onnx_torch.py` runs the ONNX file as torch operations, so the gradient of a
score reaches the samples. It gives the scores of onnxruntime to 0.0014
(`check_port.py`).

**Synthesizer** (`song.py`, `sing.py`). A song has up to three kinds of note,
each repeated a few times, and the phrase repeats until 3 s are full. A note has
a pitch and a loudness curve, overtones with a resonance, vibrato, tremolo, breath
and roughness. The song has an echo and one to four voices: 80 settings in all. BirdNET scores 9,600 random songs once for
all species. Six of the best for a species each get a short search, and the winner
a long one (CMA-ES, `cma.py`, no gradient). `making.py` records one search.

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

The round 3 songs are `song` and `song-seed1` in `compare.txt`, two for each of 28
species. The 20 new species were chosen before any of them was tried.

| Sound | Perch has the right species 1st |
|---|---|
| Real recordings | 8 of 9 |
| **Synthesizer, round 3**, better of two by BirdNET | 26 of 28 |
| each start | 24 and 25 of 28 |
| only the first 8 species | 7 of 8 |
| Synthesizer, round 2, best of three, 8 species | 7 of 8 |
| Synthesizer, round 1, best of three, 8 species | 4 of 8 |
| Sparse, 3% (`keep3`) and 1% (`keep1`), 8 species | 7 and 5 of 8 |
| First sparse version, no hard limit (`clean`) | 8 of 8; repeats 6 and 6 |
| Any sound, V3.0 alone (`plain`) | 4 of 8 |

- **The two BirdNETs agreeing is the best sign of a good song.** After round 2 the
  rule was: when V2.4 gives a song more than 0.5, Perch has the right species
  1st. It was tested unchanged on the 20 new species. It held for 33 of 35
  songs. When V2.4 gave 0.5 or less it was 2 of 5.
- Those counts take two names of one species as one. Perch has three of the frogs
  twice, such as "Hyla versicolor" and "Dryophytes versicolor" for the gray
  treefrog. This was found after the first count, which was 31 of 35.
- Every species has at least one song that Perch puts 1st. When BirdNET picks, two
  species fail: the ovenbird (2nd, after the eastern chipmunk) and the mourning
  dove (3rd). Three searches ended nowhere, with V3.0 under 0.2: one each for the
  green frog, the American toad and the wood pewee.
- **The ovenbird needed echo.** In round 2 V2.4 never gave it more than 0.02.
  Parts cut out of a real recording showed that V2.4 wants low and high parts,
  thick notes and a rise in loudness. A song with all that, made by hand, still
  got 0.000 dry and 0.77 with an echo of 1 s. With echo among the settings, the
  search finds songs that both BirdNETs take for an ovenbird (V3.0 and V2.4: 0.95
  and 0.95 for one, 0.96 and 0.90 for the other). Perch puts them 2nd and 1st.
- V3.0 alone is easy to please: it gives sparse sounds more than real clips, so
  a confidence near 1 from it is no sign of a real call.
- For plain noise the right species is in 53rd to 244th place. Tawny owl is the
  exception: Perch puts it 1st for noise too, with a share of 0.04.
- The likeness to one real clip of the species (`likeness.txt`) says little,
  because one clip shows only one of a species' calls.
- `imitate.py` fits the synthesizer to the spectrogram of the real clips, with
  no model. BirdNET gives those imitations 0.002 or less. The fits are rough, so
  this only shows that a fit on such a blurred measure is not recognised.
- All three models learned mostly from the same public recordings, so Perch is
  a second opinion, not an independent one.

## Places in the latent space

`sing.py places` and `spots.py keep3`, on the grid of V3.0 that
`../latent-decode` reads. Closeness is the cosine, measured from the mean of all
moments, over 12 shifted windows with faint noise: one window says little (the
same song can have 0.79 with one noise and 0.06 with another).

For round 3 the search also needs V2.4 to agree. `second.py` takes V2.4's
embedding of 2,262 real moments and its mean for each region. From that V2.4
puts a moment of a left-out recording in V3.0's region 56% of the time, against
22% for always naming the largest region. Perch gets the same treatment, but only
to judge (`places.txt`).

| Region | V3.0: round 2 | round 3 | sparse | real moments | Perch's region, round 3 |
|---|---|---|---|---|---|
| Insects | 0.50 | 0.52 | 0.59 | 0.29 | Insects (right) |
| Music | 0.63 | 0.45 | 0.74 | 0.61 | Music (right) |
| Rain | 0.21 | 0.50 | 0.67 | 0.56 | Quiet |
| Rumble | 0.50 | 0.57 | 0.53 | 0.29 | Quiet |
| Clicks | 0.71 | 0.72 | 0.41 | 0.48 | Clicks (right) |
| Motors | 0.53 | 0.75 | 0.56 | 0.53 | Motors (right) |
| Dawn birds | 0.53 | 0.64 | 0.68 | 0.42 | Dawn birds (right) |
| Single calls | 0.47 | 0.29 | 0.38 | 0.17 | Insects |
| Crowd | 0.29 | 0.40 | 0.62 | 0.55 | Crowd (right) |
| Quiet | 0.58 | 0.64 | 0.60 | 0.41 | Rain |

- The region that was asked for is the nearest one for Perch for 7 of 10 songs of
  round 2, 6 of 10 of round 3 and 3 of 10 sparse sounds. For real moments of
  left-out recordings it is 57%.
- So the second model did not raise the number of regions Perch agrees on. It did
  make V2.4 agree (from 3 to 9 of 10), and the mean closeness to the right region
  rose for Perch too, from 0.20 to 0.34 (sparse: 0.06). Round 2 was one search per
  place and so is round 3, so small differences mean little.
- **The sparse sounds are nearly all the same to Perch**: it hears a crowd in 8 of
  10. To V3.0 each is nearest to its own region, five of them nearer than any song.
  This fits what the owner heard ("mostly the same shape"): with V3.0 alone, the
  search finds what only V3.0 reacts to.
- Between two regions, opposite of a region and far from every recording: in
  the output of `sing.py places`. The last two kinds exist in V3.0's space only,
  so V2.4 has no part in them. "Far from every recording" is defined on 12 axes;
  the nearest real moment is at 0.58 to 0.60, against 0.84 for a random place.

## Sliders

`page/explore.html` runs the synthesizer in the browser (`page/synth.js`, a port
of `song.py`). In `check_js.txt` the spectrograms of the two correlate at 0.99, and
BirdNET's top scores differ by 0.26 (V3.0) and 0.51 (V2.4) in the median. Other
noise in the same synthesizer changes them by 0.23 and 0.30. No model runs in the
page. Instead:

- `bank.py grow` changes songs towards places where real sounds are, 33,600 in
  all, and `measure` picks 6,000 that are spread out and measures each over six
  windows. A slider of the latent space goes to the nearest of these songs.
- On the six axes that have a slider, songs reach 55 to 76% of the range of real sounds (2nd to
  98th percentile), so the ends of the sliders are not the most extreme sounds.
- For songs changed by hand, a small network guesses the place from the settings
  (`learn`). On songs it has not seen it explains 54 to 69% of the variation on the six
  axes. The page calls these places an estimate. Songs near the ones the page
  starts from were added to the training (`near`). For new songs of that kind the median
  error on the six axes together is 0.46 after one changed setting and 0.75 for
  variations and blends, in standard deviations of real sounds, against 1.2 to
  1.4 for always guessing the mean.

## Control: rebuilding a real clip

`control.py` asks for a sound with the same inner values as a real clip. It
finds one at 0.82 to 0.99, but the spectrogram has only traces of the original:
the pattern of notes correlates at -0.01 to 0.19, and the own original is the
best match for 5 of 8 clips (1 by chance). From the embedding alone it is 2 of
8. So the model's last layers keep what kind of sound it is and little of how
it went, and the constraints decide how a dream sounds.

## Limits

- Judged by models and by looking at spectrograms. The owner has not heard round 3
  yet.
- Real recordings to compare with exist for 9 of the 28 species only (CC0, from
  BirdSet's POW set).
- The synthesizer's search is random and depends on its start: make two songs or
  more and take the one with the lowest loss.

## What could come next

- A generator trained on recordings (a decoder or a diffusion model steered by
  BirdNET). It would give natural sounds for a place in the latent space, and
  is a training job of its own.
- In the app: tract has no gradients, so only the synthesizer's way could run
  there. A song takes about 6,300 runs of both models.
## Running it

Python with torch (CUDA), onnx, onnxruntime, soundfile, matplotlib and Pillow,
`OMP_NUM_THREADS=1`. Results go to `~/.cache/oversample-research/latent-dream`.
Needs the files of `../latent-decode`. About 5 GB of GPU memory.

| Script | What it does | Time |
|---|---|---|
| `check_port.py` | compares the torch copy with onnxruntime | 10 s |
| `real.py` | picks the real clips | 30 s |
| `species.py METHOD` | dreams without the synthesizer, of the first eight species | 1 to 2 min |
| `sing.py pool` | random songs, needed once before the next three | 80 s |
| `sing.py species 0 4 [seed]` | songs for the first four species | 4 to 5 min |
| `second.py` | V2.4's and Perch's reading of the regions | 2 to 3 min |
| `sing.py places 0 9`, then `9 18` | songs for the 18 places | about 15 min each |
| `second.py judge FILES > places.txt` | which region each model hears | 1 min |
| `spots.py keep3 0 18` | sparse dreams of the 18 places | not timed alone |
| `making.py` | records the search for three songs | 5 min |
| `bank.py grow`, `measure`, `near`, `learn` | songs and network for the sliders | about 12 min |
| `check_js.py > check_js.txt` | synth.js against song.py | not timed alone |
| `imitate.py` | the synthesizer fitted to real clips | 1 min |
| `compare.py > compare.txt` | three models on every sound | 4 min |
| `likeness.py > likeness.txt` | dreams beside real clips, and how full they are | 10 s |
| `control.py grid\|embedding` | rebuilds real clips | 1 min |
| `build_page.py`, `build_explore.py [address]` | data of the two pages | 2 min |
