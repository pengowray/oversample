use crate::components::off_button::OffButton;
use crate::dsp::psd::{PsdPeak, PsdResult};
use crate::focus_stack::FocusRange;
use crate::kept::measured;
use crate::listen;
use crate::measure::{follow, Shown, Wanted};
use crate::off;
use crate::power_spectrum::{PowerSpectrum, Settings};
use crate::region::{self, tabs, Part};
use crate::state::store_fields::*;
use crate::state::{AppState, RightSidebarTab};
use leptos::prelude::*;
use std::sync::Arc;
use wasm_bindgen::JsCast;

mod chart;
mod peak_table;

use crate::power_spectrum::peak_colour;
use chart::PsdChart;
use peak_table::PeakTable;

#[derive(Clone, Copy, Debug, PartialEq)]
enum PsdFreqRangeMode {
    Auto,
    All,
    /// The part's own: of a selection, an annotation, a pulse or a call.
    Part,
    BandFF,
}

/// The spectrum the tab shows, with the part it is of.
type Spectrum = RwSignal<Option<Arc<Shown<PowerSpectrum>>>, LocalStorage>;

fn hex_to_rgba(hex: &str, alpha: f64) -> String {
    let hex = hex.trim_start_matches('#');
    let r = u8::from_str_radix(&hex[0..2], 16).unwrap_or(255);
    let g = u8::from_str_radix(&hex[2..4], 16).unwrap_or(255);
    let b = u8::from_str_radix(&hex[4..6], 16).unwrap_or(255);
    format!("rgba({},{},{},{})", r, g, b, alpha)
}

/// A level in dB with one decimal and a real minus sign.
fn db_text(db: f64) -> String {
    format!("{db:.1}").replace('-', "\u{2212}")
}

/// The HFR band that hearing `peak` of this spectrum needs.
fn band_of(psd: &PsdResult, peak: &PsdPeak) -> FocusRange {
    listen::band_around(
        &psd.power_db,
        peak,
        psd.freq_resolution,
        f64::from(psd.sample_rate) / 2.0,
    )
}

/// Finds the second press of a double-click or double-tap from `click`
/// events: browsers don't send `dblclick` for every double-tap.
#[derive(Clone, Copy)]
struct DoublePress(StoredValue<Option<(f64, f64, f64)>>);

impl DoublePress {
    /// As the double-tap on the frequency strip.
    const WINDOW_MS: f64 = 400.0;
    const REACH_PX: f64 = 30.0;

    fn new() -> Self {
        Self(StoredValue::new(None))
    }

    fn is_second(self, ev: &web_sys::MouseEvent) -> bool {
        // A button pressed with the keyboard, which gives no place.
        if ev.detail() == 0 {
            return false;
        }
        let now = js_sys::Date::now();
        let (x, y) = (f64::from(ev.client_x()), f64::from(ev.client_y()));
        let near = self.0.get_value().is_some_and(|(t, px, py)| {
            now - t < Self::WINDOW_MS && (x - px).hypot(y - py) < Self::REACH_PX
        });
        // `detail` counts a mouse's clicks by the computer's own
        // double-click time.
        let second = near || ev.detail() == 2;
        self.0.set_value((!second).then_some((now, x, y)));
        second
    }
}

/// `mousedown` handler: the second press of a double-click selects no text.
fn no_text_selection(ev: web_sys::MouseEvent) {
    if ev.detail() > 1 {
        ev.prevent_default();
    }
}

