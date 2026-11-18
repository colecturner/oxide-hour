// Based on EA's DeliverPayloadAIUpdate.cpp, AIUpdate.cpp and AIStates.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DeliverPayloadAIUpdate`: an aircraft flying to its target from an
//! object creation list, dropping what it holds, trying again a few times,
//! and leaving the map. Also `AIExitState`, how a rider asks to leave. The
//! delivery decal, doors, sounds and sub-objects are the client's.
//! Scripted reinforcements build a `DeliverPayloadData` from the module's
//! own fields and call [`deliver_payload`] (`reinforce.rs`).

use super::locomotion::{max_speed, max_turn_rate};
use super::moving::{ai_move_to_position, enter_idle, exit_state_to_clear, machine, wake_up_now};
use super::{ai, ai_mut, unsupported};
use crate::art::{object_transform, pristine_bone_transforms};
use crate::body;
use crate::contain::{
    contain_module_data, exit_object_via_door, is_exit_busy, is_specific_rider_free_to_exit,
};
use crate::locomotor::{ALLOW_INVALID_POSITION, PRECISE_Z_POS, ULTRA_ACCURATE};
use crate::module::{AiCommand, AiStateId, CommandSource, ModuleKind, ModuleState};
use crate::object::{
    set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use crate::partition::{register_object, unregister_object};
use crate::pathfind::ai_module;
use crate::physics::{
    apply_force, physics_module, set_has_pitch_roll_yaw, unit_direction_2d, INVALID_VEL_MAG,
};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::module_data;
use crate::weapon::{fire_current_weapon_at_position, set_weapon_lock, WeaponLock};
use iron_dunes_data::module::{ModuleData, SmartBombTargetHomingUpdateModuleData};
use iron_dunes_data::ocl::DeliverPayloadData;
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use std::io;

/// A `StateReturnType`.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Status {
    Continue,
    Success,
    Failure,
}

/// The states of a `DeliverPayloadStateMachine`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DeliverState {
    Approach,
    Delivering,
    ConsiderNewApproach,
    RecoverFromOffMap,
    HeadOffMap,
    CleanUp,
}

/// `DiveState`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum DiveState {
    Pre,
    Diving,
    Post,
}

/// `DeliverPayloadAIUpdate`'s state, from when a delivery starts.
#[derive(Debug, Clone, PartialEq)]
pub struct Deliver {
    pub move_to: [f32; 3],
    pub target: [f32; 3],
    pub data: DeliverPayloadData,
    pub visible_items_delivered: i32,
    pub previous_distance_sqr: f32,
    pub free_to_exit: bool,
    pub accepting_commands: bool,
    /// Mirrors `AiState::deliver_dive_state` while delivering.
    pub dive_state: DiveState,
    pub state: DeliverState,
    /// `DeliveringState`'s members.
    pub drop_delay_left: u32,
    pub did_open: bool,
    /// `ConsiderNewApproachState`'s `m_numberEntriesToState`.
    pub number_entries_to_state: i32,
    /// `RecoverFromOffMapState`'s `m_reEntryFrame`.
    pub re_entry_frame: u32,
    /// `HeadOffMapState`'s `facingDirectionUponDelivery`.
    pub facing: [f32; 3],
}

fn deliver(list: &mut ObjectList, object: usize, module: usize) -> &mut Deliver {
    ai_mut(list, object, module)
        .deliver
        .as_mut()
        .expect("a delivery")
}

/// `getAiFreeToExit`, for one not effectively dead.
pub(crate) fn free_to_exit(list: &ObjectList, object: usize, module: usize) -> bool {
    ai(list, object, module)
        .deliver
        .as_ref()
        .is_some_and(|d| d.free_to_exit)
}

/// `DeliverPayloadAIUpdate::update`'s strafe point before its ground
/// height: the velocity flattened, `Coord3D::normalize`d and scaled by
/// the dive ratio times 100 (`backwards` a third of that), then
/// `target - backwards + velocity`. `Coord3D::normalize` divides by the
/// length; `Vector3::Normalize`'s `Inv_Sqrt` product can leave the point
/// an ulp off.
fn strafe_point(target: [f32; 3], velocity: [f32; 3], dive_ratio: f32) -> [f32; 3] {
    let planar = crate::terrain::normalize([velocity[0], velocity[1], 0.0])
        .map(|v| v * (dive_ratio * 100.0));
    let backwards = planar.map(|v| v * 0.33);
    std::array::from_fn(|i| target[i] - backwards[i] + planar[i])
}

/// `isAllowedToRespondToAiCommands`'s own part: once heading off the map,
/// it listens to nothing.
pub(super) fn is_accepting_commands(list: &ObjectList, object: usize, module: usize) -> bool {
    ai(list, object, module)
        .deliver
        .as_ref()
        .is_none_or(|d| d.accepting_commands)
}

/// `Thing::getUnitDirectionVector3D`: the transform's x axis,
/// `Vector3::Normalize`d. The retail build inlines the normalization with
/// `Length2` as z² + y² before x² and the fast `WWMath::Inv_Sqrt`
/// (`0x55c2c0` in the community build), as [`crate::projectile::normalize`]
/// does; a zero axis stays as it is.
pub(crate) fn unit_direction_3d(list: &ObjectList, object: usize) -> [f32; 3] {
    let transform = crate::art::object_transform(list, object);
    let x = [transform.0[0][0], transform.0[1][0], transform.0[2][0]];
    crate::projectile::normalize(x)
}

