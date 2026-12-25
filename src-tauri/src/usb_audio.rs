// SPDX-License-Identifier: MIT OR Apache-2.0
//
// Portions of this file are derived from batgizmo (nativeusb.cpp)
// Copyright (c) 2025 John Mears — MIT License
// https://github.com/jmears63/batgizmo-app-public
//
//! Raw USB isochronous audio streaming for Android.
//!
//! Uses Linux's usbdevice_fs ioctl interface to perform isochronous transfers
//! directly on a USB file descriptor obtained from Android's UsbDeviceConnection.
//! This bypasses Android's audio framework (Oboe/AAudio) which caps at ~192 kHz,
//! enabling sample rates up to 384 kHz (or 500 kHz if hardware supports it).
//!
//! Architecture modeled after batgizmo's nativeusb.cpp.

use crate::recording::{NativeSampleFormat, RecordingBuffer};
pub use oversample_ipc::plugins::UsbStartStreamArgs;
use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

// ── Shared types (all platforms) ────────────────────────────────────────

#[allow(dead_code)]
pub struct UsbStreamState {
    pub cancel_flag: Arc<AtomicBool>,
    pub is_recording: Arc<AtomicBool>,
    pub is_streaming: Arc<AtomicBool>,
    /// Samples in the stream's own format (see [`usb_sample_format`]), with the
    /// same pre-roll ring, recovery flushing and WAV encoding as the cpal mic.
    pub buffer: Arc<Mutex<RecordingBuffer>>,
    pub format: NativeSampleFormat,
    pub sample_rate: u32,
    pub device_name: String,
    pub uac_version: u32, // 1 or 2, from USB Audio Class descriptor
    /// Crash-recovery writer. Active between `usb_start_recording` and
    /// `stop_recording`; shared with the emitter thread for streaming
    /// flushes.
    pub recovery: crate::recovery::RecoveryHandle,
}

#[derive(Serialize)]
pub struct UsbStreamInfo {
    pub sample_rate: u32,
    pub device_name: String,
}

#[derive(Serialize)]
pub struct UsbStreamStatus {
    pub is_open: bool,
    pub is_streaming: bool,
    pub samples_recorded: usize,
    pub sample_rate: u32,
}

// ── Cross-platform functions ────────────────────────────────────────────

pub fn stop_usb_stream(state: &UsbStreamState) {
    state.cancel_flag.store(true, Ordering::Relaxed);
}

/// Waits until the streaming thread of a stopped stream has ended, so that the
/// connection can be closed. The thread looks at the flag after each URB (about 25
/// ms), or after 1 s when the mic sends nothing.
pub fn wait_for_end(is_streaming: &AtomicBool) {
    const STEP: std::time::Duration = std::time::Duration::from_millis(5);
    for _ in 0..300 {
        if !is_streaming.load(Ordering::Relaxed) {
            return;
        }
        std::thread::sleep(STEP);
    }
    eprintln!("USB stream: the streaming thread has not ended");
}

/// The format a USB stream is stored and recorded in, from the bytes per sample
/// in a packet (UAC1 bSubframeSize, UAC2 bSubSlotSize) and whether the
/// descriptor says IEEE float. Any size other than 3 or 4 is taken as 2 bytes,
/// as before. Float counts only with 4-byte samples.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn usb_sample_format(sample_bytes: u32, is_float: bool) -> NativeSampleFormat {
    match sample_bytes {
        4 if is_float => NativeSampleFormat::F32,
        4 => NativeSampleFormat::I32,
        3 => NativeSampleFormat::I24,
        _ => NativeSampleFormat::I16,
    }
}

/// The GUANO mic fields for a recording from this stream: interface, name and
/// make.
pub fn guano_mic_fields(
    state: &UsbStreamState,
) -> (Option<String>, Option<String>, Option<String>) {
    let name = state.device_name.to_lowercase();
    let interface = if name.contains("echo meter") || name.contains("emt2") {
        "USB (EMT2)"
    } else {
        match state.uac_version {
            2 => "USB (UAC2)",
            1 => "USB (UAC1)",
            _ => "USB (UAC)",
        }
    };
    (
        Some(interface.to_string()),
        Some(state.device_name.clone()),
        None,
    )
}

pub fn get_usb_status(state: &UsbStreamState) -> UsbStreamStatus {
    let buf = state.buffer.lock().unwrap();
    UsbStreamStatus {
        is_open: true,
        is_streaming: state.is_streaming.load(Ordering::Relaxed),
        samples_recorded: buf.total_samples,
        sample_rate: state.sample_rate,
    }
}

/// The mean of one frame's samples, for a mono mix.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
trait MixSample: Copy {
    fn mean(samples: impl Iterator<Item = Self>, count: usize) -> Self;
}

impl MixSample for i16 {
    // Rounds down, so a 16-bit stereo device mixed to mono gives the same
    // samples as before full-resolution decoding.
    fn mean(samples: impl Iterator<Item = Self>, count: usize) -> Self {
        samples.map(i64::from).sum::<i64>().div_euclid(count as i64) as i16
    }
}

impl MixSample for i32 {
    fn mean(samples: impl Iterator<Item = Self>, count: usize) -> Self {
        samples.map(i64::from).sum::<i64>().div_euclid(count as i64) as i32
    }
}

impl MixSample for f32 {
    fn mean(samples: impl Iterator<Item = Self>, count: usize) -> Self {
        samples.sum::<f32>() / count as f32
    }
}

/// Appends the whole frames in `bytes` to `out`: the `pick` channels of each
/// frame when `keep_channels` is true, otherwise one mono mix of them per frame.
/// A partial frame at the end is dropped.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
fn decode_frames<T: MixSample>(
    bytes: &[u8],
    sample_bytes: usize,
    channels: usize,
    pick: &[usize],
    keep_channels: bool,
    read: fn(&[u8]) -> T,
    out: &mut Vec<T>,
) {
    for frame in bytes.chunks_exact(sample_bytes * channels) {
        let samples = pick
            .iter()
            .map(|&c| read(&frame[c * sample_bytes..(c + 1) * sample_bytes]));
        if keep_channels {
            out.extend(samples);
        } else {
            out.push(T::mean(samples, pick.len()));
        }
    }
}

/// One packet of a finished USB transfer (URB).
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
#[derive(Clone, Copy)]
pub(crate) struct UsbPacket {
    /// The room it had in the transfer's buffer.
    pub length: usize,
    /// The bytes that arrived.
    pub actual_length: usize,
    /// 0, or an error number from the kernel: a bus error, or a packet that the
    /// phone did not ask for in time.
    pub status: i32,
}

