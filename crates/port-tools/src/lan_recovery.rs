// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN game's desync-recovery driver: the glue between
//! [`crate::lan_game`]'s loop, [`oxide_hour_net::recovery`] and the logic
//! snapshot ([`crate::logic_snapshot::LogicSnapshot`]). Not in retail.
//!
//! The loop calls three hooks, each a marked line in `lan_game.rs`:
//!
//! 1. [`LanRecovery::new`] once. Recovery runs only under
//!    `NetProfile::Enhanced` and when every human advertised
//!    `CAP_RECOVERY`, so a retail peer never sees a recovery packet.
//! 2. [`LanRecovery::hold`] at the top of every loop pass, before the
//!    network update, with the live logic's snapshot ([`snapshot_of`]): it
//!    services the recovery packets and, while a session runs, keeps the
//!    network alive (`Network::liteupdate`) and tells the loop to run no
//!    logic frame. The loop then still makes idle callbacks, carrying
//!    [`LanRecovery::status`] for the viewer's "Resyncing" banner.
//! 3. [`LanRecovery::on_desync`] where the CRC exchange reports the
//!    mismatch, with the frame the logic runs next (the barrier `F`).
//!
//! On [`RecoveryEvent::Done`] the loop forgets the desync it recorded
//! (`LanGameSummary::desync`, `NetworkCrc::saw_crc_mismatch`,
//! `Network::clear_saw_crc_mismatch`), drops a logic CRC computed before
//! the restore that has not gone out yet, and skips the CRC comparison on
//! the frames where [`LanRecovery::crc_check_armed`] is false; the logic
//! frame is `F` on every peer. On [`RecoveryEvent::Failed`] the desync
//! stands and the game carries on diverged, as retail's does (the CRC
//! exchange stops comparing).

use std::io;
use std::time::Duration;

use oxide_hour_net::network::Network;
use oxide_hour_net::profile::{Capabilities, NetProfile};
use oxide_hour_net::recovery::{
    recovery_negotiated, Recovery, RecoveryConfig, RecoveryEvent, RecoveryFailure, RecoveryRole,
    StateSnapshot, CHUNK_DATA,
};

use crate::headless::StartedGame;
use crate::logic_snapshot::LogicSnapshot;

/// Why [`LanRecovery::on_desync`] did not start a session.
pub const UNAVAILABLE_NOT_NEGOTIATED: &str =
    "recovery unavailable: not negotiated (Enhanced profile and every player's CAP_RECOVERY)";
/// No logic snapshot to send or load.
pub const UNAVAILABLE_NO_SNAPSHOT: &str = "recovery unavailable: no snapshot";
/// The session could not start (attempts used up, nobody to recover with).
pub const UNAVAILABLE_CANNOT_START: &str = "recovery unavailable: no session could start";

impl StateSnapshot for LogicSnapshot<'_, '_> {
    fn capture(&mut self, frame: u32) -> Vec<u8> {
        LogicSnapshot::capture(self, frame)
    }
    fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()> {
        LogicSnapshot::restore(self, frame, bytes)
    }
    fn crc(&self) -> u32 {
        LogicSnapshot::crc(self)
    }
}

/// The live logic's snapshot as recovery uses it, with the test knob that
/// makes a restore fail.
pub struct LanSnapshot<'s, 'c> {
    pub logic: LogicSnapshot<'s, 'c>,
    /// A test knob ([`crate::lan_game::LanGameOptions::fail_restore`]):
    /// every restore fails without touching the logic.
    pub fail_restore: bool,
}

impl StateSnapshot for LanSnapshot<'_, '_> {
    fn capture(&mut self, frame: u32) -> Vec<u8> {
        self.logic.capture(frame)
    }
    fn restore(&mut self, frame: u32, bytes: &[u8]) -> io::Result<()> {
        if self.fail_restore {
            return Err(io::Error::other(
                "the restore failed (fail_restore test knob)",
            ));
        }
        self.logic.restore(frame, bytes)
    }
    fn crc(&self) -> u32 {
        self.logic.crc()
    }
}

/// The running game's logic, borrowed between two frames.
pub fn snapshot_of<'s, 'c>(
    started: &'s mut StartedGame<'_, 'c>,
    fail_restore: bool,
) -> LanSnapshot<'s, 'c> {
    LanSnapshot {
        logic: LogicSnapshot {
            list: &mut *started.list,
            ctx: &mut *started.ctx,
            triggers: started.triggers,
            waypoints: started.waypoints,
            ai_overrides: started.ai_overrides,
            ai_base: Some(started.ai_base),
            kaiju: Some(started.kaiju),
        },
        fail_restore,
    }
}

/// Where a session stands, for the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryPhase {
    /// The game is held while the state crosses.
    Running,
    /// Every peer runs the barrier frame from the host's state.
    Done,
    /// The game carries on diverged.
    Failed(RecoveryFailure),
}

