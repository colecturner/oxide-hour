// Based on EA's OverlordContain.cpp, TransportContain.cpp, OpenContain.cpp,
// TunnelContain.cpp, Object.cpp and Thing.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! GLA caves: `CaveContain` and `CaveSystem`, which join caves of one index
//! into a shared tunnel tracker (CaveContain.cpp, CaveSystem.cpp).

use super::*;

/// `CaveContain`'s state, with `OpenContain`'s door.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CaveState {
    pub cave_index: i32,
    /// `m_originalTeam`: the team to go back to when everyone has left.
    pub original_team: Option<usize>,
    pub need_to_run_on_build_complete: bool,
    pub door_close_countdown: u32,
}

impl CaveState {
    /// `CaveContain::onCreate`.
    pub(crate) fn new(cave_index: i32) -> Self {
        Self {
            cave_index,
            original_team: None,
            need_to_run_on_build_complete: true,
            door_close_countdown: 0,
        }
    }
}

/// The cave's state, if the object is one.
pub(super) fn cave_state(list: &ObjectList, object: usize) -> Option<&CaveState> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Cave(cave) => Some(cave),
            _ => None,
        })
}

pub(super) fn cave_state_mut(list: &mut ObjectList, object: usize) -> Option<&mut CaveState> {
    list.objects[object]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Cave(cave) => Some(cave),
            _ => None,
        })
}

/// `CaveSystem::getTunnelTrackerForCaveIndex`.
pub(super) fn cave_tracker(list: &ObjectList, index: i32) -> Option<&TunnelTracker> {
    list.cave_trackers
        .get(usize::try_from(index).ok()?)?
        .as_ref()
}

pub(super) fn cave_tracker_mut(list: &mut ObjectList, index: i32) -> Option<&mut TunnelTracker> {
    list.cave_trackers
        .get_mut(usize::try_from(index).ok()?)?
        .as_mut()
}

/// `CaveSystem::registerNewCave`: a tracker for the index, if it has none.
pub(super) fn register_new_cave(list: &mut ObjectList, index: i32) {
    let Ok(slot) = usize::try_from(index) else {
        return;
    };
    if slot >= list.cave_trackers.len() {
        list.cave_trackers.resize(slot + 1, None);
    }
    list.cave_trackers[slot].get_or_insert_with(TunnelTracker::default);
}

/// `CaveContain::onBuildComplete`, once: the cave joins the tracker of its index.
pub(crate) fn cave_on_build_complete(list: &mut ObjectList, object: usize) {
    let id = list.objects[object].id;
    let Some(cave) = cave_state_mut(list, object) else {
        return;
    };
    if !cave.need_to_run_on_build_complete {
        return;
    }
    cave.need_to_run_on_build_complete = false;
    let index = cave.cave_index;
    register_new_cave(list, index);
    if let Some(tracker) = cave_tracker_mut(list, index) {
        tracker.tunnel_ids.push(id);
    }
}

/// `CaveSystem::canSwitchIndexToIndex`: neither may have anyone inside.
pub(super) fn can_switch_cave_index(list: &ObjectList, old: i32, new: i32) -> bool {
    [old, new]
        .iter()
        .all(|&index| cave_tracker(list, index).is_none_or(|tracker| tracker.contained.is_empty()))
}

/// `CaveContain::tryToSetCaveIndex`: leave one set of joined caves for
/// another, if both are empty.
pub fn try_to_set_cave_index(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    new_index: i32,
) -> io::Result<()> {
    let Some(old) = cave_state(list, object).map(|cave| cave.cave_index) else {
        return Ok(());
    };
    if !can_switch_cave_index(list, old, new_index) {
        return Ok(());
    }
    on_tunnel_destroyed(list, ctx, object)?;
    let id = list.objects[object].id;
    cave_state_mut(list, object).expect("a cave").cave_index = new_index;
    register_new_cave(list, new_index);
    if let Some(tracker) = cave_tracker_mut(list, new_index) {
        tracker.tunnel_ids.push(id);
    }
    Ok(())
}

/// `CaveContain::onDie`: one still being built never registered.
pub(crate) fn cave_on_die(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    if list.objects[object].status & crate::object::OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return Ok(());
    }
    on_tunnel_destroyed(list, ctx, object)
}

/// `CaveContain::changeTeamOnAllConnectedCaves`: joined caves are taken and
/// given back together.
pub(super) fn change_team_on_all_connected_caves(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    cave: usize,
    new_team: Option<usize>,
    set_original_teams: bool,
) -> io::Result<()> {
    let index = cave_state(list, cave).expect("a cave").cave_index;
    let ids = cave_tracker(list, index).map_or(Vec::new(), |t| t.tunnel_ids.clone());
    for id in ids {
        let Some(current) = list.find(id) else {
            continue;
        };
        let team = list.objects[current].team;
        let Some(state) = cave_state_mut(list, current) else {
            continue;
        };
        state.original_team = set_original_teams.then_some(team);
        if let Some(team) = new_team {
            crate::capture::defect(list, ctx, current, team)?;
        }
    }
    Ok(())
}
