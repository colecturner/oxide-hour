// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Not in retail: the LAN soak harness. Bot-driven peers play a real game
//! over loopback behind simulated links ([`oxide_hour_net::link_sim`]), and
//! each peer measures where its time goes ([`NetMeasure`]): waiting for each
//! player's commands, waiting on the frame clock, run-ahead, how long a
//! command takes from the order to its frame, resends and traffic. A peer
//! can be killed at a frame and rejoin a little later.
//!
//! `oxide-hour-tools lan-soak` drives it; `--peers N` humans (2 to 8, on
//! Twilight Flame above four), `--profile lan|vpn|bad` for the link.

use std::io;
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

use oxide_hour_formats::game_info::{SlotState, MAX_SLOTS};
use oxide_hour_net::lan::api::LanGameStart;
use oxide_hour_net::link_sim::LinkSpec;
use oxide_hour_net::network::WaitCause;
use oxide_hour_net::profile::{Capabilities, NetProfile};
use oxide_hour_net::transport::TransportTotals;

use crate::headless::InstallPaths;
use crate::lan_game::{
    rejoin_lan_game_with, run_lan_game_with, LanGameSummary, RejoinVia, SelfTestOptions,
};

/// One command's trip from its order to its frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CommandLatency {
    /// The frame it was ordered on.
    pub ordered: u32,
    /// Frames from the order to the frame it ran on (the run-ahead then).
    pub frames: u32,
    /// Network-clock milliseconds between the two.
    pub ms: u32,
}

/// Commands ordered before this frame (10 s) count as the game's start:
/// the run-ahead is retail's initial one until the first `RUNAHEAD`
/// command, which the packet router sends once its metrics are in.
pub const STEADY_FROM_FRAME: u32 = 300;

/// One run-ahead change: (frame, new run-ahead, the `(slot, ms)`
/// latencies the packet router held then).
pub type RunAheadChange = (u32, u32, Vec<(u32, u32)>);

/// Where one peer's network-clock time went, and what its commands cost.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct NetMeasure {
    /// Waiting with every command in, held to the frame rate.
    pub wait_pacing: Duration,
    /// Waiting for each slot's command count or commands.
    pub wait_commands: [Duration; MAX_SLOTS],
    /// Part of [`NetMeasure::wait_commands`]: waits that asked for a resend.
    pub wait_resend: Duration,
    /// Waiting with every command in, held by the disconnect manager.
    /// This is not the disconnect screen: see [`NetMeasure::screen_time`].
    pub wait_disconnect: Duration,
    /// Network-clock time the disconnect screen was up.
    pub screen_time: Duration,
    /// How many times the disconnect screen came up.
    pub screens: u32,
    /// The screen's state at the last poll: (network clock, up).
    pub screen_last: Option<(Duration, bool)>,
    /// Run-ahead in frames on each frame run: (sum, min, max).
    pub run_ahead: (u64, u32, u32),
    /// The frame rate the packet router set, on each frame run: (sum, min).
    pub frame_rate: (u64, u32),
    /// Frames sampled for the two above.
    pub samples: u32,
    /// Each of our commands, from the order to the frame it ran on.
    pub command_latency: Vec<CommandLatency>,
    /// Resends at the end of the game.
    pub resends: u64,
    /// Frame resend requests this peer served (a command lost for good on
    /// the way, or a peer behind after a kill or rejoin).
    pub frame_resends: u64,
    /// The transport's totals at the end of the game.
    pub traffic: TransportTotals,
    /// The frame clock's pacing at the end of the game.
    pub pacing: oxide_hour_net::network::PacingStats,
    /// Every gap of at least 200 ms (network clock) between two frames
    /// run, whatever held it: (the later frame, the gap).
    pub gaps: Vec<(u32, Duration)>,
    /// Network-clock time from the first frame run through the network to
    /// the last ([`NetMeasure::samples`] frames, so `samples - 1` gaps).
    pub run_span: Duration,
    /// Every run-ahead change: (frame, new run-ahead, the round trip plus
    /// jitter allowance each slot last reported to the packet router, in
    /// ms; known on the router only).
    pub run_ahead_changes: Vec<RunAheadChange>,
}

impl NetMeasure {
    pub(crate) fn new() -> Self {
        Self {
            run_ahead: (0, u32::MAX, 0),
            frame_rate: (0, u32::MAX),
            ..Self::default()
        }
    }

    /// Adds `delta` of waiting to `cause`'s bucket.
    pub(crate) fn wait(&mut self, cause: WaitCause, delta: Duration) {
        match cause {
            WaitCause::Ready => {}
            WaitCause::Pacing => self.wait_pacing += delta,
            WaitCause::Commands { slot, resend } => {
                if let Some(bucket) = self.wait_commands.get_mut(slot as usize) {
                    *bucket += delta;
                }
                if resend {
                    self.wait_resend += delta;
                }
            }
            WaitCause::Disconnect => self.wait_disconnect += delta,
        }
    }

    /// Notes the disconnect screen's state at network-clock time `at`.
    pub(crate) fn screen(&mut self, on: bool, at: Duration) {
        if let Some((since, was_on)) = self.screen_last {
            if was_on {
                self.screen_time += at.saturating_sub(since);
            }
            if on && !was_on {
                self.screens += 1;
            }
        } else if on {
            self.screens += 1;
        }
        self.screen_last = Some((at, on));
    }

    /// Samples the run-ahead and frame rate on a frame run.
    pub(crate) fn sample(&mut self, run_ahead: u32, frame_rate: u32) {
        self.run_ahead.0 += u64::from(run_ahead);
        self.run_ahead.1 = self.run_ahead.1.min(run_ahead);
        self.run_ahead.2 = self.run_ahead.2.max(run_ahead);
        self.frame_rate.0 += u64::from(frame_rate);
        self.frame_rate.1 = self.frame_rate.1.min(frame_rate);
        self.samples += 1;
    }

    /// Every command wait, all slots together.
    pub fn wait_commands_total(&self) -> Duration {
        self.wait_commands.iter().sum()
    }

