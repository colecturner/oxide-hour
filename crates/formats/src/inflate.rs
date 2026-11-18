// Written for this project from RFC 1950 (zlib) and RFC 1951 (DEFLATE).
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A small zlib/DEFLATE decoder for `CompressionManager`'s `ZL1\0`-`ZL9\0`
//! wrapper, which retail decodes with zlib 1.1's `uncompress`.
//!
//! `uncompress` takes a zlib stream (RFC 1950: a two-byte header, DEFLATE
//! blocks, then the big-endian Adler-32 of the output) and fails on a bad
//! header, a preset dictionary, malformed blocks, an output larger than the
//! buffer it is given, or a checksum mismatch. This decoder fails in the same
//! cases, with an error in place of zlib's return codes.
use std::io;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// Base lengths and extra bits of length codes 257-285.
const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
/// Base distances and extra bits of distance codes 0-29.
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];
/// The order code length code lengths are stored in (RFC 1951 3.2.7).
const CLEN_ORDER: [usize; 19] = [
    16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
];

struct Bits<'a> {
    data: &'a [u8],
    position: usize,
    buffer: u32,
    count: u32,
}

impl Bits<'_> {
    fn bits(&mut self, n: u32) -> io::Result<u32> {
        while self.count < n {
            let byte = *self
                .data
                .get(self.position)
                .ok_or_else(|| invalid("zlib stream is truncated"))?;
            self.position += 1;
            self.buffer |= u32::from(byte) << self.count;
            self.count += 8;
        }
        let value = self.buffer & ((1u32 << n) - 1);
        self.buffer = if n == 32 { 0 } else { self.buffer >> n };
        self.count -= n;
        Ok(value)
    }

    /// Drops the bits left in the current byte (stored blocks start on one).
    fn align(&mut self) {
        let drop = self.count % 8;
        self.buffer >>= drop;
        self.count -= drop;
    }

    fn byte(&mut self) -> io::Result<u8> {
        Ok(self.bits(8)? as u8)
    }
}

/// A canonical Huffman code (RFC 1951 3.2.2), decoded bit by bit.
struct Huffman {
    /// Codes of each length, 0-15.
    counts: [u16; 16],
    /// Symbols ordered by code.
    symbols: Vec<u16>,
}

