// The table for `devices.rs`. One entry per recorder or microphone.
//
// "test library" in `measured` is bat-demo-sounds, scanned with
// `examples/scan_mic_signatures.rs` (see mic-analysis/03-by-device.md).
// Maker facts and their sources are in mic-analysis/09-device-specs.md.
// `adc_bits` is set only where the maker names the converter's resolution,
// and `expect` only where the maker or the test library supports it.

pub const DEVICES: &[KnownDevice] = &[
    KnownDevice {
        id: "sm-mini-bat",
        name: "Song Meter Mini Bat",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["songmeterminibat", "smminibat", "minibat"],
        adc_bits: None,
        files: "16-bit WAV files holding 12-bit samples",
        expect: Expect::ZeroPadded { bits: 12 },
        rates: &[192000, 256000, 384000, 500000],
        measured: "17 of the 19 files from this recorder in the app's test library have 12-bit samples. Its maker's documents give only the 16-bit file format.",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/api/khub/documents/O73Io5xL4R~dyoGtedW1bw/content")],
        size_mm: Some([134.6, 124.4, 35.5]),
        shape: SM_MINI_BAT,
    },
    KnownDevice {
        id: "sm-mini-bat-2",
        name: "Song Meter Mini Bat 2",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["songmeterminibat2", "minibat2", "songmetermini2"],
        adc_bits: None,
        files: "16-bit WAV files",
        expect: Expect::Unknown,
        rates: &[256000, 384000, 500000],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Song-Meter-Mini-Bat-2-User-Guide/Audio-Specifications?contentId=u_Ja3OPCew~9G8NhOMOumQ")],
        size_mm: Some([142.0, 120.0, 40.0]),
        shape: &[],
    },
    KnownDevice {
        id: "sm4bat-fs",
        name: "Song Meter SM4BAT FS",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["sm4batfs", "sm4bat"],
        adc_bits: None,
        files: "16-bit WAV or W4V files",
        expect: Expect::Unknown,
        rates: &[192000, 256000, 384000, 500000],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/api/khub/documents/xzuLw4iVsmit7Q_rH8iTWg/content")],
        size_mm: Some([152.0, 218.0, 78.0]),
        shape: SM4BAT_FS,
    },
    KnownDevice {
        id: "sm-micro-2",
        name: "Song Meter Micro 2",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["songmetermicro2", "songmetermicro"],
        adc_bits: None,
        files: "16-bit WAV files",
        expect: Expect::Unknown,
        rates: &[],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Song-Meter-Micro-2-User-Guide/Audio-Specifications")],
        size_mm: Some([71.0, 102.0, 35.0]),
        shape: SM_MICRO_2,
    },
    KnownDevice {
        id: "emt2",
        name: "Echo Meter Touch 2",
        kind: DeviceKind::BatDetector,
        aliases: &["echometertouch2", "echometertouch", "echometer", "emt2"],
        adc_bits: None,
        files: "16-bit WAV files, written by its phone app",
        expect: Expect::Unknown,
        rates: &[256000],
        measured: "1 of the 16 files from this detector in the app's test library has 12-bit samples; the low-bit test gave no result on most of the others.",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Echo-Meter-Touch-User-Guide/Android/Audio-and-Microphone-Specifications?contentId=00VPRJ5i8Aq_rOIA_vISAQ")],
        size_mm: Some([48.0, 35.0, 13.0]),
        shape: ECHO_METER_TOUCH,
    },
    KnownDevice {
        id: "emt2-pro",
        name: "Echo Meter Touch 2 Pro",
        kind: DeviceKind::BatDetector,
        aliases: &["echometertouch2pro", "emt2pro"],
        adc_bits: None,
        files: "16-bit WAV files, written by its phone app",
        expect: Expect::Unknown,
        rates: &[256000, 384000],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Echo-Meter-Touch-User-Guide/Android/Audio-and-Microphone-Specifications?contentId=00VPRJ5i8Aq_rOIA_vISAQ")],
        size_mm: Some([48.0, 35.0, 13.0]),
        shape: ECHO_METER_TOUCH,
    },
    KnownDevice {
        id: "pettersson-u384",
        name: "Pettersson u384",
        kind: DeviceKind::UsbMicrophone,
        aliases: &["u384"],
        adc_bits: None,
        files: "16-bit audio holding 15-bit samples",
        expect: Expect::ZeroPadded { bits: 15 },
        rates: &[384000],
        measured: "All 16 files from this microphone in the app's test library have 15-bit samples. Its maker's documents give only 16 bits.",
        sources: &[("Pettersson product page", "https://batsound.com/product/u384-usb-ultrasound-microphone/")],
        size_mm: Some([43.0, 35.0, 13.0]),
        shape: U384,
    },
    KnownDevice {
        id: "pettersson-m500-384",
        name: "Pettersson M500-384",
        kind: DeviceKind::UsbMicrophone,
        aliases: &["m500384"],
        adc_bits: Some(16),
        files: "16-bit audio",
        expect: Expect::Unknown,
        rates: &[384000],
        measured: "",
        sources: &[("Pettersson product page", "https://batsound.com/product/m500-384-usb-ultrasound-microphone/")],
        size_mm: Some([43.0, 114.0, 13.0]),
        shape: M500,
    },
    KnownDevice {
        id: "pettersson-d1000x",
        name: "Pettersson D1000X",
        kind: DeviceKind::BatDetector,
        aliases: &["d1000x", "d1000"],
        adc_bits: Some(16),
        files: "WAV files",
        expect: Expect::Unknown,
        rates: &[32000, 44100, 48000, 96000, 100000, 192000, 200000, 250000, 300000, 384000, 400000, 500000, 750000, 768000],
        measured: "32 of the 48 files from this detector in the app's test library have the lowest 4 bits empty in their quietest part.",
        sources: &[("Pettersson product page", "https://batsound.com/product/d1000x-ultrasound-detector/")],
        size_mm: Some([80.0, 170.0, 35.0]),
        shape: D1000X,
    },
    KnownDevice {
        id: "pettersson-d500x",
        name: "Pettersson D500X",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["d500x"],
        adc_bits: Some(16),
        files: "WAV files",
        expect: Expect::FullDepth,
        rates: &[44100, 300000, 500000],
        measured: "1 of the 14 files from this recorder in the app's test library passes the low-bit test at 16 bits; the test gave no result on the other 13.",
        sources: &[("Pettersson manual", "https://batsound.com/inc/files/pdf/D500X_UsersManual_V228.pdf")],
        size_mm: Some([165.0, 53.0, 170.0]),
        shape: D500X,
    },
    KnownDevice {
        id: "pettersson-d240x",
        name: "Pettersson D240x",
        kind: DeviceKind::BatDetector,
        aliases: &["d240x"],
        adc_bits: Some(8),
        files: "No files: it plays slowed-down sound to a separate recorder",
        expect: Expect::Unknown,
        rates: &[],
        measured: "",
        sources: &[("Pettersson product page", "https://batsound.com/product/d240x-ultrasound-detector/")],
        size_mm: Some([60.0, 119.0, 25.0]),
        shape: D240X,
    },
    KnownDevice {
        id: "audiomoth",
        name: "AudioMoth",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["audiomoth"],
        adc_bits: Some(12),
        files: "16-bit WAV files",
        expect: Expect::Processed { adc_bits: 12 },
        rates: &[8000, 16000, 32000, 48000, 96000, 192000, 250000, 384000],
        measured: "7 of the 31 AudioMoth files in the app's test library show a 12-bit converter in their low bits; the low-bit test gave no result on 22.",
        sources: &[("AudioMoth firmware source", "https://github.com/OpenAcousticDevices/AudioMoth-Project")],
        size_mm: Some([58.0, 48.0, 15.0]),
        shape: &[],
    },
    KnownDevice {
        id: "avisoft-usg-116h",
        name: "Avisoft UltraSoundGate 116H",
        kind: DeviceKind::UsbMicrophone,
        aliases: &["ultrasoundgate116", "usg116"],
        adc_bits: Some(16),
        files: "16-bit WAV files, written by its computer software",
        expect: Expect::FullDepth,
        rates: &[],
        measured: "2 of the 53 files from this device in the app's test library pass the low-bit test at 16 bits; the test gave no result on the other 51.",
        sources: &[("Avisoft product page", "https://www.avisoft.com/ultrasoundgate/116hme/")],
        size_mm: Some([65.0, 32.0, 160.0]),
        shape: USG_116H,
    },
    KnownDevice {
        id: "batlogger-m",
        name: "Elekon Batlogger M",
        kind: DeviceKind::BatDetector,
        aliases: &["batloggerm"],
        adc_bits: Some(16),
        files: "16-bit WAV files",
        expect: Expect::FullDepth,
        rates: &[312500],
        measured: "4 of the 11 files from this detector in the app's test library pass the low-bit test at 16 bits; the test gave no result on the other 7.",
        sources: &[("Elekon manual", "https://downloads.batlogger.com/blm/BATLOGGER_Manual_en_200109.pdf")],
        size_mm: Some([80.0, 155.0, 38.0]),
        shape: BATLOGGER_M,
    },
    KnownDevice {
        id: "batlogger-m2",
        name: "Elekon Batlogger M2",
        kind: DeviceKind::BatDetector,
        aliases: &["batloggerm2"],
        adc_bits: None,
        files: "16-bit WAV files",
        expect: Expect::Unknown,
        rates: &[312500, 384000, 500000],
        measured: "",
        sources: &[("Elekon specifications", "https://www.elekon.ch/manuals/blm2/specifications.html")],
        size_mm: Some([70.0, 220.0, 46.0]),
        shape: BATLOGGER_M2,
    },
    KnownDevice {
        id: "anabat-walkabout",
        name: "Titley Anabat Walkabout",
        kind: DeviceKind::BatDetector,
        aliases: &["anabatwalkabout", "walkabout"],
        adc_bits: None,
        files: "16-bit WAV or zero-crossing files",
        expect: Expect::Unknown,
        rates: &[500000],
        measured: "",
        sources: &[("Titley manual", "https://titley-scientific.com/wp-content/uploads/2024/05/Anabat-Walkabout-User-Manual-1.8.pdf")],
        size_mm: Some([100.0, 180.0, 28.0]),
        shape: WALKABOUT,
    },
    KnownDevice {
        id: "anabat-swift",
        name: "Titley Anabat Swift",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["anabatswift"],
        adc_bits: None,
        files: "WAV or zero-crossing files",
        expect: Expect::Unknown,
        rates: &[],
        measured: "",
        sources: &[("Titley specifications", "https://www.titley-scientific.com/wp-content/uploads/2023/03/anabat_swift.pdf")],
        size_mm: Some([182.0, 119.0, 43.0]),
        shape: SWIFT,
    },
    KnownDevice {
        id: "pipistrelle",
        name: "Pippyg and Pipistrelle",
        kind: DeviceKind::BatDetector,
        aliases: &["pipistrelle", "pippyg", "pipmini", "batsynth"],
        adc_bits: Some(12),
        files: "16-bit WAV files",
        expect: Expect::Processed { adc_bits: 12 },
        rates: &[384000],
        measured: "",
        sources: &[],
        size_mm: Some([60.0, 50.0, 24.0]),
        shape: &[],
    },
    KnownDevice {
        id: "ultramic-384k",
        name: "Dodotronic Ultramic 384K BLE",
        kind: DeviceKind::UsbMicrophone,
        aliases: &["ultramic384kble", "ultramic384ble", "ultramicble"],
        adc_bits: None,
        files: "16-bit WAV files",
        expect: Expect::Unknown,
        rates: &[48000, 96000, 192000, 200000, 250000, 384000],
        measured: "",
        sources: &[("Dodotronic user guide", "https://www.dodotronic.com/cledic/Ultramic384BLE_User_Guide.pdf")],
        size_mm: Some([25.4, 160.0, 25.4]),
        shape: ULTRAMIC_384K,
    },
    KnownDevice {
        id: "tascam-x8",
        name: "TASCAM Portacapture X8",
        kind: DeviceKind::FieldRecorder,
        aliases: &["portacapturex8"],
        adc_bits: None,
        files: "16-bit, 24-bit or 32-bit float WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 96000, 192000],
        measured: "Test recordings in 32-bit float have a fixed step of 2^-21.",
        sources: &[("TASCAM product page", "https://tascam.com/us/product/portacapture_x8/top")],
        size_mm: Some([77.0, 205.6, 40.0]),
        shape: PORTACAPTURE_X8,
    },
    KnownDevice {
        id: "tascam-dr100mk3",
        name: "TASCAM DR-100mkIII",
        kind: DeviceKind::FieldRecorder,
        aliases: &["dr100mkiii", "dr100mk3"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 88200, 96000, 176400, 192000],
        measured: "",
        sources: &[("TASCAM specifications", "https://tascam.com/us/product/dr-100mkiii/spec")],
        size_mm: Some([80.0, 155.7, 35.0]),
        shape: DR_100MKIII,
    },
    KnownDevice {
        id: "tascam-dr05x",
        name: "TASCAM DR-05X",
        kind: DeviceKind::FieldRecorder,
        aliases: &["dr05x", "dr05"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 96000],
        measured: "",
        sources: &[("TASCAM product page", "https://tascam.com/us/product/dr-05x/top")],
        size_mm: Some([61.0, 141.0, 26.0]),
        shape: DR_05X,
    },
    KnownDevice {
        id: "zoom-h4n-pro",
        name: "Zoom H4n Pro",
        kind: DeviceKind::FieldRecorder,
        aliases: &["h4npro", "h4n"],
        adc_bits: Some(24),
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 96000],
        measured: "",
        sources: &[],
        size_mm: Some([73.0, 157.2, 37.0]),
        shape: H4N_PRO,
    },
    KnownDevice {
        id: "zoom-h5",
        name: "Zoom H5",
        kind: DeviceKind::FieldRecorder,
        aliases: &["zoomh5"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 96000],
        measured: "",
        sources: &[],
        size_mm: Some([66.8, 135.2, 42.1]),
        shape: ZOOM_H5,
    },
    KnownDevice {
        id: "zoom-f3",
        name: "Zoom F3",
        kind: DeviceKind::FieldRecorder,
        aliases: &["zoomf3"],
        adc_bits: None,
        files: "32-bit float WAV files",
        expect: Expect::Float,
        rates: &[44100, 48000, 88200, 96000, 192000],
        measured: "",
        sources: &[("Zoom product page", "https://zoomcorp.com/en/us/field-recorders/field-recorders/f3/")],
        size_mm: Some([75.0, 47.8, 77.3]),
        shape: ZOOM_F3,
    },
    KnownDevice {
        id: "sony-pcm-a10",
        name: "Sony PCM-A10",
        kind: DeviceKind::FieldRecorder,
        aliases: &["pcma10"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 96000],
        measured: "",
        sources: &[("Sony help guide", "https://helpguide.sony.net/icd/pcma10/v1/en1/print.pdf")],
        size_mm: Some([39.2, 109.5, 16.0]),
        shape: PCM_A10,
    },
    KnownDevice {
        id: "sony-pcm-d100",
        name: "Sony PCM-D100",
        kind: DeviceKind::FieldRecorder,
        aliases: &["pcmd100"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 88200, 96000, 176400, 192000],
        measured: "",
        sources: &[("Sony help guide", "https://helpguide.sony.net/icd/pcmd100/v1/en/contents/TP0000226021.html")],
        size_mm: Some([72.0, 156.8, 32.7]),
        shape: PCM_D100,
    },
    KnownDevice {
        id: "olympus-ls5",
        name: "Olympus LS-5",
        kind: DeviceKind::FieldRecorder,
        aliases: &["olympusls5", "olympusls05"],
        adc_bits: None,
        files: "16-bit or 24-bit WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 48000, 88200, 96000],
        measured: "",
        sources: &[],
        size_mm: Some([48.0, 131.5, 22.4]),
        shape: LS_5,
    },
    KnownDevice {
        id: "mixpre-3-ii",
        name: "Sound Devices MixPre-3 II",
        kind: DeviceKind::FieldRecorder,
        aliases: &["mixpre3"],
        adc_bits: Some(32),
        files: "16-bit, 24-bit or 32-bit float WAV files",
        expect: Expect::Unknown,
        rates: &[44100, 47952, 48000, 48048, 96000, 192000],
        measured: "",
        sources: &[],
        size_mm: Some([144.0, 36.0, 110.0]),
        shape: MIXPRE_3_II,
    },
];

