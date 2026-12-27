// SPDX-License-Identifier: GPL-3.0-only OR MIT OR Apache-2.0
//! Where each packet of an MP4 or M4A file's audio is, and its chapters, read
//! from the file's `moov` box alone.
//!
//! MP4 calls a packet a "sample". The `moov` box has the size of every packet,
//! the file position of each group of packets ("chunk"), and how long each
//! packet lasts. A 10-hour audiobook of 600 MB has a `moov` of about 7 MB, so
//! a player can read that box and then only the packets it plays.
//!
//! In a fragmented file (made for streaming) the packets are listed in `moof`
//! boxes between the audio instead: see [`AudioTrack::add_moof`].

use super::loader::{find_child_atom, mp4_box_body_range};
use std::mem::size_of;
use std::ops::Range;

/// Most packets of a track. A year of AAC at 48 kHz has fewer. A file that
/// lists more is damaged, or it has PCM, where each packet is one frame.
const MAX_PACKETS: usize = 50_000_000;

/// Most chapters read from a file.
const MAX_CHAPTERS: usize = 10_000;

/// Longest chapter title, in bytes with its length field.
const MAX_TITLE_BYTES: u32 = 65_537;

/// The start of a box: its type, how many bytes it takes with this header,
/// and how long the header is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BoxHeader {
    pub kind: [u8; 4],
    /// `None`: the box goes on to the end of the file.
    pub size: Option<u64>,
    pub header_len: u64,
}

/// Bytes to read at a box's start for [`box_header`].
pub const BOX_HEADER_BYTES: u64 = 16;

/// The header of the box that `bytes` starts with. `None` when it is damaged.
pub fn box_header(bytes: &[u8]) -> Option<BoxHeader> {
    let kind: [u8; 4] = bytes.get(4..8)?.try_into().ok()?;
    let (size, header_len) = match u32_at(bytes, 0)? {
        0 => (None, 8),
        1 => (Some(u64_at(bytes, 8)?), 16),
        n => (Some(n as u64), 8),
    };
    if size.is_some_and(|s| s < header_len) {
        return None;
    }
    Some(BoxHeader {
        kind,
        size,
        header_len,
    })
}

/// Packets that follow each other in the file.
#[derive(Clone, Copy, Debug)]
struct FileRun {
    first: u32,
    offset: u64,
}

/// Packets that last equally long.
#[derive(Clone, Copy, Debug)]
struct TimeRun {
    first: u32,
    start: u64,
    delta: u32,
}

/// Position, size and time of each packet of a track. Times are in units of
/// the track's timescale.
#[derive(Clone, Debug, Default)]
pub struct PacketTable {
    sizes: Vec<u32>,
    files: Vec<FileRun>,
    times: Vec<TimeRun>,
    end: u64,
}

/// One packet's bytes in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PacketBytes {
    pub offset: u64,
    pub len: u32,
}

impl PacketTable {
    pub fn len(&self) -> usize {
        self.sizes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.sizes.is_empty()
    }

    /// When the last packet ends.
    pub fn end(&self) -> u64 {
        self.end
    }

    /// Bytes of memory the table takes.
    pub fn memory_bytes(&self) -> usize {
        self.sizes.capacity() * size_of::<u32>()
            + self.files.capacity() * size_of::<FileRun>()
            + self.times.capacity() * size_of::<TimeRun>()
    }

    /// When packet `i` starts.
    pub fn start_of(&self, i: usize) -> u64 {
        if i >= self.len() {
            return self.end;
        }
        let run = self.times.partition_point(|r| r.first as usize <= i);
        match run.checked_sub(1).map(|r| self.times[r]) {
            Some(r) => r.start + (i - r.first as usize) as u64 * r.delta as u64,
            None => 0,
        }
    }

