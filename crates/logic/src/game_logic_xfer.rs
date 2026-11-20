// Based on EA's GameLogic.cpp (GameLogic::xfer, xferObjectTOC),
// CaveSystem.cpp (CaveSystem::xfer), PolygonTrigger.cpp
// (PolygonTrigger::xfer) and BuildAssistant.cpp (xferTheSellList); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `CHUNK_GameLogic`: `GameLogic::xfer` version 10.
//!
//! The block is the frame, the object table of contents and every object
//! (`xferObjectTOC`, then each `Object::xfer` in its own block), the
//! campaign manager, the cave system, the scoring flag, the polygon
//! triggers, the rank level limit, the build assistant's sell list, the
//! buildable overrides, three client flags, the hulk lifetime override,
//! the control bar overrides, the rank points to add at the game's start
//! and the superweapon restriction.
//!
//! The objects' part goes through [`ObjectsXfer`], which the object list's
//! own xfer implements; the campaign manager is the caller's snapshot,
//! since its state is the client's.
//!
//! Two of retail's values are not this port's state, so a save writes
//! what retail would have at rest: the client's three display flags
//! (`m_showBehindBuildingMarkers`, `m_drawIconUI`, `m_showDynamicLOD`)
//! are written as their reset value `TRUE`, and each polygon trigger's
//! cached bounds are written computed (`m_boundsNeedsUpdate` false). A
//! load checks the triggers' points against the map's, which this port
//! never changes.
use crate::contain::{tunnel_tracker_load_post_process, xfer_tunnel_tracker, TunnelTrackerPending};
use crate::object::{NewObjectContext, ObjectList, SellInfo};
use crate::player::TunnelTracker;
use oxide_hour_core::xfer::{Snapshot, Xfer, XferMode, XferVersion};
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use std::io;

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.into())
}

/// `GameLogic::xfer`'s current version.
pub const GAME_LOGIC_XFER_VERSION: XferVersion = 10;

/// The objects' part of `GameLogic::xfer`: `xferObjectTOC`, the object
/// count and each object, and on load `prepareLogicForObjectLoad`.
pub trait ObjectsXfer {
    fn xfer_objects(
        &mut self,
        xfer: &mut dyn Xfer,
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
    ) -> io::Result<()>;
}

/// What a load leaves for after every block has loaded: the cave
/// trackers' contained objects, resolved by ID.
#[derive(Debug, Default)]
pub struct GameLogicPending {
    caves: Vec<TunnelTrackerPending>,
}

/// The game's values `GameLogic` holds that are not the logic's own
/// state here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GameLogicExtras {
    /// `m_rankPointsToAddAtGameStart`.
    pub rank_points_to_add: i32,
}

/// `GameLogic::xfer` version 10.
pub fn xfer_game_logic(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    objects: &mut dyn ObjectsXfer,
    campaign: &mut dyn Snapshot,
    triggers: &[PolygonTrigger],
    extras: &mut GameLogicExtras,
) -> io::Result<GameLogicPending> {
    let mut version = GAME_LOGIC_XFER_VERSION;
    xfer.xfer_version(&mut version, GAME_LOGIC_XFER_VERSION)?;
    xfer.xfer_unsigned_int(&mut ctx.frame)?;
    objects.xfer_objects(xfer, list, ctx)?;
    xfer.xfer_snapshot(campaign)?;
    let pending = GameLogicPending {
        caves: xfer_cave_system(xfer, list)?,
    };
    if version >= 2 {
        xfer.xfer_bool(&mut ctx.players.scoring_enabled)?;
    }
    if version >= 3 {
        xfer_polygon_triggers(xfer, triggers)?;
    }
    if version >= 5 {
        xfer.xfer_int(&mut list.rank_level_limit)?;
    }
    if version >= 6 {
        xfer_sell_list(xfer, &mut list.sell_list)?;
    }
    if version >= 7 {
        xfer_buildable_overrides(xfer, list, ctx)?;
    }
    if version >= 8 {
        // `m_showBehindBuildingMarkers`, `m_drawIconUI`, `m_showDynamicLOD`.
        for _ in 0..3 {
            let mut shown = true;
            xfer.xfer_bool(&mut shown)?;
        }
        xfer.xfer_int(&mut list.hulk_max_lifetime_override)?;
        xfer_control_bar_overrides(xfer, list, ctx)?;
    }
    if version >= 9 {
        xfer.xfer_int(&mut extras.rank_points_to_add)?;
    }
    if version >= 10 {
        xfer.xfer_unsigned_short(&mut list.superweapon_restriction)?;
    } else if xfer.mode() == XferMode::Load {
        list.superweapon_restriction = 0;
    }
    Ok(pending)
}

