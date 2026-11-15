//! A simulated network link for impairment tests: one-way delay, jitter
//! (which reorders packets), independent random loss, periodic outages and
//! bursts at random intervals, applied to received packets through an
//! [`IncomingFilter`](crate::connection_manager::IncomingFilter).
//!
//! The link reads time from a caller-supplied clock in milliseconds (the
//! same clock the caller hands `Network::update`), so it works on a fake
//! clock as well as on a real one. Not used in play.

use std::sync::Arc;

use crate::connection_manager::IncomingFilter;
use crate::transport::TransportMessage;

/// One direction of a simulated link, applied at the receiver.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct LinkSpec {
    /// One-way delay, milliseconds.
    pub delay_ms: u64,
    /// Extra uniform delay `0..=jitter_ms`, milliseconds.
    pub jitter_ms: u64,
    /// Independent loss probability, per mille.
    pub loss_permille: u32,
    /// `(period, length)`: every `period` ms, drop everything for `length`
    /// ms.
    pub outage: Option<(u64, u64)>,
    /// Outages at random intervals ([`BurstSchedule`]): drop everything for
    /// `length_ms`, with a uniform `min_gap_ms..=max_gap_ms` between the end
    /// of one burst and the start of the next (and before the first).
    pub bursts: Option<Bursts>,
}

/// [`LinkSpec::bursts`]: outages at seeded random intervals.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bursts {
    pub min_gap_ms: u64,
    pub max_gap_ms: u64,
    pub length_ms: u64,
}

/// The burst times of one link: a seeded schedule that depends only on the
/// clock, not on when or how often it is asked, so a run can be repeated.
#[derive(Clone, Debug)]
pub struct BurstSchedule {
    bursts: Bursts,
    rng: u64,
    /// The start of the current or next burst.
    start: Option<u64>,
}

impl BurstSchedule {
    pub fn new(bursts: Bursts, seed: u64) -> Self {
        Self {
            bursts,
            rng: (seed ^ 0x9E37_79B9_7F4A_7C15) | 1,
            start: None,
        }
    }

    fn gap(&mut self) -> u64 {
        let span = self
            .bursts
            .max_gap_ms
            .saturating_sub(self.bursts.min_gap_ms)
            + 1;
        self.bursts.min_gap_ms + xorshift(&mut self.rng) % span
    }

    /// Whether a burst covers `now` (ms). Times must not go backwards.
    pub fn active(&mut self, now: u64) -> bool {
        let start = match self.start {
            Some(start) => start,
            None => {
                let first = self.gap();
                *self.start.insert(first)
            }
        };
        let mut start = start;
        while now >= start + self.bursts.length_ms {
            start += self.bursts.length_ms + self.gap();
        }
        self.start = Some(start);
        now >= start
    }
}

/// xorshift64*, the top 53 bits.
fn xorshift(rng: &mut u64) -> u64 {
    *rng ^= *rng >> 12;
    *rng ^= *rng << 25;
    *rng ^= *rng >> 27;
    rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
}

impl LinkSpec {
    /// A lossless link with a fixed delay.
    pub const fn clean(delay_ms: u64) -> Self {
        Self {
            delay_ms,
            jitter_ms: 0,
            loss_permille: 0,
            outage: None,
            bursts: None,
        }
    }
}

