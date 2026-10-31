// Based on EA's Weapon.cpp and FireWeaponUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Weapon`: a weapon's ammunition and timing, and firing one without a
//! target. Its shot, for now, is one dealing its damage around the firer
//! at once; projectiles, lasers, scatter, delayed damage and the rest are
//! errors. Fire effects and recoil are the client's. The barrels only
//! choose where those appear, so they are not kept.
use crate::body::{self, DamageInfo};
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition;
use crate::player::Relationship;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::FireWeaponUpdateModuleData;
use iron_dunes_data::weapon::{
    WeaponBonus, WeaponTemplate, WEAPON_BONUS_FIELD_NAMES, WEAPON_BONUS_NAMES,
};
use std::f32::consts::PI;
use std::io;

/// `WeaponBonus::Field`.
const BONUS_DAMAGE: usize = 0;
const BONUS_RADIUS: usize = 1;
const BONUS_RATE_OF_FIRE: usize = 3;

/// `WeaponAffectsMaskType`.
const WEAPON_AFFECTS_SELF: u32 = 1 << 0;
const WEAPON_AFFECTS_ALLIES: u32 = 1 << 1;
const WEAPON_AFFECTS_ENEMIES: u32 = 1 << 2;
const WEAPON_AFFECTS_NEUTRALS: u32 = 1 << 3;
const WEAPON_KILLS_SELF: u32 = 1 << 4;
const WEAPON_DOESNT_AFFECT_SIMILAR: u32 = 1 << 5;
const WEAPON_DOESNT_AFFECT_AIRBORNE: u32 = 1 << 6;

fn unsupported(message: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// `WeaponStatus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WeaponStatus {
    ReadyToFire,
    OutOfAmmo,
    BetweenFiringShots,
    ReloadingClip,
}

/// `Weapon`, as far as a weapon fired without a target reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Weapon {
    /// `m_template`'s name.
    pub template: NameKey,
    pub status: WeaponStatus,
    pub ammo_in_clip: i32,
    pub when_we_can_fire_again: u32,
    pub when_last_reload_started: u32,
    pub last_fire_frame: u32,
}

impl Weapon {
    /// The constructor (empty, you must reload before use) and
    /// `loadAmmoNow`: a whole clip with no delay, unlimited if the clip
    /// has no size.
    pub(crate) fn loaded(template: &WeaponTemplate, now: u32) -> Self {
        Self {
            template: template.name_key,
            status: WeaponStatus::ReloadingClip,
            ammo_in_clip: if template.clip_size > 0 {
                template.clip_size
            } else {
                i32::MAX
            },
            when_we_can_fire_again: now,
            when_last_reload_started: now,
            last_fire_frame: 0,
        }
    }

    /// `getStatus`: ready, or out of ammo, once its time has come.
    fn get_status(&mut self, now: u32) -> WeaponStatus {
        if now >= self.when_we_can_fire_again {
            self.status = if self.ammo_in_clip > 0 {
                WeaponStatus::ReadyToFire
            } else {
                WeaponStatus::OutOfAmmo
            };
        }
        self.status
    }
}

/// `Weapon::computeBonus`: every bonus at 1, plus each of the object's
/// conditions' amounts over 1, from the game's set and the weapon's own.
/// What a container passes to its riders is not ported.
fn compute_bonus(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: &WeaponTemplate,
) -> io::Result<WeaponBonus> {
    let o = &list.objects[object];
    if o.contained_by.is_some() {
        return Err(unsupported(
            "the weapon bonuses a container passes to its riders are not ported",
        ));
    }
    let mut bonus = [1.0; WEAPON_BONUS_FIELD_NAMES.len()];
    let flags = o.weapon_bonus_condition;
    let mut append = |set: &[WeaponBonus; WEAPON_BONUS_NAMES.len()]| {
        for (i, condition) in set.iter().enumerate() {
            if flags & (1 << i) != 0 {
                for f in 0..bonus.len() {
                    bonus[f] += condition[f] - 1.0;
                }
            }
        }
    };
    append(&ctx.minefield.weapon_bonus_set);
    if let Some(extra) = &template.extra_bonus {
        append(extra);
    }
    Ok(bonus)
}