/// The packets that arrived without an error since the stream opened, for the
/// number of frames that one has on average.
#[derive(Default)]
struct WholePackets {
    packets: u64,
    frames: u64,
}

/// Turns the packets of one USB stream into samples in its own format, without
/// losing resolution. 3-byte samples go in the top 24 bits of an i32, as cpal
/// gives 24-bit audio, so they are written as 24-bit WAV and shown at the right
/// level. Float samples are kept as sent, including values past ±1.0.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub(crate) struct UsbDecoder {
    format: NativeSampleFormat,
    /// Channels in each frame the device sends.
    channels: usize,
    /// The channels kept from each frame (0-based), 1 or 2 of them.
    pick: Vec<usize>,
    /// Keep the picked channels separate, rather than one mono mix of them.
    keep_channels: bool,
    i16s: Vec<i16>,
    i32s: Vec<i32>,
    f32s: Vec<f32>,
    whole: WholePackets,
    /// Frames that failed packets lack, since samples were last pushed. When all
    /// packets of a transfer fail, the next one brings them.
    failed_frames: f64,
}

#[cfg_attr(not(target_os = "android"), allow(dead_code))]
impl UsbDecoder {
    /// `pick` lists the channels to keep (0-based). Empty, or naming a channel
    /// the frame does not have, means the default: channel 1 on a 1-channel
    /// device, otherwise channels 1 and 2. One picked channel is mono. Two are
    /// kept separate when `stereo` is true, otherwise mixed to mono.
    pub(crate) fn new(
        format: NativeSampleFormat,
        channels: usize,
        pick: &[usize],
        stereo: bool,
    ) -> Self {
        let channels = channels.max(1);
        let valid = !pick.is_empty() && pick.len() <= 2 && pick.iter().all(|&c| c < channels);
        let pick: Vec<usize> = if valid {
            pick.to_vec()
        } else if channels == 1 {
            vec![0]
        } else {
            vec![0, 1]
        };
        Self {
            format,
            channels,
            keep_channels: pick.len() == 1 || stereo,
            pick,
            i16s: Vec::new(),
            i32s: Vec::new(),
            f32s: Vec::new(),
            whole: WholePackets::default(),
            failed_frames: 0.0,
        }
    }

    /// True when 16-bit frames are mixed to mono: the mix is stored as
    /// top-aligned i32 (I24), keeping its half steps.
    fn mixes_i16(&self) -> bool {
        self.format == NativeSampleFormat::I16 && !self.keep_channels
    }

    /// The format the recording buffer stores: the stream's, except that a
    /// 16-bit mono mix is stored as I24.
    pub(crate) fn storage_format(&self) -> NativeSampleFormat {
        if self.mixes_i16() {
            NativeSampleFormat::I24
        } else {
            self.format
        }
    }

    /// Channels stored per frame: 1, or 2 for a stereo stream.
    pub(crate) fn stored_channels(&self) -> u16 {
        if self.keep_channels {
            self.pick.len() as u16
        } else {
            1
        }
    }

    pub(crate) fn clear(&mut self) {
        self.i16s.clear();
        self.i32s.clear();
        self.f32s.clear();
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.i16s.is_empty() && self.i32s.is_empty() && self.f32s.is_empty()
    }

    /// Decodes the packets of a transfer, whose data is in `buffer`, and works out
    /// how many frames the failed ones lack.
    pub(crate) fn decode_packets(
        &mut self,
        buffer: &[u8],
        packets: impl Iterator<Item = UsbPacket>,
    ) {
        let sample_bytes = usize::from(self.format.bits_per_sample() / 8);
        let mut start = 0;
        for packet in packets {
            let bytes = buffer
                .get(start..start + packet.actual_length)
                .unwrap_or_default();
            self.decode(bytes);
            start += packet.length;

            let frames = (bytes.len() / (sample_bytes * self.channels)) as u64;
            if packet.status == 0 {
                // A mic can send empty packets before its first sound.
                if frames > 0 || self.whole.frames > 0 {
                    self.whole.packets += 1;
                    self.whole.frames += frames;
                }
            } else if self.whole.packets > 0 {
                let usual = self.whole.frames as f64 / self.whole.packets as f64;
                self.failed_frames += (usual - frames as f64).max(0.0);
            }
        }
    }

    /// Decode one packet (little-endian samples, channels interleaved).
    pub(crate) fn decode(&mut self, bytes: &[u8]) {
        let (ch, pick, keep) = (self.channels, &self.pick, self.keep_channels);
        if self.mixes_i16() {
            for frame in bytes.chunks_exact(2 * ch) {
                let samples: Vec<i16> = pick
                    .iter()
                    .map(|&c| i16::from_le_bytes([frame[2 * c], frame[2 * c + 1]]))
                    .collect();
                self.i32s
                    .push(crate::recording::mix_i16_top_aligned(&samples));
            }
            return;
        }
        match self.format {
            NativeSampleFormat::I16 => decode_frames(
                bytes,
                2,
                ch,
                pick,
                keep,
                |b| i16::from_le_bytes([b[0], b[1]]),
                &mut self.i16s,
            ),
            NativeSampleFormat::I24 => decode_frames(
                bytes,
                3,
                ch,
                pick,
                keep,
                |b| i32::from_le_bytes([0, b[0], b[1], b[2]]),
                &mut self.i32s,
            ),
            NativeSampleFormat::I32 => decode_frames(
                bytes,
                4,
                ch,
                pick,
                keep,
                |b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                &mut self.i32s,
            ),
            NativeSampleFormat::F32 => decode_frames(
                bytes,
                4,
                ch,
                pick,
                keep,
                |b| f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                &mut self.f32s,
            ),
        }
    }

    /// Hand the decoded samples to the recording (or the pre-roll ring) and the
    /// live display.
    pub(crate) fn push_to(&mut self, buf: &mut RecordingBuffer, recording: bool) {
        let failed_frames = std::mem::take(&mut self.failed_frames);
        if recording {
            buf.loss.failed(failed_frames);
        }
        if self.mixes_i16() {
            buf.note_i32_bits(&self.i32s);
            buf.push_i32(&self.i32s, recording);
            return;
        }
        match self.format {
            NativeSampleFormat::I16 => buf.push_i16(&self.i16s, recording),
            NativeSampleFormat::I24 => buf.push_i32(&self.i32s, recording),
            NativeSampleFormat::I32 => {
                // A 4-byte slot often carries 24-bit audio; detection lets the
                // recording be written at 24 bits. (A mono mix can add one low
                // bit, which only makes detection keep more bits.)
                buf.note_i32_bits(&self.i32s);
                buf.push_i32(&self.i32s, recording)
            }
            NativeSampleFormat::F32 => {
                buf.note_f32_bits(&self.f32s);
                buf.push_f32(&self.f32s, recording)
            }
        }
    }
}