/// `FROM_CENTER_2D`'s squared distance.
fn distance_sqr_2d(list: &ObjectList, object: usize, to: [f32; 3]) -> f32 {
    let [x, y, _] = list.objects[object].position;
    (x - to[0]) * (x - to[0]) + (y - to[1]) * (y - to[1])
}

fn set_flags(list: &mut ObjectList, object: usize, module: usize, set: u32, clear: u32) {
    let state = ai_mut(list, object, module);
    if let Some(current) = state.current_locomotor {
        let flags = &mut state.locomotor_set.locomotors[current].flags;
        *flags = (*flags | set) & !clear;
    }
}

/// `getAIStateType() == AI_MOVE_TO`, a temporary state coming first.
fn is_moving_to(list: &ObjectList, object: usize, module: usize) -> bool {
    let machine = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine");
    match &machine.temporary {
        Some(temporary) => temporary.is_move_to,
        None => matches!(machine.state, AiStateId::MoveTo(_)),
    }
}

pub(crate) fn is_idle_state(list: &ObjectList, object: usize, module: usize) -> bool {
    let machine = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine");
    machine.temporary.is_none() && machine.state == AiStateId::Idle
}

/// `calcMinTurnRadius` (the retail division) and the time to travel it.
fn calc_min_turn_radius(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> (f32, f32) {
    let state = ai(list, object, module);
    let Some(current) = state.current_locomotor else {
        unreachable!("a delivering aircraft's locomotor");
    };
    let locomotor = &state.locomotor_set.locomotors[current];
    let damage = body::damage_state(list, object);
    let speed = max_speed(ctx, locomotor, damage);
    let turn = max_turn_rate(ctx, locomotor, damage);
    let radius = if turn > 0.0 { speed / turn } else { 999_999.0 };
    let time = if speed == 0.0 { 0.0 } else { radius / speed };
    (radius, time)
}

/// `isCloseEnoughToTarget`: its distance, and inbound, its pre-open
/// distance, so that the doors can open.
fn is_close_enough_to_target(list: &mut ObjectList, object: usize, module: usize) -> bool {
    let target = deliver(list, object, module).target;
    let current = distance_sqr_2d(list, object, target);
    let d = deliver(list, object, module);
    let inbound = d.previous_distance_sqr > current;
    d.previous_distance_sqr = current;
    let allowed = if inbound {
        d.data.dist_to_target + d.data.pre_open_distance
    } else {
        d.data.dist_to_target
    };
    allowed * allowed > current
}

/// `isOffMap`: outside the extent with its border.
fn is_off_map(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    let [x, y, _] = list.objects[object].position;
    let (lo, hi) = extent_including_border(ctx);
    !(lo[0] < x && x < hi[0] && lo[1] < y && y < hi[1])
}

/// `W3DTerrainLogic::getExtentIncludingBorder`.
fn extent_including_border(ctx: &NewObjectContext<'_>) -> ([f32; 2], [f32; 2]) {
    let Some(map) = ctx.terrain.map(|t| &t.height_map) else {
        return ([0.0; 2], [0.0; 2]);
    };
    let border = map.border_size as f32 * MAP_XY_FACTOR;
    let extent_x = map.width as f32 * MAP_XY_FACTOR;
    let extent_y = map.height as f32 * MAP_XY_FACTOR;
    ([-border, -border], [extent_x - border, extent_y - border])
}

/// `getExtent`'s high corner.
fn extent_hi(list: &ObjectList, ctx: &NewObjectContext<'_>) -> [f32; 2] {
    crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain)
}

/// `deliverPayload`: from an object creation list. Its machine starts at
/// once, in its first state. The visible sub-objects the original shows
/// here are the drawable's.
pub fn deliver_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    move_to: [f32; 3],
    target: [f32; 3],
    data: &DeliverPayloadData,
) -> io::Result<()> {
    let dive_state = if data.dive_start_distance <= 0.0 {
        DiveState::Post
    } else {
        DiveState::Pre
    };
    let state = ai_mut(list, object, module);
    state.deliver_dive_state = dive_state;
    state.deliver = Some(Box::new(Deliver {
        move_to,
        target,
        data: data.clone(),
        visible_items_delivered: 0,
        previous_distance_sqr: 0.0,
        free_to_exit: false,
        accepting_commands: true,
        dive_state,
        state: DeliverState::Approach,
        drop_delay_left: 0,
        did_open: false,
        number_entries_to_state: 0,
        re_entry_frame: 0,
        facing: [0.0; 3],
    }));
    let status = on_enter(list, ctx, object, module, DeliverState::Approach)?;
    check_for_transitions(list, ctx, object, module, status, 0)
}

/// One update of `m_diveState`'s distance checks: pre-dive starts diving
/// within the start distance (2D), and diving ends within the end
/// distance (3D). The caller keeps the state, as the original's member
/// does.
fn advance_dive(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    target: [f32; 3],
    start_distance: f32,
    end_distance: f32,
    dive_state: DiveState,
) -> DiveState {
    match dive_state {
        DiveState::Pre => {
            if distance_sqr_2d(list, object, target) <= start_distance * start_distance {
                set_flags(list, object, module, PRECISE_Z_POS, 0);
                DiveState::Diving
            } else {
                DiveState::Pre
            }
        }
        DiveState::Diving => {
            let current_sqr = crate::partition::center_distance_sqr_3d_between(
                list.objects[object].position,
                target,
            );
            if current_sqr <= end_distance * end_distance {
                set_flags(list, object, module, 0, PRECISE_Z_POS);
                DiveState::Post
            } else {
                DiveState::Diving
            }
        }
        DiveState::Post => DiveState::Post,
    }
}