/// `FireWeaponUpdate::update`, every frame: after its first delay, a
/// ready weapon on a finished object fires where the object is, unless the
/// object's real weapons fired too recently. (They do not fire yet, so
/// the last shot is always at frame 0, as it starts.)
pub(crate) fn update_fire_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &FireWeaponUpdateModuleData,
) -> io::Result<()> {
    let now = ctx.frame;
    let ModuleState::FireWeapon {
        weapon,
        initial_delay_frame,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a FireWeaponUpdate");
    };
    if now < *initial_delay_frame {
        return Ok(());
    }
    let Some(weapon) = weapon else {
        return Ok(());
    };
    if weapon.get_status(now) != WeaponStatus::ReadyToFire {
        return Ok(());
    }
    if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(());
    }
    if data.exclusive_weapon_delay > 0 && now < data.exclusive_weapon_delay {
        return Ok(());
    }
    force_fire_weapon(list, ctx, object, module)
}

/// `Weapon::forceFireWeapon` of a `FireWeaponUpdate`'s weapon, at the
/// object's position, ignoring ranges: `privateFireWeapon` then
/// `fireWeaponTemplate`, which deals the damage, and the ammunition and
/// delay after the shot.
fn force_fire_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<()> {
    let weapons = ctx.weapons;
    let key = match &list.objects[object].modules[module].state {
        ModuleState::FireWeapon {
            weapon: Some(weapon),
            ..
        } => weapon.template,
        _ => unreachable!("a FireWeaponUpdate with a weapon"),
    };
    let template = weapons.get(key).expect("a weapon's template");
    if template.leech_range_weapon {
        return Err(unsupported("a leech range weapon is not ported"));
    }
    if matches!(DAMAGE_TYPE_NAMES[template.damage_type], "DEPLOY" | "DISARM") {
        return Err(unsupported(
            "firing a deploying or disarming weapon is not ported",
        ));
    }
    let bonus = compute_bonus(list, ctx, object, template)?;
    if !template.scatter_targets.is_empty() {
        return Err(unsupported("a weapon's scatter targets are not ported"));
    }
    fire_at_self(list, ctx, object, template, &bonus)?;

    let now = ctx.frame;
    let weapon = fire_weapon_state(list, object, module);
    weapon.last_fire_frame = now;
    weapon.ammo_in_clip -= 1;
    if weapon.ammo_in_clip <= 0 {
        return Err(unsupported("a weapon emptying its clip is not ported"));
    }
    weapon.status = WeaponStatus::BetweenFiringShots;
    // getDelayBetweenShots.
    let (min, max) = (
        template.min_delay_between_shots,
        template.max_delay_between_shots,
    );
    let delay = if min == max {
        min
    } else {
        ctx.random.inclusive_i32(min, max)
    };
    let delay = (delay as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as i32;
    let weapon = fire_weapon_state(list, object, module);
    weapon.when_last_reload_started = now;
    weapon.when_we_can_fire_again = now.wrapping_add_signed(delay);
    Ok(())
}

fn fire_weapon_state(list: &mut ObjectList, object: usize, module: usize) -> &mut Weapon {
    let ModuleState::FireWeapon {
        weapon: Some(weapon),
        ..
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a FireWeaponUpdate with a weapon");
    };
    weapon
}

/// `WeaponTemplate::fireWeaponTemplate` at the firer's own position: no
/// target to scatter from, no way to go, so the damage comes at once.
/// The fire object creation list, a scatter radius, a projectile and a
/// laser are not ported.
fn fire_at_self(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &WeaponTemplate,
    bonus: &WeaponBonus,
) -> io::Result<()> {
    if template.fire_ocl_names.iter().any(|n| !n.is_empty()) {
        return Err(unsupported(
            "a weapon's fire object creation list is not ported",
        ));
    }
    if template.scatter_radius > 0.0 {
        return Err(unsupported("a weapon's scatter radius is not ported"));
    }
    if !template.projectile_name.is_empty() {
        return Err(unsupported("firing a projectile is not ported"));
    }
    if !template.laser_name.is_empty() {
        return Err(unsupported("firing a laser is not ported"));
    }
    let pos = list.objects[object].position;
    deal_damage(list, ctx, object, template, pos, bonus)
}

/// `WeaponTemplate::dealDamageInternal` around a position, with no
/// primary victim: each object within the damage radius (bounding spheres,
/// in three dimensions) the weapon affects takes the primary damage within
/// the primary radius and the secondary beyond. With no radius, there is no
/// one to hit. Historic bonuses, killing itself, directional damage and
/// shock waves are not ported.
fn deal_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    pos: [f32; 3],
    bonus: &WeaponBonus,
) -> io::Result<()> {
    if template.historic_bonus_count > 0 {
        return Err(unsupported("a weapon's historic bonus is not ported"));
    }
    let affects = template.affects_mask;
    if affects & WEAPON_KILLS_SELF != 0 {
        return Err(unsupported("a weapon that kills its firer is not ported"));
    }
    let primary_radius = template.primary_damage_radius * bonus[BONUS_RADIUS];
    let secondary_radius = template.secondary_damage_radius * bonus[BONUS_RADIUS];
    let primary = template.primary_damage * bonus[BONUS_DAMAGE];
    let secondary = template.secondary_damage * bonus[BONUS_DAMAGE];
    let radius = primary_radius.max(secondary_radius);
    if radius <= 0.0 {
        return Ok(());
    }
    let primary_radius_sqr = primary_radius * primary_radius;
    let victims = partition::objects_in_range_of_position_3d(list, pos, radius, |_| Ok(true))?;
    let source_id = list.objects[source].id;
    let significantly_above = -(3.0 * 3.0) * ctx.minefield.gravity;
    for victim in victims {
        let (_, dist_sqr) =
            partition::boundary_distance_3d_from(list, pos, victim, radius * radius);
        // Should objects ever damage themselves? Few weapons allow it.
        if affects & WEAPON_AFFECTS_SELF == 0
            && (victim == source || list.objects[source].producer == list.objects[victim].id)
        {
            continue;
        }
        if affects & WEAPON_DOESNT_AFFECT_SIMILAR != 0
            && list.objects[source].template == list.objects[victim].template
            && relationship(list, ctx, source, victim) == Relationship::Allies
        {
            continue;
        }
        let v = &list.objects[victim];
        if affects & WEAPON_DOESNT_AFFECT_AIRBORNE != 0
            && v.position[2]
                - crate::terrain::ground_height(ctx.terrain, v.position[0], v.position[1])
                > significantly_above
        {
            continue;
        }
        let required = match relationship(list, ctx, victim, source) {
            Relationship::Allies => WEAPON_AFFECTS_ALLIES,
            Relationship::Enemies => WEAPON_AFFECTS_ENEMIES,
            Relationship::Neutral => WEAPON_AFFECTS_NEUTRALS,
        };
        if affects & required == 0 {
            continue;
        }
        if template.radius_damage_angle < PI {
            return Err(unsupported("directional radius damage is not ported"));
        }
        if template.shock_wave_amount > 0.0 {
            return Err(unsupported("a weapon's shock wave is not ported"));
        }
        if is_kind_of(
            &ctx.things.templates[list.objects[source].template],
            "PROJECTILE",
        ) {
            return Err(unsupported("damage dealt by a projectile is not ported"));
        }
        let amount = if dist_sqr <= primary_radius_sqr {
            primary
        } else {
            secondary
        };
        body::attempt_damage(
            list,
            ctx,
            victim,
            &DamageInfo {
                damage_type: template.damage_type,
                death_type: template.death_type,
                kill: false,
                source: if source_id == INVALID_ID {
                    None
                } else {
                    Some(source)
                },
                amount,
            },
        )?;
    }
    Ok(())
}
