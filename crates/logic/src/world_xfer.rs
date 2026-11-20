// Based on EA's GameLogic.cpp (prepareLogicForObjectLoad, the object part
// of GameLogic::xfer, GameLogic::loadPostProcess) and GameState.cpp (the
// object ID counter the game state block carries).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The port's own blocks that let a snapshot load into a game whose
//! objects are not the saved game's: a LAN peer that desynced holds the
//! same map, players and teams, but its own objects.
//!
//! `CHUNK_IronDunesSlab` comes first. It carries `m_nextObjID` (retail's
//! game state block's), the name key table, where in the object list each
//! saved object lives, and the team factory's teams in their places (a
//! deleted team's too), so that every team and object is where the game
//! that saved had it. Its load is `prepareLogicForObjectLoad`: every
//! object of the game loaded into goes, silently, and the list becomes
//! the saved list's length of removed slots. `CHUNK_GameLogic`'s load then
//! makes each saved object in its saved slot as the constructor makes it
//! ([`make_loaded_object`], retail's `newObject` before `Object::xfer`),
//! and loads its state over it.
//!
//! `CHUNK_IronDunesWorld` comes last, with what retail rebuilds on a load
//! (its `loadPostProcess`es) or never saves, and the port must have
//! exactly as the game that saved had it, for the logic to go on the
//! same: the logic random stream, the sleepy update heap in its order, the
//! partition manager's objects (each cell's in its order), the pathfinder,
//! the AI groups, the weapons' delayed damage and history, the objects
//! waiting to be destroyed, every update module's wake frame, the upgrades
//! looked up once, the supply sources of the players not in use, and
//! (version 2) what the game changed of the terrain, and (version 3) the
//! community pathfinding failover and the cells' own obstacles.
//!
//! The removed slots are not the saved game's: a removed object keeps
//! none of its state, and nothing reads a removed slot's.
use crate::object::{
    build_object, on_object_created, NewObjectContext, Object, ObjectId, ObjectList, INVALID_ID,
};
use crate::object_xfer::{invalid, listed, version};
use crate::partition::{DirtyStatus, PartitionData};
use crate::pathfind::layer::PathfindLayer;
use crate::pathfind::zone::{ZoneBlock, ZoneManager};
use crate::pathfind::{CellFlags, CellInfo, CellType, InfoPool, PathfindCell, Pathfinder};
use crate::player::Relationship;
use crate::sx::{sx_enum, sx_struct, Blank, Sx};
use crate::team::Team;
use crate::update::{SleepyUpdates, UpdateRef};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_core::xfer::{Xfer, XferMode};
use std::io;

// Save block names are wire names, kept from Iron Dunes for 1.0.0 compatibility.
pub(crate) const SLAB_BLOCK: &[u8] = b"CHUNK_IronDunesSlab";
pub(crate) const WORLD_BLOCK: &[u8] = b"CHUNK_IronDunesWorld";

/// Where the saved objects live, as the slab block loads it.
#[derive(Debug, Default)]
pub struct Slab {
    /// Each saved object's slot in the object list and its ID, in the
    /// order `CHUNK_GameLogic` lists the objects (newest first).
    pub slots: Vec<(usize, ObjectId)>,
    /// The neutral player's default team, which the objects are made on
    /// before their own loads.
    pub neutral: usize,
    /// The name key table, which the load restores again once every
    /// object is made.
    names: Vec<(u32, Vec<u8>, u32)>,
    next_name: u32,
}

impl Slab {
    /// The name key table as the game that saved had it.
    pub(crate) fn restore_names(&self, ctx: &mut NewObjectContext<'_>) -> io::Result<()> {
        *ctx.name_keys = NameKeyGenerator::from_entries(self.names.clone(), self.next_name)
            .ok_or_else(|| invalid("a name key bucket out of range"))?;
        Ok(())
    }
}