    pub fn mean_run_ahead(&self) -> f64 {
        self.run_ahead.0 as f64 / f64::from(self.samples.max(1))
    }

    /// Frames per second of network-clock time while frames ran (the
    /// loading screen and the end-of-game drain left out).
    pub fn fps(&self) -> f64 {
        let secs = self.run_span.as_secs_f64();
        if secs > 0.0 {
            f64::from(self.samples.saturating_sub(1)) / secs
        } else {
            0.0
        }
    }

    /// The largest run-ahead in effect on any frame from `from` on: the
    /// one in effect at `from`, then every later change.
    pub fn max_run_ahead_from(&self, from: u32) -> u32 {
        let at_from = self
            .run_ahead_changes
            .iter()
            .take_while(|(f, _, _)| *f <= from)
            .last()
            .map_or(0, |&(_, r, _)| r);
        self.run_ahead_changes
            .iter()
            .filter(|(f, _, _)| *f > from)
            .map(|&(_, r, _)| r)
            .fold(at_from, u32::max)
    }

    pub fn mean_frame_rate(&self) -> f64 {
        self.frame_rate.0 as f64 / f64::from(self.samples.max(1))
    }

    /// The `p`th percentile (0 to 100) of the command latency in
    /// milliseconds, and of the same in frames, over the commands ordered
    /// from frame `from` on.
    pub fn latency_percentile(&self, p: u32, from: u32) -> (u32, u32) {
        let picked: Vec<&CommandLatency> = self
            .command_latency
            .iter()
            .filter(|c| c.ordered >= from)
            .collect();
        if picked.is_empty() {
            return (0, 0);
        }
        let pick = |mut v: Vec<u32>| {
            v.sort_unstable();
            let index = ((v.len() - 1) * p.min(100) as usize).div_ceil(100);
            v[index]
        };
        (
            pick(picked.iter().map(|c| c.ms).collect()),
            pick(picked.iter().map(|c| c.frames).collect()),
        )
    }
}

/// The soak's knobs.
#[derive(Debug, Clone)]
pub struct SoakOptions {
    /// Human peers, 2 to 8.
    pub peers: usize,
    /// Brutal computers after the humans (every peer's logic runs them).
    pub computers: usize,
    pub frames: u32,
    /// The link every packet crosses, and its name for the report.
    pub link: (String, LinkSpec),
    /// One peer whose packets, both ways, cross this link instead.
    pub slow_peer: Option<(usize, LinkSpec)>,
    pub net_profile: NetProfile,
    /// Varies the game seed and every link's random stream.
    pub seed: u64,
    /// This peer's process dies before this frame, and a new one rejoins
    /// after [`SoakOptions::rejoin_after`] of wall time.
    pub kill: Option<(usize, u32)>,
    pub rejoin_after: Duration,
    /// `(peer, frame, wall time)`: that peer's client freezes this long
    /// before that frame (a window drag, a texture load, a slow disk).
    pub hiccup: Option<(usize, u32, Duration)>,
    /// `(peer, wall time)`: that peer's client spends this long on every
    /// frame (a slow machine drawing a busy battle).
    pub client_cost: Option<(usize, Duration)>,
    /// The display frame rate each peer reports to the network
    /// (`TheDisplay->getAverageFPS()`); `None` estimates it from the time
    /// each frame's work took, as play does. The self test reports 60.
    pub display_fps: Option<f32>,
    /// The third byte of the peers' loopback addresses (127.0.N.x), so
    /// soaks can run side by side.
    pub ip_base: u8,
    /// The network clock runs this many times faster than real time (the
    /// self test's speed-up; timeouts stay in real time). Above 1 the
    /// logic's CPU time counts that many times over against the 30 fps
    /// frame clock, so measure lag at 1.
    pub clock_scale: u32,
    /// The soak fails when no peer's logic frame advances for this long of
    /// wall time (a lockstep hang); `None` waits forever.
    pub watchdog: Option<Duration>,
    /// Plays the Enhanced mesh (`CAP_MESH`); false negotiates without it,
    /// as a lobby with one peer lacking it does, and plays the star.
    pub mesh: bool,
    /// Plays the mesh whatever the number of humans (`--force-mesh`).
    pub force_mesh: bool,
    /// `(from, to, after)` peers: from `after` of wall time past the
    /// network's start, `to` never receives a game packet from `from`.
    pub block: Option<(usize, usize, Duration)>,
    /// `(peer, frame, mode)`: that peer leaves the game on that frame and
    /// the others play on.
    pub leave: Option<(usize, u32, crate::lan_game::LeaveMode)>,
    /// A killed peer rejoins from the survivor's snapshot (false: it
    /// re-simulates from the log, `--rejoin-replay`).
    pub rejoin_snapshot: bool,
    /// The rejoiner's check of the snapshot fails, so it falls back to
    /// re-simulating (`--rejoin-bad-snapshot`).
    pub rejoin_bad_snapshot: bool,
    /// The rejoiner waits this long once caught up (`--rejoin-hold`), as a
    /// slow re-simulation would.
    pub rejoin_hold: Duration,
    /// The rejoin's TCP connection to the first survivor asked stalls once
    /// (`--rejoin-stall <s>[@<bytes>]`).
    pub rejoin_tcp_stall: Option<oxide_hour_net::link_sim::TcpStall>,
    /// The map's path (`maps\<name>\<name>.map`), or `None` for the
    /// default (Tournament Island, Twilight Flame above four players).
    pub map: Option<Vec<u8>>,
}

impl Default for SoakOptions {
    fn default() -> Self {
        Self {
            peers: 2,
            computers: 0,
            frames: 9000,
            link: ("vpn".to_owned(), LinkSpec::VPN),
            slow_peer: None,
            net_profile: NetProfile::Enhanced,
            seed: 0,
            kill: None,
            rejoin_after: Duration::from_secs(3),
            hiccup: None,
            client_cost: None,
            display_fps: Some(60.0),
            ip_base: 60,
            clock_scale: 1,
            watchdog: Some(Duration::from_secs(30)),
            mesh: false,
            force_mesh: false,
            block: None,
            leave: None,
            rejoin_snapshot: true,
            rejoin_bad_snapshot: false,
            rejoin_hold: Duration::ZERO,
            rejoin_tcp_stall: None,
            map: None,
        }
    }
}

