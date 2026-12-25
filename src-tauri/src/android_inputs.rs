//! Android: the sample rates and channels that the microphone really has.
//!
//! When the app names no microphone, cpal opens Android's default input and
//! lists the same settings for it on every phone: 15 rates up to 192 kHz, and
//! up to 8 channels. Android accepts any of them and converts to it, so the
//! list says nothing about the microphone. The rates and channel counts a
//! microphone really has are in Android's list of input devices. This module
//! finds the input that Android records from there.

use cpal::traits::{DeviceTrait, HostTrait};
use cpal::{DeviceDescription, DeviceType, InterfaceType};

/// How an input is connected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Connection {
    WiredHeadset,
    UsbHeadset,
    Usb,
    BuiltInMic,
    /// Bluetooth, telephony and the rest.
    Other,
}

impl Connection {
    fn of(d: &DeviceDescription) -> Self {
        match (d.interface_type(), d.device_type()) {
            (InterfaceType::Usb, DeviceType::Headset) => Self::UsbHeadset,
            (InterfaceType::Usb, _) => Self::Usb,
            (InterfaceType::BuiltIn, DeviceType::Microphone) => Self::BuiltInMic,
            (InterfaceType::Bluetooth, _) => Self::Other,
            (_, DeviceType::Headset) => Self::WiredHeadset,
            _ => Self::Other,
        }
    }

    /// The order in which Android looks for an input to record from, for the
    /// input preset that cpal's streams have (`getDeviceForInputSource` in
    /// Android's audio policy engine). `None`: only used when named.
    fn default_order(self) -> Option<u8> {
        match self {
            Self::WiredHeadset => Some(0),
            Self::UsbHeadset => Some(1),
            Self::Usb => Some(2),
            Self::BuiltInMic => Some(3),
            Self::Other => None,
        }
    }

    fn is_external_mic(self) -> bool {
        matches!(self, Self::WiredHeadset | Self::UsbHeadset | Self::Usb)
    }
}

/// An input device from Android's list.
#[derive(Clone, Debug)]
struct Input {
    connection: Connection,
    settings: Settings,
}

/// The rates and channel counts cpal lists for a device: sorted, each once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct Settings {
    rates: Vec<u32>,
    channels: Vec<u16>,
}

impl Settings {
    fn of(device: &cpal::Device) -> Self {
        let (mut rates, mut channels): (Vec<u32>, Vec<u16>) = device
            .supported_input_configs()
            .map(|configs| configs.map(|c| (c.max_sample_rate(), c.channels())).unzip())
            .unwrap_or_default();
        rates.sort_unstable();
        rates.dedup();
        channels.sort_unstable();
        channels.dedup();
        Self { rates, channels }
    }
}

/// What to record a device with.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RealInput {
    /// The rate for the Auto sample rate setting.
    pub auto_rate: u32,
    /// The most channels the device has.
    pub max_channels: u16,
}

impl Input {
    fn of(device: &cpal::Device) -> Option<Self> {
        Some(Self {
            connection: Connection::of(&device.description().ok()?),
            settings: Settings::of(device),
        })
    }
}

/// The input that Android records from when the app names none.
fn default_input(inputs: &[Input]) -> Option<&Input> {
    inputs
        .iter()
        .filter(|i| i.connection.default_order().is_some())
        .min_by_key(|i| i.connection.default_order())
}

/// The highest rate and the most channels `input` has.
///
/// `placeholder` is what cpal lists when Android names no rates or no channel
/// counts. Without rates, a USB or wired microphone still gets the highest one
/// in the list, because a lower one could lose ultrasound; any other input gets
/// `standard_rate`, cpal's default (48 kHz). Without channel counts, an input
/// counts as stereo.
fn real_input(input: Option<&Input>, placeholder: &Settings, standard_rate: u32) -> RealInput {
    let external = input.is_some_and(|i| i.connection.is_external_mic());
    let listed = input.map(|i| &i.settings);
    let auto_rate = listed
        .filter(|s| external || s.rates != placeholder.rates)
        .and_then(|s| s.rates.last().copied())
        .unwrap_or(standard_rate);
    let max_channels = listed
        .filter(|s| s.channels != placeholder.channels)
        .and_then(|s| s.channels.last().copied())
        .unwrap_or(2);
    RealInput {
        auto_rate,
        max_channels,
    }
}

