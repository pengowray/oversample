//! What `e2e/scenes.spec.ts` needs from inside the app, through
//! `window.__oversample_scenes` (`crate::test_hook`).
//!
//! - `state`: every setting, as JSON (its value as text), the settings whose
//!   value the app works out now, and the open file's annotation set as it is
//!   saved.
//! - `samples`: sets every setting to its sample.
//! - `sample:<key>`: sets one setting to its sample.

use super::apply::touched;
use crate::setting_table::{apply_order, checks, entry, snapshot, table, Role};
use crate::state::store_fields::*;
use crate::state::AppState;
use leptos::prelude::*;
use serde_json::json;

/// Runs one step and returns JSON.
pub async fn run(state: AppState, step: &str) -> String {
    let mut report = checks::Report::default();
    if step == "samples" {
        for e in apply_order() {
            if touched(e.key) && e.role != Role::Companion {
                checks::set_sample(state, e, &mut report).await;
            }
        }
    } else if let Some(key) = step.strip_prefix("sample:") {
        match entry(key) {
            Some(e) => checks::set_sample(state, e, &mut report).await,
            None => report.failures.push(format!("no setting {key}")),
        }
    }
    let settings: serde_json::Map<String, serde_json::Value> =
        untrack(|| snapshot(state, |e| touched(e.key)))
            .iter()
            .map(|(k, v)| (k.to_string(), json!(format!("{v:?}"))))
            .collect();
    let file = state.current_file_id().and_then(|id| {
        state
            .annotations
            .store()
            .with_untracked(|store| yaml_serde::to_string(store.get(id)?).ok())
    });
    let governed: Vec<&str> = table()
        .iter()
        .filter(|e| untrack(|| e.is_governed_now(state)))
        .map(|e| e.key)
        .collect();
    json!({
        "settings": settings,
        "governed": governed,
        "file": file,
        "failures": report.failures,
    })
    .to_string()
}
