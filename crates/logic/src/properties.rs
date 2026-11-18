// Based on EA's Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Object::updateObjValuesFromMapProperties`, which a new game runs on
//! each object made from the map, and the script status and disabledness
//! it sets.
use crate::body::{self, MaxHealthChange};
use crate::dict::{ascii, boolean, int, real};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{
    set_veterancy_level, NewObjectContext, ObjectList, DISABLED_COUNT,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::upgrade::{controlling_player, give_upgrade, module_data, template_mask};
use iron_dunes_core::dict::Dict;
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{EmpUpdateModuleData, ModuleData};
use iron_dunes_data::player_template::VETERANCY_NAMES;
use iron_dunes_data::thing::{GeometryInfo, GEOMETRY_BOX, WEAPON_SET_NAMES};
use std::io;

/// The `StatusDamageHelper` state, re-exported here beside the object
/// status setter its `DAMAGE_STATUS` path uses.
pub use crate::status_damage::StatusDamageHelper;

/// `ObjectScriptStatusBit`.
pub const OBJECT_STATUS_SCRIPT_DISABLED: u32 = 0x01;
pub const OBJECT_STATUS_SCRIPT_UNPOWERED: u32 = 0x02;
pub const OBJECT_STATUS_SCRIPT_UNSELLABLE: u32 = 0x04;
pub const OBJECT_STATUS_SCRIPT_UNSTEALTHED: u32 = 0x08;
pub const OBJECT_STATUS_SCRIPT_TARGETABLE: u32 = 0x10;

/// `DISABLED_HELD`, `DISABLED_SCRIPT_DISABLED` and
/// `DISABLED_SCRIPT_UNDERPOWERED`.
pub const DISABLED_HELD: usize = 3;
pub const DISABLED_SCRIPT_DISABLED: usize = 11;
pub const DISABLED_SCRIPT_UNDERPOWERED: usize = 12;
const _: () = assert!(DISABLED_SCRIPT_UNDERPOWERED < DISABLED_COUNT);

/// `FOREVER`, the frame `setDisabled` disables until.
pub const FOREVER: u32 = 0x3fff_ffff;

/// `OBJECT_STATUS_UNSELECTABLE`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;

/// `updateObjValuesFromMapProperties`, after the object is positioned:
/// its script name, the body's maximum and initial health (a percentage)
/// and indestructibility, the veterancy level of a trainable object, the
/// AI module's attitude and recruitability, selectability, the script
/// status bits (disabling an object as scripts do), the vision and
/// shroud clearing ranges (negative ones made 0), and the upgrades named
/// `objectGrantUpgrade0` on, given until a name is missing or empty. A
/// stopping distance sets the current locomotor's close enough distance,
/// which needs the pathfinder to choose and is not ported (the stock maps
/// give only 0, which is ignored as below 0.5). The drawable's time of
/// day and weather are kept for its model condition; its ambient sound
/// is a client effect.
pub fn update_obj_values_from_map_properties(
    list: &mut ObjectList,
    index: usize,
    properties: &Dict,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[index].template];
    let mut key = |name: &[u8]| ctx.name_keys.name_to_key(name);
    let name = ascii(properties, key(b"objectName"));
    let max_hps = int(properties, key(b"objectMaxHPs"));
    let initial_health = int(properties, key(b"objectInitialHealth"));
    let veterancy = int(properties, key(b"objectVeterancy"));
    let aggressiveness = int(properties, key(b"objectAggressiveness"));
    let recruitable = boolean(properties, key(b"objectRecruitableAI"));
    let selectable = boolean(properties, key(b"objectSelectable"));
    let _stopping_distance = real(properties, key(b"objectStoppingDistance"));
    let enabled = boolean(properties, key(b"objectEnabled"));
    let powered = boolean(properties, key(b"objectPowered"));
    let indestructible = boolean(properties, key(b"objectIndestructible"));
    let unsellable = boolean(properties, key(b"objectUnsellable"));
    let targetable = boolean(properties, key(b"objectTargetable"));
    let visual_range = int(properties, key(b"objectVisualRange"));
    let shroud_clearing = int(properties, key(b"objectShroudClearingDistance"));

    let object = &mut list.objects[index];
    if let Some(name) = name {
        object.name = name;
    }
    let mut rubble = false;
    if let Some(max) = max_hps.filter(|&max| max >= 0) {
        let change = MaxHealthChange::SameCurrentHealth;
        rubble = body::set_max_health(object, thing, &ctx.body, max as f32, change);
    }
    if let Some(percent) = initial_health {
        rubble = body::set_initial_health(object, thing, &ctx.body, percent);
    }
    if let Some(level) = veterancy {
        if thing.is_trainable {
            let level = usize::try_from(level)
                .ok()
                .filter(|&l| l < VETERANCY_NAMES.len())
                .ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "a bad objectVeterancy")
                })?;
            set_veterancy_level(list, index, level, ctx)?;
        }
    }
    let object = &mut list.objects[index];
    let ai = object
        .modules
        .iter_mut()
        .rev()
        .find_map(|m| match &mut m.state {
            ModuleState::Ai(ai) => Some(ai),
            _ => None,
        });
    if let Some(ai) = ai {
        if let Some(attitude) = aggressiveness {
            ai.attitude = attitude;
        }
        if let Some(recruitable) = recruitable {
            ai.is_recruitable = recruitable;
        }
    }
    if let Some(selectable) = selectable {
        let is_selectable = is_kind_of(thing, "ALWAYS_SELECTABLE")
            || (object.is_selectable
                && object.status & OBJECT_STATUS_UNSELECTABLE == 0
                && !object.effectively_dead);
        if selectable != is_selectable {
            object.is_selectable = selectable;
        }
    }
    if let Some(enabled) = enabled {
        set_script_status(list, index, OBJECT_STATUS_SCRIPT_DISABLED, !enabled, ctx);
    }
    if let Some(powered) = powered {
        set_script_status(list, index, OBJECT_STATUS_SCRIPT_UNPOWERED, !powered, ctx);
    }
    if let Some(indestructible) = indestructible {
        body::set_indestructible(list, ctx, index, indestructible);
    }
    if let Some(unsellable) = unsellable {
        set_script_status(
            list,
            index,
            OBJECT_STATUS_SCRIPT_UNSELLABLE,
            unsellable,
            ctx,
        );
    }
    if let Some(targetable) = targetable {
        set_script_status(
            list,
            index,
            OBJECT_STATUS_SCRIPT_TARGETABLE,
            targetable,
            ctx,
        );
    }
    let object = &mut list.objects[index];
    if let Some(range) = visual_range {
        object.vision_range = range.max(0) as f32;
    }
    if let Some(range) = shroud_clearing {
        object.shroud_clearing_range = range.max(0) as f32;
    }

    // Each key is made from its number as it is asked for.
    for n in 0.. {
        let key = ctx
            .name_keys
            .name_to_key(format!("objectGrantUpgrade{n}").as_bytes());
        let Some(name) = ascii(properties, key) else {
            break;
        };
        if let Some(upgrade) = ctx.upgrades.find(&name, ctx.name_keys) {
            give_upgrade(list, index, template_mask(upgrade), ctx)?;
        }
        if name.is_empty() {
            break;
        }
    }
    let time = int(properties, ctx.name_keys.name_to_key(b"objectTime"));
    let weather = int(properties, ctx.name_keys.name_to_key(b"objectWeather"));
    let object = &mut list.objects[index];
    crate::art::apply_object_time_and_weather(&mut object.time_and_weather, time, weather);
    // `setCorrectDamageState` ran in the health changes above; the
    // pathfinder's half waits until the object is no longer borrowed.
    body::reclassify_rubble(list, ctx, index, rubble)
}

