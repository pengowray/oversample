//! What BirdNET+ V3.0's 4th stage says of the sound in a 3 s window, for the Garden
//! (`js/garden/`): how near the sound of each band is, how long its echo lasts, and what
//! sound it is, so that one that comes again can be told from a new one. How often each is
//! right: `research/salience/README.md`.
//!
//! The worker reads them with the numbers in `v3-salient.bin`, made by
//! `research/salience/layers_fit.py pack`.

use crate::layers::{self, weigh, BANDS, TEXTURE_GRID};

const VALUES: usize = TEXTURE_GRID.1[0];
const ROWS: usize = TEXTURE_GRID.1[1];
const COLS: usize = TEXTURE_GRID.1[2];
/// Bands that the grid's rows are joined to for [`ALIKE`], high to low.
const JOINED: usize = 7;
/// Values that say what sound it is. For two sounds, the cosine between the means of these
/// over the first 0.35 s says how alike they are: 0.86 is where 5% of the sounds from other
/// recordings are too.
pub const ALIKE: usize = 16;
/// Values of a window. For each column of the grid the nearness of each of [`BANDS`] bands:
/// how much louder the sound is than its echo, dB. Then the same for the length of the echo:
/// log2 of the seconds in which it fades by 60 dB. Then [`ALIKE`] values for each column.
pub const LEN: usize = COLS * (2 * BANDS + ALIKE);

/// The weights of the readings.
pub struct Table {
    room: Vec<f32>,
    alike: Vec<f32>,
}

impl Table {
    /// Read `v3-salient.bin`: f32 values, little-endian. For each output its weights and
    /// what is added.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let all: Vec<f32> = (bytes.chunks_exact(4))
            .map(|b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]))
            .collect();
        let (room, alike) = all.split_at_checked(2 * (VALUES + 1))?;
        (bytes.len() % 4 == 0 && alike.len() == ALIKE * (VALUES * JOINED + 1)).then(|| Self {
            room: room.to_vec(),
            alike: alike.to_vec(),
        })
    }

    /// Reads the texture grid of a window. `None` when it has another size.
    pub fn read(&self, bands: &layers::Table, grid: &[f32]) -> Option<Vec<f32>> {
        if grid.len() != VALUES * ROWS * COLS {
            return None;
        }
        let mut out = Vec::with_capacity(LEN);
        let rows: [usize; BANDS] = std::array::from_fn(|b| bands.texture_row(b));
        for reading in weigh(&self.room, 2, grid, TEXTURE_GRID.1) {
            for col in 0..COLS {
                out.extend(rows.map(|r| reading[r * COLS + col]));
            }
        }
        // The mean of each two rows.
        const TWO: usize = ROWS / JOINED;
        let joined: Vec<f32> = (0..VALUES * JOINED * COLS)
            .map(|i| {
                let (band, col) = (i / COLS, i % COLS);
                let row = |k: usize| grid[(band * TWO + k) * COLS + col];
                (0..TWO).map(row).sum::<f32>() / TWO as f32
            })
            .collect();
        let alike = weigh(&self.alike, ALIKE, &joined, [VALUES * JOINED, 1, COLS]);
        for col in 0..COLS {
            out.extend(alike.iter().map(|v| v[col]));
        }
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TABLE: &[u8] = include_bytes!("../../research/salience/v3-salient.bin");
    const LAYERS: &[u8] = include_bytes!("../../research/latent-decode/v3-layers.bin");

    #[test]
    fn a_grid_gives_every_reading_at_its_band_and_time() {
        assert!(Table::parse(&TABLE[4..]).is_none());
        let bands = layers::Table::parse(LAYERS).unwrap();
        let mut t = Table::parse(TABLE).unwrap();
        // Value 0 of a cell is its nearness, and value 1 the length of its echo. The third
        // value for "alike" is value 1 in the highest two rows.
        t.room.fill(0.0);
        t.room[0] = 1.0;
        t.room[VALUES + 1 + 1] = 1.0;
        t.room[2 * VALUES + 1] = 5.0;
        t.alike.fill(0.0);
        t.alike[2 * (VALUES * JOINED + 1) + JOINED] = 1.0;
        let mut grid = vec![0.0; VALUES * ROWS * COLS];
        let low = bands.texture_row(0);
        grid[low * COLS + 4] = 9.0;
        grid[ROWS * COLS + 6] = 2.0;
        let all = t.read(&bands, &grid).unwrap();
        assert_eq!(all.len(), LEN);
        assert_eq!((all[4 * BANDS], all[5 * BANDS]), (9.0, 0.0));
        let echo = &all[COLS * BANDS..];
        assert_eq!((echo[6 * BANDS + BANDS - 1], echo[6 * BANDS]), (7.0, 5.0));
        let alike = &echo[COLS * BANDS..];
        assert_eq!(alike[6 * ALIKE + 2], 1.0);
        assert_eq!(alike.iter().filter(|&&v| v != 0.0).count(), 1);
        assert!(t.read(&bands, &grid[1..]).is_none());
    }
}
