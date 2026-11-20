//! Finding an owned Zero Hour installation when `OXIDE_HOUR_INSTALL` is not
//! set, so a program without a content pack (or one asked for the stock game
//! by `--profile stock`) starts with no setup.
//!
//! The search, first match wins:
//! 1. Steam: every library in each Steam root's `libraryfolders.vdf` (and the
//!    root itself), looking for `steamapps/common/Command & Conquer Generals -
//!    Zero Hour`. The Steam layout's Generals files sit in its `ZH_Generals`.
//! 2. On Windows, the registry's `InstallPath` that the retail (EA) installer
//!    writes for Zero Hour, and for Generals as the base game.
//! 3. The retail installer's default folders (`EA Games/Command & Conquer
//!    Generals Zero Hour` under Program Files), on Windows and in the usual
//!    Wine and Lutris prefixes on Linux.
//!
//! Every place looked in is remembered ([`searched`]), so a failed search
//! says where it looked, on the console and in the window
//! ([`missing_game_lines`]). The game (`play`) also checks the stock
//! game's data against retail Zero Hour 1.04's ([`version_warning`]).
//!
//! A directory counts as Zero Hour when it holds `INIZH.big`, and as
//! Generals when it holds `INI.big` (any case). `OXIDE_HOUR_NO_DISCOVERY`
//! turns the search off. The viewer's `main` calls [`apply_at_startup`];
//! tests and tools never search, so they keep reading only the environment.
//!
//! Not in retail: a packaged program whose appended content pack was cut
//! short (an interrupted copy) does not search either. Playing an installed
//! game instead would quietly run the stock game in place of the pack's
//! mod, so it says the program is incomplete ([`truncated_pack`]).

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// What the startup search looked at, for the message when it fails.
static SEARCHED: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Set when the startup search ran and found nothing.
static NOT_FOUND: AtomicBool = AtomicBool::new(false);

/// Set at startup when the program's own content pack is cut short.
static TRUNCATED: Mutex<Option<oxide_hour_formats::vfs::TruncatedPack>> = Mutex::new(None);

/// The program's content pack, when startup found it cut short.
pub fn truncated_pack() -> Option<oxide_hour_formats::vfs::TruncatedPack> {
    TRUNCATED.lock().ok().and_then(|t| *t)
}

/// What the window and the console say about a program whose content pack
/// is cut short, a line an entry.
pub fn truncated_pack_lines(
    truncated: &oxide_hour_formats::vfs::TruncatedPack,
    exe: &Path,
) -> Vec<String> {
    let mut lines = vec![
        "THIS PROGRAM'S GAME CONTENT IS INCOMPLETE".to_owned(),
        String::new(),
        "The game's files are packed into the end of this program, and".to_owned(),
        "that end is missing: the file was most likely cut short while".to_owned(),
        "being copied (a USB stick unplugged before it finished writing).".to_owned(),
        String::new(),
        format!("Program: {}", exe.display()),
    ];
    match truncated.at_least {
        Some(at_least) => lines.push(format!(
            "It is {} bytes; a whole copy is more than {} bytes.",
            truncated.len, at_least
        )),
        None => lines.push(format!("It is {} bytes, too short.", truncated.len)),
    }
    lines.push(String::new());
    lines.push("Copy it again and compare its size, or its SHA256SUMS line, with".to_owned());
    lines.push("the original. Eject a USB stick and wait before unplugging it.".to_owned());
    lines
}

fn note_searched(place: String) {
    if let Ok(mut list) = SEARCHED.lock() {
        if !list.contains(&place) {
            list.push(place);
        }
    }
}

/// The places the search looked in, in order.
pub fn searched() -> Vec<String> {
    SEARCHED.lock().map(|l| l.clone()).unwrap_or_default()
}

/// Whether the startup search ran and found no installation.
pub fn search_failed() -> bool {
    NOT_FOUND.load(Ordering::Relaxed)
}

/// What the window shows when the game's files cannot be read: why, and
/// what to do, a line an entry.
pub fn missing_game_lines() -> Vec<String> {
    if let (Some(truncated), Ok(exe)) = (truncated_pack(), std::env::current_exe()) {
        return truncated_pack_lines(&truncated, &exe);
    }
    missing_game_lines_for(
        search_failed(),
        &searched(),
        oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL").map(PathBuf::from),
    )
}

