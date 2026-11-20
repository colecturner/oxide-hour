// Based on EA and TheSuperHackers INI.cpp, XferCRC.cpp and GameEngine.cpp;
// see reference/ini.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! INI line reading, the INI CRC that multiplayer uses to compare game data,
//! and the shared machinery of the original block parsers.
//!
//! Every line `INI::readLine` returns is added to the CRC, whichever block
//! parser asked for it, so the CRC depends only on which files load, in what
//! order, and their bytes. Block parsers themselves live with the data they
//! fill (the `oxide-hour-data` crate); this module provides their tokens,
//! field tables, scanners and errors.
use crate::vfs::FileSystem;
use std::fmt;
use std::io;

/// `INI_MAX_CHARS_PER_LINE`. Longer lines continue as the next line.
pub const MAX_CHARS_PER_LINE: usize = 1028;

/// `INI::readLine` over one file's bytes.
pub struct LineReader<'a> {
    data: &'a [u8],
    position: usize,
    end_of_file: bool,
    line_number: u32,
    buffer: Vec<u8>,
}

impl<'a> LineReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            position: 0,
            end_of_file: false,
            line_number: 0,
            buffer: Vec::with_capacity(MAX_CHARS_PER_LINE),
        }
    }

    /// The next line as the C string the original sees: it ends at '\n', at
    /// the end of data, or after `MAX_CHARS_PER_LINE` bytes. Bytes 1-31
    /// (including '\r' and tabs) become spaces, and the string stops at the
    /// first ';' or NUL. After the end of data, lines are empty.
    pub fn read_line(&mut self) -> &[u8] {
        self.buffer.clear();
        if !self.end_of_file {
            while self.buffer.len() < MAX_CHARS_PER_LINE {
                let Some(&byte) = self.data.get(self.position) else {
                    self.end_of_file = true;
                    break;
                };
                self.position += 1;
                if byte == b'\n' {
                    break;
                }
                self.buffer.push(match byte {
                    b';' => 0,
                    1..=31 => b' ',
                    other => other,
                });
            }
            self.line_number += 1;
        }
        let end = self.buffer.iter().position(|&b| b == 0);
        &self.buffer[..end.unwrap_or(self.buffer.len())]
    }

    pub fn is_end_of_file(&self) -> bool {
        self.end_of_file
    }

    pub fn line_number(&self) -> u32 {
        self.line_number
    }
}

/// `XferCRC` as used for the INI CRC.
#[derive(Debug, Clone, Default)]
pub struct XferCrc {
    crc: u32,
}

impl XferCrc {
    pub fn new() -> Self {
        Self::default()
    }

    fn add(&mut self, value: u32) {
        self.crc = (self.crc << 1)
            .wrapping_add(value)
            .wrapping_add(self.crc >> 31);
    }

    /// `XferCRC::xferImplementation`. Whole words are read natively on x86
    /// and swapped by `htonl`, so they add big-endian. The 1-3 trailing bytes
    /// are packed little-endian and swapped twice, so they add little-endian.
    pub fn xfer(&mut self, data: &[u8]) {
        let (words, rest) = data.as_chunks::<4>();
        for word in words {
            self.add(u32::from_be_bytes(*word));
        }
        if !rest.is_empty() {
            self.add(rest.iter().rev().fold(0, |v, &b| (v << 8) | u32::from(b)));
        }
    }

    /// [`XferCrc::xfer`] of the four bytes `value.to_be_bytes()`: one
    /// whole word, without building the bytes.
    pub fn xfer_be_word(&mut self, value: u32) {
        self.add(value);
    }

    /// `Xfer::xferByte`: one byte, which takes the 1-3 trailing-byte path of
    /// `xferImplementation` rather than a zero-padded word.
    pub fn xfer_u8(&mut self, value: u8) {
        self.xfer(&[value]);
    }

    /// `Xfer::xferUnsignedShort`: two bytes, added as the little-endian
    /// packed value.
    pub fn xfer_u16(&mut self, value: u16) {
        self.xfer(&value.to_le_bytes());
    }

    /// `Xfer::xferUnsignedInt`: one four-byte word.
    pub fn xfer_u32(&mut self, value: u32) {
        self.xfer(&value.to_le_bytes());
    }

