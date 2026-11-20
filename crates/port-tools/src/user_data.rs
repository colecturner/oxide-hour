//! The port's user-data directory (retail's `getPath_UserData`), and moving
//! a 1.0.0 one across.
//!
//! The directory holds `Options.ini`, `OxideHour.ini`, saves, replays and
//! crash reports: `OXIDE_HOUR_CONFIG_DIR`, else `$XDG_CONFIG_HOME/oxide-hour`,
//! else `%APPDATA%\oxide-hour` on Windows and `~/.config/oxide-hour`
//! elsewhere. Up to 1.0.0 the project was Iron Dunes and the directory was
//! `iron-dunes`, with the port's own settings in `IronDunes.ini`.
//! [`migrate_from_iron_dunes`] copies such a directory to the new place on
//! the first start, so nobody loses settings, saves or replays.

use std::io;
use std::path::{Path, PathBuf};

/// The directory's name under the platform's configuration root.
pub const DIR_NAME: &str = "oxide-hour";
/// Its name up to 1.0.0.
pub const OLD_DIR_NAME: &str = "iron-dunes";
/// The port's own settings file (mod choice, display mode).
pub const CONFIG_FILE: &str = "OxideHour.ini";
/// Its name up to 1.0.0.
pub const OLD_CONFIG_FILE: &str = "IronDunes.ini";

/// The user-data directory: `OXIDE_HOUR_CONFIG_DIR`, else the platform
/// default for [`DIR_NAME`].
pub fn user_data_dir() -> Option<PathBuf> {
    if let Some(dir) = oxide_hour_core::env::var_os("OXIDE_HOUR_CONFIG_DIR") {
        return Some(PathBuf::from(dir));
    }
    default_dir(DIR_NAME)
}

/// The platform default directory called `name`.
fn default_dir(name: &str) -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()) {
        return Some(PathBuf::from(dir).join(name));
    }
    #[cfg(windows)]
    {
        Some(PathBuf::from(std::env::var_os("APPDATA")?).join(name))
    }
    #[cfg(not(windows))]
    {
        Some(
            PathBuf::from(std::env::var_os("HOME")?)
                .join(".config")
                .join(name),
        )
    }
}

/// Run once at start. With no `OXIDE_HOUR_CONFIG_DIR`, a missing
/// `oxide-hour` directory and an existing `iron-dunes` one beside it, copies
/// the old directory across (the old one is left as it was, for a 1.0.0
/// build) and renames the copied `IronDunes.ini` to `OxideHour.ini`. With an
/// explicit directory holding only `IronDunes.ini`, copies that file to
/// `OxideHour.ini`. Returns a line to log when it did something.
pub fn migrate_from_iron_dunes() -> Option<String> {
    if let Some(dir) = oxide_hour_core::env::var_os("OXIDE_HOUR_CONFIG_DIR") {
        let dir = PathBuf::from(dir);
        return match copy_config_file(&dir) {
            Ok(true) => Some(format!(
                "settings: copied {OLD_CONFIG_FILE} to {CONFIG_FILE} in {}",
                dir.display()
            )),
            Ok(false) => None,
            Err(e) => Some(format!("settings: could not copy {OLD_CONFIG_FILE}: {e}")),
        };
    }
    let (old, new) = (default_dir(OLD_DIR_NAME)?, default_dir(DIR_NAME)?);
    match migrate(&old, &new) {
        Ok(true) => Some(format!(
            "settings: copied the Iron Dunes folder {} to {}",
            old.display(),
            new.display()
        )),
        Ok(false) => None,
        Err(e) => Some(format!(
            "settings: could not copy the Iron Dunes folder {} to {}: {e}",
            old.display(),
            new.display()
        )),
    }
}

