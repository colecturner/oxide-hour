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
use iron_dunes_data::locomotor::APPEARANCE_NAMES;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::GEOMETRY_BOX;
use std::io;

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

/// `AIUpdateInterface::aiMoveToPosition`, through `aiDoCommand`: the
/// dead, and a computer player's units asleep, ignore it. Then
/// `privateMoveToPosition`: an immobile or disabled object stays; an
/// idle unit's machine is cleared (the idle state has no exit), its
/// goal set where it is told (a player's command is clipped inside the
/// map's extent), its blocked state cleared, the command's source kept,
/// and it enters `AI_MOVE_TO`. Each change of state wakes the module.
/// A unit busy with something else would move in a temporary state,
/// which is not ported. A module that overrides `aiDoCommand` (a flight
/// deck on an airfield, whose own command only records the order) handles
/// it before the base move; another AI module's move is not ported.
pub fn ai_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    ai_move_to_position_even_if_sleeping(list, ctx, object, module, pos, source)
}

/// `AIUpdateInterface::aiMoveToPositionEvenIfSleeping`: the same, but the
/// unit's sleeping mood does not stop it (out of the way of construction).
pub fn ai_move_to_position_even_if_sleeping(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // The even-if-sleeping command is a separate entry point; the wrapper
    // already reset the state when it came through there.
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    let dead = o.effectively_dead;
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    let dozer = name == b"DozerAIUpdate" || name == b"WorkerAIUpdate";
    let immobile = kind_of!(thing, "IMMOBILE");
    if dozer {
        // `DozerAIUpdate::aiDoCommand` and `WorkerAIUpdate::aiDoCommand`
        // clear this before they ask whether the command is allowed.
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
    }
    if dead {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        // `isAllowedToRespondToAiCommands`: the Spectre gunship and other
        // modules that forbid player commands ignore them before dispatch.
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    // An assault transport's machine is the plain AIStateMachine.
    if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        // `aiMoveToPosition` dispatches through the virtual `aiDoCommand`,
        // so a behavior that overrides it (a flight deck on an airfield,
        // which records the order and never calls the base) handles the
        // command before the base's private move. Only a module with no
        // such handling still stops.
        if intercept_command(list, ctx, object, module, AiCommand::MoveTo(pos), source)? {
            return Ok(());
        }
        return Err(unsupported(&format!(
            "moving a unit with {}, to a position, is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    if dozer && source == CommandSource::Player {
        cancel_player_dozer_task(list, ctx, object, module)?;
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `clear`, `setGoalPosition` and `setState` are refused while the
        // machine is locked; `privateMoveToPosition` still clears the
        // blocked flags, and keeps a non-AI command's source.
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        if source != CommandSource::Ai {
            state.last_command_source = source;
        }
        return Ok(());
    }
    // `HackInternetAIUpdate::aiDoCommand` keeps a command pending before
    // `privateMoveToPosition`, whose own disabled check comes later: a
    // contained hacker (`DISABLED_HELD`) still packs and replays it.
    if super::hack::intercept_pending(list, ctx, object, module, AiCommand::MoveTo(pos), source)? {
        return Ok(());
    }
    if immobile || list.objects[object].disabled_mask != 0 {
        return Ok(());
    }
    if intercept_command(list, ctx, object, module, AiCommand::MoveTo(pos), source)? {
        return Ok(());
    }
    if source == CommandSource::Ai && !crate::ai::is_idle_now(list, object, module) {
        // Generated internally, perhaps by the state itself, which may not
        // take kindly to being booted out: it moves for 20 seconds.
        // `setTemporaryState` neither clears nor sets the machine's state,
        // so nothing notifies the module: it wakes when its path arrives.
        machine(list, object, module).goal_position =
            set_goal_position_clipped(list, ctx, object, module, pos, source);
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        set_temporary_move_to(list, ctx, object, module)?;
        return Ok(());
    }
    // AIStateMachine::clear: StateMachine::clear and internalClear.
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    wake_up_now(list, ctx, object, module);
    // setGoalPositionClipped.
    machine(list, object, module).goal_position =
        set_goal_position_clipped(list, ctx, object, module, pos, source);
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    enter_move_to(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::aiMoveToObject`, through `aiDoCommand`, then
/// `privateMoveToObject`: the assault transport's default command resets it
/// first, then an immobile or disabled object stays; the machine
/// is cleared, the object its goal (and the object's position its goal
/// position), and it enters `AI_MOVE_TO`.
pub(crate) fn ai_move_to_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let id = list.objects[goal].id;
    // The hack override keeps a command pending before the base
    // `privateMoveToObject`, whose own disabled check comes later.
    if super::hack::intercept_pending(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveToObject(id),
        source,
    )? {
        return Ok(());
    }
    let o = &list.objects[object];
    if kind_of!(&ctx.things.templates[o.template], "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateMoveToObject`'s clear, goal object and state are
        // refused while the machine is locked; the blocked flags and the
        // command source are still set.
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
        state.last_command_source = source;
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveToObject(id),
        source,
    )? {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let (id, position) = (list.objects[goal].id, list.objects[goal].position);
    wake_up_now(list, ctx, object, module);
    let m = machine(list, object, module);
    m.goal_object = id;
    m.goal_position = position;
    let state = ai_mut(list, object, module);
    state.blocked_frames = 0;
    state.is_blocked = false;
    state.is_blocked_and_stuck = false;
    state.last_command_source = source;
    enter_move_to(list, ctx, object, module)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::isClearingMines`: attacking with a current weapon
/// that carries the anti-mine bit. The goal object is not part of it.
fn is_clearing_mines(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    // `OBJECT_STATUS_IS_ATTACKING`.
    const OBJECT_STATUS_IS_ATTACKING: u128 = 1 << 23;
    if list.objects[object].status & OBJECT_STATUS_IS_ATTACKING == 0 {
        return false;
    }
    let Some(weapon) = super::attack::current_weapon_template(list, ctx, object) else {
        return false;
    };
    weapon.anti_mask & iron_dunes_data::weapon::WEAPON_ANTI_MINE != 0
}

/// `AIUpdateInterface::aiFollowPath` (or, with `exit_production`,
/// `aiFollowExitProductionPath`), through `aiDoCommand` as
/// [`ai_move_to_position`] is, then `privateFollowPath`: an immobile or
/// disabled object stays; an idle unit's machine is cleared (the idle
/// state has no exit), its goal set to the path's last point, the path
/// kept as the goal path, the command's source kept, the object to
/// ignore as an obstacle taken, and it enters the follow-path state. A
/// busy unit, whose state would exit first, is not ported. A dozer's or
/// worker's default command clears `ACTIVELY_CONSTRUCTING`; a player's
/// cancels the task it is running before going to the base command, then
/// resets its dozer machine.
#[allow(clippy::too_many_arguments)]
pub fn ai_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
    ignore: ObjectId,
    source: CommandSource,
    exit_production: bool,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = AiCommand::FollowPath {
        path: path.clone(),
        ignore,
        exit_production,
    };
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    private_follow_path(
        list,
        ctx,
        object,
        module,
        path,
        ignore,
        source,
        exit_production,
    )
}

/// `aiDoCommand`'s `AICMD_FOLLOW_PATH` past the overrides, then
/// `privateFollowPath`; see [`ai_follow_path`].
#[allow(clippy::too_many_arguments)]
fn private_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
    ignore: ObjectId,
    source: CommandSource,
    exit_production: bool,
) -> io::Result<()> {
    if exit_production && ai(list, object, module).jet.is_some() {
        return super::jet::follow_exit_production_path(list, ctx, object, module, ignore, source);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    let worker = name == b"WorkerAIUpdate";
    let dozer = name == b"DozerAIUpdate";
    if worker || dozer {
        // WorkerAIUpdate::aiDoCommand and DozerAIUpdate::aiDoCommand: any
        // command stops showing it building; the machines exist, and the
        // default command (repair and resume construction have their own
        // arms and never come here) from a player cancels the task it is
        // doing before going to the base's command, then resets its dozer
        // machine. A command not from a player leaves its task.
        list.objects[object].module_conditions &=
            !crate::art::condition_bit("ACTIVELY_CONSTRUCTING");
        if source == CommandSource::Player {
            cancel_current_task(list, ctx, object)?;
        }
    } else if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        // An assault transport's machine is the plain AIStateMachine.
        return Err(unsupported(&format!(
            "a unit with {} following a path is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    let o = &list.objects[object];
    // Object::isMobile.
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateFollowPath`'s clear, goal position and state are refused
        // while the machine is locked. `AIStateMachine::setGoalPath` does
        // not check the lock, and the source and ignored obstacle are the
        // AI's own, so they still change.
        let m = machine(list, object, module);
        if let Some(&goal) = path.last() {
            m.goal_position = goal;
        }
        m.goal_path = path;
        let state = ai_mut(list, object, module);
        state.last_command_source = source;
        state.ignore_obstacle = ignore;
        return Ok(());
    }
    if !crate::ai::is_idle_now(list, object, module) {
        exit_state_to_clear(list, ctx, object, module)?;
    }
    // AIStateMachine::clear: StateMachine::clear and internalClear, the
    // goal path, and friend_notifyStateMachineChanged.
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    let m = machine(list, object, module);
    if let Some(&goal) = path.last() {
        m.goal_position = goal;
    }
    m.goal_path = path;
    let state = ai_mut(list, object, module);
    state.last_command_source = source;
    state.ignore_obstacle = ignore;
    enter_follow_path(list, ctx, object, module, exit_production)?;
    if (worker || dozer) && source == CommandSource::Player {
        // When a player issues commands, the dozer re-evaluates what it is
        // doing.
        reset_primary_machine(list, ctx, object);
    }
    if worker && is_clearing_mines(list, ctx, object) && ai(list, object, module).number_boxes > 0 {
        // If clearing mines, the worker drops any boxes it was carrying.
        ai_mut(list, object, module).number_boxes = 0;
    }
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIUpdateInterface::aiFollowPathAppend` through `aiDoCommand` and
/// `privateFollowPathAppend` (`reference/ea-AIUpdate.cpp:2691-2692,
/// 3351-3380`): a mid-path follow gets the point added to its goal path (not
/// when it is already the last one, as `AIStateMachine::addToGoalPath`
/// does); a unit already moving keeps its goal as the path's first point and
/// then follows on to the new one; an idle unit follows to the point alone.
/// The command goes through the `aiDoCommand` overrides as itself, so a jet
/// that keeps it pending joins the point to its movement only when it is done
/// (`JetAIUpdate`'s `m_mostRecentCommand` holds `AICMD_FOLLOW_PATH_APPEND`).
/// `privateFollowPathAppend` calls `privateFollowPath` directly, past the
/// overrides.
pub fn ai_follow_path_append(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    reset_assault_transport_for_command(list, object, module, source);
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::FollowPathAppend(pos),
        source,
    )? {
        return Ok(());
    }
    let effectively_moving =
        ai(list, object, module).is_moving() || ai(list, object, module).waiting_for_path;
    let following = matches!(
        ai(list, object, module)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::FollowPath(_)
    );
    if following && !machine(list, object, module).goal_path.is_empty() && effectively_moving {
        let path = &mut machine(list, object, module).goal_path;
        if path.last() != Some(&pos) {
            path.push(pos);
        }
        return Ok(());
    }
    let path = if effectively_moving {
        vec![machine(list, object, module).goal_position, pos]
    } else {
        vec![pos]
    };
    private_follow_path(list, ctx, object, module, path, INVALID_ID, source, false)
}

/// `StateMachine::internalSetState` with `AIFollowPathState::onEnter`:
/// the state heads for the goal path's first point (a path with none
/// fails to the idle state). The exit production path lets the unit
/// path through units and keeps its destination as it is. Then
/// [`internal_on_enter`], with the destination adjusted as the state was
/// made to (it is entered once: leaving it is not ported). With a next
/// point, the unit is to go on past this one by the distance to it (and
/// four cells more if another follows), and does not adjust its
/// destination; at the last, it adjusts it as the path's end may be,
/// and a projectile's locomotor becomes precise in height. No unit is in
/// a formation as a game starts.
fn enter_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit_production: bool,
) -> io::Result<()> {
    machine(list, object, module).sleep_till = 0;
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0 {
        // `AIInternalMoveToState::onEnter` fails; `AI_FOLLOW_PATH`'s
        // failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    if machine(list, object, module).goal_path.is_empty() {
        // `AIFollowPathState::onEnter` fails on an empty path and the
        // machine goes to its failure state, `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let adjusts = machine(list, object, module).follow_path_adjusts[usize::from(exit_production)];
    let mut state = follow_path_on_enter(list, ctx, object, module, exit_production, adjusts)?;
    let machine = machine(list, object, module);
    state.retry_count = machine.follow_path_retry_count[usize::from(exit_production)];
    machine.follow_path_adjusts[usize::from(exit_production)] = state.move_to.adjusts_destination;
    machine.state = AiStateId::FollowPath(state);
    Ok(())
}

/// [`enter_follow_path`], to whichever state wraps it, its destination
/// adjusted as the state is set to.
pub(super) fn follow_path_on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    exit_production: bool,
    mut adjusts: bool,
) -> io::Result<FollowPathState> {
    let path = machine(list, object, module).goal_path.clone();
    let Some(&pos) = path.first() else {
        // `AIFollowPathState::onEnter` fails on an empty path and the
        // machine goes to its failure state, `AI_IDLE`. The callers that
        // can command an empty path check it before this; a jet's runway
        // path always has a point.
        enter_idle(list, ctx, object, module);
        return Ok(FollowPathState {
            move_to: new_move_to(list, object, module, [0.0; 3], false),
            exit_production,
            index: -1,
            adjust_final: true,
            retry_count: 10,
        });
    };
    if exit_production {
        let state = ai_mut(list, object, module);
        state.set_can_path_through_units(true);
        adjusts = false;
    }
    let mut move_to = new_move_to(list, object, module, pos, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let adjust_final = true;
    if let Some(next) = path.get(1) {
        let (dx, dy) = (next[0] - pos[0], next[1] - pos[1]);
        let mut offset = (dx * dx + dy * dy).sqrt();
        if path.get(2).is_some() {
            offset += 4.0 * PATHFIND_CELL_SIZE_F;
        }
        ai_mut(list, object, module).path_extra_distance = offset;
        move_to.adjusts_destination = false;
    } else {
        move_to.adjusts_destination = adjust_final;
        ai_mut(list, object, module).path_extra_distance = 0.0;
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            set_precise_z_pos(list, object, module);
        }
    }
    Ok(FollowPathState {
        move_to,
        exit_production,
        index: 0,
        adjust_final,
        retry_count: 10,
    })
}

/// `AIFollowPathState::update`, as a state: see [`follow_path_status`].
/// Ended, it goes idle.
pub(crate) fn update_follow_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if follow_path_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_follow_path(ai_mut(list, object, module));
        enter_idle(list, ctx, object, module);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// Whether the followed path updating is one of the machine's own
/// `AIFollowPathState` objects (`AI_FOLLOW_PATH` or
/// `AI_FOLLOW_EXITPRODUCTION_PATH`, the latter also as a temporary state),
/// not a jet's wrapped one.
fn is_machines_follow_path(m: &crate::module::AiMachine) -> bool {
    m.temporary
        .as_ref()
        .is_some_and(|t| t.running && t.follow.is_some())
        || matches!(m.state, AiStateId::FollowPath(_))
}

fn follow_state(list: &mut ObjectList, object: usize, module: usize) -> &mut FollowPathState {
    let m = machine(list, object, module);
    if m.temporary
        .as_ref()
        .is_some_and(|t| t.running && t.follow.is_some())
    {
        return m
            .temporary
            .as_mut()
            .and_then(|t| t.follow.as_mut())
            .expect("a temporary exit path");
    }
    match &mut m.state {
        AiStateId::FollowPath(state) => state,
        AiStateId::JetFlight(state) => &mut state.follow,
        _ => unreachable!("a followed path"),
    }
}

/// `AIFollowPathState::update`: the machine's goal is the point it heads
/// for, and the move updates ([`update_move_to`]'s internal part). A move
/// that ends goes on to the next point (one that failed tries its point
/// again, up to its retries), skipping those within a cell of the unit,
/// with the obstacle it left no longer ignored. Past the last, it is done;
/// otherwise the move starts afresh, the last point's destination adjusted
/// if the unit is on the ground (failing there, it fails), and a
/// projectile's locomotor made precise in height.
pub(super) fn follow_path_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveStatus> {
    let goal = internal(list, object, module).goal_position;
    machine(list, object, module).goal_position = goal;
    let status = internal_move_status(list, ctx, object, module)?;
    if status == MoveStatus::Continue {
        return Ok(MoveStatus::Continue);
    }
    let path = machine(list, object, module).goal_path.clone();
    let [x, y, _] = list.objects[object].position;
    let state = follow_state(list, object, module);
    if status == MoveStatus::Failed && state.retry_count > 0 {
        state.retry_count -= 1;
        // The retries belong to the machine's state object, not this entry.
        let (retries, exit_production) = (state.retry_count, state.exit_production);
        let machine = machine(list, object, module);
        if is_machines_follow_path(machine) {
            machine.follow_path_retry_count[usize::from(exit_production)] = retries;
        }
    } else {
        state.index += 1;
    }
    let state = follow_state(list, object, module);
    let mut index = state.index as usize;
    while let Some(pos) = path.get(index) {
        let (dx, dy) = (pos[0] - x, pos[1] - y);
        if dx * dx + dy * dy >= PATHFIND_CELL_SIZE_F * PATHFIND_CELL_SIZE_F {
            break;
        }
        index += 1;
    }
    state.index = index as i32;
    let adjust_final = state.adjust_final;
    ai_mut(list, object, module).ignore_obstacle = crate::object::INVALID_ID;
    let Some(&pos) = path.get(index) else {
        return Ok(MoveStatus::Arrived);
    };
    starting_move(ai_mut(list, object, module));
    let mut goal = pos;
    let adjusts = if let Some(next) = path.get(index + 1) {
        let (dx, dy) = (next[0] - pos[0], next[1] - pos[1]);
        let mut offset = (dx * dx + dy * dy).sqrt();
        if path.get(index + 2).is_some() {
            offset += 4.0 * PATHFIND_CELL_SIZE_F;
        }
        ai_mut(list, object, module).path_extra_distance = offset;
        false
    } else {
        let adjusts =
            adjust_final && is_doing_ground_movement(list, ctx, object, ai(list, object, module))?;
        if get_adjusts_destination(list, object, module, adjusts) {
            if !adjust_destination(list, ctx, object, &mut goal)? {
                return Ok(MoveStatus::Failed);
            }
            let layer = layer_for_destination(list, ctx, goal)?;
            update_goal(list, ctx, object, goal, layer)?;
        }
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            set_precise_z_pos(list, object, module);
        }
        adjusts
    };
    let state = internal(list, object, module);
    state.goal_position = goal;
    state.adjusts_destination = adjusts;
    state.waiting_for_path = true;
    // The machine's `AIFollowPathState` object is made once, so the flag
    // it leaves here is the one the next follow path inherits. A jet's
    // wrapped follow path is a different state object and does not touch it.
    if is_machines_follow_path(machine(list, object, module)) {
        let kind = usize::from(follow_state(list, object, module).exit_production);
        machine(list, object, module).follow_path_adjusts[kind] = adjusts;
    }
    let adjusts = get_adjusts_destination(list, object, module, adjusts);
    request_path(list, ctx, object, module, goal, adjusts)?;
    Ok(MoveStatus::Continue)
}

/// `AIUpdateInterface::getCurLocomotor` and `Locomotor::setUsePreciseZPos`:
/// a projectile keeps its height on the last segment of its path.
fn set_precise_z_pos(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= PRECISE_Z_POS;
    }
}

