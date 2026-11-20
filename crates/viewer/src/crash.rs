//! Crash reports: a panic on any thread writes a report file (the release,
//! the build, the platform, the command line, the panic and its backtrace)
//! under the user's configuration directory's `crashes` folder, and tells
//! the console where it is. The game's window says so too
//! ([`last_report`]). Not in retail, whose crashes go to its own
//! `ReleaseCrashInfo.txt`.
//!
//! On Windows, a program started from Explorer owns its console, which
//! closes the moment the program ends; [`pause_if_own_console`] keeps it
//! open on a failure so the message can be read.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

static LAST_REPORT: Mutex<Option<PathBuf>> = Mutex::new(None);
/// The release [`install`] was given, for [`write_stop_report`].
static VERSION: Mutex<&str> = Mutex::new("");

/// The report the latest panic wrote, if any.
pub fn last_report() -> Option<PathBuf> {
    LAST_REPORT.lock().ok().and_then(|r| r.clone())
}

/// Where reports go: `crashes` beside `Options.ini` (the user's
/// configuration directory), else the temporary directory.
pub fn report_dir() -> PathBuf {
    crate::menus::options_path()
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(std::env::temp_dir)
        .join("crashes")
}

/// The civil date and time (UTC) of `secs` since 1970, as
/// `YYYY-MM-DD HH:MM:SS` (Howard Hinnant's days-to-civil).
pub fn utc_time(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rem = secs % 86_400;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        rem / 3600,
        rem / 60 % 60,
        rem % 60
    )
}

/// The parts of a report.
pub struct Report<'a> {
    pub version: &'a str,
    pub build: &'a str,
    pub time: &'a str,
    pub thread: &'a str,
    pub message: &'a str,
    pub location: &'a str,
    pub args: &'a [String],
    pub settings: &'a [(String, String)],
    pub backtrace: &'a str,
}

/// A report's text.
pub fn report_text(r: &Report<'_>) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Iron Dunes crash report");
    let _ = writeln!(s, "version: iron-dunes {}", r.version);
    let _ = writeln!(s, "build: {}", r.build);
    let _ = writeln!(
        s,
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(s, "time (UTC): {}", r.time);
    let _ = writeln!(s, "command line: {}", r.args.join(" "));
    for (key, value) in r.settings {
        let _ = writeln!(s, "{key}={value}");
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "thread '{}' panicked at {}:", r.thread, r.location);
    let _ = writeln!(s, "{}", r.message);
    let _ = writeln!(s);
    let _ = writeln!(s, "backtrace:");
    let _ = writeln!(s, "{}", r.backtrace);
    s
}

/// The panic's message, whatever its payload.
fn payload_message(info: &std::panic::PanicHookInfo<'_>) -> String {
    let payload = info.payload();
    if let Some(s) = payload.downcast_ref::<&str>() {
        (*s).to_owned()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "(a panic with no message)".to_owned()
    }
}

/// Writes the report for `info` and returns its path.
fn write_report(version: &str, info: &std::panic::PanicHookInfo<'_>) -> Option<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let thread = std::thread::current();
    let settings: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            k.starts_with(oxide_hour_core::env::PREFIX)
                || k.starts_with(oxide_hour_core::env::OLD_PREFIX)
        })
        .collect();
    let args: Vec<String> = std::env::args().collect();
    let location = info
        .location()
        .map_or_else(|| "an unknown place".to_owned(), |l| l.to_string());
    let backtrace = std::backtrace::Backtrace::force_capture().to_string();
    let text = report_text(&Report {
        version,
        build: &oxide_hour_tools::lan_game::build_identity(),
        time: &utc_time(secs),
        thread: thread.name().unwrap_or("unnamed"),
        message: &payload_message(info),
        location: &location,
        args: &args,
        settings: &settings,
        backtrace: &backtrace,
    });
    let dir = report_dir();
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("crash-{secs}-{}.txt", std::process::id()));
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Installs the hook: the standard panic message first, then the report
/// and a line saying where it is. Call once, first thing in `main`.
pub fn install(version: &'static str) {
    if let Ok(mut v) = VERSION.lock() {
        *v = version;
    }
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default(info);
        // A second panic while reporting must not recurse into the report.
        if LAST_REPORT.is_poisoned() {
            return;
        }
        match write_report(version, info) {
            Some(path) => {
                eprintln!(
                    "Iron Dunes crashed. A crash report was written to {}; please send it \
                     with a few words on what you were doing.",
                    path.display()
                );
                if let Ok(mut last) = LAST_REPORT.lock() {
                    *last = Some(path);
                }
            }
            None => eprintln!(
                "Iron Dunes crashed, and its crash report could not be written to {}.",
                report_dir().display()
            ),
        }
    }));
}

