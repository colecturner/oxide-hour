// Based on EA's ProductionUpdate.cpp and .h and ThingTemplate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ProductionUpdate`: the queue of units a factory is making, its doors
//! and what it puts out of them. Units are queued by computer players, by a
//! build button and by a flight deck's replacement; upgrades by scripts and
//! computer players.
use crate::ai_team::on_unit_produced;
use crate::art::condition_bit;
use crate::command_button::can_produce_upgrade;
use crate::contain::is_equivalent_to;
use crate::module::ModuleState;
use crate::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use crate::parking_place::{
    has_available_space_for, should_reserve_door_when_queued, ParkingExitDoor,
};
use crate::player::Player;
use crate::properties::{OBJECT_STATUS_SCRIPT_DISABLED, OBJECT_STATUS_SCRIPT_UNPOWERED};
use crate::spawn::{exit_object_via_door, reserve_door_for_exit};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{
    add_player_upgrade, affected_by_upgrade, controlling_player, give_upgrade, module_data,
    on_build_complete, remove_upgrade_in_production, template_mask, UpgradeStatus,
};
use oxide_hour_data::module::{ModuleData, ProductionUpdateModuleData};
use oxide_hour_data::thing::{ThingTemplate, BUILD_COMPLETION_NAMES};
use oxide_hour_data::upgrade::UPGRADE_TYPE_OBJECT;
use std::io;

/// `ProductionEntry`, for a unit or an upgrade.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProductionEntry {
    /// `m_objectToProduce`.
    pub unit: usize,
    /// `m_upgradeToResearch`: with `PRODUCTION_UPGRADE`, an index among the
    /// upgrade templates.
    pub upgrade: Option<usize>,
    pub production_id: u32,
    pub frames_under_construction: i32,
    pub quantity_total: i32,
    pub quantity_produced: i32,
    /// `m_exitDoor`: the door reserved for this entry, or
    /// `DOOR_NONE_AVAILABLE` as `None`. A parking place reserves its space
    /// and a flight deck its one door when the unit is queued; the other
    /// exits ported have one door and reserve it when the unit is done.
    pub exit_door: Option<usize>,
    /// `DOOR_NONE_NEEDED` (`m_exitDoor` is -2): a helipad unit needs no
    /// door or parking space, which is distinct from `exit_door == None`
    /// (`DOOR_NONE_AVAILABLE`, needing one that is not free yet).
    pub exit_door_none_needed: bool,
    /// Whether `exit_door` is a parking place's space, which
    /// `ParkingPlaceBehavior::unreserveDoorForExit` releases. A flight
    /// deck's `DOOR_1` holds no space.
    pub parking_space_reserved: bool,
}

/// `DoorInfo`: the frames a door started opening, waiting open and
/// closing. Nothing holds a door open yet.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DoorInfo {
    pub opened_frame: u32,
    pub wait_open_frame: u32,
    pub closed_frame: u32,
    /// `m_holdOpen`.
    pub hold_open: bool,
}

/// `DOOR_COUNT_MAX`.
const DOOR_COUNT_MAX: usize = 4;
const OPENING_FLAGS: [&str; DOOR_COUNT_MAX] = [
    "DOOR_1_OPENING",
    "DOOR_2_OPENING",
    "DOOR_3_OPENING",
    "DOOR_4_OPENING",
];
const CLOSING_FLAGS: [&str; DOOR_COUNT_MAX] = [
    "DOOR_1_CLOSING",
    "DOOR_2_CLOSING",
    "DOOR_3_CLOSING",
    "DOOR_4_CLOSING",
];
const WAITING_OPEN_FLAGS: [&str; DOOR_COUNT_MAX] = [
    "DOOR_1_WAITING_OPEN",
    "DOOR_2_WAITING_OPEN",
    "DOOR_3_WAITING_OPEN",
    "DOOR_4_WAITING_OPEN",
];

/// `ProductionUpdate`'s queue, from its head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Production {
    pub queue: Vec<ProductionEntry>,
    /// `m_uniqueID`.
    pub unique_id: u32,
    pub doors: [DoorInfo; DOOR_COUNT_MAX],
    /// `m_constructionCompleteFrame`.
    pub construction_complete_frame: u32,
    /// `m_clearFlags` and `m_setFlags`, model conditions to change at the
    /// next update (`m_flagsDirty` if any).
    pub clear_flags: u128,
    pub set_flags: u128,
    pub flags_dirty: bool,
}

impl Default for Production {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            unique_id: 1,
            doors: [DoorInfo::default(); DOOR_COUNT_MAX],
            construction_complete_frame: 0,
            clear_flags: 0,
            set_flags: 0,
            flags_dirty: false,
        }
    }
}

impl Production {
    /// `countUnitTypeInQueue`.
    pub fn count_unit_type_in_queue(&self, unit: usize) -> usize {
        self.queue
            .iter()
            .filter(|e| e.upgrade.is_none() && e.unit == unit)
            .count()
    }
}

/// `getProductionUpdateInterface`: the object's production module.
pub fn production_module(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::ProductionUpdate(_))
        )
    })
}

/// The factory's queue, if it has one.
pub fn production<'a>(
    list: &'a ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<&'a Production> {
    let module = production_module(list, ctx, object)?;
    match &list.objects[object].modules[module].state {
        ModuleState::Production(production) => Some(production),
        _ => None,
    }
}

/// `ProductionUpdate::requestUniqueUnitID`: the next production id, then
/// the counter advances. The original evaluates this argument before
/// `queueCreateUnit`, so a refused press consumes an id too.
pub(crate) fn request_unique_unit_id(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    factory: usize,
) -> u32 {
    let module = production_module(list, ctx, factory).expect("a factory");
    let ModuleState::Production(production) = &mut list.objects[factory].modules[module].state
    else {
        unreachable!("a factory's state");
    };
    let id = production.unique_id;
    production.unique_id = production.unique_id.wrapping_add(1);
    id
}

/// `ParkingPlaceBehavior::unreserveDoorForExit` for a space held at a
/// factory: the space with that door is empty and unreserved again. The
/// other exits ported have nothing to release.
fn unreserve_parking_door(list: &mut ObjectList, factory: usize, door: usize) {
    for module in 0..list.objects[factory].modules.len() {
        if !matches!(
            list.objects[factory].modules[module].state,
            ModuleState::ParkingPlace(_)
        ) {
            continue;
        }
        crate::parking_place::unreserve_door_for_exit(
            list,
            factory,
            module,
            ParkingExitDoor::Door(door),
        );
        return;
    }
}

