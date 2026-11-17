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
use crate::module::{Helper, ModuleKind};
use crate::object::{NewObjectContext, ObjectList};
use crate::update::{Phase, UpdateRef};

/// `MSG_SET_LOGICAL_RETALIATION_MODE`.
const MSG_SET_LOGICAL_RETALIATION_MODE: i32 = 1097;
/// `MSG_MESSAGE`, the client-only text caption.
const MSG_MESSAGE: i32 = 1091;
/// `MSG_DO_CHEER`, the multiplayer `MSG_META_ALL_CHEER` hotkey's order.
const MSG_DO_CHEER: i32 = 1077;
/// `MSG_CLEAR_INGAME_POPUP_MESSAGE`, sent when a script's popup closes.
const MSG_CLEAR_INGAME_POPUP_MESSAGE: i32 = 1088;
/// `MSG_SET_REPLAY_CAMERA`, the camera a skirmish records for its replay.
const MSG_SET_REPLAY_CAMERA: i32 = crate::command_list::MSG_SET_REPLAY_CAMERA;
/// `MODELCONDITION_SPECIAL_CHEERING`'s timeout: `LOGICFRAMES_PER_SECOND * 3`.
const CHEER_FRAMES: u32 = 90;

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

/// `GameLogic`'s network-game CRC state (`m_cachedCRCs`,
/// `m_shouldValidateCRCs`) and the `TheNetwork` queries its checks read.
///
/// Opt-in: a frame runs the network path only when its
/// [`crate::frame::FrameHooks::network_crc`] is set. Then the frame's CRC
/// is handed to the driver in [`Self::outgoing`] (retail appends
/// `MSG_LOGIC_CRC(crc, FALSE)` to `TheMessageStream`, which carries it
/// through `TheNetwork` like any command, `GameLogic.cpp:3650-3676`), and
/// each relayed `MSG_LOGIC_CRC` goes to [`handle_network_crc_message`]
/// instead of the recorder's playback comparison, as retail's `if
/// (TheNetwork)` branch comes first (`GameLogicDispatch.cpp:1920-1965`).
#[derive(Debug, Clone, Default)]
pub struct NetworkCrc {
    /// `TheNetwork->getPlayerName(slot)` for each slot, set by the driver
    /// before the frame.
    pub slot_names: [Vec<u16>; iron_dunes_formats::game_info::MAX_SLOTS],
    /// `TheNetwork->isPlayerConnected(slot)` for each slot.
    pub slot_connected: [bool; iron_dunes_formats::game_info::MAX_SLOTS],
    /// Not in retail: the slots whose missing CRC this frame is excused,
    /// set by the driver before the frame from the network (under the
    /// Enhanced profile, a player quitting whose last counted frame is at
    /// or before this one; always empty under Retail). Such a player still
    /// counts as connected here but left before its logic computed the CRC
    /// that executes here, so retail's "Not enough CRCs!" would report a
    /// mismatch nobody has. A CRC missing from any other connected slot is
    /// still a mismatch, as in retail.
    pub slot_crc_excused: [bool; iron_dunes_formats::game_info::MAX_SLOTS],
    /// `TheNetwork->sawCRCMismatch()`. The validation sets it, and the
    /// driver forwards it with `setSawCRCMismatch`; once set, retail stops
    /// validating (`GameLogic.cpp:2555`).
    pub saw_crc_mismatch: bool,
    /// The CRC this frame computed, for the driver to send as
    /// `MSG_LOGIC_CRC(crc, FALSE)`. The frame sets it; the driver takes it.
    pub outgoing: Option<u32>,
    /// The most recent validation, whether or not it matched.
    pub last_check: Option<NetworkCrcCheck>,
    /// The validation that set [`Self::saw_crc_mismatch`].
    pub mismatch: Option<NetworkCrcCheck>,
    /// `m_cachedCRCs`, keyed by player index.
    cached: std::collections::BTreeMap<i32, u32>,
    /// `m_shouldValidateCRCs`.
    should_validate: bool,
    /// Not in retail: the slots whose CRC is in [`Self::cached`], for
    /// [`Self::slot_crc_excused`].
    cached_slots: [bool; iron_dunes_formats::game_info::MAX_SLOTS],
}

