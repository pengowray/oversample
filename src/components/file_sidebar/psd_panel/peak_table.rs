//! The table of the power spectrum's peaks. A row's button, or a double-click
//! on the row, sets the HFR band around its peak.

use super::{band_of, db_text, peak_color, DoublePress};
use crate::components::icons::Icon;
use crate::dsp::psd::{PsdPeak, PsdResult};
use crate::format_units::khz_band;
use crate::listen;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// A line that the spectrogram draws while the pointer is on a cell:
/// frequency, label and colour (`state.psd.hover_freqs`).
type HoverLine = (f64, String, String);

/// The lines for a bandwidth column: the peak, and the range's two edges.
fn hover_lines(
    peak: HoverLine,
    range: Option<(f64, f64)>,
    name: &str,
    colour: &str,
) -> Vec<HoverLine> {
    let mut lines = vec![peak];
    if let Some((lo, hi)) = range {
        lines.push((lo, format!("{name} lo"), colour.to_string()));
        lines.push((hi, format!("{name} hi"), colour.to_string()));
    }
    lines
}

/// The width of a range and, on a second line where the column is narrow, its
/// two ends.
fn range_view(range: Option<(f64, f64)>) -> impl IntoView {
    let Some((lo, hi)) = range else {
        return "\u{2014}".into_any();
    };
    let (width, lo, hi) = ((hi - lo) / 1000.0, lo / 1000.0, hi / 1000.0);
    view! {
        {format!("{width:.1}k ")}
        <span class="psd-peak-ends">{format!("({lo:.1}\u{2013}{hi:.1})")}</span>
    }
    .into_any()
}

#[component]
pub(super) fn PeakTable(
    psd: PsdResult,
    /// See `is_of_another_file`.
    stale: Memo<bool>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let (peaks, freq_res) = (psd.peaks.clone(), psd.freq_resolution);
    let chosen = Memo::new(move |_| listen::chosen_peak(state, &peaks, freq_res));
    let rows = psd
        .peaks
        .iter()
        .enumerate()
        .map(|(i, peak)| row(state, &psd, i, peak, chosen, stale))
        .collect_view();

    view! {
        <table class="psd-peak-table" class:stale=stale>
            <thead>
                <tr>
                    <th></th>
                    <th title="Peak frequency (kHz)">"kHz"</th>
                    <th title="Power (dB)">"dB"</th>
                    <th title="-6 dB bandwidth">"-6 dB"</th>
                    <th title="-10 dB bandwidth">"-10 dB"</th>
                </tr>
            </thead>
            <tbody>{rows}</tbody>
        </table>
    }
}

fn row(
    state: AppState,
    psd: &PsdResult,
    i: usize,
    peak: &PsdPeak,
    chosen: Memo<Option<usize>>,
    stale: Memo<bool>,
) -> impl IntoView {
    let color = peak_color(i);
    let freq_khz = peak.freq_hz / 1000.0;
    let band = band_of(psd, peak);
    let nyquist = f64::from(psd.sample_rate) / 2.0;
    let is_chosen = move || !stale.get() && chosen.get() == Some(i);

    let line: HoverLine = (peak.freq_hz, format!("{freq_khz:.1}k"), color.to_string());
    let show = move |lines: Vec<HoverLine>| {
        move |_: web_sys::MouseEvent| state.psd.hover_freqs().set(lines.clone())
    };
    let on_peak = show(vec![line.clone()]);
    let on_6db = show(hover_lines(line.clone(), peak.bw_6db, "-6dB", "#44aa66"));
    let on_10db = show(hover_lines(line, peak.bw_10db, "-10dB", "#aaaa44"));

    let double = DoublePress::new();
    let on_row_click = move |ev: web_sys::MouseEvent| {
        if double.is_second(&ev) && !stale.get_untracked() {
            listen::around_peak(state, band);
        }
    };
    let double_on_button = DoublePress::new();
    let on_button = move |ev: web_sys::MouseEvent| {
        // The row must not count this press.
        ev.stop_propagation();
        // The first press of a double-click sets the band. The second would
        // put it back.
        if double_on_button.is_second(&ev) || ev.detail() > 1 || stale.get_untracked() {
            return;
        }
        if chosen.get_untracked() == Some(i) {
            listen::leave_peak(state);
        } else {
            listen::around_peak(state, band);
        }
    };
    let title = move || {
        if !is_chosen() {
            format!(
                "Set HFR band to {} (or double-click the row)",
                khz_band(band.lo, band.hi, nyquist)
            )
        } else if let Some(r) = listen::band_before(state) {
            format!("Set HFR band back to {}", khz_band(r.lo, r.hi, nyquist))
        } else {
            "Turn HFR off".to_string()
        }
    };

    view! {
        <tr
            class="psd-peak-row"
            class:chosen=is_chosen
            on:mouseleave=move |_| state.psd.hover_freqs().set(Vec::new())
            on:mousedown=super::no_text_selection
            on:click=on_row_click
        >
            // The button's icon has the colour of the peak in the chart.
            <td class="psd-peak-idx" on:mouseenter=on_peak.clone()>
                <button
                    class="psd-listen-btn"
                    style=format!("--peak:{color}")
                    aria-pressed=move || if is_chosen() { "true" } else { "false" }
                    aria-label=format!("HFR band around {freq_khz:.1}\u{a0}kHz")
                    title=title
                    disabled=stale
                    on:click=on_button
                >
                    <Icon kind=Icon::Headphones />
                </button>
            </td>
            <td class="psd-peak-freq" on:mouseenter=on_peak.clone()>{format!("{freq_khz:.1}")}</td>
            <td class="psd-peak-power" on:mouseenter=on_peak>{db_text(peak.power_db)}</td>
            <td class="psd-peak-bw" on:mouseenter=on_6db>{range_view(peak.bw_6db)}</td>
            <td class="psd-peak-bw" on:mouseenter=on_10db>{range_view(peak.bw_10db)}</td>
        </tr>
    }
}
