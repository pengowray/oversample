//! The diagram of TE, PS and ZC: every frequency is divided by a factor, and
//! in PS a fixed number of kHz can be added after that.

use super::diagram::*;
use super::preview::freeze_spectrogram;
use super::test_sounds::footer_row;
use crate::dsp::pitch_shift::PitchFactor;
use crate::heard_map::{played_mode_map, played_scale_after, times, HeardMap};
use crate::state::store_fields::*;
use crate::state::{AppState, OutputSnap, PlaybackMode};
use leptos::prelude::*;

const STANDARD_FACTORS: [f64; 9] = [2.0, 4.0, 8.0, 10.0, 16.0, 32.0, 64.0, 128.0, 256.0];
/// Powers of 2: each halving is one octave, so musical intervals are kept.
const CHROMA_FACTORS: [f64; 8] = [2.0, 4.0, 8.0, 16.0, 32.0, 64.0, 128.0, 256.0];

/// Which handle of the heard band is dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Anchor {
    Lo,
    Mid,
    Hi,
}

/// A factor as shown (10 divides by 10, 0.5 doubles) moved to one the mode
/// can use: at most 256 for TE and 64 for PS, either way, or the Snap
/// setting's nearest factor in that range. A whole number from 2 to 32 for ZC.
fn usable_factor(raw: f64, mode: PlaybackMode, snap: OutputSnap) -> f64 {
    if mode == PlaybackMode::ZeroCrossing {
        return crate::factor::zc_division(raw);
    }
    let max = if mode == PlaybackMode::TimeExpansion {
        crate::audio::streaming_playback::TE_MAX_FACTOR
    } else {
        64.0
    };
    // The same factors are used either way, so one below 1 is worked out as
    // its reciprocal.
    let up = raw < 1.0;
    let size = if up { 1.0 / raw } else { raw };
    let nearest = |list: &[f64]| {
        [1.0]
            .iter()
            .chain(list)
            .copied()
            .filter(|f| *f <= max)
            .min_by(|a, b| (a - size).abs().total_cmp(&(b - size).abs()))
            .unwrap_or(1.0)
    };
    let size = match snap {
        OutputSnap::Free => ((size * 10.0).round() / 10.0).clamp(1.0, max),
        OutputSnap::Standard => nearest(&STANDARD_FACTORS),
        OutputSnap::EqualChroma => nearest(&CHROMA_FACTORS),
    };
    if up {
        1.0 / size
    } else {
        size
    }
}

/// The rule that puts the dragged handle of the heard band at `target` Hz.
///
/// `start` is the rule when the drag began. With `separate` (PS, "Division
/// and offset") the low and high handles move one end of the heard band and keep
/// the other where it was, which takes a factor and an offset together, and
/// the middle handle changes only the offset. Otherwise every handle changes
/// the factor and the whole band follows.
fn solve_drag(
    anchor: Anchor,
    target: f64,
    (lo, hi): (f64, f64),
    start: HeardMap,
    separate: bool,
    usable: impl Fn(f64) -> f64,
) -> HeardMap {
    let mid = (lo + hi) / 2.0;
    if !separate {
        let dragged_hz = match anchor {
            Anchor::Hi => hi,
            Anchor::Mid => mid,
            Anchor::Lo if lo > 0.0 => lo,
            Anchor::Lo => hi,
        };
        return HeardMap {
            scale: 1.0 / usable(dragged_hz.max(1.0) / target.max(1.0)),
            offset_hz: 0.0,
        };
    }
    let width = (hi - lo).max(1.0);
    // The narrowest heard band that can be asked for. `usable` limits it
    // further.
    let scale_for = |heard_width: f64| 1.0 / usable(width / heard_width.max(1.0));
    let (scale, offset) = match anchor {
        Anchor::Hi => {
            let heard_lo = start.heard(lo);
            let scale = scale_for(target - heard_lo);
            (scale, heard_lo - lo * scale)
        }
        Anchor::Lo => {
            let heard_hi = start.heard(hi);
            let scale = scale_for(heard_hi - target);
            (scale, heard_hi - hi * scale)
        }
        Anchor::Mid => (start.scale, target - mid * start.scale),
    };
    HeardMap {
        scale,
        // The low end of the band is not moved below 0 Hz.
        offset_hz: (offset.max(-lo * scale) / 10.0).round() * 10.0,
    }
}

