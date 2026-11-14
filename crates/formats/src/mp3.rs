//! An MPEG-1 Layer III decoder (ISO/IEC 11172-3), for the game's music
//! (`Data\Audio\Tracks\*.mp3`) and MP3 speech, which Miles decoded in
//! retail. It handles the three MPEG-1 sample rates, mono, stereo, dual
//! channel and joint stereo (mid/side and intensity), all block types and
//! the bit reservoir. MPEG-2 and MPEG-2.5 low sampling frequency streams
//! (ISO/IEC 13818-3; the game's one is `Silence60.mp3`, the `Game_Silent`
//! track) decode too, except their intensity stereo. Output is 16-bit
//! PCM, as for [`super::audio::Pcm`].

use super::audio::Pcm;
use super::mp3_tables::{HuffmanTable, HUFFMAN_TABLES, SYNTH_DTBL};
use std::f64::consts::PI;
use std::sync::OnceLock;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mp3Error {
    /// No MPEG-1 Layer III frame was found.
    NoFrames,
    /// The stream is not Layer III, or uses what is not decoded.
    Unsupported(&'static str),
}

impl std::fmt::Display for Mp3Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoFrames => write!(f, "no MPEG-1 Layer III frames"),
            Self::Unsupported(what) => write!(f, "unsupported MPEG stream: {what}"),
        }
    }
}

impl std::error::Error for Mp3Error {}

const BITRATES: [u32; 15] = [
    0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320,
];
/// The low sampling frequency Layer III bit rates (13818-3 table).
const LSF_BITRATES: [u32; 15] = [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160];
/// MPEG-1, MPEG-2 and MPEG-2.5 rates: the header's index plus 0, 3 or 6.
const SAMPLE_RATES: [u32; 9] = [44100, 48000, 32000, 22050, 24000, 16000, 11025, 12000, 8000];

/// Scalefactor band boundaries per sample rate: long (22 bands) and short
/// (13 bands, in lines per window). Table B.8, and 13818-3's B.2 for the
/// low rates (11.025 and 12 kHz share the 16 kHz bands).
const SFB_LONG: [[usize; 23]; 9] = [
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 52, 62, 74, 90, 110, 134, 162, 196, 238, 288, 342,
        418, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 42, 50, 60, 72, 88, 106, 128, 156, 190, 230, 276, 330,
        384, 576,
    ],
    [
        0, 4, 8, 12, 16, 20, 24, 30, 36, 44, 54, 66, 82, 102, 126, 156, 194, 240, 296, 364, 448,
        550, 576,
    ],
    LSF_LONG_22050,
    [
        0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 114, 136, 162, 194, 232, 278, 332, 394, 464,
        540, 576,
    ],
    LSF_LONG_22050,
    LSF_LONG_22050,
    LSF_LONG_22050,
    [
        0, 12, 24, 36, 48, 60, 72, 88, 108, 132, 160, 192, 232, 280, 336, 400, 476, 566, 568, 570,
        572, 574, 576,
    ],
];
const LSF_LONG_22050: [usize; 23] = [
    0, 6, 12, 18, 24, 30, 36, 44, 54, 66, 80, 96, 116, 140, 168, 200, 238, 284, 336, 396, 464, 522,
    576,
];
const SFB_SHORT: [[usize; 14]; 9] = [
    [0, 4, 8, 12, 16, 22, 30, 40, 52, 66, 84, 106, 136, 192],
    [0, 4, 8, 12, 16, 22, 28, 38, 50, 64, 80, 100, 126, 192],
    [0, 4, 8, 12, 16, 22, 30, 42, 58, 78, 104, 138, 180, 192],
    [0, 4, 8, 12, 18, 24, 32, 42, 56, 74, 100, 132, 174, 192],
    [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 136, 180, 192],
    LSF_SHORT_16000,
    LSF_SHORT_16000,
    LSF_SHORT_16000,
    [0, 8, 16, 24, 36, 52, 72, 96, 124, 160, 162, 164, 166, 192],
];
const LSF_SHORT_16000: [usize; 14] = [0, 4, 8, 12, 18, 26, 36, 48, 62, 80, 104, 134, 174, 192];
/// `nr_of_sfb_block`: scalefactors per slen group, by `scalefac_compress`
/// range and block kind (long, short, mixed). 13818-3 table B.6 (the
/// intensity stereo rows are not used).
const LSF_NR_OF_SFB: [[[usize; 4]; 3]; 3] = [
    [[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]],
    [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
    [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]],
];
/// `slen1`, `slen2` by `scalefac_compress`.
const SLEN: [(u32, u32); 16] = [
    (0, 0),
    (0, 1),
    (0, 2),
    (0, 3),
    (3, 0),
    (1, 1),
    (1, 2),
    (1, 3),
    (2, 1),
    (2, 2),
    (2, 3),
    (3, 1),
    (3, 2),
    (3, 3),
    (4, 2),
    (4, 3),
];
const PRETAB: [i32; 22] = [
    0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 3, 3, 3, 2, 0,
];
/// The alias-reduction coefficients `c[i]`.
const ALIAS_C: [f64; 8] = [
    -0.6, -0.535, -0.33, -0.185, -0.095, -0.041, -0.0142, -0.0037,
];