/// The load's post process once the objects exist: each cave tracker's
/// contained objects by ID (`TunnelTracker::loadPostProcess`).
pub fn game_logic_load_post_process(
    pending: GameLogicPending,
    list: &mut ObjectList,
) -> io::Result<()> {
    let mut trackers = std::mem::take(&mut list.cave_trackers);
    let result = trackers
        .iter_mut()
        .zip(pending.caves)
        .try_for_each(|(tracker, p)| {
            tunnel_tracker_load_post_process(
                tracker.get_or_insert_with(TunnelTracker::default),
                p,
                list,
            )
        });
    list.cave_trackers = trackers;
    result
}

/// `CaveSystem::xfer` version 1: the tracker count, then each tracker. A
/// load fills an empty system; every slot it makes holds a tracker.
/// Retail would crash saving an unfilled slot between caves; this one
/// writes it as an empty tracker.
pub fn xfer_cave_system(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
) -> io::Result<Vec<TunnelTrackerPending>> {
    let current: XferVersion = 1;
    let mut version = current;
    xfer.xfer_version(&mut version, current)?;
    let mut count =
        u16::try_from(list.cave_trackers.len()).map_err(|_| invalid("too many cave trackers"))?;
    xfer.xfer_unsigned_short(&mut count)?;
    let mut pending = Vec::new();
    if xfer.mode() == XferMode::Save {
        let mut trackers = std::mem::take(&mut list.cave_trackers);
        let result = trackers.iter_mut().try_for_each(|slot| {
            let mut empty = TunnelTracker::default();
            let tracker = slot.as_mut().unwrap_or(&mut empty);
            xfer_tunnel_tracker(tracker, list, xfer).map(|p| pending.push(p))
        });
        list.cave_trackers = trackers;
        result?;
    } else {
        if !list.cave_trackers.is_empty() {
            return Err(invalid(
                "CaveSystem::xfer - m_tunnelTrackerVector should be empty but is not",
            ));
        }
        let mut trackers = Vec::with_capacity(usize::from(count));
        for _ in 0..count {
            let mut tracker = TunnelTracker::default();
            pending.push(xfer_tunnel_tracker(&mut tracker, list, xfer)?);
            trackers.push(Some(tracker));
        }
        list.cave_trackers = trackers;
    }
    Ok(pending)
}

/// `PolygonTrigger::updateBounds`: the points' low and high corners and
/// the radius `getRadius` gives.
fn trigger_bounds(t: &PolygonTrigger) -> ([i32; 4], f32) {
    let (mut lo, mut hi) = ([0x7f_fff0; 2], [-0x7f_fff0; 2]);
    for p in &t.points {
        for axis in 0..2 {
            lo[axis] = lo[axis].min(p[axis]);
            hi[axis] = hi[axis].max(p[axis]);
        }
    }
    ([lo[0], lo[1], hi[0], hi[1]], t.radius())
}