/// `AIFollowPathState::onExit`: the move ends, and it no longer paths
/// through units nor keeps a precise height.
pub(super) fn exit_follow_path(state: &mut crate::module::AiState) {
    ending_move(state);
    state.can_path_through_units = false;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !crate::locomotor::PRECISE_Z_POS;
    }
}

/// `StateMachine::internalSetState(AI_MOVE_TO)` with
/// `AIMoveToState::onEnter`; see [`move_to_on_enter`].
fn enter_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    machine(list, object, module).sleep_till = 0;
    let Some(state) = move_to_on_enter(list, ctx, object, module)? else {
        return Ok(());
    };
    let machine = machine(list, object, module);
    machine.state = AiStateId::MoveTo(state.clone());
    // Retail keeps one `AI_MOVE_TO` state instance in the machine's state
    // map. A normal move that re-enters it while a temporary `AI_MOVE_TO`
    // is running updates that same instance, so the temporary state sees
    // the new goal and path fields (`reference/ea-AIStates.cpp:927-965,
    // 2023-2045`).
    if let Some(temporary) = machine.temporary.as_mut() {
        if temporary.is_move_to && !temporary.busy {
            temporary.move_to = state;
        }
    }
    Ok(())
}

/// `AIMoveToState::onEnter`: the state may adjust its destination, unless
/// its goal object is the obstacle to ignore. It heads for the goal
/// object, a missile at its middle (or higher, if it is not on the
/// ground plane of its height), or else the machine's goal position; then
/// [`internal_on_enter`].
fn move_to_on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Option<MoveToState>> {
    if move_on_enter_fails(list, object) {
        // `AIMoveToState`'s failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(None);
    }
    // `getMachineGoalObject`: a temporary move keeps the current state's
    // goal object, such as a dock's.
    let goal_object = super::machine_goal_object(list, object, module);
    let mut goal = machine(list, object, module).goal_position;
    let mut adjusts = true;
    if let Some(g) = list.find(goal_object) {
        adjusts = goal_object != ai(list, object, module).ignore_obstacle;
        let target = &list.objects[g];
        goal = target.position;
        let thing = &ctx.things.templates[list.objects[object].template];
        if kind_of!(thing, "PROJECTILE") {
            let half_height = crate::collide::max_height_above_position(&target.geometry) / 2.0;
            goal[2] += half_height;
            if target.position[2] < goal[2] {
                goal[2] += half_height;
            }
        }
    }
    let mut state = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    Ok(Some(state))
}

/// `AIMoveToState::update`'s lead distance, `(0.5*delta.length()) *
/// goalSpeed / mySpeed`. The source's arithmetic is double, but the game
/// runs the x87 at 24-bit precision, so each step rounds to `Real`.
fn missile_lead(length: f32, goal_speed: f32, my_speed: f32) -> f32 {
    0.5 * length * goal_speed / my_speed
}

/// `AIMoveToState::update`, before the internal move's: a goal object may
/// have moved, so the state heads for where it is. A missile aims at its
/// middle, as far again above that as that is above the missile (so as to
/// clear hills), and ahead of it if it moves and both have physics. A
/// missile with no goal object does likewise with the goal position.
pub(super) fn update_move_to_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let thing = &ctx.things.templates[list.objects[object].template];
    let is_missile = kind_of!(thing, "PROJECTILE");
    let pos = list.objects[object].position;
    let goal_object = super::machine_goal_object(list, object, module);
    let goal = if let Some(g) = list.find(goal_object) {
        let target = &list.objects[g];
        let mut goal = target.position;
        if is_missile {
            goal[2] += crate::collide::max_height_above_position(&target.geometry) / 2.0;
            let z_delta = goal[2] - pos[2];
            if z_delta > 0.0 {
                goal[2] += z_delta;
            }
            let target_thing = &ctx.things.templates[target.template];
            let physics = crate::physics::physics_module(list, ctx, object);
            let target_physics = crate::physics::physics_module(list, ctx, g);
            if let (Some(p), Some(q), false) =
                (physics, target_physics, kind_of!(target_thing, "IMMOBILE"))
            {
                let delta = [0, 1, 2].map(|i| goal[i] - pos[i]);
                // `delta.length()` inlined (0x5ce91d-0x5ce940) adds y² and
                // z² before x².
                let length =
                    (delta[1] * delta[1] + delta[2] * delta[2] + delta[0] * delta[0]).sqrt();
                let my_speed = super::locomotion::velocity_magnitude_of(list, object, p).max(5.0);
                let goal_speed = super::locomotion::velocity_magnitude_of(list, g, q);
                let lead = missile_lead(length, goal_speed, my_speed);
                let dir = crate::projectile::normalize(crate::physics::x_vector(&list.objects[g]));
                for (axis, d) in goal.iter_mut().zip(dir) {
                    *axis += d * lead;
                }
            }
        }
        goal
    } else if is_missile {
        let mut goal = machine(list, object, module).goal_position;
        let z_delta = goal[2] - pos[2];
        if z_delta > 0.0 {
            goal[2] += z_delta;
        }
        goal
    } else {
        return;
    };
    internal(list, object, module).goal_position = goal;
}

/// An `AIInternalMoveToState` heading for `goal`, as its `onEnter` starts.
pub(super) fn new_move_to(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    goal: [f32; 3],
    adjusts_destination: bool,
) -> MoveToState {
    MoveToState {
        goal_position: goal,
        path_goal_position: [0.0; 3],
        blocked_repath_timestamp: 0,
        adjusts_destination,
        waiting_for_path: ai(list, object, module).waiting_for_path,
        try_one_more_repath: true,
        path_timestamp: 0,
    }
}

/// `AIInternalMoveToState::onEnter`: an immobile object fails to the idle
/// state; otherwise the current locomotor starts its move (the donut
/// timer) and, if ultra-accurate, keeps the destination as it is; the AI
/// starts moving. A destination it may adjust (not while parachuting or
/// for `RIDER8`) moves to the nearest place the unit can claim and reach,
/// or snaps to the nearest goal, and is claimed. The path is requested;
/// the state stops at the path's end and goes as fast as possible. A unit
/// already under motive force takes the moving (or, on a cliff, climbing)
/// model condition at once.
pub(super) fn internal_on_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: &mut MoveToState,
) -> io::Result<()> {
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0 {
        // `AIInternalMoveToState::onEnter` returns `STATE_FAILURE`. The
        // states whose `onEnter` is here (`AIMoveToState`,
        // `AIFollowPathState`, `AIAttackMoveToState` and `AIEnterState`)
        // check this first ([`move_on_enter_fails`]) and enter their
        // failure state, `AI_IDLE`; so does `AI_MOVE_OUT_OF_THE_WAY`.
        // The other states built on this one (a jet's landing, a
        // docking or evacuation leg, a guard's return, a wander) live in
        // other modules and still stop by name, because their callers
        // must choose the failure state themselves.
        return Err(unsupported("an immobile unit's failed move is not ported"));
    }
    let adjusts = internal_on_enter_before_path(list, ctx, object, module, state)?;
    // computePath.
    state.waiting_for_path = true;
    request_path(list, ctx, object, module, state.goal_position, adjusts)?;
    starting_move(ai_mut(list, object, module));
    internal_on_enter_after_path(list, ctx, object, module);
    Ok(())
}

/// Whether `AIInternalMoveToState::onEnter` would fail: the object is
/// `OBJECT_STATUS_IMMOBILE`.
fn move_on_enter_fails(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0
}

/// `AIInternalMoveToState::getAdjustsDestination`: a parachuting unit,
/// or one whose AI may not adjust its destination
/// (`isAllowedToAdjustDestination`), never adjusts; otherwise the
/// state's own flag, `adjusts`, says. Every check of the flag goes
/// through this, so a parachute that drifts to its landing spot neither
/// claims the cells at its path's end nor pops to a goal at the end of
/// its move.
pub(super) fn get_adjusts_destination(
    list: &ObjectList,
    object: usize,
    module: usize,
    adjusts: bool,
) -> bool {
    if list.objects[object].status & OBJECT_STATUS_PARACHUTING != 0 {
        return false;
    }
    if !is_allowed_to_adjust_destination(ai(list, object, module)) {
        return false;
    }
    adjusts
}

/// `isAllowedToAdjustDestination`: always, except for a Chinook that has
/// landed or whose current locomotor allows invalid positions
/// (`ChinookAIUpdate`'s override).
fn is_allowed_to_adjust_destination(state: &crate::module::AiState) -> bool {
    match state.chinook {
        None => true,
        Some(crate::module::ChinookFlightStatus::Landed) => false,
        Some(_) => state.current_locomotor.is_none_or(|current| {
            state.locomotor_set.locomotors[current].flags & ALLOW_INVALID_POSITION == 0
        }),
    }
}

/// [`internal_on_enter`] up to `computePath`: whether the destination may
/// be adjusted.
pub(super) fn internal_on_enter_before_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: &mut MoveToState,
) -> io::Result<bool> {
    let now = ctx.frame;
    let o = &list.objects[object];
    let (status, ai_state) = (o.status, ai_mut(list, object, module));
    if let Some(current) = ai_state.current_locomotor {
        let locomotor = &mut ai_state.locomotor_set.locomotors[current];
        locomotor.donut_timer = now + DONUT_TIME_DELAY_FRAMES;
        if locomotor.flags & ULTRA_ACCURATE != 0 {
            state.adjusts_destination = false;
        }
    }
    starting_move(ai_mut(list, object, module));
    set_moving_condition_on_enter(list, ctx, object);
    let adjusts = get_adjusts_destination(list, object, module, state.adjusts_destination);
    if adjusts && status & OBJECT_STATUS_RIDER8 == 0 {
        if !adjust_destination(list, ctx, object, &mut state.goal_position)? {
            snap_closest_goal_position(list, ctx, object, &mut state.goal_position)?;
        }
        let layer = layer_for_destination(list, ctx, state.goal_position)?;
        update_goal(list, ctx, object, state.goal_position, layer)?;
    }
    Ok(adjusts)
}

/// [`internal_on_enter`] after `computePath`, ending with
/// `startMoveSound`.
pub(super) fn internal_on_enter_after_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let ai_state = ai_mut(list, object, module);
    ai_state.path_extra_distance = 0.0;
    ai_state.desired_speed = FAST_AS_POSSIBLE;
    start_move_sound(list, ctx, object);
}

/// `AIInternalMoveToState::startMoveSound`: a body worse than damaged
/// plays `SoundMoveStartDamaged`, otherwise `SoundMoveStart`, following
/// the object. The looping fallbacks (`SoundMoveLoop`,
/// `SoundMoveLoopDamaged`), which the state stops again on exit, are
/// not played yet.
fn start_move_sound(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let field = if crate::body::damage_state(list, object) > crate::body::BODY_DAMAGED {
        "SoundMoveStartDamaged"
    } else {
        "SoundMoveStart"
    };
    let id = list.objects[object].id;
    let thing = &ctx.things.templates[list.objects[object].template];
    list.fx_events.object_sound(thing, field, id);
}

/// The cell under the object (`getCell` of its layer at its position).
fn cell_under(list: &ObjectList, object: usize) -> Option<crate::pathfind::PathfindCell> {
    let o = &list.objects[object];
    let x =
        crate::partition::real_to_int(o.position[0] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    let y =
        crate::partition::real_to_int(o.position[1] * crate::pathfind::INV_PATHFIND_CELL_SIZE_F);
    list.pathfinder.cell_on(o.layer, x, y).copied()
}

/// `AIInternalMoveToState::onEnter` (`ea-AIStates.cpp:1638-1658`): a unit
/// already under motive force goes straight to its moving animation, or
/// climbing on a cliff cell, so a redirected unit does not pop into idle
/// for a frame; a dozer that is also a harvester (the worker) moves.
fn set_moving_condition_on_enter(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    let motive = crate::physics::physics(list, ctx, object)
        .is_some_and(|p| p.motive_force_expires > ctx.frame);
    let flag = if motive {
        // Retail takes CLIMBING when there is no cell, too.
        let open = cell_under(list, object).is_some_and(|c| c.kind != CellType::Cliff);
        Some(if open { "MOVING" } else { "CLIMBING" })
    } else {
        let thing = &ctx.things.templates[list.objects[object].template];
        (kind_of!(thing, "DOZER") && kind_of!(thing, "HARVESTER")).then_some("MOVING")
    };
    if let Some(flag) = flag {
        list.objects[object].module_conditions |= crate::art::condition_bit(flag);
    }
}

/// `AIInternalMoveToState::update` (`ea-AIStates.cpp:1830-1866`): climbing
/// or rappelling (moving backwards) on an unpinched cliff cell; a unit
/// blocked for over a quarter second is not moving; otherwise it moves.
fn update_moving_conditions(list: &mut ObjectList, object: usize, module: usize) {
    let (climbing, rappelling, moving) = (
        crate::art::condition_bit("CLIMBING"),
        crate::art::condition_bit("RAPPELLING"),
        crate::art::condition_bit("MOVING"),
    );
    let mut set = moving;
    if cell_under(list, object).is_some_and(|c| c.kind == CellType::Cliff && !c.pinched) {
        let state = ai(list, object, module);
        let backwards = state
            .current_locomotor
            .is_some_and(|i| state.locomotor_set.locomotors[i].flags & MOVING_BACKWARDS != 0);
        let conditions = &mut list.objects[object].module_conditions;
        if backwards {
            set = rappelling;
            *conditions &= !climbing;
        } else {
            set = climbing;
            *conditions &= !rappelling;
        }
    }
    let blocked = ai(list, object, module).blocked_frames > LOGICFRAMES_PER_SECOND / 4;
    let conditions = &mut list.objects[object].module_conditions;
    if blocked {
        *conditions &= !moving;
    } else {
        if set == moving {
            *conditions &= !(climbing | rappelling);
        }
        *conditions |= moving | set;
    }
}

/// `AIUpdateInterface::friend_startingMove`.
pub(super) fn starting_move(ai: &mut crate::module::AiState) {
    ai.movement_complete = false;
    ai.is_moving = true;
    ai.blocked_frames = 0;
    ai.is_blocked_and_stuck = false;
}

/// `AIMoveAndTightenState::update`: once its approach path is in, the
/// destination adjusts; then it moves as `AIInternalMoveToState` does,
/// going idle when the move ends.
pub(crate) fn update_move_and_tighten(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let state = ai(list, object, module);
    let arrived = state.path.is_some() && !state.waiting_for_path;
    if let AiStateId::MoveAndTighten(tighten) = &mut machine(list, object, module).state {
        if tighten.check_for_path && arrived {
            tighten.move_to.adjusts_destination = true;
            tighten.check_for_path = false;
        }
    }
    if internal_move_status(list, ctx, object, module)? != MoveStatus::Continue {
        exit_move_to_idle(list, ctx, object, module);
    }
    Ok(())
}

/// `AIUpdateInterface::requestSafePath`: away from this repulsor and the one
/// before it, if another. One asking again within three frames of its last
/// path waits two seconds to be queued.
pub(super) fn request_safe_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    repulsor: crate::object::ObjectId,
) {
    let state = ai_mut(list, object, module);
    if repulsor != state.repulsors[0] {
        state.repulsors[1] = state.repulsors[0];
    }
    state.repulsors[0] = repulsor;
    state.is_final_goal = false;
    state.is_attack_path = false;
    state.requested_victim = INVALID_ID;
    state.is_approach_path = false;
    state.is_safe_path = true;
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        state.queue_for_path_frame = ctx.frame + 2 * LOGICFRAMES_PER_SECOND;
        return;
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
}

