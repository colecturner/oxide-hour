// Based on EA's Weapon.cpp and FireWeaponUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Weapon`: a weapon's ammunition and timing, and firing one without a
//! target. Fire effects and recoil are the client's; the barrels matter
//! only to where a projectile starts.
use crate::art::{object_transform, Matrix3D};
use crate::body::{self, DamageInfo};
use crate::contain::relationship;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition;
use crate::pathfind::PATHFIND_CELL_SIZE_F;
use crate::player::Relationship;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::controlling_player;
use iron_dunes_core::name_key::NameKey;
use iron_dunes_data::armor::DAMAGE_TYPE_NAMES;
use iron_dunes_data::module::{
    FireWeaponUpdateModuleData, FireWeaponWhenDamagedBehaviorModuleData, ModuleData,
};
use iron_dunes_data::weapon::{
    WeaponBonus, WeaponTemplate, WEAPON_BONUS_FIELD_NAMES, WEAPON_BONUS_NAMES,
    WEAPON_COLLIDE_MASK_NAMES,
};
use std::f32::consts::PI;
use std::io;

/// `WeaponBonus::Field`.
pub(crate) const BONUS_DAMAGE: usize = 0;
pub(crate) const BONUS_RADIUS: usize = 1;
pub(crate) const BONUS_RANGE: usize = 2;
pub(crate) const BONUS_RATE_OF_FIRE: usize = 3;
pub(crate) const BONUS_PRE_ATTACK: usize = 4;

/// `WeaponAffectsMaskType`.
const WEAPON_AFFECTS_SELF: u32 = 1 << 0;
const WEAPON_AFFECTS_ALLIES: u32 = 1 << 1;
const WEAPON_AFFECTS_ENEMIES: u32 = 1 << 2;
const WEAPON_AFFECTS_NEUTRALS: u32 = 1 << 3;
const WEAPON_KILLS_SELF: u32 = 1 << 4;
const WEAPON_DOESNT_AFFECT_SIMILAR: u32 = 1 << 5;
const WEAPON_DOESNT_AFFECT_AIRBORNE: u32 = 1 << 6;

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
    /// `m_curBarrel`.
    pub cur_barrel: usize,
    /// `m_numShotsForCurBarrel`.
    pub num_shots_for_cur_barrel: i32,
    /// `m_projectileStreamID`.
    pub projectile_stream: ObjectId,
    /// `m_maxShotCount`: consecutive shots left in an attack, or
    /// `NO_MAX_SHOTS_LIMIT`.
    pub max_shot_count: i32,
    /// `m_scatterTargetsUnused`: the scatter pattern's entries not yet shot
    /// at in this clip, as indices into the template's targets.
    pub scatter_targets_unused: Vec<usize>,
    /// `m_leechWeaponRangeActive`: a leech-range template has fired from
    /// this weapon, giving it unlimited range until the attack that fired it
    /// ends. The attack state resets it; a new weapon starts false.
    pub leech_range_active: bool,
}

/// `NO_MAX_SHOTS_LIMIT`.
pub(crate) const NO_MAX_SHOTS_LIMIT: i32 = 0x7fff_ffff;

/// `WeaponLockType`: a temporary lock lasts till a clip is emptied, a
/// permanent one till the weapon set changes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WeaponLock {
    #[default]
    NotLocked,
    Temporarily,
    Permanently,
}

/// `WeaponSet::setWeaponLock`, for a lock: if the slot holds a weapon it
/// becomes the current one, unless a temporary lock meets a permanent one.
pub(crate) fn set_weapon_lock(set: &mut WeaponSet, slot: usize, lock: WeaponLock) -> bool {
    if set.weapons.get(slot).is_none_or(|w| w.is_none()) {
        return false;
    }
    if lock == WeaponLock::Permanently || set.lock != WeaponLock::Permanently {
        set.current = slot;
        set.lock = lock;
    }
    true
}

/// `WeaponSet::releaseWeaponLock` (`reference/ea-WeaponSet.cpp:1090-1117`):
/// releasing permanently clears any lock, releasing temporarily clears only
/// a temporary one, and releasing nothing is the original's debug crash with
/// no state change. The current weapon is left selected.
pub fn release_weapon_lock(list: &mut ObjectList, object: usize, lock_type: WeaponLock) {
    let set = &mut list.objects[object].weapon_set;
    if set.lock == WeaponLock::NotLocked {
        return;
    }
    match lock_type {
        WeaponLock::Permanently => set.lock = WeaponLock::NotLocked,
        WeaponLock::Temporarily => {
            if set.lock == WeaponLock::Temporarily {
                set.lock = WeaponLock::NotLocked;
            }
        }
        WeaponLock::NotLocked => {}
    }
}

/// `WeaponSet`: the template set the object's flags select, its weapons,
/// and the current one's slot. `Object::initObject` and every weapon set
/// flag change rebuild it (`reference/ea-WeaponSet.cpp:299-346`). The
/// object's `FiringTracker` state lives here, beside the weapons it
/// tracks.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponSet {
    /// `m_curWeaponTemplateSet` is non-null: a set has been selected.
    pub made: bool,
    pub set: Option<usize>,
    pub weapons: [Option<Weapon>; 3],
    pub current: usize,
    /// `m_curWeaponLockedStatus`.
    pub lock: WeaponLock,
    /// The object's `FiringTracker` (`reference/ea-FiringTracker.cpp`).
    pub firing_tracker: crate::firing_tracker::FiringTracker,
}

impl Weapon {
    /// The constructor (empty, you must reload before use) and
    /// `loadAmmoNow`: a whole clip with no delay, unlimited if the clip
    /// has no size.
    pub(crate) fn loaded(template: &WeaponTemplate, now: u32) -> Self {
        let mut weapon = Self {
            template: template.name_key,
            status: WeaponStatus::OutOfAmmo,
            ammo_in_clip: 0,
            when_we_can_fire_again: now,
            when_last_reload_started: now,
            last_fire_frame: 0,
            pre_attack_finished_frame: 0,
            cur_barrel: 0,
            num_shots_for_cur_barrel: template.shots_per_barrel,
            projectile_stream: INVALID_ID,
            max_shot_count: NO_MAX_SHOTS_LIMIT,
            scatter_targets_unused: Vec::new(),
            leech_range_active: false,
        };
        weapon.load_ammo_now(template, now, false);
        weapon
    }

    /// `Weapon::loadAmmoNow`: a whole clip with no delay, unlimited if the
    /// clip has no size, and its scatter pattern rebuilt for the new clip.
    /// `reloadWithBonus` leaves a full clip's reload delay alone unless the
    /// source shares its reload time.
    pub fn load_ammo_now(&mut self, template: &WeaponTemplate, now: u32, reload_time_shared: bool) {
        if template.clip_size > 0 && self.ammo_in_clip == template.clip_size && !reload_time_shared
        {
            return;
        }
        self.ammo_in_clip = if template.clip_size > 0 {
            template.clip_size
        } else {
            i32::MAX
        };
        self.status = WeaponStatus::ReloadingClip;
        self.when_last_reload_started = now;
        self.when_we_can_fire_again = now;
        self.rebuild_scatter_targets(template);
    }

