//! The Show menu of the Line drawing box: a switch for each part of the
//! drawing, with the part's mark in the drawing and what it shows. It is also
//! the key of the drawing's colours.

use crate::components::icons::Icon;
use crate::components::menu_button::MenuButton;
use crate::components::popup::{Align, Side};
use crate::pip::{LinePart, LinePartsOff};
use crate::settings::{self, keys};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;

// As STROKES in js/line-drawing.js.
const RISING: &str = "#ffb347";
const FALLING: &str = "#5cc8ff";
const LEVEL: &str = "#ececf0";
const CLICK: &str = "#ff6b8b";
/// For parts that have the colour of the kind of sound.
const LINE: &str = "#b9bdc9";

fn name(part: LinePart) -> &'static str {
    match part {
        LinePart::Rising => "Rising",
        LinePart::Falling => "Falling",
        LinePart::Level => "Level",
        LinePart::Click => "Clicks",
        LinePart::Older => "Older lines",
        LinePart::Uncommon => "Uncommon sounds",
        LinePart::Textures => "Textures",
        LinePart::Strokes => "Strokes",
        LinePart::Particles => "Particles",
        LinePart::Drops => "Drops",
        LinePart::Separate => "Separate calls",
        LinePart::Beats => "Slow beats",
    }
}

/// What the part shows. The strokes' names say it.
fn note(part: LinePart) -> Option<&'static str> {
    Some(match part {
        LinePart::Rising | LinePart::Falling | LinePart::Level | LinePart::Click => return None,
        // Its note is the colours (`COLOURS`).
        LinePart::Particles => return None,
        LinePart::Older => "The sound just before",
        LinePart::Uncommon => "A shape for each, such as rustling",
        LinePart::Textures => "Harmonics, pulses and noise",
        LinePart::Strokes => "Rising, falling and level notes",
        LinePart::Drops => "A dot for each raindrop",
        LinePart::Separate => "The rings are drawn twice",
        LinePart::Beats => "Rings swell 2 to 8 times a second",
    })
}

/// The colours of the particles.
const COLOURS: [(&str, &str); 4] = [
    (RISING, "rising"),
    (FALLING, "falling"),
    (LEVEL, "level"),
    (CLICK, "click"),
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
        LinePart::Uncommon => &[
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
        LinePart::Strokes => &[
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
        LinePart::Drops => &[
            ("M2 13H24", LINE, 1.2, 0.6),
            ("M5 8h.01M19 9h.01", "#63b4dc", 3.0, 1.0),
            ("M12 4h.01", "#63b4dc", 4.5, 1.0),
        ],
        LinePart::Separate => &[
            ("M4 8a6 6 0 1 0 12 0a6 6 0 1 0-12 0", LINE, 1.5, 1.0),
            ("M10 8a6 6 0 1 0 12 0a6 6 0 1 0-12 0", LINE, 1.5, 0.65),
        ],
        LinePart::Beats => &[
            ("M9.5 8a3.5 3.5 0 1 0 7 0a3.5 3.5 0 1 0-7 0", LINE, 1.6, 1.0),
            ("M6 8a7 7 0 1 0 14 0a7 7 0 1 0-14 0", LINE, 1.2, 0.55),
            ("M1 8H4M22 8H25", LEVEL, 1.4, 1.0),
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

/// The colours of the particles, for a style whose menu has no switch for each.
fn colours() -> impl IntoView {
    COLOURS.map(|(colour, word)| {
        view! {
            <span class="line-part-colour">
                <span class="line-part-dot" style:background=colour></span>
                {word}
            </span>
        }
    })
}

#[component]
pub(super) fn PartsMenu() -> impl IntoView {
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
        let on = move || !off.get().has(part);
        // Its strokes have a switch for each colour.
        let key = part == LinePart::Particles && !LinePart::Rising.is_in(style.get_untracked());
        view! {
            <div class="overlay-row line-part" class:on=on data-part=part.key()>
                <button
                    class="overlay-row-switch"
                    role="menuitemcheckbox"
                    aria-checked=move || on().to_string()
                    on:click=move |_| set(off.get_untracked().with(part, untrack(on)))
                >
                    {picture(part)}
                    <span class="overlay-row-text">
                        <span class="overlay-row-name">{name(part)}</span>
                        {note(part).map(|n| view! { <span class="overlay-row-note">{n}</span> })}
                        {key.then(|| view! { <span class="overlay-row-note">{colours()}</span> })}
                    </span>
                    <span class="switch-mark"></span>
                </button>
            </div>
        }
    };
    let label = move || {
        let off = move || Some(count.get()).filter(|(on, of)| on < of);
        view! {
            // In place of the word in a narrow box (style.css).
            <span class="line-parts-icon"><Icon kind=Icon::Sliders /></span>
            <span class="line-parts-word">"Show"</span>
            {move || off().map(|(on, of)| view! {
                <span class="line-parts-count">{format!("{on}/{of}")}</span>
            })}
        }
    };
    view! {
        <div class="line-parts" on:pointerdown=|ev: web_sys::PointerEvent| ev.stop_propagation()>
            <MenuButton
                class="pip-toggle line-parts-button"
                menu_class="line-parts-menu"
                role="menu"
                // Over the box, not over the drawing. The button's right side stays
                // where it is when the count comes.
                side=Side::Above
                align=Align::End
                title="Parts of the line drawing to show"
                label=ToChildren::to_children(label)
            >
                {move || LinePart::of(style.get()).map(row).collect_view()}
                // Always there, so that the menu keeps its size.
                <button
                    class="layer-panel-opt line-parts-all"
                    role="menuitem"
                    disabled=all_on
                    on:click=move |_| {
                        let shown = LinePart::of(style.get_untracked());
                        set(shown.fold(off.get_untracked(), |off, p| off.with(p, false)));
                    }
                >"Show all"</button>
            </MenuButton>
        </div>
    }
}