/// Write `rule` to the settings of `mode`, turning the factor's Auto off when
/// the factor changes. Shows the old picture until the new one is drawn.
fn write_rule(state: AppState, mode: PlaybackMode, rule: HeardMap) {
    let shown = 1.0 / rule.scale.max(1e-9);
    let stored = crate::factor::stored(shown).unwrap_or(1.0);
    let t = state.transform;
    let differs = |now: f64| (now - stored).abs() > 1e-6;
    freeze_spectrogram(&state);
    match mode {
        PlaybackMode::TimeExpansion if differs(t.te_factor().get_untracked()) => {
            t.te_factor_auto().set(false);
            t.te_factor().set(stored);
        }
        PlaybackMode::ZeroCrossing if differs(t.zc_factor().get_untracked()) => {
            t.zc_factor().set(shown);
        }
        PlaybackMode::PitchShift => {
            if differs(t.ps_factor().get_untracked().signed()) {
                t.ps_factor_auto().set(false);
                t.ps_factor().set(PitchFactor::from_signed(stored));
            }
            if t.ps_offset_hz().get_untracked() != rule.offset_hz {
                t.ps_offset_hz().set(rule.offset_hz);
            }
        }
        _ => {}
    }
}

/// The first line beside the heard range, with its "÷" or "×" in regular
/// weight and 2 units from the number: in bold at 13 px, "÷16" was read as
/// "+16".
fn factor_line(text: String) -> impl IntoView {
    match text.chars().next().filter(|c| matches!(c, '\u{00F7}' | '\u{00D7}')) {
        Some(sign) => {
            let number = text[sign.len_utf8()..].to_string();
            view! {
                <tspan class="fine-out-sign">{sign.to_string()}</tspan>
                <tspan dx="2">{number}</tspan>
            }
            .into_any()
        }
        None => text.into_any(),
    }
}

/// "+1.0 kHz" or "−1.5 kHz". None when nothing is added.
pub(crate) fn offset_text(offset_hz: f64) -> Option<String> {
    let sign = if offset_hz < 0.0 { '\u{2212}' } else { '+' };
    (offset_hz.abs() >= 5.0).then(|| format!("{sign}{}", freq_label(offset_hz.abs())))
}

