// Based on EA's AIUpdate.cpp (AIUpdateInterface::xfer), the AIUpdate
// directory's DozerAIUpdate.cpp, WorkerAIUpdate.cpp, SupplyTruckAIUpdate.cpp,
// ChinookAIUpdate.cpp, JetAIUpdate.cpp, MissileAIUpdate.cpp,
// TransportAIUpdate.cpp, AssaultTransportAIUpdate.cpp,
// DeliverPayloadAIUpdate.cpp, HackInternetAIUpdate.cpp,
// RailedTransportAIUpdate.cpp, DeployStyleAIUpdate.cpp and
// WanderAIUpdate.cpp, and AIStates.cpp, AIGuard.cpp, AITNGuard.cpp,
// AIGuardRetaliate.cpp, AIDock.cpp, TurretAI.cpp, AIPathfind.cpp (Path),
// Locomotor.cpp, Squad.cpp, Damage.cpp and StateMachine.cpp (each class's
// xfer); see reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The `AIUpdateInterface` family's `xfer`s.
//!
//! The retail block is retail's layout, written from the port's
//! [`AiState`]: the update module, `AIUpdateInterface::xfer` version 4 with
//! its state machine (only each machine's current state, as
//! `StateMachine::xfer` writes it), path, locomotors and turrets, then each
//! subclass's own part. What retail holds that the port does not model is
//! written as retail's constructor leaves it or as the port's state
//! derives it (see each function).
//!
//! The port's state machine is not retail's: one enum value stands for the
//! current state with what the port keeps of its sub-machines, the port
//! keeps state retail recomputes or keeps in non-current state objects, and
//! some of its states stand for several of retail's. So a load reads the
//! retail block into the AI state's own top-level fields that retail's
//! layout carries exactly, and reads the machines, path, locomotors and
//! subclass machines into scratch copies only; the extras ([`port`])
//! then restore the whole of the port's AI state.
use super::{update_module, ModuleXfer, ModuleXferArgs};
use crate::module::{
    AiCommand, AiMachine, AiState, AiStateId, AttackStage, AttackState, ChinookFlightStatus,
    CommandSource, DeployStage, DockStage, DockState, DozerAction, DozerIdle, DozerPrimary,
    FollowPathState, GuardMode, GuardStage, GuardState, GuardTarget, HuntState, LocomotorGoalType,
    ModuleState, MoveToState, SupplyTruckState, TaxiMode, TemporaryState, Turret,
};
use crate::object::{ObjectId, INVALID_ID};
use crate::object_xfer::{invalid, version};
use crate::pathfind::path::Path;
use crate::script_engine::AttackPriorityInfo;
use crate::team::TeamFactory;
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::xfer::{Coord2D, Coord3D, ICoord2D, Matrix3D, Xfer, XferMode};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::module::LOCOMOTOR_SET_NAMES;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::terrain_logic::Waypoint;
use port::{Blank, Sx};
use std::io;

mod port;
#[cfg(test)]
mod tests;

pub(super) fn lookup(class: &[u8]) -> Option<ModuleXfer> {
    Some(match class {
        b"AIUpdateInterface" => ModuleXfer::with_extras(ai_update_interface, ai_extras),
        b"TransportAIUpdate" | b"WanderAIUpdate" => ModuleXfer::with_extras(plain_ai, ai_extras),
        b"DeployStyleAIUpdate" => ModuleXfer::with_extras(deploy_style, ai_extras),
        b"RailedTransportAIUpdate" => ModuleXfer::with_extras(railed_transport, ai_extras),
        b"MissileAIUpdate" => ModuleXfer::with_extras(missile, ai_extras),
        b"SupplyTruckAIUpdate" => ModuleXfer::with_extras(supply_truck, ai_extras),
        b"ChinookAIUpdate" => ModuleXfer::with_extras(chinook, ai_extras),
        b"AssaultTransportAIUpdate" => ModuleXfer::with_extras(assault_transport, ai_extras),
        b"HackInternetAIUpdate" => ModuleXfer::with_extras(hack_internet, ai_extras),
        b"JetAIUpdate" => ModuleXfer::with_extras(jet, ai_extras),
        b"DozerAIUpdate" => ModuleXfer::with_extras(dozer, ai_extras),
        b"WorkerAIUpdate" => ModuleXfer::with_extras(worker, ai_extras),
        b"DeliverPayloadAIUpdate" => ModuleXfer::with_extras(deliver_payload, ai_extras),
        b"FlightDeckBehavior" => ModuleXfer::with_extras(flight_deck, ai_extras),
        _ => return None,
    })
}

// ---------------------------------------------------------------------------
// Constants of retail's layout.

/// `StateMachine.h`'s `INVALID_STATE_ID`.
const INVALID_STATE_ID: u32 = 999_999;
/// `TerrainLogic.h`'s `INVALID_WAYPOINT_ID`.
const INVALID_WAYPOINT_ID: u32 = 0x7FFF_FFFF;
/// `LAYER_GROUND`.
const LAYER_GROUND: u32 = 1;
/// `GUARDTARGET_LOCATION`, `_OBJECT`, `_AREA` and `_NONE`.
const GUARDTARGET_LOCATION: u32 = 0;
const GUARDTARGET_OBJECT: u32 = 1;
const GUARDTARGET_AREA: u32 = 2;
const GUARDTARGET_NONE: u32 = 3;
/// `Weapon.h`'s `NO_MAX_SHOTS_LIMIT`.
const NO_MAX_SHOTS_LIMIT: i32 = 0x7fff_ffff;
/// `AICMD_NO_COMMAND`.
const AICMD_NO_COMMAND: i32 = -1;
/// `DAMAGE_EXPLOSION`, `DAMAGE_UNRESISTABLE`, `DEATH_NORMAL` and
/// `OBJECT_STATUS_NONE`: a fresh `DamageInfoInput`.
const DAMAGE_EXPLOSION: u32 = 0;
const DAMAGE_UNRESISTABLE: u32 = 11;

/// `AIStateType` (`AIStateMachine.h`).
mod ids {
    pub const AI_IDLE: u32 = 0;
    pub const AI_MOVE_TO: u32 = 1;
    pub const AI_FOLLOW_WAYPOINT_PATH_AS_TEAM: u32 = 2;
    pub const AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS: u32 = 3;
    pub const AI_FOLLOW_WAYPOINT_PATH_AS_TEAM_EXACT: u32 = 4;
    pub const AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS_EXACT: u32 = 5;
    pub const AI_FOLLOW_PATH: u32 = 6;
    pub const AI_FOLLOW_EXITPRODUCTION_PATH: u32 = 7;
    pub const AI_WAIT: u32 = 8;
    pub const AI_ATTACK_POSITION: u32 = 9;
    pub const AI_ATTACK_OBJECT: u32 = 10;
    pub const AI_FORCE_ATTACK_OBJECT: u32 = 11;
    pub const AI_ATTACK_AND_FOLLOW_OBJECT: u32 = 12;
    pub const AI_DEAD: u32 = 13;
    pub const AI_DOCK: u32 = 14;
    pub const AI_ENTER: u32 = 15;
    pub const AI_GUARD: u32 = 16;
    pub const AI_HUNT: u32 = 17;
    pub const AI_WANDER: u32 = 18;
    pub const AI_PANIC: u32 = 19;
    pub const AI_ATTACK_SQUAD: u32 = 20;
    pub const AI_GUARD_TUNNEL_NETWORK: u32 = 21;
    pub const AI_GET_REPAIRED: u32 = 22;
    pub const AI_MOVE_OUT_OF_THE_WAY: u32 = 23;
    pub const AI_MOVE_AND_TIGHTEN: u32 = 24;
    pub const AI_MOVE_AND_EVACUATE: u32 = 25;
    pub const AI_MOVE_AND_EVACUATE_AND_EXIT: u32 = 26;
    pub const AI_MOVE_AND_DELETE: u32 = 27;
    pub const AI_ATTACK_AREA: u32 = 28;
    // 29, AI_HACK_INTERNET, is the hacker's own machine's (below).
    pub const AI_ATTACK_MOVE_TO: u32 = 30;
    pub const AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS: u32 = 31;
    pub const AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM: u32 = 32;
    pub const AI_FACE_OBJECT: u32 = 33;
    pub const AI_FACE_POSITION: u32 = 34;
    pub const AI_RAPPEL_INTO: u32 = 35;
    pub const AI_COMBATDROP: u32 = 36;
    pub const AI_EXIT: u32 = 37;
    pub const AI_PICK_UP_CRATE: u32 = 38;
    pub const AI_MOVE_AWAY_FROM_REPULSORS: u32 = 39;
    pub const AI_WANDER_IN_PLACE: u32 = 40;
    pub const AI_BUSY: u32 = 41;
    pub const AI_EXIT_INSTANTLY: u32 = 42;
    pub const AI_GUARD_RETALIATE: u32 = 43;

    /// `JetAIStateType` (`JetAIUpdate.cpp:67`).
    pub const TAXI_FROM_HANGAR: u32 = 1001;
    pub const TAKING_OFF_AWAIT_CLEARANCE: u32 = 1002;
    pub const TAXI_TO_TAKEOFF: u32 = 1003;
    pub const PAUSE_BEFORE_TAKEOFF: u32 = 1004;
    pub const JET_TAKING_OFF: u32 = 1005;
    pub const LANDING_AWAIT_CLEARANCE: u32 = 1006;
    pub const JET_LANDING: u32 = 1007;
    pub const TAXI_FROM_LANDING: u32 = 1008;
    pub const ORIENT_FOR_PARKING_PLACE: u32 = 1009;
    pub const RELOAD_AMMO: u32 = 1010;
    pub const RETURNING_FOR_LANDING: u32 = 1011;
    pub const RETURN_TO_DEAD_AIRFIELD: u32 = 1012;
    pub const CIRCLING_DEAD_AIRFIELD: u32 = 1013;

    /// `ChinookAIStateType` (`ChinookAIUpdate.cpp:61`).
    pub const CHINOOK_TAKING_OFF: u32 = 1001;
    pub const CHINOOK_LANDING: u32 = 1002;
    pub const MOVE_TO_AND_LAND: u32 = 1003;
    pub const MOVE_TO_AND_EVAC: u32 = 1004;
    pub const LAND_AND_EVAC: u32 = 1005;
    pub const EVAC_AND_TAKEOFF: u32 = 1006;
    pub const MOVE_TO_AND_EVAC_AND_EXIT: u32 = 1007;
    pub const LAND_AND_EVAC_AND_EXIT: u32 = 1008;
    pub const EVAC_AND_EXIT: u32 = 1009;
    pub const TAKEOFF_AND_EXIT: u32 = 1010;
    pub const HEAD_OFF_MAP: u32 = 1011;
    pub const MOVE_TO_COMBAT_DROP: u32 = 1012;
    pub const DO_COMBAT_DROP: u32 = 1013;
    pub const MOVE_TO_AND_EVAC_AND_EXIT_INIT: u32 = 1014;

    /// `HackInternetAIUpdate.h:123`.
    pub const UNPACKING: u32 = 1000;
    pub const HACK_INTERNET: u32 = 1001;
    pub const PACKING: u32 = 1002;

    /// `AttackStateMachine::StateType`.
    pub const CHASE_TARGET: u32 = 0;
    pub const APPROACH_TARGET: u32 = 1;
    pub const AIM_AT_TARGET: u32 = 2;
    pub const FIRE_WEAPON: u32 = 3;

    /// The guard machines' states (`AIGuard.h:53`, `AITNGuard.h:53`,
    /// `AIGuardRetaliate.h:51`), numbered alike.
    pub const GUARD_INNER: u32 = 5000;
    pub const GUARD_IDLE: u32 = 5001;
    pub const GUARD_OUTER: u32 = 5002;
    pub const GUARD_RETURN: u32 = 5003;
    pub const GUARD_GET_CRATE: u32 = 5004;
    pub const GUARD_ATTACK_AGGRESSOR: u32 = 5005;
}
use ids::*;

/// The machine kinds whose state IDs above 1000 differ.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Jet,
    Heli,
    Chinook,
    Hacker,
}

/// What the layouts look things up in.
struct Cx<'a> {
    names: &'a NameKeyGenerator,
    triggers: &'a [PolygonTrigger],
    waypoints: &'a [Waypoint],
    attack_infos: &'a [AttackPriorityInfo],
    teams: &'a TeamFactory,
    kind: Kind,
    /// The goal layer the internal moves are written with.
    layer: u32,
}

impl Cx<'_> {
    fn waypoint_id(&self, index: Option<usize>) -> u32 {
        index
            .and_then(|i| self.waypoints.get(i))
            .map_or(INVALID_WAYPOINT_ID, |w| w.id)
    }

    fn waypoint_index(&self, id: u32) -> Option<usize> {
        self.waypoints.iter().position(|w| w.id == id)
    }

    fn trigger_name(&self, index: Option<usize>) -> Vec<u8> {
        index
            .and_then(|i| self.triggers.get(i))
            .map(|t| t.trigger_name.clone())
            .unwrap_or_default()
    }

    fn trigger_index(&self, name: &[u8]) -> Option<usize> {
        if name.is_empty() {
            return None;
        }
        self.triggers.iter().position(|t| t.trigger_name == name)
    }

    fn name(&self, key: u32) -> Vec<u8> {
        self.names
            .key_to_name(key)
            .map(<[u8]>::to_vec)
            .unwrap_or_default()
    }
}

