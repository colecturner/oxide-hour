// Based on EA's PlayerList.cpp (PlayerList::xfer), Player.cpp (Player::xfer,
// PlayerRelationMap::xfer), Money.cpp, Energy.cpp, Upgrade.cpp,
// ScoreKeeper.cpp, ResourceGatheringManager.cpp, TunnelTracker.cpp,
// Team.cpp (TeamRelationMap::xfer), SidesList.cpp (BuildListInfo::xfer),
// AIPlayer.cpp (AIPlayer, TeamInQueue and WorkOrder xfer),
// AISkirmishPlayer.cpp, Squad.cpp and Xfer.cpp (xferScienceVec); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_Players`: `PlayerList::xfer` version 1, each player in use
//! through `Player::xfer` version 8 and the snapshots it nests.
//!
//! Retail's fields the port does not model are written as retail would
//! have them (the constructor's value, or one derived from the port's
//! state) and ignored on load; each is noted where it is written. What
//! the port keeps that retail's layout does not carry goes in
//! [`xfer_player_extras`], which the caller writes in a block of the
//! port's own after retail's blocks.
//!
//! A load is in place: the players, teams and objects are the game's that
//! saved. Object references the port keeps as indexes (the tunnel
//! trackers' riders) wait for [`players_load_post_process`], after the
//! objects have loaded.
use crate::ai_player::{AiPlayer, TeamInQueue, WorkOrder, MAX_STRUCTURES_TO_REPAIR};
use crate::contain::{tunnel_tracker_load_post_process, xfer_tunnel_tracker, TunnelTrackerPending};
use crate::dispatch::selection::NUM_HOTKEY_SQUADS;
use crate::object::{NewObjectContext, ObjectList, INVALID_ID};
use crate::object_xfer::{invalid, version, xfer_bit_names, xfer_upgrade_mask};
use crate::player::{
    AiKind, BattlePlanBonuses, KindOfProductionCostChange, Player, MAX_PLAYER_COUNT,
};
use crate::score_keeper::ScoreKeeper;
use crate::team::TeamFactory;
use crate::upgrade::{PlayerUpgrade, UpgradeStatus};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::xfer::{Coord2D, Coord3D, Xfer, XferMode, XferVersion};
use iron_dunes_data::science::{ScienceStore, ScienceType};
use iron_dunes_data::thing::{ThingFactory, KIND_OF_NAMES};
use iron_dunes_map::sides::BuildListInfo;
use std::collections::BTreeMap;
use std::io;

/// `Player::xfer`'s current version (`Player.cpp:4010-4013`).
const PLAYER_VERSION: XferVersion = 8;

/// `TEAM_ID_INVALID`.
const TEAM_ID_INVALID: u32 = 0;

/// `INVALID_SKILLSET_SELECTION` (`AIPlayer.h:37`).
const INVALID_SKILLSET_SELECTION: i32 = -1;

/// `BuildListInfo::MAX_RESOURCE_GATHERERS` (`SidesList.h:266`).
const MAX_RESOURCE_GATHERERS: usize = 10;

/// What `CHUNK_Players` leaves for [`players_load_post_process`]: each
/// player's tunnel tracker's rider IDs.
#[derive(Debug, Default)]
pub struct PlayersPending {
    tunnels: Vec<(usize, TunnelTrackerPending)>,
}

fn saving(xfer: &dyn Xfer) -> bool {
    xfer.mode() == XferMode::Save
}

/// An `Int` the port holds as a `usize`.
fn xfer_index(xfer: &mut dyn Xfer, value: &mut usize) -> io::Result<()> {
    let mut v = i32::try_from(*value).map_err(|_| invalid("an index past an Int"))?;
    xfer.xfer_int(&mut v)?;
    *value = usize::try_from(v).map_err(|_| invalid(format!("a negative index {v}")))?;
    Ok(())
}

