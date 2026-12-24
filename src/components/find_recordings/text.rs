//! The dialog's strings, and the helpers that build text from them.

use crate::fetch_progress::Progress;
use crate::search_client::{
    self as search, AdminItem, AdminList, QualityTag, RecSort, RecordingItem, SearchError, GROUPS,
    RETIRED_GROUPS,
};

use super::load::{LoadStage, LoadStatus};

pub(super) const TITLE: &str = "Recordings library";
pub(super) const SEARCH_PLACEHOLDER: &str =
    "Species name in any language, or a link to a recording";
/// The search box's tooltip: the sites whose links it takes.
pub(super) const SEARCH_TIP: &str = "Links from Xeno-canto, Wikimedia Commons, Wikipedia, A2O, iNaturalist, observation.org or GBIF";
/// For screens too narrow for [`SEARCH_PLACEHOLDER`].
pub(super) const SEARCH_PLACEHOLDER_SHORT: &str = "Species name or link";
pub(super) const ALL_SPECIES: &str = "All species";
/// The Where menu: its label, its first entry (no place filter), the point entries,
/// and the labels of its two groups of countries.
pub(super) const WHERE_LABEL: &str = "Where";
pub(super) const NEAR_ANYWHERE: &str = "Anywhere";
pub(super) const NEAR_ME: &str = "Near me";
pub(super) const NEAR_FILE: &str = "Near the current recording";
/// "Near the current recording", disabled, when it cannot be used.
pub(super) const NEAR_FILE_NO_LOCATION: &str = "Near the current recording (no GPS location)";
pub(super) const NEAR_FILE_NONE_OPEN: &str = "Near the current recording (no recording open)";
/// Opens the map.
pub(super) const NEAR_MAP_CHOOSE: &str = "Choose on a map\u{2026}";
pub(super) const COUNTRY_GROUP_FAVOURITES: &str = "Favourite countries";
pub(super) const ALL_COUNTRIES: &str = "All countries";
pub(super) const LOCATING: &str = "Finding your location\u{2026}";
/// The "within" entry for the point's whole country, disabled: while the place
/// is being found, and when it is in no country.
pub(super) const WHOLE_COUNTRY: &str = "Whole country";
pub(super) const WHOLE_COUNTRY_NONE: &str = "Whole country (no country found at this place)";
pub(super) const UNAVAILABLE: &str =
    "Species search is unavailable: the search server cannot be reached or is out of date.";
pub(super) const INDEXING: &str =
    "Incomplete results. The search server is adding {sources} recordings, which can take hours.";
pub(super) const NO_SPECIES_MATCH: &str = "No species match \u{201C}{query}\u{201D}.";
pub(super) const NO_RECORDINGS_SPECIES: &str = "No recordings of this species found on {sources}.";
pub(super) const NO_RECORDINGS_FILTERS: &str = "No recordings match the filters above.";
pub(super) const CLEAR_FILTERS: &str = "Clear filters";
pub(super) const LOCATION_DENIED: &str =
    "Location access denied. Where menu set to \u{201C}Anywhere\u{201D}.";
pub(super) const LOCATION_FAILED: &str = "Could not find your location: {reason}. Where menu set to \u{201C}Anywhere\u{201D}. Choose \u{201C}Near me\u{201D} to try again.";
pub(super) const TRUNCATED: &str =
    "Only the nearest recordings within {km} km are listed (search limit: about 5,000 recordings).";
pub(super) const APPROX_TIP: &str =
    "Approximate count. It may include some recordings outside the {km} km radius.";
pub(super) const LOAD_FAILED: &str = "Could not load recording: {name} ({reason})";
/// End of a list that has more pages: "100 of 848 species".
pub(super) const SHOWN_OF: &str = "{shown} of {total}";
/// When the server only estimated the total.
pub(super) const SHOWN_OF_ABOUT: &str = "{shown} of about {total}";
pub(super) const LOADING_MORE: &str = "Loading more\u{2026}";
pub(super) const MORE_FAILED: &str = "Couldn't load more: {reason}";
pub(super) const TRY_AGAIN: &str = "Try again";
// The random buttons (`random.rs`).
pub(super) const RANDOM_SPECIES: &str = "Random species";
pub(super) const RANDOM_SPECIES_TIP: &str =
    "Clear the search and open a random species that matches the filters";
pub(super) const RANDOM_RECORDING: &str = "Random recording";
pub(super) const RANDOM_RECORDING_TIP: &str = "Play a random recording from this list";
/// Over the first row of the recordings, or of the species list, after a random button.
pub(super) const RANDOM_PICK: &str = "Random pick";
pub(super) const RANDOM_NO_SPECIES: &str = "No species with recordings match the filters above.";
pub(super) const RANDOM_SPECIES_FAILED: &str = "Could not choose a random species: {reason}";
pub(super) const RANDOM_RECORDING_FAILED: &str = "Could not choose a random recording: {reason}";
pub(super) const RATE_LABEL: &str = "Sample rate";
pub(super) const RATE_ANY: &str = "Any";
/// The Source filter: its label, and its value (and first entry) with every source.
pub(super) const SOURCE_LABEL: &str = "Source";
pub(super) const ALL_SOURCES: &str = "All sources";
/// The Source filter's entry for the synthesizers (`synth.rs`), after the sources.
pub(super) const SYNTHS: &str = "Synths";

/// The Source filter's value with some of the sources listed chosen: "2 of 5 sources".
pub(super) fn sources_chosen(n: usize, of: usize) -> String {
    format!("{n} of {of} sources")
}

/// The two quality orders, in the menu of the Quality heading. The first is the
/// default: one order over every source, from the source's grade and the search
/// server's own checks of the audio (`best` on the server). The second groups the
/// recordings by source, each by its own grade (`source_grade`).
pub(super) const SORT_BEST: &str = "Adjusted grades";
pub(super) const SORT_BEST_NOTE: &str = "Checked for common issues";
pub(super) const SORT_SOURCE_GRADE: &str = "By source, then grade";
/// The Quality heading's tooltip, when it opens that menu.
pub(super) const QUALITY_SORT_TIP: &str = "Sort: adjusted grades, or by source and grade";
/// A sample-rate menu entry: "96 kHz or more".
pub(super) const RATE_OPTION: &str = "{khz} kHz or more";
/// Under the recordings heading when the sample-rate filter is on.
pub(super) const NO_RATE_NOTE: &str = "Left out: {count} with an unknown sample rate ({sources}).";
/// Before the sort buttons on a phone, where the column headings are hidden.
pub(super) const SORT_BY: &str = "Sort by";
pub(super) const LIST_HEAD_SPECIES: &str = "Species";
/// Over the file type of each recording ("WAV"), or a piano for a synthesizer's sound.
pub(super) const TYPE_HEADING: &str = "Type";
pub(super) const LIST_HEAD_COUNT: &str = "Recordings";
pub(super) const NO_RECORDINGS_HEADING: &str = "Species with no recordings";
pub(super) const LOAD_WIKI_PAGE: &str = "List the audio files of this Wikipedia page";
pub(super) const SOUNDSCAPES: &str = "Soundscapes";
/// Under the Soundscapes heading: the word is Xeno-canto's category name, which a new
/// user may not know. The table has no species column; the recordings a source filed
/// under a plant or a fungus, which are listed only here, show that name above their row.
pub(super) const SOUNDSCAPES_NOTE: &str = "Recordings of the sound of a place. A name above a row is the plant or fungus the recording was filed under.";
pub(super) const NO_SOUNDSCAPES: &str = "No soundscape recordings found on {sources}.";
pub(super) const ALL_RECORDINGS: &str = "All recordings";
pub(super) const XC_BROWSER: &str = "Explore Xeno-canto";
pub(super) const COMMONS_BROWSER: &str = "Search Wikimedia Commons";
pub(super) const PREVIEW_PLAY: &str = "Play preview";
pub(super) const PREVIEW_STOP: &str = "Stop preview";
pub(super) const PREVIEW_LOADING: &str = "Loading preview. Click to stop.";
pub(super) const PREVIEW_RETRY: &str = "Could not play preview. Click to try again.";
pub(super) const PREVIEW_FAILED: &str = "Could not play preview: {name} ({reason})";
/// The player bar's strip, for screen readers.
pub(super) const STRIP_LABEL: &str = "Playback position";
/// The mode buttons of a downloaded (ultrasonic) preview, and their tooltips. The
/// names are the main player's.
pub(super) const MODE_GROUP_LABEL: &str = "Playback mode";
pub(super) const MODE_NORMAL: &str = "1:1";
pub(super) const MODE_PS: &str = "Pitch shift \u{00F7}{factor}";
pub(super) const MODE_TE: &str = "Time expansion \u{00D7}{factor}";
pub(super) const MODE_NORMAL_TIP: &str =
    "Original speed and pitch. Most bat calls are above human hearing.";
pub(super) const MODE_PS_TIP: &str =
    "Same length as the recording. The division is set by the sample rate.";