/// `CHUNK_IronDunesSlab` version 1: `m_nextObjID`, the object list's length
/// and each listed object's slot and ID, the name key table (each bucket's
/// names oldest first, and the next key), then the team factory's teams,
/// each prototype's teams and the actions on create. A load clears the
/// game for the saved objects ([`prepare_for_object_load`]).
/// The name key table of a snapshot's slab (its first block), read before
/// the snapshot is loaded: the keys the game that saved had given every
/// name.
pub(crate) fn peek_name_table(bytes: &[u8]) -> io::Result<NameKeyGenerator> {
    use oxide_hour_core::xfer::XferLoad;
    let mut xfer = XferLoad::new(std::io::Cursor::new(bytes));
    let mut name = Vec::new();
    xfer.xfer_ascii_string(&mut name)?;
    if name != SLAB_BLOCK {
        return Err(invalid("a snapshot that does not start with its slab"));
    }
    xfer.begin_block()?;
    version(&mut xfer, 1)?;
    let mut next_id: ObjectId = 0;
    xfer.xfer_object_id(&mut next_id)?;
    let mut len = 0usize;
    len.sx(&mut xfer)?;
    let mut slots: Vec<(usize, ObjectId)> = Vec::new();
    slots.sx(&mut xfer)?;
    let mut names: Vec<(u32, Vec<u8>, u32)> = Vec::new();
    names.sx(&mut xfer)?;
    let mut next_name = 0u32;
    next_name.sx(&mut xfer)?;
    NameKeyGenerator::from_entries(names, next_name)
        .ok_or_else(|| invalid("a name key bucket out of range"))
}

pub(crate) fn xfer_slab(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<Slab> {
    version(xfer, 1)?;
    let saving = xfer.mode() == XferMode::Save;
    xfer.xfer_object_id(&mut list.next_id)?;
    let mut len = list.objects.len();
    len.sx(xfer)?;
    let mut slots: Vec<(usize, ObjectId)> = if saving {
        listed(list)
            .into_iter()
            .map(|i| (i, list.objects[i].id))
            .collect()
    } else {
        Vec::new()
    };
    slots.sx(xfer)?;
    let mut names = if saving {
        ctx.name_keys.entries()
    } else {
        Vec::new()
    };
    names.sx(xfer)?;
    let mut next_name = ctx.name_keys.next_id();
    next_name.sx(xfer)?;
    // A load reads the neutral team over what the players hold.
    let mut neutral = ctx.players.players[0].default_team.unwrap_or(0);
    neutral.sx(xfer)?;
    // The team factory's teams in their slots, a deleted team's too, which
    // retail's block does not carry, and each prototype's teams: the team
    // block then finds each saved team in its slot.
    let teams = &mut *ctx.teams;
    teams.teams.sx(xfer)?;
    let mut prototypes = teams.prototypes.len();
    prototypes.sx(xfer)?;
    if prototypes != teams.prototypes.len() {
        return Err(invalid("the slab's team prototypes are not the factory's"));
    }
    for p in &mut teams.prototypes {
        p.instances.sx(xfer)?;
    }
    teams.actions_on_create.sx(xfer)?;
    if !saving
        && (neutral >= teams.teams.len()
            || teams.teams.iter().any(|t| t.prototype >= prototypes)
            || teams
                .prototypes
                .iter()
                .flat_map(|p| &p.instances)
                .any(|&t| t >= teams.teams.len()))
    {
        return Err(invalid("a saved team out of range"));
    }
    let slab = Slab {
        slots,
        neutral,
        names,
        next_name,
    };
    if !saving {
        if slab
            .slots
            .iter()
            .any(|&(slot, id)| slot >= len || id == INVALID_ID)
        {
            return Err(invalid("a saved object's slot is past the list"));
        }
        slab.restore_names(ctx)?;
        prepare_for_object_load(list, ctx, len, slab.neutral)?;
        // Every saved object is found by its ID from the start, as
        // retail's `loadPostProcess`es find them once all are made: a
        // container's riders may be listed after it.
        for &(slot, id) in &slab.slots {
            list.lookup_mut().insert(id, slot);
        }
    }
    Ok(slab)
}

/// A removed object's slot: no ID, no modules, on the neutral team.
fn removed_slot(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    neutral: usize,
) -> io::Result<Object> {
    let mut object = match list.objects.first() {
        Some(o) => o.clone(),
        None => {
            // A game without a single slot: a bare object, its name keys
            // and random draws undone.
            let names = ctx.name_keys.clone();
            let random = ctx.random.clone();
            let built = build_object(list, ctx, 0, INVALID_ID, neutral, 0, true);
            *ctx.name_keys = names;
            *ctx.random = random;
            built?.object
        }
    };
    object.id = INVALID_ID;
    object.team = neutral;
    object.modules.clear();
    object.ai_modules = crate::object::AiModules::None;
    object.body = None;
    object.disabled_mask = 0;
    object.contained_by = None;
    Ok(object)
}

/// `prepareLogicForObjectLoad` with `processDestroyList`: every object of
/// the game loaded into goes without a trace (no death, no messages), and
/// with it every list that names objects; the object list becomes `len`
/// removed slots for the saved objects to be made in.
fn prepare_for_object_load(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    len: usize,
    neutral: usize,
) -> io::Result<()> {
    let removed = removed_slot(list, ctx, neutral)?;
    list.objects = crate::object_slots::ObjectSlots::removed(len, removed);
    list.reset_slots();
    list.lookup_mut().clear();
    list.registered.clear();
    list.sleepy_updates = SleepyUpdates::default();
    list.objects_to_destroy.clear();
    let partition = &mut list.partition;
    for cell in &mut partition.cells {
        cell.cois.clear();
    }
    partition.rebuild_occupied();
    partition.data = vec![None; len];
    partition.gco_flags.reset_all();
    partition.modules.clear();
    partition.dirty.clear();
    Ok(())
}

/// `newObject` for a saved object, before its `Object::xfer`: the object
/// of the template as the constructor makes it, in its saved slot and
/// found by its ID, on the neutral team until its state loads, and its
/// modules' `onObjectCreated` that set up the object's own modules.
/// Nothing else knows it yet: the team, the heap, the partition manager
/// and the pathfinder have it from their own loads.
pub(crate) fn make_loaded_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    slot: usize,
    id: ObjectId,
    template: usize,
    neutral: usize,
) -> io::Result<()> {
    let built = build_object(list, ctx, template, id, neutral, 0, true)?;
    list.objects.put(slot, built.object);
    list.lookup_mut().insert(id, slot);
    on_object_created(
        list,
        ctx,
        slot,
        built.helpers,
        built.origin_surfaces,
        0,
        true,
    )
}