/// The AI state of the module, and what its layout looks things up in.
fn parts<'a>(args: &'a mut ModuleXferArgs<'_, '_>) -> io::Result<(&'a mut AiState, Cx<'a>)> {
    let ctx = &*args.ctx;
    let data = crate::upgrade::module_data(args.list, ctx, args.object, args.module);
    let kind = match data {
        Some(ModuleData::JetAiUpdate(d)) if d.needs_runway => Kind::Jet,
        Some(ModuleData::JetAiUpdate(_)) => Kind::Heli,
        Some(ModuleData::ChinookAiUpdate(_)) => Kind::Chinook,
        Some(ModuleData::HackInternetAiUpdate(_)) => Kind::Hacker,
        _ => Kind::Plain,
    };
    let list = &mut *args.list;
    let attack_infos: &[AttackPriorityInfo] = match &list.scripts {
        Some(scripts) => &scripts.attack_infos,
        None => &[],
    };
    let ModuleState::Ai(state) = &mut list.objects[args.object].modules[args.module].state else {
        return Err(invalid("an AI module without its state"));
    };
    let terrain = ctx.terrain;
    let layer = state.destination_layer.map_or(LAYER_GROUND, u32::from);
    Ok((
        state,
        Cx {
            names: &*ctx.name_keys,
            triggers: terrain.map_or(&[], |t| t.polygon_triggers),
            waypoints: terrain.map_or(&[], |t| t.waypoints),
            attack_infos,
            teams: &*ctx.teams,
            kind,
            layer,
        },
    ))
}

/// The port's whole AI state (see [`port`]).
fn ai_extras(xfer: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(xfer, 1)?;
    let ModuleState::Ai(state) = args.state() else {
        return Err(invalid("an AI module without its state"));
    };
    state.sx(xfer)
}

// ---------------------------------------------------------------------------
// Small layouts.

fn coord(x: &mut dyn Xfer, v: &mut [f32; 3]) -> io::Result<()> {
    let mut c = Coord3D {
        x: v[0],
        y: v[1],
        z: v[2],
    };
    x.xfer_coord3d(&mut c)?;
    *v = [c.x, c.y, c.z];
    Ok(())
}

fn data_coord(x: &mut dyn Xfer, v: &mut iron_dunes_data::fields::Coord3D) -> io::Result<()> {
    let mut c = [v.x, v.y, v.z];
    coord(x, &mut c)?;
    *v = iron_dunes_data::fields::Coord3D {
        x: c[0],
        y: c[1],
        z: c[2],
    };
    Ok(())
}

fn coord2(x: &mut dyn Xfer, v: &mut [f32; 2]) -> io::Result<()> {
    let mut c = Coord2D { x: v[0], y: v[1] };
    x.xfer_coord2d(&mut c)?;
    *v = [c.x, c.y];
    Ok(())
}

fn cell(x: &mut dyn Xfer, v: &mut [i32; 2]) -> io::Result<()> {
    let mut c = ICoord2D { x: v[0], y: v[1] };
    x.xfer_icoord2d(&mut c)?;
    *v = [c.x, c.y];
    Ok(())
}

/// An `xferUser` of a four-byte enum written from `value`, read and
/// returned.
fn user(x: &mut dyn Xfer, value: i32) -> io::Result<i32> {
    let mut v = value;
    x.xfer_int(&mut v)?;
    Ok(v)
}

fn ascii(x: &mut dyn Xfer, value: Vec<u8>) -> io::Result<Vec<u8>> {
    let mut v = value;
    x.xfer_ascii_string(&mut v)?;
    Ok(v)
}

fn flag(x: &mut dyn Xfer, value: bool) -> io::Result<bool> {
    let mut v = value;
    x.xfer_bool(&mut v)?;
    Ok(v)
}

fn uint(x: &mut dyn Xfer, value: u32) -> io::Result<u32> {
    let mut v = value;
    x.xfer_unsigned_int(&mut v)?;
    Ok(v)
}

fn real(x: &mut dyn Xfer, value: f32) -> io::Result<f32> {
    let mut v = value;
    x.xfer_real(&mut v)?;
    Ok(v)
}

fn source_value(source: CommandSource) -> i32 {
    match source {
        CommandSource::Player => 0,
        CommandSource::Script => 1,
        CommandSource::Ai => 2,
        CommandSource::Dozer => 3,
    }
}

fn source_of(value: i32) -> io::Result<CommandSource> {
    Ok(match value {
        0 => CommandSource::Player,
        1 => CommandSource::Script,
        2 => CommandSource::Ai,
        3 => CommandSource::Dozer,
        _ => return Err(invalid(format!("command source {value}"))),
    })
}

fn guard_mode_value(mode: GuardMode) -> i32 {
    match mode {
        GuardMode::Normal => 0,
        GuardMode::WithoutPursuit => 1,
        GuardMode::FlyingUnitsOnly => 2,
    }
}

/// Makes `$s` the variant `$p` (blank as `$blank`) unless it already is,
/// and gives back the pattern's binding. A save never changes it: the
/// state ID it writes comes from the variant.
macro_rules! want {
    ($s:ident, $p:pat => $v:expr, $blank:expr) => {{
        #[allow(unused_variables)]
        let is = matches!(&mut *$s, $p);
        if !is {
            *$s = $blank;
        }
        match &mut *$s {
            $p => $v,
            _ => unreachable!(),
        }
    }};
}

/// A state whose `xfer` is only its version (`StateMachine.h:412` and the
/// states that keep it).
fn plain_state(x: &mut dyn Xfer) -> io::Result<()> {
    version(x, 1).map(drop)
}

/// `StateMachine::xfer` version 1 up to the current state's snapshot:
/// `m_sleepTill`, `m_defaultStateID` and the current state's ID.
fn machine_head(
    x: &mut dyn Xfer,
    sleep_till: &mut u32,
    default: u32,
    id: &mut u32,
) -> io::Result<()> {
    version(x, 1)?;
    x.xfer_unsigned_int(sleep_till)?;
    uint(x, default)?;
    x.xfer_unsigned_int(id)?;
    // `snapshotAllStates`, false in a release build.
    if flag(x, false)? {
        return Err(invalid("a state machine with every state saved"));
    }
    Ok(())
}

/// The rest of `StateMachine::xfer`: `m_goalObjectID`, `m_goalPosition`,
/// `m_locked` and `m_defaultStateInited` (every machine the port keeps has
/// entered its default state).
fn machine_tail(
    x: &mut dyn Xfer,
    goal: &mut ObjectId,
    goal_position: &mut [f32; 3],
    locked: bool,
) -> io::Result<()> {
    x.xfer_object_id(goal)?;
    coord(x, goal_position)?;
    flag(x, locked)?;
    flag(x, true)?;
    Ok(())
}

/// `AIInternalMoveToState::xfer` version 1 (`AIStates.cpp:1559`).
/// `m_goalLayer` is written as the AI's destination layer.
fn internal_move(x: &mut dyn Xfer, cx: &Cx<'_>, m: &mut MoveToState) -> io::Result<()> {
    version(x, 1)?;
    coord(x, &mut m.goal_position)?;
    user(x, cx.layer as i32)?;
    x.xfer_bool(&mut m.waiting_for_path)?;
    coord(x, &mut m.path_goal_position)?;
    x.xfer_unsigned_int(&mut m.path_timestamp)?;
    x.xfer_unsigned_int(&mut m.blocked_repath_timestamp)?;
    x.xfer_bool(&mut m.adjusts_destination)
}

/// `AIIdleState::xfer` version 1 (`AIStates.cpp:1291`).
fn idle_state(
    x: &mut dyn Xfer,
    sleep_offset: &mut u16,
    look_for_targets: bool,
    inited: &mut bool,
) -> io::Result<()> {
    version(x, 1)?;
    x.xfer_unsigned_short(sleep_offset)?;
    flag(x, look_for_targets)?;
    x.xfer_bool(inited)
}

/// `AIFollowPathState::xfer` version 1 (`AIStates.cpp:3230`);
/// `m_adjustFinalOverride` is not kept and is the constructor's false.
fn follow_path_state(x: &mut dyn Xfer, cx: &Cx<'_>, f: &mut FollowPathState) -> io::Result<()> {
    version(x, 1)?;
    internal_move(x, cx, &mut f.move_to)?;
    x.xfer_int(&mut f.index)?;
    x.xfer_bool(&mut f.adjust_final)?;
    flag(x, false)?;
    Ok(())
}

/// `AIFollowWaypointPathState::xfer` version 1 (`AIStates.cpp:3970`):
/// `m_angle` is not kept (written 0).
#[allow(clippy::too_many_arguments)]
fn follow_waypoint_state(
    x: &mut dyn Xfer,
    cx: &Cx<'_>,
    move_to: &mut MoveToState,
    group_offset: &mut [f32; 2],
    frames_sleeping: &mut i32,
    current: &mut Option<usize>,
    prior: &mut Option<usize>,
    append_goal_position: &mut bool,
) -> io::Result<()> {
    version(x, 1)?;
    internal_move(x, cx, move_to)?;
    coord2(x, group_offset)?;
    real(x, 0.0)?;
    x.xfer_int(frames_sleeping)?;
    let id = uint(x, cx.waypoint_id(*current))?;
    *current = cx.waypoint_index(id);
    let id = uint(x, cx.waypoint_id(*prior))?;
    *prior = cx.waypoint_index(id);
    x.xfer_bool(append_goal_position)
}

/// `AIPickUpCrateState::xfer` version 1 (`AIStates.cpp:3152`), which the
/// port does not run: a load reads it into a scratch move.
fn pick_up_crate_state(x: &mut dyn Xfer, cx: &Cx<'_>, m: &mut MoveToState) -> io::Result<()> {
    version(x, 1)?;
    internal_move(x, cx, m)?;
    let mut delay_counter = 0;
    x.xfer_int(&mut delay_counter)?;
    let mut goal = m.goal_position;
    coord(x, &mut goal)
}

// ---------------------------------------------------------------------------
// Attack machines.

/// `AIAttackState::xfer` version 1 (`AIStates.cpp:5402`) with its
/// `AttackStateMachine` (`AIStates.cpp:245`): the machine's goal position
/// is the victim position the attack started with.
fn attack_state(x: &mut dyn Xfer, cx: &Cx<'_>, a: &mut AttackState) -> io::Result<()> {
    version(x, 1)?;
    let has_machine = flag(x, true)?;
    coord(x, &mut a.original_victim_pos)?;
    if !has_machine {
        return Ok(());
    }
    version(x, 1)?;
    let mut id = match a.stage {
        AttackStage::Pursue => CHASE_TARGET,
        AttackStage::Approach => APPROACH_TARGET,
        AttackStage::Aim => AIM_AT_TARGET,
        AttackStage::Fire => FIRE_WEAPON,
    };
    machine_head(x, &mut 0, AIM_AT_TARGET, &mut id)?;
    match id {
        CHASE_TARGET | APPROACH_TARGET => {
            let approach = id == APPROACH_TARGET;
            a.stage = if approach {
                AttackStage::Approach
            } else {
                AttackStage::Pursue
            };
            // AIAttackPursueTargetState::xfer and
            // AIAttackApproachTargetState::xfer, version 1.
            version(x, 1)?;
            let (m, initial) = if approach {
                (&mut a.approach_move, &mut a.initial_approach)
            } else {
                (&mut a.pursue_move, &mut a.initial_pursue)
            };
            internal_move(x, cx, m)?;
            coord(x, &mut a.prev_victim_pos)?;
            x.xfer_unsigned_int(&mut a.approach_timestamp)?;
            x.xfer_bool(&mut a.follow)?;
            flag(x, a.goal != INVALID_ID)?;
            x.xfer_bool(&mut a.stop_if_in_range)?;
            x.xfer_bool(initial)?;
        }
        AIM_AT_TARGET => {
            a.stage = AttackStage::Aim;
            version(x, 1)?;
            x.xfer_bool(&mut a.can_turn_in_place)?;
            x.xfer_bool(&mut a.set_locomotor)?;
        }
        FIRE_WEAPON => {
            a.stage = AttackStage::Fire;
            plain_state(x)?;
        }
        _ => return Err(invalid(format!("attack state {id}"))),
    }
    let mut pos = a.original_victim_pos;
    machine_tail(x, &mut a.goal, &mut pos, false)
}

/// The states of an `AIAttackMoveStateMachine` (`AIStates.cpp:1998`) or an
/// `AIAttackThenIdleStateMachine` (`AIStates.cpp:5778`): idle, or the
/// attack the port keeps, or picking up a crate, which the port does not
/// do.
fn attack_sub_machine(
    x: &mut dyn Xfer,
    cx: &Cx<'_>,
    attack: &mut Option<Box<AttackState>>,
    default: u32,
    idle_sleep_offset: &mut u16,
    idle_inited: &mut bool,
    goal: ObjectId,
) -> io::Result<()> {
    version(x, 1)?;
    let mut id = if attack.is_some() {
        AI_ATTACK_OBJECT
    } else {
        AI_IDLE
    };
    machine_head(x, &mut 0, default, &mut id)?;
    let mut goal = attack
        .as_ref()
        .map_or(goal, |a| a.owner_goal.unwrap_or(a.goal));
    match id {
        AI_IDLE => {
            *attack = None;
            idle_state(x, idle_sleep_offset, false, idle_inited)?;
        }
        AI_ATTACK_OBJECT => {
            let a = attack.get_or_insert_with(Blank::blank);
            attack_state(x, cx, a)?;
        }
        AI_PICK_UP_CRATE => pick_up_crate_state(x, cx, &mut MoveToState::blank())?,
        _ => return Err(invalid(format!("attack sub-machine state {id}"))),
    }
    machine_tail(x, &mut goal, &mut [0.0; 3], false)
}