/// [`missing_game_lines`] for a search outcome and the named install.
pub fn missing_game_lines_for(
    not_found: bool,
    places: &[String],
    install: Option<PathBuf>,
) -> Vec<String> {
    let mut lines = Vec::new();
    if not_found {
        lines.push("ZERO HOUR 1.04 WAS NOT FOUND".to_owned());
        lines.push(String::new());
        lines.push("Iron Dunes plays from your own copy of the game.".to_owned());
        lines.push("Install Command & Conquer Generals Zero Hour (Steam, or the".to_owned());
        lines.push("retail or EA release patched to 1.04), or set OXIDE_HOUR_INSTALL".to_owned());
        lines.push("to the folder that holds INIZH.big, then start again.".to_owned());
        if !places.is_empty() {
            lines.push(String::new());
            lines.push("Looked in:".to_owned());
            lines.extend(places.iter().take(12).map(|p| format!("  {p}")));
        }
    } else {
        lines.push("THE GAME'S MENU FILES COULD NOT BE READ".to_owned());
        lines.push(String::new());
        match install {
            Some(dir) => {
                lines.push(format!("OXIDE_HOUR_INSTALL is {}.", dir.display()));
                lines.push("Check that it is Zero Hour's folder (it holds INIZH.big).".to_owned());
            }
            None => lines.push("Set OXIDE_HOUR_INSTALL to Zero Hour's folder.".to_owned()),
        }
    }
    lines
}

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
    oxide_hour_core::env::var_os(name).is_some_and(|v| !v.is_empty())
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
        note_searched(game.display().to_string());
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

/// The retail installer's folder names under its `EA Games` directory.
const RETAIL_ZH_DIR: &str = "Command & Conquer Generals Zero Hour";
const RETAIL_GENERALS_DIR: &str = "Command & Conquer Generals";

/// The Program Files directories that may hold the retail installer's
/// `EA Games`: Windows' own, and on Linux those of `WINEPREFIX`, `~/.wine`
/// and Lutris's prefixes under `~/Games`.
fn program_files_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    #[cfg(windows)]
    for var in ["ProgramFiles(x86)", "ProgramFiles"] {
        if let Some(dir) = std::env::var_os(var) {
            dirs.push(PathBuf::from(dir));
        }
    }
    #[cfg(not(windows))]
    {
        let mut prefixes = Vec::new();
        if let Some(prefix) = std::env::var_os("WINEPREFIX").filter(|p| !p.is_empty()) {
            prefixes.push(PathBuf::from(prefix));
        }
        if let Some(home) = std::env::var_os("HOME") {
            let home = PathBuf::from(home);
            prefixes.push(home.join(".wine"));
            if let Ok(games) = std::fs::read_dir(home.join("Games")) {
                let mut found: Vec<PathBuf> = games
                    .flatten()
                    .map(|e| e.path())
                    .filter(|p| p.join("drive_c").is_dir())
                    .collect();
                found.sort();
                prefixes.extend(found);
            }
        }
        for prefix in prefixes {
            for pf in ["Program Files (x86)", "Program Files"] {
                dirs.push(prefix.join("drive_c").join(pf));
            }
        }
    }
    dirs
}

/// Zero Hour in the retail installer's default folder under the first of
/// `program_files` that has it, with Generals beside it as the base game.
pub fn find_in_default_folders(program_files: &[PathBuf]) -> Option<Found> {
    program_files.iter().find_map(|pf| {
        let ea = pf.join("EA Games");
        let game = ea.join(RETAIL_ZH_DIR);
        note_searched(game.display().to_string());
        is_zero_hour(&game).then(|| {
            let base = ea.join(RETAIL_GENERALS_DIR);
            Found {
                base: is_generals(&base).then_some(base),
                via: format!("the retail installer's folder in {}", pf.display()),
                game,
            }
        })
    })
}

/// Search every place this platform keeps the game.
pub fn discover() -> Option<Found> {
    if let Some(found) = find_in_steam(&steam_libraries(&steam_roots())) {
        return Some(found);
    }
    #[cfg(windows)]
    {
        note_searched("the retail installer's registry keys".to_owned());
        if let Some(found) = find_in_registry() {
            return Some(found);
        }
    }
    find_in_default_folders(&program_files_dirs())
}

