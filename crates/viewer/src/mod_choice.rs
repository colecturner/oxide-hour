// Iron Dunes mod choice: Stock or ShockWave, remembered between runs.
// Original Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The main menu's mod choice. Where ShockWave content is at hand (a
//! ShockWave directory named by `OXIDE_HOUR_MOD_DIR` next to an
//! installation, or a content pack holding both the stock game and the mod)
//! the player picks Stock or ShockWave. The choice is kept in
//! `IronDunes.ini` beside `Options.ini` (a key of this port's own, which the
//! original game never reads) and applied at startup when nothing names a
//! profile: `--profile`, `--mod-dir`, `OXIDE_HOUR_PROFILE` and
//! `OXIDE_HOUR_PACK` always win.
//!
//! The profile is fixed before any file system opens, so a change of mod
//! saves the choice and restarts the program.

use std::path::{Path, PathBuf};
use std::sync::OnceLock;

/// The launcher map that marks a ShockWave directory.
const SHOCKWAVE_MAP: &[u8] = b"Shockwave_Lnchr.dat";
const CONFIG_FILE: &str = oxide_hour_tools::user_data::CONFIG_FILE;
const KEY: &str = "Mod";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Choice {
    Stock,
    ShockWave,
}

impl Choice {
    pub fn name(self) -> &'static str {
        match self {
            Self::Stock => "Stock",
            Self::ShockWave => "ShockWave",
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::Stock => Self::ShockWave,
            Self::ShockWave => Self::Stock,
        }
    }

    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "stock" | "zh" => Some(Self::Stock),
            "shockwave" | "shw" => Some(Self::ShockWave),
            _ => None,
        }
    }
}

/// Where ShockWave content comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Source {
    None,
    /// A ShockWave directory laid over the installation.
    ModDir,
    /// A content pack with a main (ShockWave) view and a stock view.
    Pack(PathBuf),
}

/// What startup does about the profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Plan {
    /// Leave the environment as it is.
    Leave,
    /// Set `OXIDE_HOUR_PROFILE` to this value.
    Profile(String),
}

/// The decision [`plan`] makes: what to set, the mod that will run, and
/// whether the menu offers a choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decision {
    pub plan: Plan,
    pub current: Choice,
    pub offered: bool,
}

/// The startup choice. `explicit` is whether a profile was named by flag or
/// environment; `remembered` the saved choice.
pub fn plan(explicit: bool, source: &Source, remembered: Option<Choice>) -> Decision {
    // Without a choice a ShockWave directory or a mod pack runs as it
    // always did: the mod.
    let default = Decision {
        plan: Plan::Leave,
        current: Choice::ShockWave,
        offered: false,
    };
    if explicit || *source == Source::None {
        return Decision {
            current: Choice::Stock,
            ..default
        };
    }
    let plan = match (remembered, source) {
        (Some(Choice::Stock), Source::ModDir) => Plan::Profile("stock".into()),
        (Some(Choice::ShockWave), Source::ModDir) => Plan::Profile("shockwave".into()),
        (Some(Choice::Stock), Source::Pack(file)) => {
            Plan::Profile(format!("packstock:{}", file.display()))
        }
        _ => Plan::Leave,
    };
    Decision {
        plan,
        current: remembered.unwrap_or(Choice::ShockWave),
        offered: true,
    }
}

/// `IronDunes.ini` under the user's configuration directory.
pub fn config_path() -> Option<PathBuf> {
    Some(crate::menus::options_path()?.with_file_name(CONFIG_FILE))
}

/// The remembered choice in a config file's text.
pub fn parse_config(text: &str) -> Option<Choice> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        key.trim()
            .eq_ignore_ascii_case(KEY)
            .then(|| Choice::parse(value))?
    })
}

/// `text` with the choice set, other lines kept.
pub fn render_config(text: &str, choice: Choice) -> String {
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        let is_key = line
            .split_once('=')
            .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(KEY));
        if is_key {
            if !done {
                out.push_str(&format!("{KEY} = {}\n", choice.name()));
                done = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !done {
        out.push_str(&format!("{KEY} = {}\n", choice.name()));
    }
    out
}

pub fn read_remembered(path: &Path) -> Option<Choice> {
    parse_config(&std::fs::read_to_string(path).ok()?)
}

pub fn write_remembered(path: &Path, choice: Choice) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, render_config(&old, choice))
}

fn env_set(name: &str) -> bool {
    oxide_hour_core::env::var_os(name).is_some_and(|v| !v.is_empty())
}

/// Where this run's ShockWave content is.
pub fn detect_source() -> Source {
    if env_set("OXIDE_HOUR_INSTALL") {
        if let Some(dir) =
            oxide_hour_core::env::var_os("OXIDE_HOUR_MOD_DIR").filter(|v| !v.is_empty())
        {
            if matches!(
                oxide_hour_formats::vfs::find_loose(Path::new(&dir), SHOCKWAVE_MAP),
                Ok(Some(_))
            ) {
                return Source::ModDir;
            }
        }
    }
    let pack = std::env::current_exe()
        .ok()
        .and_then(|exe| oxide_hour_tools::headless::executable_pack(&exe));
    match pack {
        Some(file) if oxide_hour_formats::vfs::pack_has_stock_view(&file).unwrap_or(false) => {
            Source::Pack(file)
        }
        _ => Source::None,
    }
}

static STARTUP: OnceLock<Decision> = OnceLock::new();

