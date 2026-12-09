//! Check 6: `FileSettings::apply_to_state` writes every field, also a value
//! the app already holds.
//!
//! A store field written with an equal value still notifies its
//! subscribers, and Effects depend on that at a file switch: Effect D in
//! `components/mode_button.rs` runs again when PASS or Follow is written and
//! copies the HFR band into the band-pass edges. The table's own `apply`
//! leaves equal values out, and a final-state comparison cannot tell the two
//! apart, so this check counts the runs of one Effect per signal while the
//! open file's own settings (equal to what the app holds) are applied, with
//! HFR off and with HFR on.

use super::{set_hfr, settle, Report};
use crate::state::store_fields::*;
use crate::state::{AppState, FileSettings};
use leptos::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// A signal that `apply_to_state` writes: its name and how to track it.
struct Signal {
    name: &'static str,
    track: fn(AppState),
}

macro_rules! sig {
    ($name:literal, $group:ident . $field:ident) => {
        Signal {
            name: $name,
            track: |s: AppState| s.$group.$field().track(),
        }
    };
}

fn signals() -> Vec<Signal> {
    vec![
        sig!("gain.mode", gain.mode),
        sig!("gain.auto", gain.auto),
        sig!("gain.db", gain.db),
        sig!("gain.db_stash", gain.db_stash),
        sig!("notch.enabled", notch.enabled),
        sig!("notch.bands", notch.bands),
        sig!("notch.profile_name", notch.profile_name),
        sig!("noise_reduce.enabled", noise_reduce.enabled),
        sig!("noise_reduce.strength", noise_reduce.strength),
        sig!("noise_reduce.floor", noise_reduce.floor),
        sig!("filter.enabled", filter.enabled),
        sig!("filter.band_mode", filter.band_mode),
        sig!("filter.freq_low", filter.freq_low),
        sig!("filter.freq_high", filter.freq_high),
        sig!("filter.db_below", filter.db_below),
        sig!("filter.db_selected", filter.db_selected),
        sig!("filter.db_harmonics", filter.db_harmonics),
        sig!("filter.db_above", filter.db_above),
        sig!("filter.quality", filter.quality),
        sig!("filter.bandpass_range", filter.bandpass_range),
        sig!("filter.bandpass_mode", filter.bandpass_mode),
        sig!("viewmode.focus_stack", viewmode.focus_stack),
    ]
}

/// One Effect per signal of [`signals`], each counting the times it runs.
struct Probe {
    owner: Owner,
    counts: Rc<RefCell<Vec<u32>>>,
}

impl Probe {
    async fn new(state: AppState) -> Self {
        let owner = Owner::new();
        let sigs = signals();
        let counts = Rc::new(RefCell::new(vec![0_u32; sigs.len()]));
        owner.with(|| {
            for (i, sig) in sigs.into_iter().enumerate() {
                let counts = counts.clone();
                Effect::new(move |_| {
                    (sig.track)(state);
                    counts.borrow_mut()[i] += 1;
                });
            }
        });
        // The first run of each Effect.
        settle().await;
        counts.borrow_mut().iter_mut().for_each(|c| *c = 0);
        Probe { owner, counts }
    }

    /// The names of the signals whose subscribers were notified since the
    /// probe was made.
    fn notified(self) -> Vec<&'static str> {
        let counts = self.counts.borrow().clone();
        self.owner.cleanup();
        signals()
            .iter()
            .zip(counts)
            .filter(|(_, c)| *c > 0)
            .map(|(s, _)| s.name)
            .collect()
    }
}

pub(super) async fn check(state: AppState) -> Report {
    let mut r = Report::default();
    if state.library.current_index().get_untracked().is_none() {
        r.failures.push("no file is open".to_string());
        return r;
    }
    let start_hfr = state
        .viewmode
        .focus_stack()
        .with_untracked(|f| f.hfr_enabled());
    for hfr in [false, true] {
        let label = if hfr { "HFR on" } else { "HFR off" };
        set_hfr(state, hfr).await;
        let own = FileSettings::from_state(&state);
        let probe = Probe::new(state).await;
        own.apply_to_state(&state);
        settle().await;
        let notified = probe.notified();
        // With HFR on, the file's own PASS goes to the focus stack and PASS
        // itself is left as HFR set it.
        let (written, left): (Vec<&str>, Vec<&str>) =
            signals()
                .iter()
                .map(|s| s.name)
                .partition(|name| match *name {
                    "filter.bandpass_mode" => !hfr,
                    "viewmode.focus_stack" => hfr,
                    _ => true,
                });
        for name in &written {
            if !notified.contains(name) {
                r.failures.push(format!(
                    "{label}: applying the open file's own settings did not notify {name}"
                ));
            }
        }
        for name in &left {
            if notified.contains(name) {
                r.failures.push(format!(
                    "{label}: applying the open file's own settings notified {name}"
                ));
            }
        }
        r.notes.push(format!(
            "{label}: notified {} of the {} signals written: {}",
            written.iter().filter(|n| notified.contains(n)).count(),
            written.len(),
            notified.join(", ")
        ));
    }
    set_hfr(state, start_hfr).await;
    r
}
