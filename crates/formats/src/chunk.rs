// Based on EA's DataChunk.cpp and .h; see reference/chunk.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DataChunkInput`: the nested, labelled chunks of map files.
//!
//! A chunk file starts with a table of contents (`CkMp`, a count, then
//! each label with its id) and continues with chunks: a 4-byte id, a 2-byte
//! version, a 4-byte size and that many bytes of data, which may hold
//! further chunks. Everything is little-endian. Reads go through the
//! original `CachedFileInputStream`: a read past the end of the file copies
//! what is left. Where that leaves the original reading uninitialized
//! memory, this port returns an error instead.
use iron_dunes_core::dict::{Dict, DictValue, DICT_MAX_LEN};
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use std::io;

/// `DataChunkVersionType`.
pub type ChunkVersion = u16;

/// The tag a chunk file's table of contents starts with.
pub const CHUNK_FILE_TAG: &[u8; 4] = b"CkMp";

/// `CHUNK_HEADER_BYTES`: a parent with less data left than this holds no
/// further chunks. (A chunk header is 10 bytes.)
const CHUNK_HEADER_BYTES: i32 = 4;

/// `Dict::DataType` values as stored.
const DICT_BOOL: i32 = 0;
const DICT_INT: i32 = 1;
const DICT_REAL: i32 = 2;
const DICT_ASCIISTRING: i32 = 3;
const DICT_UNICODESTRING: i32 = 4;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

fn past_end(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::UnexpectedEof,
        format!("{what} runs past the end of the file"),
    )
}

/// An `AsciiString` built from a buffer: it ends at the first NUL.
fn c_string(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    bytes[..end].to_vec()
}

/// `DataChunkTableOfContents`, as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TableOfContents {
    /// Labels and ids in file order. The original prepends each to its
    /// list, so lookups take the last match.
    pub mappings: Vec<(Vec<u8>, u32)>,
    /// `m_nextID`: one past the largest id read, at least 1.
    pub next_id: u32,
    /// `isOpenedForRead`: the tag was present, the count was positive and
    /// data follows the table.
    pub opened: bool,
}

impl TableOfContents {
    /// `getID`: 0 when the label is unknown.
    pub fn id(&self, name: &[u8]) -> u32 {
        self.mappings
            .iter()
            .rev()
            .find(|(label, _)| label == name)
            .map_or(0, |&(_, id)| id)
    }

    /// `getName`: empty when the id is unknown.
    pub fn name(&self, id: u32) -> &[u8] {
        self.mappings
            .iter()
            .rev()
            .find(|&&(_, mapped)| mapped == id)
            .map_or(&[], |(label, _)| label.as_slice())
    }
}

/// `DataChunkInfo`: what a parser is told about its chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct ChunkInfo {
    pub label: Vec<u8>,
    pub parent_label: Vec<u8>,
    pub version: ChunkVersion,
    pub data_size: i32,
}

/// `DataChunkParserPtr`: returns `false` to stop parsing.
pub type ChunkParser<U> = fn(&mut ChunkInput<'_, U>, &ChunkInfo, &mut U) -> io::Result<bool>;

/// `UserParser`.
struct Registered<U> {
    label: Vec<u8>,
    parent_label: Vec<u8>,
    parser: ChunkParser<U>,
}

/// `InputChunk`.
#[derive(Debug, Clone, Copy)]
struct InputChunk {
    id: u32,
    version: ChunkVersion,
    data_size: i32,
    data_left: i32,
}

/// `DataChunkInput` over a file's bytes (after [`crate::compression::read_chunk_file`]),
/// with parsers that receive `U`.
pub struct ChunkInput<'a, U> {
    data: &'a [u8],
    pos: usize,
    contents: TableOfContents,
    first_chunk: usize,
    parsers: Vec<Registered<U>>,
    /// The open chunks, innermost last.
    stack: Vec<InputChunk>,
}

