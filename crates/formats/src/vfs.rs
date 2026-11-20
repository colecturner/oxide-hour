// Based on EA ArchiveFileSystem.cpp, ArchiveFile.cpp, Win32BIGFileSystem.cpp
// and Win32LocalFileSystem.cpp; see reference/archives.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Read-only virtual file resolution: loose files first, then BIG archives.
//!
//! Lookup follows EA's original path walk, including its "dot rule": a token is
//! treated as a directory while it has no '.' or while any '.' remains later in
//! the path. Some archived names are therefore unreachable, exactly as in the
//! original. See docs/COMPATIBILITY.md.
use crate::big::{Archive, Entry};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

mod builtin;
mod pack;
pub use builtin::BUILTIN;
pub use pack::{
    executable_image_end, find_pack_start, find_truncated_pack, pack_has_stock_view, pack_tail,
    PackStats, TruncatedPack, PACK_MAGIC, PACK_TAIL_MAGIC, PACK_VERSION,
};

fn is_separator(byte: u8) -> bool {
    byte == b'\\' || byte == b'/'
}

/// `AsciiString::toLower`: ASCII only, and the C string ends at the first NUL.
fn lower(path: &[u8]) -> Vec<u8> {
    let end = path.iter().position(|&b| b == 0).unwrap_or(path.len());
    path[..end].to_ascii_lowercase()
}

/// `PORTABLE_SAVE`, `PORTABLE_MAPS` and `PORTABLE_USER_MAPS` from
/// `SaveGame/GameState.cpp:866-868`.
pub const PORTABLE_SAVE: &[u8] = b"Save\\";
pub const PORTABLE_MAPS: &[u8] = b"Maps\\";
pub const PORTABLE_USER_MAPS: &[u8] = b"UserData\\Maps\\";

/// `MapCache::getUserMapDir()`'s logical name. The physical directory is
/// [`FileSystem::set_user_data_root`] + `Maps`; keeping the Windows name
/// makes cache keys independent of where the user data is mounted.
pub const USER_MAP_DIR: &[u8] = b"UserData\\Maps";

fn starts_with_no_case(text: &[u8], prefix: &[u8]) -> bool {
    text.len() >= prefix.len() && text[..prefix.len()].eq_ignore_ascii_case(prefix)
}

/// `GameState::getMapLeafAndDirName`: the last two `\`-separated components,
/// or the whole name when there are fewer than two separators.
fn map_leaf_and_dir_name(input: &[u8]) -> Vec<u8> {
    let Some(last) = input.iter().rposition(|&b| b == b'\\') else {
        return input.to_vec();
    };
    match input[..last].iter().rposition(|&b| b == b'\\') {
        Some(previous) => input[previous + 1..].to_vec(),
        None => input.to_vec(),
    }
}

/// `GameState::portableMapPathToRealMapPath`. Returns `None` for a `Save\`
/// portable path: the save directory is not ported. Unknown prefixes come
/// back lowercased, as the original's crash fallback does.
pub fn portable_map_path_to_real_map_path(input: &[u8], user_map_dir: &[u8]) -> Option<Vec<u8>> {
    let end = input.iter().position(|&b| b == 0).unwrap_or(input.len());
    let input = &input[..end];
    let mut real = if starts_with_no_case(input, PORTABLE_SAVE) {
        return None;
    } else if starts_with_no_case(input, PORTABLE_MAPS) {
        let mut path = b"Maps\\".to_vec();
        path.extend_from_slice(&map_leaf_and_dir_name(input));
        path
    } else if starts_with_no_case(input, PORTABLE_USER_MAPS) {
        let mut path = user_map_dir.to_vec();
        path.push(b'\\');
        path.extend_from_slice(&map_leaf_and_dir_name(input));
        path
    } else {
        input.to_vec()
    };
    real.make_ascii_lowercase();
    Some(real)
}

/// The portable map path `ParseAsciiStringToGameInfo` builds from a replay's
/// `M=` value (`GameInfo.cpp:1067-1083`): the first two characters are the
/// contents mask, then every `\`/`/`-separated token but the last is
/// followed by `\`, and the last token names both the directory and the
/// `.map` file (plus the extension).
pub fn replay_value_to_portable_map_path(value: &[u8]) -> Option<Vec<u8>> {
    let end = value.iter().position(|&b| b == 0).unwrap_or(value.len());
    let value = &value[..end];
    if value.len() < 3 {
        return None;
    }
    let mut tokens = value[2..]
        .split(|&b| is_separator(b))
        .filter(|token| !token.is_empty());
    let first = tokens.next()?;
    let mut map = Vec::new();
    let mut last = first;
    for token in tokens {
        map.extend_from_slice(last);
        map.push(b'\\');
        last = token;
    }
    map.extend_from_slice(last);
    map.push(b'\\');
    map.extend_from_slice(last);
    map.extend_from_slice(b".map");
    Some(map)
}

