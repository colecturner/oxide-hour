//! A simulated network link for impairment tests: one-way delay, jitter
//! (which reorders packets), independent random loss and periodic outages,
//! applied to received packets through an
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
}

impl LinkSpec {
    /// A lossless link with a fixed delay.
    pub const fn clean(delay_ms: u64) -> Self {
        Self {
            delay_ms,
            jitter_ms: 0,
            loss_permille: 0,
            outage: None,
        }
    }
}

/// A clock in milliseconds.
pub type LinkClock = Arc<dyn Fn() -> u64 + Send + Sync>;

/// The filter that runs `spec` on received packets, with a deterministic
/// random stream from `seed`.
pub fn link_filter(spec: LinkSpec, clock: LinkClock, seed: u64) -> IncomingFilter {
    let mut rng = seed | 1;
    let mut next = move || {
        // xorshift64*
        rng ^= rng >> 12;
        rng ^= rng << 25;
        rng ^= rng >> 27;
        rng.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11
    };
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