pub(super) const MODE_TE_TIP: &str = "8 times slower, so every frequency is divided by 8.";
/// In the strip's place while an ultrasonic recording downloads (the amount
/// follows), then while it is decoded.
pub(super) const DOWNLOADING_WHOLE: &str = "Downloading whole file";
pub(super) const DECODING: &str = "Decoding";
/// While a synthesizer makes the sound of a preview.
pub(super) const MAKING_SOUND: &str = "Making the sound";
/// In the strip's place for a recording too large to download for a preview.
pub(super) const TOO_LONG: &str = "Too long to preview. Load opens the whole recording.";
/// The status line above the footer while a recording loads, then the amount after it.
pub(super) const STATUS_DOWNLOADING: &str = "Downloading recording: {name}";
pub(super) const STATUS_MAKING: &str = "Making the sound: {name}\u{2026}";
pub(super) const STATUS_OPENING: &str = "Opening recording: {name}\u{2026}";
/// A pasted Wikimedia Commons or A2O link, whose loading reports no stages.
pub(super) const STATUS_LINK: &str = "Loading {kind}\u{2026}";
pub(super) const SYNTH_FAILED: &str = "Could not make the sound: {name} ({reason})";

/// A synthesizer's line under a species' heading, its tooltip, and its Options dialog.
/// The button that makes the sound and plays it.
pub(super) const SYNTH_PLAY: &str = "Play synth";
pub(super) const SYNTH_STOP: &str = "Stop";
pub(super) const SYNTH_RETRY: &str = "Retry";
pub(super) const BATSUNE_NOTE: &str = "Physics-based model of the bat\u{2019}s voice";
pub(super) const DREAM_CONFIDENCE: &str = "{percent}% confidence";
/// Below 50%.
pub(super) const DREAM_LOW_CONFIDENCE: &str = "low confidence ({percent}%)";
pub(super) const DREAM_TIP: &str =
    "BirdNET+ V3.0\u{2019}s confidence that it hears this species: {percent}%";
pub(super) const OPTIONS: &str = "Options";
/// The Options button for screen readers, and the title of the dialog. It names no species:
/// the user can choose another one in the page.
pub(super) const OPTIONS_LABEL: &str = "{synth} options";
pub(super) const OPTIONS_LOADING: &str = "Loading options\u{2026}";
pub(super) const OPTIONS_FAILED: &str = "Could not load the options.";
pub(super) const OPTIONS_OPENING: &str = "Opening {name}\u{2026}";
/// A sound that was made, but does not open as a file: from the page, or a line's Load.
pub(super) const SYNTH_OPEN_FAILED: &str = "Could not open {name} ({reason})";

pub(super) const AMOUNT_OF: &str = "({received} of {total})";
pub(super) const AMOUNT_SO_FAR: &str = "({received} so far)";
pub(super) const LOAD: &str = "Load";
/// The Load button after the download, while the file is decoded.
pub(super) const LOAD_OPENING: &str = "Opening";

pub(super) const FAVOURITE_SPECIES: &str = "Favourite species";
/// After the Favourite species heading when some favourites have no recordings under
/// the filters: "2 of 5 filtered out".
pub(super) const FAVOURITES_FILTERED: &str = "{n} of {total} filtered out";
/// The right pane for a pasted observation link, when the search server has none of
/// its recordings ({record}: observation, or occurrence for GBIF), or cannot look it up.
pub(super) const OBS_NOT_INDEXED: &str = "The search server has no recordings from this {record}.";
pub(super) const OBS_UNSUPPORTED: &str =
    "Observation links are unavailable: the search server cannot be reached or is out of date.";
/// Under the observation's heading: its page on its own site ("Open on iNaturalist").
pub(super) const OBS_OPEN: &str = "Open on {site}";
/// A preview or Load the server refused for now (HTTP 429), the same for every source.
pub(super) const PREVIEW_TOO_MANY: &str = "Could not play preview: too many downloads. {retry}";
pub(super) const LOAD_TOO_MANY: &str = "Could not load recording: too many downloads. {retry}";
/// A preview or Load refused because Oversample's server has reached its download limit
/// for the source (iNaturalist, Xeno-canto, ...), for all users together.
pub(super) const PREVIEW_DOWNLOAD_LIMIT: &str =
    "Could not play preview: Oversample's server has reached its download limit for {source}. {retry}";
pub(super) const LOAD_DOWNLOAD_LIMIT: &str =
    "Could not load recording: Oversample's server has reached its download limit for {source}. {retry}";
pub(super) const RETRY_IN: &str = "Try again in {wait}.";
pub(super) const RETRY_SOON: &str = "Try again in a few seconds.";

/// "Try again in 6 seconds.", "in 61 minutes." (minutes up to 2 hours), "in 3 hours.",
/// rounded up; in a few seconds when the server did not say.
pub(crate) fn retry_text(secs: Option<u64>) -> String {
    let Some(secs) = secs else {
        return RETRY_SOON.to_string();
    };
    let secs = secs.max(1);
    let wait = if secs < 60 {
        plural(secs, "second", "seconds")
    } else if secs <= 2 * 3600 {
        plural(secs.div_ceil(60), "minute", "minutes")
    } else {
        plural(secs.div_ceil(3600), "hour", "hours")
    };
    fill(RETRY_IN, &[("wait", &wait)])
}
pub(super) const ADD_FAVOURITE: &str = "Add to favourites";
pub(super) const REMOVE_FAVOURITE: &str = "Remove from favourites";
/// The star after the Where menu while it is set to a country.
pub(super) const ADD_COUNTRY_FAVOURITE: &str = "Add {country} to favourites";
pub(super) const REMOVE_COUNTRY_FAVOURITE: &str = "Remove {country} from favourites";
pub(super) const SAVED_SEARCHES: &str = "Saved searches";
pub(super) const SAVE_SEARCH: &str = "Save search";
/// The Save search button when the search is already in Saved searches.
pub(super) const SEARCH_SAVED: &str = "Search saved";
pub(super) const REMOVE_SAVED_SEARCH: &str = "Remove saved search";
/// Shown when a saved search set to "Near the current recording" is applied.
pub(super) const APPLIED_NO_FILE_OPEN: &str = "Could not use \u{201C}Near the current recording\u{201D}: no recording is open. Where menu set to \u{201C}Anywhere\u{201D}; the rest of the saved search is applied.";
pub(super) const APPLIED_FILE_NO_GPS: &str = "Could not use \u{201C}Near the current recording\u{201D}: the open recording has no GPS position. Where menu set to \u{201C}Anywhere\u{201D}; the rest of the saved search is applied.";
// Parts of a saved search's name, joined with " · ".
pub(super) const NAME_NEAR_ME: &str = "Within {km} km of me";
/// Near me and the whole country. The country is not named, since the device is
/// located again when the search is applied.
pub(super) const NAME_COUNTRY_OF_ME: &str = "Country where I am";
pub(super) const NAME_NEAR_FILE: &str = "Within {km} km of current recording";
pub(super) const NAME_COUNTRY_OF_FILE: &str = "Country of current recording";
pub(super) const NAME_NEAR_POINT: &str = "Within {km} km of {point}";
pub(super) const NAME_WITHIN_COUNTRY: &str = "Within {country}";
pub(super) const NAME_SPECIES_BY_NAME: &str = "Sorted by scientific name";

// Site admins only (`admin.rs`).
/// On a result row's second line, and on the rows of Likely talking and Silent or faint.
pub(super) const HIDE: &str = "Hide from search";
/// On a row of the Hidden recordings list.
pub(super) const UNHIDE: &str = "Show in search again";
pub(super) const HIDE_FAILED: &str = "Could not hide: {reason}";
pub(super) const UNHIDE_FAILED: &str = "Could not show in search again: {reason}";
/// On the rows of Likely talking and Silent or faint, beside "Hide from search": takes a
/// recording off both lists without hiding it, for a false alarm.
pub(super) const REMOVE_FROM_LIST: &str = "Remove from list";
/// On such a row after Remove from list, with Undo, until the list is opened again.
pub(super) const REMOVED_FROM_LIST: &str = "Removed from this list";
pub(super) const UNDO: &str = "Undo";
pub(super) const REMOVE_FAILED: &str = "Could not remove from list: {reason}";
/// Undo after Remove from list failed.
pub(super) const RESTORE_FAILED: &str = "Could not put back on list: {reason}";
/// The vote on a row (`votes.rs`): its two buttons, the number between them, and the
/// name of the three for screen readers.
pub(super) const VOTE_UP: &str = "Move up in search";
pub(super) const VOTE_DOWN: &str = "Move down in search";
pub(super) const VOTE_TIP: &str = "Admin vote. Moves the recording in the \u{201C}Adjusted grades\u{201D} order the next time the list loads.";
pub(super) const VOTE_LABEL: &str = "Admin vote";
pub(super) const VOTE_FAILED: &str = "Could not save the vote: {reason}";
/// The {reason} of the errors above.
pub(super) const ADMIN_SIGNED_OUT: &str = "not signed in to Google";
pub(super) const ADMIN_NOT_ADMIN: &str = "this Google account is not a site admin";
pub(super) const ADMIN_NOT_FOUND: &str = "recording not found on the search server";
/// The server is older than the action (it does not have the action's address).
pub(super) const ADMIN_OUTDATED: &str = "the search server needs an update";
/// Under a species' heading, for admins, when some of its recordings are hidden.
pub(super) const SHOW_HIDDEN: &str = "Show hidden recordings ({count})";
/// The left pane's row and the right pane's heading.
pub(super) const HIDDEN_RECORDINGS: &str = "Hidden recordings";
/// Under the heading: "12 recordings, most recently hidden first".
pub(super) const HIDDEN_COUNT: &str = "{count}, most recently hidden first";
/// The server lists 500 at most.
pub(super) const HIDDEN_COUNT_CAPPED: &str = "The {count} most recently hidden recordings";
pub(super) const HIDDEN_NONE: &str = "No recordings are hidden.";
pub(super) const HIDDEN_LIST_FAILED: &str = "Could not list hidden recordings: {reason}";
/// Before "Show in search again" on a hidden row. The date is in the rows' date format.
pub(super) const HIDDEN_ON_BY: &str = "Hidden {date} by {who}";
pub(super) const HIDDEN_ON: &str = "Hidden {date}";
pub(super) const HIDDEN_BY: &str = "Hidden by {who}";
/// The left pane's rows and the right pane's headings of the two lists for finding
/// recordings to hide.
pub(super) const LIKELY_TALKING: &str = "Likely talking";
pub(super) const SILENT: &str = "Silent or faint";
/// Under the headings: "12 recordings, most speech first". The server lists 500 at most.
pub(super) const TALKING_COUNT: &str = "{count}, most speech first";
pub(super) const TALKING_COUNT_CAPPED: &str = "The {count} recordings with the most speech";
/// The server orders the list by peak level, lowest first.
pub(super) const SILENT_COUNT: &str = "{count}, lowest peak level first";
pub(super) const SILENT_COUNT_CAPPED: &str =
    "The {count} recordings with the lowest peak level, lowest first";
