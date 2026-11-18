// Based on EA and TheSuperHackers refdecode.cpp, CompressionManager.cpp and
// DataChunk.cpp; see reference/compression.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Original RefPack code (c) Electronic Arts Canada Inc. 1995-2002.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The engine's compressed-file wrapper and the RefPack decoder.
//!
//! Stock data compresses only `.map` files: RefPack (`EAR\0`) for Zero Hour,
//! plus one zlib (`ZL?\0`) map in the base game, decoded by
//! [`crate::inflate`]. Other wrapper types exist in the engine but are not
//! ported. See docs/COMPATIBILITY.md.
use std::io;

const MAX_DECODED: u32 = 256 * 1024 * 1024;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// `CompressionType`, from the four-byte tag of an eight-byte header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Compression {
    NoxLzh,
    /// Level 1-9; the level does not affect decoding.
    Zlib(u8),
    BTree,
    Huffman,
    RefPack,
}

/// `CompressionManager::getCompressionType`: data shorter than 8 bytes is
/// never compressed.
pub fn detect(data: &[u8]) -> Option<Compression> {
    if data.len() < 8 {
        return None;
    }
    Some(match &data[..4] {
        b"NOX\0" => Compression::NoxLzh,
        [b'Z', b'L', level @ b'1'..=b'9', 0] => Compression::Zlib(level - b'0'),
        b"EAB\0" => Compression::BTree,
        b"EAH\0" => Compression::Huffman,
        b"EAR\0" => Compression::RefPack,
        _ => return None,
    })
}

/// `CompressionManager::getUncompressedSize`: the little-endian `Int` after
/// the tag. Retail data is x86, so the native order is little-endian.
pub fn declared_size(data: &[u8]) -> Option<i32> {
    detect(data)?;
    Some(i32::from_le_bytes(data[4..8].try_into().unwrap()))
}

struct RefPackReader<'a> {
    stream: &'a [u8],
    position: usize,
    out: Vec<u8>,
    size: usize,
}

impl RefPackReader<'_> {
    fn byte(&mut self) -> io::Result<usize> {
        let byte = *self
            .stream
            .get(self.position)
            .ok_or_else(|| invalid("RefPack stream is truncated"))?;
        self.position += 1;
        Ok(usize::from(byte))
    }

    fn big_endian(&mut self, bytes: usize) -> io::Result<u32> {
        (0..bytes).try_fold(0u32, |value, _| Ok((value << 8) | self.byte()? as u32))
    }

    fn reserve(&self, count: usize) -> io::Result<()> {
        if self.out.len() + count > self.size {
            return Err(invalid("RefPack output exceeds declared size"));
        }
        Ok(())
    }

    fn literals(&mut self, count: usize) -> io::Result<()> {
        self.reserve(count)?;
        for _ in 0..count {
            let byte = self.byte()? as u8;
            self.out.push(byte);
        }
        Ok(())
    }

    /// Byte by byte: overlapping references repeat recent output.
    fn copy(&mut self, distance: usize, count: usize) -> io::Result<()> {
        if distance > self.out.len() {
            return Err(invalid("RefPack reference precedes output"));
        }
        self.reserve(count)?;
        let start = self.out.len() - distance;
        for i in 0..count {
            self.out.push(self.out[start + i]);
        }
        Ok(())
    }
}

/// `REF_decode`: returns the output and the number of stream bytes consumed.
///
/// The original trusts its input completely. Here every read, back reference
/// and write is checked, and the output must be exactly the size named in
/// the RefPack header; anything else is an error rather than undefined
/// behavior. The packtype is not validated, as in the original.
pub fn refpack_decode(stream: &[u8]) -> io::Result<(Vec<u8>, usize)> {
    let mut r = RefPackReader {
        stream,
        position: 0,
        out: Vec::new(),
        size: 0,
    };
    let packtype = r.big_endian(2)?;
    let size_bytes = if packtype & 0x8000 != 0 { 4 } else { 3 };
    if packtype & 0x100 != 0 {
        r.big_endian(size_bytes)?; // compressed size, skipped
    }
    let size = r.big_endian(size_bytes)?;
    if size > MAX_DECODED {
        return Err(invalid("RefPack size exceeds decoder limit"));
    }
    r.size = size as usize;
    r.out.reserve_exact(r.size);
    loop {
        let first = r.byte()?;
        if first & 0x80 == 0 {
            // Short form: 0-3 literals, 3-10 bytes from up to 1 KiB back.
            let second = r.byte()?;
            r.literals(first & 3)?;
            r.copy(
                ((first & 0x60) << 3) + second + 1,
                ((first & 0x1c) >> 2) + 3,
            )?;
        } else if first & 0x40 == 0 {
            // Int form: 0-3 literals, 4-67 bytes from up to 16 KiB back.
            let second = r.byte()?;
            let third = r.byte()?;
            r.literals(second >> 6)?;
            r.copy(((second & 0x3f) << 8) + third + 1, (first & 0x3f) + 4)?;
        } else if first & 0x20 == 0 {
            // Very int form: 0-3 literals, 5-1028 bytes from up to 128 KiB back.
            let second = r.byte()?;
            let third = r.byte()?;
            let fourth = r.byte()?;
            r.literals(first & 3)?;
            r.copy(
                ((first & 0x10) << 12) + (second << 8) + third + 1,
                ((first & 0x0c) << 6) + fourth + 5,
            )?;
        } else {
            let run = ((first & 0x1f) << 2) + 4;
            if run > 112 {
                // End of stream with 0-3 trailing literals.
                r.literals(first & 3)?;
                break;
            }
            r.literals(run)?;
        }
    }
    if r.out.len() != r.size {
        return Err(invalid("RefPack stream ended before declared size"));
    }
    Ok((r.out, r.position))
}

/// `CompressionManager::decompressData` for the ported types. Unported types
/// return `ErrorKind::Unsupported`.
pub fn decompress(data: &[u8]) -> io::Result<Vec<u8>> {
    match detect(data) {
        None => Err(invalid("data has no compression header")),
        Some(Compression::RefPack) => Ok(refpack_decode(&data[8..])?.0),
        // `z_uncompress` into a buffer of the declared size.
        Some(Compression::Zlib(_)) => {
            let declared = declared_size(data).unwrap_or(0);
            let limit = usize::try_from(declared)
                .ok()
                .filter(|&size| size <= MAX_DECODED as usize)
                .ok_or_else(|| invalid("zlib declared size is out of range"))?;
            crate::inflate::zlib_decode(&data[8..], limit)
        }
        Some(other) => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            format!("{other:?} decompression is not ported"),
        )),
    }
}

/// `CachedFileInputStream::open`, used for maps and other chunk files.
/// Uncompressed data is returned as is. Compressed data is replaced by its
/// decoded form only when the decoder's size equals the wrapper's declared
/// size; otherwise the original keeps the compressed bytes, and so does this.
/// Unported compression types are an error rather than silently raw.
pub fn read_chunk_file(data: Vec<u8>) -> io::Result<Vec<u8>> {
    let Some(declared) = declared_size(&data) else {
        return Ok(data);
    };
    match decompress(&data) {
        Ok(decoded) if i32::try_from(decoded.len()) == Ok(declared) => Ok(decoded),
        Err(error) if error.kind() == io::ErrorKind::Unsupported => Err(error),
        _ => Ok(data),
    }
}
