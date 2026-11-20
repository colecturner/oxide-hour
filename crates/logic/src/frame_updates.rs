// Based on EA's EMPUpdate.cpp, GrantStealthBehavior.cpp,
// WeaponBonusUpdate.cpp, OverchargeBehavior.cpp and ProneUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update modules dispatched from [`crate::frame`] whose logic lives
//! here rather than in the module's own port.
use crate::body::{self, DamageInfo};
use crate::contain::relationship;
use crate::module::{Helper, ModuleKind, ModuleState};
use crate::object::{NewObjectContext, ObjectList};
use crate::player::Relationship;
use crate::properties;
use crate::stealth;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::module_data;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    DynamicGeometryInfoUpdateModuleData, EmpUpdateModuleData,
    FirestormDynamicGeometryInfoUpdateModuleData, GrantStealthBehaviorModuleData, ModuleData,
    OverchargeBehaviorModuleData, WeaponBonusUpdateModuleData,
};
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use iron_dunes_data::weapon::WEAPON_BONUS_NAMES;
use std::io;

/// `OBJECT_STATUS_NO_ATTACK`, which going prone sets.
const OBJECT_STATUS_NO_ATTACK: u128 = 1 << 6;

/// `EMPUpdate::update`, without the drawable's scale, tint and color
/// flash: the disable attack at the start-fade frame, and death once the
/// life has run out. Every frame.
pub(crate) fn update_emp(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &EmpUpdateModuleData,
) -> io::Result<u32> {
    properties::update_emp(list, ctx, object, module, data)
}

/// Whether a KindOf mask accepts a template: every required bit set and no
/// forbidden bit, as `isKindOfMulti`.
fn kind_of_multi(
    template: &iron_dunes_data::thing::ThingTemplate,
    required: u128,
    forbidden: u128,
) -> bool {
    template.kind_of & required == required && template.kind_of & forbidden == 0
}

/// `SpyVisionUpdate::update`: the reset-after-disable timers, the
/// deactivation at its frame, a self-powered reactivation and the next
/// sleep. The frame dispatch arm calls this.
pub(crate) fn update_spy_vision(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let data = module_data(list, ctx, object, module)
        .and_then(|data| match data {
            ModuleData::SpyVisionUpdate(d) => Some(d.clone()),
            _ => None,
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "a SpyVisionUpdate without its module data",
            )
        })?;
    Ok(crate::module::spy_vision::update(
        list, ctx, object, module, &data,
    ))
}