/// Store `m_diveState` on the update, and mirror it in the delivery's
/// state record while one exists.
fn set_dive_state(list: &mut ObjectList, object: usize, module: usize, dive_state: DiveState) {
    let state = ai_mut(list, object, module);
    state.deliver_dive_state = dive_state;
    if let Some(deliver) = state.deliver.as_mut() {
        deliver.dive_state = dive_state;
    }
}

/// `DeliverPayloadAIUpdate::update`: the machine, unless the AI is dead;
/// then the dive, whose state moves with the distance to the target; then
/// the AI update. It never sleeps.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    if ai(list, object, module).deliver.is_some() && !ai(list, object, module).is_ai_dead {
        let state = deliver(list, object, module).state;
        let status = state_update(list, ctx, object, module, state)?;
        check_for_transitions(list, ctx, object, module, status, 0)?;
    }
    // The original handles the dive regardless of the delivery state
    // machine, and its m_diveState advances at most one branch per update.
    // Before a delivery m_targetPos is zero and m_data is default, so the
    // target and both dive distances are zero.
    let dive_state = ai(list, object, module).deliver_dive_state;
    let (target, start_distance, end_distance, strafing_slot) =
        match ai(list, object, module).deliver.as_deref() {
            Some(d) => (
                d.target,
                d.data.dive_start_distance,
                d.data.dive_end_distance,
                d.data.strafing_weapon_slot,
            ),
            None => {
                let data = DeliverPayloadData::default();
                (
                    [0.0; 3],
                    data.dive_start_distance,
                    data.dive_end_distance,
                    data.strafing_weapon_slot,
                )
            }
        };
    match dive_state {
        DiveState::Pre => {
            let next = advance_dive(
                list,
                object,
                module,
                target,
                start_distance,
                end_distance,
                dive_state,
            );
            set_dive_state(list, object, module, next);
        }
        DiveState::Diving => {
            let current_sqr = crate::partition::center_distance_sqr_3d_between(
                list.objects[object].position,
                target,
            );
            let next = advance_dive(
                list,
                object,
                module,
                target,
                start_distance,
                end_distance,
                dive_state,
            );
            set_dive_state(list, object, module, next);
            // The original strafes in this branch too, so the dive's last
            // frame still fires.
            if strafing_slot != -1 {
                let velocity = physics_module(list, ctx, object).and_then(|p| {
                    match &list.objects[object].modules[p].state {
                        ModuleState::Physics(physics) => Some(physics.vel),
                        _ => None,
                    }
                });
                // `getVelocity` is never null on a delivery aircraft.
                let velocity = velocity.unwrap_or([0.0; 3]);
                if velocity[2] < 5.0 {
                    let end_distance = end_distance.abs();
                    let current_distance = current_sqr.sqrt();
                    let dive_ratio =
                        (start_distance - current_distance) / (start_distance - end_distance);
                    let mut strafe = strafe_point(target, velocity, dive_ratio);
                    strafe[2] = ground_height(ctx.terrain, strafe[0], strafe[1]);
                    // The weapon set is loaded lazily in this port; the
                    // original's constructor loaded it before any lock.
                    crate::ai::attack::update_weapon_set(list, ctx, object);
                    set_weapon_lock(
                        &mut list.objects[object].weapon_set,
                        strafing_slot as usize,
                        WeaponLock::Temporarily,
                    );
                    fire_current_weapon_at_position(list, ctx, object, strafe)?;
                    // `FXList::doFXPos` of `m_strafeFX` is the client's.
                }
            }
        }
        DiveState::Post => {}
    }
    super::update(list, ctx, object, module)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `SmartBombTargetHomingUpdate::SetTargetPosition`: a non-zero target is
/// stored and marked received; a zero or NaN target is refused, leaving any
/// earlier target in place. Retail calls this from the delivery drop with
/// `*ai->getMoveToPos()`. Returns whether the target was stored.
pub fn set_smart_bomb_target(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    target: [f32; 3],
) -> bool {
    let ModuleState::SmartBombTargetHoming {
        target_received,
        target: stored,
    } = &mut list.objects[object].modules[module].state
    else {
        return false;
    };
    let length_sqr = target[0] * target[0] + target[1] * target[1] + target[2] * target[2];
    if length_sqr <= 0.0 || length_sqr.is_nan() {
        return false;
    }
    *stored = target;
    *target_received = true;
    true
}

