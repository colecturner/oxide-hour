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
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::{
    FireWeaponUpdateModuleData, FireWeaponWhenDamagedBehaviorModuleData,
};
use iron_dunes_data::weapon::{
    WeaponBonus, WeaponTemplate, WEAPON_BONUS_FIELD_NAMES, WEAPON_BONUS_NAMES,
};
use std::f32::consts::PI;
use std::io;

/// `WeaponBonus::Field`.
pub(crate) const BONUS_DAMAGE: usize = 0;
const BONUS_RADIUS: usize = 1;
pub(crate) const BONUS_RANGE: usize = 2;
const BONUS_RATE_OF_FIRE: usize = 3;
pub(crate) const BONUS_PRE_ATTACK: usize = 4;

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
    PreAttack,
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
    /// `m_whenPreAttackFinished`.
    pub pre_attack_finished_frame: u32,
}

/// `WeaponSet`, as it is first looked at: the template set in use, its
/// weapons, and the current one's slot.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponSet {
    pub made: bool,
    pub set: Option<usize>,
    pub weapons: [Option<Weapon>; 3],
    pub current: usize,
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
            pre_attack_finished_frame: 0,
        }
    }

    /// The constructor and `reloadAmmo` on a new object, with no bonus: a
    /// whole clip, its reload time away. (No weapon shares its reload time
    /// with the object's weapon set yet.)
    pub(crate) fn reloading(template: &WeaponTemplate, now: u32) -> Self {
        Self {
            when_we_can_fire_again: now + template.clip_reload_time,
            ..Self::loaded(template, now)
        }
    }

    /// `getStatus`: in its pre-attack delay, then ready, or out of ammo,
    /// once its time has come.
    pub(crate) fn get_status(&mut self, now: u32) -> WeaponStatus {
        if now < self.pre_attack_finished_frame {
            return WeaponStatus::PreAttack;
        }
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
/// conditions' amounts over 1, with what its container passes on, from the
/// game's set and the weapon's own.
pub(crate) fn compute_bonus(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: &WeaponTemplate,
) -> io::Result<WeaponBonus> {
    let o = &list.objects[object];
    let mut bonus = [1.0; WEAPON_BONUS_FIELD_NAMES.len()];
    let mut flags = o.weapon_bonus_condition;
    if let Some(container) = o.contained_by {
        flags |= crate::contain::weapon_bonus_passed_to_passengers(list, ctx, container);
    }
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
    force_fire_weapon(list, ctx, object, module, WeaponSlot::FireWeapon)
}

/// Which of a module's weapons is meant.
#[derive(Clone, Copy)]
enum WeaponSlot {
    FireWeapon,
    Reaction(usize),
    Continuous(usize),
}

fn weapon_slot(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    slot: WeaponSlot,
) -> Option<&mut Weapon> {
    match (&mut list.objects[object].modules[module].state, slot) {
        (ModuleState::FireWeapon { weapon, .. }, WeaponSlot::FireWeapon) => weapon.as_mut(),
        (ModuleState::FireWhenDamaged { reaction, .. }, WeaponSlot::Reaction(i)) => {
            reaction[i].as_mut()
        }
        (ModuleState::FireWhenDamaged { continuous, .. }, WeaponSlot::Continuous(i)) => {
            continuous[i].as_mut()
        }
        _ => unreachable!("a module with weapons"),
    }
}

/// The weapon in the slot, if it is there and ready, fires where the object
/// stands.
fn fire_when_ready(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: WeaponSlot,
) -> io::Result<()> {
    let now = ctx.frame;
    let ready = weapon_slot(list, object, module, slot)
        .is_some_and(|weapon| weapon.get_status(now) == WeaponStatus::ReadyToFire);
    if ready {
        force_fire_weapon(list, ctx, object, module, slot)?;
    }
    Ok(())
}

/// `FireWeaponWhenDamagedBehavior::update`: without its upgrade it sleeps
/// forever; otherwise the continuous weapon for the body's damage state (an
/// inactive body is pristine) fires when ready, every frame.
pub(crate) fn update_fire_when_damaged(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let active = list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .is_some_and(|u| u.executed);
    if !active {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let state = crate::body::damage_state(list, object) as usize;
    fire_when_ready(list, ctx, object, module, WeaponSlot::Continuous(state))?;
    Ok(UPDATE_SLEEP_NONE)
}

/// `FireWeaponWhenDamagedBehavior::onDamage`: active, and for the right
/// type and at least the amount (after armor), the reaction weapon for the
/// body's damage state fires when ready.
pub(crate) fn on_damage_fire_when_damaged(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &FireWeaponWhenDamagedBehaviorModuleData,
    damage_type: usize,
    dealt: f32,
) -> io::Result<()> {
    let active = list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .is_some_and(|u| u.executed);
    if !active || d.damage_types & (1 << damage_type) == 0 || dealt < d.damage_amount {
        return Ok(());
    }
    let state = crate::body::damage_state(list, object) as usize;
    fire_when_ready(list, ctx, object, module, WeaponSlot::Reaction(state))
}

/// `Weapon::privateFireWeapon`'s checks before the shot, which a weapon
/// doing something other than damage would act on.
fn check_fire(template: &WeaponTemplate) -> io::Result<()> {
    if template.leech_range_weapon {
        return Err(unsupported("a leech range weapon is not ported"));
    }
    if template.request_assist_range != 0.0 {
        return Err(unsupported(
            "a weapon's request for assistance is not ported",
        ));
    }
    if matches!(DAMAGE_TYPE_NAMES[template.damage_type], "DEPLOY" | "DISARM") {
        return Err(unsupported(
            "firing a deploying or disarming weapon is not ported",
        ));
    }
    if !template.scatter_targets.is_empty() {
        return Err(unsupported("a weapon's scatter targets are not ported"));
    }
    Ok(())
}

/// `WeaponTemplate::getDelayBetweenShots`: a random draw if there is a
/// choice, which a faster rate of fire divides.
pub(crate) fn delay_between_shots(
    ctx: &mut NewObjectContext<'_>,
    template: &WeaponTemplate,
    bonus: &WeaponBonus,
) -> i32 {
    let (min, max) = (
        template.min_delay_between_shots,
        template.max_delay_between_shots,
    );
    let delay = if min == max {
        min
    } else {
        ctx.random.inclusive_i32(min, max)
    };
    (delay as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as i32
}

/// `Weapon::forceFireWeapon` of a module's weapon, at the
/// object's position, ignoring ranges: `privateFireWeapon` then
/// `fireWeaponTemplate`, which deals the damage, and the ammunition and
/// delay after the shot.
fn force_fire_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: WeaponSlot,
) -> io::Result<()> {
    let weapons = ctx.weapons;
    let key = weapon_slot(list, object, module, slot)
        .expect("a weapon to fire")
        .template;
    let template = weapons.get(key).expect("a weapon's template");
    check_fire(template)?;
    let bonus = compute_bonus(list, ctx, object, template)?;
    let pos = list.objects[object].position;
    fire_at_position(list, ctx, object, template, pos, &bonus)?;

    let now = ctx.frame;
    let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
    weapon.last_fire_frame = now;
    weapon.ammo_in_clip -= 1;
    if weapon.ammo_in_clip <= 0 {
        return Err(unsupported("a weapon emptying its clip is not ported"));
    }
    weapon.status = WeaponStatus::BetweenFiringShots;
    let delay = delay_between_shots(ctx, template, &bonus);
    let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
    weapon.when_last_reload_started = now;
    weapon.when_we_can_fire_again = now.wrapping_add_signed(delay);
    Ok(())
}

/// `Weapon::fireWeapon` at an object, from its weapon set
/// (`privateFireWeapon`): the shot, one less in the clip, and a wait for
/// the next, or for its reload (`reloadWithBonus`); a clip that does not
/// reload is out of ammo. A weapon sharing its reload with the set shares
/// its wait. Deploying, disarming and requesting assistance are not ported.
pub(crate) fn fire_weapon_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    slot: usize,
    victim: usize,
) -> io::Result<()> {
    let weapons = ctx.weapons;
    let key = list.objects[object].weapon_set.weapons[slot]
        .as_ref()
        .expect("a weapon to fire")
        .template;
    let template = weapons.get(key).expect("a weapon's template");
    check_fire(template)?;
    if template.request_assist_range > 0.0 {
        return Err(unsupported(
            "a weapon's request for assistance is not ported",
        ));
    }
    if matches!(DAMAGE_TYPE_NAMES[template.damage_type], "DEPLOY" | "DISARM") {
        return Err(unsupported("a deploying or disarming shot is not ported"));
    }
    let bonus = compute_bonus(list, ctx, object, template)?;
    fire_at_object(list, ctx, object, template, victim, &bonus)?;
    let now = ctx.frame;
    let delay = delay_between_shots(ctx, template, &bonus);
    let reload = (template.clip_reload_time as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as u32;
    let share = {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        o.weapon_set
            .set
            .is_some_and(|s| thing.weapon_sets[s].share_weapon_reload_time)
    };
    let set = &mut list.objects[object].weapon_set;
    let weapon = set.weapons[slot].as_mut().expect("a weapon to fire");
    weapon.last_fire_frame = now;
    weapon.ammo_in_clip -= 1;
    let (status, frame) = if weapon.ammo_in_clip <= 0 {
        if iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
            weapon.ammo_in_clip = if template.clip_size > 0 {
                template.clip_size
            } else {
                i32::MAX
            };
            weapon.when_last_reload_started = now;
            (WeaponStatus::ReloadingClip, now.wrapping_add(reload))
        } else {
            (WeaponStatus::OutOfAmmo, 0x7fff_ffff)
        }
    } else {
        weapon.when_last_reload_started = now;
        (
            WeaponStatus::BetweenFiringShots,
            now.wrapping_add_signed(delay),
        )
    };
    weapon.status = status;
    weapon.when_we_can_fire_again = frame;
    if share && status != WeaponStatus::OutOfAmmo {
        for weapon in set.weapons.iter_mut().flatten() {
            weapon.status = status;
            weapon.when_we_can_fire_again = frame;
        }
    }
    Ok(())
}

/// A weapon made, loaded, fired once at an object and thrown away
/// (`allocateNewWeapon`, `loadAmmoNow` and `fireWeapon`): the shot checks
/// its ranges, and the delay after it is drawn even so. Its target's
/// sneaky offset is 0 unless attacking, which nothing yet does.
pub(crate) fn fire_temp_weapon_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    target: usize,
) -> io::Result<()> {
    check_fire(template)?;
    if template.clip_size == 1 {
        return Err(unsupported("a weapon emptying its clip is not ported"));
    }
    let bonus = compute_bonus(list, ctx, source, template)?;
    fire_at_object(list, ctx, source, template, target, &bonus)?;
    delay_between_shots(ctx, template, &bonus);
    Ok(())
}

