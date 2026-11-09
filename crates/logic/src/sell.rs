// Based on EA's BuildAssistant.cpp and Player.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Selling structures (`Player::sellEverythingUnderTheSun`,
//! `BuildAssistant::sellObject` and `BuildAssistant::update`'s sell list).
use crate::body::is_faction_structure;
use crate::game_logic::is_kind_of;
use crate::object::{NewObjectContext, ObjectList, SellInfo};
use crate::upgrade::{controlling_player, module_data};
use iron_dunes_core::fast_math::{fast_float2long_round, fast_float_trunc};
use iron_dunes_data::module::ModuleData;
use std::io;

/// `OBJECT_STATUS_UNSELECTABLE`.
const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `FRAMES_TO_ALLOW_SCAFFOLD`: `LOGICFRAMES_PER_SECOND * 1.5f`.
const FRAMES_TO_ALLOW_SCAFFOLD: u32 = 45;
/// `TOTAL_FRAMES_TO_SELL_OBJECT`: `LOGICFRAMES_PER_SECOND * 3.0f`.
const TOTAL_FRAMES_TO_SELL_OBJECT: f32 = 90.0;
/// The per-frame construction loss, `100.0f / TOTAL_FRAMES_TO_SELL_OBJECT`.
const CONSTRUCTION_PER_FRAME: f32 = 100.0 / TOTAL_FRAMES_TO_SELL_OBJECT;
/// The construction percent at which the sale completes.
const SOLD_CONSTRUCTION_PERCENT: f32 = -50.0;

/// `REAL_TO_UNSIGNEDINT`: the original truncates with `fast_float_trunc`
/// before converting the now integral value.
fn real_to_unsigned_int(value: f32) -> u32 {
    fast_float2long_round(fast_float_trunc(value)) as u32
}

/// The contain module `Object::getContain` would return, and only the one
/// the sell code needs to tell apart.
enum SellingContain {
    /// `OpenContain::onSelling`: order everyone out.
    Open,
    /// `GarrisonContain::onSelling`.
    Garrison,
    /// `TunnelContain::onSelling`.
    Tunnel,
}

/// `ContainModuleInterface::onSelling` of the object's contain module.
/// `GarrisonContain` empties itself before the base class orders anyone
/// left out; `TunnelContain` only kicks everyone out when it is the last
/// tunnel, then unregisters itself so that selling the last two at once
/// cannot cave in the riders.
fn on_selling(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let contain = match crate::contain::contain_module_data(list, ctx, object) {
        Some(ModuleData::GarrisonContain(_)) => SellingContain::Garrison,
        Some(ModuleData::TunnelContain(_)) => SellingContain::Tunnel,
        Some(_) => SellingContain::Open,
        // `getContain()` is null for an object with no contain module.
        None => return Ok(()),
    };
    match contain {
        SellingContain::Garrison => {
            crate::capture::remove_all_contained(list, ctx, object, false)?;
            crate::contain::order_all_passengers_to_exit(list, ctx, object, false)
        }
        SellingContain::Tunnel => {
            let player = controlling_player(list, ctx, object);
            // `friend_getTunnelCount() == 1`: the last tunnel ejects its
            // riders before unregistering, so no cave-in kills them.
            let last = ctx.players.players[player]
                .tunnel_system
                .as_ref()
                .is_some_and(|tunnels| tunnels.tunnel_ids.len() == 1);
            if last {
                // `TunnelContain::removeAllContained(FALSE)` walks the
                // shared tracker's riders; each leaves by the tunnel path.
                let riders = ctx.players.players[player]
                    .tunnel_system
                    .as_ref()
                    .map(|tunnels| tunnels.contained.clone())
                    .unwrap_or_default();
                for rider in riders {
                    crate::contain::remove_from_contain(list, ctx, object, rider)?;
                }
            }
            crate::contain::on_tunnel_destroyed(list, ctx, object)
        }
        SellingContain::Open => {
            crate::contain::order_all_passengers_to_exit(list, ctx, object, false)
        }
    }
}

/// `BuildAssistant::sellObject`'s parking-place loop: only the first
/// behavior module with a parking interface acts. `FlightDeckBehavior` is
/// a `ParkingPlaceBehavior` too, and its `onDie` is exactly its
/// `killAllParkedUnits` (`reference/ea-FlightDeckBehavior.cpp:1045-1077`).
fn kill_parked_units(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    for module in 0..list.objects[object].modules.len() {
        match module_data(list, ctx, object, module) {
            Some(ModuleData::ParkingPlaceBehavior(_)) => {
                return crate::parking_place::kill_all_parked_units(list, ctx, object, module);
            }
            Some(ModuleData::FlightDeckBehavior(data)) => {
                return crate::flight_deck::on_die(list, ctx, object, module, data);
            }
            _ => {}
        }
    }
    Ok(())
}

