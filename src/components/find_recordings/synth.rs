//! The synthesizers in the library: Batsune (`crate::bat_voice`) and BirdNET dream
//! (`crate::birdnet_dream`). A species that one of them can make has a row for it
//! before its recordings in the table, with Play synth, Options (`synth_options.rs`)
//! and Load.
//!
//! Preview and Load make the synthesizer's default sound of the species. To the
//! player and to Load, a line is a [`RecordingItem`] whose `audio_via` is
//! [`AUDIO_VIA_SYNTH`] and whose id names the sound ([`DefaultSound::id`]). The lines
//! are never in the recordings list, and nothing about them is sent to the server.
//!
//! A preview's render is in [`PREVIEW_RENDER`] while it runs. Stop, another preview
//! and closing the dialog end it ([`stop_preview_render`]); Load of the same sound
//! takes it over ([`take_preview_render`]).

use std::cell::RefCell;
use std::sync::Arc;

use leptos::prelude::*;
use leptos::task::spawn_local;

use crate::bat_voice;
use crate::birdnet_dream::{self, Names, Song};
use crate::components::file_sidebar::load_named_bytes_id;
use crate::components::icons::Icon;
use crate::search_client::{RecordingItem, SpeciesHit, AUDIO_VIA_SYNTH};
use crate::source_site::SourceSite;
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::synth_file::{self, SYNTHETIC};
use crate::synth_render::{Render, RenderError, Sound};

use super::load::load_button;
use super::model::{Find, Selected};
use super::text::*;

/// BirdNET+ V3.0's confidence in a BirdNET dream, in percent, below which its line is
/// grey.
const WEAK_PERCENT: u8 = 50;

/// A synthesizer's default sound of one species.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum DefaultSound {
    Batsune(&'static bat_voice::Species),
    /// The song in this row.
    Dream(u16),
}

impl DefaultSound {
    pub fn site(self) -> SourceSite {
        match self {
            DefaultSound::Batsune(_) => SourceSite::Batsune,
            DefaultSound::Dream(_) => SourceSite::BirdnetDream,
        }
    }

    fn sample_rate(self) -> u32 {
        match self {
            DefaultSound::Batsune(_) => bat_voice::SAMPLE_RATE,
            DefaultSound::Dream(_) => birdnet_dream::SAMPLE_RATE,
        }
    }

    /// "synth-batsune:myotis-daubentonii:default", "synth-birdnet-dream:412:default".
    fn id(self) -> String {
        let site = self.site();
        let site = site.search_key().unwrap_or_default();
        match self {
            DefaultSound::Batsune(species) => format!("{site}:{}:default", species.id),
            DefaultSound::Dream(row) => format!("{site}:{row}:default"),
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        let (site, rest) = id.split_once(':')?;
        let species = rest.strip_suffix(":default")?;
        match SourceSite::from_search_key(site) {
            SourceSite::Batsune => bat_voice::species()
                .iter()
                .find(|s| s.id == species)
                .map(DefaultSound::Batsune),
            SourceSite::BirdnetDream => species.parse().ok().map(DefaultSound::Dream),
            _ => None,
        }
    }

    /// Starts making the sound. `item` is its line's.
    fn start(self, item: &RecordingItem) -> Result<Render, String> {
        match self {
            DefaultSound::Batsune(species) => bat_voice::make_default(species),
            DefaultSound::Dream(row) => birdnet_dream::make(row, &item.en, &item.scientific()),
        }
    }
}

/// A synthesizer's row in a species' table.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct SynthLine {
    pub sound: DefaultSound,
    pub item: RecordingItem,
    pub note: String,
    pub tip: Option<String>,
    pub weak: bool,
}

