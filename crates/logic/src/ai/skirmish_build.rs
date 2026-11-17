//! Skirmish AI specific-building construction
//! (`AISkirmishPlayer::buildSpecificAIBuilding` and its build processing).
use crate::ai::dozer::{ai_resume_construction, choose_skirmish_build_entry};
use crate::ai_player::{
    build_structure_with_dozer, can_make_unit, find_dozer, is_location_safe, queue_dozer,
    repair_structure,
};
use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::pathfind::destination::client_safe_quick_does_path_exist;
use crate::pathfind::{ai_module, find_broken_bridge_for_repair};
use crate::player::AiKind;
use crate::upgrade::controlling_player;
use std::io;

/// `AISkirmishPlayer::buildSpecificAIBuilding`: the first matching build-list
/// entry that is not built and not already a priority build becomes one, and
/// the AI's build delay restarts. A campaign AI has no skirmish build list
/// to mark.
pub fn build_specific_ai_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template_name: &[u8],
) -> io::Result<()> {
    if ctx.players.players[player]
        .ai
        .as_ref()
        .is_none_or(|ai| ai.kind != AiKind::Skirmish)
    {
        return Ok(());
    }
    let mut found_unbuilt = false;
    for index in 0..ctx.players.players[player].build_list.len() {
        let info = &ctx.players.players[player].build_list[index];
        if info.template_name != template_name {
            continue;
        }
        if info.template_name.is_empty() {
            continue;
        }
        if ctx.things.find_index(&info.template_name).is_none() {
            continue;
        }
        if list.find(info.object_id).is_some() {
            continue;
        }
        if info.priority_build {
            continue;
        }
        found_unbuilt = true;
        ctx.players.players[player].build_list[index].priority_build = true;
        break;
    }
    if found_unbuilt {
        if let Some(ai) = ctx.players.players[player].ai.as_mut() {
            ai.build_delay = 0;
        }
    }
    Ok(())
}

/// `AISkirmishPlayer::processBaseBuilding`: maintain the entries' objects and
/// dozers, then select and start at most one building.
pub fn process_skirmish_base_building(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> io::Result<()> {
    if !ctx.players.players[player]
        .ai
        .as_ref()
        .is_some_and(|ai| ai.ready_to_build_structure)
    {
        return Ok(());
    }
    if ctx.players.players[player]
        .ai
        .as_ref()
        .is_none_or(|ai| ai.kind != AiKind::Skirmish)
    {
        return Ok(());
    }
    let entries = ctx.players.players[player].build_list.clone();
    // `bldg` is the object the entry named before the hole scan. That
    // pointer, not the entry's possibly rewritten id, decides whether this
    // pass treats the entry as built.
    let mut built = vec![false; entries.len()];
    // An entry waiting out its rebuild delay is not examined for selection
    // this pass, exactly like the original's `continue`.
    let mut delayed = vec![false; entries.len()];
    let mut power_under_construction = false;

    for (index, info) in entries.iter().enumerate() {
        let name = &info.template_name;
        if name.is_empty() {
            continue;
        }
        if ctx.things.find_index(name).is_none() {
            continue;
        }
        let pre_scan = list.find(info.object_id);
        built[index] = pre_scan.is_some();
        if info.object_id != INVALID_ID {
            if pre_scan.is_none() {
                let prior = info.object_id;
                let frame = ctx.frame;
                {
                    let info = &mut ctx.players.players[player].build_list[index];
                    info.object_id = INVALID_ID;
                    info.object_timestamp = frame + 1;
                }
                // A destroyed building can leave a GLA hole. The original
                // walks its list newest first and keeps the last match.
                let mut hole = None;
                let slots: Vec<usize> = list.slots().collect();
                for object in slots.into_iter().rev() {
                    if !list.is_live(object)
                        || !is_kind_of(
                            &ctx.things.templates[list.objects[object].template],
                            "REBUILD_HOLE",
                        )
                    {
                        continue;
                    }
                    let spawner =
                        list.objects[object]
                            .modules
                            .iter()
                            .find_map(|m| match &m.state {
                                ModuleState::RebuildHole(hole) => Some(hole.spawner_id),
                                _ => None,
                            });
                    if spawner == Some(prior) {
                        hole = Some(list.objects[object].id);
                    }
                }
                if let Some(hole) = hole {
                    ctx.players.players[player].build_list[index].object_id = hole;
                }
            } else if let Some(building) = pre_scan {
                if controlling_player(list, ctx, building) == player {
                    if list.objects[building].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
                        let thing = &ctx.things.templates[list.objects[building].template];
                        if is_kind_of(thing, "FS_POWER") && !is_kind_of(thing, "CASH_GENERATOR") {
                            power_under_construction = true;
                        }
                        let builder = list.objects[building].builder;
                        let mut dozer = list.find(builder);
                        if let Some(builder) = dozer {
                            if controlling_player(list, ctx, builder) != player
                                || list.objects[builder].disabled_mask & DISABLED_UNMANNED != 0
                            {
                                dozer = None;
                                list.objects[building].builder = INVALID_ID;
                            }
                        }
                        if dozer.is_none() {
                            queue_dozer(list, ctx, player)?;
                            let at = list.objects[building].position;
                            dozer = find_dozer(list, ctx, player, at)?;
                            if dozer.is_none() {
                                continue;
                            }
                        }
                        let dozer = dozer.expect("a dozer to resume the construction");
                        ai_resume_construction(list, ctx, dozer, building)?;
                    }
                } else {
                    // Captured: the entry is rebuilt after the delay, but
                    // this pass still saw the captured object as built.
                    let frame = ctx.frame;
                    let info = &mut ctx.players.players[player].build_list[index];
                    info.object_id = INVALID_ID;
                    info.object_timestamp = frame + 1;
                }
            }
        }
        {
            let info = &mut ctx.players.players[player].build_list[index];
            if info.object_id == INVALID_ID && info.object_timestamp > 0 {
                let delay = ctx
                    .ai_data
                    .rebuild_delay_seconds
                    .wrapping_mul(LOGICFRAMES_PER_SECOND) as u32;
                if info.object_timestamp.wrapping_add(delay) > ctx.frame {
                    delayed[index] = true;
                    continue;
                }
                info.object_timestamp = 0;
            }
        }
    }

    let under_powered = !ctx.players.players[player].has_sufficient_power(ctx.frame);
    let mut safe = vec![false; entries.len()];
    for (index, info) in entries.iter().enumerate() {
        if info.template_name.is_empty() || built[index] || delayed[index] {
            continue;
        }
        let Some(plan) = ctx.things.find_index(&info.template_name) else {
            continue;
        };
        safe[index] = is_location_safe(
            list,
            ctx,
            player,
            info.location,
            &ctx.things.templates[plan].geometry,
        )?;
    }
    let things = ctx.things;
    let Some(index) = choose_skirmish_build_entry(
        &entries,
        things,
        under_powered,
        power_under_construction,
        |index| built[index] || delayed[index],
        |index| safe[index],
        |index, chosen| {
            let info = &entries[index];
            let Some(dozer) = find_dozer(list, ctx, player, info.location)? else {
                if under_powered {
                    queue_dozer(list, ctx, player)?;
                }
                return Ok(None);
            };
            // `canMakeUnit(dozer, bldgPlan)`, a null plan making nothing.
            Ok(Some(
                chosen.is_some_and(|plan| can_make_unit(list, ctx, dozer, plan)),
            ))
        },
    )?
    else {
        return Ok(());
    };
    let plan = things
        .find_index(&entries[index].template_name)
        .expect("a build-list template checked by the selector");
    if !build_structure_with_dozer(list, ctx, player, plan, index)? {
        return Ok(());
    }
    {
        let info = &mut ctx.players.players[player].build_list[index];
        if info.num_rebuilds > 0 {
            info.num_rebuilds -= 1;
        }
    }
    let money = ctx.players.players[player].money;
    let mut timer = (ctx.ai_data.structure_seconds * LOGICFRAMES_PER_SECOND as f32) as i32;
    if money < ctx.ai_data.resources_poor as u32 {
        timer = (timer as f32 / ctx.ai_data.structures_poor_mod) as i32;
    } else if money > ctx.ai_data.resources_wealthy as u32 {
        timer = (timer as f32 / ctx.ai_data.structures_wealthy_mod) as i32;
    }
    let ai = ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a skirmish computer player");
    ai.ready_to_build_structure = false;
    ai.structure_timer = timer;
    Ok(())
}