// ── Shapes ───────────────────────────────────────────────────────────────
//
// Simple solids for the Info tab's drawing, in millimetres, from the shape
// notes in mic-analysis/09-device-specs.md. The first part is always the
// body at `size_mm`. Most positions and the sizes of small parts are
// estimates from the makers' photos and drawings; a feature whose position
// the notes give as unknown is left out.
//
// No shape yet:
// - Song Meter Mini Bat 2: where its microphone is was not confirmed.
// - AudioMoth: a bare board on a battery holder, and the notes give no
//   positions for its parts.
// - Pippyg and Pipistrelle: one entry for two devices of different shapes.

const fn body(w: f32, h: f32, d: f32) -> Part {
    Part::Box {
        at: [0.0, 0.0, 0.0],
        size: [w, h, d],
    }
}

const fn bx(at: [f32; 3], size: [f32; 3]) -> Part {
    Part::Box { at, size }
}

const fn cyl(at: [f32; 3], axis: u8, radius: f32, length: f32) -> Part {
    Part::Cylinder {
        at,
        axis,
        radius,
        length,
    }
}

const fn panel(at: [f32; 3], size: [f32; 2]) -> Part {
    Part::Panel { at, size }
}

/// A cylinder between two points (one capsule of a tilted pair).
const fn tube(from: [f32; 3], to: [f32; 3], r: f32) -> Part {
    Part::Cone {
        from,
        to,
        r_from: r,
        r_to: r,
    }
}