/// `GrantStealthBehavior::update`: dead, it sleeps forever. Otherwise the
/// scan radius grows by `RadiusGrowRate`, clamped to `FinalRadius`; every
/// living allied object on the same map status inside that radius that is
/// any of the listed kinds passes `StealthUpdate::receiveGrant` (not
/// itself). At the
/// final radius it destroys itself, as `TheGameLogic->destroyObject`.
pub(crate) fn update_grant_stealth(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &GrantStealthBehaviorModuleData,
) -> io::Result<u32> {
    if list.objects[object].effectively_dead {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let ModuleState::GrantStealth {
        current_scan_radius,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a GrantStealthBehavior");
    };
    let mut radius = current_scan_radius + data.radius_grow_rate;
    let this_is_final_scan = radius >= data.final_radius;
    if this_is_final_scan {
        radius = data.final_radius;
    }
    list.objects[object].modules[module].state = ModuleState::GrantStealth {
        current_scan_radius: radius,
    };
    let position = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let ctx_ref: &NewObjectContext<'_> = ctx;
    let found = crate::partition::objects_in_range_of_position(list, position, radius, |other| {
        let them = &list.objects[other];
        Ok(!them.effectively_dead
            && relationship(list, ctx_ref, object, other) == Relationship::Allies
            && them.off_map == off_map)
    })?;
    for other in found {
        if other == object {
            continue;
        }
        // `isAnyKindOf`: one of the listed kinds is enough.
        let thing = &ctx.things.templates[list.objects[other].template];
        if thing.kind_of & data.kind_of == 0 {
            continue;
        }
        let Some(stealth_module) = crate::stealth::stealth_module(list, ctx, other) else {
            continue;
        };
        stealth::receive_grant(list, ctx, other, stealth_module, true, 0)?;
    }
    if this_is_final_scan {
        crate::destroy::destroy_object(list, ctx, object)?;
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `WeaponBonusUpdate::update`: every `BonusDelay` frames, every living
/// ally on the same map status within `BonusRange` of its position that
/// passes `RequiredAffectKindOf`/`ForbiddenAffectKindOf` takes the
/// temporary weapon bonus, then each such object's contained objects are
/// asked the same in their order (which need not be the container's own
/// kind).
pub(crate) fn update_weapon_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &WeaponBonusUpdateModuleData,
) -> io::Result<u32> {
    let position = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let ctx_ref: &NewObjectContext<'_> = ctx;
    let found = crate::partition::objects_in_range_of_position(
        list,
        position,
        data.bonus_range,
        |other| {
            let them = &list.objects[other];
            Ok(!them.effectively_dead
                && relationship(list, ctx_ref, object, other) == Relationship::Allies
                && them.off_map == off_map)
        },
    )?;
    let mut targets = Vec::new();
    for other in found {
        targets.push(other);
        targets.extend(crate::ai::group::rider_list(list, ctx, other));
    }
    for target in targets {
        let thing = &ctx.things.templates[list.objects[target].template];
        if kind_of_multi(
            thing,
            data.required_affect_kind_of,
            data.forbidden_affect_kind_of,
        ) {
            do_temp_weapon_bonus(
                list,
                ctx,
                target,
                data.bonus_condition_type,
                data.bonus_duration,
            )?;
        }
    }
    Ok(data.bonus_delay)
}

/// `Object::doTempWeaponBonus` with `TempWeaponBonusHelper::doTempWeaponBonus`:
/// an object with a weapon has the helper; a different condition than the
/// one it holds is cleared first, then the new one is set for `duration`
/// frames, and the helper wakes then to clear it. The drawable's frenzy
/// tint is the client's.
fn do_temp_weapon_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    condition: i32,
    duration: u32,
) -> io::Result<()> {
    let Some(condition) = usize::try_from(condition)
        .ok()
        .filter(|&condition| condition < WEAPON_BONUS_NAMES.len())
    else {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a weapon bonus without a condition is not ported",
        ));
    };
    let Some(helper) = list.objects[object]
        .modules
        .iter()
        .position(|module| module.kind == ModuleKind::Helper(Helper::TempWeaponBonus))
    else {
        return Ok(());
    };
    let ModuleState::TempWeaponBonus { current_bonus, .. } =
        list.objects[object].modules[helper].state
    else {
        unreachable!("a TempWeaponBonusHelper");
    };
    if current_bonus >= 0 && current_bonus != condition as i32 {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            object,
            1 << current_bonus as u32,
            false,
        )?;
    }
    crate::weapon::set_weapon_bonus_condition(list, ctx, object, 1 << condition as u32, true)?;
    list.objects[object].modules[helper].state = ModuleState::TempWeaponBonus {
        current_bonus: condition as i32,
        frame_to_remove: ctx.frame.saturating_add(duration),
    };
    body::wake_module(list, ctx, object, helper, duration);
    Ok(())
}

/// `TempWeaponBonusHelper::update`: its timer has come, so it clears the
/// condition it granted (if any) and sleeps forever.
pub(crate) fn update_temp_weapon_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::TempWeaponBonus {
        current_bonus,
        frame_to_remove,
    } = list.objects[object].modules[module].state
    else {
        unreachable!("a TempWeaponBonusHelper");
    };
    debug_assert!(frame_to_remove <= ctx.frame);
    if current_bonus >= 0 {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            object,
            1 << current_bonus as u32,
            false,
        )?;
    }
    list.objects[object].modules[module].state = ModuleState::TempWeaponBonus {
        current_bonus: -1,
        frame_to_remove: 0,
    };
    Ok(UPDATE_SLEEP_FOREVER)
}

