# Small models for music and speech

Tests made on 2026-12-25 for the Line drawing box: which small models could give it
more to draw for music and speech than BirdNET+ V3.0 does. The app now has Basic Pitch,
the first layer of Whisper and, since 2026-12-30, mn04 with layers of our own (`app/`, run by
`birdnet-worker/src/sound_models.rs`) and aubio (`src/beats.rs`), and offers Beat This! as a
download.

| Model | File | Licence | Result |
|---|---|---|---|
| Basic Pitch (Spotify): notes | 0.23 MB | Apache 2.0 | Works. Separates played notes from overtones much better than the Chromagram. |
| Whisper tiny, first layer only: speech sounds | 2.5 MB | MIT | Works. Gives the kind of speech sound and the vowel every 20 ms. |
| Beat This!, small version: beats | 5.8 MB with 16-bit weights | MIT | Works for music with a clear beat, also with only the last 10 s of sound. |
| EfficientAT mn04: 527 kinds of sound | 4 MB | MIT | Names some instruments well. No better than BirdNET for animals. |
| charsiu, small Mandarin aligner: speech sounds | 40 MB | MIT | Not needed. Whisper's first layer is better and much smaller. |

The first four run in tract, the app's engine, and give the same answers as onnxruntime
(`engine/`; the cut-down Whisper differs by about 1% at most). Middle of 12 runs on one thread,
on a busy computer, built for wasm32 as in the app and run by node:

| Model | Load | Run | Faster than real time |
|---|---|---|---|
| notes | 0.2 s | 94 ms for 2 s of sound | 21 times |
| speech | 0.1 s | 49 ms for 2 s | 40 times |
| beats | 0.7 s | 1.2 s for 10 s | 9 times |
| mn04 | 0.3 s | 69 ms for 3 s | 43 times |

## Notes: Basic Pitch

24 pieces made from note lists (12 styles, 2 of each), so every played note is known
(`notes.txt`):

| | Chromagram | Basic Pitch |
|---|---|---|
| Moments with a note, best F | 0.50 | 0.79 |

- Basic Pitch is ahead in every piece. The Chromagram also shows overtones, which count as
  wrong here, but it has to: it shows all the sound.
- With Spotify's own thresholds 46% of the listed notes have the right pitch and start
  within 50 ms, and 56% within 200 ms. For piano it is 77 to 93%.
- Also with 200 ms allowed, it misses about 80% of choir notes and over half of slow string
  notes, because it needs a clear start. The pitch itself is still there in its other output.
- In four commercial songs it finds the bass and repeated strikes. Singing is mostly a pitch
  line without notes.
- On a bird, a frog and people talking it finds almost no notes.

## Speech: Whisper tiny

espeak-ng spoke 72 sentences in 7 languages and gave the time of each sound. A linear reading
of each layer was tested on a language that was left out (`speech.txt`):

| Read from | 6 kinds of sound right | Vowel open or closed, R² | Vowel front or back, R² |
|---|---|---|---|
| the sound itself (80 mel bands, 90 ms) | 78% | 0.75 | 0.64 |
| Whisper, after layer 1 | 90% | 0.86 | 0.80 |
| Whisper, after layer 4 | 78% | 0.80 | 0.78 |
| charsiu, best layer | 85% | 0.87 | 0.78 |

- The kinds are vowel, hiss, stop, nasal, glide (with l and r) and silence.
- `cut.py` keeps only the first layer and takes 2 s of sound in place of 30 s. Its values are
  98% the same (median cosine).
- The voices were the same in all languages, so the "man or woman" column shows only that the
  layer knows the voice.
- **Real people:** in 8 phone recordings of talking, the vowel readings follow the app's own
  formants, although they were fitted on synthetic speech only: rank correlation 0.86 with
  F1 and 0.64 with F2 (`speech-real.txt`). The plain sound gives 0.79 and 0.51.
- **Vowels in Hz:** the Formants box draws the vowel readings on its F1 and F2 axes. Fitted
  on the same 8 recordings (2978 vowel moments, `speech-places.txt`), a closed vowel is at
  F1 350 Hz and an open one at 825 Hz; a front vowel is at F2 2541 Hz and a back one at
  1079 Hz. In a recording left out of the fit, the typical distance from the app's own
  measurement is 9% for F1 and 17% for F2, so F2 is a rough place only: the middle of the
  recording's own F2 is 21% off.
- It gives an answer for any sound, also for a frog. It needs the app's speech detector
  (Silero) to turn it off.
