//! The icons of the kinds of sound in the Line drawing box's text ("Sounds like
//! insects"), on the screen and in an MP4 export. Each is on a grid of 24 x 24,
//! like `crate::components::icons`, and is made to be read at 15 px: who makes
//! the sound is filled in, and the lines are the sound. Beside a bird they go up
//! and down with its pitch, as on a spectrogram. Over a cricket they stop
//! between chirps and go on in a trill.

use leptos::prelude::*;
use oversample_ipc::moments::{MARKS, REGIONS};
use wasm_bindgen::JsValue;
use web_sys::{CanvasRenderingContext2d, CanvasWindingRule, Path2d};

/// Width and height in the text, px. `.pip-sound svg` in style.css has the same.
const SIZE_PX: f64 = 15.0;
/// Width with the space after it, px.
pub(super) const WIDTH_PX: f64 = SIZE_PX + 3.0;
const LINE_WIDTH: f64 = 1.75;

/// Path data on a grid of 24 x 24.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) struct SoundIcon {
    /// Drawn as a line.
    line: &'static str,
    /// Filled in, with the even-odd rule: a shape inside another is a hole.
    fill: &'static str,
}

impl SoundIcon {
    pub(super) fn view(self) -> impl IntoView {
        view! {
            <svg
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width=LINE_WIDTH.to_string()
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
            >
                <path d=self.line/>
                <path d=self.fill fill="currentColor" fill-rule="evenodd" stroke="none"/>
            </svg>
        }
    }

    /// Draws it with its left edge at `x` and its middle at `y`.
    pub(super) fn draw(
        self,
        ctx: &CanvasRenderingContext2d,
        x: f64,
        y: f64,
        colour: &str,
    ) -> Result<(), JsValue> {
        let line = Path2d::new_with_path_string(self.line)?;
        let fill = Path2d::new_with_path_string(self.fill)?;
        ctx.save();
        ctx.translate(x, y - SIZE_PX / 2.0)?;
        ctx.scale(SIZE_PX / 24.0, SIZE_PX / 24.0)?;
        ctx.set_line_width(LINE_WIDTH);
        ctx.set_line_cap("round");
        ctx.set_line_join("round");
        ctx.set_stroke_style_str(colour);
        ctx.set_fill_style_str(colour);
        ctx.stroke_with_path(&line);
        ctx.fill_with_path_2d_and_winding(&fill, CanvasWindingRule::Evenodd);
        ctx.restore();
        Ok(())
    }
}

/// A small bird at the lower left, for the kinds of bird sound: what is beside it
/// has the shape of the sound.
macro_rules! bird {
    () => {
        "M15.2 12.2l-2.9-1.7A3.5 3.5 0 0 0 5.8 12C5.4 14.6 4 16.6 1 20l4.6-.2c4.7.6 7.4-2.3 7.1-6.2zM8.8 11.8a0.8 0.8 0 1 0 1.6 0a0.8 0.8 0 1 0 -1.6 0z"
    };
}
/// The bird's legs.
macro_rules! bird_legs {
    () => {
        "M7.3 20.5V23M9.9 19.5V23"
    };
}
/// A cricket, with its sound above it.
macro_rules! cricket {
    () => {
        "M2.5 18.2C4 15.3 9 14 13.5 14.2c1-1.7 4.8-1.7 5.6.6.7 2-.7 3.7-3 3.9-4 .9-10 1.3-13.6-.5z"
    };
}
/// The cricket's legs and antenna.
macro_rules! cricket_legs {
    () => {
        "M9.5 16.5L6.3 10.5 2 22M12 18.5l-1 3.5M16 18.5l1.5 3.5M18.3 13.5c.7-2.5 2-3.7 4.2-4"
    };
}

const MUSIC: SoundIcon = SoundIcon {
    line: "M9 18V5l12-2v13",
    fill: "M3.3 18a3 3 0 1 0 6 0a3 3 0 1 0 -6 0zM15.3 16a3 3 0 1 0 6 0a3 3 0 1 0 -6 0z",
};

