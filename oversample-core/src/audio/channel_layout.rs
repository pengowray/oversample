//! Files with more than 2 channels: which speaker each channel is for, the
//! names of the channels, the pairs that can be heard in stereo, and the
//! stereo mix of all the channels.
//!
//! A source with 1 or 2 channels never has a [`ChannelLayout`].

use super::source::{ChannelView, StereoChoice};

/// Most channels a layout can describe: the speaker positions of the WAV
/// channel mask.
const MAX_SPEAKERS: usize = 18;

// Speaker positions, numbered by their bit in the WAV channel mask
// (`dwChannelMask` of WAVEFORMATEXTENSIBLE).
const FRONT_LEFT: u8 = 0;
const FRONT_RIGHT: u8 = 1;
const FRONT_CENTRE: u8 = 2;
const LFE: u8 = 3;
const BACK_LEFT: u8 = 4;
const BACK_RIGHT: u8 = 5;
const LEFT_OF_CENTRE: u8 = 6;
const RIGHT_OF_CENTRE: u8 = 7;
const BACK_CENTRE: u8 = 8;
const SIDE_LEFT: u8 = 9;
const SIDE_RIGHT: u8 = 10;
const TOP_CENTRE: u8 = 11;
const TOP_FRONT_LEFT: u8 = 12;
const TOP_FRONT_CENTRE: u8 = 13;
const TOP_FRONT_RIGHT: u8 = 14;
const TOP_BACK_LEFT: u8 = 15;
const TOP_BACK_CENTRE: u8 = 16;
const TOP_BACK_RIGHT: u8 = 17;

/// Left and right speakers that belong together, and the name of the two.
const SPEAKER_PAIRS: [(u8, u8, &str); 6] = [
    (FRONT_LEFT, FRONT_RIGHT, "Front left and right"),
    (BACK_LEFT, BACK_RIGHT, "Back left and right"),
    (
        LEFT_OF_CENTRE,
        RIGHT_OF_CENTRE,
        "Front left and right of centre",
    ),
    (SIDE_LEFT, SIDE_RIGHT, "Side left and right"),
    (TOP_FRONT_LEFT, TOP_FRONT_RIGHT, "Top front left and right"),
    (TOP_BACK_LEFT, TOP_BACK_RIGHT, "Top back left and right"),
];

/// The speaker each channel of a file is for, in the order of the file's
/// channels. Only for files with 3 channels or more.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ChannelLayout {
    speakers: [u8; MAX_SPEAKERS],
    count: u8,
}

impl ChannelLayout {
    fn new(speakers: &[u8]) -> Option<Self> {
        if !(3..=MAX_SPEAKERS).contains(&speakers.len()) {
            return None;
        }
        let mut all = [0u8; MAX_SPEAKERS];
        all[..speakers.len()].copy_from_slice(speakers);
        Some(Self {
            speakers: all,
            count: speakers.len() as u8,
        })
    }

    /// The layout given by a WAV channel mask: the channels are in the order
    /// of the mask's bits. `None` for a mask with fewer speakers than the
    /// file has channels, and for files with fewer than 3 channels.
    pub fn from_mask(mask: u64, channels: u32) -> Option<Self> {
        let speakers: Vec<u8> = (0..64u8)
            .filter(|bit| mask & (1 << bit) != 0)
            .take(channels as usize)
            .collect();
        if speakers.len() != channels as usize
            || speakers.iter().any(|&s| s as usize >= MAX_SPEAKERS)
        {
            return None;
        }
        Self::new(&speakers)
    }

    /// The layout of a WAV file, from the channel mask in its header.
    pub fn wav(header: &super::wav::WavHeader) -> Option<Self> {
        Self::from_mask(header.details.channel_mask? as u64, header.channels as u32)
    }

    /// The layout FLAC defines for each channel count (RFC 9639, section
    /// 9.1.3), or the one in the file's
    /// `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` tag. A tag of 0 means the
    /// channels are not for particular speakers.
    pub fn flac(channels: u32, mask_tag: Option<u32>) -> Option<Self> {
        let mask = match (mask_tag, channels) {
            (Some(mask), _) => mask,
            (None, 3) => 0x7,
            (None, 4) => 0x33,
            (None, 5) => 0x37,
            (None, 6) => 0x3F,
            (None, 7) => 0x70F,
            (None, 8) => 0x63F,
            _ => return None,
        };
        Self::from_mask(mask as u64, channels)
    }

