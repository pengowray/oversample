use crate::state::{ActiveFocus, BandpassMode, PlaybackMode};

/// Identifies the source of a frequency focus override.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FocusSource {
    /// The user's own preference (drag handles, axis drag, input fields).
    /// This is the base layer -- always present, never popped.
    User,
    /// Bat book selection override.
    BatBook,
    /// Annotation selection override.
    Annotation,
}

impl FocusSource {
    pub fn label(self) -> &'static str {
        match self {
            Self::User => "User",
            Self::BatBook => "Bat Book",
            Self::Annotation => "Annotation",
        }
    }
}

/// A snapshot of the frequency focus range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FocusRange {
    pub lo: f64,
    pub hi: f64,
    /// The frequency the band was set around: the peak chosen in the Power
    /// spectrum tab (`crate::listen`). Always inside `lo..=hi`. None for a
    /// band chosen any other way.
    pub mark: Option<f64>,
}

impl FocusRange {
    pub fn new(lo: f64, hi: f64) -> Self {
        Self { lo, hi, mark: None }
    }

    pub fn inactive() -> Self {
        Self::new(0.0, 0.0)
    }

    /// This range with `mark` as its marked frequency, or with none when
    /// `mark` is outside it.
    pub fn with_mark(self, mark: Option<f64>) -> Self {
        Self {
            mark: mark.filter(|m| self.is_active() && (self.lo..=self.hi).contains(m)),
            ..self
        }
    }

    /// This range with its edges moved to `lo` and `hi`. The mark stays while
    /// it is inside.
    pub fn with_edges(self, lo: f64, hi: f64) -> Self {
        Self::new(lo, hi).with_mark(self.mark)
    }

    pub fn is_active(&self) -> bool {
        self.hi > self.lo
    }

    /// This range limited to 0..`nyquist`, the frequencies a file can hold.
    /// The result is empty when the range starts at or above `nyquist`. The
    /// mark stays when it is still inside.
    pub fn clip_to(self, nyquist: f64) -> Self {
        // `f64::max` and `f64::min` return the other value for NaN.
        self.with_edges(self.lo.max(0.0), self.hi.min(nyquist))
    }

    /// The band HFR starts with when it has none, for a file whose highest
    /// frequency is `nyquist`. The first of these that is usable once clipped
    /// to 0..`nyquist`:
    /// 1. the file species' call range,
    /// 2. the lowest bat frequency up to `nyquist`,
    /// 3. the whole file, 0 to `nyquist`.
    ///
    /// A range that fits inside the file is usable at any width: some whale
    /// call ranges in the bat book are under 200 Hz wide. A range that had
    /// to be cut to fit must still be at least `MIN_CUT_BAND_HZ` wide.
    /// Without that limit, Eptesicus serotinus (22-55 kHz) in a 44.1 kHz file
    /// gets a 22.00-22.05 kHz band, and HET then plays only 0-25 Hz.
    ///
    /// The result always has `hi > lo`. It is `None` only when `nyquist` is
    /// not above 0. The caller must not write an empty band: the effect that
    /// sets this default runs again whenever the band is empty, so an empty
    /// default makes it run forever and the page stops responding.
    pub fn hfr_default(
        species: Option<(f64, f64)>,
        lowest_bat_hz: f64,
        nyquist: f64,
    ) -> Option<Self> {
        if !(nyquist > 0.0) {
            return None;
        }
        let usable = |lo: f64, hi: f64| {
            let r = Self::new(lo, hi).clip_to(nyquist);
            // `f64::min` returns MIN_CUT_BAND_HZ when the width is NaN.
            let min_width = MIN_CUT_BAND_HZ.min(hi - lo);
            (r.is_active() && r.hi - r.lo >= min_width).then_some(r)
        };
        species
            .and_then(|(lo, hi)| usable(lo, hi))
            // The lowest bat frequency has no upper limit, so this range is
            // always cut at `nyquist` and needs the full minimum width.
            .or_else(|| usable(lowest_bat_hz, f64::INFINITY))
            .or(Some(Self::new(0.0, nyquist)))
    }
}

/// Narrowest band that `FocusRange::hfr_default` picks from a range it had to
/// cut at the file's Nyquist frequency. HET's automatic low-pass cutoff is
/// half the band, so a 2 kHz band plays 0 to 1 kHz.
pub const MIN_CUT_BAND_HZ: f64 = 2_000.0;

