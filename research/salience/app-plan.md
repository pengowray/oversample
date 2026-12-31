# Plan: Echoes in Oversample

Echoes becomes a box in "Picture in picture", with a button that makes it fill the window or
the screen. The user agreed to steps 1 to 5 on 2026-12-27, and to the name "Garden". Those and
steps 6 and 7 are done (`src/components/pip/garden.rs`, `js/garden/`), but for a measurement on the
Pixel 6a.

## What was in the way

- Echoes reads a whole prepared recording before it draws. The app has the sound around the
  play position only, and in live sound nothing after it.
- The app doesn't know the sources as Echoes needs them: which species, voice, instrument or
  engine sounds now, and at which frequencies. The Line drawing's model run leaves out names,
  and the kind (bird, insect, frog) is dropped when the app reads the list of labels.
- The exact times of starts, which nearly everything on screen follows, come from
  `events.py`. The app has nothing like it.
- No box can be made larger than the main view today. On phones the boxes are a strip 132 px
  high. On Android a web page can't go fullscreen, only fill the app's window.

## Steps

1. **Echoes on its own.** Take it out of the page: no loom or hall, a window of about 20 s of
   sound that moves along, everything freed when the box closes, a limit on frames per
   second, and a "light" quality (no mirror, small shadows). Done when the page draws the
   same pictures from a moving window as from the whole recording.
2. **Starts and notes in the app.** `events.py` and the semitone levels in Rust, in
   `oversample-core`, with tests against the Python results for the 15 recordings.
3. **Sources in the app.** The Line drawing's worker also gives names, kinds and the
   frequencies of each, for every third of a second. Until a name is sure, the kind comes
   from the 10 kinds of recording the app already has.
4. **The box.** For recordings, on desktop browsers and the desktop app. three.js (165 KB
   compressed) and the models (see below) load when the box is first opened. With settings,
   scenes and tests like the other boxes.
5. **Expand and fullscreen.** A button in the title bar makes the box fill the window, and a
   second one the screen where that is possible. Escape or the same button brings the box
   back to its place. Play, pause and the time stay within reach. The button could later
   serve all boxes.
6. **Live sound.** Starts and pitch are drawn as soon as they are measured: the picture is
   0.09 s behind the sound that has come in, and a start is drawn 0.12 s after it, or 0.16 s
   at most in 19 of 20 cases (a browser gives the sound in blocks of 0.08 s). Names and kinds
   come from BirdNET's newest window, which ends about 1 s before the newest sound, and the
   first after 3 s of sound.
7. **Phones and MP4 export.** Measure on the Pixel 6a first. Phones may get the light quality,
   and only the expanded form.

Steps 1 to 5 gave a first version.

## Models

`js/garden/parts.glb` (3.56 MB) has the models and is in git. Four of its parts come from the
user's `orca-gen` models.
