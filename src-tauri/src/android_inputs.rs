//! Android: the sample rate that the Auto setting records at.
//!
//! When the app names no microphone, cpal opens Android's default input and
//! lists the same 15 rates for it on every phone, up to 192 kHz. Android
//! accepts any of them and converts to it, so the highest one says nothing
//! about the microphone. The rates a microphone really has are in Android's
//! list of input devices. This module finds the input that Android records
//! from and takes its highest rate.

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
    /// Sorted, each rate once.
    rates: Vec<u32>,
}

impl Input {
    fn of(device: &cpal::Device) -> Option<Self> {
        Some(Self {
            connection: Connection::of(&device.description().ok()?),
            rates: rates_of(device),
        })
    }
}

fn rates_of(device: &cpal::Device) -> Vec<u32> {
    let mut rates: Vec<u32> = device
        .supported_input_configs()
        .map(|configs| configs.map(|c| c.max_sample_rate()).collect())
        .unwrap_or_default();
    rates.sort_unstable();
    rates.dedup();
    rates
}

/// The input that Android records from when the app names none.
fn default_input(inputs: &[Input]) -> Option<&Input> {
    inputs
        .iter()
        .filter(|i| i.connection.default_order().is_some())
        .min_by_key(|i| i.connection.default_order())
}

/// The highest rate `input` has.
///
/// `placeholder` is the list cpal gives when Android names no rates. With it, a
/// USB or wired microphone still gets the highest rate, because a lower one
/// could lose ultrasound; any other input gets `standard`, cpal's default rate
/// (48 kHz).
fn highest_real_rate(input: Option<&Input>, placeholder: &[u32], standard: u32) -> u32 {
    let Some(input) = input else {
        return standard;
    };
    if input.rates == placeholder && !input.connection.is_external_mic() {
        return standard;
    }
    input.rates.last().copied().unwrap_or(standard)
}

/// The rate to record `device` at when the sample rate setting is Auto.
/// `None` when cpal can't say anything about the device.
pub fn auto_rate(host: &cpal::Host, device: &cpal::Device) -> Option<u32> {
    let standard = device.default_input_config().ok()?.sample_rate();
    let default_device = host.default_input_device()?;
    let placeholder = rates_of(&default_device);
    let input = if device.id().ok() == default_device.id().ok() {
        let inputs: Vec<Input> = host
            .input_devices()
            .map(|devices| devices.filter_map(|d| Input::of(&d)).collect())
            .unwrap_or_default();
        default_input(&inputs).cloned()
    } else {
        Input::of(device)
    };
    let rate = highest_real_rate(input.as_ref(), &placeholder, standard);
    eprintln!("Mic auto rate: {rate}Hz from {input:?}");
    Some(rate)
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpal::DeviceDescriptionBuilder;

    /// What cpal lists for the default input, and for an input without rates.
    const PLACEHOLDER: [u32; 15] = [
        5_512, 8_000, 11_025, 12_000, 16_000, 22_050, 24_000, 32_000, 44_100, 48_000, 64_000,
        88_200, 96_000, 176_400, 192_000,
    ];

    fn input(connection: Connection, rates: &[u32]) -> Input {
        Input {
            connection,
            rates: rates.to_vec(),
        }
    }

    /// The Auto rate when the app names no microphone.
    fn default_rate(inputs: &[Input]) -> u32 {
        highest_real_rate(default_input(inputs), &PLACEHOLDER, 48_000)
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
        let phone = [input(Connection::BuiltInMic, &PLACEHOLDER)];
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
            inputs.push(input(connection, &PLACEHOLDER));
            assert_eq!(default_rate(&inputs), 192_000);
        }
    }

    #[test]
    fn a_bluetooth_mic_is_used_only_when_named() {
        let headset = input(Connection::Other, &[8_000, 16_000]);
        let mut inputs = pixel_6a();
        inputs.insert(0, headset.clone());
        assert_eq!(default_rate(&inputs), 48_000);
        let named = |i: &Input| highest_real_rate(Some(i), &PLACEHOLDER, 48_000);
        assert_eq!(named(&headset), 16_000);
        assert_eq!(named(&input(Connection::Other, &PLACEHOLDER)), 48_000);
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
