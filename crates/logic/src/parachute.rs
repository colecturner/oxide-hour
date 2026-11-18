// Based on EA's ParachuteContain.cpp and .h; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ParachuteContain`: a chute holding one rider, whom it does not enclose,
//! falling until it opens, then flying down to land. Its sway, the
//! drawable's hiding and the sounds are the client's. The `FREEFALL` and
//! `PARACHUTING` model conditions are not: they pick the art whose bones
//! place the rider.

use crate::art::{condition_bit, object_transform, pristine_bone_transforms};
use crate::body::{self, DamageInfo};
use crate::collide::OBJECT_STATUS_NO_COLLISIONS;
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::locomotor::{IS_CLOSE_ENOUGH_DIST_3D, ULTRA_ACCURATE};
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    set_layer, set_orientation, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use crate::pathfind::{ai_module, CellType, PATHFIND_CELL_SIZE_F};
use crate::physics::{apply_force, physics_module, ALLOW_TO_FALL, IS_IN_FREEFALL};
use crate::player::Relationship;
use crate::properties::{clear_disabled, set_disabled, DISABLED_HELD};
use crate::terrain::ground_height;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    ModuleData, OpenContainModuleData, ParachuteContainModuleData, LOCOMOTOR_SET_NAMES,
};
use std::io;

/// `NO_START_Z`.
const NO_START_Z: f32 = 1e10;

/// `ParachuteContain`'s state; the sway's bones and offsets are the client's.
#[derive(Debug, Clone, PartialEq)]
pub struct Parachute {
    pub rider: Option<usize>,
    pub opened: bool,
    pub need_to_update_para_bones: bool,
    pub need_to_update_rider_bones: bool,
    pub pitch: f32,
    pub roll: f32,
    pub pitch_rate: f32,
    pub roll_rate: f32,
    pub start_z: f32,
    /// `m_landingOverride`, once set.
    pub landing_override: Option<[f32; 3]>,
    pub para_attach_bone: [f32; 3],
    pub rider_attach_bone: [f32; 3],
    pub rider_attach_offset: [f32; 3],
    /// `OpenContain::m_conditionState`, the art last redeployed for.
    pub condition_state: u128,
}

impl Parachute {
    /// The constructor's state: the rates are drawn by the caller.
    pub fn new(pitch_rate: f32, roll_rate: f32) -> Self {
        Self {
            rider: None,
            opened: false,
            need_to_update_para_bones: true,
            need_to_update_rider_bones: true,
            pitch: 0.0,
            roll: 0.0,
            pitch_rate,
            roll_rate,
            start_z: NO_START_Z,
            landing_override: None,
            para_attach_bone: [0.0; 3],
            rider_attach_bone: [0.0; 3],
            rider_attach_offset: [0.0; 3],
            condition_state: 0,
        }
    }
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut Parachute {
    match &mut list.objects[object].modules[module].state {
        ModuleState::ParachuteContain(p) => p,
        _ => unreachable!("a ParachuteContain module"),
    }
}

/// The object's `ParachuteContain` module, with its data.
pub(crate) fn parachute_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<(usize, &'a ParachuteContainModuleData)> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::ParachuteContain(d)) => Some((module, d)),
            _ => None,
        }
    })
}

/// The chute's rider, if the object is a chute with one.
pub(crate) fn rider_of(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::ParachuteContain(p) => p.rider,
            _ => None,
        })
}

/// `OpenContain::isValidContainerFor`.
pub(crate) fn open_is_valid(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
    open: &OpenContainModuleData,
) -> bool {
    let thing = &ctx.things.templates[list.objects[rider].template];
    if thing.kind_of & open.allow_inside_kind_of == 0
        || thing.kind_of & open.forbid_inside_kind_of != 0
    {
        return false;
    }
    match relationship(list, ctx, rider, container) {
        Relationship::Allies => open.allow_allies_inside,
        Relationship::Enemies => open.allow_enemies_inside,
        Relationship::Neutral => open.allow_neutral_inside,
    }
}

