//! The diagram of HET with 1 to 5 carriers: every carrier's band is heard
//! from 0 Hz to the LP cutoff.

use super::diagram::*;
use super::preview::freeze_spectrogram;
use super::test_sounds::footer_row;
use crate::after_mode::AfterMode;
use crate::audio::streaming_playback::{het_carriers_for, selection_freq_band};
use crate::components::mode_button::{turn_auto_on, AutoSetting, LP_CUTOFF_RANGE_HZ};
use crate::heard_map::scale_after;
use crate::state::store_fields::*;
use crate::state::{AppState, OutputSnap, PlaybackMode};
use leptos::prelude::*;

const HET_SNAP_STEP_HZ: f64 = 5_000.0;
/// Colours of the HET carriers' bands, lowest carrier first.
pub(super) const HET_COLOURS: [&str; 5] = ["#4cc9f0", "#80ed99", "#ffd166", "#f79d65", "#c77dff"];

/// A typed HET carrier limited to 0..`nyquist`, the frequencies the audio can
/// hold. A carrier above Nyquist aliases. NaN gives 0.
pub(super) fn clamp_carrier_hz(hz: f64, nyquist: f64) -> f64 {
    // `f64::max` and `f64::min` return the other value for NaN.
    hz.max(0.0).min(nyquist.max(0.0))
}

fn snap_carrier(hz: f64, snap: OutputSnap) -> f64 {
    let step = match snap {
        OutputSnap::Free => 100.0,
        // Carriers have no musical steps, so both snaps use 5 kHz.
        OutputSnap::Standard | OutputSnap::EqualChroma => HET_SNAP_STEP_HZ,
    };
    (hz.max(0.0) / step).round() * step
}

/// The selection's frequency band. HET retunes to it, in playback and in the
/// XForm picture.
pub(super) fn selection_band(state: AppState, nyquist: Memo<f64>) -> Memo<Option<(f64, f64)>> {
    Memo::new(move |_| {
        let _ = state.interaction.selection().get();
        let _ = state.interaction.active_focus().get();
        let nyq = nyquist.get();
        crate::audio::playback::effective_selection(&state).and_then(|sel| {
            selection_freq_band(
                sel.freq_low.unwrap_or(0.0),
                sel.freq_high.unwrap_or(nyq),
                true,
                nyq,
            )
        })
    })
}

/// (carrier setting, LP cutoff), both in Hz.
type HetSetting = (f64, f64);

