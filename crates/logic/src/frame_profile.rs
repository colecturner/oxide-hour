// Iron Dunes frame profiler: a diagnostic of where a slow logic frame's
// time goes. Original Rust implementation, 2026. GPL v3 or later with
// additional terms. See LICENSE.md.
//! With `OXIDE_HOUR_FRAME_PROFILE=MS` set, every logic frame that takes at
//! least MS milliseconds prints its phases and its costliest update modules
//! ("fp FRAME TOTAL_US phase=US ... | module=US xCOUNT ...") on stderr. It
//! only reads the clock; the simulation is unchanged.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::OnceLock;
use std::time::Instant;

fn threshold_us() -> Option<u128> {
    static T: OnceLock<Option<u128>> = OnceLock::new();
    *T.get_or_init(|| {
        oxide_hour_core::env::var("OXIDE_HOUR_FRAME_PROFILE")
            .ok()
            .and_then(|v| v.parse::<f64>().ok())
            .map(|ms| (ms * 1000.0) as u128)
    })
}

/// Whether the profiler is on.
pub fn enabled() -> bool {
    threshold_us().is_some()
}

#[derive(Default)]
struct State {
    started: Option<Instant>,
    mark: Option<Instant>,
    phases: Vec<(&'static str, u128)>,
    modules: HashMap<String, (u128, u32)>,
}

thread_local! {
    static STATE: RefCell<State> = RefCell::new(State::default());
}

/// The frame starts.
pub fn begin() {
    if !enabled() {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        s.started = Some(now);
        s.mark = Some(now);
        s.phases.clear();
        s.modules.clear();
    });
}

/// The phase `name` ends now.
pub fn phase(name: &'static str) {
    if !enabled() {
        return;
    }
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let now = Instant::now();
        if let Some(mark) = s.mark {
            s.phases.push((name, (now - mark).as_micros()));
        }
        s.mark = Some(now);
    });
}

/// One update module, named by `name()`, took `since.elapsed()`.
pub fn module(name: impl FnOnce() -> String, since: Instant) {
    let us = since.elapsed().as_micros();
    STATE.with(|s| {
        let mut s = s.borrow_mut();
        let entry = s.modules.entry(name()).or_insert((0, 0));
        entry.0 += us;
        entry.1 += 1;
    });
}

/// The frame ends: print it when it was slow.
pub fn end(frame: u32) {
    let Some(threshold) = threshold_us() else {
        return;
    };
    STATE.with(|s| {
        let s = s.borrow();
        let Some(started) = s.started else { return };
        let total = started.elapsed().as_micros();
        if total < threshold {
            return;
        }
        let mut line = format!("fp {frame} {total}");
        for (name, us) in &s.phases {
            line.push_str(&format!(" {name}={us}"));
        }
        let mut modules: Vec<_> = s.modules.iter().collect();
        modules.sort_by_key(|a| std::cmp::Reverse(a.1 .0));
        line.push_str(" |");
        for (name, (us, n)) in modules.into_iter().take(8) {
            line.push_str(&format!(" {name}={us}x{n}"));
        }
        eprintln!("{line}");
    });
}