/// A count written as an `UnsignedShort`.
fn xfer_count(xfer: &mut dyn Xfer, len: usize) -> io::Result<usize> {
    let mut count = u16::try_from(len).map_err(|_| invalid("a count past an UnsignedShort"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    Ok(usize::from(count))
}

/// `Xfer::xferScienceVec` version 1 (`Xfer.cpp:615-674`): the count, then
/// each science's internal name (`xferScienceType`, `Xfer.cpp:566-600`).
/// A load replaces the vector, as retail's does.
fn xfer_science_vec(
    xfer: &mut dyn Xfer,
    sciences: &mut Vec<ScienceType>,
    store: &ScienceStore,
    name_keys: &NameKeyGenerator,
) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count(xfer, sciences.len())?;
    if saving(xfer) {
        for &science in sciences.iter() {
            let mut name = name_keys
                .key_to_name(science)
                .ok_or_else(|| invalid("a science without a name"))?
                .to_vec();
            xfer.xfer_ascii_string(&mut name)?;
        }
    } else {
        sciences.clear();
        for _ in 0..count {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            let science = store
                .sciences
                .iter()
                .find(|info| name_keys.key_to_name(info.science) == Some(name.as_slice()))
                .ok_or_else(|| {
                    invalid(format!(
                        "xferScienceType - Unknown science '{}'",
                        String::from_utf8_lossy(&name)
                    ))
                })?
                .science;
            sciences.push(science);
        }
    }
    Ok(())
}

/// A `ThingTemplate` by name, as `TheThingFactory->findTemplate` on load.
fn thing_by_name(things: &ThingFactory, name: &[u8]) -> io::Result<usize> {
    things.find_index(name).ok_or_else(|| {
        invalid(format!(
            "unknown thing template '{}'",
            String::from_utf8_lossy(name)
        ))
    })
}

fn thing_name(things: &ThingFactory, index: usize) -> io::Result<Vec<u8>> {
    things
        .templates
        .get(index)
        .map(|t| t.name.clone())
        .ok_or_else(|| invalid(format!("thing template index {index}")))
}

/// `PlayerList::xfer` version 1 (`PlayerList.cpp:456-484`): the player
/// count, which must be the game's, then each player in use.
pub fn xfer_players(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<PlayersPending> {
    version(xfer, 1)?;
    let mut count = i32::try_from(ctx.players.player_count).map_err(|_| invalid("players"))?;
    xfer.xfer_int(&mut count)?;
    if count != ctx.players.player_count as i32 {
        return Err(invalid(format!(
            "Invalid player count '{count}', should be '{}'",
            ctx.players.player_count
        )));
    }
    let mut pending = PlayersPending::default();
    for player in 0..ctx.players.player_count {
        if let Some(tunnel) = xfer_player(xfer, list, ctx, player)? {
            pending.tunnels.push((player, tunnel));
        }
    }
    Ok(pending)
}

/// `PlayerList::loadPostProcess` and the players' own: the tunnel
/// trackers' riders become object indexes (`TunnelTracker.cpp:360-390`).
pub fn players_load_post_process(
    pending: PlayersPending,
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    for (player, tunnel) in pending.tunnels {
        let tracker = ctx.players.players[player]
            .tunnel_system
            .as_mut()
            .ok_or_else(|| invalid("a tunnel tracker is gone"))?;
        tunnel_tracker_load_post_process(tracker, tunnel, list)?;
    }
    Ok(())
}

/// `Player::xfer` version 8 (`Player.cpp:4007-4547`). Returns the tunnel
/// tracker's pending riders on a load.
fn xfer_player(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    index: usize,
) -> io::Result<Option<TunnelTrackerPending>> {
    let v = version(xfer, PLAYER_VERSION)?;
    let save = saving(xfer);
    let things = ctx.things;
    let upgrades = ctx.upgrades;
    let store = ctx.sciences;
    let special_powers = ctx.special_powers;
    let ai_data = ctx.ai_data;
    let teams: &TeamFactory = ctx.teams;
    let name_keys: &NameKeyGenerator = ctx.name_keys;
    let p = &mut ctx.players.players[index];

    // `Money::xfer` version 1 (`Money.cpp:115-128`).
    version(xfer, 1)?;
    xfer.xfer_unsigned_int(&mut p.money)?;

    let upgrade_count = xfer_count(xfer, p.upgrades.len())?;
    if v >= 7 {
        xfer.xfer_bool(&mut p.is_preorder)?;
    }
    if v >= 8 {
        xfer_science_vec(xfer, &mut p.sciences_disabled, store, name_keys)?;
        xfer_science_vec(xfer, &mut p.sciences_hidden, store, name_keys)?;
    }

    // The upgrade list, each its name and `Upgrade::xfer` version 1
    // (`Upgrade.cpp:87-100`), the status as `UpgradeStatusType`
    // (`Upgrade.h:49-54`). Retail's load goes through `addUpgrade`, which
    // puts each at the list's front and so reverses a list loaded into a
    // game without upgrades; the port's load is in place and keeps the
    // saved order, newest first.
    if save {
        for upgrade in &p.upgrades {
            let mut name = upgrades.templates[upgrade.template].name.clone();
            xfer.xfer_ascii_string(&mut name)?;
            version(xfer, 1)?;
            let mut status: u32 = match upgrade.status {
                UpgradeStatus::InProduction => 1,
                UpgradeStatus::Complete => 2,
            };
            xfer.xfer_unsigned_int(&mut status)?;
        }
    } else {
        let mut loaded = Vec::with_capacity(upgrade_count);
        for _ in 0..upgrade_count {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            let template = upgrades
                .templates
                .iter()
                .position(|t| t.name == name)
                .ok_or_else(|| {
                    invalid(format!(
                        "Player::xfer - Unable to find upgrade '{}'",
                        String::from_utf8_lossy(&name)
                    ))
                })?;
            version(xfer, 1)?;
            let mut status = 0u32;
            xfer.xfer_unsigned_int(&mut status)?;
            let status = match status {
                1 => UpgradeStatus::InProduction,
                2 => UpgradeStatus::Complete,
                _ => return Err(invalid(format!("upgrade status {status}"))),
            };
            loaded.push(PlayerUpgrade { template, status });
        }
        p.upgrades = loaded;
    }

    xfer.xfer_int(&mut p.radar_count)?;
    xfer.xfer_bool(&mut p.is_player_dead)?;
    xfer.xfer_int(&mut p.disable_proof_radar_count)?;
    xfer.xfer_bool(&mut p.radar_disabled)?;
    xfer_upgrade_mask(xfer, &mut p.upgrades_in_progress, upgrades)?;
    xfer_upgrade_mask(xfer, &mut p.upgrades_completed, upgrades)?;

    // `Energy::xfer` version 3 (`Energy.cpp:264-297`): the production and
    // consumption are left out from version 2 on, as retail rebuilds them
    // when the buildings load; the port's go in its own block.
    version(xfer, 3)?;
    let mut owner = i32::try_from(index).map_err(|_| invalid("player index"))?;
    xfer.xfer_int(&mut owner)?;
    if owner != index as i32 {
        return Err(invalid(format!(
            "an energy owner {owner} for player {index}"
        )));
    }
    xfer.xfer_unsigned_int(&mut p.power_sabotaged_till_frame)?;

    // The team prototypes' IDs (`Player.cpp:4103-4155`).
    let count = xfer_count(xfer, p.team_prototypes.len())?;
    if save {
        for &proto in &p.team_prototypes {
            let mut id = teams.prototypes[proto].id;
            xfer.xfer_unsigned_int(&mut id)?;
        }
    } else {
        p.team_prototypes.clear();
        for _ in 0..count {
            let mut id = 0;
            xfer.xfer_unsigned_int(&mut id)?;
            let proto = teams
                .find_team_prototype_by_id(id)
                .ok_or_else(|| invalid("Player::xfer - Unable to find team prototype by id"))?;
            p.team_prototypes.push(proto);
        }
    }

    // The build list, each `BuildListInfo::xfer` (`Player.cpp:4157-4208`).
    let count = xfer_count(xfer, p.build_list.len())?;
    if save {
        for info in &mut p.build_list {
            xfer_build_list_info(xfer, info)?;
        }
    } else {
        let mut loaded = Vec::with_capacity(count);
        for _ in 0..count {
            let mut info = BuildListInfo::default();
            xfer_build_list_info(xfer, &mut info)?;
            loaded.push(info);
        }
        p.build_list = loaded;
    }

    // The AI (`Player.cpp:4210-4222`).
    let mut ai_present = p.ai.is_some();
    xfer.xfer_bool(&mut ai_present)?;
    if ai_present != p.ai.is_some() {
        return Err(invalid("Player::xfer - m_ai present/missing mismatch"));
    }
    if let Some(ai) = p.ai.as_mut() {
        xfer_ai_player(xfer, ai, index, things, teams, ai_data)?;
    }

    // The resource gathering manager, which `initFromDict` makes with the
    // tunnel tracker (`Player.cpp:1000-1012`), so the port's tracker says
    // whether there is one. `ResourceGatheringManager::xfer` version 1
    // (`ResourceGatheringManager.cpp:268-282`).
    let has_manager = p.tunnel_system.is_some();
    let mut present = has_manager;
    xfer.xfer_bool(&mut present)?;
    if present != has_manager {
        return Err(invalid(
            "Player::xfer - m_resourceGatheringManager present/missing mismatch",
        ));
    }
    if has_manager {
        version(xfer, 1)?;
        if !save {
            p.supply_warehouses.clear();
            p.supply_centers.clear();
        }
        xfer.xfer_stl_object_id_list(&mut p.supply_warehouses)?;
        xfer.xfer_stl_object_id_list(&mut p.supply_centers)?;
    }

    // The tunnel tracker (`TunnelTracker::xfer`).
    let mut present = p.tunnel_system.is_some();
    xfer.xfer_bool(&mut present)?;
    if present != p.tunnel_system.is_some() {
        return Err(invalid(
            "Player::xfer - m_tunnelSystem present/missing mismatch",
        ));
    }
    let mut tunnel = None;
    if let Some(tracker) = p.tunnel_system.as_mut() {
        let pending = xfer_tunnel_tracker(tracker, list, xfer)?;
        if !save {
            tracker.contained.clear();
            tunnel = Some(pending);
        }
    }

    // The default team's ID.
    let mut team_id = p
        .default_team
        .map_or(TEAM_ID_INVALID, |team| teams.teams[team].id);
    xfer.xfer_unsigned_int(&mut team_id)?;
    if !save {
        p.default_team = teams.find_team_by_id(team_id);
    }

    if v >= 5 {
        xfer_science_vec(xfer, &mut p.sciences, store, name_keys)?;
    } else {
        return Err(invalid(format!("Player::xfer version {v} before 5")));
    }
    xfer.xfer_int(&mut p.rank_level)?;
    xfer.xfer_int(&mut p.skill_points)?;
    xfer.xfer_int(&mut p.science_purchase_points)?;
    xfer.xfer_int(&mut p.level_up)?;
    xfer.xfer_int(&mut p.level_down)?;

    // `m_generalName`: `resetRank` sets it to the client's localized
    // "SCIENCE:GeneralName", which the logic has no game text for; the port
    // writes it empty and a load ignores it.
    let mut general_name = Vec::new();
    xfer.xfer_unicode_string(&mut general_name)?;

    crate::team::xfer_player_relations(xfer, &mut p.relations)?;
    xfer_team_relations(xfer, &mut p.team_relations, teams)?;

    xfer.xfer_bool(&mut p.can_build_units)?;
    xfer.xfer_bool(&mut p.can_build_base)?;
    xfer.xfer_bool(&mut p.observer)?;
    if v >= 2 {
        xfer.xfer_real(&mut p.skill_points_modifier)?;
    } else {
        p.skill_points_modifier = 1.0;
    }
    if v >= 3 {
        xfer.xfer_bool(&mut p.list_in_score_screen)?;
    } else {
        p.list_in_score_screen = true;
    }

    // `m_attackedBy`: `MAX_PLAYER_COUNT` bools.
    for player in 0..MAX_PLAYER_COUNT {
        let mut attacked = p.attacked_by.contains(&player);
        xfer.xfer_bool(&mut attacked)?;
        if !save {
            if attacked {
                p.attacked_by.insert(player);
            } else {
                p.attacked_by.remove(&player);
            }
        }
    }
    xfer.xfer_real(&mut p.cash_bounty_percent)?;

    xfer_score_keeper(xfer, &mut p.money_earned, &mut p.score_keeper, things)?;

    // The kind-of production cost changes (`Player.cpp:4352-4416`).
    let count = xfer_count(xfer, p.kind_of_production_cost_changes.len())?;
    if save {
        for change in &mut p.kind_of_production_cost_changes {
            xfer_bit_names(xfer, &mut change.kind_of, &KIND_OF_NAMES)?;
            xfer.xfer_real(&mut change.percent)?;
            xfer.xfer_unsigned_int(&mut change.ref_count)?;
        }
    } else {
        p.kind_of_production_cost_changes.clear();
        for _ in 0..count {
            let mut change = KindOfProductionCostChange {
                kind_of: 0,
                percent: 0.0,
                ref_count: 0,
            };
            xfer_bit_names(xfer, &mut change.kind_of, &KIND_OF_NAMES)?;
            xfer.xfer_real(&mut change.percent)?;
            xfer.xfer_unsigned_int(&mut change.ref_count)?;
            p.kind_of_production_cost_changes.push(change);
        }
    }

    // The special power ready timers, from version 4: each template's
    // `m_id` and the ready frame (`Player.cpp:4421-4465`). The port keys
    // a timer by its template's name.
    if v >= 4 {
        let count = xfer_count(xfer, p.special_power_ready_timers.len())?;
        if save {
            for (name, frame) in &mut p.special_power_ready_timers {
                let mut id = special_powers
                    .find(name)
                    .ok_or_else(|| {
                        invalid(format!(
                            "a ready timer for no special power '{}'",
                            String::from_utf8_lossy(name)
                        ))
                    })?
                    .id;
                xfer.xfer_unsigned_int(&mut id)?;
                xfer.xfer_unsigned_int(frame)?;
            }
        } else {
            p.special_power_ready_timers.clear();
            for _ in 0..count {
                let mut id = 0;
                let mut frame = 0;
                xfer.xfer_unsigned_int(&mut id)?;
                xfer.xfer_unsigned_int(&mut frame)?;
                let power = special_powers
                    .find_by_id(id)
                    .ok_or_else(|| invalid(format!("no special power with ID {id}")))?;
                p.special_power_ready_timers
                    .push((power.name.clone(), frame));
            }
        }
    } else {
        p.special_power_ready_timers.clear();
    }

    // The hotkey squads and the current selection, which the port keeps on
    // the object list (`Player.cpp:4472-4510`), each `Squad::xfer`
    // version 1 (`Squad.cpp:208-263`). Retail always has a current
    // selection, so it is always present.
    let mut squads = NUM_HOTKEY_SQUADS as u16;
    xfer.xfer_unsigned_short(&mut squads)?;
    if usize::from(squads) != NUM_HOTKEY_SQUADS {
        return Err(invalid(
            "Player::xfer - size of m_squadCount array has changed",
        ));
    }
    for hotkey in 0..NUM_HOTKEY_SQUADS {
        let squad = list
            .selections
            .hotkey_mut(index, hotkey)
            .ok_or_else(|| invalid("a player without squads"))?;
        xfer_squad(xfer, squad)?;
    }
    let mut selection_present = true;
    xfer.xfer_bool(&mut selection_present)?;
    if selection_present {
        let squad = list
            .selections
            .current_mut(index)
            .ok_or_else(|| invalid("a player without a selection"))?;
        xfer_squad(xfer, squad)?;
    } else if let Some(squad) = list.selections.current_mut(index) {
        squad.clear();
    }

    // The battle plan bonuses (`Player.cpp:4512-4537`).
    let mut has_bonuses = p.battle_plan_bonuses.is_some();
    xfer.xfer_bool(&mut has_bonuses)?;
    if !save {
        p.battle_plan_bonuses = has_bonuses.then(BattlePlanBonuses::default);
    }
    if let Some(bonus) = p.battle_plan_bonuses.as_mut() {
        xfer.xfer_real(&mut bonus.armor_scalar)?;
        xfer.xfer_real(&mut bonus.sight_range_scalar)?;
        xfer.xfer_int(&mut bonus.bombardment)?;
        xfer.xfer_int(&mut bonus.hold_the_line)?;
        xfer.xfer_int(&mut bonus.search_and_destroy)?;
        xfer_bit_names(xfer, &mut bonus.valid_kind_of, &KIND_OF_NAMES)?;
        xfer_bit_names(xfer, &mut bonus.invalid_kind_of, &KIND_OF_NAMES)?;
    }
    xfer.xfer_int(&mut p.bombard_battle_plans)?;
    xfer.xfer_int(&mut p.hold_the_line_battle_plans)?;
    xfer.xfer_int(&mut p.search_and_destroy_battle_plans)?;
    if v >= 6 {
        xfer.xfer_bool(&mut p.units_should_hunt)?;
    } else {
        p.units_should_hunt = false;
    }
    if !save {
        // Retail loads a save into a new game: `startNewGame` runs
        // `PlayerList::newGame` (`GameLogic.cpp:1492`) for a load too, so
        // `Player::init` resets the academy stats, and `Player::xfer`
        // never saves them. The port's load is in place, so it resets
        // them here.
        p.academy = crate::academy::AcademyStats::new(&p.base_side);
    }
    Ok(tunnel)
}

/// `Squad::xfer` version 1: the object IDs in order.
fn xfer_squad(
    xfer: &mut dyn Xfer,
    squad: &mut crate::dispatch::selection::Squad,
) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count(xfer, squad.len())?;
    if saving(xfer) {
        for &id in squad.ids() {
            let mut id = id;
            xfer.xfer_object_id(&mut id)?;
        }
    } else {
        squad.clear();
        for _ in 0..count {
            let mut id = INVALID_ID;
            xfer.xfer_object_id(&mut id)?;
            squad.add_object_id(id);
        }
    }
    Ok(())
}

/// `TeamRelationMap::xfer` version 1 (`Team.cpp:95-150`): each team's
/// `TeamID` and the relationship, in the port's ascending team order.
/// A loaded ID that names no team is dropped, as
/// [`TeamFactory::xfer`]'s own team relations are.
fn xfer_team_relations(
    xfer: &mut dyn Xfer,
    relations: &mut BTreeMap<usize, crate::player::Relationship>,
    teams: &TeamFactory,
) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count(xfer, relations.len())?;
    if saving(xfer) {
        for (&team, &relationship) in relations.iter() {
            let mut id = teams
                .teams
                .get(team)
                .ok_or_else(|| invalid(format!("team relation index {team}")))?
                .id;
            xfer.xfer_unsigned_int(&mut id)?;
            let mut value = crate::team::relationship_value(relationship);
            xfer.xfer_int(&mut value)?;
        }
    } else {
        relations.clear();
        for _ in 0..count {
            let mut id = 0;
            xfer.xfer_unsigned_int(&mut id)?;
            let mut value = 0;
            xfer.xfer_int(&mut value)?;
            let relationship = crate::team::relationship_from_value(value)?;
            if let Some(team) = teams.find_team_by_id(id) {
                relations.insert(team, relationship);
            }
        }
    }
    Ok(())
}

