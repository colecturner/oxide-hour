// Based on EA's Object.cpp, Player.cpp and the modules' onCapture; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Object::setTeam`: an object leaves one team for another, its player's
//! power and the modules that care following, and `Object::defect`, which
//! does the same for a captured object after cancelling its production,
//! ejecting what it carried, defecting what it parked and taking its mines.
//! The score keeper, the radar, the indicator color, the selection flash and
//! the idle worker button are the client's. The original's retail form is
//! taken where it differs (`RETAIL_COMPATIBLE_CRC`).
use crate::energy::adjust_power_for_player;
use crate::module::ModuleState;
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::handle_partition_cell_maintenance;
use crate::properties::{set_script_status, OBJECT_STATUS_SCRIPT_UNSELLABLE};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::ModuleData;
use std::io;

/// `Object::UNDETECTED_DEFECTOR`, one of the object's private status bits,
/// which does not have an `OBJECT_STATUS_NAMES` entry. A defector is treated
/// as neutral by its own AI and as an ally by everyone else until its
/// detection time runs out or it fires, which gives it away.
pub const UNDETECTED_DEFECTOR: u128 = 1 << 126;

fn not_ported(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, format!("{what} is not ported"))
}

/// Whether the object still carries the private `UNDETECTED_DEFECTOR` bit.
pub fn is_undetected_defector(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & UNDETECTED_DEFECTOR != 0
}

/// `Object::friend_setUndetectedDefector(FALSE)`: a defector that fires (or
/// is about to) gives itself away without waiting for its timer. The timer
/// itself keeps running and clears it again, as the helper's update would.
pub(crate) fn clear_undetected_defector(list: &mut ObjectList, object: usize) {
    list.objects[object].status &= !UNDETECTED_DEFECTOR;
}

/// `ObjectDefectionHelper::update`, for every object with a timer: at its
/// end frame the private `UNDETECTED_DEFECTOR` status goes. The helper
/// lives on the object, not on whatever made it defect, so this runs for
/// as long as the object does. It is a Normal-phase module, so it runs
/// after the Initial-phase AI of the same frame.
pub(crate) fn update_defections(list: &mut ObjectList, now: u32) {
    for object in &mut list.objects {
        if object.defection_detection_end != 0 && now >= object.defection_detection_end {
            object.status &= !UNDETECTED_DEFECTOR;
            object.defection_detection_end = 0;
        }
    }
}

/// `Object::defect` with no detection time, for a cave: nothing contained,
/// under construction or sold defects, nor to its own default team. It goes
/// idle on its new team, ejecting its riders, defecting what it parked and
/// taking the mines it owns. Caves and tunnels keep their riders
/// (`isKickOutOnCapture` is false for them).
pub(crate) fn defect(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    team: usize,
) -> io::Result<()> {
    defect_with_detection(list, ctx, object, team, 0)
}

/// `Object::defect`. The detection time is the `ObjectDefectionHelper`'s
/// timer; while it runs the defector is `UNDETECTED_DEFECTOR`, and
/// [`update_defections`] clears it when it ends, as the helper's update
/// does. It does nothing when the object refuses to defect.
pub(crate) fn defect_with_detection(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    team: usize,
    detection_time: u32,
) -> io::Result<()> {
    if list.objects[object].contained_by.is_some() {
        return Ok(());
    }
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].default_team == Some(team)
        || list.objects[object].status
            & (OBJECT_STATUS_UNDER_CONSTRUCTION | crate::death::status_bit("SOLD"))
            != 0
    {
        return Ok(());
    }

    // Before the switch: the original cancels and refunds everything this
    // object was making, then puts it on the radar, which is the client's.
    if let Some(module) = crate::production::production_module(list, ctx, object) {
        crate::production::cancel_and_refund_all_production(list, ctx, object, module);
    }

    // `friend_setUndetectedDefector(detectionTime > 0)` comes before setTeam,
    // so the new owner sees the status from the moment the team changes.
    let status = list.objects[object].status;
    list.objects[object].status = if detection_time > 0 {
        status | UNDETECTED_DEFECTOR
    } else {
        status & !UNDETECTED_DEFECTOR
    };
    // `ObjectDefectionHelper::startDefectionTimer`: an absolute end frame.
    list.objects[object].defection_detection_end = if detection_time > 0 {
        ctx.frame.wrapping_add(detection_time)
    } else {
        0
    };

    // Switch.
    set_team(list, ctx, object, team)?;

    // After the switch: the AI is idled, the partition's shroud for the new
    // owner is cleared, and `isKickOutOnCapture` containers put everyone out.
    // TransportContain's own onCapture has already emptied it in setTeam.
    handle_partition_cell_maintenance(list, ctx, object);
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, crate::module::CommandSource::Ai)?;
    }
    kick_out_contained_on_capture(list, ctx, object)?;

    let id = list.objects[object].id;

    // If it has parking places, defect anything parked there.
    defect_all_parked_units(list, ctx, object, team, detection_time)?;

    // Defect any mines that are owned by this structure, right now. The
    // original's list is newest first, which is this list reversed.
    for mine in (0..list.objects.len()).rev() {
        // `TheGameLogic->getFirstObject()` walks live objects only. A
        // destroyed slot keeps its old producer and team until reused.
        if !list.is_live(mine) {
            continue;
        }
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

/// `OpenContain::removeAllContained`: remove the first rider until none is
/// left, so each removal sees the current list. `exposeStealthUnits` marks
/// a `STEALTH_GARRISON` rider detected, as `removeFromContainViaIterator`
/// does before `onRemoving` and `onRemovedFrom`. `GarrisonContain`'s own
/// override validates its rally point (not modelled) and then recalcs its
/// apparent controlling player, which `remove_from_contain` does when the
/// last rider leaves.
pub(crate) fn remove_all_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    expose_stealth_units: bool,
) -> io::Result<()> {
    let riders: Vec<usize> = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Transport(contain) => Some(contain.contained.clone()),
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            ModuleState::Overlord(contain) => Some(contain.contained.clone()),
            _ => None,
        })
        .unwrap_or_default();
    for rider in riders {
        if expose_stealth_units {
            let thing = &ctx.things.templates[list.objects[rider].template];
            if crate::game_logic::is_kind_of(thing, "STEALTH_GARRISON") {
                crate::stealth::mark_as_detected_by_ability(list, ctx, rider)?;
            }
        }
        crate::contain::remove_from_contain(list, ctx, object, rider)?;
    }
    Ok(())
}

