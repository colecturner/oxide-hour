//! Development tracing for replay divergence hunts, off unless set:
//!
//! - `OXIDE_HOUR_TRACE_OBJECT=id[,id...]` names the objects to trace (`0`
//!   traces every object);
//! - `OXIDE_HOUR_TRACE_FROM` / `OXIDE_HOUR_TRACE_UNTIL` bound the frames
//!   (inclusive; default every frame);
//! - `OXIDE_HOUR_TRACE_SCRIPTS=1` also prints each script action executed
//!   in those frames (`T <frame> 0 script <action> <parameters>`), each
//!   script whose true actions run (`run <name>`), each team generic script
//!   tried (`generic`) and each sequential script looked at (`seq`).
//!
//! Lines go to stderr as `T <frame> <id> <what>`, so one
//! `grep '^T '` collects them. Traced today: AI machine state before and
//! after each AI update (after only when it changed) and each path search
//! the pathfind queue runs (cells searched and the path's nodes).

use std::sync::OnceLock;

struct Config {
    ids: Vec<u32>,
    scripts: bool,
    from: u32,
    until: u32,
}

fn config() -> Option<&'static Config> {
    static CONFIG: OnceLock<Option<Config>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let ids: Vec<u32> = oxide_hour_core::env::var("OXIDE_HOUR_TRACE_OBJECT")
                .unwrap_or_default()
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            let scripts =
                oxide_hour_core::env::var("OXIDE_HOUR_TRACE_SCRIPTS").is_ok_and(|v| v == "1");
            if ids.is_empty() && !scripts {
                return None;
            }
            let frame = |name: &str, default: u32| {
                oxide_hour_core::env::var(name)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(default)
            };
            Some(Config {
                ids,
                scripts,
                from: frame("OXIDE_HOUR_TRACE_FROM", 0),
                until: frame("OXIDE_HOUR_TRACE_UNTIL", u32::MAX),
            })
        })
        .as_ref()
}

/// Whether any tracing is on.
pub fn enabled() -> bool {
    config().is_some()
}

/// Whether object `id` is traced on `frame`.
pub fn wants(frame: u32, id: u32) -> bool {
    config().is_some_and(|c| {
        frame >= c.from && frame <= c.until && (c.ids.contains(&id) || c.ids.contains(&0))
    })
}

/// Whether script actions executed on `frame` are traced.
pub fn wants_scripts(frame: u32) -> bool {
    config().is_some_and(|c| c.scripts && frame >= c.from && frame <= c.until)
}

/// Print one trace line for object `id` on `frame` if it is traced.
#[macro_export]
macro_rules! trace_obj {
    ($frame:expr, $id:expr, $($arg:tt)*) => {{
        let (frame, id): (u32, u32) = ($frame, $id);
        if $crate::trace::wants(frame, id) {
            eprintln!("T {} {} {}", frame, id, format_args!($($arg)*));
        }
    }};
}