/// `setScriptStatus`: a change of the disabled or unpowered bit disables or
/// clears the object's disabledness as scripts do. The partition's update is
/// not ported.
pub(crate) fn set_script_status(
    list: &mut ObjectList,
    index: usize,
    bit: u32,
    set: bool,
    ctx: &mut NewObjectContext<'_>,
) {
    let object = &mut list.objects[index];
    let old = object.script_status;
    if set {
        object.script_status |= bit;
    } else {
        object.script_status &= !bit;
    }
    let changed = old ^ object.script_status;
    for (bit, disabled) in [
        (OBJECT_STATUS_SCRIPT_DISABLED, DISABLED_SCRIPT_DISABLED),
        (OBJECT_STATUS_SCRIPT_UNPOWERED, DISABLED_SCRIPT_UNDERPOWERED),
    ] {
        if changed & bit != 0 {
            if set {
                set_disabled(list, index, disabled, ctx);
            } else {
                clear_disabled(list, index, disabled, ctx);
            }
        }
    }
}

/// `Object::setStatus`: the status bits change first; then a change of
/// any of the three stealth bits maintains the partition cell of an object
/// that reveals itself to all, and a change of the construction status
/// destroys the mines where the object now stands and makes its partition
/// data dirty. `clearStatus` is `setStatus(..., false)`. The original also
/// sleeps the repulsor helper when `REPULSOR` goes on; that helper's state
/// is not modelled.
pub fn set_object_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    object_status: u128,
    set: bool,
) -> io::Result<()> {
    let old = list.objects[object].status;
    if set {
        list.objects[object].status |= object_status;
    } else {
        list.objects[object].status &= !object_status;
    }
    if list.objects[object].status == old {
        return Ok(());
    }
    let stealth = crate::death::status_bit("STEALTHED")
        | crate::death::status_bit("DETECTED")
        | crate::death::status_bit("DISGUISED");
    if object_status & stealth != 0
        && ctx.things.templates[list.objects[object].template].shroud_reveal_to_all_range > 0.0
    {
        crate::partition::handle_partition_cell_maintenance(list, ctx, object);
    }
    let under_construction = list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
    if under_construction == (old & OBJECT_STATUS_UNDER_CONSTRUCTION != 0) {
        return Ok(());
    }
    let (geometry, position, orientation) = {
        let o = &list.objects[object];
        (o.geometry, o.position, o.orientation)
    };
    for them in
        crate::ai_player::potential_collisions(list, geometry, position, orientation, false)?
    {
        if !crate::game_logic::is_kind_of(
            &ctx.things.templates[list.objects[them].template],
            "MINE",
        ) {
            continue;
        }
        if crate::contain::relationship(list, ctx, object, them)
            == crate::player::Relationship::Enemies
        {
            crate::death::kill(list, ctx, them)?;
        } else {
            crate::destroy::destroy_object(list, ctx, them)?;
        }
    }
    if list.partition.data.get(object).is_some_and(Option::is_some) {
        list.partition.make_dirty(object, true);
    }
    Ok(())
}

