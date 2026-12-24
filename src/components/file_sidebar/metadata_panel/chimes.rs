//! The AudioMoth chimes section: the search of the current file for chimes,
//! and the rows for each chime found.

use super::dates::date_row;
use super::position::gps_block;
use super::rows::{inline_row, spacious_row};
use crate::state::store_fields::*;
use crate::state::{AppState, MetadataView};
use leptos::prelude::*;
use leptos::task::spawn_local;
use oversample_core::audio::source::ChannelView;
use oversample_core::dsp::chime_scan::{
    self, ChimeScanResult, ChimeScanner, FoundChime, RemoteCommand,
};
use std::sync::Arc;

/// Seconds at each end of a file that are searched for chimes. The X8 phone remote's start
/// chime is in the first few seconds of a take, and its stop chime in the last few.
const CHIME_EDGE_SECS: f64 = 30.0;
/// Seconds of audio decoded between yields to the browser, per channel.
const CHIME_PIECE_SECS: f64 = 1.0;
/// More channels than this are left out of the search.
const CHIME_MAX_CHANNELS: u32 = 8;

/// Which sound was searched: the file's id, its sample rate and the address of its
/// source. A recording's entry gets a new source when it is saved, and a
/// time-expansion correction changes the rate.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Searched {
    file_id: u64,
    rate: u32,
    source: usize,
}

/// The chime search for one file.
#[derive(Clone, PartialEq)]
pub(super) enum ChimeSearch {
    Searching {
        of: Searched,
    },
    Done {
        of: Searched,
        result: ChimeScanResult,
    },
}

/// Search the first and last `CHIME_EDGE_SECS` of the current file for chimes, in pieces, with
/// a yield to the browser after each. A recording that is still being made or saved is
/// searched once it has all of its sound.
pub(super) fn start_chime_search(
    state: AppState,
    search: RwSignal<Option<ChimeSearch>>,
    generation: RwSignal<u32>,
) {
    if crate::off::sound_is_partial(state) {
        return;
    }
    let current = state.library.current_index().get().and_then(|i| {
        state.library.files().with(|files| {
            files.get(i).map(|f| {
                let of = Searched {
                    file_id: f.id,
                    rate: f.audio.source.sample_rate(),
                    source: Arc::as_ptr(&f.audio.source) as *const () as usize,
                };
                let searchable = f.audio.metadata.zc_data.is_none() && !f.status.is_mic_only();
                (of, searchable, f.audio.source.clone(), f.audio.channels)
            })
        })
    });
    let Some((of, searchable, source, channels)) = current else {
        return;
    };
    let already = search.with_untracked(|s| match s {
        Some(ChimeSearch::Searching { of: last } | ChimeSearch::Done { of: last, .. }) => {
            *last == of
        }
        None => false,
    });
    if already {
        return;
    }
    let this_run = generation.get_untracked().wrapping_add(1);
    generation.set(this_run);
    if !searchable {
        search.set(Some(ChimeSearch::Done {
            of,
            result: ChimeScanResult::default(),
        }));
        return;
    }
    search.set(Some(ChimeSearch::Searching { of }));
    spawn_local(async move {
        // The panel can close while this runs, which disposes these signals, so reads use try_*.
        let is_latest = move || generation.try_get_untracked() == Some(this_run);
        let sample_rate = source.sample_rate();
        let channels = channels.clamp(1, CHIME_MAX_CHANNELS);
        let piece = (CHIME_PIECE_SECS * sample_rate as f64) as u64;
        let mut results = Vec::new();
        for (start, frames) in
            chime_scan::edge_ranges(source.total_samples(), sample_rate, CHIME_EDGE_SECS)
        {
            let Some(mut scanner) = ChimeScanner::new(sample_rate, channels as usize, start) else {
                break;
            };
            let mut at = start;
            while at < start + frames {
                let len = piece.min(start + frames - at) as usize;
                let views: Vec<ChannelView> = if channels == 1 {
                    vec![ChannelView::MonoMix]
                } else {
                    (0..channels).map(ChannelView::Channel).collect()
                };
                let read =
                    crate::audio::streaming_source::read_views_ready(&*source, &views, at, len)
                        .await
                        .views;
                if !is_latest() {
                    return;
                }
                // Audio that can't be loaded ends the search of this part.
                let Some(read) = read else {
                    break;
                };
                for (channel, samples) in read.iter().enumerate() {
                    scanner.push(channel, samples);
                }
                at += len as u64;
                crate::web_util::yield_now().await;
                if !is_latest() {
                    return;
                }
            }
            results.push(scanner.finish());
        }
        let _ = search.try_set(Some(ChimeSearch::Done {
            of,
            result: chime_scan::merge(results),
        }));
    });
}