/// `BuildListInfo::xfer` version 2 (`SidesList.cpp:1022-1057`).
/// `m_rallyPointOffset` and `m_resourceGatherers` are not the port's: they
/// are written as the constructor leaves them (`SidesList.cpp:910-944`)
/// and a load ignores them.
fn xfer_build_list_info(xfer: &mut dyn Xfer, info: &mut BuildListInfo) -> io::Result<()> {
    let v = version(xfer, 2)?;
    xfer.xfer_ascii_string(&mut info.building_name)?;
    xfer.xfer_ascii_string(&mut info.template_name)?;
    let [x, y, z] = info.location;
    let mut location = Coord3D { x, y, z };
    xfer.xfer_coord3d(&mut location)?;
    info.location = [location.x, location.y, location.z];
    let mut rally_point_offset = Coord2D { x: 0.0, y: 0.0 };
    xfer.xfer_coord2d(&mut rally_point_offset)?;
    xfer.xfer_real(&mut info.angle)?;
    xfer.xfer_bool(&mut info.is_initially_built)?;
    let mut rebuilds = info.num_rebuilds as u32;
    xfer.xfer_unsigned_int(&mut rebuilds)?;
    info.num_rebuilds = rebuilds as i32;
    xfer.xfer_ascii_string(&mut info.script)?;
    xfer.xfer_int(&mut info.health)?;
    xfer.xfer_bool(&mut info.whiner)?;
    xfer.xfer_bool(&mut info.unsellable)?;
    xfer.xfer_bool(&mut info.repairable)?;
    xfer.xfer_bool(&mut info.automatically_build)?;
    xfer.xfer_object_id(&mut info.object_id)?;
    xfer.xfer_unsigned_int(&mut info.object_timestamp)?;
    xfer.xfer_bool(&mut info.under_construction)?;
    for _ in 0..MAX_RESOURCE_GATHERERS {
        let mut gatherer = INVALID_ID;
        xfer.xfer_object_id(&mut gatherer)?;
    }
    xfer.xfer_bool(&mut info.is_supply_building)?;
    xfer.xfer_int(&mut info.desired_gatherers)?;
    xfer.xfer_bool(&mut info.priority_build)?;
    if v >= 2 {
        xfer.xfer_int(&mut info.current_gatherers)?;
    }
    Ok(())
}

