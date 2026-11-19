// Based on EA's Object.cpp, ActiveBody.cpp, InactiveBody.cpp and the die
// modules' sources; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! An object's death: `Object::kill` and `Object::onDie`, with the die
//! modules ported.
use crate::body::{self, DamageInfo};
use crate::build_assistant::{
    find_position_around, find_position_around_ignoring_allies, ANY_Z_DELTA,
};
use crate::contain::relationship;
use crate::destroy::destroy_object;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::handle_partition_cell_maintenance;
use crate::player::Relationship;
use crate::slow_death::DamageOut;
use crate::update::{UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{activation_masks, controlling_player, module_data, template_mask};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    BunkerBusterBehaviorModuleData, DieModuleData, DieMuxData,
    FireWeaponWhenDeadBehaviorModuleData, MobNexusContainModuleData, ModuleData,
    NeutronBlastBehaviorModuleData, OpenContainModuleData, RiderChangeContainModuleData,
    SpecialPowerCompletionDieModuleData, StructureCollapseUpdateModuleData,
    TransportContainModuleData,
};
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_data::thing::{USE_EXP_VALUE_FOR_SKILL_VALUE, WEAPON_SET_NAMES};
use iron_dunes_data::weapon::OBJECT_STATUS_NAMES;
use std::io;

/// `DISABLED_DEFAULT`, the typical disabledness from `DisabledTypes.h`.
const DISABLED_DEFAULT: usize = 0;

/// `DISABLED_UNMANNED`'s index, which `setDisabled` takes.
const DISABLED_UNMANNED_INDEX: usize = 5;

/// `StructureCollapseUpdate.h`'s `StructureCollapseStateType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum StructureCollapseState {
    #[default]
    Standing,
    WaitingForCollapseStart,
    Collapsing,
    Done,
}

/// `SpecialPowerCompletionDie`'s own state: its `m_creatorID` and
/// `m_creatorSet`. Only `setCreator` writes it, and only the first call
/// counts. The port has no `ModuleState` variant of its own for the die, so
/// it rides in the death-owned collapse state; a real collapse never sets
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SpecialPowerCompletion {
    pub(crate) creator: crate::object::ObjectId,
    pub(crate) creator_set: bool,
}

/// `StructureCollapseUpdate`'s state.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StructureCollapse {
    pub collapse_frame: u32,
    pub burst_frame: u32,
    pub state: StructureCollapseState,
    pub collapse_velocity: f32,
    pub current_height: f32,
    /// The die's state when this state carries one: `None` for a real
    /// structure collapse.
    pub(crate) special_power_completion: Option<SpecialPowerCompletion>,
}

/// `StructureCollapsePhaseType`, in the order of
/// `TheStructureCollapsePhaseNames` and the module data's list arrays.
const SCPHASE_INITIAL: usize = 0;
const SCPHASE_DELAY: usize = 1;
const SCPHASE_BURST: usize = 2;
const SCPHASE_FINAL: usize = 3;

pub fn status_bit(name: &str) -> u128 {
    1 << OBJECT_STATUS_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("an object status")
}

/// [`status_bit`] at compile time, for `status_bit!`.
pub(crate) const fn status_bit_const(name: &str) -> u128 {
    match crate::game_logic::const_position(&OBJECT_STATUS_NAMES, name) {
        Some(i) => 1 << i,
        None => panic!("an object status"),
    }
}

/// `Object::kill`, by default: `DAMAGE_UNRESISTABLE` and `DEATH_NORMAL`,
/// of the whole health, no matter what.
pub(crate) fn kill(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: body::max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    body::attempt_damage(list, ctx, object, &info)
}

/// `attemptDamage` of unresistable damage with no source, as for running
/// out of fuel.
pub(crate) fn damage_unresistable(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    amount: f32,
) -> io::Result<()> {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount,
        kill: false,
        status_type: 0,
    };
    body::attempt_damage(list, ctx, object, &info)
}

/// `DieMuxData::isDieApplicable`.
pub(crate) fn is_die_applicable(
    list: &ObjectList,
    object: usize,
    mux: &DieMuxData,
    info: &DamageInfo,
) -> bool {
    let o = &list.objects[object];
    mux.death_types & (1 << info.death_type) != 0
        && mux.veterancy_levels & (1 << o.veterancy_level) != 0
        && (mux.exempt_status == 0 || o.status & mux.exempt_status == 0)
        && (mux.required_status == 0 || o.status & mux.required_status == mux.required_status)
}

/// `SpecialPowerCompletionDie::setCreator`: the first call wins, even when
/// it names `INVALID_ID`. The die's state is stored in its module, as the
/// original's `m_creatorID` and `m_creatorSet` are.
pub(crate) fn set_special_power_completion_creator(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    creator: crate::object::ObjectId,
) {
    let state = &mut list.objects[object].modules[module].state;
    let collapse = match state {
        ModuleState::StructureCollapse(collapse) => collapse,
        _ => {
            *state = ModuleState::StructureCollapse(Box::new(StructureCollapse {
                special_power_completion: Some(SpecialPowerCompletion {
                    creator,
                    creator_set: true,
                }),
                ..Default::default()
            }));
            return;
        }
    };
    if let Some(completion) = &mut collapse.special_power_completion {
        if completion.creator_set {
            return;
        }
        completion.creator = creator;
        completion.creator_set = true;
        return;
    }
    collapse.special_power_completion = Some(SpecialPowerCompletion {
        creator,
        creator_set: true,
    });
}

/// `SpecialPowerCompletionDie::onDie` and `notifyScriptEngine`: when its
/// mux applies and `setCreator` named an object, the power it names is
/// noted as completed for the object's controlling player. A delivery's
/// first transport has the primary object as its creator; the others have
/// `INVALID_ID`, as the original sets them.
fn special_power_completion_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &SpecialPowerCompletionDieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &data.die.die_mux, info) {
        return Ok(());
    }
    let Some(power) = data
        .special_power
        .as_ref()
        .filter(|power| !power.is_empty())
    else {
        return Ok(());
    };
    let completion = match &list.objects[object].modules[module].state {
        ModuleState::StructureCollapse(collapse) => collapse.special_power_completion,
        _ => None,
    };
    let Some(completion) = completion.filter(|completion| completion.creator_set) else {
        return Ok(());
    };
    if completion.creator == crate::object::INVALID_ID || list.scripts.is_none() {
        return Ok(());
    }
    let player = controlling_player(list, ctx, object);
    crate::script_engine::engine(list)
        .finished_special_powers
        .push((player, power.clone(), completion.creator));
    Ok(())
}

/// `Object::scoreTheKill`: a kill of what no playable side owned, or of
/// what the user interface ignores, does not count; nor does one of a
/// friend or of its own scores only as the victim's loss. Then, but for what is under
/// construction, the player's skill points and bounty and the killer's
/// experience, none from an ally.
pub(crate) fn score_the_kill(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    killer: usize,
    victim: usize,
) -> io::Result<()> {
    let victim_player = controlling_player(list, ctx, victim);
    let playable = ctx.players.players[victim_player]
        .template
        .and_then(|t| ctx.player_templates.templates.get(t))
        .is_some_and(|t| t.playable_side);
    if !playable
        || kind_of!(
            &ctx.things.templates[list.objects[victim].template],
            "IGNORED_IN_GUI"
        )
    {
        return Ok(());
    }
    crate::score_keeper::add_object_lost(list, ctx, victim_player, victim);
    if relationship(list, ctx, killer, victim) != Relationship::Enemies
        || controlling_player(list, ctx, killer) == victim_player
    {
        return Ok(());
    }
    let killer_player = controlling_player(list, ctx, killer);
    crate::score_keeper::add_object_destroyed(list, ctx, killer_player, victim, victim_player);
    if list.objects[victim].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(());
    }
    let things = ctx.things;
    let thing = &things.templates[list.objects[victim].template];
    let level = list.objects[victim].veterancy_level;
    let player = controlling_player(list, ctx, killer);
    let skill = match thing.skill_point_values[level] {
        USE_EXP_VALUE_FOR_SKILL_VALUE => thing.experience_values[level],
        value => value,
    };
    crate::special_power::add_skill_points(list, ctx, player, skill)?;
    let cost =
        crate::ai_player::calc_cost_to_build(ctx, victim_player, list.objects[victim].template);
    let percent = ctx.players.players[player].cash_bounty_percent;
    let bounty = crate::partition::real_to_int_ceil(cost as f32 * percent);
    if bounty != 0 {
        let p = &mut ctx.players.players[player];
        p.money = p.money.wrapping_add(bounty as u32);
        p.money_earned = p.money_earned.wrapping_add(bounty);
        // The bounty floating 10 over the killer, yellow.
        let [x, y, z] = list.objects[killer].position;
        list.fx_events
            .push(crate::fx_events::FxEvent::FloatingCash {
                amount: bounty,
                position: [x, y, z + 10.0],
                color: 0xffff_ff00,
                only_for: None,
                jitter: [0.0; 2],
            });
    }
    let accepting = things.templates[list.objects[killer].template].is_trainable
        || list.objects[killer].experience_sink != crate::object::INVALID_ID;
    if accepting {
        crate::object::add_experience_points(list, killer, thing.experience_values[level], ctx)?;
    }
    Ok(())
}