/// A stop report's text: like a crash report, but for a game whose logic
/// stopped with an error (a behaviour the port has not ported, or a
/// failure it reports instead of guessing), so no backtrace. `replay` is
/// where the game's replay is kept, the other thing worth sending.
pub fn stop_report_text(r: &Report<'_>, frame: u32, replay: &Path) -> String {
    let mut s = String::new();
    let _ = writeln!(s, "Iron Dunes stop report");
    let _ = writeln!(s, "version: iron-dunes {}", r.version);
    let _ = writeln!(s, "build: {}", r.build);
    let _ = writeln!(
        s,
        "platform: {} {}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    let _ = writeln!(s, "time (UTC): {}", r.time);
    let _ = writeln!(s, "command line: {}", r.args.join(" "));
    for (key, value) in r.settings {
        let _ = writeln!(s, "{key}={value}");
    }
    let _ = writeln!(s);
    let _ = writeln!(s, "the game logic stopped at frame {frame}:");
    let _ = writeln!(s, "{}", r.message);
    let _ = writeln!(s);
    let _ = writeln!(
        s,
        "The game's replay is {} (copy it before the next game replaces it).",
        replay.display()
    );
    s
}

/// Writes a stop report (see [`stop_report_text`]) for a game whose logic
/// stopped at `frame` with `message`, and returns its path. Every player
/// of a LAN game stops at the same frame, so each writes one.
pub fn write_stop_report(message: &str, frame: u32) -> Option<PathBuf> {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let settings: Vec<(String, String)> = std::env::vars()
        .filter(|(k, _)| {
            k.starts_with(oxide_hour_core::env::PREFIX)
                || k.starts_with(oxide_hour_core::env::OLD_PREFIX)
        })
        .collect();
    let args: Vec<String> = std::env::args().collect();
    let version = VERSION.lock().map_or("", |v| *v);
    let dir = report_dir();
    let replay = dir
        .parent()
        .map_or_else(std::env::temp_dir, Path::to_path_buf)
        .join("Replays")
        .join("LastReplay.rep");
    let text = stop_report_text(
        &Report {
            version,
            build: &oxide_hour_tools::lan_game::build_identity(),
            time: &utc_time(secs),
            thread: "logic",
            message,
            location: "",
            args: &args,
            settings: &settings,
            backtrace: "",
        },
        frame,
        &replay,
    );
    std::fs::create_dir_all(&dir).ok()?;
    let path = dir.join(format!("stop-{secs}-{}.txt", std::process::id()));
    std::fs::write(&path, text).ok()?;
    Some(path)
}

/// Whether a Windows console was opened for this program alone (started
/// from Explorer), judged without `unsafe` (the workspace forbids it):
/// cmd.exe always sets `PROMPT`, a program Explorer starts has none, and
/// a console means standard input is a terminal. PowerShell sets no
/// `PROMPT` either; it then waits for an Enter it need not have.
#[cfg_attr(not(windows), allow(dead_code))]
pub fn own_console(prompt_set: bool, stdin_terminal: bool) -> bool {
    !prompt_set && stdin_terminal
}

/// On Windows, when the program has its own console (see
/// [`own_console`]), wait for Enter so the console does not close before
/// its last lines are read. Elsewhere, nothing.
pub fn pause_if_own_console() {
    #[cfg(windows)]
    {
        use std::io::IsTerminal;
        if own_console(
            std::env::var_os("PROMPT").is_some(),
            std::io::stdin().is_terminal(),
        ) {
            eprintln!("Press Enter to close this window.");
            let mut line = String::new();
            let _ = std::io::stdin().read_line(&mut line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_console_no_shell_opened_waits() {
        assert!(own_console(false, true));
        assert!(!own_console(true, true));
        assert!(!own_console(false, false));
    }

    #[test]
    fn utc_times_are_civil_dates() {
        assert_eq!(utc_time(0), "1970-01-01 00:00:00");
        assert_eq!(utc_time(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(utc_time(1_795_000_000), "2026-11-18 11:06:40");
    }

    #[test]
    fn a_report_names_the_build_the_panic_and_the_settings() {
        let args = vec!["iron-dunes".to_owned(), "play".to_owned()];
        let settings = vec![("OXIDE_HOUR_PROFILE".to_owned(), "stock".to_owned())];
        let text = report_text(&Report {
            version: "0.1.0+abc",
            build: "iron-dunes 0.1.0 abc sim1 simsrc-0",
            time: "2026-11-18 07:06:40",
            thread: "logic",
            message: "index out of bounds",
            location: "crates/logic/src/x.rs:1:2",
            args: &args,
            settings: &settings,
            backtrace: "0: main",
        });
        assert!(text.contains("version: iron-dunes 0.1.0+abc\n"), "{text}");
        assert!(text.contains("build: iron-dunes 0.1.0 abc sim1 simsrc-0\n"));
        assert!(text.contains("command line: iron-dunes play\n"));
        assert!(text.contains("OXIDE_HOUR_PROFILE=stock\n"));
        assert!(text.contains(
            "thread 'logic' panicked at crates/logic/src/x.rs:1:2:\nindex out of bounds\n"
        ));
        assert!(text.ends_with("backtrace:\n0: main\n"));
    }

    #[test]
    fn a_stop_report_names_the_build_the_frame_the_error_and_the_replay() {
        let args = vec!["iron-dunes".to_owned()];
        let text = stop_report_text(
            &Report {
                version: "1.0.0+abc",
                build: "iron-dunes 1.0.0 abc sim1 simsrc-0",
                time: "2026-11-20 07:06:40",
                thread: "logic",
                message: "error: X's update is not ported",
                location: "",
                args: &args,
                settings: &[],
                backtrace: "",
            },
            1234,
            Path::new("cfg/Replays/LastReplay.rep"),
        );
        assert!(text.starts_with("Iron Dunes stop report\nversion: iron-dunes 1.0.0+abc\n"));
        assert!(text
            .contains("the game logic stopped at frame 1234:\nerror: X's update is not ported\n"));
        assert!(text.contains("cfg/Replays/LastReplay.rep"), "{text}");
    }
}