// ---------------------------------------------------------------------------
// Guard and dock machines.

/// `AIGuardState`, `AITunnelNetworkGuardState` or `AIGuardRetaliateState`
/// (`AIStates.cpp:6640`, `6936`, `6797`) and its machine (`AIGuard.cpp:323`,
/// `AITNGuard.cpp:276`, `AIGuardRetaliate.cpp:316`), version 2.
fn guard_state(x: &mut dyn Xfer, cx: &Cx<'_>, g: &mut GuardState) -> io::Result<()> {
    version(x, 1)?;
    if !flag(x, true)? {
        return Ok(());
    }
    version(x, 2)?;
    let default = if g.retaliate {
        GUARD_ATTACK_AGGRESSOR
    } else if g.tunnel_network {
        GUARD_RETURN
    } else {
        GUARD_INNER
    };
    let mut id = match g.stage {
        GuardStage::Inner => GUARD_INNER,
        GuardStage::Idle => GUARD_IDLE,
        GuardStage::Outer => GUARD_OUTER,
        GuardStage::Return => GUARD_RETURN,
        GuardStage::GetCrate => GUARD_GET_CRATE,
        GuardStage::AttackAggressor => GUARD_ATTACK_AGGRESSOR,
    };
    machine_head(x, &mut 0, default, &mut id)?;
    match id {
        GUARD_INNER | GUARD_OUTER | GUARD_ATTACK_AGGRESSOR => plain_state(x)?,
        GUARD_IDLE => {
            version(x, 1)?;
            x.xfer_unsigned_int(&mut g.next_scan_time)?;
        }
        GUARD_RETURN => {
            version(x, 1)?;
            if g.tunnel_network {
                // AITNGuardReturnState extends AIEnterState.
                version(x, 1)?;
                internal_move(x, cx, &mut g.move_to)?;
                let mut entry_to_clear = INVALID_ID;
                x.xfer_object_id(&mut entry_to_clear)?;
            }
            x.xfer_unsigned_int(&mut g.next_scan_time)?;
        }
        GUARD_GET_CRATE => pick_up_crate_state(x, cx, &mut g.move_to)?,
        _ => return Err(invalid(format!("guard state {id}"))),
    }
    g.stage = match id {
        GUARD_INNER => GuardStage::Inner,
        GUARD_IDLE => GuardStage::Idle,
        GUARD_OUTER => GuardStage::Outer,
        GUARD_RETURN => GuardStage::Return,
        GUARD_GET_CRATE => GuardStage::GetCrate,
        _ => GuardStage::AttackAggressor,
    };
    // The guard machine's own goal is never set.
    machine_tail(x, &mut INVALID_ID.clone(), &mut [0.0; 3], false)?;
    if !g.retaliate && !g.tunnel_network {
        x.xfer_object_id(&mut g.target_to_guard)?;
    }
    x.xfer_object_id(&mut g.nemesis)?;
    coord(x, &mut g.position)?;
    if !g.retaliate && !g.tunnel_network {
        let name = ascii(x, cx.trigger_name(g.area))?;
        g.area = cx.trigger_index(&name);
    }
    Ok(())
}

/// `AIDockState::xfer` version 1 (`AIStates.cpp:6048`) with its
/// `AIDockMachine` (`AIDock.cpp:100`); `m_usingPrecisionMovement` is not
/// kept (false).
fn dock_state(x: &mut dyn Xfer, cx: &Cx<'_>, d: &mut DockState) -> io::Result<()> {
    version(x, 1)?;
    if flag(x, true)? {
        version(x, 1)?;
        let mut id = match d.stage {
            DockStage::Approach => 0,
            DockStage::WaitForClearance => 1,
            DockStage::AdvancePosition => 2,
            DockStage::MoveToEntry => 3,
            DockStage::MoveToDock => 4,
            DockStage::ProcessDock => 5,
            DockStage::MoveToExit => 6,
            DockStage::MoveToRally => 7,
        };
        machine_head(x, &mut 0, 0, &mut id)?;
        d.stage = match id {
            0 => DockStage::Approach,
            1 => DockStage::WaitForClearance,
            2 => DockStage::AdvancePosition,
            3 => DockStage::MoveToEntry,
            4 => DockStage::MoveToDock,
            5 => DockStage::ProcessDock,
            6 => DockStage::MoveToExit,
            7 => DockStage::MoveToRally,
            _ => return Err(invalid(format!("dock state {id}"))),
        };
        match d.stage {
            DockStage::Approach => {
                if version(x, 2)? >= 2 {
                    internal_move(x, cx, &mut d.move_to)?;
                }
            }
            DockStage::WaitForClearance => {
                version(x, 2)?;
                x.xfer_unsigned_int(&mut d.enter_frame)?;
            }
            DockStage::ProcessDock => plain_state(x)?,
            _ => internal_move(x, cx, &mut d.move_to)?,
        }
        // AIDockMoveToDockState::onEnter locks the machine until its exit.
        let locked = d.stage == DockStage::MoveToDock;
        machine_tail(x, &mut d.goal, &mut [0.0; 3], locked)?;
        x.xfer_int(&mut d.approach_position)?;
    }
    flag(x, false)?;
    Ok(())
}