/// `Object::clearStatus`: [`set_object_status`] with `set` false.
pub fn clear_object_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    object_status: u128,
) -> io::Result<()> {
    set_object_status(list, ctx, object, object_status, false)
}

/// `setDisabledUntil`, until `FOREVER`: a new disabledness pauses every
/// special-power countdown (never for `DISABLED_HELD`), the container's
/// `friend_getRider` takes the same disabledness, and a spawner idles
/// then passes it to its live slaves. The first disabledness of all runs
/// `onDisabledEdge`. The disabled sounds are noted for the client; the
/// drawable's tint is not ported.
pub fn set_disabled(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) {
    // `setDisabled` is void in the original. Only a slave's unported
    // `aiIdle` or a dozer's task cancel can fail, so callers that can
    // report it use the result.
    let _ = set_disabled_result(list, index, disabled, ctx);
}

/// [`set_disabled`]'s fallible form: the disabledness is applied even if
/// a slave cannot idle, and the first such error is returned.
pub(crate) fn set_disabled_result(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    set_disabled_until(list, ctx, index, disabled, FOREVER)
}

/// `Object::setDisabledUntil`: until `frame`, a new disabledness pauses
/// every special-power countdown (never for `DISABLED_HELD`), the
/// container's `friend_getRider` takes the same disabledness and frame,
/// and a spawner idles then passes it to its live slaves. The bit counts
/// only while the frame is still in the future. The first disabledness of
/// all runs `onDisabledEdge`, even when the frame has already passed.
/// An unmanned non-drone then loses what [`unmanned_losses`] takes. The
/// disabled sounds are noted for the client ([`disabled_sound`]); the
/// drawable's tint is not ported.
pub fn set_disabled_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    index: usize,
    disabled: usize,
    frame: u32,
) -> io::Result<()> {
    let mut error = None;
    let edge = list.objects[index].disabled_mask == 0;
    if disabled >= DISABLED_COUNT {
        // `DEBUG_CRASH`, then return without touching the object.
        return Ok(());
    }
    disabled_sound(list, ctx, index, disabled);
    if list.objects[index].disabled_till_frame[disabled] != frame {
        if disabled != DISABLED_HELD && list.objects[index].disabled_mask & (1 << disabled) == 0 {
            crate::special_power::pause_all_special_powers(list, ctx, index, true);
        }
        let object = &mut list.objects[index];
        object.disabled_till_frame[disabled] = frame;
        if frame > ctx.frame {
            object.disabled_mask |= 1 << disabled;
        } else {
            object.disabled_mask &= !(1 << disabled);
        }
        if let Some(rider) = first_contained_rider(list, ctx, index) {
            if let Err(e) = set_disabled_until(list, ctx, rider, disabled, frame) {
                error.get_or_insert(e);
            }
        }
        if is_kind_of(
            &ctx.things.templates[list.objects[index].template],
            "SPAWNS_ARE_THE_WEAPONS",
        ) {
            for slave in live_slaves(list, index) {
                // `orderSlavesDisabledUntil`: `aiIdle(CMD_FROM_AI)` first.
                if let Err(e) = crate::ai_player::ai_idle(list, ctx, slave) {
                    error.get_or_insert(e);
                }
                if let Err(e) = set_disabled_until(list, ctx, slave, disabled, frame) {
                    error.get_or_insert(e);
                }
            }
        }
    }
    if disabled == crate::physics::DISABLED_UNMANNED.trailing_zeros() as usize
        && !is_kind_of(&ctx.things.templates[list.objects[index].template], "DRONE")
    {
        if let Err(e) = unmanned_losses(list, ctx, index) {
            error.get_or_insert(e);
        }
    }
    if edge {
        if let Err(e) = on_disabled_edge(list, index, ctx, true) {
            error.get_or_insert(e);
        }
    }
    match error {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// `DISABLED_HACKED`, `DISABLED_EMP`, `DISABLED_UNDERPOWERED` and
/// `DISABLED_SUBDUED`: the disablednesses that take an object's power.
const POWER_DISABLEDS: u32 = (1 << 1) | (1 << 2) | (1 << 6) | (1 << 10);

/// `MiscAudio`'s field for a structure, a vehicle or neither.
fn structure_or_vehicle(
    thing: &iron_dunes_data::thing::ThingTemplate,
    structure: &'static str,
    vehicle: &'static str,
) -> Option<&'static str> {
    if is_kind_of(thing, "STRUCTURE") {
        Some(structure)
    } else if is_kind_of(thing, "VEHICLE") {
        Some(vehicle)
    } else {
        None
    }
}

/// `Object::setDisabledUntil`'s sounds, before anything changes: a
/// non-drone made unmanned splatters its pilot's brain; the first of the
/// power disablednesses sounds a structure's or vehicle's disabling. Each
/// is heard at the object's position.
fn disabled_sound(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    disabled: usize,
) {
    let object = &list.objects[index];
    let thing = &ctx.things.templates[object.template];
    let unmanned = crate::physics::DISABLED_UNMANNED.trailing_zeros() as usize;
    let field = if disabled == unmanned && !is_kind_of(thing, "DRONE") {
        Some("SplatterVehiclePilotsBrain")
    } else if POWER_DISABLEDS & (1 << disabled) != 0 && object.disabled_mask & POWER_DISABLEDS == 0
    {
        structure_or_vehicle(thing, "BuildingDisabled", "VehicleDisabled")
    } else {
        None
    };
    if let Some(field) = field {
        let position = Some(object.position);
        list.fx_events.push(crate::fx_events::FxEvent::MiscSoundAt {
            field,
            position,
            player: None,
        });
    }
}

/// `Object::setDisabledUntil(DISABLED_UNMANNED)` on a non-drone, after the
/// disabledness is set: a carbomb has a dead-man's trigger, scoring its
/// last damager the kill and dying; otherwise the vehicle loses its
/// veterancy and any auto-heal upgrade (`ea-Object.cpp:2169-2205`). Its
/// pilot sniped or killed by a neutron blast, a vehicle goes through here.
fn unmanned_losses(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let carbomb = 1u32
        << WEAPON_SET_NAMES
            .iter()
            .position(|&name| name == "CARBOMB")
            .expect("a weapon set");
    let thing = &ctx.things.templates[list.objects[object].template];
    let is_carbomb = crate::object::find_weapon_template_set(thing, carbomb)
        .is_some_and(|set| thing.weapon_sets[set].conditions & u128::from(carbomb) != 0);
    if is_carbomb {
        let last_source = match list.objects[object]
            .body
            .map(|module| &list.objects[object].modules[module].state)
        {
            Some(ModuleState::ActiveBody(body)) => body.last_damage_source,
            _ => crate::object::INVALID_ID,
        };
        if let Some(sniper) = list.find(last_source) {
            crate::death::score_the_kill(list, ctx, sniper, object)?;
        }
        crate::death::kill(list, ctx, object)?;
    } else {
        // `ExperienceTracker::setExperienceAndLevel(0, FALSE)` clears
        // the points even when the vehicle is already at the first
        // level; an untrainable one ignores the request. The level
        // helper keeps a level's minimum experience, so zero the points
        // around it to match the original's unconditional assignment.
        if ctx.things.templates[list.objects[object].template].is_trainable {
            list.objects[object].experience = 0;
            crate::object::set_veterancy_level_quietly(list, object, 0, ctx)?;
            list.objects[object].experience = 0;
        }
        // `AutoHealBehavior::undoUpgrade`: the first one stops being
        // active and its next heal is unbounded.
        let auto_heal = list.objects[object]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::AutoHeal { .. }));
        if let Some(module) = auto_heal {
            let m = &mut list.objects[object].modules[module];
            if let ModuleState::AutoHeal {
                soonest_heal_frame, ..
            } = &mut m.state
            {
                *soonest_heal_frame = 0;
            }
            if let Some(upgrade) = m.upgrade.as_mut() {
                upgrade.executed = false;
            }
        }
    }
    Ok(())
}