/// `AsciiString::nextToken(&token, "\\/")`. An already empty input returns
/// false and leaves `token` unchanged; input holding only separators is
/// consumed and clears `token`. Both behaviors are observable in lookups.
fn next_token<'a>(rest: &mut &'a [u8], token: &mut &'a [u8]) -> bool {
    if rest.is_empty() {
        return false;
    }
    let start = rest
        .iter()
        .position(|&b| !is_separator(b))
        .unwrap_or(rest.len());
    let end = rest[start..]
        .iter()
        .position(|&b| is_separator(b))
        .map_or(rest.len(), |len| start + len);
    if end == start {
        *rest = &[];
        *token = &[];
        return false;
    }
    *token = &rest[start..end];
    *rest = &rest[end..];
    true
}

/// `while (!token.find('.') || path.find('.'))` from the original lookups.
fn continues_as_directory(token: &[u8], rest: &[u8]) -> bool {
    !token.contains(&b'.') || rest.contains(&b'.')
}

#[derive(Debug)]
struct Directory<T> {
    directories: BTreeMap<Vec<u8>, Directory<T>>,
    files: BTreeMap<Vec<u8>, T>,
}

impl<T> Default for Directory<T> {
    fn default() -> Self {
        Self {
            directories: BTreeMap::new(),
            files: BTreeMap::new(),
        }
    }
}

impl<T> Directory<T> {
    /// `ArchiveFileSystem::getArchiveFilenameForFile` and
    /// `ArchiveFile::getArchivedFileInfo`, which share one walk.
    fn lookup(&self, path: &[u8]) -> Option<&T> {
        let path = lower(path);
        let mut rest = path.as_slice();
        let mut token: &[u8] = &[];
        next_token(&mut rest, &mut token);
        let mut directory = self;
        // Terminates: each step descends one level of a finite tree.
        while continues_as_directory(token, rest) {
            directory = directory.directories.get(token)?;
            next_token(&mut rest, &mut token);
        }
        directory.files.get(token)
    }
}

/// One archive's own directory tree (`ArchiveFile::addFile`), mapping names to
/// entry indexes. Duplicate names keep the last directory record.
#[derive(Debug, Default)]
pub struct ArchiveIndex {
    root: Directory<usize>,
}

impl ArchiveIndex {
    pub fn new(entries: &[Entry]) -> Self {
        let mut root = Directory::default();
        for (index, entry) in entries.iter().enumerate() {
            // Win32BIGFileSystem::openArchiveFile splits at the last separator.
            // With no separator the original scans one byte before its buffer;
            // this treats the whole name as the filename.
            let split = entry
                .name
                .iter()
                .rposition(|&b| is_separator(b))
                .map_or(0, |i| i + 1);
            let (directory_path, filename) = entry.name.split_at(split);
            let directory_path = lower(directory_path);
            let mut rest = directory_path.as_slice();
            let mut token: &[u8] = &[];
            next_token(&mut rest, &mut token);
            let mut directory = &mut root;
            while !token.is_empty() {
                directory = directory.directories.entry(token.to_vec()).or_default();
                next_token(&mut rest, &mut token);
            }
            directory.files.insert(lower(filename), index);
        }
        Self { root }
    }

    /// The entry index the original would open for `path`, if any.
    pub fn lookup(&self, path: &[u8]) -> Option<usize> {
        self.root.lookup(path).copied()
    }

    /// `ArchiveFile::getFileListInDirectory("", "", "*", list, TRUE)`: lowercase
    /// `\`-joined names. Empty filenames do not match "*" and are omitted.
    fn listing(&self) -> BTreeSet<Vec<u8>> {
        fn walk(directory: &Directory<usize>, prefix: &[u8], out: &mut BTreeSet<Vec<u8>>) {
            let join = |name: &[u8]| {
                let mut path = prefix.to_vec();
                if !path.is_empty() && !path.ends_with(b"\\") {
                    path.push(b'\\');
                }
                path.extend_from_slice(name);
                path
            };
            for (name, child) in &directory.directories {
                walk(child, &join(name), out);
            }
            for name in directory.files.keys().filter(|name| !name.is_empty()) {
                out.insert(join(name));
            }
        }
        let mut out = BTreeSet::new();
        walk(&self.root, b"", &mut out);
        out
    }

    /// `ArchiveFile::getFileListInDirectory("", directory, pattern, list, TRUE)`.
    /// Names keep `directory` as given, followed by lowercase archive names.
    fn list_directory(&self, directory: &[u8], pattern: &[u8], out: &mut FilenameList) {
        fn walk(dir: &Directory<usize>, prefix: &[u8], pattern: &[u8], out: &mut FilenameList) {
            let join = |name: &[u8]| {
                let mut path = prefix.to_vec();
                if !path.is_empty() && !path.ends_with(b"\\") {
                    path.push(b'\\');
                }
                path.extend_from_slice(name);
                path
            };
            for (name, child) in &dir.directories {
                walk(child, &join(name), pattern, out);
            }
            for name in dir.files.keys() {
                if search_string_matches(name, pattern) {
                    out.insert(join(name));
                }
            }
        }
        let lowered = lower(directory);
        let mut rest = lowered.as_slice();
        let mut token: &[u8] = &[];
        next_token(&mut rest, &mut token);
        let mut dir = &self.root;
        while !token.is_empty() {
            let Some(child) = dir.directories.get(token) else {
                return;
            };
            dir = child;
            next_token(&mut rest, &mut token);
        }
        walk(dir, directory, pattern, out);
    }
}

