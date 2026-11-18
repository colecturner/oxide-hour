//! Finding an owned Zero Hour installation when `IRON_DUNES_INSTALL` is not
//! set, so a program without a content pack (or one asked for the stock game
//! by `--profile stock`) starts with no setup.
//!
//! The search, first match wins:
//! 1. Steam: every library in each Steam root's `libraryfolders.vdf` (and the
//!    root itself), looking for `steamapps/common/Command & Conquer Generals -
//!    Zero Hour`. The Steam layout's Generals files sit in its `ZH_Generals`.
//! 2. On Windows, the registry's `InstallPath` that the retail (EA) installer
//!    writes for Zero Hour, and for Generals as the base game.
//!
//! A directory counts as Zero Hour when it holds `INIZH.big`, and as
//! Generals when it holds `INI.big` (any case). `IRON_DUNES_NO_DISCOVERY`
//! turns the search off. The viewer's `main` calls [`apply_at_startup`];
//! tests and tools never search, so they keep reading only the environment.

use std::path::{Path, PathBuf};

/// Steam's folder name for the game.
const STEAM_DIR: &str = "Command & Conquer Generals - Zero Hour";

/// The registry keys the retail installer writes (32-bit view first).
#[cfg(windows)]
const ZH_KEYS: [&str; 2] = [
    r"HKLM\SOFTWARE\WOW6432Node\Electronic Arts\EA Games\Command and Conquer Generals Zero Hour",
    r"HKLM\SOFTWARE\Electronic Arts\EA Games\Command and Conquer Generals Zero Hour",
];
#[cfg(windows)]
const GENERALS_KEYS: [&str; 2] = [
    r"HKLM\SOFTWARE\WOW6432Node\Electronic Arts\EA Games\Generals",
    r"HKLM\SOFTWARE\Electronic Arts\EA Games\Generals",
];

/// An installation found by the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub game: PathBuf,
    pub base: Option<PathBuf>,
    /// Where it was found, for the log.
    pub via: String,
}

fn env_set(name: &str) -> bool {
    std::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Whether `dir` holds a file named `name`, compared without case (the
/// Steam layout's names are mixed case and Linux file systems keep case).
fn has_file_no_case(dir: &Path, name: &str) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(name)
            && entry.path().is_file()
    })
}

pub fn is_zero_hour(dir: &Path) -> bool {
    has_file_no_case(dir, "INIZH.big")
}

pub fn is_generals(dir: &Path) -> bool {
    has_file_no_case(dir, "INI.big")
}

/// The library paths a `libraryfolders.vdf` names (its `"path"` values,
/// with the VDF's `\\` escapes undone), in file order.
pub fn parse_library_folders(vdf: &str) -> Vec<PathBuf> {
    // The quoted strings in order, keys and values alike (braces sit
    // outside quotes); a "path" key is followed by its value.
    let tokens: Vec<&str> = vdf.split('"').skip(1).step_by(2).collect();
    let mut paths = Vec::new();
    let mut i = 0;
    while i + 1 < tokens.len() {
        if tokens[i].eq_ignore_ascii_case("path") {
            paths.push(PathBuf::from(tokens[i + 1].replace("\\\\", "\\")));
            i += 2;
        } else {
            i += 1;
        }
    }
    paths
}

/// Every Steam library under `roots`: each root, then the libraries its
/// `libraryfolders.vdf` lists, without repeats.
pub fn steam_libraries(roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut libraries: Vec<PathBuf> = Vec::new();
    let add = |path: PathBuf, libraries: &mut Vec<PathBuf>| {
        if !libraries.contains(&path) {
            libraries.push(path);
        }
    };
    for root in roots {
        add(root.clone(), &mut libraries);
        for vdf in ["steamapps/libraryfolders.vdf", "config/libraryfolders.vdf"] {
            if let Ok(text) = std::fs::read_to_string(root.join(vdf)) {
                for path in parse_library_folders(&text) {
                    add(path, &mut libraries);
                }
            }
        }
    }
    libraries
}

/// The Zero Hour installation in the first of `libraries` that has one.
pub fn find_in_steam(libraries: &[PathBuf]) -> Option<Found> {
    libraries.iter().find_map(|library| {
        let game = library.join("steamapps").join("common").join(STEAM_DIR);
        is_zero_hour(&game).then(|| {
            let base = game.join("ZH_Generals");
            Found {
                base: is_generals(&base).then_some(base),
                via: format!("Steam library {}", library.display()),
                game,
            }
        })
    })
}