/// `SmartBombTargetHomingUpdate::update`: once it has a target and is
/// significantly above the terrain, a falling smart bomb moves its
/// horizontal position a `CourseCorrectionScalar` fraction of the way from
/// the target toward where it is, keeping its height. It never sleeps.
pub fn update_smart_bomb(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SmartBombTargetHomingUpdateModuleData,
) -> io::Result<u32> {
    let (target_received, target) = match &list.objects[object].modules[module].state {
        ModuleState::SmartBombTargetHoming {
            target_received,
            target,
        } => (*target_received, *target),
        _ => return Err(unsupported("a SmartBombTargetHomingUpdate module")),
    };
    if !target_received {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if !super::chase::is_significantly_above_terrain(list, ctx, object) {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let current = list.objects[object].position;
    let status_coeff = data.course_correction_scalar.clamp(0.0, 1.0);
    let target_coeff = 1.0 - status_coeff;
    let pos = [
        target[0] * target_coeff + current[0] * status_coeff,
        target[1] * target_coeff + current[1] * status_coeff,
        current[2],
    ];
    set_position(list, ctx, object, pos)?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `State::friend_checkForTransitions`: 20 deep gives up. Success and
/// failure lead on; only the new approach has a condition, being off map.
fn check_for_transitions(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    status: Status,
    depth: u32,
) -> io::Result<()> {
    if depth >= 20 {
        return Ok(());
    }
    let state = deliver(list, object, module).state;
    use DeliverState as D;
    let next = match (state, status) {
        (D::Approach, Status::Success) => D::Delivering,
        (D::Approach, Status::Failure) => D::ConsiderNewApproach,
        (D::Delivering, Status::Success) => D::HeadOffMap,
        (D::Delivering, Status::Failure) => D::ConsiderNewApproach,
        (D::ConsiderNewApproach, Status::Success) => D::Approach,
        (D::ConsiderNewApproach, Status::Failure) => D::HeadOffMap,
        (D::ConsiderNewApproach, Status::Continue) if is_off_map(list, ctx, object) => {
            D::RecoverFromOffMap
        }
        (D::RecoverFromOffMap, Status::Success | Status::Failure) => D::Approach,
        (D::HeadOffMap, Status::Success | Status::Failure) => D::CleanUp,
        // No state to go to is the machine's first.
        (D::CleanUp, Status::Success | Status::Failure) => D::Approach,
        (_, _) => return Ok(()),
    };
    on_exit(list, object, module, state);
    deliver(list, object, module).state = next;
    let status = on_enter(list, ctx, object, module, next)?;
    check_for_transitions(list, ctx, object, module, status, depth + 1)
}

fn on_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: DeliverState,
) -> io::Result<Status> {
    match state {
        DeliverState::Approach => {
            if ai(list, object, module).is_ai_dead {
                return Ok(Status::Failure);
            }
            let move_to = deliver(list, object, module).move_to;
            ai_move_to_position(list, ctx, object, module, move_to, CommandSource::Ai)?;
        }
        DeliverState::Delivering => {
            let door_delay = match module_data(list, ctx, object, module) {
                Some(ModuleData::DeliverPayloadAiUpdate(d)) => d.door_delay,
                _ => 0,
            };
            let d = deliver(list, object, module);
            d.drop_delay_left = door_delay;
            d.did_open = false;
        }
        DeliverState::ConsiderNewApproach => {
            let d = deliver(list, object, module);
            d.number_entries_to_state += 1;
            if d.number_entries_to_state > d.data.max_attempts {
                return Ok(Status::Failure);
            }
            // The pathfinder is dumb about big turning radii: fly on far
            // enough to turn, then head back.
            let (radius, _) = calc_min_turn_radius(list, ctx, object, module);
            let distance = radius * 2.2;
            let dir = unit_direction_2d(&list.objects[object]);
            let [x, y, _] = list.objects[object].position;
            let point = [x + dir[0] * distance, y + dir[1] * distance, 0.0];
            ai_move_to_position(list, ctx, object, module, point, CommandSource::Ai)?;
            set_flags(list, object, module, ALLOW_INVALID_POSITION, 0);
        }
        DeliverState::RecoverFromOffMap => {
            let here = list.objects[object].position;
            ai_move_to_position(list, ctx, object, module, here, CommandSource::Ai)?;
            let (_, time) = calc_min_turn_radius(list, ctx, object, module);
            deliver(list, object, module).re_entry_frame =
                ctx.frame + crate::partition::real_to_int_ceil(time) as u32;
            crate::physics::reset_dynamic_physics(list, ctx, object)?;
            unregister_object(list, object);
        }
        DeliverState::HeadOffMap => {
            if deliver(list, object, module).data.self_destruct_object {
                crate::destroy::destroy_object(list, ctx, object)?;
                return Ok(Status::Continue);
            }
            let hi = extent_hi(list, ctx);
            let huge = 1.2 * (hi[0] * hi[0] + hi[1] * hi[1]).sqrt();
            let dir = unit_direction_2d(&list.objects[object]);
            let [x, y, z] = list.objects[object].position;
            let exit = [x + dir[0] * huge, y + dir[1] * huge, z];
            set_flags(
                list,
                object,
                module,
                ALLOW_INVALID_POSITION | ULTRA_ACCURATE,
                0,
            );
            ai_move_to_position(list, ctx, object, module, exit, CommandSource::Ai)?;
            let facing = unit_direction_3d(list, object);
            let d = deliver(list, object, module);
            d.accepting_commands = false;
            d.facing = facing;
        }
        DeliverState::CleanUp => crate::destroy::destroy_object(list, ctx, object)?,
    }
    Ok(Status::Continue)
}

fn on_exit(list: &mut ObjectList, object: usize, module: usize, state: DeliverState) {
    match state {
        DeliverState::Delivering => deliver(list, object, module).free_to_exit = false,
        // "Go back to normal", which sets it again.
        DeliverState::ConsiderNewApproach => {
            set_flags(list, object, module, ALLOW_INVALID_POSITION, 0);
        }
        _ => {}
    }
}

fn state_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    state: DeliverState,
) -> io::Result<Status> {
    match state {
        DeliverState::Approach => {
            if ai(list, object, module).is_ai_dead {
                return Ok(Status::Failure);
            }
            if is_close_enough_to_target(list, object, module) {
                return Ok(Status::Success);
            }
            if !is_moving_to(list, object, module) {
                // Told to idle from outside: ignore it, and try again.
                if is_idle_state(list, object, module) {
                    return Ok(Status::Failure);
                }
                let move_to = deliver(list, object, module).move_to;
                ai_move_to_position(list, ctx, object, module, move_to, CommandSource::Ai)?;
            }
            Ok(Status::Continue)
        }
        DeliverState::Delivering => update_delivering(list, ctx, object, module),
        DeliverState::ConsiderNewApproach => Ok(if is_moving_to(list, object, module) {
            Status::Continue
        } else {
            Status::Success
        }),
        DeliverState::RecoverFromOffMap => {
            if ctx.frame < deliver(list, object, module).re_entry_frame {
                return Ok(Status::Continue);
            }
            register_object(list, object);
            let here = list.objects[object].position;
            let mut enter = crate::ocl::find_closest_edge_point(list, ctx, here);
            if here[2] - ground_height(ctx.terrain, here[0], here[1]) > 0.0 {
                enter[2] = here[2];
            }
            set_position(list, ctx, object, enter)?;
            let move_to = deliver(list, object, module).move_to;
            let angle =
                iron_dunes_core::fast_math::x87_atan2(move_to[1] - enter[1], move_to[0] - enter[0]);
            set_orientation(list, ctx, object, angle)?;
            crate::physics::reset_dynamic_physics(list, ctx, object)?;
            Ok(Status::Success)
        }
        DeliverState::HeadOffMap => {
            if is_off_map(list, ctx, object) {
                return Ok(Status::Success);
            }
            // Turned away from the edge first headed for, by a minaret or a
            // derrick, it blows up, rather than spin there eternally.
            let turning = physics_module(list, ctx, object).is_some_and(|p| {
                matches!(
                    &list.objects[object].modules[p].state,
                    ModuleState::Physics(physics) if physics.turning != 0
                )
            });
            if turning {
                let now = unit_direction_3d(list, object);
                let facing = deliver(list, object, module).facing;
                let dot = facing[0] * now[0] + facing[1] * now[1] + facing[2] * now[2];
                if dot < 0.3 {
                    crate::death::kill(list, ctx, object)?;
                }
            }
            Ok(Status::Continue)
        }
        DeliverState::CleanUp => Ok(Status::Continue),
    }
}

/// `DeliveringState::update`: after the doors' delay, kick one out every
/// so often until out of range or empty: the contained payload first, then
/// the visible one.
fn update_delivering(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<Status> {
    let d = deliver(list, object, module);
    if d.drop_delay_left > 0 {
        d.drop_delay_left -= 1;
        return Ok(Status::Continue);
    }
    d.free_to_exit = true;
    d.did_open = true;
    d.drop_delay_left = d.data.drop_delay;
    if !is_close_enough_to_target(list, object, module) {
        return Ok(Status::Failure);
    }
    let items_empty = crate::ai::group::rider_list(list, ctx, object).is_empty();
    let visible_done = {
        let d = deliver(list, object, module);
        d.visible_items_delivered == d.data.visible_num_bones
    };
    if items_empty && visible_done {
        // Out of contained payload AND visible payload. A deliverer may
        // have one, the other or both.
        return Ok(Status::Success);
    }
    if let Some(item) = crate::ai::group::rider_list(list, ctx, object)
        .first()
        .copied()
    {
        let fire = {
            let d = deliver(list, object, module);
            d.data.fire_weapon
        };
        if fire {
            let d = deliver(list, object, module);
            let (target, offset) = (d.target, d.data.drop_offset);
            let pos = [
                target[0] + offset.x,
                target[1] + offset.y,
                target[2] + offset.z,
            ];
            fire_current_weapon_at_position(list, ctx, object, pos)?;
            crate::destroy::destroy_object(list, ctx, item)?;
        } else {
            let item_ai = ai_module(list, item);
            if let Some(item_ai) = item_ai {
                ai_exit_from(list, ctx, item, item_ai, CommandSource::Ai, None)?;
            }
            let d = deliver(list, object, module);
            let (variance, offset) = (d.data.drop_variance, d.data.drop_offset);
            let (directly, move_to, target) = (d.data.is_parachute_directly, d.move_to, d.target);
            let inherit = d.data.inherit_transport_velocity;
            let mut pos = list.objects[item].position;
            for (at, v) in pos.iter_mut().zip([variance.x, variance.y, variance.z]) {
                if v > 0.0 {
                    *at += ctx.random.real_f32(-v, v);
                }
            }
            pos[0] += offset.x;
            pos[1] += offset.y;
            pos[2] += offset.z;
            set_position(list, ctx, item, pos)?;
            if directly && contain_module_data(list, ctx, item).is_some() {
                if let Some((chute, _)) = crate::parachute::parachute_module(list, ctx, item) {
                    crate::parachute::set_override_destination(list, item, chute, target);
                }
            } else if let Some(item_ai) = item_ai {
                // Most likely ignored, as it is still inside, and so held.
                ai_move_to_position(list, ctx, item, item_ai, move_to, CommandSource::Ai)?;
            }
            // `findUpdateModule` returns the first module of the name.
            let mut minefield_target_set = false;
            let mut smart_bomb_target_set = false;
            for at in 0..list.objects[item].modules.len() {
                match module_data(list, ctx, item, at) {
                    // `GenerateMinefieldBehavior::setMinefieldTarget(getMoveToPos())`:
                    // the stock ClusterMinesBomb then lays its mines where the
                    // delivery was ordered, not where the bomb itself lands.
                    Some(ModuleData::GenerateMinefieldBehavior(_)) => {
                        if minefield_target_set {
                            continue;
                        }
                        let ModuleState::GenerateMinefield(state) =
                            &mut list.objects[item].modules[at].state
                        else {
                            unreachable!("a GenerateMinefieldBehavior module");
                        };
                        state.has_target = true;
                        state.target = move_to;
                        minefield_target_set = true;
                    }
                    // `SmartBombTargetHomingUpdate::SetTargetPosition(*ai->getMoveToPos())`:
                    // the payload is still held here, so the move order above
                    // is ignored by its AI; the first homing module stores the
                    // delivery order's move-to itself.
                    Some(ModuleData::SmartBombTargetHomingUpdate(_)) => {
                        if smart_bomb_target_set {
                            continue;
                        }
                        set_smart_bomb_target(list, item, at, move_to);
                        smart_bomb_target_set = true;
                    }
                    _ => {}
                }
            }
            if inherit {
                let velocity = physics_module(list, ctx, object).and_then(|p| {
                    match &list.objects[object].modules[p].state {
                        ModuleState::Physics(physics) => Some(physics.vel),
                        _ => None,
                    }
                });
                if let (Some(velocity), Some(p)) = (velocity, physics_module(list, ctx, item)) {
                    apply_force(list, ctx, item, p, velocity);
                }
            }
        }
    }
    drop_visible_payloads(list, ctx, object, module)?;
    Ok(Status::Continue)
}

/// The visible-payload loop of `DeliveringState::update`: up to
/// `VisibleItemsDroppedPerInterval` payloads, numbered by how many have
/// been delivered so far, each at its numbered drop bone or the aircraft's
/// position.
fn drop_visible_payloads(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let (visible, num_bones, data, target, move_to) = {
        let d = deliver(list, object, module);
        (
            d.visible_items_delivered,
            d.data.visible_num_bones,
            d.data.clone(),
            d.target,
            d.move_to,
        )
    };
    if visible >= num_bones {
        return Ok(());
    }
    let mut delivered = visible;
    let mut attempt_drops = data.visible_items_dropped_per_interval;
    while attempt_drops != 0 && delivered < num_bones {
        create_visible_payload(list, ctx, object, delivered, &data, target, move_to)?;
        delivered += 1;
        attempt_drops -= 1;
        deliver(list, object, module).visible_items_delivered = delivered;
    }
    Ok(())
}

/// One visible payload: its template on the owner's player's default team,
/// made by the owner, at its numbered drop bone (or the owner's position),
/// with the owner's orientation, perhaps inheriting its velocity; then a
/// projectile is fired or the bomb's exit pitch and move are set.
fn create_visible_payload(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    owner: usize,
    delivered: i32,
    data: &DeliverPayloadData,
    target: [f32; 3],
    move_to: [f32; 3],
) -> io::Result<()> {
    if data.visible_payload_template_name.is_empty() {
        return Ok(());
    }
    let Some(template) = ctx.things.find_index(&data.visible_payload_template_name) else {
        return Ok(());
    };
    let player = crate::upgrade::controlling_player(list, ctx, owner);
    let team = ctx.players.players[player].default_team;
    let payload = crate::object::new_object(list, ctx, template, team, 0)?;
    list.objects[payload].producer = list.objects[owner].id;
    let pos = visible_payload_position(list, ctx, owner, delivered, &data.visible_drop_bone_name);
    set_position(list, ctx, payload, pos)?;
    set_orientation(list, ctx, payload, list.objects[owner].orientation)?;
    if data.inherit_transport_velocity {
        inherit_visible_velocity(list, ctx, owner, payload)?;
    }
    let mut projectile_fired = false;
    if let Some(key) = data.visible_payload_weapon_template {
        if let Some(weapon) = ctx.weapons.get(key) {
            if crate::projectile::projectile_module(list, ctx, payload).is_some() {
                fire_visible_projectile(list, ctx, payload, target, weapon)?;
                projectile_fired = true;
            }
        }
    }
    if !projectile_fired {
        if data.exit_pitch_rate != 0.0 {
            if let Some(module) = physics_module(list, ctx, payload) {
                let offset = match module_data(list, ctx, payload, module) {
                    Some(ModuleData::PhysicsBehavior(physics)) => physics.center_of_mass_offset,
                    _ => 0.0,
                };
                if let ModuleState::Physics(physics) =
                    &mut list.objects[payload].modules[module].state
                {
                    physics.pitch_rate = offset * data.exit_pitch_rate;
                    set_has_pitch_roll_yaw(physics);
                }
            }
        }
        // A payload that can move itself is ordered on; many bombs have no
        // locomotor, in which case nothing follows.
        if let Some(payload_ai) = ai_module(list, payload) {
            ai_move_to_position(list, ctx, payload, payload_ai, move_to, CommandSource::Ai)?;
        }
    }
    Ok(())
}

/// `getPristineBonePositions` of the numbered drop bone, converted to the
/// world; without art or a found bone, the owner's position.
fn visible_payload_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    owner: usize,
    delivered: i32,
    bone_name: &[u8],
) -> [f32; 3] {
    let position = list.objects[owner].position;
    if bone_name.is_empty() || ctx.art.is_none() {
        return position;
    }
    let bones = pristine_bone_transforms(list, ctx, owner, bone_name, delivered as usize + 1, 1)
        .unwrap_or_default();
    bones.first().map_or(position, |bone| {
        object_transform(list, owner).transform_vector(bone.translation())
    })
}

/// The visible payload's share of `InheritTransportVelocity`:
/// `velocity * mass` as a motive force, then back up by the velocity, as
/// the original leaves the payload behind its old spot.
fn inherit_visible_velocity(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    owner: usize,
    payload: usize,
) -> io::Result<()> {
    let velocity = physics_module(list, ctx, owner).and_then(|p| {
        match &list.objects[owner].modules[p].state {
            ModuleState::Physics(physics) => Some(physics.vel),
            _ => None,
        }
    });
    let Some(velocity) = velocity else {
        return Ok(());
    };
    let Some(module) = physics_module(list, ctx, payload) else {
        return Ok(());
    };
    let mass = crate::physics::get_mass(list, ctx, payload);
    crate::ai::apply_motive_force(list, ctx, payload, module, velocity.map(|v| v * mass));
    let pos = list.objects[payload].position;
    set_position(
        list,
        ctx,
        payload,
        [
            pos[0] - velocity[0],
            pos[1] - velocity[1],
            pos[2] - velocity[2],
        ],
    )
}

/// `ProjectileUpdateInterface::projectileFireAtObjectOrPosition` of a
/// visible payload. The port reuses the normal launch helpers; whatever
/// launcher-only side effects they add are undone so the payload behaves
/// as the original's in-place fire does.
fn fire_visible_projectile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    payload: usize,
    target: [f32; 3],
    weapon: &iron_dunes_data::weapon::WeaponTemplate,
) -> io::Result<()> {
    let Some(module) = crate::projectile::projectile_module(list, ctx, payload) else {
        return Ok(());
    };
    let transform = object_transform(list, payload);
    let (velocity, ignore) = match physics_module(list, ctx, payload) {
        Some(p) => match &list.objects[payload].modules[p].state {
            ModuleState::Physics(physics) => (Some(physics.vel), physics.ignore_collisions_with),
            _ => (None, INVALID_ID),
        },
        None => (None, INVALID_ID),
    };
    let experience_sink = list.objects[payload].experience_sink;
    let mut restore_physics = false;
    match module_data(list, ctx, payload, module) {
        Some(ModuleData::MissileAiUpdate(data)) => {
            restore_physics = true;
            let saved = {
                let missile = crate::ai::ai(list, payload, module)
                    .missile
                    .as_ref()
                    .expect("a missile");
                (missile.launcher, missile.extra_bonus_flags, missile.victim)
            };
            crate::ai::missile::launch(
                list, ctx, payload, module, data, None, target, payload, weapon, &transform,
            )?;
            let missile = crate::ai::ai_mut(list, payload, module)
                .missile
                .as_mut()
                .expect("a missile");
            missile.launcher = saved.0;
            missile.extra_bonus_flags = saved.1;
            missile.victim = saved.2;
        }
        Some(ModuleData::DumbProjectileBehavior(data)) => {
            restore_physics = true;
            // The original's fire-only entry point uses the weapon for the
            // flight path but leaves the launcher, bonus flags, victim,
            // detonation weapon and lifespan at the constructor's values;
            // only `projectileLaunchAtObjectOrPosition` sets them, and a
            // visible payload is never launched through it.
            let saved = match &list.objects[payload].modules[module].state {
                ModuleState::DumbProjectile(projectile) => (
                    projectile.launcher,
                    projectile.extra_bonus_flags,
                    projectile.victim,
                    projectile.detonation_weapon,
                    projectile.lifespan_frame,
                ),
                _ => unreachable!("a dumb projectile"),
            };
            crate::projectile::launch(
                list, ctx, payload, module, data, None, target, payload, weapon, &transform,
            )?;
            let ModuleState::DumbProjectile(projectile) =
                &mut list.objects[payload].modules[module].state
            else {
                unreachable!("a dumb projectile");
            };
            projectile.launcher = saved.0;
            projectile.extra_bonus_flags = saved.1;
            projectile.victim = saved.2;
            projectile.detonation_weapon = saved.3;
            projectile.lifespan_frame = saved.4;
            // A null detonation weapon needs `projectile.rs`'s
            // object-collision branch to stop explicitly instead of
            // expecting a weapon; that file is outside this task.
        }
        Some(ModuleData::NeutronMissileUpdate(data)) => {
            // `NeutronMissileUpdate::projectileFireAtObjectOrPosition` does
            // not take a launcher, unlike its launch entry point: the payload
            // fires in place with the constructor's invalid launcher and
            // zero velocity, so its first update finds no launcher and
            // destroys it. Only the state, timestamp and target change; the
            // weapon chooses its exhaust, which is the client's.
            let mut state = match &list.objects[payload].modules[module].state {
                ModuleState::NeutronMissile(state) => state.as_ref().clone(),
                _ => unreachable!("a neutron missile"),
            };
            crate::ai::missile::launch_neutron_missile(
                list, ctx, payload, module, data, None, target, None, &mut state,
            )?;
            list.objects[payload].modules[module].state =
                ModuleState::NeutronMissile(Box::new(state));
        }
        _ => unreachable!("a projectile update module"),
    }
    // The missile and dumb launch helpers position the projectile for a
    // launcher and copy the launcher's velocity; the original's in-place
    // fire does neither. A neutron missile's fire entry point changes no
    // physics at all, so its state is left alone.
    if restore_physics {
        if let Some(p) = physics_module(list, ctx, payload) {
            if let ModuleState::Physics(physics) = &mut list.objects[payload].modules[p].state {
                if let Some(velocity) = velocity {
                    physics.vel = velocity;
                }
                physics.vel_mag = INVALID_VEL_MAG;
                physics.ignore_collisions_with = ignore;
            }
        }
    }
    list.objects[payload].experience_sink = experience_sink;
    Ok(())
}

