# Sounds dreamed from BirdNET

Work done on 2026-12-23 and 24. The question was whether a sound recognition model can
be run backwards: start from noise, or from a place in its latent space that no
recording is near, and make a sound that fits.

It can. The best sounds come from a synthesizer whose settings are searched
until two BirdNET models take the song for the species. Its songs are clean notes,
and some have the shape of the real call: harsh falling calls for the blue jay,
a rising note for the towhee, a long hoot in one of the two songs for the tawny owl. Perch 2.0, whose
scores no search sees, puts the right species 1st of 14,795 for 26 of 28
species when BirdNET picks the better of two songs. (All counts take two names of one
species as one, see below.)

There were four rounds. The owner judged the sounds after each of the first two, and
used the page with sliders after the third.

1. Sounds could be anything, with a price for a full spectrogram. The free ones
   all sounded roughly the same, the sparse ones were still covered by
   high-pitched noisy texture, and the synthesizer was promising.
2. A hard limit for the sparse sounds and a new synthesizer. Sparse was much
   better, but like "a nightmarish music box" that mostly has the same shape.
3. The synthesizer got echo and up to four voices, 20 more species, places that
   two models agree on, and a page with sliders.
4. A song for every species that BirdNET+ V3.0 knows, to start from on the page
   with sliders. A song goes on while a slider moves, and there are more sliders
   for the latent space.

`page/index.html` is a listening page, which also shows step by step how one song
is found and what is thrown out. `page/explore.html` has the synthesizer itself
with sliders for its settings and for its place in the latent space. The data of
both is not in git: `build_page.py`, `build_explore.py` and `build_species.py` make it.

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
  with noise 20 dB below it. The scores below have that noise too, except
  those of real clips.

## Known species

The round 3 songs are `song` and `song-seed1` in `compare.txt`, two for each of 28
species. The 20 new species were chosen before any of them was tried.

| Sound | Perch has the right species 1st |
|---|---|
| Real recordings, for each species the clip V3.0 is most sure of | 8 of 9 |
| **Synthesizer, round 3**, better of two by BirdNET | 26 of 28 |
| each start | 24 and 25 of 28 |
| only the first 8 species | 7 of 8 |
| Synthesizer, round 2, best of three, 8 species | 7 of 8 |
| Synthesizer, round 1, best of three, 8 species | 4 of 8 |
| Sparse, 3% (`keep3`) and 1% (`keep1`), 8 species | 7 and 5 of 8 |
| First sparse version, no hard limit (`clean`) | 8 of 8; repeats 6 and 6 |
| Any sound, V3.0 alone (`plain`) | 4 of 8 |

- Real clips are not always easy: of all 334 that `real.py` looks at (40 for each
  species, 14 for the robin), Perch has the right species 1st for 126.
- The 8 of 8 for `clean` is no result of its own: that method was picked because
  Perch agreed with this run. Its repeats are the fair numbers.
- **The two BirdNETs agreeing is the best sign of a good song.** In round 2 Perch
  had the right species 1st for 16 of the 18 songs that V2.4 gave more than 0.5, and
  for none of the other 6. V3.0 above 0.5 was a weaker sign (14 of 20, and 2 of
  the other 4). The limit for V2.4 was then tested unchanged on the 20 new species:
  33 of 35, and 2 of 5 at 0.5 or less. On those species V3.0 alone did as well
  (35 of 37, and 0 of 3).
- All counts here take two names of one species as one. Perch has three of the frogs
  twice, such as "Hyla versicolor" and "Dryophytes versicolor" for the gray
  treefrog. This was found after the first count, and it changes only the gray
  treefrog: without it the table has 25 of 28, and 23 and 24 for each start, and the
  test above 31 of 35.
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
- A high score from V3.0 by itself is easy to get: it gives the 3% sparse sounds more
  than the real clip for 5 of 6 species (the 1% sounds for 2 of 6), so a confidence
  near 1 from it is no sign of a real call.
