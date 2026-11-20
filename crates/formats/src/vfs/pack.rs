// Oxide Hour content pack: one file holding a resolved game profile.
// Original Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The content pack (`IDPK`): every archive a profile mounts, in mount
//! order, and every loose file its lookups can reach, in one file. Mounting
//! a pack rebuilds the same merged archive tree from the same directory
//! records, so every name resolves to the same bytes it did from the
//! installation. Not an original engine format.
//!
//! Layout, all integers little-endian, offsets relative to the pack start:
//!
//! ```text
//! header (32 bytes)
//!   0  "IDPK"
//!   4  u32 version (1)
//!   8  u64 index offset
//!   16 u64 index size
//!   24 u64 stock view offset, 0 when the pack has none
//! payloads: stored file bytes, uncompressed, anywhere before the first index
//! index
//!   u32 archive count, then per archive in mount order:
//!     u16 length + bytes  the archive's original path (informational)
//!     u8                  1 if mounted with overwrite (-mod), else 0
//!     u32                 record count, then per directory record:
//!       u16 length + bytes  the record's name bytes, as in the BIG
//!       u32                 stored size
//!       u64                 payload offset, or u64::MAX when no lookup can
//!                           reach the record (shadowed); not stored
//!   u32 loose file count, then per file:
//!     u16 length + bytes  relative name, `\`-joined, original spelling
//!     u64                 size
//!     u64                 payload offset
//! ```
//!
//! The stock view, written when the pack's profile is a mod, is a u64 size
//! and a second index of the same form listing the stock game's archives and
//! loose files; its payload offsets point into the same payload area, which
//! holds each shared record once.
//!
//! A pack may follow other bytes, an executable for one. It then ends with a
//! 16-byte tail: the u64 absolute offset of the pack start and `IDPKTAIL`.
//! Without a tail the pack starts at offset 0.
use super::{
    compare_no_case, lower, name_bytes, search_string_matches, Backing, FileSystem, FilenameList,
    Renames, Source,
};
use crate::big::Entry;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub const PACK_MAGIC: &[u8; 4] = b"IDPK";
pub const PACK_TAIL_MAGIC: &[u8; 8] = b"IDPKTAIL";
pub const PACK_VERSION: u32 = 1;
const HEADER_SIZE: u64 = 32;
const TAIL_SIZE: u64 = 16;
const UNSTORED: u64 = u64::MAX;
/// The most zero padding looked past between a program's image and its
/// pack ([`find_truncated_pack`]).
const MAX_IMAGE_PADDING: usize = 4096;
const MAX_INDEX_BYTES: u64 = 256 * 1024 * 1024;
/// Loose files a pack never takes: archives (mounted as archives already)
/// and programs.
const SKIPPED_LOOSE_EXTENSIONS: [&[u8]; 5] = [b".big", b".gib", b".exe", b".dll", b".idpk"];

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// What [`FileSystem::write_pack`] stored.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PackStats {
    pub archives: usize,
    pub records: usize,
    /// Records stored with their payload.
    pub stored: usize,
    pub loose: usize,
    pub bytes: u64,
}

/// Payloads already written, so a second view of the pack reuses them:
/// archive records by (archive path, record), loose files by path.
#[derive(Default)]
struct SharedPayloads {
    records: BTreeMap<(PathBuf, usize), u64>,
    loose: BTreeMap<PathBuf, (u64, u64)>,
}

struct PackLoose {
    name: Vec<u8>,
    offset: u64,
    size: u64,
}

/// An open pack: its file and its loose files.
pub(super) struct PackFile {
    file: File,
    /// Absolute offset of the pack in `file`.
    start: u64,
    loose: Vec<PackLoose>,
    by_key: BTreeMap<Vec<u8>, usize>,
}

