// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TransportContain::update`, including the bike's scuttle
//! (TransportContain.cpp).

use super::*;

/// `Object::kill(DAMAGE_UNRESISTABLE, DEATH_TOPPLED)`, as a scuttled bike
/// goes: no destruction, it sinks.
pub(super) fn kill_toppled(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "TOPPLED")
            .expect("a death type"),
        source: None,
        amount: crate::body::max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info)
}

/// `TransportContain::update`, for a transport, an overlord (whose
/// payload is already made) and the containers built on a transport. A
/// helix first moves the portable structure it carries to its own
/// position and orientation. The first update makes the initial payload;
/// an `InternetHackContain` rider starts hacking as it enters, so an
/// initial payload follows the same path. With a health regen,
/// each rider in `getContainedItemsList` (an activated overlord's first
/// rider's contain, when it has one) below its maximum health heals
/// `maxHealth * healthRegen / 100 * SECONDS_PER_LOGICFRAME_REAL` this
/// frame from the container (`attemptHealing`); riders at full health are
/// left alone. Then
/// `OpenContain::update` forgets who entered and redeploys the riders if
/// the drawable's condition changed (`monitorConditionChanges`), then its
/// door counts down, and a dead wanter leaves its enter/exit map (a
/// Chinook's). It updates every frame. A bike
/// whose rider has left is killed with `DEATH_TOPPLED` once its scuttle
/// delay passes.
pub(crate) fn update_transport(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &TransportContainModuleData,
    kind: Kind<'_>,
) -> io::Result<u32> {
    // `HelixContain::update`: the portable structure follows the Helix's
    // position and orientation before the transport's update.
    if let Kind::Helix = kind {
        if let Some(portable) = helix_portable_structure(list, object) {
            let (position, orientation) = (
                list.objects[object].position,
                list.objects[object].orientation,
            );
            set_position(list, ctx, portable, position)?;
            set_orientation(list, ctx, portable, orientation)?;
        }
    }
    if !overlord(list, object, module).payload_created {
        if data.initial_payload.count > 0 {
            create_transport_payload(list, ctx, object, module, data, kind)?;
        }
        overlord(list, object, module).payload_created = true;
    }
    if let Kind::RiderChange(d) = kind {
        let scuttled = overlord(list, object, module).frame_exit_not_busy;
        if scuttled != 0 && scuttled.wrapping_add(d.scuttle_frames) <= ctx.frame {
            overlord(list, object, module).frame_exit_not_busy = 0;
            kill_toppled(list, ctx, object)?;
        }
    }
    if data.health_regen != 0.0 {
        // `getObject()->getContain()->getContainedItemsList()`: an activated
        // overlord answers with its first rider's contain, if it has one.
        let riders = crate::ai::group::rider_list(list, ctx, object);
        for rider in riders {
            let max = crate::body::max_health(&list.objects[rider]);
            if crate::body::health(&list.objects[rider]) < max {
                // `max * regen / 100.0f * SECONDS_PER_LOGICFRAME_REAL` in the
                // source; retail multiplies by the frame time first, then by
                // the rounded reciprocal `0.01f` (0x66673e-0x66674c).
                let regen = max * data.health_regen * SECONDS_PER_LOGICFRAME_REAL * 0.01;
                crate::body::attempt_healing(list, ctx, rider, regen, Some(object))?;
            }
        }
    }
    // `OpenContain::update` forgets who entered and compares the art
    // before its door counts down (`reference/ea-OpenContain.cpp:200-218`):
    // a door an exit has just opened redeploys the riders this frame, and
    // its closing a frame later redeploys them again.
    overlord(list, object, module).player_entered_mask = 0;
    let condition = model_condition(list, ctx, object)?;
    if condition != overlord(list, object, module).condition_state {
        redeploy_occupants(list, ctx, object)?;
        overlord(list, object, module).condition_state = condition;
    }
    let contain = overlord(list, object, module);
    if contain.door_close_countdown > 0 {
        contain.door_close_countdown -= 1;
        if contain.door_close_countdown == 0 {
            let c = &mut list.objects[object].module_conditions;
            *c = (*c & !condition_bit("DOOR_1_OPENING")) | condition_bit("DOOR_1_CLOSING");
        }
    }
    // `pruneDeadWanters`. Only a Chinook's AI asks
    // `hasObjectsWantingToEnterOrExit`, so the scan is skipped elsewhere.
    let chinook = crate::pathfind::ai_module(list, object).is_some_and(|m| {
        matches!(&list.objects[object].modules[m].state, ModuleState::Ai(state) if state.chinook.is_some())
    });
    if chinook {
        crate::ai::chinook::prune_dead_wanters(list, object);
    }
    Ok(UPDATE_SLEEP_NONE)
}