- For plain noise the right species is in 53rd to 244th place. Tawny owl is the
  exception: Perch puts it 1st for noise too, with a share of 0.04.
- A song fits the real clip of its own species best in 1 and 4 of 9 cases (1 by
  chance, `likeness.txt`). One clip shows only one of a species' calls, so this
  says little.
- `imitate.py` fitted the round 2 synthesizer (no echo) to six real clips, with no
  recognition model. BirdNET gives those imitations 0.002 or less, and 0.01 or less
  with the faint noise. The fits are rough, so this only shows that a fit on such a
  blurred measure is not recognised.
- All three models learned mostly from the same public recordings, so Perch is
  a second opinion, not an independent one.

## A song for every species

A search of its own (`sing.py`) takes about a minute per species, so all 11,725
labels of V3.0 would take nine days. `every.py` searches for all of them at
once: each song that is played is scored for every species, and each species keeps
the best song it has had (MAP-Elites). A new song is a changed copy of a species'
best, or a mix of two, and may turn out to be the best for a third.

It played 5.17 million songs in about eleven hours, the last five of them only for species
whose songs were still weak, and 297,000 more in 2.8 hours for the 3,612 labels that only
Perch has. `finish` then hears each species' song again over six windows with faint noise
that the search has not used, with the settings rounded as the page stores them. Perch hears
each song once. These are the songs that the page has (the first kind below, `price` in
`every.txt`):

| Share of the species | V3.0 more than 50% sure | V3.0 puts it 1st | V2.4 more than 50% sure | Perch puts it 1st | Perch: top 5 |
|---|---|---|---|---|---|
| All 11,725 | 34% | 70% | 45% | 21% | 38% |
| The 6,475 that V2.4 has too | 46% | 78% | 45% | 32% | 56% |
| The 5,250 that it lacks | 19% | 59% | | 5% | 12% |
| Both BirdNETs more than 50% sure (1,997) | 100% | 100% | 100% | 62% | 88% |
| Only V3.0 more than 50% sure (999 that V2.4 has) | 100% | 98% | 0% | 32% | 63% |

- V2.4's and Perch's shares count only the species that they know (6,475 and 11,191).
- Perch had no part in this search. It chooses among 14,795 labels, and the right one is
  in 18th place in the median.
- **Two of three songs are weak**: V3.0 is not sure of them. The page shows those
  species in grey and does not leave them out.
- **Heard again, the songs score lower than during the search**: V3.0 is more than 50%
  sure for 34% of the species, not 46%. The search keeps the highest score a song has
  had, and part of a high score is luck with the noise.
- After 362,000 songs it was 10%, after 1.67 million 20%, after 2.37 million 23%. The next
  2.8 million, five hours of `search weak`, were for the 9,030 species below 50%, and hear a
  song that may be better in six windows instead of three. After them it is 34%, and Perch's
  1st places went from 18% to 21%.
- Those five hours made 1,534 weak songs of the page strong and 223 strong ones weak. No
  songs were made for the strong species, but a song made for another species can still
  replace theirs. As a group they are as good as before: V3.0's mean score is 0.74 both
  times, and Perch puts 50% of the group first (49% before).
- Perch puts 27 of the 28 species of `sing.py` first, with the songs of this search and
  with their own. This does not show what a longer search for one species gains: they are
  mostly well-known species, and this search started from the songs of `sing.py` and still
  has 2 of them unchanged.
- Each species keeps two songs: one that both BirdNETs are sure of, and one that is also
  ahead of all other species. They do equally well (Perch puts 20% of both first, on
  the species with an odd number). The page has the kind that Perch
  puts first more often on the species with an even number: the second kind until the last
  five hours, the first kind since then. Taking the better one for each species, by the BirdNETs'
  scores, changes the shares by less than 1 point.
