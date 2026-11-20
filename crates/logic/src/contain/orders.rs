// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Orders a container gives its riders, and capture:
//! `orderAllPassengersToExit`, `ToIdle`, `ToHackInternet`,
//! `isSpecificRiderFreeToExit`, `TransportContain::onCapture` and
//! `TunnelContain::onCapture` (OpenContain.cpp, TransportContain.cpp,
//! TunnelContain.cpp).

use super::*;

/// `TransportContain::isSpecificRiderFreeToExit`: `getAiFreeToExit` stops
/// anyone leaving a dead delivery craft, or one not over its target, or a
/// Chinook not landed, unless it drops riders that can rappel. Anyone may
/// leave what flies; otherwise a rider needs an AI and a locomotor that
/// can stand where the container is (an amphibious transport), on the
/// container's layer.
pub(crate) fn is_specific_rider_free_to_exit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) -> io::Result<bool> {
    // `GarrisonContain` does not override `OpenContain::reserveDoorForExit`,
    // which answers `DOOR_1` without asking this question. A garrison rider
    // may therefore leave even where no locomotor can stand (a cliff bunker),
    // because `exitObjectViaDoor` moves its start point to one that can.
    if garrison_module(list, ctx, container).is_some() {
        return Ok(true);
    }
    let thing = &ctx.things.templates[list.objects[container].template];
    if let Some(ai) = ai_module(list, container) {
        let ModuleKind::Behavior(i) = list.objects[container].modules[ai].kind else {
            unreachable!("an AI behavior");
        };
        if thing.behavior_modules[i].name == b"DeliverPayloadAIUpdate"
            && (list.objects[container].effectively_dead
                || !crate::ai::deliver::free_to_exit(list, container, ai))
        {
            return Ok(false);
        }
        if let ModuleState::Ai(state) = &list.objects[container].modules[ai].state {
            use crate::module::ChinookFlightStatus::{DoingCombatDrop, Landed};
            let rappels = kind_of!(
                &ctx.things.templates[list.objects[rider].template],
                "CAN_RAPPEL"
            );
            if state
                .chinook
                .is_some_and(|status| status != Landed && !(status == DoingCombatDrop && rappels))
            {
                return Ok(false);
            }
        }
        if current_locomotor_surfaces(list, ctx, container, ai)
            .is_some_and(|surfaces| surfaces & surface!("AIR") != 0)
        {
            return Ok(true);
        }
    }
    let Some(ai) = ai_module(list, rider) else {
        return Ok(false);
    };
    let Some(surfaces) = current_locomotor_surfaces(list, ctx, rider, ai) else {
        return Ok(false);
    };
    Ok(valid_movement_terrain_on_layer(
        list,
        list.objects[container].layer,
        surfaces,
        list.objects[container].position,
    ))
}

/// `OpenContain::orderAllPassengersToIdle`: each rider with an AI is told
/// to idle (`ActiveBody::onSubdualChange` when a container is subdued).
pub fn order_all_passengers_to_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    // `getContainedItemsList` forwards while an overlord redirects.
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        let has_ai = list.objects[rider]
            .modules
            .iter()
            .any(|m| matches!(m.state, ModuleState::Ai(_)));
        if has_ai {
            crate::ai_player::ai_idle_from(list, ctx, rider, CommandSource::Ai)?;
        }
    }
    Ok(())
}

/// `OpenContain::orderAllPassengersToHackInternet`: an Internet Center
/// whose subdual has cleared tells each `MONEY_HACKER` rider with an AI to
/// hack again (`ActiveBody::onSubdualChange`). `ai_hack_internet` handles a
/// rider without a `HackInternetAIUpdate`, as `privateHackInternet` does.
pub fn order_all_passengers_to_hack_internet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
) -> io::Result<()> {
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        if !kind_of!(
            &ctx.things.templates[list.objects[rider].template],
            "MONEY_HACKER"
        ) {
            continue;
        }
        let Some(module) = list.objects[rider]
            .modules
            .iter()
            .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        else {
            continue;
        };
        crate::ai::hack::ai_hack_internet(list, ctx, rider, module, CommandSource::Ai)?;
    }
    Ok(())
}

