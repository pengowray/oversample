//! Inline stroke-SVG icon set.
//!
//! One consistent set of 24x24 line icons (Lucide-style geometry, drawn by
//! hand) replacing the emoji / platform-variable glyphs that used to sit in
//! buttons. Icons are `1em` square and use `currentColor`, so the parent's
//! `font-size` and `color` size and tint them exactly like text.

use leptos::prelude::*;

/// Which icon to draw. Names describe the picture, not the action, so the
/// same icon can serve several buttons.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Icon {
    /// Panel with the left pane marked (sidebar toggle).
    SidebarLeft,
    /// Panel with the right pane marked (info panel toggle).
    SidebarRight,
    Mic,
    /// Simple bat silhouette (wings spread, facing viewer).
    Bat,
    /// Filled play triangle.
    Play,
    /// Filled record circle.
    Record,
    /// Filled pause bars.
    Pause,
    /// Filled square.
    Stop,
    /// A bar and a triangle that points at it (to the start).
    SkipStart,
    /// Gear.
    Settings,
    /// Open hand (pan tool).
    Hand,
    /// Dashed rectangle (marquee select tool).
    Select,
    /// Picture frame (previews / thumbnails).
    Image,
    Trash,
    /// Arrow into a tray (save / download).
    Download,
    /// Cloud (Google Drive).
    Cloud,
    /// Cloud with a line through it: Google Drive gets nothing now.
    CloudOff,
    /// Cloud with an arrow up: on its way to Google Drive.
    CloudUp,
    /// Three horizontal lines.
    Menu,
    /// Grid (spectrogram overview).
    Grid,
    /// Sine wave (waveform overview).
    Wave,
    /// One steep falling line between two short flat ones (a bat's call on a
    /// spectrogram: one pulse).
    Pulse,
    ArrowLeft,
    ArrowRight,
    ArrowUp,
    ArrowDown,
    Undo,
    Redo,
    /// Four corner brackets (expand to full range).
    Fullscreen,
    /// Two arrows out to opposite corners (fill the window), and two that point in.
    Expand,
    Shrink,
    /// Plain window rectangle (snap to current view).
    Window,
    /// Small right-pointing chevron (disclosure / collapsed section).
    ChevronRight,
    /// Small down-pointing chevron (a button that opens a menu).
    ChevronDown,
    /// Small up-pointing chevron (one step up).
    ChevronUp,
    /// Two crossing arrows (a random choice).
    Shuffle,
    /// Tick (the option in use in a menu).
    Check,
    /// Diagonal cross (close).
    Close,
    /// Map pin (a location).
    MapPin,
    /// Flag on a pole (something marked for attention).
    Flag,
    /// Push pin (a row kept above the spectrogram). Not `MapPin`, which
    /// means a place.
    Pin,
    /// Page with a folded corner and lines of text (a licence or other
    /// document).
    Document,
    /// Five-pointed star outline (not a favourite: click to add).
    Star,
    /// Filled star (a favourite).
    StarFilled,
    /// Speech bubble (a person talking in a recording).
    Speech,
    /// Three stacked sheets (the Layers menu: marks drawn over the
    /// spectrogram).
    Layers,
    /// A rectangle with a small filled one in it (a picture-in-picture box).
    Pip,
    /// Line with an arrowhead at each end, up and down (the kHz zoom).
    ArrowsVertical,
    /// Line with an arrowhead at each end, left and right (the time zoom).
    ArrowsHorizontal,
    /// Magnifying glass with a plus (zoom in on something).
    ZoomIn,
    /// Open folder (open files from this device).
    FolderOpen,
    /// Magnifying glass (find something in a list or library).
    Search,
    /// Headphones (hear one part of the sound).
    Headphones,
    /// Three sliders side by side (a synthesizer's sound).
    Sliders,
    /// Three keys of a piano: a synthesizer's sound.
    Piano,
}

const STAR: &str =
    r#"<path d="M12 2.8l2.8 5.7 6.3.9-4.6 4.4 1.1 6.3L12 17.1l-5.6 3 1.1-6.3-4.6-4.4 6.3-.9z"/>"#;