/// A single layer in the focus stack.
#[derive(Clone, Debug)]
pub struct FocusLayer {
    pub source: FocusSource,
    pub range: FocusRange,
    /// True when the user has manually modified this override's range.
    /// When adopted, the override becomes the user's preference and
    /// no restore happens on pop.
    pub adopted: bool,
}

/// Who chose the playback mode and the PASS that HFR has.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct HfrChoices {
    /// The user's own, for the next time HFR is turned on. None: none chosen
    /// yet.
    pub own_mode: Option<PlaybackMode>,
    pub own_pass: Option<BandpassMode>,
    /// The mode in force, when the app chose it. Another mode in force was
    /// chosen since, by the user, a scene or a Play button. Kept while HFR is
    /// off, so that a band around a peak comes back in a mode for that band.
    pub app_mode: Option<AppMode>,
    /// The PASS in force, when the user's own is Off and the app chooses it by
    /// the band: Auto around a peak, else Off. Another PASS in force was chosen
    /// since. None while HFR is off.
    pub app_pass: Option<BandpassMode>,
}

/// A playback mode that the app chose.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AppMode {
    /// HFR started in it, because the user had none of their own.
    Start(PlaybackMode),
    /// Chosen for the band, since a peak was chosen, and chosen again when the
    /// band changes (`crate::listen`).
    ForBand(PlaybackMode),
}

impl AppMode {
    pub fn mode(self) -> PlaybackMode {
        match self {
            Self::Start(mode) | Self::ForBand(mode) => mode,
        }
    }
}

/// What was in force before the band was set around a peak, so that pressing
/// the peak's button again can put it back (`crate::listen`).
#[derive(Clone, Debug)]
pub struct BeforePeak {
    pub user_range: FocusRange,
    pub overrides: Vec<FocusLayer>,
    pub hfr_on: bool,
    /// The playback mode, and who had chosen it. Used only when HFR was on.
    pub mode: PlaybackMode,
    pub choices: HfrChoices,
    pub active_focus: Option<ActiveFocus>,
}

impl BeforePeak {
    /// The same with every frequency changed by `convert`.
    pub fn map_ranges(mut self, convert: impl Fn(FocusRange) -> FocusRange) -> Self {
        self.user_range = convert(self.user_range);
        for layer in &mut self.overrides {
            layer.range = convert(layer.range);
        }
        self
    }
}

/// Debug snapshot of a single layer, returned by `debug_layers()`.
pub struct DebugLayer {
    pub source: FocusSource,
    pub range: FocusRange,
    pub adopted: bool,
    /// True if this layer is currently determining the effective range.
    pub is_effective: bool,
}

/// Layered frequency focus state. Stored in a single `RwSignal<FocusStack>`.
///
/// The stack has a permanent "user" base layer and zero or more override layers
/// (BatBook, Annotation) on top. The effective range is the topmost layer when
/// HFR is enabled, or inactive (0/0) when HFR is off.
///
/// When the user manually modifies the BandFF range while an override is active,
/// the override is marked "adopted" — it won't restore the previous range
/// when popped.
#[derive(Clone, Debug)]
pub struct FocusStack {
    /// The user's base preference (always exists).
    user_range: FocusRange,
    /// Override layers. Later entries have higher priority.
    /// Invariant: no duplicate FocusSources.
    overrides: Vec<FocusLayer>,
    /// Whether HFR is enabled (orthogonal to the layer stack).
    hfr_enabled: bool,
    /// The user's own mode and PASS for HFR, and those the app chose.
    choices: HfrChoices,
    /// Set only while the band is one set around a peak.
    before_peak: Option<BeforePeak>,
}

impl Default for FocusStack {
    fn default() -> Self {
        Self::new()
    }
}

impl FocusStack {
    pub fn new() -> Self {
        Self {
            user_range: FocusRange::inactive(),
            overrides: Vec::new(),
            hfr_enabled: false,
            choices: HfrChoices::default(),
            before_peak: None,
        }
    }

    // ── Queries ──────────────────────────────────────────────────────────

    /// The effective BandFF range: highest-priority override, or user_range.
    /// Returns inactive (0/0) when HFR is off.
    pub fn effective_range(&self) -> FocusRange {
        if !self.hfr_enabled {
            return FocusRange::inactive();
        }
        self.effective_range_ignoring_hfr()
    }

    /// The range that *would* be effective if HFR were on.
    /// Useful for knowing what will be restored when HFR is re-enabled.
    pub fn effective_range_ignoring_hfr(&self) -> FocusRange {
        self.overrides
            .last()
            .map(|l| l.range)
            .unwrap_or(self.user_range)
    }

