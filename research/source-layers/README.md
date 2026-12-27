# Source layers, fast network

The app calls source layers "Echo separation". Their layers are named Tones, Clicks and Echo there (lines, transients and echo in this file and in the code).

`source-layers-fast.onnx` draws Source layers while a recording plays (Quality: Fast). The app
runs it in `birdnet-worker/src/source_layers.rs`. `source-layers-fast.test` has a synthetic sound
and the answers to it, for the Rust test there.

Both files are made in `batchi-extras/synth-scenes` with `fast/export.py <name> <this folder>`.
The network's shape and its input are in `fast/net.py` and `fast/feats.py` there. A change of the
shape, the window or the columns needs the same change in the constants of
`birdnet-worker/src/source_layers.rs`.

## How it was chosen

Nineteen small networks were trained on the same scenes and compared by their scores, by their
pictures of real recordings, and by their speed on a phone. The one here:

- reads one 512-sample FFT for every second column of the picture: 1,500 a second for a recording
  at 384 kHz. Networks with 3 or 7 kinds of FFT for each column scored about a point better.
- has separable convolutions, and a first layer that joins 2 rows and 4 columns.
- needs 1.5 million multiplications for each column. The large network needs 155 million.

On 2026-12-28 it was trained for 80,000 more steps (`noise_q1` in `batchi-extras/synth-scenes`,
`fast/night.sh`), on scenes whose background noise has an uneven spectrum, like real recordings, and
on some scenes that went through MP3, Ogg or AAC. It draws far fewer false lines in background noise
than the large network and than its own first version, and 64k MP3s no longer fill with false lines.

What it does worse than the large network: long echo tails end early, and it shows less of the echo
in noise. Loud noise at the bottom of a recording is still sometimes drawn as lines.

## Training data

It was trained on synthetic scenes only: computer-made tones, sweeps, clicks and noise, played
through simulated rooms and through measured impulse responses of real places. Half of what it
learned from was the true picture of each scene, and half was what the large network (Quality:
Best, https://huggingface.co/pengowray/oversample-source-layers) draws for it. The measured
impulse responses come from these sets:

| Set | Licence | Credit |
|---|---|---|
| OpenAIR, 13 spaces | CC BY 4.0 | OpenAIR, the Open Acoustic Impulse Response Library, University of York, www.openairlib.net, and the people named in each space's Read Me. Spaces: Koli National Park (summer and winter), Abies Grandis Forest in Wheldrake Wood, Troller's Gill, Creswell Crags, Gill Heads Mine, Innocent Railway Tunnel, Alcuin College courtyard, Hoffmann Lime Kiln, Falkland Palace Bottle Dungeon, Maes Howe, Newgrange, Tyndall Bruce Monument. |
| BUT Speech@FIT Reverb Database (RIR-only release 19_06) | CC BY 4.0 | Brno University of Technology. I. Szöke et al., IEEE Journal of Selected Topics in Signal Processing, 2019, doi:10.1109/JSTSP.2019.2917582. https://speech.fit.vut.cz/software/but-speech-fit-reverb-database |
| Aachen Impulse Response database (AIR) 1.4 | MIT | Copyright (c) 2011 RWTH Aachen University, Institute of Communication Systems and Data Processing. M. Jeub, M. Schäfer, P. Vary, "A Binaural Room Impulse Response Database for the Evaluation of Dereverberation Algorithms", Proc. International Conference on Digital Signal Processing (DSP), 2009. Its licence text is in `LICENSE-AACHEN-AIR.txt`. |
| Canyon Soundings by Cthonophonic | CC0 | Nathan Snider |
| Butternut Lodge, Sugar Hill, New Hampshire (Freesound pack 35821) | CC0 | kenmix |
| 20 impulse responses from Freesound | CC0 | Their Freesound uploaders |

The impulse responses themselves are not part of the file.

## Licence

MIT or Apache License 2.0, at your option, like the large network.
