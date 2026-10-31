// Based on EA's ProductionUpdate.cpp and .h and ThingTemplate.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ProductionUpdate`: the queue of units a factory is making. Units are
//! only queued by computer players after a dozer so far, and finishing
//! one is not ported. Upgrades and the factory's doors, whose animations
//! are the drawable's until a unit comes out, are not ported either.
use crate::contain::is_equivalent_to;
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::thing::BUILD_COMPLETION_NAMES;
use std::io;

/// `ProductionEntry`, for a unit.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProductionEntry {
    /// `m_objectToProduce`.
    pub unit: usize,
    pub production_id: u32,
    pub frames_under_construction: i32,
    pub quantity_total: i32,
    pub quantity_produced: i32,
}

/// `ProductionUpdate`'s queue, from its head.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Production {
    pub queue: Vec<ProductionEntry>,
    /// `m_uniqueID`.
    pub unique_id: u32,
}

impl Default for Production {
    fn default() -> Self {
        Self {
            queue: Vec::new(),
            unique_id: 1,
        }
    }
}

impl Production {
    /// `countUnitTypeInQueue`.
    pub fn count_unit_type_in_queue(&self, unit: usize) -> usize {
        self.queue.iter().filter(|e| e.unit == unit).count()
    }
}

/// `getProductionUpdateInterface`: the object's production module.
pub(crate) fn production_module(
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
pub(crate) fn production<'a>(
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

/// `ProductionUpdate::update`, as far as an empty queue and a unit being
/// made: the head of the queue counts a frame. (A dozer in the queue is
/// never cancelled, though the player may not be allowed to build it, and
/// no script sells a factory.) A unit that may be finished is not ported.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
) -> io::Result<u32> {
    let ModuleState::Production(production) = &mut list.objects[object].modules[module].state
    else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    let Some(entry) = production.queue.first_mut() else {
        return Ok(UPDATE_SLEEP_NONE);
    };
    entry.frames_under_construction += 1;
    let (frames, unit) = (entry.frames_under_construction, entry.unit);
    let player = controlling_player(list, ctx, object);
    if frames >= calc_time_to_build(list, ctx, player, unit) {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a factory finishing a unit is not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
}

/// `cancelAndRefundAllProduction`: the cost of each unit in the queue goes
/// back to the player, its queue emptied.
pub(crate) fn cancel_and_refund_all_production(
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
        let cost = crate::ai_player::calc_cost_to_build(ctx, player, entry.unit);
        let p = &mut ctx.players.players[player];
        p.money = p.money.wrapping_add(cost as u32);
    }
}
