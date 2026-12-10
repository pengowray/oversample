//! The diagram of HET's comb: each band of the recording and where it is
//! heard.

use super::diagram::*;
use super::het::{selection_band, HET_COLOURS};
use super::preview::freeze_spectrogram;
use super::test_sounds::footer_row;
use crate::components::mode_button::ssb_bands;
use crate::dsp::heterodyne::{CombBands, CombTuning};
use crate::heard_map::played_scale_after;
use crate::state::store_fields::*;
use crate::state::{AppState, PlaybackMode};
use leptos::prelude::*;

/// A dragged value in steps of 100 Hz.
fn rounded(hz: f64) -> f64 {
    (hz / 100.0).round() * 100.0
}

/// `start` with the highest frequency heard at `target` Hz. With the bands
/// heard at different pitches the step between them changes, otherwise their
/// width.
fn with_highest(start: CombBands, target: f64) -> CombTuning {
    let tuning = start.tuning();
    let range = target - tuning.heard_lo_hz;
    if tuning.step_hz > 0.0 && start.count() > 1 {
        let step = (range - tuning.width_hz) / (start.count() - 1) as f64;
        CombTuning {
            step_hz: rounded(step.max(super::COMB_MIN_STEP_HZ)),
            ..tuning
        }
        .in_range()
    } else {
        let anchor = start.edges_hz().next().map_or(0.0, |(lo, _)| lo);
        tuning.with_width(rounded(range), anchor)
    }
}