    /// The user's own range (what would be active if all overrides were removed).
    pub fn user_range(&self) -> FocusRange {
        self.user_range
    }

    pub fn hfr_enabled(&self) -> bool {
        self.hfr_enabled
    }

    /// Is a particular source currently active as an override?
    pub fn has_override(&self, source: FocusSource) -> bool {
        self.overrides.iter().any(|l| l.source == source)
    }

    /// Is the topmost override (if any) adopted by the user?
    pub fn is_top_adopted(&self) -> bool {
        self.overrides.last().is_some_and(|l| l.adopted)
    }

    /// Is a specific override adopted?
    pub fn is_adopted(&self, source: FocusSource) -> bool {
        self.overrides
            .iter()
            .find(|l| l.source == source)
            .is_some_and(|l| l.adopted)
    }

    /// Get the topmost active source.
    pub fn active_source(&self) -> FocusSource {
        self.overrides
            .last()
            .map(|l| l.source)
            .unwrap_or(FocusSource::User)
    }

    /// For debug display: return all layers from bottom to top.
    pub fn debug_layers(&self) -> Vec<DebugLayer> {
        let effective_source = self.active_source();
        let mut out = vec![DebugLayer {
            source: FocusSource::User,
            range: self.user_range,
            adopted: false,
            is_effective: self.overrides.is_empty(),
        }];
        for layer in &self.overrides {
            out.push(DebugLayer {
                source: layer.source,
                range: layer.range,
                adopted: layer.adopted,
                is_effective: layer.source == effective_source,
            });
        }
        out
    }

    /// The user's own mode for HFR.
    pub fn saved_playback_mode(&self) -> Option<PlaybackMode> {
        self.choices.own_mode
    }

    /// The user's own PASS for HFR.
    pub fn saved_bandpass_mode(&self) -> Option<BandpassMode> {
        self.choices.own_pass
    }

    pub fn choices(&self) -> HfrChoices {
        self.choices
    }

    /// The app's choice, when HFR is on in a mode that the app chose. `mode` is
    /// the one in force.
    pub fn app_mode(&self, mode: PlaybackMode) -> Option<AppMode> {
        (self.choices.app_mode).filter(|a| self.hfr_enabled && a.mode() == mode)
    }

    // ── Mutations ────────────────────────────────────────────────────────

    /// User sets BandFF directly (axis drag, preset, input field).
    /// If an override is active, marks it as "adopted" (user took ownership).
    pub fn set_user_range(&mut self, range: FocusRange) {
        self.before_peak = None;
        self.write_user_range(range);
    }

    /// The user moves the edges of the band in force. A marked peak stays
    /// marked while it is inside.
    pub fn move_edges(&mut self, lo: f64, hi: f64) {
        let range = self.effective_range_ignoring_hfr().with_edges(lo, hi);
        if range.mark.is_none() {
            self.before_peak = None;
        }
        self.write_user_range(range);
    }

    /// The band is set around a peak. `before` is what to put back.
    pub fn set_peak_range(&mut self, range: FocusRange, before: BeforePeak) {
        self.write_user_range(range);
        self.before_peak = Some(before);
    }

    pub fn before_peak(&self) -> Option<&BeforePeak> {
        self.before_peak.as_ref()
    }

    pub fn set_before_peak(&mut self, before: Option<BeforePeak>) {
        self.before_peak = before;
    }

    /// The user's band and the bands over it once the peak is left. A species'
    /// or annotation's band that is still there gets back the range it had.
    /// None when nothing is known from before the peak.
    pub fn selections_without_peak(&self) -> Option<(FocusRange, Vec<FocusLayer>)> {
        let before = self.before_peak.as_ref()?;
        let layers = self.overrides.iter().map(|now| {
            let old = before.overrides.iter().find(|l| l.source == now.source);
            old.unwrap_or(now).clone()
        });
        Some((before.user_range, layers.collect()))
    }

    /// The band that HFR has once the peak is left. None when HFR goes off:
    /// it was off before the peak, or was on only for a species or an
    /// annotation that is no longer chosen.
    pub fn band_without_peak(&self) -> Option<FocusRange> {
        if !self.before_peak.as_ref()?.hfr_on {
            return None;
        }
        let (user_range, layers) = self.selections_without_peak()?;
        Some(layers.last().map_or(user_range, |l| l.range)).filter(FocusRange::is_active)
    }