/// The latest session's state, for the viewer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RecoveryStatus {
    /// The barrier frame.
    pub frame: u32,
    pub role: RecoveryRole,
    pub phase: RecoveryPhase,
    /// Chunks across so far (the host: what the slowest client acked).
    pub chunks: u32,
    /// Chunks in all; 0 until the host has captured (or the client has the
    /// offer).
    pub total_chunks: u32,
}

impl RecoveryStatus {
    /// Bytes across so far, approximately (whole chunks).
    pub fn bytes(&self) -> u64 {
        u64::from(self.chunks) * CHUNK_DATA as u64
    }

    /// Bytes in all, approximately.
    pub fn total_bytes(&self) -> u64 {
        u64::from(self.total_chunks) * CHUNK_DATA as u64
    }

    /// The banner's text.
    pub fn text(&self) -> String {
        match self.phase {
            RecoveryPhase::Running if self.total_chunks == 0 => "Resyncing...".to_owned(),
            RecoveryPhase::Running => format!(
                "Resyncing... {}% ({:.1} of {:.1} MB)",
                u64::from(self.chunks) * 100 / u64::from(self.total_chunks),
                self.bytes() as f64 / (1 << 20) as f64,
                self.total_bytes() as f64 / (1 << 20) as f64
            ),
            RecoveryPhase::Done => "Resynced".to_owned(),
            RecoveryPhase::Failed(failure) => format!("Resync failed: {}", failure_text(failure)),
        }
    }
}

/// A failure in a few words.
pub fn failure_text(failure: RecoveryFailure) -> String {
    match failure {
        RecoveryFailure::Timeout => "timed out".to_owned(),
        RecoveryFailure::PeerLost { slot } => format!("player {} left", slot + 1),
        RecoveryFailure::RestoredCrcMismatch { expected, got } => {
            format!("restored CRC {got:#010x}, the host has {expected:#010x}")
        }
        RecoveryFailure::HashMismatch => "the state arrived damaged".to_owned(),
        RecoveryFailure::RestoreError => "the state could not be loaded".to_owned(),
        RecoveryFailure::Aborted => "the host gave up".to_owned(),
    }
}

/// Desync recovery for one LAN game.
pub struct LanRecovery {
    /// `None` when the game did not negotiate recovery.
    recovery: Option<Recovery>,
    status: Option<RecoveryStatus>,
    events: Vec<RecoveryEvent>,
    /// Why recovery did not run, oldest first.
    notes: Vec<&'static str>,
}

impl LanRecovery {
    /// Hook 1: recovery for a game whose humans share `capabilities`,
    /// played with `profile`.
    pub fn new(capabilities: Capabilities, profile: NetProfile) -> Self {
        Self::with_config(capabilities, profile, RecoveryConfig::default())
    }

    pub fn with_config(
        capabilities: Capabilities,
        profile: NetProfile,
        config: RecoveryConfig,
    ) -> Self {
        let on = profile.is_enhanced() && recovery_negotiated(capabilities);
        Self {
            recovery: on.then(|| Recovery::new(config)),
            status: None,
            events: Vec::new(),
            notes: Vec::new(),
        }
    }

    /// Whether this game can recover at all.
    pub fn enabled(&self) -> bool {
        self.recovery.is_some()
    }

    /// Hook 2: services recovery packets; true while a session holds the
    /// game before `logic_frame`, when the loop must run no logic frame.
    pub fn hold(
        &mut self,
        network: &mut Network,
        logic_frame: u32,
        now: Duration,
        snapshot: &mut dyn StateSnapshot,
    ) -> bool {
        let Some(recovery) = self.recovery.as_mut() else {
            return false;
        };
        if recovery.is_frozen() {
            network.liteupdate(logic_frame, now);
        }
        recovery.poll(network, snapshot, now.as_millis() as u64);
        let frozen = recovery.is_frozen();
        let progress = recovery.progress();
        self.absorb();
        if let (Some(status), Some((done, total))) = (self.status.as_mut(), progress) {
            if status.phase == RecoveryPhase::Running {
                status.chunks = done;
                status.total_chunks = total;
            }
        }
        frozen
    }