impl SoakOptions {
    /// The self test's setup for these options.
    pub fn selftest(&self) -> SelfTestOptions {
        let peers = self.peers.clamp(2, MAX_SLOTS);
        let computers = self.computers.min(MAX_SLOTS - peers);
        let ip = |n: usize| Ipv4Addr::new(127, 0, self.ip_base, 1 + n as u8);
        let map: &[u8] = if let Some(map) = &self.map {
            map
        } else if peers + computers > 4 {
            b"maps\\twilight flame\\twilight flame.map"
        } else {
            b"maps\\tournament island\\tournament island.map"
        };
        let mut test = SelfTestOptions {
            map: map.to_vec(),
            frames: self.frames,
            ips: [ip(0), ip(1)],
            more_ips: (2..peers).map(ip).collect(),
            computers: vec![SlotState::BrutalAi; computers],
            profile: self.net_profile,
            capabilities: if self.mesh {
                Capabilities::LOCAL
            } else {
                Capabilities(Capabilities::LOCAL.0 & !oxide_hour_net::profile::CAP_MESH)
            },
            ..SelfTestOptions::default()
        };
        test.leave = self.leave;
        test.options.force_mesh = self.force_mesh;
        test.options.mesh = self.mesh;
        test.options.rejoin_snapshot = self.rejoin_snapshot;
        test.options.rejoin_bad_snapshot = self.rejoin_bad_snapshot;
        test.options.rejoin_hold = self.rejoin_hold;
        test.options.rejoin_tcp_stall = self.rejoin_tcp_stall;
        if let Some((from, to, after)) = self.block {
            test.options.block = Some((u32::from(ip(from)), u32::from(ip(to)), after));
        }
        let scale = self.clock_scale.max(1);
        test.options.clock_scale = scale;
        test.options.timing = crate::lan_game::selftest_timing(scale);
        test.options.display_fps = self.display_fps;
        test.options.link = Some(self.link.1);
        if let Some((slot, spec)) = self.slow_peer {
            test.options.slow_peer = Some((u32::from(ip(slot)), spec));
        }
        if self.seed != 0 {
            test.seed = self.seed as i32;
            test.options.link_seed = self.seed;
        }
        test
    }
}

/// One peer's part of a soak.
#[derive(Debug)]
pub struct SoakPeer {
    pub slot: usize,
    /// The game the peer played to the end: the rejoined one for a killed
    /// peer.
    pub summary: LanGameSummary,
    /// For the killed peer: the frame it died on, and whether its new
    /// process rejoined (a `RejoinedGame` event and no logic error).
    pub killed: Option<(u32, bool)>,
}

/// What a soak found.
#[derive(Debug)]
pub struct SoakResult {
    pub peers: Vec<SoakPeer>,
    pub wall: Duration,
    /// Every peer ran to the end with no logic error, no desync left
    /// unrecovered, the same CRCs and commands, and any killed peer
    /// rejoined.
    pub ok: bool,
    /// Why not, when not.
    pub problems: Vec<String>,
}

/// Runs the soak: every human peer in its own thread, bot-driven; the
/// killed peer's thread dies and a new one rejoins.
pub fn run_soak(paths: &InstallPaths, soak: &SoakOptions) -> io::Result<SoakResult> {
    let test = soak.selftest();
    let game = test.game()?;
    let ips = test.peer_ips();
    let started = Instant::now();
    let finished = Arc::new(AtomicUsize::new(0));
    // Each peer's last logic frame, for the watchdog, and the watchdog's
    // verdict, which every peer's frame callback checks.
    let progress: Arc<Vec<AtomicU32>> =
        Arc::new((0..ips.len()).map(|_| AtomicU32::new(0)).collect());
    let hung = Arc::new(AtomicBool::new(false));
    // A rejoiner re-simulating the game before it calls back; the
    // watchdog waits for it (up to its own limit).
    let catching_up = Arc::new(AtomicBool::new(false));
    // Each peer's game over for good (stopped, or killed and not back),
    // so the peers holding at the last frame stop waiting for it.
    let done: Arc<Vec<AtomicBool>> =
        Arc::new((0..ips.len()).map(|_| AtomicBool::new(false)).collect());
    if let Some(limit) = soak.watchdog {
        spawn_watchdog(limit, ips.len(), &finished, &progress, &hung, &catching_up)?;
    }
    let handles: Vec<_> = (0..ips.len())
        .map(|slot| {
            let paths = paths.clone();
            let test = test.clone();
            let options = test.options.clone();
            let finished = Arc::clone(&finished);
            let watch = Watch {
                frame: Arc::clone(&progress),
                done: Arc::clone(&done),
                hung: Arc::clone(&hung),
                catching_up: Arc::clone(&catching_up),
            };
            let kill_at = soak.kill.filter(|&(s, _)| s == slot).map(|(_, f)| f);
            let hiccup = soak
                .hiccup
                .filter(|&(s, _, _)| s == slot)
                .map(|(_, f, d)| (f, d));
            let client_cost = soak.client_cost.filter(|&(s, _)| s == slot).map(|(_, d)| d);
            let rejoin_after = soak.rejoin_after;
            let leave = soak
                .leave
                .filter(|&(s, _, _)| s == slot)
                .map(|(_, f, m)| (f, m));
            let start = LanGameStart {
                game: game.clone(),
                options: Vec::new(),
                local_slot: slot as i32,
                local_ip: u32::from(ips[slot]),
                local_port: test.port,
                seed: test.seed,
                capabilities: test.capabilities,
                net_profile: test.profile,
            };
            std::thread::Builder::new()
                .name(format!("soak-peer-{slot}"))
                .stack_size(64 << 20)
                .spawn(move || -> io::Result<SoakPeer> {
                    let schedule = Schedule {
                        frames: test.frames,
                        kill_at,
                        hiccup,
                        client_cost,
                        rejoin: false,
                        leave,
                    };
                    let first = play(&paths, &start, &options, schedule, &watch);
                    let peer = match (kill_at, first) {
                        (Some(at), Err(error)) if error.to_string() == KILLED => {
                            std::thread::sleep(rejoin_after);
                            // A new process: a new thread, as the logic
                            // keeps thread-local state.
                            let paths = paths.clone();
                            let start = start.clone();
                            let options = options.clone();
                            let frames = test.frames;
                            let watch = watch.clone();
                            watch.catching_up.store(true, Ordering::SeqCst);
                            let rejoined = std::thread::Builder::new()
                                .name(format!("soak-peer-{slot}-rejoin"))
                                .stack_size(64 << 20)
                                .spawn(move || {
                                    let schedule = Schedule {
                                        frames,
                                        kill_at: None,
                                        hiccup: None,
                                        client_cost: None,
                                        rejoin: true,
                                        leave: None,
                                    };
                                    play(&paths, &start, &options, schedule, &watch)
                                })?
                                .join()
                                .map_err(|_| io::Error::other("a rejoining peer panicked"))??;
                            let back = rejoined.stop.is_none() && rejoined.frames_run >= at;
                            SoakPeer {
                                slot,
                                killed: Some((at, back && rejoined_event(&rejoined))),
                                summary: rejoined,
                            }
                        }
                        (_, result) => SoakPeer {
                            slot,
                            summary: result?,
                            killed: None,
                        },
                    };
                    watch.done[slot].store(true, Ordering::SeqCst);
                    finished.fetch_add(1, Ordering::SeqCst);
                    Ok(peer)
                })
        })
        .collect::<io::Result<_>>()?;
    let mut peers = Vec::new();
    for handle in handles {
        peers.push(
            handle
                .join()
                .map_err(|_| io::Error::other("a soak peer panicked"))??,
        );
    }
    let wall = started.elapsed();
    let problems = verdict(soak, &peers);
    Ok(SoakResult {
        ok: problems.is_empty(),
        peers,
        wall,
        problems,
    })
}