/// `PowerPlantUpdate::extendRods`: extending wakes the update after the
/// module's `RodsExtendTime` and sets the drawable's
/// `POWER_PLANT_UPGRADING`; retracting clears it and
/// `POWER_PLANT_UPGRADED` and sleeps the update forever. The conditions
/// pick draw states the logic reads bones from (ShockWave's Emperor turns
/// its riders about its armor art's turret bone once upgraded).
/// `PowerPlantUpgrade`'s upgrade implementation and
/// `OverchargeBehavior::enable` call it.
pub(crate) fn extend_power_plant_rods(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    extend: bool,
) {
    let now = ctx.frame;
    for module in 0..list.objects[object].modules.len() {
        if !matches!(
            list.objects[object].modules[module].state,
            ModuleState::PowerPlant { .. }
        ) {
            continue;
        }
        let Some(ModuleData::PowerPlantUpdate(data)) = module_data(list, ctx, object, module)
        else {
            continue;
        };
        let rods_extend_time = data.rods_extend_time;
        let extended = match list.objects[object].modules[module].state {
            ModuleState::PowerPlant { extended } => extended,
            _ => unreachable!("a PowerPlantUpdate"),
        };
        if extend && extended {
            continue;
        }
        list.objects[object].modules[module].state = ModuleState::PowerPlant { extended: extend };
        let upgrading = crate::art::condition_bit("POWER_PLANT_UPGRADING");
        let upgraded = crate::art::condition_bit("POWER_PLANT_UPGRADED");
        if extend {
            list.objects[object].module_conditions |= upgrading;
        } else {
            list.objects[object].module_conditions &= !(upgrading | upgraded);
        }
        let template = &ctx.things.templates[list.objects[object].template];
        let phase = list.objects[object].modules[module].update_phase(&template.behavior_modules);
        let at = crate::update::UpdateRef { object, module };
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            at,
            now,
            if extend {
                rods_extend_time
            } else {
                UPDATE_SLEEP_FOREVER
            },
            phase,
        );
    }
}

/// `PowerPlantUpdate::update`: the rods' extending condition becomes the
/// extended one on the drawable, the rods are marked extended, and the
/// update sleeps forever.
pub(crate) fn update_power_plant(list: &mut ObjectList, object: usize, module: usize) -> u32 {
    if let ModuleState::PowerPlant { extended } = &mut list.objects[object].modules[module].state {
        *extended = true;
    }
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions
        & !crate::art::condition_bit("POWER_PLANT_UPGRADING"))
        | crate::art::condition_bit("POWER_PLANT_UPGRADED");
    UPDATE_SLEEP_FOREVER
}

/// `OverchargeBehavior::enable`. Turning an inactive overcharge on extends
/// every `PowerPlantUpdate`'s rods, gives the controlling player the
/// template's `EnergyBonus` (`Player::addPowerBonus`) and wakes the module
/// every frame; turning an active one off retracts the rods, takes the
/// bonus back and sleeps the module forever. Otherwise nothing happens.
pub(crate) fn enable_overcharge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    enable: bool,
) {
    let ModuleState::Overcharge { active } = list.objects[object].modules[module].state else {
        unreachable!("an OverchargeBehavior");
    };
    if active == enable {
        return;
    }
    extend_power_plant_rods(list, ctx, object, enable);
    let bonus = ctx.things.templates[list.objects[object].template].energy_bonus;
    let player = crate::upgrade::controlling_player(list, ctx, object);
    crate::energy::adjust_power(list, ctx, player, bonus, enable);
    list.objects[object].modules[module].state = ModuleState::Overcharge { active: enable };
    body::wake_module(
        list,
        ctx,
        object,
        module,
        if enable {
            UPDATE_SLEEP_NONE
        } else {
            UPDATE_SLEEP_FOREVER
        },
    );
}

