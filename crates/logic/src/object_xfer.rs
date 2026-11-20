// Based on EA's GameLogic.cpp (xferObjectTOC and the objects' part of
// GameLogic::xfer), Object.cpp (Object::xfer), Geometry.cpp, WeaponSet.cpp,
// Weapon.cpp, ExperienceTracker.cpp, PartitionManager.cpp (SightingInfo),
// BitFlagsIO.h and Xfer.cpp (xferUpgradeMask); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The objects' part of `CHUNK_GameLogic`: the object table of contents
//! (`xferObjectTOC`), then each object's `Object::xfer` version 9 in its
//! own block, with every behavior module's `xfer` in a block of its own
//! behind its module tag.
//!
//! Each module's own layout is in [`crate::module_xfer`], found by the
//! module's class name. A class without one yet is saved as an empty
//! block, which a load skips as retail skips a module it does not know;
//! [`ObjectsSnapshot::missing`] lists them.
//!
//! What the port keeps that retail's layout does not carry exactly (the
//! orientation as set rather than as the matrix gives it back, the
//! threat and value sightings, the drawable's conditions, the trigger
//! areas by index) goes in [`ObjectExtras`], which the caller writes in a
//! block of the port's own.
//!
//! A load is in place for now: every saved object must already be in the
//! list under its ID, as it is when the game that loads is the one that
//! saved. Making the objects from their templates
//! (`prepareLogicForObjectLoad`, `newObject`) comes with the last module
//! classes.
use crate::game_logic_xfer::ObjectsXfer;
use crate::module::{Helper, ModuleKind};
use crate::object::{NewObjectContext, Object, ObjectId, ObjectList, INVALID_ID};
use crate::partition::SightingInfo;
use crate::update::UPDATE_SLEEP_FOREVER;
use crate::weapon::{Weapon, WeaponLock, WeaponStatus};
use oxide_hour_core::xfer::{Coord2D, Coord3D, ICoord3D, Matrix3D, Xfer, XferMode, XferVersion};
use oxide_hour_data::armor::DAMAGE_TYPE_NAMES;
use oxide_hour_data::module::DISABLED_NAMES;
use oxide_hour_data::thing::{GeometryInfo, WEAPON_SET_NAMES};
use oxide_hour_data::weapon::OBJECT_STATUS_NAMES;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use std::collections::BTreeSet;
use std::io;

pub(crate) fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// One `XferVersion` the way every snapshot starts: written as `current`,
/// read as anything from 1 to `current`.
pub fn version(xfer: &mut dyn Xfer, current: XferVersion) -> io::Result<XferVersion> {
    let mut version = current;
    xfer.xfer_version(&mut version, current)?;
    Ok(version)
}

/// `xferUser` of a four-byte enum held as a `usize`.
pub fn xfer_enum(xfer: &mut dyn Xfer, value: &mut usize) -> io::Result<()> {
    let mut v = u32::try_from(*value).map_err(|_| invalid("an enum out of range"))?;
    xfer.xfer_unsigned_int(&mut v)?;
    *value = v as usize;
    Ok(())
}

/// `BitFlags<N>::xfer` version 1: the set bits' count, then each one's
/// name in bit order. `names[i]` names bit `i`.
pub fn xfer_bit_names(xfer: &mut dyn Xfer, bits: &mut u128, names: &[&str]) -> io::Result<()> {
    version(xfer, 1)?;
    if xfer.mode() == XferMode::Save {
        let set: Vec<usize> = (0..names.len())
            .filter(|&i| *bits & (1 << i) != 0)
            .collect();
        let mut count = set.len() as i32;
        xfer.xfer_int(&mut count)?;
        for i in set {
            xfer.xfer_ascii_string(&mut names[i].as_bytes().to_vec())?;
        }
    } else {
        let mut count = 0;
        xfer.xfer_int(&mut count)?;
        *bits = 0;
        for _ in 0..count.max(0) {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            let bit = names
                .iter()
                .position(|n| n.as_bytes() == name)
                .ok_or_else(|| {
                    invalid(format!(
                        "invalid bit name {}",
                        String::from_utf8_lossy(&name)
                    ))
                })?;
            *bits |= 1 << bit;
        }
    }
    Ok(())
}

/// [`xfer_bit_names`] for a mask held in a `u32`.
pub fn xfer_bit_names_u32(xfer: &mut dyn Xfer, bits: &mut u32, names: &[&str]) -> io::Result<()> {
    let mut wide = u128::from(*bits);
    xfer_bit_names(xfer, &mut wide, names)?;
    *bits = u32::try_from(wide).map_err(|_| invalid("a bit past 32"))?;
    Ok(())
}

/// `Xfer::xferUpgradeMask` version 1: the count of upgrades whose bit is
/// set, then their names, walking `TheUpgradeCenter`'s list (newest
/// template first, as `linkUpgrade` puts each at the front).
pub fn xfer_upgrade_mask(
    xfer: &mut dyn Xfer,
    mask: &mut crate::upgrade::UpgradeMask,
    upgrades: &oxide_hour_data::upgrade::UpgradeCenter,
) -> io::Result<()> {
    version(xfer, 1)?;
    if xfer.mode() == XferMode::Save {
        let set: Vec<&[u8]> = upgrades
            .templates
            .iter()
            .rev()
            .filter(|t| *mask & crate::upgrade::template_mask(t) != 0)
            .map(|t| t.name.as_slice())
            .collect();
        let mut count = set.len() as u16;
        xfer.xfer_unsigned_short(&mut count)?;
        for name in set {
            xfer.xfer_ascii_string(&mut name.to_vec())?;
        }
    } else {
        let mut count = 0u16;
        xfer.xfer_unsigned_short(&mut count)?;
        *mask = 0;
        for _ in 0..count {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            let template = upgrades
                .templates
                .iter()
                .find(|t| t.name == name)
                .ok_or_else(|| {
                    invalid(format!(
                        "Xfer::xferUpgradeMask - Unknown upgrade '{}'",
                        String::from_utf8_lossy(&name)
                    ))
                })?;
            *mask |= crate::upgrade::template_mask(template);
        }
    }
    Ok(())
}

