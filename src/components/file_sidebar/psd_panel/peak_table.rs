//! The table of the power spectrum's peaks. A row's button, or a double-click
//! on the row, sets the HFR band around its peak. The button of the peak the
//! band is around puts back what was there before.

use super::{band_of, db_text, nearest_bin, peak_colour, DoublePress, Spectrum};
use crate::canvas::overlays::BAND_RGB;
use crate::components::icons::Icon;
use crate::dsp::psd::{PsdPeak, PsdResult};
use crate::focus_stack::FocusRange;
use crate::format_units::khz_band;
use crate::listen;
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

/// A line that the spectrogram draws while the pointer is on a cell:
/// frequency, label and colour (`state.psd.hover_freqs`).
type HoverLine = (f64, String, String);

/// The lines for a bandwidth column: the range's two edges.
fn ends(range: Option<(f64, f64)>, name: &str, colour: &str) -> Vec<HoverLine> {
    range.map_or(Vec::new(), |(lo, hi)| {
        vec![
            (lo, format!("{name} lo"), colour.to_string()),
            (hi, format!("{name} hi"), colour.to_string()),
        ]
    })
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

/// What a row of the table shows. A row stays in the page while its peak
/// changes, as it does during playback, so that a press always finds it.
#[derive(Clone, PartialEq)]
struct Row {
    peak: PsdPeak,
    /// The HFR band around it.
    band: FocusRange,
    nyquist: f64,
    /// The peak's colour in the chart.
    colour: String,
    /// The HFR band in force is the one around this peak.
    chosen: bool,
}

/// The rows: the peaks of `psd`, and below them the marked frequency of
/// `band`, the HFR band in force, when it is at none of the peaks. That is so
/// after a double-click on a small bump of the curve, and when another part of
/// the sound is shown. Its button is then the only one that puts back what was
/// there before.
fn rows_of(psd: &PsdResult, band: Option<FocusRange>) -> Vec<Row> {
    let nyquist = f64::from(psd.sample_rate) / 2.0;
    let mark = band.and_then(|b| b.mark);
    let chosen = mark.and_then(|m| listen::nearest_peak(&psd.peaks, m, psd.freq_resolution));
    let mut rows: Vec<Row> = (psd.peaks.iter().enumerate())
        .map(|(i, p)| Row {
            peak: p.clone(),
            band: band_of(psd, p),
            nyquist,
            colour: peak_colour(i).to_string(),
            chosen: chosen == Some(i),
        })
        .collect();
    if let (Some(band), Some(mark), None) = (band, mark, chosen) {
        let bin = nearest_bin(psd, mark);
        let Some(&power_db) = psd.power_db.get(bin) else {
            return rows;
        };
        rows.push(Row {
            // The spectrum need not have a peak there, so no bandwidths.
            peak: PsdPeak {
                freq_hz: mark,
                power_db,
                bin_index: bin,
                bw_6db: None,
                bw_10db: None,
            },
            band,
            nyquist,
            colour: format!("rgb({BAND_RGB})"),
            chosen: true,
        });
    }
    rows
}

#[component]
pub(super) fn PeakTable(spectrum: Spectrum) -> impl IntoView {
    let state = expect_context::<AppState>();
    let rows = Memo::new(move |_| {
        let mark = state.filter.band_ff_mark().get();
        let band = state
            .band_ff_range()
            .map(|(lo, hi)| FocusRange::new(lo, hi).with_mark(mark));
        spectrum.with(|m| m.as_ref().map_or(Vec::new(), |m| rows_of(&m.out, band)))
    });

    view! {
        <table class="psd-peak-table">
            <thead>
                <tr>
                    <th></th>
                    <th title="Peak frequency (kHz)">"kHz"</th>
                    <th title="Power (dB)">"dB"</th>
                    <th title="-6 dB bandwidth">"-6 dB"</th>
                    <th title="-10 dB bandwidth">"-10 dB"</th>
                </tr>
            </thead>
            <tbody>
                <For
                    each=move || 0..rows.with(Vec::len)
                    key=|i| *i
                    children=move |i| peak_row(state, i, rows)
                />
            </tbody>
        </table>
    }
}

fn peak_row(state: AppState, i: usize, rows: Memo<Vec<Row>>) -> impl IntoView {
    let now = move || rows.with_untracked(|r| r.get(i).cloned());
    // A row that is about to go has no peak for a moment.
    let text = move |f: fn(&PsdPeak) -> String| {
        move || rows.with(|r| r.get(i).map(|r| f(&r.peak)).unwrap_or_default())
    };
    let range = move |f: fn(&PsdPeak) -> Option<(f64, f64)>| {
        let ends = Memo::new(move |_| rows.with(|r| r.get(i).and_then(|r| f(&r.peak))));
        move || range_view(ends.get())
    };
    let chosen = Memo::new(move |_| rows.with(|r| r.get(i).is_some_and(|r| r.chosen)));
    let is_chosen = move || chosen.get();

    // The lines on the spectrogram while the pointer is on a cell.
    let hovered = RwSignal::new(None::<fn(&PsdPeak) -> Vec<HoverLine>>);
    Effect::new(move |was: Option<bool>| {
        let lines = hovered.get().and_then(|f| {
            rows.with(|r| {
                let Row { peak, colour, .. } = r.get(i)?;
                let khz = format!("{:.1}k", peak.freq_hz / 1000.0);
                let mut lines = vec![(peak.freq_hz, khz, colour.clone())];
                lines.extend(f(peak));
                Some(lines)
            })
        });
        let shown = lines.is_some();
        if shown || was == Some(true) {
            state.psd.hover_freqs().set(lines.unwrap_or_default());
        }
        shown
    });
    // The marked frequency's row goes when its button is pressed, with the
    // pointer still on it.
    on_cleanup(move || {
        if hovered.try_get_untracked().flatten().is_some() {
            state.psd.hover_freqs().set(Vec::new());
        }
    });
    let show =
        move |f: fn(&PsdPeak) -> Vec<HoverLine>| move |_: web_sys::MouseEvent| hovered.set(Some(f));

    let double = DoublePress::new();
    let on_row_click = move |ev: web_sys::MouseEvent| {
        if double.is_second(&ev) {
            if let Some(r) = now() {
                listen::around_peak(state, r.band);
            }
        }
    };
    let double_on_button = DoublePress::new();
    let on_button = move |ev: web_sys::MouseEvent| {
        // The row must not count this press.
        ev.stop_propagation();
        // The first press of a double-click sets the band. The second would
        // put it back.
        if double_on_button.is_second(&ev) || ev.detail() > 1 {
            return;
        }
        if chosen.get_untracked() {
            listen::leave_peak(state);
        } else if let Some(r) = now() {
            listen::around_peak(state, r.band);
        }
    };
    let title = move || {
        let Some(r) = rows.with(|r| r.get(i).cloned()) else {
            return String::new();
        };
        if !is_chosen() {
            format!(
                "Set HFR band to {} (or double-click the row)",
                khz_band(r.band.lo, r.band.hi, r.nyquist)
            )
        } else if let Some(b) = listen::band_before(state) {
            format!("Set HFR band back to {}", khz_band(b.lo, b.hi, r.nyquist))
        } else {
            "Turn HFR off".to_string()
        }
    };

    view! {
        <tr
            class="psd-peak-row"
            class:chosen=is_chosen
            on:mouseleave=move |_| hovered.set(None)
            on:mousedown=super::no_text_selection
            on:click=on_row_click
        >
            // The button's icon has the colour of the peak in the chart.
            <td class="psd-peak-idx" on:mouseenter=show(|_| Vec::new())>
                <button
                    class="psd-listen-btn"
                    style=move || {
                        let colour = rows.with(|r| r.get(i).map(|r| r.colour.clone()));
                        format!("--peak:{}", colour.unwrap_or_default())
                    }
                    aria-pressed=move || if is_chosen() { "true" } else { "false" }
                    aria-label=move || format!("HFR band around {}\u{a0}kHz", text(khz_text)())
                    title=title
                    on:click=on_button
                >
                    <Icon kind=Icon::Headphones />
                </button>
            </td>
            <td class="psd-peak-freq" on:mouseenter=show(|_| Vec::new())>{text(khz_text)}</td>
            <td class="psd-peak-power" on:mouseenter=show(|_| Vec::new())>{text(|p| db_text(p.power_db))}</td>
            <td class="psd-peak-bw" on:mouseenter=show(|p| ends(p.bw_6db, "-6dB", "#44aa66"))>{range(|p| p.bw_6db)}</td>
            <td class="psd-peak-bw" on:mouseenter=show(|p| ends(p.bw_10db, "-10dB", "#aaaa44"))>{range(|p| p.bw_10db)}</td>
        </tr>
    }
}

fn khz_text(p: &PsdPeak) -> String {
    format!("{:.1}", p.freq_hz / 1000.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 192 kHz, 187.5 Hz bins, with peaks at 45 kHz and 60 kHz.
    fn spectrum() -> PsdResult {
        let res = 187.5;
        let power_db: Vec<f64> = (0..=512)
            .map(|bin| {
                let hz = f64::from(bin) * res;
                [(45_000.0, -20.0), (60_000.0, -30.0)]
                    .iter()
                    .map(|(top, level)| level - (hz - top).abs() / 100.0)
                    .fold(-90.0, f64::max)
            })
            .collect();
        let peaks = [240, 320]
            .iter()
            .filter_map(|&bin| crate::dsp::psd::peak_at(&power_db, bin, res))
            .collect();
        PsdResult {
            power_db,
            freq_resolution: res,
            sample_rate: 192_000,
            nfft: 1024,
            peaks,
            frame_count: 1,
            peak_freq_range: None,
        }
    }

    fn chosen(band: Option<FocusRange>) -> Vec<(f64, bool)> {
        let rows = rows_of(&spectrum(), band);
        rows.iter().map(|r| (r.peak.freq_hz, r.chosen)).collect()
    }

    #[test]
    fn a_marked_frequency_that_is_no_peak_has_a_row_below_the_others() {
        let at = |hz: f64| Some(FocusRange::new(hz - 500.0, hz + 500.0).with_mark(Some(hz)));
        let both = [(45_000.0, false), (60_000.0, false)];
        assert_eq!(chosen(None), both);
        assert_eq!(chosen(Some(FocusRange::new(20_000.0, 80_000.0))), both);
        assert_eq!(chosen(at(60_000.0)), [(45_000.0, false), (60_000.0, true)]);
        assert_eq!(
            chosen(at(47_062.5)),
            [(45_000.0, false), (60_000.0, false), (47_062.5, true)]
        );
        let rows = rows_of(&spectrum(), at(47_062.5));
        assert!((rows[2].peak.power_db + 40.625).abs() < 1e-9);
        assert_eq!(Some(rows[2].band), at(47_062.5));
    }
}