/// `AIHuntState`, `AIAttackAreaState` or `AIAttackSquadState`
/// (`AIStates.cpp:7062`, `7269`, `5811`).
fn hunt_state(x: &mut dyn Xfer, cx: &Cx<'_>, h: &mut HuntState, squad: bool) -> io::Result<()> {
    version(x, 1)?;
    if flag(x, true)? {
        let mut offset = 0;
        attack_sub_machine(
            x,
            cx,
            &mut h.attack,
            AI_ATTACK_OBJECT,
            &mut offset,
            &mut h.idle_inited,
            h.goal,
        )?;
    }
    if !squad {
        x.xfer_unsigned_int(&mut h.next_enemy_scan_time)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The AI state machine.

/// The retail state ID the port's current state stands for.
fn main_state_id(s: &AiStateId, kind: Kind, chinook_to_land: bool) -> u32 {
    match s {
        AiStateId::Idle => AI_IDLE,
        AiStateId::Stateless => INVALID_STATE_ID,
        AiStateId::Busy => AI_BUSY,
        AiStateId::HackInternetUnpacking { .. } => UNPACKING,
        AiStateId::HackInternet { .. } => HACK_INTERNET,
        AiStateId::HackInternetPacking { .. } => PACKING,
        AiStateId::ChinookMoveToBuilding(_) => MOVE_TO_COMBAT_DROP,
        AiStateId::ChinookCombatDrop(_) => DO_COMBAT_DROP,
        AiStateId::Rappel(_) => AI_RAPPEL_INTO,
        AiStateId::Face { object: true, .. } => AI_FACE_OBJECT,
        AiStateId::Face { .. } => AI_FACE_POSITION,
        AiStateId::ChinookFlight { landing: true, .. } => CHINOOK_LANDING,
        AiStateId::ChinookFlight { .. } => CHINOOK_TAKING_OFF,
        AiStateId::Exit { .. } => AI_EXIT,
        AiStateId::MoveTo(_) if kind == Kind::Chinook && chinook_to_land => MOVE_TO_AND_LAND,
        AiStateId::MoveTo(_) => AI_MOVE_TO,
        AiStateId::ReturningForLanding(_) => RETURNING_FOR_LANDING,
        AiStateId::ReturnToDeadAirfield(_) => RETURN_TO_DEAD_AIRFIELD,
        AiStateId::CirclingDeadAirfield { .. } => CIRCLING_DEAD_AIRFIELD,
        AiStateId::AwaitingRunway { landing: true } => LANDING_AWAIT_CLEARANCE,
        AiStateId::AwaitingRunway { .. } => TAKING_OFF_AWAIT_CLEARANCE,
        AiStateId::JetFlight(f) if f.landing => JET_LANDING,
        AiStateId::HeliFlight(f) if f.landing => JET_LANDING,
        AiStateId::JetFlight(_) | AiStateId::HeliFlight(_) => JET_TAKING_OFF,
        AiStateId::Taxi(t) => match t.mode {
            TaxiMode::FromHangar => TAXI_FROM_HANGAR,
            TaxiMode::FromParking => TAXI_TO_TAKEOFF,
            TaxiMode::ToParking => TAXI_FROM_LANDING,
        },
        AiStateId::PauseBeforeTakeoff(_) => PAUSE_BEFORE_TAKEOFF,
        AiStateId::ParkOrient => ORIENT_FOR_PARKING_PLACE,
        AiStateId::ReloadAmmo { .. } => RELOAD_AMMO,
        AiStateId::FollowPath(f) if f.exit_production => AI_FOLLOW_EXITPRODUCTION_PATH,
        AiStateId::FollowPath(_) => AI_FOLLOW_PATH,
        AiStateId::FollowWaypointPath(f) => match (f.attack_follow, f.as_group) {
            (true, true) => AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM,
            (true, false) => AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS,
            (false, true) => AI_FOLLOW_WAYPOINT_PATH_AS_TEAM,
            (false, false) => AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS,
        },
        AiStateId::AttackMoveTo(_) => AI_ATTACK_MOVE_TO,
        AiStateId::Attack(a) if a.goal == INVALID_ID => AI_ATTACK_POSITION,
        AiStateId::Attack(a) if a.follow => AI_ATTACK_AND_FOLLOW_OBJECT,
        AiStateId::Attack(_) => AI_ATTACK_OBJECT,
        AiStateId::Hunt(h) if h.is_area => AI_ATTACK_AREA,
        AiStateId::Hunt(h) if h.squad.is_some() => AI_ATTACK_SQUAD,
        AiStateId::Hunt(_) => AI_HUNT,
        AiStateId::Guard(g) if g.retaliate => AI_GUARD_RETALIATE,
        AiStateId::Guard(g) if g.tunnel_network => AI_GUARD_TUNNEL_NETWORK,
        AiStateId::Guard(_) => AI_GUARD,
        AiStateId::MoveAndEvacuate(m) if m.and_exit => AI_MOVE_AND_EVACUATE_AND_EXIT,
        AiStateId::MoveAndEvacuate(_) => AI_MOVE_AND_EVACUATE,
        AiStateId::MoveAndDelete(_) => AI_MOVE_AND_DELETE,
        AiStateId::Wander(w) if w.panic => AI_PANIC,
        AiStateId::Wander(_) => AI_WANDER,
        AiStateId::WanderInPlace(_) => AI_WANDER_IN_PLACE,
        AiStateId::MoveAwayFromRepulsors(_) => AI_MOVE_AWAY_FROM_REPULSORS,
        AiStateId::MoveAndTighten(_) => AI_MOVE_AND_TIGHTEN,
        // The port does not keep whether an exact follow is a team's.
        AiStateId::FollowWaypointExact(_) => AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS_EXACT,
        AiStateId::Enter(_) => AI_ENTER,
        AiStateId::Dock(_) => AI_DOCK,
        AiStateId::Dead => AI_DEAD,
    }
}

/// The current state's snapshot, by its retail ID. A load makes the port's
/// state the variant the ID stands for; the states the port does not make
/// are read into scratch values.
fn main_state(x: &mut dyn Xfer, cx: &Cx<'_>, id: u32, m: &mut AiMachine) -> io::Result<()> {
    let s = &mut m.state;
    let kind = cx.kind;
    let hi = id >= 1000;
    match id {
        AI_IDLE | INVALID_STATE_ID => {
            if id == AI_IDLE && !matches!(s, AiStateId::Idle) {
                *s = AiStateId::Idle;
            }
            idle_state(
                x,
                &mut m.idle_initial_sleep_offset,
                true,
                &mut m.idle_inited,
            )
        }
        AI_BUSY => {
            *s = AiStateId::Busy;
            plain_state(x)
        }
        AI_DEAD => {
            *s = AiStateId::Dead;
            plain_state(x)
        }
        AI_WAIT => plain_state(x),
        UNPACKING | HACK_INTERNET | PACKING if kind == Kind::Hacker => {
            let mut frames = match s {
                AiStateId::HackInternetUnpacking { frames_remaining }
                | AiStateId::HackInternet { frames_remaining }
                | AiStateId::HackInternetPacking { frames_remaining } => *frames_remaining,
                _ => 0,
            };
            version(x, 1)?;
            x.xfer_unsigned_int(&mut frames)?;
            let frames_remaining = frames;
            *s = match id {
                UNPACKING => AiStateId::HackInternetUnpacking { frames_remaining },
                HACK_INTERNET => AiStateId::HackInternet { frames_remaining },
                _ => AiStateId::HackInternetPacking { frames_remaining },
            };
            Ok(())
        }
        MOVE_TO_COMBAT_DROP if kind == Kind::Chinook => {
            let b = want!(s, AiStateId::ChinookMoveToBuilding(b) => b, AiStateId::ChinookMoveToBuilding(Blank::blank()));
            // ChinookMoveToBldgState::xfer (`ChinookAIUpdate.cpp:696`),
            // which leaves out its AIMoveToState.
            version(x, 1)?;
            x.xfer_real(&mut b.old_preferred_height)?;
            x.xfer_real(&mut b.new_preferred_height)?;
            x.xfer_real(&mut b.dest_z)
        }
        DO_COMBAT_DROP if kind == Kind::Chinook => {
            let ropes = want!(s, AiStateId::ChinookCombatDrop(r) => r, AiStateId::ChinookCombatDrop(Vec::new()));
            // ChinookCombatDropState::xfer version 2 (`ChinookAIUpdate.cpp:424`):
            // the rope drawables are the client's.
            let v = version(x, 2)?;
            let mut count = ropes.len() as i32;
            x.xfer_int(&mut count)?;
            if v >= 2 {
                if x.mode() == XferMode::Load {
                    ropes.clear();
                    ropes.resize_with(count.max(0) as usize, Blank::blank);
                }
                for rope in ropes.iter_mut() {
                    let mut drawable = 0;
                    x.xfer_drawable_id(&mut drawable)?;
                    let mut m = Matrix3D(rope.drop_start.0);
                    x.xfer_matrix3d(&mut m)?;
                    rope.drop_start = crate::art::Matrix3D(m.0);
                    x.xfer_real(&mut rope.rope_speed)?;
                    x.xfer_real(&mut rope.rope_len)?;
                    x.xfer_real(&mut rope.rope_len_max)?;
                    x.xfer_unsigned_int(&mut rope.next_drop_time)?;
                    x.xfer_stl_object_id_list(&mut rope.rappellers)?;
                }
            }
            Ok(())
        }
        CHINOOK_TAKING_OFF
        | CHINOOK_LANDING
        | LAND_AND_EVAC
        | LAND_AND_EVAC_AND_EXIT
        | TAKEOFF_AND_EXIT
            if kind == Kind::Chinook =>
        {
            let landing_id = matches!(id, CHINOOK_LANDING | LAND_AND_EVAC | LAND_AND_EVAC_AND_EXIT);
            let (dest, landing) = want!(s, AiStateId::ChinookFlight { dest, landing } => (dest, landing),
                AiStateId::ChinookFlight { dest: [0.0; 3], landing: landing_id });
            // ChinookTakeoffOrLandingState::xfer (`ChinookAIUpdate.cpp:208`).
            version(x, 1)?;
            coord(x, dest)?;
            x.xfer_bool(landing)
        }
        MOVE_TO_AND_LAND | MOVE_TO_AND_EVAC | MOVE_TO_AND_EVAC_AND_EXIT
            if kind == Kind::Chinook =>
        {
            let mt = want!(s, AiStateId::MoveTo(mt) => mt, AiStateId::MoveTo(Blank::blank()));
            internal_move(x, cx, mt)
        }
        // ChinookEvacuateState and ChinookHeadOffMapState write nothing.
        EVAC_AND_TAKEOFF | EVAC_AND_EXIT | HEAD_OFF_MAP if kind == Kind::Chinook => Ok(()),
        MOVE_TO_AND_EVAC_AND_EXIT_INIT if kind == Kind::Chinook => plain_state(x),
        RETURNING_FOR_LANDING | RETURN_TO_DEAD_AIRFIELD if hi => {
            let mt = if id == RETURNING_FOR_LANDING {
                want!(s, AiStateId::ReturningForLanding(mt) => mt, AiStateId::ReturningForLanding(Blank::blank()))
            } else {
                want!(s, AiStateId::ReturnToDeadAirfield(mt) => mt, AiStateId::ReturnToDeadAirfield(Blank::blank()))
            };
            internal_move(x, cx, mt)
        }
        CIRCLING_DEAD_AIRFIELD => {
            want!(s, AiStateId::CirclingDeadAirfield { .. } => (), AiStateId::CirclingDeadAirfield { check_airfield: 0 });
            plain_state(x)
        }
        // JetAwaitingRunwayState, or the helicopter's SuccessState.
        TAKING_OFF_AWAIT_CLEARANCE | LANDING_AWAIT_CLEARANCE => {
            let landing = id == LANDING_AWAIT_CLEARANCE;
            *s = AiStateId::AwaitingRunway { landing };
            plain_state(x)
        }
        JET_TAKING_OFF | JET_LANDING if kind == Kind::Heli => {
            let landing = id == JET_LANDING;
            let h = want!(s, AiStateId::HeliFlight(h) => h, AiStateId::HeliFlight(Box::new(crate::module::HeliFlightState { path: [[0.0; 3]; 2], index: 0, landing })));
            // HeliTakeoffOrLandingState::xfer (`JetAIUpdate.cpp:953`): the
            // parking place's location and orientation are not kept.
            version(x, 1)?;
            coord(x, &mut h.path[0])?;
            coord(x, &mut h.path[1])?;
            let mut index = h.index as i32;
            x.xfer_int(&mut index)?;
            h.index = usize::try_from(index).map_err(|_| invalid("a negative path index"))?;
            coord(x, &mut [0.0; 3])?;
            real(x, 0.0)?;
            Ok(())
        }
        JET_TAKING_OFF | JET_LANDING => {
            let landing = id == JET_LANDING;
            let f = want!(s, AiStateId::JetFlight(f) => f, AiStateId::JetFlight(Box::new(crate::module::JetFlightState { follow: Blank::blank(), landing, max_lift: 0.0 })));
            // JetTakeoffOrLandingState keeps AIFollowPathState::xfer.
            follow_path_state(x, cx, &mut f.follow)
        }
        TAXI_FROM_HANGAR | TAXI_TO_TAKEOFF | TAXI_FROM_LANDING => {
            let mode = match id {
                TAXI_FROM_HANGAR => TaxiMode::FromHangar,
                TAXI_TO_TAKEOFF => TaxiMode::FromParking,
                _ => TaxiMode::ToParking,
            };
            let t = want!(s, AiStateId::Taxi(t) => t, AiStateId::Taxi(crate::module::TaxiState { move_to: Blank::blank(), mode }));
            internal_move(x, cx, &mut t.move_to)
        }
        PAUSE_BEFORE_TAKEOFF => {
            let p = want!(s, AiStateId::PauseBeforeTakeoff(p) => p, AiStateId::PauseBeforeTakeoff(Default::default()));
            // JetPauseBeforeTakeoffState::xfer (`JetAIUpdate.cpp:1251`);
            // its afterburners are the client's.
            version(x, 1)?;
            x.xfer_unsigned_int(&mut p.when_takeoff)?;
            x.xfer_unsigned_int(&mut p.when_transfer)?;
            flag(x, false)?;
            x.xfer_bool(&mut p.reset_timer)?;
            x.xfer_object_id(&mut p.waited_for_taxi)
        }
        ORIENT_FOR_PARKING_PLACE => {
            *s = AiStateId::ParkOrient;
            plain_state(x)
        }
        RELOAD_AMMO => {
            let (t, d) = want!(s, AiStateId::ReloadAmmo { reload_time, reload_done_frame } => (reload_time, reload_done_frame),
                AiStateId::ReloadAmmo { reload_time: 0, reload_done_frame: 0 });
            version(x, 1)?;
            x.xfer_unsigned_int(t)?;
            x.xfer_unsigned_int(d)
        }
        AI_RAPPEL_INTO => {
            let r = want!(s, AiStateId::Rappel(r) => r, AiStateId::Rappel(Blank::blank()));
            version(x, 1)?;
            x.xfer_real(&mut r.rappel_rate)?;
            x.xfer_real(&mut r.dest_z)?;
            x.xfer_bool(&mut r.target_is_bldg)
        }
        AI_FACE_OBJECT | AI_FACE_POSITION => {
            let object = id == AI_FACE_OBJECT;
            let c = want!(s, AiStateId::Face { can_turn_in_place, .. } => can_turn_in_place,
                AiStateId::Face { object, can_turn_in_place: false });
            version(x, 1)?;
            x.xfer_bool(c)
        }
        AI_EXIT | AI_EXIT_INSTANTLY => {
            let goal =
                want!(s, AiStateId::Exit { goal } => goal, AiStateId::Exit { goal: INVALID_ID });
            version(x, 1)?;
            x.xfer_object_id(goal)
        }
        AI_MOVE_TO | AI_MOVE_OUT_OF_THE_WAY | AI_GET_REPAIRED => {
            let mt = want!(s, AiStateId::MoveTo(mt) => mt, AiStateId::MoveTo(Blank::blank()));
            internal_move(x, cx, mt)
        }
        AI_FOLLOW_PATH | AI_FOLLOW_EXITPRODUCTION_PATH => {
            let exit_production = id == AI_FOLLOW_EXITPRODUCTION_PATH;
            let f = want!(s, AiStateId::FollowPath(f) => f,
                AiStateId::FollowPath(FollowPathState { exit_production, ..Blank::blank() }));
            follow_path_state(x, cx, f)
        }
        AI_FOLLOW_WAYPOINT_PATH_AS_TEAM
        | AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS
        | AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS
        | AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM => {
            let attack_follow = matches!(
                id,
                AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS
                    | AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM
            );
            let as_group = matches!(
                id,
                AI_FOLLOW_WAYPOINT_PATH_AS_TEAM | AI_ATTACKFOLLOW_WAYPOINT_PATH_AS_TEAM
            );
            let f = want!(s, AiStateId::FollowWaypointPath(f) => f,
                AiStateId::FollowWaypointPath(crate::module::FollowWaypointPathState { attack_follow, as_group, ..Blank::blank() }));
            if attack_follow {
                // AIAttackFollowWaypointPathState::xfer version 1.
                version(x, 1)?;
            }
            follow_waypoint_state(
                x,
                cx,
                &mut f.move_to,
                &mut f.group_offset,
                &mut f.frames_sleeping,
                &mut f.current_waypoint,
                &mut f.prior_waypoint,
                &mut f.append_goal_position,
            )?;
            if attack_follow {
                let (offset, mut inited) = if as_group {
                    (&mut m.attack_follow_team_idle_sleep_offset, false)
                } else {
                    (&mut m.attack_follow_individuals_idle_sleep_offset, false)
                };
                attack_sub_machine(
                    x,
                    cx,
                    &mut f.attack,
                    AI_IDLE,
                    offset,
                    &mut inited,
                    INVALID_ID,
                )?;
            }
            Ok(())
        }
        AI_ATTACK_MOVE_TO => {
            let a = want!(s, AiStateId::AttackMoveTo(a) => a,
                AiStateId::AttackMoveTo(crate::module::AttackMoveToState { move_to: Blank::blank(), command_source: CommandSource::Ai, retry_count: 0, frame_to_sleep_until: 0, attack: None }));
            // AIAttackMoveToState::xfer version 2 (`AIStates.cpp:3538`).
            let v = version(x, 2)?;
            internal_move(x, cx, &mut a.move_to)?;
            if v >= 2 {
                x.xfer_unsigned_int(&mut a.frame_to_sleep_until)?;
                x.xfer_int(&mut a.retry_count)?;
            }
            let mut inited = false;
            attack_sub_machine(
                x,
                cx,
                &mut a.attack,
                AI_IDLE,
                &mut m.attack_move_idle_sleep_offset,
                &mut inited,
                INVALID_ID,
            )
        }
        AI_ATTACK_POSITION
        | AI_ATTACK_OBJECT
        | AI_FORCE_ATTACK_OBJECT
        | AI_ATTACK_AND_FOLLOW_OBJECT => {
            let a = want!(s, AiStateId::Attack(a) => a, AiStateId::Attack(Blank::blank()));
            attack_state(x, cx, a)
        }
        AI_HUNT | AI_ATTACK_AREA | AI_ATTACK_SQUAD => {
            let squad = id == AI_ATTACK_SQUAD;
            let h = want!(s, AiStateId::Hunt(h) => h,
                AiStateId::Hunt(Box::new(HuntState { is_area: id == AI_ATTACK_AREA, squad: squad.then(Vec::new), ..Blank::blank() })));
            hunt_state(x, cx, h, squad)
        }
        AI_GUARD | AI_GUARD_TUNNEL_NETWORK | AI_GUARD_RETALIATE => {
            let g = want!(s, AiStateId::Guard(g) => g,
                AiStateId::Guard(Box::new(GuardState { tunnel_network: id == AI_GUARD_TUNNEL_NETWORK, retaliate: id == AI_GUARD_RETALIATE, ..Blank::blank() })));
            guard_state(x, cx, g)
        }
        AI_MOVE_AND_EVACUATE | AI_MOVE_AND_EVACUATE_AND_EXIT => {
            let e = want!(s, AiStateId::MoveAndEvacuate(e) => e,
                AiStateId::MoveAndEvacuate(Box::new(crate::module::MoveAndEvacuateState { and_exit: id == AI_MOVE_AND_EVACUATE_AND_EXIT, ..Blank::blank() })));
            version(x, 1)?;
            internal_move(x, cx, &mut e.move_to)?;
            coord(x, &mut e.origin)
        }
        AI_MOVE_AND_DELETE => {
            let d = want!(s, AiStateId::MoveAndDelete(d) => d, AiStateId::MoveAndDelete(Blank::blank()));
            version(x, 1)?;
            internal_move(x, cx, &mut d.move_to)?;
            x.xfer_bool(&mut d.append_goal_position)
        }
        AI_WANDER | AI_PANIC => {
            let panic = id == AI_PANIC;
            let w = want!(s, AiStateId::Wander(w) => w,
                AiStateId::Wander(Box::new(crate::module::WanderState { panic, ..Blank::blank() })));
            // AIWanderState::xfer and AIPanicState::xfer, version 1: an
            // AIFollowWaypointPathState that neither sleeps nor appends.
            version(x, 1)?;
            let mut current = Some(w.current_waypoint);
            follow_waypoint_state(
                x,
                cx,
                &mut w.move_to,
                &mut w.group_offset,
                &mut 0,
                &mut current,
                &mut w.prior_waypoint,
                &mut false,
            )?;
            w.current_waypoint = current.unwrap_or(w.current_waypoint);
            x.xfer_int(&mut w.wait_frames)?;
            x.xfer_int(&mut w.timer)
        }
        AI_WANDER_IN_PLACE => {
            let w = want!(s, AiStateId::WanderInPlace(w) => w, AiStateId::WanderInPlace(Blank::blank()));
            version(x, 1)?;
            internal_move(x, cx, &mut w.move_to)?;
            coord(x, &mut w.origin)?;
            x.xfer_int(&mut w.wait_frames)?;
            x.xfer_int(&mut w.timer)
        }
        AI_MOVE_AWAY_FROM_REPULSORS => {
            let r = want!(s, AiStateId::MoveAwayFromRepulsors(r) => r, AiStateId::MoveAwayFromRepulsors(Blank::blank()));
            // AIMoveAndTightenState::xfer (`AIStates.cpp:2213`).
            version(x, 1)?;
            internal_move(x, cx, &mut r.move_to)?;
            x.xfer_int(&mut r.ok_to_repath_times)?;
            x.xfer_bool(&mut r.check_for_path)
        }
        AI_MOVE_AND_TIGHTEN => {
            let r = want!(s, AiStateId::MoveAndTighten(r) => r, AiStateId::MoveAndTighten(Blank::blank()));
            version(x, 1)?;
            internal_move(x, cx, &mut r.move_to)?;
            x.xfer_int(&mut r.ok_to_repath_times)?;
            x.xfer_bool(&mut r.check_for_path)
        }
        AI_FOLLOW_WAYPOINT_PATH_AS_TEAM_EXACT | AI_FOLLOW_WAYPOINT_PATH_AS_INDIVIDUALS_EXACT => {
            let e = want!(s, AiStateId::FollowWaypointExact(e) => e, AiStateId::FollowWaypointExact(Blank::blank()));
            version(x, 1)?;
            internal_move(x, cx, &mut e.move_to)?;
            let id = uint(x, cx.waypoint_id(Some(e.last_waypoint)))?;
            e.last_waypoint = cx.waypoint_index(id).unwrap_or(e.last_waypoint);
            Ok(())
        }
        AI_ENTER => {
            let e = want!(s, AiStateId::Enter(e) => e, AiStateId::Enter(Blank::blank()));
            // AIEnterState::xfer: `m_entryToClear` is not kept.
            version(x, 1)?;
            internal_move(x, cx, &mut e.move_to)?;
            let mut entry_to_clear = INVALID_ID;
            x.xfer_object_id(&mut entry_to_clear)
        }
        AI_DOCK => {
            let d = want!(s, AiStateId::Dock(d) => d, AiStateId::Dock(Blank::blank()));
            dock_state(x, cx, d)
        }
        AI_PICK_UP_CRATE => pick_up_crate_state(x, cx, &mut MoveToState::blank()),
        AI_COMBATDROP => plain_state(x),
        _ => Err(invalid(format!("AI state {id}"))),
    }
}

/// `AIStateMachine::xfer` version 1 (`AIStates.cpp:757`): the state
/// machine, the goal path, the goal waypoint (not kept: written empty),
/// the goal squad of an `AI_ATTACK_SQUAD`, and the temporary state.
fn ai_machine(
    x: &mut dyn Xfer,
    cx: &Cx<'_>,
    m: &mut AiMachine,
    chinook_to_land: bool,
) -> io::Result<()> {
    version(x, 1)?;
    let mut id = main_state_id(&m.state, cx.kind, chinook_to_land);
    machine_head(x, &mut m.sleep_till, AI_IDLE, &mut id)?;
    main_state(x, cx, id, m)?;
    // AIMoveAndEvacuateState and AIMoveAndDeleteState lock the machine.
    let locked = matches!(
        m.state,
        AiStateId::MoveAndEvacuate(_) | AiStateId::MoveAndDelete(_)
    );
    machine_tail(x, &mut m.goal_object, &mut m.goal_position, locked)?;
    let mut count = m.goal_path.len() as i32;
    x.xfer_int(&mut count)?;
    if x.mode() == XferMode::Load {
        m.goal_path = vec![[0.0; 3]; count.max(0) as usize];
    }
    for p in &mut m.goal_path {
        coord(x, p)?;
    }
    ascii(x, Vec::new())?;
    let mut squad = match &m.state {
        AiStateId::Hunt(h) => h.squad.clone(),
        _ => None,
    };
    if flag(x, squad.is_some())? {
        let members = squad.get_or_insert_with(Vec::new);
        // Squad::xfer version 1.
        version(x, 1)?;
        let mut n = members.len() as u16;
        x.xfer_unsigned_short(&mut n)?;
        if x.mode() == XferMode::Load {
            *members = vec![INVALID_ID; usize::from(n)];
        }
        for id in members.iter_mut() {
            x.xfer_object_id(id)?;
        }
    }
    // The port keeps the goal squad in its AI_ATTACK_SQUAD state.
    if let (XferMode::Load, AiStateId::Hunt(h)) = (x.mode(), &mut m.state) {
        if h.squad.is_some() || squad.is_some() {
            h.squad = squad;
        }
    }
    let mut temp_id = match &m.temporary {
        None => INVALID_STATE_ID,
        Some(t) if t.busy => AI_BUSY,
        Some(t) if t.follow.is_some() => AI_FOLLOW_EXITPRODUCTION_PATH,
        Some(t) if t.is_move_to => AI_MOVE_TO,
        Some(_) => AI_MOVE_OUT_OF_THE_WAY,
    };
    x.xfer_unsigned_int(&mut temp_id)?;
    if temp_id != INVALID_STATE_ID {
        let t = m.temporary.get_or_insert_with(|| TemporaryState {
            busy: temp_id == AI_BUSY,
            is_move_to: temp_id == AI_MOVE_TO,
            ..Blank::blank()
        });
        match temp_id {
            AI_BUSY => plain_state(x)?,
            AI_FOLLOW_EXITPRODUCTION_PATH => {
                let f = t.follow.get_or_insert_with(Blank::blank);
                follow_path_state(x, cx, f)?;
            }
            _ => internal_move(x, cx, &mut t.move_to)?,
        }
    } else {
        m.temporary = None;
    }
    let mut frame_end = m.temporary.as_ref().map_or(0, |t| t.frame_end);
    x.xfer_unsigned_int(&mut frame_end)?;
    if let Some(t) = &mut m.temporary {
        t.frame_end = frame_end;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Path, locomotors and turrets.

/// `Path::xfer` version 1 (`AIPathfind.cpp:280`): the nodes from the tail
/// back, each numbered from its place in the list. The obsolete fields are
/// written 0. A load reads it into a scratch path.
fn path(x: &mut dyn Xfer, p: &mut Path) -> io::Result<()> {
    version(x, 1)?;
    let mut order = Vec::new();
    let mut node = p.head;
    while let Some(n) = node {
        order.push(n);
        node = p.nodes[n].next;
    }
    let mut count = order.len() as i32;
    x.xfer_int(&mut count)?;
    if x.mode() == XferMode::Save {
        let mut ids = vec![-1; p.nodes.len()];
        for (k, &n) in order.iter().enumerate() {
            ids[n] = k as i32 + 1;
        }
        for &n in order.iter().rev() {
            let node = &p.nodes[n];
            let mut id = ids[n];
            x.xfer_int(&mut id)?;
            coord(x, &mut node.position.clone())?;
            user(x, i32::from(node.layer))?;
            flag(x, node.can_optimize)?;
            let mut opt = node.next_optimized.map_or(-1, |o| ids[o]);
            x.xfer_int(&mut opt)?;
        }
    } else {
        *p = Path::default();
        let mut nodes = Vec::new();
        for _ in 0..count.max(0) {
            let mut id = 0;
            x.xfer_int(&mut id)?;
            let mut pos = [0.0; 3];
            coord(x, &mut pos)?;
            let layer = user(x, 0)?;
            flag(x, false)?;
            let mut opt = 0;
            x.xfer_int(&mut opt)?;
            nodes.push((pos, layer as u8));
        }
        for (pos, layer) in nodes {
            p.prepend_node(pos, layer);
        }
    }
    x.xfer_bool(&mut p.is_optimized)?;
    x.xfer_int(&mut 0)?;
    uint(x, 0)?;
    x.xfer_bool(&mut p.blocked_by_ally)
}

/// `LocomotorSet::xferSelfAndCurLocoPtr` (`Locomotor.cpp:2726`): the set
/// (`LocomotorSet::xfer` version 1) with each `Locomotor::xfer` version 2
/// behind its template's name, then the current locomotor's name. A load
/// reads into a scratch set.
fn locomotor_set(
    x: &mut dyn Xfer,
    cx: &Cx<'_>,
    set: &mut crate::locomotor::LocomotorSet,
    current: &mut Option<usize>,
) -> io::Result<()> {
    version(x, 1)?;
    let mut count = set.locomotors.len() as u16;
    x.xfer_unsigned_short(&mut count)?;
    if x.mode() == XferMode::Load {
        set.locomotors.clear();
        set.locomotors.resize_with(usize::from(count), Blank::blank);
    }
    for l in &mut set.locomotors {
        // The template's name; the scratch set keeps no template.
        ascii(x, cx.name(l.template))?;
        version(x, 2)?;
        x.xfer_unsigned_int(&mut l.donut_timer)?;
        coord(x, &mut l.maintain_pos)?;
        x.xfer_real(&mut l.braking_factor)?;
        x.xfer_real(&mut l.max_lift)?;
        x.xfer_real(&mut l.max_speed)?;
        x.xfer_real(&mut l.max_accel)?;
        x.xfer_real(&mut l.max_braking)?;
        x.xfer_real(&mut l.max_turn_rate)?;
        x.xfer_real(&mut l.close_enough_dist)?;
        x.xfer_unsigned_int(&mut l.flags)?;
        x.xfer_real(&mut l.preferred_height)?;
        x.xfer_real(&mut l.preferred_height_damping)?;
        x.xfer_real(&mut l.angle_offset)?;
        x.xfer_real(&mut l.offset_increment)?;
    }
    let mut surfaces = set.valid_surfaces as i32;
    x.xfer_int(&mut surfaces)?;
    set.valid_surfaces = surfaces as u32;
    x.xfer_bool(&mut set.downhill_only)?;
    let name = current
        .and_then(|i| set.locomotors.get(i))
        .map(|l| cx.name(l.template))
        .unwrap_or_default();
    ascii(x, name)?;
    Ok(())
}

/// `TurretAI::xfer` version 2 (`TurretAI.cpp:343`). Its machine's `xfer`
/// is only a version (`TurretAI.cpp:156`): the turret's state is not in
/// retail's layout. The continuous fire frame and the sound flags are not
/// kept (0 and false).
fn turret(x: &mut dyn Xfer, t: &mut Turret) -> io::Result<()> {
    let v = version(x, 2)?;
    version(x, 1)?;
    x.xfer_real(&mut t.angle)?;
    x.xfer_real(&mut t.pitch)?;
    x.xfer_unsigned_int(&mut t.enable_sweep_until)?;
    let target = match (t.has_target, t.target_is_position) {
        (false, _) => 0,
        (true, false) => 1,
        (true, true) => 2,
    };
    let target = user(x, target)?;
    t.has_target = target != 0;
    t.target_is_position = target == 2;
    uint(x, 0)?;
    flag(x, false)?;
    flag(x, false)?;
    x.xfer_bool(&mut t.positive_sweep)?;
    x.xfer_bool(&mut t.did_fire)?;
    x.xfer_bool(&mut t.enabled)?;
    x.xfer_bool(&mut t.fires_while_turning)?;
    x.xfer_bool(&mut t.target_was_set_by_idle_mood)?;
    if v >= 2 {
        x.xfer_unsigned_int(&mut t.sleep_until)?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// AIUpdateInterface.

/// The guard target retail's `AIUpdateInterface` keeps from the last
/// guard command: the port keeps it in the guard state only, so it is
/// written from the current guard state, as the first guard command
/// (`m_guardTargetType[1]`) sets it.
fn guard_target(state: &AiState) -> (u32, [f32; 3], ObjectId) {
    match state.machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::Guard(g)) if !g.retaliate && !g.tunnel_network => {
            if g.target_to_guard != INVALID_ID {
                (GUARDTARGET_OBJECT, [0.0; 3], g.target_to_guard)
            } else if g.area.is_some() {
                (GUARDTARGET_AREA, [0.0; 3], INVALID_ID)
            } else {
                (GUARDTARGET_LOCATION, g.position, INVALID_ID)
            }
        }
        _ => (GUARDTARGET_NONE, [0.0; 3], INVALID_ID),
    }
}

/// `AIUpdateInterface::xfer` version 4 (`AIUpdate.cpp:5019`), the update
/// module first.
///
/// Not kept by the port, and written as its constructor leaves them:
/// the waypoint IDs (`0xfacade`), `m_nextEnemyScanTime` (0), the waypoint
/// queue (empty), `m_requestedDestination2`, `m_finalPosition` and
/// `m_doFinalPosition` (zero), and `m_turretSyncFlag` (`TURRET_INVALID`).
/// The guard target is written from the guard state ([`guard_target`]).
fn interface(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 4)?;
    update_module(x, args)?;
    let (s, cx) = parts(args)?;
    uint(x, 0xfacade)?;
    uint(x, 0xfacade)?;
    // The machine, into a scratch copy on a load.
    let mut machine = s.machine.clone();
    if machine.is_none() && x.mode() == XferMode::Load {
        // A fresh load's object, which its onObjectCreated has not given
        // a machine: the extras give it the saved one.
        machine = Some(Blank::blank());
    }
    match &mut machine {
        Some(m) => ai_machine(x, &cx, m, s.chinook_to_land)?,
        None => {
            // onObjectCreated makes the machine; one without is invalid.
            return Err(invalid("an AI module without its state machine"));
        }
    }
    x.xfer_bool(&mut s.is_ai_dead)?;
    x.xfer_bool(&mut s.is_recruitable)?;
    uint(x, 0)?;
    x.xfer_object_id(&mut s.current_victim)?;
    x.xfer_real(&mut s.desired_speed)?;
    s.last_command_source = source_of(user(x, source_value(s.last_command_source))?)?;
    let (guard_type, mut guard_location, mut guard_object) = guard_target(s);
    // Version 4 writes `m_guardTargetType[0]` with the whole array's size,
    // then `m_guardTargetType[1]` with it again, so it reads [0], [1], [1]
    // and the first four bytes past the array, `m_locationToGuard.x`
    // (the community's AIUpdate.cpp:5140-5149 keeps that layout).
    user(x, GUARDTARGET_NONE as i32)?;
    user(x, guard_type as i32)?;
    user(x, guard_type as i32)?;
    let mut x_bits = guard_location[0].to_bits() as i32;
    x_bits = user(x, x_bits)?;
    if x.mode() == XferMode::Load {
        guard_location[0] = f32::from_bits(x_bits as u32);
    }
    coord(x, &mut guard_location)?;
    x.xfer_object_id(&mut guard_object)?;
    let name = ascii(x, cx.trigger_name(s.area_to_guard))?;
    s.area_to_guard = cx.trigger_index(&name);
    let attack_name = s
        .attack_info
        .and_then(|i| cx.attack_infos.get(i))
        .map(|a| a.name.clone())
        .unwrap_or_default();
    let attack_name = ascii(x, attack_name)?;
    if x.mode() == XferMode::Load {
        s.attack_info = if attack_name.is_empty() {
            None
        } else {
            cx.attack_infos.iter().position(|a| a.name == attack_name)
        };
    }
    let mut waypoints = 0;
    x.xfer_int(&mut waypoints)?;
    if !(0..=16).contains(&waypoints) {
        return Err(invalid(format!("waypoint count {waypoints}")));
    }
    for _ in 0..waypoints {
        coord(x, &mut [0.0; 3])?;
    }
    x.xfer_int(&mut 0)?;
    flag(x, false)?;
    let id = uint(x, cx.waypoint_id(s.completed_waypoint))?;
    if x.mode() == XferMode::Load {
        s.completed_waypoint = cx.waypoint_index(id);
    }
    x.xfer_bool(&mut s.waiting_for_path)?;
    let mut scratch_path = s.path.clone();
    if flag(x, scratch_path.is_some())? {
        path(x, scratch_path.get_or_insert_with(Path::default))?;
    }
    x.xfer_object_id(&mut s.requested_victim)?;
    coord(x, &mut s.requested_destination)?;
    coord(x, &mut [0.0; 3])?;
    x.xfer_object_id(&mut s.ignore_obstacle)?;
    x.xfer_real(&mut s.path_extra_distance)?;
    cell(x, &mut s.pathfind_goal_cell)?;
    cell(x, &mut s.pathfind_cur_cell)?;
    x.xfer_unsigned_int(&mut s.ignore_collisions_until)?;
    x.xfer_unsigned_int(&mut s.queue_for_path_frame)?;
    coord(x, &mut [0.0; 3])?;
    flag(x, false)?;
    x.xfer_bool(&mut s.is_attack_path)?;
    x.xfer_bool(&mut s.is_final_goal)?;
    x.xfer_bool(&mut s.is_approach_path)?;
    x.xfer_bool(&mut s.is_safe_path)?;
    x.xfer_bool(&mut s.movement_complete)?;
    x.xfer_bool(&mut s.is_safe_path)?;
    x.xfer_bool(&mut s.upgraded_locomotors)?;
    x.xfer_bool(&mut s.can_path_through_units)?;
    x.xfer_bool(&mut s.randomly_offset_mood_check)?;
    x.xfer_object_id(&mut s.repulsors[0])?;
    x.xfer_object_id(&mut s.repulsors[1])?;
    if v < 3 {
        x.xfer_int(&mut 0)?;
    }
    x.xfer_object_id(&mut s.move_out_of_way[0])?;
    x.xfer_object_id(&mut s.move_out_of_way[1])?;
    if x.mode() == XferMode::Load && v < 4 {
        ascii(x, Vec::new())?;
    } else {
        let mut set = s.locomotor_set.clone();
        let mut current = s.current_locomotor;
        locomotor_set(x, &cx, &mut set, &mut current)?;
        let index = s.current_locomotor_set.map_or(-1, |i| i as i32);
        let index = user(x, index)?;
        s.current_locomotor_set = usize::try_from(index)
            .ok()
            .filter(|&i| i < LOCOMOTOR_SET_NAMES.len());
    }
    let (goal_type, mut goal_data) = match s.locomotor_goal {
        LocomotorGoalType::None => (0, [0.0; 3]),
        LocomotorGoalType::PositionOnPath => (1, [0.0; 3]),
        LocomotorGoalType::PositionExplicit(p) => (2, p),
        LocomotorGoalType::Angle(a) => (3, [a, 0.0, 0.0]),
    };
    let goal_type = user(x, goal_type)?;
    coord(x, &mut goal_data)?;
    if x.mode() == XferMode::Load {
        s.locomotor_goal = match goal_type {
            0 => LocomotorGoalType::None,
            1 => LocomotorGoalType::PositionOnPath,
            2 => LocomotorGoalType::PositionExplicit(goal_data),
            3 => LocomotorGoalType::Angle(goal_data[0]),
            _ => return Err(invalid(format!("locomotor goal type {goal_type}"))),
        };
    }
    for t in s.turrets.iter_mut().flatten() {
        turret(x, t)?;
    }
    user(x, -1)?;
    x.xfer_int(&mut s.attitude)?;
    x.xfer_unsigned_int(&mut s.next_mood_check_time)?;
    if v == 1 {
        uint(x, 0)?;
        uint(x, 0)?;
        x.xfer_int(&mut 0)?;
    } else if v == 2 {
        uint(x, 0)?;
    }
    x.xfer_object_id(&mut s.crate_created)?;
    if v < 3 {
        x.xfer_int(&mut 0)?;
    }
    Ok(())
}

/// `AIUpdateInterface` itself.
fn ai_update_interface(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    interface(x, args)
}

/// `TransportAIUpdate::xfer` and `WanderAIUpdate::xfer` version 1
/// (`TransportAIUpdate.cpp:219`, `WanderAIUpdate.cpp:85`).
fn plain_ai(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)
}

/// `DeployStyleAIUpdate::xfer` version 4 (`DeployStyleAIUpdate.cpp:439`).
fn deploy_style(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 4)?;
    interface(x, args)?;
    let (s, _) = parts(args)?;
    if v < 4 {
        return Err(invalid("a DeployStyleAIUpdate before version 4"));
    }
    let stage = match s.deploy_stage {
        DeployStage::ReadyToMove => 0,
        DeployStage::Deploy => 1,
        DeployStage::ReadyToAttack => 2,
        DeployStage::Undeploy => 3,
        DeployStage::AligningTurrets => 4,
    };
    s.deploy_stage = match user(x, stage)? {
        0 => DeployStage::ReadyToMove,
        1 => DeployStage::Deploy,
        2 => DeployStage::ReadyToAttack,
        3 => DeployStage::Undeploy,
        4 => DeployStage::AligningTurrets,
        other => return Err(invalid(format!("deploy state {other}"))),
    };
    x.xfer_unsigned_int(&mut s.deploy_frame)
}

/// `RailedTransportAIUpdate::xfer` version 1
/// (`RailedTransportAIUpdate.cpp:377`).
fn railed_transport(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let (s, _) = parts(args)?;
    let r = s.railed.get_or_insert_with(Blank::blank);
    x.xfer_bool(&mut r.in_transit)?;
    x.xfer_int(&mut r.num_paths)?;
    if !(0..=r.paths.len() as i32).contains(&r.num_paths) {
        return Err(invalid(format!("{} railed paths", r.num_paths)));
    }
    for p in &mut r.paths[..r.num_paths as usize] {
        x.xfer_unsigned_int(&mut p.0)?;
        x.xfer_unsigned_int(&mut p.1)?;
    }
    x.xfer_int(&mut r.current_path)?;
    x.xfer_bool(&mut r.waypoint_data_loaded)
}

/// `MissileAIUpdate::xfer` version 6 (`MissileAIUpdate.cpp:849`). Not
/// kept: `m_nextTargetTrackTime` (the constructor's `0x7fffffff`), the
/// exhaust template and particle system (the client's: none) and
/// `m_isJammed` (false).
fn missile(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 6)?;
    interface(x, args)?;
    let (s, cx) = parts(args)?;
    let m = s.missile.get_or_insert_with(Blank::blank);
    if v >= 2 {
        coord(x, &mut m.original_target_pos)?;
    }
    use crate::ai::missile::MissileState as M;
    let state = match m.state {
        M::Prelaunch => 0,
        M::Launch => 1,
        M::Ignition => 2,
        M::AttackNoTurn => 3,
        M::Attack => 4,
        M::Dead => 5,
        M::Kill => 6,
        M::KillSelf => 7,
    };
    m.state = match user(x, state)? {
        0 => M::Prelaunch,
        1 => M::Launch,
        2 => M::Ignition,
        3 => M::AttackNoTurn,
        4 => M::Attack,
        5 => M::Dead,
        6 => M::Kill,
        7 => M::KillSelf,
        other => return Err(invalid(format!("missile state {other}"))),
    };
    x.xfer_unsigned_int(&mut m.state_timestamp)?;
    uint(x, 0x7fff_ffff)?;
    x.xfer_object_id(&mut m.launcher)?;
    x.xfer_object_id(&mut m.victim)?;
    x.xfer_bool(&mut m.is_armed)?;
    x.xfer_unsigned_int(&mut m.fuel_expiration_date)?;
    x.xfer_real(&mut m.no_turn_dist_left)?;
    x.xfer_real(&mut m.max_accel)?;
    // The detonation weapon's name (the extras restore the template), then
    // the exhaust's.
    let weapon = m.detonation_weapon.map(|k| cx.name(k)).unwrap_or_default();
    ascii(x, weapon)?;
    ascii(x, Vec::new())?;
    x.xfer_bool(&mut m.is_tracking_target)?;
    if v >= 3 {
        coord(x, &mut m.prev_pos)?;
    }
    if v >= 4 {
        x.xfer_unsigned_int(&mut m.extra_bonus_flags)?;
        uint(x, 0)?;
    }
    if v >= 5 {
        x.xfer_unsigned_int(&mut m.frames_till_decoyed)?;
        x.xfer_bool(&mut m.no_damage)?;
    }
    if v >= 6 {
        flag(x, false)?;
    }
    Ok(())
}