/// The key a loose lookup compares: lowercase components joined by `\`,
/// with empty and `.` components dropped. `None` for names `find_loose`
/// refuses: empty, absolute, with a drive letter or with `..`.
fn loose_key(name: &[u8]) -> Option<Vec<u8>> {
    let end = name.iter().position(|&b| b == 0).unwrap_or(name.len());
    let name = &name[..end];
    if name.is_empty() || name.contains(&b':') || super::is_separator(name[0]) {
        return None;
    }
    let components: Vec<&[u8]> = name
        .split(|&b| super::is_separator(b))
        .filter(|part| !part.is_empty() && *part != b".")
        .collect();
    if components.is_empty() || components.contains(&b"..".as_slice()) {
        return None;
    }
    Some(lower(&components.join(&b'\\')))
}

impl PackFile {
    pub(super) fn find_loose(&self, name: &[u8]) -> Option<usize> {
        self.by_key.get(&loose_key(name)?).copied()
    }

    pub(super) fn copy_range(
        &mut self,
        absolute: u64,
        size: u64,
        output: &mut impl Write,
    ) -> io::Result<u64> {
        self.file.seek(SeekFrom::Start(absolute))?;
        let copied = io::copy(&mut (&mut self.file).take(size), output)?;
        if copied != size {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "content pack payload was truncated",
            ));
        }
        Ok(copied)
    }

    pub(super) fn copy_loose(&mut self, index: usize, output: &mut impl Write) -> io::Result<u64> {
        let (offset, size) = {
            let loose = &self.loose[index];
            (self.start + loose.offset, loose.size)
        };
        self.copy_range(offset, size, output)
    }

    /// `list_loose` over the packed loose files: `directory` (as given)
    /// joined to each file's spelling below it, entering only
    /// subdirectories without a '.', the filename matched lowercase.
    pub(super) fn list_loose(&self, directory: &[u8], pattern: &[u8], out: &mut FilenameList) {
        list_names(
            self.loose.iter().map(|loose| loose.name.as_slice()),
            directory,
            pattern,
            out,
        );
    }
}

/// `list_loose` over a set of relative spellings, as if each were a file
/// below the game directory: `directory` (as given) joined to the
/// spelling below it, entering only subdirectories without a '.', the
/// filename matched lowercase.
pub(super) fn list_names<'a>(
    names: impl Iterator<Item = &'a [u8]>,
    directory: &[u8],
    pattern: &[u8],
    out: &mut FilenameList,
) {
    let pattern = lower(pattern);
    let depth = if directory.iter().all(|&b| super::is_separator(b)) {
        Some(0)
    } else {
        loose_key(directory).map(|key| key.split(|&b| b == b'\\').count())
    };
    let Some(depth) = depth else {
        return;
    };
    let dir_key = loose_key(directory).unwrap_or_default();
    for name in names {
        let parts: Vec<&[u8]> = name.split(|&b| b == b'\\').collect();
        if parts.len() <= depth {
            continue;
        }
        if depth > 0 && lower(&parts[..depth].join(&b'\\')) != dir_key {
            continue;
        }
        let rest = &parts[depth..];
        let (file, dirs) = rest.split_last().expect("rest is not empty");
        if dirs.iter().any(|d| d.contains(&b'.')) {
            continue;
        }
        if !search_string_matches(&lower(file), &pattern) {
            continue;
        }
        let mut path = directory.to_vec();
        path.extend_from_slice(&rest.join(&b'\\'));
        out.insert(path);
    }
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        let end = self
            .at
            .checked_add(n)
            .filter(|&end| end <= self.bytes.len())
            .ok_or_else(|| invalid("content pack index is truncated"))?;
        let out = &self.bytes[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn u8(&mut self) -> io::Result<u8> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> io::Result<u16> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> io::Result<u32> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> io::Result<u64> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn bytes(&mut self) -> io::Result<Vec<u8>> {
        let n = self.u16()? as usize;
        Ok(self.take(n)?.to_vec())
    }
}

fn put_bytes(index: &mut Vec<u8>, bytes: &[u8]) -> io::Result<()> {
    let n = u16::try_from(bytes.len()).map_err(|_| invalid("name too long for a content pack"))?;
    index.extend_from_slice(&n.to_le_bytes());
    index.extend_from_slice(bytes);
    Ok(())
}

/// Where the pack in `file` starts: the tail's offset, else 0 when the file
/// itself begins with the pack header. `None` when it holds no pack.
pub fn find_pack_start(file: &mut File) -> io::Result<Option<u64>> {
    let len = file.seek(SeekFrom::End(0))?;
    if len >= TAIL_SIZE + HEADER_SIZE {
        let mut tail = [0; TAIL_SIZE as usize];
        file.seek(SeekFrom::Start(len - TAIL_SIZE))?;
        file.read_exact(&mut tail)?;
        if &tail[8..] == PACK_TAIL_MAGIC {
            let start = u64::from_le_bytes(tail[..8].try_into().unwrap());
            if start
                .checked_add(HEADER_SIZE)
                .is_some_and(|end| end <= len - TAIL_SIZE)
            {
                return Ok(Some(start));
            }
            return Err(invalid("content pack tail points outside the file"));
        }
    }
    if len >= HEADER_SIZE {
        let mut magic = [0; 4];
        file.seek(SeekFrom::Start(0))?;
        file.read_exact(&mut magic)?;
        if &magic == PACK_MAGIC {
            return Ok(Some(0));
        }
    }
    Ok(None)
}

/// A program whose appended content pack was cut short: the pack's header
/// follows the program's own image, but the tail that ends a whole one is
/// gone (an interrupted copy, most often to a USB stick unplugged before
/// its writes finished).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TruncatedPack {
    /// Where the pack starts: the end of the program's image.
    pub start: u64,
    /// The file's length now.
    pub len: u64,
    /// The least length a whole program would have, when the pack's header
    /// survived: its main index (and the stock index's size word) plus the
    /// tail. The stock index's own bytes are not counted.
    pub at_least: Option<u64>,
}