pub(super) const REVIEW_NONE: &str = "No recordings in this list.";
/// {list} is the heading: "Likely talking" or "Silent or faint".
pub(super) const REVIEW_LIST_FAILED: &str = "Could not load the {list} list: {reason}";
/// Before "Hide from search" on a row of Likely talking.
pub(super) const TALKING_SHARE: &str = "Talking for {percent}% of the recording";
/// Before "Hide from search" on a row of Silent: every sample is silent, or the
/// recording has faint noise and nothing else (see [`FAINT_TIP`]). "Very quiet" is from
/// servers before 2026-12-04.
pub(super) const LEVEL_NONE: &str = "No sound";
pub(super) const LEVEL_FAINT: &str = "Faint noise only";
pub(super) const LEVEL_QUIET: &str = "Very quiet";
/// The rule behind "Faint noise only", in the Silent or faint row's and the quality tag's
/// tooltips.
pub(super) const FAINT_TIP: &str = "Loudest point below \u{2212}40\u{00A0}dBFS and less than 15\u{00A0}dB above the level of the quietest tenth of the recording; fewer than 3 bat calls detected.";

/// After the sample rate on a row: a speech-bubble icon when a person talks in at least
/// half of the recording.
pub(super) const VOICE_TIP: &str = "Speech detected for at least half of the recording.";
pub(super) const VOICE_LABEL: &str = "Contains speech";

// Admins only: the measured quality tag at the end of a row's second line, and its
// tooltip. Better and Worse rows start with the tier; Normal rows show the file only.
pub(super) const TIER_BETTER: &str = "Better:";
pub(super) const TIER_WORSE: &str = "Worse:";
pub(super) const SORTED_ABOVE: &str = "Sorted above other recordings of the same quality grade.";
pub(super) const SORTED_BELOW: &str = "Sorted below other recordings of the same quality grade.";
pub(super) const SORTED_NORMAL: &str = "Sorted by quality grade and date.";
pub(super) const SORTED_LOWER: &str =
    "Sorted a little below other recordings of the same quality grade, and above those marked Worse.";
/// Admins only: the start of the quality tag of a bat recording with a person talking
/// over its calls, before the tier word, since it is not a Worse reason.
pub(super) const VOICE_OVER_CALLS: &str = "voice over bat calls";
pub(super) const VOICE_OVER_CALLS_TIP: &str =
    "Speech for at least half of the recording, with 5 or more bat calls.";

/// How a bat recording was made, at the start of its row's second line, for the
/// methods whose file does not hold the bat's real frequencies at real time. Full
/// spectrum, real-time recordings of audible calls and unknown get no label. "Heterodyne
/// recording" is the file badge's wording, and "×10" the app's way of writing a factor.
pub(super) const METHOD_HETERODYNE: &str = "Heterodyne recording";
pub(super) const METHOD_TIME_EXPANDED: &str = "Time-expanded";
pub(super) const METHOD_TIME_EXPANDED_BY: &str = "Time-expanded \u{00D7}{factor}";
pub(super) const METHOD_FREQUENCY_DIVISION: &str = "Frequency division";
pub(super) const METHOD_DETECTOR_SPEAKER: &str = "Detector loudspeaker";
/// A low-confidence label: the label with a question mark after it ("Heterodyne
/// recording?"). The full sentence is in the tooltip ([`METHOD_GUESS_TIP`]).
pub(super) const METHOD_GUESS: &str = "{label}?";
pub(super) const METHOD_HETERODYNE_TIP: &str = "The frequencies in this file are not the bat's: a heterodyne detector mixed the calls down to an audible tone.";
pub(super) const METHOD_TIME_EXPANDED_TIP: &str = "This file is slowed down by an unknown factor (time expansion), so the bat's call frequencies are higher than the frequencies in the file.";
/// A time-expanded file with a factor and no file rate.
pub(super) const METHOD_TIME_EXPANDED_BY_TIP: &str = "This file is slowed down by a factor of {factor} (time expansion), so the bat's call frequencies are {factor} times the frequencies in the file.";
/// A time-expanded file whose header gives the factor: the row's sample rate is the
/// real one, and Load applies the factor. {stored} is the file's own rate ("38.4 kHz").
pub(super) const METHOD_TIME_EXPANDED_HEADER_TIP: &str = "This file is slowed down by a factor of {factor} (time expansion) and stored at {stored}. The factor is in the file's header, so the sample rate shown is the real one, and Load opens the file at real speed.";
/// The server worked the factor out from the file's rate or the recording's text, at
/// medium or high confidence: the row's rate is the real one, and Load applies the
/// factor ("Corrected for ×10 time expansion" in the Info panel).
pub(super) const METHOD_TIME_EXPANDED_ESTIMATED_TIP: &str = "This file is slowed down by a factor of {factor} (time expansion) and stored at {stored}. The sample rate shown is the real one, and Load opens the file at real speed. The factor was worked out from the file's sample rate or its description.";
/// A guess with a factor: the server's only such rule is a detector model with a
/// time-expansion mode in the recording's device field. Load opens the file at its own
/// rate, and the Info panel offers the correction.
pub(super) const METHOD_TIME_EXPANDED_GUESS_TIP: &str = "This file may be slowed down by a factor of {factor} (time expansion): it was recorded with a detector that has a time-expansion mode. If so, the sample rate shown is the real one. Load opens the file at {stored}; to change the rate, use \u{201C}Correct for \u{00D7}{factor} time expansion\u{201D} in the Info panel.";
pub(super) const METHOD_FREQUENCY_DIVISION_TIP: &str = "The frequencies in this file are the bat's divided by a factor, usually 10, and the calls' harmonics and most of their shape are lost (frequency division or zero crossing detector).";
pub(super) const METHOD_DETECTOR_SPEAKER_TIP: &str = "A phone or other device recorded a bat detector's loudspeaker, so the file has the detector's output (usually heterodyne) and room noise, and its frequencies are not the bat's.";
pub(super) const METHOD_GUESS_TIP: &str = "This label is a guess, from the sound of the recording or from the detector's model name alone.";

/// A recording's method label for its row: the text, whether it is a guess, whether
/// the file is a detector's output (heterodyne, frequency division or a loudspeaker,
/// which the server ranks lower), and the tooltip. None for full spectrum, real-time
/// recordings, unknown, and servers that send no method.
pub(super) struct MethodLabel {
    pub text: String,
    pub guess: bool,
    pub detector: bool,
    pub tip: String,
}

/// The row's sample rate: the rate the recording was made at, in whole kHz. When that
/// rate comes from a guessed time expansion factor, it ends in "?", as the method label
/// does: Load opens the file at its own rate until the user corrects it.
pub(super) fn row_rate_text(item: &RecordingItem) -> Option<String> {
    let khz = (f64::from(item.real_smp()?) / 1000.0).round() as i64;
    let guess = item.estimated_te().is_some() && item.method_is_guess();
    Some(format!("{khz} kHz{}", if guess { "?" } else { "" }))
}