/// `aiExit`, by the AI, with `privateExit`: the rider's own container
/// unless subdued; what it was doing stops, and it waits in `AI_EXIT`.
/// Listening to it has no conditions yet: nothing but a delivery asks.
pub fn ai_exit_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    source: CommandSource,
    target: Option<ObjectId>,
) -> io::Result<()> {
    // `aiDoCommand`'s gate: the dead and a computer player's sleeping units
    // refuse (`ea-AIUpdate.cpp:2596-2629`).
    if !super::face::allowed_to_respond(list, ctx, object, module, source) {
        return Ok(());
    }
    if super::hack::intercept_pending(
        list,
        ctx,
        object,
        module,
        AiCommand::Exit { target },
        source,
    )? {
        return Ok(());
    }
    let goal = match target {
        Some(id) => list.find(id),
        None => list.objects[object].contained_by,
    };
    let Some(goal) = goal else {
        return Ok(());
    };
    if list.objects[goal].disabled_mask & super::mood::DISABLED_SUBDUED != 0 {
        return Ok(());
    }
    exit_state_to_clear(list, ctx, object, module)?;
    let id: ObjectId = list.objects[goal].id;
    let state = ai_mut(list, object, module);
    state.last_command_source = source;
    machine(list, object, module).state = AiStateId::Exit { goal: id };
    machine(list, object, module).sleep_till = 0;
    wake_up_now(list, ctx, object, module);
    Ok(())
}

