//! The settings popup of the playback mode in use, opened by clicking the
//! mode's button again (mode_button.rs).
//!
//! No handler here sets the playback mode: the popup only shows while its
//! mode is the one in use. Setting it, even to the same mode, made the whole
//! popup again, and a slider could not be dragged because it was replaced on
//! the first step.

use crate::after_mode::{takes_pitch, takes_te, AfterMode};
use crate::audio::streaming_playback::het_carriers_for;
use crate::components::factor_row::{FactorKind, FactorRow};
use crate::components::fine_output::{freeze_spectrogram, FineOutputSection, COMB_MIN_STEP_HZ};
use crate::components::khz_row::KhzRow;
use crate::components::mode_button::{ssb_bands, toggle_auto, AutoSetting, LP_CUTOFF_RANGE_HZ};
use crate::components::mode_reset::ModeTitle;
use crate::dsp::heterodyne::{CombBands, CombTuning};
use crate::dsp::pitch_shift::PitchFactor;
use crate::dsp::ultrasonic::HEARING_LIMIT_HZ;
use crate::components::fine_output::offset_text;
use crate::heard_map::{
    mode_map, played_map, played_mode_map, played_scale_after, scale_after, speed, speed_text,
    times_text, HeardMap,
};
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode, SpectrogramHandle};
use leptos::prelude::*;

pub(crate) const TE_FACTOR_TITLE: &str =
    "How many times slower the recording plays. Below 1 is faster: 0.5 plays twice as fast.";
pub(crate) const PS_FACTOR_TITLE: &str =
    "What every frequency is divided by. Below 1 raises the pitch: 0.5 doubles every frequency.";
pub(crate) const ZC_DIVISION_TITLE: &str =
    "What every frequency is divided by: a whole number from 2 to 32.";
const AFTER_PITCH_TITLE: &str = "Changes the pitch but not the speed. 2 halves every frequency you hear, 0.5 doubles every frequency.";
const AFTER_TE_TITLE: &str = "Changes the speed and the pitch together. 2 plays at half speed and halves every frequency you hear.";

/// The furthest the Offset slider goes either way when no HFR band is set.
const OFFSET_WITHOUT_BAND_HZ: f64 = 10_000.0;
/// The least it goes up, for a band that is already heard near 20 kHz.
const LEAST_MAX_OFFSET_HZ: f64 = 1_000.0;

/// How far the PS offset can go down and up: from the low edge `lo` of the HFR
/// band heard at 0 Hz to its high edge `hi` heard at the highest frequency
/// people can hear. `scale` is the pitch shift, and `after` what is added to
/// the mode.
fn offset_range((lo, hi): (f64, f64), scale: f64, after: f64) -> (f64, f64) {
    if hi <= lo {
        return (-OFFSET_WITHOUT_BAND_HZ, OFFSET_WITHOUT_BAND_HZ);
    }
    let up = HEARING_LIMIT_HZ / after - hi * scale;
    (-lo * scale, up.max(LEAST_MAX_OFFSET_HZ))
}

/// Presets for TE and PS. The owner cut six to three on 2026-11-20 (the rows
/// of factor buttons were too much), then asked for 8 and 32 back on
/// 2026-11-22. Other factors come from the slider (to 40 for TE, 32 for PS),
/// the typed field (to 256) and "Fine output adjustment".
const PRESETS: [f64; 5] = [4.0, 8.0, 10.0, 16.0, 32.0];