/// `AIUpdateInterface::requestPath`: the destination is kept. A unit
/// flying through the air takes its path at once ([`compute_quick_path`]);
/// any other waits while the pathfinder queues it, and one asking again
/// within three frames of its last path would wait a second, which is
/// not ported.
pub(super) fn request_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
    is_final_goal: bool,
) -> io::Result<()> {
    let state = ai_mut(list, object, module);
    state.requested_destination = destination;
    state.is_final_goal = is_final_goal;
    state.is_attack_path = false;
    state.is_approach_path = false;
    state.is_safe_path = false;
    state.requested_victim = INVALID_ID;
    if can_compute_quick_path(list, ctx, object, module)? {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let state = ai_mut(list, object, module);
    state.waiting_for_path = true;
    if state.path_timestamp > ctx.frame.wrapping_sub(3) {
        // Asking very quickly can spin: it waits a second, and a stuck
        // unit with a path ignores collisions for two.
        state.queue_for_path_frame = ctx.frame + LOGICFRAMES_PER_SECOND;
        if state.path.is_some() && state.is_blocked_and_stuck {
            state.ignore_collisions_until = ctx.frame + 2 * LOGICFRAMES_PER_SECOND;
            state.blocked_frames = 0;
            state.is_blocked = false;
            state.is_blocked_and_stuck = false;
        }
        return Ok(());
    }
    let id = list.objects[object].id;
    queue_for_path(list, id);
    Ok(())
}

/// `AIUpdateInterface::canComputeQuickPath`: a unit that can fly and is not
/// moving on the ground.
fn can_compute_quick_path(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let air = surface!("AIR");
    let state = ai(list, object, module);
    Ok(state.locomotor_set.valid_surfaces & air != 0
        && !is_doing_ground_movement(list, ctx, object, state)?)
}

/// `AIMoveToState::update`: a computer player's alert or aggressive
/// unit turns the move into an attack move ([`ai_attack_move_to_position`]),
/// and the old state, whose result the machine ignores for the state that
/// changed, updates on once more. It heads for its goal object or, a
/// missile, its goal ([`update_move_to_goal`]). Then
/// `AIInternalMoveToState::update`:
/// waiting, the state notes the frame and continues while the AI waits.
/// A wait that ended without a path fails; with
/// one, the state stops waiting, keeps the goal the path is for, claims
/// the path's end (or, not adjusting its destination, gives up its
/// claim), and gives up its one more repath unless the path is only the
/// closest. Then the locomotor heads along the path. A unit with no
/// path, blocked and stuck, or blocked for two seconds, or whose goal
/// has moved (by more than a tenth of its distance from the unit, ten
/// frames after its last path), would find a new path, which is not
/// ported. A unit within its locomotor's close-enough distance of the
/// path's end (and, on the ground, within four cells of it) has arrived:
/// a state that adjusts its destination drops the locomotor's goal, and
/// the move succeeds ([`exit_move_to_idle`]); others continue. The moving, climbing
/// and rappelling model conditions are the drawable's and are not kept.
pub(crate) fn update_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if move_becomes_attack_move(list, ctx, object, module) {
        let goal = internal(list, object, module).clone();
        let source = CommandSource::Ai;
        ai_attack_move_to_position(list, ctx, object, module, goal.goal_position, source)?;
        if !matches!(machine(list, object, module).state, AiStateId::MoveTo(_)) {
            let entered = std::mem::replace(
                &mut machine(list, object, module).state,
                AiStateId::MoveTo(goal),
            );
            let result = update_internal_move_to(list, ctx, object, module);
            machine(list, object, module).state = entered;
            result?;
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    update_move_to_goal(list, ctx, object, module);
    if update_internal_move_to(list, ctx, object, module)? {
        exit_move_to_idle(list, ctx, object, module);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `AIUpdateInterface::aiAttackMoveToPosition`, through `aiDoCommand`,
/// from the AI on a unit moving: the dead, and a computer player's units
/// asleep, ignore it, and an immobile or disabled object stays. Then
/// `privateAttackMoveToPosition`: the machine is cleared
/// (`AIInternalMoveToState::onExit` ends the move, and an ultra-accurate
/// unit's final position is only for a saved game), its goal set where
/// it is told, the command's source kept, and it enters
/// `AI_ATTACK_MOVE_TO`. The weapon current after that entry then gets the
/// command's shot limit, no limit from everything but a command button
/// ([`ai_attack_move_to_position_limited`]). An assault transport's attack
/// move is not ported: its own `m_isAttackMove` re-issue state is not
/// modelled.
pub fn ai_attack_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    let unlimited = crate::weapon::NO_MAX_SHOTS_LIMIT;
    ai_attack_move_to_position_limited(list, ctx, object, module, pos, unlimited, source)
}

/// [`ai_attack_move_to_position`] with the command's shot limit, as
/// `Object::doCommandButtonAtPosition` passes its button's.
pub fn ai_attack_move_to_position_limited(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` resets its own state for a
    // command from outside the AI and keeps the attack move's goal.
    assault_transport_command(
        list,
        object,
        module,
        source,
        AssaultCommand::AttackMove(pos),
    );
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::AttackMove(pos),
        source,
    )? {
        return Ok(());
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} attack moving is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateAttackMoveToPosition`'s clear, goal and state are refused
        // while the machine is locked; the command's source and the
        // weapon's shot limit are still set.
        ai_mut(list, object, module).last_command_source = source;
        super::chase::set_max_shot_count(list, object, max_shots);
        return Ok(());
    }
    // Retail's `AI_ATTACK_MOVE_TO` state instance persists on the machine.
    // `AIAttackMoveToState::onEnter` resets only the command source, retry
    // count and sleep frame; `AIMoveToState::onEnter` then keeps
    // `m_pathGoalPosition`, `m_blockedRepathTimestamp` and the state's
    // `m_pathTimestamp` (`reference/ea-AIStates.cpp:3575-3587,2023-2045`),
    // from its last use however long ago ([`remember_attack_move`]).
    remember_attack_move(list, object, module);
    let previous_attack_move = machine(list, object, module).attack_move_instance;
    // AIStateMachine::clear: StateMachine::clear runs the current state's
    // onExit -- an attack move's sub-machine enters its idle, drawing --
    // then internalClear. Retail-compatible `AIStateMachine::clear` keeps
    // the machine's temporary state.
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    // `setGoalPositionClipped`: a player's goal is kept half a partition
    // cell inside the map, and the move starts from the clipped goal.
    let pos = set_goal_position_clipped(list, ctx, object, module, pos, source);
    machine(list, object, module).goal_position = pos;
    ai_mut(list, object, module).last_command_source = source;
    machine(list, object, module).sleep_till = 0;
    if move_on_enter_fails(list, object) {
        // `AIAttackMoveToState::onEnter` puts its attack sub-machine in
        // idle (drawing) before the internal move fails; the failure state
        // is `AI_IDLE` (drawing again).
        super::enter_attack_idle(
            list,
            ctx,
            object,
            module,
            crate::module::AttackIdleMachine::AttackMove,
        );
        enter_idle(list, ctx, object, module);
        super::chase::set_max_shot_count(list, object, max_shots);
        return Ok(());
    }
    // `AIAttackMoveToState::onEnter`'s `m_attackMoveMachine->clear();
    // setState(AI_IDLE)` runs before `AIMoveToState::onEnter` adjusts the
    // destination and asks for a path, so its draw comes first.
    super::enter_attack_idle(
        list,
        ctx,
        object,
        module,
        crate::module::AttackIdleMachine::AttackMove,
    );
    let mut move_to = new_move_to(list, object, module, pos, true);
    if let Some((path_goal_position, blocked_repath_timestamp, path_timestamp)) =
        previous_attack_move
    {
        move_to.path_goal_position = path_goal_position;
        move_to.blocked_repath_timestamp = blocked_repath_timestamp;
        move_to.path_timestamp = path_timestamp;
    }
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state = AiStateId::AttackMoveTo(AttackMoveToState {
        move_to,
        command_source: source,
        retry_count: ATTACK_RETRY_COUNT,
        frame_to_sleep_until: 0,
        attack: None,
    });
    wake_up_now(list, ctx, object, module);
    // After the state is set, as `AIAttackState::onEnter` resets the limit.
    super::chase::set_max_shot_count(list, object, max_shots);
    Ok(())
}

/// `aiGetHealed` through `aiDoCommand` as an idle unit's mood is checked:
/// `privateGetHealed`, whose checks the caller made, goes on to
/// `aiEnter`, `privateEnter`, which an immobile or disabled object
/// ignores and a unit that may enter obeys: its machine clears, the goal
/// object is set, the command's source kept, and it enters `AI_ENTER`.
/// `AIEnterState::onEnter`: not if it may not (with the capacity now
/// checked), which is not ported; the pathfinder ignores the goal, and
/// the locomotor may stand where it may not otherwise, heading for the
/// goal's position without adjusting it.
pub(crate) fn ai_get_healed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_pad: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` forgets its members for a
    // command from outside the AI before the base dispatch.
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} entering a heal pad is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    private_enter(list, ctx, object, module, heal_pad, source)
}

/// `ActionManager::canGetHealedAt`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/RTS/ActionManager.cpp:331-379`),
/// in the original's order: an ally's heal pad, alive, neither side under
/// construction, the pad not sold; only infantry; the pad not fogged or
/// worse for a human's unit unless a script asks
/// (`isObjectShroudedForAction`, `:100-126`); and health to gain.
pub(crate) fn can_get_healed_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    heal_dest: usize,
    source: CommandSource,
) -> bool {
    /// `OBJECT_STATUS_UNDER_CONSTRUCTION` and `OBJECT_STATUS_SOLD`.
    const UNDER_CONSTRUCTION: u128 = crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION;
    const SOLD: u128 = 1 << 19;
    if relationship(list, ctx, object, heal_dest) != Relationship::Allies {
        return false;
    }
    let (o, dest) = (&list.objects[object], &list.objects[heal_dest]);
    if dest.effectively_dead {
        return false;
    }
    if o.status & UNDER_CONSTRUCTION != 0 || dest.status & UNDER_CONSTRUCTION != 0 {
        return false;
    }
    if dest.status & SOLD != 0 {
        return false;
    }
    if !kind_of!(&ctx.things.templates[o.template], "INFANTRY") {
        return false;
    }
    if !kind_of!(&ctx.things.templates[dest.template], "HEAL_PAD") {
        return false;
    }
    if ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Human
        && source != CommandSource::Script
        && crate::partition::is_fogged_for(list, ctx, object, heal_dest)
    {
        return false;
    }
    // "No point in healing if you have full health": only a body can say.
    if o.body.is_some() && crate::body::health(o) == crate::body::max_health(o) {
        return false;
    }
    true
}

/// `AIUpdateInterface::aiGetHealed` (`AICMD_GET_HEALED` through
/// `aiDoCommand`) for a command from outside the idle heal search:
/// `isAllowedToRespondToAiCommands` (the dead, a unit that takes no more
/// commands, a computer's sleeping units and a player's command to a unit
/// that forbids them do not listen), the railed transport's player filter,
/// each subclass's `aiDoCommand` (a jet or a Chinook may keep the order for
/// later, a dozer's player command cancels its task), then
/// `privateGetHealed`.
pub fn ai_get_healed_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_dest: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let command = AiCommand::GetHealed(heal_dest);
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    private_get_healed(list, ctx, object, module, heal_dest, source)
}

/// `AIUpdateInterface::privateGetHealed`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/Update/AIUpdate.cpp:2741-2742,
/// 3735-3745`): where `canGetHealedAt` allows it, the unit enters the heal
/// pad through `aiEnter`, a command of its own.
pub(super) fn private_get_healed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    heal_dest: ObjectId,
    source: CommandSource,
) -> io::Result<()> {
    let Some(heal_dest) = list.find(heal_dest) else {
        return Ok(());
    };
    if !can_get_healed_at(list, ctx, object, heal_dest, source) {
        return Ok(());
    }
    ai_enter(list, ctx, object, module, heal_dest, source)
}

/// `aiEnter`, through `aiDoCommand`: `isAllowedToRespondToAiCommands`
/// rejects the dead, a computer player's sleeping units and a player's
/// command to a module that forbids them before the railed transport's
/// player filter and any dispatch.
pub fn ai_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    // `AssaultTransportAIUpdate::aiDoCommand` forgets its members for a
    // command from outside the AI before the base dispatch.
    reset_assault_transport_for_command(list, object, module, source);
    if list.objects[object].effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    if source == CommandSource::Player
        && module_data(list, ctx, object, module)
            .and_then(ModuleData::ai_update)
            .is_some_and(|data| data.forbid_player_commands)
    {
        return Ok(());
    }
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(());
    }
    let id = list.objects[goal].id;
    if intercept_command(list, ctx, object, module, AiCommand::Enter(id), source)? {
        return Ok(());
    }
    private_enter(list, ctx, object, module, goal, source)
}

