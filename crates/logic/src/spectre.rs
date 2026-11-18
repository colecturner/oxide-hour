// Based on EA's SpectreGunshipUpdate.cpp and SpectreGunshipDeploymentUpdate.cpp
// and SpecialPowerUpdateModule.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `SpectreGunshipDeploymentUpdate`: a command center spends its spectre
//! gunship power to make the gunship at the map edge and fire the gunship's
//! own copy of the power. `SpectreGunshipUpdate`: the gunship's insertion
//! arc, its orbit, its gattling's strafe and the howitzer barrage that
//! follows, and its departure. The radius decals, the door and afterburner
//! model conditions and the smoke particle systems are the client's, and
//! the afterburner and howitzer sounds are noted for it; the logic state,
//! the AI goals and orders, the disabledness and the howitzer shots are
//! here.

use crate::ai::moving::ai_move_to_position;
use crate::art::condition_bit;
use crate::contain::add_entering;
use crate::destroy::destroy_object;
use crate::locomotor::{ALLOW_INVALID_POSITION, ULTRA_ACCURATE};
use crate::module::{CommandSource, ModuleState, LOCOMOTORSET_NORMAL, LOCOMOTORSET_PANIC};
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::objects_near_to_far_by_sphere;
use crate::pathfind::ai_module;
use crate::player::{PlayerType, Relationship};
use crate::properties::{clear_disabled, set_disabled};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{
    ModuleData, SpectreGunshipDeploymentUpdateModuleData, SpectreGunshipUpdateModuleData,
};
use iron_dunes_data::science::{ScienceType, SCIENCE_INVALID};
use iron_dunes_map::map_object::MAP_XY_FACTOR;
use std::io;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `DISABLED_PARALYZED`, the fifth entry of `DISABLED_NAMES`.
const DISABLED_PARALYZED: usize = 4;
/// `COMMAND_FIRED_BY_SCRIPT`.
pub(crate) const COMMAND_FIRED_BY_SCRIPT: u32 = 1 << 18;
/// `ORBIT_INSERTION_SLOPE_MAX` and `ORBIT_INSERTION_SLOPE_MIN`.
const ORBIT_INSERTION_SLOPE_MAX: f32 = 0.8;
const ORBIT_INSERTION_SLOPE_MIN: f32 = 0.5;
/// `LOTS_OF_SHOTS`.
const LOTS_OF_SHOTS: i32 = 9999;
/// `GunshipCreateLocType`: `TheGunshipCreateLocTypeNames`.
const CREATE_AT_EDGE_NEAR_SOURCE: usize = 0;
const CREATE_AT_EDGE_FARTHEST_FROM_SOURCE: usize = 1;
const CREATE_AT_EDGE_NEAR_TARGET: usize = 2;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message.to_owned())
}

/// `GunshipStatus`, in the original's order: `m_status <
/// GUNSHIP_STATUS_DEPARTING` is "active".
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum GunshipStatus {
    Inserting,
    Orbiting,
    Departing,
    #[default]
    Idle,
}

/// `SpectreGunshipDeploymentUpdate`'s logic state (the rest of the class is
/// the inherited update module's).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Deployment {
    /// The object's special power module for the template.
    pub special_power_module: Option<usize>,
    /// `m_gunshipID`.
    pub gunship_id: ObjectId,
}

/// `SpectreGunshipUpdate`'s logic state. The decals and sounds are the
/// client's.
#[derive(Debug, Clone, PartialEq)]
pub struct Gunship {
    /// The object's special power module for the template.
    pub special_power_module: Option<usize>,
    pub status: GunshipStatus,
    pub initial_target_position: [f32; 3],
    pub override_target_destination: [f32; 3],
    pub satellite_position: [f32; 3],
    pub gattling_target_position: [f32; 3],
    pub position_to_shoot_at: [f32; 3],
    pub orbit_escape_frame: u32,
    pub ok_to_fire_howitzer_counter: u32,
    pub gattling_id: ObjectId,
}

impl Default for Gunship {
    fn default() -> Self {
        Self {
            special_power_module: None,
            status: GunshipStatus::Idle,
            initial_target_position: [0.0; 3],
            override_target_destination: [0.0; 3],
            satellite_position: [0.0; 3],
            gattling_target_position: [0.0; 3],
            position_to_shoot_at: [0.0; 3],
            orbit_escape_frame: 0,
            ok_to_fire_howitzer_counter: 0,
            gattling_id: INVALID_ID,
        }
    }
}

