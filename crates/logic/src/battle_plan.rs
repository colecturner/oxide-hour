// Based on EA's BattlePlanUpdate.cpp and AIUpdate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `BattlePlanUpdate`: an American strategy center's battle plans,
//! unpacked, active and packed as the player picks them.

use crate::demo_trap::WEAPONSET_VETERAN;
use crate::module::ModuleState;
use crate::object::{find_weapon_template_set, NewObjectContext, ObjectList};
use crate::player::{change_battle_plan, BattlePlanBonuses};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::{BattlePlanUpdateModuleData, ModuleData};
use std::io;

/// A `BattlePlanUpdate`'s state: `m_status`, `m_currentPlan` (the plan the
/// building shows, which keeps packing until idle clears it),
/// `m_desiredPlan` (the plan the special power's command picks),
/// `m_planAffectingArmy` (the plan whose bonus the player currently has),
/// `m_bonuses` (the module's in-out bonus buffer) and `m_invalidSettings`.
/// The vision object is not modelled.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BattlePlan {
    pub status: TransitionStatus,
    pub current_plan: Option<Plan>,
    pub desired_plan: Option<Plan>,
    pub plan_affecting_army: Option<Plan>,
    /// `m_bonuses`; the default is all zeroes until `onObjectCreated`
    /// fills in the module data's kind masks.
    pub bonuses: BattlePlanBonuses,
    pub next_ready_frame: u32,
    pub invalid_settings: bool,
    /// `m_centeringTurret`: a bombardment turret is recentering before the
    /// plan can pack.
    pub centering_turret: bool,
}

/// `TransitionStatus`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum TransitionStatus {
    #[default]
    Idle,
    Unpacking,
    Active,
    Packing,
}

/// `BattlePlanStatus`, but `PLANSTATUS_NONE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Plan {
    Bombardment,
    HoldTheLine,
    SearchAndDestroy,
}

/// `BattlePlanUpdate::onObjectCreated`: without a special power
/// template its settings are invalid. Otherwise (the special power
/// module it finds and its sounds aside) the veteran weapon set flag is
/// set, which updates the weapon set at once (the current weapon back to
/// primary); with an AI, the primary weapon is locked until it is empty;
/// then `enableTurret` turns off the turret of the current weapon
/// (`getWhichTurretForCurWeapon`: the first turret whose slots include
/// the current weapon, if the set has a weapon there).
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    ai_module: Option<usize>,
    data: &BattlePlanUpdateModuleData,
) {
    let o = &mut list.objects[object];
    {
        let ModuleState::BattlePlan(plan) = &mut o.modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        // The constructor's `m_bonuses`: defaults with the module data's
        // member-kind masks.
        plan.bonuses.valid_kind_of = data.valid_member_kind_of;
        plan.bonuses.invalid_kind_of = data.invalid_member_kind_of;
    }
    if data.special_power.is_none() {
        let ModuleState::BattlePlan(plan) = &mut o.modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        plan.invalid_settings = true;
        return;
    }
    o.weapon_set_flags |= WEAPONSET_VETERAN;
    // `Object::setWeaponSetFlag` calls `WeaponSet::updateWeaponSet` at once,
    // and the AI then chooses (and temporarily locks) the primary weapon.
    crate::ai::attack::update_weapon_set(list, ctx, object);
    let Some(ai_module) = ai_module else {
        return;
    };
    crate::weapon::set_weapon_lock(
        &mut list.objects[object].weapon_set,
        0,
        crate::weapon::WeaponLock::Temporarily,
    );
    set_turret_enabled(list, ctx, object, ai_module, false);
}

/// The `m_*PlanAnimationFrames` of a plan.
fn animation_frames(data: &BattlePlanUpdateModuleData, plan: Plan) -> u32 {
    match plan {
        Plan::Bombardment => data.bombardment_plan_animation_frames,
        Plan::HoldTheLine => data.hold_the_line_plan_animation_frames,
        Plan::SearchAndDestroy => data.search_and_destroy_plan_animation_frames,
    }
}

/// `DISABLED_PARALYZED`, the fifth entry of `DISABLED_NAMES`.
const DISABLED_PARALYZED: usize = 4;