pub(super) fn method_label(item: &RecordingItem) -> Option<MethodLabel> {
    let factor = item
        .te_factor
        .filter(|f| *f > 1.0)
        .map(|f| format!("{}", (f * 10.0).round() / 10.0));
    // The file's own rate, which the row's rate (the real one) differs from.
    let stored = item
        .file_smp()
        .filter(|s| item.real_smp().is_some_and(|r| r != *s))
        .map(crate::format_units::sample_rate_khz);
    let (text, tip, detector) = match item.method.as_deref()? {
        "heterodyne" => (
            METHOD_HETERODYNE.to_string(),
            METHOD_HETERODYNE_TIP.to_string(),
            true,
        ),
        "frequency_division" => (
            METHOD_FREQUENCY_DIVISION.to_string(),
            METHOD_FREQUENCY_DIVISION_TIP.to_string(),
            true,
        ),
        "detector_speaker" => (
            METHOD_DETECTOR_SPEAKER.to_string(),
            METHOD_DETECTOR_SPEAKER_TIP.to_string(),
            true,
        ),
        "time_expansion" => match (&factor, stored.as_deref()) {
            (Some(f), Some(stored)) if item.header_te().is_some() => (
                fill(METHOD_TIME_EXPANDED_BY, &[("factor", f)]),
                fill(
                    METHOD_TIME_EXPANDED_HEADER_TIP,
                    &[("factor", f), ("stored", stored)],
                ),
                false,
            ),
            (Some(f), Some(stored)) if item.method_is_guess() => {
                // The tooltip says it is a guess, and why.
                let label = fill(METHOD_TIME_EXPANDED_BY, &[("factor", f)]);
                return Some(MethodLabel {
                    text: fill(METHOD_GUESS, &[("label", &label)]),
                    guess: true,
                    detector: false,
                    tip: fill(
                        METHOD_TIME_EXPANDED_GUESS_TIP,
                        &[("factor", f), ("stored", stored)],
                    ),
                });
            }
            (Some(f), Some(stored)) => (
                fill(METHOD_TIME_EXPANDED_BY, &[("factor", f)]),
                fill(
                    METHOD_TIME_EXPANDED_ESTIMATED_TIP,
                    &[("factor", f), ("stored", stored)],
                ),
                false,
            ),
            (Some(f), None) => (
                fill(METHOD_TIME_EXPANDED_BY, &[("factor", f)]),
                fill(METHOD_TIME_EXPANDED_BY_TIP, &[("factor", f)]),
                false,
            ),
            (None, _) => (
                METHOD_TIME_EXPANDED.to_string(),
                METHOD_TIME_EXPANDED_TIP.to_string(),
                false,
            ),
        },
        _ => return None,
    };
    let guess = item.method_confidence.as_deref() == Some("low");
    Some(if guess {
        MethodLabel {
            text: fill(METHOD_GUESS, &[("label", &text)]),
            guess,
            detector,
            tip: format!("{tip} {METHOD_GUESS_TIP}"),
        }
    } else {
        MethodLabel {
            text,
            guess,
            detector,
            tip,
        }
    })
}

/// A share (0 to 1) as a whole percent: "67%", "<1%" for a share above 0 that rounds
/// to 0.
fn percent(share: f64) -> String {
    let pct = (share.clamp(0.0, 1.0) * 100.0).round();
    if pct == 0.0 && share > 0.0 {
        "<1%".into()
    } else {
        format!("{pct:.0}%")
    }
}

fn kbps_text(kbps: f64) -> String {
    format!("{:.0}\u{00A0}kbps", kbps.round())
}

fn wsnr_text(db: f64) -> String {
    format!("wSNR {:.0}\u{00A0}dB", db.round())
}

/// The file in a few words: "WAV, 384 kHz" for a lossless file, "MP3 48 kbps" for a
/// lossy one; then the wSNR when `with_snr` and it was measured.
fn file_facts(t: &QualityTag, with_snr: bool) -> Vec<String> {
    let format = t
        .format
        .as_deref()
        .map(str::to_uppercase)
        .filter(|f| !f.is_empty());
    let rate = t.sample_rate.map(crate::format_units::sample_rate_khz);
    let mut out = Vec::new();
    match (t.lossless, format) {
        (Some(false), Some(f)) => out.push(match t.kbps {
            Some(k) => format!("{f} {}", kbps_text(k)),
            None => f,
        }),
        (_, Some(f)) => {
            out.push(f);
            out.extend(rate);
        }
        (_, None) => out.extend(rate),
    }
    if with_snr {
        out.extend(t.wsnr_db.map(wsnr_text));
    }
    out
}

/// What a Worse reason key says on the tag; None for a key this app does not know.
fn reason_text(t: &QualityTag, key: &str) -> Option<String> {
    Some(match key {
        "talking" => "talking".into(),
        "silent" => "no sound".into(),
        "faint" => "faint noise only".into(),
        "quiet" => "very quiet".into(),
        "wind" => format!("wind noise {}", percent(t.wind_share?)),
        "handling" => format!("handling noise {}", percent(t.handling_share?)),
        "clipped" => "clipped".into(),
        "low_bit_rate" => {
            let f = t.format.as_deref().unwrap_or("").to_uppercase();
            format!("{f} {}", kbps_text(t.kbps?)).trim().to_string()
        }
        "low_snr" => wsnr_text(t.wsnr_db?),
        "low_sample_rate" => crate::format_units::sample_rate_khz(t.sample_rate?),
        "heterodyne" => "heterodyne recording".into(),
        "frequency_division" => "frequency division".into(),
        "detector_speaker" => "detector loudspeaker".into(),
        _ => return None,
    })
}

/// Admins only: what a recording-method evidence key says in the tag's tooltip; None
/// for a key this app does not know.
fn evidence_text(key: &str) -> Option<&'static str> {
    Some(match key {
        "header_te" => "time expansion in the file header",
        "remarks" => "the recording's text",
        "speaker" => "a detector's loudspeaker named",
        "het_word" => "the word heterodyne",
        "het_tuned" => "a detector tuned to a frequency",
        "het_detector" => "a heterodyne-only detector named",
        "fd_word" => "frequency division or zero crossing named",
        "te_word" => "time expansion named",
        "te_detector_device" => "a time expansion detector in the device field",
        "fs_word" => "full spectrum named",
        "sound_type" => "a sound type other than echolocation",
        "rate_192k" => "sample rate 192 kHz or more",
        "rate_96k" => "sample rate 96 to 191 kHz",
        "rate_te_detector" => "time expansion detector (sample rate already \u{00D7}10)",
        "rate_tenth_of_range" => "sample rate one tenth of the species' calls",
        "species_range" => "the species' call range",
        "species_audible" => "a species that does not echolocate",
        "no_ultrasound" => "no ultrasound in the sound",
        "audio_rules" => "the sound of the recording",
        "no_rate" => "no sample rate",
        "low_rate" => "low sample rate, nothing else",
        _ => return None,
    })
}

/// Admins only: the recording method on the tag, when it says more than the public
/// label: a detector's time expansion saved at the real rate (counted as full spectrum
/// for everyone).
fn method_fact(t: &QualityTag) -> Option<String> {
    t.method_evidence
        .iter()
        .any(|e| e == "rate_te_detector")
        .then(|| "time expansion detector".to_string())
}

/// Admins only: the tooltip's line on the recording method: "Method: heterodyne, high
/// confidence. From: the recording's text, a detector tuned to a frequency."
fn method_tip(t: &QualityTag) -> Option<String> {
    let method = t.method.as_deref()?.replace('_', " ");
    let factor = t
        .te_factor
        .map(|f| format!(" \u{00D7}{}", (f * 10.0).round() / 10.0))
        .unwrap_or_default();
    let confidence = t
        .method_confidence
        .as_deref()
        .map(|c| format!(", {c} confidence"))
        .unwrap_or_default();
    let from: Vec<&str> = t
        .method_evidence
        .iter()
        .filter_map(|e| evidence_text(e))
        .collect();
    let mut line = format!("Method: {method}{factor}{confidence}.");
    if !from.is_empty() {
        line.push_str(&format!(" From: {}.", from.join(", ")));
    }
    Some(line)
}

/// The tag's tier word ([`TIER_BETTER`], [`TIER_WORSE`] or None) and its facts:
/// - Better: the file facts that earned it ("WAV", "384 kHz"; "FLAC", "wSNR 52 dB").
/// - Worse: each problem ("wind noise 67%", "clipped", "MP3 48 kbps", "44.1 kHz").
/// - Normal: the file ("M4A 72 kbps", "wSNR 34 dB"); for a recording with no
///   measurement, its recording method ("time expansion").
/// Any of them ends with "time expansion detector" for a file a detector time-expanded
/// and saved at the real rate.
pub(super) fn quality_tag_parts(t: &QualityTag) -> (Option<&'static str>, Vec<String>) {
    match t.tier.as_str() {
        "better" => {
            // Other animals: the wSNR earned it, so it replaces the sample rate.
            let facts = if t.reasons.iter().any(|r| r == "high_snr") {
                let format = t.format.as_deref().map(str::to_uppercase);
                format.into_iter().chain(t.wsnr_db.map(wsnr_text)).collect()
            } else {
                file_facts(t, false)
            };
            let mut facts = facts;
            facts.extend(method_fact(t));
            (Some(TIER_BETTER), facts)
        }
        "worse" => {
            let mut facts: Vec<String> =
                t.reasons.iter().filter_map(|r| reason_text(t, r)).collect();
            facts.extend(method_fact(t));
            (Some(TIER_WORSE), facts)
        }
        _ => {
            let mut facts = file_facts(t, true);
            facts.extend(method_fact(t));
            // A recording with no measurement is here for its method only.
            if facts.is_empty() {
                facts.extend(
                    t.method
                        .as_deref()
                        .map(|m| format!("method: {}", m.replace('_', " "))),
                );
            }
            (None, facts)
        }
    }
}

/// What the tag shows before its tier word: "voice over bat calls" for a bat recording
/// with a person talking over its calls, which is not under Worse even when the
/// recording is Worse for something else.
pub(super) fn quality_tag_prefix(t: &QualityTag) -> Option<&'static str> {
    t.voice_over_calls.then_some(VOICE_OVER_CALLS)
}

/// The tag's tier word and its facts in one line: "wind noise 67%, clipped".
pub(super) fn quality_tag_text(t: &QualityTag) -> (Option<&'static str>, String) {
    let (tier, facts) = quality_tag_parts(t);
    (tier, facts.join(", "))
}

