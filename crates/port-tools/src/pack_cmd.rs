//! `pack`, `pack-check` and `embed-pack`: write a game profile as one
//! content pack, prove it reads back byte for byte, and append it to a
//! program for the single-executable layout.

use iron_dunes_formats::vfs::{pack_tail, FileSystem};
use std::collections::BTreeSet;
use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

/// `pack <out>`: `system` (already opened under its profile) as a content
/// pack. Loose files under `base` are left out when the base game sits
/// inside the game directory, as it does in the Steam layout.
pub fn pack(
    system: &mut FileSystem,
    stock: Option<&mut FileSystem>,
    out: &Path,
    base: Option<&Path>,
) -> io::Result<String> {
    let exclude: Vec<PathBuf> = base.map(Path::to_path_buf).into_iter().collect();
    let mut file = BufWriter::new(File::create(out)?);
    let stats = system.write_pack_with_stock(stock, &mut file, &exclude)?;
    file.flush()?;
    Ok(format!(
        "pack\t{}\tarchives {}\trecords {} (stored {})\tloose {}\tbytes {}",
        out.display(),
        stats.archives,
        stats.records,
        stats.stored,
        stats.loose,
        stats.bytes
    ))
}

fn read(system: &mut FileSystem, name: &[u8]) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    Ok(system.copy(name, &mut bytes)?.map(|_| bytes))
}

/// `pack-check`: every archive record name and every loose file of the
/// pack resolves to the same bytes in `install` and in `pack`, and the
/// directory listings the engine makes agree. Returns the names checked.
pub fn check(install: &mut FileSystem, pack: &mut FileSystem) -> io::Result<usize> {
    let mut names = BTreeSet::new();
    for archive in 0..install.archives().count() {
        for entry in install.archive_entries(archive) {
            names.insert(entry.name.clone());
        }
    }
    for name in pack.list_files(b"", b"*")? {
        names.insert(name);
    }
    let mut checked = 0;
    for name in &names {
        let a = read(install, name)?;
        let b = read(pack, name)?;
        if a != b {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{} differs: install {:?} bytes, pack {:?} bytes",
                    String::from_utf8_lossy(name),
                    a.as_ref().map(Vec::len),
                    b.as_ref().map(Vec::len)
                ),
            ));
        }
        checked += 1;
    }
    for (directory, pattern) in [
        (&b"Data\\INI\\"[..], &b"*.ini"[..]),
        (b"Data\\INI\\Object\\", b"*.ini"),
        (b"Data\\INI\\Default\\", b"*.ini"),
        (b"Maps\\", b"*.map"),
        (b"Data\\Scripts\\", b"*"),
    ] {
        if install.list_files(directory, pattern)? != pack.list_files(directory, pattern)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "listing {}{} differs",
                    String::from_utf8_lossy(directory),
                    String::from_utf8_lossy(pattern)
                ),
            ));
        }
    }
    Ok(checked)
}

/// `embed-pack <program> <pack> <out>`: the program, then the pack, then
/// the tail naming where the pack starts.
pub fn embed(program: &Path, pack: &Path, out: &Path) -> io::Result<u64> {
    let mut output = BufWriter::new(File::create(out)?);
    let start = io::copy(&mut File::open(program)?, &mut output)?;
    io::copy(&mut File::open(pack)?, &mut output)?;
    output.write_all(&pack_tail(start))?;
    output.flush()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(program)?.permissions().mode();
        std::fs::set_permissions(out, std::fs::Permissions::from_mode(mode))?;
    }
    Ok(start)
}
