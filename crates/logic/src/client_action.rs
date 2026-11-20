// Based on EA's ActionManager.cpp, InGameUI.cpp and ControlBarCommand.cpp;
// see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! What a game client asks before it turns a click into a command:
//! `ActionManager`'s can-do checks as a player's command
//! (`CMD_FROM_PLAYER`), `InGameUI::canSelectedObjectsDoAction` and its
//! special-power and attack siblings over a selection, and
//! `ControlBar::getCommandAvailability` for a command button. Like
//! [`crate::client`], every function only reads the logic's state: where
//! the logic's own check would note something as it asks (the partition's
//! ever-seen flags, a shared power's player timer), the question here peeks
//! instead, so a client calling them leaves a replay's frames unchanged.

use std::io;

use crate::contain::{has_contain, relationship};
use crate::game_logic::is_kind_of;
use crate::module::{CommandSource, ModuleState};
use crate::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::CellShroudStatus;
use crate::player::{PlayerType, Relationship};
use crate::properties::{
    OBJECT_STATUS_SCRIPT_DISABLED, OBJECT_STATUS_SCRIPT_UNPOWERED, OBJECT_STATUS_SCRIPT_UNSELLABLE,
};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::command::{CommandButton, COMMAND_OPTION_NAMES, GUI_COMMAND_NAMES};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::special_power::{SpecialPowerTemplate, SPECIAL_POWER_NAMES};
use iron_dunes_data::upgrade::UPGRADE_TYPE_OBJECT;

/// `DISABLED_UNMANNED`, `DISABLED_UNDERPOWERED` and `DISABLED_SUBDUED` as
/// bits of `disabled_mask` (`DisabledType`'s order).
const DISABLED_UNMANNED: u32 = 1 << 5;
const DISABLED_UNDERPOWERED: u32 = 1 << 6;
const DISABLED_SUBDUED: u32 = 1 << 10;

/// `InGameUI::ActionType`, the kinds `canSelectedObjectsDoAction` asks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Action {
    GetRepairedAt,
    DockAt,
    GetHealedAt,
    RepairObject,
    ResumeConstruction,
    /// `ACTIONTYPE_ENTER_OBJECT`; the flag is `CHECK_CAPACITY`.
    EnterObject {
        check_capacity: bool,
    },
    HijackVehicle,
    SabotageBuilding,
    ConvertToCarBomb,
    CaptureBuilding,
    DisableVehicleViaHacking,
    StealCashViaHacking,
    DisableBuildingViaHacking,
    MakeDefector,
    SetRallyPoint,
}

/// `SelectionRules`: any one of the selection, or all of it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    Any,
    All,
}

/// The bit of a command option by name.
pub fn option_bit(name: &str) -> u32 {
    1 << COMMAND_OPTION_NAMES
        .iter()
        .position(|&o| o == name)
        .expect("a command option")
}

/// `COMMAND_OPTION_NEED_OBJECT_TARGET`.
pub fn need_object_target() -> u32 {
    option_bit("NEED_TARGET_ENEMY_OBJECT")
        | option_bit("NEED_TARGET_NEUTRAL_OBJECT")
        | option_bit("NEED_TARGET_ALLY_OBJECT")
}

/// `COMMAND_OPTION_NEED_TARGET`: the button puts the client in a mode that
/// waits for a target.
pub fn need_target() -> u32 {
    need_object_target() | option_bit("NEED_TARGET_POS") | option_bit("CONTEXTMODE_COMMAND")
}

/// `CommandButton::isValidRelationshipTarget`.
pub fn is_valid_relationship_target(button: &CommandButton, r: Relationship) -> bool {
    options_take_relationship(button.options, r)
}

fn options_take_relationship(options: u32, r: Relationship) -> bool {
    let mask = match r {
        Relationship::Enemies => option_bit("NEED_TARGET_ENEMY_OBJECT"),
        Relationship::Allies => option_bit("NEED_TARGET_ALLY_OBJECT"),
        Relationship::Neutral => option_bit("NEED_TARGET_NEUTRAL_OBJECT"),
    };
    options & mask != 0
}

/// `Object::getRelationship` (the object's team towards the other's).
pub fn object_relationship(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    other: usize,
) -> Relationship {
    relationship(list, ctx, object, other)
}

/// `Player::getRelationship(team)` of the local player towards an object.
pub fn player_relationship(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    object: usize,
) -> Relationship {
    ctx.players.players[player].get_relationship(ctx.teams, list.objects[object].team)
}

fn thing<'a>(
    ctx: &'a NewObjectContext<'_>,
    list: &ObjectList,
    object: usize,
) -> &'a iron_dunes_data::thing::ThingTemplate {
    &ctx.things.templates[list.objects[object].template]
}

fn kind(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, name: &str) -> bool {
    is_kind_of(thing(ctx, list, object), name)
}