fn deployment(list: &ObjectList, object: usize, module: usize) -> &Deployment {
    match &list.objects[object].modules[module].state {
        ModuleState::SpectreDeployment(state) => state,
        _ => unreachable!("a SpectreGunshipDeploymentUpdate"),
    }
}

fn deployment_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut Deployment {
    match &mut list.objects[object].modules[module].state {
        ModuleState::SpectreDeployment(state) => state,
        _ => unreachable!("a SpectreGunshipDeploymentUpdate"),
    }
}

fn gunship(list: &ObjectList, object: usize, module: usize) -> &Gunship {
    match &list.objects[object].modules[module].state {
        ModuleState::Spectre(state) => state,
        _ => unreachable!("a SpectreGunshipUpdate"),
    }
}

fn gunship_mut(list: &mut ObjectList, object: usize, module: usize) -> &mut Gunship {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Spectre(state) => state,
        _ => unreachable!("a SpectreGunshipUpdate"),
    }
}

/// `Object::getSpecialPowerModule(template)`: the first special power
/// module whose power has the name.
fn find_power_module(list: &ObjectList, object: usize, power: &[u8]) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(&m.state, ModuleState::SpecialPower(t) if t.power == power))
}

/// Whether the module's cached special power module is the requested
/// power. The original dereferences the cached module unconditionally; a
/// module whose template the INI never gave one is invalid data, so the
/// port declines the intent rather than panicking.
fn is_module_for_power(
    list: &ObjectList,
    object: usize,
    cached: Option<usize>,
    power: &[u8],
) -> bool {
    cached.is_some_and(|module| {
        matches!(
            &list.objects[object].modules[module].state,
            ModuleState::SpecialPower(timer) if timer.power == power
        )
    })
}

/// `SpecialPowerModule::setReadyFrame`, as the scripted branches call it.
fn set_ready_frame(list: &mut ObjectList, object: usize, power: &[u8], frame: u32) {
    if let Some(timer) = list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        })
    {
        timer.available_on_frame = frame;
        timer.paused_on_frame = frame;
    }
}

/// `SpectreGunshipDeploymentUpdate::onObjectCreated`.
pub(crate) fn deployment_on_object_created(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &SpectreGunshipDeploymentUpdateModuleData,
) -> io::Result<()> {
    let Some(power) = data.special_power.as_deref() else {
        // The original DEBUG_CRASHes and leaves the module null; a later
        // intent then dereferences it.
        return Ok(());
    };
    if let Some(found) = find_power_module(list, object, power) {
        deployment_mut(list, object, module).special_power_module = Some(found);
    }
    Ok(())
}

/// `SpectreGunshipUpdate::onObjectCreated`: cache the special power module
/// and start the satellite at the gunsship's creation position. The
/// original returns before either when the INI names no template.
pub(crate) fn gunship_on_object_created(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &SpectreGunshipUpdateModuleData,
) -> io::Result<()> {
    let Some(power) = data.special_power.as_deref() else {
        return Ok(());
    };
    let position = list.objects[object].position;
    let found = find_power_module(list, object, power);
    let state = gunship_mut(list, object, module);
    if let Some(found) = found {
        state.special_power_module = Some(found);
    }
    // The named template is what gates the satellite; a missing module is
    // only cached as null, as upstream leaves it.
    state.satellite_position = position;
    Ok(())
}

/// `chooseLocomotorSet` of the object's AI module.
fn choose_set(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    set: usize,
) {
    let [x, y, _] = list.objects[object].position;
    let surfaces = list
        .pathfinder
        .valid_surfaces_at(list.objects[object].layer, x, y);
    let now = ctx.frame;
    let Some(data) = module_data(list, ctx, object, module).and_then(ModuleData::ai_update) else {
        return;
    };
    if let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state {
        let changed = ai.choose_locomotor_set_noting_change(
            data,
            set,
            ctx.locomotors,
            now,
            ctx.random,
            surfaces,
        );
        if changed == Some(true) {
            list.recompute_group_speed_of(object);
        }
    }
}