    /// The mode from before the peak, and the app's choice of it. None when it
    /// is out of date: the user's own mode has changed since, in this file or
    /// in another.
    pub fn mode_without_peak(&self) -> Option<(PlaybackMode, Option<AppMode>)> {
        let before = self.before_peak.as_ref()?;
        (before.choices.own_mode == self.choices.own_mode)
            .then_some((before.mode, before.choices.app_mode))
    }

    fn write_user_range(&mut self, range: FocusRange) {
        self.user_range = range;
        if let Some(top) = self.overrides.last_mut() {
            top.range = range; // keep override in sync with what user sees
            top.adopted = true;
        }
    }

    /// Push an override layer (bat book, annotation).
    /// If this source already exists, updates its range and resets adopted.
    pub fn push_override(&mut self, source: FocusSource, range: FocusRange) {
        if let Some(existing) = self.overrides.iter_mut().find(|l| l.source == source) {
            existing.range = range;
            existing.adopted = false;
        } else {
            self.overrides.push(FocusLayer {
                source,
                range,
                adopted: false,
            });
        }
    }

    /// Pop an override layer.
    /// Returns `Some(range_to_restore_to)` if the override was NOT adopted.
    /// Returns `None` if adopted (user already owns the range, no restore needed).
    pub fn pop_override(&mut self, source: FocusSource) -> Option<FocusRange> {
        let idx = self.overrides.iter().position(|l| l.source == source)?;
        let layer = self.overrides.remove(idx);
        if layer.adopted {
            // User modified the override — it's already their preference.
            None
        } else {
            // Restore to whatever the next layer down says.
            Some(self.effective_range_ignoring_hfr())
        }
    }

    /// Snapshot the per-file focus SELECTIONS (user range + override layers),
    /// excluding the global HFR mode (enabled + saved playback/bandpass). Used to
    /// save/restore the focus per file on switch. [cross-file state-scoping]
    pub fn focus_selections(&self) -> (FocusRange, Vec<FocusLayer>) {
        (self.user_range, self.overrides.clone())
    }

    /// Replace the focus SELECTIONS from a snapshot, leaving the HFR mode fields
    /// untouched (those are global / carry across files).
    pub fn set_focus_selections(&mut self, user_range: FocusRange, overrides: Vec<FocusLayer>) {
        self.user_range = user_range;
        self.overrides = overrides;
        self.before_peak = None;
    }

    /// Change every frequency in the stack with `convert`.
    pub fn map_ranges(&mut self, convert: impl Fn(FocusRange) -> FocusRange) {
        self.user_range = convert(self.user_range);
        for layer in &mut self.overrides {
            layer.range = convert(layer.range);
        }
        self.before_peak = self.before_peak.take().map(|b| b.map_ranges(convert));
    }

    /// Set HFR enabled/disabled.
    pub fn set_hfr_enabled(&mut self, enabled: bool) {
        self.hfr_enabled = enabled;
        if !enabled {
            self.choices.app_pass = None;
        }
    }

    /// The user's own mode for HFR.
    pub fn set_saved_playback_mode(&mut self, mode: Option<PlaybackMode>) {
        self.choices.own_mode = mode;
        self.choices.app_mode = None;
    }

    /// The user's own PASS for HFR. Opening a file writes the file's here, so
    /// this says nothing about the PASS in force.
    pub fn set_saved_bandpass_mode(&mut self, mode: Option<BandpassMode>) {
        self.choices.own_pass = mode;
    }

    /// The app chose the mode in force, or with None it did not. Leaves the
    /// user's own mode as it is.
    pub fn set_app_mode(&mut self, mode: Option<AppMode>) {
        self.choices.app_mode = mode;
    }

    /// The same for PASS.
    pub fn set_app_pass(&mut self, pass: Option<BandpassMode>) {
        self.choices.app_pass = pass;
    }

    /// From here the mode goes with the band, because a peak was chosen while
    /// `mode` and `pass` were in force. A mode that the user chose stays while
    /// HFR is on. With the app's, a PASS that is Off goes with the band too: at
    /// 1:1 the band is heard only through PASS.
    pub fn choose_for_band(&mut self, mode: PlaybackMode, pass: BandpassMode) {
        if self.hfr_enabled && self.app_mode(mode).is_none() {
            return;
        }
        self.choices.app_mode = Some(AppMode::ForBand(mode));
        if self.hfr_enabled && pass == BandpassMode::Off {
            self.choices.app_pass = Some(pass);
        }
    }

