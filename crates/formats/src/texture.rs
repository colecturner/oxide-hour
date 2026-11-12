//! Texture images: Targa (`.tga`, uncompressed or run-length, 24 or 32
//! bits) and DirectDraw Surface (`.dds`, DXT1, DXT3, DXT5 or 32-bit
//! uncompressed) decoded to RGBA8.
//!
//! Rows come out in the file's order: [`Rgba::top_down`] says whether the
//! first row is the picture's top (a Targa with its origin bit set, and
//! every DDS) or its bottom (a plain Targa). The terrain's tile reader
//! (`WorldHeightMap::readTiles`) takes a Targa's rows in file order
//! whatever its origin, so that order is kept rather than normalised.

use std::io;

/// An RGBA8 picture, `width * height * 4` bytes, rows in file order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rgba {
    pub width: usize,
    pub height: usize,
    /// Whether row 0 is the top of the picture.
    pub top_down: bool,
    pub pixels: Vec<u8>,
}

impl Rgba {
    /// The pixel at column `x` of file row `y`.
    pub fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let i = (y * self.width + x) * 4;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    /// The rows reordered so row 0 is the picture's top.
    pub fn into_top_down(mut self) -> Self {
        if !self.top_down {
            let row = self.width * 4;
            let mut flipped = Vec::with_capacity(self.pixels.len());
            for y in (0..self.height).rev() {
                flipped.extend_from_slice(&self.pixels[y * row..(y + 1) * row]);
            }
            self.pixels = flipped;
            self.top_down = true;
        }
        self
    }
}

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `TTargaHeader`'s fields that decoding needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TgaHeader {
    pub id_length: u8,
    pub color_map_type: u8,
    pub image_type: u8,
    pub width: u16,
    pub height: u16,
    pub pixel_depth: u8,
    pub descriptor: u8,
}

/// The 18-byte Targa header.
pub fn tga_header(data: &[u8]) -> io::Result<TgaHeader> {
    if data.len() < 18 {
        return Err(invalid("a Targa shorter than its header"));
    }
    let u16_at = |i: usize| u16::from_le_bytes([data[i], data[i + 1]]);
    Ok(TgaHeader {
        id_length: data[0],
        color_map_type: data[1],
        image_type: data[2],
        width: u16_at(12),
        height: u16_at(14),
        pixel_depth: data[16],
        descriptor: data[17],
    })
}

/// A true-colour Targa (image type 2, or 10 run-length encoded) of 24 or
/// 32 bits. A 24-bit one is opaque.
pub fn decode_tga(data: &[u8]) -> io::Result<Rgba> {
    let header = tga_header(data)?;
    if header.color_map_type != 0 {
        return Err(invalid("a colour-mapped Targa"));
    }
    let compressed = match header.image_type {
        2 => false,
        10 => true,
        other => return Err(invalid(format!("Targa image type {other}"))),
    };
    let bytes_per_pixel = match header.pixel_depth {
        24 => 3,
        32 => 4,
        other => return Err(invalid(format!("a {other}-bit Targa"))),
    };
    let (width, height) = (usize::from(header.width), usize::from(header.height));
    let count = width * height;
    let mut input = data
        .get(18 + usize::from(header.id_length)..)
        .ok_or_else(|| invalid("a Targa cut short in its id"))?;
    let mut take = |n: usize| -> io::Result<&[u8]> {
        if input.len() < n {
            return Err(invalid("a Targa cut short"));
        }
        let (head, tail) = input.split_at(n);
        input = tail;
        Ok(head)
    };
    let mut pixels = Vec::with_capacity(count * 4);
    let mut push = |bgra: &[u8]| {
        let a = if bytes_per_pixel == 4 { bgra[3] } else { 255 };
        pixels.extend_from_slice(&[bgra[2], bgra[1], bgra[0], a]);
    };
    let mut done = 0;
    while done < count {
        if compressed {
            let flag = take(1)?[0];
            let run = usize::from(flag & 0x7f) + 1;
            if run > count - done {
                return Err(invalid("a Targa run past its end"));
            }
            if flag & 0x80 != 0 {
                let pixel = take(bytes_per_pixel)?.to_vec();
                for _ in 0..run {
                    push(&pixel);
                }
            } else {
                for _ in 0..run {
                    push(take(bytes_per_pixel)?);
                }
            }
            done += run;
        } else {
            push(take(bytes_per_pixel)?);
            done += 1;
        }
    }
    Ok(Rgba {
        width,
        height,
        top_down: header.descriptor & 0x20 != 0,
        pixels,
    })
}