- No recording with known speech sounds and real people was tested.

## Live sound: how near to the newest sound the networks can be read

A window that ends at the newest sound has less sound after its last readings than one in a
recording. The same made music, and the speech that the readings were fitted on, with 0.35 s of
new readings from each window (`late.py`, `late.txt`):

| Sound after a reading | Notes, F | Kind of speech sound right |
|---|---|---|
| none | 0.59 | 95% |
| 40 to 46 ms | 0.60 | 97% |
| as in the app for recordings (166 ms, 500 ms) | 0.61 | 97% |

The app uses 45 ms (`src/live_sounds.rs`), so live results are behind by that and by the time
from one question to the next, 0.25 s.

## Beats: Beat This!

F within 70 ms, on the same 24 pieces (`beats.txt`):

| Sound the model gets | Beats | First beat of the bar |
|---|---|---|
| the whole piece | 0.90 | 0.86 |
| the last 10 s, answer 0.3 s late | 0.82 | 0.75 |
| the last 5 s, answer 0.3 s late | 0.71 | 0.56 |

- Weak for piano alone (0.59 and 0.73) and for a piano with a changing tempo (0.43 and 0.57).
- Five real songs get an even beat of 71 to 100 a minute.
- Animals, rain, wind and talking get almost no beats. Exceptions: a two-spotted cricket, a
  street with sellers and, less often, a saddle bush-cricket.

### In the app

`beat_app.py export` writes `beat-this-small-fp16.onnx` (`BEATS` in
`oversample-ipc/src/classifier/catalog.rs`). Its answers differ from those of 32-bit weights by
0.01 at most. The app reads recordings in windows of 10 s and uses the middle 7 s of each, so a
moment has the same beats wherever the play position came from. Mean F of the 24 pieces
(`beat-app.txt`):

| Sound around the part that is used | Beats | First beat of the bar |
|---|---|---|
| the whole piece at once | 0.90 | 0.86 |
| 1.5 s, as in the app | 0.86 | 0.80 |
| 1 to 3 s | 0.83 to 0.86 | 0.80 to 0.82 |

Live sound has aubio's beats also when the model is there: a window takes about 1.2 s, and the
notes and speech sounds would wait for it.

The app downloads the file from `huggingface.co/pengowray/oversample-beats`, at the commit in
`BEATS.url`. For the tests that need the file, copy it to `dev-models/`.

### aubio: beats without a model