- **Labels that only Perch has** did badly: heard again, Perch is more than 50% sure of 0.2%
  and puts 3.3% first. V2.4 has 17 of these labels and is not more than 50% sure of any.
  Of the 3,612 that were searched, 35 turned out to be species of V3.0 under another name and
  three are in Perch's list twice, so the page has 3,574.

- **What counts as the same species** is in `names.py`. The three models use
  different lists: 6,475 of V2.4's 6,522 labels and 11,191 of V3.0's 11,725 have a
  partner. Some are the same species under a new name, found by common name, by the
  same last word in another genus, in the Oversample server's list of names, or by
  hand (most of those checked in the Catalogue of Life). The last two are in
  `same-species.tsv`. `names.txt` lists the pairs that are not plain matches.
- Tried and dropped: steps along the gradient of the models' scores were no better
  than steps against it, and a small network that picks the most promising changes
  gained 1.4 times per song played but took over a quarter of the GPU. Hearing a
  song again only if it beats a species' best by 5% did as well as the
  two other rules that were compared.

## Places in the latent space

`sing.py places` and `spots.py keep3`, on the grid of V3.0 that
`../latent-decode` reads. Closeness is the cosine, measured from the mean of all
moments, over 12 shifted windows with faint noise: one window says little (the
same song can have 0.79 with one noise and 0.06 with another).

For round 3 the search also needs V2.4 to agree. `second.py` takes V2.4's
embedding of 2,262 real moments and its mean for each region. From that V2.4
puts a moment of a left-out recording in V3.0's region about 55% of the time, against
22% for always naming the largest region. Perch gets the same treatment, but only
to judge (`places.txt`).

| Region | V3.0: round 2 | round 3 | sparse | real sounds | Perch's region, round 3 |
|---|---|---|---|---|---|
| Insects | 0.50 | 0.52 | 0.59 | 0.32 | Insects (right) |
| Music | 0.63 | 0.45 | 0.74 | 0.69 | Music (right) |
| Rain | 0.21 | 0.50 | 0.67 | 0.46 | Quiet |
| Rumble | 0.50 | 0.57 | 0.53 | 0.28 | Quiet |
| Clicks | 0.71 | 0.72 | 0.41 | 0.50 | Clicks (right) |
| Motors | 0.53 | 0.75 | 0.56 | 0.58 | Motors (right) |
| Dawn birds | 0.53 | 0.64 | 0.68 | 0.57 | Dawn birds (right) |
| Single calls | 0.47 | 0.29 | 0.38 | 0.14 | Insects |
| Crowd | 0.29 | 0.40 | 0.62 | 0.64 | Crowd (right) |
| Quiet | 0.58 | 0.64 | 0.60 | 0.37 | Rain |

- Real sounds are the median of 2,262 windows of 3 s, read as a song is
  (`second.py real`).
- The region that was asked for is the nearest one for Perch for 7 of 10 songs of
  round 2, 6 of 10 of round 3 and 3 of 10 sparse sounds. For real moments of
  left-out recordings it is about 55%.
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
of `song.py`). In `check_js.txt` the spectrograms of the two correlate at 0.9999, and
BirdNET's top scores (logits) differ by 0.01 (V3.0) and 0.02 (V2.4) in the median, with the
same noise behind both. Other noise alone changes them by 0.22 and 0.27. No model runs in the
page. Instead:

- `bank.py grow` changes songs towards places where real sounds are, 33,600 in
  all, and `measure` picks 6,000 that are spread out and measures each over six
  windows. A slider of the latent space goes to the nearest of these songs and
  of those of the species.
- The sliders are the first six axes, which have names, then the uncommon kinds of
  sound of `../latent-decode` and axes 7 to 12 ("PC 7"). Of the 26 kinds, the page
  has the 11 that songs get at least half as far towards as real sounds do
  (98th percentiles). Towards the other 15, songs go 8 to 50% as far: caws 8%, frogs
  21%, talking 32%, clatter 47%.
