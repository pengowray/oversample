//! What the user is told about a recording with missing sound.

/// What the user is told about a recording that lacks about `secs` seconds of its
/// sound. `mic_stopped`: the mic had stopped sending sound before the end.
pub(super) fn lost_sound_text(secs: f64, mic_stopped: bool, on_phone: bool) -> String {
    let cause = match (mic_stopped, on_phone) {
        (true, _) => "The mic may have been disconnected.",
        (false, true) => "This can happen when the phone is busy or locked.",
        (false, false) => "This can happen when the computer is busy or asleep.",
    };
    format!("{} {cause}", missing_text(secs))
}

pub(super) fn missing_text(secs: f64) -> String {
    format!("About {secs:.1} s of sound is missing from this recording.")
}

#[cfg(test)]
mod tests {
    use super::lost_sound_text;

    #[test]
    fn missing_sound_is_told_with_its_length_and_likely_cause() {
        assert_eq!(
            lost_sound_text(1.52, false, false),
            "About 1.5 s of sound is missing from this recording. \
             This can happen when the computer is busy or asleep."
        );
        assert_eq!(
            lost_sound_text(0.3, false, true),
            "About 0.3 s of sound is missing from this recording. \
             This can happen when the phone is busy or locked."
        );
        assert_eq!(
            lost_sound_text(12.0, true, false),
            "About 12.0 s of sound is missing from this recording. \
             The mic may have been disconnected."
        );
    }
}