/// The settings of the playback mode in use.
#[component]
pub(crate) fn ModeSettingsBody() -> impl IntoView {
    let state = expect_context::<AppState>();
    // A memo, so that the controls are only made again for another mode.
    let mode = Memo::new(move |_| state.playback.mode().get());
    view! {
        <div class="mode-settings">
            <Show when=move || state.hearing_live() && state.mic.mute_output().get()>
                <div style="padding: 6px 8px; background: rgba(255, 200, 0, 0.12); border: 1px solid rgba(255, 200, 0, 0.5); border-radius: 4px; margin: 0 4px 6px;">
                    <div style="font-size: 11px; color: #ffcc00; line-height: 1.3; margin-bottom: 4px;">
                        "Live mic output is muted (warm-up). Spectrogram still updates."
                    </div>
                    <button class="layer-panel-opt"
                        style="width: 100%;"
                        on:click=move |_| state.mic.mute_output().set(false)
                        title="Unmute speaker output"
                    >"Unmute"</button>
                </div>
            </Show>
            {move || match mode.get() {
                PlaybackMode::Normal => view! { <NormalNote/> }.into_any(),
                mode => view! {
                    <ModeTitle mode/>
                    {match mode {
                        PlaybackMode::Heterodyne => view! { <HetSettings/> }.into_any(),
                        PlaybackMode::TimeExpansion => view! { <TeSettings/> }.into_any(),
                        PlaybackMode::PitchShift => view! { <PsSettings/> }.into_any(),
                        _ => view! { <ZcSettings/> }.into_any(),
                    }}
                    <AfterRows mode/>
                    <ModeResult mode/>
                    <HeardSummary mode/>
                    <FineOutputSection mode/>
                }.into_any(),
            }}
        </div>
    }
}

/// 1:1 has no settings. The popup only says when the HFR band can't be heard.
#[component]
fn NormalNote() -> impl IntoView {
    let state = expect_context::<AppState>();
    move || {
        (state.filter.band_ff_freq_lo().get() >= HEARING_LIMIT_HZ).then(|| view! {
            <div style="padding: 8px 10px; font-size: 11px; color: #e0a030; line-height: 1.35;">
                "Band is above human hearing. 1:1 mode won\u{2019}t make it audible — try HET, TE, or PS."
            </div>
        })
    }
}

/// An "Auto" button.
#[component]
fn AutoButton(
    #[prop(into)] on: Signal<bool>,
    title: &'static str,
    toggle: impl Fn() + 'static,
) -> impl IntoView {
    view! {
        <button class=move || if on.get() { "auto-toggle on" } else { "auto-toggle" }
            aria-pressed=move || on.get().to_string()
            on:click=move |_| toggle()
            title=title
        >"Auto"</button>
    }
}

/// A button is "sel" when the user chose its value, and "auto-derived" when
/// Auto chose it.
fn preset_class(matches: bool, auto: bool) -> &'static str {
    match (matches, auto) {
        (true, false) => "factor-preset sel",
        (true, true) => "factor-preset auto-derived",
        _ => "factor-preset",
    }
}

#[component]
fn FactorPresets(
    kind: FactorKind,
    /// The stored factor.
    #[prop(into)]
    value: Signal<f64>,
    #[prop(into)] auto: Signal<bool>,
    set: impl Fn(f64) + Copy + 'static,
) -> impl IntoView {
    view! {
        <div class="factor-presets">
            {PRESETS.map(|factor| view! {
                <button
                    class=move || preset_class((value.get() - factor).abs() < 0.01, auto.get())
                    on:click=move |_| set(factor)
                >{kind.text(factor)}</button>
            }).collect_view()}
        </div>
    }
}

// ── HET ─────────────────────────────────────────────────────────────────────

