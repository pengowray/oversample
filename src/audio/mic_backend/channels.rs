//! Which channels of a USB device are recorded, and the message for a cpal or USB mic whose
//! saved choice of channels can't be used.

use oversample_core::audio::channel_labels::ChannelLabels;

/// A channel plan for a USB device with more than 2 channels, with the facts the
/// fallback message needs.
pub(super) struct UsbPlan {
    pub(super) plan: oversample_core::audio::usb_alt::UsbChannelPlan,
    /// Channels in the device's widest input setting.
    pub(super) device_channels: u32,
    /// The rate the device will run at.
    pub(super) rate: u32,
}

/// The device's input settings in the form the alt chooser takes.
pub(super) fn usb_alts(
    dev: &oversample_ipc::plugins::UsbDeviceInfoResult,
) -> Vec<oversample_core::audio::usb_alt::UsbAlt> {
    dev.endpoints
        .iter()
        .filter(|e| e.address & 0x80 != 0)
        .map(|e| oversample_core::audio::usb_alt::UsbAlt {
            interface_number: e.interface_number.max(0) as u32,
            alternate_setting: e.alternate_setting.max(0) as u32,
            channels: e.channels.max(0) as u32,
            subslot_size: e.subslot_size.max(0) as u32,
            is_float: e.is_float,
            sample_rate: e.sample_rate.max(0) as u32,
            max_packet_size: e.max_packet_size.max(0) as u32,
            interval: e.interval.max(0) as u32,
        })
        .collect()
}

/// The setting and channels to stream from a device with more than 2 channels,
/// or `None` to leave the choice to the plugin (2 channels or fewer, or no
/// setting carries channels 1 and 2 at the rate).
pub(super) fn usb_plan_for(
    dev: &oversample_ipc::plugins::UsbDeviceInfoResult,
    pick: &[u32],
    max_sample_rate: u32,
    max_bits: u32,
) -> Option<UsbPlan> {
    use oversample_core::audio::usb_alt::*;
    let alts = usb_alts(dev);
    let device_channels = usb_max_channels(&alts);
    if device_channels <= 2 {
        return None;
    }
    let listed: Vec<u32> = dev.sample_rates.iter().map(|&r| r.max(0) as u32).collect();
    let uac = dev.uac_version.max(0) as u32;
    let rate = usb_target_rate(max_sample_rate, uac, &listed);
    let plan = usb_channel_plan(&alts, uac, pick, rate, max_bits)?;
    Some(UsbPlan {
        plan,
        device_channels,
        rate,
    })
}

/// The channels to keep from a USB stream and whether they stay separate.
/// `picked` is the plan for a device with more than 2 channels: a pair is
/// stereo unless `averaged` (the user picked channels 1 and 2 averaged), one
/// channel mono. Without a plan, the decoder's default applies: a device
/// sending more than 2 channels records channels 1 and 2 in stereo, and a
/// 2-channel device follows the Mono/Stereo setting.
pub(super) fn usb_stream_channels(
    picked: Option<&[u32]>,
    averaged: bool,
    num_channels: i32,
    stereo_requested: bool,
) -> (Vec<u32>, bool) {
    match picked {
        Some(p) => (p.to_vec(), p.len() == 2 && !averaged),
        None => (
            Vec::new(),
            num_channels > 2 || (stereo_requested && num_channels == 2),
        ),
    }
}

/// "Channels 5 and 6" or "Channel 5" for 0-based channels. On a device with
/// named channels: "Input 3 and 4 (USB channels 5 and 6)".
fn channel_names(picked: &[u32], labels: Option<&ChannelLabels>) -> String {
    let numbers = match picked {
        [a, b] => format!("hannels {} and {}", a + 1, b + 1),
        [a] => format!("hannel {}", a + 1),
        _ => return String::new(),
    };
    match labels.and_then(|l| l.pick(picked)) {
        Some(name) => format!("{name} (USB c{numbers})"),
        None => format!("C{numbers}"),
    }
}

