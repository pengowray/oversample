//! The File Identity section: the file's size in bytes and its hashes, each
//! compared with the saved one if there is one.

use super::super::rate_notes_view::GuanoControls;
use super::guano::guano_action;
use crate::state::AppState;
use leptos::prelude::*;
use leptos::task::spawn_local;

/// Characters of a hash shown before and after the "…" that stands for its
/// middle.
const HASH_SHOWN_EACH_END: usize = 10;
/// The same, for the two hashes of a mismatch, which each follow a name
/// ("This file", "Xeno-canto") on the same line.
const HASH_SHOWN_EACH_END_IN_PAIR: usize = 8;
/// Characters of a read error shown in a hash row. The whole error is in the
/// line's tooltip. A browser's error can run to a stack trace of many lines.
const READ_ERROR_SHOWN: usize = 80;

/// A hash on one line: its first and last characters with "…" between them.
///
/// The whole hash is in the text, so selecting the line and copying gives all
/// of it. The middle is in a span that takes no room (`.hash-mid`, font size
/// 0), and the "…" is drawn by CSS, so it is not part of the copied text. A
/// `copy` listener in index.html covers browsers that leave zero-size text
/// out of the clipboard: it puts `data-full` there.
fn hash_value(hash: &str, n: usize) -> impl IntoView {
    let full = hash.to_string();
    if !hash.is_ascii() || hash.len() <= 2 * n + 1 {
        let text = full.clone();
        return view! { <span class="hash-value" data-full=full>{text}</span> }.into_any();
    }
    let head = hash[..n].to_string();
    let mid = hash[n..hash.len() - n].to_string();
    let tail = hash[hash.len() - n..].to_string();
    view! {
        <span class="hash-value" data-full=full.clone() title=full>
            {head}<span class="hash-mid">{mid}</span>{tail}
        </span>
    }
    .into_any()
}

/// The name of the place a saved hash was read from, as the status lines of
/// the hash rows give it.
fn saved_source_name(source: crate::file_identity::SavedSource) -> &'static str {
    match source {
        crate::file_identity::SavedSource::XenoCanto => "Xeno-canto",
        crate::file_identity::SavedSource::Annotations => "saved annotations",
    }
}

