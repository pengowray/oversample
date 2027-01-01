//! Collapsible export section: WAV / MP4 export with format radio buttons,
//! video settings, progress bar, and .batm import/export.

use crate::components::icons::Icon;
use crate::components::off_button::OffButton;
use crate::off;
use crate::state::store_fields::*;
use leptos::prelude::*;

use crate::audio::export;
use crate::audio::video_export;
use crate::audio::webcodecs_bindings as wc;
use crate::components::pip::video as pip_video;
use crate::state::{
    AppState, AudioCodecOption, ExportFormat, RightSidebarTab, VideoAnnotations, VideoCodec,
    VideoFps, VideoFreqRange, VideoResolution, VideoViewMode, WavExportDepth,
};

/// Open the info panel on the Export tab.
pub(crate) fn open_export_panel(state: AppState) {
    state.panels.right_tab().set(RightSidebarTab::Export);
    state.panels.right_collapsed().set(false);
    // On a phone one panel covers the other.
    if state.status.is_mobile().get_untracked() {
        state.panels.left_collapsed().set(true);
    }
}

/// The Export tab of the info panel: WAV or MP4 export of the selected
/// regions, the selection, or the whole file.
#[component]
pub fn ExportPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let webcodecs_available = wc::has_video_encoder() && wc::has_mp4_muxer();
    let audio_encoder_available = wc::has_audio_encoder();

    // Probe specific audio codec support asynchronously (48kHz mono is our standard output rate)
    let aac_supported = RwSignal::new(false);
    let opus_supported = RwSignal::new(false);
    if audio_encoder_available {
        leptos::task::spawn_local(async move {
            let aac = wc::is_audio_config_supported(wc::AAC_WEBCODECS_CODEC, 48000, 1).await;
            let opus = wc::is_audio_config_supported(wc::OPUS_WEBCODECS_CODEC, 48000, 1).await;
            aac_supported.set(aac);
            opus_supported.set(opus);
            log::info!("Audio codec probe: AAC={aac}, Opus={opus}");
        });
    }

    // Export button text (reactive)
    let export_button_text = move || {
        let format = state.export.format().get();
        let ext = match format {
            ExportFormat::Wav => ".wav",
            ExportFormat::Mp4 => ".mp4",
        };
        match export::get_export_info(&state) {
            Some(info) if info.count > 1 => {
                format!("Export {} {} ({ext})", info.count, info.source_label)
            }
            Some(info) => format!("Export {} ({ext})", info.source_label),
            None => format!("Export ({ext})"),
        }
    };

    // Names the export will save, kept current with the settings that change them.
    let file_names = move || {
        let format = state.export.format().get();
        export::get_export_info(&state)?;
        state.playback.mode().track();
        state.transform.te_factor().track();
        state.transform.ps_factor().track();
        state.transform.het_frequency().track();
        state.transform.ps_offset_hz().track();
        state.transform.after().track();
        state.transform.het_comb_count().track();
        state.transform.het_ssb_comb().track();
        state.transform.zc_factor().track();
        state.viewmode.channel_view().track();
        let names = export::planned_file_names(&state, format);
        (!names.is_empty()).then_some(names)
    };

    // Set when the export would be too long to hold in memory. The button is
    // disabled and the reason is shown under it.
    let too_long = move || {
        let format = state.export.format().get();
        export::get_export_info(&state)?;
        state.viewmode.channel_view().track();
        let idx = state.library.current_index().get()?;
        let file = state
            .library
            .files()
            .with(|files| files.get(idx).cloned())?;
        export::export_too_long(&state, &file, format)
    };

    // The progress bar, or the line under the button, says why.
    let export_disabled = move || state.export.progress().get().is_some() || too_long().is_some();

    // The "Annotations" choices of an MP4 export: how many region annotations
    // the current file has, and each of their tags with how many have it.
    // Other kinds of annotation are not drawn.
    let annotation_counts = move || {
        let mut total = 0usize;
        let mut tags: Vec<(String, usize)> = Vec::new();
        if let Some(id) = state.current_file_id_tracked() {
            state.annotations.store().with(|store| {
                let Some(set) = store.get(id) else { return };
                for a in &set.annotations {
                    if !matches!(a.kind, crate::annotations::AnnotationKind::Region(_)) {
                        continue;
                    }
                    total += 1;
                    for tag in &a.tags {
                        match tags.iter_mut().find(|(t, _)| t == tag) {
                            Some((_, n)) => *n += 1,
                            None => tags.push((tag.clone(), 1)),
                        }
                    }
                }
            });
        }
        tags.sort();
        (total, tags)
    };

    let on_export_click = move |_: web_sys::MouseEvent| match state.export.format().get_untracked()
    {
        ExportFormat::Wav => {
            export::export_selected(&state);
        }
        ExportFormat::Mp4 => {
            video_export::start_export(&state);
        }
    };

    // The WAV format each bit depth choice writes for the current file. A
    // choice that writes the same format as the file's own depth is not shown
    // (a 16-bit file offers no separate "16-bit"), and counts as that one.
    let file_wav_format = move || {
        let idx = state.library.current_index().get();
        state.library.files().with(|files| {
            idx.and_then(|i| files.get(i))
                .map(|f| export::wav_export_format(WavExportDepth::SameAsFile, &f.audio.metadata))
        })
    };
    let depth_shown = move |depth: WavExportDepth| {
        depth == WavExportDepth::SameAsFile
            || file_wav_format().map_or(true, |own| {
                let fmt = match depth {
                    WavExportDepth::Pcm16 => (16, false),
                    _ => (32, true),
                };
                fmt != own
            })
    };
    let depth_checked = move |depth: WavExportDepth| {
        let chosen = state.export.wav_depth().get();
        let chosen = if depth_shown(chosen) {
            chosen
        } else {
            WavExportDepth::SameAsFile
        };
        chosen == depth
    };
    // A lossy file has no bit depth of its own; it is written as 16-bit.
    // (8- and 12-bit files are also written as 16-bit, with every sample kept.)
    let same_as_file_label = move || {
        let lossy = state.library.files().with(|files| {
            let idx = state.library.current_index().get();
            idx.and_then(|i| files.get(i))
                .is_some_and(|f| f.audio.metadata.pcm_bits().is_none())
        });
        match file_wav_format() {
            Some((bits, true)) => format!(" {bits}-bit float, same as the file"),
            Some((bits, false)) if lossy => format!(" {bits}-bit, for listening"),
            Some((bits, false)) => format!(" {bits}-bit, same as the file"),
            None => " Same as the file".to_string(),
        }
    };

    let set_wav_depth = move |depth: WavExportDepth| {
        state.export.wav_depth().set(depth);
        crate::settings::set_raw(crate::settings::keys::EXPORT_WAV_DEPTH, depth.key());
    };

    let on_format_change = move |format: ExportFormat| {
        state.export.format().set(format);
    };

    view! {
        <div class="sidebar-panel export-panel">
                // Format radio buttons
                <div class="setting-row export-format-row">
                    <span class="export-format-label">"Format:"</span>
                    <label class="export-radio">
                        <input
                            type="radio"
                            name="export-format"
                            checked=move || state.export.format().get() == ExportFormat::Wav
                            on:change=move |_| on_format_change(ExportFormat::Wav)
                        />
                        " WAV"
                    </label>
                    <label class=move || if webcodecs_available {
                        "export-radio"
                    } else {
                        "export-radio disabled"
                    }>
                        <input
                            type="radio"
                            name="export-format"
                            checked=move || state.export.format().get() == ExportFormat::Mp4
                            on:change=move |_| on_format_change(ExportFormat::Mp4)
                            disabled=move || !webcodecs_available
                        />
                        {if webcodecs_available {
                            " MP4"
                        } else if state.is_tauri {
                            " MP4 (unavailable on this device)"
                        } else {
                            " MP4 (unavailable in this browser)"
                        }}
                    </label>
                </div>

                // WAV bit depth (shown when WAV selected)
                {move || {
                    (state.export.format().get() == ExportFormat::Wav).then(|| view! {
                        <div class="export-wav-options">
                            <span class="export-option-label">"Bit depth:"</span>
                            <label class="export-radio">
                                <input
                                    type="radio"
                                    name="export-wav-depth"
                                    prop:checked=move || depth_checked(WavExportDepth::SameAsFile)
                                    on:change=move |_| set_wav_depth(WavExportDepth::SameAsFile)
                                />
                                {same_as_file_label}
                            </label>
                            <label
                                class="export-radio"
                                style:display=move || (!depth_shown(WavExportDepth::Pcm16)).then_some("none")
                            >
                                <input
                                    type="radio"
                                    name="export-wav-depth"
                                    prop:checked=move || depth_checked(WavExportDepth::Pcm16)
                                    on:change=move |_| set_wav_depth(WavExportDepth::Pcm16)
                                />
                                " 16-bit, for listening"
                            </label>
                            <label
                                class="export-radio"
                                style:display=move || (!depth_shown(WavExportDepth::Float32)).then_some("none")
                            >
                                <input
                                    type="radio"
                                    name="export-wav-depth"
                                    prop:checked=move || depth_checked(WavExportDepth::Float32)
                                    on:change=move |_| set_wav_depth(WavExportDepth::Float32)
                                />
                                " 32-bit float, for further processing"
                            </label>
                        </div>
                    })
                }}

                // MP4-specific options (shown when MP4 selected)
                {move || {
                    if state.export.format().get() == ExportFormat::Mp4 && webcodecs_available {
                        Some(view! {
                            <div class="export-mp4-options">
                                <div class="setting-row" style="gap: 4px; align-items: center;">
                                    <span class="export-option-label">"View:"</span>
                                    <select
                                        class="sidebar-select"
                                        on:change=move |ev| {
                                            let val = event_target_value(&ev);
                                            let mode = match val.as_str() {
                                                "scroll" => VideoViewMode::ScrollingView,
                                                _ => VideoViewMode::StaticPlayhead,
                                            };
                                            state.export.video_view_mode().set(mode);
                                        }
                                    >
                                        <option value="static" selected=move || state.export.video_view_mode().get() == VideoViewMode::StaticPlayhead>
                                            "Fixed"
                                        </option>
                                        <option value="scroll" selected=move || state.export.video_view_mode().get() == VideoViewMode::ScrollingView>
                                            "Scrolling"
                                        </option>
                                    </select>
                                </div>
                                <Show when=move || !video_export::is_abstract(state)>
                                    <div class="setting-row">
                                        <label class="export-radio">
                                            <input
                                                type="checkbox"
                                                prop:checked=move || video_export::in_3d(state)
                                                on:change=move |ev| {
                                                    state.export.video_3d().set(Some(event_target_checked(&ev)));
                                                }
                                            />
                                            " 3D"
                                        </label>
                                    </div>
                                </Show>
                                <Show when=move || video_export::wave_pane::offered(state)>
                                    <div class="setting-row">
                                        <label class="export-radio">
                                            <input
                                                type="checkbox"
                                                prop:checked=move || video_export::wave_pane::wanted(state)
                                                on:change=move |ev| {
                                                    state.export.video_wave_below().set(Some(event_target_checked(&ev)));
                                                }
                                            />
                                            " Waveform below"
                                        </label>
                                    </div>
                                </Show>
                                <Show when=move || pip_video::offered(state)>
                                    <div class="setting-row">
                                        <label class="export-radio">
                                            <input
                                                type="checkbox"
                                                prop:checked=move || pip_video::wanted(state)
                                                on:change=move |ev| {
                                                    state.export.video_pip().set(Some(event_target_checked(&ev)));
                                                }
                                            />
                                            " Picture in picture"
                                        </label>
                                    </div>
                                </Show>
                                <Show when=move || video_export::calls::offered(state)>
                                    <div class="setting-row">
                                        <label class="export-radio">
                                            <input
                                                type="checkbox"
                                                prop:checked=move || video_export::calls::wanted(state)
                                                on:change=move |ev| {
                                                    state.export.video_calls().set(Some(event_target_checked(&ev)));
                                                }
                                            />
                                            " Call measurements"
                                        </label>
                                    </div>
                                </Show>
                                <Show when=move || video_export::formants::offered(state)>
                                    <div class="setting-row">
                                        <label class="export-radio">
                                            <input
                                                type="checkbox"
                                                prop:checked=move || video_export::formants::wanted(state)
                                                on:change=move |ev| {
                                                    state.export.video_formants().set(Some(event_target_checked(&ev)));
                                                }
                                            />
                                            " Formants"
                                        </label>
                                    </div>
                                </Show>
                                {move || {
                                    let (total, tags) = annotation_counts();
                                    let chosen = state.export.video_annotations().get();
                                    // A tag chosen for another file stays in the list.
                                    let chosen_missing = match &chosen {
                                        VideoAnnotations::Tag(t) if !tags.iter().any(|(tag, _)| tag == t) => {
                                            Some((t.clone(), 0))
                                        }
                                        _ => None,
                                    };
                                    (total > 0).then(|| view! {
                                        <div class="setting-row" style="gap: 4px; align-items: center;">
                                            <span class="export-option-label">"Annotations:"</span>
                                            <select
                                                class="sidebar-select export-annotations-select"
                                                on:change=move |ev| {
                                                    let val = event_target_value(&ev);
                                                    let choice = VideoAnnotations::from_key(&val);
                                                    crate::settings::set_raw(
                                                        crate::settings::keys::EXPORT_VIDEO_ANNOTATIONS,
                                                        &val,
                                                    );
                                                    state.export.video_annotations().set(choice);
                                                }
                                            >
                                                <option value="none" selected=chosen == VideoAnnotations::None>
                                                    "None"
                                                </option>
                                                <option value="all" selected=chosen == VideoAnnotations::All>
                                                    {format!("All ({total})")}
                                                </option>
                                                {tags.into_iter().chain(chosen_missing).map(|(tag, n)| {
                                                    let selected = chosen == VideoAnnotations::Tag(tag.clone());
                                                    let shown = oversample_core::annotation_tags::Tag::from_stored(&tag).display();
                                                    view! {
                                                        <option value=format!("tag:{tag}") selected=selected>
                                                            {format!("Tagged {shown} ({n})")}
                                                        </option>
                                                    }
                                                }).collect_view()}
                                            </select>
                                        </div>
                                    })
                                }}
                                {move || {
                                    use crate::source_layers::export as sl_export;
                                    let offer = sl_export::offer(state)?;
                                    let context = offer.context.clone();
                                    let label = match offer.wait_secs.and_then(sl_export::wait_text) {
                                        Some(wait) => format!(" Echo separation ({wait})"),
                                        None => " Echo separation".to_string(),
                                    };
                                    Some(view! {
                                        <div class="setting-row">
                                            <label class="export-radio export-source-layers">
                                                <input
                                                    type="checkbox"
                                                    prop:checked=offer.checked
                                                    on:change=move |ev| {
                                                        sl_export::set_checked(state, context.clone(), event_target_checked(&ev));
                                                    }
                                                />
                                                {label}
                                            </label>
                                        </div>
                                    })
                                }}
                                {move || {
                                    let index = state.library.current_index().get()?;
                                    let rate = state.library.files().with(|files| files.get(index).map(|f| f.audio.sample_rate))?;
                                    let sound_top = video_export::crop_hz(state.playback.mode().get(), rate);
                                    let src = video_export::video_source(&state)?;
                                    let chosen = video_export::effective_freq_range(
                                        state.export.video_freq_range().get(),
                                        sound_top,
                                        src.band,
                                    );
                                    let (selection, selection_top) = if src.annotation {
                                        ("Annotation", "0 to annotation's top")
                                    } else {
                                        ("Selection", "0 to selection's top")
                                    };
                                    let options = VideoFreqRange::ALL
                                        .into_iter()
                                        .filter(|&c| video_export::freq_range_offered(c, sound_top, src.band))
                                        .map(|c| {
                                            let label = match c {
                                                VideoFreqRange::View => "Same as the view".to_string(),
                                                VideoFreqRange::Sound => format!(
                                                    "Up to {}",
                                                    crate::format_units::khz(sound_top.unwrap_or(0.0) as i64, 0)
                                                ),
                                                VideoFreqRange::Selection => selection.to_string(),
                                                VideoFreqRange::SelectionTop => selection_top.to_string(),
                                            };
                                            view! {
                                                <option value=c.key() selected=c == chosen>{label}</option>
                                            }
                                        })
                                        .collect_view();
                                    Some(view! {
                                        <div class="setting-row export-option-stacked">
                                            <span class="export-option-label">"Frequency range:"</span>
                                            <select
                                                class="sidebar-select export-freq-range-select"
                                                on:change=move |ev| {
                                                    let val = event_target_value(&ev);
                                                    crate::settings::set_raw(
                                                        crate::settings::keys::EXPORT_VIDEO_FREQ_RANGE,
                                                        &val,
                                                    );
                                                    state.export.video_freq_range().set(VideoFreqRange::from_key(&val));
                                                }
                                            >
                                                {options}
                                            </select>
                                        </div>
                                    })
                                }}
                                <div class="setting-row" style="gap: 4px; align-items: center;">
                                    <span class="export-option-label">"Resolution:"</span>
                                    <select
                                        class="sidebar-select"
                                        on:change=move |ev| {
                                            let val = event_target_value(&ev);
                                            let res = match val.as_str() {
                                                "720" => VideoResolution::Hd720,
                                                "1080" => VideoResolution::Hd1080,
                                                "canvas" => VideoResolution::MatchCanvas,
                                                _ => VideoResolution::Hd720,
                                            };
                                            state.export.video_resolution().set(res);
                                        }
                                    >
                                        <option value="720" selected=move || state.export.video_resolution().get() == VideoResolution::Hd720>
                                            "720p"
                                        </option>
                                        <option value="1080" selected=move || state.export.video_resolution().get() == VideoResolution::Hd1080>
                                            "1080p"
                                        </option>
                                        <option value="canvas" selected=move || state.export.video_resolution().get() == VideoResolution::MatchCanvas>
                                            "Match canvas"
                                        </option>
                                    </select>
                                </div>
                                <div class="setting-row" style="gap: 4px; align-items: center;">
                                    <span class="export-option-label">"Frame rate:"</span>
                                    <select
                                        class="sidebar-select"
                                        on:change=move |ev| {
                                            let fps = match event_target_value(&ev).as_str() {
                                                "60" => VideoFps::Fps60,
                                                _ => VideoFps::Fps30,
                                            };
                                            state.export.video_fps().set(fps);
                                        }
                                    >
                                        <option value="30" selected=move || state.export.video_fps().get() == VideoFps::Fps30>
                                            "30 fps"
                                        </option>
                                        <option value="60" selected=move || state.export.video_fps().get() == VideoFps::Fps60>
                                            "60 fps"
                                        </option>
                                    </select>
                                </div>
                                <div class="setting-row" style="gap: 4px; align-items: center;">
                                    <span class="export-option-label">"Video:"</span>
                                    <select
                                        class="sidebar-select"
                                        on:change=move |ev| {
                                            let val = event_target_value(&ev);
                                            let codec = match val.as_str() {
                                                "av1" => VideoCodec::Av1,
                                                _ => VideoCodec::H264,
                                            };
                                            state.export.video_codec().set(codec);
                                        }
                                    >
                                        <option value="h264" selected=move || state.export.video_codec().get() == VideoCodec::H264>
                                            "H.264"
                                        </option>
                                        <option value="av1" selected=move || state.export.video_codec().get() == VideoCodec::Av1>
                                            "AV1"
                                        </option>
                                    </select>
                                </div>
                                <div class="setting-row" style="gap: 4px; align-items: center;">
                                    <span class="export-option-label">"Audio:"</span>
                                    <select
                                        class="sidebar-select"
                                        on:change=move |ev| {
                                            let val = event_target_value(&ev);
                                            let opt = match val.as_str() {
                                                "aac" => AudioCodecOption::Aac,
                                                "opus" => AudioCodecOption::Opus,
                                                "none" => AudioCodecOption::NoAudio,
                                                _ => AudioCodecOption::Auto,
                                            };
                                            state.export.video_audio_codec().set(opt);
                                        }
                                    >
                                        <option
                                            value="auto"
                                            selected=move || state.export.video_audio_codec().get() == AudioCodecOption::Auto
                                        >
                                            {move || {
                                                let aac = aac_supported.get();
                                                let opus = opus_supported.get();
                                                match (aac, opus) {
                                                    (true, true) => "Auto (AAC/Opus)".to_string(),
                                                    (true, false) => "Auto (AAC)".to_string(),
                                                    (false, true) => "Auto (Opus)".to_string(),
                                                    (false, false) => if audio_encoder_available {
                                                        "Auto (checking\u{2026})".to_string()
                                                    } else {
                                                        "Auto (unavailable)".to_string()
                                                    },
                                                }
                                            }}
                                        </option>
                                        <option
                                            value="aac"
                                            selected=move || state.export.video_audio_codec().get() == AudioCodecOption::Aac
                                            disabled=move || !aac_supported.get()
                                        >
                                            {move || if aac_supported.get() { "AAC" } else { "AAC (unavailable)" }}
                                        </option>
                                        <option
                                            value="opus"
                                            selected=move || state.export.video_audio_codec().get() == AudioCodecOption::Opus
                                            disabled=move || !opus_supported.get()
                                        >
                                            {move || if opus_supported.get() { "Opus" } else { "Opus (unavailable)" }}
                                        </option>
                                        <option
                                            value="none"
                                            selected=move || state.export.video_audio_codec().get() == AudioCodecOption::NoAudio
                                        >
                                            "No audio"
                                        </option>
                                    </select>
                                </div>
                            </div>
                        })
                    } else {
                        None
                    }
                }}

                <div class="setting-row">
                    <label class="export-radio">
                        <input
                            type="checkbox"
                            prop:checked=move || state.export.normalize().get()
                            on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            state.export.normalize().set(on);
                            crate::settings::set_bool(crate::settings::keys::EXPORT_NORMALIZE, on);
                        }
                        />
                        " Normalize peak to \u{2212}3 dBFS"
                    </label>
                </div>

                // Main export button
                <div class="setting-row" style="gap: 4px; align-items: center;">
                    <OffButton
                        class="sidebar-btn"
                        attr:style="flex: 1;"
                        on_press=Callback::new(on_export_click)
                        off=Signal::derive(move || off::copy_recording(state))
                        disabled=Signal::derive(export_disabled)
                    >
                        {export_button_text}
                    </OffButton>
                </div>

                {move || too_long().map(|t| view! {
                    <div class="export-detail export-too-long">{export::too_long_text(&state, t, state.export.format().get())}</div>
                })}

                // What the export will save
                {move || file_names().map(|names| {
                    let label = if names.len() > 1 { "File names" } else { "File name" };
                    const SHOWN: usize = 4;
                    let more = names.len().saturating_sub(SHOWN);
                    view! {
                        <div class="export-detail">
                            <span class="export-detail-label">{label}</span>
                            {names.into_iter().take(SHOWN).map(|n| view! {
                                <span class="export-file-name">{n}</span>
                            }).collect_view()}
                            {(more > 0).then(|| view! {
                                <span class="export-detail-label">{format!("and {more} more")}</span>
                            })}
                        </div>
                    }
                })}
                {move || {
                    export::get_export_info(&state)
                        .and_then(|info| info.estimated_duration_secs)
                        .map(|dur| view! {
                            <div class="export-detail">
                                <span class="export-detail-label">"Length"</span>
                                <span>{crate::format_time::format_duration_compact(dur)}</span>
                            </div>
                        })
                }}

                // Progress bar and status text
                {move || {
                    let progress = state.export.progress().get();
                    let status = state.export.status().get();

                    if progress.is_some() || status.is_some() {
                        let status_text = status.unwrap_or_else(|| "Exporting...".to_string());
                        let is_error = status_text.starts_with("Export failed");
                        Some(view! {
                            <div class="export-progress">
                                {progress.map(|p| view! {
                                    <div class="export-progress-bar">
                                        <div
                                            class="export-progress-fill"
                                            style=move || format!("width: {}%", (p * 100.0) as u32)
                                        ></div>
                                    </div>
                                })}
                                <div
                                    class=if is_error { "export-progress-text export-error" } else { "export-progress-text" }
                                >
                                    {status_text}
                                </div>
                                {if !is_error && progress.is_some() {
                                    Some(view! {
                                        <button
                                            class="sidebar-btn"
                                            style="margin-top: 4px;"
                                            on:click=move |_| {
                                                state.export.cancel().set(true);
                                            }
                                        >
                                            "Cancel"
                                        </button>
                                    })
                                } else {
                                    None
                                }}
                            </div>
                        })
                    } else {
                        None
                    }
                }}

        </div>
    }
}