fn is_human(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> bool {
    ctx.players.players[controlling_player(list, ctx, object)].player_type == PlayerType::Human
}

/// `isObjectShroudedForAction` for a player's command: a human's unit
/// cannot act on what is fogged or worse for it.
fn shrouded_for_action(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> bool {
    is_human(list, ctx, object) && crate::partition::is_fogged_for(list, ctx, object, target)
}

/// `Object::getShroudedStatus(player) == OBJECTSHROUD_SHROUDED` as
/// [`crate::partition::is_shrouded_for`] answers it, without recording what
/// the player has seen.
fn shrouded_peek(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    viewer: usize,
    object: usize,
) -> bool {
    let t = thing(ctx, list, object);
    if kind_of!(t, "ALWAYS_VISIBLE") {
        return false;
    }
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return false;
    };
    if !pm.updated_since_last_reset {
        return false;
    }
    let player = controlling_player(list, ctx, viewer);
    if data.cells.is_empty() {
        return true;
    }
    let status = |cell: &usize| pm.cells[*cell].shroud_status(player);
    if data
        .cells
        .iter()
        .all(|c| status(c) == CellShroudStatus::Shrouded)
    {
        return true;
    }
    if data
        .cells
        .iter()
        .any(|c| status(c) == CellShroudStatus::Clear)
    {
        return false;
    }
    let immobile = kind_of!(t, "IMMOBILE");
    let ghost = immobile && !t.draw_modules.iter().any(|d| d.name == b"W3DDefaultDraw");
    if !ghost {
        return false;
    }
    if relationship(list, ctx, viewer, object) == Relationship::Neutral {
        return !immobile;
    }
    if kind_of!(t, "MINE") {
        return true;
    }
    !(immobile && data.ever_seen_by_player[player].get())
}

/// `PartitionManager::getShroudStatusForPlayer` at a location; off the
/// partition is shrouded.
pub fn location_shroud(list: &ObjectList, player: usize, pos: [f32; 3]) -> CellShroudStatus {
    let pm = &list.partition;
    let (x, y) = pm.world_to_cell(pos[0], pos[1]);
    match pm.cell_at(x, y) {
        Some(cell) => pm.cells[cell].shroud_status(player),
        None => CellShroudStatus::Shrouded,
    }
}

fn riders(list: &ObjectList, container: usize) -> impl Iterator<Item = usize> + '_ {
    list.registered
        .iter()
        .copied()
        .filter(move |&i| list.objects[i].contained_by == Some(container))
}

/// The objects a container holds, in the registered order.
pub fn contained(list: &ObjectList, container: usize) -> Vec<usize> {
    riders(list, container).collect()
}

fn ai_state(list: &ObjectList, object: usize) -> Option<&crate::module::AiState> {
    list.objects[object]
        .modules
        .iter()
        .rev()
        .find_map(|m| match &m.state {
            ModuleState::Ai(state) => Some(&**state),
            _ => None,
        })
}

fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

fn has_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pred: impl Fn(&ModuleData) -> bool,
) -> bool {
    (0..list.objects[object].modules.len())
        .any(|m| module_data(list, ctx, object, m).is_some_and(&pred))
}

/// `ActionManager::canGetRepairedAt`.
pub fn can_get_repaired_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    depot: usize,
) -> io::Result<bool> {
    crate::ai::chinook::can_get_repaired_at(list, ctx, object, depot, CommandSource::Player)
}

/// `ActionManager::canTransferSuppliesAt`: a supply truck or worker,
/// available for supplying, at a warehouse with boxes that is not an
/// enemy's, or at its own player's center with boxes aboard; not at what
/// is dead, being built or sold, nor, for a human, shrouded.
pub fn can_transfer_supplies_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: usize,
) -> bool {
    let (o, d) = (&list.objects[object], &list.objects[dest]);
    if d.effectively_dead
        || (o.status | d.status) & OBJECT_STATUS_UNDER_CONSTRUCTION != 0
        || d.status & status_bit!("SOLD") != 0
    {
        return false;
    }
    let Some(module) = ai_module(list, object) else {
        return false;
    };
    let Some(state) = ai_state(list, object) else {
        return false;
    };
    if state.supply_truck.is_none() {
        return false;
    }
    let Some(dock_at) = crate::dock::dock_module(list, dest) else {
        return false;
    };
    let dock = crate::dock::dock(list, dest, dock_at);
    if dock.is_repair {
        return false;
    }
    if dock.is_warehouse {
        if dock.boxes_stored == 0 || relationship(list, ctx, dest, object) == Relationship::Enemies
        {
            return false;
        }
    } else if state.number_boxes == 0
        || controlling_player(list, ctx, dest) != controlling_player(list, ctx, object)
    {
        return false;
    }
    if !crate::ai::supply::is_available_for_supplying(list, ctx, object, module) {
        return false;
    }
    !(is_human(list, ctx, object) && shrouded_peek(list, ctx, object, dest))
}

/// `ActionManager::canDockAt`: the target has a dock, and the object can
/// transfer supplies there, or it is a railed transport's and the object a
/// vehicle or infantry.
pub fn can_dock_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    dest: usize,
) -> bool {
    let railed = has_module(list, ctx, dest, |d| {
        matches!(d, ModuleData::RailedTransportDockUpdate(_))
    });
    if crate::dock::dock_module(list, dest).is_none() && !railed {
        return false;
    }
    if can_transfer_supplies_at(list, ctx, object, dest) {
        return true;
    }
    railed && (kind(list, ctx, object, "VEHICLE") || kind(list, ctx, object, "INFANTRY"))
}

/// `ActionManager::canGetHealedAt`: infantry with health to gain at an
/// ally's live, built heal pad it can see.
pub fn can_get_healed_at(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pad: usize,
) -> bool {
    let (o, p) = (&list.objects[object], &list.objects[pad]);
    relationship(list, ctx, object, pad) == Relationship::Allies
        && !p.effectively_dead
        && (o.status | p.status) & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        && p.status & status_bit!("SOLD") == 0
        && kind(list, ctx, object, "INFANTRY")
        && kind(list, ctx, pad, "HEAL_PAD")
        && !shrouded_for_action(list, ctx, object, pad)
        && crate::body::health(o) != crate::body::max_health(o)
}