/// `SupplyTruckStateMachine::xfer` (`SupplyTruckAIUpdate.cpp:461`): its
/// default is `ST_BUSY`, the first it defines; the busy and idle states
/// write nothing, the others their version.
fn supply_machine(x: &mut dyn Xfer, state: &mut Option<SupplyTruckState>) -> io::Result<()> {
    version(x, 1)?;
    let mut id = match state.unwrap_or(SupplyTruckState::Busy) {
        SupplyTruckState::Idle => 0,
        SupplyTruckState::Busy => 1,
        SupplyTruckState::Wanting => 2,
        SupplyTruckState::Regrouping => 3,
        SupplyTruckState::Docking => 4,
    };
    machine_head(x, &mut 0, 1, &mut id)?;
    *state = Some(match id {
        0 => SupplyTruckState::Idle,
        1 => SupplyTruckState::Busy,
        2 => SupplyTruckState::Wanting,
        3 => SupplyTruckState::Regrouping,
        4 => SupplyTruckState::Docking,
        _ => return Err(invalid(format!("supply truck state {id}"))),
    });
    if id >= 2 {
        plain_state(x)?;
    }
    machine_tail(x, &mut INVALID_ID.clone(), &mut [0.0; 3], false)
}

/// `SupplyTruckAIUpdate::xfer`'s own part: the machine, `m_preferredDock`,
/// `m_numberBoxes` and `m_forcePending`.
fn supply_truck_part(x: &mut dyn Xfer, s: &mut AiState) -> io::Result<()> {
    supply_machine(x, &mut s.supply_truck)?;
    x.xfer_object_id(&mut s.preferred_dock)?;
    x.xfer_int(&mut s.number_boxes)?;
    x.xfer_bool(&mut s.force_wanting)
}

