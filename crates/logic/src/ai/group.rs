// Based on EA's AIGroup.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `AIGroup`: orders to a team's members as one. Formations belong to a human
//! player's orders; a script's groups have none. A large or spread out group
//! on the ground moves in columns along a shared path.

use super::locomotion::current_locomotor_priority;
use super::moving::{ai_follow_path, ai_move_to_position};
use super::{ai, ai_mut, ai_tighten_to_position, layer_height};
use crate::game_logic::is_kind_of;
use crate::minefield::bounding_circle_radius;
use crate::module::{AiStateId, CommandSource, GuardMode, GuardTarget, ModuleKind, ModuleState};
use crate::object::{
    clear_weapon_set_flag, layer_for_destination, set_weapon_set_flag, NewObjectContext, ObjectId,
    ObjectList, INVALID_ID, LAYER_GROUND, NO_FORMATION_ID,
};
use crate::partition::active_extent_hi;
use crate::pathfind::destination::{adjust_destination, adjust_destination_for_group};
use crate::pathfind::path::Path;
use crate::pathfind::search::{find_ground_path, is_line_passable};
use crate::pathfind::{maximum_pathfind_extent, remove_goal, update_goal, PATHFIND_CELL_SIZE_F};
use crate::physics::is_doing_ground_movement;
use crate::player::PlayerType;
use crate::upgrade::controlling_player;
use iron_dunes_data::locomotor::LOCO_MOVES_MIDDLE;
use std::collections::HashMap;
use std::io;

/// `DISABLED_HELD`.
const DISABLED_HELD: u32 = 1 << 3;
/// `STD_WAYPOINT_CLAMP_MARGIN` and `STD_AIRCRAFT_EXTRA_MARGIN`, as integers.
const STD_WAYPOINT_CLAMP_MARGIN: i32 = (PATHFIND_CELL_SIZE_F * 4.0) as i32;
const STD_AIRCRAFT_EXTRA_MARGIN: f32 = PATHFIND_CELL_SIZE_F * 10.0;
/// `PATH_DIAMETER_IN_CELLS`.
const PATH_DIAMETER_IN_CELLS: i32 = 6;
/// `LOCO_MOVES_FRONT`, the back being 0.
const LOCO_MOVES_FRONT: usize = 2;

fn ai_at(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

/// `AIGroup`: the persistent state `AIGroup::crc` hashes. Groups live in
/// [`AiGroups`]; `members` keeps the `m_memberList` order. Adding an object
/// pushes first and then removes its older occurrence, so the list ends with
/// one entry per object even though the push is visible to `enterGroup`.
/// `member_list_size` is the separately maintained `m_memberListSize`, not
/// `members.len()`.
#[derive(Debug, Clone, PartialEq)]
pub struct AiGroup {
    id: u32,
    members: Vec<ObjectId>,
    member_list_size: u32,
    speed: f32,
    dirty: bool,
}

impl AiGroup {
    fn new(id: u32) -> Self {
        // `AIGroup::AIGroup`: zero speed, clean, empty.
        Self {
            id,
            members: Vec::new(),
            member_list_size: 0,
            speed: 0.0,
            dirty: false,
        }
    }

    /// `AIGroup::getID`.
    pub fn id(&self) -> u32 {
        self.id
    }

    /// `m_memberList` in order, as `AIGroup::crc` walks it.
    pub fn members(&self) -> &[ObjectId] {
        &self.members
    }

    /// `m_memberListSize`, which `AIGroup::crc` transfers instead of the list
    /// length.
    pub fn member_list_size(&self) -> u32 {
        self.member_list_size
    }

    /// `m_speed` as of the last `recompute`.
    pub fn speed(&self) -> f32 {
        self.speed
    }

    /// `m_dirty`.
    pub fn dirty(&self) -> bool {
        self.dirty
    }

    /// `AIGroup::isEmpty`: the list, not the separately kept size.
    pub fn is_empty(&self) -> bool {
        self.members.is_empty()
    }

    /// `AIGroup::recompute`'s result: the stored speed and the cleared dirty
    /// bit (`reference/.../AIGroup.cpp:404-458`).
    pub(crate) fn set_speed(&mut self, speed: f32) {
        self.speed = speed;
        self.dirty = false;
    }

    /// `AIGroup::getCount`.
    pub fn count(&self) -> u32 {
        self.member_list_size
    }
}

/// `AI`'s group registry: `m_groupList` in creation order, `m_nextGroupID`,
/// `m_nextFormationID`, and each object's single `Object::m_group`
/// membership. `AI::reset` clears the list and rewinds the id counters, so
/// the first group of a game has id 1 and the first formation id 1
/// (`AI.h:294,304`, `AI.cpp:322,336-350,447-474,498-503`).
#[derive(Debug, Clone, PartialEq)]
pub struct AiGroups {
    groups: Vec<AiGroup>,
    next_group_id: u32,
    /// `AI::m_nextFormationID`. `AI::reset` calls `getNextFormationID` once
    /// past `NO_FORMATION_ID`, so a fresh registry starts here at 1
    /// (`reference/ea-AI.cpp:349-350`).
    next_formation_id: u32,
    /// `Object::m_group`, by object id. An object is in at most one group, as
    /// `Object::enterGroup` calls `leaveGroup` first
    /// (`reference/ea-Object.cpp:6306-6335`).
    membership: HashMap<ObjectId, u32>,
    /// Whether `groups` may be out of id order: only once `m_nextGroupID`
    /// has wrapped. Derived, never saved.
    unsorted: bool,
}

impl Default for AiGroups {
    /// The registry `AI::reset` leaves: group ids start at 0 (the first
    /// `createGroup` increments to 1), and the formation counter has already
    /// consumed `NO_FORMATION_ID`.
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            next_group_id: 0,
            // `AI::reset` consumed `NO_FORMATION_ID`; the first formation
            // is therefore 1.
            next_formation_id: 1,
            membership: HashMap::new(),
            unsorted: false,
        }
    }
}

impl AiGroups {
    pub fn new() -> Self {
        Self::default()
    }

    /// `AI::reset`: drop every group, rewind `m_nextGroupID` to 0, and reset
    /// `m_nextFormationID` to `NO_FORMATION_ID` before consuming it once, so
    /// the next `createGroup` hands out 1 and the next formation 1
    /// (`reference/ea-AI.cpp:336-350`).
    pub fn reset(&mut self) {
        self.groups.clear();
        self.unsorted = false;
        self.next_group_id = 0;
        self.membership.clear();
        self.next_formation_id = NO_FORMATION_ID;
        self.get_next_formation_id();
    }

    /// `AI::m_nextFormationID` as it stands.
    pub fn next_formation_id(&self) -> u32 {
        self.next_formation_id
    }

    /// `AI::getNextFormationID`: return the current id and advance
    /// (`reference/ea-AI.cpp:498-503`).
    pub fn get_next_formation_id(&mut self) -> u32 {
        let next = self.next_formation_id;
        self.next_formation_id = next.wrapping_add(1);
        next
    }

    /// `AI::m_nextGroupID` as it stands.
    pub fn next_group_id(&self) -> u32 {
        self.next_group_id
    }

    /// `AI::createGroup`: allocate `++m_nextGroupID` and append the group to
    /// the list (`reference/ea-AI.cpp:447-459`). The returned id is the
    /// group's `m_id`; it is never reused within a game.
    pub fn create_group(&mut self) -> u32 {
        self.next_group_id = self.next_group_id.wrapping_add(1);
        let id = self.next_group_id;
        if self.groups.last().is_some_and(|last| last.id >= id) {
            self.unsorted = true;
        }
        self.groups.push(AiGroup::new(id));
        id
    }

    /// The live groups in `m_groupList` order.
    pub fn list(&self) -> &[AiGroup] {
        &self.groups
    }

    pub fn len(&self) -> usize {
        self.groups.len()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty()
    }

    pub fn group(&self, id: u32) -> Option<&AiGroup> {
        self.position(id).map(|at| &self.groups[at])
    }

    pub fn group_mut(&mut self, id: u32) -> Option<&mut AiGroup> {
        self.position(id).map(move |at| &mut self.groups[at])
    }

    /// `Object::m_group` as the group's id.
    pub fn group_of_object(&self, object: ObjectId) -> Option<u32> {
        self.membership.get(&object).copied()
    }

    /// `Object::leaveGroup`: remove the object from whichever group holds it,
    /// destroying that group if it empties
    /// (`reference/ea-Object.cpp:6320-6335`).
    pub fn leave_group(&mut self, object: ObjectId) -> bool {
        match self.group_of_object(object) {
            Some(group) => self.remove_from(group, object),
            None => false,
        }
    }

    /// The group's index in `m_groupList`. `create_group` appends ids that
    /// only grow, and removal keeps the order, so the list is sorted by id
    /// and a binary search finds it, unless `m_nextGroupID` has wrapped.
    fn position(&self, id: u32) -> Option<usize> {
        if self.unsorted {
            return self.groups.iter().position(|group| group.id == id);
        }
        self.groups.binary_search_by_key(&id, |group| group.id).ok()
    }