impl SynthLine {
    fn new(sound: DefaultSound, hit: &SpeciesHit) -> Self {
        let site = sound.site();
        SynthLine {
            sound,
            item: RecordingItem {
                id: sound.id(),
                source: site.search_key().unwrap_or_default().to_string(),
                gen: hit.gen.clone(),
                sp: hit.sp.clone(),
                en: hit.common_name().unwrap_or_default().to_string(),
                kind: hit.kind.clone(),
                smp: Some(sound.sample_rate()),
                audio_via: AUDIO_VIA_SYNTH.to_string(),
                ..RecordingItem::default()
            },
            note: BATSUNE_NOTE.to_string(),
            tip: None,
            weak: false,
        }
    }

    fn dream(song: Song, hit: &SpeciesHit) -> Self {
        let percent = song.percent.to_string();
        let percent = [("percent", percent.as_str())];
        let weak = song.percent < WEAK_PERCENT;
        let confidence = if weak {
            DREAM_LOW_CONFIDENCE
        } else {
            DREAM_CONFIDENCE
        };
        SynthLine {
            note: fill(confidence, &percent),
            tip: Some(fill(DREAM_TIP, &percent)),
            weak,
            ..SynthLine::new(DefaultSound::Dream(song.row), hit)
        }
    }

    /// "Batsune".
    pub fn synth(&self) -> &str {
        crate::search_client::source_label(&self.item.source)
    }
}

/// The lines of a species. The Sample rate filter applies to them as to recordings;
/// the filters on place and source do not. `names` is None until the list of BirdNET
/// dreams has arrived.
fn lines(hit: &SpeciesHit, min_smp: Option<u32>, names: Option<&Names>) -> Vec<SynthLine> {
    if hit.sp.is_empty() {
        return Vec::new();
    }
    let scientific = hit.scientific();
    let batsune = bat_voice::species_named(&scientific)
        .map(|species| SynthLine::new(DefaultSound::Batsune(species), hit));
    let dream = names
        .and_then(|n| n.find(&scientific))
        .map(|song| SynthLine::dream(song, hit));
    batsune
        .into_iter()
        .chain(dream)
        .filter(|line| min_smp.is_none_or(|min| line.sound.sample_rate() >= min))
        .collect()
}

impl Find {
    /// Fetches the list of BirdNET dreams the first time a species is opened.
    pub(super) fn watch_dream_names(self) {
        self.dream_names.set(birdnet_dream::names_fetched());
        let asked = StoredValue::new(false);
        Effect::new(move |_| {
            let wanted =
                self.synths_on.get() && self.selected.with(|s| matches!(s, Selected::Species(_)));
            if !wanted || asked.get_value() || self.dream_names.with_untracked(Option::is_some) {
                return;
            }
            asked.set_value(true);
            spawn_local(async move {
                match birdnet_dream::fetch_names().await {
                    Ok(names) => {
                        self.dream_names.try_set(Some(names));
                    }
                    // The next species opened asks again.
                    Err(e) => {
                        log::warn!("names of the BirdNET dreams: {e}");
                        asked.try_set_value(false);
                    }
                }
            });
        });
    }

    /// Synths in the Source filter, ticked or not. Kept for the next visits.
    pub(super) fn set_synths_on(self, on: bool) {
        self.synths_on.set(on);
        crate::settings::set_bool(crate::settings::keys::FIND_SYNTHS, on);
    }
}

/// The synthesizers' rows of the species `hit`: none when it has none, or Synths is
/// unticked in the Source filter.
pub(super) fn synth_lines(f: Find, hit: SpeciesHit) -> Memo<Vec<SynthLine>> {
    Memo::new(move |_| {
        if !f.synths_on.get() {
            return Vec::new();
        }
        let min_smp = f.min_smp.get();
        f.dream_names
            .with(|names: &Option<Arc<Names>>| lines(&hit, min_smp, names.as_deref()))
    })
}

/// `lines` as rows of the recordings table. `with_dist`: the table has a Distance column.
pub(super) fn synth_rows(
    f: Find,
    lines: Memo<Vec<SynthLine>>,
    with_dist: impl Fn() -> bool + Copy + Send + Sync + 'static,
) -> impl IntoView {
    move || {
        lines
            .get()
            .into_iter()
            .map(|line| synth_row(f, line, with_dist))
            .collect::<Vec<_>>()
    }
}