/// `ScoreKeeper::xferObjectCountMap` version 1 (`ScoreKeeper.cpp:409-484`):
/// each template's name and count. Retail's map is keyed by template
/// pointer; the port's by template index, in ascending order.
fn xfer_object_count_map(
    xfer: &mut dyn Xfer,
    map: &mut BTreeMap<usize, i32>,
    things: &ThingFactory,
) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count(xfer, map.len())?;
    if saving(xfer) {
        for (&template, &count) in map.iter() {
            let mut name = thing_name(things, template)?;
            xfer.xfer_ascii_string(&mut name)?;
            let mut count = count;
            xfer.xfer_int(&mut count)?;
        }
    } else {
        map.clear();
        for _ in 0..count {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            let template = thing_by_name(things, &name)?;
            let mut count = 0;
            xfer.xfer_int(&mut count)?;
            map.insert(template, count);
        }
    }
    Ok(())
}

/// `ScoreKeeper::xfer` version 1 (`ScoreKeeper.cpp:489-560`).
/// `m_totalMoneyEarned` is the player's [`Player::money_earned`].
/// `m_currentScore` is only `calculateScore`'s cache for the score screen,
/// which the logic never runs: it is written as `reset` leaves it, 0, and
/// a load ignores it.
fn xfer_score_keeper(
    xfer: &mut dyn Xfer,
    money_earned: &mut i32,
    score: &mut ScoreKeeper,
    things: &ThingFactory,
) -> io::Result<()> {
    version(xfer, 1)?;
    xfer.xfer_int(money_earned)?;
    xfer.xfer_int(&mut score.total_money_spent)?;
    for v in &mut score.total_units_destroyed {
        xfer.xfer_int(v)?;
    }
    xfer.xfer_int(&mut score.total_units_built)?;
    xfer.xfer_int(&mut score.total_units_lost)?;
    for v in &mut score.total_buildings_destroyed {
        xfer.xfer_int(v)?;
    }
    xfer.xfer_int(&mut score.total_buildings_built)?;
    xfer.xfer_int(&mut score.total_buildings_lost)?;
    xfer.xfer_int(&mut score.total_tech_buildings_captured)?;
    xfer.xfer_int(&mut score.total_faction_buildings_captured)?;
    let mut current_score = 0;
    xfer.xfer_int(&mut current_score)?;
    xfer_index(xfer, &mut score.my_player_index)?;
    xfer_object_count_map(xfer, &mut score.objects_built, things)?;
    let mut destroyed = MAX_PLAYER_COUNT as u16;
    xfer.xfer_unsigned_short(&mut destroyed)?;
    if usize::from(destroyed) != MAX_PLAYER_COUNT {
        return Err(invalid(
            "ScoreKeeper::xfer - size of objects destroyed array has changed",
        ));
    }
    for map in &mut score.objects_destroyed {
        xfer_object_count_map(xfer, map, things)?;
    }
    xfer_object_count_map(xfer, &mut score.objects_lost, things)?;
    xfer_object_count_map(xfer, &mut score.objects_captured, things)
}