    /// `AI::destroyGroup`: erase from `m_groupList` and destroy
    /// (`reference/ea-AI.cpp:462-478`). `AIGroup::~AIGroup` tells each member
    /// to `leaveGroup`, so every membership pointing at this group is dropped
    /// (`AIGroup.cpp:91-115`).
    pub fn destroy_group(&mut self, id: u32) -> bool {
        let Some(at) = self.position(id) else {
            return false;
        };
        let group = self.groups.remove(at);
        for member in group.members {
            if self.membership.get(&member) == Some(&id) {
                self.membership.remove(&member);
            }
        }
        true
    }

    /// `AIGroup::add`'s validity test: an object with an AI, a structure, or
    /// one that is always selectable (`AIGroup.cpp:170-204`). Everything else
    /// is silently refused.
    pub fn add_object(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        group: u32,
        object: usize,
    ) -> bool {
        let Some(o) = list.objects.get(object) else {
            return false;
        };
        let thing = &ctx.things.templates[o.template];
        if ai_at(list, object).is_none()
            && !is_kind_of(thing, "STRUCTURE")
            && !is_kind_of(thing, "ALWAYS_SELECTABLE")
        {
            return false;
        }
        let id = o.id;
        self.add_member(group, id)
    }

    /// `AIGroup::add` after its validity test: push, `++m_memberListSize`,
    /// mark dirty, then `obj->enterGroup(this)`, which removes the object
    /// from its previous group (possibly destroying it when it empties) and
    /// points `Object::m_group` here (`AIGroup.cpp:170-204`,
    /// `Object.cpp:6310-6335`).
    pub fn add_member(&mut self, group: u32, object: ObjectId) -> bool {
        let Some(at) = self.position(group) else {
            return false;
        };
        self.groups[at].members.push(object);
        self.groups[at].member_list_size = self.groups[at].member_list_size.wrapping_add(1);
        self.groups[at].dirty = true;
        // `enterGroup` keeps at most one membership. Insert the new one
        // first so removing from a different group cannot clear it.
        if let Some(previous) = self.membership.insert(object, group) {
            self.remove_from(previous, object);
            if previous == group {
                // The removal above erased the older occurrence and cleared
                // the membership marker; the occurrence just pushed remains.
                if self.position(group).is_some() {
                    self.membership.insert(object, group);
                }
            }
        }
        true
    }

    /// `AIGroup::remove`: erase the first occurrence, `--m_memberListSize`,
    /// detach the object and destroy the group if its list is now empty
    /// (`AIGroup.cpp:206-231`). The group must still exist and contain the
    /// object; the return is whether removal happened.
    pub fn remove_member(&mut self, group: u32, object: ObjectId) -> bool {
        self.remove_from(group, object)
    }

    /// Remove a member and report whether the group was destroyed, matching
    /// `AIGroup::remove`'s return value.
    pub fn remove_object(&mut self, list: &ObjectList, group: u32, object: usize) -> bool {
        match list.objects.get(object) {
            Some(o) => {
                let id = o.id;
                let destroyed = self.is_last_member(group, id);
                self.remove_member(group, id);
                destroyed
            }
            None => false,
        }
    }

    fn is_last_member(&self, group: u32, object: ObjectId) -> bool {
        self.group(group)
            .is_some_and(|g| g.members.len() == 1 && g.members.first().copied() == Some(object))
    }

    fn remove_from(&mut self, group: u32, object: ObjectId) -> bool {
        let Some(at) = self.position(group) else {
            return false;
        };
        let Some(member) = self.groups[at].members.iter().position(|&m| m == object) else {
            return false;
        };
        self.groups[at].members.remove(member);
        self.groups[at].member_list_size = self.groups[at].member_list_size.wrapping_sub(1);
        self.groups[at].dirty = true;
        // `obj->leaveGroup()` points `Object::m_group` at nothing only when it
        // pointed at this group.
        if self.membership.get(&object) == Some(&group) {
            self.membership.remove(&object);
        }
        if self.groups[at].members.is_empty() {
            // The empty group has no users left; destroy it.
            self.destroy_group(group);
        }
        true
    }

    /// `Object::enterGroup`, reachable on its own: put `object` in `group`,
    /// removing it from whatever group it was in first
    /// (`reference/ea-Object.cpp:6310-6318`).
    pub fn enter_group(&mut self, group: u32, object: ObjectId) -> bool {
        if self.position(group).is_none() {
            return false;
        }
        if let Some(previous) = self.membership.insert(object, group) {
            if previous != group {
                self.remove_from(previous, object);
            }
        }
        true
    }

    /// `AIGroup::recompute`'s speed half plus `AIGroup::getSpeed`: when dirty,
    /// take the slowest movable member's locomotor speed through
    /// [`group_speed`], then clear the dirty bit (`AIGroup.cpp:140-150,
    /// 404-458`).
    pub fn get_speed(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        group: u32,
    ) -> Option<f32> {
        let at = self.position(group)?;
        if self.groups[at].dirty {
            let members: Vec<usize> = self.groups[at]
                .members
                .iter()
                .filter_map(|&id| list.find(id))
                .collect();
            self.groups[at].speed = group_speed(list, ctx, &members);
            self.groups[at].dirty = false;
        }
        Some(self.groups[at].speed)
    }

    /// `AIGroup::recomputeGroupSpeed`: mark the stored speed stale.
    pub fn mark_dirty(&mut self, group: u32) -> bool {
        match self.group_mut(group) {
            Some(g) => {
                g.dirty = true;
                true
            }
            None => false,
        }
    }

    /// `Team::getTeamAsAIGroup`: create a group and add every member of the
    /// team's list in its order (`reference/ea-Team.cpp:1433-1445`,
    /// `reference/ea-AI.cpp:447-459`). The caller owns the returned group.
    pub fn create_team_group(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        team: usize,
    ) -> u32 {
        let group = self.create_group();
        for member in team_group(list, ctx, team) {
            self.add_object(list, ctx, group, member);
        }
        group
    }

    /// The live member object indexes, in `m_memberList` order.
    pub fn member_indices(&self, list: &ObjectList, group: u32) -> Vec<usize> {
        self.group(group).map_or_else(Vec::new, |g| {
            g.members.iter().filter_map(|&id| list.find(id)).collect()
        })
    }
}

/// `AIGroup::add` of the members of a team: those with an AI, structures and
/// what is always selectable.
pub(crate) fn team_group(list: &ObjectList, ctx: &NewObjectContext<'_>, team: usize) -> Vec<usize> {
    ctx.teams.teams[team]
        .members
        .iter()
        .copied()
        .filter(|&member| {
            let thing = &ctx.things.templates[list.objects[member].template];
            ai_at(list, member).is_some()
                || is_kind_of(thing, "STRUCTURE")
                || is_kind_of(thing, "ALWAYS_SELECTABLE")
        })
        .collect()
}

/// `getMinMaxAndCenter`: of members with an AI who are not held, and
/// whether the first of them belongs to a user formation. Retail only
/// remembers that first member's `m_formationID`, and a group of fewer
/// than two AI members is never a formation
/// (`reference/.../AIGroup.cpp:344-395`).
fn min_max_and_center(list: &ObjectList, group: &[usize]) -> ([f32; 2], [f32; 2], [f32; 3], bool) {
    let (mut min, mut max) = ([1e10f32; 2], [-1e10f32; 2]);
    let mut center = [0.0f32; 3];
    let mut count = 0;
    let mut formation_id = NO_FORMATION_ID;
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        for (sum, value) in center.iter_mut().zip(o.position) {
            *sum += value;
        }
        for axis in 0..2 {
            min[axis] = min[axis].min(o.position[axis]);
            max[axis] = max[axis].max(o.position[axis]);
        }
        if count == 0 {
            formation_id = o.formation_id;
        }
        count += 1;
    }
    let mut is_formation = formation_id != NO_FORMATION_ID;
    if count < 2 {
        is_formation = false;
    }
    (min, max, center.map(|v| v / count as f32), is_formation)
}