/// Collapsible "Annotation files" section of the Annotations tab: save,
/// import, and export the annotations for Xeno-canto.
#[component]
pub fn AnnotationFilesSection(
    on_export_batm: Callback<()>,
    on_save_sidecar: Callback<()>,
    on_import_batm: Callback<()>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let xc_form_open = RwSignal::new(false);

    view! {
        <div class="export-section">
            <div
                class="export-section-header"
                on:click=move |_| state.export.section_open().update(|v| *v = !*v)
            >
                <span class=move || if state.export.section_open().get() {
                    "export-toggle-arrow open"
                } else {
                    "export-toggle-arrow"
                }>
                    <Icon kind=Icon::ChevronRight />
                </span>
                " Annotation files"
            </div>

            <div class=move || if state.export.section_open().get() {
                "export-section-body open"
            } else {
                "export-section-body"
            }>
                // .batm section
                <div class="setting-row" style="gap: 4px; margin-top: 4px;">
                    {if state.is_tauri {
                        view! {
                            <OffButton
                                class="sidebar-btn"
                                attr:style="flex: 1;"
                                on_press=Callback::new(move |_| on_save_sidecar.run(()))
                                off=Signal::derive(move || off::save_beside(state))
                                title="Save a .batm beside the recording"
                            >
                                "Save .batm"
                            </OffButton>
                            <OffButton
                                class="sidebar-btn"
                                attr:style="flex: 1;"
                                on_press=Callback::new(move |_| on_export_batm.run(()))
                                off=Signal::derive(move || off::save_annotations(state))
                                title="Export .batm to a chosen location"
                            >
                                "Save as\u{2026}"
                            </OffButton>
                        }.into_any()
                    } else {
                        view! {
                            <OffButton
                                class="sidebar-btn"
                                attr:style="flex: 1;"
                                on_press=Callback::new(move |_| on_export_batm.run(()))
                                off=Signal::derive(move || off::save_annotations(state))
                            >
                                "Export .batm"
                            </OffButton>
                        }.into_any()
                    }}
                    <button
                        class="sidebar-btn"
                        style="flex: 1;"
                        on:click={
                            let cb = on_import_batm;
                            move |_: web_sys::MouseEvent| cb.run(())
                        }
                        title="Add annotations from a .batm file, or from a Xeno-canto Annota-JSON file (.json), such as the file from XC's \"Download annotations\" link."
                    >
                        "Import .batm/.json"
                    </button>
                </div>
                <div class="setting-row" style="gap: 4px;">
                    <OffButton
                        class=Signal::derive(move || {
                            if xc_form_open.get() { "sidebar-btn active" } else { "sidebar-btn" }.to_string()
                        })
                        attr:style="flex: 1;"
                        on_press=Callback::new(move |_| xc_form_open.update(|o| *o = !*o))
                        // The open form can always be closed.
                        off=Signal::derive(move || {
                            if xc_form_open.get() { None } else { off::export_xc(state) }
                        })
                        title="Save this recording's annotations as an Annota-JSON file, the format Xeno-canto accepts for uploads."
                    >
                        "Export for XC"
                    </OffButton>
                </div>
                {move || xc_form_open.get().then(|| view! {
                    <crate::components::file_sidebar::xc_annotation_export::XcAnnotationExport
                        on_close=Callback::new(move |()| xc_form_open.set(false))
                    />
                })}
            </div>
        </div>
    }
}