/// `AISkirmishPlayer::xfer` version 1 (`AISkirmishPlayer.cpp:1194-1229`)
/// around `AIPlayer::xfer`, or `AIPlayer::xfer` alone for a campaign AI.
fn xfer_ai_player(
    xfer: &mut dyn Xfer,
    ai: &mut AiPlayer,
    player: usize,
    things: &ThingFactory,
    teams: &TeamFactory,
    ai_data: &iron_dunes_data::ai_data::AiData,
) -> io::Result<()> {
    let skirmish = ai.kind == AiKind::Skirmish;
    if skirmish {
        version(xfer, 1)?;
    }
    xfer_ai_player_base(xfer, ai, player, things, teams, ai_data)?;
    if skirmish {
        xfer.xfer_int(&mut ai.cur_front_base_defense)?;
        xfer.xfer_int(&mut ai.cur_flank_base_defense)?;
        xfer.xfer_real(&mut ai.cur_front_left_defense_angle)?;
        xfer.xfer_real(&mut ai.cur_front_right_defense_angle)?;
        xfer.xfer_real(&mut ai.cur_left_flank_left_defense_angle)?;
        xfer.xfer_real(&mut ai.cur_left_flank_right_defense_angle)?;
        xfer.xfer_real(&mut ai.cur_right_flank_left_defense_angle)?;
        xfer.xfer_real(&mut ai.cur_right_flank_right_defense_angle)?;
    }
    Ok(())
}