    /// `Weapon::rebuildScatterTargets`: every pattern index, in order.
    fn rebuild_scatter_targets(&mut self, template: &WeaponTemplate) {
        self.scatter_targets_unused.clear();
        self.scatter_targets_unused
            .extend(0..template.scatter_targets.len());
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

    /// `setLeechRangeActive`.
    pub fn set_leech_range_active(&mut self, active: bool) {
        self.leech_range_active = active;
    }

    /// `hasLeechRange`.
    pub fn has_leech_range(&self) -> bool {
        self.leech_range_active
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

impl Weapon {
    /// `getRemainingAmmo`.
    pub(crate) fn remaining_ammo(&mut self, now: u32) -> i32 {
        if self.get_status(now) == WeaponStatus::ReloadingClip {
            0
        } else {
            self.ammo_in_clip
        }
    }

    /// `setClipPercentFull`, its status as the original sets it, the wrong
    /// way round, until `getStatus` is next asked after the time set here.
    pub(crate) fn set_clip_percent_full(
        &mut self,
        template: &WeaponTemplate,
        percent: f32,
        allow_reduction: bool,
        now: u32,
    ) {
        if template.clip_size == 0 {
            return;
        }
        let ammo = (template.clip_size as f32 * percent).floor() as i32;
        if ammo > self.ammo_in_clip || (allow_reduction && ammo < self.ammo_in_clip) {
            self.ammo_in_clip = ammo;
            self.status = if ammo != 0 {
                WeaponStatus::OutOfAmmo
            } else {
                WeaponStatus::ReadyToFire
            };
            self.when_last_reload_started = now;
            self.when_we_can_fire_again = now;
            self.rebuild_scatter_targets(template);
        }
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
    compute_bonus_with(list, ctx, object, template, 0)
}

/// `Weapon::computeBonus`, with extra bonus conditions.
fn compute_bonus_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: &WeaponTemplate,
    extra_flags: u32,
) -> io::Result<WeaponBonus> {
    let o = &list.objects[object];
    let mut bonus = [1.0; WEAPON_BONUS_FIELD_NAMES.len()];
    let mut flags = o.weapon_bonus_condition | extra_flags;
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

/// `Object::setWeaponBonusCondition` / `clearWeaponBonusCondition`
/// (`reference/ea-Object.cpp:4674-4697`): the bit, and, when it actually
/// changed, the weapon set's new reload timing.
pub fn set_weapon_bonus_condition(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    bit: u32,
    set: bool,
) -> io::Result<()> {
    let old = list.objects[object].weapon_bonus_condition;
    if set {
        list.objects[object].weapon_bonus_condition |= bit;
    } else {
        list.objects[object].weapon_bonus_condition &= !bit;
    }
    if old != list.objects[object].weapon_bonus_condition {
        weapon_set_on_weapon_bonus_change(list, ctx, object)?;
    }
    Ok(())
}

/// `WeaponSet::weaponSetOnWeaponBonusChange` (`reference/ea-WeaponSet.cpp:417-427`):
/// every weapon slot's `Weapon::onWeaponBonusChange`
/// (`reference/ea-Weapon.cpp:1959-1998`). A clip that is reloading gets the
/// new rate-of-fire bonus's clip delay; one between shots gets the new
/// per-shot delay, including the original's random draw when the template's
/// min and max differ. The clock restarts at this frame. With a shared
/// reload time, the updated frame and reloading status go to every slot,
/// in slot order, so a later slot reprocesses its own delay and overwrites
/// the frame the earlier slot shared.
pub fn weapon_set_on_weapon_bonus_change(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let now = ctx.frame;
    let shared = {
        let o = &list.objects[object];
        o.weapon_set.set.is_some_and(|set| {
            ctx.things.templates[o.template].weapon_sets[set].share_weapon_reload_time
        })
    };
    for slot in 0..3 {
        let Some(key) = list.objects[object].weapon_set.weapons[slot]
            .as_ref()
            .map(|weapon| weapon.template)
        else {
            continue;
        };
        let template = ctx.weapons.get(key).expect("a weapon's template");
        let bonus = compute_bonus(list, ctx, object, template)?;
        let status = list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon")
            .get_status(now);
        let (clip_reload_time, min_delay, max_delay) = (
            template.clip_reload_time,
            template.min_delay_between_shots,
            template.max_delay_between_shots,
        );
        let delay = match status {
            WeaponStatus::ReloadingClip => {
                (clip_reload_time as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as u32
            }
            WeaponStatus::BetweenFiringShots => {
                let delay = if min_delay == max_delay {
                    min_delay
                } else {
                    ctx.random.inclusive_i32(min_delay, max_delay)
                };
                (delay as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as u32
            }
            _ => continue,
        };
        let weapon = list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon");
        weapon.when_last_reload_started = now;
        weapon.when_we_can_fire_again = now.wrapping_add(delay);
        if shared {
            let frame = weapon.when_we_can_fire_again;
            for weapon in list.objects[object].weapon_set.weapons.iter_mut().flatten() {
                weapon.status = WeaponStatus::ReloadingClip;
                weapon.when_we_can_fire_again = frame;
            }
        }
    }
    Ok(())
}

/// `Object::getLastShotFiredFrame`: the latest `m_lastFireFrame` of the
/// weapons in the object's set, 0 with none fired.
pub(crate) fn last_shot_fired_frame(o: &crate::object::Object) -> u32 {
    o.weapon_set
        .weapons
        .iter()
        .flatten()
        .map(|weapon| weapon.last_fire_frame)
        .max()
        .unwrap_or(0)
}

/// `FireWeaponUpdate::update`, every frame: after its first delay, a
/// ready weapon on a finished object fires where the object is, unless one
/// of the object's own weapons fired less than `ExclusiveWeaponDelay` ago
/// (`isOkayToFire`).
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
    if data.exclusive_weapon_delay > 0
        && now < last_shot_fired_frame(&list.objects[object]) + data.exclusive_weapon_delay
    {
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

/// `Weapon::privateFireWeapon`'s `DAMAGE_DEPLOY`: an assault transport
/// begins its assault on the victim, if it has one; any other source's
/// deploying shot, or one at a position, fires normally.
fn begin_deploy_assault(list: &mut ObjectList, object: usize, victim: Option<usize>) {
    crate::ai::begin_assault(list, object, victim);
}

/// `privateFireWeapon`'s checks for what the weapon set's own shots act on.
/// A leech-range template's unlimited range is `fire_template`'s own bypass;
/// the shot paths record the weapon's active flag.
fn check_fire_from_set(_template: &WeaponTemplate) -> io::Result<()> {
    Ok(())
}

/// `Weapon::privateFireWeapon`'s scatter pattern entry: the target moved by
/// the entry times the scalar, its z set to the ground beneath it.
fn scatter_target_offset(
    ctx: &mut NewObjectContext<'_>,
    template: &WeaponTemplate,
    target_index: usize,
    pos: [f32; 3],
) -> [f32; 3] {
    let scalar = template.scatter_target_scalar;
    let offset = template.scatter_targets[target_index];
    let mut target = pos;
    target[0] += offset.x * scalar;
    target[1] += offset.y * scalar;
    target[2] = crate::terrain::ground_height(ctx.terrain, target[0], target[1]);
    target
}

/// One `privateFireWeapon` shot's scatter pick: a random unused pattern
/// index, consumed by replacing it with the last and popping.
fn scatter_target_position(
    ctx: &mut NewObjectContext<'_>,
    template: &WeaponTemplate,
    unused: &mut Vec<usize>,
    pos: [f32; 3],
) -> [f32; 3] {
    let pick = ctx.random.inclusive_i32(0, unused.len() as i32 - 1) as usize;
    let target_index = unused[pick];
    let target = scatter_target_offset(ctx, template, target_index, pos);
    unused[pick] = *unused.last().expect("an unused scatter target");
    unused.pop();
    target
}

/// A one-shot temporary weapon has just been loaded, so every pattern index
/// is unused: its random pick is the target index.
fn temp_scatter_target_position(
    ctx: &mut NewObjectContext<'_>,
    template: &WeaponTemplate,
    pos: [f32; 3],
) -> [f32; 3] {
    let pick = ctx
        .random
        .inclusive_i32(0, template.scatter_targets.len() as i32 - 1) as usize;
    scatter_target_offset(ctx, template, pick, pos)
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
/// `fireWeaponTemplate`, which deals the damage or launches the projectile,
/// and the ammunition and delay after the shot.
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
    if template.leech_range_weapon {
        weapon_slot(list, object, module, slot)
            .expect("a weapon to fire")
            .set_leech_range_active(true);
    }
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, object, None),
        "DISARM" => {
            disarm_module(list, ctx, object, module, slot, None, template)?;
            return Ok(());
        }
        _ => {}
    }
    let bonus = compute_bonus(list, ctx, object, template)?;
    let barrels = crate::art::barrel_count(list, ctx, object, 0)?;
    let mut pos = list.objects[object].position;
    let barrel = {
        let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
        if weapon.cur_barrel >= barrels {
            weapon.cur_barrel = 0;
            weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
        }
        let barrel = weapon.cur_barrel;
        if !weapon.scatter_targets_unused.is_empty() {
            pos = scatter_target_position(ctx, template, &mut weapon.scatter_targets_unused, pos);
        }
        barrel
    };
    let shot = Shot {
        wslot: 0,
        weapon: ShotWeapon::Module(module, slot),
        barrel,
        ignore_ranges: true,
        ..Shot::new(&bonus)
    };
    fire_template(list, ctx, object, template, None, pos, &shot)?;

    let now = ctx.frame;
    // `reloadAmmo` computes its own bonus after the shot, whose kill may
    // have promoted the shooter.
    let reload_bonus = compute_bonus(list, ctx, object, template)?;
    let reload =
        (template.clip_reload_time as f32 / reload_bonus[BONUS_RATE_OF_FIRE]).floor() as u32;
    let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
    weapon.last_fire_frame = now;
    weapon.ammo_in_clip -= 1;
    weapon.max_shot_count -= 1;
    weapon.num_shots_for_cur_barrel -= 1;
    if weapon.num_shots_for_cur_barrel <= 0 {
        weapon.cur_barrel += 1;
        weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
    }
    if weapon.ammo_in_clip <= 0 {
        if iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
            weapon.ammo_in_clip = if template.clip_size > 0 {
                template.clip_size
            } else {
                i32::MAX
            };
            weapon.status = WeaponStatus::ReloadingClip;
            weapon.when_last_reload_started = now;
            weapon.when_we_can_fire_again = now.wrapping_add(reload);
            weapon.rebuild_scatter_targets(template);
            // `reloadWithBonus`: a source sharing its reload time gives its
            // own weapons the module weapon's reload.
            if reload_time_shared(list, ctx, object) {
                share_next_shot_frame(
                    list,
                    object,
                    now.wrapping_add(reload),
                    WeaponStatus::ReloadingClip,
                );
            }
        } else {
            weapon.status = WeaponStatus::OutOfAmmo;
            weapon.when_we_can_fire_again = 0x7fff_ffff;
        }
        return Ok(());
    }
    weapon.status = WeaponStatus::BetweenFiringShots;
    let delay = delay_between_shots(ctx, template, &bonus);
    let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
    weapon.when_last_reload_started = now;
    weapon.when_we_can_fire_again = now.wrapping_add_signed(delay);
    // `privateFireWeapon`: a source sharing its reload time gives every
    // weapon in its slots this shot's next frame
    // (reference/community-Weapon.cpp:2766-2782), though a module's weapon
    // is in none of them.
    if reload_time_shared(list, ctx, object) {
        share_next_shot_frame(
            list,
            object,
            now.wrapping_add_signed(delay),
            WeaponStatus::BetweenFiringShots,
        );
    }
    Ok(())
}

/// `Weapon::fireWeapon` at an object, from its weapon set
/// (`privateFireWeapon`): the shot, one less in the clip, and a wait for
/// the next, or for its reload (`reloadWithBonus`); a clip that does not
/// reload is out of ammo. A weapon sharing its reload with the set shares
/// its wait, first asking for assistance. A disarming shot is no shot
/// ([`disarm`]); a deploying one is an assault transport's assault.
///
/// Returns `fireWeapon`'s `reloaded`: whether this shot emptied the clip and
/// it auto-reloaded. The weapon's status afterwards does not say so: the
/// firing tracker's `shotFired` may change the continuous-fire bonus, and
/// `onWeaponBonusChange` then marks every slot of a shared-reload set as
/// reloading.
pub fn fire_weapon_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    slot: usize,
    victim: usize,
) -> io::Result<bool> {
    // `Object::initObject` already loaded the weapon set; refresh it in case
    // a caller changed the flags without the set-flag helpers.
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let victim_id = list.objects[victim].id;
    let weapons = ctx.weapons;
    let key = list.objects[object].weapon_set.weapons[slot]
        .as_ref()
        .expect("a weapon to fire")
        .template;
    let template = weapons.get(key).expect("a weapon's template");
    if template.request_assist_range != 0.0 {
        process_request_assistance(list, ctx, object, victim, template)?;
    }
    if template.leech_range_weapon {
        list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon to fire")
            .set_leech_range_active(true);
    }
    check_fire_from_set(template)?;
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, object, Some(victim)),
        "DISARM" => {
            let reloaded = disarm(list, ctx, object, slot, Some(victim), template)?;
            notify_firing_tracker(list, ctx, object, slot, template, victim_id)?;
            return Ok(reloaded);
        }
        _ => {}
    }
    let bonus = compute_bonus(list, ctx, object, template)?;
    let barrels = crate::art::barrel_count(list, ctx, object, slot)?;
    let weapon = list.objects[object].weapon_set.weapons[slot]
        .as_mut()
        .expect("a weapon to fire");
    if weapon.cur_barrel >= barrels {
        weapon.cur_barrel = 0;
        weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
    }
    let shot = Shot {
        wslot: slot,
        weapon: ShotWeapon::Set(slot),
        barrel: weapon.cur_barrel,
        ..Shot::new(&bonus)
    };
    let mut pos = list.objects[victim].position;
    let mut target = Some(victim);
    {
        let weapon = list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon to fire");
        if !weapon.scatter_targets_unused.is_empty() {
            pos = scatter_target_position(ctx, template, &mut weapon.scatter_targets_unused, pos);
            target = None;
        }
    }
    fire_template(list, ctx, object, template, target, pos, &shot)?;
    let weapon = list.objects[object].weapon_set.weapons[slot]
        .as_mut()
        .expect("a weapon to fire");
    weapon.num_shots_for_cur_barrel -= 1;
    if weapon.num_shots_for_cur_barrel <= 0 {
        weapon.cur_barrel += 1;
        weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
    }
    let now = ctx.frame;
    // `reloadAmmo` computes its own bonus after the shot, whose kill may
    // have promoted the shooter.
    let reload_bonus = compute_bonus(list, ctx, object, template)?;
    let reload =
        (template.clip_reload_time as f32 / reload_bonus[BONUS_RATE_OF_FIRE]).floor() as u32;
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
    weapon.max_shot_count -= 1;
    let (status, frame) = if weapon.ammo_in_clip <= 0 {
        if iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
            weapon.ammo_in_clip = if template.clip_size > 0 {
                template.clip_size
            } else {
                i32::MAX
            };
            weapon.when_last_reload_started = now;
            weapon.rebuild_scatter_targets(template);
            (WeaponStatus::ReloadingClip, now.wrapping_add(reload))
        } else {
            (WeaponStatus::OutOfAmmo, 0x7fff_ffff)
        }
    } else {
        // `getDelayBetweenShots` is asked only with a round left; an empty
        // clip reloads (or is out of ammo) without a random draw.
        let delay = delay_between_shots(ctx, template, &bonus);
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
    notify_firing_tracker(list, ctx, object, slot, template, victim_id)?;
    Ok(status == WeaponStatus::ReloadingClip)
}

/// `Object::fireCurrentWeapon`'s `m_firingTracker->shotFired`, after the
/// weapon's own timing is final so the coast starts at its next shot (as
/// re-timed by any faerie-fire bonus change `shotFired` makes first).
fn notify_firing_tracker(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    slot: usize,
    template: &WeaponTemplate,
    victim: ObjectId,
) -> io::Result<()> {
    let info = crate::firing_tracker::ShotInfo::new(template, slot);
    crate::firing_tracker::shot_fired(list, ctx, object, victim, &info)
}

/// `Object::fireCurrentWeapon` at a position: the set's current weapon, when
/// it is ready, is fired there (`Weapon::fireWeapon` at a position, or
/// `privateFireWeapon` with no victim), with the same barrel, clip, reload,
/// shared reload and ammunition accounting as [`fire_weapon_at_object`]. A
/// clip that auto-reloaded releases a temporary lock, and the shot gives an
/// undetected defector away.
pub fn fire_current_weapon_at_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    // `Object::initObject` already loaded the weapon set; refresh it in case
    // a caller changed the flags without the set-flag helpers.
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let slot = list.objects[object].weapon_set.current;
    let Some(weapon) = list.objects[object].weapon_set.weapons[slot].as_mut() else {
        return Ok(());
    };
    if weapon.get_status(now) != WeaponStatus::ReadyToFire {
        return Ok(());
    }
    let key = weapon.template;
    let template = ctx.weapons.get(key).expect("a weapon's template");
    if template.leech_range_weapon {
        list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon to fire")
            .set_leech_range_active(true);
    }
    check_fire_from_set(template)?;
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, object, None),
        "DISARM" => {
            // `privateFireWeapon`'s disarm effects look only at a victim;
            // this shot has none, but it still spends the round.
            let reloaded = disarm(list, ctx, object, slot, None, template)?;
            let set = &mut list.objects[object].weapon_set;
            if reloaded && set.lock == WeaponLock::Temporarily {
                set.lock = WeaponLock::NotLocked;
            }
            crate::capture::clear_undetected_defector(list, object);
            notify_firing_tracker(list, ctx, object, slot, template, INVALID_ID)?;
            return Ok(());
        }
        _ => {}
    }
    let bonus = compute_bonus(list, ctx, object, template)?;
    let barrels = crate::art::barrel_count(list, ctx, object, slot)?;
    let weapon = list.objects[object].weapon_set.weapons[slot]
        .as_mut()
        .expect("a weapon to fire");
    if weapon.cur_barrel >= barrels {
        weapon.cur_barrel = 0;
        weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
    }
    let shot = Shot {
        wslot: slot,
        weapon: ShotWeapon::Set(slot),
        barrel: weapon.cur_barrel,
        ..Shot::new(&bonus)
    };
    let mut pos = pos;
    {
        let weapon = list.objects[object].weapon_set.weapons[slot]
            .as_mut()
            .expect("a weapon to fire");
        if !weapon.scatter_targets_unused.is_empty() {
            pos = scatter_target_position(ctx, template, &mut weapon.scatter_targets_unused, pos);
        }
    }
    fire_template(list, ctx, object, template, None, pos, &shot)?;
    let weapon = list.objects[object].weapon_set.weapons[slot]
        .as_mut()
        .expect("a weapon to fire");
    weapon.num_shots_for_cur_barrel -= 1;
    if weapon.num_shots_for_cur_barrel <= 0 {
        weapon.cur_barrel += 1;
        weapon.num_shots_for_cur_barrel = template.shots_per_barrel;
    }
    // `reloadAmmo` computes its own bonus after the shot, whose kill may
    // have promoted the shooter.
    let reload_bonus = compute_bonus(list, ctx, object, template)?;
    let reload =
        (template.clip_reload_time as f32 / reload_bonus[BONUS_RATE_OF_FIRE]).floor() as u32;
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
    weapon.max_shot_count -= 1;
    let (status, frame) = if weapon.ammo_in_clip <= 0 {
        if iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
            weapon.ammo_in_clip = if template.clip_size > 0 {
                template.clip_size
            } else {
                i32::MAX
            };
            weapon.when_last_reload_started = now;
            weapon.rebuild_scatter_targets(template);
            (WeaponStatus::ReloadingClip, now.wrapping_add(reload))
        } else {
            (WeaponStatus::OutOfAmmo, 0x7fff_ffff)
        }
    } else {
        // `getDelayBetweenShots` is asked only with a round left; an empty
        // clip reloads (or is out of ammo) without a random draw.
        let delay = delay_between_shots(ctx, template, &bonus);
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
    // `Object::fireCurrentWeapon`: a reloaded clip releases a temporary lock.
    if status == WeaponStatus::ReloadingClip && set.lock == WeaponLock::Temporarily {
        set.lock = WeaponLock::NotLocked;
    }
    crate::capture::clear_undetected_defector(list, object);
    notify_firing_tracker(list, ctx, object, slot, template, INVALID_ID)
}