sx_struct!(UpdateRef { object, module });

sx_enum!(Relationship {
    0 => Enemies {},
    1 => Neutral {},
    2 => Allies {},
});

sx_struct!(Team {
    id,
    prototype,
    active,
    check_enemy_sighted,
    created,
    team_relations,
    player_relations,
    state,
    recruitable,
    see_enemy,
    prev_see_enemy,
    was_idle,
    cur_units,
    destroy_threshold,
    members,
    current_waypoint,
    common_attack_target,
});

sx_enum!(DirtyStatus {
    0 => NotDirty {},
    1 => NeedCollisionCheck {},
    2 => NeedCellUpdateAndCollisionCheck {},
});

sx_struct!(PartitionData {
    cells,
    coi_array_count,
    dirty,
    last_cell,
    ever_seen_by_player,
});

sx_enum!(CellType {
    0 => Clear {},
    1 => Water {},
    2 => Cliff {},
    3 => Rubble {},
    4 => Obstacle {},
    5 => BridgeImpassable {},
    6 => Impassable {},
});

sx_enum!(CellFlags {
    0 => NoUnits {},
    1 => UnitGoal {},
    2 => UnitPresentMoving {},
    3 => UnitPresentFixed {},
    5 => UnitGoalOtherMoving {},
});

sx_struct!(CellInfo {
    slot,
    obstacle,
    obstacle_is_fence,
    obstacle_is_transparent,
    goal_unit,
    pos_unit,
    goal_aircraft,
    next_open,
    prev_open,
    path_parent,
    cost_so_far,
    total_cost,
    open,
    closed,
    blocked_by_ally,
});

sx_struct!(InfoPool {
    cell,
    free,
    released,
    first_free,
    next_free,
});

sx_struct!(PathfindCell {
    kind,
    pinched,
    flags,
    aircraft_goal,
    zone,
    connect_layer,
    info,
    movement,
    own,
});

sx_struct!(ZoneBlock {
    first_zone,
    num_zones,
    ground_cliff,
    ground_water,
    ground_rubble,
    crusher,
    interacts_with_bridge,
    not_passable,
});

sx_struct!(ZoneManager {
    max_zone,
    next_frame_to_calculate,
    block_extent,
    blocks,
    ground_cliff,
    ground_water,
    ground_rubble,
    terrain,
    crusher,
    hierarchical,
    unknown,
});

