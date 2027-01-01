//! What the connected USB device says about itself: its channels, their names and the X8's
//! input report. The answer is kept until the device is unplugged.

use super::channels::usb_alts;
use super::native::{NativeMode, NATIVE_MIC_OPEN};
use crate::state::store_fields::*;
use crate::state::AppState;
use crate::tauri_bridge::tauri_invoke_typed_args;
use leptos::prelude::*;
use std::cell::RefCell;

thread_local! {
    /// The last `getUsbDeviceInfo` answer, by device name. Reused while a USB
    /// stream is open, since the query claims the device's audio interfaces.
    static USB_DEVICE_INFO: RefCell<Option<oversample_ipc::plugins::UsbDeviceInfoResult>> = const { RefCell::new(None) };
}

/// The connected USB device's descriptors (`getUsbDeviceInfo`), also setting
/// `usb_device_channels`. The plugin is asked once per plugged-in device: the
/// query opens the device and claims its audio interfaces, so the answer is
/// kept until the device is unplugged. `None` when the query fails (no
/// permission, or an older plugin).
pub async fn query_usb_device_info(
    state: &AppState,
    device_name: &str,
) -> Option<oversample_ipc::plugins::UsbDeviceInfoResult> {
    let cached = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|d| d.device_name == device_name)
            .cloned()
    });
    if cached.is_some() || NATIVE_MIC_OPEN.with(|o| *o.borrow() == Some(NativeMode::Usb)) {
        return cached;
    }
    let dev = match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbDeviceInfoResult>(
        "plugin:usb-audio|getUsbDeviceInfo",
        &oversample_ipc::plugins::UsbDeviceNameArgs {
            device_name: device_name.to_string(),
        },
    )
    .await
    {
        Ok(d) => d,
        Err(e) => {
            state.log_debug("warn", format!("getUsbDeviceInfo failed: {e}"));
            return None;
        }
    };
    let channels = oversample_core::audio::usb_alt::usb_max_channels(&usb_alts(&dev));
    state.mic.usb_device_channels().set(channels);
    if !dev.channel_names.is_empty() {
        state.log_debug(
            "info",
            format!("USB channel names: {}", dev.channel_names.join(", ")),
        );
    }
    state.mic.usb_channel_names().set(dev.channel_names.clone());
    let report = dev.x8_report.as_deref().and_then(|bytes| {
        match oversample_core::audio::x8_report::parse_x8_report(bytes) {
            Ok(r) => {
                state.log_debug("info", format!("X8 input report: {r:?}"));
                Some(r)
            }
            Err(e) => {
                state.log_debug("warn", format!("X8 input report not read: {e:?}"));
                None
            }
        }
    });
    state.mic.usb_x8_report().set(report);
    USB_DEVICE_INFO.with(|c| *c.borrow_mut() = Some(dev.clone()));
    Some(dev)
}

/// Ask the connected USB device again for its channel names and, on a patched
/// X8, its input report, and show them if they changed. They change when the
/// user changes an input's source or phantom power on the device. Called when
/// the mic menu opens its Channels row. Unlike `query_usb_device_info` this
/// claims no interface, so it also runs while the device is streaming.
///
/// Nothing is asked of a device that gave neither names nor a report when it
/// was plugged in, so a stock X8 and other devices never get these requests
/// again. A reply with a different number of names, or without a report, is a
/// failed read: what is shown stays.
pub async fn refresh_usb_input_state(state: &AppState) {
    let Some(device_name) = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .filter(|d| !d.channel_names.is_empty() || d.x8_report.is_some())
            .map(|d| d.device_name.clone())
    }) else {
        return;
    };
    let fresh = match tauri_invoke_typed_args::<_, oversample_ipc::plugins::UsbInputStateResult>(
        "plugin:usb-audio|getUsbInputState",
        &oversample_ipc::plugins::UsbDeviceNameArgs {
            device_name: device_name.clone(),
        },
    )
    .await
    {
        Ok(s) => s,
        Err(e) => {
            state.log_debug("warn", format!("getUsbInputState failed: {e}"));
            return;
        }
    };
    // The device may have been unplugged, or another plugged in, meanwhile.
    let changed = USB_DEVICE_INFO.with(|c| {
        let mut c = c.borrow_mut();
        let dev = c.as_mut().filter(|d| d.device_name == device_name)?;
        let mut names = None;
        if fresh.channel_names.len() == dev.channel_names.len()
            && fresh.channel_names != dev.channel_names
        {
            dev.channel_names = fresh.channel_names.clone();
            names = Some(fresh.channel_names);
        }
        let mut report = None;
        if fresh.x8_report.is_some() && fresh.x8_report != dev.x8_report {
            dev.x8_report = fresh.x8_report.clone();
            report = fresh.x8_report;
        }
        Some((names, report))
    });
    let Some((names, report)) = changed else {
        return;
    };
    if let Some(names) = names {
        state.log_debug(
            "info",
            format!("USB channel names now: {}", names.join(", ")),
        );
        state.mic.usb_channel_names().set(names);
    }
    if let Some(Ok(r)) = report
        .as_deref()
        .map(oversample_core::audio::x8_report::parse_x8_report)
    {
        state.log_debug("info", format!("X8 input report now: {r:?}"));
        state.mic.usb_x8_report().set(Some(r));
    }
}

/// Forget the descriptors of the USB device at `device_name`, which was unplugged. Those
/// of another device stay.
pub fn forget_usb_device_info(state: &AppState, device_name: &str) {
    let is_other = USB_DEVICE_INFO.with(|c| {
        c.borrow()
            .as_ref()
            .is_some_and(|d| !device_name.is_empty() && d.device_name != device_name)
    });
    if is_other {
        return;
    }
    USB_DEVICE_INFO.with(|c| *c.borrow_mut() = None);
    state.mic.usb_device_channels().set(0);
    state.mic.usb_channel_names().set(Vec::new());
    state.mic.usb_x8_report().set(None);
}