/// The tag on a phone, where the whole tag would push "Hide from search" onto a line of
/// its own: the first fact, and for Better and Worse how many more there are
/// ("wind noise 67%", Some("+3")). A Normal row shows its first fact only.
pub(super) fn quality_tag_short(t: &QualityTag) -> (Option<&'static str>, String, Option<String>) {
    let (tier, facts) = quality_tag_parts(t);
    let first = facts.first().cloned().unwrap_or_default();
    let more = (tier.is_some() && facts.len() > 1).then(|| format!("+{}", facts.len() - 1));
    (tier, first, more)
}

/// The tag's tooltip: every measurement, then what the tier did to the order.
/// "Lossless WAV, 384 kHz, 6144 kbps. Wind noise 0%, handling noise 0%. Not clipped."
pub(super) fn quality_tip(t: &QualityTag) -> String {
    let mut file = Vec::new();
    let format = t.format.as_deref().unwrap_or("").to_uppercase();
    let kind = match t.lossless {
        Some(true) => "Lossless ",
        Some(false) => "Lossy ",
        None => "",
    };
    if !format.is_empty() {
        file.push(format!("{kind}{format}"));
    }
    file.extend(t.sample_rate.map(crate::format_units::sample_rate_khz));
    file.extend(t.kbps.map(kbps_text));
    file.extend(t.wsnr_db.map(wsnr_text));
    let noise: Vec<String> = [
        t.wind_share.map(|w| format!("wind noise {}", percent(w))),
        t.handling_share
            .map(|h| format!("handling noise {}", percent(h))),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut parts = Vec::new();
    if !file.is_empty() {
        parts.push(file.join(", ") + ".");
    }
    if !noise.is_empty() {
        let n = noise.join(", ");
        parts.push(format!("{}{}.", n[..1].to_uppercase(), &n[1..]));
    }
    match t.clipped {
        Some(true) => parts.push("Clipped.".into()),
        Some(false) => parts.push("Not clipped.".into()),
        None => {}
    }
    parts.extend(method_tip(t));
    if t.reasons.iter().any(|r| r == "faint") {
        parts.push(FAINT_TIP.to_string());
    }
    if t.voice_over_calls {
        parts.push(VOICE_OVER_CALLS_TIP.to_string());
    }
    let order = match t.tier.as_str() {
        "better" => SORTED_ABOVE,
        "worse" => SORTED_BELOW,
        "lower" => SORTED_LOWER,
        _ => SORTED_NORMAL,
    };
    if parts.is_empty() {
        order.to_string()
    } else {
        format!("{}\n{order}", parts.join(" "))
    }
}

/// An admin list's row label and heading.
pub(super) fn list_title(list: AdminList) -> &'static str {
    match list {
        AdminList::Hidden => HIDDEN_RECORDINGS,
        AdminList::Talking => LIKELY_TALKING,
        AdminList::Silent => SILENT,
    }
}

/// The line under an admin list's heading: "12 recordings, most speech first", or
/// "The 500 recordings with the lowest peak level, lowest first" when the server sent as many as it lists. None while
/// the list is loading, failed or empty.
pub(super) fn list_count_line(list: AdminList, n: usize, capped: bool) -> Option<String> {
    if n == 0 {
        return None;
    }
    let n = n as u64;
    let (count, count_capped) = match list {
        AdminList::Hidden => (HIDDEN_COUNT, HIDDEN_COUNT_CAPPED),
        AdminList::Talking => (TALKING_COUNT, TALKING_COUNT_CAPPED),
        AdminList::Silent => (SILENT_COUNT, SILENT_COUNT_CAPPED),
    };
    Some(if capped {
        fill(count_capped, &[("count", &with_commas(n))])
    } else {
        fill(count, &[("count", &plural(n, "recording", "recordings"))])
    })
}

/// What an admin list says when it is empty.
pub(super) fn list_none(list: AdminList) -> &'static str {
    match list {
        AdminList::Hidden => HIDDEN_NONE,
        AdminList::Talking | AdminList::Silent => REVIEW_NONE,
    }
}

/// Why an admin list could not be listed.
pub(super) fn list_failed(list: AdminList, reason: &str) -> String {
    match list {
        AdminList::Hidden => fill(HIDDEN_LIST_FAILED, &[("reason", reason)]),
        AdminList::Talking | AdminList::Silent => fill(
            REVIEW_LIST_FAILED,
            &[("list", list_title(list)), ("reason", reason)],
        ),
    }
}

/// The measure a review list is sorted by, for one recording: "Talking for 90% of the
/// recording", "No sound", "Very quiet". Empty when the server sent none.
pub(super) fn review_measure(list: AdminList, h: &AdminItem) -> String {
    match list {
        AdminList::Talking => match h.speech.filter(|s| s.is_finite() && *s > 0.0) {
            Some(s) => {
                let pct = (s.min(1.0) * 100.0).round() as u32;
                let pct = if pct == 0 {
                    "<1".to_string()
                } else {
                    pct.to_string()
                };
                fill(TALKING_SHARE, &[("percent", &pct)])
            }
            None => String::new(),
        },
        AdminList::Silent => match h.level.as_deref() {
            Some("none") => LEVEL_NONE.into(),
            Some("faint") => LEVEL_FAINT.into(),
            Some("quiet") => LEVEL_QUIET.into(),
            _ => String::new(),
        },
        AdminList::Hidden => String::new(),
    }
}

/// A recordings order in a saved search's name: "Newest first".
pub(super) fn sort_name(sort: RecSort) -> &'static str {
    match sort {
        RecSort::Default | RecSort::Best => "Adjusted grades",
        RecSort::SourceGrade => SORT_SOURCE_GRADE,
        RecSort::Nearest => "Nearest first",
        RecSort::Newest => "Newest first",
        RecSort::Oldest => "Oldest first",
        RecSort::Longest => "Longest first",
        RecSort::Shortest => "Shortest first",
        RecSort::RateHigh => "Highest sample rate first",
        RecSort::RateLow => "Lowest sample rate first",
    }
}

/// Country names that take "the" in a sentence ("in the United States").
pub(super) const COUNTRIES_WITH_THE: [&str; 14] = [
    "US", "GB", "NL", "PH", "BS", "GM", "CZ", "DO", "CF", "CD", "AE", "MV", "MH", "SB",
];

/// "Xeno-canto", "Xeno-canto or iNaturalist", "A, B or C" (or "and").
pub(super) fn join_list(items: &[String], word: &str) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} {word} {last}", rest.join(", ")),
    }
}

/// The names of the sources whose status is one of `states`, or None if there are none.
/// The server also lists sources it does not index ("off").
pub(super) fn sources_in(
    status: &std::collections::BTreeMap<String, String>,
    states: &[&str],
) -> Option<Vec<String>> {
    let names: Vec<String> = status
        .iter()
        .filter(|(_, s)| states.contains(&s.as_str()))
        .map(|(k, _)| search::source_label(k).to_string())
        .collect();
    (!names.is_empty()).then_some(names)
}

pub(super) fn fill(template: &str, pairs: &[(&str, &str)]) -> String {
    let mut s = template.to_string();
    for (k, v) in pairs {
        s = s.replace(&format!("{{{k}}}"), v);
    }
    s
}

pub(super) fn plural(n: u64, one: &str, many: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{} {many}", with_commas(n))
    }
}

/// "1,204 recordings", or "about 1,204 recordings" when the server estimated it.
pub(super) fn count_text(n: u64, exact: bool) -> String {
    let text = plural(n, "recording", "recordings");
    if exact {
        text
    } else {
        format!("about {text}")
    }
}

pub(super) fn with_commas(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// A species' kind ("cycad"), or None when the server sent none or an empty one.
pub(super) fn kind_text(kind: Option<&str>) -> Option<&str> {
    kind.map(str::trim).filter(|k| !k.is_empty())
}

/// A word in its singular form, for comparing a kind with a group name.
fn singular(word: &str) -> String {
    let w = word.to_lowercase();
    match w.as_str() {
        "fungi" => "fungus".to_string(),
        _ if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") => {
            w[..w.len() - 1].to_string()
        }
        _ => w,
    }
}

/// The line under a scientific name for a species with no common name: its kind and
/// its group, "cycad · Plants". When the group name repeats the kind, the kind is
/// shown alone ("grasshopper", not "grasshopper · Grasshoppers"); with no kind, the
/// group alone.
pub(super) fn kind_and_group(kind: Option<&str>, grp: &str) -> String {
    let label = if grp.is_empty() { "" } else { group_label(grp) };
    let Some(kind) = kind_text(kind) else {
        return label.to_string();
    };
    let kind_word = singular(kind.rsplit(' ').next().unwrap_or(kind));
    let repeats = label.split(' ').any(|w| singular(w) == kind_word);
    if label.is_empty() || repeats {
        kind.to_string()
    } else {
        format!("{kind} \u{00B7} {label}")
    }
}

/// A species name on one line of plain text (messages, saved-search names): the
/// common name, else the scientific name with the kind in brackets,
/// "Cycas revoluta (cycad)".
pub(super) fn one_line_name(common: Option<&str>, sci: &str, kind: Option<&str>) -> String {
    match (common, kind_text(kind)) {
        (Some(c), _) => c.to_string(),
        (None, Some(k)) => format!("{sci} ({k})"),
        (None, None) => sci.to_string(),
    }
}