/// `BattlePlanUpdateModuleData::m_strategyCenterHoldTheLineMaxHealthChangeType`,
/// an index into `MAX_HEALTH_CHANGE_TYPE_NAMES`.
fn max_health_change(index: usize) -> crate::body::MaxHealthChange {
    use crate::body::MaxHealthChange;
    [
        MaxHealthChange::SameCurrentHealth,
        MaxHealthChange::PreserveRatio,
        MaxHealthChange::AddCurrentHealthToo,
    ][index]
}

fn relook(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize) {
    if list.objects[object].position != [0.0; 3] {
        crate::partition::handle_partition_cell_maintenance(list, ctx, object);
    }
}

/// `getObject()->setMaxHealth(...)` for the strategy center's own
/// hold-the-line bonus.
fn scale_center_max_health(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    scalar: f32,
    change_type: usize,
) {
    let thing = &ctx.things.templates[list.objects[object].template];
    let max = crate::body::max_health(&list.objects[object]) * scalar;
    // A living center keeps positive health, which is never rubble.
    let _ = crate::body::set_max_health(
        &mut list.objects[object],
        thing,
        &ctx.body,
        max,
        max_health_change(change_type),
    );
}

/// `Object::setVisionRange` and `setShroudClearingRange` for the strategy
/// center's search-and-destroy bonus, with retail's partition relook.
fn scale_center_sight(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    scalar: f32,
) {
    let o = &mut list.objects[object];
    o.vision_range *= scalar;
    o.shroud_clearing_range *= scalar;
    relook(list, ctx, object);
}

/// `StealthDetectorUpdate::setSDEnabled`: the found update module's flag,
/// then its wake frame, as `findUpdateModule` finds the first by name.
fn set_stealth_detection(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    enabled: bool,
) {
    let Some(module) = (0..list.objects[object].modules.len()).find(|&module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::StealthDetectorUpdate(_))
        )
    }) else {
        return;
    };
    let ModuleState::StealthDetector {
        enabled: detector_enabled,
    } = &mut list.objects[object].modules[module].state
    else {
        unreachable!("a StealthDetectorUpdate");
    };
    *detector_enabled = enabled;
    crate::body::wake_module(
        list,
        ctx,
        object,
        module,
        if enabled {
            crate::update::UPDATE_SLEEP_NONE
        } else {
            crate::update::UPDATE_SLEEP_FOREVER
        },
    );
}

/// `paralyzeTroop` (`reference/ea-BattlePlanUpdate.cpp:710-718`): every
/// object of the player, in `Player::iterateObjects` order, of a valid and
/// no invalid kind is disabled for `BattlePlanChangeParalyzeTime`.
fn paralyze_troop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    data: &BattlePlanUpdateModuleData,
) -> io::Result<()> {
    let objects = ctx.players.players[player].objects_in_iteration_order(ctx.teams);
    let until = ctx.frame.wrapping_add(data.battle_plan_paralyze_frames);
    for object in objects {
        let kind_of = ctx.things.templates[list.objects[object].template].kind_of;
        if kind_of & data.valid_member_kind_of != 0 && kind_of & data.invalid_member_kind_of == 0 {
            crate::properties::set_disabled_until(list, ctx, object, DISABLED_PARALYZED, until)?;
        }
    }
    Ok(())
}