/// `FireWeaponWhenDeadBehavior::onDie`: active, applicable and built (or
/// cancelling construction would set it off), with neither the object nor
/// its player having a conflicting upgrade, it fires its weapon where it
/// stands.
fn fire_weapon_when_dead(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &FireWeaponWhenDeadBehaviorModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    let o = &list.objects[object];
    if !o.modules[module]
        .upgrade
        .as_ref()
        .is_some_and(|u| u.executed)
        || !is_die_applicable(list, object, &d.die_mux, info)
        || o.status & status_bit!("UNDER_CONSTRUCTION") != 0
    {
        return Ok(());
    }
    let (_, conflicting) = activation_masks(&d.upgrade_mux, ctx.upgrades, ctx.name_keys)?;
    let player = controlling_player(list, ctx, object);
    if list.objects[object].upgrades_completed & conflicting != 0
        || ctx.players.players[player].upgrades_completed & conflicting != 0
    {
        return Ok(());
    }
    if let Some(key) = d.death_weapon {
        let weapons = ctx.weapons;
        let template = weapons.get(key).expect("a weapon's template");
        crate::weapon::fire_temp_weapon_at_self(list, ctx, object, template)?;
    }
    Ok(())
}

/// `TechBuildingBehavior::onDie`: unlike the other die modules it does not
/// consult a die mux (it has none). The captured condition goes, and the
/// building joins the neutral player's default team so that no player keeps
/// its bonus.
fn tech_building_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    list.objects[object].module_conditions &= !crate::art::condition_bit("CAPTURED");
    if let Some(neutral) = ctx.players.players[0].default_team {
        crate::capture::set_team(list, ctx, object, neutral)?;
    }
    Ok(())
}

/// `DamDie::onDie`: with an applicable die mux, every `KINDOF_WAVEGUIDE`
/// object loses `DISABLED_DEFAULT`, in the original object list's order;
/// its other disabled types stay.
fn dam_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &DieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die_mux, info) {
        return Ok(());
    }
    let waveguides: Vec<usize> = list
        .slot_list()
        .into_iter()
        // The original prepends: its object list is newest first.
        .rev()
        .filter(|&other| {
            list.is_live(other)
                && kind_of!(
                    &ctx.things.templates[list.objects[other].template],
                    "WAVEGUIDE"
                )
        })
        .collect();
    for guide in waveguides {
        crate::properties::clear_disabled(list, guide, DISABLED_DEFAULT, ctx);
    }
    Ok(())
}

/// `WEAPONBONUSCONDITION_GARRISONED`'s bit in the weapon bonus condition.
const WEAPONBONUSCONDITION_GARRISONED: u32 = 1 << 0;

/// `AIUpdateInterface::m_attitude`'s `ATTITUDE_AGGRESSIVE`.
const ATTITUDE_AGGRESSIVE: i32 = 2;

/// `Object::getContain()->getContainedItemsList`, as a copy: a cave's or a
/// tunnel's riders are their shared system's, a chute's is its one rider,
/// and the rest keep their own list. A heal container's riders name it, and
/// an overlord's list is not its contain list once it redirects; both are
/// handled before reaching here.
fn contained_riders(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<usize> {
    if crate::contain::has_tunnel_contain(list, ctx, object) {
        if let Some(index) = list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Cave(state) => Some(state.cave_index),
                _ => None,
            })
        {
            return usize::try_from(index)
                .ok()
                .and_then(|index| list.cave_trackers.get(index))
                .and_then(|tracker| tracker.as_ref())
                .map_or(Vec::new(), |tracker| tracker.contained.clone());
        }
        let player = controlling_player(list, ctx, object);
        return ctx.players.players[player]
            .tunnel_system
            .as_ref()
            .map_or(Vec::new(), |tracker| tracker.contained.clone());
    }
    // A chute does not keep an `OpenContain` list.
    if let Some(rider) = crate::parachute::rider_of(list, object) {
        return vec![rider];
    }
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

/// `OpenContain::killAllContained`: each rider is erased from the contain
/// list and killed where it stands, between `onRemoving` and
/// `Object::onRemovedFrom`. `OverlordContain` redirects to the contain on
/// its first rider, and kills none of its own; a transport's riders are
/// erased directly rather than taking the exit path, which would put them
/// back in the world at the container first.
fn kill_all_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Overlord(_)))
    {
        let (activated, first) = match &list.objects[object].modules[module].state {
            ModuleState::Overlord(contain) => (
                contain.redirection_activated,
                contain.contained.first().copied(),
            ),
            _ => unreachable!("an OverlordContain module"),
        };
        if !activated {
            return Ok(());
        }
        let Some(rider) = first else {
            return Ok(());
        };
        // `getRedirectedContain` is none when the rider has no contain.
        if crate::contain::contain_module_data(list, ctx, rider).is_none() {
            return Ok(());
        }
        return kill_all_contained(list, ctx, rider);
    }
    if let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
    {
        loop {
            let rider = match &list.objects[object].modules[module].state {
                ModuleState::Transport(contain) => contain.contained.first().copied(),
                _ => None,
            };
            let Some(rider) = rider else {
                break;
            };
            remove_transport_rider_for_kill(list, ctx, object, module, rider)?;
            kill(list, ctx, rider)?;
        }
        return Ok(());
    }
    // `CaveContain` inherits `OpenContain::killAllContained`, which walks
    // the base `m_containList`; a cave keeps its riders on the cave tracker
    // instead (`CaveContain::addToContainList`), so it finds none.
    if matches!(
        contain_data(list, ctx, object),
        Some(ModuleData::CaveContain(_))
    ) {
        return Ok(());
    }
    // A heal container's `onRemoving` is the base one's, which does nothing
    // to the object; `killAllContained` erases each rider in place.
    if list.objects[object]
        .modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::OpenContain { .. }))
        && !crate::contain::has_tunnel_contain(list, ctx, object)
    {
        let riders: Vec<usize> = list.riders_of(object);
        for rider in riders {
            on_removed_from(list, ctx, rider);
            kill(list, ctx, rider)?;
        }
        return Ok(());
    }
    // A garrison's, a chute's, a cave's and a tunnel's own removal is their
    // `onRemoving`; a tunnel's `killAllContained` takes that path too.
    for rider in contained_riders(list, ctx, object) {
        crate::contain::remove_from_contain(list, ctx, object, rider)?;
        kill(list, ctx, rider)?;
    }
    Ok(())
}

/// The data of the module `Object::getContain` returns: the last module with
/// a contain interface.
fn contain_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
) -> Option<&'a ModuleData> {
    let things = ctx.things;
    let o = &list.objects[object];
    let nuggets = &things.templates[o.template].behavior_modules;
    o.modules.iter().rev().find_map(|m| match m.kind {
        ModuleKind::Behavior(i) if nuggets[i].is_contain() => {
            Some(&things.module_data[nuggets[i].data].data)
        }
        _ => None,
    })
}

/// `Object::getContain()->isBustable()`: only `GarrisonContain`,
/// `CaveContain` and `TunnelContain` override it to true.
fn is_bustable_contain(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    matches!(
        contain_data(list, ctx, object),
        Some(
            ModuleData::GarrisonContain(_)
                | ModuleData::CaveContain(_)
                | ModuleData::TunnelContain(_)
        )
    )
}

