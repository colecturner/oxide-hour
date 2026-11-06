// Based on EA's Object.cpp, ActiveBody.cpp, InactiveBody.cpp and the die
// modules' sources; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! An object's death: `Object::kill` and `Object::onDie`, with the die
//! modules ported. The rest of them are errors, by name.
use crate::body::{self, DamageInfo};
use crate::build_assistant::{
    find_position_around, find_position_around_ignoring_allies, ANY_Z_DELTA,
};
use crate::contain::relationship;
use crate::destroy::destroy_object;
use crate::game_logic::is_kind_of;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{NewObjectContext, ObjectList, LAYER_GROUND, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::handle_partition_cell_maintenance;
use crate::player::Relationship;
use crate::slow_death::DamageOut;
use crate::upgrade::{activation_masks, controlling_player, module_data};
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::module::{
    DieModuleData, DieMuxData, FireWeaponWhenDeadBehaviorModuleData, ModuleData,
};
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_data::thing::USE_EXP_VALUE_FOR_SKILL_VALUE;
use iron_dunes_data::weapon::OBJECT_STATUS_NAMES;
use std::io;

/// The modules with a `DieModuleInterface` whose `onDie` does something
/// that is not ported.
const UNPORTED_DIE_MODULES: [&[u8]; 12] = [
    b"BunkerBusterBehavior",
    b"EMPUpdate",
    b"FlightDeckBehavior",
    b"HijackerUpdate",
    b"InternetHackContain",
    b"MobNexusContain",
    b"NeutronBlastBehavior",
    b"NeutronMissileSlowDeathBehavior",
    b"NeutronMissileUpdate",
    b"OpenContain",
    b"SpecialPowerCompletionDie",
    b"StructureCollapseUpdate",
];

/// The other half of them.
const UNPORTED_DIE_MODULES_2: [&[u8]; 2] = [b"StructureToppleUpdate", b"UpgradeDie"];

/// `DISABLED_DEFAULT`, the typical disabledness from `DisabledTypes.h`.
const DISABLED_DEFAULT: usize = 0;

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

pub fn status_bit(name: &str) -> u128 {
    1 << OBJECT_STATUS_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("an object status")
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

/// `Object::scoreTheKill`: a kill of what no playable side owned, or of
/// what the user interface ignores, does not count; nor does one of a
/// friend or of its own. Scores are not kept. Then, but for what is under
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
        || is_kind_of(
            &ctx.things.templates[list.objects[victim].template],
            "IGNORED_IN_GUI",
        )
        || relationship(list, ctx, killer, victim) != Relationship::Enemies
        || controlling_player(list, ctx, killer) == victim_player
    {
        return Ok(());
    }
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
        || o.status & status_bit("UNDER_CONSTRUCTION") != 0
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
    let waveguides: Vec<usize> = (0..list.objects.len())
        // The original prepends: its object list is newest first.
        .rev()
        .filter(|&other| {
            list.is_live(other)
                && is_kind_of(
                    &ctx.things.templates[list.objects[other].template],
                    "WAVEGUIDE",
                )
        })
        .collect();
    for guide in waveguides {
        crate::properties::clear_disabled(list, guide, DISABLED_DEFAULT, ctx);
    }
    Ok(())
}

/// `Object::onDie`: the die modules, in order, then the spawner hears of
/// it, and it looks one last time. Destroying it is `DestroyDie`'s; the
/// effects of `FXListDie`, the radar, the decal, speech and the idle
/// worker list are the client's, and `KeepObjectDie` does nothing; the
/// slow deaths are `SlowDeathBehavior`'s. A team's script on the unit's death
/// is not ported. A lost reconstruction tells its surviving hole to rebuild
/// and hands it the attackers, if the producer is still there.
pub(crate) fn on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    info: &DamageInfo,
    out: DamageOut,
) -> io::Result<()> {
    // Already dying, so nothing more to do for the death it causes.
    crate::sticky_bomb::check_and_detonate(list, ctx, object, None)?;
    let o = &list.objects[object];
    let thing = &ctx.things.templates[o.template];
    for module in 0..list.objects[object].modules.len() {
        let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
            continue;
        };
        let name = thing.behavior_modules[i].name.as_slice();
        if UNPORTED_DIE_MODULES.contains(&name) || UNPORTED_DIE_MODULES_2.contains(&name) {
            return Err(unsupported(format!(
                "{}'s onDie is not ported",
                String::from_utf8_lossy(name)
            )));
        }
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
        if let Some(ModuleData::RiderChangeContain(d)) = module_data(list, ctx, object, module) {
            crate::contain::rider_change_on_die(list, ctx, object, module, d, info)?;
        }
        if let Some(ModuleData::OverlordContain(o)) = module_data(list, ctx, object, module) {
            crate::contain::overlord_on_die(list, ctx, object, module, o, info)?;
        }
        // HelixContain::onDie: it carries no portable structure to kill yet.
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
            // EjectPilotDie::onDie: the voices are the client's.
            if is_die_applicable(list, object, &d.die.die_mux, info) {
                let ocl = if crate::ai::chase::is_significantly_above_terrain(list, ctx, object) {
                    d.ocl_in_air
                } else {
                    d.ocl_on_ground
                };
                crate::ocl::create(list, ctx, ocl, object, info.source, 0)?;
            }
        }
        if let Some(ModuleData::CrushDie(d)) = module_data(list, ctx, object, module) {
            crush_die(list, ctx, object, d, info)?;
        }
        if let Some(ModuleData::ProductionUpdate(_)) = module_data(list, ctx, object, module) {
            crate::production::cancel_and_refund_all_production(list, ctx, object, module);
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
        // MinefieldBehavior::onDie.
        if name == b"MinefieldBehavior" {
            destroy_object(list, ctx, object)?;
        }
        if name == b"DamDie" {
            if let Some(ModuleData::Die(d)) = module_data(list, ctx, object, module) {
                dam_on_die(list, ctx, object, d, info)?;
            }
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
    let o = &list.objects[object];
    let proto = ctx.teams.teams[o.team].prototype;
    if !ctx.teams.prototypes[proto]
        .template
        .script_on_unit_destroyed
        .is_empty()
    {
        return Err(unsupported(
            "a team's script on a unit's death is not ported".to_owned(),
        ));
    }
    // When a GLA hole's reconstruction is lost, whoever was attacking it
    // attacks the surviving hole again. The hole restarts its rebuild
    // process first; a producer with no rebuild behavior still receives the
    // attackers, while a producer no longer in the list does nothing.
    let (status, producer, spawner_id, rebuild_template) = {
        let o = &list.objects[object];
        (o.status, o.producer, o.id, o.template)
    };
    if status & status_bit("RECONSTRUCTING") != 0 {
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
/// then a random one of each list. The effects are the client's.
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
        ctx.random.inclusive_i32(0, d.fx.len() as i32 - 1);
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
    Ok(())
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
        create_crate(list, ctx, object, template)?;
    }
    Ok(())
}

/// `CreateCrateDie::createCrate`: a weighted pick of the template's
/// crates, placed near the dead (whose allies and neutrals do not block),
/// or failing that at the edge of something large like rubble. Owning a
/// crate by its maker is not ported; the crate's decal is the drawable's.
fn create_crate(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    template: &iron_dunes_data::crate_data::CrateTemplate,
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
    if template.is_owned_by_maker {
        return Err(unsupported(
            "a crate owned by its maker is not ported".to_owned(),
        ));
    }
    let made = crate::object::new_object(list, ctx, crate_type, None, 0)?;
    crate::object::set_position(list, ctx, made, spot)?;
    let angle = ctx.random.real_f32(0.0, std::f32::consts::TAU);
    crate::object::set_orientation(list, ctx, made, angle)?;
    crate::object::set_layer(list, ctx, made, layer)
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
    if let Some(ModuleState::ActiveBody(body)) = o.body.map(|m| &o.modules[m].state) {
        let amount = body.max_health - body.prev_health;
        let source = list.find(body.last_damage_source);
        if amount > 0.0 {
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
