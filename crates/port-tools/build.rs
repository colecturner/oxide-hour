//! Names the build for the LAN lobby's `exe_crc` (`lan_game::lan_checksums`).
//!
//! Emits two values:
//!
//! - `OXIDE_HOUR_SIM_SOURCE`: `simsrc-<16 hex digits>`, an FNV-1a 64 hash of
//!   the source of every crate the simulation is built from: this crate and
//!   its path dependencies, found by following `path = "..."` entries in
//!   their `Cargo.toml`s (each crate's `Cargo.toml`, `build.rs` and every
//!   file below `src/`), plus the workspace `Cargo.toml` (its profiles set
//!   overflow checks and optimisation). The hash reads the files, not git,
//!   so a packaged build from a source archive names itself as a checkout
//!   of the same tree does, and a Linux build and a Windows cross-build of
//!   one tree agree. Files are taken in sorted `/`-separated relative path
//!   order, and CRLF line ends in `.rs` and `.toml` files count as LF, so a
//!   Windows checkout with `core.autocrlf` hashes as a Linux one does. This
//!   is what the lobby's `exe_crc` covers (`lan_game::sim_identity`).
//! - `OXIDE_HOUR_BUILD_COMMIT`, for people: the `HEAD` commit, plus
//!   `-dirty-<crc>` when the sources differ from it, where `<crc>` covers
//!   `git diff HEAD` and the untracked files. Only the paths that go into
//!   the executables count (`crates/`, `Cargo.toml`, `Cargo.lock`).
//!   `OXIDE_HOUR_BUILD_COMMIT` in the build environment wins over git;
//!   without git it is `unknown`. The commit is shown, not compared: the
//!   source hash already splits any two builds whose simulation differs,
//!   and comparing commits too would refuse a git build against a packaged
//!   build of the same source, or two builds a viewer-only commit apart.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

/// The paths whose contents reach the executables.
const SOURCE_PATHS: [&str; 3] = ["crates", "Cargo.toml", "Cargo.lock"];

