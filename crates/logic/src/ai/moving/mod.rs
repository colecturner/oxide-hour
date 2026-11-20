// Based on EA's AIUpdate.cpp, AIStates.cpp, StateMachine.cpp,
// AIPathfind.cpp and Locomotor.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Moving a unit to a position: `aiMoveToPosition`, which puts an idle
//! unit's state machine in `AI_MOVE_TO`; the state's entry adjusts the
//! destination, claims it and asks the pathfinder for a path, which the
//! pathfinder's queue finds (`doPathfind`), and its update takes the
//! path. `aiFollowPath` and `aiFollowExitProductionPath` put it in
//! `AI_FOLLOW_PATH` (or `AI_FOLLOW_EXITPRODUCTION_PATH`), which moves
//! to each point of a list in turn the same way.
//!
//! This file holds what all move states share (the machine, waking,
//! command checks). The rest:
//! - `internal`: `AIInternalMoveToState`, which every move runs inside;
//! - `move_to`, `follow_path`, `waypoint`, `attack_move`, `enter`, `heal`:
//!   one command and its state each;
//! - `temporary`: temporary states (out of the way, quick exit, busy);
//! - `exit`: leaving a state, and going idle;
//! - `path`: asking for paths and moving allies off them;
//! - `locomotor`: `doLocomotor`, steering along the path.
use super::dozer::{cancel_current_task, reset_primary_machine};
use super::jet::intercept_command;
use super::{ai, ai_mut, unsupported, AI_SLEEP, OBJECT_STATUS_AIRBORNE_TARGET};
use crate::contain::relationship;
use crate::locomotor::{
    ALLOW_INVALID_POSITION, DONUT_TIME_DELAY_FRAMES, IS_CLOSE_ENOUGH_DIST_3D, MOVING_BACKWARDS,
    PRECISE_Z_POS, ULTRA_ACCURATE,
};
use crate::logic_crc::with_crc_debug;
use crate::module::{
    AiCommand, AiStateId, AttackMoveToState, AttackStage, CommandSource, DozerPrimary, EnterState,
    FollowPathState, FollowWaypointPathState, LocomotorGoalType, ModuleKind, ModuleState,
    MoveToState, FAST_AS_POSSIBLE, IDLE_COUNTDOWN_DELAY,
};
use crate::object::{
    layer_for_destination, NewObjectContext, ObjectId, ObjectList, INVALID_ID, LAYER_GROUND,
    LAYER_WALL,
};
use crate::pathfind::destination::{
    adjust_destination, adjust_to_possible_destination, snap_closest_goal_position, snap_position,
    valid_movement_position, world_to_cell,
};
use crate::pathfind::follow::{
    compute_point_on_path, debug_describe_object, PATHFIND_CLOSE_ENOUGH,
};
use crate::pathfind::path::{Path, PointOnPath};
use crate::pathfind::search::{
    find_closest_path, find_path, get_move_away_from_path, is_line_passable, patch_path,
};
use crate::pathfind::{
    ai_module, maximum_pathfind_extent, queue_for_path, radius_and_center, remove_goal,
    update_goal, CellType, PATHFIND_CELL_SIZE_F,
};
use crate::physics::is_doing_ground_movement;
use crate::player::{PlayerType, Relationship};
use crate::terrain::ground_height;
use crate::update::{UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use oxide_hour_data::locomotor::APPEARANCE_NAMES;
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::thing::GEOMETRY_BOX;
use std::io;

mod attack_move;
mod enter;
mod exit;
mod follow_path;
mod heal;
mod internal;
mod locomotor;
mod move_to;
mod path;
mod temporary;
mod waypoint;

pub use attack_move::*;
pub use enter::*;
pub(crate) use exit::*;
pub use follow_path::*;
pub use heal::*;
pub(super) use internal::*;
pub(crate) use locomotor::*;
pub use move_to::*;
pub(crate) use path::*;
pub use temporary::*;
pub use waypoint::*;

/// `OBJECT_STATUS_IMMOBILE`, `OBJECT_STATUS_PARACHUTING` and
/// `OBJECT_STATUS_RIDER8`.
pub(super) const OBJECT_STATUS_IMMOBILE: u128 = 1 << 42;
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;
const OBJECT_STATUS_RIDER8: u128 = 1 << 37;

/// `MIN_REPATH_TIME`: frames before a moved goal is pathed to again.
const MIN_REPATH_TIME: u32 = 10;

/// `LOGICFRAMES_PER_SECOND`.
pub(super) const LOGICFRAMES_PER_SECOND: u32 = 30;

/// `OBJECT_STATUS_IS_USING_ABILITY`.
const OBJECT_STATUS_IS_USING_ABILITY: u128 = 1 << 24;

/// `AIAttackMoveToState::ATTACK_RETRY_COUNT` and
/// `ATTACK_CLOSE_ENOUGH_CELLS`.
const ATTACK_RETRY_COUNT: i32 = 5;
const ATTACK_CLOSE_ENOUGH_CELLS: i32 = 8;

/// `KINDOFMASK_FS`, the faction structures.
pub(super) const FACTION_STRUCTURES: [&str; 14] = [
    "FS_FACTORY",
    "FS_BASE_DEFENSE",
    "FS_TECHNOLOGY",
    "FS_SUPPLY_DROPZONE",
    "FS_SUPERWEAPON",
    "FS_BLACK_MARKET",
    "FS_SUPPLY_CENTER",
    "FS_STRATEGY_CENTER",
    "FS_FAKE",
    "FS_INTERNET_CENTER",
    "FS_ADVANCED_TECH",
    "FS_BARRACKS",
    "FS_WARFACTORY",
    "FS_AIRFIELD",
];

/// `DISABLED_HELD`.
const DISABLED_HELD: u32 = 3;

/// `AI_ALERT` and `AI_AGGRESSIVE`, the attitudes that make a computer
/// player's move an attack move.
const AI_ALERT: i32 = 1;
const AI_AGGRESSIVE: i32 = 2;

/// The AI modules whose moves are ported: the base module, the dozer's
/// and worker's (a move from anyone but the player leaves their tasks be),
/// and the supply truck's (whose commands are the base's but docking) and
/// the transport's, which only adds attack orders for its passengers. An
/// assault transport's machine is the plain `AIStateMachine` too, and its
/// base commands are admitted separately where its reset belongs.
/// A hacker's ordinary commands are the base's while it is idle:
/// `HackInternetAIUpdate::aiDoCommand` keeps a command pending only in its
/// `HACK_INTERNET` or `PACKING` state, which
/// [`super::hack::intercept_pending`] handles (and which replays after the
/// pack). A railed transport's AI and script
/// commands are the base's, while [`railed_transport_ignores_player_command`]
/// keeps its player commands from reaching it.
const MOVING_AI_MODULES: [&[u8]; 13] = [
    b"ChinookAIUpdate",
    b"DeliverPayloadAIUpdate",
    b"DeployStyleAIUpdate",
    b"HackInternetAIUpdate",
    b"JetAIUpdate",
    b"MissileAIUpdate",
    b"AIUpdateInterface",
    b"DozerAIUpdate",
    b"RailedTransportAIUpdate",
    b"WorkerAIUpdate",
    b"SupplyTruckAIUpdate",
    b"TransportAIUpdate",
    // Its machine is the plain AIStateMachine.
    b"WanderAIUpdate",
];

/// The machine of an AI module with one.
pub(super) fn machine(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut crate::module::AiMachine {
    ai_mut(list, object, module)
        .machine
        .as_mut()
        .expect("a machine")
}

/// `UpdateModule::setWakeFrame` for the AI module.
fn set_wake_frame(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, module: usize) {
    let o = &list.objects[object];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        UPDATE_SLEEP_NONE,
        phase,
    );
}

/// `AIUpdateInterface::wakeUpNow` (with `SLEEPY_AI`), from outside the
/// module's own update: a module asleep past next frame wakes next frame.
pub(crate) fn wake_up_now(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let next = list.objects[object].modules[module]
        .update
        .map_or(0, |u| u.next_call_frame());
    let wake_frame = if next > ctx.frame {
        next - ctx.frame
    } else {
        UPDATE_SLEEP_NONE
    };
    if wake_frame > UPDATE_SLEEP_NONE {
        set_wake_frame(list, ctx, object, module);
    }
}

/// The mood matrix's controller: a computer player's unit has a mood,
/// a human player's does not.
pub(super) fn is_computer_controlled(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    let player = controlling_player(list, ctx, object);
    ctx.players.players[player].player_type == PlayerType::Computer
}

/// `RailedTransportAIUpdate::aiDoCommand`: a command from the player other
/// than `AICMD_EXECUTE_RAILED_TRANSPORT` and `AICMD_EVACUATE` is ignored
/// before the base command, leaving the machine unchanged. Neither command
/// is modelled in the port, so every player command that reaches this
/// moving dispatch is ignored. `aiIdle` (`ai_player::ai_idle_from`) does
/// not consult this filter yet, so a player's `STOP` still clears a railed
/// transport's machine; AI and script commands continue to the base
/// command.
pub(super) fn railed_transport_ignores_player_command(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> bool {
    if source != CommandSource::Player {
        return false;
    }
    let o = &list.objects[object];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    ctx.things.templates[o.template].behavior_modules[i]
        .name
        .as_slice()
        == b"RailedTransportAIUpdate"
}

/// `AIUpdateInterface::setGoalPositionClipped`: a position from a player
/// is kept half a partition cell inside the map's extent; an aircraft
/// significantly above the terrain keeps at least its current locomotor's
/// preferred height from the edge instead. Any other source gives the
/// position as it is.
fn set_goal_position_clipped(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> [f32; 3] {
    let mut pos = pos;
    if source == CommandSource::Player {
        let mut fudge = list.partition.cell_size * 0.5;
        if kind_of!(
            &ctx.things.templates[list.objects[object].template],
            "AIRCRAFT"
        ) && super::chase::is_significantly_above_terrain(list, ctx, object)
        {
            if let Some(current) = ai(list, object, module).current_locomotor {
                let preferred =
                    ai(list, object, module).locomotor_set.locomotors[current].preferred_height;
                fudge = fudge.max(preferred);
            }
        }
        let [hi_x, hi_y] =
            crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
        // The low corner is the origin; the original checks the low edge
        // before the high one, so the high edge wins where they cross.
        pos[0] = pos[0].max(fudge).min(hi_x - fudge);
        pos[1] = pos[1].max(fudge).min(hi_y - fudge);
    }
    pos
}

/// `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand`, for a
/// player's command: the task the primary machine is running is cancelled
/// before the base command reaches the AI, which would otherwise leave the
/// dozer constructing or repairing while its AI moved.
fn cancel_player_dozer_task(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    // `cancelTask(getCurrentTask())`, whether or not the task's data is
    // still there.
    cancel_current_task(list, ctx, object)?;
    // The second `m_dozerMachine->resetToDefaultState` after the base
    // command: the cancelled task's machine goes back to idle even when
    // another task is still pending for it to resume.
    let d = ai_mut(list, object, module)
        .dozer
        .as_mut()
        .expect("a dozer's primary machine");
    d.primary = DozerPrimary::Idle;
    d.goal = INVALID_ID;
    d.idle_too_long_timestamp = ctx.frame;
    d.is_marked_as_idle = false;
    Ok(())
}

/// What `AssaultTransportAIUpdate::aiDoCommand` records of a command.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum AssaultCommand {
    /// `AICMD_ATTACKMOVE_TO_POSITION`: its goal.
    AttackMove([f32; 3]),
    /// `AICMD_ATTACK_OBJECT`.
    AttackObject,
    /// Every other command.
    Other,
}

/// `AssaultTransportAIUpdate::aiDoCommand`: a command from outside the AI
/// resets the transport's state before the base dispatch, then an attack
/// move keeps its goal and an attack object its flag (a designated target
/// comes only from the deploying shot). `AICMD_IDLE` is
/// [`crate::ai_player::ai_idle_from`]'s, as it also calls the members back.
pub(crate) fn assault_transport_command(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    source: CommandSource,
    command: AssaultCommand,
) {
    if source == CommandSource::Ai {
        return;
    }
    if let Some(state) = ai_mut(list, object, module).assault_transport.as_mut() {
        *state = Default::default();
        match command {
            AssaultCommand::AttackMove(pos) => {
                state.attack_move_goal = pos;
                state.is_attack_move = true;
            }
            AssaultCommand::AttackObject => state.is_attack_object = true,
            AssaultCommand::Other => {}
        }
    }
}

/// [`assault_transport_command`]'s default branch.
pub(super) fn reset_assault_transport_for_command(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    source: CommandSource,
) {
    assault_transport_command(list, object, module, source, AssaultCommand::Other);
}

/// `StateMachine::m_locked` while `AIMoveAndEvacuateState` or
/// `AIMoveAndDeleteState` is current: an external command's `clear` and
/// `setState` are refused, so the machine keeps its state and goals. The
/// base commands still do their own bookkeeping (the blocked flags, and
/// the command source where the original sets it).
pub(super) fn locked_into_reinforcement_run(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> bool {
    // A Chinook's own `MOVE_TO_AND_EVAC` and `HEAD_OFF_MAP` legs use these
    // states in the port but are the original's ordinary, unlocked ones.
    if ai(list, object, module).chinook.is_some() {
        return false;
    }
    matches!(
        ai(list, object, module).machine.as_ref().map(|m| &m.state),
        Some(AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_))
    )
}

#[cfg(test)]
mod tests;