/// The error a killed peer's game ends with.
const KILLED: &str = "soak: killed";

/// The error every peer's game ends with once the watchdog fires.
pub const HUNG: &str = "soak: hung (no peer advanced within the watchdog time)";

/// What one peer's game does: run to `frames`, end with [`KILLED`] before
/// `kill_at`, freeze before a frame (`hiccup`), or join a running game
/// (`rejoin`).
#[derive(Clone, Copy)]
struct Schedule {
    frames: u32,
    kill_at: Option<u32>,
    hiccup: Option<(u32, Duration)>,
    /// Spend this long in every client frame.
    client_cost: Option<Duration>,
    rejoin: bool,
    /// Leave the game on this frame, this way.
    leave: Option<(u32, crate::lan_game::LeaveMode)>,
}

/// What a peer reports to the watchdog and the other peers, and hears
/// back from them.
#[derive(Clone)]
struct Watch {
    /// Each peer's last logic frame.
    frame: Arc<Vec<AtomicU32>>,
    /// Each peer's game over for good.
    done: Arc<Vec<AtomicBool>>,
    hung: Arc<AtomicBool>,
    /// A rejoiner has not called back yet: it is fetching the snapshot or
    /// re-simulating, and calls back once it is in lockstep.
    catching_up: Arc<AtomicBool>,
}

impl Watch {
    /// Every peer has run `frames` frames or is gone for good.
    fn all_at(&self, frames: u32) -> bool {
        self.frame
            .iter()
            .zip(self.done.iter())
            .all(|(f, d)| f.load(Ordering::SeqCst) >= frames || d.load(Ordering::SeqCst))
    }
}

/// How many times the watchdog's limit a rejoiner may take to catch up.
const CATCH_UP_LIMIT_FACTOR: u32 = 10;

/// Fails the soak when no peer's frame moves for `limit`: it prints every
/// peer's frame, makes every peer's next frame callback end its game with
/// [`HUNG`], and ends the process if they are still stuck 15 s later (a
/// peer spinning inside the network code never calls back). While a
/// rejoiner catches up (`catching_up`) its frame is not reported, and a
/// long game's re-simulation can take minutes under load, so the limit is
/// then [`CATCH_UP_LIMIT_FACTOR`] times longer.
fn spawn_watchdog(
    limit: Duration,
    peers: usize,
    finished: &Arc<AtomicUsize>,
    progress: &Arc<Vec<AtomicU32>>,
    hung: &Arc<AtomicBool>,
    catching_up: &Arc<AtomicBool>,
) -> io::Result<()> {
    let finished = Arc::clone(finished);
    let progress = Arc::clone(progress);
    let hung = Arc::clone(hung);
    let catching_up = Arc::clone(catching_up);
    std::thread::Builder::new()
        .name("soak-watchdog".to_owned())
        .spawn(move || {
            let frames =
                || -> Vec<u32> { progress.iter().map(|f| f.load(Ordering::SeqCst)).collect() };
            let mut last = frames();
            let mut since = Instant::now();
            while finished.load(Ordering::SeqCst) < peers {
                std::thread::sleep(Duration::from_millis(250));
                let now = frames();
                if now != last {
                    last = now;
                    since = Instant::now();
                } else if since.elapsed()
                    >= if catching_up.load(Ordering::SeqCst) {
                        limit * CATCH_UP_LIMIT_FACTOR
                    } else {
                        limit
                    }
                {
                    eprintln!(
                        "SOAK HUNG: no peer advanced for {:.0} s; frames {last:?}{}",
                        since.elapsed().as_secs_f64(),
                        if catching_up.load(Ordering::SeqCst) {
                            " (a rejoiner still catching up)"
                        } else {
                            ""
                        }
                    );
                    hung.store(true, Ordering::SeqCst);
                    let grace = Instant::now();
                    while finished.load(Ordering::SeqCst) < peers {
                        if grace.elapsed() >= Duration::from_secs(15) {
                            eprintln!("SOAK HUNG: peers did not stop; exiting");
                            std::process::exit(124);
                        }
                        std::thread::sleep(Duration::from_millis(250));
                    }
                    return;
                }
            }
        })?;
    Ok(())
}