const fn cone(from: [f32; 3], to: [f32; 3], r_from: f32, r_to: f32) -> Part {
    Part::Cone {
        from,
        to,
        r_from,
        r_to,
    }
}

// Ultrasonic microphone flush with the left end; mounting brackets at the
// top and bottom (bracket size estimated).
const SM_MINI_BAT: &[Part] = &[
    body(134.6, 124.4, 35.5),
    cyl([-67.8, 0.0, 0.0], 0, 6.0, 1.0),
    bx([0.0, 68.2, -15.0], [40.0, 12.0, 4.0]),
    bx([0.0, -68.2, -15.0], [40.0, 12.0, 4.0]),
];

// Hinge spine down the left, latch handle on the front right, mounting
// flanges at the top and bottom. The microphone is on a cable, so not drawn.
const SM4BAT_FS: &[Part] = &[
    body(152.0, 218.0, 78.0),
    cyl([-74.0, 0.0, 36.0], 1, 4.0, 190.0),
    bx([62.0, 0.0, 43.0], [12.0, 50.0, 8.0]),
    bx([0.0, 116.0, -33.0], [100.0, 14.0, 6.0]),
    bx([0.0, -116.0, -33.0], [100.0, 14.0, 6.0]),
];

// Latch on the top edge, lid hinge along the lower edge, a mounting loop on
// each side and a tab at the top of the back.
const SM_MICRO_2: &[Part] = &[
    body(71.0, 102.0, 35.0),
    bx([0.0, 53.0, 12.0], [20.0, 4.0, 8.0]),
    cyl([0.0, -50.0, 16.0], 0, 2.5, 50.0),
    bx([-38.5, 0.0, -6.0], [6.0, 24.0, 10.0]),
    bx([38.5, 0.0, -6.0], [6.0, 24.0, 10.0]),
    bx([0.0, 43.0, -20.5], [20.0, 16.0, 6.0]),
];