/// `privateFireWeapon`'s `DAMAGE_DISARM` effects: a mine disarmed, or a
/// mine without the interface, booby trap or demo trap destroyed. Its
/// effect is the client's and the mines cleared are the academy's.
fn disarm_targets(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    victim: Option<usize>,
) -> io::Result<()> {
    if let Some(victim) = victim {
        let mine = list.objects[victim]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Minefield(_)));
        if let Some(mine) = mine {
            crate::minefield::disarm(list, ctx, victim, mine)?;
        }
        let thing = &ctx.things.templates[list.objects[victim].template];
        if (mine.is_none() && kind_of!(thing, "MINE"))
            || kind_of!(thing, "BOOBY_TRAP")
            || kind_of!(thing, "DEMOTRAP")
        {
            crate::destroy::destroy_object(list, ctx, victim)?;
        }
    }
    Ok(())
}

/// `Weapon::reloadAmmo` after an emptied disarming shot: the whole clip,
/// [`RELOADING_CLIP`](WeaponStatus::ReloadingClip) one clip reload away.
fn reload_disarmed_weapon(
    weapon: &mut Weapon,
    template: &WeaponTemplate,
    bonus: &WeaponBonus,
    now: u32,
) {
    weapon.ammo_in_clip = if template.clip_size > 0 {
        template.clip_size
    } else {
        i32::MAX
    };
    weapon.when_last_reload_started = now;
    weapon.status = WeaponStatus::ReloadingClip;
    weapon.when_we_can_fire_again = now.wrapping_add(
        (template.clip_reload_time as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as u32,
    );
    weapon.rebuild_scatter_targets(template);
}

/// `privateFireWeapon`'s `DAMAGE_DISARM` for a weapon in the object's
/// weapon set: the target's effect, then the shot used, a clip emptied
/// reloading (`reloadAmmo`) so that its delay can be had. With no victim (a
/// shot at a position) only the shot is spent. Returns whether the clip
/// auto-reloaded.
fn disarm(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    slot: usize,
    victim: Option<usize>,
    template: &WeaponTemplate,
) -> io::Result<bool> {
    disarm_targets(list, ctx, victim)?;
    let bonus = compute_bonus(list, ctx, object, template)?;
    let share = {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        o.weapon_set
            .set
            .is_some_and(|s| thing.weapon_sets[s].share_weapon_reload_time)
    };
    let set = &mut list.objects[object].weapon_set;
    let weapon = set.weapons[slot].as_mut().expect("a weapon to fire");
    weapon.max_shot_count -= 1;
    weapon.ammo_in_clip -= 1;
    let empty = weapon.ammo_in_clip <= 0;
    if empty && iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
        let now = ctx.frame;
        reload_disarmed_weapon(weapon, template, &bonus, now);
        if share {
            let frame = weapon.when_we_can_fire_again;
            for weapon in set.weapons.iter_mut().flatten() {
                weapon.status = WeaponStatus::ReloadingClip;
                weapon.when_we_can_fire_again = frame;
            }
        }
        return Ok(true);
    }
    Ok(false)
}