/// `BunkerBusterBehavior::onDie` and `bustTheBunker`: with the upgrade its
/// controlling player has completed, the AI's current victim, if it is a
/// bustable garrison or tunnel, is emptied. With an occupant damage weapon
/// each rider leaves and takes that weapon's damage type and death type at
/// 100; without one each rider is killed in place. A cave is bustable but
/// keeps its riders off the base contain list, so its rider loop finds no
/// one. Then the detonation FX (the client's) and the shockwave weapon at
/// the victim's position, or the buster's when there is no victim. The
/// module records the AI's current victim in `update` (`m_victimID`), which
/// survives the idle state clearing the AI's current victim.
fn bunker_buster_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &BunkerBusterBehaviorModuleData,
) -> io::Result<()> {
    if let Some(upgrade) = ctx.upgrades.find(&data.upgrade_required, ctx.name_keys) {
        let mask = template_mask(upgrade);
        let player = controlling_player(list, ctx, object);
        if ctx.players.players[player].upgrades_completed & mask == 0 {
            return Ok(());
        }
    }
    let target = match &list.objects[object].modules[module].state {
        ModuleState::BunkerBuster { victim } => list.find(*victim),
        _ => None,
    };
    let object_for_fx = target.unwrap_or(object);
    if let Some(target) = target {
        // `CaveContain` is bustable, but it inherits `OpenContain`'s
        // `harmAndForceExitAllContained` and `killAllContained`, which walk
        // the base `m_containList`; its riders are on the cave tracker
        // (`CaveContain::addToContainList`), so both find no one. Only the
        // detonation and the shockwave reach a cave.
        let cave = matches!(
            contain_data(list, ctx, target),
            Some(ModuleData::CaveContain(_))
        );
        if !cave && is_bustable_contain(list, ctx, target) {
            if let Some(key) = data.occupant_damage_weapon {
                let weapons = ctx.weapons;
                let template = weapons.get(key).expect("a weapon's template");
                // Every rider is handed the buster's one damage info
                // (retail OpenContain 0x65d7f3 and TunnelContain 0x6666e2
                // pass the same pointer to each `attemptDamage`), so a
                // highlander or undead rider's bound carries on.
                let mut info = DamageInfo {
                    damage_type: template.damage_type,
                    death_type: template.death_type,
                    source: Some(object),
                    amount: 100.0,
                    kill: false,
                    status_type: 0,
                };
                // `harmAndForceExitAllContained` restarts from the front of
                // the list after every rider (Patch 1.01/1.03), because a
                // rider's death can recursively kill another buster.
                // `removeFromContain(rider, true)` exposes a stealthed
                // garrison rider; only a garrison's removal path acts on it.
                let garrison = matches!(
                    contain_data(list, ctx, target),
                    Some(ModuleData::GarrisonContain(_))
                );
                while let Some(&rider) = contained_riders(list, ctx, target).first() {
                    if garrison
                        && kind_of!(
                            &ctx.things.templates[list.objects[rider].template],
                            "STEALTH_GARRISON"
                        )
                    {
                        crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
                    }
                    crate::contain::remove_from_contain(list, ctx, target, rider)?;
                    body::attempt_damage_shared(list, ctx, rider, &mut info)?;
                }
            } else {
                kill_all_contained(list, ctx, target)?;
            }
        }
    }
    // `FXList::doFXObj(detonationFX, objectForFX)`, on the building.
    crate::fx_events::record_fx_obj(
        list,
        ctx,
        data.detonation_fx,
        crate::fx_events::FxCause::BunkerBusterDetonation,
        object_for_fx,
        0,
    );
    if let Some(key) = data.shockwave_weapon {
        let weapons = ctx.weapons;
        let template = weapons.get(key).expect("a weapon's template");
        let position = list.objects[object_for_fx].position;
        crate::weapon::fire_temp_weapon_at_position(list, ctx, object_for_fx, template, position)?;
    }
    Ok(())
}

/// `Object::onRemovedFrom`: the rider is no longer masked or unselectable,
/// forgets its container, and moves in the partition if need be.
fn on_removed_from(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, rider: usize) {
    let o = &mut list.objects[rider];
    o.status &= !(status_bit!("MASKED") | status_bit!("UNSELECTABLE"));
    o.contained_by = None;
    o.contained_by_frame = 0;
    handle_partition_cell_maintenance(list, ctx, rider);
}

/// The riders of a plain `OpenContain` or `MobNexusContain`: its list is not
/// kept yet, so the objects naming it as their container stand in, in the
/// order they entered (the frame, then the object).
fn contained_by_riders(list: &ObjectList, container: usize) -> Vec<usize> {
    let mut riders: Vec<usize> = list.riders_of(container);
    riders.sort_by_key(|&rider| (list.objects[rider].contained_by_frame, rider));
    riders
}

/// `OpenContain::processDamageToContained` for a container whose list is
/// not kept: a share of each rider's greatest health, unresistable, from
/// the container, then death when the share is all of it.
fn damage_contained_riders(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    riders: &[usize],
    percent: f32,
    burned: bool,
) -> io::Result<()> {
    let death = if burned { "BURNED" } else { "NORMAL" };
    for &rider in riders {
        let info = DamageInfo {
            damage_type: DAMAGE_TYPE_NAMES
                .iter()
                .position(|n| *n == "UNRESISTABLE")
                .expect("a damage type"),
            death_type: DEATH_NAMES
                .iter()
                .position(|n| *n == death)
                .expect("a death type"),
            source: Some(container),
            amount: body::max_health(&list.objects[rider]) * percent,
            kill: false,
            status_type: 0,
        };
        body::attempt_damage(list, ctx, rider, &info)?;
        if !list.objects[rider].effectively_dead && percent == 1.0 {
            kill(list, ctx, rider)?;
        }
    }
    Ok(())
}

/// The first half of `OpenContain::removeFromContainViaIterator`: the rider
/// leaves the container, comes back into the world at its position and on
/// its layer, and `Object::onRemovedFrom` follows. `OpenContain`'s own
/// `onRemoving` only plays sounds, so nothing else is done.
fn remove_open_contain_rider(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    if list.objects[rider].contained_by != Some(container) {
        return Ok(());
    }
    crate::partition::register_object(list, rider);
    crate::pathfind::add_object_to_pathfind_map(list, ctx, rider);
    let (position, layer) = (
        list.objects[container].position,
        list.objects[container].layer,
    );
    crate::object::set_position(list, ctx, rider, position)?;
    crate::object::set_layer(list, ctx, rider, layer)?;
    on_removed_from(list, ctx, rider);
    Ok(())
}

/// `OpenContain::onDie` of a plain `OpenContain`: with an applicable die
/// mux, its riders take their share of damage, `killRidersWhoAreNotFreeToExit`
/// is the base empty one, and `removeAllContained` puts each back in the
/// world at the container.
fn open_contain_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    d: &OpenContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.die_mux, info) {
        return Ok(());
    }
    if d.damage_percentage_to_units > 0.0 {
        let riders = contained_by_riders(list, container);
        damage_contained_riders(
            list,
            ctx,
            container,
            &riders,
            d.damage_percentage_to_units,
            d.is_burned_death_to_units,
        )?;
    }
    for rider in contained_by_riders(list, container) {
        remove_open_contain_rider(list, ctx, container, rider)?;
    }
    Ok(())
}

/// `MobNexusContain::onRemoving`: `OpenContain`'s, then the rider is no
/// longer held, leaves at the exit bone if there is one, takes the
/// container's orientation and velocity if asked, scatters nearby (the
/// default) and may fall. The extra slots it took are not kept, as the
/// nexus's contain state is not modelled yet.
fn mob_nexus_on_removing(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
    d: &MobNexusContainModuleData,
) -> io::Result<()> {
    crate::properties::clear_disabled(list, rider, crate::properties::DISABLED_HELD, ctx);
    if !d.exit_bone.is_empty() {
        let bones = crate::art::pristine_bone_transforms(list, ctx, container, &d.exit_bone, 0, 1)?;
        if let Some(bone) = bones.first() {
            let transform = crate::art::object_transform(list, container);
            let world = transform.bone_pos_to_world_retail(bone.translation());
            crate::object::set_position(list, ctx, rider, world)?;
        }
    }
    if d.orient_like_container_on_exit {
        let angle = list.objects[container].orientation;
        crate::object::set_orientation(list, ctx, rider, angle)?;
    }
    if d.keep_container_velocity_on_exit {
        crate::contain::take_velocity_of(list, ctx, container, rider, d.exit_pitch_rate);
    }
    if d.scatter_nearby_on_exit {
        scatter_to_nearby_position(list, ctx, container, rider)?;
    }
    let [x, y, z] = list.objects[container].position;
    if z - crate::terrain::ground_height(ctx.terrain, x, y) > 0.0 {
        if let Some(p) = crate::physics::physics_module(list, ctx, rider) {
            if let ModuleState::Physics(physics) = &mut list.objects[rider].modules[p].state {
                physics.flags |= crate::physics::ALLOW_TO_FALL;
            }
        }
    }
    Ok(())
}

/// `OpenContain::scatterToNearbyPosition`: the rider faces a random way and
/// walks there from the container's center, ignoring the container, or
/// without an AI is put there at once.
fn scatter_to_nearby_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<()> {
    let angle = ctx.random.real_f32(0.0, std::f32::consts::TAU);
    let min_radius = crate::minefield::bounding_circle_radius(&list.objects[container].geometry);
    let max_radius = min_radius + min_radius / 2.0;
    let center = list.objects[container].position;
    let dist = ctx.random.real_f32(min_radius, max_radius);
    let (x, y) = (
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).1,
        ) + center[0],
        iron_dunes_core::fast_math::x87_mul_ext(
            dist,
            iron_dunes_core::fast_math::x87_sin_cos_ext(angle).0,
        ) + center[1],
    );
    let layer = list.objects[container].layer;
    let z = crate::ai::layer_height(list, ctx, x, y, layer)?;
    crate::object::set_orientation(list, ctx, rider, angle)?;
    let Some(ai) = crate::pathfind::ai_module(list, rider) else {
        return crate::object::set_position(list, ctx, rider, [x, y, z]);
    };
    crate::object::set_position(list, ctx, rider, center)?;
    let id = list.objects[container].id;
    if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
        state.ignore_obstacle = id;
    }
    crate::ai::moving::ai_move_to_position(
        list,
        ctx,
        rider,
        ai,
        [x, y, z],
        crate::module::CommandSource::Ai,
    )
}