// Echo Meter Touch 2 and 2 Pro share one shell: the phone plug on the bottom
// edge, the horn opening on the top edge. 13 mm is the middle of the stated
// 10 to 16 mm thickness.
const ECHO_METER_TOUCH: &[Part] = &[
    body(48.0, 35.0, 13.0),
    bx([0.0, -20.8, 0.0], [8.4, 6.6, 2.6]),
    cone([0.0, 9.5, 0.0], [0.0, 17.5, 0.0], 2.0, 5.5),
];

// USB-C plug in the middle of the bottom edge; microphone opening near one
// end of the top edge (which end is a guess), a screw at each end.
const U384: &[Part] = &[
    body(43.0, 35.0, 13.0),
    bx([0.0, -20.8, 0.0], [8.4, 6.6, 2.6]),
    cyl([-11.0, 18.0, 0.0], 1, 4.0, 1.0),
    cyl([-18.0, 17.75, 0.0], 1, 1.5, 0.5),
    cyl([18.0, 17.75, 0.0], 1, 1.5, 0.5),
];

// The microphone is a small horn on the top end. Red LED near the top of the
// front, USB socket in the bottom end.
const M500: &[Part] = &[
    body(43.0, 114.0, 13.0),
    cone([0.0, 57.0, 0.0], [0.0, 72.0, 0.0], 1.5, 5.0),
    cyl([0.0, 48.0, 7.0], 2, 1.5, 1.0),
    bx([0.0, -57.0, 0.0], [8.0, 0.0, 4.0]),
];