/// `GeometryInfo::xfer` version 1. The bounding radii are what the
/// geometry gives; a load keeps the port's own.
pub fn xfer_geometry(xfer: &mut dyn Xfer, geometry: &mut GeometryInfo) -> io::Result<()> {
    version(xfer, 1)?;
    xfer_enum(xfer, &mut geometry.geometry_type)?;
    xfer.xfer_bool(&mut geometry.is_small)?;
    xfer.xfer_real(&mut geometry.height)?;
    xfer.xfer_real(&mut geometry.major_radius)?;
    xfer.xfer_real(&mut geometry.minor_radius)?;
    let mut circle = crate::minefield::bounding_circle_radius(geometry);
    let mut sphere = crate::physics::bounding_sphere_radius(geometry);
    xfer.xfer_real(&mut circle)?;
    xfer.xfer_real(&mut sphere)
}

/// `SightingInfo::xfer` version 1.
pub fn xfer_sighting(xfer: &mut dyn Xfer, sighting: &mut SightingInfo) -> io::Result<()> {
    version(xfer, 1)?;
    let [x, y, z] = sighting.location;
    let mut where_ = Coord3D { x, y, z };
    xfer.xfer_coord3d(&mut where_)?;
    sighting.location = [where_.x, where_.y, where_.z];
    xfer.xfer_real(&mut sighting.how_far)?;
    xfer.xfer_unsigned_short(&mut sighting.for_whom)?;
    xfer.xfer_unsigned_int(&mut sighting.data)
}

/// `WeaponStatus` as its enum's value.
fn status_value(status: WeaponStatus) -> u32 {
    match status {
        WeaponStatus::ReadyToFire => 0,
        WeaponStatus::OutOfAmmo => 1,
        WeaponStatus::BetweenFiringShots => 2,
        WeaponStatus::ReloadingClip => 3,
        WeaponStatus::PreAttack => 4,
    }
}

fn status_of(value: u32) -> io::Result<WeaponStatus> {
    Ok(match value {
        0 => WeaponStatus::ReadyToFire,
        1 => WeaponStatus::OutOfAmmo,
        2 => WeaponStatus::BetweenFiringShots,
        3 => WeaponStatus::ReloadingClip,
        4 => WeaponStatus::PreAttack,
        _ => return Err(invalid(format!("weapon status {value}"))),
    })
}

/// `Weapon::xfer` version 3. `m_suspendFXFrame` is the client's and
/// `m_pitchLimited` the template's; they are written as the template gives
/// them, and a load keeps neither.
pub(crate) fn xfer_weapon(
    xfer: &mut dyn Xfer,
    weapon: &mut Weapon,
    slot: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    version(xfer, 3)?;
    let mut name = ctx
        .name_keys
        .key_to_name(weapon.template)
        .map(<[u8]>::to_vec)
        .unwrap_or_default();
    xfer.xfer_ascii_string(&mut name)?;
    if xfer.mode() == XferMode::Load {
        let key = ctx.name_keys.name_to_key(&name);
        if ctx.weapons.get(key).is_none() {
            return Err(invalid(format!(
                "no weapon template {}",
                String::from_utf8_lossy(&name)
            )));
        }
        weapon.template = key;
    }
    let mut wslot = slot;
    xfer_enum(xfer, &mut wslot)?;
    let mut status = status_value(weapon.status);
    xfer.xfer_unsigned_int(&mut status)?;
    weapon.status = status_of(status)?;
    let mut ammo = weapon.ammo_in_clip as u32;
    xfer.xfer_unsigned_int(&mut ammo)?;
    weapon.ammo_in_clip = ammo as i32;
    xfer.xfer_unsigned_int(&mut weapon.when_we_can_fire_again)?;
    xfer.xfer_unsigned_int(&mut weapon.pre_attack_finished_frame)?;
    xfer.xfer_unsigned_int(&mut weapon.when_last_reload_started)?;
    xfer.xfer_unsigned_int(&mut weapon.last_fire_frame)?;
    let mut suspend_fx_frame = 0;
    xfer.xfer_unsigned_int(&mut suspend_fx_frame)?;
    xfer.xfer_object_id(&mut weapon.projectile_stream)?;
    let mut laser_unused = INVALID_ID;
    xfer.xfer_object_id(&mut laser_unused)?;
    xfer.xfer_int(&mut weapon.max_shot_count)?;
    let mut barrel = weapon.cur_barrel as i32;
    xfer.xfer_int(&mut barrel)?;
    weapon.cur_barrel = usize::try_from(barrel).map_err(|_| invalid("a negative barrel"))?;
    xfer.xfer_int(&mut weapon.num_shots_for_cur_barrel)?;
    let mut count = weapon.scatter_targets_unused.len() as u16;
    xfer.xfer_unsigned_short(&mut count)?;
    if xfer.mode() == XferMode::Save {
        for &target in &weapon.scatter_targets_unused {
            xfer.xfer_int(&mut (target as i32))?;
        }
    } else {
        weapon.scatter_targets_unused.clear();
        for _ in 0..count {
            let mut target = 0;
            xfer.xfer_int(&mut target)?;
            weapon
                .scatter_targets_unused
                .push(usize::try_from(target).map_err(|_| invalid("a negative scatter target"))?);
        }
    }
    let template = ctx.weapons.get(weapon.template);
    let mut pitch_limited = template.is_some_and(|t| {
        t.min_target_pitch > -std::f32::consts::PI || t.max_target_pitch < std::f32::consts::PI
    });
    xfer.xfer_bool(&mut pitch_limited)?;
    xfer.xfer_bool(&mut weapon.leech_range_active)
}

