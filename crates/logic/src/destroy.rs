// Based on EA's GameLogic.cpp and Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `GameLogic::destroyObject` and `processDestroyList`: an object flagged
//! as destroyed stays in the world until the end of the frame. The others
//! keep their indices, so a removed object's slot stays, without an ID or
//! modules ([`ObjectList::is_live`]).
use crate::game_logic::is_kind_of;
use crate::module::{ModuleKind, ModuleState};
use crate::object::{
    NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use crate::partition::{handle_partition_cell_maintenance, unregister_object};
use crate::pathfind::remove_object_from_pathfind_map;
use crate::update::UpdateRef;
use crate::upgrade::module_data;
use iron_dunes_data::module::ModuleData;
use std::io;

/// The modules with work to do in `onDelete` or `onDestroy` (the bodies'
/// is only their particles), which is not ported.
const ON_DELETE_MODULES: [&[u8]; 6] = [
    b"PropagandaCenterBehavior",
    b"PrisonBehavior",
    b"BattlePlanUpdate",
    b"NeutronMissileUpdate",
    b"POWTruckAIUpdate",
    b"PowerPlantUpgrade",
];

fn unsupported(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Unsupported, message)
}

/// `GameLogic::destroyObject`, once: the object is flagged and joins the
/// end of the destroy list, and stops looking and being worth anything
/// (`Object::onDestroy`), a rider saying goodbye to its container and a
/// container (`OpenContain::onDelete`) destroying its riders. No module
/// with a destroy interface exists. A wall piece leaves the pathfinder's
/// wall list at once; a module with work to do on its deletion that is not
/// ported stops by name. An AI stops where it is, its path gone; its state
/// machine halts on its deletion without exiting.
pub fn destroy_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    let o = &list.objects[object];
    if o.status & OBJECT_STATUS_DESTROYED != 0 {
        return Ok(());
    }
    let thing = &ctx.things.templates[o.template];
    for module in &o.modules {
        if let ModuleKind::Behavior(i) = module.kind {
            let name = thing.behavior_modules[i].name.as_slice();
            // PowerPlantUpgrade::onDelete: nothing to clean up unless upgraded.
            let upgraded = module.upgrade.as_ref().is_some_and(|u| u.executed);
            if name == b"PowerPlantUpgrade" && !upgraded {
                continue;
            }
            // BattlePlanUpdate::onDelete: no vision object or army bonus is
            // modelled, so every status, active or packing included, has
            // nothing to take back.
            if name == b"BattlePlanUpdate" {
                continue;
            }
            if ON_DELETE_MODULES.contains(&name) {
                return Err(unsupported(format!(
                    "destroying an object with {} is not ported",
                    String::from_utf8_lossy(name)
                )));
            }
        }
    }
    // TunnelContain::onDelete.
    if crate::contain::has_tunnel_contain(list, ctx, object) {
        crate::contain::on_tunnel_destroyed(list, ctx, object)?;
    }
    list.objects[object].status |= OBJECT_STATUS_DESTROYED;
    for module in &mut list.objects[object].modules {
        if let ModuleState::Ai(ai) = &mut module.state {
            crate::ai::moving::destroy_path(ai);
        }
    }
    list.objects_to_destroy.push(object);
    // OverchargeBehavior::onDelete has only an active overcharge to end,
    // and nothing turns one on yet.
    for module in 0..list.objects[object].modules.len() {
        match module_data(list, ctx, object, module) {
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
                    ctx.players.players[player].remove_radar(d.is_disable_proof);
                    let m = &mut list.objects[object].modules[module];
                    m.upgrade.as_mut().expect("an upgrade").executed = false;
                }
            }
            // Their onDelete cancels what they have queued; the condition
            // on a target that loses its builder is the client's.
            Some(ModuleData::DozerAiUpdate(_) | ModuleData::WorkerAiUpdate(_)) => {
                crate::ai::dozer::cancel_build_task(list, ctx, object)?;
            }
            _ => {}
        }
    }
    if let Some(container) = list.objects[object].contained_by {
        crate::contain::remove_from_contain(list, ctx, container, object)?;
    }
    let riders: Vec<usize> = (0..list.objects.len())
        .filter(|&r| list.objects[r].contained_by == Some(object))
        .collect();
    for rider in riders {
        destroy_object(list, ctx, rider)?;
    }
    handle_partition_cell_maintenance(list, ctx, object);
    // `GameLogic::destroyObject`'s last step: a wall piece leaves the
    // pathfinder's wall list at once, whether or not the walls' layer is
    // in use. Whoever stood on it and the cells it held are dealt with
    // when the object leaves the list (`removeObjectFromPathfindMap`).
    if is_kind_of(
        &ctx.things.templates[list.objects[object].template],
        "WALK_ON_TOP_OF_WALL",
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
        let updates: Vec<UpdateRef> = list
            .sleepy_updates
            .heap
            .iter()
            .filter(|at| at.object == object)
            .copied()
            .collect();
        for &at in updates.iter().rev() {
            list.sleepy_updates.erase(&mut list.objects, at);
        }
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
            if !is_kind_of(thing, "PROJECTILE") && !is_kind_of(thing, "INERT") {
                list.frame_object_count_changed = ctx.frame;
                list.frame_objects_changed_trigger_areas = ctx.frame;
            }
        }
        // Module destructors run as the object is deleted, after its
        // `onDelete` work and before the script engine hears of it: a
        // rebuild hole takes its tracked worker with it.
        crate::rebuild_hole::on_delete_instance(list, ctx, object)?;
        crate::script_engine::notify_of_object_destruction(list, object);
        let o = &mut list.objects[object];
        o.id = INVALID_ID;
        o.modules.clear();
        o.disabled_mask = 0;
    }
    list.objects_to_destroy.clear();
    Ok(())
}