// The microphone is a separate cylinder standing on the top end. Portrait
// screen on the left of the front, two thumbwheels in the right side.
const D1000X: &[Part] = &[
    body(80.0, 170.0, 35.0),
    cyl([0.0, 89.0, 0.0], 1, 9.0, 8.0),
    cyl([0.0, 120.5, 0.0], 1, 15.0, 55.0),
    panel([-17.0, 32.0, 17.5], [36.0, 51.0]),
    cyl([40.0, 44.0, 0.0], 0, 10.0, 6.0),
    cyl([40.0, 20.0, 0.0], 0, 10.0, 6.0),
];

// Lies flat; the display is on the top face, towards the back. Which side
// has the microphone is not known, so it is not drawn.
const D500X: &[Part] = &[
    body(165.0, 53.0, 170.0),
    bx([0.0, 26.5, -35.0], [66.0, 0.0, 40.0]),
];

// Microphone turret on the top end, off centre (which side is a guess).
// Display across the top of the front, speaker grille in the middle,
// FREQUENCY wheel in the left side and VOLUME wheel in the right.
const D240X: &[Part] = &[
    body(60.0, 119.0, 25.0),
    cyl([12.0, 62.0, 0.0], 1, 5.0, 5.0),
    panel([0.0, 44.0, 12.5], [52.0, 24.0]),
    cyl([0.0, -8.0, 12.5], 2, 8.0, 0.0),
    cyl([-30.0, 20.0, 0.0], 0, 9.0, 6.0),
    cyl([30.0, 20.0, 0.0], 0, 9.0, 6.0),
];