/// `AIFreeToExitType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FreeToExit {
    Free,
    Wait,
    NotFree,
}

/// `AIUpdateInterface::getAiFreeToExit`'s virtual dispatch: a delivery craft
/// is free only while `freeToExit`, a Chinook only landed or dropping a
/// rappeller, and every other AI (transports included) is free.
fn free_to_exit_status(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    goal: usize,
    exiter: usize,
) -> FreeToExit {
    let Some(ai) = ai_module(list, goal) else {
        return FreeToExit::Free;
    };
    let ModuleKind::Behavior(i) = list.objects[goal].modules[ai].kind else {
        return FreeToExit::Free;
    };
    let thing = &ctx.things.templates[list.objects[goal].template];
    if thing.behavior_modules[i].name == b"DeliverPayloadAIUpdate" {
        return if list.objects[goal].effectively_dead || !free_to_exit(list, goal, ai) {
            FreeToExit::NotFree
        } else {
            FreeToExit::Free
        };
    }
    if let ModuleState::Ai(state) = &list.objects[goal].modules[ai].state {
        if let Some(status) = state.chinook {
            use crate::module::ChinookFlightStatus::{DoingCombatDrop, Landed};
            let rappels = crate::game_logic::is_kind_of(
                &ctx.things.templates[list.objects[exiter].template],
                "CAN_RAPPEL",
            );
            return if status == Landed || (status == DoingCombatDrop && rappels) {
                FreeToExit::Free
            } else {
                FreeToExit::Wait
            };
        }
    }
    FreeToExit::Free
}