/// The events [`play`] saw that matter for a rejoin, kept on the summary.
fn rejoined_event(summary: &LanGameSummary) -> bool {
    summary.rejoined_at.is_some()
}

/// One peer's game, bot-driven, as `schedule` says. At `frames` it holds
/// until every peer is there too (or gone), then quits.
fn play(
    paths: &InstallPaths,
    start: &LanGameStart,
    options: &crate::lan_game::LanGameOptions,
    schedule: Schedule,
    watch: &Watch,
) -> io::Result<LanGameSummary> {
    let Schedule {
        frames,
        kill_at,
        hiccup,
        client_cost,
        rejoin,
        leave,
    } = schedule;
    let mut left = false;
    let mut bot = crate::bot::Bot::new(crate::bot::BotConfig::default());
    // A diagnostic: `OXIDE_HOUR_SOAK_EVENTS=1` prints this peer's network
    // events (all but the disconnect screen's per-update countdown) with
    // their wall time and frame.
    let trace_events = oxide_hour_core::env::var_os("OXIDE_HOUR_SOAK_EVENTS").is_some();
    let started = Instant::now();
    let slot = start.local_slot;
    let mut queues_printed = Instant::now();
    let on_frame = |frame: &mut crate::lan_game::LanFrame| {
        if trace_events && queues_printed.elapsed() >= Duration::from_secs(10) {
            queues_printed = Instant::now();
            let (queues, relayed) = frame.network.connection_manager().queue_lengths();
            let queues: Vec<String> = queues
                .iter()
                .enumerate()
                .filter_map(|(s, q)| q.map(|q| format!("{s}:{q}")))
                .collect();
            eprintln!(
                "queues peer {slot}{} t {:.3} frame {} [{}] relayed {relayed}",
                if rejoin { " (rejoined)" } else { "" },
                started.elapsed().as_secs_f64(),
                frame.live.ctx.frame,
                queues.join(" ")
            );
            for (s, summary) in frame
                .network
                .connection_manager()
                .queue_summaries()
                .iter()
                .enumerate()
            {
                if !summary.is_empty() {
                    eprintln!("queue peer {slot} to {s}: {summary}");
                }
            }
        }
        if trace_events {
            for event in &frame.events {
                use crate::lan_game::LanGameEvent;
                use oxide_hour_net::connection_manager::NetEvent;
                if matches!(
                    event,
                    LanGameEvent::Net(
                        NetEvent::DisconnectPlayerTimeout { .. }
                            | NetEvent::DisconnectPlayerName { .. }
                            | NetEvent::DisconnectVotes { .. }
                    )
                ) {
                    continue;
                }
                eprintln!(
                    "event peer {slot}{} t {:.3} frame {} {event:?}",
                    if rejoin { " (rejoined)" } else { "" },
                    started.elapsed().as_secs_f64(),
                    frame.live.ctx.frame
                );
            }
        }
        if watch.hung.load(Ordering::SeqCst) {
            // What this peer waits for, for the report.
            let at = frame.live.ctx.frame;
            let cm = frame.network.connection_manager();
            eprintln!(
                "SOAK HUNG peer {slot}{} at frame {at}: {:?}, frame data {}; next {}; queues {:?}",
                if rejoin { " (rejoined)" } else { "" },
                frame.network.wait_cause(),
                cm.frame_status(at),
                cm.frame_status(at + 1),
                cm.queue_summaries()
            );
            return Err(io::Error::other(HUNG));
        }
        if frame.idle {
            return Ok(true);
        }
        if rejoin {
            watch.catching_up.store(false, Ordering::SeqCst);
        }
        let now = frame.live.ctx.frame;
        watch.frame[slot as usize].store(now, Ordering::SeqCst);
        if kill_at == Some(now) {
            if trace_events {
                eprintln!(
                    "killed peer {slot} at frame {now}: last command id {}",
                    frame.network.connection_manager().core().last_command_id()
                );
            }
            return Err(io::Error::other(KILLED));
        }
        if let Some((at, length)) = hiccup.filter(|&(at, _)| at == now) {
            let _ = at;
            std::thread::sleep(length);
        }
        if let Some(cost) = client_cost {
            std::thread::sleep(cost);
        }
        if let Some((_, mode)) = leave.filter(|&(at, _)| now >= at) {
            match mode {
                crate::lan_game::LeaveMode::Quit => return Ok(false),
                crate::lan_game::LeaveMode::Exit if !left => {
                    crate::lan_game::exit_game(frame.live);
                    left = true;
                }
                crate::lan_game::LeaveMode::Exit => {}
            }
        }
        if now >= frames {
            // Hold here, servicing the network, until every peer has got
            // this far, and only then quit. A peer quitting as soon as it
            // arrives takes its resends (and, for the packet router, its
            // relays) with it: on a lossy link the last peer still behind
            // can then lack a frame nobody is left to send, and the soak
            // hangs a few frames short of the end. Nobody runs another
            // frame while held, so the stop cannot change what anyone
            // executed.
            frame.hold = !watch.all_at(frames);
            return Ok(frame.hold);
        }
        if !left {
            bot.think(frame.live)?;
        }
        Ok(true)
    };
    if rejoin {
        rejoin_lan_game_with(paths, start, options, on_frame)
    } else {
        run_lan_game_with(paths, start, options, on_frame)
    }
}

/// Every reason the soak failed.
/// A peer that stopped before `wanted` frames ran short, unless its game
/// ended: the end-game timer ran out (`game_over`, the frame the logic
/// appended `MSG_CLEAR_GAME_DATA`), which stops every peer a few frames
/// later on the same frame. A bot game can end in victory long before a
/// long soak's frame count.
fn ran_short(frames_run: u32, wanted: u32, game_over: Option<u32>) -> bool {
    frames_run < wanted && game_over.is_none_or(|at| frames_run < at)
}