/// A clock in milliseconds.
pub type LinkClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The filter that runs `spec` on received packets, with a deterministic
/// random stream from `seed`.
pub fn link_filter(spec: LinkSpec, clock: LinkClock, seed: u64) -> IncomingFilter {
    let mut rng = seed | 1;
    let mut next = move || xorshift(&mut rng);
    let mut bursts = spec.bursts.map(|b| BurstSchedule::new(b, seed));
    let mut queue: Vec<(u64, u64, TransportMessage)> = Vec::new();
    let mut seq = 0u64;
    Box::new(move |incoming: Vec<TransportMessage>| {
        let now = clock();
        for message in incoming {
            if let Some((period, len)) = spec.outage {
                if period > 0 && now % period < len {
                    continue;
                }
            }
            if bursts.as_mut().is_some_and(|b| b.active(now)) {
                continue;
            }
            if (next() % 1000) < u64::from(spec.loss_permille) {
                continue;
            }
            let jitter = if spec.jitter_ms > 0 {
                next() % (spec.jitter_ms + 1)
            } else {
                0
            };
            seq += 1;
            queue.push((now + spec.delay_ms + jitter, seq, message));
        }
        queue.sort_by_key(|&(at, seq, _)| (at, seq));
        let due = queue.iter().take_while(|(at, _, _)| *at <= now).count();
        queue.drain(..due).map(|(_, _, m)| m).collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIFI: Bursts = Bursts {
        min_gap_ms: 30_000,
        max_gap_ms: 90_000,
        length_ms: 300,
    };

    /// The bursts as (start, end) over `0..until`, sampling every `step` ms.
    fn bursts(seed: u64, until: u64, step: u64) -> Vec<(u64, u64)> {
        let mut schedule = BurstSchedule::new(WIFI, seed);
        let mut out: Vec<(u64, u64)> = Vec::new();
        let mut on: Option<u64> = None;
        let mut t = 0;
        while t < until {
            match (schedule.active(t), on) {
                (true, None) => on = Some(t),
                (false, Some(start)) => {
                    out.push((start, t));
                    on = None;
                }
                _ => {}
            }
            t += step;
        }
        out
    }

    #[test]
    fn bursts_come_at_random_gaps_of_the_given_range() {
        let seen = bursts(7, 3_600_000, 1);
        // An hour of 30-90 s gaps.
        assert!((39..=120).contains(&seen.len()), "{}", seen.len());
        let mut previous_end = 0;
        for &(start, end) in &seen {
            assert_eq!(end - start, 300);
            let gap = start - previous_end;
            assert!((30_000..=90_000).contains(&gap), "gap {gap}");
            previous_end = end;
        }
        // The gaps are not all the same.
        let first_gap = seen[0].0;
        assert!(seen.windows(2).any(|w| w[1].0 - w[0].1 != first_gap));
    }

    #[test]
    fn the_schedule_depends_only_on_the_seed_and_the_clock() {
        let fine = bursts(7, 1_000_000, 1);
        // Asking rarely (every 50 ms) sees the same bursts, to the sample.
        let coarse = bursts(7, 1_000_000, 50);
        assert_eq!(fine.len(), coarse.len());
        for (a, b) in fine.iter().zip(&coarse) {
            assert!(b.0 >= a.0 && b.0 - a.0 < 50, "{a:?} {b:?}");
        }
        assert_ne!(fine, bursts(8, 1_000_000, 1));
    }

    #[test]
    fn a_link_drops_everything_during_a_burst() {
        let now = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let clock_now = Arc::clone(&now);
        let clock: LinkClock =
            Arc::new(move || clock_now.load(std::sync::atomic::Ordering::SeqCst));
        let spec = LinkSpec {
            bursts: Some(WIFI),
            ..LinkSpec::clean(0)
        };
        let mut filter = link_filter(spec, clock, 3);
        let mut schedule = BurstSchedule::new(WIFI, 3);
        let message = || TransportMessage {
            data: vec![1],
            addr: 0,
            port: 0,
        };
        let (mut dropped, mut passed) = (0, 0);
        for t in (0..600_000).step_by(10) {
            now.store(t, std::sync::atomic::Ordering::SeqCst);
            let got = filter(vec![message()]).len();
            if schedule.active(t) {
                assert_eq!(got, 0, "a packet crossed a burst at {t}");
                dropped += 1;
            } else {
                assert_eq!(got, 1, "a packet was lost at {t}");
                passed += 1;
            }
        }
        assert!(dropped > 0 && passed > dropped);
    }
}