/// The 5:6:5 colour as RGB8, bits replicated into the low ones.
fn rgb565(c: u16) -> [u8; 3] {
    let r = (c >> 11) & 31;
    let g = (c >> 5) & 63;
    let b = c & 31;
    [
        ((r << 3) | (r >> 2)) as u8,
        ((g << 2) | (g >> 4)) as u8,
        ((b << 3) | (b >> 2)) as u8,
    ]
}

/// A DXT colour block's 16 pixels (row-major in the 4x4 block). `dxt1`
/// allows the three-colour mode with transparent black.
fn colour_block(block: &[u8], dxt1: bool) -> [[u8; 4]; 16] {
    let c0 = u16::from_le_bytes([block[0], block[1]]);
    let c1 = u16::from_le_bytes([block[2], block[3]]);
    let (a, b) = (rgb565(c0), rgb565(c1));
    let mix = |wa: u16, wb: u16, d: u16| -> [u8; 4] {
        let f = |i: usize| ((u16::from(a[i]) * wa + u16::from(b[i]) * wb) / d) as u8;
        [f(0), f(1), f(2), 255]
    };
    let palette = if c0 > c1 || !dxt1 {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(2, 1, 3),
            mix(1, 2, 3),
        ]
    } else {
        [
            [a[0], a[1], a[2], 255],
            [b[0], b[1], b[2], 255],
            mix(1, 1, 2),
            [0, 0, 0, 0],
        ]
    };
    let bits = u32::from_le_bytes([block[4], block[5], block[6], block[7]]);
    std::array::from_fn(|i| palette[((bits >> (2 * i)) & 3) as usize])
}

/// A DXT5 alpha block's 16 alphas.
fn alpha_block(block: &[u8]) -> [u8; 16] {
    let (a0, a1) = (u16::from(block[0]), u16::from(block[1]));
    let mut palette = [0u8; 8];
    palette[0] = a0 as u8;
    palette[1] = a1 as u8;
    if a0 > a1 {
        for i in 1..7u16 {
            palette[i as usize + 1] = (((7 - i) * a0 + i * a1) / 7) as u8;
        }
    } else {
        for i in 1..5u16 {
            palette[i as usize + 1] = (((5 - i) * a0 + i * a1) / 5) as u8;
        }
        palette[6] = 0;
        palette[7] = 255;
    }
    let mut bits = 0u64;
    for (i, byte) in block[2..8].iter().enumerate() {
        bits |= u64::from(*byte) << (8 * i);
    }
    std::array::from_fn(|i| palette[((bits >> (3 * i)) & 7) as usize])
}