/// [`TruncatedPack`] for a program with no valid pack tail whose image is
/// followed by a pack header; `None` for a whole program, a pack file, or a
/// program with nothing appended (a `--no-pack` build).
pub fn find_truncated_pack(file: &mut File) -> io::Result<Option<TruncatedPack>> {
    if find_pack_start(file)?.is_some() {
        return Ok(None);
    }
    let len = file.seek(SeekFrom::End(0))?;
    let Some(image_end) = executable_image_end(file)? else {
        return Ok(None);
    };
    // The linker may pad the image with zeros to its file alignment (a
    // Windows program to 512 bytes) before the pack.
    let mut gap = [0; MAX_IMAGE_PADDING];
    file.seek(SeekFrom::Start(image_end))?;
    let got = read_up_to(file, &mut gap)?;
    let Some(padding) = gap[..got].iter().position(|&b| b != 0) else {
        return Ok(None);
    };
    let start = image_end + padding as u64;
    if start.saturating_add(PACK_MAGIC.len() as u64) > len {
        return Ok(None);
    }
    let mut header = [0; HEADER_SIZE as usize];
    file.seek(SeekFrom::Start(start))?;
    let got = read_up_to(file, &mut header)?;
    if got < PACK_MAGIC.len() || &header[..4] != PACK_MAGIC {
        return Ok(None);
    }
    let at_least = (got == header.len()).then(|| {
        let word = |at: usize| u64::from_le_bytes(header[at..at + 8].try_into().unwrap());
        let index_end = word(8).saturating_add(word(16));
        let stock = word(24);
        let pack_end = if stock == 0 {
            index_end
        } else {
            index_end.max(stock.saturating_add(8))
        };
        start.saturating_add(pack_end).saturating_add(TAIL_SIZE)
    });
    Ok(Some(TruncatedPack {
        start,
        len,
        at_least,
    }))
}

