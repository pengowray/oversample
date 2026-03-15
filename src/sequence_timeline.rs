use leptos::prelude::{GetUntracked, Set};
use web_sys::CanvasRenderingContext2d;

use crate::format_time;
use crate::state::{AppState, LoadedFile};

#[derive(Clone, Debug)]
pub struct SequenceMember {
    pub file_index: usize,
    pub member_index: usize,
    pub gap_from_previous_secs: Option<f64>,
    pub duration_secs: f64,
}

#[derive(Clone, Debug)]
pub struct SequenceContext {
    pub family_key: String,
    pub members: Vec<SequenceMember>,
    pub current_member_pos: usize,
}

#[derive(Clone, Debug)]
pub struct SequenceTimelineView {
    pub sequence: SequenceContext,
    pub current_offset_secs: f64,
    pub total_duration_secs: f64,
    pub sequence_start_epoch_ms: Option<f64>,
}

impl SequenceContext {
    pub fn current_member(&self) -> &SequenceMember {
        &self.members[self.current_member_pos]
    }

    pub fn previous_gap_secs(&self) -> Option<f64> {
        self.current_member().gap_from_previous_secs
    }

    pub fn next_gap_secs(&self) -> Option<f64> {
        self.members
            .get(self.current_member_pos + 1)
            .and_then(|member| member.gap_from_previous_secs)
    }

    pub fn has_multiple_members(&self) -> bool {
        self.members.len() > 1
    }

    pub fn member_offsets_secs(&self) -> Vec<f64> {
        let mut offsets = Vec::with_capacity(self.members.len());
        let mut current = 0.0;
        for (index, member) in self.members.iter().enumerate() {
            offsets.push(current);
            if let Some(next) = self.members.get(index + 1) {
                current += member.duration_secs + next.gap_from_previous_secs.unwrap_or(0.0);
            }
        }
        offsets
    }

    pub fn current_offset_secs(&self) -> f64 {
        self.member_offsets_secs()
            .get(self.current_member_pos)
            .copied()
            .unwrap_or(0.0)
    }

    pub fn total_duration_secs(&self) -> f64 {
        let offsets = self.member_offsets_secs();
        self.members.last().zip(offsets.last())
            .map(|(member, offset)| offset + member.duration_secs)
            .unwrap_or(0.0)
    }

    pub fn member_offset_secs(&self, member_pos: usize) -> f64 {
        self.member_offsets_secs()
            .get(member_pos)
            .copied()
            .unwrap_or(0.0)
    }
}

pub fn sequence_for_current_file(state: AppState) -> Option<SequenceContext> {
    let idx = state.current_file_index.get_untracked()?;
    let files = state.files.get_untracked();
    sequence_for_file_index(state, &files, idx)
}

pub fn sequence_for_file_index(
    state: AppState,
    files: &[LoadedFile],
    file_index: usize,
) -> Option<SequenceContext> {
    let groups = crate::batproj::compute_file_groupings_for_state(state, files);
    let current = groups.get(file_index)?.sequence.as_ref()?;
    let family_key = current.family_key.clone();
    let mut members: Vec<SequenceMember> = groups.iter().enumerate()
        .filter_map(|(idx, grouping)| {
            let seq = grouping.sequence.as_ref()?;
            if seq.family_key != family_key {
                return None;
            }
            Some(SequenceMember {
                file_index: idx,
                member_index: seq.member_index,
                gap_from_previous_secs: seq.gap_from_previous_secs,
                duration_secs: files.get(idx).map(|file| file.audio.duration_secs).unwrap_or(0.0),
            })
        })
        .collect();
    if members.len() < 2 {
        return None;
    }
    members.sort_by_key(|member| member.member_index);
    let current_member_pos = members.iter().position(|member| member.file_index == file_index)?;
    Some(SequenceContext {
        family_key,
        members,
        current_member_pos,
    })
}

