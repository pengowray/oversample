# Settings inventory for scenes

Status: research for `docs/scenes-format-draft.md` section 14, item 1, written 2026-12-08
against v0.5.504. The rows and their scene keys were brought up to date for v0.5.572 on
2026-12-23. No code reads this file. Line numbers are of v0.5.504 and will drift; a row added
later has no line numbers.

Abbreviations in the tables: "memory (app-wide)" is a signal that one value serves every file
and is lost on reload; "memory (per file)" is held per loaded file and lost on reload; link
kinds are the `Relationship`s of `src/scope.rs:41`: Multitrack (channels of one recording),
Sequential (takes in a sequence) and DenoisedPair (a recording and its denoised copy).
"LS" is localStorage. A key written `hear.x: auto` takes either `auto` or a value. A choice named
"Off" in the app is written `none` in a scene (draft rule 10).

## 1. Summary

Rows in section 2: View 71, Overlays 20, Hear: mode and values 19, band and filters 12, gain 7,
noise 8, channels 2, Play range and transport 7, Export 16, Per-file corrections 6; 168 in all, 3
of them not settings. Kept today: 32 rows in localStorage, 8 in `.batm` or `.batproj`, 20 in memory
per file, 104 in memory app-wide, 1 not kept. The mode, HFR, gain and PASS are lost on reload.
Findings:
- The mode and HFR are one choice held in two fields, and setting one sets the other (4.1).
- Nine kinds of Auto value are recomputed from the HFR band, rate or file; PASS Auto rewrites the band-pass (4.2).
- Per-file and app-wide settings are mixed; a scene's values become the file's own on a file switch (4.4).
- A file starts with PASS Off (`src/state.rs:60`), on purpose: Auto is offered only while HFR is on. The app's own start value, Auto (`src/state.rs:3430`), applies only before a file is open.
- Gain is held in `gain.db` and `gain.db_stash`, which `toggle_hfr` swaps (4.5).
- Two of the draft's keys need something the app cannot do yet (5.3).
- A time-expansion correction converts a HET carrier set by hand only when the user makes or removes the correction; opening a file with a saved correction leaves the carrier as it is (4.6).
- Two export settings copy view settings for the MP4 (4.12).
- The annotation "Play with" setting writes no state: the nearest model for a scene (5.2).
- The Effects that derive PASS and the Auto values run only while a file is open (4.11).

## 2. Settings

### 2.1 View

#### Main view, frequency range, time position and zoom

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| View bar buttons "Spec" (or "Abstract", "Flow", "Chroma", "Reson"), "Wave", "Dots"; View menu tabs "Spectrogram", "Abstract", "Flow", "Chromagram", "Resonators" (`src/components/view_button.rs:188`, `:222`) | `viewmode.main_view` `src/state.rs:3118` | `MainView` `src/state.rs:971`: Spectrogram, Waveform, Dot plot, Abstract, Flow, Chromagram, Resonators | Spectrogram | memory (app-wide) | `show.view`: `spectrogram`, `waveform`, `dots`, `abstract`, `flow`, `chromagram`, `resonators` | A .zc file forces Dots (`src/components/app.rs:421`). Only Spectrogram, Waveform and Dots suit a .zc file (`src/state.rs:1017`). |
| none | `viewmode.last_spectrogram_kind` `src/state.rs:3121` | `MainView` | Spectrogram | memory (app-wide) | not in a scene | Set by an Effect from `main_view` (`src/components/view_button.rs:110`). |
| "Freq Range" in the View menu: Full, 0 – 8 kHz, 0 – 20 kHz, 0 – 50 kHz, 0 – 100 kHz, 0 – 192 kHz, Custom (`src/components/view_button.rs:623`); also Shift+wheel, gutter wheel and drag, pinch | `view.min_display_freq`, `view.max_display_freq` `src/state.rs:2587`, `:2588`; per file in `LoadedFile.min_display_freq` `src/state.rs:284` | `Option<f64>` Hz each; `None` is 0 Hz and Nyquist. Gestures keep the span from 500 Hz to Nyquist (`src/components/spectrogram_events.rs:1940`) | `None`, `None` (whole range) | memory (per file); shared Multitrack, DenoisedPair (`src/scope.rs:125`) | `show.freq_hz`: `[low, high]` or `full` | Hz: converted by a time-expansion correction (`src/te_correction.rs:667`). An Effect copies it into the file and its linked files on every change (`src/components/app.rs:621`). While XForm shows pitch-shifted audio the range is replaced and not saved (`src/components/app.rs:598`). |
| none ("Range" button exists but is not mounted) | `viewmode.always_show_view_range` `src/state.rs:3132` | bool | false | memory (app-wide) | not in a scene | No effect: only `FreqRangeButton` reads it, and nothing mounts that component. |
| none (Ctrl+wheel, pinch, Back in the overflow menu) | `view.zoom_level` `src/state.rs:2585` | f64, screen pixels per spectrogram column; 0.02 to 2000 (`src/viewport.rs:10`, `:11`); 0.02 to 100 in Chromagram and Dots | 1.0 | memory (app-wide) | `show.time_secs`: `[start, end]` (with `scroll_offset`) | Screen units: depends on the FFT hop and the canvas width (section 4.6). `ViewPos` stores it per file but the file-switch Effect restores only the scroll (`src/components/app.rs:1021`). |
| none (drag, wheel, overview click, keys) | `view.scroll_offset` `src/state.rs:2586` | f64, seconds at the view's left edge; can be negative with "from here" (`src/state.rs:797`) | 0 | memory (per file, `PerFileScope.view` `src/state.rs:165`); shared Multitrack, DenoisedPair | `show.time_secs` | Seconds: converted by a time-expansion correction (`src/te_correction.rs:674`). An Effect clamps it against zoom and duration (`src/components/app.rs:502`). |
| "Follow cursor" (Settings > Playback, `src/components/settings_modal.rs:220`) | `view.follow_cursor` `src/state.rs:2589` | bool | true | memory (app-wide) | `show.follow_playhead` | Ticking it also clears `view.follow_suspended` and `view.follow_visible_since`. |
| "Playhead position": Left, Centre, Right (`src/components/playhead_position.rs:15`, shown in Settings and in the Play menu) | `view.playhead_position` `src/state.rs:2590` | `PlayheadPosition` `src/state.rs:806`; at 10, 50 or 90 % of the view's width (`src/viewport.rs:4`) | Left | LS `oversample_playhead_position` | `show.playhead`: `left`, `centre`, `right` | Already in the draft. |
| Tool button, options "Hand (pan)", "Selection" (`src/components/view_bar.rs:28`) | `interaction.canvas_tool` `src/state.rs:3083` | `CanvasTool`: Hand, Selection | Hand | memory (app-wide) | not in a scene | What a drag does, not what is shown. |
| "Show clock time" (Settings > Display, `src/components/settings_modal.rs:163`) | `timeline.show_clock_time` `src/state.rs:2435` | bool | false | memory (app-wide) | `show.clock_time` | Disabled when the file has no start time. |

#### The spectrogram picture: colours, levels, FFT

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Color scheme" (Settings > Display, `src/components/settings_modal.rs:109`) | `spect.colormap_preference` `src/state.rs:2840` | `Colormap`: Viridis, Inferno, Magma, Plasma, Cividis, Turbo, Greyscale | Viridis | memory (app-wide) | `show.colors` | Used while HFR is off. Also the colours of an MP4 export. |
| "HFR color scheme" (`src/components/settings_modal.rs:124`) | `spect.hfr_colormap_preference` `src/state.rs:2842` | same 7 | Inferno | memory (app-wide) | `show.colors_hfr` | Used while HFR is on, so which colour map is seen depends on `hear.hfr` (section 4.1). |
| "Gain" under "Intensity" (View menu, `src/components/view_button.rs:682`) | `spect.gain_db` `src/state.rs:2822` | f32 dB, −40 to 40, step 1 | 0 | memory (app-wide) | `show.gain_db` | Also sets `display.auto_gain` false. Forced to 0 while XForm is on with its Gain row Off (`src/components/app.rs:716`). |
| "Range" (`src/components/view_button.rs:701`) | `spect.range_db` `src/state.rs:2818` | f32 dB, 20 to the file's limit (120 for 16-bit, 170 for 24-bit and float), step 5 (`src/state.rs:3982`) | 120 | memory (app-wide) | `show.range_db: auto` | Also sets `floor_db` to −range and turns Auto off. The limit depends on the open file's bit depth (`src/state.rs:4030`). |
| none | `spect.floor_db` `src/state.rs:2816` | f32 dB | −120 | memory (app-wide) | not in a scene | Always −`range_db` (set by the Range slider). |
| "Auto" beside Range (`src/components/view_button.rs:721`) | `spect.auto_range` `src/state.rs:2845` | bool | true | memory (app-wide) | `show.range_db: auto` | Auto computes the range from each file's measured noise floor (`src/state.rs:4030`). |
| "Contrast" (`src/components/view_button.rs:745`) | `spect.gamma` `src/state.rs:2820` | f32, 0.2 to 3.0, step 0.05 | 1.0 | memory (app-wide) | `show.contrast` | |
| "FFT Size": Dual FFT, Adaptive XS, S, M, L, 32 to 8192 (`src/components/view_button.rs:568`) | `spect.fft_mode` `src/state.rs:2826` | `FftMode` `src/state.rs:1044`; sizes `src/state.rs:1081` | Dual FFT | LS `oversample_fft_mode` | `show.fft`: `dual`, `adaptive_xs` to `adaptive_l`, or a size | Spectrogram and Flow views only. |
| "Smear": Plain, Rose, Smooth (`src/components/view_button.rs`, under "FFT Size" while it is Dual FFT) | `spect.smear` `src/state.rs` | `SmearShown` `src/state.rs` | Smooth | LS `oversample_smear` | `show.smear`: `plain`, `rose`, `smooth` | Files only. Rose changes colours only (flat view and flat video). Smooth changes the levels drawn. |
| "Freq flags": Solid, Resistor bands, Off (`src/components/settings_modal.rs:181`) | `viewmode.shield_style` `src/state.rs:3133` | `ShieldStyle` `src/state.rs:1577` | Solid | LS `oversample_shield_style` | `show.freq_flags` | |
| "Debug tiles" (Debug Log tab, `src/components/debug_panel.rs:77`) | `spect.debug_tiles` `src/state.rs:2824` | bool | false | memory (app-wide) | not in a scene | Developer aid. |