/// `ProductionUpdate::canQueueCreateUnit == CANMAKE_PARKING_PLACES_FULL`:
/// every behavior of the factory with a parking interface, whether a
/// parking place or a flight deck, answers for itself, and one that would
/// reserve a door for `unit` while it has no space for it refuses. The
/// control bar greys a build button on it (`getCommandAvailability`), and
/// the queue refuses it.
pub fn parking_places_full(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    factory: usize,
    unit: usize,
) -> bool {
    (0..list.objects[factory].modules.len()).any(|m| match module_data(list, ctx, factory, m) {
        Some(ModuleData::ParkingPlaceBehavior(_)) => {
            should_reserve_door_when_queued(ctx, unit)
                && !has_available_space_for(list, ctx, factory, m, unit)
        }
        Some(ModuleData::FlightDeckBehavior(_)) => {
            crate::flight_deck::should_reserve_door_when_queued()
                && !crate::flight_deck::has_available_space_for(list, factory, m)
        }
        _ => false,
    })
}

/// `ProductionUpdate::queueCreateUnit`: a factory scripts have disabled or
/// unpowered (`BuildAssistant::canMakeUnit`) refuses first; then the player
/// must be able to make the unit from a button here
/// (`isPossibleToMakeUnit`), every parking behavior that would reserve a
/// door must have a space, the queue must have room and the player the
/// money. A parking place reserves its space and a flight deck its one
/// door before the player pays, and the next unit queued cannot take a
/// parking space. Then the player pays, and an entry with the id the caller
/// requested joins the queue's end, with the quantity of the first modifier
/// for a template like the unit (the rest of the units are free). Whether
/// the unit was queued.
pub(crate) fn queue_create_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    unit: usize,
    production_id: u32,
) -> bool {
    // `BuildAssistant::canMakeUnit`'s factory gate: a script-disabled or
    // unpowered factory makes nothing, before parking, queue or money.
    let script_status = list.objects[factory].script_status;
    if script_status & (OBJECT_STATUS_SCRIPT_DISABLED | OBJECT_STATUS_SCRIPT_UNPOWERED) != 0 {
        return false;
    }
    if !crate::ai_player::is_possible_to_make_unit(list, ctx, factory, unit) {
        return false;
    }
    let module = production_module(list, ctx, factory).expect("a factory");
    let Some(ModuleData::ProductionUpdate(data)) = module_data(list, ctx, factory, module) else {
        unreachable!("a factory's module");
    };
    // `ProductionUpdate::canQueueCreateUnit`'s parking gate, before any
    // money or queue change.
    if parking_places_full(list, ctx, factory, unit) {
        return false;
    }
    if production(list, ctx, factory).map_or(0, |p| p.queue.len()) as i64
        >= i64::from(data.max_queue_entries)
    {
        return false;
    }
    let player = controlling_player(list, ctx, factory);
    let cost = crate::ai_player::calc_cost_to_build(ctx, player, unit);
    if i64::from(cost) > i64::from(ctx.players.players[player].money) {
        return false;
    }
    // `queueCreateUnit`'s reservation, still before the money is
    // withdrawn. For an airfield the object's exit interface is the parking
    // place, which holds a space; a failed reservation refuses the queue. A
    // flight deck uses the same door for all production and holds no space.
    let mut exit_door = None;
    let mut exit_door_none_needed = false;
    let mut parking_space_reserved = false;
    for m in 0..list.objects[factory].modules.len() {
        match module_data(list, ctx, factory, m) {
            Some(ModuleData::ParkingPlaceBehavior(_)) => {
                if should_reserve_door_when_queued(ctx, unit) {
                    // `ParkingPlaceBehavior::reserveDoorForExit`.
                    match crate::parking_place::reserve_door_for_exit(list, ctx, factory, m, unit) {
                        Ok(ParkingExitDoor::Door(door)) => {
                            exit_door = Some(door);
                            parking_space_reserved = true;
                        }
                        Ok(ParkingExitDoor::NoneNeeded) => exit_door_none_needed = true,
                        Ok(ParkingExitDoor::NoneAvailable) | Err(_) => return false,
                    }
                    break;
                }
            }
            Some(ModuleData::FlightDeckBehavior(_))
                if crate::flight_deck::should_reserve_door_when_queued() =>
            {
                // `FlightDeckBehavior::reserveDoorForExit`.
                exit_door = Some(0);
                break;
            }
            _ => {}
        }
    }
    let quantity = data
        .quantity_modifiers
        .iter()
        .find(|m| {
            ctx.things
                .find_index(&m.template_name)
                .is_some_and(|t| is_equivalent_to(ctx, t, unit))
        })
        .map_or(1, |m| m.quantity);
    let p = &mut ctx.players.players[player];
    p.money -= (cost.max(0) as u32).min(p.money);
    add_to_production_queue(
        list,
        factory,
        module,
        ProductionEntry {
            unit,
            production_id,
            quantity_total: quantity,
            exit_door,
            exit_door_none_needed,
            parking_space_reserved,
            ..ProductionEntry::default()
        },
    );
    true
}

/// `ProductionUpdate::queueUpgrade`: refused if the player cannot afford
/// a player upgrade or the object has no use for an object upgrade, if it
/// is already in this queue or no button here makes it, if the player has
/// it or is making it elsewhere, or if the queue is full. The player pays
/// and has the upgrade in production.
pub(crate) fn queue_upgrade(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    upgrade: usize,
) -> io::Result<bool> {
    let module = production_module(list, ctx, factory).expect("a factory");
    let player = controlling_player(list, ctx, factory);
    let template = &ctx.upgrades.templates[upgrade];
    let (object_type, cost) = (template.upgrade_type == UPGRADE_TYPE_OBJECT, template.cost);
    let mask = template_mask(template);
    if object_type {
        if list.objects[factory].upgrades_completed & mask == mask
            || !affected_by_upgrade(list, ctx, factory, upgrade)?
        {
            return Ok(false);
        }
    } else if i64::from(ctx.players.players[player].money) < i64::from(cost) {
        return Ok(false);
    }
    let queued = production(list, ctx, factory).expect("a factory's queue");
    if queued.queue.iter().any(|e| e.upgrade == Some(upgrade))
        || !can_produce_upgrade(list, ctx, factory, upgrade)
    {
        return Ok(false);
    }
    let p = &ctx.players.players[player];
    if !object_type
        && (p.upgrades_completed & mask == mask || p.upgrades_in_progress & mask == mask)
    {
        return Ok(false);
    }
    let Some(ModuleData::ProductionUpdate(data)) = module_data(list, ctx, factory, module) else {
        unreachable!("a factory's module");
    };
    let max_queue_entries = data.max_queue_entries;
    if production(list, ctx, factory).map_or(0, |q| q.queue.len()) as i64
        >= i64::from(max_queue_entries)
    {
        return Ok(false);
    }
    let p = &mut ctx.players.players[player];
    p.money -= (cost.max(0) as u32).min(p.money);
    add_to_production_queue(
        list,
        factory,
        module,
        ProductionEntry {
            upgrade: Some(upgrade),
            ..ProductionEntry::default()
        },
    );
    // The original marks an object upgrade so too, though only its queue
    // is ever looked at for one, and nothing clears the mark.
    add_player_upgrade(list, player, upgrade, UpgradeStatus::InProduction, ctx)?;
    Ok(true)
}

