//! Host tests of files with more than 2 channels, made with ffmpeg: each
//! channel gets the name of the speaker it was made for, whatever order the
//! format and its decoder give the channels in, and a streamed file reads the
//! same as one held in memory.

use crate::audio::channel_layout::{choice_name, choices};
use crate::audio::source::{AudioSource, ChannelView};
use crate::audio::streaming_chunks::block_on;
use crate::audio::streaming_source::{read_region_ready, FileHandle};
use std::process::Command;
use std::sync::Arc;

const RATE: u32 = 48_000;
const SECS: u32 = 40;

/// ffmpeg's names for the speakers, the names the app uses, and the tone in
/// each channel. The low frequency channel has a low tone because an encoder
/// can filter it.
const SIX: [(&str, &str, f64); 6] = [
    ("FL", "Front left", 1000.0),
    ("FR", "Front right", 1500.0),
    ("FC", "Centre", 2000.0),
    ("LFE", "LFE (bass)", 60.0),
    ("BL", "Surround left", 2500.0),
    ("BR", "Surround right", 3000.0),
];

/// A 5.1 file of steady tones at 0.2, or `None` (and a note on stderr) when
/// ffmpeg is not installed.
fn make(name: &str, args: &[&str]) -> Option<Vec<u8>> {
    let dir = std::env::temp_dir().join(format!("oversample-channel-tests-{}", std::process::id()));
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(name);
    let tones: Vec<String> = SIX
        .iter()
        .map(|(_, _, hz)| format!("0.2*sin(2*PI*{hz}*t)"))
        .collect();
    let input = format!("aevalsrc={}:c=5.1:s={RATE}:d={SECS}", tones.join("|"));
    let run = Command::new("ffmpeg")
        .args(["-loglevel", "error", "-y", "-f", "lavfi", "-i", &input])
        .args(args)
        .arg(&path)
        .status();
    let Ok(status) = run else {
        eprintln!("SKIPPED: ffmpeg is not installed, so {name} cannot be made");
        return None;
    };
    assert!(status.success(), "ffmpeg could not make {name}");
    let bytes = std::fs::read(&path).ok();
    let _ = std::fs::remove_file(&path);
    bytes
}

/// The size of the tone at `hz` in `samples`.
fn tone(samples: &[f32], hz: f64) -> f64 {
    let (mut re, mut im) = (0.0, 0.0);
    for (i, &s) in samples.iter().enumerate() {
        let a = std::f64::consts::TAU * hz * i as f64 / f64::from(RATE);
        re += f64::from(s) * a.cos();
        im += f64::from(s) * a.sin();
    }
    2.0 * re.hypot(im) / samples.len() as f64
}

/// One second of `view` from the first 30 s and one from after it.
fn two_seconds(source: &dyn AudioSource, view: ChannelView) -> [Vec<f32>; 2] {
    [10, 35].map(|at| {
        block_on(read_region_ready(
            source,
            view,
            at * u64::from(RATE),
            RATE as usize,
        ))
        .expect("the samples can be read")
    })
}

/// Every channel has the tone of the speaker it is named after, and nothing
/// else. The stereo mix has the left speakers on the left.
fn check(what: &str, source: &dyn AudioSource) {
    assert_eq!(source.channel_count(), 6, "{what}");
    let layout = source.channel_layout();
    assert!(layout.is_some(), "{what}: no layout");
    for channel in 0..6 {
        let view = ChannelView::Channel(channel);
        let name = choice_name(view, 6, layout.as_ref());
        for samples in two_seconds(source, view) {
            for (_, speaker, hz) in SIX {
                let size = tone(&samples, hz);
                let expected = if speaker == name { 0.2 } else { 0.0 };
                // Vorbis changes the level of the low frequency channel a little.
                assert!(
                    (size - expected).abs() < 0.05,
                    "{what}: {name} has {size:.3} of the {speaker} tone"
                );
            }
        }
    }
    let sides = source.played_views(ChannelView::Stereo);
    assert_eq!(sides.len(), 2, "{what}");
    // 1 / (1 + 0.707 + 0.707), so that the mix cannot clip.
    let front = 0.2 / (1.0 + 2.0 * std::f64::consts::FRAC_1_SQRT_2);
    let other = front * std::f64::consts::FRAC_1_SQRT_2;
    let left = [front, 0.0, other, 0.0, other, 0.0];
    let right = [0.0, front, other, 0.0, 0.0, other];
    for (side, expected) in sides.into_iter().zip([left, right]) {
        for samples in two_seconds(source, side) {
            for ((_, speaker, hz), expected) in SIX.iter().zip(expected) {
                let size = tone(&samples, *hz);
                assert!(
                    (size - expected).abs() < 0.01,
                    "{what}: {side:?} has {size:.3} of the {speaker} tone, not {expected:.3}"
                );
            }
        }
    }
}

/// Every choice reads the same from the two sources.
fn check_same(what: &str, a: &dyn AudioSource, b: &dyn AudioSource) {
    let (stereo, mono) = choices(6, a.channel_layout().as_ref());
    for choice in stereo.into_iter().chain(mono) {
        let views = a.played_views(choice);
        assert_eq!(views.len(), b.played_views(choice).len());
        for (va, vb) in views.into_iter().zip(b.played_views(choice)) {
            let (x, y) = (two_seconds(a, va), two_seconds(b, vb));
            for (x, y) in x.iter().zip(&y) {
                let worst = x
                    .iter()
                    .zip(y)
                    .map(|(p, q)| (p - q).abs())
                    .fold(0.0, f32::max);
                assert!(worst < 1e-4, "{what} {choice:?}: {worst}");
            }
        }
    }
}

fn in_memory(bytes: &[u8]) -> Arc<dyn AudioSource> {
    crate::audio::loader::load_audio(bytes)
        .expect("decode")
        .source
}

fn handle(bytes: &[u8]) -> FileHandle {
    FileHandle::Bytes(Arc::new(bytes.to_vec()))
}

#[test]
fn flac() {
    let Some(bytes) = make("six.flac", &["-c:a", "flac"]) else {
        return;
    };
    let whole = in_memory(&bytes);
    check("FLAC in memory", whole.as_ref());
    let (streamed, _) = block_on(crate::audio::streaming_flac::open_flac(
        &handle(&bytes),
        bytes.len() as u64,
    ))
    .expect("open");
    check("streamed FLAC", &streamed);
    check_same("FLAC", whole.as_ref(), &streamed);
}

/// Vorbis stores the centre between the fronts, and the decoder for streamed
/// files gives the channels in another order than the one for files in memory.
#[test]
fn ogg_vorbis() {
    let Some(bytes) = make("six.ogg", &["-c:a", "libvorbis", "-q:a", "5"]) else {
        return;
    };
    let whole = in_memory(&bytes);
    check("Ogg in memory", whole.as_ref());
    let streamed = block_on(crate::audio::streaming_ogg::open_ogg(
        &handle(&bytes),
        bytes.len() as u64,
    ))
    .expect("open");
    check("streamed Ogg", &streamed);
}

#[test]
fn wav() {
    let Some(bytes) = make("six.wav", &["-c:a", "pcm_s24le"]) else {
        return;
    };
    check("WAV in memory", in_memory(&bytes).as_ref());
}

#[test]
fn alac() {
    let Some(bytes) = make("six.m4a", &["-c:a", "alac"]) else {
        return;
    };
    check("ALAC in memory", in_memory(&bytes).as_ref());
}
