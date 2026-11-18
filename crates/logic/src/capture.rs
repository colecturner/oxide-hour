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
use crate::module::{Helper, ModuleKind, ModuleState};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::handle_partition_cell_maintenance;
use crate::properties::{set_script_status, OBJECT_STATUS_SCRIPT_UNSELLABLE};
use crate::update::{Phase, UpdateRef, UPDATE_SLEEP_FOREVER, UPDATE_SLEEP_NONE};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::ThingTemplate;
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
/// is about to) gives itself away without waiting for its timer. The
/// helper's next update sees the cleared status and sleeps forever. The
/// original leaves its end frame behind; zeroing it keeps the Rust field's
/// "no timer" meaning.
pub(crate) fn clear_undetected_defector(list: &mut ObjectList, object: usize) {
    let defector = &mut list.objects[object];
    defector.status &= !UNDETECTED_DEFECTOR;
    defector.defection_detection_end = 0;
}

/// The object's `ObjectDefectionHelper`, one of its helpers.
fn defection_helper(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .position(|module| module.kind == ModuleKind::Helper(Helper::Defection))
}

/// `ObjectDefectionHelper::startDefectionTimer`: the helper runs every
/// frame from the next one until its absolute end frame, in the Normal
/// phase, its flash phase restarting and `with_fx` saying whether it
/// flashes and ticks. Called with no undetected defector, it merely sleeps
/// forever, as the original does.
fn start_defection_timer(
    list: &mut ObjectList,
    object: usize,
    now: u32,
    num_frames: u32,
    with_fx: bool,
) {
    let Some(module) = defection_helper(list, object) else {
        return;
    };
    let at = UpdateRef { object, module };
    if !is_undetected_defector(list, object) {
        list.objects[object].defection_detection_end = 0;
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            at,
            now,
            UPDATE_SLEEP_FOREVER,
            Phase::Normal,
        );
        return;
    }
    let o = &mut list.objects[object];
    o.defection_detection_start = now;
    o.defection_detection_end = now.wrapping_add(num_frames);
    o.defection_flash_phase = 0.0;
    o.defection_do_fx = with_fx;
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        at,
        now,
        UPDATE_SLEEP_NONE,
        Phase::Normal,
    );
}

/// `ObjectDefectionHelper::update`: with no undetected-defector status it
/// sleeps forever; once its absolute end frame has come, or the object is
/// effectively dead or firing a weapon, it clears the status and sleeps
/// forever; otherwise it keeps the defector hidden and wakes next frame.
/// With its FX, the end dings and the flash phase's wraps tick
/// (`ObjectDefectionHelper.cpp:62-104`); the flashes are the client's. This
/// runs as a Normal-phase sleepy module, not after the whole update loop.
pub(crate) fn update_helper(list: &mut ObjectList, object: usize, now: u32) -> io::Result<u32> {
    if !is_undetected_defector(list, object) {
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    let defector = &list.objects[object];
    let id = defector.id;
    let do_fx = defector.defection_do_fx;
    if now >= defector.defection_detection_end {
        clear_undetected_defector(list, object);
        if do_fx {
            list.fx_events.push(crate::fx_events::FxEvent::Flash {
                object: id,
                colour: crate::fx_events::FlashColour::White,
            });
            list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
                field: "DefectorTimerDingSound",
                object: id,
                only_for: None,
            });
        }
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if defector.effectively_dead
        || defector.status & crate::death::status_bit("IS_FIRING_WEAPON") != 0
    {
        clear_undetected_defector(list, object);
        return Ok(UPDATE_SLEEP_FOREVER);
    }
    if do_fx {
        const DEFECTION_DETECTION_TIME_MAX: f32 = 300.0;
        let o = &mut list.objects[object];
        let last_phase = (o.defection_flash_phase as i32) & 1 != 0;
        let time_left = o.defection_detection_end.wrapping_sub(now);
        o.defection_flash_phase += 0.5 * (1.0 - time_left as f32 / DEFECTION_DETECTION_TIME_MAX);
        let this_phase = (o.defection_flash_phase as i32) & 1 != 0;
        if last_phase && !this_phase {
            list.fx_events.push(crate::fx_events::FxEvent::Flash {
                object: id,
                colour: crate::fx_events::FlashColour::Selection,
            });
            list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
                field: "DefectorTimerTickSound",
                object: id,
                only_for: None,
            });
        }
    }
    Ok(UPDATE_SLEEP_NONE)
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