impl<'a, U> ChunkInput<'a, U> {
    /// The constructor: reads the table of contents. Without the `CkMp` tag
    /// the table is left empty and the file cannot be parsed, as legacy
    /// files are treated.
    pub fn new(data: &'a [u8]) -> io::Result<Self> {
        let mut input = Self {
            data,
            pos: 0,
            contents: TableOfContents {
                next_id: 1,
                ..TableOfContents::default()
            },
            first_chunk: 0,
            parsers: Vec::new(),
            stack: Vec::new(),
        };
        input.read_contents()?;
        input.first_chunk = input.pos;
        Ok(input)
    }

    /// `DataChunkTableOfContents::read`.
    fn read_contents(&mut self) -> io::Result<()> {
        let mut tag = *b"xxxx";
        self.read_partial(&mut tag);
        if &tag != CHUNK_FILE_TAG {
            return Ok(());
        }
        let count = i32::from_le_bytes(self.read_exact("the table of contents")?);
        let mut max_id = 0;
        for _ in 0..count {
            let [len] = self.read_exact("the table of contents")?;
            let name = c_string(self.take(usize::from(len), "the table of contents")?);
            let id = u32::from_le_bytes(self.read_exact("the table of contents")?);
            self.contents.mappings.push((name, id));
            max_id = max_id.max(id);
        }
        self.contents.opened = count > 0 && !self.at_end_of_file();
        self.contents.next_id = self.contents.next_id.max(max_id.wrapping_add(1));
        Ok(())
    }

    /// `CachedFileInputStream::read`: copies what is left of the file.
    fn read_partial(&mut self, buffer: &mut [u8]) -> usize {
        let count = buffer.len().min(self.data.len() - self.pos);
        buffer[..count].copy_from_slice(&self.data[self.pos..self.pos + count]);
        self.pos += count;
        count
    }