/// In the order of `NAMES` in `super::drawing`.
pub(super) const REGION_ICONS: [SoundIcon; REGIONS] = [
    // insects
    SoundIcon {
        line: "M12 9V4.5M12 5.5L9 2.5M12 5.5l3-3M7 10.5L3 8M17 10.5L21 8M6.5 14.5H2.5M17.5 14.5h4M7.5 18L4 21M16.5 18l3.5 3",
        fill: "M11.3 9.2v12.2C8 21 6.3 18 6.3 14.8c0-3 1.7-5.3 5-5.6zM12.7 9.2v12.2c3.3-.4 5-3.4 5-6.6 0-3-1.7-5.3-5-5.6zM8.8 8a3.2 3.2 0 0 1 6.4 0z",
    },
    MUSIC,
    // rain
    SoundIcon {
        line: "M5.5 14.5A6 6 0 1 1 14.7 7.3h1.5a4 4 0 0 1 2.3 7.3M8 14.5l-1.5 5M12.5 16l-1.5 5M17 14.5l-1.5 5",
        fill: "",
    },
    // a low rumble
    SoundIcon {
        line: "",
        fill: "M1.4 10.9L2.6 9.1L3.8 7.5L5.4 6.1L7.6 5.5L9.8 6.1L11.4 7.5L12.6 9.1L13.8 10.9L14.8 12.5L15.8 13.7L16.4 14.3L16.4 14.3L16.4 14.3L17 13.7L18 12.5L19 10.9A2.1 2.1 0 0 1 22.6 13.1L21.4 14.9L20.2 16.5L18.6 17.9L16.4 18.5L14.2 17.9L12.6 16.5L11.4 14.9L10.2 13.1L9.2 11.5L8.2 10.3L7.6 9.7L7.6 9.7L7.6 9.7L7 10.3L6 11.5L5 13.1A2.1 2.1 0 0 1 1.4 10.9z",
    },
    // clicks
    SoundIcon {
        line: "M1.5 19H4L5.5 4 7 19h4l1.5-9 1.5 9h4L19.5 6 21 19h1.5",
        fill: "",
    },
    // a motor
    SoundIcon {
        line: "M9 4h6M12 4v3.5M6.5 7.5h8.5l2.5 3h1.5v-1.5h2.5v9H19V16.5h-1.5L15 19.5H9L6.5 17zM6.5 12H2.5M2.5 9v6",
        fill: "",
    },
    // many birds
    SoundIcon {
        line: "M1.5 10c1.71-2.56 3.61-2.28 4.75 0.57c1.14-2.85 3.04-3.13 4.75-0.57M12.5 6c1.71-2.56 3.61-2.28 4.75 0.57c1.14-2.85 3.04-3.13 4.75-0.57M9.5 18.5c1.89-2.84 3.99-2.52 5.25 0.63c1.26-3.15 3.36-3.46 5.25-0.63",
        fill: "",
    },
    // animal calls
    SoundIcon {
        line: "",
        fill: "M12 11.5c3 0 6 3.6 6 6.4 0 2-1.4 3.1-3.2 3.1-1.1 0-1.8-.5-2.8-.5s-1.7.5-2.8.5C7.4 21 6 19.9 6 17.9c0-2.8 3-6.4 6-6.4zM2 11.6a2.2 2.2 0 1 0 4.4 0a2.2 2.2 0 1 0 -4.4 0zM6.2 6a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0zM12.8 6a2.5 2.5 0 1 0 5 0a2.5 2.5 0 1 0 -5 0zM17.6 11.6a2.2 2.2 0 1 0 4.4 0a2.2 2.2 0 1 0 -4.4 0z",
    },
    // people talking
    SoundIcon {
        line: "M14.5 9.5a2 2 0 0 1-2 2H6L2 15V4.5a2 2 0 0 1 2-2h8.5a2 2 0 0 1 2 2zM18 8.5h2a2 2 0 0 1 2 2V21.5l-4-3.5h-6.5a2 2 0 0 1-2-2V15",
        fill: "",
    },
    // faint outdoor noise
    SoundIcon {
        line: "M12 17v4.5M3 21.5h2M8 21.5h8M19 21.5h2",
        fill: "M12 1.5l5 6.5h-2.5l4.5 5.5h-2l3.5 4h-17l3.5-4H5L9.5 8H7z",
    },
];

