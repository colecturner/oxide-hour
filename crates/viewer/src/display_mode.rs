// Oxide Hour display mode: fullscreen or windowed, remembered between runs.
// Original Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Retail Zero Hour runs fullscreen unless started with `-win`. The game
//! here starts in borderless fullscreen on its monitor (covering the
//! taskbar) unless one of these asks for a window, first match winning:
//!
//! 1. `-win` or `--windowed` on the command line (retail's flag), or
//!    `--fullscreen` for the opposite;
//! 2. `OXIDE_HOUR_WINDOWED` (`1`/`yes`/`true` windowed, `0`/`no`/`false`
//!    fullscreen);
//! 3. the last choice made with Alt+Enter, kept as `Windowed` in the
//!    port's own `OxideHour.ini` beside `Options.ini`.
//!
//! Scripted and fixed-size runs (`--size`, `--shell-script`,
//! `--game-script`, the LAN autotest) always use a window.

use std::path::Path;

/// The environment variable [`windowed_at_startup`] reads; the flags set it.
pub const ENV: &str = "OXIDE_HOUR_WINDOWED";
const KEY: &str = "Windowed";

/// Remove `-win`/`--windowed`/`--fullscreen` from `args`, exporting the
/// choice as [`ENV`]. Call it before any thread starts.
pub fn strip(args: Vec<String>) -> Vec<String> {
    let mut kept = Vec::with_capacity(args.len());
    for arg in args {
        match arg.as_str() {
            "-win" | "--windowed" => std::env::set_var(ENV, "1"),
            "--fullscreen" => std::env::set_var(ENV, "0"),
            _ => kept.push(arg),
        }
    }
    kept
}

/// A yes/no value as the environment and the ini spell it.
fn parse_bool(value: &str) -> Option<bool> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "yes" | "true" | "on" => Some(true),
        "0" | "no" | "false" | "off" => Some(false),
        _ => None,
    }
}

/// Whether to start windowed: the environment's choice (the flags export
/// theirs there), else the remembered one, else fullscreen.
pub fn decide(env: Option<&str>, remembered: Option<bool>) -> bool {
    env.and_then(parse_bool).or(remembered).unwrap_or(false)
}

/// [`decide`] for this run.
pub fn windowed_at_startup() -> bool {
    let env = oxide_hour_core::env::var(ENV).ok();
    let remembered = crate::mod_choice::config_path().and_then(|p| read_remembered(&p));
    decide(env.as_deref(), remembered)
}

/// The remembered choice in a config file's text.
pub fn parse_config(text: &str) -> Option<bool> {
    text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        if key.trim().eq_ignore_ascii_case(KEY) {
            parse_bool(value)
        } else {
            None
        }
    })
}

/// `text` with the choice set, its other lines kept.
pub fn render_config(text: &str, windowed: bool) -> String {
    let value = format!("{KEY} = {}\n", if windowed { "Yes" } else { "No" });
    let mut out = String::new();
    let mut done = false;
    for line in text.lines() {
        let is_key = line
            .split_once('=')
            .is_some_and(|(key, _)| key.trim().eq_ignore_ascii_case(KEY));
        if is_key {
            if !done {
                out.push_str(&value);
                done = true;
            }
        } else {
            out.push_str(line);
            out.push('\n');
        }
    }
    if !done {
        out.push_str(&value);
    }
    out
}

pub fn read_remembered(path: &Path) -> Option<bool> {
    parse_config(&std::fs::read_to_string(path).ok()?)
}

pub fn write_remembered(path: &Path, windowed: bool) -> std::io::Result<()> {
    let old = std::fs::read_to_string(path).unwrap_or_default();
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, render_config(&old, windowed))
}

/// Keep the choice made at run time for the next start. The environment
/// variable is cleared so a later decision in this process sees it too.
pub fn remember(windowed: bool) {
    std::env::remove_var(ENV);
    if let Some(old) = oxide_hour_core::env::old_name(ENV) {
        std::env::remove_var(old);
    }
    if let Some(path) = crate::mod_choice::config_path() {
        if let Err(e) = write_remembered(&path, windowed) {
            eprintln!("display: could not save the display mode: {e}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fullscreen_unless_something_asks_for_a_window() {
        assert!(!decide(None, None));
        assert!(decide(None, Some(true)));
        assert!(!decide(None, Some(false)));
        // The environment (and so the flags) wins over the remembered one.
        assert!(decide(Some("1"), Some(false)));
        assert!(!decide(Some("0"), Some(true)));
        assert!(decide(Some("yes"), None));
        // A value it cannot read falls back to the remembered one.
        assert!(decide(Some("maybe"), Some(true)));
        assert!(!decide(Some(""), None));
    }

    #[test]
    fn the_flags_export_the_choice() {
        // Only this test touches the variable.
        std::env::remove_var(ENV);
        let kept = strip(vec![
            "play".into(),
            "-win".into(),
            "--map".into(),
            "x".into(),
        ]);
        assert_eq!(kept, ["play", "--map", "x"]);
        assert_eq!(oxide_hour_core::env::var(ENV).as_deref(), Ok("1"));
        let kept = strip(vec!["--fullscreen".into()]);
        assert!(kept.is_empty());
        assert_eq!(oxide_hour_core::env::var(ENV).as_deref(), Ok("0"));
        std::env::remove_var(ENV);
    }

    #[test]
    fn the_ini_keeps_its_other_lines() {
        let text = "Mod = ShockWave\nwindowed = no\n";
        assert_eq!(parse_config(text), Some(false));
        let out = render_config(text, true);
        assert_eq!(out, "Mod = ShockWave\nWindowed = Yes\n");
        assert_eq!(parse_config(&out), Some(true));
        assert_eq!(render_config("", false), "Windowed = No\n");
        assert_eq!(parse_config("Mod = Stock\n"), None);
    }
}