/// The status message when the device's saved channel pick can't be used and
/// channels 1 and 2 are used instead. The saved pick is kept for next time.
/// The pick names a channel past `device_channels`, or else it is not
/// available at `rate` (USB devices, whose wider settings may lack a rate).
/// `labels` are the device's channel names, when it is a known device.
pub(super) fn channel_fallback_message(
    saved: &[u32],
    device_channels: u32,
    rate: Option<u32>,
    averaged: bool,
    labels: Option<&ChannelLabels>,
) -> String {
    let saved_names = channel_names(saved, labels);
    let first_pair = match labels.and_then(|l| l.pair(0, 1)) {
        Some(name) => name.to_string(),
        None => "channels 1 and 2".to_string(),
    };
    let used = if averaged {
        format!("Using {first_pair} averaged (mono).")
    } else {
        format!("Using {first_pair} (stereo).")
    };
    match rate {
        Some(rate) if saved.iter().all(|&c| c < device_channels) => format!(
            "{saved_names} not available at {} on this device. {used}",
            crate::format_units::sample_rate_khz(rate)
        ),
        _ => format!(
            "{saved_names} not available: this device has {device_channels} channels. {used}"
        ),
    }
}

#[cfg(test)]
mod usb_channel_tests {
    use super::{channel_fallback_message, usb_stream_channels};
    use oversample_core::audio::channel_labels::{channel_labels, device_channel_labels};

    #[test]
    fn the_fallback_message_says_why_the_pick_is_not_used() {
        assert_eq!(
            channel_fallback_message(&[4, 5], 4, None, false, None),
            "Channels 5 and 6 not available: this device has 4 channels. Using channels 1 and 2 (stereo)."
        );
        assert_eq!(
            channel_fallback_message(&[6], 8, Some(384_000), false, None),
            "Channel 7 not available at 384\u{a0}kHz on this device. Using channels 1 and 2 (stereo)."
        );
        let x8 = channel_labels("Portacapture X8", 8);
        assert_eq!(
            channel_fallback_message(&[4, 5], 8, Some(384_000), false, x8.as_ref()),
            "Input 3 and 4 (USB channels 5 and 6) not available at 384\u{a0}kHz on this device. Using Mix L and R (stereo)."
        );
        // A patched X8 names each input's source.
        let names: Vec<String> = [
            "Mix L",
            "Mix R",
            "Input 1: INT MIC",
            "Input 2: INT MIC",
            "Input 3: EXT MIC",
            "Input 4: EXT MIC",
            "Input 5: LINE IN",
            "Input 6: EXT MIC",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let reported = device_channel_labels(&names, "Portacapture X8", 8);
        assert_eq!(
            channel_fallback_message(&[4, 5], 8, Some(384_000), true, reported.as_ref()),
            "Input 3 and 4: EXT MIC (USB channels 5 and 6) not available at 384\u{a0}kHz on this device. Using Mix L and R averaged (mono)."
        );
    }

    #[test]
    fn a_wide_device_records_its_pick_or_channels_1_and_2_in_stereo() {
        assert_eq!(
            usb_stream_channels(Some(&[4, 5]), false, 8, false),
            (vec![4, 5], true)
        );
        assert_eq!(
            usb_stream_channels(Some(&[0, 1]), false, 8, false),
            (vec![0, 1], true)
        );
        assert_eq!(
            usb_stream_channels(Some(&[6]), false, 8, true),
            (vec![6], false)
        );
        // No plan (the plugin chose the setting): channels 1 and 2 in stereo.
        assert_eq!(usb_stream_channels(None, false, 8, false), (vec![], true));
    }

    #[test]
    fn channels_1_and_2_averaged_record_one_channel() {
        assert_eq!(
            usb_stream_channels(Some(&[0, 1]), true, 8, true),
            (vec![0, 1], false)
        );
    }

    #[test]
    fn one_and_two_channel_devices_follow_the_mono_stereo_setting() {
        assert_eq!(usb_stream_channels(None, false, 2, true), (vec![], true));
        assert_eq!(usb_stream_channels(None, false, 2, false), (vec![], false));
        assert_eq!(usb_stream_channels(None, false, 1, true), (vec![], false));
    }
}