/// `privateEnter` and `AIEnterState::onEnter`.
fn private_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} entering is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    if kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateEnter`'s clear, goal and state are refused while the
        // machine is locked; the command's source is still kept.
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }
    if !can_enter_object(list, ctx, object, goal, source, false)? {
        return Ok(());
    }
    // `JetAIUpdate::privateEnter` is its own: it lands at a parking place
    // rather than entering a contain.
    if ai(list, object, module).jet.is_some() {
        return private_enter_jet(list, ctx, object, module, goal, source);
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    let (goal_id, position) = (list.objects[goal].id, list.objects[goal].position);
    ai_mut(list, object, module).last_command_source = source;
    // setGoalObject: the machine's goal position follows it. The goal
    // object stays the machine's after `AI_ENTER` fails (a full transport)
    // or ends, until something clears it, so a temporary `AI_MOVE_TO` kept
    // through the clear heads for it (`AIMoveToState::update`,
    // `reference/ea-AIStates.cpp:2091-2096`).
    let m = machine(list, object, module);
    m.goal_object = goal_id;
    m.goal_position = position;
    m.sleep_till = 0;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        // `AIEnterState::onEnter` fails; its failure state is `AI_IDLE`,
        // and the failed state's `onExit` still runs (`AIEnterState::onExit`
        // -> `AIInternalMoveToState::onExit`, then the enter flags).
        exit_enter(list, ctx, object, module);
        return Ok(());
    }
    let state = ai_mut(list, object, module);
    state.ignore_obstacle = goal_id;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    if move_on_enter_fails(list, object) {
        // `AIEnterState`'s failure state is `AI_IDLE`. The original's
        // `AIEnterState::onExit` still runs for the failed `onEnter` and
        // ends the move and clears the ignored goal and invalid position.
        exit_enter(list, ctx, object, module);
        return Ok(());
    }
    let mut move_to = new_move_to(list, object, module, position, false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    machine(list, object, module).state = AiStateId::Enter(EnterState {
        move_to,
        goal: goal_id,
    });
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// A parking place interface on an object: a flight deck or an airfield,
/// and the module.
#[derive(Clone, Copy)]
struct ParkingPlaceInterface {
    flight_deck: bool,
    object: usize,
    module: usize,
}

/// The first parking place interface in module order, as `getPP` finds it.
fn first_parking_place(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<ParkingPlaceInterface> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::FlightDeckBehavior(_)) => Some(ParkingPlaceInterface {
                flight_deck: true,
                object,
                module,
            }),
            Some(ModuleData::ParkingPlaceBehavior(_)) => Some(ParkingPlaceInterface {
                flight_deck: false,
                object,
                module,
            }),
            _ => None,
        }
    })
}

fn reserve_parking_place(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    pp: ParkingPlaceInterface,
    id: ObjectId,
    offset: f32,
) -> io::Result<Option<crate::parking_place::PpInfo>> {
    if pp.flight_deck {
        crate::flight_deck::reserve_space(list, ctx, pp.object, pp.module, id, offset)
    } else {
        crate::parking_place::reserve_space(list, ctx, pp.object, pp.module, id, offset)
    }
}

fn release_parking_place(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    pp: ParkingPlaceInterface,
    id: ObjectId,
) -> io::Result<()> {
    if pp.flight_deck {
        crate::flight_deck::release_space(list, pp.object, pp.module, id);
        Ok(())
    } else {
        crate::parking_place::release_space(list, ctx, pp.object, pp.module, id)
    }
}

/// `JetAIUpdate::doLandingCommand`, through `JetAIUpdate::privateEnter`:
/// reserve a parking place on the target, make it the jet's producer
/// (giving up an older one) and head back for landing. A target with no
/// parking place, such as a heal pad, leaves the jet be. A landing
/// already under way ignores the order.
pub(super) fn private_enter_jet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    if ai(list, object, module)
        .jet
        .as_ref()
        .is_some_and(|jet| jet.landing_in_progress)
    {
        return Ok(());
    }
    let id = list.objects[object].id;
    let helipad = kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "PRODUCED_AT_HELIPAD"
    );
    if helipad {
        // The airfield's own position, unless a spot is found around it.
        let center = list.objects[goal].position;
        let radius = crate::minefield::bounding_circle_radius(&list.objects[goal].geometry) * 10.0;
        let found = crate::build_assistant::find_position_around(
            list,
            ctx,
            center,
            radius,
            crate::build_assistant::ANY_Z_DELTA,
            None,
        )?;
        if let Some(jet) = ai_mut(list, object, module).jet.as_mut() {
            jet.landing_pos_for_helipad = found.unwrap_or(center);
        }
    }
    let offset = super::jet::parking_offset(list, ctx, object);
    let mut chosen = None;
    for pp_module in 0..list.objects[goal].modules.len() {
        let pp = match module_data(list, ctx, goal, pp_module) {
            Some(ModuleData::FlightDeckBehavior(_)) => ParkingPlaceInterface {
                flight_deck: true,
                object: goal,
                module: pp_module,
            },
            Some(ModuleData::ParkingPlaceBehavior(_)) => ParkingPlaceInterface {
                flight_deck: false,
                object: goal,
                module: pp_module,
            },
            _ => continue,
        };
        // A helipad unit needs no space reserved; another jet reserves one
        // to find out whether the airfield will take it.
        if helipad || reserve_parking_place(list, ctx, pp, id, offset)?.is_some() {
            chosen = Some(pp);
            break;
        }
    }
    let Some(pp) = chosen else {
        return Ok(());
    };
    // If the jet was parked at another airfield, give that space up. A
    // dead, sold or non-airfield producer has no parking place to ask.
    let old = list.objects[object].producer;
    if old != INVALID_ID && old != list.objects[goal].id {
        if let Some(old) = list.find(old) {
            let old_o = &list.objects[old];
            if !old_o.effectively_dead
                && kind_of!(&ctx.things.templates[old_o.template], "FS_AIRFIELD")
                && old_o.status & status_bit!("SOLD") == 0
            {
                if let Some(old_pp) = first_parking_place(list, ctx, old) {
                    release_parking_place(list, ctx, old_pp, id)?;
                }
            }
        }
    }
    list.objects[object].producer = list.objects[goal].id;
    ai_mut(list, object, module)
        .jet
        .as_mut()
        .expect("a jet's state")
        .use_special_return_loco = false;
    ai_mut(list, object, module)
        .jet
        .as_mut()
        .expect("a jet's state")
        .allow_interrupt_for_reload = false;
    ai_mut(list, object, module).last_command_source = source;
    // `StateMachine::setState(RETURNING_FOR_LANDING)` and its onEnter.
    exit_state_to_clear(list, ctx, object, module)?;
    machine(list, object, module).sleep_till = 0;
    let initial = new_move_to(list, object, module, [0.0; 3], false);
    machine(list, object, module).state = AiStateId::ReturningForLanding(initial);
    let goal_position = if helipad {
        ai(list, object, module)
            .jet
            .as_ref()
            .expect("a jet's state")
            .landing_pos_for_helipad
    } else {
        let info =
            reserve_parking_place(list, ctx, pp, id, offset)?.expect("the space just reserved");
        let needs_runway = match module_data(list, ctx, object, module) {
            Some(ModuleData::JetAiUpdate(data)) => data.needs_runway,
            _ => unreachable!("a jet's data"),
        };
        if needs_runway {
            info.runway_approach
        } else {
            info.parking_space
        }
    };
    let mut state = new_move_to(list, object, module, goal_position, false);
    internal_on_enter(list, ctx, object, module, &mut state)?;
    machine(list, object, module).state = AiStateId::ReturningForLanding(state);
    Ok(())
}

/// `AIEnterState::onEnter` within another state: the move, if it may enter.
pub(super) fn begin_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal: usize,
) -> io::Result<Option<MoveToState>> {
    let (goal_id, position) = (list.objects[goal].id, list.objects[goal].position);
    machine(list, object, module).goal_position = position;
    let source = ai(list, object, module).last_command_source;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        return Ok(None);
    }
    let state = ai_mut(list, object, module);
    state.ignore_obstacle = goal_id;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags |= ALLOW_INVALID_POSITION;
    }
    let mut move_to = new_move_to(list, object, module, position, false);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    Ok(Some(move_to))
}

/// `ActionManager::canEnterObject`, from the AI or a script. The guard
/// path has the same checks plus the aircraft/airfield special case, so
/// an aircraft looks for a place at an airfield there.
fn can_enter_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    source: CommandSource,
    check_capacity: bool,
) -> io::Result<bool> {
    super::guard::can_enter_object(list, ctx, object, target, source, check_capacity)
}

/// `AIEnterState::update`: without its goal, or when it may no longer
/// enter, it fails, attacking instead an enemy that took the goal if it can;
/// a goal carried in the air leaves it too. Held, it has entered. It heads
/// for the goal, and arriving (a goal in the air is waited for) a unit
/// close enough is put inside, as the border makes no collisions. Either way
/// the state goes idle ([`exit_enter`]).
pub(crate) fn update_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::Enter(state) = &machine(list, object, module).state else {
        unreachable!("an enter state");
    };
    let goal_id = state.goal;
    match update_enter_move(list, ctx, object, module, goal_id)? {
        EnterStatus::Going => Ok(()),
        EnterStatus::Ended => {
            // `StateMachine::updateStateMachine` ignores the status the
            // state returned if the state changed during its update: an
            // Internet Center's `onContaining` started the hacker hacking
            // and its `UNPACKING` must stand.
            let still_entering = matches!(
                machine(list, object, module).state,
                AiStateId::Enter(EnterState { goal, .. }) if goal == goal_id
            );
            if still_entering {
                exit_enter(list, ctx, object, module);
            }
            Ok(())
        }
        EnterStatus::AttackGoal(goal, source) => {
            super::attack::attack_object_from(list, ctx, object, module, goal, source)
        }
    }
}

/// What [`update_enter_move`] leaves to its state.
pub(super) enum EnterStatus {
    Going,
    Ended,
    /// An enemy took the goal, and it can be attacked.
    AttackGoal(usize, CommandSource),
}

/// `AIEnterState::update`, without ending its state.
pub(super) fn update_enter_move(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    goal_id: crate::object::ObjectId,
) -> io::Result<EnterStatus> {
    let Some(goal) = list.find(goal_id) else {
        return Ok(EnterStatus::Ended);
    };
    let above = |list: &ObjectList, at: usize| -> io::Result<bool> {
        let [x, y, z] = list.objects[at].position;
        Ok(z - crate::ai::clipped_layer_height(
            &list.bridges,
            &list.pathfinder,
            ctx,
            x,
            y,
            list.objects[at].layer,
        )? > 0.0)
    };
    let goal_above = above(list, goal)?;
    let self_above = above(list, object)?;
    if list.objects[goal].contained_by.is_some() && goal_above && !self_above {
        return Ok(EnterStatus::Ended);
    }
    let position = list.objects[goal].position;
    internal(list, object, module).goal_position = position;
    let source = ai(list, object, module).last_command_source;
    if !can_enter_object(list, ctx, object, goal, source, true)? {
        if relationship(list, ctx, object, goal) == Relationship::Enemies
            && super::mood::is_able_to_attack(list, ctx, object)?
            && super::mood::is_able_to_attack_specific_object(list, ctx, object, goal, source)?
        {
            return Ok(EnterStatus::AttackGoal(goal, source));
        }
        return Ok(EnterStatus::Ended);
    }
    if list.objects[object].disabled_mask & (1 << DISABLED_HELD) != 0 {
        return Ok(EnterStatus::Ended);
    }
    // Only a move that arrived waits for a goal in the air; a failed one
    // (no path and none coming, as when a move out of the way that took the
    // enter's path ends) fails the state at once (`code == STATE_SUCCESS`,
    // ea-AIStates.cpp:6354).
    match internal_move_status(list, ctx, object, module)? {
        MoveStatus::Continue => return Ok(EnterStatus::Going),
        MoveStatus::Failed => return Ok(EnterStatus::Ended),
        MoveStatus::Arrived if goal_above && !self_above => return Ok(EnterStatus::Going),
        MoveStatus::Arrived => {}
    }
    let (o, g) = (&list.objects[object], &list.objects[goal]);
    let (dx, dy) = (o.position[0] - g.position[0], o.position[1] - g.position[1]);
    let radius = if g.geometry.geometry_type == GEOMETRY_BOX {
        g.geometry.minor_radius
    } else {
        g.geometry.major_radius
    };
    if dx * dx + dy * dy < radius * radius {
        crate::contain::add_entering(list, ctx, goal, object)?;
    }
    Ok(EnterStatus::Ended)
}

/// `AIEnterState::onExit`: no longer ignoring the goal, and the locomotor valid
/// only where it was.
pub(super) fn clear_enter(state: &mut crate::module::AiState) {
    state.ignore_obstacle = INVALID_ID;
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !ALLOW_INVALID_POSITION;
    }
}

/// The enter state ending ([`exit_move_to_idle`]).
fn exit_enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, module: usize) {
    clear_enter(ai_mut(list, object, module));
    exit_move_to_idle(list, ctx, object, module);
}

/// `AIAttackMoveToState::update`: a jet out of ammunition ends it, to go
/// back to reload. With its attack machine idle, a crate
/// it made would be picked up, but `checkForCrateToPickup` forgets the
/// crate before finding it, so none ever is; its mood target comes next,
/// which it attacks, in its own attack machine, unmoving, until that ends
/// (it then looks again at once, and finds its path anew, with the source
/// of the command it first had). A move sleeping after ending short waits,
/// and then finds a new path. The move
/// updates; arriving within eight cells of the goal its path was found
/// for, or out of retries, it succeeds and goes idle, and otherwise it
/// retries after sleeping three seconds, in which it could still attack.
pub(crate) fn update_attack_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let now = ctx.frame;
    if ai(list, object, module).jet.is_some()
        && super::jet::is_out_of_special_reload_ammo(list, ctx, object)
    {
        // We need to return to base to reload!
        exit_move_to_idle(list, ctx, object, module);
        return Ok(UPDATE_SLEEP_NONE);
    }
    let mut force_retarget = false;
    let mut should_repath = false;
    let AiStateId::AttackMoveTo(state) = &machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    let (attacking, command_source) = (state.attack.is_some(), state.command_source);
    if attacking {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        list.objects[object].module_conditions &= !crate::art::condition_bit("MOVING");
        if !super::attack::update_attack_of_attack_move(list, ctx, object, module)? {
            return Ok(UPDATE_SLEEP_NONE);
        }
        force_retarget = true;
        should_repath = true;
        ai_mut(list, object, module).last_command_source = command_source;
    }
    super::check_for_crate_to_pickup(list, object, module);
    if let Some(target) =
        super::mood::next_mood_target(list, ctx, object, module, !force_retarget, false)?
    {
        ending_move(ai_mut(list, object, module));
        super::attack::enter_attack_of_attack_move(list, ctx, object, module, target)?;
        ai_mut(list, object, module).last_command_source = CommandSource::Ai;
        return Ok(UPDATE_SLEEP_NONE);
    }
    let AiStateId::AttackMoveTo(state) = &machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    if state.frame_to_sleep_until > now {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.frame_to_sleep_until == now {
        should_repath = true;
    }
    if should_repath {
        // AIMoveToState::onEnter, and forceRepath.
        let Some(mut move_to) = move_to_on_enter(list, ctx, object, module)? else {
            return Ok(UPDATE_SLEEP_NONE);
        };
        move_to.path_goal_position = [-100.0; 3];
        move_to.path_timestamp = 0u32.wrapping_sub(MIN_REPATH_TIME);
        let AiStateId::AttackMoveTo(state) = &mut machine(list, object, module).state else {
            unreachable!("an attack move");
        };
        state.move_to = move_to;
    }
    if !update_internal_move_to(list, ctx, object, module)? {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let [x, y, _] = list.objects[object].position;
    let AiStateId::AttackMoveTo(state) = &mut machine(list, object, module).state else {
        unreachable!("an attack move");
    };
    let goal = state.move_to.path_goal_position;
    let (dx, dy) = (x - goal[0], y - goal[1]);
    let close = ATTACK_CLOSE_ENOUGH_CELLS as f32 * PATHFIND_CELL_SIZE_F;
    if state.retry_count < 1 || dx * dx + dy * dy < close * close {
        exit_move_to_idle(list, ctx, object, module);
        return Ok(UPDATE_SLEEP_NONE);
    }
    state.retry_count -= 1;
    state.frame_to_sleep_until = now + 3 * LOGICFRAMES_PER_SECOND;
    Ok(UPDATE_SLEEP_NONE)
}

/// The move's success takes the machine to its idle state
/// (`internalSetState(AI_IDLE)`): the machine stops sleeping, and
/// `AIInternalMoveToState::onExit` ends the move (`friend_endingMove`:
/// complete, no longer moving). An ultra-accurate unit on the ground
/// within a cell of its goal sets its final position there, which only
/// a saved game keeps (nothing uses it). `AIIdleState::onEnter` resets
/// the next mood check and draws a new initial sleep offset; its first
/// update inits the idle state. Its ambient sound is the client's.
pub(super) fn exit_move_to_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    remember_attack_move(list, object, module);
    ending_move(ai_mut(list, object, module));
    enter_idle(list, ctx, object, module);
}

/// Note the fields the machine's `AIAttackMoveToState` object keeps while
/// it is the current state, for its next entry.
pub(crate) fn remember_attack_move(list: &mut ObjectList, object: usize, module: usize) {
    let Some(machine) = ai_mut(list, object, module).machine.as_mut() else {
        return;
    };
    if let AiStateId::AttackMoveTo(state) = &machine.state {
        machine.attack_move_instance = Some((
            state.move_to.path_goal_position,
            state.move_to.blocked_repath_timestamp,
            state.move_to.path_timestamp,
        ));
    }
}

/// The current state's `onExit` as `AIStateMachine::clear` calls it: a
/// move ends. A dead unit's machine is not ported. A temporary move, or
/// move out of the way, stays, as it does in the retail game, updating in
/// place of the state that follows until it ends.
pub(crate) fn exit_state_to_clear(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    remember_attack_move(list, object, module);
    let state = ai_mut(list, object, module);
    let machine = state.machine.as_ref().expect("a machine");
    if machine.temporary.as_ref().is_some_and(|t| t.busy) {
        state.machine.as_mut().expect("a machine").temporary = None;
    }
    let machine = state.machine.as_ref().expect("a machine");
    match machine.state {
        AiStateId::Idle | AiStateId::Busy | AiStateId::Stateless => Ok(()),
        // `StateMachine::clear` calls the current state's `onExit`; the
        // hacker states then leave the machine in its idle state.
        AiStateId::HackInternetUnpacking { .. } => {
            super::hack::exit_unpacking(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::HackInternet { .. } => {
            super::hack::exit_hack(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::HackInternetPacking { .. } => {
            super::hack::exit_packing(list, object);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ChinookMoveToBuilding(_) => {
            super::combat_drop::exit_move_to_building(list, object, module);
            Ok(())
        }
        AiStateId::ChinookCombatDrop(_) => {
            super::combat_drop::exit_combat_drop(list, ctx, object, module)
        }
        AiStateId::Rappel(_) => {
            super::combat_drop::exit_rappel(list, object, module);
            Ok(())
        }
        AiStateId::Exit { .. } | AiStateId::Face { .. } => {
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowPath(_) => {
            exit_follow_path(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Attack(_) => {
            super::attack::exit_attack(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        // `AIMoveAndTightenState` has no `onExit` of its own.
        AiStateId::MoveTo(_) | AiStateId::MoveAndTighten(_) => {
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Hunt(_) => {
            super::hunt::on_exit(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Guard(_) => {
            super::guard::on_exit(list, ctx, object, module)?;
            let state = ai_mut(list, object, module);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::AttackMoveTo(ref attack_move) => {
            // `AIAttackMoveToState::onExit`: the attack sub-machine goes to
            // its idle state, drawing its offset (an attack already ending
            // drew when it did).
            if attack_move.attack.is_some() {
                super::attack::exit_attack_of_attack_move(list, ctx, object, module)?;
            } else {
                super::enter_attack_idle(
                    list,
                    ctx,
                    object,
                    module,
                    crate::module::AttackIdleMachine::AttackMove,
                );
            }
            let state = ai_mut(list, object, module);
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ReturningForLanding(_)
        | AiStateId::ReturnToDeadAirfield(_)
        | AiStateId::CirclingDeadAirfield { .. }
        | AiStateId::AwaitingRunway { .. }
        | AiStateId::JetFlight(_)
        | AiStateId::HeliFlight(_)
        | AiStateId::Taxi(_)
        | AiStateId::PauseBeforeTakeoff(_)
        | AiStateId::ParkOrient
        | AiStateId::ReloadAmmo { .. } => {
            super::jet::on_exit(list, ctx, object, module)?;
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowWaypointPath(ref follow) => {
            // `AIAttackFollowWaypointPathState::onExit` puts its attack
            // sub-machine in idle whenever the path state had one. Its
            // attack state already drew if it was attacking.
            if follow.attack.is_some() {
                super::attack::exit_attack_of_attack_move(list, ctx, object, module)?;
            } else if follow.attack_follow {
                let which = if follow.as_group {
                    crate::module::AttackIdleMachine::FollowTeam
                } else {
                    crate::module::AttackIdleMachine::FollowIndividuals
                };
                super::enter_attack_idle(list, ctx, object, module, which);
            }
            // `StateMachine::clear` calls the state's `onExit` only; it does
            // not enter the main AI_IDLE (that draw belongs to a real
            // transition). Keep the port's Idle placeholder without
            // `enter_idle`'s mood check and idle-offset draw.
            end_follow_waypoint_path(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Wander(_) => {
            end_follow_waypoint_path(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::ChinookFlight { .. } => {
            super::chinook::exit_flight(list, ctx, object, module)?;
            enter_idle(list, ctx, object, module);
            Ok(())
        }
        // `AIMoveAndEvacuateState` and `AIMoveAndDeleteState` lock the
        // machine for their run, so `StateMachine::clear` refuses and
        // neither state's `onExit` runs. A command checks the lock before
        // it clears the machine (see [`locked_into_reinforcement_run`]).
        AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_) => Ok(()),
        // `StateMachine::clear` runs only `onExit`: `AIInternalMoveToState::
        // onExit` ends the move (and the repulsor flight's clears
        // `MODELCONDITION_PANICKING`, which the port derives from the
        // state); the machine does not enter AI_IDLE, so no idle sleep
        // offset is drawn (`reference/ea-AIStates.cpp:2336-2344`,
        // `:4334-4345`, `:4738-4741`, `ea-StateMachine.cpp:351-370`). A
        // panicking civilian killed on GC_DemolitionGeneral's frame 207 drew
        // one.
        AiStateId::WanderInPlace(_) | AiStateId::MoveAwayFromRepulsors(_) => {
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::FollowWaypointExact(_) => {
            super::wander::exit_follow_exact(list, ctx, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Enter(_) => {
            // `StateMachine::clear` runs `AIEnterState::onExit` only: the
            // enter ends, but the machine does not enter its idle state
            // (which would draw an idle sleep offset before, say, a
            // hacker's unpack variation).
            clear_enter(state);
            ending_move(state);
            state.machine.as_mut().expect("a machine").state = AiStateId::Idle;
            Ok(())
        }
        AiStateId::Dock(_) => {
            // `StateMachine::clear` runs `AIDockState::onExit` only; it does
            // not enter the idle state, which would draw an idle sleep
            // offset (`reference/ea-AIStates.cpp:6133-6152`). The command
            // that cleared the machine sets the next state.
            super::docking::exit_dock_on_exit(list, object, module);
            ai_mut(list, object, module)
                .machine
                .as_mut()
                .expect("a machine")
                .state = AiStateId::Idle;
            Ok(())
        }
        // `AIDeadState::onExit` only clears `MODELCONDITION_DYING`
        // (`reference/ea-AIStates.cpp:1542-1546`).
        AiStateId::Dead => {
            list.objects[object].module_conditions &= !crate::art::condition_bit("DYING");
            Ok(())
        }
    }
}

/// `AIUpdateInterface::friend_endingMove`.
pub(super) fn ending_move(ai: &mut crate::module::AiState) {
    ai.movement_complete = true;
    ai.is_moving = false;
}

/// `internalSetState(AI_IDLE)` with `AIIdleState::onEnter`; see
/// [`exit_move_to_idle`].
pub(super) fn enter_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let now = ctx.frame;
    let offset = ctx.random.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
    crate::trace_obj!(now, list.objects[object].id, "enter idle offset {offset}");
    let force_idle_frames = ctx.force_idle_frames;
    let ai = ai_mut(list, object, module);
    ai.reset_next_mood_check_time(now, force_idle_frames);
    let machine = ai.machine.as_mut().expect("a machine");
    machine.sleep_till = 0;
    machine.state = AiStateId::Idle;
    machine.idle_inited = true;
    machine.idle_initial_sleep_offset = offset as u16;
}

/// Whether a move would become an attack move
/// (`getMoodMatrixActionAdjustment(MM_Action_Move)`'s
/// `MAA_Action_To_AttackMove`): a computer player's alert or aggressive
/// unit, but a mob member.
fn move_becomes_attack_move(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> bool {
    let thing = &ctx.things.templates[list.objects[object].template];
    let mob_member = kind_of!(thing, "INFANTRY") && kind_of!(thing, "IGNORED_IN_GUI");
    let attitude = ai(list, object, module).attitude;
    !mob_member
        && is_computer_controlled(list, ctx, object)
        && (attitude == AI_ALERT || attitude == AI_AGGRESSIVE)
}

/// `aiFollowWaypointPath`, through `aiDoCommand` as [`ai_follow_path`]
/// is, then `privateFollowWaypointPath`: an immobile or disabled object
/// stays; an idle unit's machine is cleared, the waypoint (an index into
/// the terrain's) is its goal waypoint, the command's source kept, and it
/// enters `AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS`. A busy unit's state exits
/// first.
pub fn ai_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::FollowWaypointPath(waypoint);
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, false)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `aiFollowWaypointPathAsTeam`: the same with the state moving as a group.
pub fn ai_follow_waypoint_path_as_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::FollowWaypointPathAsTeam(waypoint);
    if !check_can_follow(list, ctx, object, module, command, source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, true)?;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// What `aiFollowWaypointPath` and its like ask before `private...` clears
/// the machine: alive, awake if a computer's, not taken by a jet's own
/// handling, and mobile.
pub(super) fn check_can_follow(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    source: CommandSource,
) -> io::Result<bool> {
    check_can_follow_limited(list, ctx, object, module, command, None, source)
}

/// [`check_can_follow`] for a command with a shot limit, which a locked
/// machine still puts on the current weapon.
fn check_can_follow_limited(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    command: AiCommand,
    max_shots: Option<i32>,
    source: CommandSource,
) -> io::Result<bool> {
    if railed_transport_ignores_player_command(list, ctx, object, module, source) {
        return Ok(false);
    }
    reset_assault_transport_for_command(list, object, module, source);
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(false);
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(false);
    }
    if intercept_command(list, ctx, object, module, command, source)? {
        return Ok(false);
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let name = thing.behavior_modules[i].name.as_slice();
    // An assault transport's machine is the plain AIStateMachine.
    if !MOVING_AI_MODULES.contains(&name) && name != b"AssaultTransportAIUpdate" {
        return Err(unsupported(&format!(
            "a unit with {} following a waypoint path is not ported",
            String::from_utf8_lossy(name)
        )));
    }
    if locked_into_reinforcement_run(list, object, module) {
        // `privateFollowWaypointPath`'s clear and state are refused while
        // the machine is locked; the command source is still kept, and an
        // attack-follow's shot limit still set.
        ai_mut(list, object, module).last_command_source = source;
        if let Some(max_shots) = max_shots {
            super::chase::set_max_shot_count(list, object, max_shots);
        }
        return Ok(false);
    }
    Ok(!(kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0))
}

/// `AIStateMachine::clear` and the command's source.
pub(super) fn clear_for_command(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    exit_state_to_clear(list, ctx, object, module)?;
    let m = machine(list, object, module);
    m.goal_position = [0.0; 3];
    m.goal_object = INVALID_ID;
    m.goal_path.clear();
    wake_up_now(list, ctx, object, module);
    ai_mut(list, object, module).last_command_source = source;
    Ok(())
}

