// Based on EA's GameLogic.cpp and Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::destroyObject` and `processDestroyList`: an object flagged
//! as destroyed stays in the world until the end of the frame. The others
//! keep their indices, so a removed object's slot stays, without an ID or
//! modules ([`ObjectList::is_live`]).
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{handle_partition_cell_maintenance, unregister_object};
use crate::pathfind::remove_object_from_pathfind_map;
use crate::update::UpdateRef;
use crate::upgrade::module_data;
use oxide_hour_data::module::ModuleData;
use std::io;

/// `GameLogic::destroyObject`, once: the object is flagged and joins the
/// end of the destroy list, and stops looking and being worth anything
/// (`Object::onDestroy`), a rider saying goodbye to its container and a
/// container (`OpenContain::onDelete`) destroying its riders. The ported
/// behavior `onDelete` callbacks run in module order below. A wall piece
/// leaves the pathfinder's wall list at once. An AI stops where it is, its
/// path gone; its state machine halts on its deletion without exiting.
pub fn destroy_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_DESTROYED != 0 {
        return Ok(());
    }
    // TunnelContain::onDelete.
    if crate::contain::has_tunnel_contain(list, ctx, object) {
        crate::contain::on_tunnel_destroyed(list, ctx, object)?;
    }
    list.objects[object].status |= OBJECT_STATUS_DESTROYED;
    for module in &mut list.objects[object].modules {
        if let ModuleState::Ai(ai) = &mut module.state {
            crate::ai::moving::clear_path(ai);
        }
    }
    list.objects_to_destroy.push(object);
    for module in 0..list.objects[object].modules.len() {
        match module_data(list, ctx, object, module) {
            // `OverchargeBehavior::onDelete`: an active overcharge takes its
            // power bonus back from the controlling player and is no longer
            // active (no wake frame change).
            Some(ModuleData::OverchargeBehavior(_)) => {
                if matches!(
                    list.objects[object].modules[module].state,
                    ModuleState::Overcharge { active: true }
                ) {
                    let bonus = ctx.things.templates[list.objects[object].template].energy_bonus;
                    let player = crate::upgrade::controlling_player(list, ctx, object);
                    crate::energy::adjust_power(list, ctx, player, bonus, false);
                    list.objects[object].modules[module].state =
                        ModuleState::Overcharge { active: false };
                }
            }
            Some(ModuleData::SpawnBehavior(d)) => {
                crate::spawn::on_delete(list, ctx, object, module, d)?;
            }
            Some(ModuleData::JetAiUpdate(_)) => {
                crate::ai::jet::on_delete(list, ctx, object)?;
            }
            Some(ModuleData::OverlordContain(d)) => {
                crate::contain::overlord_on_delete(list, ctx, object, module, d)?;
            }
            Some(ModuleData::PropagandaTowerBehavior(d)) => {
                crate::propaganda::on_die_or_delete(list, ctx, object, module, d)?;
            }
            // `SpyVisionUpdate::onDelete`: if it was left on, clear the
            // spied marks it put on the enemy's objects.
            Some(ModuleData::SpyVisionUpdate(d)) => {
                crate::module::spy_vision::on_delete(list, ctx, object, module, d);
            }
            // `PowerPlantUpgrade::onDelete`: an executed module removes the
            // template's `EnergyBonus` from its controlling player's power
            // and is no longer upgraded. Without the upgrade it early
            // returns.
            Some(ModuleData::Upgrade(_)) => {
                let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
                    continue;
                };
                let thing = &ctx.things.templates[list.objects[object].template];
                if thing.behavior_modules[i].name.as_slice() != b"PowerPlantUpgrade" {
                    continue;
                }
                let executed = list.objects[object].modules[module]
                    .upgrade
                    .as_ref()
                    .is_some_and(|u| u.executed);
                if !executed {
                    continue;
                }
                let bonus = thing.energy_bonus;
                let player = crate::upgrade::controlling_player(list, ctx, object);
                crate::energy::adjust_power(list, ctx, player, bonus, false);
                list.objects[object].modules[module]
                    .upgrade
                    .as_mut()
                    .expect("an upgrade")
                    .executed = false;
            }
            // `CostModifierUpgrade::onDelete`: an executed module gives its
            // production-cost change back to its controlling player and is
            // no longer upgraded.
            Some(ModuleData::CostModifierUpgrade(d)) => {
                let m = &mut list.objects[object].modules[module];
                if m.upgrade.as_ref().is_some_and(|u| u.executed) {
                    let player = crate::upgrade::controlling_player(list, ctx, object);
                    ctx.players.players[player]
                        .remove_kind_of_production_cost_change(d.kind_of, d.percentage);
                    let m = &mut list.objects[object].modules[module];
                    m.upgrade.as_mut().expect("an upgrade").executed = false;
                }
            }
            // Unless disabled, which has already done it, an upgraded one
            // gives the radar back.
            Some(ModuleData::RadarUpgrade(d)) => {
                let m = &mut list.objects[object].modules[module];
                let upgraded = m.upgrade.as_ref().is_some_and(|u| u.executed);
                if upgraded && list.objects[object].disabled_mask == 0 {
                    let player = crate::upgrade::controlling_player(list, ctx, object);
                    if ctx.players.players[player].remove_radar(d.is_disable_proof) {
                        crate::player::radar_edge_sound(list, ctx, player, false);
                    }
                    let m = &mut list.objects[object].modules[module];
                    m.upgrade.as_mut().expect("an upgrade").executed = false;
                }
            }
            // Their onDelete cancels what they have queued; the condition
            // on a target that loses its builder is the client's.
            Some(ModuleData::DozerAiUpdate(_) | ModuleData::WorkerAiUpdate(_)) => {
                crate::ai::dozer::cancel_build_task(list, ctx, object)?;
            }
            // `BattlePlanUpdate::onDelete`: remove a plan still affecting
            // the army from its controlling player and every object.
            Some(ModuleData::BattlePlanUpdate(_)) => {
                crate::battle_plan::on_delete(list, ctx, object);
            }
            _ => {}
        }
    }
    if let Some(container) = list.objects[object].contained_by {
        // An activated Overlord forwards `removeFromContain` to its first
        // rider, which would not detach the rider itself. A destroyed host
        // rider still leaves the Overlord's own list.
        if crate::contain::redirected_rider(list, ctx, container) == Some(object) {
            crate::contain::remove_from_contain_own(list, ctx, container, object)?;
        } else {
            crate::contain::remove_from_contain(list, ctx, container, object)?;
        }
    }
    let riders = list.riders_of(object);
    for rider in riders {
        destroy_object(list, ctx, rider)?;
    }
    handle_partition_cell_maintenance(list, ctx, object);
    // `GameLogic::destroyObject`'s last step: a wall piece leaves the
    // pathfinder's wall list at once, whether or not the walls' layer is
    // in use. Whoever stood on it and the cells it held are dealt with
    // when the object leaves the list (`removeObjectFromPathfindMap`).
    if kind_of!(
        &ctx.things.templates[list.objects[object].template],
        "WALK_ON_TOP_OF_WALL"
    ) {
        let id = list.objects[object].id;
        list.pathfinder.remove_wall_piece(id);
    }
    Ok(())
}