/// `SupplyTruckAIUpdate::xfer` version 1 (`SupplyTruckAIUpdate.cpp:266`).
fn supply_truck(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let (s, _) = parts(args)?;
    supply_truck_part(x, s)
}

/// `DamageInfo::xfer` version 1 of a fresh `DamageInfo`
/// (`Damage.cpp:99`): `AICommandParmsStorage`'s `m_damage`, which none of
/// the commands the port keeps sets.
fn fresh_damage_info(x: &mut dyn Xfer) -> io::Result<()> {
    version(x, 1)?;
    version(x, 3)?;
    let mut source = INVALID_ID;
    x.xfer_object_id(&mut source)?;
    x.xfer_unsigned_short(&mut 0)?;
    user(x, DAMAGE_EXPLOSION as i32)?;
    user(x, DAMAGE_UNRESISTABLE as i32)?;
    user(x, 0)?;
    real(x, 0.0)?;
    flag(x, false)?;
    user(x, 0)?;
    coord(x, &mut [0.0; 3])?;
    real(x, 0.0)?;
    real(x, 0.0)?;
    real(x, 0.0)?;
    ascii(x, Vec::new())?;
    version(x, 1)?;
    real(x, 0.0)?;
    real(x, 0.0)?;
    flag(x, false)?;
    Ok(())
}