/// `ParachuteContain::isValidContainerFor`: only one at a time; infantry
/// and what may parachute need no slots.
pub(crate) fn is_valid_container_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &ParachuteContainModuleData,
) -> bool {
    if !open_is_valid(list, ctx, container, rider, &d.open) {
        return false;
    }
    let thing = &ctx.things.templates[list.objects[rider].template];
    if thing.transport_slot_count == 0
        && !is_kind_of(thing, "INFANTRY")
        && !is_kind_of(thing, "PARACHUTABLE")
    {
        return false;
    }
    match &list.objects[container].modules[module].state {
        ModuleState::ParachuteContain(p) => p.rider.is_none(),
        _ => false,
    }
}

/// `Object::clearAndSetModelConditionState(clear, set)` on the object's
/// art: the condition states a chute and its rider fall and float in.
fn clear_and_set_conditions(list: &mut ObjectList, object: usize, clear: &str, set: &str) {
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions & !condition_bit(clear)) | condition_bit(set);
}

/// `updateBonePositions`: once each, the chute's attach bone and the
/// rider's, or his height, zero if the chute has no rider.
fn update_bone_positions(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if state(list, object, module).need_to_update_para_bones {
        state(list, object, module).need_to_update_para_bones = false;
        let bones = pristine_bone_transforms(list, ctx, object, b"PARA_ATTCH", 0, 1)?;
        state(list, object, module).para_attach_bone =
            bones.first().map_or([0.0; 3], |b| b.translation());
    }
    if state(list, object, module).need_to_update_rider_bones {
        state(list, object, module).need_to_update_rider_bones = false;
        if let Some(rider) = state(list, object, module).rider {
            let bones = pristine_bone_transforms(list, ctx, rider, b"PARA_MAN", 0, 1)?;
            let bone = bones.first().map_or_else(
                || {
                    [
                        0.0,
                        0.0,
                        crate::ai::max_height_above_position(&list.objects[rider]),
                    ]
                },
                |b| b.translation(),
            );
            state(list, object, module).rider_attach_bone = bone;
        }
    }
    Ok(())
}

/// `positionRider`: below the chute's attach point, by the rider's own,
/// never below the ground, and facing as the chute does.
fn position_rider(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    rider: usize,
) -> io::Result<()> {
    update_bone_positions(list, ctx, object, module)?;
    let (para_bone, rider_bone) = {
        let p = state(list, object, module);
        (p.para_attach_bone, p.rider_attach_bone)
    };
    let chute = list.objects[object].position;
    // `updateOffsetsFromBones` recomputes the rider's offset only while the
    // chute still holds him: `onRemoving` runs after the rider has left the
    // contain list, so a released rider keeps the offset of the last update.
    if state(list, object, module).rider == Some(rider) {
        let para = object_transform(list, object).transform_vector(para_bone);
        let them = list.objects[rider].position;
        let theirs = object_transform(list, rider).transform_vector(rider_bone);
        let offset = [0, 1, 2].map(|k| (para[k] - chute[k]) - (theirs[k] - them[k]));
        state(list, object, module).rider_attach_offset = offset;
    }
    let offset = state(list, object, module).rider_attach_offset;
    let mut pos = [0, 1, 2].map(|k| chute[k] + offset[k]);
    set_position(list, ctx, rider, pos)?;
    // `getHeightAboveTerrain`: above the rider's own layer, freshly
    // computed since `setPosition` dropped the cached altitude.
    let alt = crate::ai::height_above_terrain(list, ctx, rider)?;
    if alt < 0.0 {
        pos[2] -= alt;
        set_position(list, ctx, rider, pos)?;
    }
    let angle = list.objects[object].orientation;
    set_orientation(list, ctx, rider, angle)
}