/// The AI's current locomotor's `getPreferredHeight`, as the deployment
/// reads it to place the gunship. A gunship without an AI locomotor is
/// invalid data (the original dereferences null).
fn preferred_height(list: &ObjectList, object: usize) -> io::Result<f32> {
    let Some(module) = ai_module(list, object) else {
        return Err(unsupported(
            "SpectreGunshipDeploymentUpdate's gunship has no AI module",
        ));
    };
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let Some(current) = ai.current_locomotor else {
        return Err(unsupported(
            "SpectreGunshipDeploymentUpdate's gunship has no current locomotor",
        ));
    };
    Ok(ai.locomotor_set.locomotors[current].preferred_height)
}

/// `SpectreGunshipDeploymentUpdate::initiateIntentToDoSpecialPower`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn deployment_initiate_intent(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpectreGunshipDeploymentUpdateModuleData,
    power: &[u8],
    target_pos: Option<[f32; 3]>,
    command_options: u32,
) -> io::Result<bool> {
    if !is_module_for_power(
        list,
        object,
        deployment(list, object, module).special_power_module,
        power,
    ) {
        return Ok(false);
    }
    // The original dereferences `targetPos` unconditionally.
    let Some(initial) = target_pos else {
        return Err(unsupported(
            "SpectreGunshipDeploymentUpdate's location-less power use (the original reads a null target position)",
        ));
    };
    let now = ctx.frame;
    if command_options & COMMAND_FIRED_BY_SCRIPT != 0 {
        set_ready_frame(list, object, power, now);
    }
    // An old gunship is disowned, not destroyed: the original leaves the
    // commented-out `disengageAndDepartAO` in place.
    if list
        .find(deployment(list, object, module).gunship_id)
        .is_some()
    {
        deployment_mut(list, object, module).gunship_id = INVALID_ID;
    }
    let template = ctx.things.find_index(&data.gunship_template_name);
    if let Some(template) = template {
        let team = list.objects[object].team;
        let gunship = new_object(list, ctx, template, Some(team), 0)?;
        list.objects[gunship].producer = list.objects[object].id;

        let source = list.objects[object].position;
        let creation = match data.create_loc {
            CREATE_AT_EDGE_NEAR_SOURCE => crate::ocl::find_closest_edge_point(list, ctx, source),
            CREATE_AT_EDGE_FARTHEST_FROM_SOURCE => {
                crate::special_power::find_farthest_edge_point(list, ctx, source)
            }
            CREATE_AT_EDGE_NEAR_TARGET => crate::ocl::find_closest_edge_point(list, ctx, initial),
            _ => crate::special_power::find_farthest_edge_point(list, ctx, initial),
        };
        // Push the creation point beyond the edge so the hover-and-
        // accelerate behaviour is never seen, as the original does.
        let mut delta = [
            initial[0] - creation[0],
            initial[1] - creation[1],
            initial[2] - creation[2],
        ];
        let distance = length(delta);
        normalize(&mut delta);
        delta[0] *= distance + data.gunship_orbit_radius;
        delta[1] *= distance + data.gunship_orbit_radius;
        let mut creation = creation;
        creation[0] = initial[0] - delta[0];
        creation[1] = initial[1] - delta[1];
        creation[2] = preferred_height(list, gunship)?;
        set_position(list, ctx, gunship, creation)?;

        let orientation = iron_dunes_core::fast_math::x87_atan2(
            initial[1] - creation[1],
            initial[0] - creation[0],
        );
        set_orientation(list, ctx, gunship, orientation)?;

        deployment_mut(list, object, module).gunship_id = list.objects[gunship].id;

        // Fire the gunship's own copy of the power: mark it triggered,
        // then do the power at the initial target.
        crate::special_power::mark_triggered_at(list, ctx, gunship, power, Some(initial))?;
        crate::special_power::do_special_power_at_location_with_options(
            list,
            ctx,
            gunship,
            power,
            initial,
            command_options,
        )?;
        // Make the gunship selected for the command centre's controller.
        // `selectObject` builds and destroys a temporary AI group, which
        // takes a group id, and replaces that player's selection
        // (`SpectreGunshipDeploymentUpdate.cpp:245`).
        let player = controlling_player(list, ctx, object);
        crate::dispatch::selection::select_object(list, ctx, gunship, true, player);
    }
    crate::special_power::mark_triggered_at(list, ctx, object, power, Some(initial))?;
    Ok(true)
}