/// `aiExit` by the AI: the rider's own container and the AI source.
pub fn ai_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    ai_exit_from(list, ctx, object, module, CommandSource::Ai, None)
}

/// `AIExitState::update`, then its way back to idle: the goal gone or not
/// letting it out, it fails; a Chinook still flying, or a delivery craft not
/// yet free, waits; a busy exit waits; otherwise it leaves.
pub(super) fn update_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let AiStateId::Exit { goal } = ai(list, object, module)
        .machine
        .as_ref()
        .expect("a machine")
        .state
    else {
        unreachable!("the exit state");
    };
    let Some(goal) = list.find(goal) else {
        enter_idle(list, ctx, object, module);
        return Ok(());
    };
    // The original asks `getAiFreeToExit` before `isExitBusy`: a Chinook
    // still flying answers WAIT_TO_EXIT and keeps the exit state waiting,
    // while a delivery craft that is not free fails the door question below.
    match free_to_exit_status(list, ctx, goal, object) {
        FreeToExit::Wait => return Ok(()),
        FreeToExit::NotFree => {
            enter_idle(list, ctx, object, module);
            return Ok(());
        }
        FreeToExit::Free => {}
    }
    if is_exit_busy(list, ctx, goal)? {
        return Ok(());
    }
    if is_specific_rider_free_to_exit(list, ctx, goal, object)? {
        exit_object_via_door(list, ctx, goal, object)?;
    }
    if matches!(
        ai(list, object, module)
            .machine
            .as_ref()
            .expect("a machine")
            .state,
        AiStateId::Exit { .. }
    ) {
        enter_idle(list, ctx, object, module);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::strafe_point;

    /// ShockWave x2-twilight-3v3-long, frame 14852: A-10 93476 strafes
    /// during its dive. Retail's `Coord3D::normalize` divides by the
    /// length, and its strafe point (the vulcan shell's flight path end)
    /// is x `0x4550F7B6`; `Vector3::Normalize`'s `Inv_Sqrt` gave
    /// `0x4550F7B5`, and the shell's orientation differed from frame 14853.
    #[test]
    fn a_strafe_point_divides_by_the_velocitys_length() {
        let f = f32::from_bits;
        let target = [f(0x45537B2C), f(0x457AB530), f(0x42C6C000)];
        let velocity = [f(0xC08C5687), f(0x402511FB), f(0xBFD2211F)];
        let point = strafe_point(target, velocity, f(0x3F32447B));
        assert_eq!(
            point.map(f32::to_bits),
            [0x4550F7B6, 0x457C2F9F, 0x42C6C000]
        );
    }
}