/// One `processCommandList` CRC validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NetworkCrcCheck {
    /// `TheGameLogic->getFrame()` while the CRC messages were dispatched.
    pub frame: u32,
    /// `m_cachedCRCs` in player-index order: (player index, CRC).
    pub crcs: Vec<(i32, u32)>,
    /// The connected players counted against the cache.
    pub num_players: usize,
    /// The comparison failed (too few CRCs or two different values).
    pub mismatch: bool,
}

impl NetworkCrc {
    /// The start of `processCommandList` (`GameLogic.cpp:2542-2543`).
    pub(crate) fn begin_command_list(&mut self) {
        self.cached.clear();
        self.should_validate = false;
        self.cached_slots = [false; iron_dunes_formats::game_info::MAX_SLOTS];
    }

    /// Not in retail: every connected slot without a CRC this frame is
    /// excused ([`Self::slot_crc_excused`]), and there is at least one.
    fn missing_crcs_excused(&self) -> bool {
        let mut missing = (0..self.slot_connected.len())
            .filter(|&slot| self.slot_connected[slot] && !self.cached_slots[slot])
            .peekable();
        missing.peek().is_some() && missing.all(|slot| self.slot_crc_excused[slot])
    }

    /// The end of `processCommandList` (`GameLogic.cpp:2555-2603`): once
    /// the local player's CRC was in this frame's commands, every
    /// connected player must have sent one and all must agree.
    pub(crate) fn validate(&mut self, frame: u32) {
        if !self.should_validate || self.saw_crc_mismatch {
            return;
        }
        let num_players = self.slot_connected.iter().filter(|&&c| c).count();
        let mut mismatch = false;
        if self.cached.len() < num_players && !self.missing_crcs_excused() {
            // "Not enough CRCs!"
            mismatch = true;
        } else {
            let mut values = self.cached.values();
            if let Some(validator) = values.next() {
                for value in values {
                    if value != validator {
                        mismatch = true;
                    }
                }
            }
        }
        let check = NetworkCrcCheck {
            frame,
            crcs: self.cached.iter().map(|(&p, &c)| (p, c)).collect(),
            num_players,
            mismatch,
        };
        if mismatch {
            self.saw_crc_mismatch = true;
            self.mismatch = Some(check.clone());
        }
        self.last_check = Some(check);
    }
}