/// `ActionManager::canResumeConstructionOf`: a live dozer at an ally's
/// structure under construction that no builder is at, and that it can
/// see.
pub fn can_resume_construction_of(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> bool {
    if !kind(list, ctx, object, "DOZER")
        || relationship(list, ctx, object, target) != Relationship::Allies
        || list.objects[target].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
        || list.objects[object].effectively_dead
    {
        return false;
    }
    if let Some(builder) = list.find(list.objects[target].builder) {
        let target_id = list.objects[target].id;
        let at_it = ai_state(list, builder)
            .and_then(|ai| ai.dozer.as_ref())
            .is_some_and(|d| {
                d.primary != crate::module::DozerPrimary::Idle
                    && d.build_task.as_ref().is_some_and(|t| t.target == target_id)
            });
        if at_it {
            return false;
        }
    }
    !shrouded_for_action(list, ctx, object, target)
}

/// `ActionManager::canCaptureBuilding` with its source checks: the object
/// has a capture power that is fully charged.
pub fn can_capture_building(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> bool {
    let power = [
        "SPECIAL_INFANTRY_CAPTURE_BUILDING",
        "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING",
    ]
    .iter()
    .find_map(|k| power_of_type(list, ctx, object, k));
    let Some(power) = power else {
        return false;
    };
    if percent_ready(list, ctx, object, &power.name).is_none_or(|p| p < 1.0) {
        return false;
    }
    crate::command_button::can_capture_building(list, ctx, object, target, CommandSource::Player)
}

/// `ActionManager::canDisableBuildingViaHacking`: a charged hacker's
/// disable at an enemy structure that is hackable (capturable, or a tech
/// building not immune to capture), built, not a rebuild hole, not hidden
/// by stealth and not appearing to hold friendlies.
pub fn can_disable_building_via_hacking(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> bool {
    let Some(power) = power_of_type(list, ctx, object, "SPECIAL_HACKER_DISABLE_BUILDING") else {
        return false;
    };
    if percent_ready(list, ctx, object, &power.name).is_none_or(|p| p < 1.0) {
        return false;
    }
    let t = &list.objects[target];
    let k = |name| kind(list, ctx, target, name);
    if t.effectively_dead
        || shrouded_for_action(list, ctx, object, target)
        || relationship(list, ctx, object, target) != Relationship::Enemies
        || !k("STRUCTURE")
    {
        return false;
    }
    if (!k("CAPTURABLE") || k("REBUILD_HOLE")) && !(k("FS_TECHNOLOGY") && !k("IMMUNE_TO_CAPTURE")) {
        return false;
    }
    if k("REBUILD_HOLE") || t.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return false;
    }
    !crate::command_button::hidden_for_special_power(list, target)
        && !crate::command_button::appears_to_contain_friendlies(list, ctx, object, target)
}

/// `ActionManager::canDisableVehicleViaHacking` and
/// `canStealCashViaHacking` with their source checks: the power's
/// `canDoSpecialPowerAtObject` case once it is charged.
fn can_hack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    kind_name: &str,
) -> bool {
    let Some(power) = power_of_type(list, ctx, object, kind_name) else {
        return false;
    };
    if percent_ready(list, ctx, object, &power.name).is_none_or(|p| p < 1.0) {
        return false;
    }
    !list.objects[target].effectively_dead
        && !shrouded_for_action(list, ctx, object, target)
        && crate::command_button::can_do_special_power_at_object(
            list, ctx, object, target, kind_name,
        )
}

/// `ActionManager::canMakeObjectDefector`.
fn can_make_defector(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
) -> bool {
    relationship(list, ctx, object, target) == Relationship::Enemies
        && !list.objects[target].effectively_dead
        && !shrouded_for_action(list, ctx, object, target)
}

/// `ActionManager::canRepairObject` and `InGameUI`'s extra test that no
/// other healer has the structure.
fn can_repair(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize, target: usize) -> bool {
    let healer = crate::ai_player::get_sole_healing_benefactor(list, ctx, target);
    crate::ai::dozer::can_repair_object(list, ctx, object, target)
        && (healer == INVALID_ID || healer == list.objects[object].id)
}

/// One object's `canSelectedObjectsDoAction` case, as the player.
pub fn can_do_action(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: Option<usize>,
    action: Action,
) -> io::Result<bool> {
    if target.is_none() != (action == Action::SetRallyPoint) {
        return Ok(false);
    }
    let Some(t) = target else {
        return Ok(kind(list, ctx, object, "AUTO_RALLYPOINT"));
    };
    Ok(match action {
        Action::GetRepairedAt => can_get_repaired_at(list, ctx, object, t)?,
        Action::DockAt => can_dock_at(list, ctx, object, t),
        Action::GetHealedAt => {
            // A heal contain is only for healing, not entered as a
            // transport.
            can_get_healed_at(list, ctx, object, t)
                && !has_module(list, ctx, t, |d| matches!(d, ModuleData::HealContain(_)))
        }
        Action::RepairObject => can_repair(list, ctx, object, t),
        Action::ResumeConstruction => can_resume_construction_of(list, ctx, object, t),
        Action::EnterObject { check_capacity } => crate::ai::guard::can_enter_object(
            list,
            ctx,
            object,
            t,
            CommandSource::Player,
            check_capacity,
        )?,
        Action::HijackVehicle => crate::command_button::can_hijack_vehicle(list, ctx, object, t),
        Action::SabotageBuilding => {
            crate::command_button::can_sabotage_building(list, ctx, object, t)
        }
        Action::ConvertToCarBomb => {
            crate::command_button::can_convert_to_carbomb(list, ctx, object, t)
        }
        Action::CaptureBuilding => can_capture_building(list, ctx, object, t),
        Action::DisableVehicleViaHacking => can_hack(
            list,
            ctx,
            object,
            t,
            "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK",
        ),
        Action::StealCashViaHacking => {
            can_hack(list, ctx, object, t, "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK")
        }
        Action::DisableBuildingViaHacking => can_disable_building_via_hacking(list, ctx, object, t),
        Action::MakeDefector => can_make_defector(list, ctx, object, t),
        Action::SetRallyPoint => unreachable!("handled above"),
    })
}

/// `InGameUI::canSelectedObjectsDoAction` over `selection`.
pub fn can_selection_do_action(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selection: &[usize],
    target: Option<usize>,
    action: Action,
    rule: Rule,
) -> io::Result<bool> {
    let mut qualify = 0;
    for &object in selection {
        if can_do_action(list, ctx, object, target, action)? {
            if rule == Rule::Any {
                return Ok(true);
            }
            qualify += 1;
        }
    }
    Ok(rule == Rule::All && !selection.is_empty() && qualify == selection.len())
}

/// `ActionManager::getCanAttackObject` as the player, possible now or
/// after moving. A dozer's only weapon is its mine-clearing one, and a
/// spawner whose spawns are its weapons asks its nearest spawn.
pub fn can_attack_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    forced: bool,
) -> io::Result<bool> {
    let (o, t) = (&list.objects[object], &list.objects[target]);
    if o.effectively_dead || t.effectively_dead || object == target {
        return Ok(false);
    }
    if !crate::ai::mood::is_able_to_attack(list, ctx, object)? {
        return Ok(false);
    }
    // `ATTACK_NEW_TARGET_FORCED` skips the player's relationship test; the
    // ported check selects that by command source, as `groupForceAttack`
    // asks it.
    let source = if forced {
        CommandSource::Script
    } else {
        CommandSource::Player
    };
    crate::ai::mood::is_able_to_attack_specific_object_forced(
        list, ctx, object, target, source, forced,
    )
}

