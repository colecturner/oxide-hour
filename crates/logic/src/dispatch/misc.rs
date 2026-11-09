// Based on EA's GameLogicDispatch.cpp, Recorder.cpp and Player.cpp; see
// reference/ea-GameLogic.cpp, reference/ea-Player.cpp and
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/Recorder.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MSG_LOGIC_CRC` (1095), `MSG_SET_LOGICAL_RETALIATION_MODE` (1097),
//! `MSG_MESSAGE` (1091) and `MSG_CLEAR_GAME_DATA` (27).
//!
//! `1095` is `RecorderClass::handleCRCMessage` (`Recorder.cpp:981-1016`)
//! over `CRCInfo`'s FIFO (`:927-979`): a message with `fromPlayback == true`
//! is a locally computed CRC and is queued; a recorded message
//! (`fromPlayback == false`) pops the oldest queued value and compares it
//! when the issuing player is the replay's local slot (or there is no local
//! slot). A mismatch is recorded for the driver/test; retail only logs it
//! and keeps running, so this handler does too.
//!
//! The `CRCInfo` singleton lives in a thread-local because the dispatcher's
//! fixed handler signature has no place for it; retail's is likewise one
//! global `TheRecorder->m_crcInfo`.
use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;

use super::Message;
use crate::command_list::{MessageArgument, MSG_CLEAR_GAME_DATA, MSG_LOGIC_CRC};
use crate::object::{NewObjectContext, ObjectList};

/// `MSG_SET_LOGICAL_RETALIATION_MODE`.
const MSG_SET_LOGICAL_RETALIATION_MODE: i32 = 1097;
/// `MSG_MESSAGE`, the client-only text caption.
const MSG_MESSAGE: i32 = 1091;

/// The CRC values and comparison state of one playback, mirroring
/// `CRCInfo` plus the crash detail retail logs.
#[derive(Debug, Clone, Default)]
struct CrcInfo {
    /// `CRCInfo::m_localPlayer`: the header's ASCII local slot.
    local_player: i32,
    /// `CRCInfo::m_data`: computed CRCs awaiting their recorded partner.
    fifo: VecDeque<u32>,
    /// `CRCInfo::m_sawCRCMismatch`.
    saw_mismatch: bool,
    /// The first mismatch, for tests and the replay driver.
    first_mismatch: Option<CrcMismatch>,
    /// Every computed CRC by frame, oldest first. Retail keeps this in
    /// `GameLogic`'s CRC cache; the driver uses it to compare by interval.
    history: Vec<(u32, u32)>,
}

/// One failed `CRCInfo` comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CrcMismatch {
    /// `TheGameLogic->getFrame()` when the recorded value was dispatched.
    pub frame: u32,
    /// The issuing player index from the recorded message.
    pub player: i32,
    /// `CRCInfo::readCRC()`, the locally computed value.
    pub computed: u32,
    /// The recorded value in the replay file.
    pub recorded: u32,
}

thread_local! {
    static CRC_INFO: RefCell<CrcInfo> = RefCell::new(CrcInfo::default());
}

/// Start a playback's CRC bookkeeping: `m_crcInfo->setLocalPlayer(
/// header.localPlayerIndex)` (`Recorder.cpp:1127-1129`). Clears the FIFO,
/// mismatch and history.
pub fn reset_crc_info(local_player: i32) {
    CRC_INFO.with(|info| {
        *info.borrow_mut() = CrcInfo {
            local_player,
            ..CrcInfo::default()
        }
    });
}

/// Record a computed frame CRC in the history. The caller posts the matching
/// `MSG_LOGIC_CRC(playback=true)` so the FIFO gets it through the ordinary
/// handler.
pub fn record_crc(frame: u32, value: u32) {
    CRC_INFO.with(|info| info.borrow_mut().history.push((frame, value)));
}

/// Every computed CRC by frame, oldest first.
pub fn crc_history() -> Vec<(u32, u32)> {
    CRC_INFO.with(|info| info.borrow().history.clone())
}

/// The first `CRCInfo` mismatch, if any.
pub fn crc_mismatch() -> Option<CrcMismatch> {
    CRC_INFO.with(|info| info.borrow().first_mismatch)
}

/// `RecorderClass::handleCRCMessage`'s comparison (`Recorder.cpp:981-1016`).
fn handle_crc_message(ctx: &NewObjectContext<'_>, msg: &Message) -> io::Result<()> {
    let Some(MessageArgument::Integer(recorded)) = msg.arguments.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MSG_LOGIC_CRC has no integer CRC argument",
        ));
    };
    let Some(MessageArgument::Boolean(from_playback)) = msg.arguments.get(1) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MSG_LOGIC_CRC has no playback boolean argument",
        ));
    };
    let recorded = *recorded as u32;

    if *from_playback {
        // `m_crcInfo->addCRC(newCRC)` (`Recorder.cpp:985-987`).
        CRC_INFO.with(|info| info.borrow_mut().fifo.push_back(recorded));
        return Ok(());
    }

    if msg.player < 0 || msg.player as usize >= ctx.players.player_count {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "MSG_LOGIC_CRC from player {} outside the {} players in use",
                msg.player, ctx.players.player_count
            ),
        ));
    }

    CRC_INFO.with(|info| {
        let mut info = info.borrow_mut();
        let local_player = info.local_player;
        let same_player = if local_player < 0 {
            true
        } else {
            let local_name = format!("player{local_player}");
            if let Some(player) = ctx.players.players.get(msg.player as usize) {
                player.name == local_name.as_bytes()
            } else {
                true
            }
        };
        if !same_player {
            // Another peer's copy of the same interval: skipped.
            return;
        }
        // `CRCInfo::readCRC` returns zero for an empty FIFO.
        let computed = info.fifo.pop_front().unwrap_or(0);
        if ctx.frame > 0 && recorded != computed && !info.saw_mismatch {
            info.saw_mismatch = true;
            info.first_mismatch = Some(CrcMismatch {
                frame: ctx.frame,
                player: msg.player,
                computed,
                recorded,
            });
        }
    });
    Ok(())
}