/// `SearchStringMatches` from ArchiveFile.cpp: case-sensitive `*` and `?`
/// wildcards, where an empty name matches only an empty pattern.
fn search_string_matches(name: &[u8], pattern: &[u8]) -> bool {
    let at = |text: &[u8], i: usize| text.get(i).copied().unwrap_or(0);
    if name.is_empty() {
        return pattern.is_empty();
    }
    if pattern.is_empty() {
        return false;
    }
    let (mut i, mut j) = (0, 0);
    while at(name, i) == at(pattern, j) || at(pattern, j) == b'?' || at(pattern, j) == b'*' {
        if at(name, i) == at(pattern, j) || at(pattern, j) == b'?' {
            i += 1;
            j += 1;
        } else {
            j += 1;
            if at(pattern, j) == 0 {
                return true;
            }
            while at(name, i) != 0 {
                if search_string_matches(&name[i..], &pattern[j..]) {
                    return true;
                }
                i += 1;
            }
        }
        if at(name, i) == 0 {
            return at(pattern, j) == 0;
        }
        if at(pattern, j) == 0 {
            return false;
        }
    }
    false
}

/// The original `FilenameList`: a set ordered and deduplicated by `_stricmp`,
/// keeping the spelling inserted first.
#[derive(Default)]
struct FilenameList(BTreeMap<Vec<u8>, Vec<u8>>);

impl FilenameList {
    fn insert(&mut self, name: Vec<u8>) {
        self.0.entry(name.to_ascii_lowercase()).or_insert(name);
    }
}

/// The merged archive tree (`ArchiveFileSystem::loadIntoDirectoryTree`),
/// mapping each reachable name to the position of the archive that owns it.
#[derive(Debug, Default)]
pub struct ArchiveTree {
    root: Directory<usize>,
}

impl ArchiveTree {
    /// Without `overwrite`, archives added earlier keep their files; stock
    /// archives load this way. Mod archives load with `overwrite`.
    pub fn add(&mut self, archive: usize, index: &ArchiveIndex, overwrite: bool) {
        for path in index.listing() {
            let mut rest = path.as_slice();
            let mut token: &[u8] = &[];
            let mut more = next_token(&mut rest, &mut token);
            let mut directory = &mut self.root;
            while more && continues_as_directory(token, rest) {
                directory = directory.directories.entry(token.to_vec()).or_default();
                more = next_token(&mut rest, &mut token);
            }
            if overwrite || !directory.files.contains_key(token) {
                directory.files.insert(token.to_vec(), archive);
            }
        }
    }

    pub fn lookup(&self, path: &[u8]) -> Option<usize> {
        self.root.lookup(path).copied()
    }
}

/// `_stricmp` ordering of the original `FilenameList` set.
fn compare_no_case(a: &[u8], b: &[u8]) -> std::cmp::Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

fn name_bytes(name: &std::ffi::OsStr) -> &[u8] {
    name.as_encoded_bytes()
}

/// `loadBigFilesFromDirectory(dir, "*.big")`: every `*.big` file below `dir`,
/// in case-insensitive order of its `\`-joined relative name. Like Windows'
/// `*.` subdirectory search, only directories without a '.' are entered.
/// Symbolic links to directories are not followed. Names differing only in
/// case (possible off Windows) keep the bytewise-smallest, as one set entry.
pub fn find_archives(dir: &Path) -> io::Result<Vec<PathBuf>> {
    Ok(find_archives_named(dir, &[b".big"])?
        .into_iter()
        .map(|(_, path)| path)
        .collect())
}

/// [`find_archives`] with each archive's `\`-joined relative name, accepting
/// every extension in `extensions` (lowercase, with the dot).
fn find_archives_named(dir: &Path, extensions: &[&[u8]]) -> io::Result<Vec<(Vec<u8>, PathBuf)>> {
    fn walk(
        dir: &Path,
        prefix: &[u8],
        extensions: &[&[u8]],
        out: &mut Vec<(Vec<u8>, PathBuf)>,
    ) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let mut relative = prefix.to_vec();
            relative.extend_from_slice(name_bytes(&name));
            if entry.file_type()?.is_dir() {
                if !name_bytes(&name).contains(&b'.') {
                    relative.push(b'\\');
                    walk(&entry.path(), &relative, extensions, out)?;
                }
            } else if extensions
                .iter()
                .any(|ext| relative.to_ascii_lowercase().ends_with(ext))
                && entry.path().is_file()
            {
                out.push((relative, entry.path()));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(dir, b"", extensions, &mut found)?;
    found.sort_by(|a, b| compare_no_case(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));
    found.dedup_by(|a, b| compare_no_case(&a.0, &b.0).is_eq());
    Ok(found)
}

/// A file name as a lowercase `\`-separated key.
fn name_key(name: &[u8]) -> Vec<u8> {
    let mut key = lower(name);
    for byte in &mut key {
        if *byte == b'/' {
            *byte = b'\\';
        }
    }
    key
}

/// A mod laid out as its launcher installs it: its files sit in the Zero
/// Hour directory, so its archives join that directory's `*.big` search and
/// its loose files override the game directory's.
///
/// Retail 1.04 has no mod mount of its own that these mods use: data mods
/// such as ShockWave copy their archives into the game directory under names
/// that sort before the stock ones (`!` prefixes) and rely on
/// `loadBigFilesFromDirectory`'s `_stricmp` order without overwrite, where
/// the earliest archive keeps a name. [`FileSystem::open_with_mods`]
/// reproduces that merge without writing anything.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ModDir {
    pub root: PathBuf,
    /// The launcher's `source > target` renames, as `\`-relative names. With
    /// none, every `*.big` and `*.gib` below `root` is mounted (a `.gib`
    /// under its `.big` name). With some, `*.big` files are mounted as they
    /// are and each source is seen only under its target name; sources not
    /// below `root` name game-directory files the launcher renames away.
    pub renames: Vec<(Vec<u8>, Vec<u8>)>,
}