/// The peers that played to the end must agree on whether and when the
/// game ended.
fn game_over_disagreement(game_overs: &[Option<u32>]) -> Option<String> {
    let first = *game_overs.first()?;
    game_overs
        .iter()
        .any(|&g| g != first)
        .then(|| format!("peers disagree on the game's end: {game_overs:?}"))
}

fn verdict(soak: &SoakOptions, peers: &[SoakPeer]) -> Vec<String> {
    let mut problems = Vec::new();
    for peer in peers {
        let s = &peer.summary;
        if let Some((frame, error)) = &s.stop {
            problems.push(format!(
                "peer {}: logic stopped at {frame}: {error}",
                peer.slot
            ));
        }
        if let Some(desync) = &s.desync {
            problems.push(format!(
                "peer {}: unrecovered desync at frame {}",
                peer.slot, desync.frame
            ));
        }
        if let Some((at, false)) = peer.killed {
            problems.push(format!(
                "peer {}: killed at {at}, did not rejoin",
                peer.slot
            ));
        }
        let leaver = soak.leave.filter(|&(p, _, _)| p == peer.slot);
        if let Some((_, at, _)) = leaver {
            if s.frames_run < at {
                problems.push(format!(
                    "peer {}: ran {} frames, left at {at}",
                    peer.slot, s.frames_run
                ));
            }
        } else if ran_short(s.frames_run, soak.frames, s.game_over) {
            problems.push(format!(
                "peer {}: ran {} of {} frames",
                peer.slot, s.frames_run, soak.frames
            ));
        }
    }
    let game_overs: Vec<Option<u32>> = peers
        .iter()
        .filter(|p| soak.leave.is_none_or(|(l, _, _)| l != p.slot))
        .map(|p| p.summary.game_over)
        .collect();
    if let Some(problem) = game_over_disagreement(&game_overs) {
        problems.push(problem);
    }
    // Every peer must agree on the CRCs and commands of every frame they
    // all ran. A recovered desync is followed by the host's state, so
    // compare only from the last recovery on.
    // (A leaver is compared over the frames it ran.)
    let common = peers
        .iter()
        .filter(|p| soak.leave.is_none_or(|(l, _, _)| l != p.slot))
        .map(|p| p.summary.frames_run)
        .min()
        .unwrap_or(0);
    let since = peers
        .iter()
        .flat_map(|p| p.summary.desyncs.iter().map(|d| d.frame))
        .max()
        .map_or(0, |f| f + 1);
    // A rejoiner that loaded a snapshot computed no CRC before it.
    let crcs = |s: &LanGameSummary, from: u32, upto: u32| -> Vec<(u32, u32)> {
        s.crc_history
            .iter()
            .copied()
            .filter(|&(f, _)| f >= since.max(from) && f < upto)
            .collect()
    };
    let commands = |s: &LanGameSummary, upto: u32| -> Vec<_> {
        s.executed
            .iter()
            .filter(|(f, _)| *f >= since && *f < upto)
            .cloned()
            .collect()
    };
    if let Some(first) = peers.first() {
        for peer in &peers[1..] {
            // A leaver's game runs on alone once its leave executes.
            let left_at = |slot: usize| {
                soak.leave
                    .filter(|&(p, _, _)| p == slot)
                    .map_or(u32::MAX, |(_, at, _)| at)
            };
            let upto = common
                .min(peer.summary.frames_run)
                .min(first.summary.frames_run)
                .min(left_at(peer.slot))
                .min(left_at(first.slot));
            let from = peer
                .summary
                .snapshot_from
                .max(first.summary.snapshot_from)
                .unwrap_or(0);
            if crcs(&peer.summary, from, upto) != crcs(&first.summary, from, upto) {
                problems.push(format!(
                    "peer {}: CRCs differ from peer {}",
                    peer.slot, first.slot
                ));
            }
            if commands(&peer.summary, upto) != commands(&first.summary, upto) {
                problems.push(format!(
                    "peer {}: executed commands differ from peer {}",
                    peer.slot, first.slot
                ));
            }
        }
    }
    problems
}

