//! The TASCAM X8 project file section.

use super::super::file_groups::channel_of;
use super::rows::inline_row;
use crate::components::device_drawing::DevicePictures;
use leptos::prelude::*;
use oversample_core::audio::x8_project::X8App;

/// The tracks to list for a file of an X8 take. A track file
/// ("261207_0179_3-4.wav") has the tracks in its name. Any other file is the
/// take's stereo mix, which has all the recording app's tracks.
fn x8_tracks_in_file(name: &str, app: X8App) -> std::ops::RangeInclusive<u8> {
    let all = 1..=app.track_count();
    let Some(track) = channel_of(name) else {
        return all;
    };
    let (first, last) = track
        .label
        .split_once('-')
        .unwrap_or((&track.label, &track.label));
    match (first.parse(), last.parse()) {
        (Ok(a), Ok(b)) if 1 <= a && a <= b && b <= 6 => a..=b,
        _ => all,
    }
}

/// The settings of the take the file belongs to, from its TASCAM X8 project
/// file. MS DECODE, LEVEL and PAN are settings of the X8's mixer: they change
/// its stereo mix and not the track files, so they are under a heading that
/// names the stereo mix.
pub(super) fn x8_project_section(
    f: &crate::state::LoadedFile,
    pictures: &mut DevicePictures,
) -> impl IntoView {
    let Some(project) = f.x8_project.as_ref() else {
        return view! { <span></span> }.into_any();
    };
    let app = project
        .app
        .name()
        .map(|name| inline_row("Recording app".into(), name.into(), None));
    // The X8 counts the points in audio frames.
    let punch = |label: &str, frames: Option<u32>| {
        frames.map(|n| {
            let secs = n as f64 / f.audio.sample_rate.max(1) as f64;
            inline_row(
                label.into(),
                crate::format_time::format_duration(secs, 3),
                None,
            )
        })
    };
    let rows: Vec<_> = x8_tracks_in_file(&f.name, project.app)
        .filter_map(|n| Some((n, project.track(n)?)))
        .map(|(n, track)| {
            let settings = if track.in_mix {
                view! {
                    <td class="voice-num">{track.level_text()}</td>
                    <td class="voice-num">{track.pan_text()}</td>
                }
                .into_any()
            } else {
                view! { <td class="voice-num voice-missing" colspan="2">"Not in stereo mix"</td> }
                    .into_any()
            };
            view! { <tr><th scope="row">{n}</th>{settings}</tr> }
        })
        .collect();
    view! {
        <div class="setting-group" data-testid="x8-project">
            <div class="setting-group-title setting-group-title-major">"TASCAM X8 project file"</div>
            {pictures.picture("TASCAM Portacapture X8")}
            {app}
            {punch("AUTO PUNCH IN", project.punch_in)}
            {punch("AUTO PUNCH OUT", project.punch_out)}
            <div class="setting-group-title setting-group-title-sub">"MIXER (stereo mix only)"</div>
            {inline_row("MS DECODE".into(), project.ms_decode_text(), None)}
            <table class="voice-table x8-mixer-table">
                <thead>
                    <tr class="voice-subhead">
                        <th scope="col">"Track"</th>
                        <th scope="col" class="voice-num">"LEVEL"</th>
                        <th scope="col" class="voice-num">"PAN"</th>
                    </tr>
                </thead>
                <tbody>{rows}</tbody>
            </table>
        </div>
    }
    .into_any()
}

#[cfg(test)]
mod tests {
    use super::{x8_tracks_in_file, X8App};

    #[test]
    fn an_x8_track_file_lists_its_own_tracks_and_a_mix_lists_all() {
        for (name, app, tracks) in [
            ("261207_0176_3-4.wav", X8App::Manual, 3..=4),
            ("261207_0179_3.wav", X8App::Podcast, 3..=3),
            ("261207_0179_MIX.wav", X8App::Podcast, 1..=6),
            // FIELD records two tracks, and its only file is the mix.
            ("260209_0028.wav", X8App::Field, 1..=2),
            // Not track numbers of an X8.
            ("261207_0179_7-8.wav", X8App::Manual, 1..=6),
            ("261207_0179_4-3.wav", X8App::Manual, 1..=6),
        ] {
            assert_eq!(x8_tracks_in_file(name, app), tracks, "{name}");
        }
    }
}