/// `InGameUI::getCanSelectedObjectsAttack(ACTIONTYPE_ATTACK_OBJECT, ...,
/// SELECTION_ANY)`: whether any of the selection can attack the target.
pub fn can_selection_attack(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selection: &[usize],
    target: usize,
    forced: bool,
) -> io::Result<bool> {
    for &object in selection {
        if can_attack_object(list, ctx, object, target, forced)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `canSelectionSalvage`: a salvage crate and a `SALVAGER` selected.
pub fn can_selection_salvage(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selection: &[usize],
    target: usize,
) -> bool {
    has_module(list, ctx, target, |d| {
        matches!(d, ModuleData::SalvageCrateCollide(_))
    }) && selection.iter().any(|&o| kind(list, ctx, o, "SALVAGER"))
}

/// The object's special power of `kind_name` (`SpecialPowerType`), from
/// its first special-power module of that type.
pub fn power_of_type<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
    kind_name: &str,
) -> Option<&'a SpecialPowerTemplate> {
    (0..list.objects[object].modules.len()).find_map(|m| {
        let name = module_data(list, ctx, object, m)?
            .special_power_module()?
            .special_power
            .as_deref()?;
        let power = ctx.special_powers.find(name)?;
        (SPECIAL_POWER_NAMES.get(power.power_type).copied() == Some(kind_name)).then_some(power)
    })
}

/// `Object::hasSpecialPower`: a module of the power's type.
fn has_power_type(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &SpecialPowerTemplate,
) -> bool {
    SPECIAL_POWER_NAMES
        .get(power.power_type)
        .is_some_and(|k| power_of_type(list, ctx, object, k).is_some())
}

/// `SpecialPowerModule::getPercentReady` for the object's timer of
/// `power`, 0 to 1; `None` without one. A shared timer the player has not
/// started counts as started now, as the logic would start it.
pub fn percent_ready(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> Option<f32> {
    let template = ctx.special_powers.find(power)?;
    let timer = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) if timer.power == power => Some(timer),
            _ => None,
        })?;
    let now = ctx.frame;
    if timer.paused_count > 0 && timer.paused_percent == 1.0 {
        return Some(0.99999);
    }
    let player = &ctx.players.players[controlling_player(list, ctx, object)];
    let shared_frame = template.shared_synced_timer.then(|| {
        player
            .special_power_ready_timers
            .iter()
            .find(|(name, _)| name == power)
            .map_or(now, |(_, frame)| *frame)
    });
    let ready = match shared_frame {
        Some(frame) => now >= frame,
        None => timer.paused_count == 0 && now >= timer.available_on_frame,
    };
    if ready {
        return Some(1.0);
    }
    if timer.paused_count > 0 {
        return Some(timer.paused_percent);
    }
    let at = shared_frame.unwrap_or(timer.available_on_frame);
    let left = at.wrapping_sub(now);
    Some(1.0 - (left as f32 / template.reload_time as f32))
}

/// Whether the object has the power's type and a fully charged module for
/// it (`checkSourceRequirements`).
fn source_ready(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &SpecialPowerTemplate,
) -> bool {
    has_power_type(list, ctx, object, power)
        && percent_ready(list, ctx, object, &power.name).is_some_and(|p| p >= 1.0)
}

/// `ActionManager::canDoSpecialPower` as the player: no-target kinds.
pub fn can_do_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    power: &[u8],
) -> bool {
    let Some(template) = ctx.special_powers.find(power) else {
        return false;
    };
    source_ready(list, ctx, object, template)
        && matches!(
            SPECIAL_POWER_NAMES.get(template.power_type).copied(),
            Some(
                "SPECIAL_REMOTE_CHARGES"
                    | "SPECIAL_CIA_INTELLIGENCE"
                    | "SPECIAL_COMMUNICATIONS_DOWNLOAD"
                    | "SPECIAL_DETONATE_DIRTY_NUKE"
                    | "SPECIAL_CHANGE_BATTLE_PLANS"
                    | "SPECIAL_LAUNCH_BAIKONUR_ROCKET"
            )
        )
}

/// `ActionManager::canDoSpecialPowerAtObject` as the player.
pub fn can_do_special_power_at_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    power: &[u8],
) -> bool {
    let Some(template) = ctx.special_powers.find(power) else {
        return false;
    };
    if !source_ready(list, ctx, object, template) || list.objects[target].effectively_dead {
        return false;
    }
    object_target_allowed(list, ctx, object, target, template)
}

/// `ActionManager::canDoSpecialPowerAtObject` past the source requirements
/// and the dead target: the shroud and the per-kind target rules. The
/// logic's `AIGroup::groupDoSpecialPowerAtObject` gate shares it.
pub(crate) fn object_target_allowed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    target: usize,
    template: &SpecialPowerTemplate,
) -> bool {
    if shrouded_for_action(list, ctx, object, target) {
        return false;
    }
    let Some(k) = SPECIAL_POWER_NAMES.get(template.power_type).copied() else {
        return false;
    };
    match k {
        "SPECIAL_INFANTRY_CAPTURE_BUILDING" | "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING" => {
            crate::command_button::can_capture_building(
                list,
                ctx,
                object,
                target,
                CommandSource::Player,
            )
        }
        _ => crate::command_button::can_do_special_power_at_object(list, ctx, object, target, k),
    }
}