/// `Object::goInvulnerable`: the object's temporary protection, which the
/// object creation list's `InvulnerableTime` asks for. It hides the object
/// from enemies exactly as an undetected defector is hidden, for the
/// requested number of frames, without changing its team. The helper's
/// Normal-phase update clears the status at the absolute end frame, as it
/// does for `Object::defect`, without the defector FX.
pub(crate) fn go_invulnerable(list: &mut ObjectList, object: usize, now: u32, time: u32) {
    let status = list.objects[object].status;
    list.objects[object].status = if time > 0 {
        status | UNDETECTED_DEFECTOR
    } else {
        status & !UNDETECTED_DEFECTOR
    };
    // `WITHOUT_DEFECTOR_FX`: no flashing, ticking or ding.
    start_defection_timer(list, object, now, time, false);
}

/// `Object::defect`. The detection time is the `ObjectDefectionHelper`'s
/// timer; while it runs the defector is `UNDETECTED_DEFECTOR`, and the
/// helper's Normal-phase update clears it when it ends. It does nothing
/// when the object refuses to defect.
pub fn defect_with_detection(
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
    // `ObjectDefectionHelper::startDefectionTimer`, whose wake frame is the
    // next frame in the Normal phase. The helper lives on the object, so it
    // keeps running after whatever made it defect is gone.
    start_defection_timer(list, object, ctx.frame, detection_time, true);

    // Switch.
    set_team(list, ctx, object, team)?;

    // After the switch: the AI is idled, the partition's shroud for the new
    // owner is cleared, and `isKickOutOnCapture` containers put everyone out.
    // TransportContain's own onCapture has already emptied it in setTeam.
    handle_partition_cell_maintenance(list, ctx, object);
    if crate::pathfind::ai_module(list, object).is_some() {
        crate::ai_player::ai_idle_from(list, ctx, object, crate::module::CommandSource::Ai)?;
    }
    // Its defect voice, then the first of the defector flashes with its tick
    // (`Object.cpp:6398-6410`).
    {
        let id = list.objects[object].id;
        let thing = &ctx.things.templates[list.objects[object].template];
        list.fx_events.object_sound(thing, "VoiceDefect", id);
        list.fx_events.push(crate::fx_events::FxEvent::Flash {
            object: id,
            colour: crate::fx_events::FlashColour::Selection,
        });
        list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
            field: "DefectorTimerTickSound",
            object: id,
            only_for: None,
        });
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
    // "In order to prevent spawning useful units for a player after he dies,
    // we just assign objects to the neutral player": a team whose controlling
    // player is not active (an observer, or dead) gives way to the neutral
    // player's default team (`Object.cpp:830-839`).
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    let team = match ctx.players.players.get(owner) {
        Some(p) if p.observer || p.is_player_dead => {
            ctx.players.players[0].default_team.unwrap_or(team)
        }
        _ => team,
    };
    let old_team = list.objects[object].team;
    if old_team == team {
        return Ok(());
    }
    let old_owner = controlling_player(list, ctx, object);
    ctx.teams.teams[old_team].members.retain(|&o| o != object);
    becoming_team_member(list, ctx, object, old_owner, false)?;
    list.objects[object].team = team;
    let new_owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    ctx.teams.teams[team].members.insert(0, object);
    becoming_team_member(list, ctx, object, new_owner, true)?;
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
) -> io::Result<()> {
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
    // `Player::becomingTeamMember`'s battle-plan branch, after the modules
    // are ready: the player gaining the object applies its current bonus,
    // and the player losing it removes them.
    if ctx.players.players[player].num_battle_plans_active() > 0 {
        let changed = if joining {
            crate::player::apply_battle_plan_bonuses_for_object(list, ctx, player, object)?
        } else {
            crate::player::remove_battle_plan_bonuses_for_object(list, ctx, player, object)?
        };
        if changed && list.objects[object].position != [0.0; 3] {
            crate::partition::handle_partition_cell_maintenance(list, ctx, object);
        }
    }
    Ok(())
}