/// The fields of the `AICommandParms` a port command stands for, as the
/// `AIUpdateInterface::aiDo*` functions set them.
struct Parms {
    cmd: i32,
    pos: [f32; 3],
    obj: ObjectId,
    team: Vec<u8>,
    coords: Vec<[f32; 3]>,
    waypoint: Option<usize>,
    polygon: Option<usize>,
    int_value: i32,
}

fn parms(cx: &Cx<'_>, command: Option<&AiCommand>) -> Parms {
    let mut cmd = AICMD_NO_COMMAND;
    let mut pos = [0.0; 3];
    let mut obj = INVALID_ID;
    let mut team = Vec::new();
    let mut coords: Vec<[f32; 3]> = Vec::new();
    let mut waypoint = None;
    let mut polygon = None;
    let mut int_value = 0;
    if let Some(c) = command {
        cmd = match c {
            AiCommand::MoveTo(p) => {
                pos = *p;
                0
            }
            AiCommand::MoveToObject(o) => {
                obj = *o;
                1
            }
            AiCommand::Idle => 5,
            AiCommand::FollowWaypointPath(w) => {
                waypoint = Some(*w);
                6
            }
            AiCommand::FollowWaypointPathAsTeam(w) => {
                waypoint = Some(*w);
                7
            }
            AiCommand::FollowPath {
                path,
                ignore,
                exit_production,
            } => {
                coords = path.clone();
                obj = *ignore;
                if *exit_production {
                    10
                } else {
                    9
                }
            }
            AiCommand::AttackObject { victim, max_shots } => {
                obj = *victim;
                int_value = max_shots.unwrap_or(NO_MAX_SHOTS_LIMIT);
                11
            }
            AiCommand::AttackTeam { team: t, max_shots } => {
                if let Some(tm) = cx.teams.teams.get(*t) {
                    team = cx.teams.prototypes[tm.prototype].name.clone();
                }
                int_value = *max_shots;
                13
            }
            AiCommand::AttackPosition { pos: p, max_shots } => {
                pos = *p;
                int_value = *max_shots;
                14
            }
            AiCommand::AttackMove(p) => {
                pos = *p;
                15
            }
            AiCommand::AttackFollowWaypointPath {
                waypoint: w,
                as_team,
                max_shots,
            } => {
                waypoint = Some(*w);
                int_value = *max_shots;
                if *as_team {
                    17
                } else {
                    16
                }
            }
            AiCommand::Hunt => 18,
            AiCommand::GetHealed(o) => {
                obj = *o;
                21
            }
            AiCommand::GetRepaired(o) => {
                obj = *o;
                22
            }
            AiCommand::Enter(o) => {
                obj = *o;
                23
            }
            AiCommand::Dock(o) => {
                obj = *o;
                24
            }
            AiCommand::Exit { target } => {
                obj = target.unwrap_or(INVALID_ID);
                25
            }
            AiCommand::Evacuate => 26,
            AiCommand::Guard(target, mode) => {
                int_value = guard_mode_value(*mode);
                match target {
                    GuardTarget::Position(p) => {
                        pos = *p;
                        29
                    }
                    GuardTarget::Object(o) => {
                        obj = *o;
                        30
                    }
                    GuardTarget::Area(a) => {
                        polygon = Some(*a);
                        31
                    }
                }
            }
            AiCommand::AttackArea(a) => {
                polygon = Some(*a);
                33
            }
            AiCommand::HackInternet => 34,
            AiCommand::FaceObject(o) => {
                obj = *o;
                35
            }
            AiCommand::FacePosition(p) => {
                pos = *p;
                36
            }
            AiCommand::CombatDrop { target, pos: p } => {
                obj = *target;
                pos = *p;
                38
            }
            AiCommand::Wander { waypoint: w, panic } => {
                waypoint = Some(*w);
                if *panic {
                    44
                } else {
                    42
                }
            }
            AiCommand::WanderInPlace => 43,
            AiCommand::FollowWaypointPathExact {
                waypoint: w,
                as_team,
            } => {
                waypoint = Some(*w);
                if *as_team {
                    47
                } else {
                    46
                }
            }
            AiCommand::MoveAwayFromUnit(o) => {
                obj = *o;
                48
            }
            AiCommand::FollowPathAppend(p) => {
                pos = *p;
                49
            }
            AiCommand::GuardTunnelNetwork(mode) => {
                int_value = guard_mode_value(*mode);
                51
            }
            AiCommand::GuardRetaliate { victim, position } => {
                obj = *victim;
                pos = *position;
                54
            }
        };
    }
    Parms {
        cmd,
        pos,
        obj,
        team,
        coords,
        waypoint,
        polygon,
        int_value,
    }
}

/// `AICommandParmsStorage::doXfer` (`AIStates.cpp:134`) of a command the
/// port keeps, `AICMD_NO_COMMAND` for none. Retail writes `m_cmd` twice
/// (its second `xferUser` names `m_cmd` with `m_cmdSource`'s size), so the
/// source is never in the layout. A load reads it and keeps nothing: the
/// port's commands are restored by the extras.
fn command_storage(x: &mut dyn Xfer, cx: &Cx<'_>, command: Option<&AiCommand>) -> io::Result<()> {
    let Parms {
        mut cmd,
        mut pos,
        mut obj,
        mut team,
        mut coords,
        waypoint,
        polygon,
        mut int_value,
    } = parms(cx, command);
    let mut other = INVALID_ID;
    x.xfer_int(&mut cmd)?;
    x.xfer_int(&mut cmd)?;
    coord(x, &mut pos)?;
    x.xfer_object_id(&mut obj)?;
    x.xfer_object_id(&mut other)?;
    x.xfer_ascii_string(&mut team)?;
    let mut n = coords.len() as i32;
    x.xfer_int(&mut n)?;
    if x.mode() == XferMode::Load {
        coords = vec![[0.0; 3]; n.max(0) as usize];
    }
    for c in &mut coords {
        coord(x, c)?;
    }
    uint(x, cx.waypoint_id(waypoint))?;
    ascii(x, cx.trigger_name(polygon))?;
    x.xfer_int(&mut int_value)?;
    fresh_damage_info(x)?;
    ascii(x, Vec::new())?;
    if flag(x, false)? {
        path(x, &mut Path::default())?;
    }
    Ok(())
}

/// `ChinookFlightStatus` as retail numbers it (`ChinookAIUpdate.h:70`).
fn flight_status_value(status: ChinookFlightStatus) -> i32 {
    match status {
        ChinookFlightStatus::TakingOff => 0,
        ChinookFlightStatus::Flying => 1,
        ChinookFlightStatus::DoingCombatDrop => 2,
        ChinookFlightStatus::Landing => 3,
        ChinookFlightStatus::Landed => 4,
    }
}

/// `ChinookAIUpdate::xfer` version 2 (`ChinookAIUpdate.cpp:1363`): the
/// supply truck, then the pending command (the port's, or its pending
/// repair as an `AICMD_GET_REPAIRED`), the flight status, the airfield for
/// healing and `m_originalPos`, which the port does not keep (zero).
fn chinook(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 2)?;
    supply_truck(x, args)?;
    let (s, cx) = parts(args)?;
    let pending = match (&s.chinook_pending, &s.chinook_pending_repair) {
        (Some((c, _)), _) => Some(c.clone()),
        (None, Some((depot, _))) => Some(AiCommand::GetRepaired(*depot)),
        (None, None) => None,
    };
    if flag(x, pending.is_some())? {
        command_storage(x, &cx, pending.as_ref())?;
    }
    let status = s.chinook.unwrap_or(ChinookFlightStatus::Flying);
    let status = user(x, flight_status_value(status))?;
    if x.mode() == XferMode::Load {
        s.chinook = Some(match status {
            0 => ChinookFlightStatus::TakingOff,
            1 => ChinookFlightStatus::Flying,
            2 => ChinookFlightStatus::DoingCombatDrop,
            3 => ChinookFlightStatus::Landing,
            4 => ChinookFlightStatus::Landed,
            other => return Err(invalid(format!("Chinook flight status {other}"))),
        });
    }
    x.xfer_object_id(&mut s.airfield_for_healing)?;
    if v >= 2 {
        coord(x, &mut [0.0; 3])?;
    }
    Ok(())
}

/// `AssaultTransportAIUpdate::xfer` version 1
/// (`AssaultTransportAIUpdate.cpp:502`): `m_state` and `m_framesRemaining`
/// are only ever reset (`IDLE`, 0).
fn assault_transport(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let (s, _) = parts(args)?;
    let a = s.assault_transport.get_or_insert_with(Default::default);
    let mut count = a.members.len() as i32;
    x.xfer_int(&mut count)?;
    if x.mode() == XferMode::Load {
        // Whether each is a new member is not in retail's layout.
        let old = std::mem::take(&mut a.members);
        a.members = (0..count.max(0) as usize)
            .map(|i| {
                old.get(i).copied().unwrap_or(crate::module::AssaultMember {
                    id: INVALID_ID,
                    healing: false,
                    new_member: false,
                })
            })
            .collect();
    }
    for m in &mut a.members {
        x.xfer_object_id(&mut m.id)?;
        x.xfer_bool(&mut m.healing)?;
    }
    coord(x, &mut a.attack_move_goal)?;
    x.xfer_object_id(&mut a.designated_target)?;
    x.xfer_int(&mut 0)?;
    uint(x, 0)?;
    x.xfer_bool(&mut a.is_attack_move)?;
    x.xfer_bool(&mut a.is_attack_object)
}

/// `HackInternetAIUpdate::xfer` version 1 (`HackInternetAIUpdate.cpp:212`).
fn hack_internet(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let (s, cx) = parts(args)?;
    let pending = s.hack_pending.as_ref().map(|(c, _)| c.clone());
    if flag(x, pending.is_some())? {
        command_storage(x, &cx, pending.as_ref())?;
    }
    Ok(())
}

/// `JetAIUpdate::xfer` version 2 (`JetAIUpdate.cpp:2553`). Not kept:
/// `m_targetedBy` (empty), `m_untargetableExpireFrame` (0) and the lock-on
/// drawable (the client's: none). `m_enginesOn`, the client's ambient
/// sound, is what the update would set (`JetAIUpdate.cpp:2013`) short of
/// the height test.
fn jet(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 2)?;
    interface(x, args)?;
    let (s, cx) = parts(args)?;
    let moving = s.is_moving || s.waiting_for_path;
    let j = s.jet.get_or_insert_with(Blank::blank);
    coord(x, &mut j.producer_location)?;
    let recent = j.most_recent_command.as_ref().map(|(c, _)| c.clone());
    command_storage(x, &cx, recent.as_ref())?;
    x.xfer_unsigned_int(&mut j.attack_loco_expire_frame)?;
    x.xfer_unsigned_int(&mut j.attackers_miss_expire_frame)?;
    x.xfer_unsigned_int(&mut j.return_to_base_frame)?;
    x.xfer_stl_object_id_list(&mut Vec::new())?;
    uint(x, 0)?;
    ascii(x, Vec::new())?;
    let bits = [
        j.has_pending_command,
        j.allow_air_loco,
        j.has_producer_location,
        j.takeoff_in_progress,
        j.landing_in_progress,
        j.use_special_return_loco,
        j.allow_circling,
        j.allow_interrupt_for_reload,
        j.taxi_in_progress,
    ];
    let mut flags = bits
        .iter()
        .enumerate()
        .fold(0i32, |f, (i, &b)| f | (i32::from(b) << i));
    x.xfer_int(&mut flags)?;
    if x.mode() == XferMode::Load {
        let bit = |i: i32| flags & (1 << i) != 0;
        j.has_pending_command = bit(0);
        j.allow_air_loco = bit(1);
        j.has_producer_location = bit(2);
        j.takeoff_in_progress = bit(3);
        j.landing_in_progress = bit(4);
        j.use_special_return_loco = bit(5);
        j.allow_circling = bit(6);
        j.allow_interrupt_for_reload = bit(7);
        j.taxi_in_progress = bit(8);
    }
    if v >= 2 {
        flag(x, j.takeoff_in_progress || j.landing_in_progress || moving)?;
    }
    Ok(())
}

