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
        telltale_rates: &[],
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
        telltale_rates: &[],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Song-Meter-Mini-Bat-2-User-Guide/Audio-Specifications?contentId=u_Ja3OPCew~9G8NhOMOumQ")],
        size_mm: Some([142.0, 120.0, 40.0]),
        shape: SM_MINI_BAT_2,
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
        measured: "",
        sources: &[("Wildlife Acoustics user guide", "https://answers.wildlifeacoustics.com/r/en-US/Echo-Meter-Touch-User-Guide/Android/Audio-and-Microphone-Specifications?contentId=00VPRJ5i8Aq_rOIA_vISAQ")],
        size_mm: Some([48.0, 35.0, 13.0]),
        shape: ECHO_METER_TOUCH,
    },
    KnownDevice {
        id: "em3",
        name: "Wildlife Acoustics EM3",
        kind: DeviceKind::BatDetector,
        aliases: &["echometerem3", "wildlifeacousticsem3", "em3plus"],
        adc_bits: None,
        files: "WAV or zero-crossing files",
        expect: Expect::Unknown,
        rates: &[],
        telltale_rates: &[38_400],
        measured: "The 3 files from this detector in the app's test library are at 38.4 kHz.",
        sources: &[],
        size_mm: None,
        shape: Shape::NONE,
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
        measured: "7 of the 31 AudioMoth files in the app's test library show a 12-bit converter in their low bits; the low-bit test gave no result on 22.",
        sources: &[("AudioMoth firmware source", "https://github.com/OpenAcousticDevices/AudioMoth-Project")],
        size_mm: Some([58.0, 48.0, 15.0]),
        shape: AUDIOMOTH,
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
        telltale_rates: &[333_333, 375_000, 400_000],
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
        telltale_rates: &[312_500],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
        measured: "",
        sources: &[("Titley specifications", "https://www.titley-scientific.com/wp-content/uploads/2023/03/anabat_swift.pdf")],
        size_mm: Some([182.0, 119.0, 43.0]),
        shape: SWIFT,
    },
    // The Pippyg and the Pipistrelle detectors run the same firmware but
    // differ in shape. The size is the Apodemus PippyG's 60 x 50 x 24 mm,
    // stored as 50 wide and 60 tall because the reseller's photos show it
    // upright.
    KnownDevice {
        id: "pippyg",
        name: "Pippyg",
        kind: DeviceKind::PassiveRecorder,
        aliases: &["pippyg"],
        adc_bits: Some(12),
        files: "16-bit WAV files",
        expect: Expect::Processed { adc_bits: 12 },
        rates: &[384000],
        telltale_rates: &[],
        measured: "",
        sources: &[],
        size_mm: Some([50.0, 60.0, 24.0]),
        shape: PIPPYG,
    },
    KnownDevice {
        id: "pipistrelle",
        name: "Pipistrelle",
        kind: DeviceKind::BatDetector,
        aliases: &["pipistrelle", "pipmini", "batsynth"],
        adc_bits: Some(12),
        files: "16-bit WAV files",
        expect: Expect::Processed { adc_bits: 12 },
        rates: &[384000],
        telltale_rates: &[],
        measured: "",
        sources: &[],
        size_mm: None,
        shape: Shape::NONE,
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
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
        telltale_rates: &[],
        measured: "",
        sources: &[],
        size_mm: Some([144.0, 36.0, 110.0]),
        shape: MIXPRE_3_II,
    },
];

// ── Shapes ───────────────────────────────────────────────────────────────
//
// Simple solids for the Info tab's drawing, in millimetres, from the shape
// notes in mic-analysis/09-device-specs.md. The body parts come first and
// fill `size_mm`. Most positions and the sizes of small parts are estimates
// from the makers' photos and drawings; a feature whose position the notes
// give as unknown is left out. Detail parts are marks on the faces: keys,
// seams, grilles, sockets.
//
// No shape:
// - Wildlife Acoustics EM3 and Pipistrelle: no size known.

/// A shape of `body` body parts, the rest of `parts`, and `detail`.
const fn shape(body: usize, parts: &'static [Part], detail: &'static [Part]) -> Shape {
    Shape {
        body,
        parts,
        detail,
    }
}

const fn body(w: f32, h: f32, d: f32) -> Part {
    Part::Box {
        at: [0.0, 0.0, 0.0],
        size: [w, h, d],
    }
}

/// A body with the edges along `axis` rounded (axis 2: the corners seen
/// from the front).
const fn rbody(w: f32, h: f32, d: f32, axis: u8, radius: f32) -> Part {
    rbox([0.0, 0.0, 0.0], [w, h, d], axis, radius)
}

const fn rbox(at: [f32; 3], size: [f32; 3], axis: u8, radius: f32) -> Part {
    Part::Rounded {
        at,
        size,
        axis,
        radius,
    }
}

const fn prism(at: [f32; 3], axis: u8, outline: &'static [[f32; 2]], length: f32) -> Part {
    Part::Prism {
        at,
        axis,
        outline,
        length,
    }
}

/// One circle on a face: a key, a hole, an LED.
const fn ring(at: [f32; 3], axis: u8, radius: f32) -> Part {
    cyl(at, axis, radius, 0.0)
}