/// The Steam roots this platform's clients use.
fn steam_roots() -> Vec<PathBuf> {
    let mut roots = Vec::new();
    #[cfg(windows)]
    {
        for var in ["ProgramFiles(x86)", "ProgramFiles"] {
            if let Some(dir) = std::env::var_os(var) {
                roots.push(PathBuf::from(dir).join("Steam"));
            }
        }
        if let Some(path) = registry_value(r"HKCU\Software\Valve\Steam", "SteamPath") {
            roots.push(path);
        }
    }
    #[cfg(not(windows))]
    if let Some(home) = std::env::var_os("HOME") {
        let home = PathBuf::from(home);
        for dir in [
            ".local/share/Steam",
            ".steam/steam",
            ".steam/root",
            ".var/app/com.valvesoftware.Steam/.local/share/Steam",
        ] {
            roots.push(home.join(dir));
        }
    }
    roots
}

/// The value of a `reg query` line for `value`: what follows its `REG_SZ`
/// (or `REG_EXPAND_SZ`) type, trimmed.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn parse_reg_value(output: &str, value: &str) -> Option<String> {
    output.lines().find_map(|line| {
        let line = line.trim();
        let rest = line.strip_prefix(value)?;
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix("REG_EXPAND_SZ")
            .or_else(|| rest.strip_prefix("REG_SZ"))?;
        let found = rest.trim();
        (!found.is_empty()).then(|| found.to_owned())
    })
}

#[cfg(windows)]
fn registry_value(key: &str, value: &str) -> Option<PathBuf> {
    let output = std::process::Command::new("reg")
        .args(["query", key, "/v", value])
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_reg_value(&String::from_utf8_lossy(&output.stdout), value).map(PathBuf::from)
}

#[cfg(windows)]
fn find_in_registry() -> Option<Found> {
    let game = ZH_KEYS
        .iter()
        .filter_map(|key| registry_value(key, "InstallPath"))
        .find(|dir| is_zero_hour(dir))?;
    let base = GENERALS_KEYS
        .iter()
        .filter_map(|key| registry_value(key, "InstallPath"))
        .find(|dir| is_generals(dir));
    Some(Found {
        game,
        base,
        via: "the registry (retail install)".into(),
    })
}

/// Search every place this platform keeps the game.
pub fn discover() -> Option<Found> {
    if let Some(found) = find_in_steam(&steam_libraries(&steam_roots())) {
        return Some(found);
    }
    #[cfg(windows)]
    if let Some(found) = find_in_registry() {
        return Some(found);
    }
    None
}

/// Whether the run needs an installation the environment does not name:
/// the game named by no variable, a stock profile, or a mod profile (which
/// lays the mod over an installation). A content pack (IRON_DUNES_PACK, a
/// `pack:`/`packstock:` profile, or one in the program) needs none.
fn needs_install(exe_pack: Option<&Path>) -> bool {
    if env_set("IRON_DUNES_INSTALL") || env_set("IRON_DUNES_PACK") {
        return false;
    }
    let profile = std::env::var("IRON_DUNES_PROFILE").unwrap_or_default();
    let profile = profile.to_ascii_lowercase();
    if profile.starts_with("pack:") || profile.starts_with("packstock:") {
        return false;
    }
    profile_needs_install(&profile, env_set("IRON_DUNES_MOD_DIR"), exe_pack.is_some())
}

/// [`needs_install`]'s rule, for a lower-case profile name.
pub fn profile_needs_install(profile: &str, mod_dir: bool, exe_pack: bool) -> bool {
    match profile {
        // Nothing named: the program's own pack, if any, is the game.
        "" => mod_dir || !exe_pack,
        _ => true,
    }
}