/// The dozer part of `DozerAIUpdate::xfer` and `WorkerAIUpdate::xfer`
/// (`DozerAIUpdate.cpp:2466`, `WorkerAIUpdate.cpp:1438`): the tasks, the
/// `DozerPrimaryStateMachine` (`DozerAIUpdate.cpp:1319`), the current task,
/// the dock points and the build sub task. The port has no fortify task;
/// the primary machine's own goal is not set (`INVALID_ID`).
fn dozer_part(x: &mut dyn Xfer, dozer: &mut Option<DozerIdle>, frame: u32) -> io::Result<()> {
    let d = dozer.get_or_insert_with(|| DozerIdle {
        idle_too_long_timestamp: frame,
        ..Blank::blank()
    });
    let mut tasks = 3;
    x.xfer_int(&mut tasks)?;
    if tasks != 3 {
        return Err(invalid("DOZER_NUM_TASKS changed unexpectedly."));
    }
    for task in [&mut d.build_task, &mut d.repair_task] {
        let mut target = task.as_ref().map_or(INVALID_ID, |t| t.target);
        let mut order = task.as_ref().map_or(0, |t| t.order_frame);
        x.xfer_object_id(&mut target)?;
        x.xfer_unsigned_int(&mut order)?;
    }
    x.xfer_object_id(&mut INVALID_ID.clone())?;
    uint(x, 0)?;
    // The primary machine.
    version(x, 1)?;
    let (mut id, action) = match d.primary {
        DozerPrimary::Idle => (0, None),
        DozerPrimary::Build(a) => (1, Some(a)),
        DozerPrimary::Repair(a) => (2, Some(a)),
    };
    machine_head(x, &mut 0, 0, &mut id)?;
    match id {
        0 => {
            version(x, 1)?;
            x.xfer_unsigned_int(&mut d.idle_too_long_timestamp)?;
            x.xfer_int(&mut d.idle_player_number)?;
            x.xfer_bool(&mut d.is_marked_as_idle)?;
        }
        1..=3 => {
            // DozerActionState::xfer and its DozerActionStateMachine's,
            // which is only the task.
            version(x, 1)?;
            user(x, id as i32 - 1)?;
            version(x, 1)?;
            user(x, id as i32 - 1)?;
        }
        // DozerPrimaryGoingHomeState writes nothing.
        4 => {}
        _ => return Err(invalid(format!("dozer primary state {id}"))),
    }
    machine_tail(x, &mut INVALID_ID.clone(), &mut [0.0; 3], false)?;
    let current = match d.primary {
        DozerPrimary::Idle => -1,
        DozerPrimary::Build(_) => 0,
        DozerPrimary::Repair(_) => 1,
    };
    user(x, current)?;
    let mut points = 3;
    x.xfer_int(&mut points)?;
    if points != 3 {
        return Err(invalid("DOZER_NUM_DOCK_POINTS changed unexpectedly."));
    }
    for task in [&d.build_task, &d.repair_task, &None] {
        let locations = task
            .as_ref()
            .map(|t| [t.dock_start, t.dock_action, t.dock_end]);
        for k in 0..3 {
            flag(x, locations.is_some())?;
            coord(x, &mut locations.map_or([0.0; 3], |l| l[k]))?;
        }
    }
    let sub_task = match action {
        Some(DozerAction::MovingToBuildDock) => 1,
        Some(DozerAction::BuildAtDock) => 2,
        _ => 0,
    };
    user(x, sub_task)?;
    Ok(())
}

/// `DozerAIUpdate::xfer` version 1 (`DozerAIUpdate.cpp:2456`). The dozer
/// part is read into a scratch copy.
fn dozer(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let frame = args.ctx.frame;
    let (s, _) = parts(args)?;
    let mut d = s.dozer.clone();
    dozer_part(x, &mut d, frame)
}

/// `WorkerAIUpdate::xfer` version 1 (`WorkerAIUpdate.cpp:1426`): the
/// dozer part, the supply truck part, then the `WorkerStateMachine`
/// (`WorkerAIUpdate.cpp:1216`), whose states write nothing.
fn worker(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let frame = args.ctx.frame;
    let (s, _) = parts(args)?;
    let mut d = s.dozer.clone();
    dozer_part(x, &mut d, frame)?;
    supply_truck_part(x, s)?;
    version(x, 1)?;
    let mut id = u32::from(s.worker_as_supply_truck);
    machine_head(x, &mut 0, 0, &mut id)?;
    s.worker_as_supply_truck = id == 1;
    machine_tail(x, &mut INVALID_ID.clone(), &mut [0.0; 3], false)
}

/// `DeliverPayloadAIUpdate::xfer` version 5 (`DeliverPayloadAIUpdate.cpp:424`).
/// Before a delivery the port has no `Deliver`: the constructor's values
/// are written, and no machine. The delivery decal is the client's.
fn deliver_payload(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    let v = version(x, 5)?;
    interface(x, args)?;
    let (s, cx) = parts(args)?;
    let mut scratch = s.deliver.clone();
    let made = scratch.is_some();
    let d = scratch.get_or_insert_with(|| {
        Box::new(crate::ai::deliver::Deliver {
            accepting_commands: true,
            ..Blank::blank()
        })
    });
    coord(x, &mut d.target)?;
    coord(x, &mut d.move_to)?;
    x.xfer_int(&mut d.visible_items_delivered)?;
    use crate::ai::deliver::DiveState;
    let dive = match s.deliver_dive_state {
        DiveState::Pre => 0,
        DiveState::Diving => 1,
        DiveState::Post => 2,
    };
    user(x, dive)?;
    let data = &mut d.data;
    x.xfer_ascii_string(&mut data.visible_drop_bone_name)?;
    x.xfer_ascii_string(&mut data.visible_sub_object_name)?;
    x.xfer_ascii_string(&mut data.visible_payload_template_name)?;
    x.xfer_real(&mut data.dist_to_target)?;
    if v >= 5 {
        x.xfer_real(&mut data.pre_open_distance)?;
    }
    x.xfer_int(&mut data.max_attempts)?;
    data_coord(x, &mut data.drop_offset)?;
    data_coord(x, &mut data.drop_variance)?;
    x.xfer_unsigned_int(&mut data.drop_delay)?;
    x.xfer_bool(&mut data.fire_weapon)?;
    x.xfer_bool(&mut data.self_destruct_object)?;
    x.xfer_int(&mut data.visible_num_bones)?;
    x.xfer_real(&mut data.dive_start_distance)?;
    x.xfer_real(&mut data.dive_end_distance)?;
    x.xfer_int(&mut data.strafing_weapon_slot)?;
    x.xfer_int(&mut data.visible_items_dropped_per_interval)?;
    x.xfer_bool(&mut data.inherit_transport_velocity)?;
    x.xfer_bool(&mut data.is_parachute_directly)?;
    x.xfer_real(&mut data.exit_pitch_rate)?;
    x.xfer_real(&mut data.strafe_length)?;
    ascii(
        x,
        data.visible_payload_weapon_template
            .map(|k| cx.name(k))
            .unwrap_or_default(),
    )?;
    // RadiusDecalTemplate::xferRadiusDecalTemplate version 1.
    let decal = &mut data.delivery_decal;
    version(x, 1)?;
    x.xfer_ascii_string(&mut decal.name)?;
    x.xfer_unsigned_int(&mut decal.shadow_type)?;
    x.xfer_real(&mut decal.min_opacity)?;
    x.xfer_real(&mut decal.max_opacity)?;
    x.xfer_unsigned_int(&mut decal.opacity_throb_time)?;
    let mut color = decal.color as i32;
    x.xfer_color(&mut color)?;
    decal.color = color as u32;
    x.xfer_bool(&mut decal.only_visible_to_owning_player)?;
    x.xfer_real(&mut data.delivery_decal_radius)?;
    let has_machine = flag(x, made)?;
    if has_machine && v >= 2 {
        use crate::ai::deliver::DeliverState as D;
        version(x, 1)?;
        let mut id = match d.state {
            D::Approach => 0,
            D::Delivering => 1,
            D::ConsiderNewApproach => 2,
            D::RecoverFromOffMap => 3,
            D::HeadOffMap => 4,
            D::CleanUp => 5,
        };
        machine_head(x, &mut 0, 0, &mut id)?;
        match id {
            1 => {
                version(x, 1)?;
                x.xfer_unsigned_int(&mut d.drop_delay_left)?;
                x.xfer_bool(&mut d.did_open)?;
            }
            2 => {
                version(x, 1)?;
                x.xfer_int(&mut d.number_entries_to_state)?;
            }
            3 => {
                version(x, 1)?;
                x.xfer_unsigned_int(&mut d.re_entry_frame)?;
            }
            0 | 4 | 5 => plain_state(x)?,
            _ => return Err(invalid(format!("deliver payload state {id}"))),
        }
        machine_tail(x, &mut INVALID_ID.clone(), &mut [0.0; 3], false)?;
    }
    if v >= 2 {
        x.xfer_bool(&mut d.free_to_exit)?;
    }
    if v >= 3 {
        x.xfer_bool(&mut d.accepting_commands)?;
    }
    if v >= 4 {
        x.xfer_real(&mut d.previous_distance_sqr)?;
    }
    Ok(())
}

/// `FlightDeckBehavior::xfer` version 1 (`FlightDeckBehavior.cpp:1528`).
/// Retail rebuilds its spaces and runways from the bones on a load and
/// reads only who holds them; the deck's own fields are read into a
/// scratch copy, the extras restoring it.
///
/// Not kept by the port, and written as its constructor leaves them:
/// each healee's `m_healStartFrame` (0), `m_designatedTarget`
/// (`INVALID_ID`), `m_designatedPosition` (zero) and the runways' launch,
/// ramp and catapult frames (0). Each runway's flag is
/// `m_rampUp[MAX_RUNWAYS]`, one past the array, padding retail never sets:
/// written false.
fn flight_deck(x: &mut dyn Xfer, args: &mut ModuleXferArgs<'_, '_>) -> io::Result<()> {
    version(x, 1)?;
    interface(x, args)?;
    let (s, cx) = parts(args)?;
    let deck = match s.flight_deck.clone() {
        Some(deck) => Some(deck),
        // A fresh load's object: the extras give it the saved deck.
        None if x.mode() == XferMode::Load => Some(Blank::blank()),
        None => None,
    };
    let Some(mut deck) = deck else {
        return Err(invalid("a FlightDeckBehavior without its deck"));
    };
    let too_many = |_| invalid("a flight deck list longer than 255");
    let mut spaces = u8::try_from(deck.spaces.len()).map_err(too_many)?;
    x.xfer_unsigned_byte(&mut spaces)?;
    if x.mode() == XferMode::Save {
        for space in &mut deck.spaces {
            x.xfer_object_id(&mut space.object_in_space)?;
        }
    } else {
        for _ in 0..spaces {
            x.xfer_object_id(&mut INVALID_ID.clone())?;
        }
    }
    let mut runways = u8::try_from(deck.runways.len()).map_err(too_many)?;
    x.xfer_unsigned_byte(&mut runways)?;
    if x.mode() == XferMode::Save {
        for runway in &mut deck.runways {
            x.xfer_object_id(&mut runway.in_use_by_for_takeoff)?;
            x.xfer_object_id(&mut runway.in_use_by_for_landing)?;
        }
    } else {
        for _ in 0..runways {
            x.xfer_object_id(&mut INVALID_ID.clone())?;
            x.xfer_object_id(&mut INVALID_ID.clone())?;
        }
    }
    let mut healing = u8::try_from(deck.healing.len()).map_err(too_many)?;
    x.xfer_unsigned_byte(&mut healing)?;
    if x.mode() == XferMode::Load {
        deck.healing = vec![INVALID_ID; usize::from(healing)];
    }
    for id in &mut deck.healing {
        x.xfer_object_id(id)?;
        uint(x, 0)?;
    }
    x.xfer_unsigned_int(&mut deck.next_heal_frame)?;
    x.xfer_unsigned_int(&mut deck.next_cleanup_frame)?;
    x.xfer_unsigned_int(&mut deck.started_production_frame)?;
    x.xfer_unsigned_int(&mut deck.next_allowed_production_frame)?;
    x.xfer_object_id(&mut INVALID_ID.clone())?;
    let mut command = parms(&cx, deck.designated_command.as_ref()).cmd;
    x.xfer_int(&mut command)?;
    coord(x, &mut [0.0; 3])?;
    // MAX_RUNWAYS, then each runway's frames and flag.
    uint(x, 2)?;
    for _ in 0..2 {
        for _ in 0..4 {
            uint(x, 0)?;
        }
        flag(x, false)?;
    }
    Ok(())
}