    /// HFR is turned on in `mode` and `pass`. `before` is the mode from before.
    pub fn turn_hfr_on(&mut self, before: PlaybackMode, mode: PlaybackMode, pass: BandpassMode) {
        self.hfr_enabled = true;
        let has_own = self.choices.own_mode.is_some();
        self.choices.app_mode = match self.choices.app_mode {
            Some(AppMode::ForBand(_)) => Some(AppMode::ForBand(mode)),
            _ if !has_own && before == PlaybackMode::Normal => Some(AppMode::Start(mode)),
            _ => None,
        };
        let by_band = pass == BandpassMode::Off && self.choices.app_mode.is_some();
        self.choices.app_pass = by_band.then_some(pass);
    }

    /// HFR is turned off while `mode` and `pass` are in force. They are kept
    /// for the next time, unless the app chose them.
    pub fn turn_hfr_off(&mut self, mode: PlaybackMode, pass: BandpassMode) {
        if self.app_mode(mode).is_none() {
            self.set_saved_playback_mode(Some(mode));
        }
        let own = if self.choices.app_pass == Some(pass) {
            BandpassMode::Off
        } else {
            pass
        };
        self.set_saved_bandpass_mode(Some(own));
        self.set_hfr_enabled(false);
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppMode::*, BeforePeak, FocusLayer, FocusRange, FocusSource, FocusStack, HfrChoices,
    };
    use crate::state::BandpassMode;
    use crate::state::PlaybackMode::{self, *};

    fn marked(lo: f64, hi: f64, mark: f64) -> FocusRange {
        FocusRange::new(lo, hi).with_mark(Some(mark))
    }

    #[test]
    fn a_mark_is_always_inside_its_band() {
        let r = marked(44_500.0, 45_500.0, 45_000.0);
        assert_eq!(r.mark, Some(45_000.0));
        assert_eq!(marked(44_500.0, 45_500.0, 46_000.0).mark, None);
        assert_eq!(marked(0.0, 0.0, 0.0).mark, None, "no band, no mark");
        assert_eq!(r.with_mark(Some(f64::NAN)).mark, None);
    }

    #[test]
    fn a_mark_stays_through_clip_to_while_it_fits() {
        let r = marked(44_000.0, 49_000.0, 45_000.0);
        assert_eq!(r.clip_to(48_000.0), marked(44_000.0, 48_000.0, 45_000.0));
        assert_eq!(r.clip_to(44_800.0).mark, None);
        assert!(!r.clip_to(20_000.0).is_active());
        assert_eq!(r.clip_to(20_000.0).mark, None);
    }

    /// HFR was on in PS.
    fn before(user_range: FocusRange, overrides: Vec<FocusLayer>) -> BeforePeak {
        BeforePeak {
            user_range,
            overrides,
            hfr_on: true,
            mode: PitchShift,
            choices: HfrChoices::default(),
            active_focus: None,
        }
    }

    fn at_peak(lo: f64, hi: f64, mark: f64) -> FocusStack {
        let mut s = FocusStack::new();
        let own = FocusRange::new(20_000.0, 80_000.0);
        s.set_peak_range(marked(lo, hi, mark), before(own, Vec::new()));
        s
    }

    #[test]
    fn a_mark_stays_while_an_edge_is_dragged_and_it_is_inside() {
        let mut s = at_peak(44_500.0, 45_500.0, 45_000.0);
        s.move_edges(43_000.0, 45_500.0);
        assert_eq!(s.user_range(), marked(43_000.0, 45_500.0, 45_000.0));
        assert!(s.before_peak().is_some());
        // Dragged past the mark: a band like any other.
        s.move_edges(45_100.0, 45_500.0);
        assert_eq!(s.user_range(), FocusRange::new(45_100.0, 45_500.0));
        assert!(s.before_peak().is_none());
    }

    #[test]
    fn another_band_has_no_mark() {
        let mut s = at_peak(44_500.0, 45_500.0, 45_000.0);
        s.set_user_range(FocusRange::new(20_000.0, 80_000.0));
        assert_eq!(s.effective_range_ignoring_hfr().mark, None);
        assert!(s.before_peak().is_none());
    }

    #[test]
    fn a_band_on_top_covers_the_marked_one_until_it_goes() {
        let mut s = at_peak(44_500.0, 45_500.0, 45_000.0);
        s.push_override(FocusSource::Annotation, FocusRange::new(30_000.0, 60_000.0));
        assert_eq!(s.effective_range_ignoring_hfr().mark, None);
        s.pop_override(FocusSource::Annotation);
        assert_eq!(s.effective_range_ignoring_hfr().mark, Some(45_000.0));
        assert!(s.before_peak().is_some());
    }