/// One kind of hash in the File Identity group: its name, the buttons, the
/// hash on one line, and a status line saying where the hash is from and
/// whether it was compared with a saved one.
///
/// `can_compute`: the file can be read again. `auto`: the file is small, so
/// its hashes are computed without a button. `coming`: this hash is being
/// computed as the file opens.
fn hash_row(
    state: AppState,
    file_id: u64,
    row: crate::file_identity::HashRow,
    can_compute: bool,
    auto: bool,
    coming: bool,
) -> impl IntoView {
    use crate::file_identity::{HashKind, HashState, SavedSource};

    let kind = row.kind;
    let row_state = row.state();
    let has_saved = row.saved.is_some();
    let source = row.saved.as_ref().map(|(_, s)| *s);
    let jobs = crate::file_identity::hash_jobs();

    // The hash the Copy button copies: the file's own when it is known.
    let shown = row
        .computed
        .clone()
        .or_else(|| row.saved.as_ref().map(|(h, _)| h.clone()));
    let copy = shown.clone().map(|hash| {
        let on_copy = move |ev: web_sys::MouseEvent| {
            ev.stop_propagation();
            super::super::copy_to_clipboard(&hash);
        };
        view! {
            <button class="copy-btn copy-btn-spacious" on:click=on_copy title="Copy full hash">
                {"\u{2398}"}
            </button>
        }
    });

    // Check (compare a saved hash with the file) or Compute (a hash the file
    // has no value of). A small file's saved hashes are compared without a
    // button, so its Check button is there only after a read failed.
    let action = {
        let jobs = jobs.clone();
        move || {
            let (running, failed) = jobs.with(|j| {
                (
                    j.running(file_id, kind).is_some(),
                    j.failure(file_id, kind).is_some(),
                )
            });
            if running || !can_compute || (coming && !failed) {
                return None;
            }
            let (label, title) = match row_state {
                Some(HashState::Saved) if !auto || failed => (
                    "Check",
                    if kind == HashKind::Spot {
                        "Compute this hash from the file and compare it with the saved hash."
                    } else {
                        "Compute this hash from the file and compare it with the saved hash. \
                         Reads the whole file, which can take a while."
                    },
                ),
                None => (
                    "Compute",
                    "Compute this hash from the file. Reads the whole file, which can take a while.",
                ),
                _ => return None,
            };
            let on_click = move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                crate::file_identity::compute_hashes(state, file_id, vec![kind]);
            };
            Some(view! {
                <button class="hash-calc-btn" on:click=on_click title=title>{label}</button>
            })
        }
    };

    let status = move || {
        let (running, failure) = jobs.with(|j| {
            (
                j.running(file_id, kind)
                    .map(|job| (job.percent(), job.kinds != [HashKind::Spot])),
                j.failure(file_id, kind).map(str::to_string),
            )
        });
        let verb = if has_saved { "compare" } else { "compute" };
        if let Some((percent, whole_file)) = running {
            let text = if whole_file {
                format!("Reading file to {verb}: {percent}%")
            } else {
                format!("Reading file to {verb}")
            };
            return view! { <div class="hash-status hash-status-busy">{text}</div> }.into_any();
        }
        if let Some(error) = failure {
            let first_line = error.lines().next().unwrap_or_default();
            let short: String = first_line.chars().take(READ_ERROR_SHOWN).collect();
            let cut = short.len() < error.len();
            return view! {
                <div class="hash-status hash-status-failed" title=error.clone()>
                    {format!("Could not read the file: {short}{}", if cut { "…" } else { "" })}
                </div>
            }
            .into_any();
        }
        if coming {
            return view! {
                <div class="hash-status hash-status-busy">{format!("Reading file to {verb}")}</div>
            }
            .into_any();
        }
        let source = source.unwrap_or(SavedSource::Annotations);
        match row_state {
            Some(HashState::Computed) => {
                view! { <div class="hash-status">"Computed from this file"</div> }.into_any()
            }
            Some(HashState::Saved) => view! {
                <div class="hash-status">
                    {match (source, can_compute) {
                        (SavedSource::XenoCanto, true) => "From Xeno-canto. Not compared yet.",
                        (SavedSource::Annotations, true) => {
                            "From saved annotations. Not compared yet."
                        }
                        // No Check button: say why.
                        (SavedSource::XenoCanto, false) => {
                            "From Xeno-canto. Not compared: the file can't be read again."
                        }
                        (SavedSource::Annotations, false) => {
                            "From saved annotations. Not compared: the file can't be read again."
                        }
                    }}
                </div>
            }
            .into_any(),
            Some(HashState::Match) => view! {
                <div class="hash-status hash-status-match">
                    <span class="hash-mark">{"\u{2713}"}</span>
                    {match source {
                        SavedSource::XenoCanto => "Matches the Xeno-canto hash",
                        SavedSource::Annotations => "Matches the hash in saved annotations",
                    }}
                </div>
            }
            .into_any(),
            // The mismatch line is above the two hashes (see below).
            Some(HashState::Mismatch) | None => ().into_any(),
        }
    };

    let body = match (row_state, &row.computed, &row.saved) {
        // Both hashes, each named, under a line that says they differ.
        (Some(HashState::Mismatch), Some(computed), Some((saved, source))) => view! {
            <div class="hash-status hash-status-mismatch">
                <span class="hash-mark">{"\u{2717}"}</span>
                {match source {
                    SavedSource::XenoCanto => "Does not match the Xeno-canto hash",
                    SavedSource::Annotations => "Does not match the hash in saved annotations",
                }}
            </div>
            <div class="hash-pair">
                <span class="hash-pair-label">"This file"</span>
                {hash_value(computed, HASH_SHOWN_EACH_END_IN_PAIR)}
                <span class="hash-pair-label">
                    {match source {
                        SavedSource::XenoCanto => "Xeno-canto",
                        SavedSource::Annotations => "Saved",
                    }}
                </span>
                {hash_value(saved, HASH_SHOWN_EACH_END_IN_PAIR)}
            </div>
            {(*source == SavedSource::Annotations).then(|| {
                let on_click = move |ev: web_sys::MouseEvent| {
                    ev.stop_propagation();
                    crate::file_identity::save_file_hash(state, file_id, kind);
                };
                view! {
                    <button class="hash-calc-btn hash-save-btn" on:click=on_click
                        title="Replace the hash in saved annotations with this file's hash.">
                        "Save this file's hash"
                    </button>
                }
            })}
        }
        .into_any(),
        _ => match &shown {
            Some(hash) => {
                view! { <div class="metadata-value-block">{hash_value(hash, HASH_SHOWN_EACH_END)}</div> }.into_any()
            }
            None if coming => ().into_any(),
            None => view! {
                <div class="metadata-value-block hash-not-computed">"Not computed"</div>
            }
            .into_any(),
        },
    };

    let state_name = match row_state {
        Some(HashState::Computed) => "computed",
        Some(HashState::Saved) => "saved",
        Some(HashState::Match) => "match",
        Some(HashState::Mismatch) => "mismatch",
        None => "none",
    };
    view! {
        <div class="metadata-row metadata-row-spacious hash-row"
             data-hash=kind.key() data-state=state_name>
            <div class="metadata-key-line">
                <span class="metadata-key">{kind.label()}</span>
                {action}
                {copy}
            </div>
            {body}
            {status}
        </div>
    }
}