fn read_up_to(file: &mut File, buf: &mut [u8]) -> io::Result<usize> {
    let mut got = 0;
    while got < buf.len() {
        match file.read(&mut buf[got..])? {
            0 => break,
            n => got += n,
        }
    }
    Ok(got)
}

/// Where a Windows (PE) or Linux (ELF) program's own bytes end: the end of
/// its last section's raw data, symbol table or headers. Anything after is
/// appended (an overlay). `None` for other files.
pub fn executable_image_end(file: &mut File) -> io::Result<Option<u64>> {
    let len = file.seek(SeekFrom::End(0))?;
    let mut head = [0; 64];
    file.seek(SeekFrom::Start(0))?;
    if read_up_to(file, &mut head)? < head.len() {
        return Ok(None);
    }
    let end = if &head[..2] == b"MZ" {
        pe_image_end(file, &head, len)?
    } else if &head[..4] == b"\x7fELF" {
        elf_image_end(file, &head, len)?
    } else {
        None
    };
    Ok(end.filter(|&end| end <= len))
}

fn read_at(file: &mut File, at: u64, buf: &mut [u8]) -> io::Result<bool> {
    file.seek(SeekFrom::Start(at))?;
    Ok(read_up_to(file, buf)? == buf.len())
}

fn pe_image_end(file: &mut File, head: &[u8; 64], len: u64) -> io::Result<Option<u64>> {
    let pe = u64::from(u32::from_le_bytes(head[60..64].try_into().unwrap()));
    // The signature and COFF file header.
    let mut coff = [0; 24];
    if pe.saturating_add(24) > len || !read_at(file, pe, &mut coff)? || &coff[..4] != b"PE\0\0" {
        return Ok(None);
    }
    let sections = u64::from(u16::from_le_bytes([coff[6], coff[7]]));
    let symbols_at = u64::from(u32::from_le_bytes(coff[12..16].try_into().unwrap()));
    let symbols = u64::from(u32::from_le_bytes(coff[16..20].try_into().unwrap()));
    let optional = u64::from(u16::from_le_bytes([coff[20], coff[21]]));
    let table = pe.saturating_add(24).saturating_add(optional);
    let mut end = table.saturating_add(sections * 40);
    for k in 0..sections {
        let mut section = [0; 40];
        if !read_at(file, table.saturating_add(k * 40), &mut section)? {
            return Ok(None);
        }
        let raw_size = u64::from(u32::from_le_bytes(section[16..20].try_into().unwrap()));
        let raw_at = u64::from(u32::from_le_bytes(section[20..24].try_into().unwrap()));
        if raw_size != 0 {
            end = end.max(raw_at.saturating_add(raw_size));
        }
    }
    // A COFF symbol table (18-byte records) and the string table after it,
    // whose first word is its own size.
    if symbols_at != 0 {
        let strings_at = symbols_at.saturating_add(symbols.saturating_mul(18));
        let mut size = [0; 4];
        let strings = if read_at(file, strings_at, &mut size)? {
            u64::from(u32::from_le_bytes(size)).max(4)
        } else {
            0
        };
        end = end.max(strings_at.saturating_add(strings));
    }
    Ok(Some(end))
}

