//! RIFF WAVE decoding for the game's sound effects and speech: PCM (8- and
//! 16-bit) and IMA ADPCM (`WAVE_FORMAT_IMA_ADPCM`, tag 0x11), the formats
//! in `AudioEnglishZH.big`, `AudioZH.big` and the speech archives. Miles
//! Sound System decoded these for retail; MP3 (tag 0x55, used by music and
//! some streams) is not handled here.

use std::fmt;

/// Decoded audio: interleaved signed 16-bit samples.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pcm {
    pub sample_rate: u32,
    pub channels: u16,
    /// `frames * channels` samples, channel-interleaved.
    pub samples: Vec<i16>,
}

impl Pcm {
    /// The number of sample frames (samples per channel).
    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels.max(1))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WavError {
    NotRiff,
    MissingChunk(&'static str),
    Truncated,
    /// A format tag or bit depth this decoder does not handle (MP3 is 0x55).
    Unsupported {
        format: u16,
        bits: u16,
    },
    BadFormat(&'static str),
}

impl fmt::Display for WavError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotRiff => write!(f, "not a RIFF WAVE file"),
            Self::MissingChunk(c) => write!(f, "no {c} chunk"),
            Self::Truncated => write!(f, "truncated WAVE file"),
            Self::Unsupported { format, bits } => {
                write!(f, "unsupported WAVE format 0x{format:x} ({bits} bits)")
            }
            Self::BadFormat(what) => write!(f, "bad WAVE format: {what}"),
        }
    }
}

impl std::error::Error for WavError {}

pub const WAVE_FORMAT_PCM: u16 = 1;
pub const WAVE_FORMAT_IMA_ADPCM: u16 = 0x11;
pub const WAVE_FORMAT_MPEGLAYER3: u16 = 0x55;

/// The `fmt ` chunk's fields that matter for decoding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WavFormat {
    pub format: u16,
    pub channels: u16,
    pub sample_rate: u32,
    pub block_align: u16,
    pub bits: u16,
}

fn u16_at(b: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?))
}

fn u32_at(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The format and the `data` chunk of a RIFF WAVE file. A `data` chunk
/// whose size runs past the end of the file is cut at the end.
pub fn parse_wav(bytes: &[u8]) -> Result<(WavFormat, &[u8]), WavError> {
    if bytes.get(0..4) != Some(b"RIFF") || bytes.get(8..12) != Some(b"WAVE") {
        return Err(WavError::NotRiff);
    }
    let mut at = 12;
    let mut format = None;
    let mut data = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let size = u32_at(bytes, at + 4).ok_or(WavError::Truncated)? as usize;
        let body_start = at + 8;
        let body_end = body_start.saturating_add(size).min(bytes.len());
        let body = &bytes[body_start..body_end];
        match id {
            b"fmt " => {
                if body.len() < 16 {
                    return Err(WavError::Truncated);
                }
                format = Some(WavFormat {
                    format: u16_at(body, 0).ok_or(WavError::Truncated)?,
                    channels: u16_at(body, 2).ok_or(WavError::Truncated)?,
                    sample_rate: u32_at(body, 4).ok_or(WavError::Truncated)?,
                    block_align: u16_at(body, 12).ok_or(WavError::Truncated)?,
                    bits: u16_at(body, 14).ok_or(WavError::Truncated)?,
                });
            }
            b"data" => data = Some(body),
            _ => {}
        }
        if format.is_some() && data.is_some() {
            break;
        }
        // Chunks are padded to even sizes.
        at = body_start.saturating_add(size).saturating_add(size & 1);
    }
    let format = format.ok_or(WavError::MissingChunk("fmt"))?;
    let data = data.ok_or(WavError::MissingChunk("data"))?;
    if format.channels == 0 || format.sample_rate == 0 {
        return Err(WavError::BadFormat("no channels or rate"));
    }
    Ok((format, data))
}