    fn users_own(s: &FocusStack) -> (Option<PlaybackMode>, Option<BandpassMode>) {
        (s.saved_playback_mode(), s.saved_bandpass_mode())
    }

    #[test]
    fn the_mode_and_pass_of_a_peak_are_not_kept_for_next_time() {
        let mut s = at_peak(7_000.0, 8_000.0, 7_500.0);
        s.set_saved_playback_mode(Some(TimeExpansion));
        s.set_saved_bandpass_mode(Some(BandpassMode::Off));
        s.choose_for_band(Normal, BandpassMode::Off);
        s.turn_hfr_on(Normal, TimeExpansion, BandpassMode::Off);
        assert_eq!(s.app_mode(TimeExpansion), Some(ForBand(TimeExpansion)));
        assert_eq!(s.choices().app_pass, Some(BandpassMode::Off));

        // `listen::sync_with_band` chooses these for the band.
        s.set_app_mode(Some(ForBand(Normal)));
        s.set_app_pass(Some(BandpassMode::Auto));
        // Another file has another PASS of its own.
        s.set_saved_bandpass_mode(Some(BandpassMode::On));
        s.turn_hfr_off(Normal, BandpassMode::Auto);
        assert_eq!(
            users_own(&s),
            (Some(TimeExpansion), Some(BandpassMode::Off))
        );
        assert_eq!(s.app_mode(Normal), None, "HFR is off");
        assert_eq!(s.choices().app_pass, None);
        // HFR comes on again with the same band: the mode goes with it again.
        s.turn_hfr_on(Normal, TimeExpansion, BandpassMode::Off);
        assert_eq!(s.app_mode(TimeExpansion), Some(ForBand(TimeExpansion)));

        // Modes that the app did not choose are kept.
        s.turn_hfr_off(Heterodyne, BandpassMode::Auto);
        assert_eq!(users_own(&s), (Some(Heterodyne), Some(BandpassMode::Auto)));
        s.turn_hfr_on(Normal, Heterodyne, BandpassMode::Auto);
        assert_eq!(s.app_mode(Heterodyne), None);
    }

    #[test]
    fn a_mode_the_user_chooses_replaces_the_one_of_a_peak() {
        let mut s = at_peak(7_000.0, 8_000.0, 7_500.0);
        s.set_hfr_enabled(true);
        s.set_app_mode(Some(ForBand(Normal)));
        assert!(s.app_mode(Normal).is_some());
        // By a way that does not tell the stack: only the mode differs.
        assert!(s.app_mode(PitchShift).is_none());
        // By the mode buttons, also the same mode.
        s.set_saved_playback_mode(Some(Normal));
        assert!(s.app_mode(Normal).is_none());
    }

    #[test]
    fn the_mode_hfr_starts_in_is_not_kept_as_the_users_but_any_other_is() {
        let on = |s: &mut FocusStack| s.turn_hfr_on(Normal, PitchShift, BandpassMode::Auto);
        let mut s = FocusStack::new();
        on(&mut s);
        assert_eq!(s.app_mode(PitchShift), Some(Start(PitchShift)));
        s.turn_hfr_off(PitchShift, BandpassMode::Auto);
        assert_eq!(s.saved_playback_mode(), None);

        // 1:1 from its Play button, which turns HFR off while it plays.
        on(&mut s);
        s.turn_hfr_off(Normal, BandpassMode::Auto);
        assert_eq!(s.saved_playback_mode(), Some(Normal));

        // A scene that is in the mode HFR starts in.
        let mut s = FocusStack::new();
        on(&mut s);
        s.set_app_mode(None);
        s.turn_hfr_off(PitchShift, BandpassMode::Auto);
        assert_eq!(s.saved_playback_mode(), Some(PitchShift));
    }

    #[test]
    fn at_a_peak_the_app_takes_over_only_what_it_chose_itself() {
        let choices = |s: &FocusStack| (s.choices().app_mode, s.choices().app_pass);
        // HFR on in its start mode, then the user turns PASS off.
        let mut s = FocusStack::new();
        s.turn_hfr_on(Normal, PitchShift, BandpassMode::Auto);
        assert_eq!(choices(&s), (Some(Start(PitchShift)), None));
        s.choose_for_band(PitchShift, BandpassMode::Off);
        assert_eq!(
            choices(&s),
            (Some(ForBand(PitchShift)), Some(BandpassMode::Off))
        );
        s.turn_hfr_off(PitchShift, BandpassMode::Off);
        assert_eq!(users_own(&s), (None, Some(BandpassMode::Off)));

        // HFR on in a mode of the user's.
        let mut s = FocusStack::new();
        s.set_saved_playback_mode(Some(TimeExpansion));
        s.turn_hfr_on(Normal, TimeExpansion, BandpassMode::Off);
        s.choose_for_band(TimeExpansion, BandpassMode::Off);
        assert_eq!(choices(&s), (None, None));
    }