/// `OpenContain::redeployOccupants` for the rider, which the parachute
/// does not enclose: without `FIREPOINT` bones in the chute's art it goes
/// to the chute's position.
fn redeploy_occupants(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let Some(rider) = state(list, object, module).rider else {
        return Ok(());
    };
    let turret = match module_data(list, ctx, object, module) {
        Some(ModuleData::ParachuteContain(d)) => d.open.passengers_in_turret,
        _ => false,
    };
    crate::contain::put_at_fire_points(list, ctx, object, module, &[rider], turret)
}

/// `OpenContain::addToContain`, which does not enclose, and
/// `ParachuteContain::onContaining`, then `Object::onContainedBy`.
pub fn add_to_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    rider: usize,
) -> io::Result<()> {
    if list.objects[rider].contained_by.is_some() {
        return Ok(());
    }
    state(list, object, module).rider = Some(rider);
    // The retail-compatible `redeployOccupants` before `onContaining`.
    redeploy_occupants(list, ctx, object, module)?;
    set_disabled(list, rider, DISABLED_HELD, ctx);
    list.objects[rider].status |= crate::death::status_bit("PARACHUTING");
    // `clearAndSetModelConditionState(PARACHUTING, FREEFALL)`: the rider's
    // `PARA_MAN` bone below is looked up in his freefall art.
    clear_and_set_conditions(list, rider, "PARACHUTING", "FREEFALL");
    state(list, object, module).need_to_update_rider_bones = true;
    position_rider(list, ctx, object, module, rider)?;
    let frame = ctx.frame;
    list.set_contained_by(rider, Some(object));
    let o = &mut list.objects[rider];
    o.status |= crate::death::status_bit("UNSELECTABLE");
    o.contained_by_frame = frame;
    crate::partition::handle_partition_cell_maintenance(list, ctx, rider);
    Ok(())
}

/// `OpenContain::removeFromContainViaIterator`, which adds nothing back to
/// the world, `ParachuteContain::onRemoving` and `Object::onRemovedFrom`.
pub(crate) fn remove_from_contain(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &ParachuteContainModuleData,
    rider: usize,
) -> io::Result<()> {
    state(list, object, module).rider = None;
    let layer = list.objects[object].layer;
    set_layer(list, ctx, rider, layer)?;
    clear_disabled(list, rider, DISABLED_HELD, ctx);
    list.objects[rider].status &= !crate::death::status_bit("PARACHUTING");
    list.objects[object].status |= OBJECT_STATUS_NO_COLLISIONS;
    position_rider(list, ctx, object, module, rider)?;
    list.objects[rider].module_conditions &=
        !(condition_bit("FREEFALL") | condition_bit("PARACHUTING"));
    state(list, object, module).need_to_update_rider_bones = true;
    if let Some(p) = physics_module(list, ctx, rider) {
        if let ModuleState::Physics(physics) = &mut list.objects[rider].modules[p].state {
            physics.flags |= ALLOW_TO_FALL;
        }
        // `applyForce` with a zero force, as the original forces the
        // released rider's physics to wake up when `DISABLED_HELD` clears.
        apply_force(list, ctx, rider, p, [0.0; 3]);
    }
    if let Some(ai) = ai_module(list, rider) {
        let player = controlling_player(list, ctx, rider);
        let skirmish = ctx.players.players[player]
            .ai
            .as_ref()
            .is_some_and(|a| a.kind == crate::player::AiKind::Skirmish);
        if skirmish {
            // `aiHunt(CMD_FROM_AI)`, as per Dustin's request.
            crate::ai::hunt::ai_hunt(list, ctx, rider, ai, CommandSource::Ai)?;
        } else {
            let mut has_rally_point = false;
            // Get the transport of the rider, then the building that
            // produced the transport, and use its exit when it has been
            // told to send spawns to its rally point.
            if let Some(transport) = list.find(list.objects[rider].producer) {
                if let Some(producer) = list.find(list.objects[transport].producer) {
                    if uses_spawn_rally_point(list, ctx, producer) {
                        crate::spawn::exit_object_via_door(list, ctx, producer, rider)?;
                        has_rally_point = true;
                    }
                }
            }
            if !has_rally_point {
                crate::ai_player::ai_idle(list, ctx, rider)?;
            }
        }
    }
    let [x, y, z] = list.objects[rider].position;
    let water = match ctx.terrain {
        Some(terrain) => terrain.water_height(x, y)?,
        None => None,
    };
    let underwater = water.filter(|&w| ground_height(ctx.terrain, x, y) < w);
    if underwater.is_some_and(|w| z <= w + d.kill_when_landing_in_water_slop)
        && list.objects[rider].layer == LAYER_GROUND
    {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|&n| n == "WATER")
                .expect("the water damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|&n| n == "FLOODED")
                .expect("the flooded death type"),
            source: None,
            amount: crate::collide::HUGE_DAMAGE_AMOUNT,
            kill: false,
            status_type: 0,
        };
        body::attempt_damage(list, ctx, rider, &info)?;
    }
    let (cell_x, cell_y) = (
        (x / PATHFIND_CELL_SIZE_F) as i32,
        (y / PATHFIND_CELL_SIZE_F) as i32,
    );
    let layer = list.objects[rider].layer;
    let bad_cell = layer == LAYER_GROUND
        && list.pathfinder.cell(cell_x, cell_y).is_some_and(|cell| {
            matches!(
                cell.kind,
                CellType::Cliff | CellType::Water | CellType::Impassable
            )
        });
    if list.objects[rider].off_map || bad_cell {
        crate::death::kill(list, ctx, rider)?;
    }
    let o = &mut list.objects[rider];
    o.status &= !(crate::death::status_bit("MASKED") | crate::death::status_bit("UNSELECTABLE"));
    o.contained_by = None;
    o.contained_by_frame = 0;
    crate::partition::handle_partition_cell_maintenance(list, ctx, rider);
    Ok(())
}