/// `ActionManager::canDoSpecialPowerAtLocation` as the player: a charged
/// source; drops not into water; damaging powers not into the shroud;
/// anywhere-powers on the map; object-target kinds never.
pub fn can_do_special_power_at_location(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    power: &[u8],
) -> io::Result<bool> {
    let Some(template) = ctx.special_powers.find(power) else {
        return Ok(false);
    };
    if !source_ready(list, ctx, object, template) {
        return Ok(false);
    }
    location_target_allowed(list, ctx, object, pos, template)
}

/// `ActionManager::canDoSpecialPowerAtLocation` past the source
/// requirements: water, shroud and map rules by kind. The logic's
/// `AIGroup::groupDoSpecialPowerAtLocation` gate shares it.
pub(crate) fn location_target_allowed(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
    template: &SpecialPowerTemplate,
) -> io::Result<bool> {
    let Some(k) = SPECIAL_POWER_NAMES.get(template.power_type).copied() else {
        return Ok(false);
    };
    if matches!(
        k,
        "SPECIAL_PARADROP_AMERICA"
            | "INFA_SPECIAL_PARADROP_AMERICA"
            | "SPECIAL_CRATE_DROP"
            | "SPECIAL_TANK_PARADROP"
    ) {
        if let Some(terrain) = ctx.terrain {
            if terrain.is_underwater(pos[0], pos[1])? {
                return Ok(false);
            }
        }
    }
    let player = controlling_player(list, ctx, object);
    Ok(match k {
        "SPECIAL_SPY_SATELLITE"
        | "SPECIAL_RADAR_VAN_SCAN"
        | "SPECIAL_SPY_DRONE"
        | "SPECIAL_HELIX_NAPALM_BOMB" => is_point_on_map(list, pos),
        "SPECIAL_LAUNCH_BAIKONUR_ROCKET" => true,
        "SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES"
        | "SPECIAL_HACKER_DISABLE_BUILDING"
        | "SPECIAL_TANKHUNTER_TNT_ATTACK"
        | "SPECIAL_BOOBY_TRAP"
        | "SPECIAL_CASH_HACK"
        | "SPECIAL_DEFECTOR"
        | "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING"
        | "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK"
        | "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK"
        | "SPECIAL_INFANTRY_CAPTURE_BUILDING"
        | "SPECIAL_DETONATE_DIRTY_NUKE"
        | "SPECIAL_DISGUISE_AS_VEHICLE"
        | "SPECIAL_REMOTE_CHARGES"
        | "SPECIAL_TIMED_CHARGES"
        | "SPECIAL_CASH_BOUNTY"
        | "SPECIAL_CHANGE_BATTLE_PLANS" => false,
        // The damaging list: fogged is fine, the shroud is not.
        _ if DAMAGING_LOCATION_POWERS.contains(&k) => {
            location_shroud(list, player, pos) != CellShroudStatus::Shrouded
        }
        _ => false,
    })
}

/// `isPointOnMap` (`ActionManager.cpp:1449`): strictly inside
/// `TerrainLogic::getExtent` (`Region3D::isInRegionNoZ`), the active
/// boundary from the origin (the partition's extent, which is that
/// boundary once a map is loaded).
fn is_point_on_map(list: &ObjectList, pos: [f32; 3]) -> bool {
    let hi = list.partition.extent_hi;
    0.0 < pos[0] && pos[0] < hi[0] && 0.0 < pos[1] && pos[1] < hi[1]
}

/// The kinds `canDoSpecialPowerAtLocation` keeps out of the shroud.
const DAMAGING_LOCATION_POWERS: &[&str] = &[
    "SPECIAL_DAISY_CUTTER",
    "AIRF_SPECIAL_DAISY_CUTTER",
    "SPECIAL_PARADROP_AMERICA",
    "SPECIAL_TANK_PARADROP",
    "INFA_SPECIAL_PARADROP_AMERICA",
    "SPECIAL_CARPET_BOMB",
    "SPECIAL_CHINA_CARPET_BOMB",
    "SPECIAL_LEAFLET_DROP",
    "EARLY_SPECIAL_LEAFLET_DROP",
    "EARLY_SPECIAL_CHINA_CARPET_BOMB",
    "AIRF_SPECIAL_CARPET_BOMB",
    "SUPR_SPECIAL_CRUISE_MISSILE",
    "SPECIAL_CLUSTER_MINES",
    "NUKE_SPECIAL_CLUSTER_MINES",
    "SPECIAL_EMP_PULSE",
    "SPECIAL_CRATE_DROP",
    "SPECIAL_NAPALM_STRIKE",
    "SPECIAL_BLACK_MARKET_NUKE",
    "SPECIAL_ANTHRAX_BOMB",
    "SPECIAL_TERROR_CELL",
    "SPECIAL_AMBUSH",
    "SPECIAL_NEUTRON_MISSILE",
    "NUKE_SPECIAL_NEUTRON_MISSILE",
    "SUPW_SPECIAL_NEUTRON_MISSILE",
    "SPECIAL_SCUD_STORM",
    "SPECIAL_A10_THUNDERBOLT_STRIKE",
    "AIRF_SPECIAL_A10_THUNDERBOLT_STRIKE",
    "SPECIAL_SPECTRE_GUNSHIP",
    "AIRF_SPECIAL_SPECTRE_GUNSHIP",
    "SPECIAL_REPAIR_VEHICLES",
    "EARLY_SPECIAL_REPAIR_VEHICLES",
    "SPECIAL_GPS_SCRAMBLER",
    "SLTH_SPECIAL_GPS_SCRAMBLER",
    "SPECIAL_ARTILLERY_BARRAGE",
    "SPECIAL_FRENZY",
    "EARLY_SPECIAL_FRENZY",
    "SPECIAL_PARTICLE_UPLINK_CANNON",
    "SUPW_SPECIAL_PARTICLE_UPLINK_CANNON",
    "LAZR_SPECIAL_PARTICLE_UPLINK_CANNON",
    "SPECIAL_CLEANUP_AREA",
    "SPECIAL_SNEAK_ATTACK",
    "SPECIAL_BATTLESHIP_BOMBARDMENT",
];