- **Local components.** For the song at hand, the page asks the network below how
  its place changes with each setting, and takes the six directions that change
  it most (singular vectors). These sliders change the settings a little at a time,
  so the sound changes gradually. In `check_local.txt` the first one, moved to
  its end, takes a song a little further (1.58 standard deviations on the 12 axes)
  than a change of random settings that is twice as large (1.41). The later ones need
  larger changes for the same distance. 79 to 89% of the moves go in the direction that the
  network says, but only roughly (cosine 0.36 to 0.47), so the sliders have no
  names.
- While a song plays, each new version of it starts at the same point of the 3 s
  and the two overlap for 0.15 s. `synth.js` works out pitch, loudness and overtones
  2,000 times a second instead of for each sample, which takes half the time. In
  between they run in straight lines. At first the overtones jumped from step to step and
  each note began at the same point of its wave: 1% of the strong songs then lost more than 20
  points of V3.0's score, one of them 54. Now none of 600 does.
- On the twelve axes songs reach 55 to 77% of the range of real sounds, and all of it
  on the fifth (2nd to 98th percentile, `bank.py reach`). So the ends of most sliders are
  not the most extreme sounds.
- For songs changed by hand, a small network guesses the place from the settings
  (`learn`), and the page calls it an estimate. On 1,500 songs of the bank that were
  kept out of the training it explains 56 to 70% of the variation on the six axes,
  but 74% of them share half or more of their settings with a song in the training.
  Trained without any song that shares 8 or more settings with one of the 1,500, it
  explains 15 to 44% (`bank.py apart`). So the guess is only of use near songs that were
  measured.
- That is how the page uses it: the network's error for the measured song that a
  sound was made from is taken off, less the more the settings have changed. In
  `check_moves.txt` the median error on the six axes together is 0.47 and 0.50
  standard deviations of real sounds after one slider was moved, 0.48 to 0.92 for
  variations and 0.68 for blends. Always guessing the mean gives 1.0 to 1.2. The estimate
  is clearly better than keeping the old place for blends and for large and medium
  variations (0.68 against 1.18, 0.92 against 1.23, 0.66 against 0.79). After one or two
  sliders, and for small variations, it is no better (0.47 against 0.43, 0.50 against 0.42,
  0.62 against 0.62, 0.66 against 0.65, 0.48 against 0.47).

## Piano keys, MIDI and WAV files

The Piano button of the slider page opens piano keys (`page/keys.js`). While a key
is held, it repeats the song, or only the song's low, middle or high note, moved to the
pitch of the key. It always plays at least one whole note.

- The keys work with the mouse, with fingers, with the letters of the computer's
  keyboard and with a MIDI keyboard. The octave follows the song: the letter A and
  MIDI's middle C are the C at or below the song's own mean pitch, but at most the C at
  8.4 kHz. An orange dot marks the key with that pitch. Notes above 14 kHz are cut off, so
  keys above that are grey and silent.
- The keys are tuned when a song is loaded, blended or replaced by a variation. A
  synthesizer slider or a local component does not tune them again, so the Pitch slider
  moves what every key plays.
- Each note is made 0.1 s before it sounds, so a slider is heard from the next note on.
- A MIDI knob, wheel or fader can move any slider. Move it, press "Choose slider" and
  click the slider. The page calls it by its MIDI controller number, such as "CC 21". The
  browser remembers the choice. Several can move at once, and what they change until none
  has moved for 0.5 s is one step of Undo.
- MIDI also plays while the piano keys are closed.
- The pitch of a note is the mean over its length. Over 300 notes without overtones it
  was 0.02 semitones off in the median, and between -0.34 and 0.58 for 90% of them. Notes
  with a wide sweep are the ones that are off, and noisy notes have no clear pitch at all.
- Every note is made as loud as its kind is at the song's own pitch. A held key is about as
  loud as the song itself: 1.3 dB louder in the median of 24 songs, and between 3.4 dB
  quieter and 5.0 dB louder for 22 of them.