/// `OpenContain::onDie` of a `MobNexusContain`, which inherits it: its
/// riders take their share of damage, the base `killRidersWhoAreNotFreeToExit`
/// does nothing, and `removeAllContained` sends each out through the
/// nexus's own `onRemoving`.
fn mob_nexus_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    d: &MobNexusContainModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, container, &d.open.die_mux, info) {
        return Ok(());
    }
    if d.open.damage_percentage_to_units > 0.0 {
        let riders = contained_by_riders(list, container);
        damage_contained_riders(
            list,
            ctx,
            container,
            &riders,
            d.open.damage_percentage_to_units,
            d.open.is_burned_death_to_units,
        )?;
    }
    for rider in contained_by_riders(list, container) {
        if list.objects[rider].contained_by != Some(container) {
            continue;
        }
        crate::partition::register_object(list, rider);
        crate::pathfind::add_object_to_pathfind_map(list, ctx, rider);
        let (position, layer) = (
            list.objects[container].position,
            list.objects[container].layer,
        );
        crate::object::set_position(list, ctx, rider, position)?;
        crate::object::set_layer(list, ctx, rider, layer)?;
        mob_nexus_on_removing(list, ctx, container, rider, d)?;
        on_removed_from(list, ctx, rider);
    }
    Ok(())
}

/// `TransportContain::onRemoving`, without the world, position and layer
/// bookkeeping that `OpenContain::removeFromContainViaIterator` does first.
fn transport_on_removing_for_kill(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
    d: &TransportContainModuleData,
) -> io::Result<()> {
    crate::properties::clear_disabled(list, rider, crate::properties::DISABLED_HELD, ctx);
    if !d.exit_bone.is_empty() {
        let bones = crate::art::pristine_bone_transforms(list, ctx, container, &d.exit_bone, 0, 1)?;
        if let Some(bone) = bones.first() {
            let transform = crate::art::object_transform(list, container);
            let world = transform.bone_pos_to_world_retail(bone.translation());
            crate::object::set_position(list, ctx, rider, world)?;
        }
    }
    if d.orient_like_container_on_exit {
        let angle = list.objects[container].orientation;
        crate::object::set_orientation(list, ctx, rider, angle)?;
    }
    if d.keep_container_velocity_on_exit {
        crate::contain::take_velocity_of(list, ctx, container, rider, d.exit_pitch_rate);
    }
    let slots = crate::contain::get_transport_slot_count(list, ctx, rider);
    if let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state {
        contain.extra_slots_in_use -= slots - 1;
    }
    let [x, y, z] = list.objects[container].position;
    if z - crate::terrain::ground_height(ctx.terrain, x, y) > 0.0 {
        if let Some(p) = crate::physics::physics_module(list, ctx, rider) {
            if let ModuleState::Physics(physics) = &mut list.objects[rider].modules[p].state {
                physics.flags |= crate::physics::ALLOW_TO_FALL;
            }
        }
    }
    let ai = crate::pathfind::ai_module(list, rider);
    if d.go_aggressive_on_exit {
        if let Some(ai) = ai {
            if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                state.attitude = ATTITUDE_AGGRESSIVE;
            }
        }
    }
    // A container that is already dead scatters its riders first; a neutron
    // blast only ever empties a live one, so that is not reachable here.
    if d.reset_mood_check_time_on_exit {
        if let Some(ai) = ai {
            let now = ctx.frame;
            if let ModuleState::Ai(state) = &mut list.objects[rider].modules[ai].state {
                if state.is_idle() {
                    state.next_mood_check_time = now;
                    state.randomly_offset_mood_check = true;
                }
            }
        }
    }
    let exit_not_busy = ctx.frame.wrapping_add(d.exit_delay);
    if let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state {
        contain.frame_exit_not_busy = exit_not_busy;
    }
    if d.armed_riders_upgrade_weapon_set {
        let_riders_upgrade_weapon_set(list, ctx, container, module);
    }
    // HelixContain::onRemoving gives the regular weapon back too.
    if matches!(
        module_data(list, ctx, container, module),
        Some(ModuleData::HelixContain(_))
    ) {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            rider,
            WEAPONBONUSCONDITION_GARRISONED,
            false,
        )?;
    }
    Ok(())
}

/// `TransportContain::letRidersUpgradeWeaponSet`: the container takes the
/// `PLAYER_UPGRADE` weapon set while an infantry rider has a weapon that
/// reaches past contact and does damage.
fn let_riders_upgrade_weapon_set(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    module: usize,
) {
    let riders = match &list.objects[container].modules[module].state {
        ModuleState::Transport(contain) => contain.contained.clone(),
        _ => Vec::new(),
    };
    let viable = riders.iter().any(|&rider| {
        let thing = &ctx.things.templates[list.objects[rider].template];
        if !kind_of!(thing, "INFANTRY") {
            return false;
        }
        let Some(set) =
            crate::object::find_weapon_template_set(thing, list.objects[rider].weapon_set_flags)
        else {
            return false;
        };
        thing.weapon_sets[set]
            .weapons
            .iter()
            .flatten()
            .filter_map(|&key| ctx.weapons.get(key))
            .any(|w| !crate::contain::is_contact_weapon(w) && crate::contain::is_damage_weapon(w))
    });
    let bit = 1
        << WEAPON_SET_NAMES
            .iter()
            .position(|&n| n == "PLAYER_UPGRADE")
            .expect("a weapon set");
    let o = &mut list.objects[container];
    if viable {
        o.weapon_set_flags |= bit;
    } else {
        o.weapon_set_flags &= !bit;
    }
    // `setWeaponSetFlag` and `clearWeaponSetFlag` update the weapon set at
    // once.
    crate::ai::attack::update_weapon_set(list, ctx, container);
}

/// `RiderChangeContain::onRemoving`: a rider of a dead bike is destroyed;
/// otherwise the bike gives up the rider's condition, weapon set and status,
/// hands over its experience and is scuttled.
fn rider_change_on_removing_for_kill(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bike: usize,
    module: usize,
    rider: usize,
    d: &RiderChangeContainModuleData,
) -> io::Result<()> {
    if list.objects[bike].effectively_dead {
        return destroy_object(list, ctx, rider);
    }
    let payload_created = match &list.objects[bike].modules[module].state {
        ModuleState::Transport(contain) => contain.payload_created,
        _ => false,
    };
    if payload_created {
        transport_on_removing_for_kill(list, ctx, bike, module, rider, &d.transport)?;
    }
    let rider_template = list.objects[rider].template;
    let info = d
        .riders
        .iter()
        .find(|info| {
            ctx.things
                .find_index(&info.template_name)
                .is_some_and(|t| crate::contain::is_equivalent_to(ctx, t, rider_template))
        })
        .map(|info| (info.weapon_set_flag, info.object_status));
    if let Some((weapon_set, object_status)) = info {
        let level = {
            let o = &mut list.objects[bike];
            o.weapon_set_flags &= !(1 << weapon_set);
            o.status &= !(1 << object_status);
            o.veterancy_level
        };
        // `Object::clearWeaponSetFlag` updates the weapon set at once.
        crate::ai::attack::update_weapon_set(list, ctx, bike);
        crate::object::set_veterancy_level_quietly(list, rider, level, ctx)?;
        if ctx.things.templates[list.objects[bike].template].is_trainable {
            crate::object::set_veterancy_level_quietly(list, bike, 0, ctx)?;
            list.objects[bike].experience = 0;
        }
    }
    // Not replacing a rider: the bike is scuttled, unselectable and immobile
    // if it was not already moving.
    let now = ctx.frame;
    let moving = crate::pathfind::ai_module(list, bike).is_some_and(
        |m| matches!(&list.objects[bike].modules[m].state, ModuleState::Ai(ai) if ai.is_moving()),
    );
    if let ModuleState::Transport(contain) = &mut list.objects[bike].modules[module].state {
        contain.frame_exit_not_busy = now;
    }
    let o = &mut list.objects[bike];
    o.status |= status_bit!("UNSELECTABLE");
    if !moving {
        o.status |= status_bit!("IMMOBILE");
    }
    Ok(())
}