/// `GameLogic::processDestroyList` and `Object::~Object`, end of frame:
/// each object's updates leave the heap, last found first, and it leaves
/// the object list, the lookup, the pathfinder, its team and the
/// partition manager. Its messages to the client and scripts are not
/// kept.
pub fn process_destroy_list(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let mut next = 0;
    while next < list.objects_to_destroy.len() {
        let object = list.objects_to_destroy[next];
        next += 1;
        // The object's modules in the heap, in heap order: each listed
        // module knows its place there (`m_indexInLogic`), so the heap
        // need not be walked for them.
        let mut updates: Vec<(i32, UpdateRef)> = list.objects[object]
            .modules
            .iter()
            .enumerate()
            .filter_map(|(module, m)| {
                let index = m.update.as_ref()?.index_in_logic;
                (index >= 0).then_some((index, UpdateRef { object, module }))
            })
            .collect();
        updates.sort_unstable_by_key(|&(index, _)| index);
        debug_assert!(updates
            .iter()
            .all(|&(index, at)| list.sleepy_updates.heap[index as usize] == at));
        debug_assert_eq!(
            updates.len(),
            list.sleepy_updates
                .heap
                .iter()
                .filter(|at| at.object == object)
                .count()
        );
        for &(_, at) in updates.iter().rev() {
            list.sleepy_updates.erase(&mut list.objects, at);
        }
        crate::ai::chinook::keep_deleted_wanter(list, object);
        list.registered.retain(|&o| o != object);
        remove_object_from_pathfind_map(list, ctx, object)?;
        let team = list.objects[object].team;
        // becomingTeamMember: note we ignore things under construction.
        if list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
            let owner = crate::upgrade::controlling_player(list, ctx, object);
            crate::energy::adjust_power_for_player(list, ctx, object, owner, false);
        }
        ctx.teams.teams[team].members.retain(|&o| o != object);
        unregister_object(list, object);
        list.remove_from_lookup(object);
        // Not for projectiles and inert things, too frequent to be of
        // interest to the conditions that count units.
        {
            let thing = &ctx.things.templates[list.objects[object].template];
            if !kind_of!(thing, "PROJECTILE") && !kind_of!(thing, "INERT") {
                list.frame_object_count_changed = ctx.frame;
                list.frame_objects_changed_trigger_areas = ctx.frame;
            }
        }
        // Module destructors run as the object is deleted, after its
        // `onDelete` work and before the script engine hears of it: a
        // rebuild hole takes its tracked worker with it.
        crate::rebuild_hole::on_delete_instance(list, ctx, object)?;
        // `~AIDockState` -> `AIDockMachine::halt` -> `cancelDock`.
        crate::ai::docking::on_delete_instance(list, object);
        // `~SpecialAbilityUpdate` -> `onExit(TRUE)`: a charge whose
        // `SpecialObjectsPersistWhenOwnerDies` is false dies with its owner
        // even when the owner leaves the world without a final update.
        for module in 0..list.objects[object].modules.len() {
            if let Some(ModuleData::SpecialAbilityUpdate(d)) =
                crate::upgrade::module_data(list, ctx, object, module)
            {
                crate::special_ability::on_delete_instance(list, ctx, object, module, d)?;
            }
        }
        crate::script_engine::notify_of_object_destruction(list, object);
        // `Object::~Object`: `if (m_group) m_group->remove(this);`
        // (`reference/ea-Object.cpp:650-651`), while the id is still valid.
        list.leave_ai_group(object);
        let o = &mut list.objects[object];
        o.id = INVALID_ID;
        // `delete obj`: the slot stays (index order is iteration order),
        // but what the object owned goes back to the allocator. A cleared
        // vector would keep its buffer for the rest of the game, and a
        // long game deletes hundreds of thousands of projectiles, decals
        // and debris (memory grew without bound in a 66-minute 8-player
        // ShockWave game).
        o.modules = Vec::new();
        o.debris = None;
        o.ai_modules = crate::object::AiModules::None;
        o.disabled_mask = 0;
        list.objects.release(object);
        list.note_slot_emptied(object);
    }
    list.objects_to_destroy.clear();
    Ok(())
}