// Long box (160 mm deep) with a bumper frame round each end. The front end
// has the XLR socket for the microphone, the rear end the gain knob; a large
// push button on top near the microphone end.
const USG_116H: &[Part] = &[
    body(65.0, 32.0, 160.0),
    bx([0.0, 0.0, 73.0], [69.0, 36.0, 14.0]),
    bx([0.0, 0.0, -73.0], [69.0, 36.0, 14.0]),
    cyl([-14.0, 0.0, 87.5], 2, 11.0, 15.0),
    cyl([-18.0, 0.0, -87.5], 2, 10.0, 15.0),
    cyl([0.0, 16.5, 55.0], 1, 12.5, 1.0),
];

// Microphone capsule on a short stem at the top right, GPS bump beside it.
// Wide display across the upper third, a row of three keys under it.
const BATLOGGER_M: &[Part] = &[
    body(80.0, 155.0, 38.0),
    cyl([20.0, 83.5, 0.0], 1, 3.0, 12.0),
    cyl([20.0, 99.5, 0.0], 1, 7.0, 20.0),
    bx([0.0, 80.5, 0.0], [18.0, 6.0, 22.0]),
    panel([0.0, 42.0, 19.0], [66.0, 26.0]),
    panel([-18.0, 15.0, 19.0], [12.0, 10.0]),
    panel([0.0, 15.0, 19.0], [12.0, 10.0]),
    panel([18.0, 15.0, 19.0], [12.0, 10.0]),
];

// Portrait display in the head, the microphone module on the back at the
// top, a 4-way pad below the display. The narrower handle is not drawn.
const BATLOGGER_M2: &[Part] = &[
    body(70.0, 220.0, 46.0),
    panel([0.0, 58.0, 23.0], [52.0, 78.0]),
    bx([0.0, 100.0, -31.0], [30.0, 20.0, 16.0]),
    cyl([0.0, -12.0, 23.0], 2, 12.0, 0.0),
    cyl([0.0, -12.0, 23.0], 2, 4.5, 0.0),
];