- claude.ai blocks MIDI for the pages it shows, so MIDI needs `serve.py`, which opens the
  page from this computer. MIDI was tested with a MIDI file played into the computer's
  own MIDI input, not with a real keyboard.

Save WAV saves the 3 s and the echo after them, 16 bit at 32 kHz (`page/save.js`). The
file's GUANO metadata says that it is a synthetic sound, and has the synthesizer's version
and all 80 settings as JSON (`Oversample|Synth|Settings`), which give the same sound again.
The scientific name is only in `Oversample|Synth|Imitates`. It is not in GUANO's own species
fields or in the file name, so that the songs don't get into training data by mistake.
claude.ai lets a page save zip files but not WAV files, so there the WAV is inside a zip.

## In the app

The app's Recordings library has these songs as "BirdNET dream". Its files are in
`synths/dream/` at the root of the repository, and are in git. `build_app.py` makes them
from the data of the slider page:

- `worker.js` makes the song of one species as a WAV file, for Play synth and Load in the
  library.
- `index.html` is the slider page. With `embed=1` in the address it has the app's colours
  and no title, and Load in place of Save WAV sends the sound to the app. The messages are
  `loading` (the page shows how much of its data has arrived), `ready`, `load` and `close`.
  The app selects an open file of the same name, so two different sounds never have the same
  name: an unchanged song has the English name of its species and the number of its label
  ("Common Blackbird, BirdNET dream 11172 (synthetic).wav"), and a changed song has a code
  made from its settings in place of the number. `name=` in the address is the app's
  English name for the species. With `from=file` in the address the app answers `ready` with
  `open` and the settings of a file, and the page answers `opened` or `refused`
  (`src/components/synth_options.rs`). A name in the file that is not in this version's list
  is not shown. Change `page/explore.html`, not this copy, then run
  `build_app.py`.
- `names.bin` lists which species have a song. The library has some species under another
  name than BirdNET+ V3.0. `app-names.tsv` has 3,936 such names, each with the rule that
  found it (see `write_names` in `build_app.py`).

The app has the 11,725 labels of V3.0, weak songs included, and not the labels that only
Perch has. On 2026-12-25 the library listed 16,594 species. 11,521 of them (69%) have a
song, and these have 95% of all recordings:

| Group in the library | Species | With a song | With a strong song (V3.0 50% or more) | Share of the group's recordings |
|---|---|---|---|---|
| Birds | 10,919 | 90% | 3,641 | 98% |
| Frogs | 1,618 | 37% | 160 | 96% |
| Grasshoppers | 1,561 | 30% | 126 | 71% |
| Insects | 1,183 | 21% | 37 | 91% |
| Land mammals | 741 | 41% | 79 | 94% |
| Bats | 320 | 10% | 9 | 5% |
| Marine mammals | 38 | 89% | 9 | 99% |
| Other | 214 | 8% | 1 | 64% |

The library's species without a song are ones that V3.0 has no label for, such as the
pipistrelles, or that it has only as part of another species, such as the Dark-capped Bulbul.

The noise in the app is a smaller copy (134,000 bytes in place of 576,000). With it V3.0's
scores changed by 0.3 points in the median and by 7 at most, in two tests with 160 and 81
strong songs. The scores hold only with this noise: with new random noise, about 18% of the
160 songs lost more than 20 points.

The songs belong to the rows of `../birdnet-v3-bench/birdnet-v3-labels.tsv`. If that file
changes, `build_app.py` stops when the names no longer match, and the page and the worker
refuse a label file that is not the one the songs were made for.

## Control: rebuilding a real clip

`control.py` asks for a sound with the same inner values as a real clip. It
finds one at 0.82 to 0.99, but the spectrogram has only traces of the original:
the pattern of notes correlates at -0.01 to 0.19, and the own original is the
best match for 5 of 8 clips (1 by chance). From the embedding alone it is 2 of
8. So the model's last layers keep what kind of sound it is and little of how
it went, and the constraints decide how a dream sounds.

