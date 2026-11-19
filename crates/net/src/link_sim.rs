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
//!
//! [`TcpLinkProxy`] carries a TCP connection (the rejoin's snapshot stream)
//! over the same kind of path: TCP turns loss and outages into delay and
//! stalls ([`TcpShaper`]).

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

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

// ---------------------------------------------------------------------------
// TCP: the rejoin's snapshot stream.

/// The segment size the TCP model cuts a stream into (an Ethernet MSS).
pub const TCP_MSS: usize = 1448;
/// TCP and IP header bytes on every segment.
const TCP_HEADER: u64 = 40;
/// Linux's least retransmission timeout, milliseconds.
const TCP_MIN_RTO_MS: u64 = 200;
/// The longest retransmission timeout, milliseconds.
const TCP_MAX_RTO_MS: u64 = 60_000;

/// A one-off stall of a TCP stream ([`TcpShaper`]): the segment that
/// carries byte `after_bytes` (and everything behind it) arrives
/// `length_ms` late, as after a long outage or the retransmission backoff
/// of a path that died and came back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TcpStall {
    pub after_bytes: u64,
    pub length_ms: u64,
}

/// One direction of a TCP stream over a [`LinkSpec`] path. TCP turns the
/// path's impairments into time, not damage: the bytes arrive whole and in
/// order, but
/// - each segment is serialised at the path's bandwidth, or at the rate
///   TCP's congestion control sustains under its loss (Mathis et al.,
///   `MSS / RTT * 1.22 / sqrt(p)`), whichever is lower;
/// - a lost segment arrives a retransmission timeout late (two round
///   trips, at least [`TCP_MIN_RTO_MS`], doubling while it is
///   lost again), and everything behind it waits (head-of-line blocking);
/// - a segment sent into an outage or burst goes again a timeout after it
///   is over;
/// - jitter delays segments without reordering them; duplicates and
///   reordering are the stack's business and cost nothing here.
///
/// The model is per stream: it does not share the path's bandwidth with
/// the UDP game traffic. Times are milliseconds on the caller's clock.
#[derive(Clone, Debug)]
pub struct TcpShaper {
    spec: LinkSpec,
    rng: u64,
    bursts: Option<BurstSchedule>,
    /// Bytes per millisecond the stream is held to (0: no cap).
    rate: f64,
    rto_ms: u64,
    busy_until: f64,
    last_arrival: u64,
    sent_bytes: u64,
    stall: Option<TcpStall>,
}

impl TcpShaper {
    pub fn new(spec: LinkSpec, seed: u64, stall: Option<TcpStall>) -> TcpShaper {
        let seed = (seed ^ 0x7c9a_51d3_0e2b_4f61) | 1;
        let rtt = 2.0 * (spec.delay_ms as f64 + spec.jitter_ms as f64 / 2.0);
        let link = f64::from(spec.bandwidth_kbps) / 8.0;
        let mathis = if spec.loss_permille > 0 {
            let p = f64::from(spec.loss_permille) / 1000.0;
            TCP_MSS as f64 / rtt.max(1.0) * 1.22 / p.sqrt()
        } else {
            0.0
        };
        let rate = match (link > 0.0, mathis > 0.0) {
            (true, true) => link.min(mathis),
            (true, false) => link,
            (false, true) => mathis,
            (false, false) => 0.0,
        };
        TcpShaper {
            spec,
            rng: seed,
            bursts: spec.bursts.map(|b| BurstSchedule::new(b, seed)),
            rate,
            rto_ms: TCP_MIN_RTO_MS.max(2 * rtt as u64),
            busy_until: 0.0,
            last_arrival: 0,
            sent_bytes: 0,
            stall,
        }
    }

    /// The bytes per millisecond the stream is held to (0: no cap).
    pub fn rate(&self) -> f64 {
        self.rate
    }

    /// Whether the path is down at `t` (an outage or a burst).
    fn down(&mut self, t: u64) -> bool {
        if let Some((period, len)) = self.spec.outage {
            if period > 0 && t % period < len {
                return true;
            }
        }
        self.bursts.as_mut().is_some_and(|b| b.active(t))
    }

