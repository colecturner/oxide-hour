// Based on EA's ProductionUpdate.cpp and .h and ThingTemplate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ProductionUpdate`: the queue of units a factory is making, its doors
//! and what it puts out of them. Units are only queued by computer players
//! after a dozer so far; upgrades by scripts and computer players.
use crate::ai_team::on_unit_produced;
use crate::art::condition_bit;
use crate::command_button::can_produce_upgrade;
use crate::contain::is_equivalent_to;
use crate::death::status_bit;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{new_object, NewObjectContext, ObjectList};
use crate::spawn::{exit_object_via_door, reserve_door_for_exit};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{
    add_player_upgrade, affected_by_upgrade, controlling_player, give_upgrade, module_data,
    on_build_complete, remove_upgrade_in_production, template_mask, UpgradeStatus,
};
use iron_dunes_data::module::{ModuleData, ProductionUpdateModuleData};
use iron_dunes_data::thing::BUILD_COMPLETION_NAMES;
use iron_dunes_data::upgrade::UPGRADE_TYPE_OBJECT;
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
    /// `m_exitDoor`: whether a door is reserved. The exits ported have one
    /// door.
    pub exit_door_reserved: bool,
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

/// `requestUniqueUnitID` and `queueCreateUnit`, past `canMakeUnit`: the
/// player pays, no more than it has, and an entry joins the queue's end,
/// with the quantity of the first modifier for a template like the unit
/// (the rest of the units are free). A factory with parking places would
/// reserve a door for the aircraft they keep, not for the dozers queued
/// so far.
pub(crate) fn queue_create_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    unit: usize,
    cost: i32,
) {
    let module = production_module(list, ctx, factory).expect("a factory");
    let Some(ModuleData::ProductionUpdate(data)) = module_data(list, ctx, factory, module) else {
        unreachable!("a factory's module");
    };
    let quantity = data
        .quantity_modifiers
        .iter()
        .find(|m| {
            ctx.things
                .find_index(&m.template_name)
                .is_some_and(|t| is_equivalent_to(ctx, t, unit))
        })
        .map_or(1, |m| m.quantity);
    let player = controlling_player(list, ctx, factory);
    let p = &mut ctx.players.players[player];
    p.money -= (cost.max(0) as u32).min(p.money);
    let ModuleState::Production(production) = &mut list.objects[factory].modules[module].state
    else {
        unreachable!("a factory's state");
    };
    let production_id = production.unique_id;
    production.unique_id += 1;
    production.queue.push(ProductionEntry {
        unit,
        production_id,
        quantity_total: quantity,
        ..ProductionEntry::default()
    });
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
    state(list, factory, module).queue.push(ProductionEntry {
        upgrade: Some(upgrade),
        ..ProductionEntry::default()
    });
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
    let template = &ctx.upgrades.templates[upgrade];
    if let Some(scripts) = list.scripts.as_mut() {
        scripts
            .completed_upgrades
            .push((player, template.name.clone(), id));
    }
    state(list, object, module).queue.remove(0);
    if template.upgrade_type == UPGRADE_TYPE_OBJECT {
        give_upgrade(list, object, template_mask(template), ctx)
    } else {
        add_player_upgrade(list, player, upgrade, UpgradeStatus::Complete, ctx)
    }
}