/// A result row's name in messages: "XC928094, Common Pipistrelle".
pub(super) fn row_name(item: &RecordingItem) -> String {
    let species = one_line_name(item.common_name(), &item.scientific(), item.kind.as_deref());
    if item.is_synth() {
        return synth_title(search::source_label(&item.source), &species);
    }
    match item.xc_number() {
        Some(n) => format!("XC{n}, {species}"),
        None => species,
    }
}

/// "Batsune, Common Pipistrelle": a synthesizer's sound of a species, in the player bar
/// and in messages.
pub(super) fn synth_title(synth: &str, species: &str) -> String {
    format!("{synth}, {species}")
}

/// A result row's second line: the recordist and the licence label, the
/// same label the toolbar badge shows once the recording is loaded.
pub(super) fn recordist_and_licence(item: &RecordingItem) -> String {
    let licence = crate::license::license_label(&item.licence).map(|l| l.text);
    [
        Some(item.recordist.clone()).filter(|r| !r.is_empty()),
        licence,
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" \u{00B7} ")
}

pub(super) fn quality_label(q: &str) -> String {
    match q {
        "research" => "Research grade".into(),
        "needs_id" => "Needs ID".into(),
        other => other.to_string(),
    }
}

/// "+2", "0" or "−2".
pub(super) fn vote_text(vote: i8) -> String {
    if vote < 0 {
        format!("\u{2212}{}", vote.unsigned_abs())
    } else if vote > 0 {
        format!("+{vote}")
    } else {
        "0".to_string()
    }
}

/// "96 kHz or more".
pub(super) fn rate_label(min_smp: u32) -> String {
    fill(RATE_OPTION, &[("khz", &(min_smp / 1000).to_string())])
}

/// What a click on a recordings column heading does, as its tooltip. On the sorted
/// heading that is the other direction.
pub(super) fn sort_tip(sort: RecSort) -> &'static str {
    match sort {
        RecSort::Default | RecSort::Best => "Sort: adjusted grades",
        RecSort::SourceGrade => "Sort: by source, then grade",
        RecSort::Nearest => "Sort: nearest first",
        RecSort::Newest => "Sort: newest first",
        RecSort::Oldest => "Sort: oldest first",
        RecSort::Longest => "Sort: longest first",
        RecSort::Shortest => "Sort: shortest first",
        RecSort::RateHigh => "Sort: highest sample rate first",
        RecSort::RateLow => "Sort: lowest sample rate first",
    }
}

/// The heading arrow of an order: up for smallest first.
pub(super) fn sort_arrow(sort: RecSort) -> &'static str {
    match sort {
        RecSort::Oldest | RecSort::Shortest | RecSort::RateLow | RecSort::Nearest => "\u{25B2}",
        _ => "\u{25BC}",
    }
}

/// Why a later page did not load, after "Couldn't load more: ".
pub(super) fn failure_text(e: SearchError) -> String {
    match e {
        SearchError::Unavailable => "the search server can't be reached".into(),
        SearchError::Indexing => "the search server is updating its index".into(),
        SearchError::Other(m) => m,
    }
}

/// A download size in the units the Wikimedia Commons dialog uses: "3.4 MB", "450 kB".
/// `with_unit` false leaves the unit off, for the first of "1.2 of 3.4 MB".
fn size_text(bytes: u64, with_unit: bool) -> String {
    let (n, unit) = if bytes >= 1_000_000 {
        (format!("{:.1}", bytes as f64 / 1_000_000.0), "MB")
    } else {
        ((bytes / 1000).to_string(), "kB")
    };
    if with_unit {
        format!("{n}\u{a0}{unit}")
    } else {
        n
    }
}

/// "(1.2 of 3.4 MB)", "(450 kB of 3.4 MB)", or "(1.2 MB so far)" with no total. None
/// before the first bytes arrive.
pub(super) fn amount_text(p: Progress) -> Option<String> {
    if p.received == 0 {
        return None;
    }
    Some(match p.total {
        Some(total) => {
            let same_unit = (p.received >= 1_000_000) == (total >= 1_000_000);
            fill(
                AMOUNT_OF,
                &[
                    ("received", &size_text(p.received, !same_unit)),
                    ("total", &size_text(total, true)),
                ],
            )
        }
        None => fill(AMOUNT_SO_FAR, &[("received", &size_text(p.received, true))]),
    })
}

/// The status line's first part: what is loading and the stage.
pub(super) fn status_head(s: &LoadStatus) -> String {
    match &s.stage {
        LoadStage::Downloading(_) => fill(STATUS_DOWNLOADING, &[("name", &s.name)]),
        LoadStage::Making => fill(STATUS_MAKING, &[("name", &s.name)]),
        LoadStage::Opening => fill(STATUS_OPENING, &[("name", &s.name)]),
        LoadStage::Link => fill(STATUS_LINK, &[("kind", &s.name)]),
    }
}

/// The status line's second part: how much has downloaded.
pub(super) fn status_amount(s: &LoadStatus) -> Option<String> {
    match s.stage {
        LoadStage::Downloading(p) => amount_text(p),
        _ => None,
    }
}

/// The loading row's Load button: "42%", "Opening", or None for a spinner (a download
/// of unknown size, or a synthesizer making the sound).
pub(super) fn load_button_text(s: &LoadStatus) -> Option<String> {
    match s.stage {
        LoadStage::Downloading(p) => p.percent().map(|n| format!("{n}%")),
        LoadStage::Opening => Some(LOAD_OPENING.to_string()),
        LoadStage::Making | LoadStage::Link => None,
    }
}

pub(super) fn group_label(grp: &str) -> &str {
    GROUPS
        .iter()
        .chain(RETIRED_GROUPS.iter())
        .find(|(k, _)| *k == grp)
        .map(|(_, label)| *label)
        .unwrap_or(grp)
}

#[cfg(test)]
mod tests {
    use super::super::test_items::rec;
    use super::*;

    #[test]
    fn retry_wording() {
        assert_eq!(retry_text(None), "Try again in a few seconds.");
        assert_eq!(retry_text(Some(0)), "Try again in 1 second.");
        assert_eq!(retry_text(Some(7)), "Try again in 7 seconds.");
        assert_eq!(retry_text(Some(60)), "Try again in 1 minute.");
        assert_eq!(retry_text(Some(61)), "Try again in 2 minutes.");
        assert_eq!(retry_text(Some(61 * 60)), "Try again in 61 minutes.");
        assert_eq!(retry_text(Some(7200)), "Try again in 120 minutes.");
        assert_eq!(retry_text(Some(7201)), "Try again in 3 hours.");
        assert_eq!(retry_text(Some(86_400)), "Try again in 24 hours.");
    }

    #[test]
    fn download_limit_messages() {
        let r = |download_limit| crate::fetch_progress::Refused {
            retry_after: Some(10_800),
            download_limit,
        };
        assert_eq!(
            super::super::load::Failure::refused(r(true), "iNaturalist").load_message("x"),
            "Could not load recording: Oversample's server has reached its download limit for iNaturalist. Try again in 3 hours."
        );
        assert_eq!(
            super::super::load::Failure::refused(r(false), "iNaturalist").load_message("x"),
            "Could not load recording: too many downloads. Try again in 3 hours."
        );
    }

    fn tag(json: serde_json::Value) -> QualityTag {
        serde_json::from_value(json).unwrap()
    }

    #[test]
    fn method_labels() {
        let label = |json| method_label(&rec(json)).map(|m| (m.text, m.guess, m.detector));
        // Full spectrum (no field), real-time recordings, unknown and older servers.
        assert!(label(serde_json::json!({})).is_none());
        assert!(label(serde_json::json!({"method": "real_time_audible"})).is_none());
        assert!(label(serde_json::json!({"method": "unknown"})).is_none());
        assert!(label(serde_json::json!({"method": "full_spectrum"})).is_none());
        assert_eq!(
            label(serde_json::json!({"method": "heterodyne"})),
            Some(("Heterodyne recording".into(), false, true))
        );
        assert_eq!(
            label(serde_json::json!({"method": "time_expansion", "te_factor": 10.0})),
            Some(("Time-expanded \u{00D7}10".into(), false, false))
        );
        assert_eq!(
            label(serde_json::json!({"method": "time_expansion", "method_confidence": "low"})),
            Some(("Time-expanded?".into(), true, false))
        );
        assert_eq!(
            label(serde_json::json!({"method": "frequency_division", "method_confidence": "low"})),
            Some(("Frequency division?".into(), true, true))
        );
        assert_eq!(
            label(serde_json::json!({"method": "detector_speaker"})),
            Some(("Detector loudspeaker".into(), false, true))
        );
        let tip = method_label(&rec(
            serde_json::json!({"method": "time_expansion", "te_factor": 8.0}),
        ))
        .unwrap()
        .tip;
        assert!(
            tip.contains("a factor of 8") && tip.contains("8 times"),
            "{tip}"
        );
        // The header gave the factor: the rate shown is real, and Load corrects it.
        let header = method_label(&rec(serde_json::json!({"method": "time_expansion",
            "te_factor": 10.0, "time_expansion": 10.0, "smp": 384000})))
        .unwrap();
        assert_eq!(header.text, "Time-expanded \u{00D7}10");
        assert!(
            header.tip.contains("in the file's header"),
            "{}",
            header.tip
        );
        assert!(
            header.tip.contains("stored at 38.4\u{a0}kHz"),
            "{}",
            header.tip
        );
    }