/// `AISkirmishPlayer::checkBridges`
/// (`reference/ea-AISkirmishPlayer.cpp:718-735`): walk the waypoint chain
/// from `unit`; when the unit's locomotor set cannot quickly reach a
/// waypoint, look for a destroyed bridge whose repair would join the two
/// points, give the id to `AIPlayer::repairStructure`, and return true.
/// The original returns true as soon as the pathfinder finds a broken
/// bridge, even an invalid id or one with no body; `repairStructure` then
/// ignores what cannot be queued.
///
/// `Player::checkBridges` returns false without an AI
/// (`reference/ea-Player.cpp:1563-1566`), and only `AISkirmishPlayer`
/// overrides the base `AIPlayer` false, so this building block requires a
/// skirmish AI player. This takes the port's waypoint indexes instead of
/// the original's linked list. The queue's `updateBridgeRepair` pass does
/// the dozer work, and `can_repair_object` still refuses
/// `KINDOF_BRIDGE`/`KINDOF_BRIDGE_TOWER`, so a stock bridge is queued and
/// retried without a repair task. The production
/// `SKIRMISH_FOLLOW_APPROACH_PATH` caller is pending.
pub fn check_bridges(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    unit: usize,
    waypoints: &[usize],
) -> io::Result<bool> {
    if ctx.players.players[player]
        .ai
        .as_ref()
        .is_none_or(|ai| ai.kind != AiKind::Skirmish)
    {
        return Ok(false);
    }
    let Some(module) = ai_module(list, unit) else {
        return Ok(false);
    };
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        return Ok(false);
    };
    let surfaces = state.locomotor_set.valid_surfaces;
    let unit_position = list.objects[unit].position;
    for &index in waypoints {
        let Some(waypoint_position) = ctx
            .terrain
            .and_then(|terrain| terrain.waypoints.get(index))
            .map(|waypoint| waypoint.location)
        else {
            continue;
        };
        if client_safe_quick_does_path_exist(list, ctx, surfaces, unit_position, waypoint_position)?
        {
            continue;
        }
        let Some(bridge_id) =
            find_broken_bridge_for_repair(list, ctx, surfaces, unit_position, waypoint_position)?
        else {
            continue;
        };
        repair_structure(list, ctx, player, bridge_id);
        return Ok(true);
    }
    Ok(false)
}

/// `DISABLED_UNMANNED`: a dozer captured by another player, or unmanned.
const DISABLED_UNMANNED: u32 = 1 << 5;

/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: i32 = 30;