/// Retail Zero Hour 1.04's INI CRC checkpoints, as the community tree's
/// GameEngine.cpp hard-codes them (RETAIL_COMPATIBLE_CRC): after GameData,
/// Water and Weather, and after the Object directory.
pub const RETAIL_104_INI_CHECKPOINTS: (u32, u32) = (0xA1E7_F8E6, 0x6209_AF6E);

/// The warning for an installation whose game data is not retail Zero
/// Hour 1.04's, or `None` when its INI CRC checkpoints match (or the data
/// can't be read, which the game reports itself). Only for the stock game:
/// a mod's INI files change the CRC by design.
pub fn version_warning(game: &Path, base: Option<&Path>) -> Option<String> {
    let mut fs = oxide_hour_formats::vfs::FileSystem::open(game, base).ok()?;
    let crc = oxide_hour_formats::ini::engine_ini_crc(&mut fs).ok()?;
    version_warning_for((crc.after_weather, crc.after_objects), game)
}

/// [`version_warning`]'s rule for computed checkpoints.
pub fn version_warning_for(checkpoints: (u32, u32), game: &Path) -> Option<String> {
    (checkpoints != RETAIL_104_INI_CHECKPOINTS).then(|| {
        format!(
            "install: warning: the game data at {} is not retail Zero Hour 1.04's \
             (INI CRC checkpoints {:08X} {:08X}, 1.04 has {:08X} {:08X}); patch the game \
             to 1.04, or games with other players and retail replays will not match",
            game.display(),
            checkpoints.0,
            checkpoints.1,
            RETAIL_104_INI_CHECKPOINTS.0,
            RETAIL_104_INI_CHECKPOINTS.1
        )
    })
}