    /// The channel order of Vorbis (Vorbis I specification, section 4.3.9).
    /// For a decoder that leaves the channels in the file's order.
    pub fn vorbis(channels: u32) -> Option<Self> {
        Self::new(match channels {
            3 => &[FRONT_LEFT, FRONT_CENTRE, FRONT_RIGHT],
            4 => &[FRONT_LEFT, FRONT_RIGHT, BACK_LEFT, BACK_RIGHT],
            5 => &[
                FRONT_LEFT,
                FRONT_CENTRE,
                FRONT_RIGHT,
                BACK_LEFT,
                BACK_RIGHT,
            ],
            6 => &[
                FRONT_LEFT,
                FRONT_CENTRE,
                FRONT_RIGHT,
                BACK_LEFT,
                BACK_RIGHT,
                LFE,
            ],
            7 => &[
                FRONT_LEFT,
                FRONT_CENTRE,
                FRONT_RIGHT,
                SIDE_LEFT,
                SIDE_RIGHT,
                BACK_CENTRE,
                LFE,
            ],
            8 => &[
                FRONT_LEFT,
                FRONT_CENTRE,
                FRONT_RIGHT,
                SIDE_LEFT,
                SIDE_RIGHT,
                BACK_LEFT,
                BACK_RIGHT,
                LFE,
            ],
            _ => return None,
        })
    }

    /// The channel order Web Audio defines for 4 and 6 channels, which is
    /// what `decodeAudioData` gives. It defines none for other counts over 2.
    pub fn web_audio(channels: u32) -> Option<Self> {
        match channels {
            4 => Self::from_mask(0x603, 4),
            6 => Self::from_mask(0x60F, 6),
            _ => None,
        }
    }

    /// The channel order of a track that symphonia decodes.
    pub fn symphonia(channels: &symphonia::core::audio::Channels) -> Option<Self> {
        match channels {
            symphonia::core::audio::Channels::Positioned(p) => {
                Self::from_mask(p.bits(), channels.count() as u32)
            }
            _ => None,
        }
    }

    fn speakers(&self) -> &[u8] {
        &self.speakers[..self.count as usize]
    }

    fn channel_of(&self, speaker: u8) -> Option<u32> {
        self.speakers()
            .iter()
            .position(|&s| s == speaker)
            .map(|i| i as u32)
    }

    /// The layout has left and right speakers at the back or the side, but
    /// not both. Their channels are then called "Surround": files with 5.1
    /// channels use either position for them.
    fn one_surround_pair(&self) -> bool {
        self.channel_of(BACK_LEFT).is_some() != self.channel_of(SIDE_LEFT).is_some()
    }

    /// Name and short name of channel `channel`: "Surround left", "SL".
    fn names(&self, channel: u32) -> Option<(&'static str, &'static str)> {
        let speaker = *self.speakers().get(channel as usize)?;
        Some(match speaker {
            BACK_LEFT | SIDE_LEFT if self.one_surround_pair() => ("Surround left", "SL"),
            BACK_RIGHT | SIDE_RIGHT if self.one_surround_pair() => ("Surround right", "SR"),
            FRONT_LEFT => ("Front left", "L"),
            FRONT_RIGHT => ("Front right", "R"),
            FRONT_CENTRE => ("Centre", "C"),
            // Low-frequency effects. Few people know the abbreviation.
            LFE => ("LFE (bass)", "LFE"),
            BACK_LEFT => ("Back left", "BL"),
            BACK_RIGHT => ("Back right", "BR"),
            LEFT_OF_CENTRE => ("Front left of centre", "LC"),
            RIGHT_OF_CENTRE => ("Front right of centre", "RC"),
            BACK_CENTRE => ("Back centre", "BC"),
            SIDE_LEFT => ("Side left", "SL"),
            SIDE_RIGHT => ("Side right", "SR"),
            TOP_CENTRE => ("Top centre", "TC"),
            TOP_FRONT_LEFT => ("Top front left", "TFL"),
            TOP_FRONT_CENTRE => ("Top front centre", "TFC"),
            TOP_FRONT_RIGHT => ("Top front right", "TFR"),
            TOP_BACK_LEFT => ("Top back left", "TBL"),
            TOP_BACK_CENTRE => ("Top back centre", "TBC"),
            _ => ("Top back right", "TBR"),
        })
    }

