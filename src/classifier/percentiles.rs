//! Where each window of a run falls on the principal components of its model's
//! embedding (`live_embedding::Components::percentiles`), worked out once for
//! each window. The rows above the spectrogram and the graphs under the
//! component maps show them for every window of a recording, and are drawn
//! again each time windows are added.

use super::{Method, RunKey};
use crate::live_embedding::Components;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// One window's percentile (0 to 1) on each component.
type Row = Vec<f32>;

#[derive(Default)]
struct Entry {
    /// A check of each window's embedding ([`check`]), and its percentiles, in
    /// the order the windows arrived (`WindowScores::slot`).
    checks: Vec<u64>,
    rows: Rc<Vec<Row>>,
}

thread_local! {
    /// By run, and by whether the components are those of the model's class
    /// rows (else of recordings).
    static ENTRIES: RefCell<HashMap<(RunKey, bool), Entry>> = RefCell::new(HashMap::new());
}

/// The percentiles on `components` of the run `key`'s windows, by slot, from
/// `embeddings`, the run's. `class_rows`: the components are those of the
/// model's class rows.
pub fn by_slot(
    key: RunKey,
    class_rows: bool,
    embeddings: &[f32],
    components: &Components,
) -> Rc<Vec<Row>> {
    ENTRIES.with(|e| {
        let mut e = e.borrow_mut();
        let entry = e.entry((key, class_rows)).or_default();
        entry.update(key.1, embeddings, |x| components.percentiles(x));
        entry.rows.clone()
    })
}

/// Forget file `file`'s.
pub fn forget_file(file: u64) {
    ENTRIES.with(|e| e.borrow_mut().retain(|((c, _), _), _| c.file != file));
}

impl Entry {
    /// Make the rows those of `embeddings`, keeping the ones worked out before
    /// up to the first window that is another.
    fn update(&mut self, method: Method, embeddings: &[f32], row: impl Fn(&[f32]) -> Row) {
        let windows = embeddings.chunks_exact(method.embedding_len());
        let same = self
            .checks
            .iter()
            .zip(windows.clone())
            .take_while(|(&c, w)| c == check(w))
            .count();
        if same == self.checks.len() && same == windows.len() {
            return;
        }
        self.checks.truncate(same);
        let rows = Rc::make_mut(&mut self.rows);
        rows.truncate(same);
        for w in windows.skip(same) {
            self.checks.push(check(w));
            rows.push(row(w));
        }
    }
}

/// A number from 16 values spread over the embedding, to tell whether a run's
/// windows are the ones seen before.
fn check(embedding: &[f32]) -> u64 {
    let step = (embedding.len() / 16).max(1);
    embedding
        .iter()
        .step_by(step)
        .fold(0xcbf2_9ce4_8422_2325, |h: u64, v| {
            (h ^ u64::from(v.to_bits())).wrapping_mul(0x0100_0000_01b3)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn each_window_is_worked_out_once() {
        let len = Method::BirdNet.embedding_len();
        let window = |v: f32| (0..len).map(move |k| v + k as f32 * 0.001);
        let mut embeddings: Vec<f32> = [1.0, 2.0, 3.0].into_iter().flat_map(window).collect();
        let done = Cell::new(0);
        let mut entry = Entry::default();
        let mut update = |e: &[f32]| {
            done.set(0);
            entry.update(Method::BirdNet, e, |x| {
                done.set(done.get() + 1);
                vec![x[0]]
            });
            (
                done.get(),
                entry.rows.iter().map(|r| r[0]).collect::<Vec<_>>(),
            )
        };
        assert_eq!(update(&embeddings), (3, vec![1.0, 2.0, 3.0]));
        assert_eq!(update(&embeddings).0, 0);
        // Windows added while a file plays.
        embeddings.extend(window(4.0));
        assert_eq!(update(&embeddings), (1, vec![1.0, 2.0, 3.0, 4.0]));
        // Another run, with some of the windows: from the first that differs.
        let other: Vec<f32> = [1.0, 3.0].into_iter().flat_map(window).collect();
        assert_eq!(update(&other), (1, vec![1.0, 3.0]));
        assert_eq!(update(&[]), (0, vec![]));
    }
}