thread_local! {
    /// Files (by `LoadedFile.id`) whose "Other hashes" list the user opened.
    /// Kept here because the File Identity group is built again whenever the
    /// file changes, which includes the end of a hash computation started
    /// from inside the list.
    static OTHER_HASHES_OPEN: std::cell::RefCell<std::collections::HashSet<u64>> =
        std::cell::RefCell::new(std::collections::HashSet::new());
}

/// The File Identity group: the file's size in bytes, its main hash, and its
/// other hashes in a list that opens. Which hash is the main one, and what
/// each row's state is, come from `crate::file_identity`.
pub(super) fn file_identity_section(f: &crate::state::LoadedFile) -> impl IntoView {
    use crate::file_identity::{HashKind, HashState, SavedSource};

    let state = expect_context::<AppState>();
    let file_id = f.id;
    let rows = crate::file_identity::file_hash_rows(f);
    let can_compute = crate::file_identity::can_compute_hashes(f);

    let actual_size = f.identity.as_ref().map(|id| id.file_size);
    let saved_size = f
        .xc_hashes
        .as_ref()
        .and_then(|h| h.file_size.map(|s| (s, SavedSource::XenoCanto)))
        .or_else(|| {
            f.saved_hashes
                .as_ref()
                .and_then(|h| h.file_size.map(|s| (s, SavedSource::Annotations)))
        });
    let size = actual_size.or(saved_size.map(|(s, _)| s)).unwrap_or(0);
    let is_small = size < crate::file_identity::SMALL_FILE_THRESHOLD;

    // A hash that is on its way as the file opens: the spot hash until it is
    // known, then, for a small file, the others.
    let spot_pending = crate::file_identity::spot_hash_pending(file_id);
    let jobs = crate::file_identity::hash_jobs();
    let coming = |kind: HashKind| {
        let row_empty = rows.iter().any(|r| r.kind == kind && r.computed.is_none());
        let (failed, running) = jobs.with_untracked(|j| {
            (
                j.failure(file_id, kind).is_some(),
                j.running(file_id, kind).is_some(),
            )
        });
        let at_open = spot_pending && (kind == HashKind::Spot || is_small);
        row_empty && !failed && f.identity.is_some() && (at_open || running)
    };

    let mut items: Vec<leptos::tachys::view::any_view::AnyView> = Vec::new();

    if size > 0 {
        let status = match (actual_size, saved_size) {
            (Some(actual), Some((saved, source))) if actual == saved => Some(
                view! {
                    <div class="hash-status hash-status-match">
                        <span class="hash-mark">{"\u{2713}"}</span>
                        {match source {
                            SavedSource::XenoCanto => "Matches the Xeno-canto size",
                            SavedSource::Annotations => "Matches the size in saved annotations",
                        }}
                    </div>
                }
                .into_any(),
            ),
            (Some(_), Some((saved, source))) => Some(
                view! {
                    <div class="hash-status hash-status-mismatch">
                        <span class="hash-mark">{"\u{2717}"}</span>
                        {format!("Different size in {}: {saved} bytes", saved_source_name(source))}
                    </div>
                }
                .into_any(),
            ),
            _ => None,
        };
        let size_text = size.to_string();
        let on_copy = {
            let size_text = size_text.clone();
            move |ev: web_sys::MouseEvent| {
                ev.stop_propagation();
                super::super::copy_to_clipboard(&size_text);
            }
        };
        items.push(
            view! {
                <div class="metadata-row metadata-row-spacious hash-row" data-hash="size">
                    <div class="metadata-key-line">
                        <span class="metadata-key">"File size (bytes)"</span>
                        <button class="copy-btn copy-btn-spacious" on:click=on_copy title="Copy">
                            {"\u{2398}"}
                        </button>
                    </div>
                    <div class="metadata-value-block hash-value">{size_text}</div>
                    {status}
                </div>
            }
            .into_any(),
        );
    }

    let main = crate::file_identity::main_hash(
        size,
        &rows,
        coming(if is_small {
            HashKind::Blake3
        } else {
            HashKind::Spot
        }),
    );
    let shown = |kind: HashKind| {
        rows.iter()
            .find(|r| r.kind == kind)
            .filter(|r| r.state().is_some() || can_compute || coming(kind))
            .cloned()
    };
    if let Some(row) = shown(main) {
        items.push(hash_row(state, file_id, row, can_compute, is_small, coming(main)).into_any());
    }

    if crate::file_identity::only_audio_matches(&rows) {
        items.push(
            view! {
                <div class="metadata-row metadata-row-spacious">
                    <div class="hash-note">
                        "The audio is the same. Only the file's header or embedded metadata is different."
                    </div>
                </div>
            }
            .into_any(),
        );
    }

    let others: Vec<_> = HashKind::ALL
        .into_iter()
        .filter(|kind| *kind != main)
        .filter_map(shown)
        .collect();
    if !others.is_empty() {
        // A hash in the list that differs from the saved one opens the list.
        let mismatch = others
            .iter()
            .any(|r| r.state() == Some(HashState::Mismatch));
        let open = mismatch || OTHER_HASHES_OPEN.with(|o| o.borrow().contains(&file_id));
        let on_toggle = move |ev: web_sys::Event| {
            let now_open = ev
                .target()
                .and_then(|t| js_sys::Reflect::get(&t, &"open".into()).ok())
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            OTHER_HASHES_OPEN.with(|o| {
                if now_open {
                    o.borrow_mut().insert(file_id);
                } else {
                    o.borrow_mut().remove(&file_id);
                }
            });
        };
        let label = format!("Other hashes ({})", others.len());
        let other_rows: Vec<_> = others
            .into_iter()
            .map(|row| {
                let coming = coming(row.kind);
                hash_row(state, file_id, row, can_compute, is_small, coming).into_any()
            })
            .collect();
        items.push(
            view! {
                <details class="metadata-same hash-others" open=open on:toggle=on_toggle>
                    <summary>{label}</summary>
                    {other_rows}
                </details>
            }
            .into_any(),
        );
    }

    // A small file's saved hashes are compared with the file as soon as they
    // are shown. Started after this view is built, since it changes signals.
    if is_small {
        spawn_local(async move {
            crate::file_identity::check_saved_hashes_of_small_file(state, file_id);
        });
    }

    if items.is_empty() {
        view! { <span></span> }.into_any()
    } else {
        view! {
            <div class="setting-group file-identity">
                <div class="setting-group-title setting-group-title-major">"File Identity"</div>
                {items}
                // A file Oversample changed: what it changed, and the button
                // that puts the original bytes back, under the size and
                // hashes that the change altered.
                <GuanoControls
                    file_id=file_id
                    name=f.name.clone()
                    action=guano_action(state, f).filter(|a| a.is_undo())
                    loading=f.loading_id.is_some()
                />
            </div>
        }
        .into_any()
    }
}