/// [`disarm`] for a behavior module's own weapon: the target's effect, then
/// its shot and reload. Returns whether the clip auto-reloaded.
fn disarm_module(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    slot: WeaponSlot,
    victim: Option<usize>,
    template: &WeaponTemplate,
) -> io::Result<bool> {
    disarm_targets(list, ctx, victim)?;
    let bonus = compute_bonus(list, ctx, object, template)?;
    let now = ctx.frame;
    let weapon = weapon_slot(list, object, module, slot).expect("a weapon to fire");
    weapon.max_shot_count -= 1;
    weapon.ammo_in_clip -= 1;
    if weapon.ammo_in_clip <= 0
        && iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES"
    {
        reload_disarmed_weapon(weapon, template, &bonus, now);
        // `reloadWithBonus` shares a module weapon's reload too.
        let frame = weapon.when_we_can_fire_again;
        if reload_time_shared(list, ctx, object) {
            share_next_shot_frame(list, object, frame, WeaponStatus::ReloadingClip);
        }
        return Ok(true);
    }
    Ok(false)
}

/// `Weapon::processRequestAssistance` and `makeAssistanceRequest`: the
/// objects of the shooter's player, its kind and within the weapon's range
/// across the ground, with an `AssistedTargetingUpdate` free to assist.
fn process_request_assistance(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    requesting: usize,
    victim: usize,
    template: &WeaponTemplate,
) -> io::Result<()> {
    let player = controlling_player(list, ctx, requesting);
    let range_sqr = template.request_assist_range * template.request_assist_range;
    let mut members = Vec::new();
    for &prototype in &ctx.players.players[player].team_prototypes {
        for team in ctx.teams.teams.iter().filter(|t| t.prototype == prototype) {
            members.extend(team.members.iter().copied());
        }
    }
    for request_of in members {
        if request_of == requesting
            || !crate::contain::is_equivalent_to(
                ctx,
                list.objects[request_of].template,
                list.objects[requesting].template,
            )
        {
            continue;
        }
        let (a, b) = (
            list.objects[request_of].position,
            list.objects[requesting].position,
        );
        let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
        if dx * dx + dy * dy > range_sqr {
            continue;
        }
        let assist = (0..list.objects[request_of].modules.len()).find_map(|m| {
            match crate::upgrade::module_data(list, ctx, request_of, m) {
                Some(ModuleData::AssistedTargetingUpdate(d)) => Some(d),
                _ => None,
            }
        });
        let Some(assist) = assist else {
            continue;
        };
        if is_free_to_assist(list, ctx, request_of)? {
            assist_attack(list, ctx, request_of, requesting, victim, assist)?;
        }
    }
    Ok(())
}

/// `AssistedTargetingUpdate::isFreeToAssist`: able to attack, its current
/// weapon ready.
fn is_free_to_assist(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> io::Result<bool> {
    if !crate::ai::mood::is_able_to_attack(list, ctx, object)? {
        return Ok(false);
    }
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let set = &mut list.objects[object].weapon_set;
    let current = set.current;
    Ok(set.weapons[current]
        .as_mut()
        .is_some_and(|w| w.get_status(now) == WeaponStatus::ReadyToFire))
}

/// `AssistedTargetingUpdate::assistAttack`: the weapon is locked till it
/// empties or the attack is over, then the clip's worth of shots go at
/// the victim, with the two feedback lasers.
fn assist_attack(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    requesting: usize,
    victim: usize,
    d: &iron_dunes_data::module::AssistedTargetingUpdateModuleData,
) -> io::Result<()> {
    let Some(ai) = crate::pathfind::ai_module(list, object) else {
        return Ok(());
    };
    set_weapon_lock(
        &mut list.objects[object].weapon_set,
        d.weapon_slot,
        WeaponLock::Temporarily,
    );
    crate::ai::attack::ai_attack_object_with_max_shots(
        list,
        ctx,
        object,
        ai,
        victim,
        d.clip_size,
        crate::module::CommandSource::Ai,
    )?;
    make_feedback_laser(
        list,
        ctx,
        object,
        &d.laser_from_assisted_name,
        requesting,
        object,
    )?;
    make_feedback_laser(list, ctx, object, &d.laser_to_target_name, object, victim)
}

/// `AssistedTargetingUpdate::makeFeedbackLaser`: a laser of the player's
/// default team, destroyed if its drawable has no `LaserUpdate`, else put
/// at the laser's start. `initLaser` is the client's.
fn make_feedback_laser(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    name: &[u8],
    from: usize,
    to: usize,
) -> io::Result<()> {
    let Some(template) = ctx.things.find_index(name) else {
        return Ok(());
    };
    let player = controlling_player(list, ctx, object);
    let team = ctx.players.players[player].default_team;
    let laser = crate::object::new_object(list, ctx, template, team, 0)?;
    let has_laser_update = ctx.things.templates[template]
        .client_update_modules
        .iter()
        .any(|m| m.name == b"LaserUpdate");
    if !has_laser_update {
        return crate::destroy::destroy_object(list, ctx, laser);
    }
    let position = list.objects[from].position;
    crate::object::set_position(list, ctx, laser, position)?;
    // `initLaser(getObject(), to, from's position, to's position, "")`.
    let end = list.objects[to].position;
    crate::fx_events::record_laser(list, laser, object, position, end, b"");
    Ok(())
}

/// A weapon made, loaded, fired once at an object and thrown away
/// (`allocateNewWeapon`, `loadAmmoNow` and `fireWeapon`): the shot checks
/// its ranges, and the delay after it is drawn even so. A target with a
/// sneaky offset is shot as a position, as `fire_template` does.
pub(crate) fn fire_temp_weapon_at_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    target: usize,
) -> io::Result<()> {
    load_temp_weapon(list, ctx, source);
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, source, Some(target)),
        "DISARM" => return temp_disarm(list, ctx, source, template, Some(target)),
        _ => {}
    }
    let bonus = compute_bonus(list, ctx, source, template)?;
    let mut pos = list.objects[target].position;
    let mut victim = Some(target);
    if !template.scatter_targets.is_empty() {
        pos = temp_scatter_target_position(ctx, template, pos);
        victim = None;
    }
    fire_template(list, ctx, source, template, victim, pos, &Shot::new(&bonus))?;
    after_temp_shot(list, ctx, source, template, &bonus)
}

/// Whether `source->isReloadTimeShared()`: its weapon set's
/// `ShareWeaponReloadTime`.
fn reload_time_shared(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize) -> bool {
    let o = &list.objects[source];
    let thing = &ctx.things.templates[o.template];
    o.weapon_set
        .set
        .is_some_and(|s| thing.weapon_sets[s].share_weapon_reload_time)
}

/// A shared reload's loop (`reloadWithBonus` and `privateFireWeapon`): every
/// weapon in the source's slots takes the firing weapon's next shot frame
/// (`setPossibleNextShotFrame`) and its status: `RELOADING_CLIP` after a
/// reload, `BETWEEN_FIRING_SHOTS` after a shot's delay. A thrown away or a
/// module's weapon is in no slot, but its source's weapons still follow it.
fn share_next_shot_frame(list: &mut ObjectList, source: usize, frame: u32, status: WeaponStatus) {
    for weapon in list.objects[source].weapon_set.weapons.iter_mut().flatten() {
        weapon.status = status;
        weapon.when_we_can_fire_again = frame;
    }
}

/// `loadAmmoNow(source)` on a thrown away weapon: a new weapon's clip is
/// never full, so `reloadWithBonus` always reloads it, instantly, and a
/// source sharing its reload time has every slot's weapon ready now.
fn load_temp_weapon(list: &mut ObjectList, ctx: &NewObjectContext<'_>, source: usize) {
    if reload_time_shared(list, ctx, source) {
        share_next_shot_frame(list, source, ctx.frame, WeaponStatus::ReloadingClip);
    }
}

/// `reloadAmmo(source)` on an emptied thrown away weapon: the bonus
/// computed anew, a clip reload away (`reloadWithBonus`), which a source
/// sharing its reload time shares.
fn reload_temp_weapon(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
) -> io::Result<()> {
    if reload_time_shared(list, ctx, source) {
        let bonus = compute_bonus(list, ctx, source, template)?;
        let reload = (template.clip_reload_time as f32 / bonus[BONUS_RATE_OF_FIRE]).floor() as u32;
        share_next_shot_frame(
            list,
            source,
            ctx.frame.wrapping_add(reload),
            WeaponStatus::ReloadingClip,
        );
    }
    Ok(())
}

/// What a thrown away weapon's `privateFireWeapon` does after its shot that
/// matters: a clip of one is empty, to reload (`reloadAmmo`) or be out of
/// ammo; otherwise the delay between shots is drawn. A source sharing its
/// reload time gives its own weapons the reload or the delay.
fn after_temp_shot(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    bonus: &WeaponBonus,
) -> io::Result<()> {
    if template.clip_size != 1 {
        let delay = delay_between_shots(ctx, template, bonus);
        if reload_time_shared(list, ctx, source) {
            share_next_shot_frame(
                list,
                source,
                ctx.frame.wrapping_add_signed(delay),
                WeaponStatus::BetweenFiringShots,
            );
        }
    } else if iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES" {
        reload_temp_weapon(list, ctx, source, template)?;
    }
    Ok(())
}

/// `privateFireWeapon`'s `DAMAGE_DISARM` for a thrown away weapon: the
/// targets' effect, then one shot spent; a clip of one is empty and
/// auto-reloads (`reloadAmmo`).
fn temp_disarm(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    victim: Option<usize>,
) -> io::Result<()> {
    disarm_targets(list, ctx, victim)?;
    if template.clip_size == 1
        && iron_dunes_data::weapon::WEAPON_RELOAD_NAMES[template.reload_type] == "YES"
    {
        reload_temp_weapon(list, ctx, source, template)?;
    }
    Ok(())
}