sx_struct!(PathfindLayer {
    bridge,
    layer,
    destroyed,
    origin,
    size,
    cells,
    zone,
    start_cell,
    end_cell,
});

sx_struct!(Pathfinder {
    extent_hi,
    cells,
    map_ready,
    unknown,
    infos_in_use,
    pool,
    zones,
    logical_extent,
    queue,
    queue_head,
    open_list,
    closed_list,
    is_tunneling,
    move_allies_depth,
    start_alias,
    ignore_obstacle,
    cumulative_cells_allocated,
    wall_pieces,
    wall_height,
    layers,
    open_runs,
    movement_memo,
    failover,
});

/// The cells' own obstacles and the failover travel in the world chunk's
/// version 3 ([`xfer_failover`]), so a version 2 save still loads.
impl Sx for crate::pathfind::CellOwn {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}
impl Blank for crate::pathfind::CellOwn {
    fn blank() -> Self {
        Self::default()
    }
}
impl Sx for crate::pathfind::Failover {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}
impl Blank for crate::pathfind::Failover {
    fn blank() -> Self {
        Self::default()
    }
}

/// Version 3: `s_useFixedPathfinding`, `s_forceCleanCells` and each
/// cell's own obstacle and `m_blockedByAlly`, ground cells first, then
/// each layer's. A version 2 save predates them: its cells take their
/// obstacles from their infos (an obstacle that got no info is lost), and
/// the retail pathfinding is still in use.
fn xfer_failover(
    xfer: &mut dyn Xfer,
    pf: &mut Pathfinder,
    world_version: oxide_hour_core::xfer::XferVersion,
) -> io::Result<()> {
    if world_version < 3 {
        pf.failover = crate::pathfind::Failover::default();
        for cell in &mut pf.cells {
            if let Some(info) = cell.info {
                cell.own.set_obstacle(
                    info.obstacle,
                    info.obstacle_is_fence,
                    info.obstacle_is_transparent,
                );
            }
        }
        return Ok(());
    }
    xfer.xfer_bool(&mut pf.failover.use_fixed)?;
    xfer.xfer_bool(&mut pf.failover.force_clean)?;
    let (ground, layers) = (&mut pf.cells, &mut pf.layers);
    let cells = ground
        .iter_mut()
        .chain(layers.iter_mut().flat_map(|l| l.cells.iter_mut()));
    for cell in cells {
        let (obstacle, bits) = cell.own.bytes();
        for b in obstacle.iter_mut() {
            xfer.xfer_unsigned_byte(b)?;
        }
        xfer.xfer_unsigned_byte(bits)?;
    }
    Ok(())
}

/// The open list's cost runs and the search's movement memo are derived
/// data of one search, and no search is running when a game is saved or
/// loaded: they travel as nothing and start empty.
impl Sx for crate::pathfind::OpenRuns {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}
impl Blank for crate::pathfind::OpenRuns {
    fn blank() -> Self {
        Self::default()
    }
}
/// The pool's free-list links are rebuilt from the released infos on the
/// first take after a save or a load.
impl Sx for crate::pathfind::NextFree {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        self.0.clear();
        Ok(())
    }
}
impl Blank for crate::pathfind::NextFree {
    fn blank() -> Self {
        Self::default()
    }
}
impl Sx for crate::pathfind::MovementSlot {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}
impl Blank for crate::pathfind::MovementSlot {
    fn blank() -> Self {
        Self::default()
    }
}
impl Sx for crate::pathfind::search::MovementMemo {
    fn sx(&mut self, _: &mut dyn Xfer) -> io::Result<()> {
        Ok(())
    }
}
impl Blank for crate::pathfind::search::MovementMemo {
    fn blank() -> Self {
        Self::default()
    }
}

