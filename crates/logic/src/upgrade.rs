// Based on EA's UpgradeModule.cpp and .h, Module.cpp, Upgrade.cpp and the
// upgrade parts of Object.cpp and Player.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Upgrades: their masks, the upgrade mux of each upgrade module, and how
//! completed upgrades reach an object's modules.
use crate::body::{self, DamageInfo, MaxHealthChange};
use crate::minefield;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::update::{UpdateRef, UPDATE_SLEEP_NONE};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::module::{ModuleData, UpgradeDieModuleData, UpgradeMuxData};
use oxide_hour_data::upgrade::{UpgradeCenter, UpgradeTemplate, UPGRADE_TYPE_OBJECT};
use std::io;

/// `UpgradeMaskType`: a bit per upgrade template, `UPGRADE_MAX_COUNT`
/// (128) of them.
pub type UpgradeMask = u128;

/// `UpgradeTemplate::getUpgradeMask`.
pub fn template_mask(template: &UpgradeTemplate) -> UpgradeMask {
    1 << template.mask_bit
}

/// `UpgradeStatusType`, without `UPGRADE_STATUS_INVALID`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpgradeStatus {
    InProduction,
    Complete,
}

/// `Upgrade`: one of a player's upgrades.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayerUpgrade {
    /// An index into [`UpgradeCenter::templates`].
    pub template: usize,
    pub status: UpgradeStatus,
}

/// An upgrade module's `UpgradeMux` part.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct UpgradeMux {
    /// `m_upgradeExecuted`.
    pub executed: bool,
}

/// `findUpgrade` for a name an upgrade module refers to: names that are
/// no upgrade throw `INI_INVALID_DATA` (`None` and empty names dereference
/// a null template instead).
fn find_named<'a>(
    upgrades: &'a UpgradeCenter,
    name: &[u8],
    name_keys: &mut NameKeyGenerator,
) -> io::Result<&'a UpgradeTemplate> {
    upgrades.find(name, name_keys).ok_or_else(|| {
        let name = String::from_utf8_lossy(name);
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("an upgrade module references {name}, which is not an upgrade"),
        )
    })
}

/// `UpgradeMuxData::getUpgradeActivationMasks`: the activation and
/// conflicting masks. The original computes them the first time it is
/// asked and keeps them in the module data; the names are upgrades by
/// then, so keying them again allocates nothing.
pub(crate) fn activation_masks(
    mux: &UpgradeMuxData,
    upgrades: &UpgradeCenter,
    name_keys: &mut NameKeyGenerator,
) -> io::Result<(UpgradeMask, UpgradeMask)> {
    let mut mask = |names: &[Vec<u8>]| {
        names.iter().try_fold(0, |mask, name| {
            Ok::<_, io::Error>(mask | template_mask(find_named(upgrades, name, name_keys)?))
        })
    };
    Ok((
        mask(&mux.activation_upgrade_names)?,
        mask(&mux.conflicting_upgrade_names)?,
    ))
}

impl UpgradeMux {
    /// `wouldUpgrade`: not yet executed, with activation conditions that
    /// the key meets (all of them if `RequiresAllTriggers`) and no
    /// conflict. An empty key never upgrades.
    pub(crate) fn would_upgrade(
        &self,
        data: &UpgradeMuxData,
        key: UpgradeMask,
        upgrades: &UpgradeCenter,
        name_keys: &mut NameKeyGenerator,
    ) -> io::Result<bool> {
        let (activation, conflicting) = activation_masks(data, upgrades, name_keys)?;
        if activation == 0 || key == 0 || self.executed || key & conflicting != 0 {
            return Ok(false);
        }
        Ok(if data.requires_all_triggers {
            key & activation == activation
        } else {
            key & activation != 0
        })
    }

    /// `resetUpgrade`: an executed upgrade that the key triggers may run
    /// again. Its effects are not undone.
    pub(crate) fn reset_upgrade(
        &mut self,
        data: &UpgradeMuxData,
        key: UpgradeMask,
        upgrades: &UpgradeCenter,
        name_keys: &mut NameKeyGenerator,
    ) -> io::Result<bool> {
        let (activation, _) = activation_masks(data, upgrades, name_keys)?;
        if key & activation != 0 && self.executed {
            self.executed = false;
            return Ok(true);
        }
        Ok(false)
    }
}