impl ModDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            root: root.into(),
            renames: Vec::new(),
        }
    }

    /// Add the launch renames of a GenLauncher-style file map: lines
    /// `source > target`. Restore lines (`source < target`) and anything
    /// else are ignored.
    pub fn add_file_map(&mut self, text: &[u8]) {
        for line in text.split(|&b| b == b'\n') {
            let Some(at) = line.iter().position(|&b| b == b'>') else {
                continue;
            };
            let source = line[..at].trim_ascii();
            let target = line[at + 1..].trim_ascii();
            if !source.is_empty() && !target.is_empty() && !target.contains(&b'>') {
                self.renames.push((source.to_vec(), target.to_vec()));
            }
        }
    }
}

/// Which content set the engine runs: stock Zero Hour or a data mod laid
/// over it. A profile resolves to the [`ModDir`]s [`FileSystem::open_with_mods`]
/// mounts; mod content stays the mod's own files, read in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameProfile {
    Stock,
    /// Any mod directory: every `*.big` and `*.gib` below it.
    Mod(PathBuf),
    /// ShockWave 1.2 (SWR Productions). Its launcher renames the archives
    /// listed in `Shockwave_Lnchr.dat` to `.big` and, for Classic Cameos,
    /// those in `Shw_ClassicCameos.dat`; both maps are read from the mod.
    ShockWave {
        root: PathBuf,
        classic_cameos: bool,
    },
    /// A content pack ([`FileSystem::write_pack`]) standing in for the whole
    /// installation, or an executable with one appended.
    Pack(PathBuf),
    /// The stock game inside a content pack that also holds a mod
    /// ([`FileSystem::write_pack_with_stock`]).
    PackStock(PathBuf),
}

impl GameProfile {
    /// Parse a profile name: `stock`, `mod`, `shockwave`,
    /// `shockwave+classic` or `pack:<file>`. Mod profiles need `mod_dir`.
    pub fn from_name(name: &str, mod_dir: Option<PathBuf>) -> Result<Self, String> {
        if let Some(file) = name.strip_prefix("packstock:") {
            return Ok(Self::PackStock(PathBuf::from(file)));
        }
        if let Some(file) = name.strip_prefix("pack:") {
            return Ok(Self::Pack(PathBuf::from(file)));
        }
        let need = |dir: Option<PathBuf>| {
            dir.ok_or_else(|| format!("profile {name} needs a mod directory"))
        };
        match name.to_ascii_lowercase().as_str() {
            "" | "stock" | "zh" => Ok(Self::Stock),
            "mod" => Ok(Self::Mod(need(mod_dir)?)),
            "shockwave" | "shw" => Ok(Self::ShockWave {
                root: need(mod_dir)?,
                classic_cameos: false,
            }),
            "shockwave+classic" | "shw+classic" => Ok(Self::ShockWave {
                root: need(mod_dir)?,
                classic_cameos: true,
            }),
            other => Err(format!("unknown game profile {other}")),
        }
    }

    /// The profile for a mod directory alone: ShockWave when its launcher
    /// file map is present, otherwise a plain mod.
    pub fn detect(mod_dir: PathBuf) -> Self {
        match find_loose(&mod_dir, SHOCKWAVE_FILE_MAP) {
            Ok(Some(_)) => Self::ShockWave {
                root: mod_dir,
                classic_cameos: false,
            },
            _ => Self::Mod(mod_dir),
        }
    }

