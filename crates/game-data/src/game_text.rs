// Based on EA's GameText.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameTextManager` over the text string file (`data\Generals.str`, which
//! a release build reads first when it exists, as mods such as ShockWave
//! ship), else the compiled string file (`Generals.csf`), and the per-map
//! string file (`map.str`) `GameLogic::loadMapINI` hands it.
//!
//! `reference/ea-GameText.cpp:1129-1260` parses a map string file and keeps
//! its table beside the CSF one; [`GameText::fetch`] falls back to it after
//! the CSF table (`:1267-1324`). `GameLogic::loadMapINI` calls
//! `initMapStringFile` only when the file exists (`reference/ea-GameLogic.cpp:2443-2449`).
use std::collections::HashMap;

/// `g_strFile`.
pub const STR_FILE: &[u8] = b"data\\Generals.str";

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

/// Not in retail: the port's own strings (its secret unit's name and
/// commands), found after the game's tables and the map's, so a label the
/// game defines is never shadowed. `&` marks a hotkey as in the game's.
///
/// The `IronDunes*` label names are kept from Iron Dunes for 1.0.0
/// compatibility: the Tectonyx data (`crates/logic/assets/kaiju/Tectonyx.ini`,
/// left byte-identical by the rename) refers to them.
pub const PORT_STRINGS: &[(&str, &str)] = &[
    ("OBJECT:Tectonyx", "Tectonyx"),
    ("CONTROLBAR:IronDunesTectonyxBreath", "Atomic &Breath"),
    (
        "CONTROLBAR:IronDunesTooltipTectonyxBreath",
        "Charges and breathes a three-pulse beam at the target spot, ending in a \
         nuclear blast. Long reload.",
    ),
    ("CONTROLBAR:IronDunesTectonyxStomp", "Tectonic S&tomp"),
    (
        "CONTROLBAR:IronDunesTooltipTectonyxStomp",
        "Shakes the ground around it: crushes infantry, damages and throws \
         nearby vehicles.",
    ),
    ("CONTROLBAR:IronDunesTectonyxRoar", "&Roar"),
    (
        "CONTROLBAR:IronDunesTooltipTectonyxRoar",
        "Enemy infantry and crews nearby freeze in terror; nearby allies fight \
         harder and heal for a few seconds.",
    ),
    ("CONTROLBAR:IronDunesTectonyxBurrow", "B&urrow"),
    (
        "CONTROLBAR:IronDunesTooltipTectonyxBurrow",
        "Digs down, travels underground out of reach and bursts out at the \
         target spot. Long reload.",
    ),
];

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
    /// `m_mapStringInfo`/`m_mapStringLUT`, loaded by
    /// [`GameText::init_map_string_file`].
    pub map_strings: MapStringTable,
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

/// The parsed form of one `map.str`: `m_mapStringInfo` plus the sorted
/// `m_mapStringLUT` retail builds in `GameTextManager::initMapStringFile`
/// (`reference/ea-GameText.cpp:1132-1155`).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MapStringTable {
    /// `m_mapStringInfo`. Retail sizes the array from `getStringCount`,
    /// which counts `END` lines and adds 500 (`:821-859`), then leaves the
    /// entries no block filled as default strings. The LUT covers all of
    /// them, so an empty label finds an empty string.
    pub strings: Vec<StringInfo>,
    /// `m_maxLabelLen` after the map file.
    pub max_label_len: usize,
    /// `parseMapStringFile`'s return value. `initMapStringFile` ignores it,
    /// so a file whose last block has no `END` keeps the strings parsed
    /// before the truncation.
    pub complete: bool,
    /// `m_mapStringLUT`, matched without case.
    lookup: HashMap<Vec<u8>, usize>,
}