/// A weapon made, loaded, fired once where its source stands and thrown
/// away, as [`fire_temp_weapon_at_object`].
pub(crate) fn fire_temp_weapon_at_self(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
) -> io::Result<()> {
    let pos = list.objects[source].position;
    fire_temp_weapon_at_position(list, ctx, source, template, pos)
}

/// A weapon made, loaded, fired once at a position and thrown away, as
/// [`fire_temp_weapon_at_object`].
pub(crate) fn fire_temp_weapon_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    pos: [f32; 3],
) -> io::Result<()> {
    check_fire(template)?;
    if template.clip_size == 1 {
        return Err(unsupported("a weapon emptying its clip is not ported"));
    }
    let bonus = compute_bonus(list, ctx, source, template)?;
    fire_at_position(list, ctx, source, template, pos, &bonus)?;
    delay_between_shots(ctx, template, &bonus);
    Ok(())
}

/// What `fireWeaponTemplate` cannot do yet: a fire object creation list,
/// scatter and a projectile.
fn check_template(template: &WeaponTemplate) -> io::Result<()> {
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
    Ok(())
}

/// `WeaponTemplate::fireWeaponTemplate` at an object. Out of range (or
/// inside its minimum range), it does not fire. A laser (`createLaser`, on
/// the firer's default team, at the firer's position; the beam is the
/// client's) hits at once, as does a shot that takes under a frame to
/// arrive; a later hit, a bridge's attack points and inaccuracy against
/// infantry are not ported.
fn fire_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    target: usize,
    bonus: &WeaponBonus,
) -> io::Result<()> {
    let target_thing = &ctx.things.templates[list.objects[target].template];
    if is_kind_of(target_thing, "BRIDGE") {
        return Err(unsupported("firing at a bridge is not ported"));
    }
    let (_, dist_sqr) = partition::boundary_distance_2d(list, source, target, f32::MAX);
    let range = (template.attack_range * bonus[BONUS_RANGE] - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
    if dist_sqr > range * range {
        return Ok(());
    }
    let minimum = template.minimum_attack_range;
    if dist_sqr < minimum * minimum {
        return Ok(());
    }
    check_template(template)?;
    if template.infantry_inaccuracy_dist > 0.0 && is_kind_of(target_thing, "INFANTRY") {
        return Err(unsupported(
            "a weapon's inaccuracy against infantry is not ported",
        ));
    }
    let (from, to) = (list.objects[source].position, list.objects[target].position);
    let pos = to;
    let d = [to[0] - from[0], to[1] - from[1], to[2] - from[2]];
    let length = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    let at_self = template.damage_dealt_at_self_position;
    let victim = (!at_self).then_some(target);
    if !template.laser_name.is_empty() {
        create_laser(list, ctx, source, template)?;
        return deal_damage(list, ctx, source, template, pos, victim, bonus);
    }
    if length / template.weapon_speed >= 1.0 {
        return Err(unsupported("a weapon's delayed damage is not ported"));
    }
    let pos = if at_self { from } else { pos };
    deal_damage(list, ctx, source, template, pos, victim, bonus)
}

/// `Weapon::createLaser`: a thing on the firer's default team, at the
/// firer. Its `LaserUpdate` is the drawable's.
fn create_laser(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
) -> io::Result<()> {
    let Some(plan) = ctx.things.find_index(&template.laser_name) else {
        return Ok(());
    };
    let player = controlling_player(list, ctx, source);
    let team = ctx.players.players[player].default_team;
    let laser = new_object(list, ctx, plan, team, 0)?;
    let pos = list.objects[source].position;
    set_position(list, ctx, laser, pos)
}

/// `WeaponTemplate::fireWeaponTemplate` at the firer's own position: no
/// target to scatter from, no way to go, so the damage comes at once.
/// A laser with no target is not ported.
fn fire_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &WeaponTemplate,
    pos: [f32; 3],
    bonus: &WeaponBonus,
) -> io::Result<()> {
    check_template(template)?;
    if !template.laser_name.is_empty() {
        return Err(unsupported("firing a laser is not ported"));
    }
    deal_damage(list, ctx, object, template, pos, None, bonus)
}

