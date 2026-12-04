# Syncing settings through Google Drive (sketch)

Status: proposal, nothing built yet. Written 2026-12-04.

## Goal

Share a person's preferences, such as favourite species, between their devices
through the Google Drive copies that already sync projects and annotations.
Settings tied to one device, and anything promised to stay on the device, never
leave it.

## Rule: sync only what is listed

Each key in `settings::keys` is put in one of two lists:

- `SYNCED`: uploaded to Drive and applied on other devices.
- `DEVICE_ONLY`: never uploaded, exported or written into recordings.

A unit test fails if a key is in neither list or in both. A new setting then
has to be classified before it can ship, and the safe mistake is "device only".

## Proposed lists

**Synced** (the person's preferences, the same on every device):

| Key | What it is |
|---|---|
| `BAT_BOOK_FAVOURITES` | Favourite species |
| `BAT_BOOK_REGION`, `BAT_BOOK_MODE` | Bat book region and view |
| `FIND_SAVED`, `FIND_PREVIEW_MODE` | Saved searches in Find recordings |
| `XC_NAMES_LANGUAGE` | Language for species names |
| `LOWEST_BAT_HZ`, `SHIELD_STYLE` | Display choices |
| `WAVE_MODE`, `WAVE_OVERLAY_LR`, `WAVE_LANES_SHARED` | Waveform layout |
| `EXPORT_WAV_DEPTH`, `EXPORT_NORMALIZE`, `EXPORT_VIDEO_CROP`, `EXPORT_VIDEO_FREQ_RANGE`, `EXPORT_VIDEO_ANNOTATIONS` | Export choices |
| `DENOISE_STRENGTH`, `SCORE_STRIPS`, `CLASSIFIER_STEP`, `CALL_DETECTION_FOLDS`, `BIRD_BOXES`, `A2O_ADD_SECS` | Analysis choices |
| `oversample_annota_annotator`, `oversample_annota_license` | Annotator name and licence (move these into `keys` first) |
| `HFR_NUDGE_ENABLED`, `GAIN_NUDGE_ENABLED` | Recording hints on or off |

**Device only:**

| Key | Why |
|---|---|
| `HOME_WIFI` | Privacy zone Wi-Fi names. The Play Console location declaration says they never leave the device |
| `GPS_ENABLED`, `DEVICE_MODEL` | Opt-ins to put location or phone model in recordings. Each device should ask for itself |
| `XC_WEB_API_KEY` | A credential |
| `MIC_BIT_DEPTHS`, `MIC_BIT_DEPTH_OVERRIDES`, `MIC_CHANNEL_MODE`, `MIC_CHANNEL_PICKS` | Describe this device's microphones |
| `BG_AUDIO_HINT_DISMISSED`, `NOTIF_PERM_ASKED`, `NOTIF_HIDDEN_NOTICE_DISMISSED` | Android permission and notice state for this device |
| `SHOW_STATUS_BAR`, `oversample_page_zoom`, `FIND_FAV_FOLDED`, fold states | Depend on screen size |
| `XC_USE_PROXY`, `XC_API_BASE_OVERRIDE`, `FIND_ADMIN_TOOLS` | Network or developer settings |
| `oversample_drive_*` | Drive sync's own bookkeeping |

Open question: should `XC_USE_PROXY` and the nudges sync? Either is harmless.

## How it would work

- One Drive file of a new kind, `settings`, holding a JSON map of key to
  `{ value, changed }`, where `changed` is when that key was last set.
- `settings::set_raw` (and the typed setters built on it) record `changed` for a
  synced key and queue the `settings` file with the existing upload rules
  (5 s after the last change, compare revisions before replacing).
- Merging is per key: the newer `changed` wins. Two devices changing different
  settings never overwrite each other.
- Applying: `AppState` reads settings once at start. The simplest first version
  applies downloaded values to `localStorage` and to the matching signals for
  the few settings with live UI (favourites, saved searches). The rest take
  effect at the next start.
- A key moved from synced to device only stays in the Drive file but is ignored
  on download.

## Limits

- Android does not offer Google Drive sign-in yet, so phones are left out until
  it does.
