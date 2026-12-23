# Sounds dreamed from BirdNET

Work done on 2026-12-23. The question was whether a sound recognition model can
be run backwards: start from noise, or from a place in its latent space that no
recording is near, and make a sound that fits.

It can, but the sounds are thin, busy textures and not clean calls. For a known species they are more than a trick on one model. Perch
2.0, whose scores the search never sees, puts the right species 1st of 14,795
for 6 of 8 dreams, in each of two runs. (A first run gave 7 of 8, but the method
was chosen by that result.) Ovenbird and blue jay dreams also look a little like
a real call; the others don't.

`page/` is a listening page (`page/index.html`; `build_page.py` makes its
sounds, which are not in git).

## How it works

`onnx_torch.py` runs the ONNX file as torch operations, so the gradient of a
score reaches the samples. It gives the scores of onnxruntime to 0.0014
(`check_port.py`). `dream.py` then changes a 4 s loop of noise with Adam.

Three things keep the search from ending in a sound that only fools the model:

- **Changes on the way to the model.** Each step shows it random 3 s windows
  with a different speed (up to 7% faster or slower), tone colour, echo and
  added noise.
- **A price for a full spectrogram** (`fullness`). Without it the result is
  hiss with faint shapes.
- **Two models have to agree**, BirdNET+ V3.0 and BirdNET V2.4.

The second way is `evolve.py`, a small synthesizer with two voices: notes with
a smooth pitch and loudness curve, overtones, trill and breath. Its 46 settings
are bred, which needs no gradient.

## Known species

Perch's 1st choice is the right species (`compare.txt`):

| Sound | Right species 1st |
|---|---|
| Real recordings | 6 of 6 |
| Any sound, V3.0 alone (`plain`) | 4 of 8 |
| Changes and a low price, V3.0 alone (`simple`) | 4 of 8 |
| The same, V3.0 and V2.4 (`both`) | 5 of 8 |
| Three times the price, V3.0 and V2.4 (`clean`) | 7 of 8; repeats 6 and 6 |
| Synthesizer, V3.0 alone (`synth`) | 4 of 8 |

- For plain noise the right species is in 53rd to 244th place. Tawny owl is the
  exception: Perch often puts it 1st for noise, with a share of about 0.05. The
  tawny owl dreams have 0.71 to 0.82.
- V3.0 gives the dreams 0.99 to 1.00 and the real clips 0.81 to 0.94, although
  those are the clips it was most sure of among 40. A confidence near 1 is
  therefore no sign of a real call.
- V2.4 gives 0.00 to 0.45 to the `plain` and `simple` dreams, which V3.0 made
  alone, so a dream made with one model does not always convince another.
- The synthesizer gives the cleanest sounds. Its search often gets stuck: V3.0
  gives 0.83 or more to 3 of the 8 songs (ovenbird, tawny owl, bullfrog) after
  the best of three tries, and 0.33 or less to the others.
- Likeness to a real call (`likeness.txt`, one real clip per species): the
  pattern of notes in the `clean` dreams fits their own species best in 9 of 18
  cases, 3 by chance. That comes mostly from the ovenbird (correlation 0.14 to
  0.23, against 0.08 to 0.09 with other species) and the blue jay (0.10 to 0.16,
  against 0.07 to 0.10). `plain` dreams fit their own species in 0 of 6.
- All three models learned mostly from the same public recordings, so Perch is
  a second opinion, not an independent one.

## Places in the latent space

`spots.py`, on the grid of V3.0 that `../latent-decode` reads (closeness is the
cosine, both measured from the mean of all moments):

- The 10 regions: 0.58 to 0.87. Real moments of a region have a median of 0.17
  to 0.61, so a dream is nearer to the middle of a region than recordings are.
- Places far from every recording: 0.88 to 0.95 on the 12 axes. Their nearest
  real moment is at 0.58 to 0.60, against 0.84 for a random place.
- Between two regions 0.73 and 0.75; the opposite of a region 0.34 and 0.57.

These work less well than species. The sparse dreams of different places look
much alike, with a band of low sound under scattered dots. Only V3.0 was in the search, and Perch's 1st
choices rarely fit: it hears a serin in the rain dream and an oriole in the
insect dream. The next thing to try is a V2.4 or Perch reading of the same
regions, so that two models have to agree here too.

## Control: rebuilding a real clip

`control.py` asks for a sound with the same inner values as a real clip. It
finds one at 0.82 to 0.99, but the spectrogram has only traces of the original:
the pattern of notes correlates at -0.01 to 0.19, and the own original is the
best match for 5 of 8 clips (1 by chance). From the embedding alone it is 2 of
8. So the model's last layers keep what kind of sound it is and little of how
it went, and the constraints decide how a dream sounds.

## Limits

- Judged by models and by looking at spectrograms. Nobody has listened to them
  for this file.
- Eight species, chosen because six have CC0 recordings in BirdSet's POW set.
- The synthesizer's search is random and depends on its start.

## What could come next

- A generator trained on recordings (a decoder or a diffusion model steered by
  BirdNET). It would give natural sounds for a place in the latent space, and
  is a training job of its own.
- In the app: tract has no gradients, so only the synthesizer's way could run
  there. A song takes about 2,400 runs of the model per try.

## Running it

Python with torch (CUDA), onnx, onnxruntime, soundfile, matplotlib and Pillow,
`OMP_NUM_THREADS=1`. Results go to `~/.cache/oversample-research/latent-dream`.
Needs the files of `../latent-decode`. About 5 GB of GPU memory.

| Script | What it does | Time |
|---|---|---|
| `check_port.py` | compares the torch copy with onnxruntime | 10 s |
| `real.py` | picks the real clips | 30 s |
| `species.py METHOD` | dreams of the eight species | 1 to 2 min, `synth` 4 to 8 min |
| `spots.py simple\|synth 0 18` | dreams of the 18 places | 2 to 5 min |
| `compare.py > compare.txt` | three models on every sound | 30 s |
| `likeness.py > likeness.txt` | sparse dreams beside real clips | 10 s |
| `control.py grid\|embedding` | rebuilds real clips | 1 min |
| `build_page.py` | sounds, pictures and numbers of the page | 1 min |