/// Decodes a WAVE file to 16-bit PCM.
pub fn decode_wav(bytes: &[u8]) -> Result<Pcm, WavError> {
    let (format, data) = parse_wav(bytes)?;
    let samples = match (format.format, format.bits) {
        (WAVE_FORMAT_PCM, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&s| i16::from_le_bytes(s))
            .collect(),
        (WAVE_FORMAT_PCM, 8) => data.iter().map(|&s| (i16::from(s) - 128) << 8).collect(),
        (WAVE_FORMAT_IMA_ADPCM, 4) => decode_ima_adpcm(data, format.channels, format.block_align)?,
        (format, bits) => return Err(WavError::Unsupported { format, bits }),
    };
    // Drop a trailing partial frame.
    let channels = usize::from(format.channels);
    let mut samples: Vec<i16> = samples;
    samples.truncate(samples.len() / channels * channels);
    Ok(Pcm {
        sample_rate: format.sample_rate,
        channels: format.channels,
        samples,
    })
}

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];

const IMA_INDEX: [i32; 16] = [-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8];

/// One IMA ADPCM channel's predictor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ImaState {
    pub predictor: i32,
    pub index: i32,
}

impl ImaState {
    /// Decodes one 4-bit code (the reference IMA algorithm, as in the
    /// Microsoft/Miles block decoders).
    pub fn decode(&mut self, nibble: u8) -> i16 {
        let step = IMA_STEPS[self.index as usize];
        let mut diff = step >> 3;
        if nibble & 4 != 0 {
            diff += step;
        }
        if nibble & 2 != 0 {
            diff += step >> 1;
        }
        if nibble & 1 != 0 {
            diff += step >> 2;
        }
        if nibble & 8 != 0 {
            self.predictor -= diff;
        } else {
            self.predictor += diff;
        }
        self.predictor = self.predictor.clamp(-32768, 32767);
        self.index = (self.index + IMA_INDEX[usize::from(nibble & 15)]).clamp(0, 88);
        self.predictor as i16
    }
}