#[component]
fn HetSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let comb_in_use = Memo::new(move |_| ssb_bands(state).is_some());
    let pick_carriers = move |comb: bool, count: Option<u32>| {
        t.het_comb_auto().set(false);
        t.het_ssb_comb().set(comb);
        if let Some(count) = count {
            t.het_comb_count().set(count);
        }
    };
    view! {
        // First, so that the buttons stay in place when the rows below come
        // and go.
        <div class="layer-panel-slider-row">
            <label title="Carriers: the frequencies the heterodyne is tuned to. More carriers cover more of the HFR band.">"Carriers"</label>
            <div class="het-carriers">
                {(1u32..=5).map(|n| view! {
                    <button
                        class=move || preset_class(
                            !t.het_ssb_comb().get() && t.het_comb_count().get() == n,
                            t.het_comb_auto().get(),
                        )
                        on:click=move |_| pick_carriers(false, Some(n))
                        title=if n == 1 {
                            "1 carrier, like a heterodyne bat detector. Only calls within the range of the carrier are heard.".to_string()
                        } else {
                            format!("{n} carriers, evenly spaced. Calls at a carrier's frequency or midway between two carriers can be hard to hear.")
                        }
                    >{n.to_string()}</button>
                }).collect_view()}
                <button
                    class=move || preset_class(t.het_ssb_comb().get(), t.het_comb_auto().get())
                    on:click=move |_| pick_carriers(true, None)
                    title="Calls anywhere in the HFR band are heard, without tuning. The HFR band is split into bands, and a sweeping call jumps in pitch from one band to the next."
                >"Comb"</button>
            </div>
            <AutoButton on=Signal::derive(move || t.het_comb_auto().get())
                title="Auto: set Carriers from the HFR band. Uses Comb if the HFR band is more than 30 kHz wide, otherwise usually 1 carrier."
                toggle=move || t.het_comb_auto().update(|v| *v = !*v)
            />
        </div>
        {move || if comb_in_use.get() {
            view! { <CombRows/> }.into_any()
        } else {
            view! { <CarrierRows/> }.into_any()
        }}
    }
}

/// The rows of HET with 1 to 5 carriers.
#[component]
fn CarrierRows() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let several = Memo::new(move |_| !t.het_ssb_comb().get() && t.het_comb_count().get() > 1);
    let nyquist = Memo::new(move |_| {
        state.library.current_index().track();
        state.library.files().track();
        state.mic.sample_rate().track();
        crate::components::hfr_switch::nyquist_for_current(state).max(1_000.0)
    });
    // The handles of the spectrogram that a row stands for are lit while the
    // pointer is over the row.
    let light = move |handle: Option<SpectrogramHandle>| {
        t.het_interacting().set(handle.is_some());
        state.interaction.spec_hover_handle().set(handle);
    };
    on_cleanup(move || light(None));
    view! {
        <div on:mouseenter=move |_| light(Some(SpectrogramHandle::HetCenter))
            on:mouseleave=move |_| light(None)
        >
            <KhzRow id="het-carrier"
                label=Signal::derive(move || if several.get() { "Lowest carrier" } else { "Carrier" })
                title=Signal::derive(move || if several.get() {
                    "Moves all the carriers up or down and keeps their spacing. You can also drag the lowest carrier at the right edge of the spectrogram."
                } else {
                    "The frequency the heterodyne is tuned to. You can also drag the carrier at the right edge of the spectrogram."
                })
                range=Signal::derive(move || (0.0, nyquist.get()))
                step=500.0
                value=Signal::derive(move || t.het_frequency().get())
                set=move |hz| {
                    t.het_freq_auto().set(false);
                    t.het_frequency().set(hz);
                }
            >
                <AutoButton on=Signal::derive(move || t.het_freq_auto().get())
                    title="Auto: set the carrier from the HFR band"
                    toggle=move || toggle_auto(state, AutoSetting::HetCarrier)
                />
            </KhzRow>
        </div>
        <div on:mouseenter=move |_| light(Some(SpectrogramHandle::HetBandUpper))
            on:mouseleave=move |_| light(None)
        >
            <KhzRow id="het-cutoff" label="Range" sign="\u{00B1}"
                title="Frequencies up to this far above or below a carrier are heard. You can also drag the edges of the range at the right edge of the spectrogram."
                range=LP_CUTOFF_RANGE_HZ
                step=100.0
                value=Signal::derive(move || t.het_cutoff().get())
                set=move |hz| {
                    t.het_cutoff_auto().set(false);
                    t.het_cutoff().set(hz);
                }
            >
                <AutoButton on=Signal::derive(move || t.het_cutoff_auto().get())
                    title="Auto: set the range from the HFR band"
                    toggle=move || toggle_auto(state, AutoSetting::HetCutoff)
                />
            </KhzRow>
        </div>
        <Show when=move || several.get()>
            <KhzRow id="het-spacing" label="Spacing"
                title="The distance between one carrier and the next. Double-click the slider to set it to twice the Range value."
                range=(5_000.0, 100_000.0)
                step=1_000.0
                value=Signal::derive(move || t.het_comb_spacing().get())
                set=move |hz| {
                    t.het_comb_auto().set(false);
                    t.het_comb_spacing().set(hz);
                }
                reset=Callback::new(move |()| {
                    let twice = t.het_cutoff().get_untracked() * 2.0;
                    t.het_comb_spacing().set(twice.clamp(5_000.0, 100_000.0));
                })
            />
        </Show>
    }
}