/// `WeaponStore::handleProjectileDetonation`: a weapon made, loaded and
/// fired where its projectile is.
pub(crate) fn handle_projectile_detonation(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &WeaponTemplate,
    source: usize,
    pos: [f32; 3],
    extra_flags: u32,
    inflict_damage: bool,
) -> io::Result<()> {
    load_temp_weapon(list, ctx, source);
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, source, None),
        "DISARM" => return temp_disarm(list, ctx, source, template, None),
        _ => {}
    }
    let bonus = compute_bonus_with(list, ctx, source, template, extra_flags)?;
    let shot = Shot {
        is_projectile_detonation: true,
        inflict_damage,
        ..Shot::new(&bonus)
    };
    let mut pos = pos;
    if !template.scatter_targets.is_empty() {
        pos = temp_scatter_target_position(ctx, template, pos);
    }
    fire_template(list, ctx, source, template, None, pos, &shot)?;
    after_temp_shot(list, ctx, source, template, &bonus)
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
    load_temp_weapon(list, ctx, source);
    match DAMAGE_TYPE_NAMES[template.damage_type] {
        "DEPLOY" => begin_deploy_assault(list, source, None),
        "DISARM" => return temp_disarm(list, ctx, source, template, None),
        _ => {}
    }
    let bonus = compute_bonus(list, ctx, source, template)?;
    let mut pos = pos;
    if !template.scatter_targets.is_empty() {
        pos = temp_scatter_target_position(ctx, template, pos);
    }
    fire_template(list, ctx, source, template, None, pos, &Shot::new(&bonus))?;
    after_temp_shot(list, ctx, source, template, &bonus)
}

/// Which weapon fired a shot, and so whose projectile stream it keeps.
#[derive(Clone, Copy)]
enum ShotWeapon {
    /// A weapon thrown away after the shot.
    Temporary,
    /// A weapon in the object's weapon set.
    Set(usize),
    /// A behavior module's own weapon.
    Module(usize, WeaponSlot),
}

/// What a shot of `fireWeaponTemplate` is, besides its victim.
struct Shot<'a> {
    wslot: usize,
    weapon: ShotWeapon,
    barrel: usize,
    bonus: &'a WeaponBonus,
    is_projectile_detonation: bool,
    ignore_ranges: bool,
    /// `inflictDamage`: false only for a decoyed missile's detonation.
    inflict_damage: bool,
}

impl<'a> Shot<'a> {
    fn new(bonus: &'a WeaponBonus) -> Self {
        Self {
            wslot: 0,
            weapon: ShotWeapon::Temporary,
            barrel: 0,
            bonus,
            is_projectile_detonation: false,
            ignore_ranges: false,
            inflict_damage: true,
        }
    }
}

/// `WeaponStore::setDelayedDamage`'s `WeaponDelayedDamageInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct DelayedDamage {
    weapon: NameKey,
    pos: [f32; 3],
    frame: u32,
    source: ObjectId,
    victim: ObjectId,
    bonus: WeaponBonus,
}

crate::sx::sx_struct!(DelayedDamage {
    weapon,
    pos,
    frame,
    source,
    victim,
    bonus,
});

/// `WeaponStore::update`: the damage now due, in the order it was fired.
pub(crate) fn update_delayed_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let mut i = 0;
    while i < list.delayed_damage.len() {
        if ctx.frame < list.delayed_damage[i].frame {
            i += 1;
            continue;
        }
        let shot = list.delayed_damage.remove(i);
        let template = ctx.weapons.get(shot.weapon).expect("a weapon's template");
        deal_damage(
            list,
            ctx,
            shot.source,
            template,
            shot.pos,
            shot.victim,
            &shot.bonus,
        )?;
    }
    Ok(())
}

/// `WeaponTemplate::fireWeaponTemplate`: out of range (or inside its
/// minimum range) it does not fire. A bridge is measured and aimed at its
/// nearer attack point, while the bridge object remains the victim. A
/// scatter (or inaccuracy against infantry) picks a random point on the
/// ground around the target for a projectile or a laser. With no
/// projectile (a name the thing factory does not know counts as none, as
/// the original's lookup only asserts), or for a projectile's detonation, a
/// laser (on the firer's default team, at the firer; the beam is the
/// client's) hits at once, as does a shot that takes under a frame to
/// arrive, a later one being remembered; otherwise a projectile is
/// launched.
fn fire_template(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    shot: &Shot<'_>,
) -> io::Result<()> {
    let bonus = shot.bonus;
    let source_id = list.objects[source].id;
    let source_pos = list.objects[source].position;
    let mut victim_pos = victim_pos;
    let mut victim = victim;
    // A victim with a sneaky targeting offset (a jet whose attackers miss)
    // is shot as a position, its own plus the offset; the shot has no
    // victim from here on (`reference/ea-Weapon.cpp:826-840`).
    if let Some(v) = victim {
        if let Some(offset) = crate::ai::jet::sneaky_targeting_offset(list, ctx.frame, v) {
            let p = list.objects[v].position;
            victim_pos = [p[0] + offset[0], p[1] + offset[1], p[2] + offset[2]];
            victim = None;
        }
    }
    let dist_sqr = match victim {
        Some(v) => {
            if kind_of!(&ctx.things.templates[list.objects[v].template], "BRIDGE") {
                let points = crate::terrain::get_bridge_attack_points(
                    &list.bridges,
                    list.objects[v].id,
                    list.objects[v].position,
                );
                let mut dist_sqr =
                    partition::boundary_distance_2d_to_position(list, source, points[0]);
                victim_pos = points[0];
                let dist_sqr2 =
                    partition::boundary_distance_2d_to_position(list, source, points[1]);
                if dist_sqr > dist_sqr2 {
                    dist_sqr = dist_sqr2;
                    victim_pos = points[1];
                }
                dist_sqr
            } else {
                victim_pos = list.objects[v].position;
                partition::boundary_distance_2d(list, source, v, f32::MAX).1
            }
        }
        None => partition::boundary_distance_2d_to_position(list, source, victim_pos),
    };
    if !shot.ignore_ranges && !template.leech_range_weapon {
        let range =
            (template.attack_range * bonus[BONUS_RANGE] - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
        if dist_sqr > range * range {
            return Ok(());
        }
    }
    if !shot.ignore_ranges {
        // `getMinimumAttackRange()` is a quarter cell inside the raw value.
        let minimum = (template.minimum_attack_range - PATHFIND_CELL_SIZE_F * 0.25).max(0.0);
        if dist_sqr < minimum * minimum && !shot.is_projectile_detonation {
            return Ok(());
        }
    }
    // The firer's drawable gets the weapon's fire (or detonation) FX for
    // its veterancy (`handleWeaponFireFX`); the client's record.
    {
        let vet = list.objects[source].veterancy_level;
        let fxs = if shot.is_projectile_detonation {
            &template.projectile_detonate_fxs
        } else {
            &template.fire_fxs
        };
        let target = match victim {
            Some(v) => crate::physics::center_position(&list.objects[v]),
            None => victim_pos,
        };
        // A stealthed, undetected, undisguised firer that is not a mine
        // plays no fire FX for anyone but its controller unless the weapon
        // `PlayFXWhenStealthed` ("pretend like we did the fx").
        let firer = &list.objects[source];
        let hidden_when_stealthed = firer.status & status_bit!("STEALTHED") != 0
            && firer.status & (status_bit!("DETECTED") | status_bit!("DISGUISED")) == 0
            && !kind_of!(&ctx.things.templates[firer.template], "MINE")
            && !template.play_fx_when_stealthed;
        list.fx_events.push(crate::fx_events::FxEvent::WeaponFx {
            weapon: template.name_key,
            fx: fxs.get(vet).copied().flatten(),
            source: source_id,
            slot: shot.wslot,
            source_position: source_pos,
            target,
            projectile_detonation: shot.is_projectile_detonation,
            hidden_when_stealthed,
            player: crate::upgrade::controlling_player(list, ctx, source),
        });
    }
    let ocls = if shot.is_projectile_detonation {
        &template.projectile_detonation_ocl_names
    } else {
        &template.fire_ocl_names
    };
    let name = &ocls[list.objects[source].veterancy_level];
    if !name.is_empty() {
        let ocl = ctx.ocls.find(name, ctx.name_keys);
        crate::ocl::create(list, ctx, ocl, source, None, 0)?;
    }
    let mut destination = victim_pos;
    let mut scatter = 0.0;
    let victim_is = |list: &ObjectList, kind: &str| {
        victim.is_some_and(|v| is_kind_of(&ctx.things.templates[list.objects[v].template], kind))
    };
    let inaccurate = template.infantry_inaccuracy_dist > 0.0 && victim_is(list, "INFANTRY");
    if template.scatter_radius > 0.0 || inaccurate {
        scatter = template.scatter_radius;
        let mut target_layer = crate::object::LAYER_GROUND;
        if let Some(v) = victim {
            if victim_is(list, "STRUCTURE") {
                destination = crate::physics::center_position(&list.objects[v]);
            }
            if inaccurate {
                scatter += template.infantry_inaccuracy_dist;
            }
            target_layer = list.objects[v].layer;
        }
        scatter = ctx.random.real_f32(0.0, scatter);
        let angle = ctx.random.real_f32(0.0, 2.0 * PI);
        destination[0] += iron_dunes_core::fast_math::x87_mul_ext(
            scatter,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        );
        destination[1] += iron_dunes_core::fast_math::x87_mul_ext(
            scatter,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
        );
        destination[2] =
            crate::ai::layer_height(list, ctx, destination[0], destination[1], target_layer)?;
    }
    let projectile = if template.projectile_name.is_empty() || shot.is_projectile_detonation {
        None
    } else {
        // `WeaponTemplate::postProcessLoad` leaves a named projectile that
        // is not in the thing factory with no template (it only asserts),
        // so such a shot takes the no-projectile path, like an unset one.
        ctx.things.find_index(&template.projectile_name)
    };
    if let Some(projectile) = projectile {
        let target = if scatter > 0.0 { None } else { victim };
        return launch_projectile(
            list,
            ctx,
            source,
            template,
            projectile,
            target,
            destination,
            victim,
            victim_pos,
            shot,
        );
    }
    let at_self = template.damage_dealt_at_self_position;
    let damage_id = match victim {
        Some(v) if !at_self => list.objects[v].id,
        _ => INVALID_ID,
    };
    if !template.laser_name.is_empty() {
        let (primary, secondary) = (
            template.primary_damage_radius * bonus[BONUS_RADIUS],
            template.secondary_damage_radius * bonus[BONUS_RADIUS],
        );
        let mut id = damage_id;
        let laser_victim;
        if scatter <= primary || scatter <= secondary {
            if let Some(v) = victim {
                destination = list.objects[v].position;
            }
            laser_victim = victim;
        } else {
            id = INVALID_ID;
            laser_victim = None;
        }
        create_laser(list, ctx, source, template, laser_victim, destination)?;
        if !shot.inflict_damage {
            return Ok(());
        }
        return deal_damage(list, ctx, source_id, template, destination, id, bonus);
    }
    let d = [
        victim_pos[0] - source_pos[0],
        victim_pos[1] - source_pos[1],
        victim_pos[2] - source_pos[2],
    ];
    let delay = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() / template.weapon_speed;
    let damage_pos = if at_self { source_pos } else { victim_pos };
    // A decoyed missile's detonation deals none (`ea-Weapon.cpp:1052-1087`).
    if !shot.inflict_damage {
        return Ok(());
    }
    if delay < 1.0 {
        return deal_damage(list, ctx, source_id, template, damage_pos, damage_id, bonus);
    }
    list.delayed_damage.push(DelayedDamage {
        weapon: template.name_key,
        pos: damage_pos,
        frame: ctx.frame + partition::real_to_int_ceil(delay) as u32,
        source: source_id,
        victim: damage_id,
        bonus: *bonus,
    });
    Ok(())
}

/// The module `findSpecialPowerCompletionDie` finds, if any.
fn special_power_completion_die(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            crate::upgrade::module_data(list, ctx, object, module),
            Some(ModuleData::SpecialPowerCompletionDie(_))
        )
    })
}