impl MapStringTable {
    /// `GameTextManager::initMapStringFile`'s two passes over a map string
    /// file that exists: `getStringCount` sizes the array, then
    /// `parseMapStringFile` fills it. `TheLanguageFilter` masking is not
    /// ported.
    pub fn parse(file: &[u8]) -> Self {
        // `openFile(..., File::READ | File::TEXT)` and the C runtime's text
        // mode turn CRLF into LF before `readLine`/`readChar` see it.
        let data = text_mode(file);
        let capacity = count_map_strings(&data);
        let (mut strings, max_label_len, complete) = parse_map_string_blocks(&data);
        if strings.len() < capacity {
            strings.resize(capacity, StringInfo::default());
        }
        let mut lookup = HashMap::new();
        for (index, info) in strings.iter().enumerate() {
            lookup
                .entry(info.label.to_ascii_lowercase())
                .or_insert(index);
        }
        MapStringTable {
            strings,
            max_label_len,
            complete,
            lookup,
        }
    }

    /// The map string table's half of `GameTextManager::fetch`: the text of
    /// the label, matched without case. Padding entries make the empty label
    /// resolve to an empty string, as retail's LUT does.
    pub fn fetch(&self, label: &[u8]) -> Option<&[u16]> {
        self.lookup
            .get(&label.to_ascii_lowercase())
            .map(|&index| self.strings[index].text.as_slice())
    }
}

/// The C runtime's text mode translation over a whole file.
fn text_mode(data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut index = 0;
    while index < data.len() {
        if data[index] == b'\r' && data.get(index + 1) == Some(&b'\n') {
            index += 1;
        }
        out.push(data[index]);
        index += 1;
    }
    out
}

/// `iswspace` for the ASCII bytes a string file holds.
fn is_space(ch: u8) -> bool {
    matches!(ch, b' ' | b'\t' | b'\n' | b'\r' | 0x0B | 0x0C)
}

/// `GameTextManager::removeLeadingAndTrailing` (`:494-517`).
fn trim_space(line: &[u8]) -> &[u8] {
    let start = line.iter().position(|&ch| !is_space(ch));
    let Some(start) = start else {
        return &[];
    };
    let end = line.iter().rposition(|&ch| !is_space(ch)).unwrap() + 1;
    &line[start..end]
}

/// `stricmp` for the labels a string file holds.
fn eq_ignore_case(left: &[u8], right: &[u8]) -> bool {
    left.eq_ignore_ascii_case(right)
}

/// A `File` opened for text reading: `readLine` and `readChar` share it.
struct TextReader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl TextReader<'_> {
    fn read_char(&mut self) -> Option<u8> {
        let ch = *self.data.get(self.pos)?;
        self.pos += 1;
        Some(ch)
    }

    /// `GameTextManager::readLine` (`:1363-1383`): at most `max` bytes, up
    /// to but not including the newline. `None` when the file is exhausted
    /// before a byte is read.
    fn read_line(&mut self, max: usize) -> Option<Vec<u8>> {
        let mut line = Vec::new();
        let mut read = false;
        while line.len() < max {
            match self.read_char() {
                Some(b'\n') => {
                    read = true;
                    break;
                }
                Some(ch) => {
                    read = true;
                    line.push(ch);
                }
                None => break,
            }
        }
        read.then_some(line)
    }
}

/// The bytes `readToEndOfQuote` still has in the line that opened the
/// quote, then the rest of the file.
struct QuoteInput<'a, 'b> {
    initial: &'a [u8],
    pos: usize,
    reader: &'a mut TextReader<'b>,
}

impl QuoteInput<'_, '_> {
    fn next(&mut self) -> Option<u8> {
        if self.pos < self.initial.len() {
            let ch = self.initial[self.pos];
            self.pos += 1;
            Some(ch)
        } else {
            self.reader.read_char()
        }
    }
}