/// `ProductionUpdate::update` with an upgrade done: the script engine hears
/// of it, the player or the object has it, and the entry goes.
fn finish_upgrade(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    upgrade: usize,
) -> io::Result<()> {
    let player = controlling_player(list, ctx, object);
    let id = list.objects[object].id;
    // `addMoneySpent(upgrade->calcCostToBuild(player))`, which is its cost.
    let cost = ctx.upgrades.templates[upgrade].cost;
    crate::score_keeper::add_money_spent(ctx, player, cost);
    let template = &ctx.upgrades.templates[upgrade];
    if let Some(scripts) = list.scripts.as_mut() {
        scripts
            .completed_upgrades
            .push((player, template.name.clone(), id));
    }
    remove_from_production_queue(list, object, module, 0);
    let classification = template.academy_classification;
    if template.upgrade_type == UPGRADE_TYPE_OBJECT {
        give_upgrade(list, object, template_mask(template), ctx)?;
    } else {
        add_player_upgrade(list, player, upgrade, UpgradeStatus::Complete, ctx)?;
    }
    // `getAcademyStats()->recordUpgrade( upgrade, FALSE )`.
    if let Some(stats) = crate::academy::stats(ctx, player) {
        stats.record_upgrade(classification, false);
    }
    Ok(())
}

/// `ThingTemplate::getBuildFacilityTemplate`: of the first prerequisite's
/// objects, the first one the player already owns. Only that kind of
/// factory counts for the multiple factory bonus.
fn existing_build_facility(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    unit: usize,
) -> Option<usize> {
    let prerequisite = ctx.things.templates[unit].prerequisites.first()?;
    prerequisite.units.iter().find_map(|name| {
        let facility = ctx.things.find_index(name)?;
        list.slots()
            .any(|i| {
                list.is_live(i)
                    && controlling_player(list, ctx, i) == player
                    && is_equivalent_to(ctx, list.objects[i].template, facility)
            })
            .then_some(facility)
    })
}

/// `ThingTemplate::calcTimeToBuild`, with the low energy penalty, and the
/// multiple factory bonus counted over the player's objects of the unit's
/// existing build facility template.
pub(crate) fn calc_time_to_build(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    unit: usize,
) -> i32 {
    let thing = &ctx.things.templates[unit];
    let name_key = ctx.name_keys.name_to_key(&thing.name);
    let p = &ctx.players.players[player];
    let handicap = p.handicap[1][usize::from(kind_of!(thing, "STRUCTURE"))];
    let change = p
        .production_time_changes
        .get(&name_key)
        .copied()
        .unwrap_or(0.0);
    let mut time = (thing.build_time * 30.0) as i32;
    time = (time as f32 * handicap) as i32;
    time = (time as f32 * (1.0 + change)) as i32;
    // Adjust build time based on energy supply: a true ratio, but only a
    // shortage counts, with its penalty, kept within the limits.
    let energy_percent = p.energy_supply_ratio_at(ctx.frame).min(1.0);
    let energy_short = (1.0 - energy_percent) * ctx.minefield.low_energy_penalty_modifier;
    let mut penalty_rate = (1.0 - energy_short).max(ctx.minefield.min_low_energy_production_speed);
    if energy_percent < 1.0 {
        penalty_rate = penalty_rate.min(ctx.minefield.max_low_energy_production_speed);
    }
    if penalty_rate <= 0.0 {
        penalty_rate = 0.01;
    }
    time = (time as f32 / penalty_rate) as i32;
    if BUILD_COMPLETION_NAMES[usize::from(thing.build_completion)] == "APPEARS_AT_RALLY_POINT"
        && ctx.minefield.multiple_factory > 0.0
    {
        if let Some(facility) = existing_build_facility(list, ctx, player, unit) {
            let factories = list
                .slots()
                .filter(|&i| {
                    list.is_live(i)
                        && controlling_player(list, ctx, i) == player
                        && is_equivalent_to(ctx, list.objects[i].template, facility)
                })
                .count();
            for _ in 1..factories {
                time = (time as f32 * ctx.minefield.multiple_factory) as i32;
            }
        }
    }
    time
}

/// `ProductionUpdate::updateDoors`: an opening door goes on to wait open,
/// then close, then be shut.
fn update_doors(p: &mut Production, d: &ProductionUpdateModuleData, now: u32) {
    for i in 0..DOOR_COUNT_MAX {
        let door = &mut p.doors[i];
        if door.opened_frame != 0 {
            if now.wrapping_sub(door.opened_frame) > d.door_opening_time {
                door.opened_frame = 0;
                door.wait_open_frame = now;
                p.clear_flags |= condition_bit(OPENING_FLAGS[i]);
                p.set_flags &= !condition_bit(OPENING_FLAGS[i]);
                p.set_flags |= condition_bit(WAITING_OPEN_FLAGS[i]);
                p.flags_dirty = true;
            }
        } else if door.wait_open_frame != 0 {
            if now.wrapping_sub(door.wait_open_frame) > d.door_wait_open_time && !door.hold_open {
                door.wait_open_frame = 0;
                door.closed_frame = now;
                p.clear_flags |= condition_bit(WAITING_OPEN_FLAGS[i]);
                p.set_flags &= !condition_bit(WAITING_OPEN_FLAGS[i]);
                p.set_flags |= condition_bit(CLOSING_FLAGS[i]);
                p.flags_dirty = true;
            }
        } else if door.closed_frame != 0
            && !door.hold_open
            && now.wrapping_sub(door.closed_frame) > d.door_closing_time
        {
            door.closed_frame = 0;
            p.clear_flags |= condition_bit(CLOSING_FLAGS[i]);
            p.set_flags &= !condition_bit(CLOSING_FLAGS[i]);
            p.flags_dirty = true;
        }
    }
}

