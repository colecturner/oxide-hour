// Based on EA and TheSuperHackers BIGFileSystem.cpp; see reference/archives.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
use std::io::{self, BufReader, Read, Seek, SeekFrom, Write};

const MAX_ENTRIES: u32 = 1_000_000;
const MAX_NAME_BYTES: usize = 4096;
const MAX_INDEX_BYTES: u64 = 64 * 1024 * 1024;

fn invalid(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

/// One physical directory record, preserving its original name bytes and order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: Vec<u8>,
    pub offset: u32,
    pub size: u32,
}

impl Entry {
    /// ASCII escapes preserve arbitrary filename bytes without terminal controls.
    pub fn escaped_name(&self) -> String {
        self.name
            .iter()
            .flat_map(|byte| std::ascii::escape_default(*byte))
            .map(char::from)
            .collect()
    }
}

/// A read-only BIGF index. Payloads are streamed only when explicitly requested.
/// Header words ignored by the original readers are retained as opaque bytes.
pub struct Archive<R> {
    reader: BufReader<R>,
    entries: Vec<Entry>,
    header: [u8; 16],
    length: u64,
}

impl<R: Read + Seek> Archive<R> {
    pub fn open(reader: R) -> io::Result<Self> {
        let mut reader = BufReader::new(reader);
        let length = reader.seek(SeekFrom::End(0))?;
        reader.seek(SeekFrom::Start(0))?;
        let mut header = [0; 16];
        reader.read_exact(&mut header)?;
        if &header[..4] != b"BIGF" {
            return Err(invalid("unsupported archive signature (expected BIGF)"));
        }
        let count = u32::from_be_bytes(header[8..12].try_into().unwrap());
        if count > MAX_ENTRIES || u64::from(count) > (length - 16) / 9 {
            return Err(invalid(
                "archive entry count exceeds file size or inspector limit",
            ));
        }
        let mut entries = Vec::new();
        let mut position = 16u64;
        let mut index_limit = length.min(MAX_INDEX_BYTES);
        for _ in 0..count {
            if position + 8 > index_limit {
                return Err(invalid("directory record extends beyond index boundary"));
            }
            let mut record = [0; 8];
            reader.read_exact(&mut record)?;
            position += 8;
            let offset = u32::from_be_bytes(record[..4].try_into().unwrap());
            let size = u32::from_be_bytes(record[4..].try_into().unwrap());
            if u64::from(offset) + u64::from(size) > length {
                return Err(invalid("entry payload extends beyond archive"));
            }
            // Empty entries occupy no payload; retail PatchZH.big begins with
            // a zero-size "Data\*" record at offset 0.
            if size > 0 {
                index_limit = index_limit.min(u64::from(offset));
            }
            let mut name = Vec::new();
            loop {
                if position >= index_limit {
                    return Err(invalid("filename is unterminated before index boundary"));
                }
                let mut byte = [0];
                reader.read_exact(&mut byte)?;
                position += 1;
                if byte[0] == 0 {
                    break;
                }
                if name.len() == MAX_NAME_BYTES {
                    return Err(invalid("filename exceeds inspector limit"));
                }
                name.push(byte[0]);
            }
            if name.is_empty() {
                return Err(invalid("empty archive filename"));
            }
            entries.push(Entry { name, offset, size });
        }
        // The earliest payload bounds the entire directory, including records
        // whose payload offset was encountered before later directory records.
        if position > index_limit {
            return Err(invalid(
                "directory overlaps payload or exceeds inspector limit",
            ));
        }
        Ok(Self {
            reader,
            entries,
            header,
            length,
        })
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }
    pub fn header(&self) -> &[u8; 16] {
        &self.header
    }
    pub fn length(&self) -> u64 {
        self.length
    }

    /// Stream exactly the stored bytes of a physical entry. No decompression,
    /// name lookup, filesystem extraction, or game-level override resolution.
    pub fn copy_stored(&mut self, index: usize, output: &mut impl Write) -> io::Result<u64> {
        let entry = self.entries.get(index).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "entry index out of range")
        })?;
        self.reader.seek(SeekFrom::Start(u64::from(entry.offset)))?;
        let size = u64::from(entry.size);
        let copied = io::copy(&mut self.reader.by_ref().take(size), output)?;
        if copied != size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "archive changed or payload was truncated",
            ));
        }
        Ok(copied)
    }
}