impl Huffman {
    /// Rejects over-subscribed codes, as zlib's `inflate_table` does; an
    /// incomplete code is allowed (a lone distance code, for example), and a
    /// symbol it lacks is a decoding error.
    fn new(lengths: &[u8]) -> io::Result<Self> {
        let mut counts = [0u16; 16];
        for &length in lengths {
            counts[usize::from(length)] += 1;
        }
        counts[0] = 0;
        let mut left = 1i32;
        for &count in &counts[1..] {
            left = (left << 1) - i32::from(count);
            if left < 0 {
                return Err(invalid("zlib Huffman code is over-subscribed"));
            }
        }
        let mut offsets = [0u16; 16];
        for length in 1..15 {
            offsets[length + 1] = offsets[length] + counts[length];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length != 0 {
                symbols[usize::from(offsets[usize::from(length)])] = symbol as u16;
                offsets[usize::from(length)] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, bits: &mut Bits<'_>) -> io::Result<u16> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for length in 1..16 {
            code |= bits.bits(1)? as i32;
            let count = i32::from(self.counts[length]);
            if code - first < count {
                return Ok(self.symbols[(index + code - first) as usize]);
            }
            index += count;
            first = (first + count) << 1;
            code <<= 1;
        }
        Err(invalid("zlib stream has an invalid Huffman code"))
    }
}

fn fixed_codes() -> (Huffman, Huffman) {
    let mut lengths = [0u8; 288];
    lengths[..144].fill(8);
    lengths[144..256].fill(9);
    lengths[256..280].fill(7);
    lengths[280..].fill(8);
    (
        Huffman::new(&lengths).expect("fixed literal code"),
        Huffman::new(&[5u8; 30]).expect("fixed distance code"),
    )
}

fn dynamic_codes(bits: &mut Bits<'_>) -> io::Result<(Huffman, Huffman)> {
    let literals = bits.bits(5)? as usize + 257;
    let distances = bits.bits(5)? as usize + 1;
    let code_lengths = bits.bits(4)? as usize + 4;
    if literals > 286 || distances > 30 {
        return Err(invalid("zlib dynamic block has too many codes"));
    }
    let mut clens = [0u8; 19];
    for &slot in &CLEN_ORDER[..code_lengths] {
        clens[slot] = bits.bits(3)? as u8;
    }
    let clen_code = Huffman::new(&clens)?;
    let mut lengths = vec![0u8; literals + distances];
    let mut i = 0;
    while i < lengths.len() {
        let symbol = clen_code.decode(bits)?;
        let (value, repeat) = match symbol {
            0..=15 => (symbol as u8, 1),
            16 => {
                let previous = *i
                    .checked_sub(1)
                    .and_then(|p| lengths.get(p))
                    .ok_or_else(|| invalid("zlib length repeat has no previous length"))?;
                (previous, 3 + bits.bits(2)? as usize)
            }
            17 => (0, 3 + bits.bits(3)? as usize),
            _ => (0, 11 + bits.bits(7)? as usize),
        };
        if i + repeat > lengths.len() {
            return Err(invalid("zlib code lengths overrun"));
        }
        lengths[i..i + repeat].fill(value);
        i += repeat;
    }
    if lengths[256] == 0 {
        return Err(invalid("zlib dynamic block has no end-of-block code"));
    }
    Ok((
        Huffman::new(&lengths[..literals])?,
        Huffman::new(&lengths[literals..])?,
    ))
}

fn push(out: &mut Vec<u8>, limit: usize, byte: u8) -> io::Result<()> {
    if out.len() >= limit {
        return Err(invalid("zlib output exceeds its buffer"));
    }
    out.push(byte);
    Ok(())
}

/// Adler-32 (RFC 1950 8.2).
pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &byte in chunk {
            a += u32::from(byte);
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

/// `uncompress(dest, &destLen, source, sourceLen)` with a `limit`-byte
/// destination: the decoded bytes, or an error where zlib returns one.
/// Bytes after the checksum are ignored, as `uncompress` ignores them.
pub fn zlib_decode(stream: &[u8], limit: usize) -> io::Result<Vec<u8>> {
    if stream.len() < 2 {
        return Err(invalid("zlib stream is truncated"));
    }
    let (cmf, flg) = (stream[0], stream[1]);
    if cmf & 0x0f != 8 || cmf >> 4 > 7 {
        return Err(invalid("zlib stream is not DEFLATE with a 32 KiB window"));
    }
    if (u16::from(cmf) << 8 | u16::from(flg)) % 31 != 0 {
        return Err(invalid("zlib header check fails"));
    }
    if flg & 0x20 != 0 {
        return Err(invalid("zlib stream needs a preset dictionary"));
    }
    let mut bits = Bits {
        data: stream,
        position: 2,
        buffer: 0,
        count: 0,
    };
    let mut out = Vec::new();
    loop {
        let last = bits.bits(1)? == 1;
        match bits.bits(2)? {
            0 => {
                bits.align();
                let len = bits.bits(16)?;
                let nlen = bits.bits(16)?;
                if len != !nlen & 0xffff {
                    return Err(invalid("zlib stored block length check fails"));
                }
                for _ in 0..len {
                    let byte = bits.byte()?;
                    push(&mut out, limit, byte)?;
                }
            }
            kind @ (1 | 2) => {
                let (literal, distance) = if kind == 1 {
                    fixed_codes()
                } else {
                    dynamic_codes(&mut bits)?
                };
                loop {
                    let symbol = usize::from(literal.decode(&mut bits)?);
                    if symbol < 256 {
                        push(&mut out, limit, symbol as u8)?;
                        continue;
                    }
                    if symbol == 256 {
                        break;
                    }
                    let code = symbol - 257;
                    if code >= 29 {
                        return Err(invalid("zlib length code is out of range"));
                    }
                    let length = usize::from(LENGTH_BASE[code])
                        + bits.bits(u32::from(LENGTH_EXTRA[code]))? as usize;
                    let code = usize::from(distance.decode(&mut bits)?);
                    if code >= 30 {
                        return Err(invalid("zlib distance code is out of range"));
                    }
                    let back = usize::from(DIST_BASE[code])
                        + bits.bits(u32::from(DIST_EXTRA[code]))? as usize;
                    if back > out.len() {
                        return Err(invalid("zlib distance precedes the output"));
                    }
                    let start = out.len() - back;
                    for i in 0..length {
                        let byte = out[start + i];
                        push(&mut out, limit, byte)?;
                    }
                }
            }
            _ => return Err(invalid("zlib block type 3 is reserved")),
        }
        if last {
            break;
        }
    }
    bits.align();
    let mut check = 0u32;
    for _ in 0..4 {
        check = (check << 8) | u32::from(bits.byte()?);
    }
    if check != adler32(&out) {
        return Err(invalid("zlib Adler-32 check fails"));
    }
    Ok(out)
}