/// `OpenContain::killAllContained` of a `TransportContain` or one of its
/// descendants: erase the rider from the list in place, then its
/// `onRemoving` and `onRemovedFrom`, without the exit path's re-registering
/// or positioning.
fn remove_transport_rider_for_kill(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    module: usize,
    rider: usize,
) -> io::Result<()> {
    let data = module_data(list, ctx, container, module).cloned();
    if let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state {
        contain.contained.retain(|&r| r != rider);
    }
    match &data {
        Some(ModuleData::RiderChangeContain(d)) => {
            rider_change_on_removing_for_kill(list, ctx, container, module, rider, d)?;
        }
        Some(ModuleData::TransportContain(d)) => {
            transport_on_removing_for_kill(list, ctx, container, module, rider, d)?;
        }
        Some(ModuleData::InternetHackContain(d)) => {
            transport_on_removing_for_kill(list, ctx, container, module, rider, &d.transport)?;
        }
        Some(ModuleData::HelixContain(d)) => {
            transport_on_removing_for_kill(list, ctx, container, module, rider, &d.transport)?;
        }
        _ => {}
    }
    on_removed_from(list, ctx, rider);
    Ok(())
}

/// `NeutronBlastBehavior::onDie`: the live objects of its map status in
/// 2D range, but for the aircraft and the airborne targets it does not
/// affect, take the blast.
fn neutron_blast_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &NeutronBlastBehaviorModuleData,
) -> io::Result<()> {
    let pos = list.objects[object].position;
    let off_map = list.objects[object].off_map;
    let targets =
        crate::partition::objects_in_range_of_position(list, pos, d.blast_radius, |other| {
            Ok(!list.objects[other].effectively_dead && list.objects[other].off_map == off_map)
        })?;
    for target in targets {
        let thing = &ctx.things.templates[list.objects[target].template];
        if !d.is_affect_airborne
            && (kind_of!(thing, "AIRCRAFT")
                || list.objects[target].status & status_bit!("AIRBORNE_TARGET") != 0)
        {
            continue;
        }
        neutron_blast_to_object(list, ctx, object, target, d)?;
    }
    Ok(())
}

/// `NeutronBlastBehavior::neutronBlastToObject`: dead infantry and every
/// rider it holds; a vehicle's non-drone crew, or a combat bike whole. The
/// vehicle whose crew is gone stays, unmanned, idle and neutral. The terrain
/// decal it loses is the client's.
fn neutron_blast_to_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    self_object: usize,
    object: usize,
    d: &NeutronBlastBehaviorModuleData,
) -> io::Result<()> {
    if object == self_object {
        return Ok(());
    }
    if !d.affect_allies && relationship(list, ctx, self_object, object) == Relationship::Allies {
        return Ok(());
    }
    if kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "INFANTRY"
    ) {
        kill(list, ctx, object)?;
    }
    kill_all_contained(list, ctx, object)?;
    let thing = &ctx.things.templates[list.objects[object].template];
    if kind_of!(thing, "VEHICLE") && !kind_of!(thing, "DRONE") {
        if kind_of!(thing, "CLIFF_JUMPER") {
            kill(list, ctx, object)?;
        } else {
            crate::properties::set_disabled(list, object, DISABLED_UNMANNED_INDEX, ctx);
            // `NeutronBlastBehavior::neutronBlastToObject` deselects the
            // vehicle for every player before idling it and making it
            // neutral (`reference/ea-NeutronBlastBehavior.cpp:151`).
            crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
            crate::ai_player::ai_idle(list, ctx, object)?;
            if let Some(team) = ctx.players.players[0].default_team {
                crate::capture::set_team(list, ctx, object, team)?;
            }
        }
    }
    Ok(())
}