    #[test]
    fn the_mode_from_before_a_peak_is_out_of_date_once_the_user_chooses_another() {
        let mut s = FocusStack::new();
        s.turn_hfr_on(Normal, PitchShift, BandpassMode::Auto);
        let start = Some(Start(PitchShift));
        let before = BeforePeak {
            choices: s.choices(),
            ..before(FocusRange::new(20_000.0, 80_000.0), Vec::new())
        };
        s.set_peak_range(marked(5_500.0, 6_500.0, 6_000.0), before.clone());
        s.set_app_mode(Some(ForBand(Normal)));
        assert_eq!(s.mode_without_peak(), Some((PitchShift, start)));

        // In another file the user chooses HET, and then a low peak with HFR
        // off. Back in this file, 1:1 is the app's choice again.
        s.set_focus_selections(FocusRange::inactive(), Vec::new());
        s.set_saved_playback_mode(Some(Heterodyne));
        s.turn_hfr_off(Heterodyne, BandpassMode::Auto);
        s.choose_for_band(Normal, BandpassMode::Off);
        s.turn_hfr_on(Normal, Heterodyne, BandpassMode::Auto);
        s.set_app_mode(Some(ForBand(Normal)));
        s.set_before_peak(Some(before));
        assert!(s.app_mode(Normal).is_some());
        assert_eq!(s.mode_without_peak(), None);
        assert_eq!(s.saved_playback_mode(), Some(Heterodyne));
    }

    #[test]
    fn the_band_from_before_a_peak_is_converted_too() {
        let mut s = at_peak(44_500.0, 45_500.0, 45_000.0);
        s.map_ranges(|r| FocusRange::new(r.lo / 10.0, r.hi / 10.0));
        let back = s.band_without_peak();
        assert_eq!(back, Some(FocusRange::new(2_000.0, 8_000.0)));
    }

    #[test]
    fn leaving_a_peak_gives_a_species_its_band_back_only_while_it_is_chosen() {
        let species = FocusRange::new(40_000.0, 60_000.0);
        let mut s = FocusStack::new();
        s.set_hfr_enabled(true);
        s.push_override(FocusSource::BatBook, species);
        let (user_range, overrides) = s.focus_selections();
        s.set_peak_range(
            marked(44_500.0, 45_500.0, 45_000.0),
            before(user_range, overrides),
        );
        assert_eq!(s.band_without_peak(), Some(species));
        let (user_range, layers) = s.selections_without_peak().unwrap();
        assert!(!user_range.is_active());
        assert!(layers.len() == 1 && layers[0].range == species && !layers[0].adopted);
        // HFR was on for the species only.
        s.pop_override(FocusSource::BatBook);
        assert!(s.effective_range().mark.is_some());
        assert_eq!(s.band_without_peak(), None);
    }

    /// The default band must not be empty and must fit the file, or turning
    /// HFR on hangs the page (see `FocusRange::hfr_default`).
    fn assert_fits(r: Option<FocusRange>, nyquist: f64) -> FocusRange {
        let r = r.expect("a band");
        assert!(r.is_active(), "empty band {r:?}");
        assert!(r.lo >= 0.0 && r.hi <= nyquist, "{r:?} outside 0..{nyquist}");
        r
    }

    #[test]
    fn hfr_default_uses_the_species_range_when_it_fits() {
        let r = FocusRange::hfr_default(Some((35_000.0, 80_000.0)), 16_000.0, 96_000.0);
        assert_eq!(r, Some(FocusRange::new(35_000.0, 80_000.0)));
        // Clipped to the file's highest frequency.
        let r = FocusRange::hfr_default(Some((35_000.0, 80_000.0)), 16_000.0, 48_000.0);
        assert_eq!(r, Some(FocusRange::new(35_000.0, 48_000.0)));
    }