/// One of the AI's team queues, each `TeamInQueue::xfer`.
fn xfer_team_queue(
    xfer: &mut dyn Xfer,
    queue: &mut Vec<TeamInQueue>,
    things: &ThingFactory,
    teams: &TeamFactory,
) -> io::Result<()> {
    let count = xfer_count(xfer, queue.len())?;
    if saving(xfer) {
        for entry in queue.iter_mut() {
            xfer_team_in_queue(xfer, entry, things, teams)?;
        }
    } else {
        // Retail prepends each and reverses the list after, which leaves
        // the saved order.
        let mut loaded = Vec::with_capacity(count);
        for _ in 0..count {
            let mut entry = TeamInQueue::default();
            xfer_team_in_queue(xfer, &mut entry, things, teams)?;
            loaded.push(entry);
        }
        *queue = loaded;
    }
    Ok(())
}

/// `AIPlayer::xfer` version 1 (`AIPlayer.cpp:3302-3467`).
///
/// - `m_teamSeconds` is AIData's until a script sets it; the port's
///   `None` is written as that value and its own block says which.
/// - `m_frameLastBuildingBuilt` is not the port's: it is written as the
///   constructor sets it, the new game's frame 0, and a load ignores it.
/// - `m_baseCenter` is written with retail's `z`, which only `zero()` sets.
/// - `m_structuresToRepair` keeps stale IDs past `m_structuresInQueue` in
///   retail; the port keeps only the queued ones and pads with
///   `INVALID_ID`.
fn xfer_ai_player_base(
    xfer: &mut dyn Xfer,
    ai: &mut AiPlayer,
    player: usize,
    things: &ThingFactory,
    teams: &TeamFactory,
    ai_data: &iron_dunes_data::ai_data::AiData,
) -> io::Result<()> {
    version(xfer, 1)?;
    xfer_team_queue(xfer, &mut ai.team_build_queue, things, teams)?;
    xfer_team_queue(xfer, &mut ai.team_ready_queue, things, teams)?;
    let mut index = i32::try_from(player).map_err(|_| invalid("player index"))?;
    xfer.xfer_int(&mut index)?;
    if index != player as i32 {
        return Err(invalid("AIPlayer::xfer - player index mismatch"));
    }
    xfer.xfer_bool(&mut ai.ready_to_build_team)?;
    xfer.xfer_bool(&mut ai.ready_to_build_structure)?;
    xfer.xfer_int(&mut ai.team_timer)?;
    xfer.xfer_int(&mut ai.structure_timer)?;
    xfer.xfer_int(&mut ai.build_delay)?;
    xfer.xfer_int(&mut ai.team_delay)?;
    let mut team_seconds = ai.team_seconds.unwrap_or(ai_data.team_seconds as i32);
    xfer.xfer_int(&mut team_seconds)?;
    if !saving(xfer) {
        ai.team_seconds = Some(team_seconds);
    }
    xfer.xfer_object_id(&mut ai.cur_warehouse_id)?;
    let mut frame_last_building_built = 0;
    xfer.xfer_int(&mut frame_last_building_built)?;
    xfer.xfer_int(&mut ai.difficulty)?;
    let mut selector = match ai.skillset_selector {
        Some(s) => i32::try_from(s).map_err(|_| invalid("skillset selector"))?,
        None => INVALID_SKILLSET_SELECTION,
    };
    xfer.xfer_int(&mut selector)?;
    ai.skillset_selector = usize::try_from(selector).ok();
    let mut center = Coord3D {
        x: ai.base_center[0],
        y: ai.base_center[1],
        z: 0.0,
    };
    xfer.xfer_coord3d(&mut center)?;
    ai.base_center = [center.x, center.y];
    xfer.xfer_bool(&mut ai.base_center_set)?;
    xfer.xfer_real(&mut ai.base_radius)?;
    let mut repair = [INVALID_ID; MAX_STRUCTURES_TO_REPAIR];
    for (slot, &id) in repair.iter_mut().zip(&ai.structures_to_repair) {
        *slot = id;
    }
    for id in &mut repair {
        xfer.xfer_object_id(id)?;
    }
    xfer.xfer_object_id(&mut ai.repair_dozer)?;
    let mut in_queue = i32::try_from(ai.structures_to_repair.len())
        .map_err(|_| invalid("structures to repair"))?;
    xfer.xfer_int(&mut in_queue)?;
    if !saving(xfer) {
        let n = usize::try_from(in_queue)
            .ok()
            .filter(|&n| n <= MAX_STRUCTURES_TO_REPAIR)
            .ok_or_else(|| invalid(format!("{in_queue} structures to repair")))?;
        ai.structures_to_repair = repair[..n].to_vec();
    }
    xfer.xfer_bool(&mut ai.dozer_queued_for_repair)?;
    xfer.xfer_bool(&mut ai.dozer_is_repairing)?;
    xfer.xfer_int(&mut ai.bridge_timer)
}