/// `GameTextManager::readToEndOfQuote` (`:523-646`): the quoted text with
/// newlines folded to spaces, and the wave file token after the closing
/// quote. Escapes are left for [`translate_copy`] except that an escaped
/// quote does not close the string. Retail's `readChar` gives 0 at end of
/// file, which cannot close a quote; this stops at the file's end instead.
fn read_to_end_of_quote(
    reader: &mut TextReader<'_>,
    initial: &[u8],
    max: usize,
) -> (Vec<u8>, Vec<u8>) {
    let mut input = QuoteInput {
        initial,
        pos: 0,
        reader,
    };
    let mut text = Vec::new();
    let mut slash = false;
    while text.len() < max {
        let Some(mut ch) = input.next() else {
            break;
        };
        if ch == b'\n' {
            slash = false;
            ch = b' ';
        } else if ch == b'\\' && !slash {
            slash = true;
        } else if ch == b'\\' && slash {
            slash = false;
        } else if ch == b'"' && !slash {
            break;
        } else {
            slash = false;
        }
        if is_space(ch) {
            ch = b' ';
        }
        text.push(ch);
    }

    // Ignore everything up to the newline that ends the closing quote's
    // line, collecting the first alphanumeric/underscore token after an
    // optional `=`.
    let mut speech = Vec::new();
    let mut state = 0u8;
    while let Some(ch) = input.next() {
        if ch == b'\n' {
            break;
        }
        match state {
            0 => {
                if is_space(ch) || ch == b'=' {
                    continue;
                }
                state = 1;
                if ch.is_ascii_alphanumeric() || ch == b'_' {
                    speech.push(ch);
                } else {
                    state = 2;
                }
            }
            1 => {
                if ch.is_ascii_alphanumeric() || ch == b'_' {
                    speech.push(ch);
                } else {
                    state = 2;
                }
            }
            _ => {}
        }
    }
    // A token ending in a digit gets an `e`, as waveform names in the
    // generated files do.
    if speech.last().is_some_and(u8::is_ascii_digit) {
        speech.push(b'e');
    }
    (text, speech)
}

/// `GameTextManager::translateCopy`'s non-jabber path (`:763-815`).
fn translate_copy(input: &[u8]) -> Vec<u16> {
    let mut out = Vec::new();
    let mut slash = false;
    for &ch in input {
        if ch == 0 {
            break;
        }
        if slash {
            slash = false;
            out.push(u16::from(match ch {
                b'\\' => b'\\',
                b'\'' => b'\'',
                b'"' => b'"',
                b'?' => b'?',
                b't' => b'\t',
                b'n' => b'\n',
                _ => ch,
            }));
        } else if ch != b'\\' {
            out.push(u16::from(ch));
        } else {
            slash = true;
        }
    }
    out
}

/// `GameTextManager::getStringCount` (`:821-859`): count the `END` lines
/// outside quoted text, then add retail's spare 500 entries.
fn count_map_strings(data: &[u8]) -> usize {
    let mut reader = TextReader { data, pos: 0 };
    let mut count = 0usize;
    while let Some(line) = reader.read_line(MAX_UITEXT_LENGTH - 1) {
        let line = trim_space(&line);
        if line.first() == Some(&b'"') {
            let mut initial = line[1..].to_vec();
            initial.push(b'\n');
            let _ = read_to_end_of_quote(&mut reader, &initial, MAX_UITEXT_LENGTH);
        } else if eq_ignore_case(line, b"END") {
            count += 1;
        }
    }
    count.saturating_add(500)
}

/// `GameTextManager::parseMapStringFile` (`:1161-1260`). A block with no
/// `END` before the file ends clears `complete` and keeps what was parsed.
fn parse_map_string_blocks(data: &[u8]) -> (Vec<StringInfo>, usize, bool) {
    let mut reader = TextReader { data, pos: 0 };
    let mut strings: Vec<StringInfo> = Vec::new();
    let mut max_label_len = 0usize;
    let mut complete = true;
    'blocks: while let Some(line) = reader.read_line(MAX_UITEXT_LENGTH) {
        let line = trim_space(&line);
        if line.starts_with(b"//") || line.is_empty() {
            continue;
        }
        // Retail warns only when a label repeats.
        max_label_len = max_label_len.max(line.len());
        strings.push(StringInfo {
            label: line.to_vec(),
            ..StringInfo::default()
        });
        let index = strings.len() - 1;
        let mut read_string = false;
        loop {
            let Some(line) = reader.read_line(MAX_UITEXT_LENGTH - 1) else {
                complete = false;
                break 'blocks;
            };
            let line = trim_space(&line);
            if line.first() == Some(&b'"') {
                let mut initial = line[1..].to_vec();
                initial.push(b'\n');
                let (text, speech) = read_to_end_of_quote(&mut reader, &initial, MAX_UITEXT_LENGTH);
                if !read_string {
                    // Only the first string of a label is kept.
                    let mut text = translate_copy(&text);
                    strip_spaces(&mut text);
                    strings[index].text = text;
                    let end = speech
                        .iter()
                        .position(|&ch| ch == 0)
                        .unwrap_or(speech.len());
                    strings[index].speech = speech[..end].to_vec();
                    read_string = true;
                }
            } else if eq_ignore_case(line, b"END") {
                break;
            }
        }
    }
    (strings, max_label_len, complete)
}

