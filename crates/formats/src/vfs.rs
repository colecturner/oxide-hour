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
    fn walk(dir: &Path, prefix: &[u8], out: &mut Vec<(Vec<u8>, PathBuf)>) -> io::Result<()> {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let mut relative = prefix.to_vec();
            relative.extend_from_slice(name_bytes(&name));
            if entry.file_type()?.is_dir() {
                if !name_bytes(&name).contains(&b'.') {
                    relative.push(b'\\');
                    walk(&entry.path(), &relative, out)?;
                }
            } else if relative.to_ascii_lowercase().ends_with(b".big") && entry.path().is_file() {
                out.push((relative, entry.path()));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(dir, b"", &mut found)?;
    found.sort_by(|a, b| compare_no_case(&a.0, &b.0).then_with(|| a.0.cmp(&b.0)));
    found.dedup_by(|a, b| compare_no_case(&a.0, &b.0).is_eq());
    Ok(found.into_iter().map(|(_, path)| path).collect())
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
    Archive { archive: usize, entry: usize },
}

struct Mounted {
    path: PathBuf,
    index: ArchiveIndex,
    archive: Archive<File>,
}

/// The original read path (`FileSystem::openFile`): loose files under the game
/// directory override every archive; then the merged archive tree is used.
/// Nothing here writes to an installation.
pub struct FileSystem {
    game_dir: PathBuf,
    /// Opt-in user data root. `<root>\Maps` is `getUserMapDir()`; retail
    /// does not let it shadow the game directory or its archives.
    user_data_root: Option<PathBuf>,
    mounted: Vec<Mounted>,
    tree: ArchiveTree,
    skipped: Vec<(PathBuf, io::Error)>,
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
        let mut system = Self {
            game_dir: game_dir.to_path_buf(),
            user_data_root: None,
            mounted: Vec::new(),
            tree: ArchiveTree::default(),
            skipped: Vec::new(),
        };
        let duplicate = |path: &PathBuf| {
            path.strip_prefix(game_dir).is_ok_and(|relative| {
                let relative = relative.as_os_str().as_encoded_bytes();
                relative.len() == 18
                    && relative.iter().zip(b"data/ini/inizh.big").all(|(&a, &b)| {
                        a.to_ascii_lowercase() == b || (is_separator(a) && b == b'/')
                    })
            })
        };
        for path in find_archives(game_dir)?
            .into_iter()
            .filter(|p| !duplicate(p))
        {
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
        let index = ArchiveIndex::new(archive.entries());
        self.tree.add(self.mounted.len(), &index, overwrite);
        self.mounted.push(Mounted {
            path,
            index,
            archive,
        });
        Ok(())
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
        if let Some(path) = find_loose(&self.game_dir, name)? {
            return Ok(Some(Source::Loose(path)));
        }
        // The merged tree names an archive; that archive's own tree then picks
        // the entry, and may not find one.
        Ok(self.tree.lookup(name).and_then(|archive| {
            let entry = self.mounted[archive].index.lookup(name)?;
            Some(Source::Archive { archive, entry })
        }))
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
        self.mounted.get(archive)?.archive.entries().get(entry)
    }

    /// `FileSystem::getFileListInDirectory(directory, pattern, list, TRUE)`:
    /// loose files, then every archive, merged in `_stricmp` order. Pass
    /// `directory` with its trailing `\\`, as the original callers do.
    pub fn list_files(&self, directory: &[u8], pattern: &[u8]) -> io::Result<Vec<Vec<u8>>> {
        let mut list = FilenameList::default();
        list_loose(&self.game_dir, directory, pattern, &mut list)?;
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
                self.mounted[archive].archive.copy_stored(entry, output)?
            }
        }))
    }
}