/// The DDS's top mip level. DXT1, DXT3 and DXT5 are decoded; so is
/// uncompressed 32-bit (A8R8G8B8 / X8R8G8B8) and 24-bit (R8G8B8) data.
pub fn decode_dds(data: &[u8]) -> io::Result<Rgba> {
    if data.len() < 128 || &data[0..4] != b"DDS " {
        return Err(invalid("not a DDS"));
    }
    let u32_at = |i: usize| u32::from_le_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]);
    let height = u32_at(12) as usize;
    let width = u32_at(16) as usize;
    // DDS_PIXELFORMAT at 76: size, flags, fourCC, RGB bit count, masks.
    let pf_flags = u32_at(80);
    let four_cc = &data[84..88];
    let bit_count = u32_at(88);
    let body = &data[128..];
    let mut pixels = vec![0u8; width * height * 4];
    if pf_flags & 0x4 != 0 {
        let (block_bytes, kind) = match four_cc {
            b"DXT1" => (8, 1),
            b"DXT3" => (16, 3),
            b"DXT5" => (16, 5),
            other => {
                return Err(invalid(format!(
                    "DDS compression {}",
                    String::from_utf8_lossy(other)
                )))
            }
        };
        let (bw, bh) = (width.div_ceil(4), height.div_ceil(4));
        if body.len() < bw * bh * block_bytes {
            return Err(invalid("a DDS cut short"));
        }
        for by in 0..bh {
            for bx in 0..bw {
                let block = &body[(by * bw + bx) * block_bytes..][..block_bytes];
                let (alpha, colour) = match kind {
                    1 => (None, colour_block(block, true)),
                    3 => {
                        let explicit: [u8; 16] = std::array::from_fn(|i| {
                            let nibble = (block[i / 2] >> (4 * (i % 2))) & 0xf;
                            nibble * 17
                        });
                        (Some(explicit), colour_block(&block[8..], false))
                    }
                    _ => (Some(alpha_block(block)), colour_block(&block[8..], false)),
                };
                for i in 0..16 {
                    let (x, y) = (bx * 4 + i % 4, by * 4 + i / 4);
                    if x >= width || y >= height {
                        continue;
                    }
                    let mut p = colour[i];
                    if let Some(alpha) = alpha {
                        p[3] = alpha[i];
                    }
                    pixels[(y * width + x) * 4..][..4].copy_from_slice(&p);
                }
            }
        }
    } else if pf_flags & 0x40 != 0 && (bit_count == 32 || bit_count == 24) {
        let masks = [u32_at(92), u32_at(96), u32_at(100), u32_at(104)];
        let has_alpha = pf_flags & 0x1 != 0;
        let step = bit_count as usize / 8;
        if body.len() < width * height * step {
            return Err(invalid("a DDS cut short"));
        }
        let channel = |v: u32, mask: u32| -> u8 {
            if mask == 0 {
                return 255;
            }
            let shifted = (v & mask) >> mask.trailing_zeros();
            let max = mask >> mask.trailing_zeros();
            ((u64::from(shifted) * 255) / u64::from(max)) as u8
        };
        for i in 0..width * height {
            let b = &body[i * step..][..step];
            let mut v = u32::from(b[0]) | (u32::from(b[1]) << 8) | (u32::from(b[2]) << 16);
            if step == 4 {
                v |= u32::from(b[3]) << 24;
            }
            let a = if has_alpha { channel(v, masks[3]) } else { 255 };
            pixels[i * 4..][..4].copy_from_slice(&[
                channel(v, masks[0]),
                channel(v, masks[1]),
                channel(v, masks[2]),
                a,
            ]);
        }
    } else {
        return Err(invalid("an unsupported DDS pixel format"));
    }
    Ok(Rgba {
        width,
        height,
        top_down: true,
        pixels,
    })
}

