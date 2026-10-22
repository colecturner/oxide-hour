// Based on EA and TheSuperHackers INI.cpp, XferCRC.cpp and GameEngine.cpp;
// see reference/ini.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! INI line reading and the INI CRC that multiplayer uses to compare game data.
//!
//! Every line `INI::readLine` returns is added to the CRC, whichever block
//! parser asked for it, so the CRC depends only on which files load, in what
//! order, and their bytes. Block parsing itself is not ported yet.
use crate::vfs::FileSystem;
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
        let mut words = data.chunks_exact(4);
        for word in &mut words {
            self.add(u32::from_be_bytes(word.try_into().unwrap()));
        }
        let rest = words.remainder();
        if !rest.is_empty() {
            self.add(rest.iter().rev().fold(0, |v, &b| (v << 8) | u32::from(b)));
        }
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