    /// The last packet that starts at or before `time` (the first packet, for
    /// a time before it).
    pub fn packet_at(&self, time: u64) -> usize {
        let Some(run) = self
            .times
            .partition_point(|r| r.start <= time)
            .checked_sub(1)
        else {
            return 0;
        };
        let r = self.times[run];
        let next = self
            .times
            .get(run + 1)
            .map_or(self.len(), |n| n.first as usize);
        let within = (time - r.start)
            .checked_div(r.delta as u64)
            .unwrap_or(0)
            .min(u32::MAX as u64) as usize;
        (r.first as usize + within).min(next.saturating_sub(1))
    }

    /// The bytes of each packet of `packets`, in order.
    pub fn bytes_of(&self, packets: Range<usize>) -> Vec<PacketBytes> {
        let packets = packets.start.min(self.len())..packets.end.min(self.len());
        let mut out = Vec::with_capacity(packets.len());
        let Some(mut run) = self
            .files
            .partition_point(|r| r.first as usize <= packets.start)
            .checked_sub(1)
        else {
            return out;
        };
        let first = self.files[run].first as usize;
        let mut at = self.files[run].offset
            + self.sizes[first..packets.start]
                .iter()
                .map(|&s| s as u64)
                .sum::<u64>();
        for i in packets {
            if let Some(next) = self.files.get(run + 1).filter(|n| n.first as usize == i) {
                run += 1;
                at = next.offset;
            }
            out.push(PacketBytes {
                offset: at,
                len: self.sizes[i],
            });
            at += self.sizes[i] as u64;
        }
        out
    }

    /// Add `count` packets of `delta` each, the first of them packet `first`.
    fn push_time(&mut self, first: usize, delta: u32, count: usize) {
        if count == 0 {
            return;
        }
        if self.times.last().is_none_or(|r| r.delta != delta) {
            self.times.push(TimeRun {
                first: first as u32,
                start: self.end,
                delta,
            });
        }
        self.end = self
            .end
            .saturating_add((delta as u64).saturating_mul(count as u64));
    }

    /// The table in a `stbl` box: `stsz` or `stz2` (sizes), `stsc` with
    /// `stco` or `co64` (positions) and `stts` (times).
    fn from_stbl(stbl: &[u8]) -> Option<Self> {
        let mut table = PacketTable {
            sizes: packet_sizes(stbl)?,
            ..Default::default()
        };
        let placed = table.place(stbl)?;
        table.sizes.truncate(placed);

        let stts = find_child_atom(stbl, *b"stts")?;
        let total = table.len();
        let mut timed = 0usize;
        let mut delta = 0u32;
        for entry in entries(stts, 4, 8)? {
            let count = u32_at(entry, 0)? as usize;
            delta = u32_at(entry, 4)?;
            let count = count.min(total - timed);
            table.push_time(timed, delta, count);
            timed += count;
        }
        // A list that is too short: the rest are as long as the last one.
        table.push_time(timed, delta, total - timed);
        Some(table)
    }

    /// Fill `files` from `stsc` and `stco` or `co64`. Returns how many
    /// packets have a position.
    fn place(&mut self, stbl: &[u8]) -> Option<usize> {
        let total = self.sizes.len();
        let (offsets, wide) = match find_child_atom(stbl, *b"stco") {
            Some(b) => (entries(b, 4, 4)?, false),
            None => (entries(find_child_atom(stbl, *b"co64")?, 4, 8)?, true),
        };
        // Each entry is for the chunks from its number (from 1) to the next
        // entry's.
        let per_chunk: Vec<(u32, u32)> = entries(find_child_atom(stbl, *b"stsc")?, 4, 12)?
            .filter_map(|e| Some((u32_at(e, 0)?, u32_at(e, 4)?)))
            .collect();
        let mut entry = 0usize;
        let mut first = 0usize;
        for (chunk, bytes) in offsets.enumerate() {
            if first >= total {
                break;
            }
            while per_chunk
                .get(entry + 1)
                .is_some_and(|next| next.0 as usize <= chunk + 1)
            {
                entry += 1;
            }
            let count = per_chunk.get(entry)?.1 as usize;
            if count == 0 {
                continue;
            }
            let offset = if wide {
                u64_at(bytes, 0)?
            } else {
                u32_at(bytes, 0)? as u64
            };
            self.files.push(FileRun {
                first: first as u32,
                offset,
            });
            first = first.saturating_add(count);
        }
        Some(first.min(total))
    }
}