/// `ExitInterface::useSpawnRallyPoint` of the producer's exit. Only
/// `DefaultProductionExitUpdate` can answer true; `getObjectExitInterface`
/// takes the first behavior module with an update exit, so a producer whose
/// selected exit is another kind idles instead.
fn uses_spawn_rally_point(list: &ObjectList, ctx: &NewObjectContext<'_>, producer: usize) -> bool {
    for module in 0..list.objects[producer].modules.len() {
        match module_data(list, ctx, producer, module) {
            Some(ModuleData::DefaultProductionExitUpdate(d)) => {
                return d.use_spawn_rally_point;
            }
            Some(
                ModuleData::SpawnPointProductionExitUpdate(_)
                | ModuleData::SupplyCenterProductionExitUpdate(_)
                | ModuleData::FlightDeckBehavior(_)
                | ModuleData::ParkingPlaceBehavior(_)
                | ModuleData::QueueProductionExitUpdate(_),
            ) => return false,
            _ => {}
        }
    }
    false
}

/// `setOverrideDestination`: instead of floating straight down, it will
/// nail this spot.
pub(crate) fn set_override_destination(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    dest: [f32; 3],
) {
    state(list, object, module).landing_override = Some(dest);
}

/// `ParachuteContain::update`, unless held. It starts counting its fall
/// where it is first let go, far enough up to open; having fallen far
/// enough, it opens and heads for its override or any clear place near.
/// Unopened or empty, it and its rider collide with nothing. Its locomotor
/// set is by its opening; open, it sways, and the rider goes where it goes.
/// It lands on bridges, and dies early without a rider or in the water.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &ParachuteContainModuleData,
) -> io::Result<u32> {
    // `OpenContain::update` first: with no doors or wanters, only its
    // `monitorConditionChanges` matters, which on a change of the art
    // redeploys the rider before it is positioned below.
    let condition = crate::art::model_condition(list, ctx, object)?;
    if condition != state(list, object, module).condition_state {
        redeploy_occupants(list, ctx, object, module)?;
        state(list, object, module).condition_state = condition;
    }
    let held = 1 << DISABLED_HELD;
    if list.objects[object].disabled_mask & held != 0 {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let rider = state(list, object, module).rider;
    let ai = ai_module(list, object);
    let [x, y, z] = list.objects[object].position;
    if state(list, object, module).start_z == NO_START_Z {
        let ground = ground_height(ctx.terrain, x, y);
        let start_z = if z - ground < 2.0 * d.para_open_dist {
            ground + 2.0 * d.para_open_dist
        } else {
            z
        };
        state(list, object, module).start_z = start_z;
    }
    if !state(list, object, module).opened
        && (state(list, object, module).start_z - z).abs() >= d.para_open_dist
    {
        let p = state(list, object, module);
        p.opened = true;
        p.need_to_update_para_bones = true;
        if rider.is_some() {
            p.need_to_update_rider_bones = true;
        }
        let landing = p.landing_override;
        clear_and_set_conditions(list, object, "FREEFALL", "PARACHUTING");
        if let Some(rider) = rider {
            clear_and_set_conditions(list, rider, "FREEFALL", "PARACHUTING");
            // `m_parachuteOpenSound` on the rider, a client-only event.
            if !d.parachute_open_sound.is_empty() {
                let id = list.objects[rider].id;
                list.fx_events.push(crate::fx_events::FxEvent::Sound {
                    event: d.parachute_open_sound.clone(),
                    object: Some(id),
                    position: None,
                    player: None,
                });
            }
        }
        if let Some(ai) = ai {
            let target = if let Some(landing) = landing {
                let s = crate::ai::ai_mut(list, object, ai);
                if let Some(current) = s.current_locomotor {
                    s.locomotor_set.locomotors[current].flags |= ULTRA_ACCURATE;
                }
                landing
            } else {
                let at = [x, y, z];
                crate::build_assistant::find_position_around(list, ctx, at, 100.0, 1e10, None)?
                    .unwrap_or(at)
            };
            crate::ai::moving::ai_move_to_position(
                list,
                ctx,
                object,
                ai,
                target,
                CommandSource::Ai,
            )?;
        }
    } else if !state(list, object, module).opened {
        if let Some(rider) = rider {
            clear_and_set_conditions(list, rider, "PARACHUTING", "FREEFALL");
        }
    }
    let opened = state(list, object, module).opened;
    let no_collide = !opened || state(list, object, module).rider.is_none();
    let chutes = [Some(object), rider];
    for o in chutes.into_iter().flatten() {
        if no_collide {
            list.objects[o].status |= OBJECT_STATUS_NO_COLLISIONS;
        } else {
            list.objects[o].status &= !OBJECT_STATUS_NO_COLLISIONS;
        }
    }
    if let Some(ai) = ai.filter(|_| !list.objects[object].effectively_dead) {
        let set = if opened { "SET_NORMAL" } else { "SET_FREEFALL" };
        let set = LOCOMOTOR_SET_NAMES
            .iter()
            .position(|&n| n == set)
            .expect("a locomotor set");
        crate::spawn::choose_locomotor_set(list, ctx, object, ai, set);
        let s = crate::ai::ai_mut(list, object, ai);
        if let Some(current) = s.current_locomotor {
            if opened {
                let override_set = state(list, object, module).landing_override.is_some();
                let s = crate::ai::ai_mut(list, object, ai);
                let locomotor = &mut s.locomotor_set.locomotors[current];
                if override_set {
                    locomotor.close_enough_dist = 10.0;
                    locomotor.flags &= !IS_CLOSE_ENOUGH_DIST_3D;
                }
                let key = locomotor.template;
                let template = ctx
                    .locomotors
                    .templates
                    .get(&key)
                    .expect("a locomotor's template");
                let altitude_damping = match state(list, object, module).rider {
                    // `getHeightAboveTerrain`: the rider's cached height
                    // above its own layer.
                    Some(rider) => {
                        if crate::ai::height_above_terrain(list, ctx, rider)? <= 20.0 {
                            d.low_altitude_damping
                        } else {
                            0.0
                        }
                    }
                    None => 0.0,
                };
                let p = state(list, object, module);
                p.pitch_rate += (-template.pitch_stiffness * p.pitch)
                    + (-(template.pitch_damping + altitude_damping) * p.pitch_rate);
                p.roll_rate += (-template.roll_stiffness * p.roll)
                    + (-(template.roll_damping + altitude_damping) * p.roll_rate);
                p.pitch += p.pitch_rate;
                p.roll += p.roll_rate;
            }
            update_bone_positions(list, ctx, object, module)?;
            if let Some(rider) = state(list, object, module).rider {
                position_rider(list, ctx, object, module, rider)?;
            }
        }
    }
    let pos = list.objects[object].position;
    let layer = crate::ai::highest_layer_for_destination(list, ctx, pos)?;
    set_layer(list, ctx, object, layer)?;
    let rider = state(list, object, module).rider;
    if let Some(rider) = rider {
        set_layer(list, ctx, rider, layer)?;
    }
    if rider.is_none() {
        crate::death::kill(list, ctx, object)?;
    }
    let water = match ctx.terrain {
        Some(terrain) => terrain.water_height(pos[0], pos[1])?,
        None => None,
    };
    let underwater = water.filter(|&w| ground_height(ctx.terrain, pos[0], pos[1]) < w);
    if !list.objects[object].effectively_dead
        && list.objects[object].layer == LAYER_GROUND
        && underwater.is_some_and(|w| pos[2] - w < d.kill_when_landing_in_water_slop)
    {
        crate::death::kill(list, ctx, object)?;
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `ParachuteContain::onDie`: airborne, the rider falls screaming to his
/// death, after some damage just for losing his chute; then `OpenContain`'s,
/// which puts out any left.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &ParachuteContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    let mut rider = state(list, object, module).rider;
    if crate::ai::chase::is_significantly_above_terrain(list, ctx, object) {
        if let Some(them) = rider.take() {
            remove_from_contain(list, ctx, object, module, d, them)?;
            if d.free_fall_damage_percent > 0.0 {
                let damage = DamageInfo {
                    damage_type: DAMAGE_TYPE_NAMES
                        .iter()
                        .position(|&n| n == "FALLING")
                        .expect("the falling damage type"),
                    death_type: DEATH_NAMES
                        .iter()
                        .position(|&n| n == "SPLATTED")
                        .expect("the splatted death type"),
                    source: info.source,
                    amount: body::max_health(&list.objects[them]) * d.free_fall_damage_percent,
                    kill: false,
                    status_type: 0,
                };
                body::attempt_damage(list, ctx, them, &damage)?;
            }
            if let Some(p) = physics_module(list, ctx, them) {
                if let ModuleState::Physics(physics) = &mut list.objects[them].modules[p].state {
                    physics.flags |= ALLOW_TO_FALL | IS_IN_FREEFALL;
                }
                // `applyForce` with a zero force, as the original forces the
                // falling rider's physics to wake up.
                apply_force(list, ctx, them, p, [0.0; 3]);
            }
        }
    }
    if crate::death::is_die_applicable(list, object, &d.open.die_mux, info) {
        if let Some(them) = rider {
            remove_from_contain(list, ctx, object, module, d, them)?;
        }
    }
    Ok(())
}

/// `ParachuteContain::onCollide` with the ground: unless it is still in
/// its plane, the rider is let go, and it dies, so that its slow death will
/// trigger.
pub(crate) fn on_collide_ground(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if list.objects[object].contained_by.is_some() {
        return Ok(());
    }
    let Some((module, d)) = parachute_module(list, ctx, object) else {
        unreachable!("a ParachuteContain module");
    };
    if let Some(rider) = state(list, object, module).rider {
        remove_from_contain(list, ctx, object, module, d, rider)?;
    }
    crate::death::kill(list, ctx, object)
}