/// `ProductionUpdate::setHoldDoorOpen`, by a door's number, on a factory
/// (the airfield may be none): a door held from shut begins to open.
pub(crate) fn set_hold_door_open(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    door: usize,
    hold: bool,
) {
    if door >= DOOR_COUNT_MAX {
        return;
    }
    let Some(module) = production_module(list, ctx, object) else {
        return;
    };
    let now = ctx.frame;
    let p = state(list, object, module);
    let info = &mut p.doors[door];
    info.hold_open = hold;
    if hold && info.opened_frame == 0 && info.wait_open_frame == 0 && info.closed_frame == 0 {
        info.opened_frame = now;
        p.set_flags |= condition_bit(OPENING_FLAGS[door]);
        p.flags_dirty = true;
    }
}

fn state(list: &mut ObjectList, object: usize, module: usize) -> &mut Production {
    match &mut list.objects[object].modules[module].state {
        ModuleState::Production(production) => production,
        _ => unreachable!("a factory's state"),
    }
}

/// `ProductionUpdate::addToProductionQueue`: the entry joins the queue's
/// end and, unless the drawable already shows it, `ACTIVELY_CONSTRUCTING`
/// is due at the next update (`m_setFlags`). The condition is
/// logic-visible: an open container redeploys its riders when it changes.
fn add_to_production_queue(
    list: &mut ObjectList,
    object: usize,
    module: usize,
    entry: ProductionEntry,
) {
    let showing = list.objects[object].module_conditions & condition_bit("ACTIVELY_CONSTRUCTING");
    let p = state(list, object, module);
    p.queue.push(entry);
    if showing == 0 {
        p.set_flags |= condition_bit("ACTIVELY_CONSTRUCTING");
        p.flags_dirty = true;
    }
}

/// `ProductionUpdate::removeFromProductionQueue`'s queue and model
/// condition work: the entry leaves and, once the queue is empty, a shown
/// `ACTIVELY_CONSTRUCTING` is due to clear at the next update (the caller
/// releases any parking space the entry held).
fn remove_from_production_queue(list: &mut ObjectList, object: usize, module: usize, index: usize) {
    let showing = list.objects[object].module_conditions & condition_bit("ACTIVELY_CONSTRUCTING");
    let p = state(list, object, module);
    p.queue.remove(index);
    if p.queue.is_empty() && showing != 0 {
        p.clear_flags |= condition_bit("ACTIVELY_CONSTRUCTING");
        p.set_flags &= !condition_bit("ACTIVELY_CONSTRUCTING");
        p.flags_dirty = true;
    }
}

/// `Player::allowedToBuild`: a structure needs the player's base-building
/// switch and anything else its unit-building switch. This is not
/// `Player::canBuild`: a template's buildable status, its prerequisites and
/// its limits are checked when the unit is queued, not here.
pub fn allowed_to_build(player: &Player, thing: &ThingTemplate) -> bool {
    let structure = kind_of!(thing, "STRUCTURE");
    if !player.can_build_base && structure {
        return false;
    }
    if !player.can_build_units && !structure {
        return false;
    }
    true
}

/// `ProductionUpdate::update`, with a unit or upgrade at the head: its
/// doors, the construction complete condition's time and the model
/// conditions due; then a frame's work on the head of the queue, unless
/// the factory is being sold. A unit the player is no longer allowed to
/// build is cancelled and refunded, unless it is a dozer. A unit that is
/// done keeps being overbuilt until it can get out.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let Some(ModuleData::ProductionUpdate(d)) = module_data(list, ctx, object, module) else {
        unreachable!("a factory's module");
    };
    let now = ctx.frame;
    let p = state(list, object, module);
    if d.num_door_animations > 0 {
        update_doors(p, d, now);
    }
    if p.construction_complete_frame != 0
        && now.wrapping_sub(p.construction_complete_frame) > d.construction_complete_duration
    {
        p.construction_complete_frame = 0;
        p.clear_flags |= condition_bit("CONSTRUCTION_COMPLETE");
        p.set_flags &= !condition_bit("CONSTRUCTION_COMPLETE");
        p.flags_dirty = true;
    }
    if p.flags_dirty {
        let (clear, set) = (p.clear_flags, p.set_flags);
        p.clear_flags = 0;
        p.set_flags = 0;
        p.flags_dirty = false;
        let conditions = &mut list.objects[object].module_conditions;
        *conditions = (*conditions & !clear) | set;
    }
    if state(list, object, module).queue.is_empty()
        || list.objects[object].status & status_bit!("SOLD") != 0
    {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let player = controlling_player(list, ctx, object);
    let (unit, production_id, is_unit) = {
        let entry = &state(list, object, module).queue[0];
        (entry.unit, entry.production_id, entry.upgrade.is_none())
    };
    if is_unit
        && !allowed_to_build(&ctx.players.players[player], &ctx.things.templates[unit])
        && !kind_of!(&ctx.things.templates[unit], "DOZER")
    {
        cancel_unit_create(list, ctx, object, module, production_id);
        return Ok(UPDATE_SLEEP_NONE);
    }
    let entry = &mut state(list, object, module).queue[0];
    entry.frames_under_construction += 1;
    let (frames, upgrade) = (entry.frames_under_construction, entry.upgrade);
    let total = match upgrade {
        // UpgradeTemplate::calcTimeToBuild.
        Some(upgrade) => (ctx.upgrades.templates[upgrade].build_time * 30.0) as i32,
        None => calc_time_to_build(list, ctx, player, unit),
    };
    if frames as f32 / total as f32 * 100.0 >= 100.0 {
        match upgrade {
            Some(upgrade) => finish_upgrade(list, ctx, object, module, upgrade)?,
            None => finish_unit(list, ctx, object, module, d, unit, now)?,
        }
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// The object's parking place, if it has one
/// (`getParkingPlaceBehaviorInterface`, the first behavior that has one).
fn parking_module(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<usize> {
    (0..list.objects[object].modules.len()).find(|&m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::ParkingPlaceBehavior(_))
        )
    })
}

