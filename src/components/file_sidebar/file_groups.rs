use std::collections::HashMap;

use crate::state::LoadedFile;

const MAX_SEQUENCE_GAP_SECS: f64 = 60.0;
const MAX_SEQUENCE_OVERLAP_SECS: f64 = 1.0;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TrackInfo {
    pub recording_key: String,
    pub label: String,
    pub settings_key: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SequenceInfo {
    pub family_key: String,
    pub member_index: usize,
    pub gap_from_previous_secs: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct FileGrouping {
    pub recording_key: Option<String>,
    pub recording_number: Option<u32>,
    pub date_code: Option<String>,
    pub track: Option<TrackInfo>,
    pub sequence: Option<SequenceInfo>,
}

impl FileGrouping {
    pub fn settings_group_key(&self) -> Option<&str> {
        self.sequence
            .as_ref()
            .map(|seq| seq.family_key.as_str())
            .or_else(|| self.track.as_ref().map(|track| track.settings_key.as_str()))
    }

    pub fn highlight_group_key(&self) -> Option<&str> {
        self.settings_group_key().or(self.recording_key.as_deref())
    }
}

#[derive(Clone, Debug)]
struct ParsedFileInfo {
    recording_key: Option<String>,
    recording_number: Option<u32>,
    date_code: Option<String>,
    track: Option<TrackInfo>,
    sequence_family_key: Option<String>,
    start_epoch_ms: Option<f64>,
    duration_secs: f64,
}

/// Parse a filename to extract a track/channel suffix.
///
/// Recognises patterns like:
/// - `260305_0058_1-2.wav` → group_key="260305_0058", label="1-2"
/// - `recording_Ch1.flac` → group_key="recording", label="Ch1"
/// - `260227_0055_3 my recording.wav` → group_key="260227_0055", label="3"
/// - `site_004.wav` → group_key="site", label="004"
/// - `260305_0057_MIX.wav` → group_key="260305_0057", label="MIX"
pub fn parse_track_suffix(filename: &str) -> Option<TrackInfo> {
    // Strip extension
    let stem = filename.rsplit_once('.').map(|(s, _)| s).unwrap_or(filename);

    // Find last underscore — everything after it is the candidate segment
    let (prefix, segment) = stem.rsplit_once('_')?;

    // Don't match if prefix is empty
    if prefix.is_empty() {
        return None;
    }

    // Extract the leading "track" portion of the segment.
    // For renamed files like "3 my recording", take only the leading part.
    let track_part = segment.split_once(' ').map(|(t, _)| t).unwrap_or(segment);

    if track_part.is_empty() {
        return None;
    }

    // Pattern 1: channel range like "1-2", "3-4"
    if let Some((a, b)) = track_part.split_once('-') {
        if !a.is_empty() && a.chars().all(|c| c.is_ascii_digit())
            && !b.is_empty() && b.chars().all(|c| c.is_ascii_digit())
        {
            return Some(TrackInfo {
                recording_key: prefix.to_string(),
                label: track_part.to_string(),
                settings_key: format!("track:{prefix}:{track_part}"),
            });
        }
    }

    // Pattern 2: "Ch1", "ch2", "CH3" (case-insensitive)
    let lower = track_part.to_ascii_lowercase();
    if lower.starts_with("ch") && lower.len() > 2 && lower[2..].chars().all(|c| c.is_ascii_digit()) {
        return Some(TrackInfo {
            recording_key: prefix.to_string(),
            label: track_part.to_string(),
            settings_key: format!("track:{prefix}:{track_part}"),
        });
    }

    // Pattern 3: "MIX" (Tascam mixdown track, case-insensitive)
    if lower == "mix" {
        return Some(TrackInfo {
            recording_key: prefix.to_string(),
            label: track_part.to_string(),
            settings_key: format!("track:{prefix}:{track_part}"),
        });
    }

    // Pattern 4: bare number like "3", "004"
    if track_part.chars().all(|c| c.is_ascii_digit()) {
        return Some(TrackInfo {
            recording_key: prefix.to_string(),
            label: track_part.to_string(),
            settings_key: format!("track:{prefix}:{track_part}"),
        });
    }

    None
}

fn strip_extension(filename: &str) -> &str {
    filename.rsplit_once('.').map(|(stem, _)| stem).unwrap_or(filename)
}

fn parse_tascam_recording(stem: &str) -> Option<(String, u32, String)> {
    let bytes = stem.as_bytes();
    if bytes.len() < 11 {
        return None;
    }
    if !bytes[..6].iter().all(|b| b.is_ascii_digit()) || bytes[6] != b'_' || !bytes[7..11].iter().all(|b| b.is_ascii_digit()) {
        return None;
    }
    if bytes.len() > 11 {
        let next = bytes[11];
        if next != b'_' && next != b' ' {
            return None;
        }
    }

    let date_code = stem[..6].to_string();
    let recording_number = stem[7..11].parse::<u32>().ok()?;
    let recording_key = format!("{}_{}", date_code, &stem[7..11]);
    Some((date_code, recording_number, recording_key))
}

fn build_parsed_info(file: &LoadedFile) -> ParsedFileInfo {
    let stem = strip_extension(&file.name);
    let mut track = parse_track_suffix(&file.name);
    let recording_stem = track
        .as_ref()
        .map(|info| info.recording_key.as_str())
        .unwrap_or(stem);
    let tascam = parse_tascam_recording(recording_stem);

    let (date_code, recording_number, recording_key, sequence_family_key) = if let Some((date_code, recording_number, recording_key)) = tascam {
        let track_kind = track
            .as_ref()
            .map(|info| info.label.clone())
            .unwrap_or_else(|| "main".to_string());
        let family_key = format!("seq:{date_code}:{track_kind}");

        if let Some(ref mut info) = track {
            info.recording_key = recording_key.clone();
            info.settings_key = family_key.clone();
        }

        (Some(date_code), Some(recording_number), Some(recording_key), Some(family_key))
    } else {
        let recording_key = track.as_ref().map(|info| info.recording_key.clone());
        (None, None, recording_key, None)
    };

    ParsedFileInfo {
        recording_key,
        recording_number,
        date_code,
        track,
        sequence_family_key,
        start_epoch_ms: file.recording_start_epoch_ms(),
        duration_secs: file.audio.duration_secs,
    }
}

fn sequence_gap_secs(prev: &ParsedFileInfo, next: &ParsedFileInfo) -> Option<f64> {
    let prev_start = prev.start_epoch_ms?;
    let next_start = next.start_epoch_ms?;
    Some((next_start - (prev_start + prev.duration_secs * 1000.0)) / 1000.0)
}

fn is_sequence_continuation(prev: &ParsedFileInfo, next: &ParsedFileInfo) -> bool {
    if prev.date_code != next.date_code {
        return false;
    }

    let number_ok = match (prev.recording_number, next.recording_number) {
        (Some(a), Some(b)) => b == a + 1,
        _ => true,
    };
    if !number_ok {
        return false;
    }

    match sequence_gap_secs(prev, next) {
        Some(gap) => (-MAX_SEQUENCE_OVERLAP_SECS..=MAX_SEQUENCE_GAP_SECS).contains(&gap),
        None => true,
    }
}

fn apply_sequence_cluster(indices: &[usize], parsed: &[ParsedFileInfo], groups: &mut [FileGrouping]) {
    if indices.len() < 2 {
        return;
    }

    for (member_index, &idx) in indices.iter().enumerate() {
        let Some(ref family_key) = parsed[idx].sequence_family_key else { continue };
        let gap_from_previous_secs = if member_index == 0 {
            None
        } else {
            sequence_gap_secs(&parsed[indices[member_index - 1]], &parsed[idx])
        };
        groups[idx].sequence = Some(SequenceInfo {
            family_key: family_key.clone(),
            member_index,
            gap_from_previous_secs,
        });
    }
}

pub fn compute_file_groupings_with_start_times(
    files: &[LoadedFile],
    start_times: &[Option<f64>],
) -> Vec<FileGrouping> {
    let parsed: Vec<ParsedFileInfo> = files.iter().enumerate().map(|(idx, file)| {
        let mut info = build_parsed_info(file);
        if let Some(start_epoch_ms) = start_times.get(idx).copied().flatten() {
            info.start_epoch_ms = Some(start_epoch_ms);
        }
        info
    }).collect();
    let mut groups: Vec<FileGrouping> = parsed.iter().map(|info| FileGrouping {
        recording_key: info.recording_key.clone(),
        recording_number: info.recording_number,
        date_code: info.date_code.clone(),
        track: info.track.clone(),
        sequence: None,
    }).collect();

    let mut track_counts: HashMap<String, usize> = HashMap::new();
    for info in &parsed {
        if let Some(ref track) = info.track {
            *track_counts.entry(track.recording_key.clone()).or_insert(0) += 1;
        }
    }
    for group in &mut groups {
        if let Some(ref track) = group.track {
            if track_counts.get(&track.recording_key).copied().unwrap_or(0) < 2 {
                group.track = None;
            }
        }
    }

    let mut families: HashMap<String, Vec<usize>> = HashMap::new();
    for (idx, info) in parsed.iter().enumerate() {
        if let Some(ref family_key) = info.sequence_family_key {
            families.entry(family_key.clone()).or_default().push(idx);
        }
    }

    for mut indices in families.into_values() {
        indices.sort_by(|&a, &b| {
            parsed[a]
                .recording_number
                .cmp(&parsed[b].recording_number)
                .then_with(|| {
                    let sa = parsed[a].start_epoch_ms.unwrap_or(f64::MAX);
                    let sb = parsed[b].start_epoch_ms.unwrap_or(f64::MAX);
                    sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
                })
                .then_with(|| files[a].add_order.cmp(&files[b].add_order))
        });

        let mut cluster_start = 0usize;
        while cluster_start < indices.len() {
            let mut cluster_end = cluster_start + 1;
            while cluster_end < indices.len()
                && is_sequence_continuation(&parsed[indices[cluster_end - 1]], &parsed[indices[cluster_end]])
            {
                cluster_end += 1;
            }
            apply_sequence_cluster(&indices[cluster_start..cluster_end], &parsed, &mut groups);
            cluster_start = cluster_end;
        }
    }

    groups
}

/// Compute file grouping and sequence metadata from loaded files.
pub fn compute_file_groupings(files: &[LoadedFile]) -> Vec<FileGrouping> {
    let start_times: Vec<Option<f64>> = files.iter().map(|file| file.recording_start_epoch_ms()).collect();
    compute_file_groupings_with_start_times(files, &start_times)
}
