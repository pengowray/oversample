//! The Show menu of the Line drawing box: a switch for each part of the
//! drawing, with the part's mark in the drawing and what it shows. It is also
//! the key of the drawing's colours. The Abstract view has some of the same
//! switches in its View menu ([`part_row`]).

use crate::components::menu_button::MenuButton;
use crate::components::popup::{Align, Side};
use crate::components::track_size::track_size;
use crate::pip::{LinePart, LinePartsOff, LineStyle};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use wasm_bindgen::JsCast;

/// The width of a box, px, up to which its title bar has no list of styles: the
/// same as in style.css (`.pip-style-list`).
const NARROW: f64 = 290.0;

// As STROKES in js/line-parts.js.
const RISING: &str = "#ff5fbe";
const FALLING: &str = "#00e5ff";
const LEVEL: &str = "#ececf0";
const CLICK: &str = "#ffcd32";
/// For parts that have the colour of the kind of sound.
const LINE: &str = "#b9bdc9";

fn name(part: LinePart) -> &'static str {
    match part {
        LinePart::Rising => "Rising",
        LinePart::Falling => "Falling",
        LinePart::Level => "Level",
        LinePart::Click => "Clicks",
        LinePart::Older => "Older lines",
        LinePart::Shapes => "Shapes",
        LinePart::Textures => "Textures",
        LinePart::ToneOrNoise => "Tone or noise",
        LinePart::FlagColours => "Frequency colours",
        LinePart::NoteLines => "Pitch lines",
        LinePart::Particles => "Particles",
        LinePart::RainDots => "Rain dots",
        LinePart::CallGaps => "Gaps between calls",
        LinePart::Beats => "Beats",
        LinePart::Played => "Music notes",
    }
}

/// What the part shows. The strokes' names say it.
fn note(part: LinePart) -> Option<&'static str> {
    Some(match part {
        LinePart::Rising | LinePart::Falling | LinePart::Level | LinePart::Click => return None,
        // Their notes are the colours (`COLOURS`, `FLAGS`).
        LinePart::Particles | LinePart::FlagColours => return None,
        LinePart::Older => "Fading lines from the moments before",
        LinePart::Shapes => "For sounds such as rustling or music",
        LinePart::Textures => "Harmonics, pulses and noise",
        LinePart::ToneOrNoise => "Solid for tones, broken up for noise",
        LinePart::NoteLines => "On the traces: rising, falling and level",
        LinePart::RainDots => "For sudden sounds in rain-like sound",
        LinePart::CallGaps => "The line fades in the silences",
        LinePart::Beats => "Rings swell with a steady rhythm",
        LinePart::Played => "Each note name has its own colour",
    })
}

/// The colours of the particles.
const COLOURS: [(&str, &str); 4] = [
    (RISING, "rising"),
    (FALLING, "falling"),
    (LEVEL, "level"),
    (CLICK, "click"),
];

/// The colours of the frequencies from 1 to 9 kHz, and in high sound from 10 to 90 kHz, as
/// `bandOf` and BAND_RGB in js/line-parts.js.
const FLAGS: [(&str, [&str; 2]); 9] = [
    ("#ba7038", ["1", "10"]),
    ("#ff3e38", ["2", "20"]),
    ("#ffa014", ["3", "30"]),
    ("#ffee28", ["4", "40"]),
    ("#30c44c", ["5", "50"]),
    ("#487cff", ["6", "60"]),
    ("#be58ff", ["7", "70"]),
    ("#a8a8a8", ["8", "80"]),
    ("#ffffff", ["9\u{a0}kHz", "90\u{a0}kHz"]),
];

/// The lines of the part's mark in a box of 26 by 16: path, colour, width and
/// opacity.
type Mark = &'static [(&'static str, &'static str, f64, f64)];