/// `InGameUI::canSelectedObjectsDoSpecialPower` for a button, the target
/// or location as its options want them (no target, then an object, then
/// a location).
pub fn can_selection_do_special_power(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selection: &[usize],
    button: &CommandButton,
    target: Option<usize>,
    pos: Option<[f32; 3]>,
    rule: Rule,
) -> io::Result<bool> {
    let Some(power) = button.special_power.as_deref() else {
        return Ok(false);
    };
    let at_pos = button.options & option_bit("NEED_TARGET_POS") != 0;
    let at_object = button.options & need_object_target() != 0;
    if (at_object && target.is_none()) || (at_pos && pos.is_none()) {
        return Ok(false);
    }
    let mut qualify = 0;
    for &object in selection {
        let ok = if !at_object && !at_pos {
            can_do_special_power(list, ctx, object, power)
        } else if at_object {
            can_do_special_power_at_object(list, ctx, object, target.expect("checked"), power)
        } else {
            can_do_special_power_at_location(list, ctx, object, pos.expect("checked"), power)?
        };
        if ok {
            if rule == Rule::Any {
                return Ok(true);
            }
            qualify += 1;
        }
    }
    Ok(rule == Rule::All && !selection.is_empty() && qualify == selection.len())
}

/// `getCommandAvailability`'s `GUI_COMMAND_FIRE_WEAPON`: without an AI
/// restricted; a weapon with no clip reload always available; one not
/// ready to fire (or whose next shot could be this frame or the last) not
/// ready, under the clock only while it reloads its clip; no weapon in the
/// slot restricted, unless the button switches to the mine clearing set.
/// `None` when the button is available.
fn fire_weapon_availability(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    b: &CommandButton,
) -> Option<Availability> {
    use crate::weapon::WeaponStatus;
    if ai_state(list, object).is_none() {
        return Some(Availability::Restricted);
    }
    let o = &list.objects[object];
    let weapon = usize::try_from(b.weapon_slot)
        .ok()
        .and_then(|slot| o.weapon_set.weapons.get(slot))
        .and_then(Option::as_ref);
    let now = ctx.frame;
    let Some(w) = weapon else {
        let mine_clearing = crate::module::WEAPONSET_MINE_CLEARING_DETAIL;
        if b.options & option_bit("USES_MINE_CLEARING_WEAPONSET") != 0
            && o.weapon_set_flags & mine_clearing == 0
        {
            return None;
        }
        return Some(Availability::Restricted);
    };
    let template = ctx.weapons.get(w.template)?;
    // `getClipReloadTime(obj)`: the larger the rate of fire bonus, the
    // shorter.
    let bonus = crate::weapon::compute_bonus(list, ctx, object, template).ok()?;
    let clip_reload =
        (template.clip_reload_time as f32 / bonus[crate::weapon::BONUS_RATE_OF_FIRE]).floor();
    if clip_reload as i32 == 0 {
        return None;
    }
    // `getStatus` without keeping what it works out.
    let status = w.clone().get_status(now);
    let next = w.when_we_can_fire_again;
    if status == WeaponStatus::ReadyToFire && next != now && next != now.wrapping_sub(1) {
        return None;
    }
    if status != WeaponStatus::ReloadingClip {
        // Not ready, without a clock (a percent the clock draws nothing at).
        return Some(Availability::NotReady(1.0));
    }
    // `getPercentReadyToFire` while reloading; `Int percent` truncates.
    let done = if now >= next {
        1.0
    } else {
        let total = next.wrapping_sub(w.when_last_reload_started);
        if total == 0 {
            1.0
        } else {
            let so_far = total - next.wrapping_sub(now).min(total);
            if so_far >= total {
                1.0
            } else {
                so_far as f32 / total as f32
            }
        }
    };
    Some(Availability::NotReady(done))
}

/// `CommandAvailability`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Availability {
    Available,
    Restricted,
    /// Charging, with the share done (`COMMAND_NOT_READY`'s clock).
    NotReady(f32),
    /// On (`COMMAND_ACTIVE`): an overcharge, the weapon in use.
    Active,
    /// `COMMAND_CANT_AFFORD`, which the bar uses for what is had or in
    /// progress.
    CantAfford,
    Hidden,
}

/// `ControlBar::getCommandAvailability` for command button `button` of
/// `object`'s set, as far as the ported states go (a single-use command
/// already used, `hasSingleUseCommandBeenUsed`, is not tracked).
/// `SWITCH_WEAPON`'s slot and selection checks are the client's, which
/// knows its selection.
pub fn command_availability(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
) -> Availability {
    availability(list, ctx, object, button, false)
}

/// `getRappellerCount`: the contained objects that are `CAN_RAPPEL`.
fn rappeller_count(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    if !has_contain(list, ctx, object) {
        return 0;
    }
    riders(list, object)
        .filter(|&r| kind(list, ctx, r, "CAN_RAPPEL"))
        .count()
}

/// `getCommandAvailability`'s test of a build command's template: hidden
/// when `getBuildable` (the template's status, or the script's override
/// of it) is `BSTATUS_NO`, or `BSTATUS_ONLY_BY_AI` for a player that is
/// not a computer. AmericaInfantryBiohazardTech, which the barracks' set
/// names, is `Buildable = No`.
fn build_hidden(list: &ObjectList, ctx: &NewObjectContext<'_>, player: usize, t: usize) -> bool {
    let buildable = list
        .buildable_overrides
        .get(&t)
        .copied()
        .unwrap_or(ctx.things.templates[t].buildable);
    match iron_dunes_data::thing::BUILDABLE_STATUS_NAMES.get(usize::from(buildable)) {
        Some(&"No") => true,
        Some(&"Only_By_AI") => ctx.players.players[player].player_type != PlayerType::Computer,
        _ => false,
    }
}