// ── Android isochronous streaming ───────────────────────────────────────

#[cfg(target_os = "android")]
pub fn start_usb_stream(
    args: UsbStartStreamArgs,
    app: tauri::AppHandle,
) -> Result<UsbStreamState, String> {
    let UsbStartStreamArgs {
        fd,
        endpoint_address,
        max_packet_size,
        sample_rate,
        num_channels,
        channels,
        stereo,
        device_name,
        interface_number,
        alternate_setting,
        uac_version,
        subslot_size: sample_bytes,
        is_float,
    } = args;
    let cancel_flag = Arc::new(AtomicBool::new(false));
    let is_streaming = Arc::new(AtomicBool::new(false));
    let is_recording = Arc::new(AtomicBool::new(false));
    let format = usb_sample_format(sample_bytes, is_float);
    let pick: Vec<usize> = channels.iter().map(|&c| c as usize).collect();
    let decoder = UsbDecoder::new(format, num_channels as usize, &pick, stereo);
    let buffer = Arc::new(Mutex::new(RecordingBuffer::new(
        decoder.storage_format(),
        sample_rate,
        decoder.stored_channels(),
    )));
    eprintln!(
        "USB stream: {} ch, keeping {:?}, {} bytes per sample, stored as {:?}",
        num_channels,
        channels,
        sample_bytes,
        decoder.storage_format()
    );

    let cancel = cancel_flag.clone();
    let streaming = is_streaming.clone();
    let recording = is_recording.clone();
    let buf = buffer.clone();

    // Channel to wait for the isochronous thread to confirm streaming has started
    let (startup_tx, startup_rx) = std::sync::mpsc::sync_channel::<Result<(), String>>(1);

    let app_for_thread = app.clone();
    let cancel_for_emit = cancel_flag.clone();
    std::thread::spawn(move || {
        let result = isochronous::run_isochronous_loop(
            fd,
            endpoint_address,
            max_packet_size,
            decoder,
            interface_number,
            alternate_setting,
            &cancel,
            &streaming,
            &recording,
            &buf,
            startup_tx,
        );

        streaming.store(false, Ordering::Relaxed);
        // Also signal the emitter thread to stop. The flag was already set if
        // the app closed the stream.
        let closed = cancel_for_emit.swap(true, Ordering::Relaxed);

        // Emit frontend event if stream ended unexpectedly (not by explicit cancel)
        use tauri::Emitter;
        match result {
            _ if closed => eprintln!("USB stream closed: {:?}", result),
            Ok(()) => {
                eprintln!("USB stream ended normally");
                // Normal end without cancel means disconnect
                let _ = app_for_thread.emit("usb-stream-error", "USB device disconnected");
            }
            Err(e) => {
                eprintln!("USB stream error: {}", e);
                let _ =
                    app_for_thread.emit("usb-stream-error", &format!("USB stream error: {}", e));
            }
        }
    });

    // Wait for the isochronous thread to confirm data is flowing
    match startup_rx.recv_timeout(std::time::Duration::from_secs(5)) {
        Ok(Ok(())) => { /* streaming started successfully */ }
        Ok(Err(e)) => return Err(format!("USB stream failed to start: {}", e)),
        Err(_) => {
            return Err("USB stream startup timeout (5s) — device may not be sending data".into())
        }
    }

    // Start emitter for streaming audio chunks to the frontend (also does
    // best-effort crash-recovery flushes when a writer is installed).
    let recovery = crate::recovery::RecoveryHandle::default();
    crate::recording::start_emitter(buffer.clone(), cancel_flag.clone(), recovery.clone());

    Ok(UsbStreamState {
        cancel_flag,
        is_recording,
        buffer,
        format,
        sample_rate,
        is_streaming,
        device_name,
        uac_version,
        recovery,
    })
}

#[cfg(not(target_os = "android"))]
pub fn start_usb_stream(
    _args: UsbStartStreamArgs,
    _app: tauri::AppHandle,
) -> Result<UsbStreamState, String> {
    Err("USB audio streaming is only supported on Android".into())
}

// ── Linux USB isochronous implementation (Android only) ─────────────────