fn mark(part: LinePart) -> Mark {
    match part {
        LinePart::Rising => &[("M4 13L22 3", RISING, 2.6, 1.0)],
        LinePart::Falling => &[("M4 3L22 13", FALLING, 2.6, 1.0)],
        LinePart::Level => &[("M4 8H22", LEVEL, 2.6, 1.0)],
        LinePart::Click => &[("M13 1V15", CLICK, 1.8, 1.0)],
        LinePart::Older => &[
            ("M5 14A8 8 0 0 1 21 14", LINE, 1.6, 1.0),
            ("M2.5 11A11 11 0 0 1 23.5 11", LINE, 1.3, 0.6),
            ("M3 6A14 14 0 0 1 23 6", LINE, 1.1, 0.35),
        ],
        LinePart::Shapes => &[
            ("M2 13H24", LINE, 1.2, 0.5),
            (
                "M4 10L7 3L9.5 10M12 10L15 5L17 10M19 10L21 7L22.5 10",
                LEVEL,
                1.5,
                1.0,
            ),
        ],
        LinePart::Textures => &[
            ("M2 4H24", LINE, 1.0, 0.7),
            ("M2 8H24", LINE, 1.0, 0.7),
            ("M3 13H6M9 13H12M15 13H18M21 13H24", LINE, 2.0, 1.0),
        ],
        LinePart::ToneOrNoise => &[
            ("M2 10C5 4 9 4 13 9", LINE, 1.8, 1.0),
            (
                "M15 8h.01M16.5 11h.01M18 7.5h.01M19 10.5h.01M20.5 6h.01M21.5 9h.01M23 5h.01M24 7.5h.01M17.5 13h.01M22.5 12h.01",
                LINE,
                1.5,
                0.9,
            ),
        ],
        // The flags of 2, 3, 4 and 5 kHz, as BAND_RGB in js/line-parts.js.
        LinePart::FlagColours => &[
            ("M3 12A12 12 0 0 1 7 5.5", "#ff3e38", 2.4, 1.0),
            ("M7.5 5A12 12 0 0 1 13 3", "#ffa014", 2.4, 1.0),
            ("M13.5 3A12 12 0 0 1 19 5.2", "#ffee28", 2.4, 1.0),
            ("M19.5 5.6A12 12 0 0 1 23 12", "#30c44c", 2.4, 1.0),
        ],
        LinePart::NoteLines => &[
            ("M2 14H24M4 10H22", LINE, 1.0, 0.5),
            ("M5 12C10 12 11 4 21 3", LEVEL, 2.2, 1.0),
        ],
        LinePart::Particles => &[
            (
                "M4 11a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                RISING,
                1.4,
                1.0,
            ),
            (
                "M11 5a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0-5 0",
                FALLING,
                1.4,
                1.0,
            ),
            ("M19 8V14M21.5 9V13", CLICK, 1.4, 1.0),
        ],
        LinePart::RainDots => &[
            ("M2 13H24", LINE, 1.2, 0.6),
            ("M5 8h.01M19 9h.01", "#63b4dc", 3.0, 1.0),
            ("M12 4h.01", "#63b4dc", 4.5, 1.0),
        ],
        LinePart::CallGaps => &[
            ("M7.6 3.8A6.5 6.5 0 0 1 17 2.8", LINE, 1.8, 1.0),
            ("M19.4 6.8A6.5 6.5 0 0 1 15.6 13.9", LINE, 1.8, 1.0),
            ("M9.6 13.5A6.5 6.5 0 0 1 6.5 8.2", LINE, 1.8, 1.0),
        ],
        LinePart::Beats => &[
            ("M9.5 8a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0", LINE, 1.6, 1.0),
            ("M6 8a7 7 0 1 0 14 0a7 7 0 1 0-14 0", LINE, 1.2, 0.55),
            ("M1 8H4M22 8H25", LEVEL, 1.4, 1.0),
        ],
        // In the colours of C, E and A.
        LinePart::Played => &[
            ("M3 13H13", "#ff9b92", 2.4, 1.0),
            ("M8 8H23", "#85d389", 2.4, 1.0),
            ("M14 3H22", "#c4abff", 2.4, 1.0),
        ],
    }
}

fn picture(part: LinePart) -> impl IntoView {
    let lines = mark(part).iter().map(|&(d, colour, width, opacity)| {
        view! { <path d=d stroke=colour stroke-width=width opacity=opacity></path> }
    });
    view! {
        <svg
            class="line-part-mark"
            viewBox="0 0 26 16"
            fill="none"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
        >{lines.collect_view()}</svg>
    }
}

/// A row of colours with their words.
fn colours<const N: usize>(list: [(&'static str, &'static str); N]) -> impl IntoView {
    list.map(|(colour, word)| {
        view! {
            <span class="line-part-colour">
                <span class="line-part-dot" style:background=colour></span>
                {word}
            </span>
            // For screen readers: the margin is not a space.
            " "
        }
    })
}

/// The switch of a part, with its mark. `off` has the parts that are off, and `set`
/// changes them. With `key` it has the colours of the strokes. `high`: the sound drawn is
/// that of bats.
pub(crate) fn part_row(
    part: LinePart,
    role: &'static str,
    key: bool,
    high: Signal<bool>,
    off: Signal<LinePartsOff>,
    set: impl Fn(LinePartsOff) + 'static,
) -> impl IntoView {
    let on = move || !off.get().has(part);
    let flags = part == LinePart::FlagColours;
    view! {
        <div class="overlay-row line-part" class:on=on data-part=part.key()>
            <button
                class="overlay-row-switch"
                role=role
                aria-checked=move || on().to_string()
                on:click=move |_| set(off.get_untracked().with(part, untrack(on)))
            >
                {picture(part)}
                <span class="overlay-row-text">
                    <span class="overlay-row-name">{name(part)}</span>
                    {note(part).map(|n| view! { <span class="overlay-row-note">{n}</span> })}
                    {key.then(|| view! { <span class="overlay-row-note">{colours(COLOURS)}</span> })}
                    {flags.then(|| view! { <span class="overlay-row-note line-part-flags">
                        {move || colours(FLAGS.map(|(c, khz)| (c, khz[usize::from(high.get())])))}
                    </span> })}
                </span>
                <span class="switch-mark"></span>
            </button>
        </div>
    }
}