/// The soak's one-screen report, then one `SOAK key=value ...` line per
/// run for scripts.
pub fn report(soak: &SoakOptions, result: &SoakResult) -> String {
    use std::fmt::Write;
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mut text = String::new();
    let _ = writeln!(
        text,
        "lan-soak  peers {}  computers {}  link {} {:?}  slow peer {:?}  profile {:?}  seed {}  \
         frames {}  kill {:?}  hiccup {:?}  display fps {:?}  clock x{}",
        soak.peers,
        soak.computers,
        soak.link.0,
        soak.link.1,
        soak.slow_peer.map(|(s, _)| s),
        soak.net_profile,
        soak.seed,
        soak.frames,
        soak.kill,
        soak.hiccup,
        soak.display_fps,
        soak.clock_scale
    );
    let _ = writeln!(
        text,
        "peer  frames  fps    stalls(max ms)  wait: cmds  pacing  disc   cpu     run-ahead      \
         cmd ms after 10 s p50/p95/max (frames)   resends  kB out  desyncs(recovered)"
    );
    let mut worst_fps = f64::MAX;
    let mut worst_p95 = 0;
    let mut worst_start = 0;
    let mut worst_p50 = 0;
    let mut max_run_ahead = 0;
    let mut worst_mean_run_ahead = 0.0f64;
    let mut worst_wait = Duration::ZERO;
    let mut desyncs = 0;
    let mut recovered = 0;
    let mut stall_ms_total = 0.0;
    let mut resends = 0;
    let mut bytes = 0;
    for peer in &result.peers {
        let s = &peer.summary;
        let m = &s.net;
        let longest = s.stalls.iter().map(|&(_, d)| d).max().unwrap_or_default();
        let (p50, f50) = m.latency_percentile(50, STEADY_FROM_FRAME);
        let (p95, _) = m.latency_percentile(95, STEADY_FROM_FRAME);
        let (max, _) = m.latency_percentile(100, STEADY_FROM_FRAME);
        let (start_max, _) = m.latency_percentile(100, 0);
        worst_start = worst_start.max(start_max);
        worst_p50 = worst_p50.max(p50);
        max_run_ahead = max_run_ahead.max(m.max_run_ahead_from(STEADY_FROM_FRAME));
        worst_mean_run_ahead = worst_mean_run_ahead.max(m.mean_run_ahead());
        worst_wait = worst_wait.max(m.wait_commands_total());
        let peer_desyncs = s.desyncs.len();
        let peer_recovered = s
            .recovery_events
            .iter()
            .filter(|e| matches!(e, oxide_hour_net::recovery::RecoveryEvent::Done { .. }))
            .count();
        desyncs += peer_desyncs;
        recovered += peer_recovered;
        worst_fps = worst_fps.min(m.fps());
        worst_p95 = worst_p95.max(p95);
        stall_ms_total += s.stalls.iter().map(|&(_, d)| ms(d)).sum::<f64>();
        resends += m.resends;
        bytes += m.traffic.outgoing_bytes;
        let _ = writeln!(
            text,
            "{:>4}  {:>6}  {:>5.2}  {:>3} ({:>5.0})     {:>6.1}s  {:>6.1}s {:>5.1}s {:>6.1}s  \
             {:>4.1} [{}-{}]   {:>4}/{:>4}/{:>5} ({:>2})                    {:>6}  {:>6.0}  {}({}){}",
            peer.slot,
            s.frames_run,
            m.fps(),
            s.stalls.len(),
            ms(longest),
            m.wait_commands_total().as_secs_f64(),
            m.wait_pacing.as_secs_f64(),
            m.wait_disconnect.as_secs_f64(),
            m.run_span
                .saturating_sub(m.wait_pacing + m.wait_commands_total() + m.wait_disconnect)
                .as_secs_f64(),
            m.mean_run_ahead(),
            if m.samples == 0 { 0 } else { m.run_ahead.1 },
            m.run_ahead.2,
            p50,
            p95,
            max,
            f50,
            m.resends,
            m.traffic.outgoing_bytes as f64 / 1000.0,
            peer_desyncs,
            peer_recovered,
            match peer.killed {
                Some((at, true)) => format!(
                    "  killed at {at}, rejoined{}",
                    s.rejoin_via.as_ref().map_or(String::new(), rejoin_via_text)
                ),
                Some((at, false)) => format!("  killed at {at}, REJOIN FAILED"),
                None => String::new(),
            }
        );
        let waits: Vec<String> = m
            .wait_commands
            .iter()
            .enumerate()
            .filter(|(_, d)| d.as_millis() >= 50)
            .map(|(slot, d)| format!("slot {slot} {:.1}s", d.as_secs_f64()))
            .collect();
        if !waits.is_empty() {
            let _ = writeln!(
                text,
                "      waited for: {}  (resend {:.1}s)",
                waits.join(", "),
                m.wait_resend.as_secs_f64(),
            );
        }
        if m.screens > 0 {
            let _ = writeln!(
                text,
                "      disconnect screen: up {} time(s), {:.1}s",
                m.screens,
                m.screen_time.as_secs_f64()
            );
        }
        if m.frame_resends > 0 {
            let _ = writeln!(text, "      frame resends served: {}", m.frame_resends);
        }
        if !m.gaps.is_empty() {
            let mut gaps = m.gaps.clone();
            gaps.sort_by_key(|&(_, d)| std::cmp::Reverse(d));
            let shown: Vec<String> = gaps
                .iter()
                .take(5)
                .map(|&(f, d)| format!("{:.0} ms at {f}", ms(d)))
                .collect();
            let _ = writeln!(
                text,
                "      gaps >= 200 ms: {} ({:.1}s), longest {}",
                gaps.len(),
                gaps.iter().map(|&(_, d)| d).sum::<Duration>().as_secs_f64(),
                shown.join(", ")
            );
        }
        // The initial run-ahead (frame 0) is retail's 30; look past it.
        let biggest = m
            .run_ahead_changes
            .iter()
            .skip(1)
            .max_by_key(|(_, run_ahead, _)| *run_ahead);
        if peer.slot == 0 && m.run_ahead_changes.len() > 1 {
            let timeline: Vec<String> = m
                .run_ahead_changes
                .iter()
                .take(16)
                .map(|(f, r, _)| format!("{r}@{f}"))
                .collect();
            let _ = writeln!(text, "      run-ahead timeline: {}", timeline.join(" "));
        }
        if let Some((frame, run_ahead, latencies)) = biggest.filter(|(_, r, _)| *r > 20) {
            let shown: Vec<String> = latencies
                .iter()
                .map(|(slot, ms)| format!("slot {slot} {ms} ms"))
                .collect();
            let _ =
                writeln!(
                text,
                "      run-ahead peaked at {run_ahead} on frame {frame} ({} changes); router's \
                 latencies then: {}",
                m.run_ahead_changes.len(),
                if shown.is_empty() { "-".to_owned() } else { shown.join(", ") }
            );
        }
        let _ = writeln!(
            text,
            "      frame clock: router rate mean {:.1} min {}; {} of {} frames slowed (+{:.1}s); \
             {} restarts",
            m.mean_frame_rate(),
            if m.samples == 0 { 0 } else { m.frame_rate.1 },
            m.pacing.slowed_frames,
            m.pacing.frames,
            m.pacing.slowed_ns as f64 / 1e9,
            m.pacing.resets
        );
        if s.game_over.is_some() || !s.defeats.is_empty() {
            let _ = writeln!(
                text,
                "      game end: over at {:?}, outcome {:?} (frame, victory), defeats {:?}",
                s.game_over, s.outcome, s.defeats
            );
        }
    }
    for problem in &result.problems {
        let _ = writeln!(text, "PROBLEM: {problem}");
    }
    let wall = result.wall.as_secs_f64();
    let frames = result
        .peers
        .iter()
        .map(|p| p.summary.frames_run)
        .min()
        .unwrap_or(0);
    let _ = writeln!(
        text,
        "wall {wall:.1} s ({:.1} frames/s of wall time)  {}",
        f64::from(frames) / wall.max(1e-9),
        if result.ok { "ok" } else { "FAILED" }
    );
    let rejoin = match result.peers.iter().find_map(|p| p.killed) {
        Some((_, true)) => "ok",
        Some((_, false)) => "failed",
        None => "none",
    };
    let rejoin_via = result
        .peers
        .iter()
        .find_map(|p| p.summary.rejoin_via.as_ref())
        .map_or("none", |via| match via {
            RejoinVia::Snapshot { .. } => "snapshot",
            RejoinVia::Replay => "replay",
            RejoinVia::Fallback(_) => "fallback",
        });
    let max_stall = result
        .peers
        .iter()
        .flat_map(|p| p.summary.stalls.iter().map(|&(_, d)| d))
        .max()
        .unwrap_or_default();
    let _ = writeln!(
        text,
        "SOAK peers={} computers={} link={} profile={:?} seed={} frames={} kill={} ok={} \
         min_fps={:.2} stalls_ms={:.0} p50_cmd_ms={} p95_cmd_ms={} start_max_cmd_ms={} \
         max_run_ahead={} mean_run_ahead={:.1} worst_cmd_wait_s={:.1} desyncs={} \
         recovered={} rejoin={} resends={} bytes_out={} wall_s={:.1} game_over={} \
         rejoin_via={} max_stall_s={:.1}",
        soak.peers,
        soak.computers,
        soak.link.0,
        soak.net_profile,
        soak.seed,
        soak.frames,
        soak.kill
            .map_or("none".to_owned(), |(p, f)| format!("{p}@{f}")),
        result.ok,
        if worst_fps == f64::MAX {
            0.0
        } else {
            worst_fps
        },
        stall_ms_total,
        worst_p50,
        worst_p95,
        worst_start,
        max_run_ahead,
        worst_mean_run_ahead,
        worst_wait.as_secs_f64(),
        desyncs,
        recovered,
        rejoin,
        resends,
        bytes,
        wall,
        result
            .peers
            .first()
            .and_then(|p| p.summary.game_over)
            .map_or("none".to_owned(), |f| f.to_string()),
        rejoin_via,
        max_stall.as_secs_f64(),
    );
    for peer in &result.peers {
        for &(slot, frame, bytes, state, capture) in &peer.summary.rejoins_served {
            let _ = writeln!(
                text,
                "peer {} served slot {slot}'s rejoin at frame {frame}: {}",
                peer.slot,
                if bytes == 0 {
                    "the log only".to_owned()
                } else {
                    format!(
                        "snapshot {:.2} MB sent ({:.1} MB state) captured and packed in {:.0} ms",
                        f64::from(bytes) / 1e6,
                        f64::from(state) / 1e6,
                        ms(capture)
                    )
                }
            );
        }
    }
    text
}