#[cfg(target_os = "android")]
mod isochronous {
    use super::{RecordingBuffer, UsbDecoder, UsbPacket};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};

    // ioctl direction bits
    const _IOC_WRITE: u32 = 1;
    const _IOC_READ: u32 = 2;
    const _IOC_NRBITS: u32 = 8;
    const _IOC_TYPEBITS: u32 = 8;
    const _IOC_SIZEBITS: u32 = 14;
    const _IOC_NRSHIFT: u32 = 0;
    const _IOC_TYPESHIFT: u32 = _IOC_NRSHIFT + _IOC_NRBITS;
    const _IOC_SIZESHIFT: u32 = _IOC_TYPESHIFT + _IOC_TYPEBITS;
    const _IOC_DIRSHIFT: u32 = _IOC_SIZESHIFT + _IOC_SIZEBITS;

    const fn _ioc(dir: u32, ty: u32, nr: u32, size: u32) -> u32 {
        (dir << _IOC_DIRSHIFT)
            | (ty << _IOC_TYPESHIFT)
            | (nr << _IOC_NRSHIFT)
            | (size << _IOC_SIZESHIFT)
    }

    const fn _ior(ty: u32, nr: u32, size: u32) -> u32 {
        _ioc(_IOC_READ, ty, nr, size)
    }

    const fn _iow(ty: u32, nr: u32, size: u32) -> u32 {
        _ioc(_IOC_WRITE, ty, nr, size)
    }

    const USBDEVFS_MAGIC: u32 = b'U' as u32;

    const USBDEVFS_SUBMITURB: u32 = _ior(
        USBDEVFS_MAGIC,
        10,
        std::mem::size_of::<UsbdevfsUrb>() as u32,
    );
    const USBDEVFS_DISCARDURB: u32 = _ioc(0, USBDEVFS_MAGIC, 11, 0);
    const USBDEVFS_REAPURB: u32 = _iow(
        USBDEVFS_MAGIC,
        12,
        std::mem::size_of::<*mut std::ffi::c_void>() as u32,
    );
    const USBDEVFS_REAPURBNDELAY: u32 = _iow(
        USBDEVFS_MAGIC,
        13,
        std::mem::size_of::<*mut std::ffi::c_void>() as u32,
    );
    const USBDEVFS_CLAIMINTERFACE: u32 =
        _ior(USBDEVFS_MAGIC, 15, std::mem::size_of::<u32>() as u32);
    const USBDEVFS_SETINTERFACE: u32 = _ior(
        USBDEVFS_MAGIC,
        4,
        std::mem::size_of::<UsbdevfsSetinterface>() as u32,
    );

    const USBDEVFS_URB_TYPE_ISO: u8 = 0;
    const USBDEVFS_URB_ISO_ASAP: u32 = 0x02;

    #[repr(C)]
    struct UsbdevfsSetinterface {
        interface: u32,
        altsetting: u32,
    }

    #[repr(C)]
    #[derive(Clone)]
    struct UsbdevfsIsoPacketDesc {
        length: u32,
        actual_length: u32,
        status: u32,
    }

    #[repr(C)]
    struct UsbdevfsUrb {
        urb_type: u8,
        endpoint: u8,
        status: i32,
        flags: u32,
        buffer: *mut u8,
        buffer_length: i32,
        actual_length: i32,
        start_frame: i32,
        number_of_packets: i32,
        error_count: i32,
        signr: u32,
        usercontext: *mut std::ffi::c_void,
    }

    const MAX_CHANNELS: usize = 2;
    const MAX_SAMPLES_PER_FRAME: usize = 501; // 500 kHz = 500 samples/ms + slack
    const URBS_TO_JUGGLE: usize = 10;
    const PACKETS_PER_URB: usize = 25; // 25ms worth of USB frames
    const MAX_DATA_POINTS_PER_URB: usize = MAX_SAMPLES_PER_FRAME * MAX_CHANNELS * PACKETS_PER_URB;

    #[repr(C)]
    struct UrbWithPackets {
        urb: UsbdevfsUrb,
        packet_desc: [UsbdevfsIsoPacketDesc; PACKETS_PER_URB],
    }

    pub fn run_isochronous_loop(
        fd: i32,
        endpoint_address: u32,
        max_packet_size: u32,
        mut decoder: UsbDecoder,
        interface_number: u32,
        alternate_setting: u32,
        cancel: &AtomicBool,
        is_streaming: &AtomicBool,
        is_recording: &AtomicBool,
        buffer: &Arc<Mutex<RecordingBuffer>>,
        startup_tx: std::sync::mpsc::SyncSender<Result<(), String>>,
    ) -> Result<(), String> {
        // Ensure the interface is claimed and alternate setting is active from the
        // kernel's perspective. The Kotlin side should have already done this via
        // connection.setInterface(), but we do it again here as a safety net.
        // CLAIMINTERFACE: claim the audio streaming interface (may already be claimed)
        let mut iface_num = interface_number;
        let ret = unsafe {
            libc::ioctl(
                fd,
                USBDEVFS_CLAIMINTERFACE as libc::c_int,
                &mut iface_num as *mut u32,
            )
        };
        if ret != 0 {
            let err = std::io::Error::last_os_error();
            // EBUSY means already claimed — that's fine
            if err.raw_os_error() != Some(libc::EBUSY) {
                eprintln!(
                    "USBDEVFS_CLAIMINTERFACE({}) warning: {}",
                    interface_number, err
                );
            }
        }

        // SETINTERFACE: activate the correct alternate setting so the
        // isochronous endpoint becomes visible to the kernel
        if alternate_setting > 0 {
            let mut setif = UsbdevfsSetinterface {
                interface: interface_number,
                altsetting: alternate_setting,
            };
            let ret = unsafe {
                libc::ioctl(
                    fd,
                    USBDEVFS_SETINTERFACE as libc::c_int,
                    &mut setif as *mut UsbdevfsSetinterface,
                )
            };
            if ret != 0 {
                let err = std::io::Error::last_os_error();
                let msg = format!(
                    "USBDEVFS_SETINTERFACE(iface={}, alt={}) failed: {}",
                    interface_number, alternate_setting, err
                );
                let _ = startup_tx.send(Err(msg.clone()));
                return Err(msg);
            }
            eprintln!(
                "USBDEVFS_SETINTERFACE iface={} alt={} OK",
                interface_number, alternate_setting
            );
        }

        let requested_bytes_per_frame = max_packet_size as usize;
        // Room for every packet at its requested size: 3- and 4-byte samples
        // need more than the 2 bytes per data point the minimum allows for.
        let urb_buffer_bytes =
            (MAX_DATA_POINTS_PER_URB * 2).max(PACKETS_PER_URB * requested_bytes_per_frame);

        let mut audio_buffers: Vec<Vec<u8>> = (0..URBS_TO_JUGGLE)
            .map(|_| vec![0u8; urb_buffer_bytes])
            .collect();

        let mut urbs: Vec<Box<UrbWithPackets>> = (0..URBS_TO_JUGGLE)
            .map(|i| {
                let mut urb_box = Box::new(UrbWithPackets {
                    urb: UsbdevfsUrb {
                        urb_type: USBDEVFS_URB_TYPE_ISO,
                        endpoint: (endpoint_address | 0x80) as u8,
                        status: 0,
                        flags: USBDEVFS_URB_ISO_ASAP,
                        buffer: audio_buffers[i].as_mut_ptr(),
                        buffer_length: urb_buffer_bytes as i32,
                        actual_length: 0,
                        start_frame: 0,
                        number_of_packets: PACKETS_PER_URB as i32,
                        error_count: 0,
                        signr: 0,
                        usercontext: std::ptr::null_mut(),
                    },
                    packet_desc: std::array::from_fn(|_| UsbdevfsIsoPacketDesc {
                        length: requested_bytes_per_frame as u32,
                        actual_length: 0,
                        status: 0,
                    }),
                });
                urb_box.urb.usercontext =
                    &*urb_box as *const UrbWithPackets as *mut std::ffi::c_void;
                urb_box
            })
            .collect();

        for (i, urb) in urbs.iter_mut().enumerate() {
            urb.urb.buffer = audio_buffers[i].as_mut_ptr();
        }

        // Submit all URBs
        for urb in &urbs {
            let ret = unsafe {
                libc::ioctl(
                    fd,
                    USBDEVFS_SUBMITURB as libc::c_int,
                    &urb.urb as *const UsbdevfsUrb,
                )
            };
            if ret != 0 {
                let err = std::io::Error::last_os_error();
                let msg = format!("USBDEVFS_SUBMITURB failed: {}", err);
                let _ = startup_tx.send(Err(msg.clone()));
                return Err(msg);
            }
        }

        let mut balls_in_air = URBS_TO_JUGGLE;
        let mut startup_signaled = false;

        // EMT2 workaround: retry on poll timeout instead of failing immediately.
        // Wildlife Acoustics EMT2 can send oversized USB packets that cause the
        // isochronous transfer to hang. Discarding URBs and resubmitting recovers.
        // See batgizmo nativeusb.cpp lines 337-367 and UsbService.kt lines 1152-1173.
        const MAX_TIMEOUT_RETRIES: u32 = 3;
        let mut timeout_retries: u32 = 0;

        // Main juggling loop
        while !cancel.load(Ordering::Relaxed) {
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN | libc::POLLOUT,
                revents: 0,
            };

            let poll_ret = unsafe { libc::poll(&mut pfd, 1, 1000) };
            if poll_ret <= 0 {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                timeout_retries += 1;
                if timeout_retries > MAX_TIMEOUT_RETRIES {
                    discard_urbs(fd, &urbs);
                    let msg = format!(
                        "USB stream poll timeout after {} retries — device may have disconnected",
                        MAX_TIMEOUT_RETRIES
                    );
                    if !startup_signaled {
                        let _ = startup_tx.send(Err(msg.clone()));
                    }
                    return Err(msg);
                }
                eprintln!(
                    "USB poll timeout ({}/{}), discarding URBs and retrying (EMT2-style recovery)...",
                    timeout_retries, MAX_TIMEOUT_RETRIES
                );
                discard_urbs(fd, &urbs);
                // Resubmit all URBs with fresh packet descriptors
                balls_in_air = 0;
                for urb in &mut urbs {
                    // Reset packet descriptors to requested sizes
                    for packet in &mut urb.packet_desc {
                        packet.length = requested_bytes_per_frame as u32;
                        packet.actual_length = 0;
                        packet.status = 0;
                    }
                    urb.urb.status = 0;
                    urb.urb.actual_length = 0;
                    urb.urb.error_count = 0;
                    let ret = unsafe {
                        libc::ioctl(
                            fd,
                            USBDEVFS_SUBMITURB as libc::c_int,
                            &urb.urb as *const UsbdevfsUrb,
                        )
                    };
                    if ret == 0 {
                        balls_in_air += 1;
                    } else {
                        let err = std::io::Error::last_os_error();
                        if err.raw_os_error() == Some(libc::ENODEV) {
                            let msg = "USB device disconnected during timeout recovery".to_string();
                            if !startup_signaled {
                                let _ = startup_tx.send(Err(msg.clone()));
                            }
                            return Err(msg);
                        }
                        eprintln!("USBDEVFS_SUBMITURB resubmit during retry error: {}", err);
                    }
                }
                if balls_in_air == 0 {
                    let msg = "Failed to resubmit any URBs after timeout recovery".to_string();
                    if !startup_signaled {
                        let _ = startup_tx.send(Err(msg.clone()));
                    }
                    return Err(msg);
                }
                continue;
            }
            // Reset timeout counter on successful poll
            if timeout_retries > 0 {
                eprintln!(
                    "USB stream recovered after {} timeout retries",
                    timeout_retries
                );
                timeout_retries = 0;
            }

            let mut urb_reaped: *mut UsbdevfsUrb = std::ptr::null_mut();
            let ret = unsafe {
                libc::ioctl(
                    fd,
                    USBDEVFS_REAPURB as libc::c_int,
                    &mut urb_reaped as *mut *mut UsbdevfsUrb,
                )
            };

            if ret != 0 {
                let err = std::io::Error::last_os_error();
                if err.raw_os_error() == Some(libc::EINTR) {
                    continue;
                }
                if err.raw_os_error() == Some(libc::ENODEV) {
                    eprintln!("USB device disconnected");
                    if !startup_signaled {
                        let _ = startup_tx.send(Err("USB device disconnected".into()));
                    }
                    break;
                }
                eprintln!("USBDEVFS_REAPURB error: {}", err);
                // For example a closed connection: none of the others will come back.
                if !startup_signaled {
                    let _ = startup_tx.send(Err(format!("USBDEVFS_REAPURB failed: {err}")));
                }
                break;
            }

            balls_in_air -= 1;

            // Process the reaped URB's audio data
            if !cancel.load(Ordering::Relaxed) {
                let reaped = unsafe { &*urb_reaped };
                let urb_with_packets = unsafe { &*(reaped.usercontext as *const UrbWithPackets) };

                decoder.clear();
                // SAFETY: the kernel has given the URB back, and its buffer
                // (`audio_buffers`) lives until the end of this function.
                let bytes = unsafe {
                    std::slice::from_raw_parts(
                        reaped.buffer as *const u8,
                        reaped.buffer_length as usize,
                    )
                };
                decoder.decode_packets(
                    bytes,
                    urb_with_packets.packet_desc.iter().map(|p| UsbPacket {
                        length: p.length as usize,
                        actual_length: p.actual_length as usize,
                        status: p.status as i32,
                    }),
                );

                if !decoder.is_empty() {
                    // Signal startup success on first URB with actual audio data
                    if !startup_signaled {
                        is_streaming.store(true, Ordering::Relaxed);
                        let _ = startup_tx.send(Ok(()));
                        startup_signaled = true;
                    }

                    if let Ok(mut buf) = buffer.lock() {
                        // Read under the lock, as the cpal callbacks do. Read
                        // before it, a record start taking the lock in between
                        // would leave these frames out of the recording, after
                        // its pre-roll.
                        let recording = is_recording.load(Ordering::Relaxed);
                        decoder.push_to(&mut buf, recording);
                    }
                }
            }

            // Resubmit unless cancelling
            if !cancel.load(Ordering::Relaxed) {
                let ret = unsafe { libc::ioctl(fd, USBDEVFS_SUBMITURB as libc::c_int, urb_reaped) };
                if ret == 0 {
                    balls_in_air += 1;
                } else {
                    let err = std::io::Error::last_os_error();
                    if err.raw_os_error() == Some(libc::ENODEV) {
                        break;
                    }
                    eprintln!("USBDEVFS_SUBMITURB resubmit error: {}", err);
                }
            }
        }

        // Take back the URBs that are still out, before their memory goes.
        if cancel.load(Ordering::Relaxed) {
            discard_urbs(fd, &urbs);
        }
        Ok(())
    }

    fn discard_urbs(fd: i32, urbs: &[Box<UrbWithPackets>]) {
        // Retry on EINTR — a signal can interrupt the ioctl mid-call.
        // Matches batgizmo nativeusb.cpp discard_URBs().
        for urb in urbs {
            loop {
                let ret = unsafe {
                    libc::ioctl(
                        fd,
                        USBDEVFS_DISCARDURB as libc::c_int,
                        &urb.urb as *const UsbdevfsUrb,
                    )
                };
                if ret == 0 {
                    break;
                }
                if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break; // non-retriable error — expected during cleanup
                }
            }
        }
        for _ in urbs {
            let mut urb_reaped: *mut UsbdevfsUrb = std::ptr::null_mut();
            loop {
                let ret = unsafe {
                    libc::ioctl(
                        fd,
                        USBDEVFS_REAPURBNDELAY as libc::c_int,
                        &mut urb_reaped as *mut *mut UsbdevfsUrb,
                    )
                };
                if ret == 0 {
                    break;
                }
                if std::io::Error::last_os_error().raw_os_error() != Some(libc::EINTR) {
                    break; // non-retriable error — expected during cleanup
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oversample_core::audio::wav::parse_wav_header;

    fn le_bytes(samples: &[i32], bytes: usize) -> Vec<u8> {
        samples
            .iter()
            .flat_map(|s| s.to_le_bytes()[..bytes].to_vec())
            .collect()
    }

    /// Decode `packet` and return what reaches the recording.
    fn decode(
        format: NativeSampleFormat,
        channels: usize,
        stereo: bool,
        packet: &[u8],
    ) -> RecordingBuffer {
        decode_pick(format, channels, &[], stereo, packet)
    }

    /// Decode `packet`, keeping the `pick` channels, and return what reaches
    /// the recording.
    fn decode_pick(
        format: NativeSampleFormat,
        channels: usize,
        pick: &[usize],
        stereo: bool,
        packet: &[u8],
    ) -> RecordingBuffer {
        let mut decoder = UsbDecoder::new(format, channels, pick, stereo);
        let mut buf =
            RecordingBuffer::new(decoder.storage_format(), 48_000, decoder.stored_channels());
        decoder.decode(packet);
        decoder.push_to(&mut buf, true);
        buf
    }

    /// The header and data of a WAV file.
    fn wav_data(wav: &[u8]) -> (oversample_core::audio::wav::WavHeader, &[u8]) {
        let h = parse_wav_header(wav).unwrap();
        let start = h.data_offset as usize;
        let data = &wav[start..start + h.data_size as usize];
        (h, data)
    }

    #[test]
    fn picks_the_format_from_the_sample_size() {
        use NativeSampleFormat::*;
        assert_eq!(usb_sample_format(2, false), I16);
        assert_eq!(usb_sample_format(0, false), I16);
        assert_eq!(usb_sample_format(2, true), I16);
        assert_eq!(usb_sample_format(3, false), I24);
        assert_eq!(usb_sample_format(4, false), I32);
        assert_eq!(usb_sample_format(4, true), F32);
    }

    #[test]
    fn decodes_16_bit_packets_as_before() {
        let bytes = le_bytes(&[100, -200, 300, -400], 2);
        let stereo = decode(NativeSampleFormat::I16, 2, true, &bytes);
        assert_eq!(stereo.samples_i16, vec![100, -200, 300, -400]);
        assert_eq!(stereo.total_samples, 2);
        let mixed = decode(NativeSampleFormat::I16, 2, false, &bytes);
        assert_eq!(mixed.samples_i32, vec![-50 << 16, -50 << 16]);
        let mono = decode(NativeSampleFormat::I16, 1, false, &bytes);
        assert_eq!(mono.samples_i16, vec![100, -200, 300, -400]);
        // A mono mix keeps its half step.
        let odd = decode(NativeSampleFormat::I16, 2, false, &le_bytes(&[-2, -1], 2));
        assert_eq!(odd.samples_i32, vec![-3 << 15]);
    }

    /// The Portacapture X8's 2-channel alternate setting: 3-byte samples, left then right.
    #[test]
    fn keeps_all_24_bits_of_24_bit_stereo() {
        let (left, right) = (0x12_3456, -0x12_3457);
        let (max, min) = (0x7f_ffff, -0x80_0000);
        let bytes = le_bytes(&[left, right, max, min], 3);
        let buf = decode(NativeSampleFormat::I24, 2, true, &bytes);
        assert_eq!(buf.total_samples, 2);
        assert_eq!(
            buf.samples_i32,
            vec![left << 8, right << 8, max << 8, min << 8]
        );
        // Full scale reads as full scale.
        let mut buf = buf;
        let live = buf.drain_pending();
        assert!((live[2] - 1.0).abs() < 1e-6 && live[3] == -1.0);
        assert!((live[0] - left as f32 / 8_388_608.0).abs() < 1e-7);

        // The WAV holds the same 3 bytes per sample the device sent.
        let wav = crate::recording::encode_native_wav(&buf).unwrap();
        let (h, data) = wav_data(&wav);
        assert_eq!((h.channels, h.bits_per_sample, h.total_frames), (2, 24, 2));
        assert_eq!(data, &bytes[..]);
    }

    #[test]
    fn mixes_24_bit_stereo_to_mono_at_full_resolution() {
        let bytes = le_bytes(&[0x00_0001, 0x00_0002, -3, -4], 3);
        let buf = decode(NativeSampleFormat::I24, 2, false, &bytes);
        // The means, 1.5 and -3.5, keep their half step in the spare low byte.
        assert_eq!(buf.samples_i32, vec![0x180, -0x380]);
        assert_eq!(buf.channels, 1);
    }

    #[test]
    fn keeps_all_32_bits_and_drops_a_partial_frame() {
        let samples = [0x7fff_0001, i32::MIN, 5];
        let buf = decode(NativeSampleFormat::I32, 2, true, &le_bytes(&samples, 4));
        assert_eq!(buf.samples_i32, vec![0x7fff_0001, i32::MIN]);
        let wav = crate::recording::encode_native_wav(&buf).unwrap();
        let (h, data) = wav_data(&wav);
        assert_eq!(
            (h.bits_per_sample, h.is_float, h.total_frames),
            (32, false, 1)
        );
        assert_eq!(data, &le_bytes(&samples[..2], 4)[..]);
    }

    #[test]
    fn writes_32_bit_float_as_float_wav() {
        let samples = [0.5f32, -0.25, 1.0, -1.0];
        let bytes: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut buf = decode(NativeSampleFormat::F32, 1, false, &bytes);
        assert_eq!(buf.samples_f32, samples);
        assert_eq!(buf.drain_pending(), samples);
        let wav = crate::recording::encode_native_wav(&buf).unwrap();
        let (h, data) = wav_data(&wav);
        assert_eq!((h.bits_per_sample, h.is_float, h.channels), (32, true, 1));
        assert_eq!(data, &bytes[..]);

        let stereo = decode(NativeSampleFormat::F32, 2, false, &bytes);
        assert_eq!(stereo.samples_f32, vec![0.125, 0.0]);
    }

    #[test]
    fn stereo_preroll_ring_keeps_whole_recent_frames_and_seeds_them() {
        // Cap: 1 Hz x 15 s = 15 frames.
        let mut decoder = UsbDecoder::new(NativeSampleFormat::I24, 2, &[], true);
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I24, 1, 2);
        let frames: Vec<i32> = (0..20).flat_map(|i| [i, 100 + i]).collect();
        decoder.decode(&le_bytes(&frames, 3));
        decoder.push_to(&mut buf, false);
        assert_eq!(buf.total_samples, 0);
        assert_eq!(buf.preroll_i32.len(), 30);
        assert_eq!(buf.preroll_i32.front(), Some(&(5 << 8)));

        buf.clear();
        assert_eq!(buf.seed_preroll(2), 2);
        assert_eq!(buf.total_samples, 2);
        assert_eq!(buf.samples_i32, vec![18 << 8, 118 << 8, 19 << 8, 119 << 8]);
    }

    #[test]
    fn decoder_clears_between_urbs() {
        let mut decoder = UsbDecoder::new(NativeSampleFormat::I16, 1, &[], false);
        assert!(decoder.is_empty());
        decoder.decode(&le_bytes(&[1, 2], 2));
        assert!(!decoder.is_empty());
        decoder.clear();
        assert!(decoder.is_empty());
    }

    /// Sends transfers of 24-bit stereo at 48 kHz, 48 frames in each packet, and
    /// gives the recording. `status`: of each packet of each transfer. A failed
    /// packet brings 12 frames.
    fn transfers(status: &[[i32; 4]]) -> RecordingBuffer {
        const FRAME: usize = 6;
        const ROOM: usize = 60 * FRAME;
        let mut decoder = UsbDecoder::new(NativeSampleFormat::I24, 2, &[], true);
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I24, 48_000, 2);
        let data = vec![1u8; 4 * ROOM];
        for packets in status {
            decoder.clear();
            let packets = packets.iter().map(|&status| UsbPacket {
                length: ROOM,
                actual_length: if status == 0 { 48 * FRAME } else { 12 * FRAME },
                status,
            });
            decoder.decode_packets(&data, packets);
            decoder.push_to(&mut buf, true);
        }
        buf
    }

    fn missing(buf: &RecordingBuffer) -> Option<f64> {
        use oversample_ipc::mic::RecordingSource;
        // Just after the last transfer.
        let now = crate::lost_sound::now_ms();
        buf.loss
            .at_stop(RecordingSource::Usb, buf.sample_rate, now)
            .map(|lost| lost.secs)
    }

    #[test]
    fn failed_packets_are_missing_from_the_recording() {
        const EPROTO: i32 = -71;
        let whole = transfers(&[[0; 4]; 100]);
        assert_eq!(whole.total_samples, 100 * 4 * 48);
        assert_eq!(missing(&whole), None);

        // One packet in four fails, 100 times: 36 frames are missing each time.
        let part = transfers(&[[0, EPROTO, 0, 0]; 100]);
        assert_eq!(part.total_samples, 100 * (3 * 48 + 12));
        let secs = missing(&part).unwrap();
        assert!((secs - 0.075).abs() < 0.001, "{secs}");
    }

    /// The transfer brings no sound, so the next one that does counts it.
    #[test]
    fn a_transfer_that_fails_whole_is_missing_too() {
        let mut decoder = UsbDecoder::new(NativeSampleFormat::I16, 1, &[], false);
        let mut buf = RecordingBuffer::new(NativeSampleFormat::I16, 48_000, 1);
        let data = [0u8; 96];
        let packet = |actual_length, status| UsbPacket {
            length: 96,
            actual_length,
            status,
        };
        decoder.decode_packets(&data, [packet(96, 0)].into_iter());
        decoder.push_to(&mut buf, true);
        for _ in 0..100 {
            decoder.clear();
            decoder.decode_packets(&data, [packet(0, -18)].into_iter());
            assert!(decoder.is_empty());
        }
        assert_eq!(missing(&buf), None);
        decoder.decode_packets(&data, [packet(96, 0)].into_iter());
        decoder.push_to(&mut buf, true);
        assert_eq!(buf.total_samples, 96);
        assert!((missing(&buf).unwrap() - 0.1).abs() < 0.001);
    }

    #[test]
    fn empty_packets_before_the_first_sound_do_not_count() {
        let mut decoder = UsbDecoder::new(NativeSampleFormat::I16, 1, &[], false);
        let packet = |actual_length, status| UsbPacket {
            length: 96,
            actual_length,
            status,
        };
        let packets = [packet(0, 0), packet(0, -18), packet(96, 0), packet(0, -18)];
        decoder.decode_packets(&[0u8; 4 * 96], packets.into_iter());
        assert_eq!(decoder.failed_frames, 48.0);
    }

    /// One frame per entry: 8 channels whose samples are `base + channel`.
    fn eight_channel_frames(bases: &[i32]) -> Vec<i32> {
        bases
            .iter()
            .flat_map(|&b| (0..8).map(move |c| b + c))
            .collect()
    }

    fn f32_bytes(samples: &[f32]) -> Vec<u8> {
        samples.iter().flat_map(|s| s.to_le_bytes()).collect()
    }

    /// The patched X8's 8-channel float setting, keeping channels 5 and 6.
    #[test]
    fn keeps_channels_5_and_6_of_8_channel_float_unclamped() {
        let mut frames = vec![0.0f32; 16];
        // Frame 1: channels 5 and 6 past full scale, as the X8 sends them.
        frames[4] = 1.5;
        frames[5] = -3.0;
        frames[0] = 9.0; // channel 1, dropped
                         // Frame 2.
        frames[12] = 0.25;
        frames[13] = f32::from_bits(0x3f80_0001); // just over 1.0
        let bytes = f32_bytes(&frames);
        let buf = decode_pick(NativeSampleFormat::F32, 8, &[4, 5], true, &bytes);
        assert_eq!(buf.channels, 2);
        assert_eq!(buf.total_samples, 2);
        let bits: Vec<u32> = buf.samples_f32.iter().map(|s| s.to_bits()).collect();
        let want: Vec<u32> = [1.5f32, -3.0, 0.25, f32::from_bits(0x3f80_0001)]
            .iter()
            .map(|s| s.to_bits())
            .collect();
        assert_eq!(bits, want);

        let wav = crate::recording::encode_native_wav(&buf).unwrap();
        let (h, data) = wav_data(&wav);
        assert_eq!((h.channels, h.bits_per_sample, h.is_float), (2, 32, true));
        assert_eq!(
            data,
            &f32_bytes(&[1.5, -3.0, 0.25, f32::from_bits(0x3f80_0001)])[..]
        );
    }

    #[test]
    fn keeps_one_channel_of_8_channel_float() {
        let mut frames = vec![0.0f32; 16];
        frames[6] = 2.5;
        frames[14] = -0.5;
        let buf = decode_pick(NativeSampleFormat::F32, 8, &[6], false, &f32_bytes(&frames));
        assert_eq!(buf.channels, 1);
        assert_eq!(buf.samples_f32, vec![2.5, -0.5]);
    }

    #[test]
    fn averages_a_float_pair_to_mono_without_clamping() {
        let mut frames = vec![0.0f32; 8];
        frames[4] = 3.0;
        frames[5] = 1.0;
        let buf = decode_pick(
            NativeSampleFormat::F32,
            8,
            &[4, 5],
            false,
            &f32_bytes(&frames),
        );
        assert_eq!((buf.channels, buf.samples_f32.clone()), (1, vec![2.0]));
    }

    /// The X8's 8-channel 24-bit setting.
    #[test]
    fn keeps_channels_5_and_6_of_8_channel_24_bit() {
        let frames = eight_channel_frames(&[0x10_0000, -0x20_0000]);
        let bytes = le_bytes(&frames, 3);
        let buf = decode_pick(NativeSampleFormat::I24, 8, &[4, 5], true, &bytes);
        assert_eq!(buf.channels, 2);
        assert_eq!(
            buf.samples_i32,
            vec![
                (0x10_0000 + 4) << 8,
                (0x10_0000 + 5) << 8,
                (-0x20_0000 + 4) << 8,
                (-0x20_0000 + 5) << 8
            ]
        );
        let wav = crate::recording::encode_native_wav(&buf).unwrap();
        let (h, data) = wav_data(&wav);
        assert_eq!((h.channels, h.bits_per_sample, h.total_frames), (2, 24, 2));
        let want = le_bytes(
            &[0x10_0000 + 4, 0x10_0000 + 5, -0x20_0000 + 4, -0x20_0000 + 5],
            3,
        );
        assert_eq!(data, &want[..]);
    }

    #[test]
    fn keeps_one_channel_of_8_channel_24_bit() {
        let frames = eight_channel_frames(&[100, 200]);
        let buf = decode_pick(
            NativeSampleFormat::I24,
            8,
            &[7],
            true,
            &le_bytes(&frames, 3),
        );
        assert_eq!(buf.channels, 1);
        assert_eq!(buf.samples_i32, vec![107 << 8, 207 << 8]);
    }

    #[test]
    fn drops_a_partial_8_channel_frame() {
        let mut frames = eight_channel_frames(&[10]);
        frames.extend([1, 2, 3]); // 3 of the next frame's 8 samples
        let buf = decode_pick(
            NativeSampleFormat::I24,
            8,
            &[4, 5],
            true,
            &le_bytes(&frames, 3),
        );
        assert_eq!(buf.samples_i32, vec![14 << 8, 15 << 8]);
    }

    #[test]
    fn an_8_channel_device_defaults_to_channels_1_and_2() {
        let frames = eight_channel_frames(&[100]);
        let bytes = le_bytes(&frames, 3);
        let stereo = decode_pick(NativeSampleFormat::I24, 8, &[], true, &bytes);
        assert_eq!(stereo.samples_i32, vec![100 << 8, 101 << 8]);
        // Mono mixes channels 1 and 2 only: 100.5 keeps its half step.
        let mono = decode_pick(NativeSampleFormat::I24, 8, &[], false, &bytes);
        assert_eq!(mono.samples_i32, vec![(201 << 8) / 2]);
        // A pick past the frame's channels also means the default.
        let past = decode_pick(NativeSampleFormat::I24, 8, &[8, 9], true, &bytes);
        assert_eq!(past.samples_i32, vec![100 << 8, 101 << 8]);
    }

    /// The X8's 2-channel 24-bit setting: picking 1 channel keeps just that one.
    #[test]
    fn keeps_one_channel_of_2_channel_24_bit() {
        let bytes = le_bytes(&[0x12_3456, -0x12_3457, 7, -7], 3);
        let right = decode_pick(NativeSampleFormat::I24, 2, &[1], false, &bytes);
        assert_eq!(right.channels, 1);
        assert_eq!(right.samples_i32, vec![-0x12_3457 << 8, -7 << 8]);
        let both = decode_pick(NativeSampleFormat::I24, 2, &[0, 1], true, &bytes);
        assert_eq!(
            both.samples_i32,
            vec![0x12_3456 << 8, -0x12_3457 << 8, 7 << 8, -7 << 8]
        );
    }

    #[test]
    fn a_16_bit_pair_averaged_to_mono_keeps_its_half_step() {
        // 4 channels; channels 3 and 4 are -2 and -1.
        let bytes = le_bytes(&[50, 60, -2, -1], 2);
        let buf = decode_pick(NativeSampleFormat::I16, 4, &[2, 3], false, &bytes);
        assert_eq!(buf.format, NativeSampleFormat::I24);
        assert_eq!(buf.samples_i32, vec![-3 << 15]);
        // Kept as a pair, 16-bit stays 16-bit.
        let pair = decode_pick(NativeSampleFormat::I16, 4, &[2, 3], true, &bytes);
        assert_eq!(pair.samples_i16, vec![-2, -1]);
    }
}
