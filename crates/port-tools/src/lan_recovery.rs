// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The LAN game's desync-recovery driver: the glue between
//! [`crate::lan_game`]'s loop and [`iron_dunes_net::recovery`]. Not in
//! retail.
//!
//! The loop calls three hooks, each a marked line in `lan_game.rs`:
//!
//! 1. [`LanRecovery::new`] once, with the capabilities every human shares;
//!    recovery runs only when they include `CAP_RECOVERY`, so a retail peer
//!    never sees a recovery packet.
//! 2. [`LanRecovery::hold`] at the top of every loop pass, before the
//!    network update: it services the recovery packets and, while a session
//!    runs, keeps the network alive (`Network::liteupdate`) and tells the
//!    loop to run no logic frame.
//! 3. [`LanRecovery::on_desync`] where the CRC exchange reports the
//!    mismatch, with the frame the logic runs next (the barrier).
//!
//! Today no logic snapshot exists, so `on_desync` reports "recovery
//! unavailable: no snapshot" and the game carries on as retail's does.
//!
//! ## Plugging in the snapshot
//!
//! The save system implements [`StateSnapshot`] over the live logic (an
//! adapter borrowing `started.list` and `started.ctx`):
//!
//! - `capture(frame)`: the full logic state between frames (everything a
//!   later `GameLogic::update` reads: objects, players, teams, AI, scripts,
//!   partition, pathfinder, terrain changes, the logic random state, the
//!   frame counter and `NetworkCrc`'s cached CRCs), callable on a live game
//!   without reordering anything the logic iterates;
//! - `restore(frame, bytes)`: replace the running logic state mid-game
//!   while the network and the viewer stay up, leaving the frame counter at
//!   `frame` (and signal the viewer to rebuild its drawables);
//! - `crc()`: `GameLogic::getCRC` of the current state, the same value the
//!   CRC exchange sends, evaluated before any frame runs.
//!
//! Then the loop passes `Some(&mut adapter)` instead of `None` to `hold`
//! and `on_desync`, and on [`RecoveryEvent::Done`] (from
//! [`LanRecovery::take_events`]) clears the desync it recorded
//! (`summary.desync`, `NetworkCrc::saw_crc_mismatch`,
//! `Network::clear_saw_crc_mismatch`) and skips the CRC comparison on
//! frames where [`LanRecovery::crc_check_armed`] is false.

use std::io;
use std::time::Duration;

use iron_dunes_net::network::Network;
use iron_dunes_net::profile::Capabilities;
use iron_dunes_net::recovery::{
    recovery_negotiated, Recovery, RecoveryConfig, RecoveryEvent, StateSnapshot,
};

/// Why [`LanRecovery::on_desync`] did not start a session.
pub const UNAVAILABLE_NOT_NEGOTIATED: &str = "recovery unavailable: not every player supports it";
/// No logic snapshot to send or load.
pub const UNAVAILABLE_NO_SNAPSHOT: &str = "recovery unavailable: no snapshot";
/// The session could not start (attempts used up, nobody to recover with).
pub const UNAVAILABLE_CANNOT_START: &str = "recovery unavailable: no session could start";

/// Stands in for the snapshot while servicing packets without one. No
/// session starts without a real snapshot, so it is never captured from or
/// restored into.
struct NoSnapshot;

impl StateSnapshot for NoSnapshot {
    fn capture(&mut self, _frame: u32) -> Vec<u8> {
        Vec::new()
    }
    fn restore(&mut self, _frame: u32, _bytes: &[u8]) -> io::Result<()> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            UNAVAILABLE_NO_SNAPSHOT,
        ))
    }
    fn crc(&self) -> u32 {
        0
    }
}

/// Desync recovery for one LAN game.
pub struct LanRecovery {
    /// `None` when the game did not negotiate recovery.
    recovery: Option<Recovery>,
    /// Why recovery did not run, oldest first.
    notes: Vec<&'static str>,
}

impl LanRecovery {
    /// Hook 1: recovery for a game whose humans share `capabilities`.
    pub fn new(capabilities: Capabilities) -> Self {
        Self::with_config(capabilities, RecoveryConfig::default())
    }

    pub fn with_config(capabilities: Capabilities, config: RecoveryConfig) -> Self {
        Self {
            recovery: recovery_negotiated(capabilities).then(|| Recovery::new(config)),
            notes: Vec::new(),
        }
    }

    /// Hook 2: services recovery packets; true while a session holds the
    /// game before `logic_frame`, when the loop must run no logic frame
    /// (it sleeps and comes back).
    pub fn hold(
        &mut self,
        network: &mut Network,
        logic_frame: u32,
        now: Duration,
        snapshot: Option<&mut dyn StateSnapshot>,
    ) -> bool {
        let Some(recovery) = self.recovery.as_mut() else {
            return false;
        };
        if recovery.is_frozen() {
            network.liteupdate(logic_frame, now);
        }
        let mut none = NoSnapshot;
        let snapshot: &mut dyn StateSnapshot = match snapshot {
            Some(snapshot) => snapshot,
            None => &mut none,
        };
        recovery.poll(network, snapshot, now.as_millis() as u64);
        recovery.is_frozen()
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
        if let Err(note) = result {
            eprintln!("lan: frame {next_frame}: {note}");
            self.notes.push(note);
        }
        result
    }

    /// Whether the CRC comparison on `frame` counts (false in the quiet
    /// window after a recovery).
    pub fn crc_check_armed(&self, frame: u32) -> bool {
        self.recovery
            .as_ref()
            .is_none_or(|r| r.crc_check_armed(frame))
    }

    /// The recovery events since the last call.
    pub fn take_events(&mut self) -> Vec<RecoveryEvent> {
        self.recovery
            .as_mut()
            .map(Recovery::take_events)
            .unwrap_or_default()
    }

    /// Why recovery did not run, oldest first.
    pub fn notes(&self) -> &[&'static str] {
        &self.notes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_snapshot_recovery_reports_itself_unavailable() {
        let mut network = Network::new();
        let mut recovery = LanRecovery::new(Capabilities::LOCAL);
        assert!(!recovery.hold(&mut network, 5, Duration::from_secs(1), None));
        assert_eq!(
            recovery.on_desync(&network, 5, Duration::from_secs(1), None),
            Err(UNAVAILABLE_NO_SNAPSHOT)
        );
        assert!(!recovery.hold(&mut network, 5, Duration::from_secs(1), None));
        assert!(recovery.crc_check_armed(5));
        assert_eq!(recovery.notes(), [UNAVAILABLE_NO_SNAPSHOT]);
    }

    #[test]
    fn a_retail_peer_in_the_game_turns_recovery_off() {
        let network = Network::new();
        let mut recovery = LanRecovery::new(Capabilities::default());
        assert_eq!(
            recovery.on_desync(&network, 5, Duration::from_secs(1), None),
            Err(UNAVAILABLE_NOT_NEGOTIATED)
        );
    }
}