/// The rows of HET's comb.
#[component]
fn CombRows() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let tuning = move || t.het_comb().get();
    let by_pitch = Memo::new(move |_| tuning().step_hz > 0.0);
    let change = move |change: &dyn Fn(CombTuning) -> CombTuning| {
        freeze_spectrogram(&state);
        t.het_comb().update(|tuning| *tuning = change(*tuning));
    };
    let set_width = move |hz: f64| {
        // The lowest band begins where it did.
        let lowest = untrack(|| ssb_bands(state)).and_then(|b| b.edges_hz().next());
        change(&|tuning| {
            tuning.with_width(hz, lowest.map_or(tuning.edge_hz, |(lo, _)| lo))
        });
    };
    view! {
        <KhzRow id="het-band-width" label="Band width"
            title="The HFR band is split into bands of this width. With wider bands, a sweeping call jumps in pitch less often and is heard up to a higher pitch."
            range=CombTuning::WIDTH_RANGE_HZ
            step=500.0
            value=Signal::derive(move || tuning().width_hz)
            set=set_width
            reset=Callback::new(move |()| set_width(CombTuning::default().width_hz))
        />
        <dl class="mode-result">
            <dt>"Bands"</dt>
            <dd class="comb-count">{move || ssb_bands(state).map(CombBands::count)}</dd>
        </dl>
        <div class="layer-panel-slider-row">
            <label>"Separate bands"</label>
            <div class="het-separate" role="group" aria-label="Separate bands">
                <label class="overlay-check"
                    title="Plays the lowest band on the left, the highest band on the right and the others in between. Needs headphones or stereo speakers."
                >
                    <input type="checkbox"
                        prop:checked=move || tuning().left_to_right
                        on:change=move |ev| {
                            let left_to_right = event_target_checked(&ev);
                            change(&|tuning| CombTuning { left_to_right, ..tuning });
                        }
                    />
                    <span>"Low\u{00A0}left, high\u{00A0}right"</span>
                </label>
                <label class="overlay-check"
                    title="Plays each band a bit higher than the band below it, then lowers the pitch of all the bands so that they are easy to hear."
                >
                    <input type="checkbox"
                        prop:checked=move || by_pitch.get()
                        on:change=move |ev| {
                            let on = event_target_checked(&ev);
                            change(&|tuning| CombTuning {
                                step_hz: if on { tuning.width_hz / 4.0 } else { 0.0 },
                                ..tuning
                            });
                        }
                    />
                    <span>"By pitch"</span>
                </label>
            </div>
        </div>
        <Show when=move || by_pitch.get()>
            <KhzRow id="het-band-step" label="Step per band"
                title="How many kHz higher each band is heard than the band below it, before the pitch shift. When the step equals the band width, the bands don't overlap."
                range=Signal::derive(move || (COMB_MIN_STEP_HZ, tuning().width_hz))
                step=100.0
                value=Signal::derive(move || tuning().step_hz)
                set=move |hz| change(&|tuning| CombTuning { step_hz: hz, ..tuning })
            />
        </Show>
    }
}

// ── TE, PS, ZC ──────────────────────────────────────────────────────────────