    fn pair_name(&self, a: u32, b: u32) -> Option<String> {
        let (left, right) = (
            *self.speakers().get(a as usize)?,
            *self.speakers().get(b as usize)?,
        );
        let together = SPEAKER_PAIRS
            .iter()
            .find(|&&(l, r, _)| (l, r) == (left, right));
        Some(match together {
            Some((BACK_LEFT | SIDE_LEFT, ..)) if self.one_surround_pair() => {
                "Surround left and right".to_string()
            }
            Some((_, _, name)) => name.to_string(),
            // Two speakers that are not a left and a right.
            None => format!("L: {}, R: {}", self.names(a)?.0, self.names(b)?.0),
        })
    }
}

/// The `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` tag of a FLAC file held in memory.
/// `None` when the file has no such tag.
pub fn flac_channel_mask_tag(bytes: &[u8]) -> Option<u32> {
    const VORBIS_COMMENT: u8 = 4;
    if bytes.get(..4)? != b"fLaC" {
        return None;
    }
    let mut at = 4usize;
    loop {
        let head = bytes.get(at..at + 4)?;
        let len = u32::from_be_bytes([0, head[1], head[2], head[3]]) as usize;
        let body = at + 4;
        if head[0] & 0x7F == VORBIS_COMMENT {
            return channel_mask_comment(bytes.get(body..body + len)?);
        }
        if head[0] & 0x80 != 0 {
            return None;
        }
        at = body + len;
    }
}

/// The `WAVEFORMATEXTENSIBLE_CHANNEL_MASK` tag in the VORBIS_COMMENT metadata
/// block of a FLAC file. `block` is the block without its 4-byte header.
pub fn channel_mask_comment(block: &[u8]) -> Option<u32> {
    const NAME: &str = "WAVEFORMATEXTENSIBLE_CHANNEL_MASK=";
    let u32_le = |at: usize| -> Option<usize> {
        let four = block.get(at..at.checked_add(4)?)?;
        Some(u32::from_le_bytes(four.try_into().ok()?) as usize)
    };
    let mut p = u32_le(0)?.checked_add(4)?;
    let comments = u32_le(p)?;
    p += 4;
    for _ in 0..comments {
        let len = u32_le(p)?;
        p += 4;
        let text = block.get(p..p.checked_add(len)?)?;
        p += len;
        let is_mask = text
            .get(..NAME.len())
            .is_some_and(|name| name.eq_ignore_ascii_case(NAME.as_bytes()));
        if is_mask {
            let value = std::str::from_utf8(&text[NAME.len()..]).ok()?.trim();
            let hex = value
                .strip_prefix("0x")
                .or_else(|| value.strip_prefix("0X"));
            return match hex {
                Some(hex) => u32::from_str_radix(hex, 16).ok(),
                None => value.parse().ok(),
            };
        }
    }
    None
}

/// The pairs of channels that can be heard in stereo, each as (left, right).
/// With a layout, a left speaker goes with its right speaker, and the
/// channels left over (centre, LFE) go together in the order of the file.
/// Without one: 1 and 2, 3 and 4, and so on.
pub fn stereo_pairs(channels: u32, layout: Option<&ChannelLayout>) -> Vec<(u32, u32)> {
    let Some(layout) = layout else {
        return (0..channels.saturating_sub(1))
            .step_by(2)
            .map(|a| (a, a + 1))
            .collect();
    };
    let mut pairs: Vec<(u32, u32)> = SPEAKER_PAIRS
        .iter()
        .filter_map(|&(l, r, _)| Some((layout.channel_of(l)?, layout.channel_of(r)?)))
        .collect();
    let alone: Vec<u32> = (0..channels)
        .filter(|c| !pairs.iter().any(|&(a, b)| *c == a || *c == b))
        .collect();
    pairs.extend(alone.chunks_exact(2).map(|two| (two[0], two[1])));
    pairs.sort_unstable();
    pairs
}

