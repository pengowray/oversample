//! "10 bands × 8 kHz" over the spectrogram, beside one of the bands of the HET comb: how many
//! there are and how wide. A press opens HET's settings. The lines and the handle for the
//! width are drawn by `overlays::draw_het_comb_overlay`.

use crate::canvas::coord::row_height;
use crate::canvas::overlays::labelled_band;
use crate::canvas::spectrogram_renderer::freq_to_y;
use crate::canvas::xform_picture::PictureXform;
use crate::components::layer_panel::toggle_panel;
use crate::components::mode_button::ssb_bands;
use crate::components::overflow_menu::on_picture;
use crate::components::track_size::track_size;
use crate::components::zoom_corner::shown_freq;
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel, PlaybackMode};
use leptos::prelude::*;

/// From the right edge of the view to the label: room for the handle.
const RIGHT_PX: f64 = 26.0;

/// "10 bands × 8 kHz".
fn bands_text(count: u32, width_hz: f64) -> String {
    let bands = if count == 1 { "band" } else { "bands" };
    let width = crate::format_units::khz(width_hz.round() as i64, 1);
    format!("{count}\u{00A0}{bands} \u{00D7} {width}")
}

#[component]
pub fn CombLabel() -> impl IntoView {
    let state = expect_context::<AppState>();
    let frame = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((0.0, 0.0));
    track_size(move || frame.get().map(|el| (*el).clone().into()), size);

    // The text, and the middle of the band it is beside, as (Hz, lowest, highest shown).
    let shown = Memo::new(move |_| {
        if state.playback.mode().get() != PlaybackMode::Heterodyne
            || state.viewmode.clean_view().get()
            || PictureXform::of_view(state).on
        {
            return None;
        }
        let bands = ssb_bands(state)?;
        let (lo, hi, _) = shown_freq(state)?;
        let (_, (from, to)) = labelled_band(bands, (lo, hi))?;
        let text = bands_text(bands.count(), bands.tuning().width_hz);
        Some((text, ((from + to) / 2.0, lo, hi)))
    });
    let open = move || state.panels.layer_panel_open().get() == Some(LayerPanel::HfrMode);
    let place = move || {
        let (w, h) = size.get();
        let (hz, lo, hi) = shown.get()?.1;
        let y = freq_to_y(hz, lo, hi, row_height(&state, h));
        let floor = crate::view_3d::floor(state, w, h);
        let (_, right) = crate::view_3d::seen_on(floor.as_ref(), w, y);
        let (x, y) = on_picture(state, (right - RIGHT_PX, y), w, h);
        Some(format!("left: {x:.1}px; top: {y:.1}px;"))
    };
    view! {
        <div class="comb-label-frame" node_ref=frame>
            <Show when=move || shown.with(Option::is_some)>
                <button
                    class="comb-label"
                    style=move || place().unwrap_or_default()
                    title="The HFR band is split into these bands, and all of them are heard together. Click for the settings."
                    // Its own press is not one outside the settings (`press_outside_closes`).
                    data-menu-open=move || open().then_some("")
                    aria-expanded=move || open().to_string()
                    on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()
                    on:touchstart=|ev: web_sys::TouchEvent| ev.stop_propagation()
                    on:click=move |ev: web_sys::MouseEvent| {
                        ev.stop_propagation();
                        toggle_panel(&state, LayerPanel::HfrMode);
                    }
                >
                    {move || shown.get().map(|(text, _)| text)}
                </button>
            </Show>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_how_many_bands_and_how_wide() {
        assert_eq!(bands_text(10, 8_000.0), "10\u{A0}bands \u{D7} 8\u{A0}kHz");
        assert_eq!(bands_text(1, 12_500.0), "1\u{A0}band \u{D7} 12.5\u{A0}kHz");
    }
}
