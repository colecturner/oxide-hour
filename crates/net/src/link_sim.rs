//! A simulated network link for impairment tests: one-way delay, jitter
//! (which reorders packets), independent random loss, duplication, extra
//! reordering, a bandwidth cap with a bounded queue, periodic outages and
//! bursts at random intervals, applied to received packets through an
//! [`IncomingFilter`](crate::connection_manager::IncomingFilter).
//!
//! Each sender's packets cross their own link: a receiver keeps, per source
//! address, its own random stream (seeded from the filter's seed and the
//! source), its own bandwidth queue and its own burst schedule, so what
//! happens to one peer's packets does not depend on how they interleave with
//! another's. [`link_filter_by_source`] gives some sources a different
//! [`LinkSpec`] (one slow peer among fast ones).
//!
//! The link reads time from a caller-supplied clock in milliseconds (the
//! same clock the caller hands `Network::update`), so it works on a fake
//! clock as well as on a real one. Not used in play.

use std::collections::HashMap;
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
    /// Independent duplication probability, per mille: the copy crosses
    /// with its own jitter.
    pub duplicate_permille: u32,
    /// Probability, per mille, that a packet is held back a further
    /// `reorder_ms`, so later ones overtake it.
    pub reorder_permille: u32,
    /// [`LinkSpec::reorder_permille`]'s extra delay, milliseconds.
    pub reorder_ms: u64,
    /// The link's bandwidth in kilobits per second (0: unlimited). A packet
    /// waits for the ones before it to be serialised; one that would wait
    /// longer than [`LinkSpec::queue_ms`] is dropped (a full router queue).
    pub bandwidth_kbps: u32,
    /// The longest wait in the bandwidth queue, milliseconds (0: 500).
    pub queue_ms: u64,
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
            duplicate_permille: 0,
            reorder_permille: 0,
            reorder_ms: 0,
            bandwidth_kbps: 0,
            queue_ms: 0,
        }
    }

    /// A wired home LAN: 1 ms, up to 1 ms of jitter, 0.1 % loss.
    pub const LAN: LinkSpec = LinkSpec {
        jitter_ms: 1,
        loss_permille: 1,
        ..LinkSpec::clean(1)
    };

    /// A VPN between two homes (Tailscale, ZeroTier): 40 ms one way (an
    /// 80 ms round trip) with up to 30 ms of jitter, 1 % loss, rare
    /// duplicates and reordering, and a 1 Mbit/s uplink.
    pub const VPN: LinkSpec = LinkSpec {
        delay_ms: 40,
        jitter_ms: 30,
        loss_permille: 10,
        duplicate_permille: 2,
        reorder_permille: 5,
        reorder_ms: 40,
        bandwidth_kbps: 1000,
        ..LinkSpec::clean(0)
    };

    /// A bad path: 75 ms one way with 60 ms of jitter, 4 % loss, 1 %
    /// duplicates, 2 % held back 100 ms, a 256 kbit/s uplink and 600 ms
    /// dropouts every 10 to 30 s.
    pub const BAD: LinkSpec = LinkSpec {
        delay_ms: 75,
        jitter_ms: 60,
        loss_permille: 40,
        duplicate_permille: 10,
        reorder_permille: 20,
        reorder_ms: 100,
        bandwidth_kbps: 256,
        bursts: Some(Bursts {
            min_gap_ms: 10_000,
            max_gap_ms: 30_000,
            length_ms: 600,
        }),
        ..LinkSpec::clean(0)
    };

    /// The named presets: `lan`, `vpn` and `bad`.
    pub fn preset(name: &str) -> Option<LinkSpec> {
        match name {
            "lan" => Some(Self::LAN),
            "vpn" => Some(Self::VPN),
            "bad" => Some(Self::BAD),
            _ => None,
        }
    }
}

/// A clock in milliseconds.
pub type LinkClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The filter that runs `spec` on received packets, with a deterministic
/// random stream per source from `seed`.
pub fn link_filter(spec: LinkSpec, clock: LinkClock, seed: u64) -> IncomingFilter {
    link_filter_by_source(spec, Vec::new(), clock, seed)
}