/// `WEAPON_AFFECTS_ALLIES`, the only `DoesNotAffect` bit
/// `EMPUpdate::doDisableAttack` reads.
const WEAPON_AFFECTS_ALLIES: u32 = 1 << 1;

/// `KINDOFMASK_FS`: the fourteen kinds `Object::isFactionStructure`
/// tests. `FS_POWER` is not one; the original checks it separately where
/// it matters.
const FACTION_STRUCTURE_KINDS: [&str; 14] = [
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

/// `Object::isFactionStructure`: any of `KINDOFMASK_FS`.
fn is_faction_structure(thing: &iron_dunes_data::thing::ThingTemplate) -> bool {
    FACTION_STRUCTURE_KINDS
        .iter()
        .any(|&kind| is_kind_of(thing, kind))
}

/// `GeometryInfo::getFootprintArea`: a box's four quadrants, otherwise
/// the circle of its bounding radius. `calcBoundingStuff` gives a sphere
/// or cylinder the major radius as that radius.
fn footprint_area(geometry: &GeometryInfo) -> f32 {
    if geometry.geometry_type == GEOMETRY_BOX {
        4.0 * geometry.major_radius * geometry.minor_radius
    } else {
        let radius = geometry.major_radius;
        std::f32::consts::PI * (radius * radius)
    }
}

/// `GeometryInfo::makeRandomOffsetWithinFootprint`, from the logic
/// stream: a box draws each axis once; a circle rejection-samples the
/// square until inside its radius.
fn make_random_offset_within_footprint(geometry: &GeometryInfo, random: &mut Random) {
    if geometry.geometry_type == GEOMETRY_BOX {
        random.real_f32(-geometry.major_radius, geometry.major_radius);
        random.real_f32(-geometry.minor_radius, geometry.minor_radius);
    } else {
        let max_dist_sqr = geometry.major_radius * geometry.major_radius;
        loop {
            let x = random.real_f32(-geometry.major_radius, geometry.major_radius);
            let y = random.real_f32(-geometry.major_radius, geometry.major_radius);
            if x * x + y * y <= max_dist_sqr {
                break;
            }
        }
    }
}

/// `EMPUpdate::doDisableAttack`'s disable-particle block. The particle
/// systems themselves are the client's, but their footprint, height and
/// initial-delay draws come from the logic stream and are kept so later
/// draws and the CRC stay in step. Every logic object has a drawable in
/// the original, so only the particle template gates these draws here.
fn draw_disable_particles(
    ctx: &mut NewObjectContext<'_>,
    geometry: &GeometryInfo,
    data: &EmpUpdateModuleData,
) {
    let name = &data.disable_fx_particle_system;
    if name.is_empty() || name.eq_ignore_ascii_case(b"None") {
        return;
    }
    let victim_height = crate::collide::max_height_above_position(geometry);
    let victim_volume = footprint_area(geometry) * victim_height.min(10.0);
    let emitter_count =
        crate::partition::real_to_int_ceil(data.sparks_per_cubic_foot * victim_volume).max(15);
    for _ in 0..emitter_count {
        make_random_offset_within_footprint(geometry, ctx.random);
        // `GameLogicRandomValue(3, victimHeight)` converts the real height
        // to the integer upper bound, as the original's macro does.
        ctx.random.inclusive_i32(3, victim_height as i32);
        ctx.random.inclusive_i32(1, 100);
    }
}

/// `EMPUpdate::doDisableAttack`: every object within the module's effect
/// radius, measured from the object's position to its bounding sphere in
/// three dimensions. A producer chasing an airborne victim limits the
/// blast to airborne targets. Structures owned by the source's player are
/// skipped when `DoesNotAffectMyOwnBuildings` is set. Only vehicles,
/// structures and `SPAWNS_ARE_THE_WEAPONS` objects are affected: an
/// airborne aircraft is killed unless `EMP_HARDENED`, a structure must be
/// a faction structure, and an allied vehicle is skipped when
/// `DoesNotAffect = ALLIES`. Everything else still standing is disabled
/// by `DISABLED_EMP` until now plus `DisabledDuration`. An intended
/// airborne victim the blast missed is disabled anyway when its squared
/// distance is at most twice the radius, or within 40 units. Not ported:
/// the disable particle systems themselves and the drawable's tint; their
/// logic-stream draws are kept.
pub fn emp_disable_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &EmpUpdateModuleData,
) -> io::Result<()> {
    let radius = data.effect_radius;
    let pos = list.objects[object].position;

    let intended_victim = list
        .find(list.objects[object].producer)
        .and_then(|producer| {
            let module = crate::pathfind::ai_module(list, producer)?;
            list.find(crate::ai::ai(list, producer, module).current_victim)
        });
    let only_effect_airborne =
        intended_victim.is_some_and(|victim| list.objects[victim].status & AIRBORNE_TARGET != 0);
    let mut intended_victim_processed = false;

    let victims = if radius > 0.0 {
        crate::partition::objects_in_range_of_position_3d(list, pos, radius, |_| Ok(true))?
    } else {
        Vec::new()
    };

    for &victim in &victims {
        if victim == object {
            continue;
        }
        if only_effect_airborne && list.objects[victim].status & AIRBORNE_TARGET == 0 {
            continue;
        }
        let thing = &ctx.things.templates[list.objects[victim].template];
        if data.does_not_affect_my_own_buildings
            && is_kind_of(thing, "STRUCTURE")
            && controlling_player(list, ctx, victim) == controlling_player(list, ctx, object)
        {
            continue;
        }
        let is_vehicle = is_kind_of(thing, "VEHICLE");
        let is_structure = is_kind_of(thing, "STRUCTURE");
        let is_spawner = is_kind_of(thing, "SPAWNS_ARE_THE_WEAPONS");
        if !is_vehicle && !is_structure && !is_spawner {
            // People are not disabled, except stinger soldiers, which are
            // spawned weapons.
            continue;
        }
        if is_kind_of(thing, "AIRCRAFT") && list.objects[victim].status & AIRBORNE_TARGET != 0 {
            if is_kind_of(thing, "EMP_HARDENED") {
                continue;
            }
            crate::death::kill(list, ctx, victim)?;
            continue;
        } else if is_structure {
            if !is_faction_structure(thing) {
                continue;
            }
        } else if data.reject_mask & WEAPON_AFFECTS_ALLIES != 0
            && crate::contain::relationship(list, ctx, victim, object)
                == crate::player::Relationship::Allies
        {
            continue;
        }
        let disabled_until = ctx.frame.wrapping_add(data.disabled_duration);
        set_disabled_until(list, ctx, victim, DISABLED_EMP, disabled_until)?;
        if intended_victim == Some(victim) {
            intended_victim_processed = true;
        }
        let geometry = list.objects[victim].geometry;
        draw_disable_particles(ctx, &geometry, data);
    }

    // An intended airborne victim just outside the blast is still
    // disabled when it is close enough.
    if let Some(victim) = intended_victim.filter(|_| !intended_victim_processed) {
        let thing = &ctx.things.templates[list.objects[victim].template];
        if is_kind_of(thing, "AIRCRAFT") && !is_kind_of(thing, "EMP_HARDENED") {
            let p = list.objects[victim].position;
            let (dx, dy, dz) = (p[0] - pos[0], p[1] - pos[1], p[2] - pos[2]);
            let length_sqr = dx * dx + dy * dy + dz * dz;
            if length_sqr <= radius * 2.0 || length_sqr <= 40.0 * 40.0 {
                let disabled_until = ctx.frame.wrapping_add(data.disabled_duration);
                set_disabled_until(list, ctx, victim, DISABLED_EMP, disabled_until)?;
            }
        }
    }
    Ok(())
}