/// `TransportContain::onCapture`, and `RiderChangeContain::onCapture`
/// which extends it unchanged. A captured transport that was sniped
/// (`DISABLED_UNMANNED`) puts everyone out at once, or the next one out
/// would take it back; otherwise every passenger is told to leave
/// through its AI, one update at a time. `capture::on_capture` calls this
/// for both `TransportContain` and `RiderChangeContain`.
pub fn transport_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    old_owner: usize,
    new_owner: usize,
) -> io::Result<()> {
    if old_owner == new_owner {
        return Ok(());
    }
    if list.objects[container].disabled_mask & DISABLED_UNMANNED != 0 {
        // `removeAllContained()` without exposing stealth units.
        crate::capture::remove_all_contained(list, ctx, container, false)
    } else {
        order_all_passengers_to_exit(list, ctx, container, false)
    }
}

/// `OpenContain::orderAllPassengersToExit`, with the command source the
/// original caller passes. Callers whose retail source is `CMD_FROM_AI`
/// keep the plain form; the AI's `privateEvacuate` and
/// `AIGroup::groupEvacuate` use [`order_all_passengers_to_exit_from`].
pub fn order_all_passengers_to_exit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    instantly: bool,
) -> io::Result<()> {
    order_all_passengers_to_exit_from(list, ctx, container, instantly, CommandSource::Ai)
}

/// `OpenContain::orderAllPassengersToExit` with `commandSource`, with
/// `TunnelContain`'s override that does nothing for a player with no tunnel
/// system. Each rider with an AI is told to leave by this container; the original takes the
/// next rider before the AI can change the list, mirrored here by walking a
/// copy.
pub fn order_all_passengers_to_exit_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    instantly: bool,
    source: CommandSource,
) -> io::Result<()> {
    if has_tunnel_contain(list, ctx, container) && tunnel_system(list, ctx, container).is_none() {
        return Ok(());
    }
    // `getContainedItemsList` forwards while an overlord redirects.
    let riders = crate::ai::group::rider_list(list, ctx, container);
    for rider in riders {
        let Some(module) = ai_module(list, rider) else {
            continue;
        };
        if instantly {
            // `AIExitInstantlyState::onEnter` calls `exitObjectViaDoor`
            // directly, bypassing `isExitBusy` and the door reservation.
            exit_object_via_door(list, ctx, container, rider)?;
        } else {
            // `aiExit(getObject(), ...)`: out through this container, which
            // for a tunnel network is the tunnel told to evacuate rather
            // than the one the rider went in by.
            let id = list.objects[container].id;
            crate::ai::deliver::ai_exit_from(list, ctx, rider, module, source, Some(id))?;
        }
    }
    Ok(())
}

/// `TunnelContain::onCapture`: the tunnel changes which player's
/// `TunnelTracker` it belongs to, as `onTunnelDestroyed`/`onTunnelCreated`
/// would. The old tracker asserts that it holds nobody when its last
/// tunnel leaves (the original destroys them in a cave-in regardless),
/// and otherwise retargets those who came in by this one to the first
/// tunnel left. `OpenContain::onCapture` itself does nothing. The new
/// owner registers the tunnel even when it was the old owner's last one,
/// after the cave-in, as `onTunnelCreated` follows `onTunnelDestroyed`.
pub fn tunnel_on_capture(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tunnel: usize,
    old_owner: usize,
    new_owner: usize,
) -> io::Result<()> {
    let id = list.objects[tunnel].id;
    let mut registered = false;
    let mut first = None;
    let mut riders = Vec::new();
    if let Some(tunnels) = ctx.players.players[old_owner].tunnel_system.as_mut() {
        if tunnels.tunnel_ids.contains(&id) {
            registered = true;
            tunnels.tunnel_ids.retain(|&other| other != id);
            first = tunnels.tunnel_ids.first().copied();
            riders = if first.is_none() {
                std::mem::take(&mut tunnels.contained)
            } else {
                tunnels.contained.clone()
            };
        }
    }
    if registered {
        if let Some(first) = first {
            if let Some(valid) = list.find(first) {
                for rider in riders {
                    if list.objects[rider].contained_by == Some(tunnel) {
                        on_contained_by(list, ctx, valid, rider, true);
                    }
                }
            }
        } else {
            // The old system's last tunnel: its riders cave in. The new
            // owner still registers the captured tunnel below, as
            // `onTunnelCreated` follows `onTunnelDestroyed` in the original.
            for rider in riders {
                on_removed_from(list, ctx, rider);
                crate::destroy::destroy_object(list, ctx, rider)?;
            }
        }
        if let Some(tunnels) = ctx.players.players[new_owner].tunnel_system.as_mut() {
            tunnels.tunnel_ids.push(id);
        }
    }
    Ok(())
}