/// A position in the file as minutes and seconds.
fn file_position(secs: f64) -> String {
    let whole = secs.max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

/// "1 and 2", "1, 2 and 3", counting from 1.
fn channel_list(channels: &[u32]) -> String {
    let names: Vec<String> = channels.iter().map(|c| (c + 1).to_string()).collect();
    match names.split_last() {
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
        None => String::new(),
    }
}

fn chime_heading(chime: &FoundChime) -> String {
    let what = match chime.remote().map(|remote| remote.command()) {
        // With or without a choice for the X8's Mute while recording switch.
        Some(Some(RemoteCommand::Start | RemoteCommand::StartWithMute(_))) => {
            CHIME_START.to_string()
        }
        Some(Some(RemoteCommand::Stop)) => CHIME_STOP.to_string(),
        Some(Some(RemoteCommand::SetClock)) => CHIME_SET_CLOCK.to_string(),
        // Mode name first, so "1:1" doesn't sit next to the file position.
        Some(Some(RemoteCommand::Listen(mode))) => {
            format!("{CHIME_REMOTE_PREFIX}{} listening mode", mode.name())
        }
        Some(None) => CHIME_UNKNOWN.to_string(),
        None => CHIME_OTHER.to_string(),
    };
    // Format version 2: the phone page had the X8's code typed in.
    let coded = chime
        .remote()
        .is_some_and(|remote| remote.check().is_some());
    let code = if coded { CHIME_WITH_CODE } else { "" };
    format!("{what}{code} at {}", file_position(chime.start_secs))
}

/// The line about chimes that were found but whose code could not be read, with
/// `read` other chimes listed above it.
fn unreadable_text(unreadable: u32, read: usize) -> String {
    let more = if read > 0 { "more " } else { "" };
    if unreadable == 1 {
        format!("1 {more}chime was detected but could not be read.")
    } else {
        format!("{unreadable} {more}chimes were detected but could not be read.")
    }
}

fn chime_signal_text(chime: &FoundChime) -> String {
    let snr = match chime.snr_db {
        Some(snr) => format!("SNR {snr:.0} dB"),
        None => "SNR unknown".to_string(),
    };
    let channel_word = if chime.channels.len() == 1 {
        "channel"
    } else {
        "channels"
    };
    format!(
        "Carrier {:.0} dBFS, {snr}, {channel_word} {}",
        chime.level_dbfs,
        channel_list(&chime.channels)
    )
}

const CHIME_TITLE: &str = "AudioMoth chimes";
const CHIME_START: &str = "Phone remote: start";
const CHIME_STOP: &str = "Phone remote: stop";
const CHIME_SET_CLOCK: &str = "Phone remote: set clock";
/// Followed by the X8 mode button's name ("HET", "1:1") and " listening mode".
const CHIME_REMOTE_PREFIX: &str = "Phone remote: ";
/// A command from a newer phone page than this version of Oversample reads.
const CHIME_UNKNOWN: &str = "Phone remote: unknown command";
const CHIME_OTHER: &str = "Chime";
const CHIME_WITH_CODE: &str = ", sent with a code,";
const CHIME_TIME_LABEL: &str = "Phone date and time";
/// Not "phone location": the AudioMoth app can send a location typed in by hand.
const CHIME_LOCATION_LABEL: &str = "Chime location";
const CHIME_SIGNAL_LABEL: &str = "Signal";
const CHIME_ID_LABEL: &str = "Deployment ID";
const CHIME_SEARCHING: &str = "Searching for AudioMoth chimes\u{2026}";

/// What the chimes in the file say, or nothing if there are none.
pub(super) fn chime_section(
    search: Option<ChimeSearch>,
    f: &crate::state::LoadedFile,
    view_mode: MetadataView,
) -> impl IntoView {
    let result = match search {
        Some(ChimeSearch::Done { of, result }) if of.file_id == f.id => result,
        Some(ChimeSearch::Searching { of })
            if of.file_id == f.id && f.audio.sample_rate >= 40_000 =>
        {
            return view! {
                <div class="setting-group">
                    <div class="metadata-note">{CHIME_SEARCHING}</div>
                </div>
            }
            .into_any();
        }
        _ => return view! { <span></span> }.into_any(),
    };
    if result.chimes.is_empty() && result.unreadable == 0 {
        return view! { <span></span> }.into_any();
    }
    let mut items: Vec<leptos::tachys::view::any_view::AnyView> = Vec::new();
    for chime in &result.chimes {
        items.push(view! { <div class="setting-group-title setting-group-title-sub">{chime_heading(chime)}</div> }.into_any());
        items.push(
            date_row(
                CHIME_TIME_LABEL.to_string(),
                chime.local_time_iso(),
                view_mode,
            )
            .into_any(),
        );
        if let Some((lat, lon)) = chime.location {
            items.push(
                view! {
                    <div class="metadata-row metadata-row-spacious">
                        <div class="metadata-key-line">
                            <span class="metadata-key">{CHIME_LOCATION_LABEL}</span>
                        </div>
                        {gps_block(lat, lon, None)}
                    </div>
                }
                .into_any(),
            );
        }
        if chime.remote_command().is_none() {
            if let Some(hex) = chime.deployment_id_hex() {
                items.push(inline_row(CHIME_ID_LABEL.to_string(), hex, None).into_any());
            }
        }
        items.push(
            spacious_row(
                CHIME_SIGNAL_LABEL.to_string(),
                chime_signal_text(chime),
                None,
                view_mode,
            )
            .into_any(),
        );
    }
    if result.unreadable > 0 {
        let line = unreadable_text(result.unreadable, result.chimes.len());
        items.push(view! { <div class="metadata-note">{line}</div> }.into_any());
    }
    if f.audio.duration_secs > 2.0 * CHIME_EDGE_SECS {
        items.push(view! { <div class="metadata-note">{CHIME_SEARCHED_EDGES}</div> }.into_any());
    }
    view! {
        <div class="setting-group">
            <div class="setting-group-title setting-group-title-major">{CHIME_TITLE}</div>
            {items}
        </div>
    }
    .into_any()
}

const CHIME_SEARCHED_EDGES: &str = "Searched only the first 30 s and the last 30 s of the file.";

#[cfg(test)]
mod tests {
    use super::{channel_list, file_position, unreadable_text};

    #[test]
    fn chime_positions_and_channels_read_naturally() {
        assert_eq!(file_position(252.9), "4:12");
        assert_eq!(file_position(5.0), "0:05");
        assert_eq!(channel_list(&[0]), "1");
        assert_eq!(channel_list(&[0, 1]), "1 and 2");
        assert_eq!(channel_list(&[0, 1, 3]), "1, 2 and 4");
    }

    #[test]
    fn unreadable_chimes_are_more_only_beside_read_ones() {
        assert_eq!(
            unreadable_text(3, 0),
            "3 chimes were detected but could not be read."
        );
        assert_eq!(
            unreadable_text(1, 2),
            "1 more chime was detected but could not be read."
        );
    }
}
