// Based on EA's GameText.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameTextManager` over a compiled string file (`Generals.csf`). The
//! text string file the retail build tries first (`data\Generals.str`)
//! and map string files are not ported.
use std::collections::HashMap;

/// `g_csfFile`, formatted with the registry language.
pub fn csf_file_name(language: &str) -> Vec<u8> {
    format!("data\\{language}\\Generals.csf").into_bytes()
}

/// `MAX_UITEXT_LENGTH`.
pub const MAX_UITEXT_LENGTH: usize = 10 * 1024;

const fn tag(id: &[u8; 4]) -> i32 {
    i32::from_be_bytes(*id)
}

const CSF_ID: i32 = tag(b"CSF ");
const CSF_LABEL: i32 = tag(b"LBL ");
const CSF_STRING: i32 = tag(b"STR ");
const CSF_STRINGWITHWAVE: i32 = tag(b"STRW");

/// `m_failed`, which every fetch returns when no text loaded.
pub const FAILED: &str = "***FATAL*** String Manager failed to initilaize properly";

/// `StringInfo`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StringInfo {
    pub label: Vec<u8>,
    pub text: Vec<u16>,
    pub speech: Vec<u8>,
}

/// `GameTextManager`.
#[derive(Debug, Clone, Default)]
pub struct GameText {
    /// Empty when the file was not found or did not parse, in which case
    /// every fetch gives [`FAILED`].
    pub strings: Vec<StringInfo>,
    /// The header's language, or 0 (`LANGUAGE_ID_US`) before version 2.
    pub language: i32,
    pub max_label_len: usize,
    /// The labels, lowercased, to the first string with each.
    lookup: HashMap<Vec<u8>, usize>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl Reader<'_> {
    fn bytes(&mut self, len: usize) -> Option<&[u8]> {
        let bytes = self.data.get(self.pos..self.pos.checked_add(len)?)?;
        self.pos += len;
        Some(bytes)
    }

    fn int(&mut self) -> Option<i32> {
        Some(i32::from_le_bytes(self.bytes(4)?.try_into().unwrap()))
    }

    fn len(&mut self) -> Option<usize> {
        usize::try_from(self.int()?).ok()
    }
}

/// `GameTextManager::stripSpaces`: drops leading spaces, runs of spaces,
/// and spaces before a newline, a tab or the end; spaces after a newline
/// or tab are dropped too.
pub fn strip_spaces(text: &mut Vec<u16>) {
    const SPACE: u16 = b' ' as u16;
    let mut out: Vec<u16> = Vec::with_capacity(text.len());
    let (mut last, mut skip_all) = (0u16, true);
    for &ch in text.iter() {
        if ch == SPACE && (last == SPACE || skip_all) {
            continue;
        }
        if ch == u16::from(b'\n') || ch == u16::from(b'\t') {
            if last == SPACE {
                out.pop();
            }
            skip_all = true;
            out.push(ch);
            last = ch;
            continue;
        }
        out.push(ch);
        last = ch;
        skip_all = false;
    }
    if last == SPACE {
        out.pop();
    }
    *text = out;
}

impl GameText {
    /// `GameTextManager::init` with a compiled string file's bytes, or
    /// `None` when it is missing. A file whose header is short or not
    /// `CSF ` loads nothing, as does one whose records do not parse: the
    /// original stops at a record that is not a label or string and drops
    /// all the text. Records cut short, labels or strings longer than the
    /// original's buffers, and more labels than the header counts (which
    /// overrun the original's array) fail here too.
    pub fn load_csf(file: Option<&[u8]>) -> Self {
        let mut text = GameText::default();
        let Some(data) = file else {
            return text;
        };
        let mut reader = Reader { data, pos: 0 };
        let header: Option<Vec<i32>> = (0..6).map(|_| reader.int()).collect();
        let Some(header) = header else {
            return text;
        };
        let [id, version, num_labels, _, _, langid] = header[..] else {
            unreachable!()
        };
        // No labels, or a negative count the original cannot allocate.
        if id != CSF_ID || num_labels <= 0 {
            return text;
        }
        let language = if version >= 2 { langid } else { 0 };
        let Some((strings, max_label_len)) = parse_records(&mut reader, num_labels) else {
            return text;
        };
        text.language = language;
        text.max_label_len = max_label_len;
        for (index, info) in strings.iter().enumerate() {
            text.lookup
                .entry(info.label.to_ascii_lowercase())
                .or_insert(index);
        }
        text.strings = strings;
        text
    }

    /// `GameTextManager::fetch`: the text of the label, matched without
    /// case, else `MISSING: '<label>'`. Of labels that differ only in case
    /// the original finds whichever its sort and binary search land on;
    /// here the first.
    pub fn fetch(&self, label: &[u8]) -> (Vec<u16>, bool) {
        if self.strings.is_empty() {
            return (FAILED.encode_utf16().collect(), false);
        }
        match self.lookup.get(&label.to_ascii_lowercase()) {
            Some(&index) => (self.strings[index].text.clone(), true),
            None => {
                let mut missing: Vec<u16> = "MISSING: '".encode_utf16().collect();
                missing.extend(label.iter().map(|&c| u16::from(c)));
                missing.push(u16::from(b'\''));
                (missing, false)
            }
        }
    }
}

/// `GameTextManager::parseCSF` after the header.
fn parse_records(reader: &mut Reader<'_>, num_labels: i32) -> Option<(Vec<StringInfo>, usize)> {
    let capacity = usize::try_from(num_labels).ok()?;
    let mut strings = Vec::new();
    let mut max_label_len = 0;
    while let Some(id) = reader.int() {
        if id != CSF_LABEL || strings.len() == capacity {
            return None;
        }
        let num_strings = reader.int()?;
        let len = reader.len()?;
        if len >= MAX_UITEXT_LENGTH {
            return None;
        }
        let mut info = StringInfo {
            label: until_zero(reader.bytes(len)?),
            ..StringInfo::default()
        };
        max_label_len = max_label_len.max(len);
        for num in 0..num_strings.max(0) {
            let id = reader.int()?;
            if id != CSF_STRING && id != CSF_STRINGWITHWAVE {
                return None;
            }
            let len = reader.len()?;
            if len >= MAX_UITEXT_LENGTH * 2 {
                return None;
            }
            let raw = reader.bytes(len * 2)?;
            if num == 0 {
                // Only the first string is used. Each character is stored
                // inverted, and a stored zero ends it.
                let mut text: Vec<u16> = raw
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .map(|&c| u16::from_le_bytes(c))
                    .take_while(|&c| c != 0)
                    .map(|c| !c)
                    .take_while(|&c| c != 0)
                    .collect();
                strip_spaces(&mut text);
                info.text = text;
            }
            if id == CSF_STRINGWITHWAVE {
                let len = reader.len()?;
                if len >= MAX_UITEXT_LENGTH {
                    return None;
                }
                let speech = reader.bytes(len)?;
                if num == 0 && len > 0 {
                    info.speech = until_zero(speech);
                }
            }
        }
        strings.push(info);
    }
    // The original sorts and searches all the entries the header counts,
    // so those never read are found by an empty label.
    strings.resize(capacity, StringInfo::default());
    Some((strings, max_label_len))
}

/// A C string read into a buffer: up to the first zero.
fn until_zero(bytes: &[u8]) -> Vec<u8> {
    let end = bytes.iter().position(|&c| c == 0).unwrap_or(bytes.len());
    bytes[..end].to_vec()
}