    pub fn name(&self) -> &'static str {
        match self {
            Self::Stock => "stock",
            Self::Mod(_) => "mod",
            Self::ShockWave {
                classic_cameos: false,
                ..
            } => "shockwave",
            Self::ShockWave { .. } => "shockwave+classic",
            Self::Pack(_) => "pack",
            Self::PackStock(_) => "stock",
        }
    }

    pub fn mods(&self) -> io::Result<Vec<ModDir>> {
        Ok(match self {
            Self::Stock | Self::Pack(_) | Self::PackStock(_) => Vec::new(),
            Self::Mod(root) => vec![ModDir::new(root)],
            Self::ShockWave {
                root,
                classic_cameos,
            } => {
                let mut dir = ModDir::new(root);
                let mut maps = vec![SHOCKWAVE_FILE_MAP];
                if *classic_cameos {
                    maps.push(b"Shw_ClassicCameos.dat");
                }
                for map in maps {
                    let path = find_loose(root, map)?.ok_or_else(|| {
                        io::Error::new(
                            io::ErrorKind::NotFound,
                            format!("{} has no {}", root.display(), String::from_utf8_lossy(map)),
                        )
                    })?;
                    dir.add_file_map(&std::fs::read(path)?);
                }
                vec![dir]
            }
        })
    }

    /// Open the profile's file system over the stock installation.
    /// A pack profile ignores the directories.
    pub fn open(&self, game_dir: &Path, base_game_dir: Option<&Path>) -> io::Result<FileSystem> {
        if let Self::Pack(file) = self {
            return FileSystem::open_pack(file);
        }
        if let Self::PackStock(file) = self {
            return FileSystem::open_pack_view(file, true);
        }
        FileSystem::open_with_mods(game_dir, &self.mods()?, base_game_dir)
    }
}

const SHOCKWAVE_FILE_MAP: &[u8] = b"Shockwave_Lnchr.dat";

/// Renames applied by mod launchers to the virtual game directory.
#[derive(Debug, Default)]
struct Renames {
    /// Keys of renamed-away sources: no loose lookup or listing sees them.
    hidden: BTreeSet<Vec<u8>>,
    /// Target key to the physical file now answering to it.
    aliases: BTreeMap<Vec<u8>, PathBuf>,
}

/// Case-insensitive loose-file lookup below `root`, standing in for the
/// Windows filesystem the original relied on. Unlike the original, absolute
/// paths, drive letters and `..` are refused so lookups never leave `root`.
/// If several names differ only in case, an exact match wins, then the
/// bytewise-smallest name.
pub fn find_loose(root: &Path, name: &[u8]) -> io::Result<Option<PathBuf>> {
    resolve_loose(root, name, false)
}

fn resolve_loose(root: &Path, name: &[u8], directory: bool) -> io::Result<Option<PathBuf>> {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let name = &name[..end];
    if name.is_empty() || name.contains(&b':') || is_separator(name[0]) {
        return Ok(None);
    }
    let components: Vec<&[u8]> = name
        .split(|&b| is_separator(b))
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    if components.is_empty() || components.contains(&b"..".as_slice()) {
        return Ok(None);
    }
    let mut path = root.to_path_buf();
    for (position, wanted) in components.iter().enumerate() {
        let mut best: Option<std::ffi::OsString> = None;
        let entries = match std::fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        for entry in entries {
            let candidate = entry?.file_name();
            let bytes = name_bytes(&candidate);
            if !bytes.eq_ignore_ascii_case(wanted) {
                continue;
            }
            let better = match &best {
                None => true,
                Some(current) => {
                    bytes == *wanted
                        || (name_bytes(current) != *wanted && bytes < name_bytes(current))
                }
            };
            if better {
                best = Some(candidate);
            }
        }
        let Some(found) = best else {
            return Ok(None);
        };
        path.push(found);
        let last = position + 1 == components.len();
        if !last && !path.is_dir() {
            return Ok(None);
        }
        if last && path.is_dir() != directory {
            return Ok(None);
        }
    }
    Ok(Some(path))
}

/// `Win32LocalFileSystem::getFileListInDirectory("", directory, pattern, list,
/// TRUE)`: loose files below `root`, matched case-insensitively as Windows
/// does, entering only subdirectories without a '.'.
fn list_loose(
    root: &Path,
    directory: &[u8],
    pattern: &[u8],
    out: &mut FilenameList,
) -> io::Result<()> {
    fn walk(dir: &Path, prefix: &[u8], pattern: &[u8], out: &mut FilenameList) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let mut path = prefix.to_vec();
            path.extend_from_slice(name_bytes(&name));
            if entry.file_type()?.is_dir() {
                if !name_bytes(&name).contains(&b'.') {
                    path.push(b'\\');
                    walk(&entry.path(), &path, pattern, out)?;
                }
            } else if search_string_matches(&lower(name_bytes(&name)), pattern)
                && entry.path().is_file()
            {
                out.insert(path);
            }
        }
        Ok(())
    }
    let resolved = if directory.iter().all(|&b| is_separator(b)) {
        Some(root.to_path_buf())
    } else {
        resolve_loose(root, directory, true)?
    };
    match resolved {
        Some(dir) => walk(&dir, directory, &lower(pattern), out),
        None => Ok(()),
    }
}

/// Where a resolved name comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    Loose(PathBuf),
    Archive {
        archive: usize,
        entry: usize,
    },
    /// A loose file stored in a content pack, by its index in the pack.
    PackedLoose(usize),
    /// Not in retail: one of the port's own files carried in the program
    /// ([`BUILTIN`]), by its index there.
    Builtin(usize),
}