/// The `ContainModuleInterface::isKickOutOnCapture` check: `OpenContain`
/// says yes, `CaveContain` and `TunnelContain` say no. Only the module the
/// original's `m_contain` would select is used, so this stops after the
/// first.
fn kick_out_contained_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let kick = (0..list.objects[object].modules.len()).any(|module| {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::CaveContain(_) | ModuleData::TunnelContain(_)) => false,
            _ => matches!(
                list.objects[object].modules[module].state,
                ModuleState::Transport(_) | ModuleState::Garrison(_) | ModuleState::Overlord(_)
            ),
        }
    });
    if kick {
        remove_all_contained(list, ctx, object, true)?;
    }
    Ok(())
}

/// `ParkingPlaceBehavior`'s module on the object, if it has one.
fn parking_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::ParkingPlaceBehavior(_))
        )
    })
}

/// `ParkingPlaceBehavior::defectAllParkedUnits`: a parked unit on the
/// ground defects; one above the terrain and not taking off or landing
/// instead loses its space, and its producer if this object was it, when
/// the controlling player changes. The parked units keep this object's
/// detection time.
fn defect_all_parked_units(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    team: usize,
    detection_time: u32,
) -> io::Result<()> {
    let Some(module) = parking_module(list, ctx, object) else {
        return Ok(());
    };
    crate::parking_place::build_info(list, ctx, object, module)?;
    crate::parking_place::purge_dead(list, ctx, object, module)?;
    let parked: Vec<ObjectId> = match &list.objects[object].modules[module].state {
        ModuleState::ParkingPlace(state) => state
            .spaces
            .iter()
            .map(|space| space.object_in_space)
            .collect(),
        _ => Vec::new(),
    };
    let new_owner = team_owner(ctx, team);
    let id = list.objects[object].id;
    for parked_id in parked {
        let Some(jet) = list.find(parked_id) else {
            continue;
        };
        if list.objects[jet].effectively_dead {
            continue;
        }
        let takeoff_or_landing = crate::ai::jet::is_takeoff_or_landing_in_progress(list, jet);
        let [x, y, z] = list.objects[jet].position;
        let above_terrain = z - crate::terrain::ground_height(ctx.terrain, x, y) > 0.0;
        if above_terrain && !takeoff_or_landing {
            if new_owner != controlling_player(list, ctx, jet) {
                crate::parking_place::release_space(list, ctx, object, module, parked_id)?;
                if list.objects[jet].producer == id {
                    list.objects[jet].producer = INVALID_ID;
                }
            }
        } else {
            defect_with_detection(list, ctx, jet, team, detection_time)?;
        }
    }
    crate::parking_place::purge_dead(list, ctx, object, module)?;
    Ok(())
}

/// The controlling player of a team.
fn team_owner(ctx: &NewObjectContext<'_>, team: usize) -> usize {
    ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner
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
                crate::body::wake_module(list, ctx, object, module, UPDATE_SLEEP_NONE);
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
            // TransportContain::onCapture orders every passenger out; the
            // order itself is not modelled, so each leaves at once. The
            // defect that follows then finds the list empty.
            Some(ModuleData::TransportContain(_))
                if old_owner != new_owner
                    && crate::contain::contain_count(list, ctx, object) > 0 =>
            {
                remove_all_contained(list, ctx, object, true)?;
            }
            Some(ModuleData::RiderChangeContain(_))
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