/// `getCommandAvailability` with its `forceDisabledEvaluation`.
fn availability(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    button: usize,
    force_disabled_evaluation: bool,
) -> Availability {
    let b = ctx.commands.buttons[button].clone();
    let o = &list.objects[object];
    let player = controlling_player(list, ctx, object);
    if o.script_status & (OBJECT_STATUS_SCRIPT_DISABLED | OBJECT_STATUS_SCRIPT_UNPOWERED) != 0
        || o.disabled_mask & DISABLED_UNMANNED != 0
    {
        return Availability::Hidden;
    }
    // This button can only be used while the unit isn't moving.
    if b.options & option_bit("MUST_BE_STOPPED") != 0
        && ai_state(list, object).is_some_and(|a| a.is_moving())
    {
        return Availability::Restricted;
    }
    let kind_name = GUI_COMMAND_NAMES[b.command];
    let mut disabled = o.disabled_mask != 0;
    if disabled
        && b.options & option_bit("IGNORES_UNDERPOWERED") != 0
        && o.disabled_mask == DISABLED_UNDERPOWERED
    {
        disabled = false;
    }
    if disabled
        && !force_disabled_evaluation
        && !matches!(
            kind_name,
            "SELL"
                | "EVACUATE"
                | "EXIT_CONTAINER"
                | "BEACON_DELETE"
                | "SET_RALLY_POINT"
                | "STOP"
                | "SWITCH_WEAPON"
        )
    {
        // Greyed out, unless it would be hidden anyway.
        if availability(list, ctx, object, button, true) == Availability::Hidden {
            return Availability::Hidden;
        }
        return Availability::Restricted;
    }
    let upgrade = b.upgrade_template.and_then(|key| {
        ctx.upgrades
            .templates
            .iter()
            .rposition(|u| u.name_key == key)
    });
    if b.options & option_bit("NEED_UPGRADE") != 0 {
        if let Some(u) = upgrade {
            let u = &ctx.upgrades.templates[u];
            let mask = 1u128 << u.mask_bit;
            let have = if u.upgrade_type == UPGRADE_TYPE_OBJECT {
                o.upgrades_completed & mask != 0
            } else {
                ctx.players.players[player].upgrades_completed & mask != 0
            };
            if !have {
                return Availability::Restricted;
            }
        }
    }
    let production = crate::production::production(list, ctx, object).cloned();
    if production.as_ref().is_some_and(|p| !p.queue.is_empty())
        && b.options & option_bit("NOT_QUEUEABLE") != 0
    {
        return Availability::Restricted;
    }
    let queue_maxed = production.as_ref().is_some_and(|p| p.queue.len() == 9);
    let money = i64::from(ctx.players.players[player].money);
    let has_science = |p: &crate::player::Player| b.science.iter().all(|&s| p.has_science(s));
    match kind_name {
        "DOZER_CONSTRUCT" => {
            if b.thing_template
                .is_some_and(|t| build_hidden(list, ctx, player, t))
            {
                return Availability::Hidden;
            }
            if !kind(list, ctx, object, "DOZER") {
                return Availability::Restricted;
            }
            let Some(t) = b.thing_template else {
                return Availability::Restricted;
            };
            if ai_state(list, object)
                .and_then(|a| a.dozer.as_ref())
                .is_some_and(|d| d.build_task.is_some())
            {
                return Availability::Restricted;
            }
            if !crate::client::is_possible_to_make_unit(list, ctx, object, t) {
                return Availability::Restricted;
            }
            if money < i64::from(crate::client::cost_to_build(ctx, player, t)) {
                return Availability::Restricted;
            }
        }
        "SELL" => {
            if o.script_status & OBJECT_STATUS_SCRIPT_UNSELLABLE != 0 {
                return Availability::Hidden;
            }
            if o.disabled_mask & DISABLED_SUBDUED != 0 {
                return Availability::Restricted;
            }
        }
        "UNIT_BUILD" => {
            let Some(t) = b.thing_template else {
                return Availability::Restricted;
            };
            if build_hidden(list, ctx, player, t) {
                return Availability::Hidden;
            }
            // `BuildAssistant::canMakeUnit`: `CANMAKE_MAXED_OUT_FOR_PLAYER`,
            // `CANMAKE_PARKING_PLACES_FULL` (an airfield with every space
            // taken or reserved) and `CANMAKE_NO_MONEY` grey the button.
            // The script-disabled factory it answers first is hidden above.
            if queue_maxed
                || !crate::client::is_possible_to_make_unit(list, ctx, object, t)
                || crate::production::parking_places_full(list, ctx, object, t)
                || money < i64::from(crate::client::cost_to_build(ctx, player, t))
            {
                return Availability::Restricted;
            }
        }
        "PLAYER_UPGRADE" | "OBJECT_UPGRADE" => {
            if queue_maxed {
                return Availability::Restricted;
            }
            let Some(u) = upgrade else {
                return Availability::Restricted;
            };
            let template = &ctx.upgrades.templates[u];
            let mask = 1u128 << template.mask_bit;
            let p = &ctx.players.players[player];
            if kind_name == "PLAYER_UPGRADE" {
                if (p.upgrades_completed | p.upgrades_in_progress) & mask != 0 {
                    return Availability::CantAfford;
                }
            } else {
                let Some(production) = &production else {
                    return Availability::Restricted;
                };
                let in_queue = production.queue.iter().any(|e| e.upgrade == Some(u));
                if o.upgrades_completed & mask != 0
                    || in_queue
                    || !crate::command_button::can_produce_upgrade(list, ctx, object, u)
                {
                    return Availability::CantAfford;
                }
            }
            if money < i64::from(template.cost) || !has_science(p) {
                return Availability::Restricted;
            }
        }
        "FIRE_WEAPON" => {
            if let Some(a) = fire_weapon_availability(list, ctx, object, &b) {
                return a;
            }
        }
        "COMBATDROP" => {
            if rappeller_count(list, ctx, object) == 0 {
                return Availability::Restricted;
            }
        }
        "EXIT_CONTAINER" => {
            if o.disabled_mask & DISABLED_SUBDUED != 0 {
                return Availability::Restricted;
            }
        }
        "EVACUATE" => {
            if !has_contain(list, ctx, object)
                || riders(list, object).next().is_none()
                || o.disabled_mask & DISABLED_SUBDUED != 0
            {
                return Availability::Restricted;
            }
        }
        "SPECIAL_POWER" | "SPECIAL_POWER_CONSTRUCT" => {
            let Some(power) = b.special_power.as_deref() else {
                return Availability::Restricted;
            };
            match percent_ready(list, ctx, object, power) {
                None => {}
                Some(p) if p < 1.0 => return Availability::NotReady(p.clamp(0.0, 1.0)),
                Some(_) => {}
            }
        }
        "TOGGLE_OVERCHARGE" => {
            let on = o
                .modules
                .iter()
                .any(|m| matches!(m.state, ModuleState::Overcharge { active: true }));
            if on {
                return Availability::Active;
            }
        }
        "STOP" => {
            if b.options & option_bit("OPTION_ONE") == 0 {
                return Availability::Available;
            }
            // A strategy center's stop: only to stop its bombardment
            // (`getActiveBattlePlan`, the army's plan while active).
            let plan = o.modules.iter().find_map(|m| match &m.state {
                ModuleState::BattlePlan(p) => Some(p),
                _ => None,
            });
            if let Some(p) = plan {
                let active = (p.status == crate::battle_plan::TransitionStatus::Active)
                    .then_some(p.plan_affecting_army)
                    .flatten();
                if active != Some(crate::battle_plan::Plan::Bombardment) {
                    return Availability::Restricted;
                }
            }
            return Availability::Available;
        }
        "HACK_INTERNET"
            if !has_module(list, ctx, object, |d| {
                matches!(d, ModuleData::HackInternetAiUpdate(_))
            }) =>
        {
            return Availability::Restricted;
        }
        _ => {}
    }
    Availability::Available
}