/// Copies `old` to `new` when `new` does not exist and `old` is a
/// directory, then renames the copy's `IronDunes.ini`. True if it copied.
pub fn migrate(old: &Path, new: &Path) -> io::Result<bool> {
    if new.exists() || !old.is_dir() {
        return Ok(false);
    }
    // Copy into a sibling first, so a failed copy leaves no half directory
    // that a later start would take for a finished one.
    let mut part = new.as_os_str().to_owned();
    part.push(".part");
    let part = PathBuf::from(part);
    if part.exists() {
        std::fs::remove_dir_all(&part)?;
    }
    copy_dir(old, &part)?;
    let ini = part.join(OLD_CONFIG_FILE);
    if ini.is_file() && !part.join(CONFIG_FILE).exists() {
        std::fs::rename(&ini, part.join(CONFIG_FILE))?;
    }
    std::fs::rename(&part, new)?;
    Ok(true)
}

/// Copies `dir/IronDunes.ini` to `dir/OxideHour.ini` when only the old one
/// exists. True if it copied.
fn copy_config_file(dir: &Path) -> io::Result<bool> {
    let (old, new) = (dir.join(OLD_CONFIG_FILE), dir.join(CONFIG_FILE));
    if !old.is_file() || new.exists() {
        return Ok(false);
    }
    std::fs::copy(&old, &new)?;
    Ok(true)
}

/// Copies the directory tree `from` to `to` (files and directories only;
/// links are followed).
fn copy_dir(from: &Path, to: &Path) -> io::Result<()> {
    std::fs::create_dir_all(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        let (src, dst) = (entry.path(), to.join(entry.file_name()));
        if src.is_dir() {
            copy_dir(&src, &dst)?;
        } else {
            std::fs::copy(&src, &dst)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "oxide-hour-user-data-{name}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn an_iron_dunes_folder_is_copied_once_and_left_in_place() {
        let root = scratch("copy");
        let (old, new) = (root.join(OLD_DIR_NAME), root.join(DIR_NAME));
        std::fs::create_dir_all(old.join("Save")).unwrap();
        std::fs::create_dir_all(old.join("Replays")).unwrap();
        std::fs::write(old.join("Options.ini"), "Resolution = 1024 768\n").unwrap();
        std::fs::write(old.join(OLD_CONFIG_FILE), "Mod = ShockWave\n").unwrap();
        std::fs::write(old.join("Save").join("00000000.sav"), b"save").unwrap();
        std::fs::write(old.join("Replays").join("Last.rep"), b"rep").unwrap();

        assert!(migrate(&old, &new).unwrap());
        let read = |p: PathBuf| std::fs::read(p).unwrap();
        assert_eq!(read(new.join("Options.ini")), b"Resolution = 1024 768\n");
        assert_eq!(read(new.join(CONFIG_FILE)), b"Mod = ShockWave\n");
        assert!(!new.join(OLD_CONFIG_FILE).exists());
        assert_eq!(read(new.join("Save").join("00000000.sav")), b"save");
        assert_eq!(read(new.join("Replays").join("Last.rep")), b"rep");
        // The old folder stays whole for a 1.0.0 build.
        assert_eq!(read(old.join(OLD_CONFIG_FILE)), b"Mod = ShockWave\n");
        assert!(!root.join(format!("{DIR_NAME}.part")).exists());

        // A second start changes nothing, even after the user edits.
        std::fs::write(new.join("Options.ini"), "Resolution = 1920 1080\n").unwrap();
        assert!(!migrate(&old, &new).unwrap());
        assert_eq!(read(new.join("Options.ini")), b"Resolution = 1920 1080\n");
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn nothing_happens_without_an_old_folder() {
        let root = scratch("none");
        assert!(!migrate(&root.join(OLD_DIR_NAME), &root.join(DIR_NAME)).unwrap());
        assert!(!root.join(DIR_NAME).exists());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn an_explicit_folder_gets_a_copy_of_the_old_settings_file() {
        let dir = scratch("explicit");
        std::fs::write(dir.join(OLD_CONFIG_FILE), "Windowed = 1\n").unwrap();
        assert!(copy_config_file(&dir).unwrap());
        assert_eq!(
            std::fs::read(dir.join(CONFIG_FILE)).unwrap(),
            b"Windowed = 1\n"
        );
        assert!(dir.join(OLD_CONFIG_FILE).exists());
        assert!(!copy_config_file(&dir).unwrap());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