pub(super) fn waypoints<'a>(
    ctx: &NewObjectContext<'a>,
) -> &'a [iron_dunes_map::terrain_logic::Waypoint] {
    ctx.terrain.map_or(&[][..], |t| t.waypoints)
}

/// `AIFollowWaypointPathState::hasNextWaypoint` with EA's compiled
/// `ALLOW_BACKTRACK`: any link at all, even straight back to the prior
/// waypoint.
fn has_next_waypoint(ctx: &NewObjectContext<'_>, current: usize) -> bool {
    !waypoints(ctx)[current].links.is_empty()
}

/// `AIFollowWaypointPathState::calcExtraPathDistance`: a tenth of a cell,
/// and the lengths across the ground of up to five first links ahead.
pub(super) fn calc_extra_path_distance(ctx: &NewObjectContext<'_>, current: usize) -> f32 {
    let ways = waypoints(ctx);
    let mut extra = PATHFIND_CELL_SIZE_F / 10.0;
    let mut cur = current;
    for _ in 0..5 {
        let Some(&next) = ways[cur].links.first() else {
            return extra;
        };
        let (a, b) = (ways[cur].location, ways[next].location);
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        extra += f64::from(dx * dx + dy * dy).sqrt() as f32;
        cur = next;
    }
    extra
}

/// `AIFollowWaypointPathState::computeGoal`: the waypoint's position, moved
/// by the unit's offset, on the ground (on a wall, which a unit's walk up is
/// not ported for, an error), the extra path distance, and whether the state
/// adjusts its destination: only at the path's last waypoint, where a
/// projectile's locomotor becomes precise in height. An offset goal off the
/// map is pulled back on; a waypoint itself off the map does not adjust, may
/// be walked to where the unit could not stand, and is appended to the
/// unit's path.
#[allow(clippy::too_many_arguments)]
pub(super) fn compute_waypoint_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    offset: [f32; 2],
) -> io::Result<([f32; 3], bool, bool)> {
    let mut dest = waypoints(ctx)[current].location;
    // Waypoints are on the ground, except when they're on the wall.
    let on_wall = list.pathfinder.is_point_on_wall(dest[0], dest[1]);
    if on_wall {
        dest[2] = list.pathfinder.wall_height;
    }
    ai_mut(list, object, module).path_extra_distance = calc_extra_path_distance(ctx, current);
    let mut adjusts = !has_next_waypoint(ctx, current);
    let thing = &ctx.things.templates[list.objects[object].template];
    if adjusts && kind_of!(thing, "PROJECTILE") {
        set_precise_z_pos(list, object, module);
    }
    let mut goal = [dest[0] + offset[0], dest[1] + offset[1], dest[2]];
    if !on_wall {
        goal[2] = ground_height(ctx.terrain, goal[0], goal[1]);
    } else if !list.pathfinder.is_point_on_wall(goal[0], goal[1]) {
        goal = dest;
    }
    let hi = maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| 0.0 < p[0] && p[0] < hi[0] && 0.0 < p[1] && p[1] < hi[1];
    if inside(dest) && !inside(goal) {
        goal[0] = goal[0].max(PATHFIND_CELL_SIZE_F);
        goal[1] = goal[1].max(PATHFIND_CELL_SIZE_F);
        goal[0] = goal[0].min(hi[0] - PATHFIND_CELL_SIZE_F);
        goal[1] = goal[1].min(hi[1] - PATHFIND_CELL_SIZE_F);
    }
    let mut append = false;
    if !inside(goal) {
        adjusts = false;
        append = true;
        let state = ai_mut(list, object, module);
        if let Some(locomotor) = state.current_locomotor {
            state.locomotor_set.locomotors[locomotor].flags |= ALLOW_INVALID_POSITION;
        }
    }
    Ok((goal, adjusts, append))
}

/// `m_goalLayer`, as `computeGoal` sets it.
fn waypoint_goal_layer(list: &ObjectList, ctx: &NewObjectContext<'_>, waypoint: usize) -> u8 {
    let dest = waypoints(ctx)[waypoint].location;
    if list.pathfinder.is_point_on_wall(dest[0], dest[1]) {
        LAYER_WALL
    } else {
        LAYER_GROUND
    }
}

/// `StateMachine::internalSetState` with
/// `AIFollowWaypointPathState::onEnter`: the machine's goal is the
/// waypoint, the goal computed ([`compute_waypoint_goal`]), then
/// [`internal_on_enter`]; it goes as fast as possible with the extra
/// distance again. With a next waypoint it does not adjust its
/// destination; at the last, a unit moving on the ground does, to the
/// nearest place it can reach (failing, which is not ported, otherwise),
/// and claims it.
fn enter_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    as_group: bool,
) -> io::Result<()> {
    let m = machine(list, object, module);
    m.sleep_till = 0;
    m.goal_position = waypoints(ctx)[waypoint].location;
    let mut speed = FAST_AS_POSSIBLE;
    let mut group_offset = [0.0; 2];
    if as_group {
        let team = list.objects[object].team;
        ctx.teams.teams[team].current_waypoint = Some(waypoint);
        // `AIFollowWaypointPathState::onEnter` reads `ai->getGroup()`
        // (`reference/.../AIStates.cpp:4052-4066`); a unit not in a group
        // keeps FAST_AS_POSSIBLE and no offset. Direct callers that did not
        // create a group keep the old team-wide fallback.
        let members = match list.ai_group_of_object(object) {
            Some(group) => {
                speed = list.recompute_ai_group_speed(ctx, group).unwrap_or(speed);
                list.ai_group_members(group)
            }
            None => super::group::team_group(list, ctx, team),
        };
        let center = super::group::group_center(list, &members);
        let position = list.objects[object].position;
        group_offset = [position[0] - center[0], position[1] - center[1]];
    }
    let (goal, adjusts, append_goal_position) =
        compute_waypoint_goal(list, ctx, object, module, waypoint, group_offset)?;
    if move_on_enter_fails(list, object) {
        // `AIFollowWaypointPathState`'s failure state is `AI_IDLE`.
        enter_idle(list, ctx, object, module);
        return Ok(());
    }
    let mut move_to = new_move_to(list, object, module, goal, adjusts);
    internal_on_enter(list, ctx, object, module, &mut move_to)?;
    let state = ai_mut(list, object, module);
    state.desired_speed = speed;
    state.path_extra_distance = calc_extra_path_distance(ctx, waypoint);
    if has_next_waypoint(ctx, waypoint) {
        move_to.adjusts_destination = false;
    } else {
        move_to.adjusts_destination =
            is_doing_ground_movement(list, ctx, object, ai(list, object, module))?;
        if get_adjusts_destination(list, object, module, move_to.adjusts_destination) {
            if !adjust_destination(list, ctx, object, &mut move_to.goal_position)? {
                // Breaking out of the path: it goes idle.
                let state = ai_mut(list, object, module);
                ending_move(state);
                enter_idle(list, ctx, object, module);
                return Ok(());
            }
            let layer = waypoint_goal_layer(list, ctx, waypoint);
            update_goal(list, ctx, object, move_to.goal_position, layer)?;
        }
    }
    machine(list, object, module).state = AiStateId::FollowWaypointPath(FollowWaypointPathState {
        move_to,
        current_waypoint: Some(waypoint),
        prior_waypoint: None,
        frames_sleeping: 0,
        as_group,
        group_offset,
        append_goal_position,
        attack_follow: false,
        attack: None,
    });
    Ok(())
}

/// `aiAttackFollowWaypointPath` and `aiAttackFollowWaypointPathAsTeam`:
/// as [`ai_follow_waypoint_path`], to the state that attacks along the way.
/// `privateAttackFollowWaypointPath` then puts the command's shot limit on
/// the current weapon (`ea-AIUpdate.cpp:3608-3628`), even when a locked
/// machine refused the clear and the state.
#[allow(clippy::too_many_arguments)]
pub fn ai_attack_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    waypoint: usize,
    as_team: bool,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    let command = AiCommand::AttackFollowWaypointPath {
        waypoint,
        as_team,
        max_shots,
    };
    if !check_can_follow_limited(list, ctx, object, module, command, Some(max_shots), source)? {
        return Ok(());
    }
    clear_for_command(list, ctx, object, module, source)?;
    // `AIAttackFollowWaypointPathState::onEnter` clears its sub-machine and
    // sets it to `AI_IDLE` before the base state's `onEnter`
    // (`reference/community-AIStates.cpp:4451-4457`), so the sub-machine's
    // idle resets the mood check and draws first.
    let which = if as_team {
        super::AttackIdleMachine::FollowTeam
    } else {
        super::AttackIdleMachine::FollowIndividuals
    };
    super::enter_attack_idle(list, ctx, object, module, which);
    enter_follow_waypoint_path(list, ctx, object, module, waypoint, as_team)?;
    if let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state {
        state.attack_follow = true;
    } else {
        // The base `onEnter` failed (an immobile unit, or a last waypoint
        // no destination can be adjusted to): the machine's failure
        // transition is `AI_IDLE`, and the attack state's `onExit` sets
        // its sub-machine to `AI_IDLE` again before the main idle's
        // `onEnter` (`:4524-4528`), which re-enters and draws once more.
        super::leave_attack_idle(list, ctx, object, module, which);
    }
    wake_up_now(list, ctx, object, module);
    super::chase::set_max_shot_count(list, object, max_shots);
    Ok(())
}

/// `AIAttackFollowWaypointPathState::update` up to its base's: an attack
/// going on carries on, no longer moving; then a target found starts an
/// attack from the next frame; and once an attack ends the goal and path
/// are worked out anew. Whether the base's update goes on.
fn update_attack_follow(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let mut retarget = false;
    let AiStateId::FollowWaypointPath(state) = &machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    if state.attack.is_some() {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        list.objects[object].module_conditions &= !crate::art::condition_bit("MOVING");
        if !super::attack::update_attack_of_attack_move(list, ctx, object, module)? {
            return Ok(false);
        }
        retarget = true;
    }
    super::check_for_crate_to_pickup(list, object, module);
    if let Some(target) =
        super::mood::next_mood_target(list, ctx, object, module, !retarget, false)?
    {
        super::attack::enter_attack_of_attack_move(list, ctx, object, module, target)?;
        return Ok(false);
    }
    if retarget {
        let AiStateId::FollowWaypointPath(state) = &machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        let current = state.current_waypoint.expect("a waypoint");
        let offset = state.group_offset;
        let (goal, adjusts, append) =
            compute_waypoint_goal(list, ctx, object, module, current, offset)?;
        let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        state.move_to.goal_position = goal;
        state.move_to.adjusts_destination = adjusts;
        state.move_to.waiting_for_path = true;
        state.append_goal_position = append;
        let adjusts = get_adjusts_destination(list, object, module, adjusts);
        request_path(list, ctx, object, module, goal, adjusts)?;
        starting_move(ai_mut(list, object, module));
    }
    Ok(true)
}

/// `AIFollowWaypointPathState::update`: asleep, it counts down. The
/// machine's goal is its waypoint; a computer's alert unit turns to the
/// attacking state (its sub-machine's idle entered at once), and its old
/// state's update goes on: the move runs once more and, if it ends there,
/// the old state still draws its next waypoint, moves the team on and asks
/// for that path, though what it returns does not count. Whether the
/// attacking state's idle was entered so. Then the move updates ([`update_move_to`]'s
/// internal part). A move that ends goes on to a random next waypoint,
/// its goal computed as on entering, the last one to be adjusted to a
/// place it can reach; with no next waypoint or none reachable, the unit
/// goes idle. The waypoint it completed, and those noted for it, are the
/// scripts'.
pub(crate) fn update_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    if state.attack_follow && !update_attack_follow(list, ctx, object, module)? {
        return Ok(false);
    }
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        // An attack's end can end the path: it is over.
        return Ok(false);
    };
    if state.frames_sleeping > 0 {
        state.frames_sleeping -= 1;
        return Ok(false);
    }
    let current = state.current_waypoint.expect("a waypoint");
    let (as_group, group_offset, append) = (
        state.as_group,
        state.group_offset,
        state.append_goal_position,
    );
    let goal = state.move_to.goal_position;
    machine(list, object, module).goal_position = waypoints(ctx)[current].location;
    let attack_follow = matches!(
        &machine(list, object, module).state,
        AiStateId::FollowWaypointPath(state) if state.attack_follow
    );
    if !attack_follow && move_becomes_attack_move(list, ctx, object, module) {
        let old = machine(list, object, module).state.clone();
        ai_attack_follow_waypoint_path(
            list,
            ctx,
            object,
            module,
            current,
            as_group,
            crate::weapon::NO_MAX_SHOTS_LIMIT,
            CommandSource::Ai,
        )?;
        let moved_on = !matches!(
            &machine(list, object, module).state,
            AiStateId::FollowWaypointPath(state) if !state.attack_follow
        );
        if moved_on {
            // `AIAttackFollowWaypointPathState::onEnter` entered its
            // sub-machine's idle inside the command
            // ([`ai_attack_follow_waypoint_path`]), before the old update
            // goes on, so its draw comes first.
            let entered = std::mem::replace(&mut machine(list, object, module).state, old);
            // `AIFollowWaypointPathState::update` changes the machine's state
            // through `aiAttackFollowWaypointPathAsTeam` but keeps running the
            // old state's update; the state machine later ignores its return
            // code because the current state changed.  Part of that continued
            // work is the skirmish group check below, which creates a fresh
            // team group on this frame.
            let status = internal_move_status(list, ctx, object, module)?;
            let status = skirmish_group_check(list, ctx, object, as_group, goal, status);
            if status != MoveStatus::Continue {
                // The old update goes on to the next waypoint: its draw,
                // the team's waypoint and the unit's path are kept, though
                // the machine ignores what the old state returns.
                let next = super::wander::next_waypoint_allow_backtrack(
                    list, ctx, object, module, current,
                );
                let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state
                else {
                    unreachable!("a follow waypoint path state");
                };
                state.prior_waypoint = Some(current);
                state.current_waypoint = next;
                match next {
                    None => ai_mut(list, object, module).completed_waypoint = Some(current),
                    Some(next) => {
                        if as_group {
                            let team = list.objects[object].team;
                            ctx.teams.teams[team].current_waypoint = Some(next);
                        }
                        set_next_goal(list, ctx, object, module, next, group_offset, true)?;
                    }
                }
            }
            machine(list, object, module).state = entered;
            return Ok(true);
        }
    }
    if append {
        let state = ai_mut(list, object, module);
        if !state.waiting_for_path {
            if let Some(path) = &mut state.path {
                path.append_at_tail(goal, LAYER_GROUND);
                let AiStateId::FollowWaypointPath(follow) =
                    &mut machine(list, object, module).state
                else {
                    unreachable!("a follow waypoint path state");
                };
                follow.append_goal_position = false;
            }
        }
    }
    let team = list.objects[object].team;
    let mut current = current;
    if as_group && ctx.teams.teams[team].current_waypoint != Some(current) {
        // The team has gone on: so does this member.
        let prior = current;
        let Some(next) = ctx.teams.teams[team].current_waypoint else {
            let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state
            else {
                unreachable!("a follow waypoint path state");
            };
            state.prior_waypoint = Some(prior);
            state.current_waypoint = None;
            exit_follow_waypoint_path(list, ctx, object, module);
            return Ok(false);
        };
        let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
            unreachable!("a follow waypoint path state");
        };
        state.prior_waypoint = Some(prior);
        state.current_waypoint = Some(next);
        if !set_next_goal(list, ctx, object, module, next, group_offset, false)? {
            return Ok(false);
        }
        current = next;
    }
    let status = internal_move_status(list, ctx, object, module)?;
    // The group check measures from `m_goalPosition` as it is now: a
    // member following its team on has just computed the new waypoint's.
    let goal = match &machine(list, object, module).state {
        AiStateId::FollowWaypointPath(state) => state.move_to.goal_position,
        _ => goal,
    };
    let status = skirmish_group_check(list, ctx, object, as_group, goal, status);
    if status == MoveStatus::Continue {
        return Ok(false);
    }
    let next = super::wander::next_waypoint_allow_backtrack(list, ctx, object, module, current);
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    state.prior_waypoint = Some(current);
    state.current_waypoint = next;
    let Some(next) = next else {
        ai_mut(list, object, module).completed_waypoint = Some(current);
        exit_follow_waypoint_path(list, ctx, object, module);
        return Ok(false);
    };
    if as_group {
        ctx.teams.teams[team].current_waypoint = Some(next);
    }
    set_next_goal(list, ctx, object, module, next, group_offset, false)?;
    Ok(false)
}

/// `AIFollowWaypointPathState::update`'s temporary skirmish team `AIGroup`:
/// one fresh group per update, never destroyed.  `AIGroup::add` moves each
/// member out of its previous group, so that group empties and dies while
/// this one stays; `getCount`, the separately kept member size, bounds how
/// close the team's center must be to the state's goal to finish early
/// (`reference/.../AIStates.cpp:4166-4186`).
fn skirmish_group_check(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    as_group: bool,
    goal: [f32; 3],
    mut status: MoveStatus,
) -> MoveStatus {
    if !as_group {
        return status;
    }
    let player = controlling_player(list, ctx, object);
    let skirmish = ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == crate::player::AiKind::Skirmish);
    if skirmish {
        let team = list.objects[object].team;
        let group = list.create_team_ai_group(ctx, team);
        let members = list.ai_group_members(group);
        let center = super::group::group_center(list, &members);
        let count = list.ai_groups.group(group).map_or(0, |g| g.count());
        let (dx, dy) = (center[0] - goal[0], center[1] - goal[1]);
        let close = count as f32 * ctx.ai_data.skirmish_group_fudge_value;
        if f64::from(dx * dx + dy * dy).sqrt() as f32 <= close {
            status = MoveStatus::Arrived;
        }
    }
    status
}

/// `computeGoal(false)` for a next waypoint and what follows it in the state's
/// update: adjusting to the last, failing which the state ends, and asking for
/// a path. Whether the state goes on. A state already `replaced` by another
/// (its update running on after it switched the machine) does not end.
#[allow(clippy::too_many_arguments)]
fn set_next_goal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    next: usize,
    offset: [f32; 2],
    replaced: bool,
) -> io::Result<bool> {
    let (mut goal, adjusts, append) =
        compute_waypoint_goal(list, ctx, object, module, next, offset)?;
    ai_mut(list, object, module).path_extra_distance = calc_extra_path_distance(ctx, next);
    let adjusting = get_adjusts_destination(list, object, module, adjusts);
    if adjusting
        && is_doing_ground_movement(list, ctx, object, ai(list, object, module))?
        && !adjust_destination(list, ctx, object, &mut goal)?
    {
        if !replaced {
            exit_follow_waypoint_path(list, ctx, object, module);
        }
        return Ok(false);
    }
    let AiStateId::FollowWaypointPath(state) = &mut machine(list, object, module).state else {
        unreachable!("a follow waypoint path state");
    };
    state.move_to.goal_position = goal;
    state.move_to.adjusts_destination = adjusts;
    state.move_to.waiting_for_path = true;
    state.append_goal_position = append;
    starting_move(ai_mut(list, object, module));
    request_path(list, ctx, object, module, goal, adjusting)?;
    if adjusting {
        let layer = waypoint_goal_layer(list, ctx, next);
        update_goal(list, ctx, object, goal, layer)?;
    }
    Ok(true)
}