/// What the fragments of a file leave out for a track (its `trex` box).
#[derive(Clone, Copy, Debug, Default)]
struct FragmentDefaults {
    duration: u32,
    size: u32,
}

/// The first audio track of a file.
#[derive(Clone, Debug)]
pub struct AudioTrack {
    pub id: u32,
    /// Units per second of the packet times. Usually the sample rate.
    pub timescale: u32,
    pub packets: PacketTable,
    /// `Some`: the packets are listed in `moof` boxes too.
    fragments: Option<FragmentDefaults>,
}

impl AudioTrack {
    /// The first audio track in `moov` (the box's contents).
    pub fn from_moov(moov: &[u8]) -> Option<Self> {
        let trak = tracks(moov).find(|t| handler(t) == Some(*b"soun"))?;
        let id = track_id(trak)?;
        let (timescale, stbl) = timescale_and_table(trak)?;
        let fragments = find_child_atom(moov, *b"mvex").map(|mvex| {
            children(mvex)
                .filter(|(kind, _)| kind == b"trex")
                .find(|(_, b)| u32_at(b, 4) == Some(id))
                .map(|(_, b)| FragmentDefaults {
                    duration: u32_at(b, 12).unwrap_or(0),
                    size: u32_at(b, 16).unwrap_or(0),
                })
                .unwrap_or_default()
        });
        let packets = match PacketTable::from_stbl(stbl) {
            Some(table) => table,
            None if fragments.is_some() => PacketTable::default(),
            None => return None,
        };
        Some(AudioTrack {
            id,
            timescale,
            packets,
            fragments,
        })
    }

    /// True when the packets are in `moof` boxes, which
    /// [`AudioTrack::add_moof`] reads.
    pub fn is_fragmented(&self) -> bool {
        self.fragments.is_some()
    }

    /// Add the packets of this track listed in a `moof` box. `moof` is the
    /// box's contents and `moof_at` is where the box starts in the file.
    /// `None` when it is damaged.
    pub fn add_moof(&mut self, moof: &[u8], moof_at: u64) -> Option<()> {
        let defaults = self.fragments.unwrap_or_default();
        for (_, traf) in children(moof).filter(|(kind, _)| kind == b"traf") {
            let tfhd = find_child_atom(traf, *b"tfhd")?;
            if u32_at(tfhd, 4)? != self.id {
                continue;
            }
            let flags = u32_at(tfhd, 0)? & 0xff_ffff;
            let mut at = 8;
            let mut base = moof_at;
            if flags & 0x1 != 0 {
                base = u64_at(tfhd, at)?;
                at += 8;
            }
            if flags & 0x2 != 0 {
                at += 4;
            }
            let mut field = |flag: u32, or: u32| {
                if flags & flag == 0 {
                    return Some(or);
                }
                at += 4;
                u32_at(tfhd, at - 4)
            };
            let duration = field(0x8, defaults.duration)?;
            let size = field(0x10, defaults.size)?;
            let mut offset = base;
            for (_, trun) in children(traf).filter(|(kind, _)| kind == b"trun") {
                offset = self.add_trun(trun, base, offset, duration, size)?;
            }
        }
        Some(())
    }

    /// Returns where the data after this run starts.
    fn add_trun(
        &mut self,
        trun: &[u8],
        base: u64,
        after_last: u64,
        duration: u32,
        size: u32,
    ) -> Option<u64> {
        let flags = u32_at(trun, 0)? & 0xff_ffff;
        let count = u32_at(trun, 4)? as usize;
        if self.packets.len() + count > MAX_PACKETS {
            return None;
        }
        let mut at = 8;
        let mut offset = after_last;
        if flags & 0x1 != 0 {
            offset = base.checked_add_signed(u32_at(trun, at)? as i32 as i64)?;
            at += 4;
        }
        if flags & 0x4 != 0 {
            at += 4;
        }
        let table = &mut self.packets;
        if count > 0 {
            table.files.push(FileRun {
                first: table.len() as u32,
                offset,
            });
        }
        for _ in 0..count {
            let mut field = |flag: u32, or: u32| {
                if flags & flag == 0 {
                    return Some(or);
                }
                at += 4;
                u32_at(trun, at - 4)
            };
            let duration = field(0x100, duration)?;
            let size = field(0x200, size)?;
            field(0x400, 0)?;
            field(0x800, 0)?;
            let first = table.len();
            table.push_time(first, duration, 1);
            table.sizes.push(size);
            offset = offset.checked_add(size as u64)?;
        }
        Some(offset)
    }
}