/// `muxDataProcessUpgradeRemoval`'s templates: the masks of the upgrades
/// the module removes as it upgrades.
pub(crate) fn removal_masks(
    mux: &UpgradeMuxData,
    upgrades: &UpgradeCenter,
    name_keys: &mut NameKeyGenerator,
) -> io::Result<Vec<UpgradeMask>> {
    mux.removal_upgrade_names
        .iter()
        .map(|name| Ok(template_mask(find_named(upgrades, name, name_keys)?)))
        .collect()
}

/// The data of an object's behavior module.
/// `WEAPONSET_PLAYER_UPGRADE`.
const WEAPONSET_PLAYER_UPGRADE: u32 = 1 << 3;
/// `WEAPONBONUSCONDITION_PLAYER_UPGRADE`, `PLAYER_UPGRADE`'s bit in
/// `WEAPON_BONUS_NAMES`.
const WEAPONBONUSCONDITION_PLAYER_UPGRADE: u32 = 1 << 5;

pub(crate) fn module_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> Option<&'a ModuleData> {
    let things = ctx.things;
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        return None;
    };
    let nugget = &things.templates[list.objects[object].template].behavior_modules[i];
    Some(&things.module_data[nugget.data].data)
}

/// The player that controls an object: its team's owner.
pub(crate) fn controlling_player(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}

/// `Object::updateUpgradeModules`: nothing while under construction or
/// destroyed; otherwise every upgrade module not yet upgraded tries the
/// player's and the object's completed upgrades, in module order.
pub(crate) fn update_upgrade_modules(
    list: &mut ObjectList,
    object: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let status = list.objects[object].status;
    if status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_DESTROYED) != 0 {
        return Ok(());
    }
    let player = controlling_player(list, ctx, object);
    let key =
        ctx.players.players[player].upgrades_completed | list.objects[object].upgrades_completed;
    for module in 0..list.objects[object].modules.len() {
        let Some(mux) = &list.objects[object].modules[module].upgrade else {
            continue;
        };
        let data = module_data(list, ctx, object, module).expect("a behavior module");
        let mux_data = data.upgrade_mux().expect("upgrade mux data");
        if !mux.executed && mux.would_upgrade(mux_data, key, ctx.upgrades, ctx.name_keys)? {
            give_self_upgrade(list, object, module, ctx)?;
        }
    }
    Ok(())
}

/// `UpgradeMux::giveSelfUpgrade` after the object is made: the upgrade
/// FX (a client effect) is not modelled; the removals, then
/// `upgradeImplementation`, and the upgrade is executed.
fn give_self_upgrade(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let data = module_data(list, ctx, object, module).expect("a behavior module");
    let mux_data = data.upgrade_mux().expect("upgrade mux data");
    for mask in removal_masks(mux_data, ctx.upgrades, ctx.name_keys)? {
        remove_upgrade(list, object, mask, ctx)?;
    }
    upgrade_implementation(list, object, module, data, ctx)?;
    let made = &mut list.objects[object].modules[module];
    made.upgrade.as_mut().expect("an upgrade module").executed = true;
    Ok(())
}