/// `BuildAssistant::sellObject`: start selling a structure. A non-structure
/// or an object already in the sell list is left alone.
pub fn sell_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let (id, template) = {
        let o = &list.objects[object];
        (o.id, o.template)
    };
    if !is_kind_of(&ctx.things.templates[template], "STRUCTURE") {
        return Ok(());
    }
    if list.sell_list.iter().any(|sell| sell.id == id) {
        return Ok(());
    }

    // Just below complete, so the countdown has somewhere to start.
    list.objects[object].construction_percent = 99.9;
    // `m_sellList.push_front`.
    list.sell_list.insert(
        0,
        SellInfo {
            id,
            sell_frame: ctx.frame,
        },
    );
    list.objects[object].status |= OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE;
    // For everybody, unselect it now: selection is a logic property, and
    // each player's temporary selection group takes its selected objects out
    // of their persistent AI groups before being destroyed
    // (`reference/ea-BuildAssistant.cpp:1548-1550`,
    // `reference/ea-GameLogic.cpp:2670-2726`).
    crate::dispatch::selection::deselect_object_from_all_players(list, ctx, object);

    // Refund anything this structure was producing at the start of the
    // sale, and again when the sale completes.
    if let Some(module) = crate::production::production_module(list, ctx, object) {
        crate::production::cancel_and_refund_all_production(list, ctx, object, module);
    }

    // `Object::getContain()->onSelling`, module by module.
    on_selling(list, ctx, object)?;

    // Stop attacking or doing anything else.
    crate::ai_player::ai_idle(list, ctx, object)?;

    // The first parking place kills whatever is parked on it.
    kill_parked_units(list, ctx, object)?;

    // Destroy this structure's mines now. The original walks its object
    // list newest first because structures keep no list of their mines.
    let mines: Vec<usize> = (0..list.objects.len())
        .rev()
        .filter(|&mine| {
            let o = &list.objects[mine];
            o.producer == id && is_kind_of(&ctx.things.templates[o.template], "MINE")
        })
        .collect();
    for mine in mines {
        crate::destroy::destroy_object(list, ctx, mine)?;
    }
    Ok(())
}

/// `Player::sellEverythingUnderTheSun`: its `iterateObjects` order over
/// the team prototypes, their team instances and their members, selling
/// every faction structure, command center and `FS_POWER` structure.
pub fn sell_everything_under_the_sun(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    // `Player::iterateObjects` walks the player's team prototypes in list
    // order, each prototype's instances newest first, and each team's
    // members newest first.
    let objects = {
        let player_data = &ctx.players.players[player];
        let mut objects = Vec::new();
        for &prototype in &player_data.team_prototypes {
            for &team in &ctx.teams.prototypes[prototype].instances {
                objects.extend_from_slice(&ctx.teams.teams[team].members);
            }
        }
        objects
    };
    for object in objects {
        let template = list.objects[object].template;
        let thing = &ctx.things.templates[template];
        if is_faction_structure(thing)
            || is_kind_of(thing, "COMMANDCENTER")
            || is_kind_of(thing, "FS_POWER")
        {
            sell_object(list, ctx, object)?;
        }
    }
    Ok(())
}

/// `BuildAssistant::update`'s sell list: objects that are gone leave at
/// once; the others lose construction for the 45-frame scaffold delay,
/// then `100/90` a frame, and at `-50` refund, cancel production, and are
/// destroyed. Sale money is not scored.
pub fn update_sell_list(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
    let mut index = 0;
    while index < list.sell_list.len() {
        let sell = list.sell_list[index];
        let Some(object) = list.find(sell.id) else {
            // Destroyed by other means during the sale: no refund.
            list.sell_list.remove(index);
            continue;
        };

        if ctx.frame.wrapping_sub(sell.sell_frame) >= FRAMES_TO_ALLOW_SCAFFOLD {
            list.objects[object].construction_percent -= CONSTRUCTION_PER_FRAME;
            // The model conditions follow the construction percent and
            // `SOLD` in `art::model_condition`; the drawable's animation
            // speed is the client's.
        }

        if list.objects[object].construction_percent <= SOLD_CONSTRUCTION_PERCENT {
            let player = controlling_player(list, ctx, object);
            let template = list.objects[object].template;
            let refund = ctx.things.templates[template].refund_value;
            let sell_value = if refund != 0 {
                u32::from(refund)
            } else {
                let cost = crate::ai_player::calc_cost_to_build(ctx, player, template);
                real_to_unsigned_int(cost as f32 * list.sell_percentage)
            };
            let player_data = &mut ctx.players.players[player];
            player_data.money = player_data.money.wrapping_add(sell_value);
            // `addMoneyEarned` stays commented out in the original.

            if let Some(module) = crate::production::production_module(list, ctx, object) {
                crate::production::cancel_and_refund_all_production(list, ctx, object, module);
            }

            crate::destroy::destroy_object(list, ctx, object)?;
            list.sell_list.remove(index);
            continue;
        }

        index += 1;
    }
    Ok(())
}