/// A Targa or DDS by its contents (a DDS starts with `DDS `).
pub fn decode(data: &[u8]) -> io::Result<Rgba> {
    if data.starts_with(b"DDS ") {
        decode_dds(data)
    } else {
        decode_tga(data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tga(image_type: u8, depth: u8, w: u16, h: u16, descriptor: u8, body: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 18];
        d[2] = image_type;
        d[12..14].copy_from_slice(&w.to_le_bytes());
        d[14..16].copy_from_slice(&h.to_le_bytes());
        d[16] = depth;
        d[17] = descriptor;
        d.extend_from_slice(body);
        d
    }

    #[test]
    fn an_uncompressed_targa_swaps_bgr_and_keeps_its_file_row_order() {
        // 2x2, 24 bits, bottom-up: blue, green / red, white.
        let body = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        let image = decode_tga(&tga(2, 24, 2, 2, 0, &body)).unwrap();
        assert!(!image.top_down);
        assert_eq!(image.pixel(0, 0), [0, 0, 255, 255]);
        assert_eq!(image.pixel(1, 0), [0, 255, 0, 255]);
        assert_eq!(image.pixel(0, 1), [255, 0, 0, 255]);
        let flipped = image.into_top_down();
        assert_eq!(flipped.pixel(0, 0), [255, 0, 0, 255]);
    }

    #[test]
    fn a_run_length_targa_expands_runs_and_raw_packets() {
        // 3x1, 32 bits: a run of two (1,2,3,4) then one raw (5,6,7,8).
        let body = [0x81, 3, 2, 1, 4, 0x00, 7, 6, 5, 8];
        let image = decode_tga(&tga(10, 32, 3, 1, 0x20, &body)).unwrap();
        assert!(image.top_down);
        assert_eq!(image.pixel(0, 0), [1, 2, 3, 4]);
        assert_eq!(image.pixel(1, 0), [1, 2, 3, 4]);
        assert_eq!(image.pixel(2, 0), [5, 6, 7, 8]);
    }

    #[test]
    fn a_short_or_mapped_targa_is_refused() {
        assert!(decode_tga(&tga(2, 24, 2, 2, 0, &[0; 5])).is_err());
        assert!(decode_tga(&tga(1, 8, 1, 1, 0, &[0])).is_err());
    }

    fn dds(four_cc: &[u8; 4], w: u32, h: u32, body: &[u8]) -> Vec<u8> {
        let mut d = vec![0u8; 128];
        d[0..4].copy_from_slice(b"DDS ");
        d[4..8].copy_from_slice(&124u32.to_le_bytes());
        d[12..16].copy_from_slice(&h.to_le_bytes());
        d[16..20].copy_from_slice(&w.to_le_bytes());
        d[76..80].copy_from_slice(&32u32.to_le_bytes());
        d[80..84].copy_from_slice(&4u32.to_le_bytes());
        d[84..88].copy_from_slice(four_cc);
        d.extend_from_slice(body);
        d
    }

    #[test]
    fn a_dxt1_block_interpolates_its_four_colours() {
        // c0 = red (0xF800), c1 = blue (0x001F); indices 0,1,2,3 on row 0.
        let mut block = vec![0x00, 0xF8, 0x1F, 0x00];
        block.extend_from_slice(&[0b1110_0100, 0, 0, 0]);
        let image = decode_dds(&dds(b"DXT1", 4, 4, &block)).unwrap();
        assert_eq!(image.pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(image.pixel(1, 0), [0, 0, 255, 255]);
        assert_eq!(image.pixel(2, 0), [170, 0, 85, 255]);
        assert_eq!(image.pixel(3, 0), [85, 0, 170, 255]);
        assert_eq!(image.pixel(0, 3), [255, 0, 0, 255]);
    }

    #[test]
    fn a_dxt1_block_with_c0_not_above_c1_has_transparent_black() {
        let mut block = vec![0x1F, 0x00, 0x00, 0xF8];
        block.extend_from_slice(&[0b0000_0011, 0, 0, 0]);
        let image = decode_dds(&dds(b"DXT1", 4, 4, &block)).unwrap();
        assert_eq!(image.pixel(0, 0), [0, 0, 0, 0]);
    }

    #[test]
    fn dxt3_and_dxt5_carry_their_alpha() {
        let colour = [0xFF, 0xFF, 0xFF, 0xFF, 0, 0, 0, 0];
        let mut dxt3 = vec![0xF0, 0, 0, 0, 0, 0, 0, 0];
        dxt3.extend_from_slice(&colour);
        let image = decode_dds(&dds(b"DXT3", 4, 4, &dxt3)).unwrap();
        assert_eq!(image.pixel(0, 0)[3], 0);
        assert_eq!(image.pixel(1, 0)[3], 255);
        // a0 = 255, a1 = 0, pixel 0 index 1 (a1), pixel 1 index 2 (6/7*255+...).
        let mut dxt5 = vec![255, 0, 0b0001_0001, 0, 0, 0, 0, 0];
        dxt5.extend_from_slice(&colour);
        let image = decode_dds(&dds(b"DXT5", 4, 4, &dxt5)).unwrap();
        assert_eq!(image.pixel(0, 0)[3], 0);
        assert_eq!(image.pixel(1, 0)[3], 218);
        assert_eq!(image.pixel(2, 0)[3], 255);
    }

    #[test]
    fn an_uncompressed_dds_reads_its_channel_masks() {
        let mut d = dds(b"\0\0\0\0", 1, 1, &[0x10, 0x20, 0x30, 0x40]);
        d[80..84].copy_from_slice(&0x41u32.to_le_bytes());
        d[88..92].copy_from_slice(&32u32.to_le_bytes());
        d[92..96].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        d[96..100].copy_from_slice(&0x0000_FF00u32.to_le_bytes());
        d[100..104].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        d[104..108].copy_from_slice(&0xFF00_0000u32.to_le_bytes());
        let image = decode_dds(&d).unwrap();
        assert_eq!(image.pixel(0, 0), [0x30, 0x20, 0x10, 0x40]);
        assert!(decode(&d).is_ok());
    }
}