    /// A time-expanded row whose factor the server worked out shows the real rate, and
    /// its tooltip gives the file's own rate, from this server and from older ones.
    #[test]
    fn time_expanded_rows_show_the_real_rate() {
        let new = rec(
            serde_json::json!({"method": "time_expansion", "te_factor": 10.0,
            "smp": 384000, "smp_stored": 38400}),
        );
        let old = rec(
            serde_json::json!({"method": "time_expansion", "te_factor": 10.0,
            "smp": 38400}),
        );
        for item in [&new, &old] {
            assert_eq!(item.real_smp(), Some(384_000));
            assert_eq!(item.file_smp(), Some(38_400));
            assert_eq!(item.preview_smp(), Some(38_400));
            let label = method_label(item).unwrap();
            assert_eq!(label.text, "Time-expanded \u{00D7}10");
            assert!(!label.guess);
            assert_eq!(
                label.tip,
                "This file is slowed down by a factor of 10 (time expansion) and stored at \
                 38.4\u{a0}kHz. The sample rate shown is the real one, and Load opens the \
                 file at real speed. The factor was worked out from the file's sample rate or \
                 its description."
            );
        }
        let guess = rec(
            serde_json::json!({"method": "time_expansion", "te_factor": 10.0,
            "method_confidence": "low", "smp": 441000, "smp_stored": 44100}),
        );
        assert_eq!(row_rate_text(&new).as_deref(), Some("384 kHz"));
        assert_eq!(row_rate_text(&old).as_deref(), Some("384 kHz"));
        assert_eq!(row_rate_text(&guess).as_deref(), Some("441 kHz?"));
        let label = method_label(&guess).unwrap();
        assert_eq!(label.text, "Time-expanded \u{00D7}10?");
        assert!(label.guess);
        assert!(label
            .tip
            .starts_with("This file may be slowed down by a factor of 10"));
        assert!(
            label.tip.contains("Load opens the file at 44.1\u{a0}kHz"),
            "{}",
            label.tip
        );
        // A file whose header gives the factor: `smp` and `len_s` are real time.
        let header = rec(
            serde_json::json!({"method": "time_expansion", "te_factor": 10.0,
            "time_expansion": 10.0, "smp": 256000, "smp_stored": 25600}),
        );
        assert_eq!(header.real_smp(), Some(256_000));
        assert_eq!(header.file_smp(), Some(25_600));
        assert_eq!(header.preview_smp(), Some(256_000));
        assert_eq!(row_rate_text(&header).as_deref(), Some("256 kHz"));
        // A plain row.
        let plain = rec(serde_json::json!({"smp": 384000}));
        assert_eq!(row_rate_text(&plain).as_deref(), Some("384 kHz"));
        assert_eq!(
            (plain.real_smp(), plain.file_smp()),
            (Some(384_000), Some(384_000))
        );
    }

    #[test]
    fn voice_and_faint_on_admin_tags() {
        // Lower: a voice over bat calls, with the file's facts and no tier word.
        let lower = tag(serde_json::json!({"id": "a", "tier": "lower",
            "reasons": ["voice_over_calls"], "format": "wav", "lossless": true,
            "sample_rate": 256000, "voice_over_calls": true, "calls": 87}));
        assert_eq!(quality_tag_prefix(&lower), Some("voice over bat calls"));
        let (tier, facts) = quality_tag_text(&lower);
        assert_eq!(
            (tier, facts.replace('\u{00A0}', " ")),
            (None, "WAV, 256 kHz".into())
        );
        let tip = quality_tip(&lower);
        assert!(
            tip.contains("Speech for at least half of the recording, with 5 or more bat calls."),
            "{tip}"
        );
        assert!(tip.ends_with(SORTED_LOWER), "{tip}");
        // Worse for something else: the voice stays out of the Worse facts.
        let windy = tag(
            serde_json::json!({"id": "b", "tier": "worse", "reasons": ["wind"],
            "wind_share": 0.67, "voice_over_calls": true}),
        );
        assert_eq!(quality_tag_prefix(&windy), Some("voice over bat calls"));
        assert_eq!(quality_tag_text(&windy).1, "wind noise 67%");
        // Faint noise only.
        let faint = tag(serde_json::json!({"id": "c", "tier": "worse", "reasons": ["faint"]}));
        assert_eq!(quality_tag_text(&faint).1, "faint noise only");
        assert!(quality_tip(&faint).contains("Loudest point below"));
        // An older server: no voice field.
        let old = tag(serde_json::json!({"id": "d", "tier": "worse", "reasons": ["talking"]}));
        assert_eq!(quality_tag_prefix(&old), None);
    }

    #[test]
    fn method_on_admin_tags() {
        let het = tag(
            serde_json::json!({"id": "a", "tier": "worse", "reasons": ["heterodyne"],
            "method": "heterodyne", "method_confidence": "high",
            "method_evidence": ["remarks", "het_tuned", "from_the_future"]}),
        );
        assert_eq!(
            quality_tag_text(&het),
            (Some(TIER_WORSE), "heterodyne recording".into())
        );
        assert_eq!(
            quality_tip(&het),
            "Method: heterodyne, high confidence. From: the recording's text, a detector tuned to a frequency.\n\
             Sorted below other recordings of the same quality grade."
        );
        let d240x = tag(
            serde_json::json!({"id": "b", "tier": "better", "reasons": ["lossless", "high_sample_rate"],
            "format": "wav", "lossless": true, "sample_rate": 441000,
            "method": "full_spectrum", "method_confidence": "high", "method_evidence": ["rate_te_detector"]}),
        );
        assert_eq!(
            quality_tag_text(&d240x).1.replace('\u{00A0}', " "),
            "WAV, 441 kHz, time expansion detector"
        );
        let normal = tag(
            serde_json::json!({"id": "c", "tier": "normal", "reasons": [],
            "method": "full_spectrum", "method_evidence": ["rate_te_detector"]}),
        );
        assert_eq!(
            quality_tag_text(&normal),
            (None, "time expansion detector".into())
        );
        let te = tag(
            serde_json::json!({"id": "d", "tier": "normal", "reasons": [],
            "method": "time_expansion", "te_factor": 10.0, "method_confidence": "medium",
            "method_evidence": ["rate_tenth_of_range", "species_range"]}),
        );
        assert_eq!(
            quality_tag_text(&te),
            (None, "method: time expansion".into())
        );
        assert!(
            quality_tip(&te).starts_with("Method: time expansion \u{00D7}10, medium confidence.")
        );
        // An older server: no method, nothing about it.
        let old = tag(
            serde_json::json!({"id": "e", "tier": "worse", "reasons": ["clipped"], "clipped": true}),
        );
        assert!(!quality_tip(&old).contains("Method"));
    }