/// The polygon triggers' part: their count, then each one's ID and
/// `PolygonTrigger::xfer` version 1 (the points, the bounds, the radius
/// and whether the bounds need updating). A load must find the map's own
/// triggers.
pub fn xfer_polygon_triggers(xfer: &mut dyn Xfer, triggers: &[PolygonTrigger]) -> io::Result<()> {
    let mut count = triggers.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if count as usize != triggers.len() {
        return Err(invalid(format!(
            "GameLogic::xfer - Polygon trigger count mismatch.  Save file has a count of '{count}', but map had '{}' triggers",
            triggers.len()
        )));
    }
    for t in triggers {
        let mut id = t.trigger_id;
        xfer.xfer_int(&mut id)?;
        let trigger = if xfer.mode() == XferMode::Load {
            triggers
                .iter()
                .find(|t| t.trigger_id == id)
                .ok_or_else(|| invalid(format!("no polygon trigger with id '{id}'")))?
        } else {
            t
        };
        let current: XferVersion = 1;
        let mut version = current;
        xfer.xfer_version(&mut version, current)?;
        let mut points = trigger.points.len() as i32;
        xfer.xfer_int(&mut points)?;
        if points as usize != trigger.points.len() {
            return Err(invalid(format!(
                "polygon trigger {id} has {} points, the save {points}",
                trigger.points.len()
            )));
        }
        for p in &trigger.points {
            let mut q = *p;
            for c in &mut q {
                xfer.xfer_int(c)?;
            }
            if q != *p {
                return Err(invalid(format!("polygon trigger {id}'s points moved")));
            }
        }
        let (mut bounds, mut radius) = trigger_bounds(trigger);
        for c in &mut bounds {
            xfer.xfer_int(c)?;
        }
        xfer.xfer_real(&mut radius)?;
        let mut needs_update = false;
        xfer.xfer_bool(&mut needs_update)?;
    }
    Ok(())
}

/// `BuildAssistant::xferTheSellList`: the count, then each entry's object
/// ID and sell frame, in the list's order.
pub fn xfer_sell_list(xfer: &mut dyn Xfer, sell_list: &mut Vec<SellInfo>) -> io::Result<()> {
    let mut count = sell_list.len() as i32;
    xfer.xfer_int(&mut count)?;
    if xfer.mode() == XferMode::Load {
        sell_list.clear();
        for _ in 0..count.max(0) {
            let mut info = SellInfo {
                id: 0,
                sell_frame: 0,
            };
            xfer.xfer_object_id(&mut info.id)?;
            xfer.xfer_unsigned_int(&mut info.sell_frame)?;
            sell_list.push(info);
        }
    } else {
        for info in sell_list.iter_mut() {
            xfer.xfer_object_id(&mut info.id)?;
            xfer.xfer_unsigned_int(&mut info.sell_frame)?;
        }
    }
    Ok(())
}

/// `m_thingTemplateBuildableOverrides`: each template's name and
/// `BuildableStatus` (a four-byte enum through `xferUser`) in the map's
/// name order, then an empty name.
fn xfer_buildable_overrides(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    if xfer.mode() == XferMode::Save {
        let mut entries: Vec<(Vec<u8>, u8)> = list
            .buildable_overrides
            .iter()
            .map(|(&t, &s)| (ctx.things.templates[t].name.clone(), s))
            .collect();
        entries.sort();
        for (mut name, status) in entries {
            xfer.xfer_ascii_string(&mut name)?;
            let mut bytes = u32::from(status).to_le_bytes();
            xfer.xfer_user(&mut bytes)?;
        }
        xfer.xfer_ascii_string(&mut Vec::new())
    } else {
        if !list.buildable_overrides.is_empty() {
            return Err(invalid(
                "GameLogic::xfer - m_thingTemplateBuildableOverrides should be empty, but is not",
            ));
        }
        loop {
            let mut name = Vec::new();
            xfer.xfer_ascii_string(&mut name)?;
            if name.is_empty() {
                return Ok(());
            }
            let mut bytes = [0u8; 4];
            xfer.xfer_user(&mut bytes)?;
            let template = ctx.things.find_index(&name).ok_or_else(|| {
                invalid(format!(
                    "no thing template {}",
                    String::from_utf8_lossy(&name)
                ))
            })?;
            let status = u8::try_from(u32::from_le_bytes(bytes))
                .map_err(|_| invalid("a buildable status out of range"))?;
            list.buildable_overrides.insert(template, status);
        }
    }
}

/// `setControlBarOverride`'s key: the slot's digit, then the command set's
/// name.
fn control_bar_key(set: &[u8], slot: usize) -> Vec<u8> {
    let mut key = vec![b'0'.wrapping_add(slot as u8)];
    key.extend_from_slice(set);
    key
}