/// The machine going idle, with `AIFollowWaypointPathState::onExit`.
pub(super) fn exit_follow_waypoint_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    end_follow_waypoint_path(list, object, module);
    enter_idle(list, ctx, object, module);
}

/// `AIFollowWaypointPathState::onExit`, wherever the machine goes next.
pub(super) fn end_follow_waypoint_path(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        state.locomotor_set.locomotors[current].flags &= !(PRECISE_Z_POS | ULTRA_ACCURATE);
    }
    ending_move(state);
}

/// The machine's `AIInternalMoveToState`: of the temporary state if it
/// has one, whose update stands in for the current state's, or of the
/// move-to or follow-path state.
fn internal(list: &mut ObjectList, object: usize, module: usize) -> &mut MoveToState {
    let m = machine(list, object, module);
    if let Some(temporary) = m
        .temporary
        .as_mut()
        .filter(|t| !t.busy && (t.is_move_to || t.running))
    {
        return match &mut temporary.follow {
            Some(follow) => &mut follow.move_to,
            None => &mut temporary.move_to,
        };
    }
    match &mut m.state {
        AiStateId::MoveTo(state)
        | AiStateId::ReturningForLanding(state)
        | AiStateId::ReturnToDeadAirfield(state) => state,
        AiStateId::JetFlight(state) => &mut state.follow.move_to,
        AiStateId::Taxi(state) => &mut state.move_to,
        AiStateId::FollowPath(state) => &mut state.move_to,
        AiStateId::FollowWaypointPath(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::MoveAndEvacuate(state) => &mut state.move_to,
        AiStateId::ChinookMoveToBuilding(state) => &mut state.move_to,
        AiStateId::MoveAndDelete(state) => &mut state.move_to,
        AiStateId::Wander(state) => &mut state.move_to,
        AiStateId::WanderInPlace(state) => &mut state.move_to,
        AiStateId::MoveAwayFromRepulsors(state) => &mut state.move_to,
        AiStateId::MoveAndTighten(state) => &mut state.move_to,
        AiStateId::FollowWaypointExact(state) => &mut state.move_to,
        AiStateId::AttackMoveTo(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::Enter(state) => &mut state.move_to,
        AiStateId::Dock(state) => &mut state.move_to,
        AiStateId::Hunt(state) => {
            let attack = state.attack.as_mut().expect("an attack");
            match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            }
        }
        AiStateId::Guard(state) => match &mut state.attack {
            Some(attack) => match attack.stage {
                AttackStage::Pursue => &mut attack.pursue_move,
                _ => &mut attack.approach_move,
            },
            None => &mut state.move_to,
        },
        AiStateId::Attack(state) => match state.stage {
            AttackStage::Pursue => &mut state.pursue_move,
            _ => &mut state.approach_move,
        },
        _ => unreachable!("a move state"),
    }
}

/// `StateReturnType`, of those the internal move returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MoveStatus {
    Continue,
    Arrived,
    Failed,
}

/// [`internal_move_status`] for states that go on alike whether the move
/// arrived or failed (these states' failure and success both go to idle or
/// their next step): whether it has ended.
fn update_internal_move_to(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    Ok(internal_move_status(list, ctx, object, module)? != MoveStatus::Continue)
}