/// `DISABLED_EMP`.
const DISABLED_EMP: usize = 2;

/// `OBJECT_STATUS_AIRBORNE_TARGET`.
const AIRBORNE_TARGET: u128 = 1 << 7;

/// `EMPUpdate::update`, without the drawable's scale, tint and color
/// flash: at `tint_env_play_frame` the disable attack runs, and at
/// `die_frame` the object is killed. Every frame.
pub fn update_emp(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &EmpUpdateModuleData,
) -> io::Result<u32> {
    let (tint_env_play_frame, die_frame) = match list.objects[object].modules[module].state {
        ModuleState::Emp {
            tint_env_play_frame,
            die_frame,
            ..
        } => (tint_env_play_frame, die_frame),
        _ => unreachable!("an EMP update module"),
    };
    let now = ctx.frame;
    if now == tint_env_play_frame {
        emp_disable_attack(list, ctx, object, data)?;
    }
    if now >= die_frame {
        crate::death::kill(list, ctx, object)?;
    }
    Ok(crate::update::UPDATE_SLEEP_NONE)
}

/// `Object::clearDisabled`: a disabledness that was set unpauses every
/// special-power countdown (never for `DISABLED_HELD`), clears the first
/// contained rider when the disabledness was forever, and clears a
/// spawner's live slaves. What is disabled by the type no longer is; if
/// that leaves nothing, the edge. Clearing the last power disabledness
/// first sounds a structure's or vehicle's reenabling at its position.
pub fn clear_disabled(
    list: &mut ObjectList,
    index: usize,
    disabled: usize,
    ctx: &mut NewObjectContext<'_>,
) {
    if list.objects[index].disabled_mask & (1 << disabled) == 0 {
        return;
    }
    let object = &list.objects[index];
    if POWER_DISABLEDS & (1 << disabled) != 0
        && object.disabled_mask & POWER_DISABLEDS & !(1 << disabled) == 0
    {
        let thing = &ctx.things.templates[object.template];
        if let Some(field) = structure_or_vehicle(thing, "BuildingReenabled", "VehicleReenabled") {
            let position = Some(object.position);
            list.fx_events.push(crate::fx_events::FxEvent::MiscSoundAt {
                field,
                position,
                player: None,
            });
        }
    }
    if disabled != DISABLED_HELD {
        crate::special_power::pause_all_special_powers(list, ctx, index, false);
    }
    if list.objects[index].disabled_till_frame[disabled] == FOREVER {
        if let Some(rider) = first_contained_rider(list, ctx, index) {
            clear_disabled(list, rider, disabled, ctx);
        }
    }
    if is_kind_of(
        &ctx.things.templates[list.objects[index].template],
        "SPAWNS_ARE_THE_WEAPONS",
    ) {
        for slave in live_slaves(list, index) {
            clear_disabled(list, slave, disabled, ctx);
        }
    }
    let object = &mut list.objects[index];
    object.disabled_till_frame[disabled] = 0;
    object.disabled_mask &= !(1 << disabled);
    if object.disabled_mask == 0 {
        // Only a becoming-disabled edge cancels a dozer's task, the one
        // step that can fail.
        on_disabled_edge(list, index, ctx, false).expect("an enabling edge cannot fail");
    }
}