/// `Object::onDie`: the die modules, in order, then the spawner hears of
/// it, and it looks one last time. Destroying it is `DestroyDie`'s; the
/// effects of `FXListDie`, the radar, the decal, speech and the idle
/// worker list are the client's, and `KeepObjectDie` does nothing; the
/// slow deaths are `SlowDeathBehavior`'s. A team's script on the unit's death
/// runs after the spawner notification and partition maintenance, as that
/// team, and is a no-op without a script engine. A lost reconstruction tells
/// its surviving hole to rebuild and hands it the attackers, if the producer
/// is still there.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    // The client's record of the death and its type.
    let death = crate::fx_events::FxEvent::Death {
        object: list.objects[object].id,
        template: list.objects[object].template,
        death_type: info.death_type,
        position: list.objects[object].position,
        player: controlling_player(list, ctx, object),
    };
    list.fx_events.push(death);
    // Already dying, so nothing more to do for the death it causes.
    crate::sticky_bomb::check_and_detonate(list, ctx, object, None)?;
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    for module in 0..list.objects[object].modules.len() {
        let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
            continue;
        };
        let name = thing.behavior_modules[i].name.as_slice();
        if name == b"BridgeBehavior" {
            crate::bridge::on_die(list, ctx, object, module)?;
        }
        if name == b"BridgeTowerBehavior" {
            crate::bridge::tower_on_die(list, ctx, object)?;
        }
        if name == b"TechBuildingBehavior" {
            tech_building_on_die(list, ctx, object)?;
        }
        if let Some(ModuleData::CaveContain(d)) = module_data(list, ctx, object, module) {
            if is_die_applicable(list, object, &d.open.die_mux, info) {
                crate::contain::cave_on_die(list, ctx, object)?;
            }
        }
        if let Some(ModuleData::TunnelContain(d)) = module_data(list, ctx, object, module) {
            if is_die_applicable(list, object, &d.open.die_mux, info) {
                crate::contain::on_tunnel_destroyed(list, ctx, object)?;
            }
        }
        if let Some(ModuleData::ParkingPlaceBehavior(_)) = module_data(list, ctx, object, module) {
            crate::parking_place::kill_all_parked_units(list, ctx, object, module)?;
        }
        if let Some(ModuleData::FireWeaponWhenDeadBehavior(d)) =
            module_data(list, ctx, object, module)
        {
            fire_weapon_when_dead(list, ctx, object, module, d, info)?;
        }
        if let Some(ModuleData::BunkerBusterBehavior(d)) = module_data(list, ctx, object, module) {
            bunker_buster_on_die(list, ctx, object, module, d)?;
        }
        if let Some(ModuleData::CreateObjectDie(d)) = module_data(list, ctx, object, module) {
            create_object_die(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::CreateCrateDie(d)) = module_data(list, ctx, object, module) {
            create_crate_die(list, ctx, object, d, info)?;
        }
        if name == b"TransportContain" {
            if let Some(ModuleData::TransportContain(d)) = module_data(list, ctx, object, module) {
                crate::contain::transport_on_die(list, ctx, object, module, d, info)?;
            }
        }
        if let Some(ModuleData::OpenContain(d)) = module_data(list, ctx, object, module) {
            open_contain_on_die(list, ctx, object, d, info)?;
        }
        // `MobNexusContain` has no `onDie` override: it inherits
        // `OpenContain`'s and only its `onRemoving` differs.
        if let Some(ModuleData::MobNexusContain(d)) = module_data(list, ctx, object, module) {
            mob_nexus_on_die(list, ctx, object, d, info)?;
        }
        // InternetHackContain.cpp has no onDie override: it inherits
        // TransportContain's, and so OpenContain's.
        if let Some(ModuleData::InternetHackContain(d)) = module_data(list, ctx, object, module) {
            crate::contain::transport_on_die(list, ctx, object, module, &d.transport, info)?;
        }
        if let Some(ModuleData::RiderChangeContain(d)) = module_data(list, ctx, object, module) {
            crate::contain::rider_change_on_die(list, ctx, object, module, d, info)?;
        }
        if let Some(ModuleData::OverlordContain(o)) = module_data(list, ctx, object, module) {
            crate::contain::overlord_on_die(list, ctx, object, module, o, info)?;
        }
        // HelixContain::onDie: its portable structure is killed first, then
        // TransportContain::onDie runs.
        if let Some(ModuleData::HelixContain(h)) = module_data(list, ctx, object, module) {
            crate::contain::transport_on_die(list, ctx, object, module, &h.transport, info)?;
        }
        if let Some(ModuleData::PropagandaTowerBehavior(d)) = module_data(list, ctx, object, module)
        {
            crate::propaganda::on_die_or_delete(list, ctx, object, module, d)?;
        }
        if let Some(ModuleData::ParachuteContain(d)) = module_data(list, ctx, object, module) {
            crate::parachute::on_die(list, ctx, object, module, d, info)?;
        }
        if let Some(ModuleData::SpawnBehavior(d)) = module_data(list, ctx, object, module) {
            if is_die_applicable(list, object, &d.die_mux, info) {
                crate::spawn::on_die(list, ctx, object, module, d)?;
            }
        }
        // GenerateMinefieldBehavior::onDie.
        if let Some(ModuleData::GenerateMinefieldBehavior(d)) =
            module_data(list, ctx, object, module)
        {
            if d.on_death {
                crate::minefield::place_mines(list, object, module, d, ctx)?;
            }
        }
        if let Some(ModuleData::GarrisonContain(d)) = module_data(list, ctx, object, module) {
            crate::contain::garrison_on_die(list, ctx, object, module, d, info)?;
        }
        if let Some(ModuleData::HealContain(d)) = module_data(list, ctx, object, module) {
            crate::contain::heal_on_die(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::EjectPilotDie(d)) = module_data(list, ctx, object, module) {
            // EjectPilotDie::onDie.
            if is_die_applicable(list, object, &d.die.die_mux, info) {
                let ocl = if crate::ai::chase::is_significantly_above_terrain(list, ctx, object) {
                    d.ocl_in_air
                } else {
                    d.ocl_on_ground
                };
                eject_pilot(list, ctx, ocl, object, info.source)?;
            }
        }
        if let Some(ModuleData::SpecialPowerCompletionDie(d)) =
            module_data(list, ctx, object, module)
        {
            special_power_completion_on_die(list, ctx, object, module, d, info)?;
        }
        // EMPUpdate.cpp's LeafletDropBehavior::onDie: always, with no
        // damage-type or die-mux test.
        if let Some(ModuleData::LeafletDropBehavior(d)) = module_data(list, ctx, object, module) {
            crate::leaflet::on_die(list, ctx, object, d)?;
        }
        if let Some(ModuleData::CrushDie(d)) = module_data(list, ctx, object, module) {
            crush_die(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::ProductionUpdate(_)) = module_data(list, ctx, object, module) {
            crate::production::cancel_and_refund_all_production(list, ctx, object, module);
        }
        if let Some(ModuleData::FxListDie(d)) = module_data(list, ctx, object, module) {
            fx_list_die(list, ctx, object, module, d, info);
        }
        if let Some(ModuleData::InstantDeath(d)) = module_data(list, ctx, object, module) {
            instant_death(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::SlowDeath(d)) = module_data(list, ctx, object, module) {
            crate::slow_death::on_die(list, ctx, object, d, info, out)?;
        }
        if let Some(ModuleData::RebuildHoleExposeDie(d)) = module_data(list, ctx, object, module) {
            crate::rebuild_hole::expose_on_die(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::RebuildHoleBehavior(_)) = module_data(list, ctx, object, module) {
            crate::rebuild_hole::on_die(list, ctx, object, module)?;
        }
        if let Some(ModuleData::HelicopterSlowDeath(d)) = module_data(list, ctx, object, module) {
            crate::slow_death::on_die(list, ctx, object, &d.slow_death, info, out)?;
        }
        if let Some(ModuleData::BattleBusSlowDeath(d)) = module_data(list, ctx, object, module) {
            crate::slow_death::on_die_battle_bus(list, ctx, object, module, d, info, out)?;
        }
        if let Some(ModuleData::JetSlowDeath(d)) = module_data(list, ctx, object, module) {
            crate::slow_death::on_die_jet(list, ctx, object, d, info, out)?;
        }
        if let Some(ModuleData::NeutronMissileSlowDeath(d)) = module_data(list, ctx, object, module)
        {
            crate::slow_death::on_die(list, ctx, object, &d.slow_death, info, out)?;
        }
        // MinefieldBehavior::onDie.
        if name == b"MinefieldBehavior" {
            destroy_object(list, ctx, object)?;
        }
        if name == b"DamDie" {
            if let Some(ModuleData::Die(d)) = module_data(list, ctx, object, module) {
                dam_on_die(list, ctx, object, d, info)?;
            }
        }
        if name == b"NeutronBlastBehavior" {
            if let Some(ModuleData::NeutronBlastBehavior(d)) =
                module_data(list, ctx, object, module)
            {
                neutron_blast_on_die(list, ctx, object, d)?;
            }
        }
        if name == b"FlightDeckBehavior" {
            if let Some(ModuleData::FlightDeckBehavior(d)) = module_data(list, ctx, object, module)
            {
                crate::flight_deck::on_die(list, ctx, object, module, d)?;
            }
        }
        // StructureCollapseUpdate.cpp: the die side of the collapse.
        if let Some(ModuleData::StructureCollapseUpdate(_)) = module_data(list, ctx, object, module)
        {
            structure_collapse_on_die(list, ctx, object, module, info)?;
        }
        // StructureToppleUpdate.cpp: the die side of the fall.
        if let Some(ModuleData::StructureToppleUpdate(_)) = module_data(list, ctx, object, module) {
            crate::structure_topple::on_die(list, ctx, object, module, info)?;
        }
        if let Some(ModuleData::UpgradeDie(d)) = module_data(list, ctx, object, module) {
            crate::upgrade::upgrade_die_on_die(list, ctx, object, d, info)?;
        }
        if name == b"DestroyDie" {
            if let Some(ModuleData::Die(d)) = module_data(list, ctx, object, module) {
                if is_die_applicable(list, object, &d.die_mux, info) {
                    destroy_object(list, ctx, object)?;
                }
            }
        }
    }
    if let Some(spawner) = list.find(list.objects[object].producer) {
        let spawns = list.objects[spawner]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Spawn(_)));
        if let Some(module) = spawns {
            if let Some(ModuleData::SpawnBehavior(d)) = module_data(list, ctx, spawner, module) {
                let id = list.objects[object].id;
                crate::spawn::on_spawn_death(list, ctx, spawner, module, d, id, info.source)?;
            }
        }
    }
    handle_partition_cell_maintenance(list, ctx, object);
    // `Team::notifyTeamOfObjectDeath`: each member's death runs its
    // prototype's script, as that team, when it names one. No script engine
    // holds no scripts, so that is a no-op rather than an error.
    let (team, script) = {
        let o = &list.objects[object];
        let proto = ctx.teams.teams[o.team].prototype;
        (
            o.team,
            ctx.teams.prototypes[proto]
                .template
                .script_on_unit_destroyed
                .clone(),
        )
    };
    if !script.is_empty() {
        crate::script_engine::run_script(list, ctx, &script, team)?;
    }
    // When a GLA hole's reconstruction is lost, whoever was attacking it
    // attacks the surviving hole again. The hole restarts its rebuild
    // process first; a producer with no rebuild behavior still receives the
    // attackers, while a producer no longer in the list does nothing.
    let (status, producer, spawner_id, rebuild_template) = {
        let o = &list.objects[object];
        (o.status, o.producer, o.id, o.template)
    };
    if status & status_bit!("RECONSTRUCTING") != 0 {
        if let Some(hole) = list.find(producer) {
            crate::rebuild_hole::start_rebuild_process(
                list,
                ctx,
                hole,
                rebuild_template,
                spawner_id,
            )?;
            let hole_id = list.objects[hole].id;
            crate::ai::transfer_attack(list, ctx, spawner_id, hole_id);
        }
    }
    Ok(())
}

/// `InstantDeathBehavior::onDie`: an object with AI is marked dead, once;
/// then a random one of each list (the effects are the client's), and the
/// object is destroyed.
fn instant_death(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::InstantDeathBehaviorModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die.die_mux, info) {
        return Ok(());
    }
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        if crate::ai::ai_mut(list, object, ai).is_ai_dead {
            return Ok(());
        }
        crate::ai::mark_as_dead(list, ctx, object, ai);
    }
    if !d.fx.is_empty() {
        let pick = ctx.random.inclusive_i32(0, d.fx.len() as i32 - 1) as usize;
        let cause = crate::fx_events::FxCause::InstantDeath;
        crate::fx_events::record_fx_obj(list, ctx, d.fx[pick], cause, object, pick);
    }
    if !d.ocls.is_empty() {
        let pick = ctx.random.inclusive_i32(0, d.ocls.len() as i32 - 1) as usize;
        crate::ocl::create(list, ctx, d.ocls[pick], object, None, 0)?;
    }
    if !d.weapons.is_empty() {
        let pick = ctx.random.inclusive_i32(0, d.weapons.len() as i32 - 1) as usize;
        if let Some(key) = d.weapons[pick] {
            let weapons = ctx.weapons;
            let template = weapons.get(key).expect("a weapon's template");
            crate::weapon::fire_temp_weapon_at_self(list, ctx, object, template)?;
        }
    }
    // reference/ea-InstantDeathBehavior.cpp:174.
    destroy_object(list, ctx, object)
}

/// `StructureCollapseUpdate`'s state.
fn structure_collapse(
    list: &mut ObjectList,
    object: usize,
    module: usize,
) -> &mut StructureCollapse {
    match &mut list.objects[object].modules[module].state {
        ModuleState::StructureCollapse(state) => state,
        _ => unreachable!("a StructureCollapseUpdate module"),
    }
}

fn structure_collapse_state(
    list: &ObjectList,
    object: usize,
    module: usize,
) -> StructureCollapseState {
    match &list.objects[object].modules[module].state {
        ModuleState::StructureCollapse(state) => state.state,
        _ => unreachable!("a StructureCollapseUpdate module"),
    }
}

/// `UpdateModule::setWakeFrame` for the collapse module, in its own phase.
fn structure_collapse_set_wake(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    delay: u32,
) {
    let o = &list.objects[object];
    let phase = o.modules[module].update_phase(&ctx.things.templates[o.template].behavior_modules);
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        crate::update::UpdateRef { object, module },
        ctx.frame,
        delay,
        phase,
    );
}