#[component]
pub(super) fn PartsMenu(#[prop(into)] high: Signal<bool>) -> impl IntoView {
    let state = expect_context::<AppState>();
    let style = state.viewmode.pip_drawing_style();
    let off = state.viewmode.pip_drawing_off();
    let set = move |new: LinePartsOff| {
        off.set(new);
        settings::set_raw(keys::PIP_DRAWING_OFF, &new.text());
    };
    // How many of the style's parts are on, and how many there are.
    let count = Memo::new(move |_| {
        let (style, off) = (style.get(), off.get());
        let on = LinePart::of(style).filter(|p| !off.has(*p)).count();
        (on, LinePart::of(style).count())
    });
    let all_on = move || count.get().0 == count.get().1;
    let row = move |part: LinePart| {
        // The strokes have a switch for each colour of the particles.
        let key = part == LinePart::Particles && !LinePart::Rising.is_in(style.get_untracked());
        let model = part == LinePart::Beats;
        view! {
            {part_row(part, "menuitemcheckbox", key, high, off.into(), set)}
            {model.then(|| view! { <crate::components::pip::beat_model::BeatModel /> })}
        }
    };
    let label = move || {
        let off = move || Some(count.get()).filter(|(on, of)| on < of);
        view! {
            <span>"Show"</span>
            {move || off().map(|(on, of)| view! {
                <span class="line-parts-count">{format!("{on}/{of}")}</span>
            })}
        }
    };
    // A narrow box has no room for the styles in its title bar: they are here.
    let root = NodeRef::<leptos::html::Div>::new();
    let size = RwSignal::new((f64::MAX, 0.0));
    track_size(
        move || root.get()?.closest(".pip-box").ok()??.dyn_into().ok(),
        size,
    );
    let narrow = Memo::new(move |_| size.get().0 <= NARROW);
    let styles = move || {
        let rows = LineStyle::ALL.map(|s| {
            view! {
                <button
                    class="layer-panel-opt"
                    class:sel=move || style.get() == s
                    role="menuitemradio"
                    aria-checked=move || (style.get() == s).to_string()
                    on:click=move |_| super::choose_style(state, s)
                >{s.label()}</button>
            }
        });
        view! {
            <div class="line-parts-styles" role="group" aria-label=super::STYLE_NAME>
                {rows.collect_view()}
            </div>
            <div class="layer-panel-divider"></div>
        }
    };
    view! {
        <div class="line-parts" node_ref=root on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()>
            <MenuButton
                class="pip-toggle line-parts-button"
                menu_class="line-parts-menu"
                role="menu"
                // Over the box, not over the drawing. The button's right side stays
                // where it is when the count comes.
                side=Side::Above
                align=Align::End
                title="What the line drawing shows"
                label=ToChildren::to_children(label)
            >
                {move || narrow.get().then(styles)}
                {move || LinePart::of(style.get()).map(row).collect_view()}
                // Always there, so that the menu keeps its size. Not natively disabled:
                // the focus would go with the press that turns the last part on, and
                // Escape would then not close the menu but stop the microphone.
                <button
                    class="layer-panel-opt line-parts-all"
                    role="menuitem"
                    class:disabled=all_on
                    aria-disabled=move || all_on().to_string()
                    on:click=move |_| {
                        let shown = LinePart::of(style.get_untracked());
                        set(shown.fold(off.get_untracked(), |off, p| off.with(p, false)));
                    }
                >"Show all"</button>
            </MenuButton>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source_layers::overlay::STYLE;
    use crate::source_layers::Layer;

    fn rgb(hex: &str) -> [u8; 3] {
        std::array::from_fn(|i| u8::from_str_radix(&hex[1 + 2 * i..3 + 2 * i], 16).unwrap())
    }

    /// The menu is the key of the drawing, and clicks and falling strokes have
    /// the colours of Clicks and Tones in Echo separation.
    #[test]
    fn the_strokes_have_the_same_colours_everywhere() {
        let [up, down, level, click] = [RISING, FALLING, LEVEL, CLICK].map(rgb);
        let script = include_str!("../../../../js/line-parts.js");
        let strokes = format!(
            "STROKES = {{ up: {up:?}, down: {down:?}, level: {level:?}, click: {click:?} }}"
        );
        assert!(
            script.contains(&strokes),
            "js/line-parts.js has no {strokes}"
        );
        assert_eq!(down, STYLE[Layer::Lines.index()].0);
        assert_eq!(click, STYLE[Layer::Transients.index()].0);
    }
}