/// `SpectreGunshipDeploymentUpdate::update`.
pub(crate) fn deployment_update(list: &ObjectList, object: usize) -> io::Result<u32> {
    let o = &list.objects[object];
    if o.status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNDER_CONSTRUCTION) != 0 || o.effectively_dead
    {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `Coord3D::length` as retail inlines it in the gunship updates
/// (VAs 0x69e493, 0x69eb83, 0x69ebd0, 0x69f562): the squares summed
/// `z*z + y*y` before `x*x`, each partial sum rounded to 24 bits.
fn length(v: [f32; 3]) -> f32 {
    ((v[2] * v[2] + v[1] * v[1]) + v[0] * v[0]).sqrt()
}

/// `Coord3D::normalize` of a vector over its [`length`], leaving a zero
/// vector zero.
fn normalize(v: &mut [f32; 3]) {
    let len = length(*v);
    if len > 0.0 {
        v[0] /= len;
        v[1] /= len;
        v[2] /= len;
    }
}

/// `SpectreGunshipUpdate::initiateIntentToDoSpecialPower`.
#[allow(clippy::too_many_arguments)]
pub fn gunship_initiate_intent(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpectreGunshipUpdateModuleData,
    power: &[u8],
    target_pos: Option<[f32; 3]>,
    command_options: u32,
) -> io::Result<bool> {
    if !is_module_for_power(
        list,
        object,
        gunship(list, object, module).special_power_module,
        power,
    ) {
        return Ok(false);
    }
    // The original dereferences `targetPos` unconditionally.
    let Some(initial) = target_pos else {
        return Err(unsupported(
            "SpectreGunshipUpdate's location-less power use (the original reads a null target position)",
        ));
    };
    let now = ctx.frame;
    if command_options & COMMAND_FIRED_BY_SCRIPT == 0 {
        let state = gunship_mut(list, object, module);
        state.initial_target_position = initial;
        state.override_target_destination = initial;
        state.gattling_target_position = initial;
    } else {
        set_ready_frame(list, object, power, now);
        let state = gunship_mut(list, object, module);
        state.initial_target_position = initial;
        state.status = GunshipStatus::Inserting;
    }

    if let Some(ai) = ai_module(list, object) {
        // `setAllowInvalidPosition(TRUE)` and `setUltraAccurate(TRUE)` on
        // the locomotor the PANIC set chose.
        choose_set(list, ctx, object, ai, LOCOMOTORSET_PANIC);
        crate::ai::jet::set_locomotor_flags(
            list,
            object,
            ai,
            ALLOW_INVALID_POSITION | ULTRA_ACCURATE,
            0,
        );
    }
    {
        let conditions = &mut list.objects[object].module_conditions;
        *conditions =
            (*conditions & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
    }
    enable_afterburners(list, ctx, object, true);
    gunship_mut(list, object, module).status = GunshipStatus::Inserting;

    // Hold the gunners' fire until orbit insertion.
    let contain = contain_module(list, ctx, object);
    if contain.is_some() {
        let old = gunship(list, object, module).gattling_id;
        if list.find(old).is_some() {
            gunship_mut(list, object, module).gattling_id = INVALID_ID;
        }
        // A `GattlingTemplateName` that does not resolve makes no
        // gattling; the original guards the creation with
        // `if (gattlingTemplate)` and still marks the power.
        if let Some(template) = ctx.things.find_index(&data.gattling_template_name) {
            let team = list.objects[object].team;
            let gattling = new_object(list, ctx, template, Some(team), 0)?;
            add_entering(list, ctx, object, gattling)?;
            gunship_mut(list, object, module).gattling_id = list.objects[gattling].id;
            if let Some(gattling) = list.find(gunship(list, object, module).gattling_id) {
                set_disabled(list, gattling, DISABLED_PARALYZED, ctx);
            }
        }
    }

    // The attack-area and targeting-reticle decals are the client's.

    crate::special_power::mark_triggered_at(
        list,
        ctx,
        object,
        power,
        Some(gunship(list, object, module).initial_target_position),
    )?;
    Ok(true)
}

/// `Object::getContain`: the first behavior module named as a container.
fn contain_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    let o = &list.objects[object];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    o.modules.iter().enumerate().find_map(|(module, m)| {
        let crate::module::ModuleKind::Behavior(i) = m.kind else {
            return None;
        };
        nuggets[i].name.ends_with(b"Contain").then_some(module)
    })
}

/// `SpectreGunshipUpdate::friend_enableAfterburners`: the model condition
/// and (for the client) the `Afterburner` per-unit sound.
fn enable_afterburners(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, on: bool) {
    crate::ai::jet::afterburner_sound(list, ctx, object, on);
    let bit = condition_bit("JETAFTERBURNER");
    let conditions = &mut list.objects[object].module_conditions;
    if on {
        *conditions |= bit;
    } else {
        *conditions &= !bit;
    }
}

/// `SpectreGunshipUpdate::isPowerCurrentlyInUse`: always false.
pub fn is_power_currently_in_use() -> bool {
    false
}

/// `SpectreGunshipUpdate::isActive`: `m_status < GUNSHIP_STATUS_DEPARTING`.
pub fn is_active(list: &ObjectList, object: usize, module: usize) -> bool {
    gunship(list, object, module).status < GunshipStatus::Departing
}

/// `SpectreGunshipUpdate::doesSpecialPowerHaveOverridableDestinationActive`.
pub fn does_special_power_have_overridable_destination_active(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> bool {
    gunship(list, object, module).status < GunshipStatus::Departing
}

/// `SpectreGunshipUpdate::doesSpecialPowerHaveOverridableDestination`:
/// true even when the destination is not active.
pub fn does_special_power_have_overridable_destination() -> bool {
    true
}

/// `AIGroup::groupOverrideSpecialPowerDestination` for one gunship: the
/// power's destination must be active before the module takes the
/// location. The local player's VoiceAttack is the client's.
pub fn retarget_manual_destination(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
    loc: [f32; 3],
) -> io::Result<bool> {
    let module = (0..list.objects[object].modules.len()).find(|&module| {
        module_data(list, ctx, object, module).is_some_and(|data| {
            matches!(
                data,
                ModuleData::SpectreGunshipUpdate(d)
                    if d.special_power.as_deref() == Some(power)
            )
        })
    });
    let Some(module) = module else {
        return Ok(false);
    };
    if list.objects[object].disabled_mask != 0
        || gunship(list, object, module).status >= GunshipStatus::Departing
    {
        return Ok(false);
    }
    set_overridable_destination(list, object, module, loc);
    Ok(true)
}

/// `SpectreGunshipUpdate::setSpecialPowerOverridableDestination`. The
/// local player's VoiceAttack is the client's.
pub fn set_overridable_destination(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    loc: [f32; 3],
) {
    if list.objects[object].disabled_mask != 0 {
        return;
    }
    gunship_mut(list, object, module).override_target_destination = loc;
}

/// `SpectreGunshipUpdate::isFairDistanceFromShip`: more than three
/// quarters of the orbit radius away, across the ground.
fn is_fair_distance(list: &ObjectList, object: usize, target: usize, orbit_radius: f32) -> bool {
    let ship = list.objects[object].position;
    let target = list.objects[target].position;
    let dx = ship[0] - target[0];
    let dy = ship[1] - target[1];
    (dx * dx + dy * dy).sqrt() > orbit_radius * 0.75
}

/// `SpectreGunshipUpdate::cleanUp`: the decals are the client's; the
/// gattling is destroyed and its ID is not reset, as the original leaves
/// it.
fn clean_up(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let id = gunship(list, object, module).gattling_id;
    if let Some(gattling) = list.find(id) {
        destroy_object(list, ctx, gattling)?;
    }
    Ok(())
}

/// `SpectreGunshipUpdate::disengageAndDepartAO`: head off the map in the
/// direction the gunship faces, hold the gattling, afterburn, open the
/// door and clean up.
fn disengage_and_depart(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    if let Some(ai) = ai_module(list, object) {
        let mut exit = crate::ai::deliver::unit_direction_3d(list, object);
        let map_size = 99_999.0;
        let position = list.objects[object].position;
        exit[0] = exit[0] * map_size + position[0];
        exit[1] = exit[1] * map_size + position[1];
        exit[2] += position[2];
        ai_move_to_position(list, ctx, object, ai, exit, CommandSource::Ai)?;
    }
    let id = gunship(list, object, module).gattling_id;
    if let Some(gattling) = list.find(id) {
        set_disabled(list, gattling, DISABLED_PARALYZED, ctx);
    }
    if let Some(ai) = ai_module(list, object) {
        choose_set(list, ctx, object, ai, LOCOMOTORSET_PANIC);
        crate::ai::jet::set_locomotor_flags(
            list,
            object,
            ai,
            ALLOW_INVALID_POSITION | ULTRA_ACCURATE,
            0,
        );
    }
    {
        let conditions = &mut list.objects[object].module_conditions;
        *conditions =
            (*conditions & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
    }
    enable_afterburners(list, ctx, object, true);
    clean_up(list, ctx, object, module)
}

/// `SpectreGunshipUpdate::isPointOffMap`: outside
/// `W3DTerrainLogic::getExtentIncludingBorder`, strictly. Without terrain
/// the extent is the point, as the port's other off-map tests.
fn is_point_off_map(ctx: &NewObjectContext<'_>, pos: [f32; 3]) -> bool {
    let Some(map) = ctx.terrain.map(|t| &t.height_map) else {
        return false;
    };
    let border = map.border_size as f32 * MAP_XY_FACTOR;
    let lo = [-border, -border];
    let hi = [
        map.width as f32 * MAP_XY_FACTOR - border,
        map.height as f32 * MAP_XY_FACTOR - border,
    ];
    !(lo[0] < pos[0] && pos[0] < hi[0] && lo[1] < pos[1] && pos[1] < hi[1])
}

/// `SpectreGunshipUpdate::update`: the insertion arc and satellite goal,
/// the override clamp, the orbit's target scan, gattling orders, howitzer
/// barrage and strafe, then the departure and its cleanup. The decals,
/// sounds and smoke are the client's.
pub(crate) fn gunship_update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpectreGunshipUpdateModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let now = ctx.frame;
    let ai = ai_module(list, object);

    if matches!(
        gunship(list, object, module).status,
        GunshipStatus::Inserting | GunshipStatus::Orbiting
    ) {
        // Perigee is the point in the orbital arc nearest the satellite
        // being captured; apogee is the anti-clockwise point farthest
        // from the perigee line; the declination intersects them at the
        // insertion slope.
        let initial = gunship(list, object, module).initial_target_position;
        let position = list.objects[object].position;
        let mut perigee = [position[0] - initial[0], position[1] - initial[1], 0.0];
        let distance_to_target = (perigee[0] * perigee[0] + perigee[1] * perigee[1]).sqrt();
        normalize(&mut perigee);
        let apogee = [-perigee[1], perigee[0], 0.0];
        let n1 = ORBIT_INSERTION_SLOPE_MAX
            .min(ORBIT_INSERTION_SLOPE_MIN.max(data.orbit_insertion_slope));
        let n2 = 1.0 - n1;
        let mut declination = [
            perigee[0] * n1 + apogee[0] * n2,
            perigee[1] * n1 + apogee[1] * n2,
            0.0,
        ];
        let orbital_radius = data.gunship_orbit_radius;
        declination[0] *= orbital_radius;
        declination[1] *= orbital_radius;
        let satellite = [
            initial[0] + declination[0],
            initial[1] + declination[1],
            0.0,
        ];
        let satellite = [
            satellite[0],
            satellite[1],
            gunship(list, object, module).satellite_position[2],
        ];
        gunship_mut(list, object, module).satellite_position = satellite;
        if let Some(ai) = ai {
            ai_move_to_position(list, ctx, object, ai, satellite, CommandSource::Ai)?;
        }

        // Constrain the override to the attack ring.
        let constraint_radius = data.attack_area_radius - data.targeting_reticle_radius;
        let override_target = gunship(list, object, module).override_target_destination;
        let mut delta = [
            initial[0] - override_target[0],
            initial[1] - override_target[1],
            initial[2] - override_target[2],
        ];
        if length(delta) > constraint_radius {
            normalize(&mut delta);
            delta[0] *= constraint_radius;
            delta[1] *= constraint_radius;
            let state = gunship_mut(list, object, module);
            state.override_target_destination[0] = initial[0] - delta[0];
            state.override_target_destination[1] = initial[1] - delta[1];
        }

        if gunship(list, object, module).status == GunshipStatus::Inserting
            && distance_to_target < orbital_radius
        {
            gunship_mut(list, object, module).status = GunshipStatus::Orbiting;
            gunship_mut(list, object, module).orbit_escape_frame =
                now.wrapping_add(data.orbit_frames);
            if let Some(gattling) = list.find(gunship(list, object, module).gattling_id) {
                clear_disabled(list, gattling, DISABLED_PARALYZED, ctx);
            }
            if let Some(ai) = ai_module(list, object) {
                choose_set(list, ctx, object, ai, LOCOMOTORSET_NORMAL);
                crate::ai::jet::set_locomotor_flags(
                    list,
                    object,
                    ai,
                    ALLOW_INVALID_POSITION | ULTRA_ACCURATE,
                    0,
                );
            }
            {
                let conditions = &mut list.objects[object].module_conditions;
                *conditions = (*conditions & !condition_bit("DOOR_1_CLOSING"))
                    | condition_bit("DOOR_1_OPENING");
            }
            enable_afterburners(list, ctx, object, false);
        }
    }

    if gunship(list, object, module).status == GunshipStatus::Orbiting {
        if now >= gunship(list, object, module).orbit_escape_frame {
            clean_up(list, ctx, object, module)?;
            gunship_mut(list, object, module).status = GunshipStatus::Departing;
            // Cease fire, return to base.
            disengage_and_depart(list, ctx, object, module)?;
        } else {
            if data.howitzer_firing_rate == 0 {
                return Err(unsupported(
                    "SpectreGunshipUpdate's zero HowitzerFiringRate (the original divides by zero)",
                ));
            }
            if now.is_multiple_of(data.howitzer_firing_rate) {
                gunship_mut(list, object, module).position_to_shoot_at =
                    gunship(list, object, module).override_target_destination;
                let override_target = gunship(list, object, module).override_target_destination;
                let mut valid_target = None;
                let candidates = objects_near_to_far_by_sphere(
                    list,
                    override_target,
                    data.targeting_reticle_radius,
                    |other| filters_allow(list, ctx, object, other),
                )?;
                for candidate in candidates {
                    if is_fair_distance(list, object, candidate, data.gunship_orbit_radius) {
                        valid_target = Some(candidate);
                        break;
                    }
                }
                // The wide-range auto-acquire is disabled for human
                // players, so the spectre needs babysitting.
                let player = controlling_player(list, ctx, object);
                if ctx.players.players[player].player_type != PlayerType::Human
                    && valid_target.is_none()
                {
                    let initial = gunship(list, object, module).initial_target_position;
                    let candidates = objects_near_to_far_by_sphere(
                        list,
                        initial,
                        data.attack_area_radius,
                        |other| filters_allow(list, ctx, object, other),
                    )?;
                    for candidate in candidates {
                        if is_fair_distance(list, object, candidate, data.gunship_orbit_radius) {
                            valid_target = Some(candidate);
                            let position = list.objects[candidate].position;
                            gunship_mut(list, object, module).position_to_shoot_at = position;
                            break;
                        }
                    }
                }
                if let Some(gattling) = list.find(gunship(list, object, module).gattling_id) {
                    if let Some(ai) = ai_module(list, gattling) {
                        if let Some(target) = valid_target {
                            crate::ai::attack::ai_attack_object_with_max_shots(
                                list,
                                ctx,
                                gattling,
                                ai,
                                target,
                                LOTS_OF_SHOTS,
                                CommandSource::Ai,
                            )?;
                        } else {
                            let position = gunship(list, object, module).gattling_target_position;
                            crate::ai::chase::ai_attack_position(
                                list,
                                ctx,
                                gattling,
                                ai,
                                position,
                                LOTS_OF_SHOTS,
                                CommandSource::Ai,
                            )?;
                        }
                    }
                }
                // Follow the gattling's aim with the howitzer once it has
                // plinked the target long enough.
                if gunship(list, object, module).ok_to_fire_howitzer_counter
                    > data.howitzer_follow_lag
                {
                    if let Some(weapon) = data.howitzer_weapon.and_then(|key| ctx.weapons.get(key))
                    {
                        let offsets = data.random_offset_for_howitzer;
                        let gattling_target =
                            gunship(list, object, module).gattling_target_position;
                        let x = gattling_target[0]
                            + ctx.random.inclusive_i32(-(offsets as i32), offsets as i32) as f32;
                        let y = gattling_target[1]
                            + ctx.random.inclusive_i32(-(offsets as i32), offsets as i32) as f32;
                        let position = [x, y, gattling_target[2]];
                        crate::weapon::fire_temp_weapon_at_position(
                            list, ctx, object, weapon, position,
                        )?;
                        // `m_howitzerFireSound`, for the client.
                        let thing = &ctx.things.templates[list.objects[object].template];
                        if let Some(event) = thing
                            .per_unit_sounds
                            .get(&b"HowitzerFire"[..])
                            .filter(|e| !e.is_empty())
                        {
                            let id = list.objects[object].id;
                            list.fx_events.push(crate::fx_events::FxEvent::Sound {
                                event: event.clone(),
                                object: Some(id),
                                position: None,
                                player: None,
                            });
                        }
                    }
                }
            }

            // Gattling targeting: wind the gun toward the next good spot.
            // The original also needs a resolvable strafe particle system
            // template; the port has no particle-system store and treats a
            // non-empty name as that template. Its smoke and client random
            // draws are the client's.
            let has_strafe_fx = !data.gattling_strafe_fx_particle_system.is_empty();
            let gattling = list.find(gunship(list, object, module).gattling_id);
            if has_strafe_fx
                && gattling.is_some_and(|g| {
                    list.objects[g].status & crate::death::status_bit("IS_FIRING_WEAPON") != 0
                })
            {
                let state = gunship_mut(list, object, module);
                let mut delta = [
                    state.position_to_shoot_at[0] - state.gattling_target_position[0],
                    state.position_to_shoot_at[1] - state.gattling_target_position[1],
                    state.position_to_shoot_at[2] - state.gattling_target_position[2],
                ];
                let dist = length(delta);
                if dist < data.strafing_increment {
                    state.gattling_target_position = state.position_to_shoot_at;
                    state.ok_to_fire_howitzer_counter =
                        state.ok_to_fire_howitzer_counter.wrapping_add(1);
                } else {
                    state.ok_to_fire_howitzer_counter = 0;
                    normalize(&mut delta);
                    delta[0] *= data.strafing_increment;
                    delta[1] *= data.strafing_increment;
                    delta[2] *= data.strafing_increment;
                    let position = &mut state.gattling_target_position;
                    position[0] += delta[0];
                    position[1] += delta[1];
                    position[2] += delta[2];
                }
            }
        }
    } else if gunship(list, object, module).status == GunshipStatus::Departing {
        let position = list.objects[object].position;
        if is_point_off_map(ctx, position) {
            destroy_object(list, ctx, object)?;
            gunship_mut(list, object, module).status = GunshipStatus::Idle;
            clean_up(list, ctx, object, module)?;
        }
    }

    Ok(UPDATE_SLEEP_NONE)
}

/// `PartitionFilterLiveMapEnemies`, `PartitionFilterStealthedAndUndetected`,
/// `PartitionFilterPossibleToAttack(ATTACK_NEW_TARGET, me, CMD_FROM_AI)` and
/// `PartitionFilterFreeOfFog`, in the order the original's filter array asks
/// them.
fn filters_allow(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> io::Result<bool> {
    let (me, them) = (&list.objects[object], &list.objects[other]);
    if them.effectively_dead {
        return Ok(false);
    }
    if them.off_map != me.off_map {
        return Ok(false);
    }
    if crate::contain::relationship(list, ctx, object, other) != Relationship::Enemies {
        return Ok(false);
    }
    if !crate::ai::mood::allow_stealthed_and_undetected(list, ctx, object, other)? {
        return Ok(false);
    }
    if !crate::ai::mood::is_able_to_attack_specific_object(
        list,
        ctx,
        object,
        other,
        CommandSource::Ai,
    )? {
        return Ok(false);
    }
    // `PartitionFilterFreeOfFog` allows only `OBJECTSHROUD_CLEAR`: every
    // cell the object is on clear, so a structure partly in the fog is
    // left out.
    Ok(crate::partition::is_clear_for(list, ctx, object, other))
}

/// `SpecialPowerUpdateModule::doesSpecialPowerUpdatePassScienceTest`.
pub(crate) fn passes_science_test(
    ctx: &NewObjectContext<'_>,
    player: usize,
    science: ScienceType,
) -> bool {
    science == SCIENCE_INVALID || ctx.players.players[player].has_science(science)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn length_adds_x_last_as_retail_inlines_it() {
        let v = [202.55f32, 33.87, 85.38];
        assert_eq!(length(v).to_bits(), 0x435e_675c);
    }
}