/// The selection's `areSelectedObjectsControllable`: the first one's
/// controller is the local player.
pub fn is_controllable(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selection: &[usize],
    player: usize,
) -> bool {
    selection
        .first()
        .is_some_and(|&o| controlling_player(list, ctx, o) == player)
}

/// Whether the object is locally controlled by `player`.
pub fn is_controlled_by(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    player: usize,
) -> bool {
    controlling_player(list, ctx, object) == player
}

/// Whether the object is `OBJECT_STATUS_MASKED`, which a context click
/// treats as ground.
pub fn is_masked(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & status_bit!("MASKED") != 0
}

/// Whether the object is stealthed (a client draws it only when detected).
pub fn is_stealthed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & status_bit!("STEALTHED") != 0
}

/// The id of a special power template, for `MSG_DO_SPECIAL_POWER*`.
pub fn special_power_id(ctx: &NewObjectContext<'_>, power: &[u8]) -> Option<u32> {
    ctx.special_powers.find(power).map(|p| p.id)
}

/// The id of an object, for messages.
pub fn object_id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object].id
}

/// The radius of the cursor decal `cursor` (into
/// [`iron_dunes_data::command::RADIUS_CURSOR_NAMES`]) about `object`, as
/// `InGameUI::setRadiusCursor` sizes it: the weapon in `slot`'s primary
/// damage radius (with the object's bonuses), its scatter radius plus
/// scatter target scalar, or its continue-attack range; the object's
/// standard guard range; or a special power's `RadiusCursorRadius`. Zero
/// draws nothing.
pub fn radius_cursor_radius(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    cursor: usize,
    slot: i32,
    power: Option<&SpecialPowerTemplate>,
) -> f32 {
    use iron_dunes_data::command::RADIUS_CURSOR_NAMES;
    let name = RADIUS_CURSOR_NAMES.get(cursor).copied().unwrap_or("NONE");
    let weapon = || {
        let w = usize::try_from(slot)
            .ok()
            .and_then(|s| list.objects[object].weapon_set.weapons.get(s))?
            .as_ref()?;
        ctx.weapons.get(w.template)
    };
    match name {
        "NONE" => 0.0,
        "ATTACK_DAMAGE_AREA" => weapon().map_or(0.0, |t| {
            // `Weapon::getPrimaryDamageRadius`: `computeBonus(source, 0)`.
            crate::weapon::compute_bonus(list, ctx, object, t).map_or(0.0, |b| {
                t.primary_damage_radius * b[crate::weapon::BONUS_RADIUS]
            })
        }),
        "ATTACK_SCATTER_AREA" => {
            weapon().map_or(0.0, |t| t.scatter_radius + t.scatter_target_scalar)
        }
        "ATTACK_CONTINUE_AREA" | "CLEARMINES" => weapon().map_or(0.0, |t| t.continue_attack_range),
        "GUARD_AREA" => crate::ai::guard::std_guard_range_of(list, ctx, object),
        _ => power.map_or(0.0, |p| p.radius_cursor_radius),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn need_target_covers_the_object_kinds_the_position_and_context_mode() {
        let all = need_target();
        for name in [
            "NEED_TARGET_ENEMY_OBJECT",
            "NEED_TARGET_NEUTRAL_OBJECT",
            "NEED_TARGET_ALLY_OBJECT",
            "NEED_TARGET_POS",
            "CONTEXTMODE_COMMAND",
        ] {
            assert_ne!(all & option_bit(name), 0, "{name}");
        }
        assert_eq!(need_object_target() & option_bit("NEED_TARGET_POS"), 0);
    }

    #[test]
    fn a_button_takes_only_the_relationships_its_options_name() {
        let options = option_bit("NEED_TARGET_ENEMY_OBJECT");
        assert!(options_take_relationship(options, Relationship::Enemies));
        assert!(!options_take_relationship(options, Relationship::Allies));
        assert!(!options_take_relationship(options, Relationship::Neutral));
    }
}