/// `MSG_SET_LOGICAL_RETALIATION_MODE`: `arg0.integer` names the player and
/// `arg1.boolean` is `setLogicalRetaliationModeEnabled`
/// (`GameLogicDispatch.cpp:627-641`, `Player.h:666-667`).
fn handle_retaliation(ctx: &mut NewObjectContext<'_>, msg: &Message) -> io::Result<()> {
    let player = match msg.arguments.first() {
        Some(MessageArgument::Integer(value)) => *value,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MSG_SET_LOGICAL_RETALIATION_MODE has no integer player argument",
            ))
        }
    };
    let enable = match msg.arguments.get(1) {
        Some(MessageArgument::Boolean(value)) => *value,
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "MSG_SET_LOGICAL_RETALIATION_MODE has no boolean argument",
            ))
        }
    };
    let player = ctx
        .players
        .players
        .get_mut(player as usize)
        .filter(|_| player >= 0)
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("retaliation message for unknown player {player}"),
            )
        })?;
    player.set_retaliation_mode_enabled(enable);
    Ok(())
}

/// Handle `msg` if its type belongs here.
pub fn handle(
    _list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    _group: &mut Option<u32>,
) -> io::Result<bool> {
    match msg.kind {
        MSG_LOGIC_CRC => {
            handle_crc_message(ctx, msg)?;
            Ok(true)
        }
        MSG_SET_LOGICAL_RETALIATION_MODE => {
            handle_retaliation(ctx, msg)?;
            Ok(true)
        }
        // `MSG_MESSAGE` only draws its caption in the client
        // (`GameLogicDispatch.cpp:1755-1785`); logic does nothing. This is a
        // registered no-op, not an unported message.
        MSG_MESSAGE => Ok(true),
        // `MSG_CLEAR_GAME_DATA` is skipped by playback (`Recorder.cpp:
        // 1245-1254`). If one is dispatched anyway, the original clears the
        // whole game; that path is not ported, so stop explicitly.
        MSG_CLEAR_GAME_DATA => Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "MSG_CLEAR_GAME_DATA (27): GameLogic::clearGameData is not ported",
        )),
        _ => Ok(false),
    }
}