/// `Object::setStatus` as `StatusBitsUpgrade` uses it: the bits change
/// first; then a change of any of the three stealth bits maintains the
/// partition cell of an object that reveals itself to all, and a change
/// of the construction status destroys the mines where the object now
/// stands and makes its partition data dirty. `clearStatus` is
/// `setStatus(..., false)`. The original also sleeps the repulsor helper
/// when `REPULSOR` goes on; that helper's state is not modelled.
fn set_object_status(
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
    let stealth = status_bit!("STEALTHED") | status_bit!("DETECTED") | status_bit!("DISGUISED");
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
        if !kind_of!(&ctx.things.templates[list.objects[them].template], "MINE") {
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

/// `upgradeImplementation`, for the ported modules: those that wake next
/// frame, experience, max-health, science, status-bit and shroud-range
/// changes, cost modifiers, radars, command sets, weapon sets, weapon
/// bonus conditions, object creation lists, locomotor sets, minefields and
/// special-power unpauses. The others' effects are not ported, though they
/// count as executed.
fn upgrade_implementation(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    data: &ModuleData,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    // `PowerPlantUpgrade::upgradeImplementation`: the template's
    // `EnergyBonus` to the controlling player's production
    // (`Player::addPowerBonus`), then `extendRods(TRUE)` on every
    // `PowerPlantUpdate` module of the object.
    if let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind {
        if ctx.things.templates[list.objects[object].template].behavior_modules[i].name
            == b"PowerPlantUpgrade"
        {
            let bonus = ctx.things.templates[list.objects[object].template].energy_bonus;
            let player = controlling_player(list, ctx, object);
            crate::energy::adjust_power(list, ctx, player, bonus, true);
            crate::frame_updates::extend_power_plant_rods(list, ctx, object, true);
            return Ok(());
        }
        // `PassengersFireUpgrade::upgradeImplementation`: the contain lets
        // its passengers fire.
        if ctx.things.templates[list.objects[object].template].behavior_modules[i].name
            == b"PassengersFireUpgrade"
        {
            crate::contain::set_passenger_allowed_to_fire(list, object);
            return Ok(());
        }
        // `StealthUpgrade::upgradeImplementation`: the object gains
        // `CAN_STEALTH`, which its (already awake) `StealthUpdate` notices
        // on its next update. A `SPAWNS_ARE_THE_WEAPONS` spawner gives the
        // same status to each slave it still lists.
        if ctx.things.templates[list.objects[object].template].behavior_modules[i].name
            == b"StealthUpgrade"
        {
            let can_stealth = status_bit!("CAN_STEALTH");
            set_object_status(list, ctx, object, can_stealth, true)?;
            if kind_of!(
                &ctx.things.templates[list.objects[object].template],
                "SPAWNS_ARE_THE_WEAPONS"
            ) {
                let slaves = list.objects[object]
                    .modules
                    .iter()
                    .find_map(|m| match &m.state {
                        ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
                        _ => None,
                    });
                if let Some(slaves) = slaves {
                    for id in slaves {
                        if let Some(slave) = list.find(id) {
                            set_object_status(list, ctx, slave, can_stealth, true)?;
                        }
                    }
                }
            }
            return Ok(());
        }
    }
    let player = controlling_player(list, ctx, object);
    match data {
        ModuleData::ReplaceObjectUpgrade(d) => {
            let Some(replacement) = ctx.things.find_index(&d.replace_object_name) else {
                return Ok(());
            };
            let matrix = crate::art::object_transform(list, object);
            let team = list.objects[object].team;
            crate::pathfind::remove_object_from_pathfind_map(list, ctx, object)?;
            crate::destroy::destroy_object(list, ctx, object)?;
            let made = crate::object::new_object(list, ctx, replacement, Some(team), 0)?;
            crate::object::set_transform_matrix(list, ctx, made, &matrix)?;
            crate::pathfind::add_object_to_pathfind_map(list, ctx, made);
            on_build_complete(list, made, ctx)?;
            // `Player::onStructureConstructionComplete(me, replacement,
            // FALSE)` (`reference/ea-Player.cpp` 1668-1689): the script
            // engine's object count changes, the footprint is made anew, the
            // structure scores, its power counts and the AI is told.
            let player = controlling_player(list, ctx, made);
            list.frame_object_count_changed = ctx.frame;
            crate::pathfind::remove_object_from_pathfind_map(list, ctx, made)?;
            crate::pathfind::add_object_to_pathfind_map(list, ctx, made);
            crate::score_keeper::structure_completed(list, ctx, player, made, false);
            crate::energy::adjust_power_for_player(list, ctx, made, player, true);
            crate::ai_player::on_structure_produced(list, ctx, player, made)?;
        }
        ModuleData::ExperienceScalarUpgrade(d) => {
            list.objects[object].experience_scalar += d.add_xp_scalar;
        }
        // `MaxHealthUpgrade`: the body's maximum rises by the module's
        // amount; its change type decides what happens to current health.
        // `FULLY_HEAL` is the enum's last value, which INI's three-name table
        // does not name; it is handled rather than silently taking the same
        // health. An out-of-range value is invalid data the parser rejects.
        ModuleData::MaxHealthUpgrade(d) => {
            let change = match d.change_type {
                1 => MaxHealthChange::PreserveRatio,
                2 => MaxHealthChange::AddCurrentHealthToo,
                3 => MaxHealthChange::FullyHeal,
                _ => MaxHealthChange::SameCurrentHealth,
            };
            let max_health = body::max_health(&list.objects[object]) + d.add_max_health;
            let thing = &ctx.things.templates[list.objects[object].template];
            let rubble = body::set_max_health(
                &mut list.objects[object],
                thing,
                &ctx.body,
                max_health,
                change,
            );
            body::reclassify_rubble(list, ctx, object, rubble)?;
        }
        // `GrantScienceUpgrade`: the module's science is looked up from
        // its name (the original caches the result, as the name cannot
        // change). `getScienceFromInternalName` gives an empty name
        // `SCIENCE_INVALID` without keying it; `grantScience` then
        // refuses a science that is unknown or not grantable.
        ModuleData::GrantScienceUpgrade(d) => {
            let science = if d.grant_science_name.is_empty() {
                oxide_hour_data::science::SCIENCE_INVALID
            } else {
                ctx.name_keys.name_to_key(&d.grant_science_name)
            };
            if ctx
                .sciences
                .find(science)
                .is_some_and(|info| info.grantable)
            {
                crate::special_power::add_science(list, ctx, player, science)?;
            }
        }
        // `UnpauseSpecialPowerUpgrade`: every special-power module of the
        // named template unpauses its countdown, in module order. The last
        // unpause credits the frames spent paused, exactly as
        // `SpecialPowerTimer::unpause_countdown`; a missing template or an
        // already unpaused timer changes nothing.
        ModuleData::UnpauseSpecialPowerUpgrade(d) => {
            let Some(power) = d.special_power.as_deref() else {
                return Ok(());
            };
            let now = ctx.frame;
            for module in &mut list.objects[object].modules {
                let ModuleState::SpecialPower(timer) = &mut module.state else {
                    continue;
                };
                if timer.power.as_slice() != power {
                    continue;
                }
                if timer.paused_count > 0 {
                    timer.paused_count -= 1;
                    if timer.paused_count == 0 {
                        timer.available_on_frame = timer
                            .available_on_frame
                            .wrapping_add(now.wrapping_sub(timer.paused_on_frame));
                    }
                }
            }
        }
        // `StatusBitsUpgrade`: `setStatus` first, then `clearStatus`; both
        // carry the object's side effects, not just the bits.
        ModuleData::StatusBitsUpgrade(d) => {
            set_object_status(list, ctx, object, d.status_to_set, true)?;
            set_object_status(list, ctx, object, d.status_to_clear, false)?;
        }
        // `ActiveShroudUpgrade`: the new range, then the partition
        // maintenance that shrouds where the object is without waiting.
        ModuleData::ActiveShroudUpgrade(d) => {
            list.objects[object].shroud_range = d.new_shroud_range;
            crate::partition::handle_partition_cell_maintenance(list, ctx, object);
        }
        ModuleData::GenerateMinefieldBehavior(d) => {
            minefield::place_mines(list, object, module, d, ctx)?;
        }
        ModuleData::CostModifierUpgrade(d) => {
            ctx.players.players[player].add_kind_of_production_cost_change(d.kind_of, d.percentage);
        }
        // The first RadarUpdate module, if any, extends: done once the
        // extend time (a float) has passed, the sum truncated.
        ModuleData::RadarUpgrade(d) => {
            if ctx.players.players[player].add_radar(d.is_disable_proof) {
                crate::player::radar_edge_sound(list, ctx, player, true);
            }
            ctx.name_keys.name_to_key(b"RadarUpdate");
            let template = &ctx.things.templates[list.objects[object].template];
            let radar = list.objects[object].modules.iter().position(|m| {
                matches!(m.kind, ModuleKind::Behavior(i)
                    if m.update.is_some() && template.behavior_modules[i].name == b"RadarUpdate")
            });
            if let Some(radar) = radar {
                let time = match module_data(list, ctx, object, radar) {
                    Some(ModuleData::RadarUpdate(r)) => r.radar_extend_time,
                    _ => 0.0,
                };
                if let ModuleState::Radar {
                    radar_active,
                    extend_done_frame,
                    ..
                } = &mut list.objects[object].modules[radar].state
                {
                    *extend_done_frame = (ctx.frame as f32 + time) as u32;
                    *radar_active = true;
                }
            }
        }
        // The alternate set when its trigger upgrade is complete for the
        // player or the object.
        ModuleData::CommandSetUpgrade(d) => {
            let made = &list.objects[object];
            let alt = ctx
                .upgrades
                .find(&d.trigger_alt, ctx.name_keys)
                .map(template_mask)
                .filter(|&mask| {
                    (ctx.players.players[player].upgrades_completed | made.upgrades_completed)
                        & mask
                        != 0
                });
            list.objects[object].command_set_override = match alt {
                Some(_) => d.new_command_set_alt.clone(),
                None => d.new_command_set.clone(),
            };
        }
        // `ObjectCreationUpgrade`: the list runs with the upgraded object as
        // its primary, so its objects start where it stands (or, for
        // `SkipIfSignificantlyAirborne`, only when it is near the ground).
        ModuleData::ObjectCreationUpgrade(d) => {
            crate::ocl::create(list, ctx, d.ocl, object, None, 0)?;
        }
        // `ModelConditionUpgrade::upgradeImplementation`:
        // `setModelConditionState(m_conditionFlag)` unless the flag is
        // `MODELCONDITION_INVALID` (`ModelConditionUpgrade.cpp:71-79`). The
        // condition picks the model whose bones the logic reads, such as a
        // GLA structure's fortified `USER_1` art and its fire points.
        ModuleData::ModelConditionUpgrade(d) => {
            if let Some(flag) = d.condition_flag {
                list.objects[object].module_conditions |= 1u128 << flag;
            }
        }
        ModuleData::Upgrade(_) => {
            let made = &mut list.objects[object];
            let ModuleKind::Behavior(i) = made.modules[module].kind else {
                return Ok(());
            };
            match ctx.things.templates[made.template].behavior_modules[i]
                .name
                .as_slice()
            {
                // `WeaponSetUpgrade::upgradeImplementation` calls
                // `setWeaponSetFlag`, which rebuilds the set at once
                // (`ea-WeaponSetUpgrade.cpp:56`, `ea-Object.cpp:3054-3063`).
                b"WeaponSetUpgrade" => {}
                // `setWeaponBonusCondition(WEAPONBONUSCONDITION_PLAYER_UPGRADE)`:
                // applied after the borrow of `made` ends.
                b"WeaponBonusUpgrade" => {}
                // `ArmorUpgrade::upgradeImplementation` flags the body with
                // `ARMORSET_PLAYER_UPGRADE` (`ArmorUpgrade.cpp:87-105`); the
                // chemical-suit terrain decal is drawing only.
                b"ArmorUpgrade" => {
                    crate::body::set_armor_set_flag(made, crate::body::ARMORSET_PLAYER_UPGRADE);
                }
                // The object's AI module (the last one) chooses its normal
                // set again, drawing for each upgraded locomotor.
                b"LocomotorSetUpgrade" => {
                    let ai = made
                        .modules
                        .iter()
                        .rposition(|m| matches!(m.state, ModuleState::Ai(_)));
                    let Some(ai) = ai else {
                        return Ok(());
                    };
                    let data = module_data(list, ctx, object, ai).and_then(ModuleData::ai_update);
                    let [x, y, _] = list.objects[object].position;
                    let surfaces =
                        list.pathfinder
                            .valid_surfaces_at(list.objects[object].layer, x, y);
                    if let (Some(data), ModuleState::Ai(state)) =
                        (data, &mut list.objects[object].modules[ai].state)
                    {
                        if state.set_locomotor_upgrade(
                            data,
                            true,
                            ctx.locomotors,
                            ctx.frame,
                            ctx.random,
                            surfaces,
                        ) {
                            list.recompute_group_speed_of(object);
                        }
                    }
                }
                _ => {}
            }
            if ctx.things.templates[list.objects[object].template].behavior_modules[i].name
                == b"WeaponSetUpgrade"
            {
                crate::object::set_weapon_set_flag(list, ctx, object, WEAPONSET_PLAYER_UPGRADE);
            }
            if ctx.things.templates[list.objects[object].template].behavior_modules[i].name
                == b"WeaponBonusUpgrade"
            {
                crate::weapon::set_weapon_bonus_condition(
                    list,
                    ctx,
                    object,
                    WEAPONBONUSCONDITION_PLAYER_UPGRADE,
                    true,
                )?;
            }
        }
        // `SpyVisionUpdate::upgradeImplementation`: a `NeedsUpgrade`
        // module activates for its `SelfPoweredDuration` as its upgrade
        // fires (`giveSelfUpgrade` runs this before marking it executed).
        ModuleData::SpyVisionUpdate(d) => {
            crate::module::spy_vision::upgrade_implementation(list, ctx, object, module, d);
        }
        ModuleData::AutoHealBehavior(_)
        | ModuleData::CountermeasuresBehavior(_)
        | ModuleData::FireWeaponWhenDamagedBehavior(_) => {
            let template = &ctx.things.templates[list.objects[object].template];
            let phase =
                list.objects[object].modules[module].update_phase(&template.behavior_modules);
            if list.objects[object].modules[module].update.is_some() {
                let at = UpdateRef { object, module };
                list.sleepy_updates.set_wake_frame(
                    &mut list.objects,
                    at,
                    ctx.frame,
                    UPDATE_SLEEP_NONE,
                    phase,
                );
            }
        }
        _ => {}
    }
    Ok(())
}

/// `Object::removeUpgrade`: the object loses the upgrade, and each of its
/// upgrade modules the upgrade triggers may run again (its effects are not
/// undone).
pub(crate) fn remove_upgrade(
    list: &mut ObjectList,
    object: usize,
    mask: UpgradeMask,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    list.objects[object].upgrades_completed &= !mask;
    for module in 0..list.objects[object].modules.len() {
        if list.objects[object].modules[module].upgrade.is_none() {
            continue;
        }
        let data = module_data(list, ctx, object, module).expect("a behavior module");
        let mux_data = data.upgrade_mux().expect("upgrade mux data");
        let mux = list.objects[object].modules[module]
            .upgrade
            .as_mut()
            .expect("an upgrade module");
        mux.reset_upgrade(mux_data, mask, ctx.upgrades, ctx.name_keys)?;
    }
    Ok(())
}

/// `UpgradeDie::onDie`: with an applicable die mux, the object that
/// produced this one loses the named upgrade, if it is still there. The
/// upgrade's effects are not undone; its modules may run again.
pub fn upgrade_die_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &UpgradeDieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !crate::death::is_die_applicable(list, object, &d.die.die_mux, info) {
        return Ok(());
    }
    let Some(producer) = list.find(list.objects[object].producer) else {
        return Ok(());
    };
    let Some(upgrade) = ctx.upgrades.find(&d.upgrade_name, ctx.name_keys) else {
        return Ok(());
    };
    let mask = template_mask(upgrade);
    // The original's mismatch is a debug assertion, which retail does not
    // compile in: a producer without the upgrade just keeps everything.
    if list.objects[producer].upgrades_completed & mask != mask {
        return Ok(());
    }
    remove_upgrade(list, producer, mask, ctx)
}

/// `Object::giveUpgrade`.
pub(crate) fn give_upgrade(
    list: &mut ObjectList,
    object: usize,
    mask: UpgradeMask,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    list.objects[object].upgrades_completed |= mask;
    update_upgrade_modules(list, object, ctx)
}

/// `Object::affectedByUpgrade`: with what the player and object have
/// already, for upgrades that need others too, some upgrade module would
/// run.
pub(crate) fn affected_by_upgrade(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    upgrade: usize,
) -> io::Result<bool> {
    let player = controlling_player(list, ctx, object);
    let key = ctx.players.players[player].upgrades_completed
        | list.objects[object].upgrades_completed
        | template_mask(&ctx.upgrades.templates[upgrade]);
    let upgrades = ctx.upgrades;
    for module in 0..list.objects[object].modules.len() {
        let Some(mux) = &list.objects[object].modules[module].upgrade else {
            continue;
        };
        let data = module_data(list, ctx, object, module).expect("a behavior module");
        let mux_data = data.upgrade_mux().expect("upgrade mux data");
        if mux.would_upgrade(mux_data, key, upgrades, ctx.name_keys)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `Player::removeUpgrade`, for one not yet complete: gone from the list
/// and from the player's masks.
pub(crate) fn remove_upgrade_in_production(
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template: usize,
) {
    let mask = template_mask(&ctx.upgrades.templates[template]);
    let p = &mut ctx.players.players[player];
    p.upgrades.retain(|u| u.template != template);
    p.upgrades_in_progress &= !mask;
    p.upgrades_completed &= !mask;
}

/// `Player::addUpgrade`: the upgrade joins the front of the player's list
/// unless already there, with its new status; once complete
/// (`onUpgradeCompleted`) every object of every team of the player's team
/// prototypes runs its upgrade modules.
pub(crate) fn add_player_upgrade(
    list: &mut ObjectList,
    player: usize,
    template: usize,
    status: UpgradeStatus,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let mask = template_mask(&ctx.upgrades.templates[template]);
    let p = &mut ctx.players.players[player];
    match p.upgrades.iter_mut().find(|u| u.template == template) {
        Some(upgrade) => upgrade.status = status,
        None => p.upgrades.insert(0, PlayerUpgrade { template, status }),
    }
    match status {
        UpgradeStatus::InProduction => p.upgrades_in_progress |= mask,
        UpgradeStatus::Complete => {
            p.upgrades_in_progress &= !mask;
            p.upgrades_completed |= mask;
            for prototype in p.team_prototypes.clone() {
                for team in ctx.teams.prototypes[prototype].instances.clone() {
                    for member in ctx.teams.teams[team].members.clone() {
                        update_upgrade_modules(list, member, ctx)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// `GrantUpgradeCreate`'s grant: a player upgrade completes for the
/// controlling player, an object upgrade is given to the object. A name
/// that is no upgrade grants nothing.
pub(crate) fn grant_upgrade(
    list: &mut ObjectList,
    object: usize,
    name: &[u8],
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let key = ctx.name_keys.name_to_key(name);
    let upgrades = ctx.upgrades;
    let Some(template) = upgrades.templates.iter().rposition(|u| u.name_key == key) else {
        return Ok(());
    };
    if upgrades.templates[template].upgrade_type == UPGRADE_TYPE_OBJECT {
        give_upgrade(
            list,
            object,
            template_mask(&upgrades.templates[template]),
            ctx,
        )?;
    } else {
        let player = controlling_player(list, ctx, object);
        add_player_upgrade(list, player, template, UpgradeStatus::Complete, ctx)?;
    }
    // `recordUpgrade( upgradeTemplate, TRUE )`, for the player that
    // controls the object now.
    let classification = upgrades.templates[template].academy_classification;
    let player = controlling_player(list, ctx, object);
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.record_upgrade(classification, true);
    }
    Ok(())
}

/// `onBuildComplete` of an object's create modules, for map objects made
/// as if built: each runs once. Only `GrantUpgradeCreate`'s,
/// `LockWeaponCreate`'s, `SupplyCenterCreate`'s, adding it to every
/// player's manager, and `SpecialPowerCreate`'s, calling every special
/// power module's `onSpecialPowerCreation`, are ported.
pub fn on_build_complete(
    list: &mut ObjectList,
    object: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    crate::contain::cave_on_build_complete(list, object);
    for module in 0..list.objects[object].modules.len() {
        let ModuleState::Create {
            need_to_run_on_build_complete,
        } = &mut list.objects[object].modules[module].state
        else {
            continue;
        };
        if !*need_to_run_on_build_complete {
            continue;
        }
        *need_to_run_on_build_complete = false;
        let o = &list.objects[object];
        if let crate::module::ModuleKind::Behavior(i) = o.modules[module].kind {
            if ctx.things.templates[o.template].behavior_modules[i].name == b"SupplyCenterCreate" {
                let id = o.id;
                for player in &mut ctx.players.players {
                    player.supply_centers.push(id);
                }
            }
        }
        if let Some(ModuleData::GrantUpgradeCreate(d)) = module_data(list, ctx, object, module) {
            grant_upgrade(list, object, &d.upgrade_name, ctx)?;
        }
        // `LockWeaponCreate::onBuildComplete`: `Object::setWeaponLock(slot,
        // LOCKED_PERMANENTLY)`. The original's constructor had already made
        // the weapon set; the port loads it on first use.
        if let Some(ModuleData::LockWeaponCreate(d)) = module_data(list, ctx, object, module) {
            crate::ai::attack::update_weapon_set(list, ctx, object);
            crate::weapon::set_weapon_lock(
                &mut list.objects[object].weapon_set,
                d.slot_to_lock,
                crate::weapon::WeaponLock::Permanently,
            );
        }
        let o = &list.objects[object];
        let special_power_create = matches!(
            o.modules[module].kind,
            crate::module::ModuleKind::Behavior(i)
                if ctx.things.templates[o.template].behavior_modules[i].name == b"SpecialPowerCreate"
        );
        if special_power_create {
            for power in 0..list.objects[object].modules.len() {
                let data = module_data(list, ctx, object, power);
                if let Some(data) = data.and_then(|d| d.special_power_module()) {
                    crate::special_power::on_special_power_creation(
                        list, ctx, object, power, data,
                    )?;
                }
            }
        }
    }
    Ok(())
}