fn elf_image_end(file: &mut File, head: &[u8; 64], len: u64) -> io::Result<Option<u64>> {
    // 64-bit little-endian only, as the packages are.
    if head[4] != 2 || head[5] != 1 {
        return Ok(None);
    }
    let word = |at: usize| u64::from_le_bytes(head[at..at + 8].try_into().unwrap());
    let half = |at: usize| u64::from(u16::from_le_bytes([head[at], head[at + 1]]));
    let (ph_at, sh_at) = (word(32), word(40));
    let (ph_size, ph_count) = (half(54), half(56));
    let (sh_size, sh_count) = (half(58), half(60));
    let mut end = ph_at
        .saturating_add(ph_size * ph_count)
        .max(sh_at.saturating_add(sh_size * sh_count));
    if end > len {
        return Ok(None);
    }
    for k in 0..ph_count {
        let mut ph = [0; 56];
        if ph_size < 56 || !read_at(file, ph_at.saturating_add(k * ph_size), &mut ph)? {
            return Ok(None);
        }
        let at = u64::from_le_bytes(ph[8..16].try_into().unwrap());
        let size = u64::from_le_bytes(ph[32..40].try_into().unwrap());
        end = end.max(at.saturating_add(size));
    }
    for k in 0..sh_count {
        let mut sh = [0; 64];
        if sh_size < 64 || !read_at(file, sh_at.saturating_add(k * sh_size), &mut sh)? {
            return Ok(None);
        }
        // SHT_NOBITS (.bss) holds no bytes in the file.
        if u32::from_le_bytes(sh[4..8].try_into().unwrap()) == 8 {
            continue;
        }
        let at = u64::from_le_bytes(sh[24..32].try_into().unwrap());
        let size = u64::from_le_bytes(sh[32..40].try_into().unwrap());
        end = end.max(at.saturating_add(size));
    }
    Ok(Some(end))
}

/// Whether the pack at `path` (a pack file or a program with one appended)
/// also holds the stock game beside its mod profile.
pub fn pack_has_stock_view(path: &Path) -> io::Result<bool> {
    let mut file = File::open(path)?;
    let Some(start) = find_pack_start(&mut file)? else {
        return Ok(false);
    };
    let mut header = [0; HEADER_SIZE as usize];
    file.seek(SeekFrom::Start(start))?;
    file.read_exact(&mut header)?;
    Ok(&header[..4] == PACK_MAGIC && u64::from_le_bytes(header[24..32].try_into().unwrap()) != 0)
}

/// The tail that marks a pack appended at `start` to another file.
pub fn pack_tail(start: u64) -> [u8; TAIL_SIZE as usize] {
    let mut tail = [0; TAIL_SIZE as usize];
    tail[..8].copy_from_slice(&start.to_le_bytes());
    tail[8..].copy_from_slice(PACK_TAIL_MAGIC);
    tail
}

impl FileSystem {
    /// Mount a content pack written by [`FileSystem::write_pack`]: a pack
    /// file, or any file (an executable) with a pack appended and its tail.
    pub fn open_pack(path: &Path) -> io::Result<Self> {
        Self::open_pack_view(path, false)
    }