/// How much of each channel goes to the left and to the right of the stereo
/// mix, one number per channel for each side. The numbers of a side add up to
/// 1 at most, so the mix of samples within full scale is within full scale.
///
/// With a layout this is the mix of ITU-R BS.775: left = front left + 0.707
/// centre + 0.707 surround left, scaled down, and the same on the right. The
/// LFE channel is left out. Without a layout, channels 1, 3, 5... are averaged
/// on the left and 2, 4, 6... on the right.
pub fn stereo_mix(channels: u32, layout: Option<&ChannelLayout>) -> [Vec<f32>; 2] {
    if let Some(mix) = layout.and_then(speaker_mix) {
        return mix;
    }
    let side = |first: u32| -> Vec<f32> {
        let used = (first..channels).step_by(2).count().max(1) as f32;
        (0..channels)
            .map(|c| if c % 2 == first { 1.0 / used } else { 0.0 })
            .collect()
    };
    [side(0), side(1)]
}

/// [`stereo_mix`] from the speaker positions. `None` when no channel is for a
/// speaker that the mix uses.
fn speaker_mix(layout: &ChannelLayout) -> Option<[Vec<f32>; 2]> {
    // 3 dB less.
    const LESS: f32 = std::f32::consts::FRAC_1_SQRT_2;
    let parts = layout.speakers().iter().map(|&s| match s {
        FRONT_LEFT => (1.0, 0.0),
        FRONT_RIGHT => (0.0, 1.0),
        FRONT_CENTRE => (LESS, LESS),
        LFE => (0.0, 0.0),
        BACK_LEFT | SIDE_LEFT | LEFT_OF_CENTRE | TOP_FRONT_LEFT | TOP_BACK_LEFT => (LESS, 0.0),
        BACK_RIGHT | SIDE_RIGHT | RIGHT_OF_CENTRE | TOP_FRONT_RIGHT | TOP_BACK_RIGHT => (0.0, LESS),
        // Back centre and the top centres: half to each side.
        _ => (0.5, 0.5),
    });
    let (mut left, mut right): (Vec<f32>, Vec<f32>) = parts.unzip();
    let largest = left.iter().sum::<f32>().max(right.iter().sum());
    if largest <= 0.0 {
        return None;
    }
    for part in left.iter_mut().chain(&mut right) {
        *part /= largest;
    }
    Some([left, right])
}

/// `view` as a file with these channels can use it, so that a choice made for
/// one file can be used for another. A channel or pair the file does not have
/// becomes `Stereo`, and so does left minus right for a file with more than 2
/// channels. A file with 1 channel has only the mono mix.
pub fn resolve(view: ChannelView, channels: u32, layout: Option<&ChannelLayout>) -> ChannelView {
    use ChannelView as V;
    if channels <= 1 {
        return V::MonoMix;
    }
    if channels == 2 {
        return match view {
            V::Left(_) => V::Channel(0),
            V::Right(_) => V::Channel(1),
            V::MonoMix | V::Difference | V::Channel(0 | 1) => view,
            _ => V::Stereo,
        };
    }
    let has = |a, b| stereo_pairs(channels, layout).contains(&(a, b));
    match view {
        V::Channel(c) if c >= channels => V::Stereo,
        V::Difference => V::Stereo,
        V::Pair(a, b) if !has(a, b) => V::Stereo,
        V::Left(StereoChoice::Pair(a, b)) if !has(a, b) => V::Left(StereoChoice::Standard),
        V::Right(StereoChoice::Pair(a, b)) if !has(a, b) => V::Right(StereoChoice::Standard),
        view => view,
    }
}

/// [`resolve`], with `Stereo` replaced by what it is for a file with more than
/// 2 channels: the stereo mix when the layout is known, else channels 1 and 2.
pub fn explicit(view: ChannelView, channels: u32, layout: Option<&ChannelLayout>) -> ChannelView {
    match resolve(view, channels, layout) {
        ChannelView::Stereo if channels > 2 => match layout {
            Some(_) => ChannelView::StereoMix,
            None => ChannelView::Pair(0, 1),
        },
        view => view,
    }
}