/// `" (snapshot 12.3 MB: transfer 0.4 s, load 0.3 s)"` and the like.
fn rejoin_via_text(via: &RejoinVia) -> String {
    match via {
        RejoinVia::Snapshot {
            bytes,
            transfer,
            load,
        } => format!(
            " (snapshot {:.1} MB: transfer {:.2} s, load {:.2} s)",
            f64::from(*bytes) / 1e6,
            transfer.as_secs_f64(),
            load.as_secs_f64()
        ),
        RejoinVia::Replay => " (re-simulated)".to_owned(),
        RejoinVia::Fallback(why) => format!(" (re-simulated after: {why})"),
    }
}

#[cfg(test)]
mod tests {
    use super::{game_over_disagreement, ran_short, Watch};

    /// A bot game that ends in victory before the soak's frame count has
    /// not run short; one that stopped before its game ended, or with no
    /// end at all, has.
    #[test]
    fn a_game_that_ended_has_not_run_short() {
        assert!(!ran_short(12_769, 54_000, Some(12_766)));
        assert!(ran_short(12_000, 54_000, Some(12_766)));
        assert!(ran_short(12_769, 54_000, None));
        assert!(!ran_short(54_000, 54_000, None));
    }

    /// Every peer that played to the end ends the game on the same frame.
    #[test]
    fn the_peers_must_agree_on_the_games_end() {
        assert_eq!(game_over_disagreement(&[Some(5), Some(5)]), None);
        assert_eq!(game_over_disagreement(&[None, None]), None);
        assert!(game_over_disagreement(&[Some(5), None]).is_some());
        assert!(game_over_disagreement(&[Some(5), Some(6)]).is_some());
    }
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
    use std::sync::Arc;

    fn watch(frames: &[u32], done: &[bool]) -> Watch {
        Watch {
            frame: Arc::new(frames.iter().map(|&f| AtomicU32::new(f)).collect()),
            done: Arc::new(done.iter().map(|&d| AtomicBool::new(d)).collect()),
            hung: Arc::new(AtomicBool::new(false)),
            catching_up: Arc::new(AtomicBool::new(false)),
        }
    }

    /// A peer at the last frame holds while another is still behind (the
    /// straggler a lossy link left a few frames short), and quits once it
    /// is there too.
    #[test]
    fn a_peer_holds_at_the_end_until_every_peer_is_there() {
        let w = watch(&[9000, 9000, 8996, 9000], &[false; 4]);
        assert!(!w.all_at(9000));
        w.frame[2].store(9000, Ordering::SeqCst);
        assert!(w.all_at(9000));
    }

    /// A peer gone for good (stopped, or killed and not back) is not
    /// waited for; one killed and still rejoining is.
    #[test]
    fn a_peer_gone_for_good_is_not_waited_for() {
        let w = watch(&[9000, 3000, 9000], &[false, false, false]);
        assert!(!w.all_at(9000));
        w.done[1].store(true, Ordering::SeqCst);
        assert!(w.all_at(9000));
    }
}