/// `friend_computeGroundPath`: a path from the unit nearest the center, for a
/// group spread out or on foot or wheels in numbers, or close enough together
/// to walk as one. Each member's goal is removed on the way.
fn compute_ground_path(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
) -> io::Result<Option<Path>> {
    let (min, max, group_center, _) = min_max_and_center(list, group);
    let data = ctx.ai_data;
    let sqr = |v: f32| v * v;
    let mut dist_sqr = 4.0 * sqr(data.distance_requires_group);
    let (mut infantry, mut vehicles) = (0, 0);
    let mut center_unit = None;
    let mut center_dist_sqr = dist_sqr * 10.0;
    for &member in group {
        remove_goal(list, ctx, member)?;
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        if is_kind_of(thing, "INFANTRY") {
            infantry += 1;
        } else if is_kind_of(thing, "VEHICLE") {
            if is_kind_of(thing, "AIRCRAFT") {
                continue;
            }
            vehicles += 1;
        } else {
            continue;
        }
        let (dx, dy) = (o.position[0] - pos[0], o.position[1] - pos[1]);
        dist_sqr = dist_sqr.min(dx * dx + dy * dy);
        let (dx, dy) = (
            o.position[0] - group_center[0],
            o.position[1] - group_center[1],
        );
        if center_unit.is_none() || dx * dx + dy * dy < center_dist_sqr {
            center_unit = Some(member);
            center_dist_sqr = dx * dx + dy * dy;
        }
    }
    let Some(center_unit) = center_unit else {
        return Ok(None);
    };
    let center = list.objects[center_unit].position;
    let (dx, dy) = (max[0] - min[0], max[1] - min[1]);
    if dx * dx + dy * dy > sqr(data.distance_requires_group) {
        dist_sqr = dx * dx + dy * dy;
    }
    if dist_sqr < sqr(data.min_distance_for_group) {
        return Ok(None);
    }
    let mut close_enough =
        dist_sqr > sqr(data.distance_requires_group) || infantry > 6 || vehicles > 4;
    if close_enough {
        return find_ground_path(list, ctx, center, pos, PATH_DIAMETER_IN_CELLS, false);
    }
    // All on foot with an open line to the center are close enough.
    let mut passable = true;
    for &member in group {
        let o = &list.objects[member];
        if !is_kind_of(&ctx.things.templates[o.template], "INFANTRY") {
            continue;
        }
        if let Some(module) = ai_at(list, member) {
            let surfaces = ai(list, member, module).locomotor_set.valid_surfaces;
            if !is_line_passable(
                list, ctx, member, surfaces, o.layer, o.position, center, false, true,
            )? {
                passable = false;
            }
        }
    }
    close_enough |= passable;
    if !close_enough {
        return Ok(None);
    }
    find_ground_path(list, ctx, center, pos, PATH_DIAMETER_IN_CELLS, false)
}

/// The `clampToMap` of a column's places: a computer's keep inside the
/// pathable area and others' inside what can be seen, a cell in from the edge.
fn clamp_to_map(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    dest: &mut [f32; 3],
    player: PlayerType,
) {
    let hi = if player == PlayerType::Computer {
        maximum_pathfind_extent(ctx)
    } else {
        active_extent_hi(list.partition.active_boundary, ctx.terrain)
    };
    for axis in 0..2 {
        if dest[axis] < PATHFIND_CELL_SIZE_F {
            dest[axis] = PATHFIND_CELL_SIZE_F;
        }
        if dest[axis] > hi[axis] - PATHFIND_CELL_SIZE_F {
            dest[axis] = hi[axis] - PATHFIND_CELL_SIZE_F;
        }
    }
}

/// `Coord2D::normalize`.
fn normalized(v: [f32; 2]) -> [f32; 2] {
    let length = (v[0] * v[0] + v[1] * v[1]).sqrt();
    if length == 0.0 {
        return v;
    }
    [v[0] / length, v[1] / length]
}

/// A member's place in `SimpleObjectIterator`, with its columns.
struct Marcher {
    member: usize,
    numeric: f32,
    /// The wide column at the destination and the narrow one along the path.
    wide: i32,
    narrow: i32,
}