#[component]
pub(super) fn HetDiagram() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let wrap = NodeRef::<leptos::html::Div>::new();
    let draft = Draft::<HetSetting>::new();

    let nyquist = nyquist_memo(state);
    let setting =
        Memo::new(move |_| draft.or((t.het_frequency().get(), t.het_cutoff().get())));
    let selection_band = selection_band(state, nyquist);
    let carriers = Memo::new(move |_| {
        let count = if t.het_ssb_comb().get() {
            1 // The comb can't play this band.
        } else {
            t.het_comb_count().get()
        };
        het_carriers_for(
            setting.get().0,
            count,
            t.het_comb_spacing().get(),
            selection_band.get(),
        )
    });
    let after = Memo::new(move |_| scale_after(state, PlaybackMode::Heterodyne));
    // The highest frequency heard: the LP cutoff, after the pitch shift and
    // time expansion added to HET.
    let heard_hi = move || setting.get().1 * after.get();
    let top = draft.heard_top(heard_hi);

    let commit = move |(carrier, cutoff): HetSetting| {
        let set_carrier = t.het_frequency().get_untracked();
        let set_cutoff = t.het_cutoff().get_untracked();
        if carrier == set_carrier && cutoff == set_cutoff {
            return;
        }
        freeze_spectrogram(&state);
        if carrier != set_carrier {
            t.het_freq_auto().set(false);
            t.het_frequency().set(carrier);
        }
        if cutoff != set_cutoff {
            t.het_cutoff_auto().set(false);
            t.het_cutoff().set(cutoff);
        }
    };

    // The heard column's handle sets the LP cutoff.
    let start_cutoff_drag = move |ev: web_sys::PointerEvent| {
        ev.prevent_default();
        ev.stop_propagation();
        let Some(el) = wrap.get_untracked() else {
            return;
        };
        let hz_at = heard_hz_at(&el, top.get_untracked());
        let (carrier, cutoff) = setting.get_untracked();
        let after = after.get_untracked();
        let grab = cutoff * after - hz_at(ev.client_y() as f64);
        draft.drag(
            state,
            move |client_y| {
                let hz = ((hz_at(client_y) + grab) / after / 100.0).round() * 100.0;
                (carrier, hz.clamp(LP_CUTOFF_RANGE_HZ.0, LP_CUTOFF_RANGE_HZ.1))
            },
            commit,
        );
    };
    // Dragging the recording column moves the carriers.
    let start_carrier_drag = move |ev: web_sys::PointerEvent| {
        ev.prevent_default();
        ev.stop_propagation();
        if selection_band.get_untracked().is_some() {
            return;
        }
        let Some(el) = wrap.get_untracked() else {
            return;
        };
        let nyq = nyquist.get_untracked();
        let hz_at = heard_hz_at(&el, nyq);
        let (carrier, cutoff) = setting.get_untracked();
        let grab = carrier - hz_at(ev.client_y() as f64);
        let snap = state.viewmode.output_snap().get_untracked();
        draft.drag(
            state,
            move |client_y| {
                let hz = snap_carrier(hz_at(client_y) + grab, snap);
                (clamp_carrier_hz(hz, nyq), cutoff)
            },
            commit,
        );
    };

    let bands = move || {
        let nyq = nyquist.get();
        let cutoff = setting.get().1;
        let top = top.get();
        let (out_lo, out_hi) = (y_of(0.0, top), y_of(cutoff * after.get(), top));
        carriers
            .get()
            .into_iter()
            .enumerate()
            .map(|(i, carrier)| {
                let colour = HET_COLOURS[i % HET_COLOURS.len()];
                let in_lo = y_of((carrier - cutoff).max(0.0), nyq);
                let in_hi = y_of((carrier + cutoff).min(nyq), nyq);
                let yc = y_of(carrier, nyq);
                let (x0, x1) = (IN_X + IN_W, OUT_X);
                let m = (x0 + x1) / 2.0;
                // The line from each carrier to 0 Hz: a call at the carrier
                // itself is heard at 0 Hz, and one at either edge of the
                // band at the cutoff.
                let centre = format!("M{x0},{yc:.1} C{m},{yc:.1} {m},{out_lo:.1} {x1},{out_lo:.1}");
                view! {
                    <rect x=IN_X width=IN_W y=in_hi height=(in_lo - in_hi).max(1.0) fill=colour opacity="0.8"/>
                    <path d=ribbon_path(in_lo, in_hi, out_lo, out_hi) fill=colour opacity="0.22"/>
                    <path d=centre fill="none" stroke=colour stroke-width="1.2"/>
                    <text class="fine-out-in" x=IN_X + IN_W + 4.0 y=yc + 3.0>{khz_number(carrier)}</text>
                }
            })
            .collect::<Vec<_>>()
    };
    let cutoff_y = move || y_of(heard_hi(), top.get());

    let is_default = Signal::derive(move || {
        t.het_freq_auto().get()
            && t.het_cutoff_auto().get()
            && t.after().get().of(PlaybackMode::Heterodyne).is_none()
    });
    let on_reset = move || {
        freeze_spectrogram(&state);
        t.after()
            .update(|after| after.set(PlaybackMode::Heterodyne, AfterMode::NONE));
        t.het_pitch_auto().set(true);
        turn_auto_on(state, AutoSetting::HetCutoff);
        turn_auto_on(state, AutoSetting::HetCarrier);
    };
    let heard_range = Signal::derive(move || (0.0, heard_hi()));

    const CARRIER_SNAPS: &[(OutputSnap, &str)] = &[
        (OutputSnap::Free, "Free"),
        (OutputSnap::Standard, "5 kHz steps"),
    ];

    view! {
        <div class="fine-out-body">
            <div class="fine-out-row">
                <span class="fine-out-gap"></span>
                {snap_select(state, CARRIER_SNAPS)}
            </div>
            <div class="fine-out-diagram" node_ref=wrap>
                <svg viewBox=format!("0 0 {VB_W} {VB_H}") class="fine-out-svg">
                    {axes_view(nyquist.into(), top.into())}
                    {bands}
                    <rect class="fine-out-carriers" x=IN_X y=TOP width=IN_W height=BOT - TOP
                        class:locked=move || selection_band.get().is_some()
                        on:pointerdown=start_carrier_drag
                    >
                        <title>{move || if selection_band.get().is_some() {
                            "The carrier follows the selection's frequency band"
                        } else {
                            "Drag to move the carrier"
                        }}</title>
                    </rect>
                    <rect class="fine-out-band still" x=OUT_X width=OUT_W
                        y=cutoff_y
                        height=move || (BOT - cutoff_y()).max(1.0)
                    />
                    <g class="fine-out-handle"
                        transform=move || format!("translate(0,{:.1})", cutoff_y())
                        on:pointerdown=start_cutoff_drag
                    >
                        <title>"Drag to set the LP cutoff: the highest frequency heard"</title>
                        <rect class="fine-out-hit" x=OUT_X y="-18" width=OUT_W height="24"/>
                        <rect class="fine-out-knob" x=OUT_X + 14.0 y="-4" width="28" height="8" rx="3"/>
                    </g>
                    <text class="fine-out-value" x=OUT_X + OUT_W / 2.0 text-anchor="middle"
                        y=move || cutoff_y() - 8.0
                    >{move || freq_label(heard_hi())}</text>
                    <text class="fine-out-shift" x=OUT_X + OUT_W + 30.0
                        y=move || (cutoff_y() + BOT) / 2.0 + 4.0
                    >{move || after_text(after.get())}</text>
                </svg>
            </div>
            {footer_row(
                heard_range,
                is_default,
                "Sets the carrier and the LP cutoff from the HFR band (Auto), and the pitch shift and time expansion to 1",
                on_reset,
            )}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_carrier_stays_inside_the_file() {
        let nyq = 22_050.0;
        assert_eq!(clamp_carrier_hz(19_000.0, nyq), 19_000.0);
        assert_eq!(clamp_carrier_hz(44_100.0, nyq), nyq);
        assert_eq!(clamp_carrier_hz(1e9, nyq), nyq);
        assert_eq!(clamp_carrier_hz(f64::INFINITY, nyq), nyq);
        assert_eq!(clamp_carrier_hz(-5_000.0, nyq), 0.0);
        assert_eq!(clamp_carrier_hz(f64::NAN, nyq), 0.0);
        assert_eq!(clamp_carrier_hz(80_000.0, 96_000.0), 80_000.0);
    }
}