## Limits

- Judged by models and by looking at spectrograms. The owner has not said yet how the
  songs of rounds 3 and 4 sound.
- Real recordings were taken for 9 of the 28 species only (CC0, from BirdSet's POW
  set, which has 3 calls of the wood pewee and none of the others).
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
| `real.py > real.txt` | picks the real clips | 30 s |
| `species.py METHOD 0 8` | dreams without the synthesizer, of the first eight species | 1 to 2 min |
| `sing.py pool` | random songs, needed once before the next three | 80 s |
| `sing.py species 0 4 [seed]` | songs for the first four species | 4 to 5 min |
| `second.py` | V2.4's and Perch's reading of the regions | 2 to 3 min |
| `sing.py places 0 9`, then `9 18` | songs for the 18 places | about 15 min each |
| `second.py real` | how close real sounds are to their regions | 2 min |
| `second.py judge FILES > places.txt` | which region each model hears | 1 min |
| `spots.py keep3 0 9`, then `9 18` | sparse dreams of the 18 places | not timed alone |
| `making.py` | records the search for three songs | 5 min |
| `bank.py grow`, `measure` | songs for the sliders of the latent space | about 9 min |
| `names.py > names.txt` | which labels of the three models are the same species | 4 s |
| `every.py search MINUTES`, `finish` | songs for all of V3.0's labels, their scores | the minutes given, then 28 min |
| `every.py search MINUTES weak` | goes on, only for the species that V3.0 gives at most 50% in the last `finish` | the minutes given |
| `names.py others NAMES.sqlite COL.zip` | the labels that only Perch has, needed once before the next row. The first file is the name list of the Oversample server (built in `../batchi-backend`), the second the ColDP download of the Catalogue of Life | not timed |
| `every.py search MINUTES perch`, `finish perch` | songs for the labels that only Perch has | the minutes given, then 5 min |
| `every.py show > every.txt` | the results of both | 2 s |
| `bank.py near`, `learn`, `apart` | the network that guesses places, from the songs of the page and changed copies of them | 3 min |
| `build_page.py [address]`, `build_explore.py [address]` | data of the two pages; the address is that of the other page | 2 min |
| `build_species.py` | the slider page's songs per species. Always run it after `build_explore.py`: the page stops if the two files do not belong together | 5 s |
| `build_app.py` | the app's files in `synths/dream`, without a GPU. Run it after a change to `page/` or `app/`. `--check` only compares | 1 s |
| `build_app.py names NAMES.sqlite [SPECIES.json]` | `app-names.tsv`, from the name list of the Oversample server and the species that its `/search/species` lists | 10 s |
| `python3 serve.py` | opens the slider page from this computer, for MIDI | until Ctrl+C |
| `check_js.py > check_js.txt` | synth.js against song.py | 5 min |
| `check_moves.py > check_moves.txt` | the slider page's estimates against measured places | 1 min |
| `check_local.py > check_local.txt` | what the local components move | 80 s |
| `node check_page.cjs [folder] [part]` | the slider page in a browser: states, keyboard, sound, piano keys, MIDI, saved files, touch, six widths; screenshots go to the folder | 5 min |
| `node check_app.cjs [folder] [part]` | the app's files in a browser: the noise, 20 songs of the worker, the slider page in a dialog, its messages and file names; screenshots go to the folder | 3 min |
| `imitate.py` | the synthesizer fitted to real clips | 1 min |
| `compare.py > compare.txt` | three models on every sound | 4 min |
| `likeness.py > likeness.txt` | dreams beside real clips, and how full they are | 10 s |
| `control.py grid\|embedding` | rebuilds real clips | 1 min |

A script that finds results of an earlier run with another split (such as `0 9` after
`0 18`) stops and names the file to delete.