/// `SimpleObjectIterator::sort` of `ITER_SORTED_FAR_TO_NEAR`, a stable merge.
fn sort_far_to_near(marchers: &mut [Marcher]) {
    marchers.sort_by(|a, b| {
        b.numeric
            .partial_cmp(&a.numeric)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// The evening of a column: the emptiest of `columns` (of every `step`) nearest
/// to the one wanted, `center` being the column of no offset.
fn even_column(columns: &mut [i32], step: usize, center: i32, wanted: i32) -> i32 {
    let min = columns.iter().step_by(step).copied().min().unwrap_or(0);
    let (mut delta, mut best) = (10000, -1);
    for (i, &count) in columns.iter().enumerate().step_by(step) {
        if count == min {
            let dx = (center + wanted - i as i32).abs();
            if dx < delta {
                delta = dx;
                best = i as i32;
            }
        }
    }
    if best >= 0 {
        columns[best as usize] += 1;
        return best - center;
    }
    wanted
}

/// `AIGroup::friend_moveInfantryToPos` and `friend_moveVehicleToPos`: those of
/// the kind that are enough to march do so along the ground path, each with a
/// path of its own alongside it at an offset for its column, in columns kept
/// even, to places at the destination in a wider set of columns behind the
/// goal. Whether they went; a path too short for either drops it.
fn move_column_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
    ground_path: &mut Option<Path>,
    infantry: bool,
) -> io::Result<bool> {
    let Some(path) = ground_path.as_ref() else {
        return Ok(false);
    };
    let center = group_center(list, group);
    let mut nodes = Vec::new();
    let mut node = path.first();
    while let Some(at) = node {
        nodes.push(path.nodes[at].position);
        node = path.nodes[at].next_optimized;
    }
    let end_point = path.nodes[path.last().expect("a node")].position;
    let far_enough_sqr = (PATH_DIAMETER_IN_CELLS as f32 * PATHFIND_CELL_SIZE_F).powi(2);
    let dist_sqr = |a: [f32; 3], b: [f32; 3]| (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2);
    let start_point = nodes[0];
    let start_node = nodes
        .iter()
        .position(|&n| dist_sqr(n, start_point) > far_enough_sqr);
    let mut end_node = nodes
        .iter()
        .rposition(|&n| dist_sqr(n, end_point) > far_enough_sqr);
    if !infantry && end_node == Some(0) {
        end_node = None;
    }
    let (Some(start_node), Some(end_node)) = (start_node, end_node) else {
        *ground_path = None;
        return Ok(false);
    };
    let mut start_vector = normalized([
        nodes[start_node][0] - start_point[0],
        nodes[start_node][1] - start_point[1],
    ]);
    let end_vector = normalized([
        end_point[0] - nodes[end_node][0],
        end_point[1] - nodes[end_node][1],
    ]);
    let normal_of = |v: [f32; 2]| normalized([-v[1], v[0]]);
    let mut start_normal = normal_of(start_vector);
    let end_normal = normal_of(end_vector);

    let mut use_end_vector = false;
    let mut player_type = PlayerType::Computer;
    let mut marchers = Vec::new();
    for &member in group {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        if o.disabled_mask & DISABLED_HELD != 0 {
            continue;
        }
        if !is_kind_of(thing, if infantry { "INFANTRY" } else { "VEHICLE" }) {
            continue;
        }
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        if infantry {
            if is_kind_of(thing, "MOB_NEXUS") {
                return Ok(false);
            }
        } else if !is_doing_ground_movement(list, ctx, member, ai(list, member, module))? {
            continue;
        }
        let player = controlling_player(list, ctx, member);
        player_type = ctx.players.players[player].player_type;
        let at = list.objects[member].position;
        remove_goal(list, ctx, member)?;
        let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
        marchers.push(Marcher {
            member,
            numeric: dx * start_normal[0] + dy * start_normal[1],
            wide: 0,
            narrow: 0,
        });
        if dist_sqr(at, start_point) > dist_sqr(at, end_point) {
            use_end_vector = true;
        }
    }
    let units = marchers.len() as i32;
    let min_units = if infantry {
        ctx.ai_data.min_infantry_for_group
    } else {
        ctx.ai_data.min_vehicles_for_group
    };
    if units < min_units {
        return Ok(false);
    }
    // Each insertion heads the original's list.
    marchers.reverse();
    if use_end_vector {
        start_vector = end_vector;
        start_normal = end_normal;
        for marcher in &mut marchers {
            let at = list.objects[marcher.member].position;
            let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
            marcher.numeric = dx * start_normal[0] + dy * start_normal[1];
        }
    }
    sort_far_to_near(&mut marchers);

    let priority = |list: &ObjectList, ctx: &NewObjectContext<'_>, member: usize| {
        ai_at(list, member).and_then(|module| current_locomotor_priority(list, ctx, member, module))
    };
    let few = if infantry { 16 } else { 5 };
    let mut next = Vec::with_capacity(marchers.len());
    for (index, marcher) in marchers.iter().enumerate() {
        let index = index as i32;
        let (narrow, wide) = if infantry {
            let narrow = (1 - index / ((units + 1) / 3).max(1)).max(-1);
            let wide = (2 - index / ((units + 3) / 5).max(1)).max(-2);
            (narrow, wide)
        } else {
            let mut narrow = 1 - index / ((units + 1) / 2).max(1);
            if narrow == 0 {
                narrow = -1;
            }
            let wide = (1 - index / ((units + 1) / 3).max(1)).max(-1);
            (narrow, wide)
        };
        let wide = if units < few { narrow } else { wide };
        let mut adjust = 0.0f32;
        if infantry {
            // Without a locomotor it counts as at the front, here only.
            match priority(list, ctx, marcher.member) {
                Some(p) if p == LOCO_MOVES_MIDDLE => adjust = -100.0 * PATHFIND_CELL_SIZE_F,
                Some(0) => adjust = -200.0 * PATHFIND_CELL_SIZE_F,
                _ => {}
            }
        }
        let at = list.objects[marcher.member].position;
        let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
        next.push(Marcher {
            member: marcher.member,
            numeric: adjust + dx * start_vector[0] + dy * start_vector[1],
            wide,
            narrow,
        });
    }
    // Each insertion heads the original's list.
    next.reverse();
    let mut marchers = next;
    sort_far_to_near(&mut marchers);

    // Even out the columns, by priority on foot. Vehicles leave out the
    // priority but not its loop, so they are evened three times over.
    let (mut narrow_columns, mut wide_columns) = if infantry {
        (vec![0; 3], vec![0; 5])
    } else {
        (vec![0; 3], vec![0; 3])
    };
    for group_priority in (0..=LOCO_MOVES_FRONT).rev() {
        for marcher in &mut marchers {
            let (step, narrow_center, wide_center) = if infantry { (1, 1, 2) } else { (2, 1, 1) };
            if infantry {
                let p = priority(list, ctx, marcher.member).unwrap_or(LOCO_MOVES_MIDDLE);
                if p != group_priority {
                    continue;
                }
            }
            marcher.narrow = even_column(&mut narrow_columns, step, narrow_center, marcher.narrow);
            marcher.wide = even_column(&mut wide_columns, 1, wide_center, marcher.wide);
            if units < few {
                marcher.wide = marcher.narrow;
            }
        }
    }

    let mut column_factor = [0; 5];
    let layer = layer_for_destination(list, ctx, pos)?;
    let cell = PATHFIND_CELL_SIZE_F;
    for marcher in &marchers {
        let unit = marcher.member;
        let (narrow, wide) = (marcher.narrow, marcher.wide);
        let factor = column_factor[(wide + 2) as usize];
        column_factor[(wide + 2) as usize] = factor + 1;
        let side = if factor & 1 != 0 {
            0.5 * cell
        } else {
            -0.5 * cell
        };

        let mut own_path: Vec<[f32; 3]> = Vec::new();
        let mut node = start_node;
        let mut previous = 0;
        let mut prev_pos = list.objects[unit].position;
        loop {
            let mut dest = nodes[node];
            let Some(next_node) =
                (node + 1..nodes.len()).find(|&n| dist_sqr(nodes[n], dest) > far_enough_sqr)
            else {
                break;
            };
            let corner = [
                nodes[next_node][0] - nodes[previous][0],
                nodes[next_node][1] - nodes[previous][1],
            ];
            let corner_normal = normalized([-corner[1], corner[0]]);
            let offset = if infantry { cell * 2.1 } else { cell * 1.5 };
            for axis in 0..2 {
                dest[axis] += offset * narrow as f32 * corner_normal[axis];
                dest[axis] += side * corner_normal[axis];
            }
            let current = [dest[0] - prev_pos[0], dest[1] - prev_pos[1]];
            clamp_to_map(list, ctx, &mut dest, player_type);
            if corner[0] * current[0] + corner[1] * current[1] > 0.0 {
                own_path.push(dest);
                prev_pos = dest;
            }
            node += 1;
            for n in previous + 1..node {
                if dist_sqr(nodes[n], nodes[node]) > far_enough_sqr {
                    previous = n;
                }
            }
        }

        let mut dest = pos;
        let offset = if infantry {
            cell * 2.2
        } else if units < 5 {
            cell * 1.5
        } else {
            cell * 3.2
        };
        for axis in 0..2 {
            dest[axis] += offset * wide as f32 * end_normal[axis];
            if factor & 1 != 0 {
                dest[axis] += cell * end_normal[axis];
            }
        }
        if infantry {
            let p = priority(list, ctx, unit).unwrap_or(LOCO_MOVES_MIDDLE);
            let delta = p as i32 - LOCO_MOVES_FRONT as i32;
            for axis in 0..2 {
                dest[axis] += delta as f32 * cell * end_vector[axis];
            }
        }
        for axis in 0..2 {
            dest[axis] -= factor as f32 * offset * end_vector[axis];
        }
        dest[2] = layer_height(list, ctx, dest[0], dest[1], layer)?;
        while let Some(&last) = own_path.last() {
            let current = [dest[0] - last[0], dest[1] - last[1]];
            if end_vector[0] * current[0] + end_vector[1] * current[1] <= 0.0 {
                own_path.pop();
            } else {
                break;
            }
        }
        clamp_to_map(list, ctx, &mut dest, player_type);
        adjust_destination(list, ctx, unit, &mut dest)?;
        update_goal(list, ctx, unit, dest, LAYER_GROUND)?;
        own_path.push(dest);
        let module = ai_at(list, unit).expect("a marcher has an AI");
        ai_follow_path(list, ctx, unit, module, own_path, INVALID_ID, source, false)?;
    }
    Ok(true)
}

/// `clampWaypointPosition`.
fn clamp_waypoint_position(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: &mut [f32; 3],
    margin: i32,
) {
    let hi = active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let margin = margin as f32;
    let (lo, hi) = ([margin; 2], [hi[0] - margin, hi[1] - margin]);
    let inside = (lo[0]..=hi[0]).contains(&pos[0]) && (lo[1]..=hi[1]).contains(&pos[1]);
    if !inside {
        for axis in 0..2 {
            if pos[axis] > hi[axis] {
                pos[axis] = hi[axis];
            } else if pos[axis] < lo[axis] {
                pos[axis] = lo[axis];
            }
        }
        pos[2] = crate::terrain::ground_height(ctx.terrain, pos[0], pos[1]);
    }
}

/// `computeIndividualDestination`, not in a formation: the unit's offset from
/// the center, no more than six of its radii, at the group's destination.
fn compute_individual_destination(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    group_dest: [f32; 3],
    center: [f32; 3],
) -> io::Result<[f32; 3]> {
    let o = &list.objects[object];
    let (mut vx, mut vy) = (o.position[0] - center[0], o.position[1] - center[1]);
    let radius = bounding_circle_radius(&o.geometry);
    let length = (vx * vx + vy * vy).sqrt();
    let wanted = length.min(6.0 * radius);
    if length != 0.0 {
        vx = vx / length * wanted;
        vy = vy / length * wanted;
    }
    let layer = layer_for_destination(list, ctx, group_dest)?;
    let (x, y) = (group_dest[0] + vx, group_dest[1] + vy);
    let mut dest = [x, y, layer_height(list, ctx, x, y, layer)?];
    if let Some(module) = ai_at(list, object) {
        if is_doing_ground_movement(list, ctx, object, ai(list, object, module))? {
            adjust_destination_for_group(list, ctx, object, &mut dest, group_dest)?;
            update_goal(list, ctx, object, dest, LAYER_GROUND)?;
        }
    }
    Ok(dest)
}

/// `AIGroup::groupCreateFormation`: make the current selection a user
/// formation, or dissolve it when the members already are one
/// (`reference/.../AIGroup.cpp:2593-2630`). Every member with an AI gets the
/// new id (or `NO_FORMATION_ID`) and its offset from the group's center; the
/// id is allocated whether or not the group is already a formation.
pub fn group_create_formation(list: &mut ObjectList, group: &[usize]) {
    let (_, _, center, mut is_formation) = min_max_and_center(list, group);
    let id = list.ai_groups.get_next_formation_id();

    let mut count = 0;
    let mut count_id = NO_FORMATION_ID;
    for &member in group {
        count += 1;
        count_id = list.objects[member].formation_id;
    }
    if count == 1 && count_id != NO_FORMATION_ID {
        is_formation = true;
    }
    let id = if is_formation { NO_FORMATION_ID } else { id };

    for &member in group {
        if ai_at(list, member).is_none() {
            continue;
        }
        let pos = list.objects[member].position;
        let offset = [pos[0] - center[0], pos[1] - center[1]];
        let o = &mut list.objects[member];
        o.formation_id = id;
        o.formation_offset = offset;
    }
}

/// `AIGroup::friend_moveFormationToPos` (`reference/.../AIGroup.cpp:1040-1138`):
/// every member keeps its formation offset from the destination, along the
/// group's ground path when one exists (the path's first and last nodes more
/// than `PATH_DIAMETER_IN_CELLS` apart), or straight to the destination
/// otherwise. A member without an AI is a NULL dereference in retail; the
/// port stops by name instead.
fn move_formation_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
    ground_path: Option<&Path>,
) -> io::Result<()> {
    // `getCenter` returns false when every member is held.
    if group
        .iter()
        .all(|&member| list.objects[member].disabled_mask & DISABLED_HELD != 0)
    {
        return Ok(());
    }

    // `AIMoveToState::onEnter` and `AIFollowPathState::onEnter` give a
    // formation member its group's slowest speed
    // (`reference/.../AIStates.cpp:2059-2065,3280-3286`).
    let formation_speed = group_speed(list, ctx, group);

    let far_enough_sqr = (PATH_DIAMETER_IN_CELLS as f32 * PATHFIND_CELL_SIZE_F).powi(2);
    let mut start_node = None;
    let mut end_node = None;
    let mut end_point = pos;
    if let Some(path) = ground_path {
        if let (Some(first), Some(last)) = (path.first(), path.last()) {
            let start_point = path.nodes[first].position;
            let mut node = Some(first);
            while let Some(n) = node {
                let (dx, dy) = (
                    path.nodes[n].position[0] - start_point[0],
                    path.nodes[n].position[1] - start_point[1],
                );
                if dx * dx + dy * dy > far_enough_sqr {
                    start_node = Some(n);
                    break;
                }
                node = path.nodes[n].next_optimized;
            }
            end_point = path.nodes[last].position;
            let mut node = Some(first);
            while let Some(n) = node {
                let (dx, dy) = (
                    path.nodes[n].position[0] - end_point[0],
                    path.nodes[n].position[1] - end_point[1],
                );
                if dx * dx + dy * dy > far_enough_sqr {
                    end_node = Some(n);
                }
                node = path.nodes[n].next_optimized;
            }
            if let Some(end) = end_node {
                let mut node = Some(end);
                while let Some(n) = node {
                    if Some(n) == start_node {
                        end_node = None;
                    }
                    node = path.nodes[n].next_optimized;
                }
            }
            if start_node.is_none() || end_node.is_none() {
                start_node = None;
                end_node = None;
            }
        }
    }

    for &member in group {
        if list.objects[member].disabled_mask & DISABLED_HELD != 0 {
            continue;
        }
        let offset = list.objects[member].formation_offset;
        let Some(module) = ai_at(list, member) else {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a formation move with a member that has no AI is not ported",
            ));
        };
        if let (Some(start), Some(end), Some(path)) = (start_node, end_node, ground_path) {
            let mut points = Vec::new();
            let mut node = Some(start);
            while let Some(n) = node {
                let mut point = path.nodes[n].position;
                point[0] += offset[0];
                point[1] += offset[1];
                points.push(point);
                if n == end {
                    break;
                }
                node = path.nodes[n].next_optimized;
            }
            let mut dest = end_point;
            dest[0] += offset[0];
            dest[1] += offset[1];
            adjust_destination(list, ctx, member, &mut dest)?;
            update_goal(list, ctx, member, dest, LAYER_GROUND)?;
            points.push(dest);
            ai_follow_path(list, ctx, member, module, points, INVALID_ID, source, false)?;
        } else {
            let mut dest = end_point;
            dest[0] += offset[0];
            dest[1] += offset[1];
            ai_move_to_position(list, ctx, member, module, dest, source)?;
        }
        if list.objects[member].formation_id != NO_FORMATION_ID
            && matches!(
                ai(list, member, module).machine.as_ref().map(|m| &m.state),
                Some(AiStateId::MoveTo(_) | AiStateId::FollowPath(_))
            )
        {
            ai_mut(list, member, module).desired_speed = formation_speed;
        }
    }
    Ok(())
}

