//! The synthesizers in the library: Batsune (`crate::bat_voice`) and BirdNET dream
//! (`crate::birdnet_dream`). A species that one of them can make has a line for it
//! between the species' heading and its recordings, with preview, Options
//! (`synth_options.rs`) and Load.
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
use crate::source_site::{SiteMetadata, SourceSite};
use crate::state::store_fields::*;
use crate::state::AppState;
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

    fn start(self) -> Result<Render, String> {
        match self {
            DefaultSound::Batsune(species) => bat_voice::make_default(species),
            DefaultSound::Dream(row) => birdnet_dream::make(row),
        }
    }
}

/// A synthesizer's line under a species' heading.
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
        let percent = [("percent", song.percent.to_string())];
        let percent = [(percent[0].0, percent[0].1.as_str())];
        let weak = song.percent < WEAK_PERCENT;
        let is = if weak { DREAM_WEAK_MATCH } else { DREAM_MATCH };
        SynthLine {
            note: fill(DREAM_NOTE, &[("match", &fill(is, &percent))]),
            tip: Some(fill(DREAM_MATCH_TIP, &percent)),
            weak,
            ..SynthLine::new(DefaultSound::Dream(song.row), hit)
        }
    }

    /// "Batsune".
    pub fn synth(&self) -> &str {
        crate::search_client::source_label(&self.item.source)
    }

    /// The species of a WAV file from the synthesizer's page, for its metadata (common
    /// name, scientific name). None when the text in the file does not name this line's
    /// species: in the page the user can choose another one, or mix several.
    pub fn species_of(&self, wav: &[u8]) -> Option<(&str, String)> {
        let scientific = self.item.scientific();
        let latin = match self.sound {
            // Can be another name than the server's.
            DefaultSound::Batsune(s) => s.latin.as_str(),
            DefaultSound::Dream(_) => scientific.as_str(),
        };
        wav.windows(latin.len())
            .any(|w| w == latin.as_bytes())
            .then(|| (self.item.en.as_str(), scientific.clone()))
    }

    /// "Batsune: Common Pipistrelle".
    pub fn title(&self) -> String {
        row_name(&self.item)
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

/// The lines under the heading of the species `hit`, or nothing when it has none or
/// Synths is unticked in the Source filter.
pub(super) fn synth_lines(f: Find, hit: SpeciesHit) -> impl IntoView {
    let shown = Memo::new(move |_| {
        if !f.synths_on.get() {
            return Vec::new();
        }
        let min_smp = f.min_smp.get();
        f.dream_names
            .with(|names: &Option<Arc<Names>>| lines(&hit, min_smp, names.as_deref()))
    });
    move || {
        let lines = shown.get();
        (!lines.is_empty()).then(|| {
            view! {
                <div class="find-synths" role="group" aria-label=SYNTH_LINES_LABEL>
                    {lines.into_iter().map(|line| synth_line(f, line)).collect::<Vec<_>>()}
                </div>
            }
        })
    }
}

fn synth_line(f: Find, line: SynthLine) -> impl IntoView {
    let synth = [("synth", line.synth())];
    let name = fill(SYNTH_NAME, &synth);
    let options_label = fill(OPTIONS_LABEL, &synth);
    let item = line.item.clone();
    let (weak, tip, note) = (line.weak, line.tip.clone(), line.note.clone());
    view! {
        <div class="find-synth" class:weak=weak>
            <Icon kind=Icon::Sliders />
            <span class="find-synth-name">{name}</span>
            <span class="find-synth-note" title=tip>{note}</span>
            <span class="find-rec-actions">
                // No group: the sample rate says whether it plays as a bat's call or 1:1.
                {f.preview_button(&item, None)}
                <button
                    class="xc-btn xc-btn-small find-synth-options"
                    aria-label=options_label
                    // A Load that ends would close the page with the settings in it.
                    disabled=move || f.loading.get().is_some()
                    on:click=move |_| {
                        f.stop_preview();
                        f.synth_options.set(Some(line.clone()));
                    }
                >
                    {OPTIONS}
                </button>
                {load_button(f, item)}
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

fn start(id: &str) -> Result<Render, RenderError> {
    DefaultSound::from_id(id)
        .ok_or_else(|| format!("unexpected id {id}"))
        .and_then(DefaultSound::start)
        .map_err(RenderError::Failed)
}

/// Makes the sound `id` for the preview.
pub(super) async fn render_for_preview(id: &str) -> Result<Sound, RenderError> {
    let render = start(id)?;
    let sound = render.wait();
    PREVIEW_RENDER.with(|p| *p.borrow_mut() = Some((id.to_string(), render)));
    let sound = sound.await;
    // A stopped render is out of the slot already, and a newer one may be in it.
    if !matches!(sound, Err(RenderError::Stopped)) {
        stop_preview_render();
    }
    sound
}

/// Makes the sound `id` for Load, or waits for `running`, the preview's render of it.
pub(super) async fn render_for_load(
    id: &str,
    running: Option<Render>,
) -> Result<Sound, RenderError> {
    let render = match running {
        Some(render) => render,
        None => start(id)?,
    };
    render.wait().await
}

/// The species in the name of a sound: the English name the library shows, or the
/// scientific name.
pub(super) fn species_name(item: &RecordingItem) -> String {
    item.common_name()
        .map_or_else(|| item.scientific(), str::to_string)
}

/// "Common Blackbird BirdNET dream.wav": the name of a sound whose synthesizer gave none.
/// BirdNET dream's own page gives the unchanged sound the same name.
pub(super) fn file_name(item: &RecordingItem) -> String {
    let species = species_name(item);
    let synth = crate::search_client::source_label(&item.source);
    let name =
        format!("{species} {synth}").replace(['/', '\\', ':', '*', '?', '"', '<', '>', '|'], "");
    format!("{name}.wav")
}

/// The rows the Info panel shows for a synthetic sound, of a species or of an unknown
/// one (common name, scientific name). Nothing here is a place, a date or a person:
/// the sound is not a recording.
fn metadata(site: SourceSite, species: Option<(&str, &str)>) -> SiteMetadata {
    let mut fields = vec![("Type".to_string(), SYNTHETIC.to_string())];
    if let Some((common, scientific)) = species {
        if !common.is_empty() {
            fields.push(("Species".to_string(), common.to_string()));
        }
        fields.push(("Scientific name".to_string(), scientific.to_string()));
    }
    SiteMetadata::new(site, fields)
}

/// Opens a synthesizer's WAV file as the current file. A synthesizer gives the same name
/// only to the same sound, so a file of that name that is open already is selected.
pub(super) async fn open_sound(
    state: AppState,
    site: SourceSite,
    name: String,
    wav: &[u8],
    species: Option<(&str, &str)>,
) -> Result<(), String> {
    let open = state
        .library
        .files()
        .with_untracked(|files| files.iter().position(|f| f.name == name));
    if open.is_some() {
        state.library.current_index().set(open);
        return Ok(());
    }
    let load_id = state.loading_start(&name);
    let result = load_named_bytes_id(
        name,
        wav,
        Some(metadata(site, species)),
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
        assert_eq!(line.title(), "Batsune: Common Pipistrelle");
        assert!(line.item.is_synth());
        assert_eq!(line.item.preview_smp(), Some(500_000));
    }

    #[test]
    fn a_file_of_another_species_gets_no_names() {
        let hit = hit("Cnephaeus", "serotinus", "Serotine");
        let names = Some(("Serotine", "Cnephaeus serotinus".to_string()));
        let bat = &lines(&hit, None, None)[0];
        assert_eq!(bat.species_of(b"Note:... Eptesicus serotinus, call"), names);
        assert_eq!(bat.species_of(b"Note:... Nyctalus noctula, call"), None);
        let dream = SynthLine::dream(song(97), &hit);
        assert_eq!(dream.species_of(b"for X (Cnephaeus serotinus)."), names);
        assert_eq!(dream.species_of(b"mixing songs: Serotine"), None);
    }

    #[test]
    fn weak_dreams_say_so() {
        let merle = hit("Turdus", "merula", "Eurasian Blackbird");
        let strong = SynthLine::dream(song(97), &merle);
        assert_eq!(
            strong.note,
            "Made from what BirdNET listens for \u{b7} 97% match"
        );
        assert!(!strong.weak);
        assert_eq!(strong.title(), "BirdNET dream: Eurasian Blackbird");
        assert_eq!(
            file_name(&strong.item),
            "Eurasian Blackbird BirdNET dream.wav"
        );
        assert!(!SynthLine::dream(song(50), &merle).weak);
        let weak = SynthLine::dream(song(38), &merle);
        assert!(weak.weak);
        assert_eq!(
            weak.note,
            "Made from what BirdNET listens for \u{b7} weak match (38%)"
        );
    }

    #[test]
    fn a_synth_has_no_place_date_or_person() {
        let meta = metadata(SourceSite::Batsune, Some(("", "Myotis daubentonii")));
        let keys: Vec<&str> = meta.fields.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(keys, ["Type", "Scientific name"]);
        assert_eq!(meta.credited_person(), None);
        assert_eq!(metadata(SourceSite::BirdnetDream, None).fields.len(), 1);
    }
}