/// `BattlePlanUpdate::setBattlePlan` (`reference/ea-BattlePlanUpdate.cpp:733-858`):
/// remove the plan currently affecting the army and its strategy-center
/// health or sight effect, reset the module's bonus buffer to no change,
/// then add the new plan's effect and bonus. Packing the last plan also
/// paralyzes the player's qualifying objects.
fn set_battle_plan(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &BattlePlanUpdateModuleData,
    new_plan: Option<Plan>,
) -> io::Result<()> {
    let (previous, mut bonus) = {
        let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        (plan.plan_affecting_army, plan.bonuses)
    };
    let player = controlling_player(list, ctx, object);
    let mut relook_objects = Vec::new();
    if let Some(previous) = previous {
        relook_objects.extend(change_battle_plan(
            list, ctx, player, previous, -1, &mut bonus,
        )?);
        match previous {
            Plan::Bombardment => {}
            Plan::HoldTheLine => {
                if data.strategy_center_hold_the_line_max_health_scalar != 1.0 {
                    scale_center_max_health(
                        list,
                        ctx,
                        object,
                        1.0 / data.strategy_center_hold_the_line_max_health_scalar,
                        data.strategy_center_hold_the_line_max_health_change_type,
                    );
                }
            }
            Plan::SearchAndDestroy => {
                if data.strategy_center_search_and_destroy_sight_range_scalar != 1.0 {
                    scale_center_sight(
                        list,
                        ctx,
                        object,
                        1.0 / data.strategy_center_search_and_destroy_sight_range_scalar,
                    );
                }
                if data.strategy_center_search_and_destroy_detects_stealth {
                    set_stealth_detection(list, ctx, object, false);
                }
            }
        }
    }

    // Revert to default no-bonuses, with this module's member kinds.
    bonus = BattlePlanBonuses {
        valid_kind_of: data.valid_member_kind_of,
        invalid_kind_of: data.invalid_member_kind_of,
        ..BattlePlanBonuses::default()
    };
    match new_plan {
        None => paralyze_troop(list, ctx, player, data)?,
        Some(Plan::Bombardment) => {
            bonus.bombardment = 1;
            relook_objects.extend(change_battle_plan(
                list,
                ctx,
                player,
                Plan::Bombardment,
                1,
                &mut bonus,
            )?);
        }
        Some(Plan::HoldTheLine) => {
            if data.strategy_center_hold_the_line_max_health_scalar != 0.0 {
                scale_center_max_health(
                    list,
                    ctx,
                    object,
                    data.strategy_center_hold_the_line_max_health_scalar,
                    data.strategy_center_hold_the_line_max_health_change_type,
                );
            }
            bonus.armor_scalar = data.hold_the_line_armor_damage_scalar;
            bonus.hold_the_line = 1;
            relook_objects.extend(change_battle_plan(
                list,
                ctx,
                player,
                Plan::HoldTheLine,
                1,
                &mut bonus,
            )?);
        }
        Some(Plan::SearchAndDestroy) => {
            if data.strategy_center_search_and_destroy_sight_range_scalar != 1.0 {
                scale_center_sight(
                    list,
                    ctx,
                    object,
                    data.strategy_center_search_and_destroy_sight_range_scalar,
                );
            }
            if data.strategy_center_search_and_destroy_detects_stealth {
                set_stealth_detection(list, ctx, object, true);
            }
            bonus.search_and_destroy = 1;
            bonus.sight_range_scalar = data.search_and_destroy_sight_range_scalar;
            relook_objects.extend(change_battle_plan(
                list,
                ctx,
                player,
                Plan::SearchAndDestroy,
                1,
                &mut bonus,
            )?);
        }
    }
    for object in relook_objects {
        let o = &list.objects[object];
        if o.position != [0.0; 3] && o.shroud_clearing_range > 0.0 {
            crate::partition::handle_partition_cell_maintenance(list, ctx, object);
        }
    }

    let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state else {
        unreachable!("a BattlePlanUpdate");
    };
    plan.plan_affecting_army = new_plan;
    plan.bonuses = bonus;
    Ok(())
}

/// `BattlePlanUpdate::setStatus`: the animation length decides when the
/// next transition runs. Idle clears the current plan and waits for the
/// next desired one; unpacking and packing wait for their plan's
/// animation (the plan being packed is still current); active changes no
/// ready frame. Entering active adds the current plan's army bonus, and
/// entering packing removes the one affecting the army. A repeated status
/// returns at once.
fn set_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &BattlePlanUpdateModuleData,
    new_status: TransitionStatus,
) -> io::Result<()> {
    let now = ctx.frame;
    let (old_status, old_plan) = {
        let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        (plan.status, plan.current_plan)
    };
    if old_status == new_status {
        return Ok(());
    }
    play_status_sounds(list, object, data, old_status, new_status, old_plan);
    let current = {
        let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        match new_status {
            TransitionStatus::Idle => {
                plan.current_plan = None;
                plan.next_ready_frame = now.wrapping_add(data.transition_idle_frames);
            }
            TransitionStatus::Unpacking | TransitionStatus::Packing => {
                if let Some(current) = plan.current_plan {
                    plan.next_ready_frame = now.wrapping_add(animation_frames(data, current));
                }
            }
            TransitionStatus::Active => {}
        }
        plan.status = new_status;
        plan.current_plan
    };

    match new_status {
        TransitionStatus::Active => set_battle_plan(list, ctx, object, module, data, current),
        TransitionStatus::Packing => set_battle_plan(list, ctx, object, module, data, None),
        TransitionStatus::Idle | TransitionStatus::Unpacking => Ok(()),
    }
}