/// `GameLogicRandomValue` for a collapse delay, in frames.
fn structure_collapse_delay(ctx: &mut NewObjectContext<'_>, min: u32, max: u32) -> u32 {
    ctx.random.inclusive_i32(min as i32, max as i32) as u32
}

/// `buildNonDupRandomIndexList`: `count` distinct indices below `range`,
/// each from the logic random stream. The original requires
/// `count <= range`.
pub(crate) fn build_non_dup_random_index_list(
    ctx: &mut NewObjectContext<'_>,
    range: usize,
    count: usize,
) -> Vec<usize> {
    let mut indices = Vec::with_capacity(count);
    for i in 0..count {
        loop {
            let index = ctx.random.inclusive_i32(0, range as i32 - 1) as usize;
            if !indices[..i].contains(&index) {
                indices.push(index);
                break;
            }
        }
    }
    indices
}

/// `FXListDie::onDie`, for the client's record only: an active upgrade
/// (`InitiallyActive` gives itself its upgrade), no conflicting upgrade
/// on the object or its player, an applicable death, then `doFXObj` with
/// `OrientToObject`, else `doFXPos` at the object.
fn fx_list_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &iron_dunes_data::module::FxListDieModuleData,
    info: &DamageInfo,
) {
    let executed = list.objects[object].modules[module]
        .upgrade
        .as_ref()
        .is_some_and(|u| u.executed);
    if !(d.initially_active || executed) || !is_die_applicable(list, object, &d.die.die_mux, info) {
        return;
    }
    // By name, so that no name is keyed here.
    let conflicting = d
        .upgrade_mux
        .conflicting_upgrade_names
        .iter()
        .filter_map(|n| ctx.upgrades.templates.iter().find(|t| &t.name == n))
        .fold(0, |mask, t| mask | crate::upgrade::template_mask(t));
    let player = controlling_player(list, ctx, object);
    let have =
        list.objects[object].upgrades_completed | ctx.players.players[player].upgrades_completed;
    if have & conflicting != 0 {
        return;
    }
    let cause = crate::fx_events::FxCause::FxListDie;
    if d.orient_to_object {
        crate::fx_events::record_fx_obj(list, ctx, d.default_death_fx, cause, object, 0);
    } else {
        let o = &list.objects[object];
        let (position, orientation) = (o.position, o.orientation);
        crate::fx_events::record_fx_pos(list, d.default_death_fx, cause, position, orientation, 0);
    }
}

/// `StructureCollapseUpdate::doPhaseStuff`: one or more of the phase's FX
/// lists and OCLs, chosen without duplicates. An FX list is the client's,
/// but its choice still draws from the logic random stream, as the
/// original's does. The OCLs are made at the target with the object's
/// orientation.
fn structure_collapse_do_phase(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &StructureCollapseUpdateModuleData,
    phase: usize,
    target: [f32; 3],
) -> io::Result<()> {
    let size = d.fxs[phase].len();
    if size > 0 {
        let count = d.fx_count[phase] as usize;
        let indices = build_non_dup_random_index_list(ctx, size, count);
        // `FXList::doFXPos(fxl, target)` for each.
        let cause = crate::fx_events::FxCause::StructureCollapse { phase };
        let orientation = list.objects[object].orientation;
        for index in indices {
            let fx = d.fxs[phase][index];
            crate::fx_events::record_fx_pos(list, fx, cause, target, orientation, index);
        }
    }
    let size = d.ocls[phase].len();
    if size > 0 {
        let count = d.ocl_count[phase] as usize;
        let indices = build_non_dup_random_index_list(ctx, size, count);
        let orientation = list.objects[object].orientation;
        for index in indices {
            list.fx_events.push(crate::fx_events::FxEvent::Ocl {
                ocl: d.ocls[phase][index],
                cause: crate::fx_events::FxCause::StructureCollapse { phase },
                primary: list.objects[object].id,
                index,
            });
            crate::ocl::create_at(
                list,
                ctx,
                d.ocls[phase][index],
                object,
                target,
                None,
                Some(orientation),
            )?;
        }
    }
    Ok(())
}

/// `StructureCollapseUpdate::beginStructureCollapse`: the collapse frame,
/// the INITIAL phase, then awake next frame.
fn structure_collapse_begin(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureCollapseUpdateModuleData,
) -> io::Result<()> {
    let now = ctx.frame;
    let delay = structure_collapse_delay(ctx, d.min_collapse_delay, d.max_collapse_delay);
    let collapse_frame = now.wrapping_add(delay);
    let target = list.objects[object].position;
    structure_collapse_do_phase(list, ctx, object, d, SCPHASE_INITIAL, target)?;
    {
        let state = structure_collapse(list, object, module);
        state.collapse_frame = collapse_frame;
        state.state = StructureCollapseState::WaitingForCollapseStart;
        state.current_height = 0.0;
    }
    structure_collapse_set_wake(list, ctx, object, module, UPDATE_SLEEP_NONE);
    Ok(())
}

/// `StructureCollapseUpdate::onDie`: an applicable death marks the object's
/// AI dead, deselects it for every player and begins the collapse. A second
/// call after the module has started is a no-op; the original relies on
/// `Object::onDie` running once, which is the same observable behavior.
pub(crate) fn structure_collapse_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    info: &DamageInfo,
) -> io::Result<()> {
    let Some(ModuleData::StructureCollapseUpdate(d)) = module_data(list, ctx, object, module)
    else {
        unreachable!("a StructureCollapseUpdate module");
    };
    if structure_collapse_state(list, object, module) != StructureCollapseState::Standing {
        return Ok(());
    }
    if !is_die_applicable(list, object, &d.die_mux, info) {
        return Ok(());
    }
    if let Some(ai) = crate::pathfind::ai_module(list, object) {
        crate::ai::mark_as_dead(list, ctx, object, ai);
    }
    // `StructureCollapseUpdate::onDie` deselects the object for every
    // player before beginning the collapse
    // (`reference/ea-StructureCollapseUpdate.cpp:163`).
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);
    structure_collapse_begin(list, ctx, object, module, d)
}