    #[test]
    fn hfr_default_skips_a_species_range_above_the_file() {
        // Myotis fimbriatus (35-80 kHz) in a 44.1 kHz or 48 kHz file: the
        // inputs that hung the page when HET was chosen.
        for nyquist in [22_050.0, 24_000.0] {
            let r = FocusRange::hfr_default(Some((35_000.0, 80_000.0)), 16_000.0, nyquist);
            let r = assert_fits(r, nyquist);
            assert_eq!(r, FocusRange::new(16_000.0, nyquist));
        }
    }

    #[test]
    fn hfr_default_skips_a_species_range_cut_to_a_sliver() {
        // Eptesicus serotinus (22-55 kHz) in a 44.1 kHz file: the cut range,
        // 22.00-22.05 kHz, gave a 25 Hz HET cutoff, so HET played nothing
        // audible.
        let r = FocusRange::hfr_default(Some((22_000.0, 55_000.0)), 16_000.0, 22_050.0);
        assert_eq!(r, Some(FocusRange::new(16_000.0, 22_050.0)));
        // Chalinolobus morio (46.5-56 kHz) in a 96 kHz file: 1.5 kHz is left.
        let r = FocusRange::hfr_default(Some((46_500.0, 56_000.0)), 16_000.0, 48_000.0);
        assert_eq!(r, Some(FocusRange::new(16_000.0, 48_000.0)));
        // A range cut to exactly the minimum width is kept.
        let r = FocusRange::hfr_default(Some((20_050.0, 55_000.0)), 16_000.0, 22_050.0);
        assert_eq!(r, Some(FocusRange::new(20_050.0, 22_050.0)));
    }

    #[test]
    fn hfr_default_keeps_a_narrow_species_range_that_fits() {
        // Rhinolophus deckenii (84-88 kHz) in a 192 kHz file.
        let r = FocusRange::hfr_default(Some((84_000.0, 88_000.0)), 16_000.0, 96_000.0);
        assert_eq!(r, Some(FocusRange::new(84_000.0, 88_000.0)));
        // Blue whale (10-200 Hz) in a 44.1 kHz file.
        let r = FocusRange::hfr_default(Some((10.0, 200.0)), 16_000.0, 22_050.0);
        assert_eq!(r, Some(FocusRange::new(10.0, 200.0)));
    }

    #[test]
    fn hfr_default_skips_a_species_range_above_a_high_rate_file() {
        // Rhinolophus hipposideros (105-115 kHz) in a 96 kHz or 192 kHz file:
        // these hung the page too.
        for nyquist in [48_000.0, 96_000.0] {
            let r = FocusRange::hfr_default(Some((105_000.0, 115_000.0)), 16_000.0, nyquist);
            assert_eq!(r, Some(FocusRange::new(16_000.0, nyquist)));
        }
    }

    #[test]
    fn hfr_default_skips_a_lowest_bat_frequency_just_under_nyquist() {
        // A 33 kHz file: 16 kHz up to its 16.5 kHz limit is only 500 Hz wide.
        let r = FocusRange::hfr_default(None, 16_000.0, 16_500.0);
        assert_eq!(r, Some(FocusRange::new(0.0, 16_500.0)));
    }

    #[test]
    fn hfr_default_uses_the_whole_file_below_the_lowest_bat_frequency() {
        // A 16 kHz file with no species: the 16 kHz lowest bat frequency is
        // above its 8 kHz limit.
        let r = assert_fits(FocusRange::hfr_default(None, 16_000.0, 8_000.0), 8_000.0);
        assert_eq!(r, FocusRange::new(0.0, 8_000.0));
        let r = FocusRange::hfr_default(Some((35_000.0, 80_000.0)), 16_000.0, 8_000.0);
        assert_eq!(assert_fits(r, 8_000.0), FocusRange::new(0.0, 8_000.0));
    }

    #[test]
    fn hfr_default_is_never_empty() {
        let species = [
            None,
            Some((35_000.0, 80_000.0)),
            Some((-5_000.0, 10_000.0)),
            Some((20_000.0, 20_000.0)),
            Some((f64::NAN, 30_000.0)),
        ];
        for nyquist in [
            4_000.0, 8_000.0, 11_025.0, 22_050.0, 24_000.0, 48_000.0, 192_000.0,
        ] {
            for lowest in [0.0, 1_000.0, 16_000.0, 30_000.0, f64::NAN] {
                for s in species {
                    assert_fits(FocusRange::hfr_default(s, lowest, nyquist), nyquist);
                }
            }
        }
        // No usable range at all: nothing to set.
        for nyquist in [0.0, -1.0, f64::NAN] {
            assert_eq!(FocusRange::hfr_default(None, 16_000.0, nyquist), None);
        }
    }
}