/// `OpenContain::removeAllContained`: remove the first rider until none is
/// left, so each removal sees the current list. `exposeStealthUnits` marks
/// a `STEALTH_GARRISON` rider detected, as `removeFromContainViaIterator`
/// does before `onRemoving` and `onRemovedFrom`. `GarrisonContain`'s own
/// override validates its rally point first and then recalcs its
/// apparent controlling player, which `remove_from_contain` does when the
/// last rider leaves. A `HealContain` keeps no list of its own; its riders
/// are the objects naming it as their container, in the entry order the
/// original's push-back list has.
pub(crate) fn remove_all_contained(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    expose_stealth_units: bool,
) -> io::Result<()> {
    // `OverlordContain::removeAllContained` forwards to the contain of its
    // first rider while redirecting.
    if let Some(rider) = crate::contain::redirected_rider(list, ctx, object) {
        return remove_all_contained(list, ctx, rider, expose_stealth_units);
    }
    // `GarrisonContain::removeAllContained` validates its rally point first
    // when it holds anyone.
    let garrison = list.objects[object].modules.iter().position(
        |m| matches!(&m.state, ModuleState::Garrison(state) if !state.contain.contained.is_empty()),
    );
    if let Some(module) = garrison {
        crate::contain::validate_rally_point(list, ctx, object, module)?;
    }
    let heal = (0..list.objects[object].modules.len()).any(|module| {
        matches!(
            module_data(list, ctx, object, module),
            Some(ModuleData::HealContain(_))
        )
    });
    let riders: Vec<usize> = if heal {
        let mut riders: Vec<usize> = list.riders_of(object);
        riders.sort_by_key(|&rider| (list.objects[rider].contained_by_frame, rider));
        riders
    } else {
        list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Transport(contain) => Some(contain.contained.clone()),
                ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
                ModuleState::Overlord(contain) => Some(contain.contained.clone()),
                ModuleState::ParachuteContain(p) => Some(p.rider.into_iter().collect()),
                _ => None,
            })
            .unwrap_or_default()
    };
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
/// says yes, as does a `HealContain` that does not override it, while
/// `CaveContain` and `TunnelContain` say no. `OverlordContain` forwards to
/// its first rider's contain while redirecting and otherwise says no. Only
/// the module the original's `m_contain` would select is used.
fn kick_out_contained_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    // `OverlordContain::isKickOutOnCapture`.
    if let Some(rider) = crate::contain::redirected_rider(list, ctx, object) {
        return kick_out_contained_on_capture(list, ctx, rider);
    }
    let nuggets = &ctx.things.templates[list.objects[object].template].behavior_modules;
    let Some(module) = list.objects[object]
        .modules
        .iter()
        .position(|m| match m.kind {
            ModuleKind::Behavior(i) => nuggets[i].name.ends_with(b"Contain"),
            _ => false,
        })
    else {
        return Ok(());
    };
    let kick = match module_data(list, ctx, object, module) {
        Some(ModuleData::CaveContain(_) | ModuleData::TunnelContain(_)) => false,
        // Not redirecting: `OverlordContain` says no.
        Some(ModuleData::OverlordContain(_)) => false,
        Some(ModuleData::HealContain(_)) => true,
        _ => matches!(
            list.objects[object].modules[module].state,
            ModuleState::Transport(_) | ModuleState::Garrison(_)
        ),
    };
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
        let above_terrain = crate::ai::height_above_terrain(list, ctx, jet)? > 0.0;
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

/// `KINDOFMASK_FS`: the fourteen kinds `Object::isFactionStructure` tests.
/// `FS_POWER` is also an `FS_` kind but is not in the mask; the original
/// checks it separately where it matters.
const FACTION_STRUCTURE_KINDS: [&str; 14] = [
    "FS_FACTORY",
    "FS_BASE_DEFENSE",
    "FS_TECHNOLOGY",
    "FS_SUPPLY_DROPZONE",
    "FS_SUPERWEAPON",
    "FS_BLACK_MARKET",
    "FS_SUPPLY_CENTER",
    "FS_STRATEGY_CENTER",
    "FS_FAKE",
    "FS_INTERNET_CENTER",
    "FS_ADVANCED_TECH",
    "FS_BARRACKS",
    "FS_WARFACTORY",
    "FS_AIRFIELD",
];