    #[test]
    fn quality_tags() {
        let nb = |s: &str| s.replace('\u{00A0}', " ");
        let shown = |t: &QualityTag| {
            let (tier, facts) = quality_tag_text(t);
            nb(&match tier {
                Some(w) => format!("{w} {facts}"),
                None => facts,
            })
        };
        let better_bat = tag(
            serde_json::json!({"id": "a", "tier": "better", "reasons": ["lossless", "high_sample_rate"],
            "format": "wav", "lossless": true, "sample_rate": 384000, "kbps": 6144.0, "wsnr_db": null,
            "wind_share": 0.0, "handling_share": 0.0, "clipped": false}),
        );
        assert_eq!(shown(&better_bat), "Better: WAV, 384 kHz");
        assert_eq!(
            nb(&quality_tip(&better_bat)),
            "Lossless WAV, 384 kHz, 6144 kbps. Wind noise 0%, handling noise 0%. Not clipped.\n\
             Sorted above other recordings of the same quality grade."
        );
        let better_bird = tag(
            serde_json::json!({"id": "b", "tier": "better", "reasons": ["lossless", "high_snr"],
            "format": "flac", "lossless": true, "sample_rate": 48000, "wsnr_db": 51.6}),
        );
        assert_eq!(shown(&better_bird), "Better: FLAC, wSNR 52 dB");
        let worse = tag(serde_json::json!({"id": "c", "tier": "worse",
            "reasons": ["wind", "clipped", "low_bit_rate", "low_sample_rate", "from_the_future"],
            "format": "mp3", "lossless": false, "sample_rate": 44100, "kbps": 48.0, "wsnr_db": 31.2,
            "wind_share": 0.67, "handling_share": 0.004, "clipped": true}));
        assert_eq!(
            shown(&worse),
            "Worse: wind noise 67%, clipped, MP3 48 kbps, 44.1 kHz"
        );
        assert_eq!(
            nb(&quality_tip(&worse)),
            "Lossy MP3, 44.1 kHz, 48 kbps, wSNR 31 dB. Wind noise 67%, handling noise <1%. Clipped.\n\
             Sorted below other recordings of the same quality grade."
        );
        let talking =
            tag(serde_json::json!({"id": "d", "tier": "worse", "reasons": ["talking", "quiet"]}));
        assert_eq!(shown(&talking), "Worse: talking, very quiet");
        assert_eq!(quality_tip(&talking), SORTED_BELOW);
        let normal = tag(
            serde_json::json!({"id": "e", "tier": "normal", "reasons": [],
            "format": "m4a", "lossless": false, "sample_rate": 48000, "kbps": 72.4, "wsnr_db": 34.0}),
        );
        assert_eq!(shown(&normal), "M4A 72 kbps, wSNR 34 dB");
        let normal_bat = tag(
            serde_json::json!({"id": "f", "tier": "normal", "format": "wav",
            "lossless": true, "sample_rate": 96000}),
        );
        assert_eq!(shown(&normal_bat), "WAV, 96 kHz");

        // Phones: the first fact, and a count of the rest after a tier word.
        let short = |t: &QualityTag| {
            let (tier, first, more) = quality_tag_short(t);
            let s = [tier.map(str::to_string), Some(first), more]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" ");
            nb(&s)
        };
        assert_eq!(short(&worse), "Worse: wind noise 67% +3");
        assert_eq!(short(&better_bat), "Better: WAV +1");
        let clipped = tag(serde_json::json!({"id": "g", "tier": "worse", "reasons": ["clipped"]}));
        assert_eq!(short(&clipped), "Worse: clipped");
        assert_eq!(short(&normal), "M4A 72 kbps");
    }

    #[test]
    fn result_rows_show_the_licence_label() {
        let item = |source: &str, recordist: &str, licence: &str| -> RecordingItem {
            serde_json::from_value(serde_json::json!({
                "id": "x/0", "source": source, "gen": "Myotis", "sp": "daubentonii",
                "en": "", "audio_url": "https://example.org/a.wav",
                "recordist": recordist, "licence": licence,
            }))
            .unwrap()
        };
        for (source, recordist, licence, detail) in [
            (
                "xc",
                "Ann",
                "//creativecommons.org/licenses/by-nc-sa/4.0/",
                "Ann \u{00B7} CC BY-NC-SA 4.0",
            ),
            (
                "gbif",
                "Bo",
                "CC BY-NC (Attribution-Non-Commercial)",
                "Bo \u{00B7} CC BY-NC",
            ),
            (
                "gbif",
                "",
                "http://creativecommons.org/publicdomain/zero/1.0/legalcode",
                "CC0 1.0",
            ),
            ("inat", "Cy", "cc-by-nc", "Cy \u{00B7} CC BY-NC"),
            ("commons", "Di", "GFDL", "Di \u{00B7} GFDL"),
            ("rbins", "Ed", "", "Ed"),
        ] {
            assert_eq!(
                recordist_and_licence(&item(source, recordist, licence)),
                detail,
                "{licence}"
            );
        }
    }

    #[test]
    fn admin_list_lines() {
        let item = |json: serde_json::Value| -> AdminItem {
            let mut v = serde_json::json!({
                "id": "xc:1", "source": "xc", "gen": "Homo", "sp": "sapiens", "en": "",
                "audio_url": "a",
            });
            v.as_object_mut()
                .unwrap()
                .extend(json.as_object().unwrap().clone());
            serde_json::from_value(v).unwrap()
        };
        let talk = |s: f64| {
            review_measure(
                AdminList::Talking,
                &item(serde_json::json!({ "speech": s })),
            )
        };
        assert_eq!(talk(0.9), "Talking for 90% of the recording");
        assert_eq!(talk(1.0), "Talking for 100% of the recording");
        assert_eq!(talk(0.004), "Talking for <1% of the recording");
        assert_eq!(talk(0.0), "");
        let silent = |level: serde_json::Value| {
            review_measure(
                AdminList::Silent,
                &item(serde_json::json!({ "level": level })),
            )
        };
        assert_eq!(silent("none".into()), "No sound");
        assert_eq!(silent("faint".into()), "Faint noise only");
        // A server before 2026-12-04.
        assert_eq!(silent("quiet".into()), "Very quiet");
        assert_eq!(silent(serde_json::Value::Null), "");

        assert_eq!(
            list_count_line(AdminList::Talking, 12, false).unwrap(),
            "12 recordings, most speech first"
        );
        assert_eq!(
            list_count_line(AdminList::Silent, 1, false).unwrap(),
            "1 recording, lowest peak level first"
        );
        assert_eq!(
            list_count_line(AdminList::Silent, 500, true).unwrap(),
            "The 500 recordings with the lowest peak level, lowest first"
        );
        assert_eq!(list_count_line(AdminList::Hidden, 0, false), None);
        assert_eq!(
            list_failed(AdminList::Talking, "HTTP 500"),
            "Could not load the Likely talking list: HTTP 500"
        );
    }

    #[test]
    fn row_names() {
        assert_eq!(
            row_name(&rec(serde_json::json!({}))),
            "XC928094, Daubenton's Bat"
        );
        assert_eq!(
            row_name(&rec(serde_json::json!({ "id": "inat:1/0", "en": "" }))),
            "Myotis daubentonii"
        );
        let cycad = rec(serde_json::json!({
            "id": "inat:2/0", "gen": "Cycas", "sp": "revoluta", "en": "", "kind": "cycad",
        }));
        assert_eq!(row_name(&cycad), "Cycas revoluta (cycad)");
        // A common name wins; the kind is not added to it.
        let named = rec(serde_json::json!({ "kind": "bat" }));
        assert_eq!(row_name(&named), "XC928094, Daubenton's Bat");
    }

    #[test]
    fn kind_beside_the_group() {
        assert_eq!(
            kind_and_group(Some("cycad"), "plants"),
            "cycad \u{b7} Plants"
        );
        // The group repeats the kind: the kind alone.
        assert_eq!(
            kind_and_group(Some("grasshopper"), "grasshoppers"),
            "grasshopper"
        );
        assert_eq!(kind_and_group(Some("fruit bat"), "bats"), "fruit bat");
        assert_eq!(kind_and_group(Some("insect"), "insects"), "insect");
        assert_eq!(kind_and_group(Some("fungus"), "fungi"), "fungus");
        assert_eq!(
            kind_and_group(Some("cicada"), "insects"),
            "cicada \u{b7} Other insects"
        );
        assert_eq!(kind_and_group(Some("moss"), "plants"), "moss \u{b7} Plants");
        // No kind, or an empty one: the group alone.
        assert_eq!(kind_and_group(None, "plants"), "Plants");
        assert_eq!(kind_and_group(Some(" "), "plants"), "Plants");
        assert_eq!(kind_and_group(Some("moss"), ""), "moss");
    }

    #[test]
    fn one_line_names() {
        assert_eq!(
            one_line_name(
                Some("Common Pipistrelle"),
                "Pipistrellus pipistrellus",
                Some("bat")
            ),
            "Common Pipistrelle"
        );
        assert_eq!(
            one_line_name(None, "Cycas revoluta", Some("cycad")),
            "Cycas revoluta (cycad)"
        );
        assert_eq!(one_line_name(None, "Pinus radiata", None), "Pinus radiata");
    }

    #[test]
    fn download_amounts() {
        let at = |received, total| amount_text(Progress::new(received, total));
        assert_eq!(at(0, Some(3_400_000)), None);
        assert_eq!(
            at(1_200_000, Some(3_400_000)).unwrap(),
            "(1.2 of 3.4\u{a0}MB)"
        );
        assert_eq!(
            at(450_000, Some(3_400_000)).unwrap(),
            "(450\u{a0}kB of 3.4\u{a0}MB)"
        );
        assert_eq!(at(120_000, Some(450_000)).unwrap(), "(120 of 450\u{a0}kB)");
        assert_eq!(at(1_200_000, None).unwrap(), "(1.2\u{a0}MB so far)");
        // A total that has been passed (a compressed response) is dropped.
        assert_eq!(
            at(2_000_000, Some(1_000_000)).unwrap(),
            "(2.0\u{a0}MB so far)"
        );
    }

    #[test]
    fn load_status_lines_and_button() {
        let status = |stage| LoadStatus {
            name: "XC928094, Common Pipistrelle".into(),
            stage,
        };
        let started = status(LoadStage::Downloading(Progress::new(0, None)));
        assert_eq!(
            status_head(&started),
            "Downloading recording: XC928094, Common Pipistrelle"
        );
        assert_eq!(status_amount(&started), None);
        assert_eq!(load_button_text(&started), None);

        let half = status(LoadStage::Downloading(Progress::new(
            1_700_000,
            Some(3_400_000),
        )));
        assert_eq!(status_amount(&half).unwrap(), "(1.7 of 3.4\u{a0}MB)");
        assert_eq!(load_button_text(&half).unwrap(), "50%");

        let opening = status(LoadStage::Opening);
        assert_eq!(
            status_head(&opening),
            "Opening recording: XC928094, Common Pipistrelle\u{2026}"
        );
        assert_eq!(load_button_text(&opening).unwrap(), "Opening");

        let link = LoadStatus {
            name: "Wikimedia Commons file".into(),
            stage: LoadStage::Link,
        };
        assert_eq!(status_head(&link), "Loading Wikimedia Commons file\u{2026}");
        assert_eq!(load_button_text(&link), None);
    }

    #[test]
    fn group_labels() {
        // The summary line reads "… recordings of plants in Australia".
        for (grp, of) in [
            ("marine mammals", "marine mammals"),
            ("plants", "plants"),
            ("fungi", "fungi"),
            ("other", "other animals"),
        ] {
            assert_eq!(group_label(grp).to_lowercase(), of);
        }
        assert_eq!(group_label("unknown"), "unknown");
    }

    #[test]
    fn commas() {
        assert_eq!(with_commas(0), "0");
        assert_eq!(with_commas(1234), "1,234");
        assert_eq!(with_commas(1234567), "1,234,567");
        assert_eq!(plural(1, "recording", "recordings"), "1 recording");
    }
}