/// `ParkingPlaceBehavior::exitObjectViaDoor` for a unit leaving a
/// parking place (a factory's or a spawner's). A space held for that door
/// takes the unit;
/// `DOOR_NONE_NEEDED` (no door) holds none. The unit then stands on the
/// hangar's internal bone, or on a helipad's `HeliPark01` bone, and its AI
/// follows the exit production path to the parking space (a helipad's
/// moves there instead). With no space to take, the original falls back to
/// the airfield's own position and orientation.
pub(crate) fn exit_parking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    made: usize,
    exit_door: Option<usize>,
) -> io::Result<()> {
    let id = list.objects[made].id;
    if let Some(door) = exit_door {
        let ModuleState::ParkingPlace(state) = &mut list.objects[object].modules[module].state
        else {
            unreachable!("a parking place");
        };
        let Some(space) = state
            .spaces
            .iter_mut()
            .find(|s| s.object_in_space == INVALID_ID && s.reserved_for_exit && s.door == door)
        else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "a parking place made a unit with no space reserved for its door",
            ));
        };
        space.object_in_space = id;
        space.reserved_for_exit = false;
    }
    let parking_offset = crate::ai::jet::parking_offset(list, ctx, made);
    let produced_at_helipad = kind_of!(
        &ctx.things.templates[list.objects[made].template],
        "PRODUCED_AT_HELIPAD"
    );
    let (hangar_internal, hangar_internal_orient, parking_space) = if produced_at_helipad {
        // `getSingleLogicalBonePosition("HeliPark01")`; without the bone the
        // airfield's position and orientation stand in.
        let (position, angle) =
            crate::parking_place::bone_position_and_angle(list, ctx, object, b"HeliPark01")?;
        (position, angle, position)
    } else {
        let info =
            crate::parking_place::reserve_space(list, ctx, object, module, id, parking_offset)?;
        let space = {
            let ModuleState::ParkingPlace(state) = &list.objects[object].modules[module].state
            else {
                unreachable!("a parking place");
            };
            state
                .spaces
                .iter()
                .find(|s| s.object_in_space == id)
                .cloned()
        };
        match (info, space) {
            // `calcPPInfo` fills `hangarInternal` from the space.
            (Some(info), Some(space)) => (
                space.hangar_start,
                space.hangar_start_orient,
                info.parking_space,
            ),
            _ => {
                let airfield = &list.objects[object];
                (airfield.position, airfield.orientation, airfield.position)
            }
        }
    };
    set_position(list, ctx, made, hangar_internal)?;
    set_orientation(list, ctx, made, hangar_internal_orient)?;
    crate::pathfind::add_object_to_pathfind_map(list, ctx, made);
    if let Some(ai) = crate::pathfind::ai_module(list, made) {
        if produced_at_helipad {
            // `getRallyPoint`: a helipad unit moves to the set point; with
            // none, the original's fallback moves to the parking space.
            let rally = list.objects[object].modules[module].rally_point;
            crate::ai::moving::ai_move_to_position(
                list,
                ctx,
                made,
                ai,
                rally.unwrap_or(parking_space),
                crate::module::CommandSource::Ai,
            )?;
        } else {
            let airfield = list.objects[object].id;
            crate::ai::moving::ai_follow_path(
                list,
                ctx,
                made,
                ai,
                vec![parking_space],
                airfield,
                crate::module::CommandSource::Ai,
                true,
            )?;
        }
    }
    Ok(())
}

/// `ProductionUpdate::update` with a unit done: each one left to make, a
/// door still unreserved is reserved (`m_exitDoor == DOOR_NONE_AVAILABLE`)
/// and opened, and the construction complete condition comes on; with the
/// door waiting open (or no animation), the unit is made on the player's
/// default team, leaves by the door, and its build is complete. The entry
/// goes once all are out.
fn finish_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    d: &ProductionUpdateModuleData,
    unit: usize,
    now: u32,
) -> io::Result<()> {
    let entry = state(list, object, module).queue[0];
    let number_to_try = entry.quantity_total - entry.quantity_produced;
    for _ in 0..number_to_try {
        // `m_exitDoor == DOOR_NONE_AVAILABLE`: a parking place reserves the
        // space now (a helipad needs none), and the other exits ported
        // reserve their one door.
        let needs_door = {
            let entry = &state(list, object, module).queue[0];
            entry.exit_door.is_none() && !entry.exit_door_none_needed
        };
        if needs_door {
            if let Some(parking) = parking_module(list, ctx, object) {
                match crate::parking_place::reserve_door_for_exit(list, ctx, object, parking, unit)?
                {
                    ParkingExitDoor::Door(door) => {
                        let entry = &mut state(list, object, module).queue[0];
                        entry.exit_door = Some(door);
                        entry.exit_door_none_needed = false;
                        entry.parking_space_reserved = true;
                    }
                    ParkingExitDoor::NoneNeeded => {
                        let entry = &mut state(list, object, module).queue[0];
                        entry.exit_door = None;
                        entry.exit_door_none_needed = true;
                        entry.parking_space_reserved = false;
                    }
                    ParkingExitDoor::NoneAvailable => continue,
                }
            } else {
                let reserved = reserve_door_for_exit(list, ctx, object, unit)?;
                let entry = &mut state(list, object, module).queue[0];
                entry.exit_door = reserved.then_some(0);
                entry.exit_door_none_needed = false;
                entry.parking_space_reserved = false;
            }
        }
        let (exit_door, none_needed) = {
            let entry = &state(list, object, module).queue[0];
            (entry.exit_door, entry.exit_door_none_needed)
        };
        // `m_exitDoor == DOOR_NONE_NEEDED` goes out with no door; no free
        // door yet waits for the next frame.
        let door = match (exit_door, none_needed) {
            (Some(door), _) => Some(door),
            (None, true) => None,
            (None, false) => continue,
        };
        let p = state(list, object, module);
        // A door number past the four the original animates has no
        // `DoorInfo`, so it is made without waiting on an animation.
        if let Some(exit_door) = door {
            if d.num_door_animations > 0 && exit_door < DOOR_COUNT_MAX {
                let door = &mut p.doors[exit_door];
                if door.opened_frame == 0 && door.wait_open_frame == 0 && door.closed_frame == 0 {
                    door.opened_frame = now;
                    p.set_flags |= condition_bit(OPENING_FLAGS[exit_door]);
                    p.flags_dirty = true;
                } else if door.wait_open_frame != 0 {
                    door.wait_open_frame = now;
                } else if door.closed_frame != 0 {
                    door.wait_open_frame = now;
                    p.clear_flags |= condition_bit(OPENING_FLAGS[exit_door])
                        | condition_bit(CLOSING_FLAGS[exit_door]);
                    p.set_flags &= !(condition_bit(OPENING_FLAGS[exit_door])
                        | condition_bit(CLOSING_FLAGS[exit_door]));
                    p.set_flags |= condition_bit(WAITING_OPEN_FLAGS[exit_door]);
                    p.flags_dirty = true;
                }
            }
        }
        if p.construction_complete_frame == 0 {
            p.construction_complete_frame = now;
            p.set_flags |= condition_bit("CONSTRUCTION_COMPLETE");
            p.flags_dirty = true;
        }
        if d.num_door_animations != 0
            && door.is_some_and(|exit_door| {
                exit_door < DOOR_COUNT_MAX && p.doors[exit_door].wait_open_frame == 0
            })
        {
            continue;
        }
        let player = controlling_player(list, ctx, object);
        let team = ctx.players.players[player].default_team;
        let made = new_object(list, ctx, unit, team, 0)?;
        list.objects[made].producer = list.objects[object].id;
        if let Some(parking) = parking_module(list, ctx, object) {
            exit_parking(list, ctx, object, parking, made, door)?;
        } else {
            exit_object_via_door(list, ctx, object, made)?;
        }
        let entry = &mut state(list, object, module).queue[0];
        entry.exit_door = None;
        entry.exit_door_none_needed = false;
        entry.parking_space_reserved = false;
        // The new unit's `VoiceCreated`, a client-only event.
        let made_id = list.objects[made].id;
        let thing = &ctx.things.templates[list.objects[made].template];
        list.fx_events.object_sound(thing, "VoiceCreated", made_id);
        // `Player::onUnitCreated`'s score.
        crate::score_keeper::add_object_built(list, ctx, player, made);
        on_unit_produced(list, ctx, player, object, made)?;
        crate::academy::record_production(list, ctx, player, made);
        on_build_complete(list, made, ctx)?;
        // The first of a batch also says its per-unit `VoiceCreate`.
        if state(list, object, module).queue[0].quantity_produced == 0 {
            let thing = &ctx.things.templates[list.objects[made].template];
            if let Some(event) = crate::fx_events::per_unit_sound(thing, b"VoiceCreate") {
                list.fx_events.push(crate::fx_events::FxEvent::Sound {
                    event: event.to_vec(),
                    object: Some(made_id),
                    position: None,
                    player: None,
                });
            }
        }
        state(list, object, module).queue[0].quantity_produced += 1;
    }
    let entry = state(list, object, module).queue[0];
    if entry.quantity_total - entry.quantity_produced == 0 {
        // `removeFromProductionQueue` gives up any parking space still
        // reserved, though a successful exit left none.
        if let (true, Some(door)) = (entry.parking_space_reserved, entry.exit_door) {
            unreserve_parking_door(list, object, door);
        }
        remove_from_production_queue(list, object, module, 0);
    }
    Ok(())
}