/// In the order of [`MARKS`].
pub(super) const MARK_ICONS: [SoundIcon; MARKS.len()] = [
    // a fluting bird song
    SoundIcon {
        line: concat!(bird_legs!(), "M19.4 13.5V4c.3 2 3.1 2.3 3.1 5"),
        fill: concat!(bird!(), "M15.4 13.7a2.3 2.3 0 1 0 4.6 0a2.3 2.3 0 1 0 -4.6 0z"),
    },
    // a two-note whistle
    SoundIcon {
        line: concat!(bird_legs!(), "M10 4h5.5M17.5 8.5H23"),
        fill: bird!(),
    },
    // sliding whistles
    SoundIcon {
        line: concat!(bird_legs!(), "M10 3c1 5.5 4.5 5.5 6.5 2.5S21 2 22.5 8"),
        fill: bird!(),
    },
    // cawing crows
    SoundIcon {
        line: "M9.5 18v4M12.8 17v5",
        fill: "M13.8 3.5c2-.2 3.6.5 4.5 1.6L23 5l-4.6 2.7L22 10.5l-4.5-.4c.2 5-3.5 8.9-9.5 8.9l-3-.2-4 2.7.8-5C6 14 8.7 11 9.6 7.2c.5-2.2 2.2-3.5 4.2-3.7zM13.7 6.8a0.9 0.9 0 1 0 1.8 0a0.9 0.9 0 1 0 -1.8 0z",
    },
    // one person talking
    SoundIcon {
        line: "M17.2 6.5a4.5 4.5 0 0 1 0 6M20.2 3.8a8.6 8.6 0 0 1 0 11.4",
        fill: "M4.5 8a4 4 0 1 0 8 0a4 4 0 1 0 -8 0zM1.5 21.5c0-4.7 2.7-7.5 7-7.5s7 2.8 7 7.5z",
    },
    // a rising bird call
    SoundIcon {
        line: concat!(bird_legs!(), "M15 8.5L21.5 2.5M16.8 2.3h4.9v4.9"),
        fill: bird!(),
    },
    MUSIC,
    // short low whistles
    SoundIcon {
        line: concat!(bird_legs!(), "M14.5 21h3M20 21h3"),
        fill: bird!(),
    },
    // machinery
    SoundIcon {
        line: "M14.2 14.27L16.39 14.82L15.93 17.09L13.7 16.73L12.83 18.01L14 19.95L12.07 21.23L10.74 19.4L9.23 19.7L8.68 21.89L6.41 21.43L6.77 19.2L5.49 18.33L3.55 19.5L2.27 17.57L4.1 16.24L3.8 14.73L1.61 14.18L2.07 11.91L4.3 12.27L5.17 10.99L4 9.05L5.93 7.77L7.26 9.6L8.77 9.3L9.32 7.11L11.59 7.57L11.23 9.8L12.51 10.67L14.45 9.5L15.73 11.43L13.9 12.76zM7.3 14.5a1.7 1.7 0 1 0 3.4 0a1.7 1.7 0 1 0 -3.4 0zM21.3 5.74L22.98 6.19L22.45 7.9L20.81 7.32L20.06 8.02L20.5 9.7L18.76 10.1L18.44 8.39L17.46 8.08L16.22 9.31L15.01 8L16.33 6.87L16.1 5.86L14.42 5.41L14.95 3.7L16.59 4.28L17.34 3.58L16.9 1.9L18.64 1.5L18.96 3.21L19.94 3.52L21.18 2.29L22.39 3.6L21.07 4.73z",
        fill: "",
    },
    // a whistle, then a buzz
    SoundIcon {
        line: concat!(bird_legs!(), "M8 4.5h5l1.5-2.5 2 5 2-5 2 5 2-5"),
        fill: bird!(),
    },
    // steady insect noise
    SoundIcon {
        line: "M8.5 8C4 12 2 17 2.5 21.5 6 20.5 8.5 18 9.5 15M15.5 8C20 12 22 17 21.5 21.5 18 20.5 15.5 18 14.5 15",
        fill: "M7 6.5C7 4 9 3 12 3s5 1 5 3.5c0 1-.5 1.5-1 2 .5 5-1.2 10-4 13.5-2.8-3.5-4.5-8.5-4-13.5-.5-.5-1-1-1-2z",
    },
    // a steady hiss
    SoundIcon {
        line: "",
        fill: "M1.65 6a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM7.65 6a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM13.65 6a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM19.65 6a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM4.65 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM10.65 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM16.65 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM1.65 18a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM7.65 18a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM13.65 18a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM19.65 18a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0z",
    },
    // running water
    SoundIcon {
        line: "M2 6c1.7-2.3 3.3-2.3 5 0s3.3 2.3 5 0 3.3-2.3 5 0 3.3 2.3 5 0M2 12c1.7-2.3 3.3-2.3 5 0s3.3 2.3 5 0 3.3-2.3 5 0 3.3 2.3 5 0M2 18c1.7-2.3 3.3-2.3 5 0s3.3 2.3 5 0 3.3-2.3 5 0 3.3 2.3 5 0",
        fill: "",
    },
    // fast falling notes
    SoundIcon {
        line: concat!(bird_legs!(), "M10 2.5h2.5M14 5.5h2.5M17.5 9h2.5M20.5 12.5h2.5"),
        fill: bird!(),
    },
    // a noisy indoor crowd
    SoundIcon {
        line: "M1.5 9.5L12 2.5l10.5 7",
        fill: "M4.25 12.8a2.55 2.55 0 1 0 5.1 0a2.55 2.55 0 1 0 -5.1 0zM2.29 22.11c0-3.6 1.9-5.7 4.51-5.7s4.51 2.1 4.51 5.7zM14.65 12.8a2.55 2.55 0 1 0 5.1 0a2.55 2.55 0 1 0 -5.1 0zM12.69 22.11c0-3.6 1.9-5.7 4.51-5.7s4.51 2.1 4.51 5.7z",
    },
    // rasping grasshoppers
    SoundIcon {
        line: "M11 15L6 5.5 2 21M14.5 16.5l-1 5M17.5 16l2.5 5.5M20 9.5c-.5-3 .3-5 2-7",
        fill: "M1 13.5C6 11.5 11 11 15.5 11.2c.8-2.2 6.5-2.7 7 .8.3 2.5-1.5 4.5-4.5 5.2C12 18 6 17 1 13.5zM18.8 11.8a0.8 0.8 0 1 0 1.6 0a0.8 0.8 0 1 0 -1.6 0z",
    },
    // chirping crickets
    SoundIcon {
        line: concat!(cricket_legs!(), "M2 5.5L4 2l2 3.5L8 2l2 3.5M14 5.5L16 2l2 3.5L20 2l2 3.5"),
        fill: cricket!(),
    },
    // very high squeaks
    SoundIcon {
        line: "M3.5 20C.5 17 2 12.5 5 13M16.5 8.5l-.5-5M19.5 9.5L22 5.5M21 13l2-.5",
        fill: "M3 21c0-5.5 3.5-9 8.5-9 0-3 4-3.5 4.7-.7C18.5 13 20.5 15.5 22 18.5c0 1.5-1.5 2.5-3.5 2.5zM16.1 15.8a0.9 0.9 0 1 0 1.8 0a0.9 0.9 0 1 0 -1.8 0z",
    },
    // a high insect buzz
    SoundIcon {
        line: "M12.5 10.5C6.5 9.5 2.5 6 4 3.7S11.5 4.5 13.5 10M15 10c-.8-4 .2-7.7 2.300-7.7S19 6.5 16.5 10M19.5 13.5l3 5.5M10.5 14.5L8 17.5l1 4M14 15l-.5 3 1.5 3.5",
        fill: "M2 19.5C4 15 9 11.5 14 10.5c3-.7 6.7.2 6.800 2.5.1 2.400-3.5 3-6.300 2.800C10.5 15.7 6 17.5 2 19.5z",
    },
    // trilling frogs
    SoundIcon {
        line: "",
        fill: "M7 4a3.7 3.7 0 0 1 3.6 2.9h2.8A3.7 3.7 0 1 1 20 10.2c1.3 1.2 2 2.7 2 4.3 0 4-4.5 6.5-10 6.5S2 18.5 2 14.5c0-1.6.7-3.1 2-4.3A3.7 3.7 0 0 1 7 4zM5.5 14c1.5 2.8 11.5 2.8 13 0-.5 5-12.5 5-13 0zM5.8 7.7a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0zM15.8 7.7a1.2 1.2 0 1 0 2.4 0a1.2 1.2 0 1 0 -2.4 0z",
    },
    // a steady cricket trill
    SoundIcon {
        line: concat!(cricket_legs!(), "M2 5.5L4 2l2 3.5L8 2l2 3.5L12 2l2 3.5L16 2l2 3.5L20 2l2 3.5"),
        fill: cricket!(),
    },
    // rustling
    SoundIcon {
        line: "M2 22L9 15M14 21.5l3-4",
        fill: "M5 17C2.5 9 9 3 18.5 2 18 11.5 13 18.5 5 17zM7 15.7l6-7.2-7 6.2zM15 19c0-4 3-6.5 7.5-6.5C22.5 17 19.5 20 15 19z",
    },
    // bursts of clicks
    SoundIcon {
        line: "M1 19h1.4L3.9 5l1.6 14L7.1 5l1.6 14h5.6L15.9 5l1.6 14L19.1 5l1.6 14H23",
        fill: "",
    },
    // wind
    SoundIcon {
        line: "M12.8 19.6A2 2 0 1 0 14 16H2M17.5 8a2.5 2.5 0 1 1 2 4H2M9.8 4.4A2 2 0 1 1 11 8H2",
        fill: "",
    },
    // high whistles
    SoundIcon {
        line: concat!(bird_legs!(), "M8 2.5h4.5M17 2.5h5.5"),
        fill: bird!(),
    },
    // bursts of hissing
    SoundIcon {
        line: "",
        fill: "M0.85 4a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM5.85 4a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM3.35 8a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM0.85 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM5.85 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM3.35 16a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM0.85 20a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM5.85 20a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM15.45 4a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM20.45 4a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM17.95 8a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM15.45 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM20.45 12a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM17.95 16a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM15.45 20a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0zM20.45 20a1.35 1.35 0 1 0 2.7 0a1.35 1.35 0 1 0 -2.7 0z",
    },
];