/// Before the profile is read: with `--profile stock` and no installation
/// named, a packaged program runs its pack's stock view; otherwise, when
/// the run needs an installation, search for one and export it as
/// `IRON_DUNES_INSTALL` (and `IRON_DUNES_BASE_INSTALL`). Call it once,
/// before any thread starts.
pub fn apply_at_startup() {
    if env_set("IRON_DUNES_NO_DISCOVERY") {
        return;
    }
    let exe_pack = std::env::current_exe()
        .ok()
        .and_then(|exe| iron_dunes_tools::headless::executable_pack(&exe));
    let profile = std::env::var("IRON_DUNES_PROFILE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !env_set("IRON_DUNES_INSTALL") && matches!(profile.as_str(), "stock" | "zh") {
        if let Some(pack) = &exe_pack {
            if iron_dunes_formats::vfs::pack_has_stock_view(pack).unwrap_or(false) {
                std::env::set_var(
                    "IRON_DUNES_PROFILE",
                    format!("packstock:{}", pack.display()),
                );
                return;
            }
        }
    }
    if !needs_install(exe_pack.as_deref()) {
        return;
    }
    match discover() {
        Some(found) => {
            eprintln!(
                "install: Zero Hour at {} (found in {})",
                found.game.display(),
                found.via
            );
            std::env::set_var("IRON_DUNES_INSTALL", &found.game);
            if let (Some(base), false) = (&found.base, env_set("IRON_DUNES_BASE_INSTALL")) {
                std::env::set_var("IRON_DUNES_BASE_INSTALL", base);
            }
        }
        None => eprintln!(
            "install: no Zero Hour 1.04 installation found in the Steam libraries{}; \
             set IRON_DUNES_INSTALL to its directory",
            if cfg!(windows) {
                " or the registry"
            } else {
                ""
            }
        ),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "iron-dunes-discovery-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn library_folders_give_their_paths_unescaped() {
        let vdf = "\"libraryfolders\"\n{\n\t\"0\"\n\t{\n\t\t\"path\"\t\t\"/home/a/.local/share/Steam\"\n\t\t\"label\"\t\t\"\"\n\t}\n\t\"1\"\n\t{\n\t\t\"path\"\t\t\"D:\\\\SteamLibrary\"\n\t}\n}\n";
        assert_eq!(
            parse_library_folders(vdf),
            vec![
                PathBuf::from("/home/a/.local/share/Steam"),
                PathBuf::from("D:\\SteamLibrary")
            ]
        );
    }

    #[test]
    fn a_reg_query_line_gives_its_value() {
        let out = "\r\nHKEY_LOCAL_MACHINE\\SOFTWARE\\WOW6432Node\\Electronic Arts\\EA Games\\Command and Conquer Generals Zero Hour\r\n    InstallPath    REG_SZ    C:\\Program Files (x86)\\EA Games\\Command & Conquer Generals Zero Hour\r\n\r\n";
        assert_eq!(
            parse_reg_value(out, "InstallPath").as_deref(),
            Some("C:\\Program Files (x86)\\EA Games\\Command & Conquer Generals Zero Hour")
        );
        assert_eq!(parse_reg_value(out, "Language"), None);
    }

    #[test]
    fn the_steam_layout_is_found_in_a_listed_library_with_its_base() {
        let root = scratch("steam");
        let steam = root.join("Steam");
        let other = root.join("Library2");
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::write(
            steam.join("steamapps/libraryfolders.vdf"),
            format!(
                "\"libraryfolders\"\n{{\n\"0\" {{ \"path\" \"{}\" }}\n\"1\" {{ \"path\" \"{}\" }}\n}}\n",
                steam.display(),
                other.display()
            ),
        )
        .unwrap();
        let game = other.join("steamapps/common").join(STEAM_DIR);
        std::fs::create_dir_all(game.join("ZH_Generals")).unwrap();
        std::fs::write(game.join("IniZH.BIG"), b"").unwrap();
        std::fs::write(game.join("ZH_Generals/INI.big"), b"").unwrap();
        let found = find_in_steam(&steam_libraries(std::slice::from_ref(&steam))).unwrap();
        assert_eq!(found.game, game);
        assert_eq!(found.base, Some(game.join("ZH_Generals")));
        // Without the archive the folder is not the game.
        std::fs::remove_file(game.join("IniZH.BIG")).unwrap();
        assert_eq!(find_in_steam(&steam_libraries(&[steam])), None);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_a_run_without_its_own_pack_or_with_a_mod_needs_an_install() {
        assert!(!profile_needs_install("", false, true));
        assert!(profile_needs_install("", false, false));
        assert!(profile_needs_install("", true, true));
        assert!(profile_needs_install("stock", false, true));
        assert!(profile_needs_install("shockwave", true, true));
    }
}