pub fn draw_sequence_join_hints(
    ctx: &CanvasRenderingContext2d,
    canvas_width: f64,
    canvas_height: f64,
    sequence: Option<&SequenceContext>,
) {
    let Some(sequence) = sequence else { return; };
    if !sequence.has_multiple_members() {
        return;
    }

    let top = 18.0;
    let bottom = (canvas_height - 18.0).max(top + 8.0);
    ctx.set_line_width(1.0);
    ctx.set_font("11px system-ui");
    ctx.set_text_baseline("top");

    if let Some(prev_gap) = sequence.previous_gap_secs() {
        ctx.set_stroke_style_str("rgba(255, 215, 120, 0.55)");
        ctx.begin_path();
        ctx.move_to(1.0, top);
        ctx.line_to(1.0, bottom);
        ctx.stroke();
        ctx.set_fill_style_str("rgba(255, 230, 170, 0.9)");
        let label = format!("prev {}", format_time::format_duration(prev_gap.max(0.0), 1));
        let _ = ctx.fill_text(&label, 6.0, 4.0);
    }

    if let Some(next_gap) = sequence.next_gap_secs() {
        ctx.set_stroke_style_str("rgba(120, 220, 255, 0.55)");
        ctx.begin_path();
        ctx.move_to((canvas_width - 1.0).max(0.0), top);
        ctx.line_to((canvas_width - 1.0).max(0.0), bottom);
        ctx.stroke();
        ctx.set_fill_style_str("rgba(180, 235, 255, 0.9)");
        let label = format!("next {}", format_time::format_duration(next_gap.max(0.0), 1));
        let approx_x = (canvas_width - 92.0).max(6.0);
        let _ = ctx.fill_text(&label, approx_x, 4.0);
    }
}

pub fn timeline_view_for_current(state: AppState) -> Option<SequenceTimelineView> {
    if !state.sequence_mode_enabled.get_untracked() {
        return None;
    }
    let idx = state.current_file_index.get_untracked()?;
    let files = state.files.get_untracked();
    let sequence = sequence_for_file_index(state, &files, idx)?;
    let current_file = files.get(idx)?;
    let current_offset_secs = sequence.current_offset_secs();
    let total_duration_secs = sequence.total_duration_secs();
    let sequence_start_epoch_ms = crate::batproj::effective_recording_start_epoch_ms_for_file(state, current_file)
        .map(|ms| ms - current_offset_secs * 1000.0);
    Some(SequenceTimelineView {
        sequence,
        current_offset_secs,
        total_duration_secs,
        sequence_start_epoch_ms,
    })
}

pub fn effective_total_duration_for_current(state: AppState) -> f64 {
    timeline_view_for_current(state)
        .map(|timeline| timeline.total_duration_secs)
        .or_else(|| {
            let files = state.files.get_untracked();
            let idx = state.current_file_index.get_untracked()?;
            files.get(idx).map(|file| file.audio.duration_secs)
        })
        .unwrap_or(0.0)
}

pub fn visible_time_for_current(state: AppState, canvas_width: f64) -> f64 {
    let files = state.files.get_untracked();
    let idx = state.current_file_index.get_untracked();
    let time_res = idx
        .and_then(|i| files.get(i))
        .map(|file| file.spectrogram.time_resolution)
        .unwrap_or(1.0);
    let zoom = state.zoom_level.get_untracked().max(0.001);
    (canvas_width / zoom) * time_res
}

pub fn clamp_scroll_for_current(state: AppState, scroll_secs: f64, canvas_width: f64) -> f64 {
    let visible_time = visible_time_for_current(state, canvas_width);
    let total_duration = effective_total_duration_for_current(state);
    let max_scroll = (total_duration - visible_time).max(0.0);
    scroll_secs.clamp(0.0, max_scroll)
}

pub fn global_time_for_current(state: AppState, local_time_secs: f64) -> f64 {
    timeline_view_for_current(state)
        .map(|timeline| timeline.current_offset_secs + local_time_secs)
        .unwrap_or(local_time_secs)
}

pub fn local_time_for_current(state: AppState, global_time_secs: f64) -> f64 {
    timeline_view_for_current(state)
        .map(|timeline| (global_time_secs - timeline.current_offset_secs).max(0.0))
        .unwrap_or(global_time_secs)
}

pub fn local_scroll_for_current(state: AppState, scroll_secs: f64) -> f64 {
    local_time_for_current(state, scroll_secs)
}

pub fn sync_current_file_to_sequence_scroll(state: AppState) {
    if !state.sequence_mode_enabled.get_untracked() {
        return;
    }
    let Some(file_index) = state.current_file_index.get_untracked() else {
        return;
    };
    let files = state.files.get_untracked();
    let Some(sequence) = sequence_for_file_index(state, &files, file_index) else {
        return;
    };
    let scroll = state.scroll_offset.get_untracked();
    let offsets = sequence.member_offsets_secs();
    let mut target_pos = 0usize;
    for (pos, offset) in offsets.iter().enumerate() {
        if scroll + 1e-9 >= *offset {
            target_pos = pos;
        } else {
            break;
        }
    }
    let target_file_index = sequence.members[target_pos].file_index;
    if Some(target_file_index) != state.current_file_index.get_untracked() {
        state.current_file_index.set(Some(target_file_index));
    }
}