/// One chapter of a chapter track: where its title is in the file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChapterEntry {
    pub start_secs: f64,
    pub title: PacketBytes,
}

/// The chapters of a QuickTime chapter track: a text track that the audio
/// track names in its `chap` reference. Its titles are not in `moov`: read
/// their bytes and give them to [`chapter_title`]. Empty when there is none.
pub fn chapter_entries(moov: &[u8]) -> Vec<ChapterEntry> {
    chapter_track(moov).unwrap_or_default()
}

fn chapter_track(moov: &[u8]) -> Option<Vec<ChapterEntry>> {
    let audio = tracks(moov).find(|t| handler(t) == Some(*b"soun"))?;
    let chap = find_child_atom(find_child_atom(audio, *b"tref")?, *b"chap")?;
    // A second chapter track can have a picture for each chapter.
    let trak = chap
        .chunks_exact(4)
        .filter_map(|id| u32_at(id, 0))
        .find_map(|id| {
            tracks(moov).find(|t| {
                track_id(t) == Some(id)
                    && matches!(handler(t), Some(k) if &k == b"text" || &k == b"sbtl")
            })
        })?;
    let (timescale, stbl) = timescale_and_table(trak)?;
    let table = PacketTable::from_stbl(stbl)?;
    let delay = start_delay_secs(moov, trak);
    let titles = table.bytes_of(0..table.len().min(MAX_CHAPTERS));
    Some(
        titles
            .into_iter()
            .enumerate()
            .map(|(i, title)| ChapterEntry {
                start_secs: table.start_of(i) as f64 / timescale as f64 + delay,
                title: PacketBytes {
                    len: title.len.min(MAX_TITLE_BYTES),
                    ..title
                },
            })
            .collect(),
    )
}