/// `SpecialPowerCompletionDie::notifyScriptEngine`: a die whose creator was
/// set notes its power as completed for its controlling player, exactly as
/// its `onDie` does when the die's mux applies. The `onDie` mux is not
/// consulted here.
fn notify_special_power_completion(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let Some(ModuleData::SpecialPowerCompletionDie(data)) =
        crate::upgrade::module_data(list, ctx, object, module)
    else {
        return;
    };
    let Some(power) = data
        .special_power
        .as_ref()
        .filter(|power| !power.is_empty())
    else {
        return;
    };
    let completion = match &list.objects[object].modules[module].state {
        ModuleState::StructureCollapse(collapse) => collapse.special_power_completion,
        _ => None,
    };
    let Some(completion) = completion.filter(|completion| completion.creator_set) else {
        return;
    };
    if completion.creator == INVALID_ID || list.scripts.is_none() {
        return;
    }
    let player = controlling_player(list, ctx, object);
    crate::script_engine::engine(list)
        .finished_special_powers
        .push((player, power.clone(), completion.creator));
}

/// The projectile part of `fireWeaponTemplate`: on the firer's default
/// team, made by it, launched by the module with a
/// `ProjectileUpdateInterface`, or, with none, put at the destination.
/// `original` is the victim a missile's countermeasures would look at, and
/// the stream's, with `victim_pos`. With a battle plan active, the original
/// applies `Player::applyBattlePlanBonusesForObject` to the new projectile
/// (`reference/ea-Weapon.cpp:1107-1113`): the producer's kinds validate it,
/// and the projectile gets the `WEAPONBONUSCONDITION_BATTLEPLAN_*`
/// conditions.
#[allow(clippy::too_many_arguments)]
fn launch_projectile(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    plan: usize,
    target: Option<usize>,
    destination: [f32; 3],
    original: Option<usize>,
    victim_pos: [f32; 3],
    shot: &Shot<'_>,
) -> io::Result<()> {
    let player = controlling_player(list, ctx, source);
    let team = ctx.players.players[player].default_team;
    let projectile = new_object(list, ctx, plan, team, 0)?;
    list.objects[projectile].producer = list.objects[source].id;
    if ctx.players.players[player].num_battle_plans_active() > 0 {
        crate::player::apply_battle_plan_bonuses_for_object(list, ctx, player, projectile)?;
    }
    // `findSpecialPowerCompletionDie` on the firer then the projectile: the
    // firer's die notes its power now and its projectile's die is left
    // creatorless; without a firer die, the projectile's die takes the firer
    // as creator.
    if let Some(module) = special_power_completion_die(list, ctx, source) {
        notify_special_power_completion(list, ctx, source, module);
        if let Some(module) = special_power_completion_die(list, ctx, projectile) {
            crate::death::set_special_power_completion_creator(
                list, projectile, module, INVALID_ID,
            );
        }
    } else if let Some(module) = special_power_completion_die(list, ctx, projectile) {
        let creator = list.objects[source].id;
        crate::death::set_special_power_completion_creator(list, projectile, module, creator);
    }
    new_projectile_fired(
        list, ctx, source, template, projectile, original, victim_pos, shot,
    )?;
    match crate::projectile::projectile_module(list, ctx, projectile) {
        Some(module) => {
            use iron_dunes_data::module::ModuleData;
            match crate::upgrade::module_data(list, ctx, projectile, module) {
                Some(ModuleData::DumbProjectileBehavior(data)) => {
                    let launch_transform =
                        calc_projectile_launch_position(list, ctx, source, shot)?;
                    crate::projectile::launch(
                        list,
                        ctx,
                        projectile,
                        module,
                        data,
                        target,
                        destination,
                        source,
                        template,
                        &launch_transform,
                    )?
                }
                Some(ModuleData::MissileAiUpdate(data)) => {
                    let launch_transform =
                        calc_projectile_launch_position(list, ctx, source, shot)?;
                    crate::ai::missile::launch(
                        list,
                        ctx,
                        projectile,
                        module,
                        data,
                        target,
                        destination,
                        source,
                        template,
                        &launch_transform,
                    )?
                }
                Some(ModuleData::NeutronMissileUpdate(data)) => crate::ai::missile::launch_neutron(
                    list,
                    ctx,
                    projectile,
                    module,
                    data,
                    target,
                    destination,
                    source,
                    shot.wslot,
                    shot.barrel,
                )?,
                // EA has no other `ProjectileUpdateInterface` implementation;
                // a projectile without one is put at its destination.
                _ => set_position(list, ctx, projectile, destination)?,
            }
        }
        None => set_position(list, ctx, projectile, destination)?,
    }
    let thing = &ctx.things.templates[list.objects[projectile].template];
    if kind_of!(thing, "SMALL_MISSILE") {
        if let Some(v) = original {
            crate::countermeasures::report_missile(list, ctx, v, projectile);
        }
    }
    Ok(())
}
/// `Weapon::newProjectileFired`: a weapon with a stream makes one on the
/// firer's default team, if the one it has is gone, and tells it of the
/// projectile, the stream at the firer.
#[allow(clippy::too_many_arguments)]
fn new_projectile_fired(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    projectile: usize,
    victim: Option<usize>,
    victim_pos: [f32; 3],
    shot: &Shot<'_>,
) -> io::Result<()> {
    if template.projectile_stream_name.is_empty() {
        return Ok(());
    }
    let existing = match shot.weapon {
        ShotWeapon::Set(slot) => {
            let id = list.objects[source].weapon_set.weapons[slot]
                .as_ref()
                .expect("a weapon to fire")
                .projectile_stream;
            list.find(id)
        }
        ShotWeapon::Module(module, slot) => {
            let id = weapon_slot(list, source, module, slot)
                .expect("a weapon to fire")
                .projectile_stream;
            list.find(id)
        }
        ShotWeapon::Temporary => None,
    };
    let stream = match existing {
        Some(stream) => stream,
        None => {
            let Some(plan) = ctx.things.find_index(&template.projectile_stream_name) else {
                return Ok(());
            };
            let player = controlling_player(list, ctx, source);
            let team = ctx.players.players[player].default_team;
            let stream = new_object(list, ctx, plan, team, 0)?;
            let id = list.objects[stream].id;
            match shot.weapon {
                ShotWeapon::Set(slot) => {
                    list.objects[source].weapon_set.weapons[slot]
                        .as_mut()
                        .expect("a weapon to fire")
                        .projectile_stream = id;
                }
                ShotWeapon::Module(module, slot) => {
                    weapon_slot(list, source, module, slot)
                        .expect("a weapon to fire")
                        .projectile_stream = id;
                }
                ShotWeapon::Temporary => {}
            }
            stream
        }
    };
    let pos = list.objects[source].position;
    crate::projectile::add_to_stream(
        list, ctx, stream, pos, source, projectile, victim, victim_pos,
    )
}

/// `Weapon::createLaser`: a thing on the firer's default team, at the
/// firer. Its `LaserUpdate` is the drawable's.
fn create_laser(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    template: &WeaponTemplate,
    victim: Option<usize>,
    victim_pos: [f32; 3],
) -> io::Result<()> {
    let Some(plan) = ctx.things.find_index(&template.laser_name) else {
        return Ok(());
    };
    let player = controlling_player(list, ctx, source);
    let team = ctx.players.players[player].default_team;
    let laser = new_object(list, ctx, plan, team, 0)?;
    let pos = list.objects[source].position;
    set_position(list, ctx, laser, pos)?;
    // The client's `initLaser`: a victim on the ground (not a projectile,
    // not an airborne target) is aimed at 10 above its feet.
    let mut end = victim_pos;
    if let Some(v) = victim {
        let o = &list.objects[v];
        if !kind_of!(&ctx.things.templates[o.template], "PROJECTILE")
            && o.status & crate::ai::OBJECT_STATUS_AIRBORNE_TARGET == 0
        {
            end[2] += 10.0;
        }
    }
    let bone = template.laser_bone_name.clone();
    crate::fx_events::record_laser(list, laser, source, pos, end, &bone);
    Ok(())
}