#[component]
pub(super) fn CombDiagram() -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let wrap = NodeRef::<leptos::html::Div>::new();
    let nyquist = nyquist_memo(state);
    let selection_band = selection_band(state, nyquist);
    let draft = Draft::<CombTuning>::new();
    // While listening live: the added pitch shift only (no time expansion).
    let after = Memo::new(move |_| played_scale_after(state, PlaybackMode::Heterodyne));
    let bands = Memo::new(move |_| {
        let tuning = draft.or(t.het_comb().get());
        let rate = (nyquist.get() * 2.0).round() as u32;
        let (lo, hi) = selection_band.get().or_else(|| {
            // Playing a selection covers its frequency band (`HetTuning::new`).
            crate::audio::streaming_playback::ssb_comb_band(
                t.het_ssb_comb().get(),
                state.filter.band_ff_freq_lo().get(),
                state.filter.band_ff_freq_hi().get(),
            )
        })?;
        CombBands::covering(lo, hi, rate, tuning).or_else(|| ssb_bands(state))
    });
    let heard = Signal::derive(move || {
        let (lo, hi) = bands.get().map_or((0.0, 0.0), CombBands::heard_range_hz);
        (lo * after.get(), hi * after.get())
    });
    let top = draft.heard_top(move || heard.get().1);
    let heard_y = move || {
        let (lo, hi) = heard.get();
        (y_of(lo, top.get()), y_of(hi, top.get()))
    };
    let by_pitch = move || t.het_comb().get().step_hz > 0.0;

    let commit = move |tuning: CombTuning| {
        if t.het_comb().get_untracked() != tuning {
            freeze_spectrogram(&state);
            t.het_comb().set(tuning);
        }
    };
    // `handle_hz` is where the handle is on the heard axis, and `to_tuning`
    // gives the tuning that puts it at a frequency before what is added to
    // the mode.
    // With `whole` the high end of the heard range stays inside the diagram.
    let drag_heard = move |ev: web_sys::PointerEvent,
                           whole: bool,
                           handle_hz: fn((f64, f64)) -> f64,
                           to_tuning: fn(CombBands, f64) -> CombTuning| {
        ev.prevent_default();
        ev.stop_propagation();
        let (Some(el), Some(start)) = (wrap.get_untracked(), bands.get_untracked()) else {
            return;
        };
        let top_hz = top.get_untracked();
        let hz_at = heard_hz_at(&el, top_hz);
        let after = after.get_untracked();
        let heard = heard.get_untracked();
        let handle = handle_hz(heard);
        let grab = handle - hz_at(ev.client_y() as f64);
        let highest = if whole { top_hz - (heard.1 - handle) } else { top_hz };
        draft.drag(
            state,
            move |client_y| to_tuning(start, (hz_at(client_y) + grab).min(highest) / after),
            move |tuning| {
                // With the bands heard at different pitches, Auto would change
                // the pitch shift, and with it where the handle is.
                if tuning.step_hz > 0.0 && t.het_comb().get_untracked() != tuning {
                    t.het_pitch_auto().set(false);
                }
                commit(tuning);
            },
        );
    };
    let drag_highest = move |ev| drag_heard(ev, false, |heard| heard.1, with_highest);
    let drag_whole = move |ev| {
        drag_heard(
            ev,
            true,
            |heard| (heard.0 + heard.1) / 2.0,
            |start, middle| {
                let (lo, hi) = start.heard_range_hz();
                CombTuning {
                    heard_lo_hz: rounded(middle - (hi - lo) / 2.0),
                    ..start.tuning()
                }
                .in_range()
            },
        )
    };
    // Dragging the recording column moves the edges between the bands.
    let drag_edges = move |ev: web_sys::PointerEvent| {
        ev.prevent_default();
        ev.stop_propagation();
        let (Some(el), Some(start)) = (wrap.get_untracked(), bands.get_untracked()) else {
            return;
        };
        let hz_at = heard_hz_at(&el, nyquist.get_untracked());
        let from = hz_at(ev.client_y() as f64);
        let edge = start.tuning().edge_hz;
        draft.drag(
            state,
            move |client_y| {
                start
                    .tuning()
                    .with_edge(rounded(edge + hz_at(client_y) - from))
            },
            commit,
        );
    };

    let band_shapes = move || {
        let nyq = nyquist.get();
        let top = top.get();
        let after = after.get();
        let Some(bands) = bands.get() else {
            return Vec::new();
        };
        let step = bands.tuning().step_hz;
        let (heard_lo, width) = (bands.tuning().heard_lo_hz, bands.tuning().width_hz);
        // Ribbons that end at the same place need to be fainter to stay
        // apart.
        let opacity = if step > 0.0 {
            0.22
        } else {
            (1.1 / bands.count() as f64).clamp(0.06, 0.22)
        };
        bands
            .edges_hz()
            .enumerate()
            .map(|(i, (lo, hi))| {
                let colour = HET_COLOURS[i % HET_COLOURS.len()];
                let (in_lo, in_hi) = (y_of(lo, nyq), y_of(hi, nyq));
                let out = heard_lo + i as f64 * step;
                let (out_lo, out_hi) = (y_of(out * after, top), y_of((out + width) * after, top));
                view! {
                    <rect class="fine-out-comb-band" x=IN_X width=IN_W y=in_hi
                        height=(in_lo - in_hi).max(1.0) fill=colour opacity="0.8"/>
                    <path d=ribbon_path(in_lo, in_hi, out_lo, out_hi) fill=colour opacity=opacity/>
                    // Where each band begins in what is heard.
                    {(step > 0.0).then(|| view! {
                        <line class="fine-out-comb-step" x1=OUT_X x2=OUT_X + OUT_W y1=out_lo y2=out_lo stroke=colour/>
                    })}
                }
            })
            .collect::<Vec<_>>()
    };
    // Where the bands start and end in the recording. The axis already has a
    // label at its top.
    let ends = move || {
        let nyq = nyquist.get();
        let mut edges = bands.get().into_iter().flat_map(CombBands::edges_hz);
        let first = edges.next();
        let last = edges.last().or(first);
        let lo = first.map(|e| e.0);
        let hi = last.map(|e| e.1).filter(|hi| *hi < nyq * 0.95);
        lo.into_iter()
            .chain(hi)
            .map(|hz| {
                view! {
                    <text class="fine-out-tick" x=IN_X + IN_W + 4.0 y=y_of(hz, nyq) + 3.0>
                        {khz_number(hz)}
                    </text>
                }
            })
            .collect::<Vec<_>>()
    };

    // Which side the lowest and the highest band are heard on.
    let sides = move || {
        let bands = bands.get().filter(|b| b.tuning().left_to_right && b.count() > 1)?;
        let lo = bands.edges_hz().next()?.0;
        let hi = bands.edges_hz().last()?.1;
        let nyq = nyquist.get();
        Some([(y_of(lo, nyq) - 10.0, "heard left"), (y_of(hi, nyq) + 15.0, "heard right")].map(|(y, side)| {
            view! { <text class="fine-out-side" x=IN_X + IN_W + 4.0 y=y>{side}</text> }
        }))
    };

    view! {
        <div class="fine-out-body">
            <div class="fine-out-diagram" node_ref=wrap>
                <svg viewBox=format!("0 0 {VB_W} {VB_H}") class="fine-out-svg">
                    {axes_view(nyquist.into(), top.into())}
                    {band_shapes}
                    {ends}
                    {sides}
                    <rect class="fine-out-carriers" x=IN_X y=TOP width=IN_W height=BOT - TOP
                        on:pointerdown=drag_edges
                    >
                        <title>"Drag to move the frequencies where the bands start and end. The band width stays the same."</title>
                    </rect>
                    <rect class="fine-out-band" x=OUT_X width=OUT_W
                        y=move || heard_y().1
                        height=move || (heard_y().0 - heard_y().1).max(1.0)
                        on:pointerdown=drag_whole
                    >
                        <title>"Drag to move the whole heard range up or down"</title>
                    </rect>
                    <g class="fine-out-handle"
                        transform=move || format!("translate(0,{:.1})", heard_y().1)
                        on:pointerdown=drag_highest
                    >
                        <title>{move || if by_pitch() {
                            "Drag to change the step per band"
                        } else {
                            "Drag to change the band width"
                        }}</title>
                        <rect class="fine-out-hit" x=OUT_X y="-18" width=OUT_W height="24"/>
                        <rect class="fine-out-knob" x=OUT_X + 14.0 y="-4" width="28" height="8" rx="3"/>
                    </g>
                    <text class="fine-out-value" x=OUT_X + OUT_W / 2.0 text-anchor="middle"
                        y=move || { let y = heard_y().1; if y < 20.0 { y + 17.0 } else { y - 8.0 } }
                    >{move || freq_label(heard.get().1)}</text>
                    <text class="fine-out-value" x=OUT_X + OUT_W / 2.0 text-anchor="middle"
                        y=move || heard_y().0 + 12.0
                    >{move || freq_label(heard.get().0)}</text>
                    <text class="fine-out-shift" x=OUT_X + OUT_W + 30.0
                        y=move || (heard_y().0 + heard_y().1) / 2.0 + 4.0
                    >{move || after_text(after.get())}</text>
                </svg>
            </div>
            {footer_row(heard)}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bands(tuning: CombTuning) -> CombBands {
        CombBands::covering(16_000.0, 96_000.0, 384_000, tuning).unwrap()
    }

    #[test]
    fn the_top_handle_changes_the_width_of_bands_heard_together() {
        let wide = with_highest(bands(CombTuning::default()), 13_530.0);
        assert_eq!(wide.width_hz, 12_000.0);
        assert_eq!(wide.heard_lo_hz, 1_500.0);
        assert_eq!(bands(wide).heard_range_hz(), (1_500.0, 13_500.0));
        // The lowest band begins where it did.
        assert_eq!(bands(wide).edges_hz().next().unwrap().0, 16_500.0);
    }

    #[test]
    fn the_top_handle_changes_the_step_of_bands_heard_at_different_pitches() {
        let start = bands(CombTuning {
            step_hz: 2_000.0,
            ..CombTuning::default()
        });
        assert_eq!(start.count(), 10);
        let spread = with_highest(start, 1_500.0 + 8_000.0 + 9.0 * 3_000.0);
        assert_eq!((spread.width_hz, spread.step_hz), (8_000.0, 3_000.0));
        // It is not turned off, and the bands don't move apart.
        assert_eq!(
            with_highest(start, 0.0).step_hz,
            super::super::COMB_MIN_STEP_HZ
        );
        assert_eq!(with_highest(start, 1e6).step_hz, 8_000.0);
    }
}
