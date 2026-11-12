//! Development tracing for replay divergence hunts, off unless set:
//!
//! - `IRON_DUNES_TRACE_OBJECT=id[,id...]` names the objects to trace (`0`
//!   traces every object);
//! - `IRON_DUNES_TRACE_FROM` / `IRON_DUNES_TRACE_UNTIL` bound the frames
//!   (inclusive; default every frame).
//!
//! Lines go to stderr as `T <frame> <id> <what>`, so one
//! `grep '^T '` collects them. Traced today: AI machine state before and
//! after each AI update (after only when it changed) and each path search
//! the pathfind queue runs (cells searched and the path's nodes).

use std::sync::OnceLock;

struct Config {
    ids: Vec<u32>,
    from: u32,
    until: u32,
}

fn config() -> Option<&'static Config> {
    static CONFIG: OnceLock<Option<Config>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let ids: Vec<u32> = std::env::var("IRON_DUNES_TRACE_OBJECT")
                .ok()?
                .split(',')
                .filter_map(|v| v.trim().parse().ok())
                .collect();
            if ids.is_empty() {
                return None;
            }
            let frame = |name: &str, default: u32| {
                std::env::var(name)
                    .ok()
                    .and_then(|v| v.parse().ok())
                    .unwrap_or(default)
            };
            Some(Config {
                ids,
                from: frame("IRON_DUNES_TRACE_FROM", 0),
                until: frame("IRON_DUNES_TRACE_UNTIL", u32::MAX),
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
