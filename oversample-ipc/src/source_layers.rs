//! What the app and the worker agree on for the fast network of Source layers
//! (`birdnet-worker/src/source_layers.rs`).

/// Samples from one column of the pictures to the next.
pub const HOP: usize = 128;
/// Columns of a tile.
pub const COLUMNS: usize = 256;
/// Rows of a picture, from 0 Hz to half the sample rate.
pub const ROWS: usize = 1024;
/// Lines, transients and echo.
pub const PICTURES: usize = 3;
/// Tiles side by side in one run of the network. More tiles need less extra sound for each
/// ([`CONTEXT`]): with 4, a Pixel 6a computes 384 kHz sound about 1.3 times as fast as it plays, and
/// with 2 only just fast enough.
pub const TILES: usize = 4;
/// Columns that the network reads before the first tile and after the last one. With 32 the
/// joins between runs could be seen in echo and noise.
pub const CONTEXT: usize = 64;
/// Samples for one run. The first is [`CONTEXT`] columns before the first tile.
pub const RUN_SAMPLES: usize = run_samples(TILES);

/// Samples for a run of `tiles` tiles: [`TILES`], or 1. One tile takes about a third of the time,
/// for live sound.
pub const fn run_samples(tiles: usize) -> usize {
    (tiles * COLUMNS + 2 * CONTEXT) * HOP
}
/// The model's file, beside the app's own.
pub const FILE: &str = "source-layers-fast.onnx";