/// `StructureCollapseUpdate::update`: the pause before the fall, then the
/// falling frames, a burst or delay phase on each burst interval, and the
/// final phase when the added height reaches the ground. The shudder and
/// the model conditions are the client's.
pub(crate) fn update_structure_collapse(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &StructureCollapseUpdateModuleData,
) -> io::Result<u32> {
    if structure_collapse_state(list, object, module) == StructureCollapseState::Standing {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let now = ctx.frame;
    if structure_collapse_state(list, object, module)
        == StructureCollapseState::WaitingForCollapseStart
    {
        let began = {
            let state = structure_collapse(list, object, module);
            let began = now >= state.collapse_frame;
            if began {
                state.state = StructureCollapseState::Collapsing;
            }
            began
        };
        if began {
            let target = list.objects[object].position;
            structure_collapse_do_phase(list, ctx, object, d, SCPHASE_BURST, target)?;
            let delay = structure_collapse_delay(ctx, d.min_burst_delay, d.max_burst_delay);
            structure_collapse(list, object, module).burst_frame = now.wrapping_add(delay);
        }
    }
    if structure_collapse_state(list, object, module) != StructureCollapseState::Collapsing {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let burst_frame = {
        let state = structure_collapse(list, object, module);
        state.current_height -= state.collapse_velocity;
        state.collapse_velocity -= ctx.minefield.gravity * (1.0 - d.collapse_damping);
        state.burst_frame
    };
    if now >= burst_frame {
        if ctx.random.inclusive_i32(1, d.big_burst_frequency) == 1 {
            let target = list.objects[object].position;
            structure_collapse_do_phase(list, ctx, object, d, SCPHASE_BURST, target)?;
        } else {
            let target = list.objects[object].position;
            structure_collapse_do_phase(list, ctx, object, d, SCPHASE_DELAY, target)?;
        }
        let delay = structure_collapse_delay(ctx, d.min_burst_delay, d.max_burst_delay);
        structure_collapse(list, object, module).burst_frame = burst_frame.wrapping_add(delay);
    }
    let height = structure_collapse(list, object, module).current_height;
    // The original's commented-out `getGeometryInfo()` line would read the
    // object's own geometry, which death has already turned into rubble;
    // it deliberately reads the template's.
    let max_height = crate::collide::max_height_above_position(
        &ctx.things.templates[list.objects[object].template].geometry,
    );
    if height + max_height <= 0.0 {
        structure_collapse(list, object, module).state = StructureCollapseState::Done;
        let target = list.objects[object].position;
        structure_collapse_do_phase(list, ctx, object, d, SCPHASE_FINAL, target)?;
        crate::bonefx::stop_all_bone_fx(list, ctx, object);
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `CreateObjectDie::onDie`: its list, from the object and the one that
/// dealt the damage. The first object made may take the old one's damage
/// (its subdual damage never being any yet) and those attacking it.
fn create_crate_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::CreateCrateDieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die.die_mux, info) {
        return Ok(());
    }
    if info
        .source
        .is_some_and(|killer| relationship(list, ctx, killer, object) == Relationship::Allies)
    {
        return Ok(());
    }
    for name in &d.crate_names {
        let Some(template) = ctx.crates.find(name) else {
            continue;
        };
        if ctx.random.real_f32(0.0, 1.0) >= template.creation_chance {
            continue;
        }
        if template
            .veterancy_level
            .is_some_and(|level| level != list.objects[object].veterancy_level)
        {
            continue;
        }
        let killer = info.source;
        if template.killed_by_type_kind_of != 0 {
            let Some(killer) = killer else {
                continue;
            };
            let kinds = ctx.things.templates[list.objects[killer].template].kind_of;
            if kinds & template.killed_by_type_kind_of != template.killed_by_type_kind_of {
                continue;
            }
        }
        if template.killer_science != SCIENCE_INVALID {
            let Some(killer) = killer else {
                continue;
            };
            let player = controlling_player(list, ctx, killer);
            if !ctx.players.players[player].has_science(template.killer_science) {
                continue;
            }
        }
        create_crate(list, ctx, object, template, killer)?;
    }
    Ok(())
}

/// `CreateCrateDie::createCrate`: a weighted pick of the template's
/// crates, placed near the dead (whose allies and neutrals do not block),
/// or failing that at the edge of something large like rubble. A crate
/// owned by its maker joins the maker's controlling player's default team;
/// a killer whose controlling player is a computer is told of it
/// (`notifyCrate`, `CreateCrateDie.cpp:110-121`). The crate's decal is the
/// drawable's.
fn create_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &iron_dunes_data::crate_data::CrateTemplate,
    killer: Option<usize>,
) -> io::Result<()> {
    let (center, layer) = (list.objects[object].position, list.objects[object].layer);
    let pick = ctx.random.real_f32(0.0, 1.0);
    let mut total = 0.0;
    let name = template.possible_crates.iter().find_map(|entry| {
        total += entry.crate_chance;
        (total > pick).then_some(entry.crate_name.as_slice())
    });
    let Some(crate_type) = name.and_then(|name| ctx.things.find_index(name)) else {
        return Ok(());
    };
    let spot = if layer != LAYER_GROUND {
        Some(center)
    } else {
        match find_position_around_ignoring_allies(list, ctx, center, 5.0, object)? {
            Some(spot) => Some(spot),
            None => find_position_around(list, ctx, center, 125.0, ANY_Z_DELTA, None)?,
        }
    };
    let Some(spot) = spot else {
        return Ok(());
    };
    let made = crate::object::new_object(list, ctx, crate_type, None, 0)?;
    crate::object::set_position(list, ctx, made, spot)?;
    let angle = ctx.random.real_f32(0.0, std::f32::consts::TAU);
    crate::object::set_orientation(list, ctx, made, angle)?;
    crate::object::set_layer(list, ctx, made, layer)?;
    if template.is_owned_by_maker {
        let player = controlling_player(list, ctx, object);
        if let Some(team) = ctx.players.players[player].default_team {
            crate::capture::set_team(list, ctx, made, team)?;
        }
    }
    if let Some(killer) = killer {
        let player = controlling_player(list, ctx, killer);
        if ctx.players.players[player].player_type == crate::player::PlayerType::Computer {
            if let Some(module) = crate::pathfind::ai_module(list, killer) {
                let id = list.objects[made].id;
                crate::ai::ai_mut(list, killer, module).crate_created = id;
            }
        }
    }
    Ok(())
}

fn create_object_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::CreateObjectDieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die.die_mux, info) {
        return Ok(());
    }
    let Some(made) = crate::ocl::create(list, ctx, d.ocl, object, info.source, 0)? else {
        return Ok(());
    };
    if !d.transfer_previous_health {
        return Ok(());
    }
    let o = &list.objects[object];
    let made_has_body = list.objects[made].body.is_some();
    if let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) {
        let subdual = body.current_subdual_damage;
        let amount = body.max_health - body.prev_health;
        let source = list.find(body.last_damage_source);
        // First the subdual damage, as `SUBDUAL_UNRESISTABLE` from no
        // source: a sneak attack start that dies subdued makes a tunnel
        // that is subdued as it appears.
        if made_has_body && subdual > 0.0 {
            let info = DamageInfo {
                damage_type: DAMAGE_TYPE_NAMES
                    .iter()
                    .position(|n| *n == "SUBDUAL_UNRESISTABLE")
                    .expect("a damage type"),
                death_type: DEATH_NAMES
                    .iter()
                    .position(|n| *n == "NORMAL")
                    .expect("a death type"),
                source: None,
                amount: subdual,
                kill: false,
                status_type: 0,
            };
            body::attempt_damage(list, ctx, made, &info)?;
        }
        if made_has_body && amount > 0.0 {
            let info = DamageInfo {
                damage_type: DAMAGE_TYPE_NAMES
                    .iter()
                    .position(|n| *n == "UNRESISTABLE")
                    .expect("a damage type"),
                death_type: DEATH_NAMES
                    .iter()
                    .position(|n| *n == "NORMAL")
                    .expect("a death type"),
                source,
                amount,
                kill: false,
                status_type: 0,
            };
            body::attempt_damage(list, ctx, made, &info)?;
        }
    }
    let (from, to) = (list.objects[object].id, list.objects[made].id);
    crate::ai::transfer_attack(list, ctx, from, to);
    Ok(())
}

/// `CrushEnum`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Crush {
    Total,
    BackEnd,
    FrontEnd,
}

/// `crushLocationCheck`: of the points not yet crushed, the closest to the
/// crusher, an end whose other end is crushed crushing it totally.
fn crush_location_check(list: &ObjectList, crusher: usize, victim: usize) -> Option<Crush> {
    let (front, back) = body::crushed(&list.objects[victim]);
    let dir = crate::physics::unit_direction_2d(&list.objects[victim]);
    let pos = list.objects[crusher].position;
    let other = list.objects[victim].position;
    let offset_distance = list.objects[victim].geometry.major_radius * 0.5;
    let offset = [dir[0] * offset_distance, dir[1] * offset_distance];
    let dist = |sign: f32| {
        let dx = other[0] + sign * offset[0] - pos[0];
        let dy = other[1] + sign * offset[1] - pos[1];
        dx * dx + dy * dy
    };
    let mut crush = None;
    let mut best = 99999.0;
    if !front && !back {
        crush = Some(Crush::Total);
        best = dist(0.0);
    }
    if !front && dist(1.0) < best {
        crush = Some(if back { Crush::Total } else { Crush::FrontEnd });
        best = dist(1.0);
    }
    if !back && dist(-1.0) < best {
        crush = Some(if front { Crush::Total } else { Crush::BackEnd });
    }
    crush
}

/// `CrushDie::onDie`: by crush damage, the end nearest the crusher is
/// crushed. Only the percent drawn for a sound comes from the logic.
fn crush_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    d: &iron_dunes_data::module::CrushDieModuleData,
    info: &DamageInfo,
) -> io::Result<()> {
    if !is_die_applicable(list, object, &d.die.die_mux, info)
        || DAMAGE_TYPE_NAMES[info.damage_type] != "CRUSH"
    {
        return Ok(());
    }
    let crush = info
        .source
        .and_then(|crusher| crush_location_check(list, crusher, object));
    let Some(crush) = crush else {
        return Ok(());
    };
    if !d.crush_sounds[crush as usize].is_empty() {
        ctx.random.inclusive_i32(0, 99);
    }
    body::set_crushed(
        &mut list.objects[object],
        crush != Crush::BackEnd,
        crush != Crush::FrontEnd,
    );
    Ok(())
}

/// `EjectPilotDie::ejectPilot`: with an OCL, it is made, then the dying
/// object's `VoiceEject` (for its player) and `SoundEject` play at its
/// position, client-only events.
pub(crate) fn eject_pilot(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: Option<iron_dunes_core::name_key::NameKey>,
    object: usize,
    source: Option<usize>,
) -> io::Result<()> {
    if ocl.is_none() {
        return Ok(());
    }
    crate::ocl::create(list, ctx, ocl, object, source, 0)?;
    let position = list.objects[object].position;
    let player = crate::upgrade::controlling_player(list, ctx, object);
    let thing = &ctx.things.templates[list.objects[object].template];
    for (name, player) in [
        (&b"VoiceEject"[..], Some(player)),
        (&b"SoundEject"[..], None),
    ] {
        if let Some(event) = crate::fx_events::per_unit_sound(thing, name) {
            list.fx_events.push(crate::fx_events::FxEvent::Sound {
                event: event.to_vec(),
                object: None,
                position: Some(position),
                player,
            });
        }
    }
    Ok(())
}