/// `Weapon::isDamageWeapon`.
fn is_damage_weapon(template: &oxide_hour_data::weapon::WeaponTemplate) -> bool {
    match DAMAGE_TYPE_NAMES.get(template.damage_type).copied() {
        Some("DEPLOY") | Some("DISARM") => true,
        Some("HACK") => false,
        _ => template.primary_damage > 0.0 || template.secondary_damage > 0.0,
    }
}

/// `WeaponSet::xfer` version 1: the template that owns the current set
/// and the set's conditions, each slot's weapon, the current slot, the
/// lock, and the totals `updateWeaponSet` keeps (written as the weapons
/// give them; the port works them out when asked).
fn xfer_weapon_set(
    xfer: &mut dyn Xfer,
    object: &mut Object,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    version(xfer, 1)?;
    let template = &ctx.things.templates[object.template];
    let set = &mut object.weapon_set;
    if xfer.mode() == XferMode::Save {
        let (mut name, mut conditions) = match set.set.filter(|_| set.made) {
            // The template whose block made the set, as
            // `WeaponTemplateSet::m_thingTemplate` names it.
            Some(i) => {
                let set = &template.weapon_sets[i];
                let owner = if set.owner.is_empty() {
                    template.name.clone()
                } else {
                    set.owner.clone()
                };
                (owner, set.conditions)
            }
            None => (Vec::new(), 0),
        };
        xfer.xfer_ascii_string(&mut name)?;
        xfer_bit_names(xfer, &mut conditions, &WEAPON_SET_NAMES)?;
    } else {
        let mut name = Vec::new();
        let mut conditions = 0;
        xfer.xfer_ascii_string(&mut name)?;
        xfer_bit_names(xfer, &mut conditions, &WEAPON_SET_NAMES)?;
        if name.is_empty() {
            set.made = false;
            set.set = None;
        } else {
            // `findTemplate(name)->findWeaponTemplateSet(flags)`: the
            // object's own copy of that template's set.
            let owned = |s: &oxide_hour_data::thing::WeaponTemplateSet| {
                if s.owner.is_empty() {
                    name == template.name
                } else {
                    s.owner == name
                }
            };
            let index = template
                .weapon_sets
                .iter()
                .position(|s| s.conditions == conditions && owned(s))
                .ok_or_else(|| {
                    invalid(format!(
                        "no weapon set of {} with the saved conditions on {}",
                        String::from_utf8_lossy(&name),
                        String::from_utf8_lossy(&template.name)
                    ))
                })?;
            set.made = true;
            set.set = Some(index);
        }
    }
    for (slot, weapon) in set.weapons.iter_mut().enumerate() {
        let mut has = weapon.is_some();
        xfer.xfer_bool(&mut has)?;
        if !has {
            if xfer.mode() == XferMode::Load {
                *weapon = None;
            }
            continue;
        }
        let w = weapon.get_or_insert_with(|| Weapon {
            template: 0,
            status: WeaponStatus::OutOfAmmo,
            ammo_in_clip: 0,
            when_we_can_fire_again: 0,
            when_last_reload_started: 0,
            last_fire_frame: 0,
            pre_attack_finished_frame: 0,
            cur_barrel: 0,
            num_shots_for_cur_barrel: 0,
            projectile_stream: INVALID_ID,
            max_shot_count: 0,
            scatter_targets_unused: Vec::new(),
            leech_range_active: false,
        });
        xfer_weapon(xfer, w, slot, ctx)?;
    }
    xfer_enum(xfer, &mut set.current)?;
    let mut lock = match set.lock {
        WeaponLock::NotLocked => 0,
        WeaponLock::Temporarily => 1,
        WeaponLock::Permanently => 2,
    };
    xfer_enum(xfer, &mut lock)?;
    set.lock = match lock {
        0 => WeaponLock::NotLocked,
        1 => WeaponLock::Temporarily,
        2 => WeaponLock::Permanently,
        _ => return Err(invalid(format!("weapon lock {lock}"))),
    };
    let (mut filled, mut anti, mut damage_weapon, mut damage_types) = (0u32, 0i32, false, 0u128);
    for (slot, weapon) in set.weapons.iter().enumerate() {
        let Some(weapon) = weapon else { continue };
        filled |= 1 << slot;
        if let Some(t) = ctx.weapons.get(weapon.template) {
            anti |= t.anti_mask as i32;
            damage_types |= 1 << t.damage_type;
            damage_weapon |= is_damage_weapon(t);
        }
    }
    xfer.xfer_unsigned_int(&mut filled)?;
    xfer.xfer_int(&mut anti)?;
    xfer.xfer_bool(&mut damage_weapon)?;
    xfer.xfer_bool(&mut damage_weapon)?;
    xfer_bit_names(xfer, &mut damage_types, &DAMAGE_TYPE_NAMES)
}