/// `WeaponTemplate::dealDamageInternal` around a position: each object
/// within the damage radius (bounding spheres, in three dimensions) the
/// weapon affects takes the primary damage within the primary radius and
/// the secondary beyond. With no radius, only the primary victim is hit,
/// at the primary damage. The primary victim's position replaces the one
/// given, and the weapon's mask of what it affects does not apply to it. A
/// source that is gone is free of those masks. A weapon that kills its
/// firer gives it a huge amount of its damage: with a radius, as the firer
/// comes up among the rest; without, instead of hurting the victim.
/// A historic bonus is checked first ([`historic_bonus`]). A directional
/// weapon hits only what lies in its cone, its primary victim included.
fn deal_damage(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: ObjectId,
    template: &WeaponTemplate,
    pos: [f32; 3],
    primary_victim: ObjectId,
    bonus: &WeaponBonus,
) -> io::Result<()> {
    let source = list.find(source);
    let primary_victim = list.find(primary_victim);
    historic_bonus(list, ctx, source, template, pos)?;
    let affects = template.affects_mask;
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
        if affects & WEAPON_KILLS_SELF != 0 {
            // Only the firer, blindly given a huge amount of the weapon's
            // damage, from itself; the victim is spared.
            if let Some(source) = source {
                body::attempt_damage(
                    list,
                    ctx,
                    source,
                    &DamageInfo {
                        damage_type: template.damage_type,
                        death_type: template.death_type,
                        kill: false,
                        source: Some(source),
                        amount: crate::collide::HUGE_DAMAGE_AMOUNT,
                        status_type: template.damage_status_type,
                    },
                )?;
            }
            return Ok(());
        }
        primary_victim.into_iter().collect()
    };
    for victim in victims {
        let amount = if radius <= 0.0
            || partition::boundary_distance_3d_from(list, pos, victim, radius * radius).1
                <= primary_radius_sqr
        {
            primary
        } else {
            secondary
        };
        // `dealDamageInternal`'s directional damage, checked before the
        // primary victim's affects-mask bypass (`deal`'s `None` source for
        // it) and so applying to it too.
        if !radius_damage_allows(list, template, source, victim) {
            continue;
        }
        let Some(source) = source.filter(|_| Some(victim) != primary_victim) else {
            deal(list, ctx, source, template, victim, amount)?;
            continue;
        };
        if affects & WEAPON_KILLS_SELF != 0 && victim == source {
            let huge = crate::collide::HUGE_DAMAGE_AMOUNT;
            deal(list, ctx, Some(source), template, victim, huge)?;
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
        // `isSignificantlyAboveTerrain` measures from the victim's own layer
        // (`Object::calculateHeightAboveTerrain`, `ea-Object.cpp:2775-2781`),
        // so a unit on a bridge deck is not airborne.
        if affects & WEAPON_DOESNT_AFFECT_AIRBORNE != 0
            && crate::ai::chase::is_significantly_above_terrain(list, ctx, victim)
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
        deal(list, ctx, Some(source), template, victim, amount)?;
    }
    Ok(())
}

/// `WeaponTemplate::dealDamageInternal`'s cone: a radius damage angle under
/// PI lets only victims within that angle of the firer's X axis be hit. No
/// source cannot give a direction, and `Vector3::Normalize` leaves a vector
/// of no length zero, whose dot product with the source's is zero.
fn radius_damage_allows(
    list: &ObjectList,
    template: &WeaponTemplate,
    source: Option<usize>,
    victim: usize,
) -> bool {
    if template.radius_damage_angle < PI {
        let Some(source) = source else {
            return false;
        };
        let transform = object_transform(list, source);
        // `Matrix3D::Get_X_Vector`: the rotation's first column.
        let source_vector = [transform.0[0][0], transform.0[1][0], transform.0[2][0]];
        let victim_position = list.objects[victim].position;
        let source_position = list.objects[source].position;
        let damage_vector = [
            victim_position[0] - source_position[0],
            victim_position[1] - source_position[1],
            victim_position[2] - source_position[2],
        ];
        // Retail (VA 0x5e3700-0x5e386a) sums the source vector's squares x
        // first but the damage vector's z first, and the dot product z
        // first too; each partial sum rounds to 24 bits.
        let source_vector = normalize(source_vector);
        let damage_vector = normalize_z_first(damage_vector);
        let dot = (damage_vector[2] * source_vector[2] + damage_vector[1] * source_vector[1])
            + damage_vector[0] * source_vector[0];
        // The original skips on `dot < cos`; a NaN comparison is false and
        // so does not skip.
        let cos = iron_dunes_core::fast_math::x87_cos(template.radius_damage_angle);
        return dot
            .partial_cmp(&cos)
            .is_none_or(|order| order != std::cmp::Ordering::Less);
    }
    true
}

/// `Vector3::Normalize`: the retail `WWMath::Inv_Sqrt`, with a zero vector
/// left as it is.
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
    if len2 == 0.0 {
        return v;
    }
    let oolen = iron_dunes_core::fast_math::inv_sqrt(len2);
    v.map(|c| c * oolen)
}

/// [`normalize`] as retail inlines it for the damage vector: the squares
/// summed `z*z + y*y + x*x`.
fn normalize_z_first(v: [f32; 3]) -> [f32; 3] {
    let len2 = v[2] * v[2] + v[1] * v[1] + v[0] * v[0];
    if len2 == 0.0 {
        return v;
    }
    let oolen = iron_dunes_core::fast_math::inv_sqrt(len2);
    v.map(|c| c * oolen)
}

/// `trimOldHistoricDamage` and the historic bonus of
/// `WeaponTemplate::dealDamageInternal`: the template's blows older than the
/// global limit go (with unsigned frames, early on that is all of them).
/// A weapon with a bonus (other than itself) counts its blows within its
/// bonus time and radius (in two dimensions) of this place; with enough,
/// counting this one, its bonus weapon fires here from the source and the
/// list empties, else this blow joins it.
fn historic_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: Option<usize>,
    template: &WeaponTemplate,
    pos: [f32; 3],
) -> io::Result<()> {
    let now = ctx.frame;
    let key = template.name_key;
    let at = list.historic_damage.iter().position(|(k, _)| *k == key);
    if let Some(at) = at {
        let expiration = now.wrapping_sub(ctx.minefield.historic_damage_limit);
        let blows = &mut list.historic_damage[at].1;
        while blows.front().is_some_and(|&(frame, _)| frame <= expiration) {
            blows.pop_front();
        }
    }
    if template.historic_bonus_count <= 0 || template.historic_bonus_weapon == Some(key) {
        return Ok(());
    }
    let at = match at {
        Some(at) => at,
        None => {
            list.historic_damage
                .push((key, std::collections::VecDeque::new()));
            list.historic_damage.len() - 1
        }
    };
    let rad_sqr = template.historic_bonus_radius * template.historic_bonus_radius;
    let oldest = now.wrapping_sub(template.historic_bonus_time);
    let count = list.historic_damage[at]
        .1
        .iter()
        .filter(|&&(frame, p)| {
            let (dx, dy) = (pos[0] - p[0], pos[1] - p[1]);
            frame >= oldest && dx * dx + dy * dy < rad_sqr
        })
        .count() as i32;
    if count < template.historic_bonus_count - 1 {
        list.historic_damage[at].1.push_back((now, pos));
        return Ok(());
    }
    let bonus = template
        .historic_bonus_weapon
        .and_then(|k| ctx.weapons.get(k));
    // `dealDamageInternal` requires a source id (`sourceID == 0` returns),
    // but the source it then finds may be dead, and the original passes that
    // null into `createAndFireTempWeapon`, whose `loadAmmoNow` computes the
    // bonus from it. Rather than reproduce that crash the port fires nothing
    // from a dead source and still clears the list.
    if let (Some(bonus), Some(source)) = (bonus, source) {
        fire_temp_weapon_at_position(list, ctx, source, bonus, pos)?;
    }
    if let Some(entry) = list.historic_damage.iter_mut().find(|(k, _)| *k == key) {
        entry.1.clear();
    }
    Ok(())
}

/// The damage of one victim. A projectile's damage is its launcher's, much
/// more useful to the AI, but its shockwave is computed from the projectile
/// itself: `dealDamageInternal` takes the direction before it replaces the
/// source with the launcher.
fn deal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: Option<usize>,
    template: &WeaponTemplate,
    victim: usize,
    amount: f32,
) -> io::Result<()> {
    // `WeaponTemplate::dealDamageInternal` fills `m_shockWaveVector` from
    // the source object before replacing a projectile's `m_sourceID` with
    // its launcher, so the push is measured from the impact, not the firer.
    let shockwave = crate::physics::shockwave_vector(list, source, victim, template);
    let mut source = source;
    if let Some(from) = source {
        if let Some(pui) = crate::projectile::pui(list, ctx, from) {
            source = list.find(crate::projectile::launcher_of(list, from, pui)?);
        }
    }
    // The damage info's shock wave reaches the victim's body, which a hive
    // hands on to its slave with the damage.
    list.pending_shockwave = shockwave;
    let dealt = body::attempt_damage(
        list,
        ctx,
        victim,
        &DamageInfo {
            damage_type: template.damage_type,
            death_type: template.death_type,
            kill: false,
            source,
            amount,
            status_type: template.damage_status_type,
        },
    );
    list.pending_shockwave = None;
    dealt?;
    crate::physics::apply_shockwave(list, ctx, shockwave, victim);
    Ok(())
}