/// `AIInternalMoveToState::update`: see [`update_move_to`]. The temporary
/// skirmish team group is in `AIFollowWaypointPathState::update`, not this
/// base state; see [`update_follow_waypoint_path`].
pub(super) fn internal_move_status(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveStatus> {
    let now = ctx.frame;
    let (waiting, retry_path) = {
        let ai = ai(list, object, module);
        (ai.waiting_for_path, ai.retry_path)
    };
    let last = ai(list, object, module).path.as_ref().map(|p| {
        let node = &p.nodes[p.last().expect("a node")];
        (node.position, node.layer)
    });
    let taxiing = matches!(machine(list, object, module).state, AiStateId::Taxi(_));
    let temporary = machine(list, object, module)
        .temporary
        .as_ref()
        .filter(|t| !t.busy && (t.is_move_to || t.running));
    // A temporary exit-production path is an `AIFollowPathState`, whose
    // `computePath` is the internal move's own.
    let out_of_the_way = temporary.is_some_and(|t| !t.is_move_to && t.follow.is_none()) || taxiing;
    let temporary = temporary.is_some();
    let attacking = match &machine(list, object, module).state {
        AiStateId::Attack(_) => true,
        AiStateId::AttackMoveTo(state) => state.attack.is_some(),
        AiStateId::Hunt(_) => true,
        AiStateId::Guard(state) => state.attack.is_some(),
        AiStateId::FollowWaypointPath(state) => state.attack.is_some(),
        _ => false,
    };
    let state = internal(list, object, module);
    if state.waiting_for_path {
        state.path_timestamp = now;
        if waiting {
            return Ok(MoveStatus::Continue);
        }
        let Some((last, last_layer)) = last else {
            if out_of_the_way {
                return Ok(MoveStatus::Arrived);
            }
            return Ok(MoveStatus::Failed);
        };
        state.waiting_for_path = false;
        state.path_goal_position = state.goal_position;
        let adjusts = state.adjusts_destination;
        if get_adjusts_destination(list, object, module, adjusts) {
            update_goal(list, ctx, object, last, last_layer)?;
        } else {
            remove_goal(list, ctx, object)?;
        }
        if !retry_path {
            let state = internal(list, object, module);
            state.try_one_more_repath = false;
        }
    }
    let now = ctx.frame;
    let state = ai(list, object, module);
    let has_path = state.path.is_some();
    let mut force_recompute = !has_path;
    if state.is_blocked_and_stuck || state.blocked_frames > 2 * LOGICFRAMES_PER_SECOND {
        force_recompute = true;
        let state = internal(list, object, module);
        state.blocked_repath_timestamp = now;
    }
    update_moving_conditions(list, object, module);
    let thing = &ctx.things.templates[list.objects[object].template];
    if can_compute_quick_path(list, ctx, object, module)? && kind_of!(thing, "PROJECTILE") {
        // Paths are cheap to compute, so do not delay recomputing them.
        internal(list, object, module).path_timestamp = 0;
        force_recompute = true;
    }
    if has_path {
        ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionOnPath;
    }
    let pos = list.objects[object].position;
    let state = internal(list, object, module);
    if (force_recompute || now.wrapping_sub(state.path_timestamp) > MIN_REPATH_TIME)
        && (force_recompute
            || !is_same_position(pos, state.path_goal_position, state.goal_position))
    {
        if attacking && !temporary {
            if !super::chase::compute_path_of_current_stage(list, ctx, object, module)? {
                return Ok(MoveStatus::Failed);
            }
            if ai(list, object, module).path.is_none() {
                return Ok(MoveStatus::Continue);
            }
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::PositionOnPath;
            return arrival(list, ctx, object, module, pos);
        }
        // AIMoveAwayFromRepulsorsState::computePath: its one path was asked
        // for as it began. After that, it stops moving.
        let moving_away = (!temporary)
            .then(|| match &mut machine(list, object, module).state {
                AiStateId::MoveAwayFromRepulsors(away) => {
                    let ok = away.ok_to_repath_times > 0;
                    if ok {
                        away.ok_to_repath_times -= 1;
                    }
                    Some(ok)
                }
                _ => None,
            })
            .flatten();
        if moving_away == Some(false) {
            return Ok(MoveStatus::Failed);
        }
        // AIMoveAndTightenState::computePath: the approach path stays; a
        // stuck unit asks once for an ordinary path to its goal, and fails
        // when stuck again.
        let stuck = ai(list, object, module).is_blocked_and_stuck;
        let tightening = (!temporary)
            .then(|| match &mut machine(list, object, module).state {
                AiStateId::MoveAndTighten(tighten) => {
                    if !stuck {
                        return Some(true);
                    }
                    let ok = tighten.ok_to_repath_times > 0;
                    if ok {
                        tighten.ok_to_repath_times -= 1;
                    }
                    Some(ok)
                }
                _ => None,
            })
            .flatten();
        if tightening == Some(false) {
            return Ok(MoveStatus::Failed);
        }
        let state = internal(list, object, module);
        if moving_away.is_some() {
            // No request: what it asked for is on its way or here.
        } else if tightening.is_some() {
            if stuck {
                state.waiting_for_path = true;
                let goal = state.goal_position;
                request_path(list, ctx, object, module, goal, true)?;
            }
        } else if out_of_the_way {
            state.waiting_for_path = true;
            // AIMoveOutOfTheWayState::computePath: the path it has stays, a
            // stuck unit pathing through units from now on.
            let ai_state = ai_mut(list, object, module);
            if ai_state.is_blocked_and_stuck {
                ai_state.set_can_path_through_units(true);
            }
        } else {
            // computePath: request the path, then start the move; EA's
            // friendStartingMove clears the blocked frames and the stuck
            // flag here, so the queued search does not patch on the stale
            // flag from the last frame.
            state.waiting_for_path = true;
            let (goal, adjusts) = (state.goal_position, state.adjusts_destination);
            let adjusts = get_adjusts_destination(list, object, module, adjusts);
            request_path(list, ctx, object, module, goal, adjusts)?;
            starting_move(ai_mut(list, object, module));
        }
        let ai_state = ai_mut(list, object, module);
        if ai_state.path.is_none() {
            return Ok(MoveStatus::Continue);
        }
        ai_state.locomotor_goal = LocomotorGoalType::PositionOnPath;
    }
    arrival(list, ctx, object, module, pos)
}

/// The end of `AIInternalMoveToState::update`: has it arrived?
fn arrival(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    pos: [f32; 3],
) -> io::Result<MoveStatus> {
    let adjusts = internal(list, object, module).adjusts_destination;
    let adjusts = get_adjusts_destination(list, object, module, adjusts);
    let dist = locomotor_distance_to_goal(list, ctx, object, module)?;
    let state = ai(list, object, module);
    let Some(current) = state.current_locomotor else {
        return Ok(MoveStatus::Continue);
    };
    if dist < state.locomotor_set.locomotors[current].close_enough_dist {
        if is_doing_ground_movement(list, ctx, object, state)? {
            let path = state.path.as_ref().expect("a path");
            let goal = path.nodes[path.last().expect("a node")].position;
            let delta = [pos[0] - goal[0], pos[1] - goal[1]];
            if (delta[0] * delta[0] + delta[1] * delta[1]).sqrt() > 4.0 * PATHFIND_CELL_SIZE_F {
                return Ok(MoveStatus::Continue);
            }
        }
        if adjusts {
            ai_mut(list, object, module).locomotor_goal = LocomotorGoalType::None;
        }
        return Ok(MoveStatus::Arrived);
    }
    Ok(MoveStatus::Continue)
}

/// `AIUpdateInterface::doLocomotor` with a goal on the path: a unit
/// with no path yet sleeps while it waits for one. On the ground, the
/// locomotor heads for the point `computePointOnPath` gives, at the
/// desired speed within the locomotor's top speed for the body's damage;
/// a blocked unit slows to its blocked speed and then by 5% a frame, and
/// one no longer blocked picks up by 5% a frame from at least a fifth of
/// its speed, never above that limit. The locomotor moves toward the
/// point ([`super::locomotion::move_towards_position`]); a unit no longer
/// blocked counts one blocked frame at most, and the object is an
/// airborne target above the locomotor's targeting height. In the air,
/// the goal and distance are the flight's, past any obstacles.
pub(crate) fn locomotor_on_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    mut blocked: bool,
) -> io::Result<u32> {
    let state = ai(list, object, module);
    if state.path.is_none() {
        if state.waiting_for_path {
            return Ok(UPDATE_SLEEP_FOREVER);
        }
        return Err(unsupported("a locomotor's goal on a path it does not have"));
    }
    let (goal, dist) = if is_doing_ground_movement(list, ctx, object, state)? {
        with_crc_debug(|debug| {
            if let Some(debug) = debug {
                debug.log(format!(
                    "AIUpdateInterface::doLocomotor() - calling computePointOnPath() for {}",
                    debug_describe_object(list, ctx, object)
                ));
            }
        });
        let info = point_on_path(list, ctx, object, module)?;
        // A possible bridge in the path.
        update_layer(list, ctx, object, info.layer)?;
        (info.pos_on_path, info.dist_along_path)
    } else {
        let pos = list.objects[object].position;
        let path = ai_mut(list, object, module).path.as_mut().expect("a path");
        path.compute_flight_dist_to_goal(pos)
    };
    let damage = list.objects[object]
        .body
        .and_then(|b| match &list.objects[object].modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(0);
    let state = ai_mut(list, object, module);
    let locomotor = &state.locomotor_set.locomotors[current];
    let template = &ctx.locomotors.templates[&locomotor.template];
    // getMaxSpeedForCondition (IS_CONDITION_BETTER).
    let mut max_speed = if damage < ctx.minefield.movement_penalty_damage_state {
        template.max_speed
    } else {
        template.max_speed_damaged
    };
    if max_speed > locomotor.max_speed {
        max_speed = locomotor.max_speed;
    }
    let mut speed = state.desired_speed;
    if speed == FAST_AS_POSSIBLE || speed > max_speed {
        speed = max_speed;
    }
    if blocked && speed > state.cur_max_blocked_speed {
        speed = state.cur_max_blocked_speed;
        if state.bump_speed_limit > speed {
            state.bump_speed_limit = speed;
        }
        state.bump_speed_limit *= 0.95;
        speed = state.bump_speed_limit;
    } else {
        blocked = false;
        if state.bump_speed_limit < FAST_AS_POSSIBLE {
            if state.bump_speed_limit < speed * 0.2 {
                state.bump_speed_limit = speed * 0.2;
            }
            state.bump_speed_limit *= 1.05;
        }
        if speed > state.bump_speed_limit {
            speed = state.bump_speed_limit;
        }
    }
    let on_path_dist = dist + state.path_extra_distance;
    super::locomotion::move_towards_position(
        list,
        ctx,
        object,
        module,
        current,
        goal,
        on_path_dist,
        speed,
        &mut blocked,
    )?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// `AIUpdateInterface::doLocomotor` with an explicit goal: toward it, at the
/// desired speed within the locomotor's top speed for the body's damage.
pub(crate) fn locomotor_explicit(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    goal: [f32; 3],
    mut blocked: bool,
) -> io::Result<u32> {
    let max = super::locomotion::current_locomotor_speed(list, ctx, object, module);
    let mut speed = ai(list, object, module).desired_speed;
    if speed == FAST_AS_POSSIBLE || speed > max {
        speed = max;
    }
    super::locomotion::move_towards_position(
        list,
        ctx,
        object,
        module,
        current,
        goal,
        0.0,
        speed,
        &mut blocked,
    )?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// `AIUpdateInterface::doLocomotor` with an angle for a goal.
pub(crate) fn locomotor_angle(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    angle: f32,
    blocked: bool,
) -> io::Result<u32> {
    super::locomotion::move_towards_angle(list, ctx, object, module, current, angle)?;
    finish_locomotor(list, ctx, object, module, current, blocked)
}

/// The end of `AIUpdateInterface::doLocomotor` with a goal: a unit no longer
/// blocked counts one blocked frame at most, and the object is an airborne
/// target above its locomotor's height.
fn finish_locomotor(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    current: usize,
    blocked: bool,
) -> io::Result<u32> {
    let state = ai_mut(list, object, module);
    if !blocked && state.blocked_frames > 1 {
        state.blocked_frames = 1;
    }
    state.cur_max_blocked_speed = FAST_AS_POSSIBLE;
    let locomotor = &state.locomotor_set.locomotors[current];
    let airborne_targeting_height =
        ctx.locomotors.templates[&locomotor.template].airborne_targeting_height;
    // `getHeightAboveTerrain()` caches the height until the object moves
    // again; a missile's `setLayer` after its update keeps it, so its
    // physics still measures from the old layer (reference/ea-AIUpdate.cpp:
    // 2299-2303, ea-MissileAIUpdate.cpp:742-746; g6-airforce-6ffa: missile
    // 2643 crossing onto a bridge at 8500).
    let height = crate::ai::height_above_terrain(list, ctx, object)?;
    let o = &mut list.objects[object];
    if height > airborne_targeting_height as f32 {
        o.status |= OBJECT_STATUS_AIRBORNE_TARGET;
    } else {
        o.status &= !OBJECT_STATUS_AIRBORNE_TARGET;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `isSamePosition`: the goal moved by no more than a tenth of the
/// distance from the unit to it, in 2D.
pub(super) fn is_same_position(ours: [f32; 3], prev: [f32; 3], cur: [f32; 3]) -> bool {
    let diff = [cur[0] - prev[0], cur[1] - prev[1]];
    let to_target = [cur[0] - ours[0], cur[1] - ours[1]];
    let tolerance_sqr =
        (to_target[0] * to_target[0] + to_target[1] * to_target[1]) * (1.0 / (10.0 * 10.0));
    diff[0] * diff[0] + diff[1] * diff[1] <= tolerance_sqr
}

/// `AIUpdateInterface::getLocomotorDistanceToGoal`: none without a goal
/// on a path or a locomotor; on the ground, the distance along the path
/// past its closest point, or the straight distance to the path's end
/// when that is longer or the path's distance is under a cell. A
/// locomotor measuring in 3D and a missile measure straight to the
/// path's end in 3D. An aircraft, a hovercraft and a unit with extra
/// distance to go take the flight's distance, no more than the straight
/// distance in 2D.
pub(crate) fn locomotor_distance_to_goal(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<f32> {
    let state = ai(list, object, module);
    if state.locomotor_goal != LocomotorGoalType::PositionOnPath || state.path.is_none() {
        return Ok(0.0);
    }
    let Some(current) = state.current_locomotor else {
        return Ok(0.0);
    };
    let locomotor = &state.locomotor_set.locomotors[current];
    let thing = &ctx.things.templates[list.objects[object].template];
    if locomotor.flags & IS_CLOSE_ENOUGH_DIST_3D != 0 || kind_of!(thing, "PROJECTILE") {
        let path = state.path.as_ref().expect("a path");
        let goal = path.nodes[path.last().expect("a node")].position;
        let pos = list.objects[object].position;
        let d = [0, 1, 2].map(|i| goal[i] - pos[i]);
        return Ok((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
    }
    let hover = ctx
        .locomotors
        .templates
        .get(&locomotor.template)
        .is_some_and(|t| APPEARANCE_NAMES[t.appearance] == "HOVER");
    // `JetAIUpdate::getTreatAsAircraftForLocoDistToGoal`: a taxiing jet
    // never measures as an aircraft does.
    let taxiing = state.jet.as_ref().is_some_and(|jet| jet.taxi_in_progress);
    let treat_as_aircraft = !is_doing_ground_movement(list, ctx, object, state)?
        || state.path_extra_distance > PATHFIND_CLOSE_ENOUGH
        || hover;
    if treat_as_aircraft && !taxiing {
        let pos = list.objects[object].position;
        let path = ai_mut(list, object, module).path.as_mut().expect("a path");
        let (_, dist) = path.compute_flight_dist_to_goal(pos);
        let goal = path.nodes[path.last().expect("a node")].position;
        let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
        let dist_sqr = dx * dx + dy * dy;
        return Ok(if dist * dist > dist_sqr {
            dist_sqr.sqrt()
        } else {
            dist
        });
    }
    with_crc_debug(|debug| {
        if let Some(debug) = debug {
            debug.log(format!(
                "AIUpdateInterface::getLocomotorDistanceToGoal() - calling computePointOnPath() for object {}",
                list.objects[object].id
            ));
        }
    });
    let info = point_on_path(list, ctx, object, module)?;
    let path = ai(list, object, module).path.as_ref().expect("a path");
    let goal = path.nodes[path.last().expect("a node")].position;
    let pos = list.objects[object].position;
    let (dx, dy) = (goal[0] - pos[0], goal[1] - pos[1]);
    let dist_sqr = dx * dx + dy * dy;
    let dist = info.dist_along_path;
    Ok(if dist < PATHFIND_CELL_SIZE_F || dist * dist < dist_sqr {
        dist_sqr.sqrt()
    } else {
        dist
    })
}

/// `Path::computePointOnPath` for the unit's path from where it stands.
pub(crate) fn point_on_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<PointOnPath> {
    let mut path = ai_mut(list, object, module).path.take().expect("a path");
    let surfaces = ai(list, object, module).locomotor_set.valid_surfaces;
    let pos = list.objects[object].position;
    let info = compute_point_on_path(list, ctx, object, surfaces, &mut path, pos);
    ai_mut(list, object, module).path = Some(path);
    info
}

/// `Pathfinder::updateLayer`: a unit that does not touch the bridge it
/// heads for stays on the ground.
pub(crate) fn update_layer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    mut layer: u8,
) -> io::Result<()> {
    if layer != LAYER_GROUND && !object_interacts_with_bridge_layer(list, object, layer, true)? {
        layer = LAYER_GROUND;
    }
    crate::object::set_layer(list, ctx, object, layer)
}

/// `TerrainLogic::objectInteractsWithBridgeLayer`: a unit on a wall, or
/// over one, touches it; a unit over a bridge or at its ends touches it
/// when near its height, and (if asked) the bridge is not rubble.
pub(crate) fn object_interacts_with_bridge_layer(
    list: &ObjectList,
    object: usize,
    layer: u8,
    consider_bridge_health: bool,
) -> io::Result<bool> {
    let o = &list.objects[object];
    let [x, y, z] = o.position;
    if layer == LAYER_GROUND {
        return Ok(false);
    }
    if layer == LAYER_WALL {
        return Ok(o.layer == LAYER_WALL || list.pathfinder.is_point_on_wall(x, y));
    }
    let Some(bridge) = list.bridges.iter().rev().find(|b| b.layer == layer) else {
        return Ok(false);
    };
    let radius = o.geometry.minor_radius + crate::pathfind::PATHFIND_CELL_SIZE_F / 2.0;
    let bounds = [[x - radius, y - radius], [x + radius, y + radius]];
    if !bridge.is_point_on_bridge(x, y) && !bridge.is_cell_on_end(bounds) {
        return Ok(false);
    }
    let delta = (z - bridge.bridge_height(x, y)?).abs();
    Ok(delta <= crate::pathfind::layer::LAYER_Z_CLOSE_ENOUGH_F
        && (!consider_bridge_health || bridge.cur_damage_state != crate::body::BODY_RUBBLE))
}

/// `AIUpdateInterface::doPathfind`, as the pathfinder's queue reaches
/// the unit: a unit still waiting computes its path to the destination
/// it asked for (no safe, approach or attack path is ever asked for),
/// claims the path's end if that is its final goal and it moves on the
/// ground, waits again if it is to queue later, and otherwise wakes. An
/// attack path settled claims its end and stays one; otherwise it paths
/// near the victim, which it now ignores as an obstacle.
pub(crate) fn do_pathfind(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if !ai(list, object, module).waiting_for_path {
        return Ok(());
    }
    ai_mut(list, object, module).waiting_for_path = false;
    if ai(list, object, module).is_safe_path {
        destroy_path(list, object, module);
        let [first, second] = ai(list, object, module).repulsors;
        let mut pos1 = [-1000.0, -1000.0, 0.0];
        if let Some(repulsor) = list.find(first) {
            pos1 = list.objects[repulsor].position;
        }
        let mut pos2 = pos1;
        if let Some(repulsor) = list.find(second) {
            pos2 = list.objects[repulsor].position;
        }
        let radius = list.objects[object].vision_range + ctx.ai_data.repulsed_distance;
        let path = crate::pathfind::search::find_safe_path(list, ctx, object, pos1, pos2, radius)?;
        ai_mut(list, object, module).path = path;
        return Ok(());
    }
    let state = ai(list, object, module);
    if state.is_approach_path && !is_doing_ground_movement(list, ctx, object, state)? {
        ai_mut(list, object, module).is_approach_path = false;
    }
    if ai(list, object, module).is_approach_path {
        destroy_path(list, object, module);
        let state = ai(list, object, module);
        let (surfaces, downhill, blocked) = (
            state.locomotor_set.valid_surfaces,
            state.locomotor_set.downhill_only,
            state.is_blocked_and_stuck,
        );
        let mut to = state.requested_destination;
        let pos = list.objects[object].position;
        let path = crate::pathfind::search::find_closest_path(
            list, ctx, object, surfaces, downhill, pos, &mut to, blocked, 0.2,
        )?;
        let state = ai_mut(list, object, module);
        state.requested_destination = to;
        state.path = path;
        let state = ai(list, object, module);
        if is_doing_ground_movement(list, ctx, object, state)? {
            if let Some(path) = &state.path {
                let last = &path.nodes[path.last().expect("a node")];
                let (position, layer) = (last.position, last.layer);
                update_goal(list, ctx, object, position, layer)?;
            }
        }
        return Ok(());
    }
    let mut destination = ai(list, object, module).requested_destination;
    if ai(list, object, module).is_attack_path {
        let requested = ai(list, object, module).requested_victim;
        let victim = list.find(requested);
        if super::chase::compute_attack_path(list, ctx, object, module, victim, destination)? {
            if let Some(path) = &ai(list, object, module).path {
                let last = &path.nodes[path.last().expect("a node")];
                let (position, layer) = (last.position, last.layer);
                update_goal(list, ctx, object, position, layer)?;
            }
            // `computeAttackPath` destroyed the old path, which cleared the
            // flag; the new one is an attack path (`ea-AIUpdate.cpp:441-453`).
            ai_mut(list, object, module).is_attack_path = true;
            return Ok(());
        }
        ai_mut(list, object, module).is_attack_path = false;
        if let Some(victim) = victim {
            destination = list.objects[victim].position;
            adjust_to_possible_destination(list, ctx, object, &mut destination)?;
            let state = ai_mut(list, object, module);
            state.requested_destination = destination;
            state.ignore_obstacle = requested;
        }
    }
    compute_path(list, ctx, object, module, destination)?;
    let state = ai(list, object, module);
    if state.is_final_goal && is_doing_ground_movement(list, ctx, object, state)? {
        if let Some(path) = &state.path {
            let last = &path.nodes[path.last().expect("a node")];
            let (position, layer) = (last.position, last.layer);
            update_goal(list, ctx, object, position, layer)?;
        }
    }
    let state = ai_mut(list, object, module);
    if state.queue_for_path_frame > ctx.frame {
        state.waiting_for_path = true;
    }
    if !state.waiting_for_path {
        wake_up_now(list, ctx, object, module);
    }
    Ok(())
}

/// `AIUpdateInterface::computePath` on the ground: the old path goes
/// (unless the unit is blocked and stuck, whose path is patched), and the
/// pathfinder finds a path to a
/// destination the unit can stand on. An ultra-accurate locomotor ends
/// the path exactly at the destination. The locomotor heads along the
/// path, and allies blocking it are moved out of the way. A unit that
/// flies, or one off the map going off it, cannot search and takes a
/// straight path ([`compute_quick_path`]); one going part of the way in a clear line takes
/// one too ([`compute_quick_path`]), as does a unit leaving its factory through other units takes one
/// ([`compute_quick_path`]), moving allies away along it. A unit with
/// no path takes the closest one, its requested destination moving to
/// that path's end, and tries again later. The pathfinder ignores the
/// unit's ignored obstacle for the search. A stuck unit whose patch fails
/// gives up its old path, waits a second for another, snaps its final
/// position and clears the blocking.
pub(super) fn compute_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    if !ai(list, object, module).is_blocked_and_stuck {
        destroy_path(list, object, module);
    }
    let state = ai(list, object, module);
    let surfaces = state.locomotor_set.valid_surfaces;
    if surfaces & surface!("AIR") != 0 && !is_doing_ground_movement(list, ctx, object, state)? {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    ai_mut(list, object, module).retry_path = false;
    let hi = maximum_pathfind_extent(ctx);
    let inside = |p: [f32; 3]| 0.0 < p[0] && p[0] < hi[0] && 0.0 < p[1] && p[1] < hi[1];
    let pos = list.objects[object].position;
    if !inside(destination) && !inside(pos) {
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let state = ai(list, object, module);
    let exiting = matches!(
        &state.machine.as_ref().expect("a machine").state,
        AiStateId::FollowPath(FollowPathState {
            exit_production: true,
            ..
        })
    );
    if exiting && state.can_path_through_units {
        // The special case of exiting a factory: a quick path, the allies
        // on its line moved away, no more pathing through units, and the
        // goal set to the destination (from the AI, as given).
        compute_quick_path(list, ctx, object, module, destination)?;
        move_allies_away_from_destination(list, ctx, object, module, destination)?;
        ai_mut(list, object, module).can_path_through_units = false;
        machine(list, object, module).goal_position = destination;
        return Ok(());
    }
    // Pathfinder::setIgnoreObstacleID, for this search alone.
    list.pathfinder.ignore_obstacle = state.ignore_obstacle;
    let state = ai(list, object, module);
    if !state.is_final_goal
        && is_line_passable(
            list,
            ctx,
            object,
            surfaces,
            list.objects[object].layer,
            pos,
            destination,
            false,
            true,
        )?
    {
        // As in the original, the ignored obstacle stays set.
        return compute_quick_path(list, ctx, object, module, destination);
    }
    let thing = &ctx.things.templates[list.objects[object].template];
    let crusher = thing.crusher_level > 0;
    let mut new_path = None;
    let destination_layer = layer_for_destination(list, ctx, destination)?;
    if valid_movement_position(list, crusher, destination_layer, surfaces, destination) {
        let state = ai(list, object, module);
        let downhill = state.locomotor_set.downhill_only;
        if state.is_blocked_and_stuck {
            let old_path = state.path.clone();
            new_path = match &old_path {
                Some(old_path) => {
                    patch_path(list, ctx, object, surfaces, downhill, old_path, true)?
                }
                None => None,
            };
        } else {
            new_path = find_path(list, ctx, object, surfaces, downhill, pos, destination)?;
        }
    }
    if new_path.is_none() && ai(list, object, module).path.is_none() {
        // The destination is the requested one, moved to the cell
        // nearest it the unit can reach.
        let state = ai(list, object, module);
        let (downhill, blocked) = (
            state.locomotor_set.downhill_only,
            state.is_blocked_and_stuck,
        );
        let mut to = destination;
        new_path = find_closest_path(
            list, ctx, object, surfaces, downhill, pos, &mut to, blocked, 0.0,
        )?;
        let state = ai_mut(list, object, module);
        state.requested_destination = to;
        state.retry_path = true;
    }
    list.pathfinder.ignore_obstacle = INVALID_ID;
    if let Some(mut path) = new_path {
        let state = ai(list, object, module);
        let ultra_accurate = state
            .current_locomotor
            .is_some_and(|c| state.locomotor_set.locomotors[c].flags & ULTRA_ACCURATE != 0);
        if ultra_accurate {
            path.update_last_node(destination, layer_for_destination(list, ctx, destination)?);
        }
        let no_collide = kind_of!(thing, "NO_COLLIDE");
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.locomotor_goal = LocomotorGoalType::PositionOnPath;
        if !no_collide {
            move_allies(list, ctx, object, module)?;
        }
    } else if ai(list, object, module).path.is_some()
        && ai(list, object, module).is_blocked_and_stuck
    {
        // Keep using the old path: give it up, wait a second for another,
        // snap the final position and stop.
        let goal = list.objects[object].position;
        destroy_path(list, object, module);
        ai_mut(list, object, module).queue_for_path_frame = ctx.frame + LOGICFRAMES_PER_SECOND;
        // `setFinalPosition` keeps the snapped position, which the move
        // states have no field for yet.
        snap_position(list, ctx, object, goal)?;
        let state = ai_mut(list, object, module);
        state.blocked_frames = 0;
        state.is_blocked = false;
        state.is_blocked_and_stuck = false;
    }
    let state = ai_mut(list, object, module);
    state.path_timestamp = ctx.frame;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    Ok(())
}

/// `AIUpdateInterface::computeQuickPath`: a path already ending within
/// half a unit of the destination (only a blocked and stuck unit keeps
/// one) stays; otherwise the unit goes straight there, from where it
/// stands at the destination's height (on its layer) to the destination
/// on the ground layer (an aircraft's path is not ported). The path's
/// time is now, and the unit is no longer blocked.
fn compute_quick_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    if let Some(path) = &ai(list, object, module).path {
        if let Some(last) = path.last() {
            let node = &path.nodes[last];
            if node.next_optimized.is_none() {
                let d = [0, 1, 2].map(|i| destination[i] - node.position[i]);
                if d[0] * d[0] + d[1] * d[1] + d[2] * d[2] < 0.25 {
                    return Ok(());
                }
            }
        }
    }
    destroy_path(list, object, module);
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    if kind_of!(thing, "AIRCRAFT") && !kind_of!(thing, "PROJECTILE") {
        let state = ai(list, object, module);
        let wings = state.current_locomotor.is_some_and(|c| {
            let locomotor = &state.locomotor_set.locomotors[c];
            APPEARANCE_NAMES[ctx.locomotors.templates[&locomotor.template].appearance] == "WINGS"
        });
        let path = crate::pathfind::search::aircraft_path(list, ctx, object, wings, destination)?;
        crate::trace_obj!(
            ctx.frame,
            list.objects[object].id,
            "aircraft path to {destination:?} nodes {:?}",
            std::iter::successors(path.head, |&i| path.nodes[i].next)
                .map(|i| path.nodes[i].position)
                .collect::<Vec<_>>()
        );
        let state = ai_mut(list, object, module);
        state.path = Some(path);
        state.path_timestamp = ctx.frame;
        state.blocked_frames = 0;
        state.is_blocked_and_stuck = false;
        return Ok(());
    }
    let mut path = Path {
        cpop_countdown: crate::pathfind::path::MAX_CPOP,
        ..Path::default()
    };
    path.prepend_node(destination, crate::object::LAYER_GROUND);
    let pos = [o.position[0], o.position[1], destination[2]];
    path.prepend_node(pos, o.layer);
    let first = path.first().expect("a node");
    let next = path.nodes[first].next;
    path.set_next_optimized(first, next);
    let state = ai_mut(list, object, module);
    state.path = Some(path);
    state.path_timestamp = ctx.frame;
    state.blocked_frames = 0;
    state.is_blocked_and_stuck = false;
    Ok(())
}

/// `Pathfinder::moveAlliesAwayFromDestination`: along the line of cells
/// from the unit to the destination (on the ground; another layer is not
/// ported), an idle ally standing there, other than the unit and the one
/// it ignores, not busy nor using an ability, moves away from the unit.
fn move_allies_away_from_destination(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    destination: [f32; 3],
) -> io::Result<()> {
    let o = &list.objects[object];
    let mut layer = o.layer;
    if layer == LAYER_GROUND {
        layer = layer_for_destination(list, ctx, destination)?;
    }
    let id = o.id;
    let ignore = ai(list, object, module).ignore_obstacle;
    let cells = crate::pathfind::search::line_cells(list, o.position, destination)?;
    for [x, y] in cells {
        let cell = list
            .pathfinder
            .cell_on(layer, x, y)
            .expect("a cell on the line");
        let pos_unit = cell.info.map_or(INVALID_ID, |info| info.pos_unit);
        if pos_unit == INVALID_ID || pos_unit == id || pos_unit == ignore {
            continue;
        }
        let Some(other) = list.find(pos_unit) else {
            continue;
        };
        if relationship(list, ctx, object, other) != Relationship::Allies {
            continue;
        }
        let Some(m) = ai_module(list, other) else {
            continue;
        };
        if ai(list, other, m).is_moving() {
            continue;
        }
        if ai(list, other, m).is_busy()
            || list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
        {
            continue;
        }
        ai_move_away_from_unit(list, ctx, other, m, object)?;
    }
    Ok(())
}

/// `AIUpdateInterface::isMovingAwayFrom`: in its temporary state, away
/// from this unit.
pub(crate) fn is_moving_away_from(state: &crate::module::AiState, id: ObjectId) -> bool {
    // Only `AI_MOVE_OUT_OF_THE_WAY` counts, not a temporary move, busy
    // or exit-production path (`ea-AIUpdate.cpp:3180-3188`).
    state.machine.as_ref().is_some_and(|m| {
        m.temporary
            .as_ref()
            .is_some_and(|t| !t.is_move_to && !t.busy && t.follow.is_none())
    }) && state.move_out_of_way.contains(&id)
}

/// The source of commands the AI gives its own units.
fn source_ai() -> CommandSource {
    CommandSource::Ai
}

/// `AIUpdateInterface::destroyPath`, its goal cleared through the virtual
/// `setLocomotorGoalNone` (a jet taking off flies on ahead). The path it
/// had is no longer an attack path (`ea-AIUpdate.cpp:2025-2036`), so an
/// approach left without one stops again as soon as it can fire.
pub(crate) fn destroy_path(list: &mut ObjectList, object: usize, module: usize) {
    clear_path(ai_mut(list, object, module));
    super::jet::set_locomotor_goal_none(list, object, module);
}

/// [`destroy_path`] of an object being destroyed, whose goal no longer
/// matters.
pub(crate) fn clear_path(state: &mut crate::module::AiState) {
    state.path = None;
    state.waiting_for_path = false;
    state.is_attack_path = false;
    state.locomotor_goal = LocomotorGoalType::None;
}

/// `AIUpdateInterface::aiMoveAwayFromUnit`, from the AI, through
/// `aiDoCommand`: the dead, and a computer player's units asleep, ignore
/// it. Then `privateMoveAwayFromUnit`: nor will an AI dead or an object
/// that cannot move (a jet's own rules are not ported). A unit already
/// moving away from this one only stops colliding for two seconds if
/// blocked. Otherwise it notes the two units it is moving from, and,
/// when the unit has a path, looks for a way clear of both their paths
/// (pathing through units if it must), which it takes in the temporary
/// `AI_MOVE_OUT_OF_THE_WAY` state for at most ten seconds, moving its own
/// allies out of the way.
pub fn ai_move_away_from_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    unit: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.effectively_dead {
        return Ok(());
    }
    if is_computer_controlled(list, ctx, object) && ai(list, object, module).attitude == AI_SLEEP {
        return Ok(());
    }
    // `DozerAIUpdate::aiDoCommand`'s `AICMD_MOVE_AWAY_FROM_UNIT`: a dozer
    // with a current task ignores it unless the other unit is a dozer too
    // (`reference/ea-DozerAIUpdate.cpp` 2360-2375). `WorkerAIUpdate` has no
    // such case and moves away.
    let other_is_dozer = kind_of!(&ctx.things.templates[list.objects[unit].template], "DOZER");
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    let is_dozer_ai = ctx.things.templates[list.objects[object].template].behavior_modules[i]
        .name
        .as_slice()
        == b"DozerAIUpdate";
    if is_dozer_ai && !other_is_dozer && crate::ai::dozer::has_current_task(list, object, module) {
        return Ok(());
    }
    let id = list.objects[unit].id;
    if intercept_command(
        list,
        ctx,
        object,
        module,
        AiCommand::MoveAwayFromUnit(id),
        source_ai(),
    )? {
        return Ok(());
    }
    if !super::jet::is_allowed_to_move_away(list, object, module) {
        return Ok(());
    }
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let ModuleKind::Behavior(i) = o.modules[module].kind else {
        unreachable!("an AI behavior module");
    };
    if ai(list, object, module).is_ai_dead || kind_of!(thing, "IMMOBILE") || o.disabled_mask != 0 {
        return Ok(());
    }
    if !MOVING_AI_MODULES.contains(&thing.behavior_modules[i].name.as_slice())
        && thing.behavior_modules[i].name.as_slice() != b"AssaultTransportAIUpdate"
    {
        return Err(unsupported(&format!(
            "a unit with {} moving out of the way is not ported",
            String::from_utf8_lossy(&thing.behavior_modules[i].name)
        )));
    }
    let no_collide = kind_of!(thing, "NO_COLLIDE");
    let id = list.objects[unit].id;
    let now = ctx.frame;
    let state = ai_mut(list, object, module);
    if is_moving_away_from(state, id) {
        if state.is_blocked {
            state.ignore_collisions_until = now + 2 * LOGICFRAMES_PER_SECOND;
        }
        return Ok(());
    }
    state.move_out_of_way[1] = state.move_out_of_way[0];
    state.move_out_of_way[0] = id;
    let other2 = state.move_out_of_way[1];
    let path_of = |list: &ObjectList, at: usize| {
        ai_module(list, at).and_then(|m| ai(list, at, m).path.clone())
    };
    let path2 = list.find(other2).and_then(|at| path_of(list, at));
    let Some(unit_path) = path_of(list, unit) else {
        return Ok(());
    };
    let path2 = path2.as_ref();
    let mut new_path = get_move_away_from_path(list, ctx, object, unit, &unit_path, path2)?;
    if new_path.is_none() && !ai(list, object, module).can_path_through_units {
        ai_mut(list, object, module).set_can_path_through_units(true);
        new_path = get_move_away_from_path(list, ctx, object, unit, &unit_path, path2)?;
    }
    let Some(new_path) = new_path else {
        return Ok(());
    };
    destroy_path(list, object, module);
    ai_mut(list, object, module).path = Some(new_path);
    wake_up_now(list, ctx, object, module);
    set_temporary_move_out_of_the_way(list, ctx, object, module)?;
    if ai(list, object, module).path.is_some() && !no_collide {
        move_allies(list, ctx, object, module)?;
    }
    Ok(())
}

/// `AIStateMachine::setTemporaryState(AI_MOVE_OUT_OF_THE_WAY)`: a state
/// already there exits, losing the path just found, so that the new one
/// has none to take and fails at once. `AIMoveOutOfTheWayState::onEnter`
/// heads for the path's end, adjusting it, and keeps the path
/// (`computePath`); an `OBJECT_STATUS_IMMOBILE` unit fails the internal
/// move, so the state exits (destroying the path) and none is kept.
fn set_temporary_move_out_of_the_way(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    if ai(list, object, module).path.is_none() {
        exit_temporary_state(list, object, module);
        return Ok(());
    }
    if move_on_enter_fails(list, object) {
        // `AIMoveOutOfTheWayState::onEnter` passes on the internal move's
        // failure; `StateMachine::setTemporaryState` then exits the state
        // it just entered, whose `onExit` destroys the path and clears
        // the through-units and moved-out-of-way flags, and keeps no
        // temporary state.
        exit_out_of_the_way(list, object, module);
        return Ok(());
    }
    let move_to = out_of_the_way_on_enter(list, ctx, object, module)?;
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 10 * LOGICFRAMES_PER_SECOND,
        is_move_to: false,
        busy: false,
        running,
        follow: None,
    });
    Ok(())
}

/// `AIMoveOutOfTheWayState::onEnter`, the unit having a path: it heads for
/// the path's end, and its `computePath` only keeps the path it has.
pub(super) fn out_of_the_way_on_enter(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<MoveToState> {
    let path = ai(list, object, module).path.as_ref().expect("a path");
    let goal = path.nodes[path.last().expect("a node")].position;
    let mut move_to = new_move_to(list, object, module, goal, true);
    internal_on_enter_before_path(list, ctx, object, module, &mut move_to)?;
    move_to.waiting_for_path = true;
    let state = ai_mut(list, object, module);
    if state.is_blocked_and_stuck {
        state.set_can_path_through_units(true);
    }
    internal_on_enter_after_path(list, ctx, object, module);
    Ok(move_to)
}

/// `AIMoveOutOfTheWayState::onExit`, but for the machine's temporary state.
pub(super) fn exit_out_of_the_way(list: &mut ObjectList, object: usize, module: usize) {
    let state = ai_mut(list, object, module);
    state.movement_complete = true;
    state.is_moving = false;
    destroy_path(list, object, module);
    let state = ai_mut(list, object, module);
    state.can_path_through_units = false;
    state.move_out_of_way = [INVALID_ID; 2];
}

/// `AIStateMachine::setTemporaryState(AI_MOVE_TO)`: a state already there
/// exits, and the state enters ([`move_to_on_enter`]), for 20 seconds.
fn set_temporary_move_to(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    let Some(move_to) = move_to_on_enter(list, ctx, object, module)? else {
        return Ok(());
    };
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 20 * LOGICFRAMES_PER_SECOND,
        is_move_to: true,
        busy: false,
        running,
        follow: None,
    });
    Ok(())
}

/// `AIMoveOutOfTheWayState::onExit`: the move ends and its path goes, it
/// stops pathing through units and forgets the units it moved from. A
/// temporary `AI_MOVE_TO` only ends the move; being the machine's one
/// instance of that state, a current `AI_MOVE_TO` carries on from it.
fn exit_temporary_state(list: &mut ObjectList, object: usize, module: usize) {
    let m = machine(list, object, module);
    if m.temporary.as_ref().is_some_and(|t| t.follow.is_some()) {
        // `AIFollowPathState::onExit`.
        m.temporary = None;
        exit_follow_path(ai_mut(list, object, module));
        return;
    }
    if m.temporary.as_ref().is_some_and(|t| t.busy) {
        m.temporary = None;
        return;
    }
    if m.temporary.as_ref().is_some_and(|t| t.is_move_to) {
        let temporary = m.temporary.take().expect("a temporary state");
        if let AiStateId::MoveTo(state) = &mut m.state {
            *state = temporary.move_to;
        }
        ending_move(ai_mut(list, object, module));
        return;
    }
    exit_out_of_the_way(list, object, module);
    machine(list, object, module).temporary = None;
}

/// `AIUpdateInterface::doQuickExit`, for a unit a tunnel puts out in a
/// hurry: the path becomes the machine's goal path and
/// `AI_FOLLOW_EXITPRODUCTION_PATH` its temporary state for ten seconds,
/// so the current state (a tunnel network guard) stays as it is
/// (`reference/ea-AIUpdate.cpp:3875-3888`). `AIStateMachine::setTemporaryState`
/// first exits any temporary state, and one whose `onEnter` fails exits
/// at once (`AIStates.cpp:927-972`). The machine's one exit-production
/// `AIFollowPathState` keeps its retries and adjust flag between entries.
pub(crate) fn do_quick_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: Vec<[f32; 3]>,
) -> io::Result<()> {
    machine(list, object, module).goal_path = path;
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    if list.objects[object].status & OBJECT_STATUS_IMMOBILE != 0
        || machine(list, object, module).goal_path.is_empty()
    {
        // `AIInternalMoveToState::onEnter` fails for the immobile, and
        // `AIFollowPathState::onEnter` for an empty path: the state exits.
        exit_follow_path(ai_mut(list, object, module));
        return Ok(());
    }
    let adjusts = machine(list, object, module).follow_path_adjusts[1];
    let mut follow = follow_path_on_enter(list, ctx, object, module, true, adjusts)?;
    let m = machine(list, object, module);
    follow.retry_count = m.follow_path_retry_count[1];
    m.follow_path_adjusts[1] = follow.move_to.adjusts_destination;
    let move_to = follow.move_to.clone();
    m.temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + 10 * LOGICFRAMES_PER_SECOND,
        is_move_to: false,
        busy: false,
        running,
        follow: Some(follow),
    });
    Ok(())
}