[aubio](https://github.com/aubio/aubio) (Paul Brossier, GPL-3.0) finds beats with signal
processing only, in the order of the sound. The user's `loop-pup` project uses it. Same pieces,
same score (`beats-aubio.txt`):

| | Beats | Also right at half or double the tempo |
|---|---|---|
| aubio, the settings of loop-pup | 0.56 | 0.66 |
| aubio, its 7 onset modes | 0.54 to 0.63 | 0.61 to 0.69 |
| Beat This!, last 10 s, 0.3 s late | 0.82 | not measured |

- It is perfect for the marches, the synth pieces and one waltz, and poor for slow held notes
  (choir, organ, strings: 0.16 to 0.28).
- It gives about 2 beats a second for any sound, also rain and animals, and its confidence does
  not tell them apart. It must be on only while something else hears music. BirdNET's regions,
  which the Line drawing box already has, can do that.
- It gives no first beat of the bar.
- The app runs it on pieces of 10 s, each after 6 s of the sound before it, so a moment has the
  same beats after a jump in the recording. On the same pieces this is a little better than one
  run over the whole file (`beat_leads.cjs`, `beat-leads.txt`): 0.66 against 0.56, or 0.72
  against 0.67 with half and double the tempo counted as right. With 3 to 8 s before a piece it
  is 0.59 to 0.66.
- The browser build is the npm package `aubiojs` (0.4 MB). aubio is GPL, so it can be used in
  the app but not in `oversample-core`, `xc-lib` or other MIT/Apache crates.

## Instruments and animals: mn04

- **Instruments** (42 sounds of a sound font, 15 families): its own class names are right for
  51% of 3 s windows. Piano, flute, synth, mallets, bowed strings and brass are right in 83 to
  100%; guitars, saxophone, bass, choir and organ in 6 to 25%. A sound font is not a real
  instrument, so this may be too low.
- **Its embedding is no better than BirdNET's:** families 67% against 64%, groups of animals
  (bird, frog, insect, mammal; 66 recordings) 59% against 62%. The app already has BirdNET's.
- **Which instrument an animal sounds like:** grasshoppers and bush-crickets are most often a
  rattle, a tuning fork or a jingle bell, a common toad a didgeridoo, a badger's rustling a
  maraca. Two windows of a recording get the same one in 35% of cases, against 6% for two
  recordings. The confidence is very low (median 0.002), so it is a comparison, not a
  detection.

### In the app: who sings, talks or plays, at each frequency

The Garden box could not tell talking from music: BirdNET has one class for all music, and it
hears "music" in most talking. `families.py` adds a small decoder to mn04 (the file is 2.6 MB,
`SoundModel::Players`). mn04 itself is not trained further. The file has 435 values for every
40 ms:

- **Shares:** how much of the sound in each of 32 bands of frequencies is of each of 11 families
  and of "other". The families are drums, voice, bowed strings, guitar (and other plucked
  strings), bass, piano (and harpsichord), organ (and accordion, harmonica), bells (and
  marimba, kalimba), brass, woodwind and synthesizer.
- **Families:** how sure it is that each family is there. 0.5 is the level from which it counts.
- **24 tags,** from mn04's own classes: speech, singing, music and six groups of animals and
  other sounds, then 15 everyday sounds such as thunder, an engine or a dog. The 15 are scaled
  so that 0.5 is the level from which each one counts. The first 9 are not scaled.
- **16 section values:** two windows of the same part of a song have values that are near each
  other.

Only the shares change within a window of 3 s.

**Training.** On mixes made from sounds of one family at a time:

- FluidSynth with the sound fonts FluidR3 (MIT) and TimGM6mb (GPL-2), and instruments made from
  formulas in `families.py`.
- Real singing: 16 of the 20 singers of VocalSet (J. Wilkins, P. Seetharaman, A. Wahl and
  B. Pardo, 2018, CC BY 4.0).
- Speech: a LibriVox reader (public domain) and espeak-ng. Also a simple made singing voice.
- Recorded guitars and synthesizers, half of what is heard of the two families: GuitarSet
  (players 00 to 04), Guitar-TECHS, SYN-SE1 and Semantic FM Synth (all CC BY 4.0, credits in
  `app/sound-models.LICENSE`). `families.py played` makes short tunes from their single notes,
  and plays the direct sound of an electric guitar through a simple amplifier.

**What the recorded guitars and synthesizers changed.** The mean of 2 trainings without them and
3 with them, which differ only in the random numbers:

| | without | with |
|---|---|---|
| Synthesizer, the presets of SYN-SE1 and FM sounds that were not in the training: found alone | 9% | 44% |
| The same over music: found, false | 13%, 7% | 32%, 8% |
| Synthesizer, other recordings: found alone, in mixes, in songs | 27%, 17%, 15% | 36%, 25%, 31% |
| Guitar, a player and a set that were not in the training (GuitarSet 05, EGSet12): found alone, over music | 94%, 48% | 98%, 55% |
| Guitar, loud cells in mixes: right | 30% | 46% |
| Voice in mixes | 43% | 51% |
| Bass where there is none, in songs | 5% | 13% |

The other families changed less than two trainings of the same kind differ from each other
(brass, for one: 34% and 23%). A comparison of single trainings says nothing about them.

Recordings of brass, woodwind, strings and organ (TinySOL, ChoraleBricks) were tried in the same
way, in 3 trainings. Brass was found in 24% of the mixes, not 33%, and nothing else was clearly
better, so the network in the app is without them.

**Test of the version before.** The figures from here on are of the network without the recorded
guitars and synthesizers. On real recordings that were not used for training. Half of them ("dev") were used to
choose the levels that count as 0.5. The table is of the other half, with the new families
joined back into the 7 of the version before. "Right" is how often it is right when it says a
family, if all families were equally common.

| | One instrument: found | right | In mixes: found | false |
|---|---|---|---|---|
| Drums | 64% → 58% | 89% → 84% | 56% → 67% | 2% → 5% |
| Voice | 58% → 76% | 100% → 97% | 18% → 43% | 0% → 3% |
| Strings | 50% → 83% | 90% → 85% | 23% → 64% | 3% → 9% |
| Guitar, bass | 46% → 78% | 63% → 85% | 23% → 42% | 5% → 6% |
| Piano, organ, bells | 75% → 69% | 71% → 70% | 40% → 53% | 11% → 11% |
| Brass, woodwind | 33% → 48% | 46% → 47% | 27% → 43% | 2% → 9% |
| Synthesizer | 44% → 25% | 24% → 82% | 35% → 15% | 32% → 5% |

- **Cells with the right one of the 7 families:** in random mixes of 2 to 4 recordings 38% →
  49%, in the parts of real songs played together 50% → 50%. With all 11 families it is 46% and
  47%.
- **Singing over music:** with the 4 singers who were not in the training, a voice is found in
  95% of windows, before in 54%. In the same music without them it is found in 1%, before in 0%.
- **In the Garden,** on 20 s each of 79 recordings (`../salience/who_check.mjs`): people
  reading are taken for music in 0% of the time, as before. In reading over music, people are
  there all the time. With the same `listen.js`, singing is found in 61% of the time in 7 songs,
  before in 58%. In 30 other pieces of music it is found in 15% of the time, before in 7%. At
  least two of those 30 probably have singing: both versions find it there all the time.
  With the `listen.js` made for the new file it is 62% in the songs and 11% in the others.
- **The pairs that were one family before are told apart.** In a cell that is one of the two, the
  larger share is the right one in 79% for piano and organ, 81% for piano and bells, 91% for
  organ and bells, 82% for brass and woodwind, and 88% for guitar and bass. Guessing is 50%.
- **Weak:** guitar against synthesizer (71% in the same test, but 50% on the other half of
  the recordings, which is guessing), guitar against piano (66%), and brass, which is found in
  34% of recordings of it. There were only 3 to 8 test recordings each of voice, strings, organ,
  bells, brass and woodwind.

**Everyday sounds,** found in recordings of them, and false in about 610 to 650 others: thunder
5 of 6 (1 false), engine 7 of 9 (2), water 12 of 20 (9), cats 4 of 4 (3), dogs 9 of 13 (7),
clicks 8 of 15 (10), tools 4 of 8 (3), alarm 7 of 14 (10), crowd 13 of 23 (4), rain 3 of 11 (3).
Applause, train, aircraft, laughter and crying had 0 to 3 recordings to test with. None of
these five was found where it was not. The levels were chosen on the same recordings. Wind,
fire and footsteps did not work and are not in the file.

**Section values.** They come from layer 12. A change to another part of the same song is told
from no change with an area under the curve of 0.90, a part that comes back from another part
with 0.89, and a cut to another recording with 0.99. Plain levels of 32 bands, treated in the
same way, have 0.84, 0.85 and 0.98, so the network helps only a little. The songs in this test
were put together from the parts of 5 real songs.

It takes about as long as the version before: 60 ms for a window of 3 s on one thread in tract,
against 57 ms.

## The prototype

`prototype.py` draws notes and beats in the style of the Line drawing box and writes an MP4
with sound. The top of the file says what each part follows. Its beats are found with the
whole clip, not live.

## Files

Python: `~/.cache/oversample-research/small-models/venv/bin/python`. That folder also has the
models, the authors' code (beat_this b95c8ab, EfficientAT a425fdc) and the made sounds, none of
which is in git. The venv takes PyTorch from `batchi-noisier2noise/venv`.

| Command | What it does |
|---|---|
| `make_music.py`, `make_music.py instruments`, `make_speech.py` | make the test sounds (FluidSynth with FluidR3, espeak-ng) |
| `check.py` | a quick look at each model's answers |
| `notes.py score > notes.txt`, `notes.py draw` | Basic Pitch and the Chromagram |
| `speech.py run`, `probe > speech.txt`, `real > speech-real.txt`, `places > speech-places.txt`, `draw` | layers of the speech models |
| `beats.py others`, `beats.py score` (`beats.txt`), `beats.py aubio > beats-aubio.txt` | beats |
| `node beat_leads.cjs > beat-leads.txt` | aubio in pieces, as the app runs it |
| `beat_app.py export`, `beat_app.py score > beat-app.txt` | Beat This! as the app downloads and runs it |
| `instruments.py run`, `score > instruments.txt` | mn04 and BirdNET |
| `animals_page.py OUT.html` | a page with animal clips beside the instrument each was matched to |
| `cut.py SECONDS` | the cut-down Whisper |
| `families.py fonts`, `made`, `vocal`, `sets`, `train`, `test`, `tags`, `section`, `export` | the voices and instruments at each frequency, everyday sounds and section values |
| `export.py`, then `engine/` | the models in tract |
| `prototype.py OUT.mp4 FILE@START@SECONDS` | the drawing |

`notes.py` and `speech.py` use the app's own code: first run `cargo build --release -p
oversample-core --example chroma_dump --example voice_measure`.