/// The channels to add up for `view`, each with how much of it, when `view`
/// is made from more than one channel of a file with more than 2. `None` for
/// the views a source reads directly: one channel, the mono mix, and every
/// view of a file with 1 or 2 channels.
///
/// `view` is as [`resolve`] gives it. A view that is heard in stereo gives
/// the average of its two sides, which is what the display shows.
pub fn channel_parts(
    view: ChannelView,
    channels: u32,
    layout: Option<&ChannelLayout>,
) -> Option<Vec<(u32, f32)>> {
    if channels <= 2 {
        return None;
    }
    let sides = |choice: StereoChoice| -> [Vec<f32>; 2] {
        let one = |c: u32| {
            (0..channels)
                .map(|i| if i == c { 1.0 } else { 0.0 })
                .collect()
        };
        match (choice, layout) {
            (StereoChoice::Pair(a, b), _) => [one(a), one(b)],
            (StereoChoice::Standard, None) => [one(0), one(1)],
            (StereoChoice::Standard | StereoChoice::Mix, _) => stereo_mix(channels, layout),
        }
    };
    let both = |choice| {
        let [left, right] = sides(choice);
        left.iter()
            .zip(&right)
            .map(|(l, r)| (l + r) / 2.0)
            .collect()
    };
    let parts: Vec<f32> = match view {
        ChannelView::MonoMix | ChannelView::Channel(_) | ChannelView::Difference => return None,
        ChannelView::Stereo => both(StereoChoice::Standard),
        ChannelView::StereoMix => both(StereoChoice::Mix),
        ChannelView::Pair(a, b) => both(StereoChoice::Pair(a, b)),
        ChannelView::Left(choice) => {
            let [left, _] = sides(choice);
            left
        }
        ChannelView::Right(choice) => {
            let [_, right] = sides(choice);
            right
        }
    };
    Some(
        (0..channels)
            .zip(parts)
            .filter(|&(_, part)| part != 0.0)
            .collect(),
    )
}

/// Every view the channel menu offers for a file with more than 2 channels:
/// the ones heard in stereo, then the ones heard in mono.
pub fn choices(
    channels: u32,
    layout: Option<&ChannelLayout>,
) -> (Vec<ChannelView>, Vec<ChannelView>) {
    let stereo = std::iter::once(ChannelView::StereoMix)
        .chain(
            stereo_pairs(channels, layout)
                .into_iter()
                .map(|(a, b)| ChannelView::Pair(a, b)),
        )
        .collect();
    let mono = std::iter::once(ChannelView::MonoMix)
        .chain((0..channels).map(ChannelView::Channel))
        .collect();
    (stereo, mono)
}

/// The name of one of the [`choices`]: "Stereo mix", "Surround left and
/// right", "Channels 3 and 4", "Mono mix", "Centre",
/// "Channel 3".
pub fn choice_name(view: ChannelView, channels: u32, layout: Option<&ChannelLayout>) -> String {
    match explicit(view, channels, layout) {
        ChannelView::MonoMix => "Mono mix".to_string(),
        ChannelView::Channel(c) => layout.and_then(|l| l.names(c)).map_or_else(
            || format!("Channel {}", c + 1),
            |(name, _)| name.to_string(),
        ),
        ChannelView::Pair(a, b) => layout
            .and_then(|l| l.pair_name(a, b))
            .unwrap_or_else(|| format!("Channels {} and {}", a + 1, b + 1)),
        _ => "Stereo mix".to_string(),
    }
}