const fn grille(at: [f32; 3], along: u8, across: u8, size: [f32; 2], count: u8) -> Part {
    Part::Grille {
        at,
        along,
        across,
        size,
        count,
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

// Flat box with rounded corners and a snap-on lid on the front. The
// ultrasonic microphone is flush with the left end behind a mesh, the socket
// for the optional acoustic microphone is on the right end, and mounting
// brackets stand out at the top and bottom (bracket size estimated).
const SM_MINI_BAT: Shape = shape(
    1,
    &[
        rbody(134.6, 124.4, 35.5, 2, 8.0),
        bx([0.0, 68.2, -15.0], [40.0, 12.0, 4.0]),
        bx([0.0, -68.2, -15.0], [40.0, 12.0, 4.0]),
        cyl([-67.8, 0.0, 0.0], 0, 6.0, 1.0),
    ],
    &[
        rbox([0.0, 0.0, 7.0], [134.6, 124.4, 0.0], 2, 8.0),
        ring([-68.3, 0.0, 0.0], 0, 3.0),
        ring([67.3, 0.0, 0.0], 0, 5.0),
    ],
);

// Hinge spine down the left, latch handle on the front right, mounting
// flanges with slots at the top and bottom. The cover is the front part of
// the box. The microphone is on a cable, so not drawn.
const SM4BAT_FS: Shape = shape(
    1,
    &[
        rbody(152.0, 218.0, 78.0, 2, 12.0),
        cyl([-74.0, 0.0, 36.0], 1, 4.0, 190.0),
        bx([62.0, 0.0, 43.0], [12.0, 50.0, 8.0]),
        bx([0.0, 116.0, -33.0], [100.0, 14.0, 6.0]),
        bx([0.0, -116.0, -33.0], [100.0, 14.0, 6.0]),
    ],
    &[
        rbox([0.0, 0.0, 14.0], [152.0, 218.0, 0.0], 2, 12.0),
        rbox([0.0, 0.0, 39.25], [128.0, 194.0, 0.5], 2, 8.0),
        panel([-25.0, 116.0, -30.0], [24.0, 5.0]),
        panel([25.0, 116.0, -30.0], [24.0, 5.0]),
        panel([-25.0, -116.0, -30.0], [24.0, 5.0]),
        panel([25.0, -116.0, -30.0], [24.0, 5.0]),
        grille([62.0, 0.0, 47.0], 0, 1, [8.0, 36.0], 4),
    ],
);

// Latch on the top edge, lid hinge along the lower edge, a mounting loop on
// each side and a tab at the top of the back with the tripod thread under
// it. Where the microphone vent is on the front was not checked.
const SM_MICRO_2: Shape = shape(
    1,
    &[
        rbody(71.0, 102.0, 35.0, 2, 8.0),
        bx([0.0, 53.0, 12.0], [20.0, 4.0, 8.0]),
        cyl([0.0, -50.0, 16.0], 0, 2.5, 50.0),
        bx([-38.5, 0.0, -6.0], [6.0, 24.0, 10.0]),
        bx([38.5, 0.0, -6.0], [6.0, 24.0, 10.0]),
        bx([0.0, 43.0, -20.5], [20.0, 16.0, 6.0]),
    ],
    &[
        rbox([0.0, 0.0, 5.5], [71.0, 102.0, 0.0], 2, 8.0),
        ring([0.0, 30.0, -17.5], 2, 3.0),
        ring([0.0, 43.0, -23.5], 2, 3.0),
    ],
);

// Echo Meter Touch 2 and 2 Pro share one rounded red shell: the phone plug
// on the bottom edge, the horn opening on the top edge. 13 mm is the middle
// of the stated 10 to 16 mm thickness.
const ECHO_METER_TOUCH: Shape = shape(
    1,
    &[
        rbody(48.0, 35.0, 13.0, 2, 6.0),
        bx([0.0, -18.75, 0.0], [12.0, 2.5, 8.0]),
        bx([0.0, -21.8, 0.0], [8.4, 3.6, 2.6]),
        cone([0.0, 9.5, 0.0], [0.0, 17.5, 0.0], 2.0, 5.5),
    ],
    &[ring([0.0, 17.5, 0.0], 1, 3.5)],
);

// Plain slab with square edges. USB-C plug in the middle of the bottom edge;
// microphone opening near one end of the top edge (which end is a guess), a
// screw at each end.
const U384: Shape = shape(
    1,
    &[
        body(43.0, 35.0, 13.0),
        bx([0.0, -18.75, 0.0], [12.0, 2.5, 8.0]),
        bx([0.0, -21.8, 0.0], [8.4, 3.6, 2.6]),
    ],
    &[
        ring([-11.0, 17.5, 0.0], 1, 4.0),
        ring([-11.0, 17.5, 0.0], 1, 2.0),
        ring([-18.0, 17.5, 0.0], 1, 1.5),
        ring([18.0, 17.5, 0.0], 1, 1.5),
    ],
);

// A slab whose top end rises like a low roof to a point, with a small horn,
// the microphone, standing on the point. Red LED near the top of the front,
// USB socket in the bottom end.
const M500: Shape = shape(
    1,
    &[
        prism(
            [0.0, 0.0, 0.0],
            2,
            &[
                [-21.5, -57.0],
                [21.5, -57.0],
                [21.5, 50.0],
                [0.0, 57.0],
                [-21.5, 50.0],
            ],
            13.0,
        ),
        cone([0.0, 57.0, 0.0], [0.0, 72.0, 0.0], 1.5, 5.0),
    ],
    &[
        ring([0.0, 46.0, 6.5], 2, 1.5),
        bx([0.0, -57.0, 0.0], [8.0, 0.0, 4.0]),
    ],
);

// Ribbed aluminium sides between a slightly wider cap at each end. The
// microphone is a separate cylinder standing on the top end. Portrait
// screen on the left of the front with four keys beside it, a row of level
// LEDs, then the keypad: up and down on the left, ENTER in the middle over a
// small speaker grille, three keys on the right. Two thumbwheels in the
// right side.
const D1000X: Shape = shape(
    3,
    &[
        rbox([0.0, 0.0, 0.0], [76.0, 150.0, 35.0], 2, 3.0),
        rbox([0.0, 80.0, 0.0], [80.0, 10.0, 35.0], 2, 3.0),
        rbox([0.0, -80.0, 0.0], [80.0, 10.0, 35.0], 2, 3.0),
        cyl([0.0, 89.0, 0.0], 1, 9.0, 8.0),
        cyl([0.0, 120.5, 0.0], 1, 15.0, 55.0),
        panel([-17.0, 32.0, 17.5], [36.0, 51.0]),
        cyl([39.0, 44.0, 0.0], 0, 10.0, 6.0),
        cyl([39.0, 20.0, 0.0], 0, 10.0, 6.0),
    ],
    &[
        grille([-38.0, 0.0, 0.0], 1, 2, [140.0, 28.0], 5),
        grille([38.0, -30.0, 0.0], 1, 2, [80.0, 28.0], 5),
        panel([20.0, 50.0, 17.5], [10.0, 8.0]),
        panel([20.0, 38.0, 17.5], [10.0, 8.0]),
        panel([20.0, 26.0, 17.5], [10.0, 8.0]),
        panel([20.0, 14.0, 17.5], [10.0, 8.0]),
        grille([0.0, -2.0, 17.5], 1, 0, [3.0, 56.0], 8),
        panel([-24.0, -28.0, 17.5], [10.0, 7.0]),
        panel([-24.0, -40.0, 17.5], [10.0, 7.0]),
        ring([0.0, -34.0, 17.5], 2, 6.0),
        grille([0.0, -52.0, 17.5], 0, 1, [12.0, 6.0], 3),
        panel([24.0, -26.0, 17.5], [10.0, 7.0]),
        panel([24.0, -37.0, 17.5], [10.0, 7.0]),
        panel([24.0, -48.0, 17.5], [10.0, 7.0]),
    ],
);

// Lies flat. On the top face, from the back: the display, two LEDs under
// it, then the keypad: F1, F2 and on/off down the left, four arrows round
// ENTER in the middle, REC and ESC on the right. Which side has the
// microphone is not known, so it is not drawn.
const D500X: Shape = shape(
    1,
    &[
        rbody(165.0, 53.0, 170.0, 1, 5.0),
        bx([0.0, 26.5, -35.0], [66.0, 0.0, 40.0]),
    ],
    &[
        ring([-8.0, 26.5, -8.0], 1, 1.5),
        ring([8.0, 26.5, -8.0], 1, 1.5),
        bx([-55.0, 26.5, 12.0], [14.0, 0.0, 9.0]),
        bx([-55.0, 26.5, 28.0], [14.0, 0.0, 9.0]),
        bx([-55.0, 26.5, 44.0], [14.0, 0.0, 9.0]),
        ring([0.0, 26.5, 30.0], 1, 6.0),
        bx([0.0, 26.5, 15.0], [10.0, 0.0, 6.0]),
        bx([0.0, 26.5, 45.0], [10.0, 0.0, 6.0]),
        bx([-15.0, 26.5, 30.0], [6.0, 0.0, 10.0]),
        bx([15.0, 26.5, 30.0], [6.0, 0.0, 10.0]),
        bx([55.0, 26.5, 20.0], [14.0, 0.0, 9.0]),
        bx([55.0, 26.5, 36.0], [14.0, 0.0, 9.0]),
    ],
);

// Microphone turret on the top end, off centre (which side is a guess).
// Display across the top of the front; down the middle an LED, the COM key
// and two slide switches; the gain switch and overload LED lower left; a
// speaker grille; the battery cover across the bottom quarter. FREQUENCY
// wheel in the left side and VOLUME wheel in the right.
const D240X: Shape = shape(
    1,
    &[
        rbody(60.0, 119.0, 25.0, 2, 5.0),
        cyl([12.0, 62.0, 0.0], 1, 5.0, 5.0),
        panel([0.0, 44.0, 12.5], [52.0, 24.0]),
        cyl([-30.0, 20.0, 0.0], 0, 9.0, 6.0),
        cyl([30.0, 20.0, 0.0], 0, 9.0, 6.0),
    ],
    &[
        ring([0.0, 27.0, 12.5], 2, 1.2),
        ring([0.0, 20.0, 12.5], 2, 2.5),
        panel([0.0, 11.0, 12.5], [12.0, 4.0]),
        panel([0.0, 3.0, 12.5], [12.0, 4.0]),
        panel([-18.0, -6.0, 12.5], [4.0, 10.0]),
        ring([-18.0, -16.0, 12.5], 2, 1.2),
        ring([0.0, -16.0, 12.5], 2, 8.0),
        grille([0.0, -16.0, 12.5], 0, 1, [10.0, 10.0], 3),
        panel([0.0, -45.0, 12.5], [54.0, 26.0]),
    ],
);

// Long aluminium box (160 mm deep) with a bumper frame round each end. The
// front end has the XLR socket for the microphone and two small jacks; the
// rear end the gain knob, the headphone jack, the USB socket and two LEDs.
// A large push button on top near the microphone end, with the column of
// level LEDs beside it.
const USG_116H: Shape = shape(
    1,
    &[
        rbody(65.0, 32.0, 160.0, 2, 3.0),
        rbox([0.0, 0.0, 73.0], [69.0, 36.0, 14.0], 2, 5.0),
        rbox([0.0, 0.0, -73.0], [69.0, 36.0, 14.0], 2, 5.0),
        cyl([-14.0, 0.0, 87.5], 2, 11.0, 15.0),
        cyl([-18.0, 0.0, -87.5], 2, 10.0, 15.0),
        cyl([0.0, 16.5, 55.0], 1, 12.5, 1.0),
    ],
    &[
        ring([-14.0, 0.0, 95.0], 2, 7.0),
        ring([10.0, 0.0, 80.0], 2, 3.0),
        ring([22.0, 0.0, 80.0], 2, 3.0),
        ring([0.0, 0.0, -80.0], 2, 3.0),
        panel([14.0, 0.0, -80.0], [12.0, 11.0]),
        ring([27.0, 6.0, -80.0], 2, 1.5),
        ring([27.0, -6.0, -80.0], 2, 1.5),
        grille([26.0, 16.0, 55.0], 0, 2, [4.0, 24.0], 4),
    ],
);

// Waisted in the middle. Microphone capsule on a short stem at the top
// right, GPS bump beside it. Wide display across the upper third, a row of
// three keys under it, speaker holes lower left; card slot and sockets in
// the bottom end.
const BATLOGGER_M: Shape = shape(
    1,
    &[
        prism(
            [0.0, 0.0, 0.0],
            2,
            &[
                [-37.0, -77.5],
                [37.0, -77.5],
                [40.0, -74.5],
                [40.0, -40.0],
                [36.0, -15.0],
                [36.0, 15.0],
                [40.0, 40.0],
                [40.0, 74.5],
                [37.0, 77.5],
                [-37.0, 77.5],
                [-40.0, 74.5],
                [-40.0, 40.0],
                [-36.0, 15.0],
                [-36.0, -15.0],
                [-40.0, -40.0],
                [-40.0, -74.5],
            ],
            38.0,
        ),
        cyl([20.0, 83.5, 0.0], 1, 3.0, 12.0),
        cyl([20.0, 99.5, 0.0], 1, 7.0, 20.0),
        bx([0.0, 80.5, 0.0], [18.0, 6.0, 22.0]),
        panel([0.0, 42.0, 19.0], [66.0, 26.0]),
    ],
    &[
        panel([-18.0, 15.0, 19.0], [12.0, 10.0]),
        panel([0.0, 15.0, 19.0], [12.0, 10.0]),
        panel([18.0, 15.0, 19.0], [12.0, 10.0]),
        grille([-18.0, -45.0, 19.0], 0, 1, [16.0, 12.0], 4),
        bx([-15.0, -77.5, 0.0], [20.0, 0.0, 3.0]),
        ring([8.0, -77.5, 0.0], 1, 3.0),
        ring([22.0, -77.5, 0.0], 1, 3.0),
    ],
);

// A paddle: the wide head holds a portrait display, then narrows into the
// handle. The microphone module is on the back of the head at the top.
// Three keys under the display, a 4-way pad at the top of the handle, the
// voice microphone and light sensor above the display.
const BATLOGGER_M2: Shape = shape(
    1,
    &[
        prism(
            [0.0, 0.0, 0.0],
            2,
            &[
                [-22.0, -110.0],
                [22.0, -110.0],
                [25.0, -107.0],
                [25.0, -12.0],
                [35.0, 4.0],
                [35.0, 102.0],
                [27.0, 110.0],
                [-27.0, 110.0],
                [-35.0, 102.0],
                [-35.0, 4.0],
                [-25.0, -12.0],
                [-25.0, -107.0],
            ],
            46.0,
        ),
        panel([0.0, 58.0, 23.0], [52.0, 78.0]),
        bx([0.0, 100.0, -31.0], [30.0, 20.0, 16.0]),
    ],
    &[
        panel([-15.0, 11.0, 23.0], [10.0, 6.0]),
        panel([0.0, 11.0, 23.0], [10.0, 6.0]),
        panel([15.0, 11.0, 23.0], [10.0, 6.0]),
        ring([0.0, -14.0, 23.0], 2, 12.0),
        ring([0.0, -14.0, 23.0], 2, 4.5),
        ring([-8.0, 103.0, 23.0], 2, 1.5),
        ring([8.0, 103.0, 23.0], 2, 1.5),
    ],
);

// Rounded slab like a thick phone. The directional cone is a low cap along
// the top edge (inside the stated height); power button under it with the
// vents to its right; 5-inch portrait screen in the middle and lower front,
// voice microphone under it. Record button, scroll wheel and menu button in
// the left edge near the top; microphone jack in the right edge.
const WALKABOUT: Shape = shape(
    1,
    &[
        rbody(100.0, 180.0, 28.0, 2, 12.0),
        rbox([0.0, 82.0, 0.0], [100.0, 16.0, 30.0], 2, 6.0),
        panel([0.0, -18.0, 14.0], [64.0, 112.0]),
        cyl([-50.0, 40.0, 0.0], 0, 6.0, 4.0),
    ],
    &[
        ring([0.0, 66.0, 14.0], 2, 4.0),
        grille([30.0, 66.0, 14.0], 0, 1, [12.0, 6.0], 3),
        ring([0.0, -80.0, 14.0], 2, 1.0),
        bx([-50.0, 55.0, 0.0], [0.0, 8.0, 6.0]),
        bx([-50.0, 25.0, 0.0], [0.0, 8.0, 6.0]),
        ring([50.0, 50.0, 0.0], 0, 3.0),
    ],
);

// Closed case with rounded corners that opens as a clamshell: microphone
// and power sockets side by side near one end of the outer face with the
// Check LED above them, two latches on one long side (bottom here; which
// side is a guess).
const SWIFT: Shape = shape(
    1,
    &[
        rbody(182.0, 119.0, 43.0, 2, 14.0),
        cyl([70.0, -10.0, 24.5], 2, 7.0, 6.0),
        cyl([50.0, -10.0, 24.5], 2, 6.0, 6.0),
        bx([-40.0, -62.5, 0.0], [22.0, 6.0, 16.0]),
        bx([40.0, -62.5, 0.0], [22.0, 6.0, 16.0]),
    ],
    &[
        rbox([0.0, 0.0, 0.0], [182.0, 119.0, 0.0], 2, 14.0),
        ring([70.0, -10.0, 27.5], 2, 3.0),
        ring([60.0, 8.0, 21.5], 2, 2.0),
        grille([-40.0, -65.5, 0.0], 0, 2, [16.0, 10.0], 3),
        grille([40.0, -65.5, 0.0], 0, 2, [16.0, 10.0], 3),
    ],
);

// A tube with a screw cap at each end: the microphone opening, covered by a
// membrane, in the top cap; the cable leaving the bottom one.
const ULTRAMIC_384K: Shape = shape(
    1,
    &[
        cyl([0.0, 0.0, 0.0], 1, 12.7, 160.0),
        cyl([0.0, 72.0, 0.0], 1, 13.2, 16.0),
        cyl([0.0, -72.0, 0.0], 1, 13.2, 16.0),
        cone([0.0, -80.0, 0.0], [0.0, -90.0, 0.0], 7.0, 3.5),
    ],
    &[
        ring([0.0, 80.0, 0.0], 1, 5.0),
        ring([0.0, 80.0, 0.0], 1, 3.0),
    ],
);

// Two 14.6 mm capsules crossed in X-Y on lock rings on the top end (capsule
// length estimated). Touchscreen over the upper part of the front, a large
// wheel with four keys round it below. Two combo jacks high in each side.
const PORTACAPTURE_X8: Shape = shape(
    1,
    &[
        rbody(77.0, 205.6, 40.0, 2, 8.0),
        cyl([10.0, 104.8, 4.0], 1, 8.5, 4.0),
        cyl([-10.0, 104.8, -4.0], 1, 8.5, 4.0),
        tube([10.0, 106.8, 4.0], [-25.0, 137.8, 4.0], 7.3),
        tube([-10.0, 106.8, -4.0], [25.0, 137.8, -4.0], 7.3),
        panel([0.0, 50.0, 20.0], [56.0, 80.0]),
        cyl([0.0, -45.0, 21.5], 2, 18.0, 3.0),
    ],
    &[
        panel([0.0, 50.0, 20.0], [48.0, 70.0]),
        ring([0.0, -45.0, 23.0], 2, 6.0),
        ring([-28.0, -27.0, 20.0], 2, 3.5),
        ring([28.0, -27.0, 20.0], 2, 3.5),
        ring([-28.0, -63.0, 20.0], 2, 3.5),
        ring([28.0, -63.0, 20.0], 2, 3.5),
        ring([-38.5, 75.0, 0.0], 0, 8.0),
        ring([-38.5, 50.0, 0.0], 0, 8.0),
        ring([38.5, 75.0, 0.0], 0, 8.0),
        ring([38.5, 50.0, 0.0], 0, 8.0),
        grille([0.0, -102.8, 0.0], 0, 2, [40.0, 20.0], 4),
    ],
);

// Squared box. The stated height runs to the top of the microphones: the
// directional pair at the top corners, the omni pair on the front near the
// top edge, the two small input jacks between them. Square display, three
// slide switches under it, transport keys lower left, wheel lower right.
// The two XLR combo jacks are in the bottom end.
const DR_100MKIII: Shape = shape(
    1,
    &[
        body(80.0, 155.7, 35.0),
        cyl([-28.0, 69.85, 0.0], 1, 8.0, 16.0),
        cyl([28.0, 69.85, 0.0], 1, 8.0, 16.0),
        panel([0.0, 30.0, 17.5], [40.0, 40.0]),
        cyl([18.0, -42.0, 18.5], 2, 14.0, 2.0),
    ],
    &[
        ring([-10.0, 68.0, 17.5], 2, 4.0),
        ring([10.0, 68.0, 17.5], 2, 4.0),
        ring([-8.0, 77.85, 0.0], 1, 3.0),
        ring([8.0, 77.85, 0.0], 1, 3.0),
        panel([-20.0, 2.0, 17.5], [8.0, 4.0]),
        panel([0.0, 2.0, 17.5], [8.0, 4.0]),
        panel([20.0, 2.0, 17.5], [8.0, 4.0]),
        panel([-24.0, -30.0, 17.5], [11.0, 7.0]),
        panel([-10.0, -30.0, 17.5], [11.0, 7.0]),
        panel([-24.0, -44.0, 17.5], [11.0, 7.0]),
        panel([-10.0, -44.0, 17.5], [11.0, 7.0]),
        ring([18.0, -42.0, 19.5], 2, 5.0),
        ring([-20.0, -77.85, 0.0], 1, 10.0),
        ring([20.0, -77.85, 0.0], 1, 10.0),
    ],
);

// Slim box that narrows slightly towards the bottom. Two capsules at the
// top corners angled outwards (inside the stated size) with the input jack
// between them; small display, two round keys under it, large round key pad
// in the lower half.
const DR_05X: Shape = shape(
    1,
    &[
        prism(
            [0.0, 0.0, 0.0],
            2,
            &[
                [-24.0, -70.5],
                [24.0, -70.5],
                [27.0, -67.5],
                [30.5, 62.5],
                [26.5, 70.5],
                [-26.5, 70.5],
                [-30.5, 62.5],
                [-27.0, -67.5],
            ],
            26.0,
        ),
        tube([-19.0, 60.0, 0.0], [-25.0, 66.0, 0.0], 6.0),
        tube([19.0, 60.0, 0.0], [25.0, 66.0, 0.0], 6.0),
        panel([0.0, 32.0, 13.0], [36.0, 20.0]),
        cyl([0.0, -32.0, 13.0], 2, 22.0, 0.0),
    ],
    &[
        ring([0.0, 70.5, 0.0], 1, 3.0),
        ring([-11.0, 13.0, 13.0], 2, 4.0),
        ring([11.0, 13.0, 13.0], 2, 4.0),
        ring([0.0, -32.0, 13.0], 2, 7.0),
    ],
);

// Waisted box. X-Y capsules crossed between two raised guards on the top
// end; landscape display, four small keys under it, then four transport
// keys and the round REC key. Two XLR combo jacks in the bottom end.
const H4N_PRO: Shape = shape(
    1,
    &[
        prism(
            [0.0, 0.0, 0.0],
            2,
            &[
                [-32.5, -78.6],
                [32.5, -78.6],
                [36.5, -74.6],
                [36.5, -30.0],
                [32.5, 0.0],
                [36.5, 30.0],
                [36.5, 74.6],
                [32.5, 78.6],
                [-32.5, 78.6],
                [-36.5, 74.6],
                [-36.5, 30.0],
                [-32.5, 0.0],
                [-36.5, -30.0],
                [-36.5, -74.6],
            ],
            37.0,
        ),
        rbox([-31.0, 94.6, 0.0], [10.0, 32.0, 26.0], 0, 4.0),
        rbox([31.0, 94.6, 0.0], [10.0, 32.0, 26.0], 0, 4.0),
        tube([9.0, 82.0, 3.0], [-15.0, 106.0, 3.0], 8.0),
        tube([-9.0, 82.0, -3.0], [15.0, 106.0, -3.0], 8.0),
        panel([0.0, 38.0, 18.5], [44.0, 24.0]),
    ],
    &[
        panel([-21.0, 18.0, 18.5], [8.0, 4.0]),
        panel([-7.0, 18.0, 18.5], [8.0, 4.0]),
        panel([7.0, 18.0, 18.5], [8.0, 4.0]),
        panel([21.0, 18.0, 18.5], [8.0, 4.0]),
        panel([-24.0, -14.0, 18.5], [9.0, 7.0]),
        panel([-12.0, -14.0, 18.5], [9.0, 7.0]),
        panel([0.0, -14.0, 18.5], [9.0, 7.0]),
        panel([12.0, -14.0, 18.5], [9.0, 7.0]),
        ring([25.0, -14.0, 18.5], 2, 5.0),
        ring([-20.0, -78.6, 0.0], 1, 10.0),
        ring([20.0, -78.6, 0.0], 1, 10.0),
        ring([0.0, -78.6, 0.0], 1, 3.0),
    ],
);

// The XYH-5 capsule on the top end: a block with its own level knob on the
// front and crossed X-Y capsules above it. Display directly below the
// capsule, two input knobs under a guard bar, a row of four track keys,
// then four transport keys and the round REC key. Two XLR combo jacks in
// the bottom end.
const ZOOM_H5: Shape = shape(
    1,
    &[
        rbody(66.8, 135.2, 42.1, 2, 6.0),
        rbox([0.0, 79.6, 0.0], [62.0, 24.0, 38.0], 2, 5.0),
        tube([8.0, 92.0, 3.0], [-16.0, 116.0, 3.0], 9.0),
        tube([-8.0, 92.0, -3.0], [16.0, 116.0, -3.0], 9.0),
        panel([0.0, 47.0, 21.05], [44.0, 24.0]),
        cyl([-15.0, 18.0, 24.05], 2, 8.0, 6.0),
        cyl([15.0, 18.0, 24.05], 2, 8.0, 6.0),
        bx([0.0, 29.0, 23.05], [56.0, 3.0, 4.0]),
    ],
    &[
        cyl([0.0, 79.6, 21.0], 2, 5.0, 4.0),
        panel([-21.0, 2.0, 21.05], [8.0, 5.0]),
        panel([-7.0, 2.0, 21.05], [8.0, 5.0]),
        panel([7.0, 2.0, 21.05], [8.0, 5.0]),
        panel([21.0, 2.0, 21.05], [8.0, 5.0]),
        panel([-23.0, -16.0, 21.05], [8.0, 6.0]),
        panel([-12.0, -16.0, 21.05], [8.0, 6.0]),
        panel([-1.0, -16.0, 21.05], [8.0, 6.0]),
        panel([10.0, -16.0, 21.05], [8.0, 6.0]),
        ring([22.0, -16.0, 21.05], 2, 4.5),
        ring([-17.0, -67.6, 0.0], 1, 10.0),
        ring([17.0, -67.6, 0.0], 1, 10.0),
    ],
);

// Lies flat, no microphones. The end with the two XLR inputs faces the
// viewer; the headphone and line jacks and two volume keys are on the far
// end; feet at the corners underneath. Where the display sits on the top
// face was not seen, so it is not drawn.
const ZOOM_F3: Shape = shape(
    1,
    &[
        rbody(75.0, 47.8, 77.3, 1, 6.0),
        cyl([-18.0, 0.0, 40.15], 2, 10.0, 3.0),
        cyl([18.0, 0.0, 40.15], 2, 10.0, 3.0),
        cyl([-30.0, -24.9, 31.0], 1, 4.0, 2.0),
        cyl([30.0, -24.9, 31.0], 1, 4.0, 2.0),
        cyl([-30.0, -24.9, -31.0], 1, 4.0, 2.0),
        cyl([30.0, -24.9, -31.0], 1, 4.0, 2.0),
    ],
    &[
        ring([-18.0, 0.0, 41.65], 2, 7.0),
        ring([18.0, 0.0, 41.65], 2, 7.0),
        ring([-22.0, 0.0, -38.65], 2, 3.0),
        ring([-8.0, 0.0, -38.65], 2, 3.0),
        panel([10.0, 0.0, -38.65], [8.0, 5.0]),
        panel([22.0, 0.0, -38.65], [8.0, 5.0]),
    ],
);

// Two capsules side by side on the top end under an arched guard (drawn as
// a flat frame). Peak LED over the display, a row of three small keys,
// STOP and REC side by side, a round control pad. Volume keys in the right
// side, tripod hole in the back, headphone jack in the bottom end.
const PCM_A10: Shape = shape(
    1,
    &[
        rbody(39.2, 109.5, 16.0, 2, 5.0),
        cyl([-9.0, 60.75, 0.0], 1, 5.0, 12.0),
        cyl([9.0, 60.75, 0.0], 1, 5.0, 12.0),
        bx([0.0, 62.75, 0.0], [38.0, 16.0, 0.0]),
        panel([0.0, 28.0, 8.0], [32.0, 32.0]),
        cyl([0.0, -30.0, 8.0], 2, 11.0, 0.0),
    ],
    &[
        ring([0.0, 48.0, 8.0], 2, 1.0),
        panel([-11.0, 6.0, 8.0], [7.0, 3.5]),
        panel([0.0, 6.0, 8.0], [7.0, 3.5]),
        panel([11.0, 6.0, 8.0], [7.0, 3.5]),
        panel([-8.0, -7.0, 8.0], [12.0, 6.0]),
        ring([8.0, -7.0, 8.0], 2, 3.5),
        ring([0.0, -30.0, 8.0], 2, 4.0),
        bx([19.6, 30.0, 0.0], [0.0, 7.0, 4.0]),
        bx([19.6, 21.0, 0.0], [0.0, 7.0, 4.0]),
        ring([0.0, 0.0, -8.0], 2, 3.0),
        ring([0.0, -54.75, 0.0], 1, 2.5),
    ],
);

// Two large capsules crossed in X-Y inside a tall guard frame (drawn flat),
// peak lamps under them, large display, a round control pad lower left and
// four round keys lower right. VOLUME dial in the left side, the larger REC
// LEVEL dial in the right; speaker grille in the bottom end.
const PCM_D100: Shape = shape(
    1,
    &[
        rbody(72.0, 156.8, 32.7, 2, 5.0),
        tube([14.0, 80.0, 5.0], [-4.0, 98.0, 5.0], 9.0),
        tube([-14.0, 80.0, -5.0], [4.0, 98.0, -5.0], 9.0),
        bx([0.0, 94.4, 0.0], [66.0, 32.0, 0.0]),
        panel([0.0, 22.0, 16.35], [56.0, 44.0]),
        cyl([39.0, 22.0, 0.0], 0, 12.0, 6.0),
        cyl([-38.0, 22.0, 0.0], 0, 8.0, 4.0),
    ],
    &[
        ring([-10.0, 70.0, 16.35], 2, 1.5),
        ring([10.0, 70.0, 16.35], 2, 1.5),
        ring([-16.0, -45.0, 16.35], 2, 12.0),
        ring([-16.0, -45.0, 16.35], 2, 4.0),
        ring([12.0, -38.0, 16.35], 2, 4.5),
        ring([26.0, -38.0, 16.35], 2, 4.5),
        ring([12.0, -52.0, 16.35], 2, 4.5),
        ring([26.0, -52.0, 16.35], 2, 4.5),
        grille([0.0, -78.4, 0.0], 0, 2, [30.0, 16.0], 4),
    ],
);

// Two large capsules standing out from the top corners in a V, display in
// the upper third (the maker's 30.1 x 35.4 mm), STOP and a large REC key, a
// four-way pad, a row of five small keys. REC LEVEL dial in the right side;
// two round speaker grilles and the tripod socket on the back.
const LS_5: Shape = shape(
    1,
    &[
        rbody(48.0, 131.5, 22.4, 2, 6.0),
        tube([-13.0, 65.75, 2.0], [-22.0, 84.0, 7.0], 6.0),
        tube([13.0, 65.75, 2.0], [22.0, 84.0, 7.0], 6.0),
        panel([0.0, 34.0, 11.2], [30.1, 35.4]),
        cyl([26.0, 22.0, 0.0], 0, 8.0, 4.0),
    ],
    &[
        panel([-10.0, 6.0, 11.2], [10.0, 6.0]),
        ring([10.0, 6.0, 11.2], 2, 5.0),
        ring([0.0, -20.0, 11.2], 2, 11.0),
        ring([0.0, -20.0, 11.2], 2, 4.0),
        ring([-16.0, -50.0, 11.2], 2, 2.2),
        ring([-8.0, -50.0, 11.2], 2, 2.2),
        ring([0.0, -50.0, 11.2], 2, 2.2),
        ring([8.0, -50.0, 11.2], 2, 2.2),
        ring([16.0, -50.0, 11.2], 2, 2.2),
        ring([-12.0, 30.0, -11.2], 2, 7.0),
        ring([12.0, 30.0, -11.2], 2, 7.0),
        ring([0.0, 30.0, -11.2], 2, 2.5),
    ],
);

// Low wide box, no microphones: three gain knobs with LED rings and the
// small screen on the front, the XLR inputs in the sides (two left, one
// right), the AA battery sled on the back (sled size estimated).
const MIXPRE_3_II: Shape = shape(
    1,
    &[
        rbody(144.0, 36.0, 110.0, 1, 4.0),
        cyl([-56.0, 0.0, 60.0], 2, 7.0, 10.0),
        cyl([-36.0, 0.0, 60.0], 2, 7.0, 10.0),
        cyl([-16.0, 0.0, 60.0], 2, 7.0, 10.0),
        panel([16.0, 0.0, 55.0], [32.0, 26.0]),
        rbox([0.0, 0.0, -65.0], [80.0, 30.0, 20.0], 2, 3.0),
    ],
    &[
        ring([-56.0, 0.0, 55.0], 2, 9.5),
        ring([-36.0, 0.0, 55.0], 2, 9.5),
        ring([-16.0, 0.0, 55.0], 2, 9.5),
        ring([-72.0, 0.0, 25.0], 0, 10.0),
        ring([-72.0, 0.0, -10.0], 0, 10.0),
        ring([72.0, 0.0, 25.0], 0, 10.0),
    ],
);

// Closed weatherproof box, rounded corners, lid on the front. Two latch
// levers stand above the top edge and the hinge knuckles below the bottom
// edge, both inside the stated 120 mm height; a mounting tab at the top and
// bottom of the back. The ultrasonic microphone is the meshed opening on the
// left end (position estimated from the maker's photo); the port for the
// optional acoustic microphone is on the right end near the top.
const SM_MINI_BAT_2: Shape = shape(
    5,
    &[
        rbox([0.0, -3.25, 0.0], [142.0, 89.5, 40.0], 2, 7.0),
        bx([-24.75, 50.75, 8.0], [38.0, 18.5, 8.0]),
        bx([24.75, 50.75, 8.0], [38.0, 18.5, 8.0]),
        bx([-36.5, -54.0, 6.0], [52.0, 12.0, 10.0]),
        bx([36.5, -54.0, 6.0], [52.0, 12.0, 10.0]),
        bx([0.0, -55.0, 6.0], [8.0, 10.0, 6.0]),
        cyl([74.0, 25.0, -2.0], 0, 5.0, 6.0),
        bx([0.0, 46.0, -16.0], [16.0, 9.0, 4.0]),
        bx([0.0, -52.5, -16.0], [16.0, 9.0, 4.0]),
        cyl([-71.5, -8.0, -2.0], 0, 4.0, 1.0),
    ],
    &[
        // Lid seam and the raised panel of the lid.
        rbox([0.0, -3.25, 6.0], [142.0, 89.5, 0.0], 2, 7.0),
        rbox([0.0, -3.25, 20.25], [132.0, 79.5, 0.5], 2, 5.0),
        ring([-72.0, -8.0, -2.0], 0, 2.0),
        grille([-24.75, 50.75, 12.0], 0, 1, [30.0, 10.0], 3),
        grille([24.75, 50.75, 12.0], 0, 1, [30.0, 10.0], 3),
        grille([-36.5, -54.0, 11.0], 1, 0, [12.0, 48.0], 5),
        grille([36.5, -54.0, 11.0], 1, 0, [12.0, 48.0], 5),
    ],
);

// A bare circuit board on a holder for three AA cells, the cells running
// along the 58 mm side. The board faces the viewer. The sound hole is in the
// silkscreened microphone symbol near one corner; the mode switch sticks out
// of the bottom edge, and the micro-USB socket and microSD slot are on the
// top edge between the board and the holder. Cell size is reduced to fit
// the stated 15 mm depth.
const AUDIOMOTH: Shape = shape(
    2,
    &[
        rbox([0.0, 0.0, 6.7], [58.0, 48.0, 1.6], 2, 1.5),
        bx([0.0, 0.0, -0.8], [54.0, 44.0, 13.4]),
        bx([-6.0, -23.0, 4.9], [6.0, 2.0, 2.0]),
    ],
    &[
        cyl([0.0, 13.5, -0.8], 0, 6.2, 50.5),
        cyl([0.0, 0.0, -0.8], 0, 6.2, 50.5),
        cyl([0.0, -13.5, -0.8], 0, 6.2, 50.5),
        ring([27.0, 13.5, -0.8], 0, 3.5),
        ring([27.0, 0.0, -0.8], 0, 3.5),
        ring([27.0, -13.5, -0.8], 0, 3.5),
        ring([20.0, -19.0, 7.5], 2, 1.5),
        bx([-8.0, 22.0, 4.6], [8.0, 0.0, 2.6]),
        bx([-22.0, 22.0, 4.9], [11.0, 0.0, 1.2]),
    ],
);

// A bare board on the front of a holder for three AA cells standing upright.
// Microphone hole top left, micro-USB socket in the top edge, green LED top
// right, red LED bottom right, microSD socket bottom left, on/off switch in
// the right edge.
const PIPPYG: Shape = shape(
    2,
    &[
        rbox([0.0, 0.0, 11.2], [50.0, 60.0, 1.6], 2, 1.5),
        bx([0.0, 0.0, -4.0], [47.0, 58.0, 16.0]),
        bx([25.5, -10.0, 10.0], [3.0, 7.0, 2.0]),
    ],
    &[
        ring([-13.9, 26.4, 12.0], 2, 2.0),
        bx([4.5, 28.5, 13.3], [7.5, 3.0, 2.6]),
        ring([10.8, 26.4, 12.0], 2, 1.0),
        ring([21.5, -26.9, 12.0], 2, 1.0),
        bx([-16.7, -20.0, 12.75], [12.0, 14.0, 1.5]),
        cyl([-14.5, 0.0, -4.0], 1, 7.0, 50.5),
        cyl([0.0, 0.0, -4.0], 1, 7.0, 50.5),
        cyl([14.5, 0.0, -4.0], 1, 7.0, 50.5),
    ],
);