/// `ProductionUpdate::cancelUnitCreate`: the unit entry with the matching
/// production id is refunded at its template's current cost, released from
/// the parking space it reserved (`removeFromProductionQueue`) and removed
/// from the queue. An id no unit entry has does nothing. Upgrade entries
/// hold `PRODUCTIONID_INVALID` and are never matched.
pub fn cancel_unit_create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    module: usize,
    production_id: u32,
) {
    let index = {
        let ModuleState::Production(production) = &list.objects[factory].modules[module].state
        else {
            unreachable!("a production module");
        };
        production
            .queue
            .iter()
            .position(|e| e.upgrade.is_none() && e.production_id == production_id)
    };
    let Some(index) = index else {
        return;
    };
    let entry = state(list, factory, module).queue[index];
    let player = controlling_player(list, ctx, factory);
    let cost = crate::ai_player::calc_cost_to_build(ctx, player, entry.unit);
    let p = &mut ctx.players.players[player];
    p.money = p.money.wrapping_add(cost as u32);
    if let (true, Some(door)) = (entry.parking_space_reserved, entry.exit_door) {
        unreserve_parking_door(list, factory, door);
    }
    remove_from_production_queue(list, factory, module, index);
}

/// `ProductionUpdate::cancelUpgrade`: a player upgrade not in production
/// anywhere does nothing; otherwise the queue entry for it is refunded at
/// the template's current cost and removed, and a player upgrade is no
/// longer in production. An object upgrade's in-production mark is the
/// queue entry itself, so it is not cleared here either.
pub fn cancel_upgrade(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    module: usize,
    upgrade: usize,
) {
    let player = controlling_player(list, ctx, factory);
    let template = &ctx.upgrades.templates[upgrade];
    let object_type = template.upgrade_type == UPGRADE_TYPE_OBJECT;
    let mask = template_mask(template);
    let cost = template.cost;
    if !object_type && ctx.players.players[player].upgrades_in_progress & mask != mask {
        return;
    }
    let index = {
        let ModuleState::Production(production) = &list.objects[factory].modules[module].state
        else {
            unreachable!("a production module");
        };
        production
            .queue
            .iter()
            .position(|e| e.upgrade == Some(upgrade))
    };
    let Some(index) = index else {
        return;
    };
    remove_from_production_queue(list, factory, module, index);
    let p = &mut ctx.players.players[player];
    p.money = p.money.wrapping_add(cost as u32);
    if !object_type {
        remove_upgrade_in_production(ctx, player, upgrade);
    }
}