/// The text of a chapter track's packet: a 2-byte length, then UTF-8, or
/// UTF-16 with a byte order mark.
pub fn chapter_title(packet: &[u8]) -> String {
    let Some(len) = packet.get(..2) else {
        return String::new();
    };
    let len = u16::from_be_bytes([len[0], len[1]]) as usize;
    let text = &packet[2..packet.len().min(2 + len)];
    let utf16 = |unit: fn([u8; 2]) -> u16| {
        let units: Vec<u16> = text[2..]
            .chunks_exact(2)
            .map(|b| unit([b[0], b[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    };
    let title = match text {
        [0xfe, 0xff, ..] => utf16(u16::from_be_bytes),
        [0xff, 0xfe, ..] => utf16(u16::from_le_bytes),
        _ => String::from_utf8_lossy(text).into_owned(),
    };
    title.trim_matches('\0').trim().to_string()
}

/// Seconds of nothing before a track starts, from the empty edits at the
/// start of its edit list.
fn start_delay_secs(moov: &[u8], trak: &[u8]) -> f64 {
    let delay = || -> Option<f64> {
        let mvhd = find_child_atom(moov, *b"mvhd")?;
        let movie_scale = u32_at(mvhd, if *mvhd.first()? == 1 { 20 } else { 12 })?;
        let elst = find_child_atom(find_child_atom(trak, *b"edts")?, *b"elst")?;
        let wide = *elst.first()? == 1;
        let mut units = 0u64;
        for e in entries(elst, 4, if wide { 20 } else { 12 })? {
            let (duration, media_time) = if wide {
                (u64_at(e, 0)?, u64_at(e, 8)? as i64)
            } else {
                (u32_at(e, 0)? as u64, u32_at(e, 4)? as i32 as i64)
            };
            if media_time != -1 {
                break;
            }
            units = units.saturating_add(duration);
        }
        (movie_scale > 0).then(|| units as f64 / movie_scale as f64)
    };
    delay().unwrap_or(0.0)
}

// ── Reading boxes ───────────────────────────────────────────────────────

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

/// The type and contents of each box in `parent`, up to a damaged one.
fn children(parent: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut pos = 0usize;
    std::iter::from_fn(move || {
        let size = u32_at(parent, pos)? as u64;
        let kind = parent.get(pos + 4..pos + 8)?;
        let (start, end) = mp4_box_body_range(parent, pos, size)?;
        pos = end;
        Some((kind, &parent[start..end]))
    })
}

fn tracks(moov: &[u8]) -> impl Iterator<Item = &[u8]> {
    children(moov)
        .filter(|(kind, _)| kind == b"trak")
        .map(|(_, body)| body)
}

/// What kind of track it is: "soun", "text", "vide".
fn handler(trak: &[u8]) -> Option<[u8; 4]> {
    let hdlr = find_child_atom(find_child_atom(trak, *b"mdia")?, *b"hdlr")?;
    hdlr.get(8..12)?.try_into().ok()
}

fn track_id(trak: &[u8]) -> Option<u32> {
    let tkhd = find_child_atom(trak, *b"tkhd")?;
    u32_at(tkhd, if *tkhd.first()? == 1 { 20 } else { 12 })
}

/// A track's timescale and its `stbl` box.
fn timescale_and_table(trak: &[u8]) -> Option<(u32, &[u8])> {
    let mdia = find_child_atom(trak, *b"mdia")?;
    let mdhd = find_child_atom(mdia, *b"mdhd")?;
    let timescale = u32_at(mdhd, if *mdhd.first()? == 1 { 20 } else { 12 })?;
    let stbl = find_child_atom(find_child_atom(mdia, *b"minf")?, *b"stbl")?;
    (timescale > 0).then_some((timescale, stbl))
}

/// The entries of a table box, `size` bytes each: their number is at
/// `count_at` and they follow it. No more than the box has room for.
fn entries(body: &[u8], count_at: usize, size: usize) -> Option<impl Iterator<Item = &[u8]>> {
    let count = u32_at(body, count_at)? as usize;
    Some(body[count_at + 4..].chunks_exact(size).take(count))
}

/// The size of each packet, from `stsz` or `stz2`.
fn packet_sizes(stbl: &[u8]) -> Option<Vec<u32>> {
    if let Some(stsz) = find_child_atom(stbl, *b"stsz") {
        let all = u32_at(stsz, 4)?;
        if all != 0 {
            let count = u32_at(stsz, 8)? as usize;
            return (count <= MAX_PACKETS).then(|| vec![all; count]);
        }
        let sizes: Vec<u32> = entries(stsz, 8, 4)?.filter_map(|e| u32_at(e, 0)).collect();
        return (sizes.len() <= MAX_PACKETS).then_some(sizes);
    }
    let stz2 = find_child_atom(stbl, *b"stz2")?;
    let bits = *stz2.get(7)?;
    let count = u32_at(stz2, 8)? as usize;
    let data = stz2.get(12..)?;
    if count > MAX_PACKETS {
        return None;
    }
    Some(match bits {
        4 => data
            .iter()
            .flat_map(|b| [(b >> 4) as u32, (b & 15) as u32])
            .take(count)
            .collect(),
        8 => data.iter().take(count).map(|&b| b as u32).collect(),
        16 => data
            .chunks_exact(2)
            .take(count)
            .map(|b| u16::from_be_bytes([b[0], b[1]]) as u32)
            .collect(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn boxed(kind: &[u8; 4], body: &[u8]) -> Vec<u8> {
        let mut b = ((body.len() + 8) as u32).to_be_bytes().to_vec();
        b.extend_from_slice(kind);
        b.extend_from_slice(body);
        b
    }

    fn words(w: &[u32]) -> Vec<u8> {
        w.iter().flat_map(|v| v.to_be_bytes()).collect()
    }

    /// 7 packets: chunks of 2, 2 and 3 packets, the last packet shorter.
    fn stbl() -> Vec<u8> {
        [
            boxed(b"stts", &words(&[0, 2, 6, 1024, 1, 500])),
            boxed(b"stsc", &words(&[0, 2, 1, 2, 1, 3, 3, 1])),
            boxed(b"stsz", &words(&[0, 0, 7, 10, 11, 12, 13, 14, 15, 16])),
            boxed(b"stco", &words(&[0, 3, 1000, 2000, 3000])),
        ]
        .concat()
    }

    #[test]
    fn packets_have_their_place_and_time() {
        let t = PacketTable::from_stbl(&stbl()).unwrap();
        assert_eq!(t.len(), 7);
        assert_eq!(t.end(), 6 * 1024 + 500);
        let at: Vec<(u64, u32)> = t.bytes_of(0..7).iter().map(|b| (b.offset, b.len)).collect();
        assert_eq!(
            at,
            [
                (1000, 10),
                (1010, 11),
                (2000, 12),
                (2012, 13),
                (3000, 14),
                (3014, 15),
                (3029, 16)
            ]
        );
        for from in 0..7 {
            assert_eq!(t.bytes_of(from..7), t.bytes_of(0..7)[from..]);
        }
        assert_eq!(t.start_of(3), 3072);
        assert_eq!(t.start_of(6), 6144);
        assert_eq!(t.start_of(7), t.end());
        assert_eq!(t.packet_at(0), 0);
        assert_eq!(t.packet_at(1023), 0);
        assert_eq!(t.packet_at(1024), 1);
        assert_eq!(t.packet_at(6143), 5);
        assert_eq!(t.packet_at(6144), 6);
        assert_eq!(t.packet_at(u64::MAX), 6);
    }

    #[test]
    fn a_table_cut_short_is_not_read_past_its_end() {
        let whole = stbl();
        for n in 0..whole.len() {
            if let Some(t) = PacketTable::from_stbl(&whole[..n]) {
                assert_eq!(t.bytes_of(0..t.len()).len(), t.len());
                assert_eq!(t.start_of(t.len()), t.end());
            }
        }
        // A count far above what the box has room for.
        let many = boxed(b"stsz", &words(&[0, 0, u32::MAX, 10, 11]));
        assert_eq!(packet_sizes(&many).unwrap(), [10, 11]);
        let many = boxed(b"stsz", &words(&[0, 4, u32::MAX]));
        assert_eq!(packet_sizes(&many), None);
    }

    #[test]
    fn box_headers() {
        let b = boxed(b"moov", &[0; 20]);
        assert_eq!(
            box_header(&b),
            Some(BoxHeader {
                kind: *b"moov",
                size: Some(28),
                header_len: 8
            })
        );
        let mut long = words(&[1]);
        long.extend_from_slice(b"mdat");
        long.extend_from_slice(&5_000_000_000u64.to_be_bytes());
        assert_eq!(box_header(&long).unwrap().size, Some(5_000_000_000));
        assert_eq!(box_header(&words(&[0, 0])).unwrap().size, None);
        assert_eq!(box_header(&words(&[4, 0])), None);
        assert_eq!(box_header(&[0; 5]), None);
    }

    #[test]
    fn titles() {
        assert_eq!(
            chapter_title(b"\x00\x09Chapter 1\x00\x00\x00\x0cencd"),
            "Chapter 1"
        );
        assert_eq!(chapter_title(b"\x00\x06\xfe\xff\x00A\x00b"), "Ab");
        assert_eq!(chapter_title(b"\x00\x06\xff\xfeA\x00b\x00"), "Ab");
        assert_eq!(chapter_title(b"\x00\x40Cut"), "Cut");
        assert_eq!(chapter_title(b"\x00"), "");
    }
}