/// `getHelicopterOffset` (`reference/.../AIGroup.cpp:1821-1850`): the first
/// helicopter goes to the point itself, each later one around a circle of
/// 70-unit steps, widening a ring at a time.
fn helicopter_offset(pos: [f32; 3], index: i32) -> [f32; 3] {
    if index == 0 {
        return pos;
    }
    const CIRCLE: f32 = 2.0 * std::f32::consts::PI;
    let assumed_heli_diameter = 70.0f32;
    let mut radius = assumed_heli_diameter;
    let mut circumference = radius * CIRCLE;
    let mut angle = 0.0f32;
    let mut angle_between_each_chopper = assumed_heli_diameter / circumference * CIRCLE;
    for _ in 1..index {
        angle += angle_between_each_chopper;
        if angle > CIRCLE {
            radius += assumed_heli_diameter;
            circumference = radius * CIRCLE;
            angle_between_each_chopper = assumed_heli_diameter / circumference * CIRCLE;
            angle -= CIRCLE;
        }
    }
    // `FSIN` and `FCOS` stay on the x87 stack for the multiply
    // (`0x651d7f`-`0x651dab`).
    let (sin, cos) = iron_dunes_core::fast_math::x87_sin_cos_ext(angle);
    [
        pos[0] + iron_dunes_core::fast_math::x87_mul_ext(radius, sin),
        pos[1] + iron_dunes_core::fast_math::x87_mul_ext(radius, cos),
        pos[2],
    ]
}

/// `AIGroup::groupTightenToPosition` (`reference/.../AIGroup.cpp:1856-1936`):
/// the nearest to the point first, each told to tighten there; a helicopter
/// takes its place from [`helicopter_offset`] (and the AI's command source),
/// and the pathfinder's positions are updated after every order.
pub fn group_tighten_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    let mut movers = Vec::new();
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0
            || is_kind_of(&ctx.things.templates[o.template], "IMMOBILE")
            || ai_at(list, member).is_none()
        {
            continue;
        }
        let (dx, dy) = (o.position[0] - pos[0], o.position[1] - pos[1]);
        movers.push((dx * dx + dy * dy, member));
    }
    movers.reverse();
    movers.sort_by(|a, b| a.0.total_cmp(&b.0));

    let mut helicopter_index = 0;
    for &(_, member) in &movers {
        let module = ai_at(list, member).expect("a mover has an AI");
        if is_kind_of(
            &ctx.things.templates[list.objects[member].template],
            "PRODUCED_AT_HELIPAD",
        ) {
            let offset = helicopter_offset(pos, helicopter_index);
            helicopter_index += 1;
            ai_tighten_to_position(list, ctx, member, module, offset, CommandSource::Ai)?;
        } else {
            ai_tighten_to_position(list, ctx, member, module, pos, source)?;
        }
    }
    for &(_, member) in &movers {
        let position = list.objects[member].position;
        crate::pathfind::update_pos(list, ctx, member, position)?;
    }
    Ok(())
}

/// `ScaleRect2D` (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameClient/Line2D.cpp:354-366`):
/// grow (or shrink) a rectangle around its center by a factor.
fn scale_rect(min: &mut [f32; 2], max: &mut [f32; 2], factor: f32) {
    let factor = factor - 1.0;
    let delta_width = (max[0] - min[0]) * factor * 0.5;
    let delta_height = (max[1] - min[1]) * factor * 0.5;
    min[0] -= delta_width;
    min[1] -= delta_height;
    max[0] += delta_width;
    max[1] += delta_height;
}

/// `AIGroup::groupMoveToPosition` without a waypoint to add to: the nearest
/// to the destination first, each to its own place there. A script's group is
/// never told to tighten.
pub fn group_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    group_move_to_position_internal(list, ctx, group, pos, source, false)
}

/// `AIGroup::groupMoveToPosition` with `addWaypoint` (`AIGroup.cpp:1552-1755`):
/// the same individual destinations, appended to each moving member's current
/// goal path rather than replacing its order. Retail skips the group ground
/// path and column movement for this form.
pub fn group_move_to_position_append(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    group_move_to_position_internal(list, ctx, group, pos, source, true)
}