/// `cancelAndRefundAllProduction`: the cost of each unit and upgrade in the
/// queue goes back to the player, a unit's parking space is released where
/// one was held (`removeFromProductionQueue`), its queue emptied, and a
/// player upgrade is no longer in production.
pub fn cancel_and_refund_all_production(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let player = controlling_player(list, ctx, object);
    // Each entry leaves through `removeFromProductionQueue`, whose last
    // removal clears a shown `ACTIVELY_CONSTRUCTING`.
    let showing = list.objects[object].module_conditions & condition_bit("ACTIVELY_CONSTRUCTING");
    let queue = {
        let ModuleState::Production(state) = &mut list.objects[object].modules[module].state else {
            unreachable!("a production module");
        };
        let queue = std::mem::take(&mut state.queue);
        if !queue.is_empty() && showing != 0 {
            state.clear_flags |= condition_bit("ACTIVELY_CONSTRUCTING");
            state.set_flags &= !condition_bit("ACTIVELY_CONSTRUCTING");
            state.flags_dirty = true;
        }
        queue
    };
    for entry in queue {
        if let (true, Some(door)) = (entry.parking_space_reserved, entry.exit_door) {
            unreserve_parking_door(list, object, door);
        }
        let cost = match entry.upgrade {
            Some(upgrade) => {
                let template = &ctx.upgrades.templates[upgrade];
                let cost = template.cost;
                if template.upgrade_type != UPGRADE_TYPE_OBJECT {
                    remove_upgrade_in_production(ctx, player, upgrade);
                }
                cost
            }
            None => crate::ai_player::calc_cost_to_build(ctx, player, entry.unit),
        };
        let p = &mut ctx.players.players[player];
        p.money = p.money.wrapping_add(cost as u32);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ai_player::WorkOrder;
    use crate::body::BodyGlobals;
    use crate::minefield::MinefieldGlobals;
    use crate::object::{set_position, INVALID_ID};
    use crate::player::{NewGameContext, PlayerList};
    use crate::team::TeamFactory;
    use oxide_hour_core::dict::{Dict, DictValue};
    use oxide_hour_core::random::Random;
    use oxide_hour_data::GameData;
    use oxide_hour_formats::ini::LoadType;
    use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};

    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Airfield
  KindOf = STRUCTURE IMMOBILE
  CommandSet = AirfieldSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object PlainFactory
  KindOf = STRUCTURE IMMOBILE
  CommandSet = PlainFactorySet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Fighter
  KindOf = AIRCRAFT
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object HelipadFighter
  KindOf = AIRCRAFT PRODUCED_AT_HELIPAD
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Tank
  KindOf = VEHICLE
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
CommandButton Command_Fighter
  Command = UNIT_BUILD
  Object = Fighter
End
CommandButton Command_HelipadFighter
  Command = UNIT_BUILD
  Object = HelipadFighter
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandSet AirfieldSet
  1 = Command_Fighter
  2 = Command_HelipadFighter
End
CommandSet PlainFactorySet
  1 = Command_Tank
End
";

    /// A two-player game whose computer player can own the test factory.
    fn with_game<F>(f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
    {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            set(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut game = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut game).unwrap();
        let human = players
            .players
            .iter()
            .position(|p| p.player_type == crate::player::PlayerType::Human)
            .expect("a human player");
        let computer = players
            .players
            .iter()
            .position(|p| p.ai.is_some())
            .expect("a computer player");
        players.players[computer].can_build_units = true;
        players.players[computer].can_build_base = true;
        let mut list = ObjectList::default();
        let mut random = Random::new(1);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: data.active_ai_data(),
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: None,
            art: None,
        };
        crate::pathfind::new_map(&mut list, &ctx);
        crate::ai_player::new_map(&mut list, &mut ctx).unwrap();
        f(&mut list, &mut ctx, human, computer);
    }

    fn spawn(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        name: &[u8],
        team: usize,
        pos: [f32; 3],
    ) -> usize {
        let template = ctx.things.find_index(name).expect("a template");
        let object = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, object, pos).unwrap();
        object
    }

    fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
        ctx.things.find_index(name).expect("a template")
    }

    /// The airfield's parking place, with its 1x1 spaces built (no art, so
    /// each bone falls back to the object's own transform).
    fn build_parking(list: &mut ObjectList, ctx: &NewObjectContext<'_>, airfield: usize) -> usize {
        let module = list.objects[airfield]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
            .expect("a parking place");
        crate::parking_place::build_info(list, ctx, airfield, module).unwrap();
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        assert!(state.got_info);
        assert_eq!(state.spaces.len(), 1);
        module
    }

    /// `requestUniqueUnitID` and then `queueCreateUnit`, as callers take
    /// the id before the call.
    fn enqueue(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        factory: usize,
        unit: usize,
    ) -> bool {
        let id = request_unique_unit_id(list, ctx, factory);
        queue_create_unit(list, ctx, factory, unit, id)
    }

    fn park_in_first_space(list: &mut ObjectList, airfield: usize, module: usize, jet: usize) {
        let id = list.objects[jet].id;
        let ModuleState::ParkingPlace(state) = &mut list.objects[airfield].modules[module].state
        else {
            unreachable!("a parking place");
        };
        state.spaces[0].object_in_space = id;
    }

    #[test]
    fn a_full_airfield_refuses_a_queued_aircraft_until_its_space_is_free() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let jet = spawn(list, ctx, b"Fighter", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            park_in_first_space(list, airfield, module, jet);
            let fighter = template(ctx, b"Fighter");
            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());

            // A dead occupant is free to the const query, without the
            // airfield's update having purged it. The accepted queue's
            // `reserveDoorForExit` then purges the dead as the original
            // does, and holds the space for the exit.
            list.objects[jet].effectively_dead = true;
            assert!(enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            let queued = production(list, ctx, airfield).unwrap();
            assert_eq!(queued.queue.len(), 1);
            assert_eq!(queued.queue[0].unit, fighter);
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
            assert!(state.spaces[0].reserved_for_exit);
        });
    }

    #[test]
    fn a_helipad_unit_is_accepted_while_a_space_is_occupied() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let jet = spawn(list, ctx, b"Fighter", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            park_in_first_space(list, airfield, module, jet);
            let helipad_fighter = template(ctx, b"HelipadFighter");

            assert!(enqueue(list, ctx, airfield, helipad_fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            let queued = production(list, ctx, airfield).unwrap();
            assert_eq!(queued.queue.len(), 1);
            assert_eq!(queued.queue[0].unit, helipad_fighter);
        });
    }

    #[test]
    fn a_space_reserved_for_exit_is_unavailable() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            let ModuleState::ParkingPlace(state) =
                &mut list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            state.spaces[0].object_in_space = INVALID_ID;
            state.spaces[0].reserved_for_exit = true;
            let fighter = template(ctx, b"Fighter");
            for b in crate::command_button::command_buttons_of(list, ctx, airfield) {
                eprintln!(
                    "dbg button {b}: command {} thing {:?}",
                    oxide_hour_data::command::GUI_COMMAND_NAMES[ctx.commands.buttons[b].command],
                    ctx.commands.buttons[b].thing_template,
                );
            }
            eprintln!(
                "dbg can_units {} can_base {} buildable {} prereq {:?} max {} possible {}",
                ctx.players.players[computer].can_build_units,
                ctx.players.players[computer].can_build_base,
                ctx.things.templates[fighter].buildable,
                ctx.things.templates[fighter].prerequisites,
                ctx.things.templates[fighter].max_simultaneous_of_type,
                crate::ai_player::is_possible_to_make_unit(list, ctx, airfield, fighter),
            );

            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
        });
    }

    #[test]
    fn unbuilt_parking_info_refuses_non_helipad_units_and_accepts_helipad_units() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let fighter = template(ctx, b"Fighter");
            let helipad_fighter = template(ctx, b"HelipadFighter");

            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());

            assert!(enqueue(list, ctx, airfield, helipad_fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            let queued = production(list, ctx, airfield).unwrap();
            assert_eq!(queued.queue.len(), 1);
            assert_eq!(queued.queue[0].unit, helipad_fighter);
        });
    }

    #[test]
    fn a_refused_ai_order_stays_unbound_until_a_parking_space_frees() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            ctx.players.players[computer].can_build_units = true;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let jet = spawn(list, ctx, b"Fighter", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            park_in_first_space(list, airfield, module, jet);
            let airfield_id = list.objects[airfield].id;
            ctx.players.players[computer].build_list = vec![BuildListInfo {
                template_name: b"Airfield".to_vec(),
                object_id: airfield_id,
                is_initially_built: true,
                ..BuildListInfo::default()
            }];
            let fighter = template(ctx, b"Fighter");
            let mut order = WorkOrder {
                thing: fighter,
                factory: INVALID_ID,
                num_required: 1,
                required: true,
                ..WorkOrder::default()
            };

            // The full deck refuses the unit, so `startTraining` must leave
            // the order waiting for the factory instead of binding it.
            crate::ai_player::start_training(list, ctx, computer, &mut order, true);
            assert_eq!(order.factory, INVALID_ID);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());

            // Once the space is free a retry binds the order and queues.
            list.objects[jet].effectively_dead = true;
            crate::ai_player::start_training(list, ctx, computer, &mut order, true);
            assert_eq!(order.factory, airfield_id);
            assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);
        });
    }

    #[test]
    fn a_factory_without_parking_places_still_queues() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let factory = spawn(list, ctx, b"PlainFactory", team, [500.0, 500.0, 0.0]);
            let tank = template(ctx, b"Tank");

            assert!(enqueue(list, ctx, factory, tank));
            assert_eq!(ctx.players.players[computer].money, 900);
            let queued = production(list, ctx, factory).unwrap();
            assert_eq!(queued.queue.len(), 1);
            assert_eq!(queued.queue[0].unit, tank);
        });
    }

    /// `addToProductionQueue` sets `ACTIVELY_CONSTRUCTING` unless the art
    /// shows it and `removeFromProductionQueue` clears it once the queue is
    /// empty, both through `m_setFlags` / `m_clearFlags` that `update`
    /// applies; each tests the art as it is, not the flags due.
    #[test]
    fn the_queue_sets_actively_constructing_at_the_next_update() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let factory = spawn(list, ctx, b"PlainFactory", team, [500.0, 500.0, 0.0]);
            let module = production_module(list, ctx, factory).expect("a production module");
            let tank = template(ctx, b"Tank");
            let constructing = condition_bit("ACTIVELY_CONSTRUCTING");
            let shows = |list: &ObjectList| list.objects[factory].module_conditions & constructing;

            // Queued and cancelled before an update: the art did not show
            // it yet, so nothing is due to clear and the set still lands.
            assert!(enqueue(list, ctx, factory, tank));
            assert_eq!(shows(list), 0, "not until the update");
            let id = production(list, ctx, factory).unwrap().queue[0].production_id;
            cancel_unit_create(list, ctx, factory, module, id);
            update(list, ctx, factory, module).unwrap();
            assert_eq!(shows(list), constructing);

            // Queued again while shown, nothing is due; cancelled, the empty
            // queue clears it at the next update.
            assert!(enqueue(list, ctx, factory, tank));
            assert!(!production(list, ctx, factory).unwrap().flags_dirty);
            let id = production(list, ctx, factory).unwrap().queue[0].production_id;
            cancel_unit_create(list, ctx, factory, module, id);
            assert_eq!(shows(list), constructing, "not until the update");
            update(list, ctx, factory, module).unwrap();
            assert_eq!(shows(list), 0);
        });
    }

    #[test]
    fn queueing_reserves_the_one_parking_space_until_cancelled() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            let queue_module = production_module(list, ctx, airfield).expect("a production module");
            let fighter = template(ctx, b"Fighter");

            // The first aircraft is accepted and charged, and its queue
            // reserves the airfield's only space.
            assert!(enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            assert!(state.spaces[0].reserved_for_exit);
            assert_eq!(state.spaces[0].object_in_space, INVALID_ID);

            // The second is refused before the money is withdrawn, because
            // the first holds the only space.
            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);

            // Cancelling the first refunds it and frees the space.
            cancel_and_refund_all_production(list, ctx, airfield, queue_module);
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            assert!(!state.spaces[0].reserved_for_exit);

            // A new queue now succeeds and reserves it again.
            assert!(enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            let queued = production(list, ctx, airfield).unwrap();
            assert_eq!(queued.queue.len(), 1);
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            assert!(state.spaces[0].reserved_for_exit);
        });
    }

    #[test]
    fn a_script_disabled_or_unpowered_factory_refuses_before_parking_or_money() {
        with_game(|list, ctx, _human, computer| {
            let team = ctx.players.players[computer].default_team.unwrap();
            ctx.players.players[computer].money = 1000;
            let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 500.0, 0.0]);
            let module = build_parking(list, ctx, airfield);
            let fighter = template(ctx, b"Fighter");

            // `Enabled = No` and `Powered = No` set these script status
            // bits; `canMakeUnit` refuses the factory before the queue,
            // parking reservation or money is touched.
            crate::properties::set_script_status(
                list,
                airfield,
                OBJECT_STATUS_SCRIPT_DISABLED,
                true,
                ctx,
            );
            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state
            else {
                unreachable!("a parking place");
            };
            assert!(!state.spaces[0].reserved_for_exit);

            crate::properties::set_script_status(
                list,
                airfield,
                OBJECT_STATUS_SCRIPT_DISABLED,
                false,
                ctx,
            );
            crate::properties::set_script_status(
                list,
                airfield,
                OBJECT_STATUS_SCRIPT_UNPOWERED,
                true,
                ctx,
            );
            assert!(!enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 1000);
            assert!(production(list, ctx, airfield).unwrap().queue.is_empty());

            crate::properties::set_script_status(
                list,
                airfield,
                OBJECT_STATUS_SCRIPT_UNPOWERED,
                false,
                ctx,
            );
            assert!(enqueue(list, ctx, airfield, fighter));
            assert_eq!(ctx.players.players[computer].money, 900);
            assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);
        });
    }
}