/// `BattlePlanUpdate::setStatus`'s sounds, for the client: leaving
/// unpacking or packing stops that plan's held unpack or pack sound, and
/// leaving an active search and destroy its idle loop. Unpacking plays the
/// plan's unpack sound on the center and its announcement at the center's
/// position; active search and destroy starts its idle loop; packing plays
/// the plan's pack sound when its *unpack* name is set (the original tests
/// the unpack event's name before it plays the pack one).
fn play_status_sounds(
    list: &mut ObjectList,
    object: usize,
    data: &BattlePlanUpdateModuleData,
    old_status: TransitionStatus,
    new_status: TransitionStatus,
    plan: Option<Plan>,
) {
    use crate::fx_events::{FxEvent, HeldSound};
    let id = list.objects[object].id;
    let position = list.objects[object].position;
    let stop = match (old_status, plan) {
        (TransitionStatus::Unpacking, Some(_)) => Some(HeldSound::BattlePlanUnpack),
        (TransitionStatus::Packing, Some(_)) => Some(HeldSound::BattlePlanPack),
        (TransitionStatus::Active, Some(Plan::SearchAndDestroy)) => Some(HeldSound::BattlePlanIdle),
        _ => None,
    };
    if let Some(slot) = stop {
        list.fx_events
            .push(FxEvent::HeldSoundStop { holder: id, slot });
    }
    let Some(plan) = plan else {
        return;
    };
    let (unpack, pack, announcement) = match plan {
        Plan::Bombardment => (
            &data.bombardment_unpack_name,
            &data.bombardment_pack_name,
            &data.bombardment_announcement_name,
        ),
        Plan::HoldTheLine => (
            &data.hold_the_line_unpack_name,
            &data.hold_the_line_pack_name,
            &data.hold_the_line_announcement_name,
        ),
        Plan::SearchAndDestroy => (
            &data.search_and_destroy_unpack_name,
            &data.search_and_destroy_pack_name,
            &data.search_and_destroy_announcement_name,
        ),
    };
    let held = |slot, event: &Vec<u8>| FxEvent::HeldSoundStart {
        holder: id,
        slot,
        event: event.clone(),
        object: id,
        unless_playing: false,
    };
    match new_status {
        TransitionStatus::Unpacking => {
            if !unpack.is_empty() {
                list.fx_events
                    .push(held(HeldSound::BattlePlanUnpack, unpack));
            }
            if !announcement.is_empty() {
                list.fx_events.push(FxEvent::Sound {
                    event: announcement.clone(),
                    object: None,
                    position: Some(position),
                    player: None,
                });
            }
        }
        TransitionStatus::Active => {
            if plan == Plan::SearchAndDestroy && !data.search_and_destroy_idle_name.is_empty() {
                list.fx_events.push(held(
                    HeldSound::BattlePlanIdle,
                    &data.search_and_destroy_idle_name,
                ));
            }
        }
        TransitionStatus::Packing => {
            if !unpack.is_empty() {
                list.fx_events.push(held(HeldSound::BattlePlanPack, pack));
            }
        }
        TransitionStatus::Idle => {}
    }
}