    fn take(&mut self, len: usize, what: &str) -> io::Result<&'a [u8]> {
        if self.data.len() - self.pos < len {
            self.pos = self.data.len();
            return Err(past_end(what));
        }
        let bytes = &self.data[self.pos..self.pos + len];
        self.pos += len;
        Ok(bytes)
    }

    fn read_exact<const N: usize>(&mut self, what: &str) -> io::Result<[u8; N]> {
        Ok(self.take(N, what)?.try_into().expect("N bytes"))
    }

    pub fn contents(&self) -> &TableOfContents {
        &self.contents
    }

    /// `isValidFileType`.
    pub fn is_valid_file_type(&self) -> bool {
        self.contents.opened
    }

    /// `registerParser`: a parser for chunks labelled `label` whose parent
    /// is labelled `parent_label` (empty at the top level). Parsers
    /// registered later are tried first.
    pub fn register_parser(&mut self, label: &[u8], parent_label: &[u8], parser: ChunkParser<U>) {
        self.parsers.push(Registered {
            label: label.to_vec(),
            parent_label: parent_label.to_vec(),
            parser,
        });
    }

    /// `parse`: opens each chunk from the current position to the end of
    /// the file or of the enclosing chunk, hands it to the first parser
    /// matching its label and its parent's, and closes it. Returns `false`
    /// when the file has no table of contents or a parser returns `false`.
    /// A chunk whose header ends exactly at the end of the file is opened
    /// but neither parsed nor closed.
    pub fn parse(&mut self, user: &mut U) -> io::Result<bool> {
        if !self.contents.opened {
            return Ok(false);
        }
        let parent_label = match self.stack.last() {
            Some(chunk) => self.contents.name(chunk.id).to_vec(),
            None => Vec::new(),
        };
        while !self.at_end_of_file() {
            if self
                .stack
                .last()
                .is_some_and(|chunk| chunk.data_left < CHUNK_HEADER_BYTES)
            {
                break;
            }
            let (label, version) = self.open_data_chunk();
            if self.at_end_of_file() {
                break;
            }
            let parser = self
                .parsers
                .iter()
                .rev()
                .find(|p| p.label == label && p.parent_label == parent_label)
                .map(|p| p.parser);
            if let Some(parser) = parser {
                let info = ChunkInfo {
                    label,
                    parent_label: parent_label.clone(),
                    version,
                    data_size: self.chunk_data_size() as i32,
                };
                if !parser(self, &info, user)? {
                    return Ok(false);
                }
            }
            self.close_data_chunk();
        }
        Ok(true)
    }

    /// `reset`: back to the first chunk with none open.
    pub fn reset(&mut self) {
        self.stack.clear();
        self.pos = self.first_chunk;
    }

    /// `openDataChunk`: reads a chunk header and returns the chunk's label
    /// (empty at the end of the file or for an unknown id) and version.
    /// Header bytes past the end of the file read as zero.
    pub fn open_data_chunk(&mut self) -> (Vec<u8>, ChunkVersion) {
        let mut id = [0; 4];
        self.read_partial(&mut id);
        self.decrement_data_left(4);
        let mut version = [0; 2];
        self.read_partial(&mut version);
        self.decrement_data_left(2);
        let mut size = [0; 4];
        self.read_partial(&mut size);
        self.decrement_data_left(4);
        let data_size = i32::from_le_bytes(size);
        let chunk = InputChunk {
            id: u32::from_le_bytes(id),
            version: u16::from_le_bytes(version),
            data_size,
            data_left: data_size,
        };
        self.stack.push(chunk);
        if self.at_end_of_file() {
            return (Vec::new(), chunk.version);
        }
        (self.contents.name(chunk.id).to_vec(), chunk.version)
    }

    /// `closeDataChunk`: skips the rest of the innermost chunk and closes
    /// it. Does nothing with no chunk open.
    pub fn close_data_chunk(&mut self) {
        let Some(&chunk) = self.stack.last() else {
            return;
        };
        if chunk.data_left > 0 {
            let target = (self.pos as u32).wrapping_add(chunk.data_left as u32) as usize;
            self.pos = target.min(self.data.len());
            self.decrement_data_left(chunk.data_left);
        }
        self.stack.pop();
    }

    /// `atEndOfFile`.
    pub fn at_end_of_file(&self) -> bool {
        self.pos == self.data.len()
    }

    /// `atEndOfChunk`: true with no chunk open.
    pub fn at_end_of_chunk(&self) -> bool {
        self.stack.last().is_none_or(|chunk| chunk.data_left <= 0)
    }

    /// The file position (`tell`).
    pub fn position(&self) -> usize {
        self.pos
    }

    /// The number of open chunks.
    pub fn depth(&self) -> usize {
        self.stack.len()
    }

    /// `getChunkLabel`: empty with no chunk open.
    pub fn chunk_label(&self) -> &[u8] {
        self.stack
            .last()
            .map_or(&[], |chunk| self.contents.name(chunk.id))
    }

    /// `getChunkVersion`: 0 with no chunk open.
    pub fn chunk_version(&self) -> ChunkVersion {
        self.stack.last().map_or(0, |chunk| chunk.version)
    }

    /// `getChunkDataSize`: 0 with no chunk open.
    pub fn chunk_data_size(&self) -> u32 {
        self.stack.last().map_or(0, |chunk| chunk.data_size as u32)
    }

    /// `getChunkDataSizeLeft`: 0 with no chunk open; negative counts wrap,
    /// as in the original's unsigned return.
    pub fn chunk_data_size_left(&self) -> u32 {
        self.stack.last().map_or(0, |chunk| chunk.data_left as u32)
    }

    /// `decrementDataLeft`: every open chunk counts the bytes read.
    fn decrement_data_left(&mut self, size: i32) {
        for chunk in &mut self.stack {
            chunk.data_left = chunk.data_left.wrapping_sub(size);
        }
    }

    /// Reads `len` bytes, counting them against the open chunks. Like the
    /// original, a read may run past the end of its chunk (into whatever
    /// follows); past the end of the file it is an error.
    fn read_bytes(&mut self, len: usize, what: &str) -> io::Result<&'a [u8]> {
        let bytes = self.take(len, what)?;
        self.decrement_data_left(len as i32);
        Ok(bytes)
    }

    fn read_array<const N: usize>(&mut self, what: &str) -> io::Result<[u8; N]> {
        Ok(self.read_bytes(N, what)?.try_into().expect("N bytes"))
    }

    /// `readReal`.
    pub fn read_real(&mut self) -> io::Result<f32> {
        self.read_array("a real").map(f32::from_le_bytes)
    }

    /// `readInt`.
    pub fn read_int(&mut self) -> io::Result<i32> {
        self.read_array("an int").map(i32::from_le_bytes)
    }

    /// `readByte` (`Byte` is a signed char).
    pub fn read_byte(&mut self) -> io::Result<i8> {
        self.read_array("a byte").map(i8::from_le_bytes)
    }

    /// `readArrayOfBytes`.
    pub fn read_array_of_bytes(&mut self, len: usize) -> io::Result<&'a [u8]> {
        self.read_bytes(len, "a byte array")
    }

    fn read_length(&mut self, what: &str) -> io::Result<u16> {
        self.read_array(what).map(u16::from_le_bytes)
    }

    /// `readAsciiString`: a 16-bit length, then the bytes; the string ends
    /// at the first NUL.
    pub fn read_ascii_string(&mut self) -> io::Result<Vec<u8>> {
        let len = self.read_length("a string")?;
        Ok(c_string(self.read_bytes(usize::from(len), "a string")?))
    }

    /// `readUnicodeString`: a 16-bit count, then that many UTF-16 units;
    /// the string ends at the first NUL.
    pub fn read_unicode_string(&mut self) -> io::Result<Vec<u16>> {
        let len = usize::from(self.read_length("a string")?);
        let bytes = self.read_bytes(len * 2, "a string")?;
        let units = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&unit| u16::from_le_bytes(unit))
            .take_while(|&unit| unit != 0)
            .collect();
        Ok(units)
    }

    /// An int holding a label id above its low 8 bits, as `Dict` keys are
    /// stored; the label is keyed. Returns the key and the low 8 bits.
    fn read_key_and_type(
        &mut self,
        name_keys: &mut NameKeyGenerator,
    ) -> io::Result<(NameKey, i32)> {
        let key_and_type = self.read_int()?;
        let label = self.contents.name((key_and_type >> 8) as u32).to_vec();
        Ok((name_keys.name_to_key(&label), key_and_type & 0xff))
    }

    /// `readNameKey`: a label id (with a type the original checks only in
    /// debug builds), keyed by its label.
    pub fn read_name_key(&mut self, name_keys: &mut NameKeyGenerator) -> io::Result<NameKey> {
        self.read_key_and_type(name_keys).map(|(key, _)| key)
    }

    /// `readDict`: a 16-bit count, then each key (keyed by its label before
    /// its value is read) with its typed value. More than
    /// [`DICT_MAX_LEN`] pairs, where the original throws on allocation,
    /// or an unknown type is an error.
    pub fn read_dict(&mut self, name_keys: &mut NameKeyGenerator) -> io::Result<Dict> {
        let len = self.read_length("a dictionary")?;
        if usize::from(len) > DICT_MAX_LEN {
            return Err(invalid(format!("dictionary of {len} pairs")));
        }
        let mut dict = Dict::default();
        for _ in 0..len {
            let (key, data_type) = self.read_key_and_type(name_keys)?;
            let value = match data_type {
                DICT_BOOL => DictValue::Bool(self.read_byte()? != 0),
                DICT_INT => DictValue::Int(self.read_int()?),
                DICT_REAL => DictValue::Real(self.read_real()?),
                DICT_ASCIISTRING => DictValue::AsciiString(self.read_ascii_string()?),
                DICT_UNICODESTRING => DictValue::UnicodeString(self.read_unicode_string()?),
                other => return Err(invalid(format!("dictionary value of type {other}"))),
            };
            dict.set(key, value);
        }
        Ok(dict)
    }
}