#[component]
fn TeSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let set = move |factor: f64| {
        t.te_factor_auto().set(false);
        t.te_factor().set(factor);
    };
    let value = Signal::derive(move || t.te_factor().get());
    let auto = Signal::derive(move || t.te_factor_auto().get());
    view! {
        <FactorRow id="te-factor" label="Factor" kind=FactorKind::Time title=TE_FACTOR_TITLE value set>
            <AutoButton on=auto title="Auto: set the factor from the HFR band"
                toggle=move || toggle_auto(state, AutoSetting::TeFactor)
            />
        </FactorRow>
        <FactorPresets kind=FactorKind::Time value auto set/>
    }
}

#[component]
fn PsSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let set = move |factor: f64| {
        freeze_spectrogram(&state);
        t.ps_factor_auto().set(false);
        t.ps_factor().set(PitchFactor::from_signed(factor));
    };
    let value = Signal::derive(move || t.ps_factor().get().signed());
    let auto = Signal::derive(move || t.ps_factor_auto().get());
    let offset_range = Memo::new(move |_| {
        let band = (
            state.filter.band_ff_freq_lo().get(),
            state.filter.band_ff_freq_hi().get(),
        );
        let after = scale_after(state, PlaybackMode::PitchShift);
        offset_range(band, t.ps_factor().get().scale(), after)
    });
    let set_offset = move |hz: f64| t.ps_offset_hz().set(hz);
    view! {
        <FactorRow id="ps-factor" label="Division" kind=FactorKind::Pitch title=PS_FACTOR_TITLE value set>
            <AutoButton on=auto title="Auto: set the division from the HFR band"
                toggle=move || toggle_auto(state, AutoSetting::PsFactor)
            />
        </FactorRow>
        <FactorPresets kind=FactorKind::Pitch value auto set/>
        <KhzRow id="ps-offset" label="Offset"
            title="Raises or lowers every frequency you hear by the same number of kHz. With ÷10 and an offset of 1 kHz, 40 to 60 kHz is heard at 5 to 7 kHz."
            range=offset_range
            step=100.0
            // The offset in use, which the low edge of the HFR band can limit.
            value=Signal::derive(move || mode_map(state, PlaybackMode::PitchShift).offset_hz)
            set=set_offset
            reset=Callback::new(move |()| {
                freeze_spectrogram(&state);
                set_offset(0.0);
            })
        />
    }
}

#[component]
fn ZcSettings() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    view! {
        <FactorRow id="zc-division" label="Division" kind=FactorKind::Division title=ZC_DIVISION_TITLE
            value=Signal::derive(move || t.zc_factor().get())
            set=move |factor| {
                freeze_spectrogram(&state);
                t.zc_factor().set(factor);
            }
        />
    }
}

// ── Every mode ──────────────────────────────────────────────────────────────

/// "Pitch shift" and "Time expansion", which can be added to the modes that
/// are not one of them already.
#[component]
fn AfterRows(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let after = move || t.after().get().of(mode);
    let put = move |change: &dyn Fn(AfterMode) -> AfterMode| {
        freeze_spectrogram(&state);
        t.after()
            .update(|after| after.set(mode, change(after.of(mode))));
    };
    let is_het = mode == PlaybackMode::Heterodyne;
    let no_effect = Memo::new(move |_| takes_te(mode) && crate::heard_map::hearing_live(state));
    view! {
        <div class="after-mode">
            {takes_pitch(mode).then(|| view! {
                <FactorRow id="after-pitch" label="Pitch shift" kind=FactorKind::Pitch
                    title=AFTER_PITCH_TITLE
                    value=Signal::derive(move || after().pitch.signed())
                    set=move |factor| {
                        if is_het {
                            t.het_pitch_auto().set(false);
                        }
                        put(&|after| AfterMode { pitch: PitchFactor::from_signed(factor), ..after });
                    }
                >
                    {is_het.then(|| view! {
                        <AutoButton on=Signal::derive(move || t.het_pitch_auto().get())
                            title="Auto: 1, or lower when Comb separates its bands by pitch, so that all of them are heard below 10 kHz"
                            toggle=move || t.het_pitch_auto().update(|v| *v = !*v)
                        />
                    })}
                </FactorRow>
            })}
            {takes_te(mode).then(|| view! {
                <div class:no-effect=no_effect>
                    <FactorRow id="after-te" label="Time expansion" kind=FactorKind::Time
                        title=AFTER_TE_TITLE
                        value=Signal::derive(move || after().te)
                        set=move |te| put(&|after| AfterMode { te, ..after })
                    />
                </div>
            })}
            <Show when=move || no_effect.get() && after().te != 1.0>
                <div class="after-mode-note">"Applies to recordings only, not to the live mic."</div>
            </Show>
        </div>
    }
}