/// A row like a recording's (`detail_pane.rs`), with a piano for its type and the
/// synthesizer's name for its place. The empty cells keep the sample rate in its column.
fn synth_row(
    f: Find,
    line: SynthLine,
    with_dist: impl Fn() -> bool + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let name = line.synth().to_string();
    let options_label = fill(OPTIONS_LABEL, &[("synth", &name)]);
    let item = line.item.clone();
    let rate = row_rate_text(&item).unwrap_or_default();
    let (weak, tip, note) = (line.weak, line.tip.clone(), line.note.clone());
    view! {
        <div class="find-rec-row find-synth" class:weak=weak class:with-dist=with_dist>
            <span class="find-rec-type" title=SYNTHETIC role="img" aria-label=SYNTHETIC>
                <Icon kind=Icon::Piano />
            </span>
            <span class="find-rec-place-cell">
                {move || with_dist().then(|| view! { <span class="find-rec-dist"></span> })}
                <span class="find-rec-place">{name}</span>
            </span>
            <span class="find-rec-date"></span>
            <span class="find-rec-num"></span>
            <span class="find-rec-num find-rec-rate">{rate}</span>
            <span class="find-rec-actions">
                // No group: the sample rate says whether it plays as a bat's call or 1:1.
                {f.preview_button(&item, None)}
                <button
                    class="xc-btn xc-btn-small find-synth-options"
                    aria-label=options_label
                    // A Load that ends would close the page with the settings in it.
                    disabled=move || f.loading.get().is_some()
                    on:click=move |_| {
                        f.stop_main_player();
                        f.stop_preview();
                        f.synth_options.set(Some(line.clone()));
                    }
                >
                    {OPTIONS}
                </button>
                {load_button(f, item)}
            </span>
            <span class="find-rec-detail">
                <span class="find-synth-note" title=tip>{note}</span>
            </span>
        </div>
    }
}

thread_local! {
    /// The preview's render while it runs, with the id of its sound.
    static PREVIEW_RENDER: RefCell<Option<(String, Render)>> = const { RefCell::new(None) };
}

/// Ends the preview's render, if one runs.
pub(super) fn stop_preview_render() {
    let render = PREVIEW_RENDER.with(|p| p.borrow_mut().take());
    drop(render);
}

/// The preview's render of the sound `id`, if it runs, for Load to wait for.
pub(super) fn take_preview_render(id: &str) -> Option<Render> {
    PREVIEW_RENDER
        .with(|p| p.borrow_mut().take_if(|(of, _)| of == id))
        .map(|(_, render)| render)
}

fn start(item: &RecordingItem) -> Result<Render, RenderError> {
    DefaultSound::from_id(&item.id)
        .ok_or_else(|| format!("unexpected id {}", item.id))
        .and_then(|sound| sound.start(item))
        .map_err(RenderError::Failed)
}

/// Makes the sound of `item` for the preview.
pub(super) async fn render_for_preview(item: &RecordingItem) -> Result<Sound, RenderError> {
    let render = start(item)?;
    let sound = render.wait();
    PREVIEW_RENDER.with(|p| *p.borrow_mut() = Some((item.id.clone(), render)));
    let sound = sound.await;
    // A stopped render is out of the slot already, and a newer one may be in it.
    if !matches!(sound, Err(RenderError::Stopped)) {
        stop_preview_render();
    }
    sound
}

/// Makes the sound of `item` for Load, or waits for `running`, the preview's render of it.
pub(super) async fn render_for_load(
    item: &RecordingItem,
    running: Option<Render>,
) -> Result<Sound, RenderError> {
    let render = match running {
        Some(render) => render,
        None => start(item)?,
    };
    render.wait().await
}

