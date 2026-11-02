// Based on EA's Object.cpp, Player.cpp and the modules' onCapture; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Object::setTeam`: an object leaves one team for another, its player's
//! power and the modules that care following. The score keeper, the radar,
//! the indicator color and the idle worker button are the client's. The
//! original's retail form is taken where it differs (`RETAIL_COMPATIBLE_CRC`).
use crate::body::wake_module;
use crate::energy::adjust_power_for_player;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::handle_partition_cell_maintenance;
use crate::properties::{set_script_status, OBJECT_STATUS_SCRIPT_UNSELLABLE};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::ModuleData;
use std::io;

fn not_ported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what} is not ported"))
}

/// `Object::defect` with no detection time, for a cave: nothing contained,
/// under construction or sold defects, nor to its own default team. It goes
/// idle on its new team, with the mines it owns. Its production and parked
/// units would go with it, which is not ported.
pub(crate) fn defect(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    team: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.contained_by.is_some() {
        return Ok(());
    }
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].default_team == Some(team)
        || o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | crate::death::status_bit("SOLD")) != 0
    {
        return Ok(());
    }
    for module in 0..o.modules.len() {
        if matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::ProductionUpdate(_) | ModuleData::ParkingPlaceBehavior(_))
        ) {
            return Err(not_ported("defecting with production or parked units"));
        }
    }
    set_team(list, ctx, object, team)?;
    handle_partition_cell_maintenance(list, ctx, object);
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, crate::module::CommandSource::Ai)?;
    }
    // The mines this structure owns, the hard way.
    let id = list.objects[object].id;
    for mine in 0..list.objects.len() {
        let thing = &ctx.things.templates[list.objects[mine].template];
        if crate::game_logic::is_kind_of(thing, "MINE") && list.objects[mine].producer == id {
            set_team(list, ctx, mine, team)?;
        }
    }
    Ok(())
}

/// `Object::setTeam`.
pub fn set_team(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    team: usize,
) -> io::Result<()> {
    let old_team = list.objects[object].team;
    if old_team == team {
        return Ok(());
    }
    let old_owner = controlling_player(list, ctx, object);
    ctx.teams.teams[old_team].members.retain(|&o| o != object);
    becoming_team_member(list, ctx, object, old_owner, false);
    list.objects[object].team = team;
    let new_owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    ctx.teams.teams[team].members.insert(0, object);
    becoming_team_member(list, ctx, object, new_owner, true);
    // The attitude and attack priority of its new team.
    let attack_info = crate::script_engine::team_attack_info(list, ctx, team);
    let attitude = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .initial_team_attitude;
    if let Some(ai) =
        list.objects[object]
            .modules
            .iter_mut()
            .rev()
            .find_map(|m| match &mut m.state {
                ModuleState::Ai(ai) => Some(ai),
                _ => None,
            })
    {
        ai.attitude = attitude;
        if attack_info.is_some() {
            ai.attack_info = attack_info;
        }
    }
    on_capture(list, ctx, object, old_owner, new_owner)
}

/// `Player::becomingTeamMember`: the power of what is finished, and the
/// capture bonus for a player other than the neutral one, who deposits it.
fn becoming_team_member(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    player: usize,
    joining: bool,
) {
    if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
        adjust_power_for_player(list, ctx, object, player, joining);
    }
    if player != 0 && joining {
        for module in 0..list.objects[object].modules.len() {
            if let Some(ModuleData::AutoDepositUpdate(d)) = module_data(list, ctx, object, module) {
                crate::deposit::award_initial_capture_bonus(list, ctx, object, module, player, d);
            }
        }
    }
}

/// `Object::onCapture`.
fn on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    old_owner: usize,
    new_owner: usize,
) -> io::Result<()> {
    if old_owner != new_owner {
        crate::ai_player::ai_idle(list, ctx, object)?;
    }
    for module in 0..list.objects[object].modules.len() {
        let upgraded = list.objects[object].modules[module]
            .upgrade
            .as_ref()
            .is_some_and(|u| u.executed);
        let disabled = list.objects[object].disabled_mask != 0;
        match module_data(list, ctx, object, module) {
            Some(ModuleData::TechBuildingBehavior(_)) => {
                wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
            }
            Some(ModuleData::PropagandaTowerBehavior(d)) => {
                crate::propaganda::on_capture(list, ctx, object, module, d, new_owner)?;
            }
            Some(ModuleData::CostModifierUpgrade(d)) if upgraded => {
                ctx.players.players[old_owner]
                    .remove_kind_of_production_cost_change(d.kind_of, d.percentage);
                ctx.players.players[new_owner]
                    .add_kind_of_production_cost_change(d.kind_of, d.percentage);
            }
            Some(ModuleData::RadarUpgrade(d)) if upgraded && !disabled => {
                ctx.players.players[old_owner].remove_radar(d.is_disable_proof);
                ctx.players.players[new_owner].add_radar(d.is_disable_proof);
            }
            Some(ModuleData::OverchargeBehavior(_)) => {
                return Err(not_ported("capturing an overcharge behavior"));
            }
            Some(ModuleData::SpyVisionUpdate(_)) => {
                return Err(not_ported("capturing a spy vision"));
            }
            Some(ModuleData::TunnelContain(_)) => {
                return Err(not_ported("capturing a tunnel"));
            }
            // HelixContain::onCapture only changes its portable structure's
            // team, of which there is none yet: its riders stay.
            // OverlordContain::onCapture: its first rider goes with it, and
            // that rider's own capture kicks out those it carries.
            Some(ModuleData::OverlordContain(_)) => {
                let rider = match &list.objects[object].modules[module].state {
                    ModuleState::Overlord(contain) => contain.contained.first().copied(),
                    _ => None,
                };
                if let Some(rider) = rider {
                    let team = ctx.players.players[new_owner].default_team.ok_or_else(|| {
                        not_ported("capturing a carrier for a player with no team")
                    })?;
                    set_team(list, ctx, rider, team)?;
                }
            }
            Some(ModuleData::TransportContain(_) | ModuleData::RiderChangeContain(_))
                if old_owner != new_owner
                    && crate::contain::contain_count(list, ctx, object) > 0 =>
            {
                return Err(not_ported("capturing a transport with its passengers"));
            }
            _ => {}
        }
    }
    // A power plant's upgrade gives no bonus yet, so has none to move.
    handle_partition_cell_maintenance(list, ctx, object);
    set_script_status(list, object, OBJECT_STATUS_SCRIPT_UNSELLABLE, false, ctx);
    let thing = &ctx.things.templates[list.objects[object].template];
    let skirmish = ctx.players.players[new_owner]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == crate::player::AiKind::Skirmish);
    if old_owner != new_owner && skirmish && crate::body::is_faction_structure(thing) {
        return Err(not_ported(
            "a skirmish computer selling a captured building",
        ));
    }
    Ok(())
}