/// What to record `device` with. `None` when cpal can't say anything about it.
pub fn recorded_input(host: &cpal::Host, device: &cpal::Device) -> Option<RealInput> {
    let standard_rate = device.default_input_config().ok()?.sample_rate();
    let default_device = host.default_input_device()?;
    let placeholder = Settings::of(&default_device);
    let input = if device.id().ok() == default_device.id().ok() {
        let inputs: Vec<Input> = host
            .input_devices()
            .map(|devices| devices.filter_map(|d| Input::of(&d)).collect())
            .unwrap_or_default();
        default_input(&inputs).cloned()
    } else {
        Input::of(device)
    };
    let real = real_input(input.as_ref(), &placeholder, standard_rate);
    eprintln!("Mic: {real:?} from {input:?}");
    Some(real)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::DeviceDescriptionBuilder;

    /// What cpal lists for the default input, and for an input without rates.
    const ANY_RATE: [u32; 15] = [
        5_512, 8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000,
        88_200, 96_000, 176_400, 192_000,
    ];

    const ANY_CHANNELS: [u16; 5] = [1, 2, 4, 6, 8];

    fn input_with(connection: Connection, rates: &[u32], channels: &[u16]) -> Input {
        Input {
            connection,
            settings: Settings {
                rates: rates.to_vec(),
                channels: channels.to_vec(),
            },
        }
    }

    fn input(connection: Connection, rates: &[u32]) -> Input {
        input_with(connection, rates, &[1, 2])
    }

    fn real(input: Option<&Input>) -> RealInput {
        let placeholder = Settings {
            rates: ANY_RATE.to_vec(),
            channels: ANY_CHANNELS.to_vec(),
        };
        real_input(input, &placeholder, 48_000)
    }

    /// The Auto rate when the app names no microphone.
    fn default_rate(inputs: &[Input]) -> u32 {
        real(default_input(inputs)).auto_rate
    }

    /// The most channels when the app names no microphone.
    fn default_channels(inputs: &[Input]) -> u16 {
        real(default_input(inputs)).max_channels
    }

    /// The inputs of a Pixel 6a: two built-in microphones, telephony and
    /// remote submix, all at 48 kHz.
    fn pixel_6a() -> Vec<Input> {
        vec![
            input(Connection::BuiltInMic, &[48_000]),
            input(Connection::Other, &[48_000]),
            input(Connection::BuiltInMic, &[48_000]),
            input(Connection::Other, &[48_000]),
        ]
    }

    #[test]
    fn a_built_in_mic_gets_its_own_rate() {
        assert_eq!(default_rate(&pixel_6a()), 48_000);
        // A phone whose microphone really has 96 kHz.
        let phone = [input(Connection::BuiltInMic, &[44_100, 48_000, 96_000])];
        assert_eq!(default_rate(&phone), 96_000);
    }

    #[test]
    fn a_built_in_mic_without_listed_rates_gets_the_standard_one() {
        let phone = [input(Connection::BuiltInMic, &ANY_RATE)];
        assert_eq!(default_rate(&phone), 48_000);
        assert_eq!(default_rate(&[]), 48_000);
    }

    #[test]
    fn a_plugged_in_mic_is_used_before_the_built_in_one_at_its_full_rate() {
        for connection in [Connection::Usb, Connection::UsbHeadset] {
            let mut inputs = pixel_6a();
            inputs.push(input(connection, &[192_000, 384_000]));
            assert_eq!(default_rate(&inputs), 384_000);
        }
        // Android records from a wired headset before a USB microphone.
        let mut inputs = pixel_6a();
        inputs.push(input(Connection::Usb, &[384_000]));
        inputs.push(input(Connection::WiredHeadset, &[48_000]));
        assert_eq!(default_rate(&inputs), 48_000);
    }

    #[test]
    fn a_plugged_in_mic_without_listed_rates_gets_the_highest() {
        for connection in [
            Connection::Usb,
            Connection::UsbHeadset,
            Connection::WiredHeadset,
        ] {
            let mut inputs = pixel_6a();
            inputs.push(input(connection, &ANY_RATE));
            assert_eq!(default_rate(&inputs), 192_000);
        }
    }

    #[test]
    fn a_bluetooth_mic_is_used_only_when_named() {
        let headset = input(Connection::Other, &[8_000, 16_000]);
        let mut inputs = pixel_6a();
        inputs.insert(0, headset.clone());
        assert_eq!(default_rate(&inputs), 48_000);
        let named = |i: &Input| real(Some(i)).auto_rate;
        assert_eq!(named(&headset), 16_000);
        assert_eq!(named(&input(Connection::Other, &ANY_RATE)), 48_000);
    }

    #[test]
    fn a_phone_has_the_channels_of_its_own_mic() {
        assert_eq!(default_channels(&pixel_6a()), 2);
        let mono = [input_with(Connection::BuiltInMic, &[48_000], &[1])];
        assert_eq!(default_channels(&mono), 1);
        // Not the 8 channels that cpal lists when it knows nothing.
        let unknown = [input_with(Connection::BuiltInMic, &[48_000], &ANY_CHANNELS)];
        assert_eq!(default_channels(&unknown), 2);
        assert_eq!(default_channels(&[]), 2);
    }

    #[test]
    fn a_usb_interface_keeps_all_its_channels() {
        let mut inputs = pixel_6a();
        inputs.push(input_with(Connection::Usb, &[192_000], &[1, 2, 8]));
        assert_eq!(default_channels(&inputs), 8);
        assert_eq!(default_rate(&inputs), 192_000);
    }

    /// The types are the ones cpal's Android backend gives each kind of input.
    #[test]
    fn connections_follow_cpals_device_types() {
        let of = |interface, device| {
            Connection::of(
                &DeviceDescriptionBuilder::new("Mic")
                    .interface_type(interface)
                    .device_type(device)
                    .build(),
            )
        };
        use DeviceType as D;
        use InterfaceType as I;
        assert_eq!(of(I::BuiltIn, D::Microphone), Connection::BuiltInMic);
        assert_eq!(of(I::Usb, D::Unknown), Connection::Usb);
        assert_eq!(of(I::Usb, D::Headset), Connection::UsbHeadset);
        assert_eq!(of(I::Unknown, D::Headset), Connection::WiredHeadset);
        assert_eq!(of(I::Bluetooth, D::Headset), Connection::Other);
        assert_eq!(of(I::Virtual, D::Virtual), Connection::Other);
    }
}