    /// When a segment of `len` bytes handed to the stream at `now` arrives.
    /// Calls come in stream order, with `now` not going backwards.
    pub fn arrival(&mut self, now: u64, len: usize) -> u64 {
        let mut sent = now as f64;
        if self.rate > 0.0 {
            let start = self.busy_until.max(sent);
            self.busy_until = start + (len as u64 + TCP_HEADER) as f64 / self.rate;
            sent = self.busy_until;
        }
        let mut sent = sent.ceil() as u64;
        // Sent into an outage: it goes again a timeout after it ends.
        if self.down(sent) {
            while self.down(sent) {
                sent += 10;
            }
            sent += self.rto_ms;
            // Nothing behind it went out meanwhile.
            self.busy_until = self.busy_until.max(sent as f64);
        }
        // Lost on the way: a timeout later, doubling while lost again.
        let mut rto = self.rto_ms;
        while (xorshift(&mut self.rng) % 1000) < u64::from(self.spec.loss_permille) {
            sent += rto;
            rto = (rto * 2).min(TCP_MAX_RTO_MS);
        }
        let jitter = if self.spec.jitter_ms > 0 {
            xorshift(&mut self.rng) % (self.spec.jitter_ms + 1)
        } else {
            0
        };
        let mut arrival = (sent + self.spec.delay_ms + jitter).max(self.last_arrival);
        let before = self.sent_bytes;
        self.sent_bytes += len as u64;
        if let Some(stall) = self.stall {
            if before <= stall.after_bytes && stall.after_bytes < self.sent_bytes {
                arrival += stall.length_ms;
                self.busy_until = self.busy_until.max((sent + stall.length_ms) as f64);
                self.stall = None;
            }
        }
        self.last_arrival = arrival;
        arrival
    }
}

/// A TCP proxy that carries every connection made to it on to `target`
/// over a simulated path ([`TcpShaper`], both directions). For tests and
/// soaks; not used in play. Each accepted connection is relayed by its own
/// threads until either end closes; dropping the proxy stops accepting.
pub struct TcpLinkProxy {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
}