/// Where a mounted archive's payloads live.
enum Backing {
    Big(Archive<File>),
    /// An archive copied into a content pack: its directory records as
    /// read, and each payload's absolute offset in the pack file, or
    /// `None` for a record no lookup can reach (not stored), and the
    /// archive's path as the pack recorded it.
    Pack {
        original: Vec<u8>,
        entries: Vec<Entry>,
        offsets: Vec<Option<u64>>,
    },
}

struct Mounted {
    path: PathBuf,
    index: ArchiveIndex,
    /// Whether it was loaded with `overwrite` (`-mod`, `-modDir`).
    overwrite: bool,
    backing: Backing,
}

impl Mounted {
    fn entries(&self) -> &[Entry] {
        match &self.backing {
            Backing::Big(archive) => archive.entries(),
            Backing::Pack { entries, .. } => entries,
        }
    }
}

/// The original read path (`FileSystem::openFile`): loose files under the game
/// directory override every archive; then the merged archive tree is used.
/// Nothing here writes to an installation.
pub struct FileSystem {
    game_dir: PathBuf,
    /// The base Generals directory whose archives follow the game's.
    base_dir: Option<PathBuf>,
    /// Mod roots searched for loose files before `game_dir`, in mod order.
    mod_dirs: Vec<PathBuf>,
    renames: Renames,
    /// Opt-in user data root. `<root>\Maps` is `getUserMapDir()`; retail
    /// does not let it shadow the game directory or its archives.
    user_data_root: Option<PathBuf>,
    mounted: Vec<Mounted>,
    tree: ArchiveTree,
    skipped: Vec<(PathBuf, io::Error)>,
    /// Set when the file system is a content pack: its loose files stand in
    /// for the game and mod directories.
    pack: Option<pack::PackFile>,
}

impl FileSystem {
    /// `Win32BIGFileSystem::init`: archives below the Zero Hour directory, then
    /// archives below the base Generals directory (the registry `InstallPath`).
    /// Earlier archives win. Unreadable archives are skipped and reported, as
    /// the original skipped archives it failed to open.
    ///
    /// Before this, `GameEngine::init` deletes `Data\INI\INIZH.big` from the
    /// Zero Hour directory: a stale duplicate some SKUs shipped. It is skipped
    /// here instead, since nothing may write to an installation.
    pub fn open(game_dir: &Path, base_game_dir: Option<&Path>) -> io::Result<Self> {
        Self::open_with_mods(game_dir, &[], base_game_dir)
    }