/// Decodes Microsoft IMA ADPCM blocks: per block a 4-byte header per
/// channel (initial sample, step index, reserved), then 4-byte words of
/// eight codes each, the channels' words interleaved, low nibble first.
pub fn decode_ima_adpcm(
    data: &[u8],
    channels: u16,
    block_align: u16,
) -> Result<Vec<i16>, WavError> {
    let ch = usize::from(channels);
    let block = usize::from(block_align);
    if ch == 0 || block < 4 * ch || (block - 4 * ch) % (4 * ch) != 0 {
        return Err(WavError::BadFormat("IMA ADPCM block alignment"));
    }
    let per_block = (block - 4 * ch) * 2 / ch + 1;
    let mut out = Vec::with_capacity(data.len() / block * per_block * ch + per_block * ch);
    let mut states = vec![
        ImaState {
            predictor: 0,
            index: 0
        };
        ch
    ];
    let mut column = vec![0i16; per_block];
    for chunk in data.chunks(block) {
        if chunk.len() < 4 * ch {
            break;
        }
        // A short final block decodes as many whole words as it holds.
        let words = (chunk.len() - 4 * ch) / (4 * ch);
        let frames = words * 8 + 1;
        let start = out.len();
        out.resize(start + frames * ch, 0);
        for (c, state) in states.iter_mut().enumerate() {
            let header = &chunk[4 * c..4 * c + 4];
            state.predictor = i32::from(i16::from_le_bytes([header[0], header[1]]));
            state.index = i32::from(header[2]).min(88);
            column[0] = state.predictor as i16;
            for w in 0..words {
                let at = 4 * ch + (w * ch + c) * 4;
                for (k, &byte) in chunk[at..at + 4].iter().enumerate() {
                    column[1 + w * 8 + k * 2] = state.decode(byte & 15);
                    column[2 + w * 8 + k * 2] = state.decode(byte >> 4);
                }
            }
            for (f, &s) in column[..frames].iter().enumerate() {
                out[start + f * ch + c] = s;
            }
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wav(format: u16, channels: u16, rate: u32, align: u16, bits: u16, data: &[u8]) -> Vec<u8> {
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF");
        b.extend_from_slice(&(4 + 8 + 20 + 8 + data.len() as u32).to_le_bytes());
        b.extend_from_slice(b"WAVEfmt ");
        b.extend_from_slice(&20u32.to_le_bytes());
        b.extend_from_slice(&format.to_le_bytes());
        b.extend_from_slice(&channels.to_le_bytes());
        b.extend_from_slice(&rate.to_le_bytes());
        b.extend_from_slice(&(rate * u32::from(align)).to_le_bytes());
        b.extend_from_slice(&align.to_le_bytes());
        b.extend_from_slice(&bits.to_le_bytes());
        b.extend_from_slice(&[2, 0, 0xf9, 0x01]); // cbSize, samples per block
        b.extend_from_slice(b"data");
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        b
    }

    #[test]
    fn pcm16_and_pcm8() {
        let p = decode_wav(&wav(
            1,
            2,
            22050,
            4,
            16,
            &[1, 0, 0xff, 0xff, 0, 0x80, 0xff, 0x7f],
        ))
        .unwrap();
        assert_eq!((p.sample_rate, p.channels), (22050, 2));
        assert_eq!(p.samples, [1, -1, -32768, 32767]);
        assert_eq!(p.frames(), 2);
        let p = decode_wav(&wav(1, 1, 11025, 1, 8, &[0, 128, 255])).unwrap();
        assert_eq!(p.samples, [-32768, 0, 127 << 8]);
    }

    /// The IMA reference vector: from predictor 0 at step index 0, codes
    /// 7, 7, 7, 0, 8, 15 give these samples and step indices (worked by hand
    /// from the IMA ADPCM specification's step and index tables).
    #[test]
    fn ima_reference_vector() {
        let mut s = ImaState {
            predictor: 0,
            index: 0,
        };
        let mut got = Vec::new();
        for code in [7u8, 7, 7, 0, 8, 15] {
            let v = s.decode(code);
            got.push((v, s.index));
        }
        // 7: step 7 -> diff 0+7+3+1 = 11 -> 11, index 8.
        // 7: step 16 -> 2+16+8+4 = 30 -> 41, index 16.
        // 7: step 34 -> 4+34+17+8 = 63 -> 104, index 24.
        // 0: step 73 -> 9 -> 113, index 23.
        // 8: step 66 -> -8 -> 105, index 22.
        // 15: step 60 -> -(7+60+30+15) = -112 -> -7, index 30.
        assert_eq!(
            got,
            [(11, 8), (41, 16), (104, 24), (113, 23), (105, 22), (-7, 30)]
        );
        // Saturation at both ends.
        let mut s = ImaState {
            predictor: 32000,
            index: 88,
        };
        assert_eq!(s.decode(7), 32767);
        let mut s = ImaState {
            predictor: -32000,
            index: 88,
        };
        assert_eq!(s.decode(15), -32768);
    }

    #[test]
    fn ima_block_layout_mono_and_stereo() {
        // Mono, block of 4 + 4 bytes: header sample 100 index 0, then codes
        // 1,0,0,0,0,0,0,0 (low nibble first).
        let block = [100, 0, 0, 0, 0x01, 0, 0, 0];
        let p = decode_wav(&wav(0x11, 1, 44100, 8, 4, &block)).unwrap();
        assert_eq!(p.frames(), 9);
        // code 1 at step 7: diff 0 + 1 = 1 -> 101, then 0s at step 7: +0.
        assert_eq!(&p.samples[..3], &[100, 101, 101]);
        // Stereo: left header 10, right header -10; left word all 7s
        // (0x77), right word all zeros.
        let mut block = vec![10, 0, 0, 0, 0xf6, 0xff, 0, 0];
        block.extend_from_slice(&[0x77; 4]);
        block.extend_from_slice(&[0; 4]);
        let p = decode_wav(&wav(0x11, 2, 44100, 16, 4, &block)).unwrap();
        assert_eq!(p.frames(), 9);
        assert_eq!(&p.samples[..6], &[10, -10, 21, -10, 51, -10]);
    }

    #[test]
    fn rejects_mp3_and_garbage() {
        assert_eq!(
            decode_wav(&wav(0x55, 2, 44100, 1, 0, &[0; 8])),
            Err(WavError::Unsupported {
                format: 0x55,
                bits: 0
            })
        );
        assert_eq!(decode_wav(b"nope"), Err(WavError::NotRiff));
    }
}