/// `WeaponTemplate::shouldProjectileCollideWith`: its intended victim,
/// always; never its launcher or what holds it; never what is already
/// burned by fire or a beam; never an airfield or flight deck whose
/// reserved plane is the victim; never something with a sneaky targeting
/// offset; otherwise as the weapon's collide mask says.
pub(crate) fn should_projectile_collide_with(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    template: &WeaponTemplate,
    launcher: Option<usize>,
    projectile: usize,
    other: usize,
    intended_victim: ObjectId,
) -> io::Result<bool> {
    let them = &list.objects[other];
    if intended_victim == them.id {
        return Ok(true);
    }
    if let Some(launcher) = launcher {
        if launcher == other || list.objects[launcher].contained_by == Some(other) {
            return Ok(false);
        }
    }
    if matches!(
        DAMAGE_TYPE_NAMES[template.damage_type],
        "FLAME" | "PARTICLE_BEAM"
    ) && them.status & status_bit!("BURNED") != 0
    {
        return Ok(false);
    }
    let thing = &ctx.things.templates[them.template];
    if kind_of!(thing, "FS_AIRFIELD") {
        // An airfield's invisible geometry can be hit while its plane is
        // targeted: a plane that has a space reserved there belongs to it,
        // so the collision is not with the airfield. Both behavior modules
        // that expose `getParkingPlaceBehaviorInterface` count, as the
        // original's loop asks every module for the interface.
        for module in 0..list.objects[other].modules.len() {
            match crate::upgrade::module_data(list, ctx, other, module) {
                Some(ModuleData::ParkingPlaceBehavior(_)) => {
                    if crate::parking_place::has_reserved_space(
                        list,
                        other,
                        module,
                        intended_victim,
                    ) {
                        return Ok(false);
                    }
                }
                Some(ModuleData::FlightDeckBehavior(_)) => {
                    let reserved = match &list.objects[other].modules[module].state {
                        ModuleState::Ai(ai) => ai.flight_deck.as_ref().is_some_and(|deck| {
                            crate::flight_deck::has_reserved_space(deck, intended_victim)
                        }),
                        _ => false,
                    };
                    if reserved {
                        return Ok(false);
                    }
                }
                _ => {}
            }
        }
    }
    // Something with a sneaky targeting offset is momentarily immune to
    // being hit (`reference/ea-Weapon.cpp:726-732`).
    if crate::ai::jet::sneaky_targeting_offset(list, ctx.frame, other).is_some() {
        return Ok(false);
    }
    let bit = |name: &str| {
        let index = WEAPON_COLLIDE_MASK_NAMES.iter().position(|&n| n == name);
        1 << index.expect("a known collide mask")
    };
    let mut required = match relationship(list, ctx, projectile, other) {
        Relationship::Allies => bit("ALLIES"),
        Relationship::Enemies => bit("ENEMIES"),
        Relationship::Neutral => 0,
    };
    if kind_of!(thing, "STRUCTURE") {
        required |=
            if controlling_player(list, ctx, other) == controlling_player(list, ctx, projectile) {
                bit("CONTROLLED_STRUCTURES")
            } else {
                bit("STRUCTURES")
            };
    }
    for (kind, mask) in [
        ("SHRUBBERY", "SHRUBBERY"),
        ("PROJECTILE", "PROJECTILES"),
        ("SMALL_MISSILE", "SMALL_MISSILES"),
        ("BALLISTIC_MISSILE", "BALLISTIC_MISSILES"),
    ] {
        if is_kind_of(thing, kind) {
            required |= bit(mask);
        }
    }
    if thing.fence_width > 0.0 {
        required |= bit("WALLS");
    }
    Ok(template.collide_mask & required != 0)
}

/// `Weapon::calcProjectileLaunchPosition`: the launch bone's transform (from
/// the launcher itself if it has none), turned and pitched with its turret,
/// in the world. A rider its container encloses launches from where it is.
fn calc_projectile_launch_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    launcher: usize,
    shot: &Shot<'_>,
) -> io::Result<Matrix3D> {
    calc_projectile_launch_position_for(list, ctx, launcher, shot.wslot, shot.barrel, true)
}

/// [`calc_projectile_launch_position`] for weapon slot `wslot`'s barrel
/// `barrel`, with its turret's angle and pitch.
pub fn projectile_launch_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    launcher: usize,
    wslot: usize,
    barrel: usize,
) -> io::Result<Matrix3D> {
    calc_projectile_launch_position_for(list, ctx, launcher, wslot, barrel, true)
}

/// `NeutronMissileUpdate::doLaunch`'s launch transform: the projectile-launch
/// offset with `TURRET_INVALID`, so no turret angle or pitch is applied, in
/// the world at the launcher's current transform.
pub(crate) fn neutron_launch_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    launcher: usize,
    wslot: usize,
    barrel: usize,
) -> io::Result<Matrix3D> {
    calc_projectile_launch_position_for(list, ctx, launcher, wslot, barrel, false)
}

/// `Thing::convertBonePosToWorldPos` of a launch offset: `Matrix3D::mul`'s
/// grouping inlined, on the x87, as for a container's fire points. A ground
/// launcher's Z row drifts into `f32` denormals, and a product there keeps
/// its 24 bits in the register until the store rounds it once (crafted13
/// s8: a Humvee's missile at 59940, `800022F9` where `f32` gives `800022F8`).
fn launch_world(launcher: &Matrix3D, attach: &Matrix3D) -> Matrix3D {
    Matrix3D::multiply_retail_x87(launcher, attach)
}

fn calc_projectile_launch_position_for(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    launcher: usize,
    wslot: usize,
    barrel: usize,
    with_turret: bool,
) -> io::Result<Matrix3D> {
    if let Some(container) = list.objects[launcher].contained_by {
        if crate::contain::encloses(list, ctx, container, launcher) {
            return Ok(object_transform(list, launcher));
        }
    }
    let turret = if with_turret {
        crate::ai::turret_for_weapon_slot(list, ctx, launcher, wslot)
    } else {
        None
    };
    let offset = crate::art::projectile_launch_offset(
        list,
        ctx,
        launcher,
        wslot,
        barrel,
        turret.map(|(slot, ..)| slot),
    )?;
    let (mut attach, turn_pos, pitch_pos) =
        offset.unwrap_or((Matrix3D::IDENTITY, [0.0; 3], [0.0; 3]));
    if let Some((_, turret_angle, turret_pitch)) = turret {
        let mut pitch = Matrix3D::IDENTITY;
        pitch.translate(pitch_pos);
        pitch.pre_rotate_y(-turret_pitch);
        pitch.translate(pitch_pos.map(|c| -c));
        let mut turn = Matrix3D::IDENTITY;
        turn.translate(turn_pos);
        turn.pre_rotate_z(turret_angle);
        turn.translate(turn_pos.map(|c| -c));
        let tmp = attach;
        attach = Matrix3D::multiply_retail(&turn, &pitch);
        attach.post_mul_retail(&tmp);
    }
    let world = launch_world(&object_transform(list, launcher), &attach);
    crate::trace_obj!(
        ctx.frame,
        list.objects[launcher].id,
        "launch slot {wslot} barrel {barrel} turret {:?} turn {turn_pos:?} pitch {pitch_pos:?} offset {:?} world {:?}",
        turret,
        offset.map(|o| o.0),
        world.translation()
    );
    Ok(world)
}

/// `Weapon::positionProjectileForLaunch`: at the launch transform,
/// its experience going to the launcher, its launcher's velocity added and
/// the launcher not collided with.
pub(crate) fn position_projectile_for_launch(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    projectile: usize,
    launcher: usize,
    transform: &Matrix3D,
) -> io::Result<()> {
    crate::object::set_transform_matrix(list, ctx, projectile, transform)?;
    list.objects[projectile].experience_sink = list.objects[launcher].id;
    crate::physics::launch_from(list, ctx, projectile, launcher);
    Ok(())
}

#[cfg(test)]
mod normalize_tests {
    use super::*;

    #[test]
    fn damage_vector_normalizes_z_first() {
        let v = [202.55f32, 33.87, 85.38];
        // Squares summed z first: 0x4741_376d; x first: 0x4741_376c.
        let oolen = iron_dunes_core::fast_math::inv_sqrt(f32::from_bits(0x4741_376d));
        let expected = v.map(|c| (c * oolen).to_bits());
        assert_eq!(normalize_z_first(v).map(f32::to_bits), expected);
        let x_first = iron_dunes_core::fast_math::inv_sqrt(f32::from_bits(0x4741_376c));
        assert_ne!(oolen.to_bits(), x_first.to_bits());
    }

    fn matrix(words: [u32; 12]) -> Matrix3D {
        let mut m = [[0.0; 4]; 3];
        for (i, w) in words.iter().enumerate() {
            m[i / 4][i % 4] = f32::from_bits(*w);
        }
        Matrix3D(m)
    }

    fn words(m: &Matrix3D) -> Vec<u32> {
        m.0.iter().flatten().map(|v| v.to_bits()).collect()
    }

    /// Crafted13 s8 at 59940: Humvee 6648's tilt is denormal, and retail's
    /// missile launch transform takes `800022F9` in [2][0], where `f32`
    /// arithmetic rounds the denormal products early and gives `800022F8`.
    #[test]
    fn a_launch_offset_through_a_denormal_tilt_rounds_at_the_store() {
        let launcher = matrix([
            0x3EA3_6E8F,
            0x3F72_9B9E,
            0x8000_11B4,
            0x4442_2956,
            0xBF72_9B9E,
            0x3EA3_6E8F,
            0x8000_24CC,
            0x44EF_E3CC,
            0x8000_1E90,
            0x0000_1E90,
            0x3F80_0000,
            0x42C6_C000,
        ]);
        let attach = matrix([
            0x3F7C_D76E,
            0x3E20_5B9B,
            0,
            0x40D8_830E,
            0xBE20_5B9B,
            0x3F7C_D76E,
            0,
            0xC07B_4A0B,
            0,
            0,
            0x3F80_0000,
            0x4168_D5E6,
        ]);
        let world = launch_world(&launcher, &attach);
        assert_eq!(
            words(&world),
            [
                0x3E2A_DCA7,
                0x3F7C_694B,
                0x8000_11B4,
                0x4441_C56A,
                0xBF7C_694B,
                0x3E2A_DCA7,
                0x8000_24CC,
                0x44EE_EE81,
                0x8000_22F9,
                0x0000_1966,
                0x3F80_0000,
                0x42E3_DABD,
            ]
        );
        assert_eq!(
            Matrix3D::multiply_retail(&launcher, &attach).0[2][0].to_bits(),
            0x8000_22F8
        );
    }
}