/// The computed tables: IMDCT cosines and windows, alias butterflies and
/// the synthesis matrix.
struct Tables {
    cos36: [[f32; 36]; 18],
    cos12: [[f32; 12]; 6],
    windows: [[f32; 36]; 4],
    cs: [f32; 8],
    ca: [f32; 8],
    synth: Box<[[f32; 32]; 64]>,
}

fn tables() -> &'static Tables {
    static TABLES: OnceLock<Tables> = OnceLock::new();
    TABLES.get_or_init(|| {
        let mut cos36 = [[0.0; 36]; 18];
        for (k, row) in cos36.iter_mut().enumerate() {
            for (i, c) in row.iter_mut().enumerate() {
                *c = (PI / 72.0 * (2 * i + 1 + 18) as f64 * (2 * k + 1) as f64).cos() as f32;
            }
        }
        let mut cos12 = [[0.0; 12]; 6];
        for (k, row) in cos12.iter_mut().enumerate() {
            for (i, c) in row.iter_mut().enumerate() {
                *c = (PI / 24.0 * (2 * i + 1 + 6) as f64 * (2 * k + 1) as f64).cos() as f32;
            }
        }
        let sin36 = |i: usize| (PI / 36.0 * (i as f64 + 0.5)).sin() as f32;
        let sin12 = |i: usize| (PI / 12.0 * (i as f64 + 0.5)).sin() as f32;
        let mut windows = [[0.0; 36]; 4];
        windows[0] = std::array::from_fn(sin36);
        windows[1] = std::array::from_fn(|i| match i {
            0..18 => sin36(i),
            18..24 => 1.0,
            24..30 => sin12(i - 18),
            _ => 0.0,
        });
        windows[3] = std::array::from_fn(|i| match i {
            0..6 => 0.0,
            6..12 => sin12(i - 6),
            12..18 => 1.0,
            _ => sin36(i),
        });
        for (i, w) in windows[2].iter_mut().take(12).enumerate() {
            *w = sin12(i);
        }
        let mut cs = [0.0; 8];
        let mut ca = [0.0; 8];
        for i in 0..8 {
            let d = (1.0 + ALIAS_C[i] * ALIAS_C[i]).sqrt();
            cs[i] = (1.0 / d) as f32;
            ca[i] = (ALIAS_C[i] / d) as f32;
        }
        let mut synth = Box::new([[0.0; 32]; 64]);
        for (i, row) in synth.iter_mut().enumerate() {
            for (k, n) in row.iter_mut().enumerate() {
                *n = ((16 + i) as f64 * (2 * k + 1) as f64 * PI / 64.0).cos() as f32;
            }
        }
        Tables {
            cos36,
            cos12,
            windows,
            cs,
            ca,
            synth,
        }
    })
}

