// Based on EA's FiringTracker.cpp; see reference/ea-FiringTracker.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `FiringTracker`: the per-object shot history that turns consecutive
//! shots into the `CONTINUOUS_FIRE_MEAN` and `CONTINUOUS_FIRE_FAST` weapon
//! bonus conditions, and clears them after the weapon's coast time. It also
//! marks a target that is on fire with `TARGET_FAERIE_FIRE` and reloads a
//! clip that has been idle for `AutoReloadWhenIdle`. The state lives on the
//! object's weapon set, as the retail object owns one tracker next to it.

use crate::module::{Helper, ModuleKind};
use crate::object::{NewObjectContext, ObjectId, ObjectList, INVALID_ID};
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::weapon::set_weapon_bonus_condition;
use oxide_hour_data::weapon::WeaponTemplate;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: u32 = 30;

/// The `WeaponBonusConditionType` indices of the conditions this helper
/// changes (`reference/ea-Weapon.h`/`WEAPON_BONUS_NAMES`).
const CONTINUOUS_FIRE_MEAN: u32 = 1 << 2;
const CONTINUOUS_FIRE_FAST: u32 = 1 << 3;
const TARGET_FAERIE_FIRE: u32 = 1 << 22;

/// `FiringTracker`'s logic state; `m_audioHandle` and the drawable model
/// conditions are the client's.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FiringTracker {
    /// `m_consecutiveShots`.
    pub consecutive_shots: i32,
    /// `m_victimID`.
    pub victim: ObjectId,
    /// `m_frameToStartCooldown`.
    pub frame_to_start_cooldown: u32,
    /// `m_frameToForceReload`.
    pub frame_to_force_reload: u32,
    /// `m_frameToStopLoopingSound`; only its sleep timing is logical.
    pub frame_to_stop_looping_sound: u32,
}

impl FiringTracker {
    /// The constructor's state: no shots, no timers.
    pub fn new() -> Self {
        Self::default()
    }

    /// `getNumConsecutiveShotsAtVictim`.
    pub fn consecutive_shots_at(&self, victim: ObjectId) -> i32 {
        if victim == INVALID_ID || victim != self.victim {
            0
        } else {
            self.consecutive_shots
        }
    }
}

/// The weapon template values `shotFired` reads, copied out before the
/// mutable object borrow so the template store stays readable.
#[derive(Debug, Clone, Copy)]
pub struct ShotInfo {
    /// The weapon set slot of the weapon that fired, whose
    /// `getPossibleNextShotFrame` the coast starts from.
    pub slot: usize,
    pub continuous_fire_one_shots_needed: i32,
    pub continuous_fire_two_shots_needed: i32,
    pub continuous_fire_coast_frames: u32,
    pub auto_reload_when_idle_frames: u32,
    pub fire_sound_loop_time: u32,
}

impl ShotInfo {
    /// The shot values of `template`, the weapon in `slot` that fired.
    pub fn new(template: &WeaponTemplate, slot: usize) -> Self {
        Self {
            slot,
            continuous_fire_one_shots_needed: template.continuous_fire_one_shots_needed,
            continuous_fire_two_shots_needed: template.continuous_fire_two_shots_needed,
            continuous_fire_coast_frames: template.continuous_fire_coast_frames,
            auto_reload_when_idle_frames: template.auto_reload_when_idle_frames,
            fire_sound_loop_time: template.fire_sound_loop_time,
        }
    }
}