impl TcpLinkProxy {
    /// Listens on `listen` (port 0: any) and relays to `target`. The first
    /// connection's `target`-to-client direction gets `stall`.
    pub fn spawn(
        listen: SocketAddr,
        target: SocketAddr,
        spec: LinkSpec,
        seed: u64,
        stall: Option<TcpStall>,
    ) -> io::Result<TcpLinkProxy> {
        let listener = TcpListener::bind(listen)?;
        listener.set_nonblocking(true)?;
        let addr = listener.local_addr()?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopping = Arc::clone(&stop);
        std::thread::Builder::new()
            .name("tcp-link-proxy".to_owned())
            .spawn(move || {
                let mut stall = stall;
                let mut n = 0u64;
                while !stopping.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((client, _)) => {
                            n += 1;
                            let _ = client.set_nonblocking(false);
                            let Ok(server) = TcpStream::connect(target) else {
                                continue;
                            };
                            let _ = client.set_nodelay(true);
                            let _ = server.set_nodelay(true);
                            let seed = seed.wrapping_add(n.wrapping_mul(0x9E37_79B9_7F4A_7C15));
                            let down = TcpShaper::new(spec, seed, stall.take());
                            let up = TcpShaper::new(spec, seed ^ 0x5555, None);
                            let clones = client
                                .try_clone()
                                .and_then(|c| Ok((c, server.try_clone()?)));
                            if let Ok((client2, server2)) = clones {
                                tcp_pipe(server, client, down);
                                tcp_pipe(client2, server2, up);
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            })?;
        Ok(TcpLinkProxy { addr, stop })
    }

    /// Where to connect.
    pub fn local_addr(&self) -> SocketAddr {
        self.addr
    }
}

impl Drop for TcpLinkProxy {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

/// Relays `from` to `to` through `shaper`: a reader thread stamps each
/// segment with its arrival time and a writer thread delivers it then.
/// End of stream (or an error) on the reading side shuts the writing side
/// down once what was read has been delivered.
fn tcp_pipe(mut from: TcpStream, mut to: TcpStream, mut shaper: TcpShaper) {
    let (tx, rx) = std::sync::mpsc::channel::<(Instant, Vec<u8>)>();
    let epoch = Instant::now();
    let _ = std::thread::Builder::new()
        .name("tcp-link-read".to_owned())
        .spawn(move || {
            let mut buf = vec![0u8; 64 * 1024];
            loop {
                let n = match from.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                let now = epoch.elapsed().as_millis() as u64;
                for segment in buf[..n].chunks(TCP_MSS) {
                    let at = epoch + Duration::from_millis(shaper.arrival(now, segment.len()));
                    if tx.send((at, segment.to_vec())).is_err() {
                        return;
                    }
                }
            }
        });
    let _ = std::thread::Builder::new()
        .name("tcp-link-write".to_owned())
        .spawn(move || {
            for (at, segment) in rx {
                let now = Instant::now();
                if at > now {
                    std::thread::sleep(at - now);
                }
                if to.write_all(&segment).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(Shutdown::Write);
        });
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

    #[test]
    fn tcp_on_a_clean_path_is_its_delay_in_order() {
        let mut shaper = TcpShaper::new(LinkSpec::clean(40), 1, None);
        assert_eq!(shaper.rate(), 0.0);
        for t in 0..100 {
            assert_eq!(shaper.arrival(t, TCP_MSS), t + 40);
        }
    }

    #[test]
    fn tcp_is_throttled_to_the_bandwidth() {
        // 256 kbit/s is 32 bytes a millisecond: 100 full segments with
        // their headers take 100 * 1488 / 32 = 4650 ms.
        let spec = LinkSpec {
            bandwidth_kbps: 256,
            ..LinkSpec::clean(75)
        };
        let mut shaper = TcpShaper::new(spec, 1, None);
        let last = (0..100).map(|_| shaper.arrival(0, TCP_MSS)).last().unwrap();
        assert_eq!(last, 4650 + 75);
    }

    #[test]
    fn tcp_turns_loss_into_late_in_order_segments() {
        let spec = LinkSpec {
            loss_permille: 40,
            jitter_ms: 60,
            ..LinkSpec::clean(75)
        };
        let mut shaper = TcpShaper::new(spec, 9, None);
        // A round trip of 2 * (75 + 30) ms: a 420 ms timeout (two round
        // trips).
        assert_eq!(shaper.rto_ms, 420);
        // Mathis at 4 % loss: 1448 / 210 * 1.22 / 0.2 bytes a ms.
        assert!((shaper.rate() - 1448.0 / 210.0 * 6.1).abs() < 1e-9);
        let arrivals: Vec<u64> = (0..2000).map(|t| shaper.arrival(t, 100)).collect();
        assert!(arrivals.windows(2).all(|w| w[0] <= w[1]), "reordered");
        // Some segments wait out a retransmission, and hold the ones
        // behind them.
        let late = arrivals
            .iter()
            .enumerate()
            .filter(|&(t, &at)| at >= t as u64 + 75 + 420)
            .count();
        assert!(late > 40, "{late}");
    }

    #[test]
    fn tcp_sent_into_a_burst_goes_again_after_it() {
        let spec = LinkSpec {
            bursts: Some(WIFI),
            ..LinkSpec::clean(10)
        };
        let mut schedule = BurstSchedule::new(WIFI, (5 ^ 0x7c9a_51d3_0e2b_4f61) | 1);
        let start = (0..).find(|&t| schedule.active(t)).unwrap();
        let mut shaper = TcpShaper::new(spec, 5, None);
        let at = shaper.arrival(start, 100);
        assert!(
            at >= start + WIFI.length_ms + TCP_MIN_RTO_MS + 10,
            "{start} {at}"
        );
        assert_eq!(shaper.arrival(start - 1, 100), at, "in order");
    }

    #[test]
    fn a_tcp_stall_holds_the_stream_once() {
        let stall = TcpStall {
            after_bytes: 5000,
            length_ms: 20_000,
        };
        let mut shaper = TcpShaper::new(LinkSpec::clean(10), 1, Some(stall));
        let arrivals: Vec<u64> = (0..10).map(|t| shaper.arrival(t, 1000)).collect();
        assert_eq!(&arrivals[..5], &[10, 11, 12, 13, 14]);
        // The segment holding byte 5000 and the ones behind it.
        assert_eq!(arrivals[5], 20_015);
        assert!(arrivals[5..].iter().all(|&at| at == 20_015));
        assert_eq!(shaper.arrival(30_000, 1000), 30_010);
    }

    #[test]
    fn the_tcp_proxy_delivers_every_byte_late() {
        use std::io::{Read, Write};
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let target = server.local_addr().unwrap();
        let data: Vec<u8> = (0..300_000u32).map(|i| (i * 7 % 251) as u8).collect();
        let sent = data.clone();
        let serving = std::thread::spawn(move || {
            let (mut stream, _) = server.accept().unwrap();
            let mut hello = [0u8; 5];
            stream.read_exact(&mut hello).unwrap();
            assert_eq!(&hello, b"hello");
            stream.write_all(&sent).unwrap();
        });
        // 2400 kbit/s: 300 bytes a ms, so about a second for 300 kB.
        let spec = LinkSpec {
            bandwidth_kbps: 2400,
            ..LinkSpec::clean(30)
        };
        let stall = TcpStall {
            after_bytes: 100_000,
            length_ms: 500,
        };
        let proxy =
            TcpLinkProxy::spawn("127.0.0.1:0".parse().unwrap(), target, spec, 3, Some(stall))
                .unwrap();
        let started = Instant::now();
        let mut client = TcpStream::connect(proxy.local_addr()).unwrap();
        client.write_all(b"hello").unwrap();
        let mut got = Vec::new();
        client.read_to_end(&mut got).unwrap();
        let took = started.elapsed();
        serving.join().unwrap();
        assert_eq!(got, data);
        assert!(took >= Duration::from_millis(1500), "{took:?}");
        assert!(took < Duration::from_secs(10), "{took:?}");
    }
}