/// A big-endian bit reader over a byte slice; reads past the end give 0.
struct Bits<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Bits<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn bit(&mut self) -> u32 {
        let byte = self.data.get(self.pos >> 3).copied().unwrap_or(0);
        let b = (byte >> (7 - (self.pos & 7))) & 1;
        self.pos += 1;
        u32::from(b)
    }

    fn read(&mut self, n: u32) -> u32 {
        let mut v = 0;
        for _ in 0..n {
            v = (v << 1) | self.bit();
        }
        v
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FrameHeader {
    pub bitrate: u32,
    pub sample_rate: u32,
    rate_index: usize,
    /// MPEG-2 or 2.5: one granule of 576 lines a frame.
    pub lsf: bool,
    pub padding: bool,
    pub protected: bool,
    /// 0 stereo, 1 joint stereo, 2 dual channel, 3 mono.
    pub mode: u8,
    pub mode_extension: u8,
}

impl FrameHeader {
    /// Parses a 4-byte header; `Err` for valid MPEG headers this decoder
    /// does not handle, `Ok(None)` for no sync.
    pub fn parse(b: &[u8]) -> Result<Option<Self>, Mp3Error> {
        if b.len() < 4 || b[0] != 0xff || b[1] & 0xe0 != 0xe0 {
            return Ok(None);
        }
        let version = (b[1] >> 3) & 3;
        let layer = (b[1] >> 1) & 3;
        let bitrate_index = usize::from(b[2] >> 4);
        let rate_index = usize::from((b[2] >> 2) & 3);
        if bitrate_index == 15 || rate_index == 3 || layer == 0 || version == 1 {
            return Ok(None);
        }
        if layer != 1 {
            return Err(Mp3Error::Unsupported("not Layer III"));
        }
        if bitrate_index == 0 {
            return Err(Mp3Error::Unsupported("free format"));
        }
        let lsf = version != 3;
        let (mode, mode_extension) = (b[3] >> 6, (b[3] >> 4) & 3);
        if lsf && mode == 1 && mode_extension & 1 != 0 {
            return Err(Mp3Error::Unsupported("MPEG-2 intensity stereo"));
        }
        let rate_index = rate_index
            + match version {
                3 => 0,
                2 => 3,
                _ => 6,
            };
        Ok(Some(Self {
            bitrate: if lsf { LSF_BITRATES } else { BITRATES }[bitrate_index],
            sample_rate: SAMPLE_RATES[rate_index],
            rate_index,
            lsf,
            padding: (b[2] >> 1) & 1 != 0,
            protected: b[1] & 1 == 0,
            mode,
            mode_extension,
        }))
    }

    pub fn channels(&self) -> usize {
        if self.mode == 3 {
            1
        } else {
            2
        }
    }

    /// The frame's length in bytes, header included.
    pub fn length(&self) -> usize {
        let slots = if self.lsf { 72 } else { 144 };
        (slots * self.bitrate * 1000 / self.sample_rate) as usize + usize::from(self.padding)
    }

    fn side_info_length(&self) -> usize {
        match (self.lsf, self.channels()) {
            (false, 1) => 17,
            (false, _) => 32,
            (true, 1) => 9,
            (true, _) => 17,
        }
    }

    fn granules(&self) -> usize {
        if self.lsf {
            1
        } else {
            2
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Granule {
    part2_3_length: u32,
    big_values: u32,
    global_gain: u32,
    scalefac_compress: usize,
    window_switching: bool,
    block_type: u8,
    mixed: bool,
    table_select: [usize; 3],
    subblock_gain: [u32; 3],
    region0_count: u32,
    region1_count: u32,
    preflag: bool,
    scalefac_scale: bool,
    count1_table: bool,
}

impl Granule {
    fn short(&self) -> bool {
        self.window_switching && self.block_type == 2
    }
}

struct SideInfo {
    main_data_begin: usize,
    scfsi: [[bool; 4]; 2],
    granules: [[Granule; 2]; 2],
}

fn read_side_info(bits: &mut Bits<'_>, channels: usize, lsf: bool) -> SideInfo {
    let main_data_begin = bits.read(if lsf { 8 } else { 9 }) as usize;
    bits.read(match (lsf, channels) {
        (false, 1) => 5,
        (false, _) => 3,
        (true, 1) => 1,
        (true, _) => 2,
    });
    let mut scfsi = [[false; 4]; 2];
    if !lsf {
        for s in scfsi.iter_mut().take(channels) {
            for band in s.iter_mut() {
                *band = bits.bit() != 0;
            }
        }
    }
    let mut granules = [[Granule::default(); 2]; 2];
    for gr in granules.iter_mut().take(if lsf { 1 } else { 2 }) {
        for g in gr.iter_mut().take(channels) {
            g.part2_3_length = bits.read(12);
            g.big_values = bits.read(9).min(288);
            g.global_gain = bits.read(8);
            g.scalefac_compress = bits.read(if lsf { 9 } else { 4 }) as usize;
            g.window_switching = bits.bit() != 0;
            if g.window_switching {
                g.block_type = bits.read(2) as u8;
                g.mixed = bits.bit() != 0;
                g.table_select[0] = bits.read(5) as usize;
                g.table_select[1] = bits.read(5) as usize;
                for s in &mut g.subblock_gain {
                    *s = bits.read(3);
                }
                g.region0_count = if g.block_type == 2 && !g.mixed { 8 } else { 7 };
                g.region1_count = 20 - g.region0_count;
            } else {
                for t in &mut g.table_select {
                    *t = bits.read(5) as usize;
                }
                g.region0_count = bits.read(4);
                g.region1_count = bits.read(3);
            }
            // The low rates have no preflag bit: the top `scalefac_compress`
            // range sets it.
            g.preflag = if lsf {
                g.scalefac_compress >= 500
            } else {
                bits.bit() != 0
            };
            g.scalefac_scale = bits.bit() != 0;
            g.count1_table = bits.bit() != 0;
        }
    }
    SideInfo {
        main_data_begin,
        scfsi,
        granules,
    }
}

/// Scalefactors: long bands, and short bands by window.
#[derive(Debug, Clone, Copy, Default)]
struct Scalefactors {
    long: [i32; 22],
    short: [[i32; 3]; 13],
}

fn read_scalefactors(
    bits: &mut Bits<'_>,
    g: &Granule,
    scfsi: &[bool; 4],
    granule: usize,
    previous: &Scalefactors,
) -> Scalefactors {
    let (slen1, slen2) = SLEN[g.scalefac_compress];
    let mut sf = Scalefactors::default();
    if g.short() {
        let first_short = if g.mixed {
            for band in sf.long.iter_mut().take(8) {
                *band = bits.read(slen1) as i32;
            }
            3
        } else {
            0
        };
        for (sfb, row) in sf.short.iter_mut().enumerate().take(12).skip(first_short) {
            let n = if sfb < 6 { slen1 } else { slen2 };
            for w in row.iter_mut() {
                *w = bits.read(n) as i32;
            }
        }
    } else {
        const GROUPS: [(usize, usize); 4] = [(0, 6), (6, 11), (11, 16), (16, 21)];
        for (i, &(start, end)) in GROUPS.iter().enumerate() {
            let n = if i < 2 { slen1 } else { slen2 };
            for sfb in start..end {
                sf.long[sfb] = if granule == 1 && scfsi[i] {
                    previous.long[sfb]
                } else {
                    bits.read(n) as i32
                };
            }
        }
    }
    sf
}

/// The low rates' scalefactors (13818-3 2.4.3.2): `scalefac_compress`
/// gives four slen groups, read in band order.
fn read_lsf_scalefactors(bits: &mut Bits<'_>, g: &Granule) -> Scalefactors {
    let c = g.scalefac_compress;
    let (row, slen) = if c < 400 {
        (0, [(c >> 4) / 5, (c >> 4) % 5, (c & 15) >> 2, c & 3])
    } else if c < 500 {
        let c = c - 400;
        (1, [(c >> 2) / 5, (c >> 2) % 5, c & 3, 0])
    } else {
        let c = c - 500;
        (2, [c / 3, c % 3, 0, 0])
    };
    let kind = match (g.short(), g.mixed) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    };
    let mut values = Vec::with_capacity(39);
    for (&count, &n) in LSF_NR_OF_SFB[row][kind].iter().zip(&slen) {
        for _ in 0..count {
            values.push(bits.read(n as u32) as i32);
        }
    }
    let mut sf = Scalefactors::default();
    let mut values = values.into_iter();
    if g.short() {
        let first_short = if g.mixed {
            for band in sf.long.iter_mut().take(6) {
                *band = values.next().unwrap_or(0);
            }
            3
        } else {
            0
        };
        for row in sf.short.iter_mut().take(12).skip(first_short) {
            for w in row.iter_mut() {
                *w = values.next().unwrap_or(0);
            }
        }
    } else {
        for band in sf.long.iter_mut().take(21) {
            *band = values.next().unwrap_or(0);
        }
    }
    sf
}

/// Decodes one Huffman pair (or quad) from `table`.
fn huffman_pair(bits: &mut Bits<'_>, table: &HuffmanTable) -> (i32, i32) {
    if table.data.is_empty() {
        return (0, 0);
    }
    let mut point = 0usize;
    let mut leaf = 0u16;
    for _ in 0..32 {
        let entry = table.data[point];
        if entry & 0xff00 == 0 {
            leaf = entry;
            break;
        }
        if bits.bit() != 0 {
            while table.data[point] & 0xff >= 250 {
                point += usize::from(table.data[point] & 0xff);
            }
            point += usize::from(table.data[point] & 0xff);
        } else {
            while table.data[point] >> 8 >= 250 {
                point += usize::from(table.data[point] >> 8);
            }
            point += usize::from(table.data[point] >> 8);
        }
        if point >= table.data.len() {
            break;
        }
    }
    (i32::from((leaf >> 4) & 15), i32::from(leaf & 15))
}

fn signed(bits: &mut Bits<'_>, v: i32) -> i32 {
    if v != 0 && bits.bit() != 0 {
        -v
    } else {
        v
    }
}

/// Reads the Huffman-coded lines ending at bit `end`; returns how many
/// lines may be nonzero.
fn read_huffman(
    bits: &mut Bits<'_>,
    g: &Granule,
    rate: usize,
    end: usize,
    lines: &mut [i32; 576],
) -> usize {
    *lines = [0; 576];
    let (region1, region2) = if g.window_switching {
        // Region 0 is 9 short windows' bands, or 8 long bands (both 36
        // lines at the MPEG-1 rates).
        if g.short() && !g.mixed {
            (SFB_SHORT[rate][3] * 3, 576)
        } else if g.mixed {
            (36, 576)
        } else {
            (SFB_LONG[rate][8], 576)
        }
    } else {
        let a = (g.region0_count + 1) as usize;
        let b = (g.region0_count + g.region1_count + 2) as usize;
        (SFB_LONG[rate][a.min(22)], SFB_LONG[rate][b.min(22)])
    };
    let big = (g.big_values as usize * 2).min(576);
    let mut i = 0;
    while i < big {
        let region = if i < region1 {
            0
        } else if i < region2 {
            1
        } else {
            2
        };
        let table = &HUFFMAN_TABLES[g.table_select[region]];
        let (mut x, mut y) = huffman_pair(bits, table);
        let linbits = table.linbits as u32;
        if linbits > 0 && x == 15 {
            x += bits.read(linbits) as i32;
        }
        x = signed(bits, x);
        if linbits > 0 && y == 15 {
            y += bits.read(linbits) as i32;
        }
        y = signed(bits, y);
        lines[i] = x;
        lines[i + 1] = y;
        i += 2;
    }
    let quads = &HUFFMAN_TABLES[if g.count1_table { 33 } else { 32 }];
    debug_assert!(quads.quads);
    while i + 4 <= 576 && bits.pos < end {
        let (_, vwxy) = huffman_pair(bits, quads);
        let mut q = [(vwxy >> 3) & 1, (vwxy >> 2) & 1, (vwxy >> 1) & 1, vwxy & 1];
        for v in &mut q {
            *v = signed(bits, *v);
        }
        if bits.pos > end {
            // The last quad ran past the part's end: discard it.
            break;
        }
        lines[i..i + 4].copy_from_slice(&q);
        i += 4;
    }
    lines[i.min(576)..].fill(0);
    bits.pos = end;
    i
}

fn pow43(v: i32) -> f32 {
    let a = f64::from(v.unsigned_abs()).powf(4.0 / 3.0) as f32;
    if v < 0 {
        -a
    } else {
        a
    }
}

/// Dequantizes, and for short blocks reorders lines window-interleaved
/// (`out[3 * line + window]` within each band).
fn requantize(
    g: &Granule,
    sf: &Scalefactors,
    rate: usize,
    lines: &[i32; 576],
    out: &mut [f32; 576],
) {
    let multiplier = if g.scalefac_scale { 1.0 } else { 0.5 };
    let global = f64::from(g.global_gain) - 210.0;
    let long_gain = |sfb: usize| {
        let pre = if g.preflag { PRETAB[sfb] } else { 0 };
        let exp = 0.25 * global - multiplier * f64::from(sf.long[sfb] + pre);
        2f64.powf(exp) as f32
    };
    *out = [0.0; 576];
    let long_end = if g.short() {
        if g.mixed {
            36
        } else {
            0
        }
    } else {
        576
    };
    let bands = &SFB_LONG[rate];
    let mut sfb = 0;
    for i in 0..long_end {
        while i >= bands[sfb + 1] {
            sfb += 1;
        }
        if lines[i] != 0 {
            out[i] = pow43(lines[i]) * long_gain(sfb.min(21));
        }
    }
    if long_end == 576 {
        return;
    }
    let short = &SFB_SHORT[rate];
    let first = if g.mixed { 3 } else { 0 };
    for sfb in first..13 {
        let width = short[sfb + 1] - short[sfb];
        let base = short[sfb] * 3;
        for w in 0..3 {
            let exp = 0.25 * (global - 8.0 * f64::from(g.subblock_gain[w]))
                - multiplier * f64::from(sf.short[sfb][w]);
            let gain = 2f64.powf(exp) as f32;
            for j in 0..width {
                let v = lines[base + w * width + j];
                if v != 0 {
                    out[base + 3 * j + w] = pow43(v) * gain;
                }
            }
        }
    }
}

/// Joint stereo: intensity stereo above the right channel's last nonzero
/// band, mid/side below it (or everywhere without intensity).
fn stereo(
    header: &FrameHeader,
    g: &Granule,
    sf_right: &Scalefactors,
    rate: usize,
    left: &mut [f32; 576],
    right: &mut [f32; 576],
) {
    if header.mode != 1 {
        return;
    }
    let ms = header.mode_extension & 2 != 0;
    let intensity = header.mode_extension & 1 != 0;
    // Line ranges (start, end, step, is_pos) taken by intensity stereo.
    let mut is_lines = [false; 576];
    if intensity {
        let ratio = |pos: i32, l: f32| {
            let r = (f64::from(pos) * PI / 12.0).tan();
            (
                (l as f64 * r / (1.0 + r)) as f32,
                (l as f64 / (1.0 + r)) as f32,
            )
        };
        if g.short() {
            let short = &SFB_SHORT[rate];
            let first = if g.mixed { 3 } else { 0 };
            for w in 0..3 {
                // The first band above the window's last nonzero line.
                let mut start = 13;
                for sfb in (first..13).rev() {
                    let nonzero = (short[sfb]..short[sfb + 1]).any(|n| right[3 * n + w] != 0.0);
                    if nonzero {
                        break;
                    }
                    start = sfb;
                }
                for sfb in start..13 {
                    let pos = sf_right.short[sfb.min(11)][w];
                    if pos == 7 {
                        continue;
                    }
                    for n in short[sfb]..short[sfb + 1] {
                        let i = 3 * n + w;
                        let (l, r) = ratio(pos, left[i]);
                        left[i] = l;
                        right[i] = r;
                        is_lines[i] = true;
                    }
                }
            }
        } else {
            let bands = &SFB_LONG[rate];
            let last = right.iter().rposition(|&v| v != 0.0).map_or(0, |i| i + 1);
            let start = (0..22).find(|&sfb| bands[sfb] >= last).unwrap_or(22);
            for sfb in start..22 {
                let pos = sf_right.long[sfb.min(20)];
                if pos == 7 {
                    continue;
                }
                for i in bands[sfb]..bands[sfb + 1] {
                    let (l, r) = ratio(pos, left[i]);
                    left[i] = l;
                    right[i] = r;
                    is_lines[i] = true;
                }
            }
        }
    }
    if ms {
        let s = std::f32::consts::FRAC_1_SQRT_2;
        for i in 0..576 {
            if !is_lines[i] {
                let (m, d) = (left[i], right[i]);
                left[i] = (m + d) * s;
                right[i] = (m - d) * s;
            }
        }
    }
}

/// Per-channel synthesis state.
struct Channel {
    overlap: [[f32; 18]; 32],
    v: Box<[f32; 1024]>,
    v_offset: usize,
}

impl Channel {
    fn new() -> Self {
        Self {
            overlap: [[0.0; 18]; 32],
            v: Box::new([0.0; 1024]),
            v_offset: 0,
        }
    }

    /// Alias reduction, IMDCT, overlap-add, frequency inversion and the
    /// polyphase filterbank: 576 lines to 576 samples.
    fn synthesize(&mut self, g: &Granule, xr: &mut [f32; 576], out: &mut [f32; 576]) {
        let t = tables();
        let alias_bands = if g.short() {
            if g.mixed {
                2
            } else {
                0
            }
        } else {
            32
        };
        for sb in 1..alias_bands {
            for i in 0..8 {
                let (lo, hi) = (18 * sb - 1 - i, 18 * sb + i);
                let (a, b) = (xr[lo], xr[hi]);
                xr[lo] = a * t.cs[i] - b * t.ca[i];
                xr[hi] = b * t.cs[i] + a * t.ca[i];
            }
        }
        let mut subbands = [[0.0f32; 18]; 32];
        for (sb, samples) in subbands.iter_mut().enumerate() {
            let input = &xr[sb * 18..sb * 18 + 18];
            let block = if g.window_switching {
                if g.mixed && sb < 2 {
                    0
                } else {
                    usize::from(g.block_type)
                }
            } else {
                0
            };
            let mut x = [0.0f32; 36];
            if block == 2 {
                for w in 0..3 {
                    for i in 0..12 {
                        let mut sum = 0.0;
                        for k in 0..6 {
                            sum += input[3 * k + w] * t.cos12[k][i];
                        }
                        x[6 + 6 * w + i] += sum * t.windows[2][i];
                    }
                }
            } else if input.iter().any(|&v| v != 0.0) {
                for (i, xi) in x.iter_mut().enumerate() {
                    let sum: f32 = input.iter().zip(&t.cos36).map(|(v, row)| v * row[i]).sum();
                    *xi = sum * t.windows[block][i];
                }
            }
            for i in 0..18 {
                samples[i] = x[i] + self.overlap[sb][i];
                self.overlap[sb][i] = x[i + 18];
            }
            if sb % 2 == 1 {
                for s in samples.iter_mut().skip(1).step_by(2) {
                    *s = -*s;
                }
            }
        }
        for ts in 0..18 {
            self.v_offset = (self.v_offset + 1024 - 64) & 1023;
            let base = self.v_offset;
            for i in 0..64 {
                let mut sum = 0.0;
                for (k, sub) in subbands.iter().enumerate() {
                    sum += t.synth[i][k] * sub[ts];
                }
                self.v[(base + i) & 1023] = sum;
            }
            for j in 0..32 {
                let mut sum = 0.0;
                for i in 0..8 {
                    let u0 = self.v[(base + i * 128 + j) & 1023];
                    let u1 = self.v[(base + i * 128 + 96 + j) & 1023];
                    sum += u0 * SYNTH_DTBL[i * 64 + j] + u1 * SYNTH_DTBL[i * 64 + 32 + j];
                }
                out[ts * 32 + j] = sum;
            }
        }
    }
}

/// Skips an ID3v2 tag at the start.
fn id3_length(b: &[u8]) -> usize {
    if b.len() >= 10 && &b[0..3] == b"ID3" {
        let size = b[6..10]
            .iter()
            .fold(0usize, |a, &v| (a << 7) | usize::from(v & 0x7f));
        10 + size + if b[5] & 0x10 != 0 { 10 } else { 0 }
    } else {
        0
    }
}

/// Decodes a whole MPEG-1 Layer III stream.
pub fn decode_mp3(bytes: &[u8]) -> Result<Pcm, Mp3Error> {
    let mut at = id3_length(bytes);
    let mut format: Option<(u32, usize)> = None;
    let mut reservoir: Vec<u8> = Vec::new();
    let mut channels: Vec<Channel> = Vec::new();
    let mut samples: Vec<i16> = Vec::new();
    let mut lines = [0i32; 576];
    let mut xr = [[0.0f32; 576]; 2];
    let mut pcm = [[0.0f32; 576]; 2];
    let mut previous_sf = [Scalefactors::default(); 2];
    while at + 4 <= bytes.len() {
        let header = match FrameHeader::parse(&bytes[at..]) {
            Ok(Some(h)) => h,
            Ok(None) => {
                at += 1;
                continue;
            }
            Err(e) if format.is_none() => return Err(e),
            Err(_) => {
                at += 1;
                continue;
            }
        };
        let length = header.length();
        let nch = header.channels();
        match format {
            None => {
                format = Some((header.sample_rate, nch));
                channels = (0..nch).map(|_| Channel::new()).collect();
            }
            // A different format mid-stream is a false sync.
            Some((rate, c)) if rate != header.sample_rate || c != nch => {
                at += 1;
                continue;
            }
            Some(_) => {}
        }
        if at + length > bytes.len() {
            break;
        }
        let frame = &bytes[at..at + length];
        at += length;
        let side_start = 4 + if header.protected { 2 } else { 0 };
        let main_start = side_start + header.side_info_length();
        if main_start > frame.len() {
            continue;
        }
        let side = read_side_info(
            &mut Bits::new(&frame[side_start..main_start]),
            nch,
            header.lsf,
        );
        let granules = header.granules();
        let main = &frame[main_start..];
        let available = reservoir.len();
        let decodable = side.main_data_begin <= available;
        let mut data = Vec::with_capacity(side.main_data_begin + main.len());
        if decodable {
            data.extend_from_slice(&reservoir[available - side.main_data_begin..]);
        }
        data.extend_from_slice(main);
        reservoir.extend_from_slice(main);
        if reservoir.len() > 4096 {
            reservoir.drain(..reservoir.len() - 4096);
        }
        if !decodable {
            // The reservoir's start is missing (stream start or a cut):
            // the frame's samples are silent.
            samples.resize(samples.len() + 576 * granules * nch, 0);
            continue;
        }
        let mut bits = Bits::new(&data);
        let rate = header.rate_index;
        for gr in 0..granules {
            let mut sfs = [Scalefactors::default(); 2];
            for ch in 0..nch {
                let g = &side.granules[gr][ch];
                let part_end = bits.pos + g.part2_3_length as usize;
                sfs[ch] = if header.lsf {
                    read_lsf_scalefactors(&mut bits, g)
                } else {
                    read_scalefactors(&mut bits, g, &side.scfsi[ch], gr, &previous_sf[ch])
                };
                previous_sf[ch] = sfs[ch];
                read_huffman(&mut bits, g, rate, part_end, &mut lines);
                requantize(g, &sfs[ch], rate, &lines, &mut xr[ch]);
            }
            if nch == 2 {
                let (left, right) = xr.split_at_mut(1);
                stereo(
                    &header,
                    &side.granules[gr][1],
                    &sfs[1],
                    rate,
                    &mut left[0],
                    &mut right[0],
                );
            }
            for ch in 0..nch {
                channels[ch].synthesize(&side.granules[gr][ch], &mut xr[ch], &mut pcm[ch]);
            }
            for i in 0..576 {
                for p in pcm.iter().take(nch) {
                    samples.push((p[i] * 32768.0).round().clamp(-32768.0, 32767.0) as i16);
                }
            }
        }
    }
    let (sample_rate, nch) = format.ok_or(Mp3Error::NoFrames)?;
    Ok(Pcm {
        sample_rate,
        channels: nch as u16,
        samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Writes bits MSB first.
    struct Writer {
        bytes: Vec<u8>,
        bits: usize,
    }

    impl Writer {
        fn put(&mut self, value: u32, n: u32) {
            for i in (0..n).rev() {
                if self.bits.is_multiple_of(8) {
                    self.bytes.push(0);
                }
                let bit = ((value >> i) & 1) as u8;
                *self.bytes.last_mut().unwrap() |= bit << (7 - self.bits % 8);
                self.bits += 1;
            }
        }
    }

    #[test]
    fn header_fields() {
        // 128 kbit/s, 44.1 kHz, no CRC, padded, joint stereo with M/S.
        let h = FrameHeader::parse(&[0xff, 0xfb, 0x92, 0x64])
            .unwrap()
            .unwrap();
        assert_eq!(
            (h.bitrate, h.sample_rate, h.padding, h.protected),
            (128, 44100, true, false)
        );
        assert_eq!((h.mode, h.mode_extension, h.channels()), (1, 2, 2));
        assert_eq!(h.length(), 418);
        // MPEG-2 at 64 kbit/s, 22.05 kHz, mono: 72 * 64000 / 22050 bytes.
        let h = FrameHeader::parse(&[0xff, 0xf3, 0x80, 0xc0])
            .unwrap()
            .unwrap();
        assert_eq!((h.bitrate, h.sample_rate, h.lsf), (64, 22050, true));
        assert_eq!((h.length(), h.side_info_length()), (208, 9));
        // MPEG-2.5 at 8 kHz.
        let h = FrameHeader::parse(&[0xff, 0xe3, 0x18, 0xc0])
            .unwrap()
            .unwrap();
        assert_eq!((h.bitrate, h.sample_rate), (8, 8000));
        // Layer II and MPEG-2 intensity stereo are refused; garbage is no
        // sync.
        assert!(FrameHeader::parse(&[0xff, 0xfd, 0x90, 0x00]).is_err());
        assert!(FrameHeader::parse(&[0xff, 0xf3, 0x80, 0x50]).is_err());
        assert_eq!(FrameHeader::parse(&[0x12, 0x34, 0x56, 0x78]), Ok(None));
    }

    #[test]
    fn huffman_table_1_codes() {
        // Table B.7 table 1: (0,0)=1, (0,1)=001, (1,0)=01, (1,1)=000.
        let mut w = Writer {
            bytes: Vec::new(),
            bits: 0,
        };
        for (code, n) in [(1, 1), (1, 3), (1, 2), (0, 3)] {
            w.put(code, n);
        }
        let mut bits = Bits::new(&w.bytes);
        let got: Vec<_> = (0..4)
            .map(|_| huffman_pair(&mut bits, &HUFFMAN_TABLES[1]))
            .collect();
        assert_eq!(got, [(0, 0), (0, 1), (1, 0), (1, 1)]);
        assert_eq!(bits.pos, 9);
    }

    /// One mono frame whose single long-block line 0 holds a quantized 1
    /// (table 1, region 0) at global gain 210: the requantized value is
    /// exactly 1.0, and decoding a stream of such frames gives a steady
    /// periodic signal from the filterbank. Silent frames decode to zeros.
    #[test]
    fn synthetic_frames() {
        fn frame(line: bool) -> Vec<u8> {
            // 32 kbit/s at 32 kHz: 144 bytes, mono: 17 bytes of side info.
            let mut w = Writer {
                bytes: Vec::new(),
                bits: 0,
            };
            w.put(0xfffb, 16); // sync, MPEG-1, Layer III, no CRC
            w.put(0b0001_1000, 8); // 32 kbit/s, 32 kHz
            w.put(0b1100_0000, 8); // mono
            w.put(0, 9); // main_data_begin
            w.put(0, 5); // private
            w.put(0, 4); // scfsi
            for _ in 0..2 {
                // part2_3_length: table 1 codes "01" (1,0) + sign 0 = 3 bits.
                w.put(if line { 3 } else { 0 }, 12);
                w.put(u32::from(line), 9); // big_values
                w.put(210, 8); // global_gain
                w.put(0, 4); // scalefac_compress
                w.put(0, 1); // no window switching
                w.put(1, 5);
                w.put(1, 5);
                w.put(1, 5); // table_select
                w.put(15, 4);
                w.put(7, 3); // regions
                w.put(0, 3); // preflag, scalefac_scale, count1table
            }
            assert_eq!(w.bytes.len(), 4 + 17);
            if line {
                w.put(0b010, 3);
                w.put(0b010, 3);
            }
            w.bytes.resize(144, 0);
            w.bytes
        }
        // The requantization step alone.
        let g = Granule {
            global_gain: 210,
            ..Granule::default()
        };
        let mut lines = [0; 576];
        lines[0] = 1;
        lines[1] = -8;
        let mut out = [0.0; 576];
        requantize(&g, &Scalefactors::default(), 2, &lines, &mut out);
        assert_eq!(out[0], 1.0);
        assert!((out[1] + 16.0).abs() < 1e-4, "{}", out[1]);

        let silent: Vec<u8> = (0..3).flat_map(|_| frame(false)).collect();
        let p = decode_mp3(&silent).unwrap();
        assert_eq!(
            (p.sample_rate, p.channels, p.samples.len()),
            (32000, 1, 3 * 1152)
        );
        assert!(p.samples.iter().all(|&s| s == 0));

        let stream: Vec<u8> = (0..8).flat_map(|_| frame(true)).collect();
        let p = decode_mp3(&stream).unwrap();
        assert_eq!(p.samples.len(), 8 * 1152);
        // A constant line 0 in every granule gives the same 576 samples in
        // every granule once the overlap and filterbank have filled.
        let tail = &p.samples[4 * 1152..];
        assert!(tail.iter().any(|&s| s.abs() > 100));
        for k in 0..576 {
            assert!(
                (i32::from(tail[k]) - i32::from(tail[k + 576])).abs() <= 1,
                "{k}"
            );
        }
    }
}
