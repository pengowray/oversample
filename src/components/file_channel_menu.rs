//! The Ch menu of the play controls for a file with more than 2 channels:
//! what is heard in stereo (the stereo mix, each pair of channels), then what
//! is heard in mono (all channels averaged, each channel). The spectrogram
//! and the wave show the same channels.
//!
//! The names are in `oversample_core::audio::channel_layout`. The Ch menu of a
//! file with 1 or 2 channels is in `bottom_toolbar`, and the menu of a
//! microphone with more than 2 channels in `channel_menu`.

use crate::audio::channel_layout::{
    choice_name, choice_short_name, choices, explicit, ChannelLayout,
};
use crate::audio::source::ChannelView;
use crate::components::popup::{Align, PopupPanel, Side};
use crate::state::store_fields::*;
use crate::state::{AppState, LayerPanel};
use leptos::prelude::*;

/// The channels of a file with more than 2.
#[derive(Clone, Copy, PartialEq)]
pub struct FileChannels {
    channels: u32,
    layout: Option<ChannelLayout>,
}

impl FileChannels {
    /// The present choice, as one of the menu's options.
    fn chosen(&self, state: AppState) -> ChannelView {
        let view = state.viewmode.channel_view().get();
        explicit(view, self.channels, self.layout.as_ref())
    }

    /// "Surround left and right"
    fn name(&self, view: ChannelView) -> String {
        choice_name(view, self.channels, self.layout.as_ref())
    }

    /// The tooltip of a pair of channels: which is heard on which side.
    fn sides(&self, view: ChannelView) -> Option<String> {
        let ChannelView::Pair(left, right) = view else {
            return None;
        };
        let name = |channel| self.name(ChannelView::Channel(channel));
        Some(format!("Left: {}. Right: {}.", name(left), name(right)))
    }

    /// The text of the button that opens the menu: "SL, SR".
    pub fn button_text(&self, state: AppState) -> String {
        choice_short_name(self.chosen(state), self.channels, self.layout.as_ref())
    }

    /// The button's tooltip: "Channels: Surround left and right".
    pub fn button_title(&self, state: AppState) -> String {
        format!("Channels: {}", self.name(self.chosen(state)))
    }

    /// What to keep for the option `view`. The option a file opens with is
    /// kept as `Stereo`, so that the next file opens with its own.
    fn kept(&self, view: ChannelView) -> ChannelView {
        let first = explicit(ChannelView::Stereo, self.channels, self.layout.as_ref());
        if view == first {
            ChannelView::Stereo
        } else {
            view
        }
    }
}

/// The current file's channels, when it has more than 2 and no timeline of
/// multitrack recordings is open (its Ch menu has the tracks). Reactive.
pub fn file_channels(state: AppState) -> Option<FileChannels> {
    let tracks = state
        .timeline
        .active()
        .with(|t| t.as_ref().is_some_and(|tv| !tv.tracks.is_empty()));
    let index = state.library.current_index().get()?;
    state.library.files().with(|files| {
        let file = files.get(index)?;
        (file.audio.channels > 2 && !tracks).then(|| FileChannels {
            channels: file.audio.channels,
            layout: file.audio.source.channel_layout(),
        })
    })
}

#[component]
pub fn FileChannelMenu(
    file: Memo<Option<FileChannels>>,
    /// The element around the button that opens the menu.
    anchor: NodeRef<leptos::html::Div>,
) -> impl IntoView {
    let state = expect_context::<AppState>();
    let is_open = Signal::derive(move || {
        state.panels.layer_panel_open().get() == Some(LayerPanel::Channel) && file.get().is_some()
    });
    let option = move |file: FileChannels, view: ChannelView| {
        let selected = move || file.chosen(state) == view;
        view! {
            <button
                role="option"
                title=file.sides(view)
                aria-selected=move || if selected() { "true" } else { "false" }
                class=move || crate::components::layer_panel::layer_opt_class(selected())
                on:click=move |_| {
                    crate::channel_choice::choose(state, file.kept(view));
                    state.panels.layer_panel_open().set(None);
                }
            >{file.name(view)}</button>
        }
    };

    view! {
        <PopupPanel
            is_open=is_open
            anchor=anchor
            preferred_side=Side::Above
            preferred_align=Align::Start
            class="layer-panel channel-menu"
        >
            {move || file.get().map(|file| {
                let (stereo, mono) = choices(file.channels, file.layout.as_ref());
                [("Stereo", stereo), ("Mono", mono)].map(|(title, views)| view! {
                    <div class="layer-panel-title">{title}</div>
                    <div role="listbox" aria-label=title>
                        {views.into_iter().map(|v| option(file, v)).collect::<Vec<_>>()}
                    </div>
                }).into_iter().collect::<Vec<_>>()
            })}
        </PopupPanel>
    }
}