/// `TeamInQueue::xfer` version 1 (`AIPlayer.cpp:3606-3688`).
/// `m_sentToStartLocation` is only set as an entry leaves the ready queue
/// (`AIPlayer.cpp:2788-2823`) and nothing calls `stopQueueing`, so both
/// are false for any queued entry; the port writes them so and a load
/// ignores them.
fn xfer_team_in_queue(
    xfer: &mut dyn Xfer,
    entry: &mut TeamInQueue,
    things: &ThingFactory,
    teams: &TeamFactory,
) -> io::Result<()> {
    version(xfer, 1)?;
    let count = xfer_count(xfer, entry.work_orders.len())?;
    if saving(xfer) {
        for order in &mut entry.work_orders {
            xfer_work_order(xfer, order, things)?;
        }
    } else {
        entry.work_orders.clear();
        for _ in 0..count {
            let mut order = WorkOrder::default();
            xfer_work_order(xfer, &mut order, things)?;
            entry.work_orders.push(order);
        }
    }
    xfer.xfer_bool(&mut entry.priority_build)?;
    let mut team_id = if saving(xfer) {
        teams
            .teams
            .get(entry.team)
            .ok_or_else(|| invalid(format!("a queued team index {}", entry.team)))?
            .id
    } else {
        TEAM_ID_INVALID
    };
    xfer.xfer_unsigned_int(&mut team_id)?;
    if !saving(xfer) {
        entry.team = teams
            .find_team_by_id(team_id)
            .ok_or_else(|| invalid(format!("a queued team ID {team_id} names no team")))?;
    }
    let mut frame_started = entry.frame_started as i32;
    xfer.xfer_int(&mut frame_started)?;
    entry.frame_started = frame_started as u32;
    let mut sent_to_start_location = false;
    xfer.xfer_bool(&mut sent_to_start_location)?;
    let mut stop_queueing = false;
    xfer.xfer_bool(&mut stop_queueing)?;
    xfer.xfer_bool(&mut entry.reinforcement)?;
    xfer.xfer_object_id(&mut entry.reinforcement_id)
}