/// `ThingTemplate::calcTimeToBuild`, with the low energy penalty, and with
/// every factory of the player taken as the unit's kind of factory for
/// the multiple factory bonus.
pub(crate) fn calc_time_to_build(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    unit: usize,
) -> i32 {
    let thing = &ctx.things.templates[unit];
    let name_key = ctx.name_keys.name_to_key(&thing.name);
    let p = &ctx.players.players[player];
    let handicap = p.handicap[1][usize::from(is_kind_of(thing, "STRUCTURE"))];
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
    let energy_percent = p.energy_supply_ratio().min(1.0);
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
        let factories = (0..list.objects.len())
            .filter(|&i| {
                list.is_live(i)
                    && controlling_player(list, ctx, i) == player
                    && production_module(list, ctx, i).is_some()
            })
            .count();
        for _ in 1..factories {
            time = (time as f32 * ctx.minefield.multiple_factory) as i32;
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

/// `ProductionUpdate::update`, with a unit or upgrade at the head: its
/// doors, the construction complete condition's time and the model
/// conditions due; then a frame's work on the head of the queue, unless
/// the factory is being sold. (A dozer in the queue is never cancelled,
/// though the player may not be allowed to build it, and no script yet
/// disallows anything else.) A unit that is done keeps being overbuilt
/// until it can get out.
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
        || list.objects[object].status & status_bit("SOLD") != 0
    {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let entry = &mut state(list, object, module).queue[0];
    entry.frames_under_construction += 1;
    let (frames, unit, upgrade) = (entry.frames_under_construction, entry.unit, entry.upgrade);
    let player = controlling_player(list, ctx, object);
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

/// `ProductionUpdate::update` with a unit done: each one left to make, a
/// door is reserved and opened, and the construction complete condition
/// comes on; with the door waiting open (or no animation), the unit is
/// made on the player's default team, leaves by the door, and its build
/// is complete. The entry goes once all are out.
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
        if !state(list, object, module).queue[0].exit_door_reserved {
            let reserved = reserve_door_for_exit(list, ctx, object)?;
            state(list, object, module).queue[0].exit_door_reserved = reserved;
        }
        if !state(list, object, module).queue[0].exit_door_reserved {
            continue;
        }
        let p = state(list, object, module);
        let door = &mut p.doors[0];
        if d.num_door_animations > 0 {
            if door.opened_frame == 0 && door.wait_open_frame == 0 && door.closed_frame == 0 {
                door.opened_frame = now;
                p.set_flags |= condition_bit(OPENING_FLAGS[0]);
                p.flags_dirty = true;
            } else if door.wait_open_frame != 0 {
                door.wait_open_frame = now;
            } else if door.closed_frame != 0 {
                door.wait_open_frame = now;
                p.clear_flags |= condition_bit(OPENING_FLAGS[0]) | condition_bit(CLOSING_FLAGS[0]);
                p.set_flags &= !(condition_bit(OPENING_FLAGS[0]) | condition_bit(CLOSING_FLAGS[0]));
                p.set_flags |= condition_bit(WAITING_OPEN_FLAGS[0]);
                p.flags_dirty = true;
            }
        }
        if p.construction_complete_frame == 0 {
            p.construction_complete_frame = now;
            p.set_flags |= condition_bit("CONSTRUCTION_COMPLETE");
            p.flags_dirty = true;
        }
        if d.num_door_animations != 0 && p.doors[0].wait_open_frame == 0 {
            continue;
        }
        let player = controlling_player(list, ctx, object);
        let team = ctx.players.players[player].default_team;
        let made = new_object(list, ctx, unit, team, 0)?;
        list.objects[made].producer = list.objects[object].id;
        exit_object_via_door(list, ctx, object, made)?;
        state(list, object, module).queue[0].exit_door_reserved = false;
        on_unit_produced(list, ctx, player, object, made)?;
        on_build_complete(list, made, ctx)?;
        state(list, object, module).queue[0].quantity_produced += 1;
    }
    let entry = state(list, object, module).queue[0];
    if entry.quantity_total - entry.quantity_produced == 0 {
        state(list, object, module).queue.remove(0);
    }
    Ok(())
}

/// `cancelAndRefundAllProduction`: the cost of each unit and upgrade in the
/// queue goes back to the player, its queue emptied, and a player upgrade
/// is no longer in production.
pub fn cancel_and_refund_all_production(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) {
    let player = controlling_player(list, ctx, object);
    let ModuleState::Production(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("a production module");
    };
    for entry in std::mem::take(&mut state.queue) {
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