fn group_move_to_position_internal(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
    add_waypoint: bool,
) -> io::Result<()> {
    let (mut min, mut max, _center, mut is_formation) = min_max_and_center(list, group);
    if add_waypoint {
        is_formation = false;
    }
    let (did_infantry, did_vehicles) = if add_waypoint || is_formation {
        (false, false)
    } else {
        let mut ground_path = compute_ground_path(list, ctx, group, pos)?;
        let did_infantry =
            move_column_to_position(list, ctx, group, pos, source, &mut ground_path, true)?;
        let did_vehicles =
            move_column_to_position(list, ctx, group, pos, source, &mut ground_path, false)?;
        (did_infantry, did_vehicles)
    };
    let mut tighten_group = false;
    if !is_formation
        && source == CommandSource::Player
        && list.group_move_click_to_gather_factor > 0.0
    {
        scale_rect(&mut min, &mut max, list.group_move_click_to_gather_factor);
        if pos[0] >= min[0] && pos[0] <= max[0] && pos[1] >= min[1] && pos[1] <= max[1] {
            tighten_group = true;
        }
    }
    let mut extra_margin = 0.0f32;
    for &member in group {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        if is_kind_of(thing, "PRODUCED_AT_HELIPAD") {
            is_formation = false;
            extra_margin = extra_margin.max(o.geometry.major_radius);
        } else if is_kind_of(thing, "AIRCRAFT") {
            if let Some(module) = ai_at(list, member) {
                if !is_doing_ground_movement(list, ctx, member, ai(list, member, module))? {
                    tighten_group = false;
                    is_formation = false;
                }
            }
            extra_margin = extra_margin.max(STD_AIRCRAFT_EXTRA_MARGIN);
        }
    }
    let mut goal = pos;
    let margin = (STD_WAYPOINT_CLAMP_MARGIN as f32 + extra_margin) as i32;
    clamp_waypoint_position(list, ctx, &mut goal, margin);
    if tighten_group {
        is_formation = false;
        if !add_waypoint {
            // `AIGroup.cpp:1622-1635` measures both sides from x (retail's
            // typo), truncating to cells.
            let dx = ((max[0] - min[0]) / PATHFIND_CELL_SIZE_F) as i32;
            let dy = ((max[0] - min[0]) / PATHFIND_CELL_SIZE_F) as i32;
            let cells = dx.wrapping_mul(dy);
            if cells < 2000 {
                group_tighten_to_position(list, ctx, group, goal, source)?;
                return Ok(());
            }
        }
    }
    if is_formation {
        let ground_path = compute_ground_path(list, ctx, group, goal)?;
        move_formation_to_position(list, ctx, group, goal, source, ground_path.as_ref())?;
        return Ok(());
    }
    let mut movers = Vec::new();
    for &member in group {
        let o = &list.objects[member];
        let thing = &ctx.things.templates[o.template];
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        if o.disabled_mask & DISABLED_HELD != 0 || is_kind_of(thing, "IMMOBILE") {
            continue;
        }
        if is_kind_of(thing, "INFANTRY") && did_infantry {
            continue;
        }
        if is_kind_of(thing, "VEHICLE")
            && did_vehicles
            && is_doing_ground_movement(list, ctx, member, ai(list, member, module))?
            && !is_kind_of(thing, "CLIFF_JUMPER")
        {
            continue;
        }
        // `AIGroup.cpp:1705`: an ordinary move takes the unit out of its
        // user formation.
        list.objects[member].formation_id = NO_FORMATION_ID;
        remove_goal(list, ctx, member)?;
        let o = &list.objects[member];
        let (dx, dy) = (o.position[0] - goal[0], o.position[1] - goal[1]);
        movers.push((dx * dx + dy * dy, member));
    }
    // Each insertion heads the original's list, before its stable sort.
    movers.reverse();
    movers.sort_by(|a, b| a.0.total_cmp(&b.0));
    // The nearest is the center each offset is measured from.
    let Some(center) = movers.first().map(|&(_, m)| list.objects[m].position) else {
        return Ok(());
    };
    for (_, member) in movers {
        let dest = compute_individual_destination(list, ctx, member, goal, center)?;
        let module = ai_at(list, member).expect("a mover has an AI");
        delay_stealth_mood_check(list, ctx, member, module, source);
        if add_waypoint {
            super::moving::ai_follow_path_append(list, ctx, member, module, dest, source)?;
        } else {
            ai_move_to_position(list, ctx, member, module, dest, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::getCenter`: of those with an AI not held inside something.
pub(crate) fn group_center(list: &ObjectList, group: &[usize]) -> [f32; 3] {
    let mut sum = [0.0; 3];
    let mut count = 0;
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0 || ai_at(list, member).is_none() {
            continue;
        }
        for (s, v) in sum.iter_mut().zip(o.position) {
            *s += v;
        }
        count += 1;
    }
    if count == 0 {
        return group
            .first()
            .map_or([0.0; 3], |&member| list.objects[member].position);
    }
    sum.map(|v| v / count as f32)
}

/// `AIGroup::recompute`'s speed: the slowest of those that can move, leaving
/// out any slowed by damage, who fall out of formation.
pub(crate) fn group_speed(list: &ObjectList, ctx: &NewObjectContext<'_>, group: &[usize]) -> f32 {
    let mut speed = 9_999_999_999.9f32;
    for &member in group {
        let o = &list.objects[member];
        if is_kind_of(&ctx.things.templates[o.template], "IMMOBILE")
            || o.disabled_mask & DISABLED_HELD != 0
        {
            continue;
        }
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        let max = super::locomotion::current_locomotor_speed(list, ctx, member, module);
        let damage = crate::body::damage_state(list, member);
        if speed > max && damage < ctx.minefield.movement_penalty_damage_state {
            speed = max;
        }
    }
    speed
}

/// `ContainModuleInterface::getContainedItemsList`: a transport's or
/// garrison's own list, an overlord's (redirected to its first rider's contain
/// once that is active), a tunnel's or cave's shared tracker, and for the
/// other open containers, which keep no list of their own here, the objects
/// contained by it in the order they went in.
pub(crate) fn rider_list(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    member: usize,
) -> Vec<usize> {
    let o = &list.objects[member];
    let nuggets = &ctx.things.templates[o.template].behavior_modules;
    // `Object::getContain()` is null without a contain module: nothing
    // rides it, and callers (`AI::findClosestEnemy`'s priority loop among
    // them) skip it rather than scan the object list.
    let Some(module) = o.modules.iter().find(|m| match m.kind {
        ModuleKind::Behavior(i) => nuggets[i].name.ends_with(b"Contain"),
        _ => false,
    }) else {
        return Vec::new();
    };
    match &module.state {
        ModuleState::Overlord(contain) => {
            // `OverlordContain::getRedirectedContain`: a portable structure
            // turns redirection on, and its own contain answers for the
            // overlord if it has one.
            if contain.redirection_activated {
                if let Some(&first) = contain.contained.first() {
                    if crate::contain::has_contain(list, ctx, first) {
                        return rider_list(list, ctx, first);
                    }
                }
            }
            return contain.contained.clone();
        }
        ModuleState::Transport(contain) => return contain.contained.clone(),
        ModuleState::Garrison(state) => return state.contain.contained.clone(),
        _ => {}
    }
    // `TunnelContain::getContainedItemsList` and `CaveContain`'s override use
    // the shared tracker, not the contain module's own list.
    if crate::contain::has_tunnel_contain(list, ctx, member) {
        if let Some(cave) = o.modules.iter().find_map(|m| match &m.state {
            ModuleState::Cave(cave) => Some(cave),
            _ => None,
        }) {
            return usize::try_from(cave.cave_index)
                .ok()
                .and_then(|index| list.cave_trackers.get(index))
                .and_then(Option::as_ref)
                .map_or_else(Vec::new, |tracker| tracker.contained.clone());
        }
        return ctx.players.players[controlling_player(list, ctx, member)]
            .tunnel_system
            .as_ref()
            .map_or_else(Vec::new, |tracker| tracker.contained.clone());
    }
    // `OpenContain::m_containList`'s push order, which only the object's
    // containment frame and index still record.
    crate::contain::contained_by_riders(list, member)
}

/// `AIGroup::groupAttackObject`, not forced: the members not held, nearest
/// the victim first (a stable sort of the original's list, each insertion
/// at its head). The riders of a container that lets them fire attack too,
/// if they could; a spawner's slaves without free will are told to attack
/// (`aiForceAttackObject`, whose force only reaches a turret's own choice of
/// target, which is not ported); then the member itself, but not the victim.
pub fn group_attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    victim: usize,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    use super::attack::ai_attack_object_with_max_shots;
    let victim_pos = list.objects[victim].position;
    let mut members: Vec<(f32, usize)> = group
        .iter()
        .copied()
        .filter(|&m| list.objects[m].disabled_mask & DISABLED_HELD == 0)
        .map(|m| {
            let p = list.objects[m].position;
            let (dx, dy) = (p[0] - victim_pos[0], p[1] - victim_pos[1]);
            (dx * dx + dy * dy, m)
        })
        .collect();
    members.reverse();
    members.sort_by(|a, b| a.0.total_cmp(&b.0));
    for (_, member) in members {
        if crate::contain::has_contain(list, ctx, member)
            && crate::contain::is_passenger_allowed_to_fire(list, ctx, member, None)?
        {
            let riders = rider_list(list, ctx, member);
            for rider in riders {
                if crate::ai::mood::is_able_to_attack_specific_object(
                    list, ctx, rider, victim, source,
                )? {
                    if let Some(module) = ai_at(list, rider) {
                        ai_attack_object_with_max_shots(
                            list, ctx, rider, module, victim, max_shots, source,
                        )?;
                    }
                }
            }
        }
        let slaves = list.objects[member]
            .modules
            .iter()
            .enumerate()
            .find_map(|(at, m)| match &m.state {
                ModuleState::Spawn(spawn) => Some((at, spawn.spawn_ids.clone())),
                _ => None,
            });
        if let Some((at, slaves)) = slaves {
            let free = matches!(
                crate::upgrade::module_data(list, ctx, member, at),
                Some(iron_dunes_data::module::ModuleData::SpawnBehavior(d)) if d.slaves_have_free_will
            );
            if !free {
                for id in slaves {
                    let Some(slave) = list.find(id) else {
                        continue;
                    };
                    if let Some(module) = ai_at(list, slave) {
                        ai_attack_object_with_max_shots(
                            list, ctx, slave, module, victim, max_shots, source,
                        )?;
                    }
                }
            }
        }
        if member != victim {
            if let Some(module) = ai_at(list, member) {
                ai_attack_object_with_max_shots(
                    list, ctx, member, module, victim, max_shots, source,
                )?;
            }
        }
    }
    Ok(())
}

/// `AIGroup::releaseWeaponLockForGroup`: every member's `Object::releaseWeaponLock`.
pub fn group_release_weapon_lock(
    list: &mut ObjectList,
    group: &[usize],
    lock: crate::weapon::WeaponLock,
) {
    for &member in group {
        crate::weapon::release_weapon_lock(list, member, lock);
    }
}

/// `AIGroup::setWeaponLockForGroup`: whether any member held a weapon in
/// `slot` (`Object::setWeaponLock`'s return, which ignores a temporary lock
/// meeting a permanent one).
pub fn group_set_weapon_lock(
    list: &mut ObjectList,
    group: &[usize],
    slot: usize,
    lock: crate::weapon::WeaponLock,
) -> bool {
    let mut any = false;
    for &member in group {
        if crate::weapon::set_weapon_lock(&mut list.objects[member].weapon_set, slot, lock) {
            any = true;
        }
    }
    any
}

/// `AIGroup::isIdle`: every member with an AI is idle or effectively dead;
/// a null or AI-less member is skipped. The original returns the last
/// member's `isIdle || dead`, which is the same answer. The virtual
/// `isIdle` answers as of the call ([`crate::ai::is_idle_now`]).
pub fn group_is_idle(list: &ObjectList, group: &[usize]) -> bool {
    for &member in group {
        let o = &list.objects[member];
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        if !(crate::ai::is_idle_now(list, member, module) || o.effectively_dead) {
            return false;
        }
    }
    true
}

/// `AIGroup::setMineClearingDetail`: `Object::setWeaponSetFlag` (or its
/// clear) on every member, which reloads the weapon set the flag selects.
pub fn group_set_mine_clearing_detail(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    group: &[usize],
    set: bool,
) {
    for &member in group {
        if set {
            set_weapon_set_flag(
                list,
                ctx,
                member,
                crate::module::WEAPONSET_MINE_CLEARING_DETAIL,
            );
        } else {
            clear_weapon_set_flag(
                list,
                ctx,
                member,
                crate::module::WEAPONSET_MINE_CLEARING_DETAIL,
            );
        }
    }
}

/// `AIGroup::groupAttackPosition`'s slave branch:
/// `SpawnBehavior::orderSlavesToAttackPosition`.
fn slaves_attack_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    member: usize,
    pos: [f32; 3],
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    let slaves = list.objects[member]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
            _ => None,
        });
    let Some(slaves) = slaves else {
        return Ok(());
    };
    for id in slaves {
        let Some(slave) = list.find(id) else {
            continue;
        };
        if let Some(module) = ai_at(list, slave) {
            super::chase::ai_attack_position(list, ctx, slave, module, pos, max_shots, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupAttackPosition`: each member attacks `pos` (its own place
/// when there is none), its riders then its slaves first. A container whose
/// passengers may fire orders each rider that can use a weapon against the
/// position, now or after moving (`AIGroup.cpp:2223-2282`).
pub fn group_attack_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: Option<[f32; 3]>,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        let attack_pos = pos.unwrap_or(list.objects[member].position);
        if crate::contain::has_contain(list, ctx, member)
            && crate::contain::is_passenger_allowed_to_fire(list, ctx, member, None)?
        {
            for rider in rider_list(list, ctx, member) {
                if super::mood::is_able_to_use_weapon_against_position(
                    list, ctx, rider, attack_pos,
                )? {
                    if let Some(module) = ai_at(list, rider) {
                        super::chase::ai_attack_position(
                            list, ctx, rider, module, attack_pos, max_shots, source,
                        )?;
                    }
                }
            }
        }
        let free = list.objects[member]
            .modules
            .iter()
            .enumerate()
            .find_map(|(at, m)| matches!(m.state, ModuleState::Spawn(_)).then_some(at))
            .is_some_and(|at| {
                matches!(
                    crate::upgrade::module_data(list, ctx, member, at),
                    Some(iron_dunes_data::module::ModuleData::SpawnBehavior(d))
                        if d.slaves_have_free_will
                )
            });
        if !free {
            slaves_attack_position(list, ctx, member, attack_pos, max_shots, source)?;
        }
        if let Some(module) = ai_at(list, member) {
            super::chase::ai_attack_position(
                list, ctx, member, module, attack_pos, max_shots, source,
            )?;
        }
    }
    Ok(())
}

/// `AIGroup::groupForceAttackObject`: `groupAttackObjectPrivate(TRUE, ...)`
/// (`AIGroup.cpp:2124-2201`). Riders are filtered by the forced ability check
/// and then attacked forcibly, and a spawner's slaves and the member itself
/// use `aiForceAttackObject`; as in retail, the victim itself is not ordered.
pub fn group_force_attack_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    victim: usize,
    max_shots: i32,
    source: CommandSource,
) -> io::Result<()> {
    use super::attack::ai_force_attack_object_with_max_shots;
    let victim_pos = list.objects[victim].position;
    let mut members: Vec<(f32, usize)> = group
        .iter()
        .copied()
        .filter(|&m| list.objects[m].disabled_mask & DISABLED_HELD == 0)
        .map(|m| {
            let p = list.objects[m].position;
            let (dx, dy) = (p[0] - victim_pos[0], p[1] - victim_pos[1]);
            (dx * dx + dy * dy, m)
        })
        .collect();
    members.reverse();
    members.sort_by(|a, b| a.0.total_cmp(&b.0));
    // `ATTACK_NEW_TARGET_FORCED` selects the non-player relationship branch;
    // the ported ability check selects it by command source.
    let check_source = if source == CommandSource::Player {
        CommandSource::Script
    } else {
        source
    };
    for (_, member) in members {
        if crate::contain::has_contain(list, ctx, member)
            && crate::contain::is_passenger_allowed_to_fire(list, ctx, member, None)?
        {
            let riders = rider_list(list, ctx, member);
            for rider in riders {
                if crate::ai::mood::is_able_to_attack_specific_object_forced(
                    list,
                    ctx,
                    rider,
                    victim,
                    check_source,
                    true,
                )? {
                    if let Some(module) = ai_at(list, rider) {
                        ai_force_attack_object_with_max_shots(
                            list, ctx, rider, module, victim, max_shots, source,
                        )?;
                    }
                }
            }
        }
        let slaves = list.objects[member]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
                _ => None,
            });
        if let Some(slaves) = slaves {
            for id in slaves {
                let Some(slave) = list.find(id) else {
                    continue;
                };
                if let Some(module) = ai_at(list, slave) {
                    ai_force_attack_object_with_max_shots(
                        list, ctx, slave, module, victim, max_shots, source,
                    )?;
                }
            }
        }
        if member != victim {
            if let Some(module) = ai_at(list, member) {
                ai_force_attack_object_with_max_shots(
                    list, ctx, member, module, victim, max_shots, source,
                )?;
            }
        }
    }
    Ok(())
}