#### 3D, overview strip, Wave view

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "3D" switch (`src/components/view_3d_button.rs:68`) | `spect.view_3d` `src/state.rs:2832` | bool | false | LS `oversample_view_3d` | `show.three_d.enabled` | Shown only in Spectrogram and Resonators with one row (`src/view_3d.rs:139`). Set false, with an LS write, when WebGL 2 fails (`src/view_3d.rs:481`). |
| "Tilt" (`src/components/view_3d_button.rs:89`) | `spect.tilt_3d` `src/state.rs:2835` | f64 degrees, 20 to 70, step 1 (`src/view_3d.rs:24`, `:26`) | 45 | LS `oversample_tilt_3d` | `show.three_d.tilt_deg` | |
| "Height" (`src/components/view_3d_button.rs:98`) | `spect.height_3d` `src/state.rs:2838` | f64 percent of the picture's height, 5 to 80, step 1 (`src/view_3d.rs:28`, `:29`) | 30 | LS `oversample_height_3d` | `show.three_d.height_pct` | |
| "See-through" (`src/components/view_3d_button.rs`) | `spect.see_through_3d` `src/state.rs` | f64 percent of the kHz range in view, 0 to 100, step 1 | 0 (off) | LS `oversample_see_through_3d` | `show.three_d.see_through_pct` | Shown as the see-through range in kHz. |
| "Front opacity" (`src/components/view_3d_button.rs`) | `spect.front_opacity_3d` `src/state.rs` | f64 percent, 0 to 90, step 1 | 10 | LS `oversample_front_opacity_3d` | `show.three_d.front_opacity_pct` | Off (dimmed) while See-through is Off. |
| button in the overview strip, named for the view it switches to: "Spectrogram" or "Waveform" (`src/components/overview.rs:1010`) | `viewmode.overview_view` `src/state.rs:3108` | `OverviewView`: Spectrogram, Waveform | Waveform | memory (app-wide) | `show.overview`: `spectrogram`, `waveform`, `none` | `none` hides the strip. The app has no state for that yet. |
| "Waveform Mode": Simple, Band wave, Triple, Stacked bands (`src/components/view_button.rs:243`) | `viewmode.waveform_view` `src/state.rs:3099` | `WaveformView` `src/state.rs:857` | Band wave (`src/state.rs:3861`; the enum's default is Simple) | LS `oversample_wave_mode` | `show.wave.mode`: `simple`, `band`, `triple`, `stacked` | Band wave and Triple draw the HFR band, so they depend on `hear.hfr_band_hz`. |
| "Overlay left and right channels" (`src/components/view_button.rs:263`) | `viewmode.wave_overlay_lr` `src/state.rs:3103` | bool | false | LS `oversample_wave_overlay_lr` | `show.wave.overlay_lr` | 2-channel files in Simple mode only. |
| "Same gain for all bands" (`src/components/view_button.rs:284`) | `viewmode.wave_lanes_shared` `src/state.rs:3107` | bool | false | LS `oversample_wave_lanes_shared` | `show.wave.same_gain` | Stacked bands only. |
| "Waveform below" (View menu of Spectrogram, Flow and Resonators, `src/components/wave_below.rs`) | `viewmode.wave_below` `src/state.rs` | bool | false | LS `oversample_wave_below` | `show.wave.below.enabled` | Shows the Wave view's waveform under the spectrogram, with the same Waveform Mode and Waveform Gain. |
| divider over that waveform (`src/components/wave_below.rs`) | `viewmode.wave_below_pct` `src/state.rs` | f64 percent of the view's height, 10 to 75 | 30 | LS `oversample_wave_below_pct` | `show.wave.below.height_pct` | Double-click sets the default. |
| "Pulse close-up" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_pulse` `src/state.rs` | bool | false | LS `oversample_pip_pulse` | `show.picture_in_picture.pulse_close_up` | The latest pulse, or the one at the pointer, enlarged, with the Bat book's typical call beside it. |
| "Power spectrum" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_spectrum` `src/state.rs` | bool | false | LS `oversample_pip_spectrum` | `show.picture_in_picture.power_spectrum` | Level at each frequency for 50 ms of sound, and the peaks of the last 2 s. |
| "Formants" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_formants` `src/state.rs` | bool | false | LS `oversample_pip_formants` | `show.picture_in_picture.formants` | F1 against F2 of the voice at the play position. Uses the Voice tab's settings. |
| "Latent space" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_map` `src/state.rs` | bool | false | LS `oversample_pip_map` | `show.picture_in_picture.latent_space` | Where BirdNET places the last 3 s of sound. BirdNET runs while it is on. |
| "Line drawing" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_drawing` `src/state.rs` | bool | false | LS `oversample_pip_drawing` | `show.picture_in_picture.line_drawing` | Lines that change with the kind of sound. BirdNET+ V3.0 runs while it is on. |
| "Garden" box (Layers menu, `src/components/layers_menu.rs`) | `viewmode.pip_garden` `src/state.rs` | bool | false | LS `oversample_pip_garden` | `show.picture_in_picture.garden` | The sound as plants in water. BirdNET+ V3.0 runs while it is on. Not on phones. |
| "Rings + Traces", "Rings", "Traces", "Strokes", "Scope" in the Line drawing box (`src/components/pip/drawing.rs`) | `viewmode.pip_drawing_style` `src/state.rs` | `LineStyle` `src/pip/mod.rs` | RingsTraces | LS `oversample_pip_drawing_style` | `show.picture_in_picture.line_drawing_style`: `rings_and_traces`, `rings`, `traces`, `strokes`, `scope` | |
| "Show" in the Line drawing box (`src/components/pip/drawing/parts.rs`) | `viewmode.pip_drawing_off` `src/state.rs` | `LinePartsOff` `src/pip/mod.rs`: the parts that are off | none | LS `oversample_pip_drawing_off` | `show.picture_in_picture.line_drawing_hidden`: a list of `rising`, `falling`, `level`, `clicks`, `older_lines`, `shapes`, `textures`, `note_lines`, `particles`, `rain_dots`, `call_gaps`, `slow_beats`; and `show.picture_in_picture.line_drawing_added`: a list of the newer parts that are on, `tone_or_noise`, `frequency_colours` | |
| "Overlay" in the Pulse close-up box (`src/components/pip/pulse.rs`) | `viewmode.pip_call_on_pulse` `src/state.rs` | bool | false | LS `oversample_pip_call_on_pulse` | `show.picture_in_picture.typical_call`: `beside`, `on_top` | Draws the Bat book's typical call on top of the pulse. Off: beside it. Shown only while the Bat book has a call for the species. |
| "Gain" under "Waveform Gain" (`src/components/view_button.rs:794`) | `gain.wave_view_db` `src/state.rs:2651` | f64 dB, −12 to 60, step 1 | 0 | memory (app-wide) | `show.wave.gain_db: auto` | Also sets `wave_view_auto` false. |
| "Auto" beside it (`src/components/view_button.rs:813`) | `gain.wave_view_auto` `src/state.rs:2652` | bool | false | memory (app-wide) | `show.wave.gain_db: auto` | Turning it off copies the computed auto gain into `wave_view_db`. While on, the value depends on `gain.peak_source`. |

#### Flow, Chromagram and Resonators view options

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Show": Rising lines, Falling lines, Level lines, Clicks, Textures (`src/components/abstract_view.rs`) | `viewmode.abstract_off` `src/state.rs` | `LinePartsOff` `src/pip/mod.rs`: the parts that are off | none | LS `oversample_abstract_off` | `show.abstract.hidden`: a list of `rising`, `falling`, `level`, `clicks`, `textures` | Abstract view only. |
| "BirdNET+ hears up to": Auto, 15 kHz, 150 kHz (`src/components/abstract_view.rs`) | `viewmode.abstract_hears` `src/state.rs` | `Hears` `src/abstract_view.rs` | Auto | LS `oversample_abstract_hears` | `show.abstract.top_khz`: `auto`, `15`, `150` | Abstract view only. For 150 kHz BirdNET+ V3.0 gets the sound 10 times slower. Auto is 150 kHz when more than half of the frequencies in view are above 15 kHz. |
| "Algorithm": Optical, Phase Coherence, Centroid, Gradient, Phase (`src/components/view_button.rs:845`) | `spect.display` `src/state.rs:2814` | `SpectrogramDisplay` `src/state.rs:620` | Optical | memory (app-wide) | `show.flow.algorithm` | Flow view only. |
| "Intensity gate" (`src/components/view_button.rs:914`) | `flow.intensity_gate` `src/state.rs:1909` | f32 0 to 1, slider 0 to 100 % step 1 | 0.5 | memory (app-wide) | `show.flow.intensity_gate` | Double-click sets 0, not the default. |
| "Flow gate" (`src/components/view_button.rs:932`) | `flow.gate` `src/state.rs:1910` | f32 0 to 1, slider 0 to 100 % | 0.75 | memory (app-wide) | `show.flow.gate` | Double-click sets 0. |
| "Color gain" (`src/components/view_button.rs:950`) | `flow.shift_gain` `src/state.rs:1912` | f32 0.5 to 10, step 0.5 | 3.0 | memory (app-wide) | `show.flow.color_gain` | |
| "Contrast" (`src/components/view_button.rs:968`) | `flow.color_gamma` `src/state.rs:1913` | f32 0.2 to 3.0, step 0.05 | 1.0 | memory (app-wide) | `show.flow.contrast` | |
| "Color Scheme": Red-Blue, Cool-Warm, Teal-Orange, Purple-Green, Spectral (`src/components/view_button.rs:876`) | `flow.color_scheme` `src/state.rs:1914` | `FlowColorScheme` | Red-Blue | memory (app-wide) | `show.flow.colors` | Optical, Centroid and Gradient only. |
| none | `flow.enabled`, `flow.opacity` `src/state.rs:1908`, `:1911` | bool, f32 | false, 0.75 | memory (app-wide) | not in a scene | No control sets them. |
| "Layout": Piano roll, 12 notes (`src/components/view_button.rs`) | `chroma.layout` `src/state.rs` | `ChromaLayout` | Piano roll | memory (app-wide) | `show.chroma.layout` | A scene without the key has 12 notes, because older scenes had only that. |
| "Colormap" (View menu, `src/components/view_button.rs`) and "Chromagram colors" (Settings, `src/components/settings_modal.rs`) | `chroma.colormap` `src/state.rs` | `ChromaColormap`: Pitch Class, Octave, Warm | Pitch Class | memory (app-wide) | `show.chroma.colors` | |
| "Freq Range": Auto, Full, Audible (20 Hz–20 kHz), Musical (C0–B8), Ultrasound (over 17 kHz) (`src/components/view_button.rs`) | `chroma.range` `src/state.rs` | `ChromaRange` | Auto | memory (app-wide) | `show.chroma.range` | Octave presets, separate from `show.freq_hz`. Auto is the octaves with notes in the recording (`src/canvas/note_fit.rs`), and the menu names them. |
| "Tuning": Match recording, A4 = 440 Hz (`src/components/view_button.rs`) | `chroma.tuning` `src/state.rs` | `ChromaTuning` | Match recording | memory (app-wide) | `show.chroma.tuning` | A scene without the key has A4 = 440 Hz, because older scenes had only that. |
| "Gain" (`src/components/view_button.rs:1038`) | `chroma.gain` `src/state.rs:1923` | f32 dB, −20 to 60, step 1 | 0 | memory (app-wide) | `show.chroma.gain_db` | |
| "Contrast" (`src/components/view_button.rs:1059`) | `chroma.gamma` `src/state.rs:1925` | f32 0.2 to 3.0, step 0.05 | 1.0 | memory (app-wide) | `show.chroma.contrast` | |
| "Lift quiet parts" (`src/components/view_button.rs`) | `chroma.adapt` `src/state.rs:1932` | f32 0 to 1, slider 0 to 100 % | 0.5 | memory (app-wide) | `show.chroma.adapt` | |
| "Overtones" (`src/components/view_button.rs`) | `chroma.overtones_db` `src/state.rs` | f32 dB, −20 to 0, step 1 | −12 | memory (app-wide) | `show.chroma.overtones_db` | How much darker a note is that can be an overtone of a louder one. |
| "Floor" (`src/components/view_button.rs:1101`) | `chroma.floor_db` `src/state.rs:1935` | f32 dB, −80 to −10, step 1 | −35 | memory (app-wide) | `show.chroma.floor_db` | |
| Slider titled "Bandwidth: N Hz" (`src/components/view_button.rs:336`) | `resonator.bandwidth_hz` `src/state.rs:1945` | f32 Hz, 5 to 100, log slider (`src/state.rs:1148`, `:1150`) | 20 | memory (app-wide) | `show.resonators.bandwidth_hz: auto` | Used only while Auto is off. |
| "Auto" (`src/components/view_button.rs:362`) | `resonator.bandwidth_auto` `src/state.rs:1948` | bool | true | memory (app-wide) | `show.resonators.bandwidth_hz: auto` | Auto is the sample rate ÷ 2500, up to 1000 Hz, beyond the slider's 100 Hz (`src/state.rs:3989`). |
| "Bins": Adaptive 100 %, 50 %, 25 %, 33 to 513 (`src/components/view_button.rs:402`) | `resonator.fft_mode` `src/state.rs:1958` | `ResonatorFftMode` `src/state.rs:1218` | Single(512), shown as "257" | memory (app-wide) | `show.resonators.bins` | |
| "Layout": Linear, Log (`src/components/view_button.rs:436`) | `resonator.layout` `src/state.rs:1965` | `ResonatorLayout` | Linear | memory (app-wide) | `show.resonators.layout` | |
| "Alpha": Const bandwidth, Const Q (`src/components/view_button.rs:461`) | `resonator.alpha_mode` `src/state.rs:1951` | `ResonatorAlphaMode` | Const bandwidth | memory (app-wide) | `show.resonators.alpha` | |
| Slider titled "Q: N" (`src/components/view_button.rs:488`) | `resonator.q` `src/state.rs:1953` | f32, 10 to 1000, step 5 | 200 | memory (app-wide) | `show.resonators.q` | Const Q only. |
| "Combine with FFT": Off, Clean, Adaptive (`src/components/view_button.rs:511`) | `resonator.hybrid_mode` `src/state.rs:1956` | `ResonatorHybridMode` | Clean | memory (app-wide) | `show.resonators.hybrid` | |
| "Viewport zoom" (`src/components/view_button.rs:536`) | `resonator.viewport_bins` `src/state.rs:1967` | bool | true | memory (app-wide) | `show.resonators.viewport_bins` | |
| "Auto quality (fps, live)" (`src/components/view_button.rs:549`) | `resonator.auto_quality` `src/state.rs:1963` | bool | false | memory (app-wide) | not in a scene | Live input only. |

#### XForm (spectrogram drawn from processed audio)

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "XForm" switch (`src/components/xform_button.rs:225`) | `display.xform_enabled` `src/state.rs:2917` | bool | false | memory (app-wide) | `show.xform.enabled` | Turning it on or off also sets `display.eq`, `noise_filter`, `transform`, `auto_gain`, `gain_boost` (`src/components/app.rs:2341`, `:2352`). |
| "PASS filter": Off, As heard (`src/components/xform_button.rs:243`) | `display.filter_eq` `src/state.rs:2918` | `DisplayFilterMode` `src/state.rs:1275` | As heard | memory (app-wide) | `show.xform.pass` | "As heard" copies a `hear` setting into the picture. |
| "Notch filter": Off, As heard | `display.filter_notch` `src/state.rs:2919` | same | As heard | memory (app-wide) | `show.xform.notch` | |
| "Noise reduction": Off, Auto, As heard | `display.filter_nr` `src/state.rs:2920` | same | As heard | memory (app-wide) | `show.xform.noise_reduction` | |
| "Playback mode": Off, As heard | `display.filter_transform` `src/state.rs:2921` | same | As heard | memory (app-wide) | `show.xform.mode` | With PS, the frequency range is replaced (`src/components/app.rs:598`). |
| "Gain": Off, Auto, As heard, Custom | `display.filter_gain` `src/state.rs:2922` | same | As heard | memory (app-wide) | `show.xform.gain` | Custom gives 0 dB; no slider exists for it. |
| "Resampling": Off, Auto, As heard, Custom | `display.filter_decimate` `src/state.rs:2923` | same | As heard | memory (app-wide) | `show.xform.resampling` | |
| "Custom resampling rate": 44.1k, 48k, 96k, 192k (`src/components/xform_button.rs:270`) | `display.decimate_rate` `src/state.rs:2927` | u32 Hz | 48000 | memory (app-wide) | `show.xform.resampling_hz` | Resampling Custom only. |
| none | `display.auto_gain`, `eq`, `noise_filter`, `transform`, `gain_boost`, `decimate_effective` `src/state.rs:2902` to `:2929` | derived | | memory (app-wide) | not in a scene | Worked out by an Effect from the rows above (`src/components/app.rs:667`), and swapped on entering and leaving ZC (`src/components/mode_button.rs:417`). |

### 2.2 Overlays

`src/overlays.rs:19` lists the overlays; `Overlay::set_shown` (`src/overlays.rs:163`) is the one setter
for all of them. The Layers menu row is `src/components/layers_menu.rs`.

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Annotations" | `annotations.visible` `src/state.rs:2891` | bool | true | memory (app-wide) | `show.annotations`: `all`, `none`, or a pick (draft 5.4) | Turning it off clears the annotation selection and any edit (`src/overlays.rs:269`). The app has no tag pick for the view; only the MP4 export has one (section 2.9). |
| "Cue points" or "Chapters" | `annotations.cues_shown` `src/state.rs:2894` | bool | true | memory (app-wide) | `show.overlays.cue_points` | |
| "Call detection results" | `call_detection.boxes_shown` `src/state.rs:2081` | `Option<bool>` | `None`: off for the in-built detector, on for the others (`src/state.rs:4407`) | memory (app-wide) | `show.overlays.detections` | Depends on `call_detection.method`. |
| Method menu in the Call detection tab (no label; options by method name, `src/components/file_sidebar/call_detection_panel.rs:1160`) | `call_detection.method` `src/state.rs:2099` | `DetectionMethod` `src/state.rs:2158`: Birds and bats, In-built bat call detection, BirdNET, BattyBirdNET, Perch, BirdNET+ V3.0, None | BirdNET+ V3.0 | memory (app-wide) | `show.detections.method` | Picks which results the overlay draws; results are kept per method. |
| "Minimum confidence" (`src/components/file_sidebar/call_detection_panel/classifier_section.rs:618`) | `call_detection.min_confidence`, `perch_min_confidence`, `v3_min_confidence` `src/state.rs:2105`, `:2108`, `:2110` | f32 0.05 to 0.95, step 0.05, one per classifier | per method (`src/state.rs:3690`) | memory (app-wide) | `show.detections.min_confidence` | Applies to the method picked; filters the boxes drawn. |
| "Minimum box confidence" (`src/components/file_sidebar/call_detection_panel/bird_boxes.rs:64`) | `call_detection.box_min_confidence` `src/state.rs:2145` | f32 | 0.3 | memory (app-wide) | `show.detections.min_box_confidence` | 0.05 to 0.95 in steps of 0.05 (`bird_boxes.rs:68`). BirdNET+ V3.0 bird boxes. The switch above it, "Draw a box round each bird sound" (`bird_boxes.rs:45`, `call_detection.bird_boxes` `src/state.rs:2140`, LS `oversample_bird_boxes`), decides whether Analyse makes boxes: a scan setting. |
| "One box per": Call, Phrase (`src/components/file_sidebar/call_detection_panel/bird_boxes.rs:84`) | `call_detection.box_calls` `src/state.rs:2148` | bool | false (Phrase) | memory (app-wide) | `show.detections.box_per` | |
| Score strips and "Sound groups" rows above the spectrogram (`src/components/sound_groups.rs:642`) | `call_detection.strip_species`, `strip_hidden`, `strip_components`, `sound_groups`, `sound_group_count` `src/state.rs:2125` to `:2135` | lists; group count 2, 3 or 4 | none picked | LS `oversample_score_strips` | `show.strips` | Each strip names a species and a method. `strip_hidden` lists the species whose strip the user removed. |
| "Low-gain ADC" | `viewmode.low_gain_shown` `src/state.rs:3140` | bool | true | memory (app-wide) | `show.overlays.low_gain` | |
| "Call measurements" (`src/components/file_sidebar/call_figures_panel.rs`) | `call_figures.show_on_spectrogram` `src/state.rs` | bool | false; turned on when the tab is first opened in a session, but not while a scene is open | memory (app-wide) | `show.overlays.call_figures` | Spectrogram without XForm, and views of 60 s or less. |
| "Pitch and formants" (`src/components/file_sidebar/voice_panel.rs:503`) | `voice.show_on_spectrogram` `src/state.rs:2249` | bool | true | memory (app-wide) | `show.overlays.voice` | Draws nothing until the Voice tab has been shown once (`src/state.rs:2254`). |
| Voice: "Formants up to" (`src/components/file_sidebar/voice_settings.rs`) | `voice.settings.formants_up_to_hz` `src/state.rs` | `Option<f32>` `src/voice/settings.rs` | 5.5 kHz | LS `oversample_voice_settings` | `show.voice.formants_up_to_hz` (`none` for no formants) | "Voice of" (7 presets) sets this and the two rows below; its name is worked out from them. The three are stored together, as the preset's key or as "500,10000,off,0.05". Hz of the recording; a time-expansion correction does not convert it, because it describes the animal. |
| Voice: "Look for pitch", lowest and highest | `voice.settings.pitch_hz` | `(f32, f32)` | 60 to 600 Hz | LS `oversample_voice_settings` | `show.voice.pitch_hz` (`auto` for 60 to 600 Hz × formant limit / 5.5 kHz, the only range before v0.5.588) | As above. The highest pitch is at most the formant limit. |
| Voice: "Shortest pause" | `voice.settings.min_pause_s` | `f32` | 0.3 s | LS `oversample_voice_settings` | `show.voice.shortest_pause_s` | As above. |
| "Notch filter bands" | `notch.shown` `src/state.rs:1982` | bool | true | memory (app-wide) | `show.overlays.notch_bands` | |
| "Music notes" (`src/overlays.rs`) | `chroma.notes` `src/state.rs` | bool | true | memory (app-wide) | `show.overlays.notes` | The notes that a small network hears, over the Chromagram. Not over live sound, or a view of more than 5 minutes |
| "Loudest-frequency line" (also View menu, `src/components/view_button.rs:309`) | `spect.loudest_freq_line` `src/state.rs:2829` | bool | false | memory (app-wide) | `show.overlays.loudest_line` | Spectrogram view only. |
| "Echo separation" | `source_layers.enabled` `src/source_layers/mod.rs:160` | bool; plus `shown` per layer `src/source_layers/mod.rs:162` | false | LS `oversample_source_layers_on` (`src/source_layers/mod.rs:589`) | `show.overlays.source_layers` | |
| "Sharpen when zoomed in" under the source layers (on: Spectrogram, off: Model) | `source_layers.detail_from` `src/source_layers/mod.rs` | `DetailFrom`: Model, Spectrogram | Spectrogram | LS `oversample_source_layers_detail` | `show.source_layers.detail`: `model`, `spectrogram` | Shows only while the overlay is on. The choices look different only when a spectrogram hop is under 128 samples. |
| "Quality" under the source layers | `source_layers.quality` `src/source_layers/mod.rs` | `Quality`: Fast, Best | Fast | LS `oversample_source_layers_quality` | none yet | Desktop web browsers only; elsewhere always Fast. Best downloads a model. |
| Sliders beside "Tones", "Clicks" and "Echo" | `source_layers.strength` `src/source_layers/mod.rs` | u8 % per layer, 10 to 200, step 5 | 100 each | LS `oversample_source_layers_strength` ("100,100,100") | none yet | Read with `Strengths::now`, which has 0 for a layer that is not shown. |
| "Background" under the source layers | `source_layers.background` `src/source_layers/mod.rs` | u8 %, 0 to 100, step 5: brightness of the grey spectrogram | 55 | LS `oversample_source_layers_background` | none yet | |
| "Bat book" switch (`src/components/bat_book_menu.rs:331`) | `bat_book.open` `src/state.rs:2452` | bool | false | memory (app-wide) | `show.overlays.bat_book` | Turning it on can open the species menu (`src/components/bat_book_menu.rs:271`). |
| species chosen in the Bat book menu | `bat_book.selected_ids` `src/state.rs:2462` | list of species ids | none | memory (app-wide) | `show.bat_book.species` | Choosing one also sets `open` and can push an HFR band override (section 4.3). |
| Region submenu: Auto, 23 regions (`src/components/bat_book_menu.rs:774`) | `bat_book.mode` `src/state.rs:2454` | `BatBookMode`: Auto or Manual(region) | Auto | LS `oversample_bat_book_mode` | not in a scene | Narrows the species list; the user's region, not the recording's. `bat_book.region` is derived from it by an Effect. |
| "Kind of call": Search calls, Approach, Feeding buzz, Social (`src/components/species_panel.rs:565`) | `bat_book.call_form` `src/state.rs:2470` | `FormKey` | Search calls | memory (app-wide) | `show.bat_book.call_form` | Shown only for species with 2 or more kinds. |
| none (held backtick key) | `viewmode.clean_view` `src/state.rs:3137` | bool | false | memory (app-wide) | not in a scene | Hides every overlay while held. |

### 2.3 Hear: mode and its values

The mode popup is `src/components/mode_settings.rs`; the mode buttons are `src/components/mode_button.rs:784`
("1:1", "HET", "TE", "PS", "ZC"). Every value below except the mode is shown only while its mode is
the one in use.

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| Mode buttons 1:1, HET, TE, PS, ZC | `playback.mode` `src/state.rs:3027` | `PlaybackMode` `src/state.rs:404` | Normal (1:1) | memory (app-wide) | `hear.mode`: `direct`, `heterodyne`, `time_expansion`, `pitch_shift`, `zero_crossing` | Tied to HFR both ways (section 4.1). The draft's names match `PlaySetting` (`src/annotations.rs:414`). |
| Ctrl-click on a mode button | `playback.modes_extra` `src/state.rs:3029` | list of modes | empty | memory (app-wide) | not in a scene | Adds a Play button per mode. Shots can play the same range in several modes. |
| HET "Carriers": 1 to 5, Comb (`src/components/mode_settings.rs:175`) | `transform.het_comb_count` `src/state.rs:2558` and `transform.het_ssb_comb` `src/state.rs:2552` | count 1 to 5, or Comb (bool) | 1, not Comb | memory (app-wide) | `hear.het.carriers: auto`: 1 to 5 or `comb` | Two fields for one choice. |
| HET Carriers "Auto" (`src/components/mode_settings.rs:195`) | `transform.het_comb_auto` `src/state.rs:2563` | bool | true | memory (app-wide) | `hear.het.carriers: auto` | While on, Effect B2 sets count, Comb and spacing from the HFR band (`src/components/mode_button.rs:372`). |
| "Carrier" or "Lowest carrier" (`src/components/mode_settings.rs:231`) | `transform.het_frequency` `src/state.rs:2546` | f64 Hz, 0 to Nyquist, step 500 | 45 000 | memory (app-wide) | `hear.freq_hz: auto` (draft) | Auto (`transform.het_freq_auto` `src/state.rs:2565`, default true) sets it to band low + range, or 1 kHz below the band's marked peak (`auto_het_carrier` in `src/components/mode_button.rs`). With Auto off, converted by a time-expansion correction that the user makes or removes on the current file (`src/te_correction.rs:580`); not converted when a file opens with a saved correction (section 4.6). Playing a selection retunes HET to its centre (`src/audio/playback.rs:871`). |
| "Range" ± (`src/components/mode_settings.rs:255`) | `transform.het_cutoff` `src/state.rs:2547` | f64 Hz, 1 000 to 30 000, step 100 (`src/components/mode_button.rs:34`) | 15 000 | memory (app-wide) | `hear.het.range_hz: auto` | Auto (`transform.het_cutoff_auto` `src/state.rs:2566`, default true) is half the band, or with a marked peak the distance from the carrier to the far end of the band, at most 15 kHz (`auto_het_cutoff` in `src/components/mode_button.rs`). |
| "Spacing" (`src/components/mode_settings.rs:272`) | `transform.het_comb_spacing` `src/state.rs:2560` | f64 Hz, 5 000 to 100 000, step 1 000 | 30 000 | memory (app-wide) | `hear.het.spacing_hz` | 2 to 5 carriers only; Carriers Auto overwrites it. |
| "Band width" (`src/components/mode_settings.rs:309`) | `transform.het_comb.width_hz` `src/state.rs:2555` | f64 Hz, 2 000 to 20 000, step 500 (`oversample-core/src/dsp/heterodyne.rs:287`) | 8 000 | memory (app-wide) | `hear.het.comb.band_width_hz` | Comb only. Changing it moves `edge_hz` so the lowest band stays put. |
| none (drag in "Fine output adjustment") | `transform.het_comb.edge_hz` `oversample-core/src/dsp/heterodyne.rs:261` | f64 Hz, 0 to one band width | 500 | memory (app-wide) | `hear.het.comb.edge_hz` | |
| none (drag in "Fine output adjustment") | `transform.het_comb.heard_lo_hz` `oversample-core/src/dsp/heterodyne.rs:263` | f64 Hz, 100 to 10 000 (`oversample-core/src/dsp/heterodyne.rs:288`) | 1 500 | memory (app-wide) | `hear.het.comb.heard_low_hz` | Hz of the sound heard. |
| "By pitch" checkbox and "Step per band" (`src/components/mode_settings.rs:345`, `:350`) | `transform.het_comb.step_hz` `oversample-core/src/dsp/heterodyne.rs:266` | f64 Hz, 0, or 500 to the band width, step 100 (`src/components/fine_output/mod.rs:39`) | 0 (off) | memory (app-wide) | `hear.het.comb.step_hz` | Ticking "By pitch" sets a quarter of the band width. |
| "Low left, high right" (`src/components/mode_settings.rs:330`) | `transform.het_comb.left_to_right` `oversample-core/src/dsp/heterodyne.rs:269` | bool | false | memory (app-wide) | `hear.het.comb.left_to_right` | Needs stereo output. |
| TE "Factor" and presets ×4, ×8, ×10, ×16, ×32 (`src/components/mode_settings.rs:374`) | `transform.te_factor` `src/state.rs:2567` | f64 signed factor: 1 to 256 slower, −256 to −1 faster (`src/audio/streaming_playback.rs:780`); slider to 40 | 10 | memory (app-wide) | `hear.factor: auto` (draft) | Auto (`transform.te_factor_auto` `src/state.rs:2568`, default true) from the HFR band (`src/components/mode_button.rs:124`). On screen 0.5 is the stored −2 (`src/factor.rs:9`). |
| PS "Division" and presets (`src/components/mode_settings.rs:404`) | `transform.ps_factor` `src/state.rs:2569` | `PitchFactor`, signed as TE; slider ÷16 to ÷32 | ÷10 | memory (app-wide) | `hear.factor: auto` | Auto (`transform.ps_factor_auto` `src/state.rs:2570`) up to 32 (`src/components/mode_button.rs:31`). |
| PS "Offset" (`src/components/mode_settings.rs:410`) | `transform.ps_offset_hz` `src/state.rs:2573` | f64 Hz, range from the HFR band and factor, ±10 000 without a band (`src/components/mode_settings.rs:42`), step 100 | 0 | memory (app-wide) | `hear.ps.offset_hz` | The slider shows the offset in use, which the band can limit (`src/audio/streaming_playback.rs:641`), not the stored value. Hz of the sound heard. |
| ZC "Division" (`src/components/mode_settings.rs:430`) | `transform.zc_factor` `src/state.rs:2574` | f64, whole numbers 2 to 32 (`src/factor.rs:33`) | 8 | memory (app-wide) | `hear.factor` | ZC also reads the lowest bat frequency (section 2.10). |
| "Pitch shift" row after HET, TE, ZC (`src/components/mode_settings.rs:459`) | `transform.after` `src/state.rs:2576`, `AfterMode.pitch` `src/after_mode.rs:14` | `PitchFactor`, one per mode (`src/after_mode.rs:48`) | none (1) | memory (app-wide) | `hear.then.pitch_shift` (draft) | Each mode keeps its own. HET's has an Auto (`transform.het_pitch_auto` `src/state.rs:2579`, default true; Effect B3 `src/components/mode_button.rs:402`). |
| "Time expansion" row after HET, PS, ZC (`src/components/mode_settings.rs:479`) | `AfterMode.te` `src/after_mode.rs:15` | f64 signed factor, as TE | 1 | memory (app-wide) | `hear.then.time_expansion` (draft) | Has no effect on live listening (`src/components/mode_settings.rs:487`). |
| "Snap" in "Fine output adjustment": Free, 5 kHz steps (HET); Free, Standard, Powers of 2 (others) (`src/components/fine_output/diagram.rs:292`) | `viewmode.output_snap` `src/state.rs:3128` | `OutputSnap` `src/state.rs:706` | Free | memory (app-wide) | not in a scene | How drags snap; a preference. Reset leaves it (`src/components/mode_reset.rs:40`). |

### 2.4 Hear: band and filters

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "HFR" switch (`src/components/hfr_switch.rs:288`) | focus stack `hfr_enabled` `src/focus_stack.rs:134`; mirrored in `viewmode.hfr_enabled` `src/state.rs:3098` | bool | false | memory (app-wide) | `hear.hfr` | `toggle_hfr` (`src/state.rs:5155`) also swaps the gain, sets the mode and the PASS mode (section 4.1). |
| HFR band: "Band presets" menu (`src/components/hfr_switch.rs:306`), gutter drag, band handles on the spectrogram | focus stack `user_range` `src/focus_stack.rs:129`; outputs `filter.band_ff_freq_lo`, `band_ff_freq_hi` `src/state.rs:2618`, `:2619` | `[lo, hi]` Hz, at least 500 Hz wide, inside 0 to Nyquist; gutter snaps 1 kHz below 20 kHz, 5 kHz above; with Ctrl it doesn't snap, and the band is at least 50 Hz wide | inactive (0, 0); a default is made when HFR turns on (`src/focus_stack.rs:69`) | memory (per file, `PerFileScope.focus` `src/state.rs:166`); shared DenoisedPair | `hear.hfr_band_hz: [low, high]`; `hear.hfr_mark_hz`: Hz or `none`, the peak the band was set around | Hz: converted by a time-expansion correction (`src/te_correction.rs:707`). The outputs are clamped to the source's Nyquist (`src/state.rs:5222`). Bat book and annotation overrides sit over it (section 4.3). |
| "PASS" switch and its menu's list: "Off", "HFR band", "Fixed band", "Formants" (`src/components/pass_menu.rs`; the four choices are `PassBand` in `src/pass_band.rs`, which makes them of this setting and the next one) | `filter.bandpass_mode` `src/state.rs:2610` | `BandpassMode` `src/state.rs:740`: Auto, Off, On | Off for every file (`FilterSettings::default`, `src/state.rs:60`); turning HFR on sets Auto. `AppState::new` has Auto (`src/state.rs:3430`), which applies only before a file is open | memory (per file, `FilterSettings.bandpass_mode` `src/state.rs:41`); shared Sequential | `hear.band_pass`: `auto`, `none`, `manual` | While HFR is on, the per-file value is kept in the focus stack instead (`src/state.rs:104`). "HFR band" is Auto while the levels have their start values, else On; with HFR off it turns HFR on. The scene values for Off and On are `none` and `manual` (draft rule 10). |
| "HFR band", "Fixed band", "Formants" in the PASS menu (`src/components/pass_menu.rs`) | `filter.bandpass_range` `src/state.rs:2611` | `BandpassRange`: FollowFocus, Locked, Formants | Follow | memory (per file); shared Sequential | `hear.band_pass_follows`: `hfr_band`, `locked`, `formants` | No effect while PASS is Auto (Effect D, `src/components/mode_button.rs:499`). |
| PASS, "Formants": "F1" to "F4" (`src/components/formant_rows.rs`) | `filter.formants.picks` | four bools, at least one true | F1 and F2 | memory (app-wide) | `hear.formants.picks`: a list of numbers, `[1, 2]` | Only with `band_pass_follows: formants`. |
| "Width" (`src/components/formant_rows.rs`) | `filter.formants.width_hz` | f64 Hz, 100 to 3000, step 50 | 400 | memory (app-wide) | `hear.formants.width_hz` | As above. A time-expansion correction does not convert it. |
| "Gaps": "Last band", "Silence", "All sound" (`src/components/formant_rows.rs`) | `filter.formants.gaps` | `FormantGaps`: Hold, Mute, All | Last band | memory (app-wide) | `hear.formants.gaps`: `last_band`, `silence`, `all_sound` | As above. |
| PASS, "Fixed band": two typed fields in kHz (`src/components/pass_menu.rs`) | `filter.freq_low`, `filter.freq_high` `src/state.rs:2602`, `:2603` | f64 Hz | 20 000, 60 000 | memory (per file); shared Sequential | `hear.band_hz: [low, high]` (draft) | Also written by Effect D (copies the HFR band) and the time-expansion correction (`src/te_correction.rs:737`). The last fixed band is kept in `filter.fixed_band`, in memory, for when it is chosen again. |
| "Fast", "HQ" (`src/components/hearing_bar.rs:427`) | `filter.quality` `src/state.rs:2609` | `FilterQuality` `src/state.rs:730`: Fast, Spectral | Spectral (`src/state.rs:3429`; the enum's default is Fast) | memory (per file); shared Sequential | `hear.band_pass_quality`: `fast`, `hq` | Changing it switches PASS from Auto to On. Effect D sets Spectral in Auto. |
| "3", "4" (`src/components/hearing_bar.rs:436`) | `filter.band_mode` `src/state.rs:2601` | `BandMode`: ThreeBand, FourBand (TwoBand exists, no button) | 3 | memory (per file); shared Sequential | `hear.eq.bands`: 3 or 4 | Switches PASS from Auto to On. |
| "Above" (`src/components/hearing_bar.rs:447`) | `filter.db_above` `src/state.rs:2607` | f64 dB, −60 to 6, step 1 | −60 | memory (per file); shared Sequential | `hear.eq.above_db` | Switches PASS from Auto to On. Effect D rewrites it in Auto. |
| "Harm" (`src/components/hearing_bar.rs:459`) | `filter.db_harmonics` `src/state.rs:2606` | f64 dB, −60 to 6, step 1 | −30 | memory (per file); shared Sequential | `hear.eq.harmonics_db` | 4 bands only. |
| "Band" (`src/components/hearing_bar.rs:471`) | `filter.db_selected` `src/state.rs:2605` | f64 dB, −60 to 6, step 1 | 0 | memory (per file); shared Sequential | `hear.eq.band_db` | Effect D rewrites it in Auto. |
| "Below" (`src/components/hearing_bar.rs:482`) | `filter.db_below` `src/state.rs:2604` | f64 dB, −60 to 6, step 1 | −60 | memory (per file); shared Sequential | `hear.eq.below_db` | Effect D rewrites it in Auto. |
| none | `filter.enabled` `src/state.rs:2600` | bool | false | memory (per file); shared Sequential | not in a scene | Derived from `bandpass_mode`, the mode and the band by Effect D. |

A scene's `none` for one edge of `hear.band_hz` becomes 0 Hz or the highest frequency in the recording. The
filters then leave that side alone (`oversample-core/src/dsp/filters.rs`, `apply_eq_filter` and
`apply_eq_filter_fast`).

### 2.5 Hear: gain

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Gain" switch; menu "Manual", "Peak", "AGC" (`src/components/hearing_bar.rs:142`, `:168`) | `gain.mode` `src/state.rs:2633` | `GainMode` `src/state.rs:1307`: Off, Manual, Peak, AGC | Off | memory (per file, `FileSettings.gain_mode` `src/state.rs:70`); shared Sequential, DenoisedPair | `hear.gain.mode`: `none`, `manual`, `peak`, `agc` | The app's Off is written `none` (draft rule 10). Set through `set_gain_mode` (`src/state.rs:5133`), which also sets `gain.auto` and `gain.mode_last_auto`. |
| "Boost" (`src/components/hearing_bar.rs:189`) | `gain.db` `src/state.rs:2627` | f64 dB, −12 to 60, step 1 | 0 | memory (per file); shared Sequential, DenoisedPair | `hear.gain.db` | Added to Peak and AGC. Moving it above 0 while Off sets Manual. Held in two fields by HFR state (section 4.5). |
| none | `gain.db_stash` `src/state.rs:2629` | f64 dB | 0 | memory (per file) | not in a scene | The gain for the other HFR state. |
| "Gain" switch while listening | `gain.live_on` (`GainState` in `src/state.rs`) | bool | false | memory (app-wide) | not in a scene | Live input only. While it is off, the mic's gain is 0 dB. |
| "Live" slider in the "Gain" menu while listening | `gain.live_db` (`GainState` in `src/state.rs`) | f64 dB, −12 to 60 | 12 | memory (app-wide) | not in a scene | Live input only. Moving it turns `gain.live_on` on. |
| "Peak from:" 30s, Full, Sel, DSP (`src/components/hearing_bar.rs:52`) | `gain.peak_source` `src/state.rs:2637` | `PeakSource` `src/state.rs:1339` | 30s | memory (app-wide) | `hear.gain.peak_from`: `first_30s`, `whole`, `selection`, `processed` | Peak mode only. App-wide while the gain itself is per file. Not in `track_replay_params` (`src/state.rs:4289`), so a change does not restart playback. |
| none | `gain.auto`, `gain.mode_last_auto` `src/state.rs:2632`, `:2635` | bool, `GainMode` | false, Peak | memory | not in a scene | Derived from the mode; `mode_last_auto` is what the switch turns back on. |
| "Suggest Gain when playback is very quiet" (Settings > Playback) | `dialogs.gain_nudge_enabled` `src/state.rs:3002` | bool | true | LS `oversample_gain_nudge_enabled` | not in a scene | A preference about hints. |

### 2.6 Hear: noise

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Noise" switch (`src/components/noise_button.rs:325`) | `notch.enabled` and `noise_reduce.enabled` together | | | | (the two rows below) | One switch sets both fields. |
| "Notch filter" (`src/components/noise_button.rs:367`) | `notch.enabled` `src/state.rs:1975` | bool | false | memory (per file, `FileSettings` `src/state.rs:77`); shared Sequential | `hear.noise.notch` | Turning it on with no bands runs Detect first. Opening a `.batm` with notch bands turns it on (`src/opfs.rs:1076`). |
| band checkboxes "N kHz" (`src/components/noise_button.rs:484`) | `notch.bands` `src/state.rs:1976` | list of `NoiseBand`, each with an on/off flag | empty | `.batm` `noise_profile` (`src/annotations.rs:753`), and memory per file | not in a scene | Part of the recording's noise profile (section 2.10). Hz: converted by a time-expansion correction (`src/te_correction.rs:715`). |
| "Sensitivity" (`src/components/noise_button.rs:538`) | none (a local signal) | 30 to 120, step 5 | 90 | not kept | not in a scene | Detection setting. |
| "Noise reduction" (`src/components/noise_button.rs:365`) | `noise_reduce.enabled` `src/state.rs:1988` | bool | false | memory (per file); shared Sequential | `hear.noise.reduction` | Turning it on with no learned floor runs Learn first. Opening a `.batm` with a floor turns it on (`src/opfs.rs:1080`). |
| "Strength" (`src/components/noise_button.rs:579`) | `noise_reduce.strength` `src/state.rs:1989` | f64 0 to 2, slider 0 to 200 % step 5 | 1.0 | memory (per file); shared Sequential | `hear.noise.reduction_strength` | |
| none (Learn, Clear) | `noise_reduce.floor` `src/state.rs:1990` | `NoiseFloor` | none | `.batm` `noise_profile` | not in a scene | Part of the noise profile. |
| "Strength": Normal, Heavy, under the denoised copy (`src/components/noise_button.rs:806`) | `denoise.strength` `src/state.rs:2002` | `DenoiseStrength` `src/state.rs:2007` | Normal | LS `oversample_denoise_strength` | action (makes a new file) | Used to make a denoised copy, not to play. |

### 2.7 Hear: channels

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Channel" button. 2-channel file: "Stereo", "Mono (L+R)", "Left", "Right", "Diff (L-R)" (`src/components/bottom_toolbar.rs:670`). More than 2: "Stereo mix", pairs, "Mono mix", single channels (`src/components/file_channel_menu.rs:88`). 1 channel: disabled | `viewmode.channel_view` `src/state.rs:3097` | `ChannelView` `oversample-core/src/audio/source.rs:425`: Stereo, MonoMix, Channel(n), Difference, StereoMix, Pair(a, b) | Stereo | memory (app-wide) | `hear.channels`: `stereo`, `mono`, `left`, `right`, `difference`, `stereo_mix`, `[a, b]`, or a channel number | Also changes the picture and which channels call detection and the classifiers read. Setting it clears tile caches (`src/channel_choice.rs:120`). What a value means depends on the file's channel count (section 4.8). |
| "Channels" in the mic menu (`src/components/channel_menu.rs:172`) | `mic.channel_picks`, `mic.channel_mode` `src/state.rs:2772`, `:2769` | per input device | channels 1 and 2 | LS `oversample_mic_channel_picks`, `oversample_mic_channel_mode` | not in a scene | Recording input, not playback. |

### 2.8 Play range and transport

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| menu under Play: "Auto", "Start of recording", "Here (dashed line)", "Selection" (`src/components/play_buttons.rs`) | `playback.start_mode` `src/state.rs:3037` | `PlayStartMode` `src/state.rs:787` | Auto | memory (app-wide) | not in a scene | A scene's `range` says what plays. |
| the selection (drawn on the spectrogram) | `interaction.selection` `src/state.rs:3074` | `Selection` `src/state.rs:394`: start and end seconds, optional low and high Hz | none | memory (per file, `PerFileScope.selection` `src/state.rs:173`); shared Multitrack, DenoisedPair | `range: [start_secs, end_secs]` | Its frequencies also act on sound: HET tunes to its centre and a band-pass is added when PASS is off (`src/audio/playback.rs:871`). Converted by a time-expansion correction (`src/te_correction.rs:677`). |
| "Play with": "Hear settings", "1:1", "HET", "TE", "PS", "ZC", and a value field (`src/components/item_play.rs:306`, `:283`) | `Annotation.play` `src/annotations.rs:302` | `PlaySetting` `src/annotations.rs:415`: HET kHz above 0; TE 0.001 to 1000; PS ÷ or × 1 to 1000; ZC 1 to 1000 (`src/annotations.rs:497`) | unset ("Hear settings") | `.batm` | `range: {annotation: id}` with `hear.mode` and `hear.freq_hz` or `hear.factor` | Applied at play time without changing any setting (section 5). HET Hz converted by a time-expansion correction (`src/te_correction.rs:156`). |
| play button beside "..." | `playback.item` `src/state.rs:3042` | `PlayingItem` `src/state.rs:3048` | none | memory | not in a scene | What is playing now. |
| Loop | none | | | | not found | No loop setting exists in `src/audio` or `src/components`. |
| "Suggest HFR when playing or listening 1:1" (Settings > Playback) | `dialogs.hfr_nudge_enabled` `src/state.rs:2995` | bool | true | LS `oversample_hfr_nudge_enabled` | not in a scene | Hint preference. |
| timeline row that plays (Solo) | `timeline.only_row` `src/state.rs:2429` | `Option<usize>` | all rows | memory | not in a scene for a recording | A project's timeline; belongs to a project scene (draft section 9). |

### 2.9 Export

Audio export takes its sound from the live `hear` settings through `snapshot_params`
(`src/audio/playback.rs:796`); it does not read `hfr_enabled`, `bandpass_mode` or the annotation's
`play`. The Export tab is `src/components/file_sidebar/export_section.rs`.

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| "Format:" WAV, MP4 (`src/components/file_sidebar/export_section.rs:193`) | `export.format` `src/state.rs:2512` | `ExportFormat` `src/state.rs:413` | WAV | memory (app-wide) | action `as`: `audio`, `video` | MP4 needs WebCodecs. |
| "Bit depth:" same as the file, 16-bit, 32-bit float (`src/components/file_sidebar/export_section.rs:230`) | `export.wav_depth` `src/state.rs:2514` | `WavExportDepth` `src/state.rs:422` | same as the file | LS `oversample_export_wav_depth` | action `format.depth`: `same_as_file`, `16`, `float` | |
| "Normalize peak to −3 dBFS" (`src/components/file_sidebar/export_section.rs:523`) | `export.normalize` `src/state.rs:2516` | bool | false | LS `oversample_export_normalize` | action `format.normalize_dbfs` | Also used by MP4 audio. The level is fixed at −3 dBFS. |
| none | `annotations.export_use_region_focus` `src/state.rs:2873` | bool | true | memory | not in a scene | No control; always true. Each selected region's frequencies set the band of its export. |
| "View:" Fixed, Scrolling (`src/components/file_sidebar/export_section.rs:274`) | `export.video_view_mode` `src/state.rs:2528` | `VideoViewMode` `src/state.rs:507` | Fixed | memory (app-wide) | action `format.view`: `fixed`, `scrolling` | |
| "3D" (`src/components/file_sidebar/export_section.rs`) | `export.video_3d` `src/state.rs` | the user's tick, or none | none: ticked when the main view is in 3D | memory (app-wide) | action `show.three_d.enabled` | Tilt and height come from the main view's 3D settings. Not shown in the Abstract view, whose video has no 3D. |
| "Waveform below" (`src/components/file_sidebar/export_section.rs`) | `export.video_wave_below` `src/state.rs` | the user's tick, or none | none: ticked when the main view has the waveform below | memory (app-wide) | action `show.wave.below.enabled` | Offered only while the main view shows the waveform below. Its height, mode and gain come from the main view. |
| "Picture in picture" (`src/components/file_sidebar/export_section.rs`) | `export.video_pip` `src/state.rs` | the user's tick, or none | none: ticked when a box is open | memory (app-wide) | action `show.picture_in_picture` | Offered only while a box is open. Which boxes, their places and sizes come from the main view. |
| "Formants" (`src/components/file_sidebar/export_section.rs`) | `export.video_formants` `src/state.rs` | the user's tick, or none | none: ticked when "Pitch and formants" is on | memory (app-wide) | action `show.overlays.voice` | Offered only while "Pitch and formants" is on and XForm is off. The pitch strip is not in the video. |
| "Call measurements" (`src/components/file_sidebar/export_section.rs`) | `export.video_calls` `src/state.rs` | the user's tick, or none | none: ticked when "Call measurements" is on | memory (app-wide) | action `show.overlays.call_figures` | Offered only while "Call measurements" is on and XForm is off. |
| "Annotations:" None, All (N), Tagged tag (n) (`src/components/file_sidebar/export_section.rs:306`) | `export.video_annotations` `src/state.rs:2530` | `VideoAnnotations` `src/state.rs:582` | All | LS `oversample_export_video_annotations` | action `show.annotations` | A second copy of what `annotations.visible` does, with a tag pick the view lacks. |
| "Echo separation" (`src/components/file_sidebar/export_section.rs:348`) | `export.video_source_layers` `src/state.rs:2539` | the tick and the export it was made for | none | memory | action `show.overlays.source_layers` | Development builds. |
| "Frequency range:" Same as the view, Up to N kHz, Selection or Annotation, 0 to its top (`src/components/file_sidebar/export_section.rs:396`) | `export.video_freq_range` `src/state.rs:2534` | `VideoFreqRange` `src/state.rs:519` | Same as the view | LS `oversample_export_video_freq_range` | action `show.freq_hz` | Overlaps `show.freq_hz`. |
| "Resolution:" 720p, 1080p, Match canvas (`src/components/file_sidebar/export_section.rs:414`) | `export.video_resolution` `src/state.rs:2523` | `VideoResolution` `src/state.rs:452` | 720p | memory (app-wide) | action `format.width`, `format.height` | Match canvas depends on the window. |
| "Frame rate:" 30 fps, 60 fps (`src/components/file_sidebar/export_section.rs`) | `export.video_fps` `src/state.rs` | `VideoFps` | 30 fps | memory (app-wide) | action `format.fps` | |
| "Video:" H.264, AV1 (`src/components/file_sidebar/export_section.rs:440`) | `export.video_codec` `src/state.rs:2524` | `VideoCodec` | H.264 | memory (app-wide) | action `format.codec` | |
| "Audio:" Auto, AAC, Opus, No audio (`src/components/file_sidebar/export_section.rs:461`) | `export.video_audio_codec` `src/state.rs:2526` | `AudioCodecOption` `src/state.rs:494` | Auto | memory (app-wide) | action `format.audio_codec` | Availability depends on the browser. |
| "Export .batm", "Export for XC", "Save .batm" (`src/components/file_sidebar/export_section.rs:634`) | none | | | | action `as: annotations` | Buttons only; no settings. |

An MP4 picture also reads `view.zoom_level`, the colour maps, `spect` levels, `display.auto_gain` and
`gain_boost`, and `shield_style` (`src/audio/video_export.rs:301` to `:437`).

### 2.10 Per-file corrections already in `.batm`

| Name on screen | State | Type and allowed values | Default | Kept today | Proposed scene key | Notes |
|---|---|---|---|---|---|---|
| Info panel "Time expansion" row; buttons "Correct for ×10 time expansion", "Remove ×N correction" (`src/components/file_sidebar/rate_notes_view.rs:60`, `src/rate_notes.rs:89`) | `AnnotationSet.time_expansion` `src/annotations.rs:732` (`from_source`, `set_by_user` `src/annotations.rs:648`, `:652`); in use: `LoadedFile.opened_time_expansion` `src/state.rs:294` | factor; 1 means the header's rate | none | `.batm`, `.batproj` (`src/project.rs:106`) | not in a scene | Draft rule 5 puts scene seconds and Hz in the units this correction gives. |
| "Lowest bat frequency" (Settings > Bats, `src/components/settings_modal.rs:286`) | `call_detection.params.min_bat_hz` `src/state.rs:2056` | f32 Hz, 8 to 30 kHz, step 1 kHz | `DEFAULT_LOWEST_BAT_HZ` | LS `oversample_lowest_bat_hz` | not in a scene | App-wide. Used by ZC playback, the default HFR band, call detection and the loudest-frequency line. |
| "This recording only" (`src/components/settings_modal.rs:22`) | `AnnotationSet.lowest_bat_hz` `src/annotations.rs:727` | f32 Hz, 8 to 30 kHz | none (use the app value) | `.batm`, `.batproj` (`src/project.rs:102`) | not in a scene | A correction of the recording. Not converted by a time-expansion correction (no code in `src/te_correction.rs` touches it). |
| Noise menu: notch bands, learned floor and profile name (`notch.profile_name`) | `AnnotationSet.noise_profile` `src/annotations.rs:753` (`NoiseProfile` `oversample-core/src/dsp/notch.rs:19`) | bands, floor, name, sample rate | none | `.batm`, `.batproj` (`src/project.rs:98`) | not in a scene | Saved from the live state (`src/opfs.rs:433`). Its on/off switches are not saved; loading turns them on (`src/opfs.rs:1072`). `hear.noise` refers to this profile. |
| none (project) | `ProjectFile.time_offset_secs`, `recording_start_override_ms` `src/project.rs:111`, `:116` | seconds, ms | 0, none | `.batproj` | not in a scene | Clock corrections. |
| Transport bar timeline menu | `TimelineDefinition.arrangement` `src/project.rs:205` | `Arrangement` `src/project.rs:181`: recorded times, one after another (gap), together | picked from the files' times | `.batproj` | not in a scene for a recording | Project layout. `ProjectConfig` (`src/project.rs:240`) is empty, reserved for shared settings. |

## 3. Not settings

These were left out of the tables.

- **Interaction in progress.** Pointer and drag state: `interaction.is_dragging`, `mouse_freq`,
  `spec_drag_handle` (`src/state.rs:3076` to `:3085`), `filter.band_ff_dragging` (`src/state.rs:2621`),
  `annotations.drag_handle` (`src/state.rs:2881`), `transform.het_interacting` (`src/state.rs:2564`),
  `viewmode.output_freq_highlight` (`src/state.rs:3127`).
- **Playback in progress.** `playback.is_playing`, `playhead_time`, `active_selection`,
  `from_here_time`, `paused_hfr_for_normal` (`src/state.rs:3031` to `:3039`); `view.follow_suspended`,
  `pre_play_scroll` (`src/state.rs:2591`, `:2593`).
- **Caches and measurements.** `spect.noise_floors` (`src/state.rs:2848`), `gain.selection_peak_cache`,
  `held_auto_db` (`src/state.rs:2639`, `:2649`), `display.auto_noise_floor` (`src/state.rs:2933`),
  `resonator.viewport_range` (`src/state.rs:1969`), `viewmode.tile_ready_signal` (`src/state.rs:3113`).
- **Results of scans.** `call_detection.detected`, `trains` (`src/state.rs:2074`, `:2076`),
  `classifier.results` (`src/state.rs:2201`), `voice.result` (`src/state.rs:2257`). A scene can show
  them (`show.overlays`) but does not hold them; the draft's `overlays:` section is for marks the user
  kept.
- **Navigation history.** `viewmode.nav_history`, `bookmarks` (`src/state.rs:3109`, `:3111`).
- **Open and closed flags.** `panels.layer_panel_open`, `right_tab`, `right_collapsed`
  (`src/state.rs:2939` to `:2950`), `dialogs.*` (`src/state.rs:2959`), `export.section_open`
  (`src/state.rs:2510`), `viewmode.fine_output_open` (`src/state.rs:3130`), `bat_book.info_open`
  (`src/state.rs:2488`).
- **Selections in lists.** `annotations.selected_ids` (`src/state.rs:2865`),
  `call_detection.selected_index`, `selected_window` (`src/state.rs:2083`, `:2118`).
- **Recording, input and device settings.** `mic.*` (`src/state.rs:2679`), `recording_meta.*`
  (`src/state.rs:2795`), `playback.record_mode` (`src/state.rs:3038`). Real settings, but of recording,
  not of how a recording is shown or heard.
- **App preferences.** `library.sort_mode` (`src/state.rs:3010`), `panels.show_status_bar`
  (`src/state.rs:2954`), Drive settings, the "Set HFR band from" checkboxes
  (`annotations.selection_auto_focus`, `annotations.auto_focus`, `bat_book.auto_focus`,
  `src/state.rs:2869`, `:2871`, `:2503`). These change how the app reacts to clicks, not a recording's
  picture or sound.

## 4. Awkward cases

### 4.1 The mode and HFR are one choice held in two places

Picking HET, TE, PS or ZC while HFR is off turns HFR on (`src/components/mode_button.rs:611`).
Turning HFR off stores the mode and the PASS mode in the focus stack, then sets 1:1 and PASS Off
(`src/state.rs:5163` to `:5173`). Turning it on restores them, or picks PS for an ultrasonic file
(`src/state.rs:5180` to `:5199`). The 1:1 button is lit whenever HFR is off, whatever the mode field
holds (`src/components/mode_button.rs:650`). Pushing a Bat book or annotation band turns HFR on and
sets PS when the mode is 1:1 (`src/state.rs:4960` to `:4978`). Playing 1:1 from a multi-mode
selection turns HFR off for that play and on again when it stops
(`play_in_mode` in `src/components/play_buttons.rs`).

Choosing a peak in the Power spectrum tab turns HFR on in a mode that the app chooses, for example
1:1 for a band below 20 kHz. Until the user chooses a mode, the app chooses it again when another
HFR band comes into force, also after a file switch (`listen::sync_with_band`). `HfrChoices` in the
focus stack says which mode and PASS are the user's own and which the app chose; turning HFR off
stores a mode only when the app did not choose it. In a scene none counts as chosen by the app, and
closing the scene puts the record back (`src/scenes/apply.rs`).

- Way A: a scene stores `hear.mode` only; `direct` means HFR off and any other mode means HFR on.
  This loses HFR on with 1:1, which a file at 48 kHz or less uses for the band-pass alone
  (`src/state.rs:5184`).
- Way B: a scene stores `hear.hfr` and `hear.mode`, and applying sets HFR first and the mode
  second, and writes the mode into the focus stack's saved mode as `select_bucket` does
  (`src/components/mode_button.rs:618`).

### 4.2 Settings with an Auto value

Under Auto, the stored number is a leftover that an Effect or a function replaces:

| Auto | What computes the value |
|---|---|
| HET carrier, Range, Carriers, HET pitch shift, TE factor, PS factor | Effects B, B2, B3 from the HFR band (`src/components/mode_button.rs:360`, `:372`, `:402`) |
| Spectrogram Range | each file's noise floor (`src/state.rs:4030`) |
| Resonator bandwidth | the sample rate (`src/state.rs:3989`) |
| Waveform Gain, Peak and AGC gain | the file's peak, from `gain.peak_source` (`src/state.rs:4755`) |
| PASS Auto | Effect D copies the HFR band and fixed dB values (`src/components/mode_button.rs:499`) |
| "Call detection results" overlay | `None` follows the method (`src/state.rs:4407`) |
| XForm rows set to Auto | an Effect in `src/components/app.rs:667` |
| Bat book region Auto | the recording's place (`src/components/bat_book_menu.rs:74`) |
| HFR band when HFR turns on with none | `FocusRange::hfr_default` (`src/focus_stack.rs:69`), through Effect A (`src/components/mode_button.rs:339`) |

- Way A: the scene stores `auto`, and the app computes the value on apply. The same scene can then
  give other numbers for another band, rate or file, so the computation becomes part of the format
  version (draft rule 1).
- Way B: the scene stores the number computed when it was saved, and applying turns Auto off. The
  scene is exact, but its values no longer follow a band changed while it is applied. Leave must
  turn Auto back on.

Draft 5.2.1 proposes way A.

### 4.3 The HFR band and the focus stack

The band the user sets is the focus stack's `user_range` (`src/focus_stack.rs:129`). Override layers
from the Bat book and from selected annotations sit over it (`src/focus_stack.rs:132`); an Effect
pushes and pops the annotation layer whenever the annotation selection changes and "Set HFR band
from > Annotation" is ticked (`src/components/app.rs:577`). `filter.band_ff_freq_lo` and `_hi` are
outputs, clamped to the source's Nyquist (`src/state.rs:5222`). Every change of the outputs runs
Effects B, B2, B3 and D.

- Way A: write the scene's band with `set_band_ff_range` (`src/state.rs:4939`). It replaces the user's
  own band and marks the top override as adopted (`src/focus_stack.rs:245`), so Leave has nothing to
  go back to unless the old band was saved first.
- Way B: add a scene layer to `FocusSource` (`src/focus_stack.rs:5`), pushed on apply and popped on
  Leave. `pop_override` already returns the range below it (`src/focus_stack.rs:271`). The bat book
  and annotation layers would have to stay under it while a scene is applied.

### 4.4 Settings stored per file in memory

Gain, the noise switches, the band-pass and EQ, the vertical range, the scroll position, the HFR
band and the selection are per file. The file-switch Effect writes the live values into the
outgoing file and its linked files (`src/components/app.rs:888`, `:936`, `:975`, `:1023`), and the
vertical range is written on every change (`src/components/app.rs:621`). So the values of an applied
scene become the file's own, and its linked files' own, as soon as the user opens another file.
`adopt_shared_settings` (`src/state.rs:4192`) copies them again to a file opened later.

- Way A: leave the scene (put the user's values back) before the file-switch Effect saves, so the
  scene ends whenever the open file changes.
- Way B: keep the scene's values out of the live signals and apply them where they are read, as the
  annotation play setting does (section 5.2). That covers playback, but the picture is drawn from
  the live signals in many places.

### 4.5 Gain held in two fields

`gain.db` is the gain for the current HFR state and `gain.db_stash` the gain for the other one.
Every way of turning HFR on or off swaps them (`swap_gains` in `src/state.rs`), also a species or an
annotation that turns it on for its band. `FileSettings` stores them the other way
round, fixed as HFR off and HFR on (`src/state.rs:92` to `:103`). A scene's `hear.gain.db` has to be
written after HFR is set, into whichever field is active then. While listening, the same slider
sets `gain.live_db` instead, and the switch sets `gain.live_on` (`src/components/hearing_bar.rs`).

### 4.6 Recording units and screen units

- Converted by a time-expansion correction (`src/te_correction.rs:661` to `:739`): the vertical range,
  the scroll position, the selection, the playhead, bookmarks, the HFR band and its override layers,
  the notch bands, the noise floor, and the band-pass edges when Locked. An annotation's HET
  `freq_hz` is converted too (`src/te_correction.rs:156`).
- The HET carrier, `transform.het_frequency`, is one setting for the whole app. `set_time_expansion`
  converts it (`src/te_correction.rs:580`) only when the user makes, changes or removes the
  correction in the Info panel, the file is the current file, and the carrier's Auto is off. The
  converted carrier is kept between 0 and the new Nyquist frequency. Opening a file that has a saved
  correction (`apply_saved`) leaves the carrier as it is, because the user may have tuned the
  carrier on another file. With Auto on, the carrier is set again from the converted HFR band
  (`src/components/mode_button.rs:113`). A scene in recording units (draft rule 5) needs its
  carrier converted, as the annotation play setting already is.
- In Hz of the recording but not converted: `het_comb_spacing`, the comb's `width_hz` and
  `edge_hz`, `voice.settings`, `resonator.bandwidth_hz` while its Auto is off, and the lowest bat
  frequency (the app-wide one and the per-file one).
- In Hz of the sound heard, so a correction should leave them: `het_cutoff` (the range either side
  of a carrier), the comb's `heard_lo_hz` and `step_hz`, `ps_offset_hz`.
- In screen units: `view.zoom_level` is pixels per spectrogram column, and a column's length in
  seconds depends on the FFT setting and the file's rate; how much time is in view also depends on
  the canvas width. 3D tilt and height, the playhead position, and the MP4 "Match canvas" resolution
  also depend on the screen. Storing `show.time_secs: [start, end]` and working out zoom and scroll
  from the canvas width on apply avoids storing screen units.
- Limited by the file: `spect.range_db` cannot exceed the file's bit depth (`src/state.rs:3982`).

### 4.7 The mode popup must not set the mode

The HET, TE, PS and ZC popup builds its rows from a Memo of the mode
(`src/components/mode_settings.rs:61`). Writing `playback.mode`, even with the same value, rebuilds
the popup and ends a slider drag (`src/components/mode_settings.rs:4` to `:7`). An apply that runs
while the popup is open should write the mode only when it changes, or close the popup first
(`panels.layer_panel_open`). The values of other modes can be written without touching the mode.

### 4.8 Channels whose meaning depends on the file

`viewmode.channel_view` is one value for every file; each file resolves it for its own channels
(`src/channel_choice.rs:4` to `:7`). `Pair(5, 6)` on a 2-channel file falls back to another view, and
"Diff (L-R)" is offered only for 2-channel files. The choice also changes the picture and the
channels call detection and the classifiers read, whose results are kept per channel choice
(`src/channel_choice.rs:31`). A scene for a file with 8 channels may need `hear.channels` and a
note of the channel count it was made for, to tell when it does not fit.

### 4.9 Values for modes that are not in use

TE factor, PS factor, ZC division, the HET values and the pitch shift and time expansion added to
each mode are all held at once (`src/after_mode.rs:48`). The draft's `factor` and `then` hold one
mode's values. A scene that states `mode: time_expansion` leaves the PS factor as it was, which is
draft rule 1. `then` has to be read as the values for the scene's mode, since each mode has its own.

### 4.10 Setters with side effects

Several setters do more than set their field. A scene applied through them changes more than it
states:

- `annotations.visible` off clears the annotation selection and any edit (`src/overlays.rs:269`).
- `bat_book_menu::set_open` can open the species menu (`src/components/bat_book_menu.rs:271`).
- `channel_choice::set` clears tile caches and tells the classifiers (`src/channel_choice.rs:120`).
- Entering and leaving ZC swaps three display switches (Effect C, `src/components/mode_button.rs:417`).
- The PASS quality, band count and dB controls switch Auto to On; the Gain slider sets Manual; the
  Noise switches run Detect or Learn first (`src/components/noise_button.rs:257`, `:269`).
- The controls for 3D, FFT Size, Smear, the Wave view, "Waveform below", the picture-in-picture
  boxes, the source layers' "Sharpen when zoomed in" and the playhead position write localStorage. A scene applied
  through them would replace the user's saved preferences (`src/view_3d.rs:447`,
  `PipBox::set_shown` in `src/pip/mod.rs`).
- Turning on the source layers downloads their model (55 MB) when it is not on the device. Turning
  on the Latent space or the Line drawing box downloads nothing: the box shows a "Download BirdNET"
  or a "Download BirdNET+ V3.0" button.
- Every field read by `track_replay_params` (`src/state.rs:4289`) restarts playback while it plays
  (`src/components/app.rs:313`).

### 4.11 Effects that run inside one component

Effects A, B, B2, B3, C and D are created in the `ModeRadioGroup` component
(`src/components/mode_button.rs:335`), mounted in the Hearing bar (`src/components/hearing_bar.rs:629`)
and the phone Hear sheet (`src/components/hear_sheet.rs:80`). The Hearing bar mounts one of the two,
by `status.is_mobile` (`src/components/hearing_bar.rs:644`), and the Hear sheet is mounted while
closed. The Hearing bar is shown only while a file or timeline is open (`src/components/app.rs:1982`).
So the Effects run once while a file is open, and not at all with no file open: an apply with no
file open leaves the band-pass and the Auto values underived until a file opens.

### 4.12 Export settings that copy view settings

`export.video_annotations` and `export.video_freq_range` do for the MP4 picture what
`annotations.visible` and the view's frequency range do on screen. In the draft these become an
action's own `show.annotations` and `show.freq_hz`, which removes the copies.

## 5. What applying a scene would have to do

### 5.1 Order

This order comes from reading the code. The Effects' timing was read, not run: a Leptos Effect
runs after the code that wrote its inputs, so a value written straight after the HFR band can be
overwritten by Effects B, B2, B3 or D afterwards.

1. **The file or timeline.** The file-switch Effect restores the incoming file's gain, noise and
   band-pass settings (`src/components/app.rs:1104`), its HFR band (`:1006`) and its scroll
   (`:1047`), and another Effect loads its frequency range (`:598`). Anything set before the switch
   is overwritten.
2. **Close the mode popup** (`panels.layer_panel_open`), see 4.7.
3. **Channels**, with `channel_choice::set` (`src/channel_choice.rs:120`). Auto gain's peak and the
   detection results shown are kept per channel choice, so channels come before gain and overlays.
4. **Annotation visibility, the annotation selection, the Bat book species and the time selection.** Hiding annotations
   clears the annotation selection (`src/overlays.rs:269`), and a change of the annotation selection
   pushes or pops the annotation band over the HFR band when "Set HFR band from > Annotation" is
   ticked (`src/components/app.rs:577`). Choosing Bat book species pushes or pops the Bat book band
   the same way (`src/components/bat_book_menu.rs:171`, `:948`). All three have to come before the
   band, or they change it afterwards. The time selection (`interaction.selection`) is restored per file at
   `src/components/app.rs:936`, and its band tunes HET when it is played
   (`src/audio/playback.rs:871`).
5. **The HFR band**, then **HFR on or off**. Call `toggle_hfr` (`src/state.rs:5155`) only when the
   state differs, because it also swaps the gain and sets the mode and PASS. Then
   `sync_focus_outputs` (`src/state.rs:5222`).
6. **Auto switches of HET, TE and PS**, then their values. Values whose Auto stays on are
   recomputed by Effects B, B2 and B3; `turn_auto_on` (`src/components/mode_button.rs:143`)
   computes one at once.
7. **The mode** (`playback.mode`), after HFR, since `toggle_hfr` sets it. Effect C then swaps the
   display switches for ZC, so XForm settings come after the mode.
8. **The pitch shift and time expansion added to the mode** (`transform.after`).
9. **PASS mode and Follow or Locked**, then quality, band count and dB values. In Auto, Effect D
   rewrites them (`src/components/mode_button.rs:499`).
10. **Gain mode** with `set_gain_mode` (`src/state.rs:5133`), then `gain.db`, after HFR (4.5).
11. **Noise switches and strength.**
12. **The main view**, then the frequency range, then zoom, then scroll: the Effect at
    `src/components/app.rs:502` clamps the scroll for the zoom in force. The 3D switch can come at any
    point, because the 3D picture shows only when the switch is on and the view allows it
    (`src/view_3d.rs:139`).
13. **Picture settings**: colours, levels, FFT, Smear, "Waveform below", the picture-in-picture
    boxes; XForm on (`enable_xform`, `src/components/app.rs:2341`) before its rows.
14. **The other overlays.** Turning the Bat book on can open its species menu (4.10).

Fields in `track_replay_params` (`src/state.rs:4289`) restart playback each time one changes while
playing. An apply that runs during playback restarts it; `schedule_replay_live` waits about 80 ms
for more changes before it restarts.

### 5.2 Functions that already set or restore several settings at once

- **`FileSettings::from_state` and `apply_to_state`** (`src/state.rs:93`, `:100`). Save and restore
  the per-file hear settings: gain, notch, noise reduction and the band-pass and EQ. They read
  and write each field through its setting table entry, listed in
  `src/setting_table/file_fields.rs`. They save the gain in a fixed HFR orientation and write it
  back for the HFR state in force, with the user's PASS mode kept in the focus stack while HFR is
  on. `apply_to_state` writes every field, also a value the app already holds. The nearest thing
  to a `hear` snapshot.
- **The file-switch Effect** (`src/components/app.rs:850` to `:1133`). Saves the outgoing file's
  settings to it and its linked files, then restores the incoming file's: selection, HFR band
  (override layers cleared), scroll, view history, bookmarks and `FileSettings`. Stops playback
  unless the files share the playhead. A restore with a fixed order that a scene's apply would
  have to run after.
- **`AppState::adopt_shared_settings`** (`src/state.rs:4192`). Copies the shared settings from a
  loaded relative to a newly added file, setting by setting, by `scope::share_members`.
- **The focus stack's snapshot** (`src/focus_stack.rs:286`, `:292`). `focus_selections` and
  `set_focus_selections` save and restore the user band and the override layers and leave HFR on
  or off alone. `push_override` and `pop_override` (`src/focus_stack.rs:255`, `:271`) put a band
  over the user's and take it off again, back to the band below; `push_bat_book_ff` and
  `pop_bat_book_ff` (`src/state.rs:4960`, `:4993`) add turning HFR, the mode and PASS on and off.
  The closest existing model of applying and leaving.
- **`toggle_hfr`** (`src/state.rs:5155`). Saves the mode and PASS mode when HFR turns off and puts
  them back when it turns on, and swaps the two gains. Apply and leave for three settings.
- **The annotation's "Play with" setting** (`src/audio/playback.rs:703`, `:836` to `:893`).
  `play_item` stops playback and plays the annotation's range with `PlaySetting` laid over the
  app's settings at the moment the playback parameters are made. No setting is written, so
  nothing has to be restored; a restart during that playback keeps the setting
  (`src/audio/playback.rs:453`). This is draft 5.7's "scene over the user's settings" for one
  mode and one value.
- **Playing 1:1 in a multi-mode selection** (`play_in_mode` in `src/components/play_buttons.rs`).
  Turns HFR off for one play and an Effect turns it on again when playback stops. The draft's Play
  action, "put back what was there when playback ends", for one setting.
- **Mode Reset and Auto** (`src/components/mode_reset.rs:41`, `src/components/mode_button.rs:143`).
  `reset` puts all of one mode's settings back to their defaults, and `is_default`
  (`src/components/mode_reset.rs:16`) says whether they are. A per-mode default set already
  written down in code.
- **The HFR tutorial** (`src/components/hfr_tour.rs:238`). `start_tour` closes menus, folds the
  sidebars on phones, stops playback and leaves the Chromagram for the Spectrogram. It restores
  nothing afterwards.
- **The time-expansion correction** (`src/te_correction.rs:661`). `convert_current_file_signals`
  converts every live value that is in the recording's seconds or Hz. The list a scene's
  conversion (draft rule 5) has to match.
- **The View menu's Reset** (`src/components/view_button.rs:765`). Sets the spectrogram's gain,
  floor, range, Auto range and contrast back to their defaults in one press.

### 5.3 What this means for the draft

`track_replay_params` (`src/state.rs:4289`) and `FileSettings` (`src/state.rs:69`) already list
most of what `hear` needs. The setting table (`src/setting_table`) lists both `show` and `hear`.
The draft's keys that need something the app cannot do yet:

| Draft key | What the app has |
|---|---|
| `show.overview: none` | no setting hides the overview strip |
| `hear.with_direct` | no way to play 1:1 and another mode at the same time |
