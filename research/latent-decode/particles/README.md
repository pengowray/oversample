# Particles and voice measures for the Line drawing box

The particles are in the app: see "Particles" in `../README.md`.

`record.cjs DIST OUT FILE...` opens recordings in a build of the app and keeps
every call that the Line drawing box gets. `render.cjs` draws pictures and
videos from that, with this checkout's `js/line-*.js`. The recordings' data is
in `~/.cache/oversample-research/line-particles`.

Cost of a picture of 460 x 400 px with software graphics, on a computer with a
load of about 40: Rings + Traces 27 to 47 ms without particles and 40 to 63 ms
with them, Strokes 5 to 9 ms and 7 to 16 ms. The script takes about 3 ms of
that, the rest is painting.

## Voice measures without a subject

The Voice tab's measures depend on "Voice of" (a man, a small mammal and so
on), which the box has no way to know. `subject.py` measures 9 s of 45
recordings (people, mammals, birds, frogs, insects, places, music) with the
tab's code under its 7 subjects, and `compare.py` compares them for each 1/3 s
(rank correlation between two subjects, median of all pairs):

| Measure | Between subjects |
|---|---|
| level | 0.96 |
| brightness | 0.80 |
| clean or noisy (HNR) | 0.67 |
| tilt | 0.61 |
| pitch | 0.33 |
| first formant | 0.30 |

All but the level need a pitch, which 15% to 23% of the moments have. Measured
from the 32 ms spectrum that the drawing has, for every moment and without a
subject, brightness agrees with the Voice tab's at 0.61 to 0.93, and clean or
noisy at 0.41 to 0.60. The particles use clean or noisy (`cleanAt` in
`js/line-sound.js`; up to v0.5.604 `roundness`, which these figures are of) and
the beat in the loudness (`beat`).

`new.py`: how much of a measure can be told from what the drawing showed
before the particles (held out by recording, 7,252 moments). Least: regular
harmonics 21%, beats of 2 to 8 a second 48%, pitch wobble 53%. Most: brightness
93%.