/// `FiringTracker::shotFired` (`reference/ea-FiringTracker.cpp:84-184`):
/// target faerie fire, the consecutive-shot count (a target switch within
/// the coast counts on), the idle reload timer, the coast timer, and the
/// mean/fast condition transitions. The fire sound and model conditions are
/// the client's.
pub fn shot_fired(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    victim: ObjectId,
    info: &ShotInfo,
) -> std::io::Result<()> {
    let now = ctx.frame;
    let faerie_fire = list
        .find(victim)
        .is_some_and(|victim| list.objects[victim].status & status_bit!("FAERIE_FIRE") != 0);
    if (list.objects[object].weapon_bonus_condition & TARGET_FAERIE_FIRE != 0) != faerie_fire {
        set_weapon_bonus_condition(list, ctx, object, TARGET_FAERIE_FIRE, faerie_fire)?;
    }

    let mut tracker = list.objects[object].weapon_set.firing_tracker.clone();
    if victim == tracker.victim {
        tracker.consecutive_shots = tracker.consecutive_shots.wrapping_add(1);
    } else if now < tracker.frame_to_start_cooldown {
        tracker.consecutive_shots = tracker.consecutive_shots.wrapping_add(1);
        tracker.victim = victim;
    } else {
        tracker.consecutive_shots = 1;
        tracker.victim = victim;
    }

    if info.auto_reload_when_idle_frames > 0 {
        tracker.frame_to_force_reload = now.wrapping_add(info.auto_reload_when_idle_frames);
    }
    tracker.frame_to_start_cooldown = if info.continuous_fire_coast_frames > 0 {
        // `weaponFired->getPossibleNextShotFrame()` as of now: a change to
        // TARGET_FAERIE_FIRE above has already re-timed the weapon
        // (`Weapon::onWeaponBonusChange`, reference/ea-Weapon.cpp:1959-1995).
        let next = list.objects[object].weapon_set.weapons[info.slot]
            .as_ref()
            .map_or(0, |weapon| weapon.when_we_can_fire_again);
        next.wrapping_add(info.continuous_fire_coast_frames)
    } else {
        0
    };
    tracker.frame_to_stop_looping_sound = if info.fire_sound_loop_time > 0 {
        now.wrapping_add(info.fire_sound_loop_time)
    } else {
        0
    };

    let condition = list.objects[object].weapon_bonus_condition;
    if condition & CONTINUOUS_FIRE_MEAN != 0 {
        if tracker.consecutive_shots < info.continuous_fire_one_shots_needed {
            cool_down(list, ctx, object, &mut tracker)?;
        } else if tracker.consecutive_shots > info.continuous_fire_two_shots_needed {
            speed_up(list, ctx, object)?;
        }
    } else if condition & CONTINUOUS_FIRE_FAST != 0 {
        if tracker.consecutive_shots < info.continuous_fire_two_shots_needed {
            cool_down(list, ctx, object, &mut tracker)?;
        }
    } else if tracker.consecutive_shots > info.continuous_fire_one_shots_needed {
        speed_up(list, ctx, object)?;
    }

    let sleep = calc_time_to_sleep(&tracker, now);
    list.objects[object].weapon_set.firing_tracker = tracker;
    wake(list, ctx, object, sleep);
    Ok(())
}

/// `FiringTracker::update` (`reference/ea-FiringTracker.cpp:187-224`):
/// idle reloads, the sound timer, then a cooldown one second after the
/// coast expired (and again if the first cooldown only left the slow
/// state).
pub fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> std::io::Result<u32> {
    let now = ctx.frame;
    let mut tracker = list.objects[object].weapon_set.firing_tracker.clone();
    if tracker.frame_to_force_reload != 0 && now >= tracker.frame_to_force_reload {
        reload_all_ammo_now(list, ctx, object);
        tracker.frame_to_force_reload = 0;
    }
    if tracker.frame_to_stop_looping_sound != 0 && now >= tracker.frame_to_stop_looping_sound {
        tracker.frame_to_stop_looping_sound = 0;
    }
    if tracker.frame_to_start_cooldown != 0 && now > tracker.frame_to_start_cooldown {
        tracker.frame_to_start_cooldown = now.wrapping_add(LOGICFRAMES_PER_SECOND);
        cool_down(list, ctx, object, &mut tracker)?;
        list.objects[object].weapon_set.firing_tracker = tracker;
        return Ok(LOGICFRAMES_PER_SECOND);
    }
    let sleep = calc_time_to_sleep(&tracker, now);
    list.objects[object].weapon_set.firing_tracker = tracker;
    Ok(sleep)
}

/// `FiringTracker::calcTimeToSleep` (`reference/ea-FiringTracker.cpp:226-261`).
fn calc_time_to_sleep(tracker: &FiringTracker, now: u32) -> u32 {
    if tracker.frame_to_stop_looping_sound == 0
        && tracker.frame_to_start_cooldown == 0
        && tracker.frame_to_force_reload == 0
    {
        return UPDATE_SLEEP_FOREVER;
    }
    let mut sleep = UPDATE_SLEEP_FOREVER;
    for timer in [
        tracker.frame_to_stop_looping_sound,
        tracker.frame_to_start_cooldown,
        tracker.frame_to_force_reload,
    ] {
        if timer == 0 {
            continue;
        }
        if timer <= now {
            sleep = UPDATE_SLEEP_NONE;
        } else if timer - now < sleep {
            sleep = timer - now;
        }
    }
    sleep
}