/// `CHUNK_IronDunesWorld` version 3; see the module's documentation.
pub(crate) fn xfer_world(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let world_version = version(xfer, 3)?;
    let loading = xfer.mode() == XferMode::Load;
    let mut random = ctx.random.state();
    random.sx(xfer)?;
    if loading {
        *ctx.random = Random::from_state(random);
    }

    // Each update module's wake frame and phase, which a class whose xfer
    // skips `UpdateModule::xfer` (`GenerateMinefieldBehavior`'s,
    // `EMPUpdate`'s) does not carry.
    for i in listed(list) {
        for m in &mut list.objects[i].modules {
            if let Some(u) = m.update.as_mut() {
                u.next_call_frame_and_phase.sx(xfer)?;
            }
        }
    }

    // The sleepy heap in its order, which retail's `loadPostProcess`
    // rebuilds with its ties in another order.
    let heap = &mut list.sleepy_updates;
    heap.heap.sx(xfer)?;
    heap.current.sx(xfer)?;
    if loading {
        for at in &heap.heap {
            let valid = list
                .objects
                .get(at.object)
                .and_then(|o| o.modules.get(at.module))
                .is_some_and(|m| m.update.is_some());
            if !valid {
                return Err(invalid("a sleepy update that is no update module"));
            }
        }
        for o in &mut list.objects {
            for m in &mut o.modules {
                if let Some(u) = m.update.as_mut() {
                    u.index_in_logic = -1;
                }
            }
        }
        for (i, at) in list.sleepy_updates.heap.iter().enumerate() {
            let u = list.objects[at.object].modules[at.module]
                .update
                .as_mut()
                .expect("an update module");
            u.index_in_logic = i as i32;
        }
        list.sleepy_updates.refresh_all(&mut list.objects);
    }

    // The partition manager's objects: each cell's in its order, each
    // object's cells, and the manager's lists.
    let partition = &mut list.partition;
    let mut cells = partition.cells.len();
    cells.sx(xfer)?;
    if cells != partition.cells.len() {
        return Err(invalid("the partition's cells are not the manager's"));
    }
    for cell in &mut partition.cells {
        cell.cois.sx(xfer)?;
        cell.threat.sx(xfer)?;
        cell.cash.sx(xfer)?;
    }
    partition.rebuild_occupied();
    partition.data.sx(xfer)?;
    partition.modules.sx(xfer)?;
    partition.dirty.sx(xfer)?;
    if loading && partition.data.len() != list.objects.len() {
        return Err(invalid("the partition's objects are not the list's"));
    }

    list.pathfinder.sx(xfer)?;
    list.ai_groups.sx(xfer)?;
    list.delayed_damage.sx(xfer)?;
    list.historic_damage.sx(xfer)?;
    list.objects_to_destroy.sx(xfer)?;
    list.transition_depth.sx(xfer)?;
    list.teams_entered_or_exited.sx(xfer)?;
    list.frame_object_count_changed.sx(xfer)?;
    list.frame_objects_changed_trigger_areas.sx(xfer)?;

    // The function `static`s of the upgrades looked up once, which last
    // for the process in retail.
    list.auto_deposit_boost_upgrade.sx(xfer)?;
    list.morale_upgrades.sx(xfer)?;
    list.money_crate_boost_upgrade.sx(xfer)?;

    // The players past those in use, which no player block carries: the
    // port registers every supply source with every player.
    let players = &mut *ctx.players;
    let mut unused = players.players.len().saturating_sub(players.player_count);
    unused.sx(xfer)?;
    if unused != players.players.len().saturating_sub(players.player_count) {
        return Err(invalid("the players in use are not the game's"));
    }
    for p in players.players.iter_mut().skip(players.player_count) {
        p.supply_warehouses.sx(xfer)?;
        p.supply_centers.sx(xfer)?;
    }

    // The bridges' damage, which `TerrainLogic::xfer` would carry.
    let mut bridges = list.bridges.len();
    bridges.sx(xfer)?;
    if bridges != list.bridges.len() {
        return Err(invalid("the bridges are not the map's"));
    }
    for b in &mut list.bridges {
        b.object.sx(xfer)?;
        b.cur_damage_state.sx(xfer)?;
        b.damage_state_changed.sx(xfer)?;
    }

    // Version 2: what the game changed of the terrain (lowered heights,
    // water heights, the grid water's motion), which a game loaded into
    // before those changes lacks.
    if world_version >= 2 {
        let mut has = ctx.terrain.is_some();
        xfer.xfer_bool(&mut has)?;
        match (has, ctx.terrain) {
            (true, Some(terrain)) => terrain.xfer_changes(xfer)?,
            (false, None) => {}
            _ => return Err(invalid("the terrain is not the saved game's")),
        }
    }
    xfer_failover(xfer, &mut list.pathfinder, world_version)?;
    Ok(())
}