/// For the game (`play`) only: warn on the console when the stock
/// profile's installation is not 1.04's. About 50 ms.
pub fn warn_on_wrong_version() {
    let profile = oxide_hour_core::env::var("OXIDE_HOUR_PROFILE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if env_set("OXIDE_HOUR_MOD_DIR") || !matches!(profile.as_str(), "" | "stock" | "zh") {
        return;
    }
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL").filter(|g| !g.is_empty())
    else {
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").filter(|b| !b.is_empty());
    if let Some(warning) = version_warning(Path::new(&game), base.as_deref().map(Path::new)) {
        eprintln!("{warning}");
    }
}

/// Whether the run needs an installation the environment does not name:
/// the game named by no variable, a stock profile, or a mod profile (which
/// lays the mod over an installation). A content pack (OXIDE_HOUR_PACK, a
/// `pack:`/`packstock:` profile, or one in the program) needs none.
fn needs_install(exe_pack: Option<&Path>) -> bool {
    if env_set("OXIDE_HOUR_INSTALL") || env_set("OXIDE_HOUR_PACK") {
        return false;
    }
    let profile = oxide_hour_core::env::var("OXIDE_HOUR_PROFILE").unwrap_or_default();
    let profile = profile.to_ascii_lowercase();
    if profile.starts_with("pack:") || profile.starts_with("packstock:") {
        return false;
    }
    profile_needs_install(&profile, env_set("OXIDE_HOUR_MOD_DIR"), exe_pack.is_some())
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
/// `OXIDE_HOUR_INSTALL` (and `OXIDE_HOUR_BASE_INSTALL`). Call it once,
/// before any thread starts.
pub fn apply_at_startup() {
    if env_set("OXIDE_HOUR_NO_DISCOVERY") {
        return;
    }
    let exe_pack = std::env::current_exe()
        .ok()
        .and_then(|exe| oxide_hour_tools::headless::executable_pack(&exe));
    let profile = oxide_hour_core::env::var("OXIDE_HOUR_PROFILE")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if !env_set("OXIDE_HOUR_INSTALL") && matches!(profile.as_str(), "stock" | "zh") {
        if let Some(pack) = &exe_pack {
            if oxide_hour_formats::vfs::pack_has_stock_view(pack).unwrap_or(false) {
                std::env::set_var(
                    "OXIDE_HOUR_PROFILE",
                    format!("packstock:{}", pack.display()),
                );
                return;
            }
        }
    }
    if !needs_install(exe_pack.as_deref()) {
        return;
    }
    // A program with its pack cut short: say so rather than play an
    // installation's stock game in place of the pack's mod. A profile named
    // on purpose (`--profile stock`) still searches.
    if exe_pack.is_none() && profile.is_empty() && !env_set("OXIDE_HOUR_MOD_DIR") {
        if let Ok(exe) = std::env::current_exe() {
            if let Some(truncated) = oxide_hour_tools::headless::executable_pack_truncated(&exe) {
                for line in truncated_pack_lines(&truncated, &exe) {
                    eprintln!("install: {line}");
                }
                if let Ok(mut slot) = TRUNCATED.lock() {
                    *slot = Some(truncated);
                }
                return;
            }
        }
    }
    match discover() {
        Some(found) => {
            eprintln!(
                "install: Zero Hour at {} (found in {})",
                found.game.display(),
                found.via
            );
            std::env::set_var("OXIDE_HOUR_INSTALL", &found.game);
            if let (Some(base), false) = (&found.base, env_set("OXIDE_HOUR_BASE_INSTALL")) {
                std::env::set_var("OXIDE_HOUR_BASE_INSTALL", base);
            }
        }
        None => {
            NOT_FOUND.store(true, Ordering::Relaxed);
            eprintln!(
                "install: no Zero Hour 1.04 installation found; set OXIDE_HOUR_INSTALL to the \
                 folder that holds INIZH.big. Looked in:"
            );
            for place in searched() {
                eprintln!("  {place}");
            }
        }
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
    fn the_retail_installer_folder_in_a_wine_prefix_is_found_with_generals_beside_it() {
        let root = scratch("retail");
        let pf = root.join("drive_c/Program Files (x86)");
        let game = pf.join("EA Games").join(RETAIL_ZH_DIR);
        let base = pf.join("EA Games").join(RETAIL_GENERALS_DIR);
        std::fs::create_dir_all(&game).unwrap();
        std::fs::create_dir_all(&base).unwrap();
        std::fs::write(game.join("INIZH.big"), b"").unwrap();
        std::fs::write(base.join("ini.BIG"), b"").unwrap();
        let empty = root.join("drive_c/Program Files");
        let found = find_in_default_folders(&[empty.clone(), pf.clone()]).unwrap();
        assert_eq!(found.game, game);
        assert_eq!(found.base, Some(base));
        let looked = empty.join("EA Games").join(RETAIL_ZH_DIR);
        assert!(searched().contains(&looked.display().to_string()));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn only_retail_104_checkpoints_pass_the_version_check() {
        let game = Path::new("/games/zh");
        assert_eq!(version_warning_for(RETAIL_104_INI_CHECKPOINTS, game), None);
        let warning = version_warning_for((0x1234_5678, 0x6209_AF6E), game).unwrap();
        assert!(warning.contains("not retail Zero Hour 1.04's"), "{warning}");
        assert!(warning.contains("12345678"), "{warning}");
    }

    #[test]
    fn a_failed_search_says_what_to_do_and_where_it_looked() {
        let places = vec!["/a/steamapps/common/x".to_owned()];
        let lines = missing_game_lines_for(true, &places, None);
        assert_eq!(lines[0], "ZERO HOUR 1.04 WAS NOT FOUND");
        assert!(lines.iter().any(|l| l.contains("OXIDE_HOUR_INSTALL")));
        assert_eq!(lines.last().unwrap(), "  /a/steamapps/common/x");
        let named = missing_game_lines_for(false, &[], Some(PathBuf::from("/x")));
        assert!(named
            .iter()
            .any(|l| l.contains("OXIDE_HOUR_INSTALL is /x.")));
    }

    #[test]
    fn a_cut_short_program_says_it_is_incomplete_with_its_sizes() {
        let truncated = oxide_hour_formats::vfs::TruncatedPack {
            start: 36_012_544,
            len: 1_500_000_000,
            at_least: Some(2_958_000_000),
        };
        let lines = truncated_pack_lines(&truncated, Path::new("/d/iron-dunes.exe"));
        assert_eq!(lines[0], "THIS PROGRAM'S GAME CONTENT IS INCOMPLETE");
        assert!(lines.iter().any(|l| l.contains("/d/iron-dunes.exe")));
        assert!(lines
            .iter()
            .any(|l| l.contains("1500000000 bytes") && l.contains("2958000000 bytes")));
        assert!(lines.iter().any(|l| l.contains("USB stick")));
        let unknown = oxide_hour_formats::vfs::TruncatedPack {
            at_least: None,
            ..truncated
        };
        assert!(truncated_pack_lines(&unknown, Path::new("x"))
            .iter()
            .any(|l| l.contains("too short")));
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