// Directional cone along the top edge (inside the stated height), power
// button under it, 5-inch portrait screen in the middle and lower front.
const WALKABOUT: &[Part] = &[
    body(100.0, 180.0, 28.0),
    bx([0.0, 82.0, 0.0], [100.0, 16.0, 30.0]),
    cyl([0.0, 66.0, 14.0], 2, 4.0, 0.0),
    panel([0.0, -18.0, 14.0], [64.0, 112.0]),
];

// Closed case: microphone and power sockets side by side near one end of the
// outer face, two latches on one long side (bottom here; which side is a
// guess).
const SWIFT: &[Part] = &[
    body(182.0, 119.0, 43.0),
    cyl([70.0, -10.0, 24.5], 2, 7.0, 6.0),
    cyl([50.0, -10.0, 24.5], 2, 6.0, 6.0),
    bx([-40.0, -62.5, 0.0], [22.0, 6.0, 16.0]),
    bx([40.0, -62.5, 0.0], [22.0, 6.0, 16.0]),
];

// A tube with a screw cap at each end: the microphone opening in the top cap,
// the cable leaving the bottom one.
const ULTRAMIC_384K: &[Part] = &[
    cyl([0.0, 0.0, 0.0], 1, 12.7, 160.0),
    cyl([0.0, 72.0, 0.0], 1, 13.2, 16.0),
    cyl([0.0, -72.0, 0.0], 1, 13.2, 16.0),
    cyl([0.0, 80.0, 0.0], 1, 5.0, 0.0),
    cone([0.0, -80.0, 0.0], [0.0, -90.0, 0.0], 7.0, 3.5),
];

// Two 14.6 mm capsules crossed in X-Y on the top end (capsule length
// estimated), touchscreen above a large wheel.
const PORTACAPTURE_X8: &[Part] = &[
    body(77.0, 205.6, 40.0),
    tube([10.0, 102.8, 4.0], [-25.0, 137.8, 4.0], 7.3),
    tube([-10.0, 102.8, -4.0], [25.0, 137.8, -4.0], 7.3),
    panel([0.0, 50.0, 20.0], [54.0, 72.0]),
    cyl([0.0, -40.0, 21.5], 2, 18.0, 3.0),
];

// The stated height runs to the top of the microphones: the directional pair
// at the top corners, the omni pair on the front near the top edge. Square
// display, wheel at the lower right.
const DR_100MKIII: &[Part] = &[
    body(80.0, 155.7, 35.0),
    cyl([-28.0, 69.85, 0.0], 1, 8.0, 16.0),
    cyl([28.0, 69.85, 0.0], 1, 8.0, 16.0),
    cyl([-10.0, 68.0, 17.5], 2, 4.0, 0.0),
    cyl([10.0, 68.0, 17.5], 2, 4.0, 0.0),
    panel([0.0, 30.0, 17.5], [40.0, 40.0]),
    cyl([18.0, -42.0, 18.5], 2, 14.0, 2.0),
];

// Two capsules at the top corners angled outwards (inside the stated size),
// small display, large round button pad in the lower half.
const DR_05X: &[Part] = &[
    body(61.0, 141.0, 26.0),
    tube([-19.0, 60.0, 0.0], [-25.0, 66.0, 0.0], 6.0),
    tube([19.0, 60.0, 0.0], [25.0, 66.0, 0.0], 6.0),
    panel([0.0, 32.0, 13.0], [36.0, 20.0]),
    cyl([0.0, -32.0, 13.0], 2, 22.0, 0.0),
];

// X-Y capsules crossed between two raised guards on the top end, landscape
// display, round REC button.
const H4N_PRO: &[Part] = &[
    body(73.0, 157.2, 37.0),
    bx([-31.0, 94.6, 0.0], [10.0, 32.0, 26.0]),
    bx([31.0, 94.6, 0.0], [10.0, 32.0, 26.0]),
    tube([9.0, 82.0, 3.0], [-15.0, 106.0, 3.0], 8.0),
    tube([-9.0, 82.0, -3.0], [15.0, 106.0, -3.0], 8.0),
    panel([0.0, 35.0, 18.5], [44.0, 24.0]),
    cyl([22.0, -22.0, 18.5], 2, 6.0, 0.0),
];