/// Apply the remembered choice to the environment. Call it once, before any
/// thread starts and after the profile flags are read; `flagged` is whether
/// `--profile` or `--mod-dir` were given.
pub fn apply_at_startup(flagged: bool) {
    let explicit = flagged || env_set("OXIDE_HOUR_PROFILE") || env_set("OXIDE_HOUR_PACK");
    let remembered = config_path().and_then(|p| read_remembered(&p));
    let mut decision = plan(explicit, &detect_source(), remembered);
    if let Plan::Profile(profile) = &decision.plan {
        std::env::set_var("OXIDE_HOUR_PROFILE", profile);
    }
    if explicit {
        // What actually runs, for the log.
        decision.current = match oxide_hour_tools::headless::profile_from_env() {
            Ok(oxide_hour_formats::vfs::GameProfile::Stock)
            | Ok(oxide_hour_formats::vfs::GameProfile::PackStock(_)) => Choice::Stock,
            _ => Choice::ShockWave,
        };
    }
    let name = oxide_hour_tools::headless::profile_from_env()
        .map(|p| p.name())
        .unwrap_or("invalid");
    eprintln!(
        "mod: running the {name} profile ({} chosen{}{})",
        decision.current.name(),
        if explicit { ", named explicitly" } else { "" },
        if decision.offered {
            ", the menu offers the other"
        } else {
            ""
        },
    );
    let _ = STARTUP.set(decision);
}

/// Whether the main menu offers the choice, and the mod running now.
pub fn offered() -> Option<Choice> {
    STARTUP.get().filter(|d| d.offered).map(|d| d.current)
}

/// Save `choice` and start the program again with it. Returns only on
/// failure.
pub fn switch_to(choice: Choice) -> std::io::Error {
    if offered().is_none() {
        return std::io::Error::other("no mod choice is offered");
    }
    let Some(path) = config_path() else {
        return std::io::Error::other("no configuration directory");
    };
    eprintln!("mod: switching to {}", choice.name());
    if let Err(error) = write_remembered(&path, choice) {
        return error;
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(error) => return error,
    };
    let mut command = std::process::Command::new(exe);
    // The profile this run set from the old choice must not outlive it.
    command
        .args(std::env::args_os().skip(1))
        .env_remove("OXIDE_HOUR_PROFILE")
        .env_remove("IRON_DUNES_PROFILE");
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.exec()
    }
    #[cfg(not(unix))]
    {
        match command.spawn() {
            Ok(_) => std::process::exit(0),
            Err(error) => error,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trips_and_keeps_other_lines() {
        assert_eq!(parse_config(""), None);
        assert_eq!(parse_config("Mod = ShockWave\n"), Some(Choice::ShockWave));
        assert_eq!(parse_config("a=1\nmod=stock\n"), Some(Choice::Stock));
        assert_eq!(parse_config("Mod = nonsense\n"), None);
        let text = render_config(
            "A = 1\nMod = Stock\nB = 2\nMod = Stock\n",
            Choice::ShockWave,
        );
        assert_eq!(text, "A = 1\nMod = ShockWave\nB = 2\n");
        assert_eq!(parse_config(&text), Some(Choice::ShockWave));
        assert_eq!(render_config("", Choice::Stock), "Mod = Stock\n");
    }

    #[test]
    fn config_file_is_written_and_read() {
        let dir = std::env::temp_dir().join(format!("iron-dunes-modchoice-{}", std::process::id()));
        let path = dir.join("nested").join(CONFIG_FILE);
        assert_eq!(read_remembered(&path), None);
        write_remembered(&path, Choice::Stock).unwrap();
        assert_eq!(read_remembered(&path), Some(Choice::Stock));
        write_remembered(&path, Choice::ShockWave).unwrap();
        assert_eq!(read_remembered(&path), Some(Choice::ShockWave));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn explicit_profile_and_missing_content_leave_the_environment() {
        let pack = Source::Pack("/x/game".into());
        for source in [Source::ModDir, pack.clone(), Source::None] {
            let d = plan(true, &source, Some(Choice::Stock));
            assert_eq!(d.plan, Plan::Leave);
            assert!(!d.offered);
        }
        let d = plan(false, &Source::None, Some(Choice::Stock));
        assert_eq!(d.plan, Plan::Leave);
        assert!(!d.offered);
    }

    #[test]
    fn remembered_choice_picks_the_profile() {
        let dir = Source::ModDir;
        let pack = Source::Pack("/x/game".into());
        assert_eq!(
            plan(false, &dir, Some(Choice::Stock)).plan,
            Plan::Profile("stock".into())
        );
        assert_eq!(
            plan(false, &dir, Some(Choice::ShockWave)).plan,
            Plan::Profile("shockwave".into())
        );
        assert_eq!(
            plan(false, &pack, Some(Choice::Stock)).plan,
            Plan::Profile("packstock:/x/game".into())
        );
        // The pack's main view is the mod.
        let d = plan(false, &pack, Some(Choice::ShockWave));
        assert_eq!(
            (d.plan, d.current, d.offered),
            (Plan::Leave, Choice::ShockWave, true)
        );
        // Nothing remembered: the mod, as before the menu existed.
        for source in [dir, pack] {
            let d = plan(false, &source, None);
            assert_eq!(
                (d.plan, d.current, d.offered),
                (Plan::Leave, Choice::ShockWave, true)
            );
        }
    }
}