const STAR_FILLED: &str = r#"<path d="M12 2.8l2.8 5.7 6.3.9-4.6 4.4 1.1 6.3L12 17.1l-5.6 3 1.1-6.3-4.6-4.4 6.3-.9z" fill="currentColor"/>"#;

impl Icon {
    /// SVG body (children of the `<svg>` element) for this icon.
    /// Everything inherits `stroke="currentColor" fill="none"` from the
    /// root; the few filled shapes opt in with `fill="currentColor"`.
    fn body(self) -> &'static str {
        match self {
            Icon::SidebarLeft => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M9 3v18"/><path d="M6 8v8" stroke-width="2.5"/>"#
            }
            Icon::SidebarRight => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M15 3v18"/><path d="M18 8v8" stroke-width="2.5"/>"#
            }
            Icon::Mic => {
                r#"<path d="M12 2a3 3 0 0 0-3 3v7a3 3 0 0 0 6 0V5a3 3 0 0 0-3-3z"/><path d="M19 10v2a7 7 0 0 1-14 0v-2"/><path d="M12 19v3"/>"#
            }
            Icon::Bat => {
                r#"<path d="M10 3.5l1 3h2l1-3"/><path d="M12 6.5c-1.5 1.5-3 2.5-5 2.5L2 13c2.5 0 3.5 2 4 4.5 1.5-1.5 3-1 4 1 .5-1.5 1-2.5 2-3 1 .5 1.5 1.5 2 3 1-2 2.5-2.5 4-1 .5-2.5 1.5-4.5 4-4.5l-5-4c-2 0-3.5-1-5-2.5z"/>"#
            }
            Icon::Play => r#"<path d="M7 4l13 8-13 8z" fill="currentColor"/>"#,
            Icon::Record => r#"<circle cx="12" cy="12" r="7" fill="currentColor"/>"#,
            Icon::Stop => {
                r#"<rect x="6" y="6" width="12" height="12" rx="1" fill="currentColor"/>"#
            }
            Icon::SkipStart => {
                r#"<path d="M19 5v14L8 12z" fill="currentColor"/><path d="M5 5v14" stroke-width="2.5"/>"#
            }
            Icon::Pause => {
                r#"<rect x="6" y="4" width="4" height="16" rx="1" fill="currentColor"/><rect x="14" y="4" width="4" height="16" rx="1" fill="currentColor"/>"#
            }
            Icon::Star => STAR,
            Icon::StarFilled => STAR_FILLED,
            Icon::Pip => {
                r#"<rect x="3" y="5" width="18" height="14" rx="2"/><rect x="12" y="12" width="6" height="4" rx="0.5" fill="currentColor"/>"#
            }
            Icon::Layers => {
                r#"<path d="M12 3l9 4.5-9 4.5-9-4.5z"/><path d="M3 12l9 4.5 9-4.5"/><path d="M3 16.5l9 4.5 9-4.5"/>"#
            }
            Icon::Speech => {
                r#"<path d="M21 15a2 2 0 0 1-2 2H7l-4 4V5a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2z"/>"#
            }
            Icon::MapPin => {
                r#"<path d="M20 10c0 5-5.5 10.2-7.4 11.8a1 1 0 0 1-1.2 0C9.5 20.2 4 15 4 10a8 8 0 0 1 16 0"/><circle cx="12" cy="10" r="3"/>"#
            }
            Icon::Flag => {
                r#"<path d="M5 15s1-1 4-1 5 2 8 2 3-1 3-1V4s-1 1-3 1-5-2-8-2-4 1-4 1z"/><path d="M5 22V3"/>"#
            }
            // Same path as PIN_SVG in live-embedding.js.
            Icon::Pin => {
                r#"<path d="M12 17v5"/><path class="icon-pin-head" d="M9 10.76a2 2 0 0 1-1.11 1.79l-1.78.9A2 2 0 0 0 5 15.24V16a1 1 0 0 0 1 1h12a1 1 0 0 0 1-1v-.76a2 2 0 0 0-1.11-1.79l-1.78-.9A2 2 0 0 1 15 10.76V7a1 1 0 0 1 1-1 2 2 0 0 0 0-4H8a2 2 0 0 0 0 4 1 1 0 0 1 1 1z"/>"#
            }
            Icon::Settings => {
                r#"<path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z"/><circle cx="12" cy="12" r="3"/>"#
            }
            Icon::Hand => {
                r#"<path d="M18 11V6a2 2 0 0 0-4 0v1"/><path d="M14 10V4a2 2 0 0 0-4 0v2"/><path d="M10 10.5V6a2 2 0 0 0-4 0v8"/><path d="M18 8a2 2 0 1 1 4 0v6a8 8 0 0 1-8 8h-2c-2.8 0-4.5-.86-5.99-2.34l-3.6-3.6a2 2 0 0 1 2.83-2.82L7 15"/>"#
            }
            Icon::Select => {
                r#"<rect x="4" y="4" width="16" height="16" rx="1" stroke-dasharray="3 2.5"/>"#
            }
            Icon::Image => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><circle cx="9" cy="9" r="1.75"/><path d="M21 15l-4.5-4.5L6 21"/>"#
            }
            Icon::Trash => {
                r#"<path d="M3 6h18"/><path d="M8 6V4h8v2"/><path d="M19 6l-1 14H6L5 6"/><path d="M10 11v6"/><path d="M14 11v6"/>"#
            }
            Icon::Download => {
                r#"<path d="M21 15v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4"/><path d="M7 10l5 5 5-5"/><path d="M12 15V3"/>"#
            }
            Icon::Cloud => {
                r#"<path d="M7 19a5 5 0 0 1-.6-9.96A6.5 6.5 0 0 1 19 10.7 4.2 4.2 0 0 1 17.8 19z"/>"#
            }
            Icon::CloudOff => {
                r#"<path d="M7 19a5 5 0 0 1-.6-9.96A6.5 6.5 0 0 1 19 10.7 4.2 4.2 0 0 1 17.8 19z"/><path d="M3 3l18 18"/>"#
            }
            Icon::CloudUp => {
                r#"<path d="M7 18.5a5 5 0 0 1-.6-9.96A6.5 6.5 0 0 1 19 10.2 4.2 4.2 0 0 1 17.8 18.5"/><path d="M12.4 21v-8.5"/><path d="M9 15.5l3.4-3.4 3.4 3.4"/>"#
            }
            Icon::Menu => r#"<path d="M4 6h16"/><path d="M4 12h16"/><path d="M4 18h16"/>"#,
            Icon::Grid => {
                r#"<rect x="3" y="3" width="18" height="18" rx="2"/><path d="M3 9h18"/><path d="M3 15h18"/><path d="M9 3v18"/><path d="M15 3v18"/>"#
            }
            Icon::Wave => r#"<path d="M2 12c2-6 3-6 5 0s3 6 5 0 3-6 5 0 3 6 5 0"/>"#,
            Icon::Pulse => r#"<path d="M9 3c0 9 1.5 14 8 16"/><path d="M3 21h18" stroke-dasharray="2 3"/>"#,
            Icon::ArrowLeft => r#"<path d="M19 12H5"/><path d="M12 5l-7 7 7 7"/>"#,
            Icon::ArrowRight => r#"<path d="M5 12h14"/><path d="M12 5l7 7-7 7"/>"#,
            Icon::ArrowUp => r#"<path d="M12 19V5"/><path d="M5 12l7-7 7 7"/>"#,
            Icon::ArrowDown => r#"<path d="M12 5v14"/><path d="M19 12l-7 7-7-7"/>"#,
            Icon::Undo => r#"<path d="M3 7v6h6"/><path d="M21 17a9 9 0 0 0-15-6.7L3 13"/>"#,
            Icon::Redo => r#"<path d="M21 7v6h-6"/><path d="M3 17a9 9 0 0 1 15-6.7L21 13"/>"#,
            Icon::Fullscreen => {
                r#"<path d="M8 3H5a2 2 0 0 0-2 2v3"/><path d="M21 8V5a2 2 0 0 0-2-2h-3"/><path d="M3 16v3a2 2 0 0 0 2 2h3"/><path d="M16 21h3a2 2 0 0 0 2-2v-3"/>"#
            }
            Icon::Expand => {
                r#"<path d="M15 3h6v6"/><path d="M21 3l-7 7"/><path d="M9 21H3v-6"/><path d="M3 21l7-7"/>"#
            }
            Icon::Shrink => {
                r#"<path d="M20 10h-6V4"/><path d="M14 10l7-7"/><path d="M4 14h6v6"/><path d="M10 14l-7 7"/>"#
            }
            Icon::Window => r#"<rect x="3" y="6" width="18" height="12" rx="2"/>"#,
            Icon::ArrowsVertical => {
                r#"<path d="M12 3v18"/><path d="M8 7l4-4 4 4"/><path d="M8 17l4 4 4-4"/>"#
            }
            Icon::ArrowsHorizontal => {
                r#"<path d="M3 12h18"/><path d="M7 8l-4 4 4 4"/><path d="M17 8l4 4-4 4"/>"#
            }
            Icon::ZoomIn => {
                r#"<circle cx="11" cy="11" r="7"/><path d="M21 21l-5-5"/><path d="M11 8v6"/><path d="M8 11h6"/>"#
            }
            Icon::ChevronRight => r#"<path d="M9 6l6 6-6 6"/>"#,
            Icon::ChevronDown => r#"<path d="M6 9l6 6 6-6"/>"#,
            Icon::ChevronUp => r#"<path d="M6 15l6-6 6 6"/>"#,
            Icon::Shuffle => {
                r#"<path d="M16 3h5v5"/><path d="M4 20L21 3"/><path d="M21 16v5h-5"/><path d="M15 15l6 6"/><path d="M4 4l5 5"/>"#
            }
            Icon::Check => r#"<path d="M4.5 12.8l4.8 4.7L19.5 7"/>"#,
            Icon::Close => r#"<path d="M6 6l12 12"/><path d="M18 6L6 18"/>"#,
            Icon::FolderOpen => {
                r#"<path d="M3 19V6a2 2 0 0 1 2-2h4l2 3h7a2 2 0 0 1 2 2v1"/><path d="M3 19l2.6-7.3A2 2 0 0 1 7.5 10H20a1.5 1.5 0 0 1 1.4 2l-2 5.7A2 2 0 0 1 17.5 19z"/>"#
            }
            Icon::Search => r#"<circle cx="11" cy="11" r="7"/><path d="M16.5 16.5L21 21"/>"#,
            Icon::Sliders => {
                r#"<path d="M4 21v-7M4 10V3M12 21v-9M12 8V3M20 21v-5M20 12V3M1 14h6M9 8h6M17 16h6"/>"#
            }
            Icon::Piano => {
                r#"<rect x="2.5" y="5" width="19" height="14" rx="1.5"/><path d="M8.8 13v6M15.2 13v6"/><path d="M7 5h3.6v8H7zM13.4 5H17v8h-3.6z" fill="currentColor" stroke="none"/>"#
            }
            Icon::Headphones => {
                r#"<path d="M4 15v-3a8 8 0 0 1 16 0v3"/><rect x="3" y="14" width="5" height="7" rx="1.5"/><rect x="16" y="14" width="5" height="7" rx="1.5"/>"#
            }
            Icon::Document => {
                r#"<path d="M14 3H7a2 2 0 0 0-2 2v14a2 2 0 0 0 2 2h10a2 2 0 0 0 2-2V8z"/><path d="M14 3v5h5"/><path d="M9 13h6"/><path d="M9 17h6"/>"#
            }
        }
    }
}

/// Render an inline SVG icon. Sized by the parent's `font-size` (`1em`),
/// tinted by `color`. Decorative: hidden from assistive tech, so keep the
/// `title=` on the surrounding button.
#[component]
pub fn Icon(kind: Icon, #[prop(default = "")] class: &'static str) -> impl IntoView {
    let class = if class.is_empty() {
        "icon".to_string()
    } else {
        format!("icon {class}")
    };
    view! {
        <svg
            class=class
            viewBox="0 0 24 24"
            width="1em"
            height="1em"
            fill="none"
            stroke="currentColor"
            stroke-width="1.75"
            stroke-linecap="round"
            stroke-linejoin="round"
            aria-hidden="true"
            inner_html=kind.body()
        ></svg>
    }
}