/// `Object`'s private status bits, as `m_privateStatus` holds them.
const PRIVATE_EFFECTIVELY_DEAD: u8 = 1 << 0;
const PRIVATE_UNDETECTED_DEFECTOR: u8 = 1 << 1;
const PRIVATE_CAPTURED: u8 = 1 << 2;
const PRIVATE_OFF_MAP: u8 = 1 << 3;

/// The object's transform as `Thing::setOrientation` or the rotation the
/// port keeps builds it, with the position.
fn transform(object: &Object) -> Matrix3D {
    let p = object.position;
    let r = object.rotation.unwrap_or_else(|| {
        let (s, c) = object.orientation.sin_cos();
        [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
    });
    Matrix3D([
        [r[0][0], r[0][1], r[0][2], p[0]],
        [r[1][0], r[1][1], r[1][2], p[1]],
        [r[2][0], r[2][1], r[2][2], p[2]],
    ])
}

/// What one object's load leaves for when every object is loaded.
#[derive(Debug, Default)]
struct ObjectPending {
    object: usize,
    contained_by: ObjectId,
}

/// `Object::xfer` version 9 into an object already in the list, its
/// modules included.
pub fn xfer_object(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    index: usize,
    ctx: &mut NewObjectContext<'_>,
    triggers: &[PolygonTrigger],
    missing: &mut BTreeSet<Vec<u8>>,
) -> io::Result<ObjectId> {
    version(xfer, 9)?;
    let saving = xfer.mode() == XferMode::Save;
    let object = &mut list.objects[index];
    let mut id = object.id;
    xfer.xfer_object_id(&mut id)?;
    if id != object.id {
        return Err(invalid(format!(
            "object {id} loaded into object {}",
            object.id
        )));
    }
    let mut matrix = transform(object);
    xfer.xfer_matrix3d(&mut matrix)?;
    if !saving {
        object.position = [matrix.0[0][3], matrix.0[1][3], matrix.0[2][3]];
        object.orientation = matrix.0[1][0].atan2(matrix.0[0][0]);
        object.rotation = Some([
            [matrix.0[0][0], matrix.0[0][1], matrix.0[0][2]],
            [matrix.0[1][0], matrix.0[1][1], matrix.0[1][2]],
            [matrix.0[2][0], matrix.0[2][1], matrix.0[2][2]],
        ]);
        object.altitude_cache.set(None);
    }
    let mut team_id = ctx.teams.teams[object.team].id;
    xfer.xfer_unsigned_int(&mut team_id)?;
    xfer.xfer_object_id(&mut object.producer)?;
    xfer.xfer_object_id(&mut object.builder)?;
    // The drawable is the client's: its ID is the object's.
    let mut drawable = object.id;
    xfer.xfer_drawable_id(&mut drawable)?;
    xfer.xfer_ascii_string(&mut object.name)?;
    let private_bit = crate::capture::UNDETECTED_DEFECTOR;
    let mut status = object.status & !private_bit;
    xfer_bit_names(xfer, &mut status, &OBJECT_STATUS_NAMES)?;
    let mut script_status = u8::try_from(object.script_status).unwrap_or(u8::MAX);
    xfer.xfer_unsigned_byte(&mut script_status)?;
    let mut private = (if object.effectively_dead {
        PRIVATE_EFFECTIVELY_DEAD
    } else {
        0
    }) | (if object.status & private_bit != 0 {
        PRIVATE_UNDETECTED_DEFECTOR
    } else {
        0
    }) | (if object.captured { PRIVATE_CAPTURED } else { 0 })
        | (if object.off_map { PRIVATE_OFF_MAP } else { 0 });
    xfer.xfer_unsigned_byte(&mut private)?;
    if !saving {
        object.status = status
            | if private & PRIVATE_UNDETECTED_DEFECTOR != 0 {
                private_bit
            } else {
                0
            };
        object.script_status = u32::from(script_status);
        object.effectively_dead = private & PRIVATE_EFFECTIVELY_DEAD != 0;
        object.captured = private & PRIVATE_CAPTURED != 0;
        object.off_map = private & PRIVATE_OFF_MAP != 0;
        // `setOrRestoreTeam` with the team restored: the team's member
        // lists are the team factory's, which keeps them.
        object.team = ctx
            .teams
            .find_team_by_id(team_id)
            .ok_or_else(|| invalid("Object::xfer - Unable to load team"))?;
    }
    xfer_geometry(xfer, &mut object.geometry)?;
    xfer_sighting(xfer, &mut object.sightings.look)?;
    xfer_sighting(xfer, &mut object.sightings.reveal_all_look)?;
    xfer_sighting(xfer, &mut object.sightings.shroud)?;
    for spied in &mut object.vision_spied_by {
        xfer.xfer_int(spied)?;
    }
    xfer.xfer_unsigned_short(&mut object.vision_spied_mask)?;
    xfer.xfer_real(&mut object.vision_range)?;
    xfer.xfer_real(&mut object.shroud_clearing_range)?;
    xfer.xfer_real(&mut object.shroud_range)?;
    xfer_bit_names_u32(xfer, &mut object.disabled_mask, &DISABLED_NAMES)?;
    // `m_singleUseCommandUsed`: the port's single use commands are its
    // special powers' own.
    let mut single_use_command_used = false;
    xfer.xfer_bool(&mut single_use_command_used)?;
    for till in &mut object.disabled_till_frame {
        xfer.xfer_unsigned_int(till)?;
    }
    // `m_smcUntil`: `ObjectSMCHelper`'s timer, which the port runs from
    // the helper's own schedule: `setSpecialModelConditionState` sleeps it
    // until `m_smcUntil`, and `clearSpecialModelConditionStates` sets
    // NEVER (0), as the constructor does.
    let wake = object
        .modules
        .iter()
        .find(|m| matches!(m.kind, ModuleKind::Helper(Helper::SpecialModelCondition)))
        .and_then(|m| m.update.as_ref())
        .map_or(UPDATE_SLEEP_FOREVER, |u| u.next_call_frame_and_phase >> 2);
    let mut smc_until = if wake >= UPDATE_SLEEP_FOREVER {
        0
    } else {
        wake
    };
    xfer.xfer_unsigned_int(&mut smc_until)?;
    // ExperienceTracker::xfer version 1.
    version(xfer, 1)?;
    xfer_enum(xfer, &mut object.veterancy_level)?;
    xfer.xfer_int(&mut object.experience)?;
    xfer.xfer_object_id(&mut object.experience_sink)?;
    xfer.xfer_real(&mut object.experience_scalar)?;
    let container = object.contained_by.filter(|_| saving);
    let mut contained_by = container.map_or(INVALID_ID, |c| list.objects[c].id);
    let object = &mut list.objects[index];
    xfer.xfer_object_id(&mut contained_by)?;
    xfer.xfer_unsigned_int(&mut object.contained_by_frame)?;
    xfer.xfer_real(&mut object.construction_percent)?;
    xfer_upgrade_mask(xfer, &mut object.upgrades_completed, ctx.upgrades)?;
    xfer.xfer_ascii_string(&mut object.original_team_name)?;
    // `m_indicatorColor` and `m_healthBoxOffset` are the client's.
    let mut indicator_color = 0;
    xfer.xfer_color(&mut indicator_color)?;
    let mut health_box_offset = Coord3D::default();
    xfer.xfer_coord3d(&mut health_box_offset)?;
    let mut areas = object.trigger_info.len() as i8;
    xfer.xfer_byte(&mut areas)?;
    xfer.xfer_unsigned_int(&mut object.entered_or_exited_frame)?;
    let mut i_pos = ICoord3D {
        x: object.i_pos[0],
        y: object.i_pos[1],
        z: 0,
    };
    xfer.xfer_icoord3d(&mut i_pos)?;
    object.i_pos = [i_pos.x, i_pos.y];
    if !(0..=5).contains(&areas) {
        return Err(invalid(format!(
            "Invalid m_numTriggerAreasActive = {areas}, max is 5"
        )));
    }
    if !saving {
        object.trigger_info.resize(
            areas as usize,
            crate::object::TriggerAreaInfo {
                entered: false,
                exited: false,
                is_inside: false,
                trigger: 0,
            },
        );
    }
    for info in &mut object.trigger_info {
        let mut name = triggers
            .get(info.trigger)
            .map(|t| t.trigger_name.clone())
            .unwrap_or_default();
        xfer.xfer_ascii_string(&mut name)?;
        if !saving {
            info.trigger = triggers
                .iter()
                .position(|t| t.trigger_name == name)
                .ok_or_else(|| invalid("an unknown trigger area"))?;
        }
        for flag in [&mut info.entered, &mut info.exited, &mut info.is_inside] {
            let mut byte = i8::from(*flag);
            xfer.xfer_byte(&mut byte)?;
            *flag = byte != 0;
        }
    }
    let mut layer = usize::from(object.layer);
    xfer_enum(xfer, &mut layer)?;
    object.layer = u8::try_from(layer).map_err(|_| invalid("a layer out of range"))?;
    // `m_destinationLayer`: the port keeps it in the AI's state, unset (the
    // constructor leaves it zero, LAYER_INVALID) until a goal sets it.
    let ai = object.modules.iter_mut().find_map(|m| match &mut m.state {
        crate::module::ModuleState::Ai(ai) => Some(ai),
        _ => None,
    });
    let mut destination_layer = ai
        .as_ref()
        .and_then(|ai| ai.destination_layer)
        .map_or(0, usize::from);
    xfer_enum(xfer, &mut destination_layer)?;
    if !saving {
        if let Some(ai) = ai {
            ai.destination_layer = (destination_layer != 0)
                .then(|| u8::try_from(destination_layer))
                .transpose()
                .map_err(|_| invalid("a destination layer out of range"))?;
        }
    }
    xfer.xfer_bool(&mut object.is_selectable)?;
    xfer.xfer_unsigned_int(&mut object.safe_occlusion_frame)?;
    xfer.xfer_unsigned_int(&mut object.formation_id)?;
    if object.formation_id != crate::object::NO_FORMATION_ID {
        let [x, y] = object.formation_offset;
        let mut offset = Coord2D { x, y };
        xfer.xfer_coord2d(&mut offset)?;
        object.formation_offset = [offset.x, offset.y];
    }

    xfer_modules(xfer, list, index, ctx, missing)?;

    let object = &mut list.objects[index];
    xfer.xfer_object_id(&mut object.sole_healing_benefactor)?;
    xfer.xfer_unsigned_int(&mut object.sole_healing_benefactor_expiration_frame)?;
    xfer_bit_names_u32(xfer, &mut object.weapon_set_flags, &WEAPON_SET_NAMES)?;
    xfer.xfer_unsigned_int(&mut object.weapon_bonus_condition)?;
    xfer.xfer_user(&mut object.last_weapon_condition)?;
    xfer_weapon_set(xfer, object, ctx)?;
    // `m_specialPowerBits`: the port asks the special power modules, which
    // `onObjectCreated` sets the bits from (Object.cpp:555-568).
    let mut special_power_bits = 0u128;
    for m in 0..list.objects[index].modules.len() {
        let power = crate::upgrade::module_data(list, ctx, index, m)
            .and_then(|d| d.special_power_module())
            .and_then(|d| d.special_power.as_deref())
            .and_then(|name| ctx.special_powers.find(name));
        if let Some(power) = power {
            special_power_bits |= 1 << power.power_type;
        }
    }
    xfer_bit_names(
        xfer,
        &mut special_power_bits,
        &oxide_hour_data::special_power::SPECIAL_POWER_NAMES,
    )?;
    let object = &mut list.objects[index];
    xfer.xfer_ascii_string(&mut object.command_set_override)?;
    let mut modules_ready = true;
    xfer.xfer_bool(&mut modules_ready)?;
    xfer.xfer_bool(&mut object.is_receiving_difficulty_bonus)?;
    Ok(contained_by)
}

/// The module tag of an object's module.
pub fn module_tag<'a>(object: &Object, module: usize, ctx: &'a NewObjectContext<'_>) -> &'a [u8] {
    match object.modules[module].kind {
        ModuleKind::Helper(helper) => helper.tag(),
        ModuleKind::Behavior(i) => &ctx.things.templates[object.template].behavior_modules[i].tag,
    }
}

/// The class name of an object's module (`ObjectSMCHelper`,
/// `AIUpdateInterface`, ...).
pub fn module_class<'a>(object: &Object, module: usize, ctx: &'a NewObjectContext<'_>) -> &'a [u8] {
    match object.modules[module].kind {
        ModuleKind::Helper(helper) => helper.class_name(),
        ModuleKind::Behavior(i) => &ctx.things.templates[object.template].behavior_modules[i].name,
    }
}

/// The module part of `Object::xfer`: the module count, then each module's
/// tag and its `xfer` in a block. A load finds each by its tag and skips
/// one the object does not have.
fn xfer_modules(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    index: usize,
    ctx: &mut NewObjectContext<'_>,
    missing: &mut BTreeSet<Vec<u8>>,
) -> io::Result<()> {
    let mut count = u16::try_from(list.objects[index].modules.len())
        .map_err(|_| invalid("too many modules"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    for i in 0..usize::from(count) {
        let module = if xfer.mode() == XferMode::Save {
            let mut tag = module_tag(&list.objects[index], i, ctx).to_vec();
            xfer.xfer_ascii_string(&mut tag)?;
            Some(i)
        } else {
            let mut tag = Vec::new();
            xfer.xfer_ascii_string(&mut tag)?;
            let object = &list.objects[index];
            (0..object.modules.len()).find(|&m| module_tag(object, m, ctx) == tag)
        };
        let size = xfer.begin_block()?;
        match module {
            Some(m) => {
                let class = module_class(&list.objects[index], m, ctx).to_vec();
                match crate::module_xfer::module_xfer_fn(&class) {
                    Some(f) if xfer.mode() == XferMode::Save || size > 0 => {
                        let mut args = crate::module_xfer::ModuleXferArgs {
                            list: &mut *list,
                            ctx: &mut *ctx,
                            object: index,
                            module: m,
                        };
                        f(xfer, &mut args).map_err(|e| {
                            let template = ctx.things.templates[list.objects[index].template]
                                .name
                                .clone();
                            io::Error::new(
                                e.kind(),
                                format!(
                                    "{} of {}: {e}",
                                    String::from_utf8_lossy(&class),
                                    String::from_utf8_lossy(&template)
                                ),
                            )
                        })?;
                    }
                    Some(_) => {}
                    None => {
                        missing.insert(class);
                        xfer.skip(size)?;
                    }
                }
            }
            None => xfer.skip(size)?,
        }
        xfer.end_block()?;
    }
    Ok(())
}

/// The objects' part of `GameLogic::xfer`, with the objects' own extras.
#[derive(Debug, Default)]
pub struct ObjectsSnapshot<'t> {
    pub triggers: &'t [PolygonTrigger],
    /// The module classes saved or loaded without a layout of their own.
    pub missing: BTreeSet<Vec<u8>>,
    /// For a load, where the saved objects are made
    /// ([`crate::world_xfer`]); without it they load in place, into the
    /// game's own objects.
    pub slab: Option<crate::world_xfer::Slab>,
    pending: Vec<ObjectPending>,
}

impl<'t> ObjectsSnapshot<'t> {
    pub fn new(triggers: &'t [PolygonTrigger]) -> Self {
        Self {
            triggers,
            missing: BTreeSet::new(),
            slab: None,
            pending: Vec::new(),
        }
    }

    /// `Object::loadPostProcess` for every loaded object: its container
    /// by ID.
    pub fn load_post_process(&mut self, list: &mut ObjectList) -> io::Result<()> {
        for p in std::mem::take(&mut self.pending) {
            let container = if p.contained_by == INVALID_ID {
                None
            } else {
                Some(list.find(p.contained_by).ok_or_else(|| {
                    invalid(format!("contained by a missing object {}", p.contained_by))
                })?)
            };
            list.set_contained_by(p.object, container);
        }
        Ok(())
    }
}

/// The objects as `GameLogic`'s list walks them, newest first.
pub(crate) fn listed(list: &ObjectList) -> Vec<usize> {
    list.registered
        .iter()
        .rev()
        .copied()
        .filter(|&i| list.objects[i].id != INVALID_ID)
        .collect()
}

/// `xferObjectTOC` version 1: each template the listed objects use, with
/// the ID its objects name it by, in first use order.
fn xfer_object_toc(
    xfer: &mut dyn Xfer,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
) -> io::Result<Vec<(Vec<u8>, u16)>> {
    version(xfer, 1)?;
    let mut toc: Vec<(Vec<u8>, u16)> = Vec::new();
    if xfer.mode() == XferMode::Save {
        for i in listed(list) {
            let name = &ctx.things.templates[list.objects[i].template].name;
            if !toc.iter().any(|(n, _)| n == name) {
                let id = toc.len() as u16 + 1;
                toc.push((name.clone(), id));
            }
        }
    }
    let mut count = toc.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if xfer.mode() == XferMode::Save {
        for (name, id) in &mut toc {
            xfer.xfer_ascii_string(name)?;
            xfer.xfer_unsigned_short(id)?;
        }
    } else {
        for _ in 0..count {
            let (mut name, mut id) = (Vec::new(), 0);
            xfer.xfer_ascii_string(&mut name)?;
            xfer.xfer_unsigned_short(&mut id)?;
            toc.push((name, id));
        }
    }
    Ok(toc)
}

impl ObjectsSnapshot<'_> {
    /// The load of `GameLogic::xfer` after `prepareLogicForObjectLoad`:
    /// each saved object made in its slot from its table of contents
    /// entry's template (`newObject`), then its `Object::xfer`. The list
    /// then lists them in the saved order.
    #[allow(clippy::too_many_arguments)]
    fn load_fresh(
        &mut self,
        xfer: &mut dyn Xfer,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        toc: &[(Vec<u8>, u16)],
        count: u32,
        slots: Vec<(usize, ObjectId)>,
        neutral: usize,
    ) -> io::Result<()> {
        if count as usize != slots.len() {
            return Err(invalid(format!(
                "{count} saved objects, {} in the slab",
                slots.len()
            )));
        }
        for &(slot, id) in &slots {
            let mut toc_id = 0;
            xfer.xfer_unsigned_short(&mut toc_id)?;
            let name = &toc
                .iter()
                .find(|(_, id)| *id == toc_id)
                .ok_or_else(|| {
                    invalid(format!(
                        "GameLogic::xfer - No TOC entry match for id '{toc_id}'"
                    ))
                })?
                .0;
            let template = ctx.things.find_index(name).ok_or_else(|| {
                invalid(format!(
                    "GameLogic::xfer - Unrecognized thing template name '{}'",
                    String::from_utf8_lossy(name)
                ))
            })?;
            crate::world_xfer::make_loaded_object(list, ctx, slot, id, template, neutral)?;
            xfer.begin_block()?;
            let contained_by =
                xfer_object(xfer, list, slot, ctx, self.triggers, &mut self.missing)?;
            xfer.end_block()?;
            self.pending.push(ObjectPending {
                object: slot,
                contained_by,
            });
        }
        list.registered = slots.iter().rev().map(|&(slot, _)| slot).collect();
        list.set_slots_in_use(slots.iter().map(|&(slot, _)| slot).collect());
        Ok(())
    }
}

impl ObjectsXfer for ObjectsSnapshot<'_> {
    fn xfer_objects(
        &mut self,
        xfer: &mut dyn Xfer,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
    ) -> io::Result<()> {
        let toc = xfer_object_toc(xfer, list, ctx)?;
        let objects = listed(list);
        let mut count = objects.len() as u32;
        xfer.xfer_unsigned_int(&mut count)?;
        if xfer.mode() == XferMode::Save {
            for &i in &objects {
                let name = &ctx.things.templates[list.objects[i].template].name;
                let mut toc_id = toc.iter().find(|(n, _)| n == name).map_or(0, |e| e.1);
                xfer.xfer_unsigned_short(&mut toc_id)?;
                xfer.begin_block()?;
                xfer_object(xfer, list, i, ctx, self.triggers, &mut self.missing)?;
                xfer.end_block()?;
            }
            return Ok(());
        }
        if let Some(slab) = &self.slab {
            let (slots, neutral) = (slab.slots.clone(), slab.neutral);
            return self.load_fresh(xfer, list, ctx, &toc, count, slots, neutral);
        }
        if count as usize != objects.len() {
            return Err(invalid(format!(
                "{count} saved objects, {} in the list loaded into",
                objects.len()
            )));
        }
        for &i in &objects {
            let mut toc_id = 0;
            xfer.xfer_unsigned_short(&mut toc_id)?;
            let name = &toc
                .iter()
                .find(|(_, id)| *id == toc_id)
                .ok_or_else(|| {
                    invalid(format!(
                        "GameLogic::xfer - No TOC entry match for id '{toc_id}'"
                    ))
                })?
                .0;
            if *name != ctx.things.templates[list.objects[i].template].name {
                return Err(invalid(
                    "a saved object's template is not the listed object's",
                ));
            }
            xfer.begin_block()?;
            let contained_by = xfer_object(xfer, list, i, ctx, self.triggers, &mut self.missing)?;
            xfer.end_block()?;
            self.pending.push(ObjectPending {
                object: i,
                contained_by,
            });
        }
        Ok(())
    }
}