/// Opens a WAV file of the synthesizer `site` as the current file. A synthesizer gives the
/// same name only to the same sound, so a file of that name that is open already is
/// selected. The species comes from the file's metadata (`crate::synth_file`).
pub(super) async fn open_sound(
    state: AppState,
    site: SourceSite,
    name: String,
    wav: &[u8],
) -> Result<(), String> {
    let open = state
        .library
        .files()
        .with_untracked(|files| files.iter().position(|f| f.name == name));
    if open.is_some() {
        state.library.current_index().set(open);
        return Ok(());
    }
    let guano = oversample_core::audio::guano::parse_guano(wav);
    let site_metadata =
        synth_file::site_metadata(guano.as_ref()).unwrap_or_else(|| synth_file::rows(site, None));
    let load_id = state.loading_start(&name);
    let result = load_named_bytes_id(
        name,
        wav,
        Some(site_metadata),
        None,
        None,
        state,
        load_id,
        false,
    )
    .await;
    state.loading_done(load_id);
    let index = state.file_idx_for_id(result?);
    if index.is_some() {
        state.library.current_index().set(index);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(gen: &str, sp: &str, en: &str) -> SpeciesHit {
        serde_json::from_value(serde_json::json!({
            "key": "t:1", "gen": gen, "sp": sp, "grp": "bats", "en": en, "n": 0,
        }))
        .unwrap()
    }

    fn song(percent: u8) -> Song {
        Song { row: 412, percent }
    }

    #[test]
    fn ids_name_the_sound() {
        let pip = bat_voice::species_named("Pipistrellus pipistrellus").unwrap();
        for (sound, id) in [
            (
                DefaultSound::Batsune(pip),
                "synth-batsune:pipistrellus-pipistrellus:default",
            ),
            (DefaultSound::Dream(412), "synth-birdnet-dream:412:default"),
        ] {
            assert_eq!(sound.id(), id);
            assert_eq!(DefaultSound::from_id(id), Some(sound));
        }
        for id in [
            "xc:928094",
            "synth-batsune:no-such-bat:default",
            "synth-birdnet-dream:412:loud",
            "synth-birdnet-dream:x:default",
        ] {
            assert_eq!(DefaultSound::from_id(id), None, "{id}");
        }
    }

    #[test]
    fn lines_follow_the_species_and_the_sample_rate() {
        let sites = |h: &SpeciesHit, min: Option<u32>| -> Vec<SourceSite> {
            lines(h, min, None).iter().map(|l| l.sound.site()).collect()
        };
        let pip = hit("Pipistrellus", "pipistrellus", "Common Pipistrelle");
        assert_eq!(sites(&pip, None), [SourceSite::Batsune]);
        assert_eq!(sites(&pip, Some(192_000)), [SourceSite::Batsune]);
        assert!(sites(&hit("Turdus", "merula", "Blackbird"), None).is_empty());
        assert!(sites(&hit("Pipistrellus", "", ""), None).is_empty());

        let line = &lines(&pip, None, None)[0];
        assert_eq!(row_name(&line.item), "Batsune, Common Pipistrelle");
        assert!(line.item.is_synth());
        assert_eq!(line.item.preview_smp(), Some(500_000));
    }

    #[test]
    fn weak_dreams_say_so() {
        let merle = hit("Turdus", "merula", "Eurasian Blackbird");
        let strong = SynthLine::dream(song(97), &merle);
        assert_eq!(strong.note, "97% confidence");
        assert!(!strong.weak);
        assert_eq!(
            strong.tip.as_deref(),
            Some("BirdNET+ V3.0\u{2019}s confidence that it hears this species: 97%")
        );
        assert_eq!(row_name(&strong.item), "BirdNET dream, Eurasian Blackbird");
        assert!(!SynthLine::dream(song(50), &merle).weak);
        let weak = SynthLine::dream(song(38), &merle);
        assert!(weak.weak);
        assert_eq!(weak.note, "low confidence (38%)");
    }
}