/// What the mode does, with the pitch shift and time expansion added to it:
/// "Speed 16× slower" and "Frequency 16× lower". TE's Factor says "× 16" and
/// the diagram's kHz are divided by 16, and these rows say both in the same
/// words. While listening live they say what live audio gets, with "for live
/// listening" when that differs from a recording.
#[component]
fn ModeResult(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let live = move || crate::heard_map::hearing_live(state);
    let speed_value = move || match speed_text(speed(state, mode)) {
        Some(_) if live() => format!("unchanged {LIVE}"),
        Some(text) => text,
        None => "unchanged".to_string(),
    };
    // Each step is kept on one line, so a long value wraps between steps.
    let frequency_value = move || {
        let played = frequency_steps(played_mode_map(state, mode), played_scale_after(state, mode), mode);
        let differs =
            live() && played != frequency_steps(mode_map(state, mode), scale_after(state, mode), mode);
        let last = played.len().saturating_sub(1);
        played
            .into_iter()
            .enumerate()
            .map(|(i, step)| {
                // Outside the span, so that the line can break at the space.
                let after = match (i == last, differs) {
                    (false, _) => ", ".to_string(),
                    (true, true) => format!(" {LIVE}"),
                    (true, false) => String::new(),
                };
                view! { <span class="mode-result-step">{step}</span>{after} }
            })
            .collect_view()
    };
    view! {
        <dl class="mode-result">
            <dt>"Speed"</dt>
            <dd>{speed_value}</dd>
            <dt>"Frequency"</dt>
            <dd class="mode-result-heard">{frequency_value}</dd>
        </dl>
    }
}

/// After a value of `ModeResult` that differs while listening live.
const LIVE: &str = "for the live mic";

/// ["16× lower"], ["16× lower", "+1.0 kHz", "then 2× lower"],
/// ["difference from nearest carrier", "then 2× lower"] or ["unchanged"], for the
/// mode's own rule `own` followed by `after`. Ratios are combined into one; a
/// step that is not a ratio (HET's difference, PS's offset) keeps its place,
/// so the offset is the one in the Offset row.
fn frequency_steps(own: HeardMap, after: f64, mode: PlaybackMode) -> Vec<String> {
    let ratio = |scale: f64| times_text(scale, "lower", "higher");
    let then = |scale: f64| ratio(scale).map(|text| format!("then {text}"));
    let parts: Vec<String> = if mode == PlaybackMode::Heterodyne {
        // HET plays each frequency at its difference from the nearest
        // carrier.
        std::iter::once("difference from nearest carrier".to_string())
            .chain(then(after))
            .collect()
    } else if let Some(offset) = offset_text(own.offset_hz) {
        ratio(own.scale).into_iter().chain([offset]).chain(then(after)).collect()
    } else {
        ratio(own.scale * after).into_iter().collect()
    };
    if parts.is_empty() {
        vec!["unchanged".to_string()]
    } else {
        parts
    }
}