/// The model, shadow, anims and final FX a CreateDebris nugget picked for
/// a debris object, which retail's `W3DDebrisDraw` keeps on the client.
fn xfer_debris(
    xfer: &mut dyn Xfer,
    debris: &mut Option<Box<crate::object::DebrisArt>>,
) -> io::Result<()> {
    let mut has = debris.is_some();
    xfer.xfer_bool(&mut has)?;
    if !has {
        *debris = None;
        return Ok(());
    }
    let d = debris.get_or_insert_with(|| {
        Box::new(crate::object::DebrisArt {
            model: Vec::new(),
            house_colored: false,
            shadow_type: 0,
            anims: None,
            fx_final: None,
        })
    });
    xfer.xfer_ascii_string(&mut d.model)?;
    xfer.xfer_bool(&mut d.house_colored)?;
    xfer.xfer_unsigned_int(&mut d.shadow_type)?;
    let mut has_anims = d.anims.is_some();
    xfer.xfer_bool(&mut has_anims)?;
    if has_anims {
        for anim in d.anims.get_or_insert_with(Default::default) {
            xfer.xfer_ascii_string(anim)?;
        }
    } else {
        d.anims = None;
    }
    let mut fx = d.fx_final.unwrap_or(0);
    let mut has_fx = d.fx_final.is_some();
    xfer.xfer_bool(&mut has_fx)?;
    if has_fx {
        xfer.xfer_unsigned_int(&mut fx)?;
    }
    d.fx_final = has_fx.then_some(fx);
    Ok(())
}

