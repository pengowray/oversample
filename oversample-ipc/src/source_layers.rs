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
/// Tiles side by side in one run of the network.
pub const TILES: usize = 2;
/// Columns that the network reads before the first tile and after the last one.
pub const CONTEXT: usize = 32;
/// Samples for one run. The first is [`CONTEXT`] columns before the first tile.
pub const RUN_SAMPLES: usize = (TILES * COLUMNS + 2 * CONTEXT) * HOP;
/// The model's file, beside the app's own.
pub const FILE: &str = "source-layers-fast.onnx";