/// `FiringTracker::speedUp` (`reference/ea-FiringTracker.cpp:263-308`):
/// fast from mean, mean from nothing, each exclusive, on both the weapon
/// bonus and the model conditions.
fn speed_up(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> std::io::Result<()> {
    let condition = list.objects[object].weapon_bonus_condition;
    if condition & CONTINUOUS_FIRE_FAST != 0 {
        return Ok(());
    }
    // The drawable's model conditions follow the bonus, and the slow one
    // clears: a dead gun's last shot still picks its bones from its
    // `CONTINUOUS_FIRE_FAST ATTACKING` state over `RUBBLE` (z3-sw-bot-2v2).
    let (fast, mean, slow) = model_condition_bits();
    let set = if condition & CONTINUOUS_FIRE_MEAN != 0 {
        // The per-unit `VoiceRapidFire`, following the unit.
        let thing = &ctx.things.templates[list.objects[object].template];
        let id = list.objects[object].id;
        list.fx_events
            .object_per_unit_sound(thing, b"VoiceRapidFire", id);
        set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_FAST, true)?;
        set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_MEAN, false)?;
        fast
    } else {
        set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_MEAN, true)?;
        set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_FAST, false)?;
        mean
    };
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions & !(fast | mean | slow)) | set;
    Ok(())
}

/// `MODELCONDITION_CONTINUOUS_FIRE_FAST`, `_MEAN` and `_SLOW`.
fn model_condition_bits() -> (u128, u128, u128) {
    (
        crate::art::condition_bit("CONTINUOUS_FIRE_FAST"),
        crate::art::condition_bit("CONTINUOUS_FIRE_MEAN"),
        crate::art::condition_bit("CONTINUOUS_FIRE_SLOW"),
    )
}

/// `FiringTracker::coolDown` (`reference/ea-FiringTracker.cpp:310-348`):
/// all the way to zero; the coast timer only clears when neither condition
/// was set, so the first cooldown schedules one more pass.
fn cool_down(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    tracker: &mut FiringTracker,
) -> std::io::Result<()> {
    let condition = list.objects[object].weapon_bonus_condition;
    set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_FAST, false)?;
    set_weapon_bonus_condition(list, ctx, object, CONTINUOUS_FIRE_MEAN, false)?;
    // Straight to `CONTINUOUS_FIRE_SLOW` from either speed, or nothing at
    // all when already stopped.
    let (fast, mean, slow) = model_condition_bits();
    let set = if condition & (CONTINUOUS_FIRE_FAST | CONTINUOUS_FIRE_MEAN) == 0 {
        tracker.frame_to_start_cooldown = 0;
        0
    } else {
        slow
    };
    let o = &mut list.objects[object];
    o.module_conditions = (o.module_conditions & !(fast | mean | slow)) | set;
    tracker.consecutive_shots = 0;
    tracker.victim = INVALID_ID;
    Ok(())
}

/// `Object::reloadAllAmmo(TRUE)` through `WeaponSet::reloadAllAmmo`
/// (`reference/ea-WeaponSet.cpp:976-989`).
fn reload_all_ammo_now(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let now = ctx.frame;
    let shared = {
        let o = &list.objects[object];
        let thing = &ctx.things.templates[o.template];
        o.weapon_set
            .set
            .is_some_and(|set| thing.weapon_sets[set].share_weapon_reload_time)
    };
    for weapon in list.objects[object].weapon_set.weapons.iter_mut().flatten() {
        if let Some(template) = ctx.weapons.get(weapon.template) {
            weapon.load_ammo_now(template, now, shared);
        }
    }
    if shared {
        for weapon in list.objects[object].weapon_set.weapons.iter_mut().flatten() {
            weapon.status = crate::weapon::WeaponStatus::ReloadingClip;
            weapon.when_we_can_fire_again = now;
        }
    }
}

/// Wake the object's `FiringTracker` helper after `sleep`, as
/// `setWakeFrame(me, calcTimeToSleep())` does.
fn wake(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, sleep: u32) {
    let Some(helper) = list.objects[object]
        .modules
        .iter()
        .position(|module| module.kind == ModuleKind::Helper(Helper::FiringTracker))
    else {
        return;
    };
    crate::body::wake_module(list, ctx, object, helper, sleep);
}