/// What the port keeps of an object that `Object::xfer` does not carry
/// exactly, as one block of the port's own per object in list order.
pub fn xfer_object_extras(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    // Version 2 adds the debris art a CreateDebris nugget gave the object;
    // version 3 whether a container's update has pruned it as a dead wanter;
    // version 4 the deleted wanters a Chinook still counts.
    let extras_version = version(xfer, 4)?;
    let objects = listed(list);
    let mut count = objects.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if count as usize != objects.len() {
        return Err(invalid("the extras' object count is not the list's"));
    }
    for i in objects {
        let object = &mut list.objects[i];
        let mut id = object.id;
        xfer.xfer_object_id(&mut id)?;
        if id != object.id {
            return Err(invalid("the extras' objects are not the list's"));
        }
        xfer.xfer_real(&mut object.orientation)?;
        let mut has_rotation = object.rotation.is_some();
        xfer.xfer_bool(&mut has_rotation)?;
        if has_rotation {
            let r = object.rotation.get_or_insert([[0.0; 3]; 3]);
            for c in r.iter_mut().flatten() {
                xfer.xfer_real(c)?;
            }
        } else {
            object.rotation = None;
        }
        let mut altitude = object.altitude_cache.get();
        let mut has_altitude = altitude.is_some();
        xfer.xfer_bool(&mut has_altitude)?;
        if has_altitude {
            let a = altitude.get_or_insert(0.0);
            xfer.xfer_real(a)?;
        } else {
            altitude = None;
        }
        object.altitude_cache.set(altitude);
        xfer_sighting(xfer, &mut object.sightings.value)?;
        xfer_sighting(xfer, &mut object.sightings.threat)?;
        for bits in [&mut object.time_and_weather, &mut object.module_conditions] {
            let mut halves = [(*bits >> 64) as u64 as i64, *bits as u64 as i64];
            for h in &mut halves {
                xfer.xfer_int64(h)?;
            }
            *bits = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
        }
        let mut status = object.status;
        let mut halves = [(status >> 64) as u64 as i64, status as u64 as i64];
        for h in &mut halves {
            xfer.xfer_int64(h)?;
        }
        status = (u128::from(halves[0] as u64) << 64) | u128::from(halves[1] as u64);
        object.status = status;
        xfer.xfer_unsigned_int(&mut object.defection_detection_end)?;
        // The offset stays after its formation is gone; retail writes it
        // only while there is one.
        for c in &mut object.formation_offset {
            xfer.xfer_real(c)?;
        }
        xfer.xfer_unsigned_int(&mut object.script_status)?;
        let mut areas = object.trigger_info.len() as u32;
        xfer.xfer_unsigned_int(&mut areas)?;
        for info in &mut object.trigger_info {
            let mut trigger = info.trigger;
            xfer_enum(xfer, &mut trigger)?;
            info.trigger = trigger;
        }
        if extras_version >= 2 {
            xfer_debris(xfer, &mut object.debris)?;
        } else {
            object.debris = None;
        }
        // `OpenContain::xfer` saves `m_objectEnterExitInfo`, from which
        // `pruneDeadWanters` has already erased a dead wanter; the port
        // derives that map from AI states, so it keeps the erasure as the
        // wanter's own mark.
        if extras_version >= 3 {
            xfer.xfer_bool(&mut object.enter_exit_pruned)?;
        } else {
            object.enter_exit_pruned = false;
        }
        // The rest of `m_objectEnterExitInfo`: deleted wanters not yet
        // pruned (`keep_deleted_wanter`).
        if extras_version >= 4 {
            let mut stale = object.stale_wanters.len() as u32;
            xfer.xfer_unsigned_int(&mut stale)?;
            object.stale_wanters.resize(stale as usize, 0);
            for id in &mut object.stale_wanters {
                xfer.xfer_unsigned_int(id)?;
            }
        } else {
            object.stale_wanters.clear();
        }
        // Each module's extras, in a block.
        let mut modules = object.modules.len() as u16;
        xfer.xfer_unsigned_short(&mut modules)?;
        if usize::from(modules) != object.modules.len() {
            return Err(invalid("the extras' modules are not the object's"));
        }
        for m in 0..usize::from(modules) {
            let size = xfer.begin_block()?;
            let class = module_class(&list.objects[i], m, ctx);
            // An empty block on a load is a save from before the class had
            // extras: the module keeps what its own load left.
            let empty = xfer.mode() == XferMode::Load && size == 0;
            if let Some(extras) = crate::module_xfer::module_xfer(class)
                .and_then(|x| x.extras)
                .filter(|_| !empty)
            {
                let mut args = crate::module_xfer::ModuleXferArgs {
                    list: &mut *list,
                    ctx: &mut *ctx,
                    object: i,
                    module: m,
                };
                extras(xfer, &mut args)?;
            }
            xfer.end_block()?;
        }
    }
    Ok(())
}