/// `m_controlBarOverrides`: each key and its button's name (empty for
/// none) in the map's key order, then an empty key.
fn xfer_control_bar_overrides(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
) -> io::Result<()> {
    if xfer.mode() == XferMode::Save {
        let mut entries: Vec<(Vec<u8>, Vec<u8>)> = list
            .control_bar_overrides
            .iter()
            .map(|((set, slot), button)| {
                let name = button.map_or(Vec::new(), |b| ctx.commands.buttons[b].name.clone());
                (control_bar_key(set, *slot), name)
            })
            .collect();
        entries.sort();
        for (mut key, mut value) in entries {
            xfer.xfer_ascii_string(&mut key)?;
            xfer.xfer_ascii_string(&mut value)?;
        }
        xfer.xfer_ascii_string(&mut Vec::new())
    } else {
        if !list.control_bar_overrides.is_empty() {
            return Err(invalid(
                "GameLogic::xfer - m_controlBarOverrides should be empty, but is not",
            ));
        }
        loop {
            let mut key = Vec::new();
            xfer.xfer_ascii_string(&mut key)?;
            let Some((&digit, set)) = key.split_first() else {
                return Ok(());
            };
            let mut value = Vec::new();
            xfer.xfer_ascii_string(&mut value)?;
            let button = if value.is_empty() {
                None
            } else {
                Some(ctx.commands.find_button(&value).ok_or_else(|| {
                    invalid(format!(
                        "Could not find button {}",
                        String::from_utf8_lossy(&value)
                    ))
                })?)
            };
            let slot = usize::from(digit.wrapping_sub(b'0'));
            list.control_bar_overrides
                .insert((set.to_vec(), slot), button);
        }
    }
}

/// The objects' part as nothing: the objects stay as they are. For a load
/// over a game already at the saved state, until the objects' own xfer
/// covers them.
#[derive(Debug, Default)]
pub struct KeepObjects;

impl ObjectsXfer for KeepObjects {
    fn xfer_objects(
        &mut self,
        _: &mut dyn Xfer,
        _: &mut ObjectList,
        _: &mut NewObjectContext<'_>,
    ) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_core::xfer::{XferLoad, XferSave};
    use std::io::Cursor;

    fn save(f: impl FnOnce(&mut dyn Xfer) -> io::Result<()>) -> Vec<u8> {
        let mut xfer = XferSave::new(Cursor::new(Vec::new()));
        f(&mut xfer).unwrap();
        xfer.into_inner().into_inner()
    }

    #[test]
    fn the_cave_system_round_trips_and_fills_its_empty_slots() {
        let mut list = ObjectList::default();
        list.cave_trackers = vec![
            Some(TunnelTracker {
                tunnel_ids: vec![4, 9],
                ..TunnelTracker::default()
            }),
            None,
        ];
        let bytes = save(|x| xfer_cave_system(x, &mut list).map(drop));
        // Version, count, then each tracker: version, ID list (version,
        // count, IDs), contain count, tunnel count.
        assert_eq!(
            bytes.len(),
            1 + 2 + (1 + 1 + 2 + 8 + 4 + 4) + (1 + 1 + 2 + 4 + 4)
        );

        let mut loaded = ObjectList::default();
        let mut xfer = XferLoad::new(Cursor::new(&bytes[..]));
        let pending = xfer_cave_system(&mut xfer, &mut loaded).unwrap();
        assert_eq!(pending.len(), 2);
        game_logic_load_post_process(GameLogicPending { caves: pending }, &mut loaded).unwrap();
        assert_eq!(
            loaded.cave_trackers,
            vec![
                list.cave_trackers[0].clone(),
                Some(TunnelTracker::default())
            ]
        );

        let mut xfer = XferLoad::new(Cursor::new(&bytes[..]));
        assert!(
            xfer_cave_system(&mut xfer, &mut loaded).is_err(),
            "a load needs an empty system"
        );
    }

    #[test]
    fn the_sell_list_keeps_its_order() {
        let mut sells = vec![
            SellInfo {
                id: 7,
                sell_frame: 30,
            },
            SellInfo {
                id: 3,
                sell_frame: 12,
            },
        ];
        let bytes = save(|x| xfer_sell_list(x, &mut sells));
        assert_eq!(
            bytes,
            [2, 0, 0, 0, 7, 0, 0, 0, 30, 0, 0, 0, 3, 0, 0, 0, 12, 0, 0, 0]
        );
        let mut loaded = vec![SellInfo {
            id: 1,
            sell_frame: 1,
        }];
        xfer_sell_list(&mut XferLoad::new(Cursor::new(&bytes[..])), &mut loaded).unwrap();
        assert_eq!(loaded, sells);
    }
}