    /// [`FileSystem::open`] as if each mod in `mods` were installed into
    /// `game_dir`: its archives join the game directory's single `_stricmp`
    /// ordered `*.big` list (an earlier name keeps a file), and its loose
    /// files shadow the game directory's. An archive name present in both
    /// keeps the mod's file, as installing would overwrite it; earlier mods
    /// win. With no mods this is exactly [`FileSystem::open`].
    pub fn open_with_mods(
        game_dir: &Path,
        mods: &[ModDir],
        base_game_dir: Option<&Path>,
    ) -> io::Result<Self> {
        let mut system = Self {
            game_dir: game_dir.to_path_buf(),
            base_dir: base_game_dir.map(Path::to_path_buf),
            mod_dirs: mods.iter().map(|m| m.root.clone()).collect(),
            renames: Renames::default(),
            user_data_root: None,
            mounted: Vec::new(),
            tree: ArchiveTree::default(),
            skipped: Vec::new(),
            pack: None,
        };
        // (virtual relative name, file, rank): mods rank by position, the
        // game directory after them.
        let mut candidates: Vec<(Vec<u8>, PathBuf, usize)> = Vec::new();
        let mut game_renames: BTreeMap<Vec<u8>, Vec<u8>> = BTreeMap::new();
        for (rank, mod_dir) in mods.iter().enumerate() {
            if mod_dir.renames.is_empty() {
                for (mut name, path) in find_archives_named(&mod_dir.root, &[b".big", b".gib"])? {
                    name.truncate(name.len() - 4);
                    name.extend_from_slice(b".big");
                    candidates.push((name, path, rank));
                }
                continue;
            }
            let mut sources = BTreeSet::new();
            for (source, target) in &mod_dir.renames {
                match find_loose(&mod_dir.root, source)? {
                    Some(path) => {
                        sources.insert(path.clone());
                        let key = name_key(target);
                        if key.ends_with(b".big") {
                            candidates.push((target.clone(), path, rank));
                        } else {
                            system.renames.aliases.insert(key, path);
                        }
                    }
                    None => {
                        game_renames.insert(name_key(source), target.clone());
                    }
                }
                system.renames.hidden.insert(name_key(source));
            }
            for (name, path) in find_archives_named(&mod_dir.root, &[b".big"])? {
                if !sources.contains(&path) {
                    candidates.push((name, path, rank));
                }
            }
        }
        for (name, path) in find_archives_named(game_dir, &[b".big"])? {
            match game_renames.get(&name_key(&name)) {
                None => candidates.push((name, path, mods.len())),
                Some(target) if name_key(target).ends_with(b".big") => {
                    candidates.push((target.clone(), path, mods.len()))
                }
                Some(_) => {}
            }
        }
        for (source, target) in &game_renames {
            let key = name_key(target);
            if key.ends_with(b".big") {
                continue;
            }
            if let Some(path) = find_loose(game_dir, source)? {
                system.renames.aliases.entry(key).or_insert(path);
            }
        }
        candidates.sort_by(|a, b| {
            compare_no_case(&a.0, &b.0)
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.0.cmp(&b.0))
        });
        candidates.dedup_by(|a, b| compare_no_case(&a.0, &b.0).is_eq());
        // `GameEngine::init` deletes `Data\INI\INIZH.big` from the game
        // directory; it is skipped here instead.
        let duplicate = |name: &[u8]| name_key(name) == b"data\\ini\\inizh.big";
        for (_, path, _) in candidates.into_iter().filter(|c| !duplicate(&c.0)) {
            if let Err(error) = system.mount(path.clone(), false) {
                system.skipped.push((path, error));
            }
        }
        if let Some(base) = base_game_dir {
            system.load_directory(base, false)?;
        }
        Ok(system)
    }

    /// `ArchiveFileSystem::loadMods` for `-modDir`: later archives override.
    pub fn load_mod_directory(&mut self, dir: &Path) -> io::Result<()> {
        self.load_directory(dir, true)
    }

    /// `ArchiveFileSystem::loadMods` for `-mod <file.big>`.
    pub fn load_mod_archive(&mut self, path: &Path) -> io::Result<()> {
        self.mount(path.to_path_buf(), true)
    }

    fn load_directory(&mut self, dir: &Path, overwrite: bool) -> io::Result<()> {
        for path in find_archives(dir)? {
            if let Err(error) = self.mount(path.clone(), overwrite) {
                self.skipped.push((path, error));
            }
        }
        Ok(())
    }

    fn mount(&mut self, path: PathBuf, overwrite: bool) -> io::Result<()> {
        let archive = Archive::open(File::open(&path)?)?;
        self.mount_backing(path, overwrite, Backing::Big(archive));
        Ok(())
    }

    fn mount_backing(&mut self, path: PathBuf, overwrite: bool, backing: Backing) {
        let entries = match &backing {
            Backing::Big(archive) => archive.entries(),
            Backing::Pack { entries, .. } => entries,
        };
        let index = ArchiveIndex::new(entries);
        self.tree.add(self.mounted.len(), &index, overwrite);
        self.mounted.push(Mounted {
            path,
            index,
            overwrite,
            backing,
        });
    }

    /// Archive paths in load order; `Source::Archive::archive` indexes this.
    pub fn archives(&self) -> impl Iterator<Item = &Path> {
        self.mounted.iter().map(|m| m.path.as_path())
    }

    pub fn skipped(&self) -> &[(PathBuf, io::Error)] {
        &self.skipped
    }

    /// Make `<UserData>\Maps` resolvable. Opt-in: without this call the
    /// virtual file system is unchanged. Nothing is created or written.
    pub fn set_user_data_root(&mut self, root: impl Into<PathBuf>) {
        self.user_data_root = Some(root.into());
    }

    pub fn clear_user_data_root(&mut self) {
        self.user_data_root = None;
    }

    /// The physical `getUserMapDir()`, `<root>\Maps`.
    pub fn user_map_dir(&self) -> Option<PathBuf> {
        self.user_data_root.as_ref().map(|root| root.join("Maps"))
    }

    /// Resolve a real (already portable-mapped) path. A `UserData\Maps\...`
    /// name is looked up only under the user data root, like an absolute
    /// Windows path; everything else keeps the game directory then archive
    /// order.
    pub fn resolve(&self, name: &[u8]) -> io::Result<Option<Source>> {
        // Not in retail: the port's own files have names no game file uses,
        // so finding them first shadows nothing.
        if let Some(i) = builtin::find(name) {
            return Ok(Some(Source::Builtin(i)));
        }
        if let Some(root) = &self.user_data_root {
            let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
            let name = &name[..end];
            if starts_with_no_case(name, USER_MAP_DIR)
                && name
                    .get(USER_MAP_DIR.len())
                    .is_some_and(|&b| is_separator(b))
            {
                let rest = &name[USER_MAP_DIR.len() + 1..];
                return Ok(find_loose(&root.join("Maps"), rest)?.map(Source::Loose));
            }
        }
        if let Some(pack) = &self.pack {
            if let Some(loose) = pack.find_loose(name) {
                return Ok(Some(Source::PackedLoose(loose)));
            }
        } else if let Some(path) = self.find_loose_file(name)? {
            return Ok(Some(Source::Loose(path)));
        }
        // The merged tree names an archive; that archive's own tree then picks
        // the entry, and may not find one.
        Ok(self.tree.lookup(name).and_then(|archive| {
            let entry = self.mounted[archive].index.lookup(name)?;
            Some(Source::Archive { archive, entry })
        }))
    }

    /// A loose file: launcher renames, then mod roots, then the game
    /// directory. Without mods this is `find_loose(game_dir, name)`.
    fn find_loose_file(&self, name: &[u8]) -> io::Result<Option<PathBuf>> {
        if self.pack.is_some() {
            return Ok(None);
        }
        if self.mod_dirs.is_empty() {
            return find_loose(&self.game_dir, name);
        }
        let key = name_key(name);
        if let Some(path) = self.renames.aliases.get(&key) {
            return Ok(Some(path.clone()));
        }
        if self.renames.hidden.contains(&key) {
            return Ok(None);
        }
        for root in self.mod_dirs.iter().chain(std::iter::once(&self.game_dir)) {
            if let Some(path) = find_loose(root, name)? {
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// The mod roots mounted by [`FileSystem::open_with_mods`].
    pub fn mod_dirs(&self) -> &[PathBuf] {
        &self.mod_dirs
    }

    /// `portableMapPathToRealMapPath` then [`FileSystem::resolve`].
    pub fn resolve_portable_map(&self, portable: &[u8]) -> io::Result<Option<Source>> {
        let Some(real) = portable_map_path_to_real_map_path(portable, USER_MAP_DIR) else {
            return Ok(None);
        };
        self.resolve(&real)
    }

    /// Resolve a replay's `M=` value through `ParseAsciiStringToGameInfo` and
    /// `portableMapPathToRealMapPath`.
    pub fn resolve_replay_map(&self, value: &[u8]) -> io::Result<Option<Source>> {
        let Some(portable) = replay_value_to_portable_map_path(value) else {
            return Ok(None);
        };
        self.resolve_portable_map(&portable)
    }

    /// Copy a replay map's stored bytes.
    pub fn copy_replay_map(
        &mut self,
        value: &[u8],
        output: &mut impl Write,
    ) -> io::Result<Option<u64>> {
        let Some(portable) = replay_value_to_portable_map_path(value) else {
            return Ok(None);
        };
        let real = portable_map_path_to_real_map_path(&portable, USER_MAP_DIR).unwrap_or_default();
        self.copy(&real, output)
    }

    pub fn archive_entry(&self, archive: usize, entry: usize) -> Option<&Entry> {
        self.mounted.get(archive)?.entries().get(entry)
    }

    /// Every directory record of a mounted archive, in its own order.
    pub fn archive_entries(&self, archive: usize) -> &[Entry] {
        self.mounted.get(archive).map_or(&[], |m| m.entries())
    }

    /// Copy one mounted archive record's stored bytes.
    pub fn copy_archive_entry(
        &mut self,
        archive: usize,
        entry: usize,
        output: &mut impl Write,
    ) -> io::Result<u64> {
        let mounted = self.mounted.get_mut(archive).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidInput, "archive index out of range")
        })?;
        match &mut mounted.backing {
            Backing::Big(archive) => archive.copy_stored(entry, output),
            Backing::Pack {
                entries, offsets, ..
            } => {
                let size = entries
                    .get(entry)
                    .ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidInput, "entry index out of range")
                    })?
                    .size;
                let offset = offsets[entry].ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::NotFound,
                        "the content pack did not store this unreachable archive record",
                    )
                })?;
                let pack = self.pack.as_mut().expect("pack archives come from a pack");
                pack.copy_range(offset, u64::from(size), output)
            }
        }
    }

    /// `FileSystem::getFileListInDirectory(directory, pattern, list, TRUE)`:
    /// loose files, then every archive, merged in `_stricmp` order. Pass
    /// `directory` with its trailing `\\`, as the original callers do.
    pub fn list_files(&self, directory: &[u8], pattern: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let mut list = FilenameList::default();
        if let Some(pack) = &self.pack {
            pack.list_loose(directory, pattern, &mut list);
        } else {
            for root in &self.mod_dirs {
                list_loose(root, directory, pattern, &mut list)?;
            }
            list_loose(&self.game_dir, directory, pattern, &mut list)?;
            // A launcher renames the file itself, so the new name lists.
            pack::list_names(
                self.renames.aliases.keys().map(Vec::as_slice),
                directory,
                pattern,
                &mut list,
            );
        }
        if !self.renames.hidden.is_empty() {
            list.0
                .retain(|key, _| !self.renames.hidden.contains(&name_key(key)));
        }
        for mounted in &self.mounted {
            mounted.index.list_directory(directory, pattern, &mut list);
        }
        Ok(list.0.into_values().collect())
    }

    /// Copy the resolved file's stored bytes; returns `None` if not found.
    pub fn copy(&mut self, name: &[u8], output: &mut impl Write) -> io::Result<Option<u64>> {
        Ok(Some(match self.resolve(name)? {
            None => return Ok(None),
            Some(Source::Loose(path)) => io::copy(&mut File::open(path)?, output)?,
            Some(Source::Archive { archive, entry }) => {
                self.copy_archive_entry(archive, entry, output)?
            }
            Some(Source::PackedLoose(loose)) => {
                let pack = self
                    .pack
                    .as_mut()
                    .expect("a packed source comes from a pack");
                pack.copy_loose(loose, output)?
            }
            Some(Source::Builtin(i)) => {
                let bytes = BUILTIN[i].1;
                output.write_all(bytes)?;
                bytes.len() as u64
            }
        }))
    }
}