/// `OverchargeBehavior::toggle` on every overcharge module of the object,
/// as `AIGroup::groupToggleOvercharge` walks its behavior modules.
pub(crate) fn toggle_overcharge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) {
    for module in 0..list.objects[object].modules.len() {
        if let ModuleState::Overcharge { active } = list.objects[object].modules[module].state {
            enable_overcharge(list, ctx, object, module, !active);
        }
    }
}

/// `OverchargeBehavior::update`: active, it drains
/// `MaxHealth * HealthPercentToDrainPerSecond / LOGICFRAMES_PER_SECOND`
/// health a frame from itself as `DAMAGE_PENALTY`/`DEATH_NORMAL`, then
/// turns the overcharge off (`enable(FALSE)`) once its health falls below
/// `NotAllowedWhenHealthBelowPercent` of maximum. The local-player message
/// and radar event are the client's. It returns `UPDATE_SLEEP_NONE` either
/// way, which overrides the forever sleep `enable(FALSE)` asked for.
pub(crate) fn update_overcharge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &OverchargeBehaviorModuleData,
) -> io::Result<u32> {
    let ModuleState::Overcharge { active } = list.objects[object].modules[module].state else {
        unreachable!("an OverchargeBehavior");
    };
    if active {
        let (health, max_health) = match list.objects[object].body {
            Some(index) => match list.objects[object].modules[index].state {
                ModuleState::ActiveBody(ref body) => (body.current_health, body.max_health),
                _ => (0.0, 0.0),
            },
            None => (0.0, 0.0),
        };
        let damage_type = DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "PENALTY")
            .expect("a damage type");
        let death_type = DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("a death type");
        let info = DamageInfo {
            damage_type,
            death_type,
            source: Some(object),
            // Retail multiplies by the rounded reciprocal `1.0f/30` instead
            // of dividing (0x66295a-0x66296b).
            amount: max_health * data.health_percent_to_drain_per_second * (1.0 / 30.0),
            kill: false,
            status_type: 0,
        };
        body::attempt_damage(list, ctx, object, &info)?;
        let health = match list.objects[object].body {
            Some(index) => match list.objects[object].modules[index].state {
                ModuleState::ActiveBody(ref body) => body.current_health,
                _ => health,
            },
            None => health,
        };
        if health < max_health * data.not_allowed_when_health_below_percent {
            enable_overcharge(list, ctx, object, module, false);
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `ProneUpdate::update`: a positive countdown loses a frame, and at zero
/// the prone model condition and `NO_ATTACK` status clear. Its countdown is
/// only ever started by `goProne`, which the spawn damage callback still
/// stops by name (crates/logic/src/spawn.rs), so a reachable object's
/// countdown is zero. Every frame.
pub(crate) fn update_prone(list: &mut ObjectList, object: usize, module: usize) -> io::Result<u32> {
    let ModuleState::Prone { frames } = list.objects[object].modules[module].state else {
        unreachable!("a ProneUpdate");
    };
    if frames > 0 {
        let frames = frames - 1;
        list.objects[object].modules[module].state = ModuleState::Prone { frames };
        if frames == 0 {
            let o = &mut list.objects[object];
            o.module_conditions &= !crate::art::condition_bit("PRONE");
            o.status &= !OBJECT_STATUS_NO_ATTACK;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `DynamicGeometryInfoUpdate`'s instance state, also the firestorm
/// subclass's: the starting delay, how long it has run, both ends of the
/// transition, and the direction switch. The original's direction enum
/// and `m_switchedDirections` are kept as the one flag its update reads.
#[derive(Debug, Clone, PartialEq)]
pub struct DynamicGeometry {
    pub starting_delay_countdown: u32,
    pub time_active: u32,
    pub started: bool,
    pub finished: bool,
    pub reverse_at_transition_time: bool,
    pub switched_directions: bool,
    pub initial_height: f32,
    pub initial_major_radius: f32,
    pub initial_minor_radius: f32,
    pub final_height: f32,
    pub final_major_radius: f32,
    pub final_minor_radius: f32,
    /// `FirestormDynamicGeometryInfoUpdate::m_lastDamageFrame`; unused by
    /// the plain module.
    pub last_damage_frame: u32,
}

impl DynamicGeometry {
    /// `DynamicGeometryInfoUpdate::DynamicGeometryInfoUpdate`: the data is
    /// copied into the instance, whose delay is at least one frame.
    pub(crate) fn new(data: &DynamicGeometryInfoUpdateModuleData) -> Self {
        Self {
            starting_delay_countdown: data.initial_delay.max(1),
            time_active: 0,
            started: false,
            finished: false,
            reverse_at_transition_time: data.reverse_at_transition_time,
            switched_directions: false,
            initial_height: data.initial_height,
            initial_major_radius: data.initial_major_radius,
            initial_minor_radius: data.initial_minor_radius,
            final_height: data.final_height,
            final_major_radius: data.final_major_radius,
            final_minor_radius: data.final_minor_radius,
            last_damage_frame: 0,
        }
    }
}

/// `Object::setGeometryInfo`: the new geometry, then the partition is
/// told by unregistering and registering the object (when it is on the
/// partition at all), as the original does. The drawable's geometry
/// reaction is the client's.
fn set_geometry_info(list: &mut ObjectList, object: usize, geometry: GeometryInfo) {
    let registered = list.partition.data.get(object).is_some_and(Option::is_some);
    list.objects[object].geometry = geometry;
    if registered {
        crate::partition::unregister_object(list, object);
        crate::partition::register_object(list, object);
    }
}

/// `DynamicGeometryInfoUpdate::update`: the starting delay, then each
/// frame interpolates from the initial to the final height and radii by
/// `m_timeActive / TransitionTime`; one frame past the transition it
/// either reverses (swapping the ends and resetting the count) or finishes.
/// The geometry keeps the object's type and smallness throughout.
fn update_dynamic_geometry(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &DynamicGeometryInfoUpdateModuleData,
) -> io::Result<u32> {
    let mut state = match &list.objects[object].modules[module].state {
        ModuleState::DynamicGeometry(state) => state.clone(),
        _ => unreachable!("a DynamicGeometryInfoUpdate"),
    };
    if state.finished {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if !state.started {
        state.starting_delay_countdown -= 1;
        if state.starting_delay_countdown > 0 {
            list.objects[object].modules[module].state = ModuleState::DynamicGeometry(state);
            return Ok(UPDATE_SLEEP_NONE);
        }
        state.started = true;
    }
    let ratio = state.time_active as f32 / data.transition_time as f32;
    let new_height = state.initial_height + ratio * (state.final_height - state.initial_height);
    let new_major = state.initial_major_radius
        + ratio * (state.final_major_radius - state.initial_major_radius);
    let new_minor = state.initial_minor_radius
        + ratio * (state.final_minor_radius - state.initial_minor_radius);
    let old = list.objects[object].geometry;
    // `GeometryInfo::set`: a sphere's height and minor radius are its major
    // radius, and a cylinder's minor radius is its major radius.
    let (height, minor_radius) = match GEOMETRY_NAMES[old.geometry_type] {
        "SPHERE" => (new_major, new_major),
        "CYLINDER" => (new_height, new_major),
        _ => (new_height, new_minor),
    };
    let geometry = GeometryInfo {
        geometry_type: old.geometry_type,
        is_small: old.is_small,
        height,
        major_radius: new_major,
        minor_radius,
    };
    set_geometry_info(list, object, geometry);
    state.time_active += 1;
    if state.time_active > data.transition_time {
        if state.reverse_at_transition_time {
            state.switched_directions = true;
            state.time_active = 0;
            state.reverse_at_transition_time = false;
            state.initial_height = data.final_height;
            state.initial_major_radius = data.final_major_radius;
            state.initial_minor_radius = data.final_minor_radius;
            state.final_height = data.initial_height;
            state.final_major_radius = data.initial_major_radius;
            state.final_minor_radius = data.initial_minor_radius;
        } else {
            state.finished = true;
        }
    }
    list.objects[object].modules[module].state = ModuleState::DynamicGeometry(state);
    Ok(UPDATE_SLEEP_NONE)
}

/// `DynamicGeometryInfoUpdate::update`, dispatched for a module without
/// the firestorm additions.
pub(crate) fn update_geometry(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &DynamicGeometryInfoUpdateModuleData,
) -> io::Result<u32> {
    update_dynamic_geometry(list, object, module, data)
}

/// `FirestormDynamicGeometryInfoUpdate::update`: the geometry transition,
/// then (once the starting delay is over) its damage scan every
/// `DelayBetweenDamageFrames` frames. The particle systems, FX list,
/// scorch mark and drawable emission radii are the client's, cited but not
/// reproduced; the academy record is kept.
pub(crate) fn update_firestorm(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FirestormDynamicGeometryInfoUpdateModuleData,
) -> io::Result<u32> {
    update_dynamic_geometry(list, object, module, &data.geometry)?;
    let last_damage_frame = match &list.objects[object].modules[module].state {
        ModuleState::DynamicGeometry(state) => {
            if state.starting_delay_countdown > 0 {
                return Ok(UPDATE_SLEEP_NONE);
            }
            state.last_damage_frame
        }
        _ => unreachable!("a FirestormDynamicGeometryInfoUpdate"),
    };
    // `m_effectsFired`'s first pass: `recordFirestormCreated()`. Only
    // whether any was ever made is read (tip 35), so the count is kept at
    // one rather than adding an unsaved flag to the module.
    let player = crate::upgrade::controlling_player(list, ctx, object);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.firestorms_created = stats.firestorms_created.max(1);
    }
    if ctx.frame.wrapping_sub(last_damage_frame) as f32 >= data.delay_between_damage_frames {
        do_firestorm_damage_scan(list, ctx, object, data)?;
        if let ModuleState::DynamicGeometry(state) = &mut list.objects[object].modules[module].state
        {
            state.last_damage_frame = ctx.frame;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `FirestormDynamicGeometryInfoUpdate::doDamageScan`: every object within
/// the firestorm's current bounding circle (`FROM_BOUNDINGSPHERE_2D`) takes
/// `DamageAmount` flame damage with burned death from the firestorm,
/// unless it is more than `MaxHeightForDamage` above it. The scan includes
/// the firestorm itself, as the partition iterator does.
fn do_firestorm_damage_scan(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &FirestormDynamicGeometryInfoUpdateModuleData,
) -> io::Result<()> {
    let position = list.objects[object].position;
    let bounding_circle = crate::minefield::bounding_circle_radius(&list.objects[object].geometry);
    if bounding_circle == 0.0 {
        return Ok(());
    }
    let damage_type = DAMAGE_TYPE_NAMES
        .iter()
        .position(|&name| name == "FLAME")
        .expect("a damage type");
    let death_type = DEATH_NAMES
        .iter()
        .position(|&name| name == "BURNED")
        .expect("a death type");
    let targets =
        crate::partition::objects_in_range_of_position_2d(list, position, bounding_circle, |_| {
            Ok(true)
        })?;
    // One damage info, set before the scan, serves every victim (retail
    // 0x68bbb9-0x68bc55: the loop only passes `&damageInfo` to
    // `Object::attemptDamage`), so a highlander or undead body's bound
    // carries on to those after it.
    let mut info = DamageInfo {
        damage_type,
        death_type,
        source: Some(object),
        amount: data.damage_amount,
        kill: false,
        status_type: 0,
    };
    for other in targets {
        if list.objects[other].position[2] > position[2] + data.max_height_for_damage {
            continue;
        }
        body::attempt_damage_shared(list, ctx, other, &mut info)?;
    }
    Ok(())
}
