//! Bytes that are mostly zeros, with their runs of zeros left out: the pictures of Source
//! layers, as the worker sends them and as the app keeps them.

/// Shortest run of zeros [`pack_zeros`] leaves out. A shorter one costs
/// more to mark than to keep.
const SHORTEST_ZERO_RUN: usize = 3;

/// `bytes` with their runs of zeros left out: repeated groups of the length
/// of a run of zeros, the length of the bytes that follow, and those bytes,
/// each length as a LEB128 varint. A run of fewer than
/// [`SHORTEST_ZERO_RUN`] zeros stays among the bytes that follow, so the
/// packed bytes are never more than a few longer than `bytes`.
pub fn pack_zeros(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let zeros = bytes[i..].iter().take_while(|&&b| b == 0).count();
        // The kept bytes end where a long enough run of zeros starts.
        let start = i + zeros;
        let mut end = start;
        while end < bytes.len() {
            let run = bytes[end..]
                .iter()
                .take(SHORTEST_ZERO_RUN)
                .take_while(|&&b| b == 0)
                .count();
            if run == SHORTEST_ZERO_RUN || end + run == bytes.len() {
                break;
            }
            end += run.max(1);
        }
        push_varint(&mut out, zeros);
        push_varint(&mut out, end - start);
        out.extend_from_slice(&bytes[start..end]);
        i = end;
    }
    // The budget counts the length; a growing Vec can hold twice that.
    out.shrink_to_fit();
    out
}

/// The runs of bytes [`pack_zeros`] kept: (where each run starts in the
/// unpacked bytes, its bytes).
pub fn kept_runs(packed: &[u8]) -> impl Iterator<Item = (usize, &[u8])> {
    let mut at = 0;
    let mut pos = 0;
    std::iter::from_fn(move || {
        let zeros = read_varint(packed, &mut at)?;
        let len = read_varint(packed, &mut at)?;
        pos += zeros;
        let end = (at + len).min(packed.len());
        let run = (pos, &packed[at..end]);
        pos += len;
        at = end;
        Some(run)
    })
}

/// The `len` bytes [`pack_zeros`] packed.
pub fn unpack_zeros(packed: &[u8], len: usize) -> Vec<u8> {
    let mut out = vec![0u8; len];
    for (pos, run) in kept_runs(packed) {
        let end = (pos + run.len()).min(len);
        if pos < end {
            out[pos..end].copy_from_slice(&run[..end - pos]);
        }
    }
    out
}

fn push_varint(out: &mut Vec<u8>, mut n: usize) {
    while n >= 0x80 {
        out.push((n as u8 & 0x7f) | 0x80);
        n >>= 7;
    }
    out.push(n as u8);
}

fn read_varint(bytes: &[u8], at: &mut usize) -> Option<usize> {
    let mut n = 0usize;
    let mut shift = 0;
    loop {
        let b = *bytes.get(*at)?;
        *at += 1;
        n |= usize::from(b & 0x7f) << shift;
        if b & 0x80 == 0 {
            return Some(n);
        }
        shift += 7;
        if shift >= usize::BITS as usize {
            return None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BYTES: usize = 3 * 1024 * 256;

    fn round_trip(bytes: &[u8]) -> Vec<u8> {
        let packed = pack_zeros(bytes);
        assert_eq!(unpack_zeros(&packed, bytes.len()), bytes);
        packed
    }

    #[test]
    fn packing_round_trips() {
        let mut bytes = vec![0u8; 5000];
        for (i, b) in bytes.iter_mut().enumerate() {
            if i % 97 < 5 || (i > 4000 && i % 3 != 0) || i == 4999 {
                *b = (i % 250) as u8 + 1;
            }
        }
        let packed = round_trip(&bytes);
        assert!(packed.len() < bytes.len() / 2, "{}", packed.len());
        assert_eq!(round_trip(&[]), Vec::<u8>::new());
        round_trip(&[0, 0, 7]);
        round_trip(&[7, 0, 0]);
        round_trip(&[0, 7, 0, 0, 0, 7, 0]);
    }

    #[test]
    fn all_zeros_pack_to_one_group() {
        let bytes = vec![0u8; BYTES];
        let packed = round_trip(&bytes);
        assert!(packed.len() <= 4, "{}", packed.len());
    }

    #[test]
    fn no_zeros_or_short_runs_grow_by_a_few_bytes() {
        let full: Vec<u8> = (0..BYTES).map(|i| (i % 255) as u8 + 1).collect();
        assert!(round_trip(&full).len() <= full.len() + 8);
        // Zeros and other bytes in turn, the worst case for a packer that
        // left out every zero.
        let alternate: Vec<u8> = (0..BYTES).map(|i| if i % 2 == 0 { 0 } else { 9 }).collect();
        assert!(round_trip(&alternate).len() <= alternate.len() + 8);
        let pairs: Vec<u8> = (0..10_000).map(|i| if i % 4 < 2 { 0 } else { 9 }).collect();
        assert!(round_trip(&pairs).len() <= pairs.len() + 8);
    }

    #[test]
    fn kept_runs_say_where_each_run_goes() {
        let bytes = [0, 0, 0, 0, 5, 6, 0, 7, 0, 0, 0, 0, 0, 8];
        let runs: Vec<(usize, Vec<u8>)> = kept_runs(&pack_zeros(&bytes))
            .map(|(p, r)| (p, r.to_vec()))
            .collect();
        assert_eq!(runs, vec![(4, vec![5, 6, 0, 7]), (13, vec![8])]);
    }
}