/// [`choice_name`] short enough for the button that opens the menu: "Stereo",
/// "SL, SR", "3, 4", "Mono", "C", "3".
pub fn choice_short_name(
    view: ChannelView,
    channels: u32,
    layout: Option<&ChannelLayout>,
) -> String {
    let one = |c: u32| {
        layout
            .and_then(|l| l.names(c))
            .map_or_else(|| (c + 1).to_string(), |(_, short)| short.to_string())
    };
    match explicit(view, channels, layout) {
        ChannelView::MonoMix => "Mono".to_string(),
        ChannelView::Channel(c) => one(c),
        ChannelView::Pair(a, b) => format!("{}, {}", one(a), one(b)),
        _ => "Stereo".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(layout: &ChannelLayout) -> Vec<&'static str> {
        (0..layout.count as u32)
            .map(|c| layout.names(c).unwrap().0)
            .collect()
    }

    fn all_choices(channels: u32, layout: Option<&ChannelLayout>) -> [Vec<String>; 2] {
        let (stereo, mono) = choices(channels, layout);
        [stereo, mono].map(|views| {
            views
                .into_iter()
                .map(|v| choice_name(v, channels, layout))
                .collect()
        })
    }

    fn close(got: &[f32], want: &[f32]) {
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g - w).abs() < 1e-5, "{got:?} is not {want:?}");
        }
    }

    #[test]
    fn layouts_name_the_channels_in_each_format_s_order() {
        let flac = ChannelLayout::flac(6, None).unwrap();
        let in_order = [
            "Front left",
            "Front right",
            "Centre",
            "LFE (bass)",
            "Surround left",
            "Surround right",
        ];
        assert_eq!(names(&flac), in_order);
        // 5.1 with the surrounds at the side has the same names.
        assert_eq!(
            names(&ChannelLayout::from_mask(0x60F, 6).unwrap()),
            in_order
        );
        assert_eq!(names(&ChannelLayout::web_audio(6).unwrap()), in_order);
        assert_eq!(
            names(&ChannelLayout::vorbis(6).unwrap()),
            [
                "Front left",
                "Centre",
                "Front right",
                "Surround left",
                "Surround right",
                "LFE (bass)"
            ]
        );
        assert_eq!(
            names(&ChannelLayout::flac(8, None).unwrap())[4..],
            ["Back left", "Back right", "Side left", "Side right"]
        );
        assert_eq!(
            names(&ChannelLayout::flac(7, None).unwrap())[4..],
            ["Back centre", "Surround left", "Surround right"]
        );
        for channels in 3..=8 {
            assert!(ChannelLayout::flac(channels, None).is_some(), "{channels}");
            assert!(ChannelLayout::vorbis(channels).is_some(), "{channels}");
        }
    }

    #[test]
    fn some_files_have_no_layout() {
        for channels in [1, 2] {
            assert!(ChannelLayout::flac(channels, None).is_none());
            assert!(ChannelLayout::from_mask(0x3F, channels).is_none());
            assert!(ChannelLayout::vorbis(channels).is_none());
        }
        // A mask for fewer speakers than there are channels, or for none.
        assert!(ChannelLayout::from_mask(0x3, 8).is_none());
        assert!(ChannelLayout::from_mask(0, 8).is_none());
        assert!(ChannelLayout::flac(8, Some(0)).is_none());
        // A position after the 18 of the WAV mask.
        assert!(ChannelLayout::from_mask(0x3 | 1 << 40, 3).is_none());
        assert!(ChannelLayout::vorbis(9).is_none());
        assert!(ChannelLayout::web_audio(8).is_none());
    }

    #[test]
    fn the_flac_mask_tag_is_read() {
        let flac = |comments: &[&str]| {
            let mut block = 3u32.to_le_bytes().to_vec();
            block.extend_from_slice(b"me!");
            block.extend((comments.len() as u32).to_le_bytes());
            for c in comments {
                block.extend((c.len() as u32).to_le_bytes());
                block.extend_from_slice(c.as_bytes());
            }
            let mut f = b"fLaC".to_vec();
            f.extend([0, 0, 0, 34]);
            f.extend([0u8; 34]);
            f.extend([0x84, 0, 0, block.len() as u8]);
            f.extend(block);
            f
        };
        let tag = "waveformatextensible_channel_mask=0x060F";
        assert_eq!(flac_channel_mask_tag(&flac(&["TITLE=x", tag])), Some(0x60F));
        assert_eq!(
            flac_channel_mask_tag(&flac(&["WAVEFORMATEXTENSIBLE_CHANNEL_MASK=0x0"])),
            Some(0)
        );
        assert_eq!(flac_channel_mask_tag(&flac(&["TITLE=x"])), None);
        let whole = flac(&["TITLE=x", tag]);
        for cut in 0..whole.len() {
            assert_eq!(flac_channel_mask_tag(&whole[..cut]), None, "{cut}");
        }
    }

    #[test]
    fn the_mix_of_5_1_follows_itu_and_cannot_clip() {
        let layout = ChannelLayout::flac(6, None).unwrap();
        let [left, right] = stereo_mix(6, Some(&layout));
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let s = 1.0 / (1.0 + 2.0 * k);
        close(&left, &[s, 0.0, k * s, 0.0, k * s, 0.0]);
        close(&right, &[0.0, s, k * s, 0.0, 0.0, k * s]);
        // The same mix for the order of Vorbis.
        let layout = ChannelLayout::vorbis(6).unwrap();
        let [left, right] = stereo_mix(6, Some(&layout));
        close(&left, &[s, k * s, 0.0, k * s, 0.0, 0.0]);
        close(&right, &[0.0, k * s, s, 0.0, k * s, 0.0]);
    }

    #[test]
    fn each_side_of_a_mix_adds_up_to_1() {
        let layouts = (3..=8)
            .flat_map(|c| [ChannelLayout::flac(c, None), ChannelLayout::vorbis(c)])
            .chain([ChannelLayout::from_mask(0x3FFFF, 18)]);
        for layout in layouts {
            let layout = layout.unwrap();
            for side in stereo_mix(layout.count as u32, Some(&layout)) {
                let sum: f32 = side.iter().sum();
                assert!((sum - 1.0).abs() < 1e-5, "{layout:?}: {sum}");
            }
        }
        for channels in 3..20 {
            for side in stereo_mix(channels, None) {
                assert!((side.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
        }
    }

    #[test]
    fn without_a_layout_odd_channels_are_mixed_left_and_even_right() {
        let [left, right] = stereo_mix(5, None);
        let third = 1.0 / 3.0;
        close(&left, &[third, 0.0, third, 0.0, third]);
        close(&right, &[0.0, 0.5, 0.0, 0.5, 0.0]);
        // Only LFE channels, which the mix by speaker leaves out.
        let lfe_only = ChannelLayout::new(&[LFE, LFE, LFE]).unwrap();
        close(&stereo_mix(3, Some(&lfe_only))[0], &[0.5, 0.0, 0.5]);
    }

    #[test]
    fn pairs_put_left_with_right() {
        let flac = ChannelLayout::flac(6, None).unwrap();
        assert_eq!(stereo_pairs(6, Some(&flac)), [(0, 1), (2, 3), (4, 5)]);
        let vorbis = ChannelLayout::vorbis(6).unwrap();
        assert_eq!(stereo_pairs(6, Some(&vorbis)), [(0, 2), (1, 5), (3, 4)]);
        // 3.0: the centre is alone.
        let three = ChannelLayout::flac(3, None).unwrap();
        assert_eq!(stereo_pairs(3, Some(&three)), [(0, 1)]);
        assert_eq!(stereo_pairs(5, None), [(0, 1), (2, 3)]);
    }

    #[test]
    fn the_menu_of_5_1() {
        let layout = ChannelLayout::flac(6, None).unwrap();
        let [stereo, mono] = all_choices(6, Some(&layout));
        assert_eq!(
            stereo,
            [
                "Stereo mix",
                "Front left and right",
                "L: Centre, R: LFE (bass)",
                "Surround left and right"
            ]
        );
        assert_eq!(
            mono,
            [
                "Mono mix",
                "Front left",
                "Front right",
                "Centre",
                "LFE (bass)",
                "Surround left",
                "Surround right"
            ]
        );
        let short = |v| choice_short_name(v, 6, Some(&layout));
        assert_eq!(short(ChannelView::Stereo), "Stereo");
        assert_eq!(short(ChannelView::StereoMix), "Stereo");
        assert_eq!(short(ChannelView::Pair(0, 1)), "L, R");
        assert_eq!(short(ChannelView::Pair(2, 3)), "C, LFE");
        assert_eq!(short(ChannelView::Pair(4, 5)), "SL, SR");
        assert_eq!(short(ChannelView::Channel(3)), "LFE");
        assert_eq!(short(ChannelView::MonoMix), "Mono");
    }

    #[test]
    fn the_menu_without_a_layout_has_numbers() {
        let [stereo, mono] = all_choices(8, None);
        assert_eq!(
            stereo,
            [
                "Stereo mix",
                "Channels 1 and 2",
                "Channels 3 and 4",
                "Channels 5 and 6",
                "Channels 7 and 8"
            ]
        );
        assert_eq!(mono.len(), 9);
        assert_eq!(mono[0], "Mono mix");
        assert_eq!(mono[8], "Channel 8");
        let short = |v| choice_short_name(v, 8, None);
        assert_eq!(short(ChannelView::Stereo), "1, 2");
        assert_eq!(short(ChannelView::StereoMix), "Stereo");
        assert_eq!(short(ChannelView::Pair(6, 7)), "7, 8");
        assert_eq!(short(ChannelView::Channel(7)), "8");
    }

    #[test]
    fn a_choice_the_file_does_not_have_becomes_stereo() {
        use ChannelView as V;
        // 1 and 2 channels.
        for view in [V::Stereo, V::Channel(5), V::Difference, V::Pair(2, 3)] {
            assert_eq!(resolve(view, 1, None), V::MonoMix);
        }
        for view in [V::Stereo, V::MonoMix, V::Channel(1), V::Difference] {
            assert_eq!(resolve(view, 2, None), view);
        }
        for view in [V::Channel(5), V::Pair(4, 5), V::Pair(0, 1), V::StereoMix] {
            assert_eq!(resolve(view, 2, None), V::Stereo);
        }
        // More than 2.
        assert_eq!(resolve(V::Difference, 6, None), V::Stereo);
        assert_eq!(resolve(V::Channel(5), 6, None), V::Channel(5));
        assert_eq!(resolve(V::Channel(6), 6, None), V::Stereo);
        assert_eq!(resolve(V::Pair(4, 5), 6, None), V::Pair(4, 5));
        assert_eq!(resolve(V::Pair(6, 7), 6, None), V::Stereo);
        let gone = StereoChoice::Pair(6, 7);
        assert_eq!(
            resolve(V::Right(gone), 6, None),
            V::Right(StereoChoice::Standard)
        );
        // A pair of one layout that another layout does not have: in FLAC's
        // order channels 1 and 3 are front left and centre.
        let flac = ChannelLayout::flac(6, None).unwrap();
        assert_eq!(resolve(V::Pair(0, 2), 6, Some(&flac)), V::Stereo);
        assert_eq!(explicit(V::Pair(0, 2), 6, Some(&flac)), V::StereoMix);
        assert_eq!(explicit(V::Stereo, 6, None), V::Pair(0, 1));
        assert_eq!(explicit(V::Stereo, 2, None), V::Stereo);
    }

    #[test]
    fn the_display_shows_the_average_of_the_two_sides() {
        let layout = ChannelLayout::flac(6, None).unwrap();
        let views = [
            (ChannelView::Stereo, StereoChoice::Standard),
            (ChannelView::StereoMix, StereoChoice::Mix),
            (ChannelView::Pair(4, 5), StereoChoice::Pair(4, 5)),
        ];
        for layout in [Some(&layout), None] {
            for (view, choice) in views {
                let full = |v| {
                    let mut all = [0.0f32; 6];
                    for (c, part) in channel_parts(v, 6, layout).unwrap() {
                        all[c as usize] = part;
                    }
                    all
                };
                let (l, r) = (
                    full(ChannelView::Left(choice)),
                    full(ChannelView::Right(choice)),
                );
                let want: Vec<f32> = l.iter().zip(&r).map(|(a, b)| (a + b) / 2.0).collect();
                close(&full(view), &want);
            }
        }
        // Read directly, not added up from channels.
        assert!(channel_parts(ChannelView::MonoMix, 6, None).is_none());
        assert!(channel_parts(ChannelView::Channel(3), 6, None).is_none());
        assert!(channel_parts(ChannelView::Stereo, 2, None).is_none());
    }
}