fn is_faction_structure(thing: &ThingTemplate) -> bool {
    FACTION_STRUCTURE_KINDS
        .iter()
        .any(|&kind| crate::game_logic::is_kind_of(thing, kind))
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
    crate::score_keeper::add_object_captured(list, ctx, new_owner, object);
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
                if ctx.players.players[old_owner].remove_radar(d.is_disable_proof) {
                    crate::player::radar_edge_sound(list, ctx, old_owner, false);
                }
                if ctx.players.players[new_owner].add_radar(d.is_disable_proof) {
                    crate::player::radar_edge_sound(list, ctx, new_owner, true);
                }
            }
            // `OverchargeBehavior::onCapture`: an active overcharge on an
            // object that is not disabled moves its power bonus from the
            // old owner to the new one. The ordinary production has
            // already moved in `becoming_team_member`.
            Some(ModuleData::OverchargeBehavior(_)) => {
                let active = matches!(
                    list.objects[object].modules[module].state,
                    ModuleState::Overcharge { active: true }
                );
                if active && !disabled {
                    let bonus = ctx.things.templates[list.objects[object].template].energy_bonus;
                    crate::energy::adjust_power(list, ctx, old_owner, bonus, false);
                    crate::energy::adjust_power(list, ctx, new_owner, bonus, true);
                }
            }
            // `SpyVisionUpdate::onCapture` only flicks the switch while
            // `m_currentlyActive`: the old owner's spied marks come off and
            // the new owner's go on over the same spawn timer.
            Some(ModuleData::SpyVisionUpdate(d)) => {
                crate::module::spy_vision::on_capture(
                    list, ctx, object, module, d, old_owner, new_owner,
                );
            }
            Some(ModuleData::TunnelContain(_)) => {
                crate::contain::tunnel_on_capture(list, ctx, object, old_owner, new_owner)?;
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
            // TransportContain::onCapture, which RiderChangeContain
            // extends unchanged: a sniped transport ejects everyone at
            // once, otherwise each passenger is ordered out through its
            // AI. `Object::defect`'s later isKickOutOnCapture check still
            // empties a defecting transport immediately.
            Some(ModuleData::TransportContain(_) | ModuleData::RiderChangeContain(_)) => {
                crate::contain::transport_on_capture(list, ctx, object, old_owner, new_owner)?;
            }
            // `PowerPlantUpgrade::onCapture`: an executed upgrade on an
            // object that is not disabled takes its `EnergyBonus` from the
            // old owner (`removePowerBonus`) and gives it to the new one
            // (`addPowerBonus`), staying executed. The ordinary production
            // has already moved in `becoming_team_member`.
            Some(ModuleData::Upgrade(_)) if upgraded && !disabled => {
                let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
                    continue;
                };
                let thing = &ctx.things.templates[list.objects[object].template];
                if thing.behavior_modules[i].name.as_slice() != b"PowerPlantUpgrade" {
                    continue;
                }
                let bonus = thing.energy_bonus;
                crate::energy::adjust_power(list, ctx, old_owner, bonus, false);
                crate::energy::adjust_power(list, ctx, new_owner, bonus, true);
            }
            _ => {}
        }
    }
    handle_partition_cell_maintenance(list, ctx, object);
    set_script_status(list, object, OBJECT_STATUS_SCRIPT_UNSELLABLE, false, ctx);
    // `Object::onCapture`'s tail: a skirmish computer hands a captured faction
    // structure to the build assistant to sell asynchronously.
    let skirmish = ctx.players.players[new_owner]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.kind == crate::player::AiKind::Skirmish);
    let faction_structure =
        is_faction_structure(&ctx.things.templates[list.objects[object].template]);
    if old_owner != new_owner && skirmish && faction_structure {
        crate::sell::sell_object(list, ctx, object)?;
    }
    Ok(())
}