    /// [`FileSystem::open_pack`], the stock-game view when `stock` is set:
    /// the archives and loose files of the game without the mod the pack's
    /// main view lays over it. An error when the pack has no such view.
    pub fn open_pack_view(path: &Path, stock: bool) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let start = find_pack_start(&mut file)?
            .ok_or_else(|| invalid(format!("{} holds no content pack", path.display())))?;
        let mut header = [0; HEADER_SIZE as usize];
        file.seek(SeekFrom::Start(start))?;
        file.read_exact(&mut header)?;
        if &header[..4] != PACK_MAGIC {
            return Err(invalid("not a content pack"));
        }
        let version = u32::from_le_bytes(header[4..8].try_into().unwrap());
        if version != PACK_VERSION {
            return Err(invalid(format!("content pack version {version} is not 1")));
        }
        let mut index_offset = u64::from_le_bytes(header[8..16].try_into().unwrap());
        let mut index_size = u64::from_le_bytes(header[16..24].try_into().unwrap());
        if stock {
            let stock_offset = u64::from_le_bytes(header[24..32].try_into().unwrap());
            if stock_offset == 0 {
                return Err(invalid("the content pack has no stock view"));
            }
            let mut size = [0; 8];
            file.seek(SeekFrom::Start(start + stock_offset))?;
            file.read_exact(&mut size)?;
            index_offset = stock_offset + 8;
            index_size = u64::from_le_bytes(size);
        }
        if index_size > MAX_INDEX_BYTES {
            return Err(invalid("content pack index is too large"));
        }
        let mut index = vec![0; index_size as usize];
        file.seek(SeekFrom::Start(start + index_offset))?;
        file.read_exact(&mut index)?;
        let mut reader = Reader {
            bytes: &index,
            at: 0,
        };
        let mut system = Self {
            game_dir: PathBuf::new(),
            base_dir: None,
            mod_dirs: Vec::new(),
            renames: Renames::default(),
            user_data_root: None,
            mounted: Vec::new(),
            tree: Default::default(),
            skipped: Vec::new(),
            pack: None,
        };
        let archives = reader.u32()?;
        for _ in 0..archives {
            let original = reader.bytes()?;
            let overwrite = reader.u8()? != 0;
            let count = reader.u32()?;
            let mut entries = Vec::new();
            let mut offsets = Vec::new();
            for _ in 0..count {
                let name = reader.bytes()?;
                let size = reader.u32()?;
                let offset = reader.u64()?;
                entries.push(Entry {
                    name,
                    offset: 0,
                    size,
                });
                offsets.push((offset != UNSTORED).then(|| start + offset));
            }
            let mut shown = path.as_os_str().to_owned();
            shown.push("!");
            shown.push(String::from_utf8_lossy(&original).as_ref());
            system.mount_backing(
                PathBuf::from(shown),
                overwrite,
                Backing::Pack {
                    original,
                    entries,
                    offsets,
                },
            );
        }
        let count = reader.u32()?;
        let mut loose = Vec::new();
        let mut by_key = BTreeMap::new();
        for i in 0..count as usize {
            let name = reader.bytes()?;
            let size = reader.u64()?;
            let offset = reader.u64()?;
            if let Some(key) = loose_key(&name) {
                by_key.entry(key).or_insert(i);
            }
            loose.push(PackLoose { name, offset, size });
        }
        system.pack = Some(PackFile {
            file,
            start,
            loose,
            by_key,
        });
        Ok(system)
    }

    /// An archive's path as a pack records it: `<root>:<path below it>`,
    /// with `/` between parts, the root `mod<n>` (the n-th mod), `base` or
    /// `game`, the deepest that holds it; `other:<file name>` outside them
    /// all. A pack never holds a host path, which would name the user.
    fn tagged_archive_path(&self, path: &Path) -> Vec<u8> {
        let mut roots: Vec<(String, &Path)> = self
            .mod_dirs
            .iter()
            .enumerate()
            .map(|(i, dir)| (format!("mod{i}"), dir.as_path()))
            .collect();
        if let Some(base) = &self.base_dir {
            roots.push(("base".into(), base));
        }
        roots.push(("game".into(), &self.game_dir));
        let best = roots
            .iter()
            .filter(|(_, root)| !root.as_os_str().is_empty())
            .filter_map(|(tag, root)| Some((tag, root, path.strip_prefix(root).ok()?)))
            .max_by_key(|(_, root, _)| root.components().count());
        let (tag, below) = match best {
            Some((tag, _, below)) => (tag.as_str(), below.to_path_buf()),
            None => ("other", PathBuf::from(path.file_name().unwrap_or_default())),
        };
        let parts: Vec<&[u8]> = below
            .components()
            .map(|part| name_bytes(part.as_os_str()))
            .collect();
        let mut tagged = format!("{tag}:").into_bytes();
        tagged.extend_from_slice(&parts.join(&b'/'));
        tagged
    }

    /// The loose files this file system's lookups can reach, as
    /// (spelling, physical file). `exclude` names directories not to take
    /// (a base game directory inside the game directory).
    fn reachable_loose(&self, exclude: &[PathBuf]) -> io::Result<Vec<(Vec<u8>, PathBuf)>> {
        fn walk(
            dir: &Path,
            prefix: &[u8],
            exclude: &[PathBuf],
            out: &mut Vec<Vec<u8>>,
        ) -> io::Result<()> {
            for entry in std::fs::read_dir(dir)? {
                let entry = entry?;
                let path = entry.path();
                let name = entry.file_name();
                let mut relative = prefix.to_vec();
                if !relative.is_empty() {
                    relative.push(b'\\');
                }
                relative.extend_from_slice(name_bytes(&name));
                let kind = entry.file_type()?;
                if kind.is_dir() {
                    if !exclude.contains(&path) {
                        walk(&path, &relative, exclude, out)?;
                    }
                } else if kind.is_file() {
                    let lowered = lower(&relative);
                    if !SKIPPED_LOOSE_EXTENSIONS
                        .iter()
                        .any(|ext| lowered.ends_with(ext))
                    {
                        out.push(relative);
                    }
                }
            }
            Ok(())
        }
        let mut names = Vec::new();
        for root in self.mod_dirs.iter().chain(std::iter::once(&self.game_dir)) {
            if root.as_os_str().is_empty() {
                continue;
            }
            walk(root, b"", exclude, &mut names)?;
        }
        for target in self.renames.aliases.keys() {
            names.push(target.clone());
        }
        names.sort_by(|a, b| compare_no_case(a, b).then_with(|| a.cmp(b)));
        let mut out: Vec<(Vec<u8>, PathBuf)> = Vec::new();
        let mut seen = std::collections::BTreeSet::new();
        for name in names {
            let Some(key) = loose_key(&name) else {
                continue;
            };
            if !seen.insert(key) {
                continue;
            }
            if let Some(path) = self.find_loose_file(&name)? {
                out.push((name, path));
            }
        }
        Ok(out)
    }

    /// Write this file system as a content pack: every mounted archive in
    /// order with its directory records, the payload of each record a lookup
    /// can reach, and every reachable loose file. `exclude` lists
    /// directories whose loose files are left out. A pack file system
    /// repacks its own contents.
    pub fn write_pack(
        &mut self,
        out: &mut (impl Write + Seek),
        exclude: &[PathBuf],
    ) -> io::Result<PackStats> {
        self.write_pack_with_stock(None, out, exclude)
    }

    /// [`FileSystem::write_pack`], plus a second view of the same pack: the
    /// stock game (`stock`, opened without mods) beside this file system's
    /// mod profile. Both views index one set of payloads, each stored once,
    /// so the second view costs only the archives the mod replaces.
    pub fn write_pack_with_stock(
        &mut self,
        stock: Option<&mut FileSystem>,
        out: &mut (impl Write + Seek),
        exclude: &[PathBuf],
    ) -> io::Result<PackStats> {
        let base = out.stream_position()?;
        out.write_all(&[0; HEADER_SIZE as usize])?;
        let mut stats = PackStats::default();
        let mut at = HEADER_SIZE;
        let mut shared = SharedPayloads::default();
        let index = self.write_view(out, exclude, &mut at, &mut shared, &mut stats)?;
        let stock_index = match stock {
            Some(stock) => {
                let mut ignored = PackStats::default();
                Some(stock.write_view(out, exclude, &mut at, &mut shared, &mut ignored)?)
            }
            None => None,
        };
        let index_offset = at;
        out.write_all(&index)?;
        at += index.len() as u64;
        let mut stock_offset = 0u64;
        if let Some(stock_index) = stock_index {
            stock_offset = at;
            out.write_all(&(stock_index.len() as u64).to_le_bytes())?;
            out.write_all(&stock_index)?;
            at += 8 + stock_index.len() as u64;
        }
        let end = out.stream_position()?;
        out.seek(SeekFrom::Start(base))?;
        let mut header = Vec::with_capacity(HEADER_SIZE as usize);
        header.extend_from_slice(PACK_MAGIC);
        header.extend_from_slice(&PACK_VERSION.to_le_bytes());
        header.extend_from_slice(&index_offset.to_le_bytes());
        header.extend_from_slice(&(index.len() as u64).to_le_bytes());
        header.extend_from_slice(&stock_offset.to_le_bytes());
        out.write_all(&header)?;
        out.seek(SeekFrom::Start(end))?;
        stats.bytes = at;
        Ok(stats)
    }

    /// Write this file system's payloads at `*at` and return its index.
    fn write_view(
        &mut self,
        out: &mut (impl Write + Seek),
        exclude: &[PathBuf],
        at: &mut u64,
        shared: &mut SharedPayloads,
        stats: &mut PackStats,
    ) -> io::Result<Vec<u8>> {
        let mut index = Vec::new();
        index.extend_from_slice(&(self.mounted.len() as u32).to_le_bytes());
        for archive in 0..self.mounted.len() {
            let mounted = &self.mounted[archive];
            // A record is reachable when some listed name resolves to it:
            // the merged tree names this archive, and its own tree this record.
            let mut reachable = vec![false; mounted.entries().len()];
            for name in mounted.index.listing() {
                if self.tree.lookup(&name) == Some(archive) {
                    if let Some(entry) = mounted.index.lookup(&name) {
                        reachable[entry] = true;
                    }
                }
            }
            // A repacked pack keeps the paths its source recorded.
            let original = match &mounted.backing {
                Backing::Pack { original, .. } => original.clone(),
                Backing::Big(_) => self.tagged_archive_path(&mounted.path),
            };
            let archive_path = mounted.path.clone();
            put_bytes(&mut index, &original)?;
            index.push(u8::from(self.mounted[archive].overwrite));
            let entries: Vec<Entry> = self.mounted[archive].entries().to_vec();
            index.extend_from_slice(&(entries.len() as u32).to_le_bytes());
            for (i, entry) in entries.iter().enumerate() {
                put_bytes(&mut index, &entry.name)?;
                index.extend_from_slice(&entry.size.to_le_bytes());
                if reachable[i] {
                    let key = (archive_path.clone(), i);
                    let offset = match shared.records.get(&key) {
                        Some(&offset) => offset,
                        None => {
                            let copied = self.copy_archive_entry(archive, i, out)?;
                            let offset = *at;
                            *at += copied;
                            shared.records.insert(key, offset);
                            offset
                        }
                    };
                    index.extend_from_slice(&offset.to_le_bytes());
                    stats.stored += 1;
                } else {
                    index.extend_from_slice(&UNSTORED.to_le_bytes());
                }
                stats.records += 1;
            }
            stats.archives += 1;
        }
        let loose: Vec<(Vec<u8>, Source)> = if let Some(pack) = &self.pack {
            pack.loose
                .iter()
                .enumerate()
                .map(|(i, l)| (l.name.clone(), Source::PackedLoose(i)))
                .collect()
        } else {
            self.reachable_loose(exclude)?
                .into_iter()
                .map(|(name, path)| (name, Source::Loose(path)))
                .collect()
        };
        index.extend_from_slice(&(loose.len() as u32).to_le_bytes());
        for (name, source) in loose {
            let (copied, offset) = match source {
                Source::Loose(path) => match shared.loose.get(&path) {
                    Some(&found) => found,
                    None => {
                        let copied = io::copy(&mut File::open(&path)?, out)?;
                        let offset = *at;
                        *at += copied;
                        shared.loose.insert(path, (copied, offset));
                        (copied, offset)
                    }
                },
                Source::PackedLoose(i) => {
                    let pack = self
                        .pack
                        .as_mut()
                        .expect("packed loose files come from a pack");
                    let copied = pack.copy_loose(i, out)?;
                    let offset = *at;
                    *at += copied;
                    (copied, offset)
                }
                Source::Archive { .. } | Source::Builtin(_) => {
                    unreachable!("loose sources only")
                }
            };
            put_bytes(&mut index, &name)?;
            index.extend_from_slice(&copied.to_le_bytes());
            index.extend_from_slice(&offset.to_le_bytes());
            stats.loose += 1;
        }
        Ok(index)
    }

    /// Whether this file system is a mounted content pack.
    pub fn is_pack(&self) -> bool {
        self.pack.is_some()
    }
}