/// One source's link state at a receiver.
struct SourceLink {
    spec: LinkSpec,
    rng: u64,
    bursts: Option<BurstSchedule>,
    /// When the bandwidth queue is next free, milliseconds.
    busy_until: u64,
}

/// A source's seed: `seed` mixed with its address and port.
fn source_seed(seed: u64, addr: u32, port: u16) -> u64 {
    let mut x =
        seed ^ (u64::from(addr) << 16 | u64::from(port)).wrapping_mul(0x9E37_79B9_7F4A_7C15);
    x ^= x >> 31;
    x.wrapping_mul(0xBF58_476D_1CE4_E5B9) | 1
}

/// [`link_filter`] with `overrides`: packets from `(addr, port)` cross that
/// spec instead of `spec`.
pub fn link_filter_by_source(
    spec: LinkSpec,
    overrides: Vec<((u32, u16), LinkSpec)>,
    clock: LinkClock,
    seed: u64,
) -> IncomingFilter {
    let mut links: HashMap<(u32, u16), SourceLink> = HashMap::new();
    let mut queue: Vec<(u64, u64, TransportMessage)> = Vec::new();
    let mut seq = 0u64;
    Box::new(move |incoming: Vec<TransportMessage>| {
        let now = clock();
        for message in incoming {
            let key = (message.addr, message.port);
            let link = links.entry(key).or_insert_with(|| {
                let spec = overrides
                    .iter()
                    .find(|(source, _)| *source == key)
                    .map_or(spec, |&(_, s)| s);
                let seed = source_seed(seed, key.0, key.1);
                SourceLink {
                    spec,
                    rng: seed,
                    bursts: spec.bursts.map(|b| BurstSchedule::new(b, seed)),
                    busy_until: 0,
                }
            });
            let spec = link.spec;
            if let Some((period, len)) = spec.outage {
                if period > 0 && now % period < len {
                    continue;
                }
            }
            if link.bursts.as_mut().is_some_and(|b| b.active(now)) {
                continue;
            }
            if (xorshift(&mut link.rng) % 1000) < u64::from(spec.loss_permille) {
                continue;
            }
            let mut sent = now;
            if spec.bandwidth_kbps > 0 {
                // Serialisation: bits / (kbit/s) = ms, rounded up; 28
                // bytes of UDP and IP headers ride on every payload.
                let bits = (message.data.len() as u64 + 28) * 8;
                let wire_ms = bits.div_ceil(u64::from(spec.bandwidth_kbps));
                let start = link.busy_until.max(now);
                let limit = if spec.queue_ms == 0 {
                    500
                } else {
                    spec.queue_ms
                };
                if start - now > limit {
                    continue;
                }
                link.busy_until = start + wire_ms;
                sent = link.busy_until;
            }
            let copies = if (xorshift(&mut link.rng) % 1000) < u64::from(spec.duplicate_permille) {
                2
            } else {
                1
            };
            for _ in 0..copies {
                let jitter = if spec.jitter_ms > 0 {
                    xorshift(&mut link.rng) % (spec.jitter_ms + 1)
                } else {
                    0
                };
                let held = if (xorshift(&mut link.rng) % 1000) < u64::from(spec.reorder_permille) {
                    spec.reorder_ms
                } else {
                    0
                };
                seq += 1;
                queue.push((sent + spec.delay_ms + jitter + held, seq, message.clone()));
            }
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
        // The message comes from address 0, port 0.
        let mut schedule = BurstSchedule::new(WIFI, source_seed(3, 0, 0));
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

    /// A fake clock and its setter.
    fn fake_clock() -> (Arc<std::sync::atomic::AtomicU64>, LinkClock) {
        let now = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let clock_now = Arc::clone(&now);
        let clock: LinkClock =
            Arc::new(move || clock_now.load(std::sync::atomic::Ordering::SeqCst));
        (now, clock)
    }

    fn from(addr: u32, len: usize, tag: u8) -> TransportMessage {
        TransportMessage {
            data: vec![tag; len],
            addr,
            port: 8088,
        }
    }

    #[test]
    fn duplicates_and_reordering_follow_their_rates() {
        let (now, clock) = fake_clock();
        let spec = LinkSpec {
            duplicate_permille: 100,
            reorder_permille: 100,
            reorder_ms: 50,
            ..LinkSpec::clean(5)
        };
        let mut filter = link_filter(spec, clock, 9);
        let mut got = Vec::new();
        for t in 0..20_000u64 {
            now.store(t, std::sync::atomic::Ordering::SeqCst);
            let sent = if t % 2 == 0 {
                vec![from(1, 4, (t / 2 % 251) as u8)]
            } else {
                Vec::new()
            };
            got.extend(filter(sent).into_iter().map(|m| m.data[0]));
        }
        // 10 000 sent: about 10 % more arrive, and about 10 % are overtaken.
        assert!((10_800..11_200).contains(&got.len()), "{}", got.len());
        let late = got
            .windows(2)
            .filter(|w| w[1] != w[0] && w[1] != w[0].wrapping_add(1) % 251)
            .count();
        assert!(late > 500, "{late} out of order");
    }

    #[test]
    fn a_bandwidth_cap_queues_and_then_drops() {
        let (now, clock) = fake_clock();
        // 100 kbit/s: a 472-byte payload (+28) takes 40 ms on the wire.
        let spec = LinkSpec {
            bandwidth_kbps: 100,
            queue_ms: 200,
            ..LinkSpec::clean(0)
        };
        let mut filter = link_filter(spec, clock, 1);
        let burst: Vec<_> = (0..10).map(|i| from(1, 472, i)).collect();
        let mut arrivals = Vec::new();
        for t in 0..1000u64 {
            now.store(t, std::sync::atomic::Ordering::SeqCst);
            let sent = if t == 0 { burst.clone() } else { Vec::new() };
            for m in filter(sent) {
                arrivals.push((t, m.data[0]));
            }
        }
        // Six fit the 200 ms queue (starting at 0, 40, ..., 200), one each
        // 40 ms; the rest are dropped.
        let times: Vec<u64> = arrivals.iter().map(|&(t, _)| t).collect();
        assert_eq!(times, vec![40, 80, 120, 160, 200, 240]);
    }

    #[test]
    fn an_override_gives_one_source_its_own_link() {
        let (now, clock) = fake_clock();
        let slow = LinkSpec::clean(100);
        let mut filter =
            link_filter_by_source(LinkSpec::clean(1), vec![((2, 8088), slow)], clock, 5);
        let mut arrivals = Vec::new();
        for t in 0..200u64 {
            now.store(t, std::sync::atomic::Ordering::SeqCst);
            let sent = if t == 0 {
                vec![from(1, 4, 1), from(2, 4, 2)]
            } else {
                Vec::new()
            };
            for m in filter(sent) {
                arrivals.push((t, m.addr));
            }
        }
        assert_eq!(arrivals, vec![(1, 1), (100, 2)]);
    }

    #[test]
    fn each_source_draws_its_own_stream() {
        // The loss pattern of one sender's packets does not change when
        // another sender's packets interleave with them.
        let spec = LinkSpec {
            loss_permille: 300,
            ..LinkSpec::clean(0)
        };
        let survivors = |interleave: bool| {
            let (now, clock) = fake_clock();
            let mut filter = link_filter(spec, clock, 77);
            let mut kept = Vec::new();
            for i in 0..500u64 {
                now.store(i, std::sync::atomic::Ordering::SeqCst);
                let mut sent = vec![from(1, 4, (i % 250) as u8)];
                if interleave {
                    sent.insert(0, from(2, 4, 0));
                }
                kept.extend(
                    filter(sent)
                        .into_iter()
                        .filter(|m| m.addr == 1)
                        .map(|m| m.data[0]),
                );
            }
            kept
        };
        assert_eq!(survivors(false), survivors(true));
    }
}