/// `AIGroup::groupAttackMoveToPosition`: a member able to attack attack
/// moves, the others merely move (`AIGroup.cpp:2284-2301`).
pub fn group_attack_move_to_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    // `AIAttackMoveToState` enters through `AIMoveToState::onEnter`, which
    // gives a formation member its group's slowest speed
    // (`reference/.../AIStates.cpp:2059-2065`).
    let formation_speed = group_speed(list, ctx, group);
    for &member in group {
        let Some(module) = ai_at(list, member) else {
            continue;
        };
        if super::mood::is_able_to_attack(list, ctx, member)? {
            crate::ai::ai_attack_move_to_position(list, ctx, member, module, pos, source)?;
        } else {
            ai_move_to_position(list, ctx, member, module, pos, source)?;
        }
        if list.objects[member].formation_id != NO_FORMATION_ID
            && matches!(
                ai(list, member, module).machine.as_ref().map(|m| &m.state),
                Some(AiStateId::MoveTo(_) | AiStateId::AttackMoveTo(_))
            )
        {
            ai_mut(list, member, module).desired_speed = formation_speed;
        }
    }
    Ok(())
}

/// `AIGroup::groupEnter`: every member with an AI.
pub fn group_enter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::moving::ai_enter(list, ctx, member, module, goal, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupDock`.
pub fn group_dock(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    goal: usize,
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::docking::ai_dock(list, ctx, member, module, goal, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupGuardPosition`.
pub fn group_guard_position(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    pos: [f32; 3],
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::guard::ai_guard(
                list,
                ctx,
                member,
                module,
                GuardTarget::Position(pos),
                mode,
                source,
            )?;
        }
    }
    Ok(())
}

/// `AIGroup::groupGuardObject`
/// (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:2522-2537`):
/// every member with an AI, in list order.
pub fn group_guard_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    object_to_guard: usize,
    mode: GuardMode,
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::guard::ai_guard_object(
                list,
                ctx,
                member,
                module,
                object_to_guard,
                mode,
                source,
            )?;
        }
    }
    Ok(())
}

/// `AIGroup::groupGetHealed` (`AIGroup.cpp:2352-2363`): every member with
/// an AI, in list order.
pub fn group_get_healed(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    heal_dest: usize,
    source: CommandSource,
) -> io::Result<()> {
    let id = list.objects[heal_dest].id;
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::moving::ai_get_healed_at(list, ctx, member, module, id, source)?;
        }
    }
    Ok(())
}