impl GameText {
    /// `GameTextManager::initMapStringFile` with a map string file that
    /// exists: replace the map table, keeping the shared `m_maxLabelLen`
    /// (`reference/ea-GameText.cpp:1132-1155`). Retail keeps the table in
    /// `TheGameText`, where [`Self::fetch`] consults it.
    pub fn init_map_string_file(&mut self, file: &[u8]) {
        self.set_map_strings(MapStringTable::parse(file));
    }

    /// Put a table parsed by [`MapStringTable::parse`] where
    /// `initMapStringFile` would.
    pub fn set_map_strings(&mut self, table: MapStringTable) {
        self.max_label_len = self.max_label_len.max(table.max_label_len);
        self.map_strings = table;
    }

    /// `GameTextManager::init` of a release build (`m_useStringFile`
    /// TRUE): the text string file when it exists, else the compiled one.
    pub fn load(str_file: Option<&[u8]>, csf: Option<&[u8]>) -> Self {
        match str_file {
            Some(file) => Self::load_str(file),
            None => Self::load_csf(csf),
        }
    }

    /// `GameTextManager::init` with a text string file that exists:
    /// `getStringCount` sizes the array (its `END` lines and 500 more),
    /// `parseStringFile` fills it, and a file it cannot finish (a block
    /// without `END`) loads nothing (`deinit`). `parseStringFile` is
    /// `parseMapStringFile` but for the table it fills and the language
    /// filter, which it does not run.
    pub fn load_str(file: &[u8]) -> Self {
        let mut text = GameText::default();
        let data = text_mode(file);
        let capacity = count_map_strings(&data);
        let (mut strings, max_label_len, complete) = parse_map_string_blocks(&data);
        if !complete {
            return text;
        }
        if strings.len() < capacity {
            strings.resize(capacity, StringInfo::default());
        }
        text.max_label_len = max_label_len;
        for (index, info) in strings.iter().enumerate() {
            text.lookup
                .entry(info.label.to_ascii_lowercase())
                .or_insert(index);
        }
        text.strings = strings;
        text
    }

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
    /// case, else `MISSING: '<label>'`. The map string table is searched
    /// after the CSF table (`reference/ea-GameText.cpp:1285-1290`). Of
    /// labels that differ only in case the original finds whichever its
    /// sort and binary search land on; here the first.
    pub fn fetch(&self, label: &[u8]) -> (Vec<u16>, bool) {
        if self.strings.is_empty() {
            return (FAILED.encode_utf16().collect(), false);
        }
        if let Some(&index) = self.lookup.get(&label.to_ascii_lowercase()) {
            return (self.strings[index].text.clone(), true);
        }
        if let Some(text) = self.map_strings.fetch(label) {
            return (text.to_vec(), true);
        }
        if let Some((_, text)) = PORT_STRINGS
            .iter()
            .find(|(l, _)| l.as_bytes().eq_ignore_ascii_case(label))
        {
            return (text.encode_utf16().collect(), true);
        }
        let mut missing: Vec<u16> = "MISSING: '".encode_utf16().collect();
        missing.extend(label.iter().map(|&c| u16::from(c)));
        missing.push(u16::from(b'\''));
        (missing, false)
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