/// `WeaponTemplate::dealDamageInternal` around a position: each object
/// within the damage radius (bounding spheres, in three dimensions) the
/// weapon affects takes the primary damage within the primary radius and
/// the secondary beyond. With no radius, only the primary victim is hit,
/// at the primary damage. The primary victim's position replaces the one
/// given, and the weapon's mask of what it affects does not apply to it. A
/// source that has died is not ported, nor are historic bonuses, killing
/// itself, directional damage and shock waves.
fn deal_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    pos: [f32; 3],
    primary_victim: Option<usize>,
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
    let primary_radius_sqr = primary_radius * primary_radius;
    let pos = primary_victim.map_or(pos, |v| list.objects[v].position);
    let victims = if radius > 0.0 {
        partition::objects_in_range_of_position_3d(list, pos, radius, |_| Ok(true))?
    } else {
        primary_victim.into_iter().collect()
    };
    let significantly_above = -(3.0 * 3.0) * ctx.minefield.gravity;
    for victim in victims {
        let amount = if radius <= 0.0
            || partition::boundary_distance_3d_from(list, pos, victim, radius * radius).1
                <= primary_radius_sqr
        {
            primary
        } else {
            secondary
        };
        if Some(victim) == primary_victim {
            deal(list, ctx, source, template, victim, amount)?;
            continue;
        }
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
        deal(list, ctx, source, template, victim, amount)?;
    }
    Ok(())
}

/// The damage of one victim. A projectile's damage would be its launcher's,
/// which is not ported.
fn deal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    victim: usize,
    amount: f32,
) -> io::Result<()> {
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
    body::attempt_damage(
        list,
        ctx,
        victim,
        &DamageInfo {
            damage_type: template.damage_type,
            death_type: template.death_type,
            kill: false,
            source: Some(source),
            amount,
        },
    )
}