/// `ContainModuleInterface::friend_getRider` of the object's first
/// container module: the base `OpenContain` returns null, and only
/// `OverlordContain` and `RiderChangeContain` override it to their first
/// rider and `HelixContain` to its portable structure. A garrison,
/// transport or internet center therefore has no rider here.
pub(crate) fn first_contained_rider(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> Option<usize> {
    for module in 0..list.objects[index].modules.len() {
        let Some(data) = module_data(list, ctx, index, module) else {
            continue;
        };
        let contained = match data {
            ModuleData::OverlordContain(_) => match &list.objects[index].modules[module].state {
                ModuleState::Overlord(contain) => Some(&contain.contained),
                _ => None,
            },
            ModuleData::RiderChangeContain(_) => match &list.objects[index].modules[module].state {
                ModuleState::Transport(contain) => Some(&contain.contained),
                _ => None,
            },
            // `HelixContain::friend_getRider`: the portable structure named
            // by `m_portableStructureID`, or null when it carries none.
            ModuleData::HelixContain(_) => {
                return crate::contain::helix_portable_structure(list, index)
            }
            // These keep `OpenContain::friend_getRider`'s null.
            ModuleData::OpenContain(_)
            | ModuleData::GarrisonContain(_)
            | ModuleData::TransportContain(_)
            | ModuleData::HealContain(_)
            | ModuleData::InternetHackContain(_)
            | ModuleData::MobNexusContain(_)
            | ModuleData::TunnelContain(_)
            | ModuleData::ParachuteContain(_)
            | ModuleData::CaveContain(_) => return None,
            _ => continue,
        };
        return contained.and_then(|contained| contained.first().copied());
    }
    None
}

/// `SpawnBehaviorInterface`'s `m_spawnIDs`, as objects still in the list.
fn live_slaves(list: &ObjectList, index: usize) -> Vec<usize> {
    list.objects[index]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Spawn(spawn) => Some(
                spawn
                    .spawn_ids
                    .iter()
                    .filter_map(|&id| list.find(id))
                    .collect(),
            ),
            _ => None,
        })
        .unwrap_or_default()
}