/// `AIUpdateInterface::aiBusy`: it does nothing until told otherwise.
pub(crate) fn ai_busy(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
) -> io::Result<()> {
    if locked_into_reinforcement_run(list, object, module) {
        // `privateBusy`'s clear and state are refused while the machine is
        // locked; the command source is still kept.
        ai_mut(list, object, module).last_command_source = source;
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let state = ai_mut(list, object, module);
    state.last_command_source = source;
    {
        let machine = state.machine.as_mut().expect("a machine");
        // `AIStateMachine::clear`: `internalClear` forgets the goal object
        // and position (`reference/ea-StateMachine.cpp:333-338`), and the
        // goal path goes (`reference/ea-AIStates.cpp:1025-1035`). A unit
        // unpacking for a special ability so no longer heads for its
        // target when something later moves it in a temporary state.
        machine.goal_object = INVALID_ID;
        machine.goal_position = [0.0; 3];
        machine.goal_path.clear();
        // `StateMachine::internalSetState` stops any state-machine sleep.
        machine.sleep_till = 0;
        machine.state = AiStateId::Busy;
    }
    // `AIStateMachine::setState` -> `friend_notifyStateMachineChanged`
    // -> `wakeUpNow`.
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `setTemporaryState(AI_BUSY, UPDATE_SLEEP_NONE)`: any other ends for it, and it
/// runs out of time on the next frame unless set again.
pub(super) fn set_busy_temporary_state(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let running = machine(list, object, module)
        .temporary
        .as_ref()
        .is_some_and(|t| t.running);
    if machine(list, object, module).temporary.is_some() {
        exit_temporary_state(list, object, module);
    }
    let move_to = new_move_to(list, object, module, [0.0; 3], false);
    machine(list, object, module).temporary = Some(crate::module::TemporaryState {
        move_to,
        frame_end: ctx.frame + UPDATE_SLEEP_NONE,
        is_move_to: false,
        busy: true,
        running,
        follow: None,
    });
}

/// `AIStateMachine::updateStateMachine` of a temporary state, the dead
/// leaving it and any other updating ([`update_internal_move_to`]): a
/// temporary `AI_MOVE_TO` whose move the mood matrix turns into an attack
/// move gives way to `AI_ATTACK_MOVE_TO`, which updates next frame as the
/// temporary update's `CONTINUE` returns from the machine. Any other ends
/// on arriving or running out of time (`AI_MOVE_TO` also on failing).
/// Whether the current state updates this frame too.
pub(crate) fn update_temporary_state(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<bool> {
    let temporary = machine(list, object, module)
        .temporary
        .as_ref()
        .expect("a temporary state");
    let (is_move_to, frame_end, goal) = (
        temporary.is_move_to,
        temporary.frame_end,
        temporary.move_to.goal_position,
    );
    if temporary.follow.is_some() {
        // `AIFollowPathState::update` of `AI_FOLLOW_EXITPRODUCTION_PATH`,
        // which has no check for a dead owner either.
        let running = |list: &mut ObjectList, on: bool| {
            if let Some(t) = &mut machine(list, object, module).temporary {
                t.running = on;
            }
        };
        running(list, true);
        let status = follow_path_status(list, ctx, object, module)?;
        running(list, false);
        if status == MoveStatus::Continue && frame_end >= ctx.frame {
            return Ok(false);
        }
        exit_temporary_state(list, object, module);
        return Ok(true);
    }
    if temporary.busy {
        // `AIBusyState::update` continues even for a dead owner: a unit
        // dying while it packs or unpacks keeps idling until the state's
        // frame limit, and the main state does not run that frame
        // (`ea-AIStateMachine.h:350`, `ea-AIStates.cpp:868-891`).
        if frame_end >= ctx.frame {
            return Ok(false);
        }
        exit_temporary_state(list, object, module);
        return Ok(true);
    }
    // `AIMoveToState::update`'s mood matrix, whose `m_isMoveTo` is true
    // for this temporary `AI_MOVE_TO` and false for a move out of the way.
    // Its `m_goalPosition` is the temporary move's goal, adjusted by
    // `onEnter`, not the machine's unadjusted goal.
    if is_move_to && move_becomes_attack_move(list, ctx, object, module) {
        ai_attack_move_to_position(list, ctx, object, module, goal, CommandSource::Ai)?;
        if matches!(
            machine(list, object, module).state,
            AiStateId::AttackMoveTo(_)
        ) {
            // `privateAttackMoveToPosition` cleared the machine and entered
            // `AI_ATTACK_MOVE_TO`, whose `onEnter` started its move in place
            // of the temporary's. The old temporary state updates on once
            // more after the command, as `AIMoveToState::update` does, and
            // its own move decides whether it ended. With
            // RETAIL_COMPATIBLE_CRC, `AIStateMachine::clear` kept the
            // temporary state, so a move that continues stays and converts
            // again next frame. As in the plain move below, a dead owner
            // does not end it: `AIMoveToState::update` has no such check.
            update_move_to_goal(list, ctx, object, module);
            let ended = internal_move_status(list, ctx, object, module)? != MoveStatus::Continue;
            if !ended && frame_end >= ctx.frame {
                // The temporary would continue, so the machine returns as it
                // does for any temporary state: the new state is next frame.
                return Ok(false);
            }
            exit_temporary_state(list, object, module);
            return Ok(true);
        }
        // The command changed nothing (dead, asleep, intercepted or not
        // mobile), so the temporary move goes on as any other.
    }
    let running = |list: &mut ObjectList, on: bool| {
        if let Some(t) = &mut machine(list, object, module).temporary {
            t.running = on;
        }
    };
    running(list, true);
    // Only `AIMoveOutOfTheWayState::update` ends for a dead owner;
    // `AIMoveToState::update` has no such check (`ea-AIStates.cpp:2076-2155,
    // 2177-2182`). A temporary `AI_MOVE_TO` therefore keeps steering a dead
    // jet toward its goal, and as it returns `CONTINUE` the machine never
    // reaches `AIDeadState::update`'s `setLocomotorGoalNone`
    // (`ea-AIStates.cpp:868-881, 1515-1520`).
    let arrived = if is_move_to {
        update_move_to_goal(list, ctx, object, module);
        internal_move_status(list, ctx, object, module)? != MoveStatus::Continue
    } else {
        list.objects[object].effectively_dead || update_internal_move_to(list, ctx, object, module)?
    };
    running(list, false);
    if !arrived && frame_end >= ctx.frame {
        return Ok(false);
    }
    exit_temporary_state(list, object, module);
    Ok(true)
}

/// `Pathfinder::moveAllies`: only for a path blocked by allies (or any
/// dozer's or harvester's), and not over two calls deep, the allies
/// standing on the cells around its nodes, from the end back to before
/// the first, move out of the way: not infantry by infantry, nor vehicles
/// by infantry unless the path is blocked, nor the one it ignores, nor
/// allies moving, attacking, busy or using an ability.
pub(super) fn move_allies(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    let path: Path = ai(list, object, module).path.clone().expect("a path");
    if !kind_of!(thing, "DOZER") && !kind_of!(thing, "HARVESTER") && !path.blocked_by_ally {
        return Ok(());
    }
    list.pathfinder.move_allies_depth += 1;
    let result = if list.pathfinder.move_allies_depth > 2 {
        Ok(())
    } else {
        move_allies_on_path(list, ctx, object, module, &path)
    };
    list.pathfinder.move_allies_depth -= 1;
    result
}

fn move_allies_on_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    path: &Path,
) -> io::Result<()> {
    let o = &list.objects[object];
    let id = o.id;
    let thing = &ctx.things.templates[o.template];
    let ignore = ai(list, object, module).ignore_obstacle;
    let (radius, center) = radius_and_center(&o.geometry);
    let above = radius + i32::from(center);
    let infantry = kind_of!(thing, "INFANTRY");
    let mut node = path.last();
    while let Some(n) = node {
        if Some(n) == path.first() {
            break;
        }
        let (cell, _) = world_to_cell(list, path.nodes[n].position);
        for i in cell[0] - radius..cell[0] + above {
            for j in cell[1] - radius..cell[1] + above {
                let Some(c) = list.pathfinder.cell_on(path.nodes[n].layer, i, j) else {
                    continue;
                };
                let pos_unit = c.info.map_or(INVALID_ID, |info| info.pos_unit);
                if pos_unit == INVALID_ID || pos_unit == id || pos_unit == ignore {
                    continue;
                }
                let Some(other) = list.find(pos_unit) else {
                    continue;
                };
                if relationship(list, ctx, object, other) != Relationship::Allies {
                    continue;
                }
                let them = &ctx.things.templates[list.objects[other].template];
                if infantry && kind_of!(them, "INFANTRY") {
                    continue;
                }
                if infantry && !path.blocked_by_ally {
                    continue;
                }
                let Some(their_module) = ai_module(list, other) else {
                    continue;
                };
                let theirs = ai(list, other, their_module);
                // Zero Hour leaves alone allies that are attacking (8/14/2003),
                // using an ability or busy (Patch 1.01's Black Lotus fix).
                if theirs.is_moving()
                    || super::mood::is_in_attack_state(list, other, their_module)
                    || list.objects[other].status & OBJECT_STATUS_IS_USING_ABILITY != 0
                    || ai(list, other, their_module).is_busy()
                {
                    continue;
                }
                ai_move_away_from_unit(list, ctx, other, their_module, object)?;
            }
        }
        node = path.nodes[n].prev;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::missile_lead;

    #[test]
    fn a_missile_lead_rounds_each_step_to_single_precision() {
        // Replay 12-11-35, missile 602 at frame 5730: retail leads
        // 41B303A9; the double expression would give 41B303AA.
        let lead = missile_lead(
            f32::from_bits(0x4345_4409),
            f32::from_bits(0x3FB5_04C9),
            f32::from_bits(0x40C7_7979),
        );
        assert_eq!(lead.to_bits(), 0x41B3_03A9);
    }
}