    /// `Xfer::xferInt`: one four-byte word.
    pub fn xfer_i32(&mut self, value: i32) {
        self.xfer(&value.to_le_bytes());
    }

    /// `Xfer::xferInt64`: `sizeof(Int64)` is eight bytes
    /// (`reference/ea-BaseType.h:134`), one transfer.
    pub fn xfer_i64(&mut self, value: i64) {
        self.xfer(&value.to_le_bytes());
    }

    /// `Xfer::xferBool`: `Bool` is one byte.
    pub fn xfer_bool(&mut self, value: bool) {
        self.xfer(&[u8::from(value)]);
    }

    /// `Xfer::xferReal`: `sizeof(Real)` is four bytes
    /// (`reference/ea-BaseType.h:124`); the float's bit pattern is stored.
    pub fn xfer_f32(&mut self, value: f32) {
        self.xfer(&value.to_bits().to_le_bytes());
    }

    /// `Xfer::xferAsciiString`: the string bytes as one transfer, with no
    /// length header. `XferCRC` inherits that base method; only
    /// `XferDeepCRC` writes an `UnsignedShort` length first
    /// (`reference/ea-XferCRC.cpp:312-332`).
    pub fn xfer_ascii_string(&mut self, value: &[u8]) {
        self.xfer(value);
    }

    /// `XferCRC::getCRC`, which returns the running value byte-swapped.
    pub fn crc(&self) -> u32 {
        self.crc.swap_bytes()
    }
}

/// Add one file to `crc` the way `INI::load` reads it: every line until the
/// end of the data. Empty lines add nothing.
pub fn crc_file(crc: &mut XferCrc, data: &[u8]) {
    let mut reader = LineReader::new(data);
    loop {
        crc.xfer(reader.read_line());
        if reader.is_end_of_file() {
            break;
        }
    }
}

/// `m_seps`: the default token separators.
pub const SEPS: &[u8] = b" \n\r\t=";
/// `m_sepsPercent`.
pub const SEPS_PERCENT: &[u8] = b" \n\r\t=%";
/// `m_sepsColon`.
pub const SEPS_COLON: &[u8] = b" \n\r\t=:";
/// `m_sepsQuote`.
pub const SEPS_QUOTE: &[u8] = b"\"\n=";

/// The original's thrown INI error codes, plus blocks this port lacks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IniErrorKind {
    /// `INI_INVALID_DATA`: a missing token or a value that does not scan.
    InvalidData,
    /// `INI_UNKNOWN_TOKEN`: an unknown block type or field name.
    UnknownToken,
    /// `INI_MISSING_END_TOKEN`: the file ended inside a block.
    MissingEndToken,
    /// A block type the original knows that is not ported yet.
    NotPorted,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IniError {
    pub kind: IniErrorKind,
    pub line: u32,
    /// The offending token or a short explanation.
    pub detail: String,
}

impl fmt::Display for IniError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:?} at line {}: {}", self.kind, self.line, self.detail)
    }
}

impl std::error::Error for IniError {}

pub type IniResult<T> = Result<T, IniError>;

/// `INILoadType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoadType {
    /// `INI_LOAD_OVERWRITE`: engine startup.
    Overwrite,
    /// `INI_LOAD_CREATE_OVERRIDES`: per-map `map.ini` changes.
    CreateOverrides,
    /// `INI_LOAD_MULTIFILE`.
    MultiFile,
}

/// One open INI file: `readLine` plus the original's `strtok` state.
pub struct Ini<'a> {
    reader: LineReader<'a>,
    crc: Option<&'a mut XferCrc>,
    load_type: LoadType,
    line: Vec<u8>,
    cursor: usize,
}