#[component]
pub(super) fn DivideDiagram(mode: PlaybackMode) -> impl IntoView {
    let state = expect_context::<AppState>();
    let t = state.transform;
    let wrap = NodeRef::<leptos::html::Div>::new();
    let is_ps = mode == PlaybackMode::PitchShift;

    // "Division and offset". It also shows as chosen while an offset is set
    // with the Offset row above.
    let chose_offset = RwSignal::new(false);
    let separate = Memo::new(move |_| is_ps && (chose_offset.get() || t.ps_offset_hz().get() != 0.0));

    let nyquist = nyquist_memo(state);
    // The HFR band, or the whole recording when no band is set.
    let band = Memo::new(move |_| {
        let (lo, hi) = (
            state.filter.band_ff_freq_lo().get(),
            state.filter.band_ff_freq_hi().get(),
        );
        if hi > lo {
            (lo, hi)
        } else {
            (0.0, nyquist.get())
        }
    });
    // The rule of the mode by itself, and what is added to the mode, for
    // what is playing: while listening live there is no time expansion.
    let draft = Draft::<HeardMap>::new();
    let rule = Memo::new(move |_| draft.or(played_mode_map(state, mode)));
    let after = Memo::new(move |_| played_scale_after(state, mode));
    // TE's own settings do not change live audio, so its handles are hidden
    // while listening live.
    let fixed = Memo::new(move |_| {
        mode == PlaybackMode::TimeExpansion && crate::heard_map::hearing_live(state)
    });
    let heard = Memo::new(move |_| {
        let (lo, hi) = band.get();
        let whole = rule.get().then(after.get());
        (whole.heard(lo), whole.heard(hi))
    });
    let top = draft.heard_top(move || heard.get().1);

    let start_drag = move |ev: web_sys::PointerEvent, anchor: Anchor| {
        if fixed.get_untracked() {
            return;
        }
        ev.prevent_default();
        ev.stop_propagation();
        let Some(el) = wrap.get_untracked() else {
            return;
        };
        let top_hz = top.get_untracked();
        let hz_at = heard_hz_at(&el, top_hz);
        let band = band.get_untracked();
        let start = rule.get_untracked();
        let after = after.get_untracked();
        let (heard_lo, heard_hi) = heard.get_untracked();
        let handle_hz = match anchor {
            Anchor::Lo => heard_lo,
            Anchor::Hi => heard_hi,
            Anchor::Mid => (heard_lo + heard_hi) / 2.0,
        };
        // The handle keeps its distance from the pointer.
        let grab = handle_hz - hz_at(ev.client_y() as f64);
        // PS moves the whole range with the offset, also in "Division",
        // which an offset turns into "Division and offset".
        let middle = anchor == Anchor::Mid;
        let separate = separate.get_untracked() || (is_ps && middle);
        let snap = state.viewmode.output_snap().get_untracked();
        // The high end stays inside the diagram.
        let highest = if separate && middle {
            top_hz - (heard_hi - heard_lo) / 2.0
        } else {
            top_hz
        };
        draft.drag(
            state,
            move |client_y| {
                let target = (hz_at(client_y) + grab).clamp(0.0, highest.max(0.0)) / after;
                solve_drag(anchor, target, band, start, separate, |f| {
                    usable_factor(f, mode, snap)
                })
            },
            move |rule| write_rule(state, mode, rule),
        );
    };

    let band_y = move || {
        let (lo, hi) = band.get();
        let nyq = nyquist.get();
        (y_of(lo, nyq), y_of(hi, nyq))
    };
    let heard_y = move || {
        let (lo, hi) = heard.get();
        let top = top.get();
        (y_of(lo, top), y_of(hi, top))
    };
    // "÷10", "+1.0 kHz", "then ÷2", without the ones that change nothing.
    // TE says "16×" and "lower", as its Speed and Frequency rows do: its
    // Factor is "× 16", and "÷16" under it looked like a second setting.
    let rule_text = Memo::new(move |_| {
        let rule = rule.get();
        if mode == PlaybackMode::TimeExpansion {
            return times(rule.scale * after.get(), "lower", "higher")
                .map(|(n, word)| vec![n, word.to_string()])
                .unwrap_or_default();
        }
        std::iter::once(scale_text(rule.scale))
            .chain(offset_text(rule.offset_hz))
            .chain(after_text(after.get()))
            .collect::<Vec<_>>()
    });

    let remove_offset = move || {
        chose_offset.set(false);
        if t.ps_offset_hz().get_untracked() != 0.0 {
            freeze_spectrogram(&state);
            t.ps_offset_hz().set(0.0);
        }
    };
    const FACTOR_SNAPS: &[(OutputSnap, &str)] = &[
        (OutputSnap::Free, "Free"),
        (OutputSnap::Standard, "Standard"),
        (OutputSnap::EqualChroma, "Powers of 2"),
    ];

    view! {
        <div class="fine-out-body">
            {(mode != PlaybackMode::ZeroCrossing).then(|| view! {
                <div class="fine-out-row">
                    {is_ps.then(|| view! {
                        <div class="fine-out-seg">
                            <button class:sel=move || !separate.get()
                                title="Dragging either end of the heard range changes the division, and both ends move. Sets the offset to 0."
                                on:click=move |_| remove_offset()
                            >"Division"</button>
                            <button class:sel=move || separate.get()
                                title="Dragging the low end or the high end of the heard range moves only that end. The division and the offset both change."
                                on:click=move |_| chose_offset.set(true)
                            >"Division and offset"</button>
                        </div>
                    })}
                    {snap_select(state, FACTOR_SNAPS)}
                </div>
            })}
            <div class="fine-out-diagram" class:fine-out-fixed=fixed node_ref=wrap>
                <svg viewBox=format!("0 0 {VB_W} {VB_H}") class="fine-out-svg">
                    {axes_view(nyquist.into(), top.into())}
                    <rect x=IN_X width=IN_W fill="#e0a030" opacity="0.85"
                        y=move || band_y().1
                        height=move || (band_y().0 - band_y().1).max(1.0)
                    />
                    <path class="fine-out-ribbon"
                        d=move || {
                            let (in_lo, in_hi) = band_y();
                            let (out_lo, out_hi) = heard_y();
                            ribbon_path(in_lo, in_hi, out_lo, out_hi)
                        }
                    />
                    <text class="fine-out-in" x=IN_X + IN_W + 4.0 y=move || (band_y().1 - 3.0).max(TOP + 9.0)>
                        {move || format!("{}\u{00A0}kHz", khz_number(band.get().1))}
                    </text>
                    <text class="fine-out-in" x=IN_X + IN_W + 4.0 y=move || (band_y().0 + 11.0).min(VB_H - 2.0)>
                        {move || format!("{}\u{00A0}kHz", khz_number(band.get().0))}
                    </text>
                    // The heard band: the middle handle.
                    <rect class="fine-out-band" x=OUT_X width=OUT_W
                        y=move || heard_y().1
                        height=move || (heard_y().0 - heard_y().1).max(1.0)
                        on:pointerdown=move |ev| start_drag(ev, Anchor::Mid)
                    >
                        <title>"Drag to move the whole heard range up or down"</title>
                    </rect>
                    <g class="fine-out-grip"
                        style:display={move || if heard_y().0 - heard_y().1 < 26.0 { "none" } else { "" }}
                        transform=move || format!("translate(0,{:.1})", (heard_y().0 + heard_y().1) / 2.0)
                    >
                        <line x1=OUT_X + 20.0 x2=OUT_X + 36.0 y1="-3" y2="-3"/>
                        <line x1=OUT_X + 20.0 x2=OUT_X + 36.0 y1="0" y2="0"/>
                        <line x1=OUT_X + 20.0 x2=OUT_X + 36.0 y1="3" y2="3"/>
                    </g>
                    // High handle and its label above it.
                    <g class="fine-out-handle"
                        transform=move || format!("translate(0,{:.1})", heard_y().1)
                        on:pointerdown=move |ev| start_drag(ev, Anchor::Hi)
                    >
                        <title>"Drag to set the highest frequency heard"</title>
                        <rect class="fine-out-hit" x=OUT_X y="-18" width=OUT_W height="24"/>
                        <rect class="fine-out-knob" x=OUT_X + 14.0 y="-4" width="28" height="8" rx="3"/>
                    </g>
                    <text class="fine-out-value" x=OUT_X + OUT_W / 2.0 text-anchor="middle"
                        y=move || { let y = heard_y().1; if y < 20.0 { y + 17.0 } else { y - 8.0 } }
                    >{move || freq_label(heard.get().1)}</text>
                    // Low handle and its label below it. With no band the low
                    // edge is 0 Hz of the recording, which only an offset moves.
                    <g class="fine-out-handle"
                        style:display={move || if band.get().0 <= 0.0 && !separate.get() { "none" } else { "" }}
                        transform=move || format!("translate(0,{:.1})", heard_y().0)
                        on:pointerdown=move |ev| start_drag(ev, Anchor::Lo)
                    >
                        <title>"Drag to set the lowest frequency heard"</title>
                        <rect class="fine-out-hit" x=OUT_X y="-6" width=OUT_W height="24"/>
                        <rect class="fine-out-knob" x=OUT_X + 14.0 y="-4" width="28" height="8" rx="3"/>
                    </g>
                    <text class="fine-out-value" x=OUT_X + OUT_W / 2.0 text-anchor="middle"
                        y=move || heard_y().0 + 16.0
                    >{move || freq_label(heard.get().0)}</text>
                    // What the mode does, beside the heard band.
                    {[(0.0, "fine-out-factor"), (13.0, "fine-out-shift"), (26.0, "fine-out-shift")]
                        .into_iter()
                        .enumerate()
                        .map(|(line, (dy, class))| view! {
                            <text class=class x=OUT_X + OUT_W + 30.0
                                y=move || (heard_y().0 + heard_y().1) / 2.0 + 4.0 + dy
                            >{move || rule_text.get().get(line).cloned().map(|text| {
                                if line == 0 { factor_line(text).into_any() } else { text.into_any() }
                            })}</text>
                        })
                        .collect_view()}
                </svg>
            </div>
            {footer_row(heard.into())}
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn free(f: f64) -> f64 {
        usable_factor(f, PlaybackMode::PitchShift, OutputSnap::Free)
    }
    const BAND: (f64, f64) = (40_000.0, 60_000.0);

    fn rule(scale: f64, offset_hz: f64) -> HeardMap {
        HeardMap { scale, offset_hz }
    }

    #[track_caller]
    fn assert_heard(rule: HeardMap, lo: f64, hi: f64) {
        let heard = (rule.heard(BAND.0), rule.heard(BAND.1));
        assert!(
            (heard.0 - lo).abs() < 1.0 && (heard.1 - hi).abs() < 1.0,
            "heard at {heard:?}, not {lo} to {hi}"
        );
    }

    #[test]
    fn factor_only_moves_both_ends() {
        let m = solve_drag(Anchor::Hi, 12_000.0, BAND, rule(0.1, 0.0), false, free);
        assert_heard(m, 8_000.0, 12_000.0);
        assert_eq!(m.offset_hz, 0.0);
    }

    #[test]
    fn dragging_past_the_recordings_own_frequencies_raises_the_pitch() {
        let m = solve_drag(Anchor::Hi, 120_000.0, BAND, rule(0.1, 0.0), false, free);
        assert!((m.scale - 2.0).abs() < 1e-9);
    }

    #[test]
    fn low_handle_keeps_the_high_end_with_an_offset() {
        // ÷10 gives 4 to 6 kHz. Dragging the low end to 1 kHz with the high
        // end kept at 6 kHz takes ÷4 and 9 kHz off.
        let m = solve_drag(Anchor::Lo, 1_000.0, BAND, rule(0.1, 0.0), true, free);
        assert_heard(m, 1_000.0, 6_000.0);
        assert!((m.offset_hz + 9_000.0).abs() < 1.0);
        // And up: a band narrower than division gives.
        let m = solve_drag(Anchor::Lo, 5_000.0, BAND, rule(0.1, 0.0), true, free);
        assert_heard(m, 5_000.0, 6_000.0);
        assert!(m.offset_hz > 0.0);
    }

    #[test]
    fn high_handle_keeps_the_low_end_with_an_offset() {
        let start = rule(0.2, -7_000.0); // 1 to 5 kHz
        let m = solve_drag(Anchor::Hi, 9_000.0, BAND, start, true, free);
        assert_heard(m, 1_000.0, 9_000.0);
    }

    #[test]
    fn middle_handle_moves_the_band_up_or_down_and_keeps_the_factor() {
        for (target, offset) in [(8_000.0, 3_000.0), (3_000.0, -2_000.0)] {
            let m = solve_drag(Anchor::Mid, target, BAND, rule(0.1, 0.0), true, free);
            assert_eq!(m, rule(0.1, offset));
        }
    }

    #[test]
    fn the_offset_never_lowers_the_band_below_zero() {
        let start = rule(0.2, -7_000.0);
        for band in [BAND, (0.0, 96_000.0)] {
            for target in [0.0, 50.0, 500.0, 3_000.0, 9_500.0] {
                for anchor in [Anchor::Lo, Anchor::Mid, Anchor::Hi] {
                    let m = solve_drag(anchor, target, band, start, true, free);
                    assert!(m.scale.is_finite() && m.scale > 0.0);
                    assert!(
                        band.0 * m.scale + m.offset_hz >= -10.0,
                        "{anchor:?} {target}: {m:?}"
                    );
                }
            }
        }
    }

    #[test]
    fn zc_takes_whole_factors() {
        let zc = |f| usable_factor(f, PlaybackMode::ZeroCrossing, OutputSnap::Free);
        assert_eq!(zc(9.6), 10.0);
        assert_eq!(zc(1.0), 2.0);
        assert_eq!(zc(90.0), 32.0);
    }

    #[test]
    fn te_takes_factors_up_to_256_either_way() {
        let te = |f, snap| usable_factor(f, PlaybackMode::TimeExpansion, snap);
        assert_eq!(te(256.0, OutputSnap::Free), 256.0);
        assert_eq!(te(900.0, OutputSnap::Free), 256.0);
        assert_eq!(te(300.0, OutputSnap::Standard), 256.0);
        assert_eq!(te(0.0001, OutputSnap::Free), 1.0 / 256.0);
        assert_eq!(te(0.26, OutputSnap::EqualChroma), 0.25);
        assert_eq!(te(1.2, OutputSnap::Standard), 1.0);
        assert_eq!(free(256.0), 64.0);
        assert_eq!(
            usable_factor(300.0, PlaybackMode::PitchShift, OutputSnap::Standard),
            64.0
        );
    }

    #[test]
    fn the_offset_has_its_sign() {
        assert_eq!(offset_text(1_000.0).unwrap(), "+1.0\u{00A0}kHz");
        assert_eq!(offset_text(-1_500.0).unwrap(), "\u{2212}1.5\u{00A0}kHz");
        assert_eq!(offset_text(0.0), None);
    }
}