    /// Hook 3: the CRC exchange found a desync while executing the frame
    /// before `next_frame`. Starts a session with the barrier at
    /// `next_frame`, or returns why not (also kept in
    /// [`LanRecovery::notes`]); the game then carries on as retail's.
    pub fn on_desync(
        &mut self,
        network: &Network,
        next_frame: u32,
        now: Duration,
        snapshot: Option<&mut dyn StateSnapshot>,
    ) -> Result<(), &'static str> {
        let result = match (self.recovery.as_mut(), snapshot) {
            (None, _) => Err(UNAVAILABLE_NOT_NEGOTIATED),
            (Some(_), None) => Err(UNAVAILABLE_NO_SNAPSHOT),
            (Some(recovery), Some(_)) => {
                if recovery.begin(network, next_frame, now.as_millis() as u64) {
                    Ok(())
                } else {
                    Err(UNAVAILABLE_CANNOT_START)
                }
            }
        };
        self.absorb();
        if let Err(note) = result {
            eprintln!("lan: frame {next_frame}: {note}");
            self.notes.push(note);
        }
        result
    }

    /// Moves the session's events here and follows them in the status.
    fn absorb(&mut self) {
        let Some(recovery) = self.recovery.as_mut() else {
            return;
        };
        for event in recovery.take_events() {
            match event {
                RecoveryEvent::Started { frame, role } => {
                    eprintln!("lan: resync at frame {frame} as the {role:?}");
                    self.status = Some(RecoveryStatus {
                        frame,
                        role,
                        phase: RecoveryPhase::Running,
                        chunks: 0,
                        total_chunks: 0,
                    });
                }
                RecoveryEvent::Done { frame, quiet_until } => {
                    eprintln!("lan: resynced at frame {frame} (CRCs compared after {quiet_until})");
                    if let Some(status) = self.status.as_mut() {
                        status.phase = RecoveryPhase::Done;
                        status.chunks = status.total_chunks;
                    }
                }
                RecoveryEvent::Failed { frame, failure } => {
                    eprintln!("lan: resync at frame {frame} failed: {failure:?}");
                    if let Some(status) = self.status.as_mut() {
                        status.phase = RecoveryPhase::Failed(failure);
                    }
                }
                RecoveryEvent::GaveUp => eprintln!("lan: resync given up for this game"),
                RecoveryEvent::Progress { .. } => {}
            }
            self.events.push(event);
        }
    }

    /// Whether the CRC comparison on `frame` counts (false in the quiet
    /// window after a recovery).
    pub fn crc_check_armed(&self, frame: u32) -> bool {
        self.recovery
            .as_ref()
            .is_none_or(|r| r.crc_check_armed(frame))
    }

    /// The latest session's state, kept after it ends.
    pub fn status(&self) -> Option<RecoveryStatus> {
        self.status
    }

    /// The recovery events since the last call.
    pub fn take_events(&mut self) -> Vec<RecoveryEvent> {
        std::mem::take(&mut self.events)
    }

    /// Why recovery did not run, oldest first.
    pub fn notes(&self) -> &[&'static str] {
        &self.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct NoState;

    impl StateSnapshot for NoState {
        fn capture(&mut self, _frame: u32) -> Vec<u8> {
            Vec::new()
        }
        fn restore(&mut self, _frame: u32, _bytes: &[u8]) -> io::Result<()> {
            Err(io::Error::other("none"))
        }
        fn crc(&self) -> u32 {
            0
        }
    }

    #[test]
    fn without_a_snapshot_recovery_reports_itself_unavailable() {
        let mut network = Network::new();
        let mut recovery = LanRecovery::new(Capabilities::LOCAL, NetProfile::Enhanced);
        assert!(recovery.enabled());
        assert!(!recovery.hold(&mut network, 5, Duration::from_secs(1), &mut NoState));
        assert_eq!(
            recovery.on_desync(&network, 5, Duration::from_secs(1), None),
            Err(UNAVAILABLE_NO_SNAPSHOT)
        );
        assert!(recovery.crc_check_armed(5));
        assert_eq!(recovery.notes(), [UNAVAILABLE_NO_SNAPSHOT]);
        assert_eq!(recovery.status(), None);
    }

    #[test]
    fn a_retail_peer_or_the_retail_profile_turns_recovery_off() {
        let network = Network::new();
        for (caps, profile) in [
            (Capabilities::default(), NetProfile::Enhanced),
            (Capabilities::LOCAL, NetProfile::Retail),
        ] {
            let mut recovery = LanRecovery::new(caps, profile);
            assert!(!recovery.enabled());
            assert_eq!(
                recovery.on_desync(&network, 5, Duration::from_secs(1), Some(&mut NoState)),
                Err(UNAVAILABLE_NOT_NEGOTIATED)
            );
        }
    }

    #[test]
    fn the_banner_shows_progress_then_the_outcome() {
        let mut status = RecoveryStatus {
            frame: 600,
            role: RecoveryRole::Client,
            phase: RecoveryPhase::Running,
            chunks: 0,
            total_chunks: 0,
        };
        assert_eq!(status.text(), "Resyncing...");
        status.total_chunks = 4000;
        status.chunks = 1000;
        assert_eq!(status.text(), "Resyncing... 25% (0.4 of 1.8 MB)");
        status.phase = RecoveryPhase::Done;
        assert_eq!(status.text(), "Resynced");
        status.phase = RecoveryPhase::Failed(RecoveryFailure::Timeout);
        assert_eq!(status.text(), "Resync failed: timed out");
    }
}