/// `groupIdle`'s stealth delay: `Object::getStealth` and
/// `StealthUpdate::getStealthDelay` for the first stealth module.
fn stealth_delay(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<u32> {
    (0..list.objects[object].modules.len()).find_map(|module| {
        match crate::upgrade::module_data(list, ctx, object, module) {
            Some(iron_dunes_data::module::ModuleData::StealthUpdate(data)) => {
                Some(data.stealth_delay)
            }
            _ => None,
        }
    })
}

/// The combat-stealth mood delay of `groupIdle` (`AIGroup.cpp:2064-2087`)
/// and `groupMoveToPosition` (`AIGroup.cpp:1759-1779`): a player's order
/// to a combat stealth unit that is neither stealthed nor detected, and
/// does not auto-acquire while stealthed, puts off its next mood check
/// until it can stealth again, plus up to a second.
fn delay_stealth_mood_check(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    member: usize,
    module: usize,
    source: CommandSource,
) {
    let o = &list.objects[member];
    if source == CommandSource::Player
        && o.status & crate::death::status_bit("CAN_STEALTH") != 0
        && crate::upgrade::module_data(list, ctx, member, module)
            .and_then(iron_dunes_data::module::ModuleData::ai_update)
            .is_some_and(|data| data.auto_acquire_enemies_when_idle != 0)
        && o.status & crate::death::status_bit("STEALTHED") == 0
        && o.status & crate::death::status_bit("DETECTED") == 0
    {
        // Not stealthed, not detected: does it auto-acquire while
        // stealthed (`canAutoAcquireWhileStealthed`)? Stealth granted by
        // a special power (the default GPS Scrambler stealth every unit
        // carries) always does; otherwise the data's `Stealthed` flag
        // decides.
        let auto_while_stealthed = crate::stealth::stealth_of(list, ctx, member)
            .is_some_and(|(_, d)| d.granted_by_special_power)
            || crate::upgrade::module_data(list, ctx, member, module)
                .and_then(iron_dunes_data::module::ModuleData::ai_update)
                .is_some_and(|data| data.auto_acquire_enemies_when_idle & 0x02 != 0);
        if !auto_while_stealthed {
            if let Some(delay) = stealth_delay(list, ctx, member) {
                let random = ctx
                    .random
                    .inclusive_i32(0, super::moving::LOGICFRAMES_PER_SECOND as i32)
                    as u32;
                let frame = ctx.frame;
                let ModuleState::Ai(state) = &mut list.objects[member].modules[module].state else {
                    unreachable!("an AI module");
                };
                state.next_mood_check_time = frame.wrapping_add(delay).wrapping_add(random);
                state.randomly_offset_mood_check = false;
            }
        }
    }
}

/// `AIGroup::groupIdle`: `aiIdle` on every member with an AI, then the
/// combat-stealth mood delay (`AIGroup.cpp:2064-2087`); a garrison's riders
/// are told to stop when the member itself has no AI, and a spawner's
/// slaves always are.
pub fn group_idle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            crate::ai_player::ai_idle_from(list, ctx, member, source)?;
            delay_stealth_mood_check(list, ctx, member, module, source);
        } else if crate::contain::has_contain(list, ctx, member) {
            // `makeMemberStop` over `iterateContained`.
            for rider in rider_list(list, ctx, member) {
                if ai_at(list, rider).is_some() {
                    crate::ai_player::ai_idle_from(list, ctx, rider, source)?;
                }
            }
        }
        // `orderSlavesToGoIdle`: every slave with an AI, freedom or not.
        let slaves = list.objects[member]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Spawn(spawn) => Some(spawn.spawn_ids.clone()),
                _ => None,
            });
        if let Some(slaves) = slaves {
            for id in slaves {
                let Some(slave) = list.find(id) else {
                    continue;
                };
                if ai_at(list, slave).is_some() {
                    crate::ai_player::ai_idle_from(list, ctx, slave, source)?;
                }
            }
        }
    }
    Ok(())
}

/// `AIGroup::groupScatter`: each member moves four bounding radii away from
/// the gradually moving center, far members first (`AIGroup.cpp:1762-1812`).
pub fn group_scatter(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    source: CommandSource,
) -> io::Result<()> {
    let (_, _, mut center, _) = min_max_and_center(list, group);
    let mut movers: Vec<(f32, usize)> = Vec::new();
    for &member in group {
        let o = &list.objects[member];
        if o.disabled_mask & DISABLED_HELD != 0
            || is_kind_of(&ctx.things.templates[o.template], "IMMOBILE")
            || ai_at(list, member).is_none()
        {
            continue;
        }
        let at = o.position;
        remove_goal(list, ctx, member)?;
        let (dx, dy) = (at[0] - center[0], at[1] - center[1]);
        movers.push((dx * dx + dy * dy, member));
    }
    // Each insertion heads the original's list, before its stable sort.
    movers.reverse();
    movers.sort_by(|a, b| b.0.total_cmp(&a.0));
    for (_, member) in movers {
        center[0] -= 0.01;
        let unit = list.objects[member].position;
        let mut delta = [unit[0] - center[0], unit[1] - center[1]];
        let length = (delta[0] * delta[0] + delta[1] * delta[1]).sqrt();
        if length != 0.0 {
            delta = [delta[0] / length, delta[1] / length];
        }
        let radius = bounding_circle_radius(&list.objects[member].geometry);
        let mut dest = unit;
        dest[0] += delta[0] * 4.0 * radius;
        dest[1] += delta[1] * 4.0 * radius;
        let module = ai_at(list, member).expect("a scatterer has an AI");
        ai_move_to_position(list, ctx, member, module, dest, source)?;
    }
    Ok(())
}

/// `AIGroup::groupHackInternet`.
pub fn group_hack_internet(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::hack::ai_hack_internet(list, ctx, member, module, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupGetRepaired`.
pub fn group_get_repaired(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    depot: usize,
    source: CommandSource,
) -> io::Result<()> {
    let id = list.objects[depot].id;
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::chinook::ai_get_repaired(list, ctx, member, module, id, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupRepair`: every member with an AI is told to repair; only
/// a dozer's shared `privateRepair` accepts. The original's `aiRepair`
/// command source is not carried by that entry point.
pub fn group_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    target: usize,
) -> io::Result<()> {
    for &member in group {
        if ai_at(list, member).is_some() {
            super::dozer::private_repair(list, ctx, member, target)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupResumeConstruction`: every member with an AI; only a
/// dozer's `aiResumeConstruction` accepts.
pub fn group_resume_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    target: usize,
) -> io::Result<()> {
    for &member in group {
        // A generic AI's `privateResumeConstruction` is empty
        // (`reference/ea-AIUpdate.cpp:3723-3729`); only a dozer's own
        // command has work, and the ported entry point assumes one.
        if ai_at(list, member).is_some()
            && is_kind_of(
                &ctx.things.templates[list.objects[member].template],
                "DOZER",
            )
        {
            super::dozer::ai_resume_construction(list, ctx, member, target)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupCombatDrop`.
pub fn group_combat_drop(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    target: Option<usize>,
    pos: [f32; 3],
    source: CommandSource,
) -> io::Result<()> {
    for &member in group {
        if let Some(module) = ai_at(list, member) {
            super::combat_drop::ai_combat_drop(list, ctx, member, module, target, pos, source)?;
        }
    }
    Ok(())
}

/// `AIGroup::groupOverrideSpecialPowerDestination`: `Object::
/// findSpecialPowerWithOverridableDestinationActive` (which ignores its
/// `type` argument in retail) then each interface's setter. The ported
/// interfaces are the particle uplink and the spectre gunship; the first
/// active one in module order answers, as `findBehaviorModule` would.
pub fn group_override_special_power_destination(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    group: &[usize],
    loc: [f32; 3],
) {
    for &member in group {
        let found = (0..list.objects[member].modules.len()).find(|&module| {
            match &list.objects[member].modules[module].state {
                ModuleState::Uplink(uplink) => matches!(
                    uplink.status,
                    crate::special_power::UplinkStatus::Prefire
                        | crate::special_power::UplinkStatus::Firing
                        | crate::special_power::UplinkStatus::Postfire
                ),
                ModuleState::Spectre(gunship) => {
                    gunship.status < crate::spectre::GunshipStatus::Departing
                }
                _ => false,
            }
        });
        let Some(module) = found else {
            continue;
        };
        match &list.objects[member].modules[module].state {
            ModuleState::Uplink(_) => {
                crate::particle_uplink::set_overridable_destination(list, ctx, member, module, loc)
            }
            ModuleState::Spectre(_) => {
                crate::spectre::set_overridable_destination(list, member, module, loc)
            }
            _ => unreachable!("an overridable special power module"),
        }
    }
}

// The snapshot's layout of the registry, field by field.
crate::sx::sx_struct!(AiGroup {
    id,
    members,
    member_list_size,
    speed,
    dirty,
});

// Written by hand so the derived `unsorted` stays out of the layout: the
// same four fields in the same order, and `unsorted` recomputed after a load.
impl crate::sx::Sx for AiGroups {
    fn sx(&mut self, x: &mut dyn iron_dunes_core::xfer::Xfer) -> std::io::Result<()> {
        crate::sx::Sx::sx(&mut self.groups, x)?;
        crate::sx::Sx::sx(&mut self.next_group_id, x)?;
        crate::sx::Sx::sx(&mut self.next_formation_id, x)?;
        crate::sx::Sx::sx(&mut self.membership, x)?;
        if x.mode() == iron_dunes_core::xfer::XferMode::Load {
            self.unsorted = self.groups.windows(2).any(|w| w[0].id >= w[1].id);
        }
        Ok(())
    }
}

impl crate::sx::Blank for AiGroups {
    fn blank() -> Self {
        Self {
            groups: crate::sx::Blank::blank(),
            next_group_id: crate::sx::Blank::blank(),
            next_formation_id: crate::sx::Blank::blank(),
            membership: crate::sx::Blank::blank(),
            unsorted: false,
        }
    }
}