/// The frequencies of the recording that are heard, and where: ((lowest,
/// highest) of the recording, (lowest, highest) heard), in Hz. None when no
/// HFR band is set, in the modes that need one. Tracks the settings.
fn heard_ranges(state: AppState, mode: PlaybackMode) -> Option<((f64, f64), (f64, f64))> {
    if mode != PlaybackMode::Heterodyne {
        let map = played_map(state, mode);
        let band = state.band_ff_range()?;
        return Some((band, (map.heard(band.0), map.heard(band.1))));
    }
    let t = state.transform;
    let after = played_scale_after(state, mode);
    let (heard_from, heard) = match ssb_bands(state) {
        Some(bands) => {
            let mut edges = bands.edges_hz();
            let first = edges.next()?;
            let last = edges.last().unwrap_or(first);
            ((first.0, last.1), CombBands::heard_range_hz(bands))
        }
        None => {
            let count = if t.het_ssb_comb().get() {
                1
            } else {
                t.het_comb_count().get()
            };
            let cutoff = t.het_cutoff().get();
            let spacing = t.het_comb_spacing().get();
            // A recording retunes HET to the selection's band; live audio
            // does not (`played_het_band`).
            let band = crate::heard_map::played_het_band(
                state,
                crate::components::hfr_switch::nyquist_for_current(state),
            );
            let carriers = het_carriers_for(t.het_frequency().get(), count, spacing, band);
            let lowest = carriers.first()? - cutoff;
            let highest = carriers.last()? + cutoff;
            ((lowest, highest), (0.0, cutoff))
        }
    };
    let nyquist = crate::components::hfr_switch::nyquist_for_current(state);
    Some((
        (heard_from.0.max(0.0), heard_from.1.min(nyquist)),
        (heard.0 * after, heard.1 * after),
    ))
}

/// "40–60 kHz is heard at 4–6 kHz", or for HET's comb "Each 8 kHz band is
/// heard at 1.5–9.5 kHz", and a warning when part of it is too high to hear.
/// The speed is in the Speed row (`ModeResult`). The diagram of "Fine output adjustment"
/// shows the same, so it is hidden while that is open. With the pointer over
/// it the heard range is marked on the spectrogram.
#[component]
fn HeardSummary(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let ranges = Memo::new(move |_| heard_ranges(state, mode));
    // The width of the comb's bands when all of them are heard at the same
    // frequencies.
    let each_band = Memo::new(move |_| {
        (mode == PlaybackMode::Heterodyne)
            .then(|| ssb_bands(state))
            .flatten()
            .filter(|bands| bands.count() > 1 && bands.tuning().step_hz <= 0.0)
            .map(|bands| bands.tuning().width_hz)
    });
    let highlight = state.viewmode.output_freq_highlight();
    on_cleanup(move || highlight.set(None));
    let range_text =
        |(lo, hi): (f64, f64)| crate::format_units::khz_range(lo.round() as i64, hi.round() as i64, 1);
    move || {
        let (recording, heard) = ranges
            .get()
            .filter(|_| !state.viewmode.fine_output_open().get())?;
        let too_high = heard.1 > HEARING_LIMIT_HZ + 50.0;
        Some(view! {
            <div class="freq-summary"
                on:mouseenter=move |_| highlight.set(Some(heard))
                on:mouseleave=move |_| highlight.set(None)
            >
                {match each_band.get() {
                    Some(hz) => format!("Each {} band", crate::format_units::khz(hz.round() as i64, 1)),
                    None => range_text(recording),
                }}{if too_high { " plays at " } else { " is heard at " }}
                <span class="freq-summary-output">{range_text(heard)}</span>
                {too_high.then(|| view! {
                    <div class="freq-summary-warning">"Above 20\u{00A0}kHz is too high to hear."</div>
                })}
            </div>
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_offset_keeps_the_band_between_0_and_20_khz() {
        // 16 to 128 kHz ÷16 is heard at 1 to 8 kHz.
        let band = (16_000.0, 128_000.0);
        assert_eq!(offset_range(band, 1.0 / 16.0, 1.0), (-1_000.0, 12_000.0));
        // At half speed the offset is halved too.
        assert_eq!(offset_range(band, 1.0 / 16.0, 0.5), (-1_000.0, 32_000.0));
        // Already too high to hear.
        assert_eq!(offset_range(band, 0.25, 1.0), (-4_000.0, 1_000.0));
        assert_eq!(offset_range((0.0, 0.0), 0.1, 1.0), (-10_000.0, 10_000.0));
    }
}