fn git(root: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

fn git_line(root: &Path, args: &[&str]) -> Option<String> {
    let out = git(root, args)?;
    let line = String::from_utf8(out).ok()?.trim().to_owned();
    (!line.is_empty()).then_some(line)
}

/// CRC-32 (IEEE, reflected), as zlib's `crc32`.
fn crc32(crc: u32, bytes: &[u8]) -> u32 {
    let mut crc = !crc;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn watch(path: &Path) {
    if path.exists() {
        println!("cargo:rerun-if-changed={}", path.display());
    }
}

fn commit_from_git(root: &Path) -> Option<String> {
    let head = git_line(root, &["rev-parse", "HEAD"])?;

    // HEAD and the index live in the worktree's git dir; refs in the
    // common one (the same directory outside a linked worktree).
    let git_dir = git_line(root, &["rev-parse", "--git-dir"]).map(|d| root.join(d));
    let common = git_line(root, &["rev-parse", "--git-common-dir"]).map(|d| root.join(d));
    if let Some(dir) = &git_dir {
        watch(&dir.join("HEAD"));
        watch(&dir.join("index"));
    }
    if let Some(dir) = &common {
        watch(&dir.join("refs"));
        watch(&dir.join("packed-refs"));
    }
    for path in SOURCE_PATHS {
        watch(&root.join(path));
    }

    let mut status_args = vec!["status", "--porcelain", "--"];
    status_args.extend(SOURCE_PATHS);
    let status = git(root, &status_args)?;
    if status.is_empty() {
        return Some(head);
    }
    let mut diff_args = vec!["diff", "HEAD", "--"];
    diff_args.extend(SOURCE_PATHS);
    let mut crc = crc32(0, &git(root, &diff_args)?);
    let mut untracked_args = vec!["ls-files", "--others", "--exclude-standard", "-z", "--"];
    untracked_args.extend(SOURCE_PATHS);
    let untracked = git(root, &untracked_args)?;
    for name in untracked.split(|&b| b == 0).filter(|n| !n.is_empty()) {
        crc = crc32(crc, name);
        let path = root.join(String::from_utf8_lossy(name).as_ref());
        crc = crc32(crc, &std::fs::read(path).unwrap_or_default());
    }
    Some(format!("{head}-dirty-{crc:08x}"))
}

/// FNV-1a, 64 bits.
struct Fnv(u64);

impl Fnv {
    fn new() -> Self {
        Self(0xcbf2_9ce4_8422_2325)
    }

    fn write(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.0 ^= u64::from(byte);
            self.0 = self.0.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }

    /// A length-prefixed field, so `("ab", "c")` and `("a", "bc")` differ.
    fn field(&mut self, bytes: &[u8]) {
        self.write(&(bytes.len() as u64).to_le_bytes());
        self.write(bytes);
    }
}

/// The crate directories `manifest_dir` builds from: itself and, in turn,
/// every `path = "..."` dependency of their `Cargo.toml`s.
fn sim_crates(manifest_dir: &Path) -> BTreeSet<PathBuf> {
    let mut found = BTreeSet::new();
    let mut todo = vec![manifest_dir.to_path_buf()];
    while let Some(dir) = todo.pop() {
        let Ok(dir) = dir.canonicalize() else {
            continue;
        };
        if !found.insert(dir.clone()) {
            continue;
        }
        let Ok(manifest) = std::fs::read_to_string(dir.join("Cargo.toml")) else {
            continue;
        };
        let mut section = String::new();
        for line in manifest.lines() {
            let line = line.trim();
            if line.starts_with('[') {
                section = line.to_owned();
                continue;
            }
            // Dev dependencies build tests only.
            if section.contains("dev-dependencies") {
                continue;
            }
            let Some(at) = line.find("path") else {
                continue;
            };
            let rest = line[at + 4..].trim_start();
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let rest = rest.trim_start();
            let Some(rest) = rest.strip_prefix('"') else {
                continue;
            };
            if let Some(end) = rest.find('"') {
                todo.push(dir.join(&rest[..end]));
            }
        }
    }
    found
}

/// Every file below `dir`, as (`/`-separated path relative to `base`, path).
fn files_below(dir: &Path, base: &Path, out: &mut Vec<(String, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() {
            files_below(&path, base, out);
        } else if kind.is_file() {
            out.push((relative(&path, base), path));
        }
    }
}

fn relative(path: &Path, base: &Path) -> String {
    let rel = path.strip_prefix(base).unwrap_or(path);
    rel.components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect::<Vec<_>>()
        .join("/")
}

/// `OXIDE_HOUR_SIM_SOURCE`: the hash of the simulation's source.
fn sim_source_hash(manifest_dir: &Path, root: &Path) -> u64 {
    let root = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
    let mut files = Vec::new();
    let workspace = root.join("Cargo.toml");
    if workspace.is_file() {
        files.push(("Cargo.toml".to_owned(), workspace.clone()));
        println!("cargo:rerun-if-changed={}", workspace.display());
    }
    for dir in sim_crates(manifest_dir) {
        for name in ["Cargo.toml", "build.rs"] {
            let path = dir.join(name);
            if path.is_file() {
                files.push((relative(&path, &root), path.clone()));
                println!("cargo:rerun-if-changed={}", path.display());
            }
        }
        let src = dir.join("src");
        files_below(&src, &root, &mut files);
        // A directory reruns the script when any file below it changes.
        watch(&src);
        // The files a crate embeds (the secret unit's definitions).
        let assets = dir.join("assets");
        if assets.is_dir() {
            files_below(&assets, &root, &mut files);
            watch(&assets);
        }
    }
    files.sort();
    files.dedup_by(|a, b| a.0 == b.0);
    let mut hash = Fnv::new();
    for (name, path) in &files {
        let mut bytes = std::fs::read(path).unwrap_or_default();
        if name.ends_with(".rs") || name.ends_with(".toml") || name.ends_with(".ini") {
            bytes = strip_cr(&bytes);
        }
        hash.field(name.as_bytes());
        hash.field(&bytes);
    }
    hash.0
}

/// CRLF as LF.
fn strip_cr(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            continue;
        }
        out.push(b);
    }
    out
}

fn main() {
    let manifest = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let source = sim_source_hash(&manifest, &manifest.join("../.."));
    println!("cargo:rustc-env=OXIDE_HOUR_SIM_SOURCE=simsrc-{source:016x}");

    println!("cargo:rerun-if-env-changed=OXIDE_HOUR_BUILD_COMMIT");
    println!("cargo:rerun-if-env-changed=IRON_DUNES_BUILD_COMMIT");
    // The 1.0.0 name is still read when the new one is unset.
    let commit = match std::env::var("OXIDE_HOUR_BUILD_COMMIT")
        .or_else(|_| std::env::var("IRON_DUNES_BUILD_COMMIT"))
    {
        Ok(value) if !value.trim().is_empty() => value,
        _ => {
            let manifest =
                PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
            let root = manifest.join("../..");
            commit_from_git(&root).unwrap_or_else(|| {
                println!("cargo:warning=git is unavailable: the LAN build identity is \"unknown\"");
                "unknown".to_owned()
            })
        }
    };
    println!("cargo:rustc-env=OXIDE_HOUR_BUILD_COMMIT={commit}");
}