/// `logicMessageDispatcher`'s `MSG_LOGIC_CRC` case with `TheNetwork` set
/// (`GameLogicDispatch.cpp:1920-1955`): the sender's slot is found by its
/// network name; a CRC from a disconnected or unknown slot is ignored, the
/// local player's own CRC arms the validation, and the value is cached by
/// player index.
pub(crate) fn handle_network_crc_message(
    ctx: &NewObjectContext<'_>,
    net: &mut NetworkCrc,
    msg: &Message,
) -> io::Result<()> {
    let Some(MessageArgument::Integer(value)) = msg.arguments.first() else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "MSG_LOGIC_CRC has no integer CRC argument",
        ));
    };
    let Some(player) = ctx
        .players
        .players
        .get(msg.player as usize)
        .filter(|_| msg.player >= 0 && (msg.player as usize) < ctx.players.player_count)
    else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("MSG_LOGIC_CRC from unknown player {}", msg.player),
        ));
    };
    let slot = (0..net.slot_names.len()).find(|&slot| {
        player.player_type == crate::player::PlayerType::Human
            && net.slot_names[slot] == player.display_name
    });
    let Some(slot) = slot else {
        return Ok(());
    };
    if !net.slot_connected[slot] {
        return Ok(());
    }
    if msg.player as usize == ctx.players.local {
        net.should_validate = true;
    }
    net.cached.insert(msg.player, *value as u32);
    net.cached_slots[slot] = true;
    Ok(())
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
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &Message,
    group: &mut Option<u32>,
) -> io::Result<bool> {
    match msg.kind {
        // `AIGroup::groupCheer` (`AIGroup.cpp:2775-2786`): every member,
        // in the group's order, cheers for three seconds.
        MSG_DO_CHEER => {
            if let Some(id) = *group {
                for object in list.ai_group_members(id) {
                    set_special_model_condition_state(
                        list,
                        ctx.frame,
                        object,
                        crate::art::condition_bit("SPECIAL_CHEERING"),
                        CHEER_FRAMES,
                    );
                }
            }
            Ok(true)
        }
        // Both only reach the client (`TheInGameUI->clearPopupMessageData`
        // and, in playback, the tactical view); logic does nothing.
        MSG_CLEAR_INGAME_POPUP_MESSAGE | MSG_SET_REPLAY_CAMERA => Ok(true),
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

/// `Object::setSpecialModelConditionState`: the special conditions are
/// cleared, `set` is set, and the object's `ObjectSMCHelper` sleeps until
/// `frames` (at least one) from now, when its update clears them again
/// ([`clear_special_model_condition_states`]). `ObjectHelper::sleepUntil`
/// does nothing for a destroyed object.
pub(crate) fn set_special_model_condition_state(
    list: &mut ObjectList,
    now: u32,
    object: usize,
    set: u128,
    frames: u32,
) {
    clear_special_model_condition_states(list, object);
    list.objects[object].module_conditions |= set;
    let frames = frames.max(1);
    if list.objects[object].status & crate::object::OBJECT_STATUS_DESTROYED != 0 {
        return;
    }
    let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| m.kind == ModuleKind::Helper(Helper::SpecialModelCondition))
    else {
        return;
    };
    let at = UpdateRef { object, module };
    list.sleepy_updates
        .set_wake_frame(&mut list.objects, at, now, frames, Phase::Normal);
}

/// `Object::clearSpecialModelConditionStates`: only `SPECIAL_CHEERING` is
/// special. `m_smcUntil` is the helper's own wake frame in the port.
pub(crate) fn clear_special_model_condition_states(list: &mut ObjectList, object: usize) {
    list.objects[object].module_conditions &= !crate::art::condition_bit("SPECIAL_CHEERING");
}

#[cfg(test)]
mod tests {
    use super::NetworkCrc;

    /// Three connected players (slots 0-2), CRCs in from slots 0 and 1
    /// (slot 2's is missing); `excused` are the slots the network excuses.
    fn two_of_three(crc: u32, other: u32, excused: &[usize]) -> NetworkCrc {
        let mut net = NetworkCrc::default();
        net.slot_connected[..3].fill(true);
        for &slot in excused {
            net.slot_crc_excused[slot] = true;
        }
        net.should_validate = true;
        net.cached.insert(0, crc);
        net.cached.insert(1, other);
        net.cached_slots[..2].fill(true);
        net
    }

    /// A connected player's CRC is missing and nobody is leaving: "Not
    /// enough CRCs!" (as under Retail, whose network never excuses one).
    #[test]
    fn a_missing_crc_from_a_player_not_leaving_is_a_mismatch() {
        let mut net = two_of_three(0x1234, 0x1234, &[]);
        net.validate(944);
        assert!(net.saw_crc_mismatch);
        assert_eq!(net.mismatch.as_ref().map(|c| c.num_players), Some(3));
    }

    /// Another player's excuse does not cover a missing CRC.
    #[test]
    fn an_excuse_covers_only_its_own_slot() {
        let mut net = two_of_three(0x1234, 0x1234, &[1]);
        net.validate(944);
        assert!(net.saw_crc_mismatch);
    }

    /// The missing CRC is a quitter's, excused on its last counted frame:
    /// the CRCs in are compared, and they agree.
    #[test]
    fn a_quitters_missing_crc_is_excused() {
        let mut net = two_of_three(0x1234, 0x1234, &[2]);
        net.validate(944);
        assert!(!net.saw_crc_mismatch);
        let check = net.last_check.expect("validated");
        assert!(!check.mismatch);
        assert_eq!(check.crcs, [(0, 0x1234), (1, 0x1234)]);
    }

    /// With the quitter excused, two different values still mismatch.
    #[test]
    fn an_excused_quitter_does_not_hide_different_crcs() {
        let mut net = two_of_three(0x1234, 0x5678, &[2]);
        net.validate(944);
        assert!(net.saw_crc_mismatch);
    }
}