#[component]
pub(crate) fn PsdPanel() -> impl IntoView {
    let state = expect_context::<AppState>();

    let log_scale = RwSignal::new(false);
    let freq_range_mode = RwSignal::new(PsdFreqRangeMode::Auto);

    let part = Memo::new(move |_| region::shown_part(state, tabs::needs(RightSidebarTab::Psd)?));
    let part_band = Memo::new(move |_| part.with(|p| p.as_ref()?.band));
    let measured = follow::<PowerSpectrum>(state, move || {
        let part = part.get()?;
        Some(Wanted {
            settings: Settings::now(state),
            join: searched_freqs(state, &part, freq_range_mode.get()),
            part,
        })
    })
    .in_part_bar(state);
    let spectrum = measured.shown;
    on_cleanup(move || state.psd.hover_freqs().set(Vec::new()));

    // Why a button is off. "Part" and "Band" stay on while chosen.
    let eq_off = move || off::psd_eq(state);
    let notch_off = move || off::psd_notch(state);
    let nr_off = move || off::psd_noise_reduction(state);
    let unless_chosen = move |mode: PsdFreqRangeMode, off: Option<off::Off>| {
        off.filter(|_| freq_range_mode.get() != mode)
    };
    let no_part_band = move || part_band.get().is_none().then_some(off::Off::NoPartBand);
    let part_off = move || unless_chosen(PsdFreqRangeMode::Part, no_part_band());
    let band_off = move || unless_chosen(PsdFreqRangeMode::BandFF, off::psd_band(state));

    let keep_off = Signal::derive(move || {
        spectrum.with(|m| match m {
            Some(m) if m.part.sound.key.file.is_none() => Some(off::Off::StopListening),
            Some(m) if m.out.peaks.is_empty() => Some(off::Off::NoPeaks),
            Some(m) if m.complete && !measured.is_old() => None,
            _ => Some(off::Off::NotAllMeasured),
        })
    });
    let keep_title = Signal::derive(move || {
        spectrum
            .get()
            .and_then(|m| measured::replaces_note(state, &m))
            .unwrap_or_else(|| "Add the frequency and bandwidths of each peak".to_string())
    });

    // Clear hover when mouse leaves the panel
    let on_panel_leave = move |_: web_sys::MouseEvent| {
        state.psd.hover_freqs().set(Vec::new());
    };

    view! {
        <div class="sidebar-panel" on:mouseleave=on_panel_leave>
            <div class="psd-controls">
                <div class="psd-control">
                    <label for="psd-fft-size">"FFT size"</label>
                    <select
                        id="psd-fft-size"
                        class="psd-nfft-select"
                        on:change=move |ev: web_sys::Event| {
                            let target = ev.target().unwrap();
                            let select: web_sys::HtmlSelectElement = target.unchecked_into();
                            if let Ok(val) = select.value().parse::<usize>() {
                                state.psd.nfft().set(val);
                            }
                        }
                    >
                        {[256, 512, 1024, 2048, 4096].iter().map(|&n| {
                            let selected = move || state.psd.nfft().get() == n;
                            view! {
                                <option value=n.to_string() selected=selected>{n.to_string()}</option>
                            }
                        }).collect::<Vec<_>>()}
                    </select>
                    <div class="psd-btn-group psd-scale" role="group" aria-label="Frequency scale">
                        <button
                            class=move || if !log_scale.get() { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| log_scale.set(false)
                            title="Linear frequency scale"
                        >"Linear"</button>
                        <button
                            class=move || if log_scale.get() { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| log_scale.set(true)
                            title="Logarithmic frequency scale"
                        >"Log"</button>
                    </div>
                </div>
                <div class="psd-control">
                    <span>"Peaks in"</span>
                    <div class="psd-btn-group" role="group" aria-label="Peaks in">
                        <button
                            class=move || if freq_range_mode.get() == PsdFreqRangeMode::Auto { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| freq_range_mode.set(PsdFreqRangeMode::Auto)
                            title="Look for peaks in the part's frequency range if it has one, else in the HFR band"
                        >"Auto"</button>
                        <button
                            class=move || if freq_range_mode.get() == PsdFreqRangeMode::All { "psd-btn psd-btn-active" } else { "psd-btn" }
                            on:click=move |_| freq_range_mode.set(PsdFreqRangeMode::All)
                            title="Look for peaks at all frequencies"
                        >"All"</button>
                        <button
                            class=move || {
                                let chosen = freq_range_mode.get() == PsdFreqRangeMode::Part;
                                match (chosen, no_part_band().is_some()) {
                                    (true, false) => "psd-btn psd-btn-active",
                                    (true, true) => "psd-btn psd-btn-active psd-btn-dimmed",
                                    (false, true) => "psd-btn psd-btn-disabled",
                                    (false, false) => "psd-btn",
                                }
                            }
                            aria-disabled=move || off::aria(part_off())
                            on:click=move |ev| {
                                if !off::refused(state, &ev, part_off) {
                                    freq_range_mode.set(PsdFreqRangeMode::Part);
                                }
                            }
                            title=move || off::title(
                                state,
                                "Look for peaks in the frequency range of the selection, annotation, pulse or call",
                                no_part_band(),
                            )
                        >"Part"</button>
                        <button
                            class=move || {
                                let mode = freq_range_mode.get();
                                let has_ff = off::psd_band(state).is_none();
                                if mode == PsdFreqRangeMode::BandFF && has_ff { "psd-btn psd-btn-active" }
                                else if mode == PsdFreqRangeMode::BandFF { "psd-btn psd-btn-active psd-btn-dimmed" }
                                else if !has_ff { "psd-btn psd-btn-disabled" }
                                else { "psd-btn" }
                            }
                            aria-disabled=move || off::aria(band_off())
                            on:click=move |ev| {
                                if !off::refused(state, &ev, band_off) {
                                    freq_range_mode.set(PsdFreqRangeMode::BandFF);
                                }
                            }
                            title=move || off::title(state, "Look for peaks in the HFR band", off::psd_band(state))
                        >"Band"</button>
                    </div>
                </div>
                <div class="psd-control">
                    <span>"Filters"</span>
                    <div class="psd-btn-group" role="group" aria-label="Filters">
                        <button
                            class=move || {
                                if eq_off().is_some() { "psd-btn psd-btn-disabled" }
                                else if state.psd.apply_eq().get() { "psd-btn psd-btn-active" }
                                else { "psd-btn" }
                            }
                            aria-disabled=move || off::aria(eq_off())
                            on:click=move |ev| {
                                if !off::refused(state, &ev, eq_off) {
                                    state.psd.apply_eq().update(|v| *v = !*v);
                                }
                            }
                            title=move || off::title(state, "Measure after the EQ", eq_off())
                        >"EQ"</button>
                        <button
                            class=move || {
                                if notch_off().is_some() { "psd-btn psd-btn-disabled" }
                                else if state.psd.apply_notch().get() { "psd-btn psd-btn-active" }
                                else { "psd-btn" }
                            }
                            aria-disabled=move || off::aria(notch_off())
                            on:click=move |ev| {
                                if !off::refused(state, &ev, notch_off) {
                                    state.psd.apply_notch().update(|v| *v = !*v);
                                }
                            }
                            title=move || off::title(state, "Measure after the notch filter", notch_off())
                        >"Notch"</button>
                        <button
                            class=move || {
                                if nr_off().is_some() { "psd-btn psd-btn-disabled" }
                                else if state.psd.apply_nr().get() { "psd-btn psd-btn-active" }
                                else { "psd-btn" }
                            }
                            aria-disabled=move || off::aria(nr_off())
                            on:click=move |ev| {
                                if !off::refused(state, &ev, nr_off) {
                                    state.psd.apply_nr().update(|v| *v = !*v);
                                }
                            }
                            title=move || off::title(state, "Measure after the noise reduction", nr_off())
                        >"NR"</button>
                    </div>
                </div>
            </div>

            <Show when=move || measured.has_part() && spectrum.with(Option::is_some)>
                <div class="part-result" class:old=move || measured.is_old()>
                    <PsdChart spectrum log_scale/>
                    <div class="setting-group">
                        <div class="setting-group-title">"Peaks"</div>
                        <PeakTable spectrum/>
                        <div class="psd-meta-text">{move || spectrum.with(|m| {
                            m.as_ref().map(|m| format!(
                                "{} {}, {:.1} Hz/bin",
                                m.out.frame_count,
                                if m.out.frame_count == 1 { "frame" } else { "frames" },
                                m.out.freq_resolution,
                            ))
                        })}</div>
                        <div class="psd-keep">
                            <OffButton
                                class="analysis-full-btn"
                                title=keep_title
                                off=keep_off
                                on_press=Callback::new(move |_| {
                                    if let Some(m) = spectrum.get_untracked() {
                                        measured::keep_shown(state, &m);
                                    }
                                })
                            >"Keep peaks as annotations"</OffButton>
                        </div>
                    </div>
                </div>
            </Show>
        </div>
    }
}

/// The frequencies of `part` that peaks are looked for in, or None for all.
/// Setting the HFR band around a peak does not change them. Tracked.
fn searched_freqs(state: AppState, part: &Part, mode: PsdFreqRangeMode) -> Option<(f64, f64)> {
    let of_part = part.band.filter(|(lo, hi)| lo < hi);
    let band = || {
        let (lo, hi) = (
            state.filter.freq_low().get(),
            state.filter.freq_high().get(),
        );
        (state.viewmode.hfr_enabled().get() && lo < hi).then_some((lo, hi))
    };
    match mode {
        PsdFreqRangeMode::All => None,
        PsdFreqRangeMode::Part => of_part,
        PsdFreqRangeMode::BandFF => band(),
        PsdFreqRangeMode::Auto => of_part.or_else(|| {
            // A band set around one peak would leave out all the others.
            if state.filter.band_ff_mark().get().is_some() {
                listen::band_before(state).map(|r| (r.lo, r.hi))
            } else {
                band()
            }
        }),
    }
}