// The XYH-5 capsule on the top end: a block with crossed X-Y capsules above
// it. Display directly below the capsule, two input knobs under that.
const ZOOM_H5: &[Part] = &[
    body(66.8, 135.2, 42.1),
    bx([0.0, 79.6, 0.0], [62.0, 24.0, 38.0]),
    tube([8.0, 92.0, 3.0], [-16.0, 116.0, 3.0], 9.0),
    tube([-8.0, 92.0, -3.0], [16.0, 116.0, -3.0], 9.0),
    panel([0.0, 47.0, 21.05], [44.0, 24.0]),
    cyl([-15.0, 16.0, 24.05], 2, 8.0, 6.0),
    cyl([15.0, 16.0, 24.05], 2, 8.0, 6.0),
];

// Lies flat, no microphones. The end with the two XLR inputs faces the
// viewer; feet at the corners underneath. Where the display sits on the top
// face was not seen, so it is not drawn.
const ZOOM_F3: &[Part] = &[
    body(75.0, 47.8, 77.3),
    cyl([-18.0, 0.0, 40.15], 2, 10.0, 3.0),
    cyl([18.0, 0.0, 40.15], 2, 10.0, 3.0),
    cyl([-30.0, -24.9, 31.0], 1, 4.0, 2.0),
    cyl([30.0, -24.9, 31.0], 1, 4.0, 2.0),
    cyl([-30.0, -24.9, -31.0], 1, 4.0, 2.0),
    cyl([30.0, -24.9, -31.0], 1, 4.0, 2.0),
];

// Two capsules side by side on the top end under an arched guard (drawn as
// a flat frame), display in the upper third, round control pad.
const PCM_A10: &[Part] = &[
    body(39.2, 109.5, 16.0),
    cyl([-9.0, 60.75, 0.0], 1, 5.0, 12.0),
    cyl([9.0, 60.75, 0.0], 1, 5.0, 12.0),
    bx([0.0, 62.75, 0.0], [38.0, 16.0, 0.0]),
    panel([0.0, 28.0, 8.0], [32.0, 32.0]),
    cyl([0.0, -28.0, 8.0], 2, 11.0, 0.0),
];

// Two large capsules crossed in X-Y inside a tall guard frame (drawn flat),
// large display, REC LEVEL dial in the right side, control pad lower left.
const PCM_D100: &[Part] = &[
    body(72.0, 156.8, 32.7),
    tube([14.0, 80.0, 5.0], [-4.0, 98.0, 5.0], 9.0),
    tube([-14.0, 80.0, -5.0], [4.0, 98.0, -5.0], 9.0),
    bx([0.0, 94.4, 0.0], [66.0, 32.0, 0.0]),
    panel([0.0, 22.0, 16.35], [56.0, 44.0]),
    cyl([39.0, 22.0, 0.0], 0, 12.0, 6.0),
    cyl([-16.0, -45.0, 16.35], 2, 12.0, 0.0),
];

// Two large capsules standing out from the top corners in a V, display in
// the upper third (the maker's 30.1 x 35.4 mm), four-way pad, REC LEVEL dial
// in the right side.
const LS_5: &[Part] = &[
    body(48.0, 131.5, 22.4),
    tube([-13.0, 65.75, 2.0], [-22.0, 84.0, 7.0], 6.0),
    tube([13.0, 65.75, 2.0], [22.0, 84.0, 7.0], 6.0),
    panel([0.0, 34.0, 11.2], [30.1, 35.4]),
    cyl([0.0, -18.0, 11.2], 2, 11.0, 0.0),
    cyl([26.0, 22.0, 0.0], 0, 8.0, 4.0),
];

// Low wide box, no microphones: three gain knobs and the small screen on the
// front, the AA battery sled on the back (sled size estimated).
const MIXPRE_3_II: &[Part] = &[
    body(144.0, 36.0, 110.0),
    cyl([-56.0, 0.0, 60.0], 2, 8.0, 10.0),
    cyl([-36.0, 0.0, 60.0], 2, 8.0, 10.0),
    cyl([-16.0, 0.0, 60.0], 2, 8.0, 10.0),
    panel([16.0, 0.0, 55.0], [32.0, 26.0]),
    bx([0.0, 0.0, -65.0], [80.0, 30.0, 20.0]),
];