/// `WorkOrder::xfer` version 1 (`AIPlayer.cpp:3741-3770`).
fn xfer_work_order(
    xfer: &mut dyn Xfer,
    order: &mut WorkOrder,
    things: &ThingFactory,
) -> io::Result<()> {
    version(xfer, 1)?;
    let mut name = if saving(xfer) {
        thing_name(things, order.thing)?
    } else {
        Vec::new()
    };
    xfer.xfer_ascii_string(&mut name)?;
    if !saving(xfer) {
        order.thing = thing_by_name(things, &name)?;
    }
    xfer.xfer_object_id(&mut order.factory)?;
    xfer.xfer_int(&mut order.num_completed)?;
    xfer.xfer_int(&mut order.num_required)?;
    xfer.xfer_bool(&mut order.required)?;
    xfer.xfer_bool(&mut order.is_resource_gatherer)
}

/// An `Option<usize>` as a flag and an `UnsignedInt`.
fn xfer_option_index(xfer: &mut dyn Xfer, value: &mut Option<usize>) -> io::Result<()> {
    let mut present = value.is_some();
    xfer.xfer_bool(&mut present)?;
    let mut index = u32::try_from(value.unwrap_or(0)).map_err(|_| invalid("an index"))?;
    xfer.xfer_unsigned_int(&mut index)?;
    *value = present.then_some(index as usize);
    Ok(())
}

/// What the port keeps of the players that retail's layouts do not carry,
/// version 1, for `CHUNK_IronDunesPlayers`:
/// - `VictoryConditions`' single-alliance flag, end frame, defeated
///   players and local-player-defeated flag, which retail does not save;
/// - for each player in use: `m_attackedFrame`, the AI's current enemy,
///   the logical retaliation mode, the AI's supply-source attack check
///   frame and attacked supply center, `Energy`'s production and
///   consumption (which retail rebuilds as the buildings load), the
///   handicap, the tunnel tracker's nemesis and its timestamp (or, for a
///   player without one, which retail gives no resource gathering
///   manager, the supply warehouses and centers), and for an
///   AI whether a script set its team seconds, the skirmish AI's
///   `m_frameToCheckEnemy` and the repair dozer's origin.
pub fn xfer_player_extras(xfer: &mut dyn Xfer, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    version(xfer, 1)?;
    let players = &mut *ctx.players;
    xfer.xfer_bool(&mut players.single_alliance_remaining)?;
    xfer.xfer_unsigned_int(&mut players.end_frame)?;
    for defeated in &mut players.is_defeated {
        xfer.xfer_bool(defeated)?;
    }
    xfer.xfer_bool(&mut players.local_player_defeated)?;
    let mut count = u32::try_from(players.player_count).map_err(|_| invalid("players"))?;
    xfer.xfer_unsigned_int(&mut count)?;
    if count as usize != players.player_count {
        return Err(invalid("the players' extras are not the game's players"));
    }
    for p in players.players.iter_mut().take(players.player_count) {
        xfer_one_player_extras(xfer, p)?;
    }
    Ok(())
}

fn xfer_one_player_extras(xfer: &mut dyn Xfer, p: &mut Player) -> io::Result<()> {
    xfer.xfer_unsigned_int(&mut p.attacked_frame)?;
    xfer_option_index(xfer, &mut p.current_enemy)?;
    xfer.xfer_bool(&mut p.retaliation_mode_enabled)?;
    xfer.xfer_unsigned_int(&mut p.supply_source_attack_check_frame)?;
    xfer.xfer_object_id(&mut p.attacked_supply_center)?;
    xfer.xfer_int(&mut p.energy_production)?;
    xfer.xfer_int(&mut p.energy_consumption)?;
    for row in &mut p.handicap {
        for value in row {
            xfer.xfer_real(value)?;
        }
    }
    let mut has_tunnel = p.tunnel_system.is_some();
    xfer.xfer_bool(&mut has_tunnel)?;
    if has_tunnel != p.tunnel_system.is_some() {
        return Err(invalid("a tunnel tracker present/missing mismatch"));
    }
    if !has_tunnel {
        // A player `initFromDict` did not make (the neutral one) has no
        // `ResourceGatheringManager` in retail, but the port registers
        // supply sources with every player.
        if xfer.mode() == XferMode::Load {
            p.supply_warehouses.clear();
            p.supply_centers.clear();
        }
        xfer.xfer_stl_object_id_list(&mut p.supply_warehouses)?;
        xfer.xfer_stl_object_id_list(&mut p.supply_centers)?;
    }
    if let Some(tracker) = p.tunnel_system.as_mut() {
        xfer.xfer_unsigned_int(&mut tracker.cur_nemesis)?;
        xfer.xfer_unsigned_int(&mut tracker.nemesis_timestamp)?;
    }
    let mut has_ai = p.ai.is_some();
    xfer.xfer_bool(&mut has_ai)?;
    if has_ai != p.ai.is_some() {
        return Err(invalid("an AI present/missing mismatch"));
    }
    if let Some(ai) = p.ai.as_mut() {
        let mut script_set = ai.team_seconds.is_some();
        xfer.xfer_bool(&mut script_set)?;
        if !script_set {
            ai.team_seconds = None;
        }
        xfer.xfer_unsigned_int(&mut ai.frame_to_check_enemy)?;
        let [x, y, z] = ai.repair_dozer_origin;
        let mut origin = Coord3D { x, y, z };
        xfer.xfer_coord3d(&mut origin)?;
        ai.repair_dozer_origin = [origin.x, origin.y, origin.z];
    }
    Ok(())
}

#[cfg(test)]
mod tests;