/// `onDisabledEdge`: an upgraded `RadarUpgrade` (the first one) takes its
/// radar from the controlling player, or gives it back. A producer's power
/// stops counting, or counts again, with a power plant's upgrade (no
/// overcharge is active yet). Every `SpyVisionUpdate` takes its module edge
/// too. Not ported: a dozer's task.
/// `Object::onDisabledEdge` (`ea-Object.cpp:3814-3870`): the behavior
/// modules' own edges, then a dozer or worker becoming disabled cancels
/// its current task, then the radar and power adjustments.
fn on_disabled_edge(
    list: &mut ObjectList,
    index: usize,
    ctx: &mut NewObjectContext<'_>,
    becoming_disabled: bool,
) -> io::Result<()> {
    // The behavior modules' own `onDisabledEdge`; only `SpyVisionUpdate`
    // overrides it among the ported modules. An object still in its
    // constructor has none (`ObjectList::modules_unmade`).
    let modules = if list.modules_unmade == Some(index) {
        0
    } else {
        list.objects[index].modules.len()
    };
    for module in 0..modules {
        if let Some(ModuleData::SpyVisionUpdate(d)) = module_data(list, ctx, index, module) {
            let d = d.clone();
            crate::module::spy_vision::on_disabled_edge(
                list,
                ctx,
                index,
                module,
                &d,
                becoming_disabled,
            );
        }
    }
    // Say goodbye to what the dozer may be building or repairing so
    // someone else can do it (`cancelTask(getCurrentTask())`). A dying
    // worker sinking under `DISABLED_HELD` resets its machine to idle,
    // which sets `WEAPONSET_MINE_CLEARING_DETAIL`.
    if becoming_disabled {
        crate::ai::dozer::disabled_cancels_current_task(list, ctx, index)?;
    }
    ctx.name_keys.name_to_key(b"RadarUpgrade");
    let thing = &ctx.things.templates[list.objects[index].template];
    let object = &list.objects[index];
    let radar = object.modules.iter().position(|m| {
        matches!(m.kind, crate::module::ModuleKind::Behavior(i)
            if thing.behavior_modules[i].name == b"RadarUpgrade")
    });
    if let Some(radar) = radar {
        let executed = object.modules[radar]
            .upgrade
            .as_ref()
            .is_some_and(|u| u.executed);
        if let (true, Some(ModuleData::RadarUpgrade(d))) =
            (executed, module_data(list, ctx, index, radar))
        {
            let player = controlling_player(list, ctx, index);
            let edge = if becoming_disabled {
                ctx.players.players[player].remove_radar(d.is_disable_proof)
            } else {
                ctx.players.players[player].add_radar(d.is_disable_proof)
            };
            if edge {
                crate::player::radar_edge_sound(list, ctx, player, !becoming_disabled);
            }
        }
    }
    if thing.energy_production > 0 {
        ctx.name_keys.name_to_key(b"PowerPlantUpgrade");
        ctx.name_keys.name_to_key(b"OverchargeBehavior");
        let object = &list.objects[index];
        let upgraded = object.modules.iter().any(|m| {
            matches!(m.kind, crate::module::ModuleKind::Behavior(i)
                if thing.behavior_modules[i].name == b"PowerPlantUpgrade")
                && m.upgrade.as_ref().is_some_and(|u| u.executed)
        });
        let power = thing.energy_production + if upgraded { thing.energy_bonus } else { 0 };
        let player = controlling_player(list, ctx, index);
        crate::energy::adjust_power(list, ctx, player, power, !becoming_disabled);
    }
    Ok(())
}
