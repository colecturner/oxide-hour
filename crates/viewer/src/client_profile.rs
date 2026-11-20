// Oxide Hour client profiler: where the logic thread's client frame time
// goes. Original Rust implementation, 2026. GPL v3 or later with
// additional terms. See LICENSE.md.
//! With `OXIDE_HOUR_CLIENT_PROFILE` set, the scene's step and draw time
//! their phases (fog, animation, particles and FX, trees...), which
//! `draw-check` prints per frame ("cp FRAME logic=US snapshot=US
//! phase=US ...") and sums up at the end. It only reads the clock.

use std::cell::RefCell;
use std::sync::OnceLock;
use std::time::Instant;

/// Whether the profiler is on.
pub(crate) fn enabled() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| oxide_hour_core::env::var_os("OXIDE_HOUR_CLIENT_PROFILE").is_some())
}

/// The phase's start, and the phases timed since last taken.
type Phases = (Option<Instant>, Vec<(&'static str, u128)>);

thread_local! {
    static PHASES: RefCell<Phases> = const { RefCell::new((None, Vec::new())) };
}

/// Starts timing phases from now.
pub(crate) fn mark() {
    if !enabled() {
        return;
    }
    PHASES.with(|p| p.borrow_mut().0 = Some(Instant::now()));
}

/// The phase `name` ends now; the next starts.
pub(crate) fn phase(name: &'static str) {
    if !enabled() {
        return;
    }
    PHASES.with(|p| {
        let mut p = p.borrow_mut();
        let now = Instant::now();
        if let Some(mark) = p.0 {
            p.1.push((name, (now - mark).as_micros()));
        }
        p.0 = Some(now);
    });
}

/// The phases timed since last taken.
pub(crate) fn take() -> Vec<(&'static str, u128)> {
    PHASES.with(|p| std::mem::take(&mut p.borrow_mut().1))
}

/// Per-phase totals, maxima and frame times over a run.
#[derive(Default)]
pub(crate) struct Summary {
    frames: u64,
    logic: Vec<u128>,
    client: Vec<u128>,
    phases: Vec<(&'static str, u128, u128)>,
}

impl Summary {
    pub(crate) fn add(&mut self, logic: u128, client: u128, phases: &[(&'static str, u128)]) {
        self.frames += 1;
        self.logic.push(logic);
        self.client.push(client);
        for &(name, us) in phases {
            match self.phases.iter_mut().find(|p| p.0 == name) {
                Some(p) => {
                    p.1 += us;
                    p.2 = p.2.max(us);
                }
                None => self.phases.push((name, us, us)),
            }
        }
    }

    pub(crate) fn report(&self) -> String {
        fn stats(v: &[u128]) -> String {
            if v.is_empty() {
                return "-".to_owned();
            }
            let mut s = v.to_vec();
            s.sort_unstable();
            let mean = s.iter().sum::<u128>() as f64 / s.len() as f64;
            let p99 = s[(s.len() * 99 / 100).min(s.len() - 1)];
            format!(
                "mean {:.2} p99 {:.2} max {:.2} ms",
                mean / 1000.0,
                p99 as f64 / 1000.0,
                *s.last().expect("not empty") as f64 / 1000.0
            )
        }
        let mut out = format!(
            "client-profile: {} frames; logic {}; client {}\n",
            self.frames,
            stats(&self.logic),
            stats(&self.client)
        );
        let mut phases = self.phases.clone();
        phases.sort_by_key(|a| std::cmp::Reverse(a.1));
        for (name, total, max) in phases {
            out.push_str(&format!(
                "  {name}: mean {:.3} max {:.2} ms\n",
                total as f64 / 1000.0 / self.frames.max(1) as f64,
                max as f64 / 1000.0
            ));
        }
        out
    }
}