/// A field-table row: `FieldParse` without offsets, as a function that
/// parses the rest of the line into the block being built.
pub type FieldParser<T> = fn(&mut Ini<'_>, &mut T) -> IniResult<()>;

impl<'a> Ini<'a> {
    pub fn new(data: &'a [u8], load_type: LoadType, crc: Option<&'a mut XferCrc>) -> Self {
        Self {
            reader: LineReader::new(data),
            crc,
            load_type,
            line: Vec::new(),
            cursor: 0,
        }
    }

    pub fn load_type(&self) -> LoadType {
        self.load_type
    }

    pub fn line_number(&self) -> u32 {
        self.reader.line_number()
    }

    pub fn is_end_of_file(&self) -> bool {
        self.reader.is_end_of_file()
    }

    pub fn error(&self, kind: IniErrorKind, detail: impl Into<String>) -> IniError {
        IniError {
            kind,
            line: self.line_number(),
            detail: detail.into(),
        }
    }

    /// `INI_UNKNOWN_TOKEN` for a field no table names.
    pub fn unknown_field(&self, field: &[u8]) -> IniError {
        let detail = format!("unknown field {}", String::from_utf8_lossy(field));
        self.error(IniErrorKind::UnknownToken, detail)
    }

    /// `INI::readLine`, feeding the CRC when one is attached, then the
    /// equivalent of `strtok(m_buffer, ...)` restarting at the line's start.
    pub fn read_line(&mut self) {
        let line = self.reader.read_line();
        if let Some(crc) = self.crc.as_deref_mut() {
            crc.xfer(line);
        }
        self.line.clear();
        self.line.extend_from_slice(line);
        self.cursor = 0;
    }

    /// `strtok`: skip separators, take bytes up to the next separator, and
    /// consume that one separator. Later calls may use different separators.
    fn strtok(&mut self, seps: &[u8]) -> Option<std::ops::Range<usize>> {
        let rest = &self.line[self.cursor..];
        let Some(skip) = rest.iter().position(|b| !seps.contains(b)) else {
            self.cursor = self.line.len();
            return None;
        };
        let start = self.cursor + skip;
        let length = self.line[start..]
            .iter()
            .position(|b| seps.contains(b))
            .unwrap_or(self.line.len() - start);
        let end = start + length;
        self.cursor = (end + 1).min(self.line.len());
        Some(start..end)
    }

    /// `strtok(NULL, seps)` / `INI::getNextTokenOrNull`.
    pub fn token_or_none(&mut self, seps: &[u8]) -> Option<&[u8]> {
        let range = self.strtok(seps)?;
        Some(&self.line[range])
    }

    /// `INI::getNextToken`: a missing token is `INI_INVALID_DATA`.
    pub fn token(&mut self, seps: &[u8]) -> IniResult<&[u8]> {
        match self.strtok(seps) {
            Some(range) => Ok(&self.line[range]),
            None => Err(self.error(IniErrorKind::InvalidData, "missing token")),
        }
    }

    /// `getNextToken()` with the default separators, as an owned string.
    pub fn owned_token(&mut self) -> IniResult<Vec<u8>> {
        self.token(SEPS).map(<[u8]>::to_vec)
    }

    /// `INI::initFromINI`: read lines into `target` until `End` (any case).
    /// Blank lines are skipped; field names match case-sensitively; an
    /// unknown field is `INI_UNKNOWN_TOKEN`; end of file is
    /// `INI_MISSING_END_TOKEN`.
    pub fn init_from_ini<T>(
        &mut self,
        target: &mut T,
        fields: &[(&[u8], FieldParser<T>)],
    ) -> IniResult<()> {
        loop {
            self.read_line();
            if let Some(field) = self.token_or_none(SEPS) {
                if field.eq_ignore_ascii_case(b"End") {
                    return Ok(());
                }
                let Some(&(_, parse)) = fields.iter().find(|(name, _)| *name == field) else {
                    let field = field.to_vec();
                    return Err(self.unknown_field(&field));
                };
                parse(self, target)?;
            }
            if self.is_end_of_file() {
                return Err(self.error(IniErrorKind::MissingEndToken, "file ended inside a block"));
            }
        }
    }

    /// `INI::initFromINI` with a table holding only the catch-all entry (no
    /// field name), which `findFieldParse` hands every field, passing the
    /// field name as its user data.
    pub fn init_from_ini_any<T>(
        &mut self,
        target: &mut T,
        parse: fn(&mut Ini<'_>, &mut T, &[u8]) -> IniResult<()>,
    ) -> IniResult<()> {
        loop {
            self.read_line();
            if let Some(field) = self.token_or_none(SEPS) {
                if field.eq_ignore_ascii_case(b"End") {
                    return Ok(());
                }
                let field = field.to_vec();
                parse(self, target, &field)?;
            }
            if self.is_end_of_file() {
                return Err(self.error(IniErrorKind::MissingEndToken, "file ended inside a block"));
            }
        }
    }

    /// `INI::load`'s loop: each non-blank line outside a block starts one,
    /// and `parse_block` receives its type token (matched case-sensitively by
    /// the original) with the line's remaining tokens still to read.
    pub fn parse_blocks(
        &mut self,
        mut parse_block: impl FnMut(&[u8], &mut Ini<'a>) -> IniResult<()>,
    ) -> IniResult<()> {
        while !self.is_end_of_file() {
            self.read_line();
            if let Some(block) = self.token_or_none(SEPS) {
                let block = block.to_vec();
                parse_block(&block, self)?;
            }
        }
        Ok(())
    }
}

/// Parse a run of optional sign and digits as `sscanf("%d")` would, wrapping
/// on overflow as MSVC's scanner accumulates into a `long`.
fn scan_integer(token: &[u8]) -> Option<u32> {
    let (negative, digits) = match token.first() {
        Some(b'-') => (true, &token[1..]),
        Some(b'+') => (false, &token[1..]),
        _ => (false, token),
    };
    let count = digits.iter().take_while(|b| b.is_ascii_digit()).count();
    if count == 0 {
        return None;
    }
    let value = digits[..count].iter().fold(0u32, |value, &digit| {
        value.wrapping_mul(10).wrapping_add(u32::from(digit - b'0'))
    });
    Some(if negative {
        value.wrapping_neg()
    } else {
        value
    })
}

/// `INI::scanInt` (`sscanf("%d")`). Trailing characters are ignored.
pub fn scan_int(token: &[u8]) -> Option<i32> {
    scan_integer(token).map(|value| value as i32)
}

/// `INI::scanUnsignedInt` (`sscanf("%u")`), which also accepts a sign.
pub fn scan_unsigned_int(token: &[u8]) -> Option<u32> {
    scan_integer(token)
}

/// `INI::scanReal` (`sscanf("%f")`): the longest prefix of the form
/// `[sign] digits [. digits] [e [sign] digits]` with at least one mantissa
/// digit, rounded to `f32`. Rust rounds correctly; MSVC converts through an
/// 80-bit intermediate, so values within about 2^-40 of a rounding boundary
/// could differ. Trailing characters such as `%` are ignored.
pub fn scan_real(token: &[u8]) -> Option<f32> {
    let digits = |from: usize| {
        token[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(matches!(token.first(), Some(b'+' | b'-')));
    let whole = digits(end);
    end += whole;
    let mut fraction = 0;
    if token.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += 1 + fraction;
    }
    if whole + fraction == 0 {
        return None;
    }
    if matches!(token.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(token.get(end + 1), Some(b'+' | b'-')));
        let exponent = digits(end + 1 + sign);
        if exponent > 0 {
            end += 1 + sign + exponent;
        }
    }
    std::str::from_utf8(&token[..end]).ok()?.parse().ok()
}

/// `INI::scanPercentToReal`: `value / 100.0f` in the source, which the
/// retail compiler emits as a multiply by the `Real` constant `0.01f`. The
/// oracle's `HealthBonus_Veteran = 120%` is `0x3F999999`, the product
/// `120 * 0.01f`, where a true division gives `0x3F99999A`.
pub fn scan_percent_to_real(token: &[u8]) -> Option<f32> {
    scan_real(token).map(|value| value * 0.01)
}

/// `INI::scanBool`: `yes` or `no`, any case.
pub fn scan_bool(token: &[u8]) -> Option<bool> {
    if token.eq_ignore_ascii_case(b"yes") {
        Some(true)
    } else if token.eq_ignore_ascii_case(b"no") {
        Some(false)
    } else {
        None
    }
}

impl Ini<'_> {
    /// The next token passed through `scan`; no token, or a token `scan`
    /// rejects, is `INI_INVALID_DATA`.
    pub fn scan_token<T>(&mut self, scan: fn(&[u8]) -> Option<T>, seps: &[u8]) -> IniResult<T> {
        let token = self.token(seps)?;
        match scan(token) {
            Some(value) => Ok(value),
            None => {
                let detail = format!("cannot scan {}", String::from_utf8_lossy(token));
                Err(self.error(IniErrorKind::InvalidData, detail))
            }
        }
    }

    /// `INI::parseInt`.
    pub fn parse_int(&mut self) -> IniResult<i32> {
        self.scan_token(scan_int, SEPS)
    }

    /// `INI::parseUnsignedInt`.
    pub fn parse_unsigned_int(&mut self) -> IniResult<u32> {
        self.scan_token(scan_unsigned_int, SEPS)
    }

    /// `INI::parseReal`.
    pub fn parse_real(&mut self) -> IniResult<f32> {
        self.scan_token(scan_real, SEPS)
    }

    /// `INI::parsePercentToReal`, which stops tokens at '%'.
    pub fn parse_percent_to_real(&mut self) -> IniResult<f32> {
        self.scan_token(scan_percent_to_real, SEPS_PERCENT)
    }

    /// `INI::parseBool`.
    pub fn parse_bool(&mut self) -> IniResult<bool> {
        self.scan_token(scan_bool, SEPS)
    }

    /// `INI::getNextSubToken`: a `Name:value` pair split at ':' (or the
    /// default separators), where the name must match in any case.
    pub fn sub_token(&mut self, expected: &[u8]) -> IniResult<&[u8]> {
        if !self.token(SEPS_COLON)?.eq_ignore_ascii_case(expected) {
            let detail = format!("expected {}", String::from_utf8_lossy(expected));
            return Err(self.error(IniErrorKind::InvalidData, detail));
        }
        self.token(SEPS_COLON)
    }

    /// `INI::getNextAsciiString` (`parseAsciiString`): one token, or, when
    /// it starts with '"', the text up to the next '"'. A missing token gives
    /// an empty string. The original joins the two halves of a quoted string
    /// with a space only when the second half is longer than one character.
    pub fn ascii_string(&mut self) -> Vec<u8> {
        let Some(first) = self.token_or_none(SEPS) else {
            return Vec::new();
        };
        if first.first() != Some(&b'"') {
            return first.to_vec();
        }
        let mut text = first[1..].to_vec();
        match self.token_or_none(SEPS_QUOTE) {
            Some(rest) => {
                if rest.len() > 1 && rest[1] != b'\t' {
                    text.push(b' ');
                }
                text.extend_from_slice(rest);
            }
            None => {
                if text.last() == Some(&b'"') {
                    text.pop();
                }
            }
        }
        text
    }

    /// `INI::getNextQuotedAsciiString`: one token, or, when it starts with
    /// '"', the token without its quotes if it ends in one. Otherwise the
    /// next token up to '"' must follow: one longer than a character, and
    /// not a tab after its first, is added after a space; else it is
    /// dropped. A lone '"' leaves the original's
    /// buffer uninitialized, and is invalid data here.
    pub fn quoted_ascii_string(&mut self) -> IniResult<Vec<u8>> {
        let Some(first) = self.token_or_none(SEPS) else {
            return Ok(Vec::new());
        };
        if first.first() != Some(&b'"') {
            return Ok(first.to_vec());
        }
        if first.len() == 1 {
            return Err(self.error(IniErrorKind::InvalidData, "a lone quote"));
        }
        let mut text = first[1..].to_vec();
        if text.last() == Some(&b'"') {
            text.pop();
            return Ok(text);
        }
        let rest = self.token(SEPS_QUOTE)?;
        if rest.len() > 1 && rest[1] != b'\t' {
            text.push(b' ');
            text.extend_from_slice(rest);
        }
        Ok(text)
    }

    /// `INI::parseIndexList`: the next token's position in `names`.
    pub fn parse_index_list(&mut self, names: &[&str]) -> IniResult<usize> {
        let token = self.token(SEPS)?;
        match scan_index_list(token, names) {
            Some(index) => Ok(index),
            None => {
                let detail = format!("unknown name {}", String::from_utf8_lossy(token));
                Err(self.error(IniErrorKind::InvalidData, detail))
            }
        }
    }
}

/// `INI::scanIndexList`: the position of `token` in `names`, ignoring case.
pub fn scan_index_list(token: &[u8], names: &[&str]) -> Option<usize> {
    names
        .iter()
        .position(|name| name.as_bytes().eq_ignore_ascii_case(token))
}

/// The INI loads in `GameEngine::init` that pass the CRC, in order.
/// `None` separates the checkpoints reported by [`engine_ini_crc`].
const ENGINE_CRC_LOADS: &[Option<Load>] = &[
    Some(Load::File(b"Default\\GameData.ini")),
    Some(Load::File(b"GameData.ini")),
    Some(Load::File(b"Default\\Water.ini")),
    Some(Load::File(b"Water.ini")),
    Some(Load::File(b"Default\\Weather.ini")),
    Some(Load::File(b"Weather.ini")),
    None,
    Some(Load::File(b"Default\\Science.ini")),
    Some(Load::File(b"Science.ini")),
    Some(Load::File(b"Default\\Multiplayer.ini")),
    Some(Load::File(b"Multiplayer.ini")),
    Some(Load::File(b"Default\\Terrain.ini")),
    Some(Load::File(b"Terrain.ini")),
    Some(Load::File(b"Default\\Roads.ini")),
    Some(Load::File(b"Roads.ini")),
    Some(Load::File(b"Rank.ini")),
    Some(Load::File(b"Default\\PlayerTemplate.ini")),
    Some(Load::File(b"PlayerTemplate.ini")),
    Some(Load::File(b"Default\\FXList.ini")),
    Some(Load::File(b"FXList.ini")),
    Some(Load::File(b"Weapon.ini")),
    Some(Load::File(b"Default\\ObjectCreationList.ini")),
    Some(Load::File(b"ObjectCreationList.ini")),
    Some(Load::File(b"Locomotor.ini")),
    Some(Load::File(b"Default\\SpecialPower.ini")),
    Some(Load::File(b"SpecialPower.ini")),
    Some(Load::File(b"DamageFX.ini")),
    Some(Load::File(b"Armor.ini")),
    Some(Load::File(b"Default\\Object.ini")),
    Some(Load::Directory(b"Object")),
    None,
    Some(Load::File(b"Default\\Upgrade.ini")),
    Some(Load::File(b"Upgrade.ini")),
    Some(Load::File(b"Default\\AIData.ini")),
    Some(Load::File(b"AIData.ini")),
    Some(Load::File(b"Default\\Crate.ini")),
    Some(Load::File(b"Crate.ini")),
];

/// Paths are relative to `Data\INI\`.
enum Load {
    File(&'static [u8]),
    Directory(&'static [u8]),
}

/// `INI::loadDirectory(dir, TRUE, ...)`: every `*.ini` below `dir`, those
/// directly inside it first, each group in `_stricmp` order.
pub fn ini_directory_files(fs: &FileSystem, dir: &[u8]) -> io::Result<Vec<Vec<u8>>> {
    let mut prefix = dir.to_vec();
    prefix.push(b'\\');
    let names = fs.list_files(&prefix, b"*.ini")?;
    let nested = |name: &Vec<u8>| {
        name[prefix.len()..]
            .iter()
            .any(|&b| b == b'\\' || b == b'/')
    };
    let (top, below): (Vec<_>, Vec<_>) = names.into_iter().partition(|name| !nested(name));
    Ok(top.into_iter().chain(below).collect())
}

/// The INI CRC and the order of files that produced it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineIniCrc {
    /// After GameData, Water and Weather.
    pub after_weather: u32,
    /// After every load up to and including the Object directory.
    pub after_objects: u32,
    /// `GlobalData::m_iniCRC`.
    pub total: u32,
    pub files: Vec<Vec<u8>>,
}

/// Recompute `m_iniCRC` from an installation. A missing file is an error, as
/// in the original, where `INI::load` throws.
pub fn engine_ini_crc(fs: &mut FileSystem) -> io::Result<EngineIniCrc> {
    let mut crc = XferCrc::new();
    let mut checkpoints = Vec::new();
    let mut files = Vec::new();
    for load in ENGINE_CRC_LOADS {
        let names = match load {
            None => {
                checkpoints.push(crc.crc());
                continue;
            }
            Some(Load::File(name)) => vec![[b"Data\\INI\\".as_slice(), name].concat()],
            Some(Load::Directory(name)) => {
                ini_directory_files(fs, &[b"Data\\INI\\".as_slice(), name].concat())?
            }
        };
        for name in names {
            let mut data = Vec::new();
            if fs.copy(&name, &mut data)?.is_none() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("cannot open {}", String::from_utf8_lossy(&name)),
                ));
            }
            crc_file(&mut crc, &data);
            files.push(name);
        }
    }
    Ok(EngineIniCrc {
        after_weather: checkpoints[0],
        after_objects: checkpoints[1],
        total: crc.crc(),
        files,
    })
}