/// `AIUpdateInterface::getWhichTurretForCurWeapon`: the first turret whose
/// controlled weapon slots include the object's current weapon slot, when
/// the current weapon set has a weapon there. `onObjectCreated` has already
/// switched to the veteran set, so its current weapon is the primary.
fn turret_for_current_weapon(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> Option<usize> {
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    let current = o.weapon_set.current;
    find_weapon_template_set(template, o.weapon_set_flags)
        .and_then(|set| template.weapon_sets[set].weapons[current])?;
    let data = module_data(list, ctx, object, module).and_then(ModuleData::ai_update)?;
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    (0..2).find(|&slot| {
        ai.turrets[slot].is_some()
            && data.turrets[slot]
                .as_ref()
                .is_some_and(|t| t.weapon_slots & (1 << current) != 0)
    })
}

/// `TurretAI::setTurretEnabled`, of the current weapon's turret: enabling a
/// disabled turret wakes it now (`m_sleepUntil = getFrame()`). An AI
/// without a turret for the current weapon does nothing.
fn set_turret_enabled(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    enable: bool,
) {
    let Some(slot) = turret_for_current_weapon(list, ctx, object, module) else {
        return;
    };
    let now = ctx.frame;
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let turret = ai.turrets[slot].as_mut().expect("a turret");
    if enable && !turret.enabled {
        turret.sleep_until = now;
    }
    turret.enabled = enable;
}

/// `BattlePlanUpdate::enableTurret` for the current weapon's turret.
fn enable_turret(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, enable: bool) {
    let Some(ai_module) = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
    else {
        return;
    };
    set_turret_enabled(list, ctx, object, ai_module, enable);
}

/// `BattlePlanUpdate::update`, every frame after `m_invalidSettings`: once
/// `m_nextReadyFrame` has come, idle with a desired plan selects it and
/// unpacks; unpacking activates it (a bombardment turns its turret on);
/// active with a different desired plan packs the current one up (EA
/// first recenters a bombardment turret, which is not modelled here);
/// packing goes idle, which clears the current plan and waits
/// `TransitionIdleTime` before unpacking the desired one.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let data = match module_data(list, ctx, object, module) {
        Some(ModuleData::BattlePlanUpdate(data)) => data,
        _ => unreachable!("a BattlePlanUpdate"),
    };
    let (invalid, next_ready, status, desired, current, centering) = {
        let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        (
            plan.invalid_settings,
            plan.next_ready_frame,
            plan.status,
            plan.desired_plan,
            plan.current_plan,
            plan.centering_turret,
        )
    };
    if invalid || ctx.frame < next_ready {
        return Ok(UPDATE_SLEEP_NONE);
    }
    match status {
        TransitionStatus::Idle => {
            if let Some(desired) = desired {
                let ModuleState::BattlePlan(plan) = &mut list.objects[object].modules[module].state
                else {
                    unreachable!("a BattlePlanUpdate");
                };
                plan.current_plan = Some(desired);
                set_status(list, ctx, object, module, data, TransitionStatus::Unpacking)?;
            }
        }
        TransitionStatus::Unpacking => {
            set_status(list, ctx, object, module, data, TransitionStatus::Active)?;
            if current == Some(Plan::Bombardment) {
                enable_turret(list, ctx, object, true);
            }
        }
        TransitionStatus::Active => {
            if current != desired {
                if current == Some(Plan::Bombardment) {
                    // A bombardment turret recenters before it packs; until
                    // it is natural the transition waits.
                    if let Some(ai_module) = crate::pathfind::ai_module(list, object) {
                        let slot =
                            crate::ai::deploy::current_turret_slot(list, ctx, object, ai_module);
                        if slot.is_some_and(|slot| {
                            crate::ai::deploy::is_turret_in_natural_position(
                                list, ctx, object, ai_module, slot,
                            )
                        }) {
                            set_status(list, ctx, object, module, data, TransitionStatus::Packing)?;
                            if let ModuleState::BattlePlan(plan) =
                                &mut list.objects[object].modules[module].state
                            {
                                plan.centering_turret = false;
                            }
                            enable_turret(list, ctx, object, false);
                        } else if !centering {
                            crate::ai_player::ai_idle(list, ctx, object)?;
                            if let Some(slot) = slot {
                                crate::ai::deploy::recenter_turret(
                                    list, ctx, object, ai_module, slot,
                                )?;
                            }
                            if let ModuleState::BattlePlan(plan) =
                                &mut list.objects[object].modules[module].state
                            {
                                plan.centering_turret = true;
                            }
                        }
                    }
                } else {
                    set_status(list, ctx, object, module, data, TransitionStatus::Packing)?;
                }
            }
        }
        TransitionStatus::Packing => {
            set_status(list, ctx, object, module, data, TransitionStatus::Idle)?;
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `BattlePlanUpdate::onDelete` (`reference/ea-BattlePlanUpdate.cpp:186-217`):
/// if a plan is still affecting the army, remove its bonus before the
/// controlling player goes away. The vision object it also destroys is not
/// modelled.
pub fn on_delete(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::BattlePlan(_)))
    else {
        return;
    };
    let (affecting, bonuses) = {
        let ModuleState::BattlePlan(plan) = &list.objects[object].modules[module].state else {
            unreachable!("a BattlePlanUpdate");
        };
        (plan.plan_affecting_army, plan.bonuses)
    };
    let Some(affecting) = affecting else {
        return;
    };
    let player = controlling_player(list, ctx, object);
    let mut bonus = bonuses;
    let Ok(relook) = change_battle_plan(list, ctx, player, affecting, -1, &mut bonus) else {
        return;
    };
    for object in relook {
        let o = &list.objects[object];
        if o.position != [0.0; 3] && o.shroud_clearing_range > 0.0 {
            crate::partition::handle_partition_cell_maintenance(list, ctx, object);
        }
    }
}
