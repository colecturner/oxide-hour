// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! How much of an installation's `Data\INI\Object` directory parses: a
//! porting diagnostic, not part of the original engine.
use crate::module::{data_parser, find_module, ModuleType};
use crate::GameData;
use iron_dunes_formats::ini::{engine_ini_crc, IniError, IniErrorKind, LoadType};
use iron_dunes_formats::vfs::FileSystem;
use std::collections::BTreeMap;
use std::io;

const INI_DIR: &[u8] = b"Data\\INI\\";
const OBJECT_DIR: &[u8] = b"Data\\INI\\Object\\";

/// What [`object_coverage`] found.
#[derive(Default)]
pub struct ObjectCoverage {
    /// `Object` and `ObjectReskin` blocks in the directory.
    pub blocks: usize,
    /// Blocks that parse completely.
    pub parsed: usize,
    /// For blocks stopped by something not yet ported: the error's detail
    /// (which names the first unported module) and how many blocks it
    /// stopped.
    pub not_ported: BTreeMap<String, usize>,
    /// Every other failure: the file, the error with its line in the file,
    /// and the block's first line.
    pub errors: Vec<(Vec<u8>, IniError, String)>,
    /// Every use of a module whose data does not parse yet, by module name
    /// and data class.
    pub unported_uses: BTreeMap<(&'static str, &'static str), usize>,
    /// The game data once every block has been read, for loading the files
    /// after the directory.
    pub data: GameData,
}

/// Loads the files the engine reads after `Weather.ini` and before the
/// Object directory, in engine order, then reads each top-level block of
/// each file in that directory on its own (the original stops at a file's
/// first error), from a block's first line to the next block's.
pub fn object_coverage(fs: &mut FileSystem) -> io::Result<Result<ObjectCoverage, String>> {
    let files = engine_ini_crc(fs)?.files;
    let is_object = |name: &[u8]| {
        name.len() > OBJECT_DIR.len() && name[..OBJECT_DIR.len()].eq_ignore_ascii_case(OBJECT_DIR)
    };
    let weather = [INI_DIR, b"Weather.ini"].concat();
    let start = files
        .iter()
        .position(|name| *name == weather)
        .map_or(0, |i| i + 1);
    let objects = files
        .iter()
        .position(|name| is_object(name))
        .unwrap_or(files.len());
    let mut data = GameData::default();
    for name in &files[start..objects] {
        let mut bytes = Vec::new();
        fs.copy(name, &mut bytes)?;
        if let Err(error) = data.load_ini(&bytes, LoadType::Overwrite, None) {
            let name = String::from_utf8_lossy(name);
            return Ok(Err(format!("{name}: {error:?}")));
        }
    }
    let mut coverage = ObjectCoverage {
        data,
        ..ObjectCoverage::default()
    };
    for name in files[objects..].iter().take_while(|name| is_object(name)) {
        let mut bytes = Vec::new();
        fs.copy(name, &mut bytes)?;
        count_unported_uses(&bytes, &mut coverage.unported_uses);
        for (first_line, block) in blocks(&bytes) {
            coverage.blocks += 1;
            match coverage.data.load_ini(block, LoadType::Overwrite, None) {
                Ok(()) => coverage.parsed += 1,
                Err(error) if error.kind == IniErrorKind::NotPorted => {
                    *coverage.not_ported.entry(error.detail).or_default() += 1;
                }
                Err(mut error) => {
                    error.line += first_line - 1;
                    let header = block.split(|&b| b == b'\n').next().unwrap_or_default();
                    let header = String::from_utf8_lossy(header).trim_end().to_string();
                    coverage.errors.push((name.clone(), error, header));
                }
            }
        }
    }
    Ok(Ok(coverage))
}

/// Each top-level block with its first line number: a block starts at a
/// line beginning with `Object` or `ObjectReskin` in the first column.
fn blocks(bytes: &[u8]) -> Vec<(u32, &[u8])> {
    let mut starts = Vec::new();
    let mut at = 0;
    for (line, text) in (1..).zip(bytes.split_inclusive(|&b| b == b'\n')) {
        let word = text
            .split(|b| b.is_ascii_whitespace() || *b == b';')
            .next()
            .unwrap_or_default();
        if word == b"Object" || word == b"ObjectReskin" {
            starts.push((line, at));
        }
        at += text.len();
    }
    let ends = starts
        .iter()
        .skip(1)
        .map(|&(_, at)| at)
        .chain([bytes.len()]);
    starts
        .iter()
        .zip(ends)
        .map(|(&(line, start), end)| (line, &bytes[start..end]))
        .collect()
}

/// Counts `Behavior`, `Body`, `Draw` and `ClientUpdate` lines naming a
/// module whose data class does not parse yet.
fn count_unported_uses(bytes: &[u8], uses: &mut BTreeMap<(&'static str, &'static str), usize>) {
    for text in bytes.split(|&b| b == b'\n') {
        let code = text.split(|&b| b == b';').next().unwrap_or_default();
        let mut words = code
            .split(|b| b.is_ascii_whitespace() || *b == b'=')
            .filter(|word| !word.is_empty());
        let module_type = match words.next() {
            Some(b"Behavior" | b"Body") => ModuleType::Behavior,
            Some(b"Draw") => ModuleType::Draw,
            Some(b"ClientUpdate") => ModuleType::ClientUpdate,
            _ => continue,
        };
        let Some(module) = words.next().and_then(|name| find_module(name, module_type)) else {
            continue;
        };
        if data_parser(module.data).is_none() {
            *uses.entry((module.name, module.data)).or_default() += 1;
        }
    }
}
