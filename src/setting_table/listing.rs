//! For each state struct that holds settings, every field with the table
//! entries that read it, or the reason it is not in the table.
//!
//! Each listing destructures its struct with every field named and no `..`,
//! so adding a field to one of these structs stops the build until the field
//! is listed here. A host test checks that every key named here is in the
//! table and that every table entry is named by some field.
//!
//! Structs not listed, because none of their fields is a display or playback
//! setting: `LibraryState`, `MicState`, `RecordingMetaState`, `PanelsState`,
//! `StatusState`, `ClassifierState`, `PsdState`, `ProjectState`,
//! `DriveState`, `SourceLayersState` (its settings are left out: see
//! [`LEFT_OUT_ELSEWHERE`]). `FocusStack` and `AfterModes` have private
//! fields, so their listings are the `focus_stack` and `after` fields of the
//! structs that hold them.

use crate::state::*;

/// How one field of a state struct relates to the table.
#[derive(Clone, Copy, Debug)]
pub enum Listed {
    /// Read and written by these entries.
    In(&'static [&'static str]),
    /// Not a setting: state of a drag, of playback, a cache, a result, or
    /// worked out from other settings.
    NotSetting(&'static str),
    /// A setting the table leaves out, with the reason.
    LeftOut(&'static str),
}

/// The fields of one state struct.
pub struct Listing {
    pub name: &'static str,
    pub fields: Vec<(&'static str, Listed)>,
}

use Listed::{In, LeftOut, NotSetting};

/// Lists the fields of `$ty`. The destructure in the closure names every
/// field, so the build fails when `$ty` gains a field that is not listed.
macro_rules! listing {
    ($ty:ident { $($field:ident => $listed:expr),* $(,)? }) => {{
        let _every_field_is_listed = |v: &$ty| {
            let $ty { $($field: _),* } = v;
        };
        Listing {
            name: stringify!($ty),
            fields: vec![$((stringify!($field), $listed)),*],
        }
    }};
}

const DRAG: Listed = NotSetting("state of a drag or hover in progress");
const PLAYING: Listed = NotSetting("state of playback in progress");
const CACHE: Listed = NotSetting("a cache or a measurement");
const RESULT: Listed = NotSetting("the result of a scan or measurement");
const OPEN: Listed = NotSetting("whether a panel, menu or dialog is open");
const DERIVED: Listed = NotSetting("worked out by an Effect from other settings");

/// Every listing.
pub fn listings() -> Vec<Listing> {
    vec![
        listing!(SpectState {
            display => In(&["view.flow.algorithm"]),
            floor_db => NotSetting("always minus `range_db`; written by the entry view.range_db"),
            range_db => In(&["view.range_db"]),
            gamma => In(&["view.contrast"]),
            gain_db => In(&["view.gain_db"]),
            debug_tiles => In(&["view.debug_tiles"]),
            fft_mode => In(&["view.fft"]),
            loudest_freq_line => In(&["overlays.loudest_line"]),
            smear => In(&["view.smear"]),
            view_3d => In(&["view.three_d"]),
            tilt_3d => In(&["view.three_d_tilt_deg"]),
            height_3d => In(&["view.three_d_height_pct"]),
            colormap_preference => In(&["view.colormap"]),
            hfr_colormap_preference => In(&["view.colormap_hfr"]),
            auto_range => In(&["view.range_auto"]),
            noise_floors => CACHE,
        }),
        listing!(ViewState {
            zoom_level => In(&["view.zoom"]),
            scroll_offset => In(&["view.scroll_secs"]),
            min_display_freq => In(&["view.freq_range_hz"]),
            max_display_freq => In(&["view.freq_range_hz"]),
            follow_cursor => In(&["view.follow_cursor"]),
            playhead_position => In(&["view.playhead_position"]),
            follow_suspended => PLAYING,
            follow_visible_since => PLAYING,
            pre_play_scroll => PLAYING,
            user_panned_during_playback => PLAYING,
        }),
        listing!(ViewModeState {
            channel_view => In(&["hear.channels"]),
            hfr_enabled => NotSetting("a copy of the focus stack's HFR switch, kept by `sync_focus_outputs`"),
            waveform_view => In(&["view.wave.mode"]),
            wave_overlay_lr => In(&["view.wave.overlay_lr"]),
            wave_lanes_shared => In(&["view.wave.same_gain"]),
            overview_view => In(&["view.overview"]),
            nav_history => NotSetting("navigation history"),
            nav_index => NotSetting("navigation history"),
            bookmarks => NotSetting("bookmarks are marks in the recording"),
            tile_ready_signal => CACHE,
            bg_preload_gen => CACHE,
            spectrogram_canvas_width => CACHE,
            main_view => In(&["view.main_view"]),
            last_spectrogram_kind => DERIVED,
            zc_auto_from => NotSetting("the view a .zc file switched away from"),
            output_freq_highlight => DRAG,
            output_snap => In(&["hear.output_snap"]),
            fine_output_open => OPEN,
            always_show_view_range => LeftOut("no effect: only FreqRangeButton reads it, and nothing mounts that component"),
            shield_style => In(&["view.freq_flags"]),
            focus_stack => In(&["hear.hfr_band_hz", "hear.hfr", "hear.mode_saved", "hear.band_pass_saved"]),
            clean_view => LeftOut("true only while the backtick key is held: a key held down, not a choice to restore"),
            low_gain_shown => In(&["overlays.low_gain"]),
        }),
        listing!(FlowState {
            enabled => LeftOut("no control sets it"),
            intensity_gate => In(&["view.flow.intensity_gate"]),
            gate => In(&["view.flow.gate"]),
            opacity => LeftOut("no control sets it"),
            shift_gain => In(&["view.flow.color_gain"]),
            color_gamma => In(&["view.flow.contrast"]),
            color_scheme => In(&["view.flow.colors"]),
        }),
        listing!(ChromaState {
            colormap => In(&["view.chroma.colors"]),
            gain => In(&["view.chroma.gain_db"]),
            gamma => In(&["view.chroma.contrast"]),
            range => In(&["view.chroma.range"]),
            source => In(&["view.chroma.source"]),
            adapt => In(&["view.chroma.adapt"]),
            floor_db => In(&["view.chroma.floor_db"]),
        }),
        listing!(ResonatorState {
            bandwidth_hz => In(&["view.resonators.bandwidth_hz"]),
            bandwidth_auto => In(&["view.resonators.bandwidth_auto"]),
            alpha_mode => In(&["view.resonators.alpha"]),
            q => In(&["view.resonators.q"]),
            hybrid_mode => In(&["view.resonators.hybrid"]),
            fft_mode => In(&["view.resonators.bins"]),
            auto_quality => In(&["view.resonators.auto_quality"]),
            layout => In(&["view.resonators.layout"]),
            viewport_bins => In(&["view.resonators.viewport_bins"]),
            viewport_range => CACHE,
        }),
        listing!(TransformState {
            het_frequency => In(&["hear.het.carrier_hz"]),
            het_cutoff => In(&["hear.het.range_hz"]),
            het_ssb_comb => In(&["hear.het.comb"]),
            het_comb => In(&[
                "hear.het.comb.band_width_hz",
                "hear.het.comb.edge_hz",
                "hear.het.comb.heard_low_hz",
                "hear.het.comb.step_hz",
                "hear.het.comb.left_to_right",
            ]),
            het_comb_count => In(&["hear.het.carrier_count"]),
            het_comb_spacing => In(&["hear.het.spacing_hz"]),
            het_comb_auto => In(&["hear.het.carriers_auto"]),
            het_interacting => DRAG,
            het_freq_auto => In(&["hear.het.carrier_auto"]),
            het_cutoff_auto => In(&["hear.het.range_auto"]),
            te_factor => In(&["hear.te.factor"]),
            te_factor_auto => In(&["hear.te.factor_auto"]),
            ps_factor => In(&["hear.ps.factor"]),
            ps_factor_auto => In(&["hear.ps.factor_auto"]),
            ps_offset_hz => In(&["hear.ps.offset_hz"]),
            zc_factor => In(&["hear.zc.division"]),
            after => In(&[
                "hear.het.then_pitch",
                "hear.het.then_te",
                "hear.te.then_pitch",
                "hear.ps.then_te",
                "hear.zc.then_pitch",
                "hear.zc.then_te",
            ]),
            het_pitch_auto => In(&["hear.het.then_pitch_auto"]),
        }),
        listing!(FilterState {
            enabled => NotSetting("worked out by Effect D from PASS, the mode and the HFR band; `FileSettings` keeps it"),
            band_mode => In(&["hear.eq.bands"]),
            freq_low => In(&["hear.band_hz"]),
            freq_high => In(&["hear.band_hz"]),
            db_below => In(&["hear.eq.below_db"]),
            db_selected => In(&["hear.eq.band_db"]),
            db_harmonics => In(&["hear.eq.harmonics_db"]),
            db_above => In(&["hear.eq.above_db"]),
            hovering_band => DRAG,
            quality => In(&["hear.band_pass_quality"]),
            bandpass_mode => In(&["hear.band_pass"]),
            bandpass_range => In(&["hear.band_pass_follows"]),
            band_ff_freq_lo => NotSetting("output of the focus stack, worked out by `sync_focus_outputs`"),
            band_ff_freq_hi => NotSetting("output of the focus stack, worked out by `sync_focus_outputs`"),
            band_ff_dragging => DRAG,
        }),
        listing!(GainState {
            db => In(&["hear.gain.db_hfr_off", "hear.gain.db_hfr_on"]),
            db_stash => In(&["hear.gain.db_hfr_off", "hear.gain.db_hfr_on"]),
            live_db => In(&["hear.gain.live_db"]),
            auto => NotSetting("whether the gain mode is Peak or AGC; written by the entry hear.gain.mode"),
            mode => In(&["hear.gain.mode"]),
            mode_last_auto => In(&["hear.gain.last_auto_mode"]),
            peak_source => In(&["hear.gain.peak_from"]),
            selection_peak_cache => CACHE,
            processed_peak_cache => CACHE,
            peak_scanning => CACHE,
            held_auto_db => PLAYING,
            wave_view_db => In(&["view.wave.gain_db"]),
            wave_view_auto => In(&["view.wave.gain_auto"]),
        }),
        listing!(NotchState {
            enabled => In(&["hear.noise.notch"]),
            bands => In(&["hear.noise.notch_bands"]),
            detecting => RESULT,
            profile_name => In(&["hear.noise.profile_name"]),
            hovering_band => DRAG,
            shown => In(&["overlays.notch_bands"]),
        }),
        listing!(NoiseReduceState {
            enabled => In(&["hear.noise.reduction"]),
            strength => In(&["hear.noise.reduction_strength"]),
            floor => In(&["hear.noise.floor"]),
            learning => RESULT,
        }),
        listing!(DenoiseState {
            status => RESULT,
            model_stored => CACHE,
            strength => In(&["hear.noise.denoised_copy_strength"]),
        }),
        listing!(DisplayState {
            auto_gain => DERIVED,
            eq => DERIVED,
            noise_filter => DERIVED,
            transform => DERIVED,
            zc_saved_auto_gain => DERIVED,
            zc_saved_eq => DERIVED,
            zc_saved_noise_filter => DERIVED,
            normal_saved_auto_gain => DERIVED,
            normal_saved_eq => DERIVED,
            normal_saved_noise_filter => DERIVED,
            xform_enabled => In(&["view.xform.on"]),
            filter_eq => In(&["view.xform.pass"]),
            filter_notch => In(&["view.xform.notch"]),
            filter_nr => In(&["view.xform.noise_reduction"]),
            filter_transform => In(&["view.xform.mode"]),
            filter_gain => In(&["view.xform.gain"]),
            filter_decimate => In(&["view.xform.resampling"]),
            gain_boost => DERIVED,
            decimate_rate => In(&["view.xform.resampling_hz"]),
            decimate_effective => DERIVED,
            browser_sample_rate => CACHE,
            auto_noise_floor => CACHE,
        }),
        listing!(AnnotationsState {
            store => NotSetting("the annotations themselves"),
            dirty => NotSetting("whether annotations need saving"),
            selected_ids => NotSetting("a selection in a list"),
            last_clicked_id => NotSetting("a selection in a list"),
            selection_auto_focus => NotSetting("app preference: Set HFR band from > Selection"),
            auto_focus => NotSetting("app preference: Set HFR band from > Annotation"),
            export_use_region_focus => LeftOut("no control sets it; always true"),
            dragging_id => DRAG,
            drop_target => DRAG,
            undo_stack => NotSetting("undo history"),
            drag_handle => DRAG,
            hover_handle => DRAG,
            drag_original => DRAG,
            editing => OPEN,
            is_new_edit => OPEN,
            visible => In(&["overlays.annotations"]),
            cues_shown => In(&["overlays.cue_points"]),
        }),
        listing!(CallDetectionState {
            params => In(&["corrections.lowest_bat_hz"]),
            scanned => RESULT,
            band_hz => RESULT,
            content_top_hz => RESULT,
            combined_asked => RESULT,
            detected => RESULT,
            trains => RESULT,
            boxes_shown => In(&["overlays.detections"]),
            selected_index => NotSetting("a selection in a list"),
            hovered_index => DRAG,
            scanning => RESULT,
            scan_generation => RESULT,
            progress => RESULT,
            method => In(&["overlays.detections.method"]),
            bat_pick => LeftOut("BattyBirdNET region for a scan: a scan setting, not in the inventory"),
            min_confidence => In(&["overlays.detections.min_confidence_birdnet"]),
            perch_min_confidence => In(&["overlays.detections.min_confidence_perch"]),
            v3_min_confidence => In(&["overlays.detections.min_confidence_v3"]),
            mark_unexpected => LeftOut("a scan setting, not in the inventory"),
            selected_window => NotSetting("a selection in a list"),
            preview => DRAG,
            strip_species => In(&["overlays.strips.species"]),
            strip_hidden => In(&["overlays.strips.hidden"]),
            strip_components => In(&["overlays.strips.components"]),
            sound_groups => In(&["overlays.strips.sound_groups"]),
            sound_group_count => In(&["overlays.strips.sound_group_count"]),
            bird_boxes => LeftOut("decides whether Analyse makes bird boxes: a scan setting (inventory 2.2)"),
            box_min_confidence => In(&["overlays.detections.min_box_confidence"]),
            box_calls => In(&["overlays.detections.box_per_call"]),
            hover_box => DRAG,
            picked_box => NotSetting("a selection in the picture"),
        }),
        listing!(VoiceState {
            show_on_spectrogram => In(&["overlays.voice"]),
            ceiling => In(&["overlays.voice.formants_up_to"]),
            used => NotSetting("set when the Voice tab is first shown"),
            result => RESULT,
            progress => RESULT,
            not_measured => RESULT,
        }),
        listing!(BatBookState {
            open => In(&["overlays.bat_book"]),
            mode => In(&["overlays.bat_book.region"]),
            region => DERIVED,
            auto_resolved => DERIVED,
            favourites => NotSetting("app preference: starred regions"),
            selected_ids => LeftOut("choosing species is done by a handler that also puts the Bat book band over the HFR band and turns HFR on (inventory 4.3); a raw write would show the species without their band"),
            ref_open => DERIVED,
            call_form => In(&["overlays.bat_book.call_form"]),
            shown_id => NotSetting("a selection in a list"),
            spect_size => CACHE,
            lane_px => CACHE,
            float_left => DRAG,
            info_open => OPEN,
            panel_warning => DERIVED,
            chosen_ids => NotSetting("app preference: the species menu's Chosen species list"),
            picked_for_file => NotSetting("which file the user last chose a species for"),
            last_clicked_id => NotSetting("a selection in a list"),
            auto_focus => NotSetting("app preference: Set HFR band from > Bat book"),
        }),
        listing!(ExportState {
            section_open => OPEN,
            format => In(&["export.format"]),
            wav_depth => In(&["export.wav_depth"]),
            normalize => In(&["export.normalize"]),
            progress => PLAYING,
            status => PLAYING,
            cancel => PLAYING,
            video_resolution => In(&["export.video_resolution"]),
            video_fps => In(&["export.video_fps"]),
            video_3d => In(&["export.video_3d"]),
            video_codec => In(&["export.video_codec"]),
            video_audio_codec => In(&["export.video_audio_codec"]),
            video_view_mode => In(&["export.video_view"]),
            video_annotations => In(&["export.video_annotations"]),
            video_freq_range => In(&["export.video_freq_range"]),
            video_source_layers => LeftOut("holds the export it was ticked for (file, selection, annotations); development builds only"),
        }),
        listing!(PlaybackState {
            mode => In(&["hear.mode"]),
            modes_extra => In(&["hear.modes_extra"]),
            paused_hfr_for_normal => PLAYING,
            is_playing => PLAYING,
            is_buffering => PLAYING,
            playhead_time => PLAYING,
            active_selection => PLAYING,
            start_mode => In(&["play.start_mode"]),
            record_mode => NotSetting("a recording setting (inventory 3)"),
            from_here_time => PLAYING,
            item => LeftOut("the item that the play button beside \"...\" is playing: state of playback, not a choice to restore"),
        }),
        listing!(TimelineState {
            selected_file_indices => NotSetting("a selection in a list"),
            active => NotSetting("the open timeline"),
            active_track => NotSetting("the open timeline"),
            selecting => OPEN,
            clip_file_indices => NotSetting("the open timeline's files"),
            only_row => In(&["play.timeline_solo_row"]),
            arrangement => LeftOut("a project's timeline layout, kept in the .batproj (inventory 2.10)"),
            active_definition_id => NotSetting("the open timeline"),
            show_clock_time => In(&["view.clock_time"]),
        }),
        listing!(InteractionState {
            selection => In(&["play.selection"]),
            last_selection => NotSetting("the previous selection"),
            is_dragging => DRAG,
            pointer_is_down => DRAG,
            mouse_freq => DRAG,
            mouse_canvas_x => DRAG,
            mouse_in_label_area => DRAG,
            label_hover_opacity => DRAG,
            canvas_tool => In(&["view.canvas_tool"]),
            spec_drag_handle => DRAG,
            spec_hover_handle => DRAG,
            axis_drag_start_freq => DRAG,
            axis_drag_current_freq => DRAG,
            cursor_time => DRAG,
            active_focus => NotSetting("which part of the screen has the keyboard"),
            selection_overflow_open => OPEN,
            annotation_overflow_open => OPEN,
        }),
        listing!(DialogsState {
            bookmark_popup => OPEN,
            settings_open => OPEN,
            privacy_settings => OPEN,
            about => OPEN,
            background_audio_hint => OPEN,
            background_hint_dismissed => NotSetting("a hint was closed"),
            notif_rationale => OPEN,
            notif_perm_asked => NotSetting("a hint was shown"),
            notif_hidden_notice => OPEN,
            notif_hidden_notice_dismissed => NotSetting("a hint was closed"),
            mic_access_notice => OPEN,
            precise_location_notice => OPEN,
            xc_browser_open => OPEN,
            wiki_browser_open => OPEN,
            find_recordings_open => OPEN,
            surface_3d => OPEN,
            hfr_tour_step => OPEN,
            hfr_nudge => OPEN,
            hfr_nudge_shown => NotSetting("a hint was shown this session"),
            hfr_nudge_enabled => In(&["play.hfr_nudge"]),
            gain_nudge => OPEN,
            gain_nudge_shown => NotSetting("a hint was shown this session"),
            gain_nudge_enabled => In(&["hear.gain.nudge"]),
        }),
    ]
}

/// Settings of the inventory that are not fields of the structs above, and
/// why the table leaves them out.
pub const LEFT_OUT_ELSEWHERE: &[(&str, &str)] = &[
    (
        "source_layers.enabled (Source layers overlay)",
        "an Effect saves it in localStorage whenever it changes, so a write from the table would replace the user's saved choice; it also starts a model download. Development builds only",
    ),
    (
        "source_layers.shown, source_layers.detail_from (its layers, and Detail)",
        "settings of the Source layers overlay, which the table leaves out",
    ),
    (
        "noise Sensitivity",
        "a local signal of the Noise menu, not app state",
    ),
    (
        "mic.channel_picks, mic.channel_mode (mic Channels)",
        "recording input, per device, not playback",
    ),
    (
        "Annotation.play (Play with)",
        "kept on each annotation in the .batm, not in app state",
    ),
    (
        "AnnotationSet.time_expansion (Correct for ×10 time expansion)",
        "changing it reads the file at another rate (`te_correction::set_time_expansion`), not a value to write",
    ),
    (
        "AnnotationSet.lowest_bat_hz (This recording only)",
        "`set_file_lowest_bat_hz` saves the .batm when it changes, so a write from the table would change the file",
    ),
    (
        "AnnotationSet.noise_profile",
        "saved from the live notch bands and noise floor, which are entries",
    ),
    (
        "ProjectFile.time_offset_secs, recording_start_override_ms",
        "a project's clock corrections, kept in the .batproj",
    ),
];
