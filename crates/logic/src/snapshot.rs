// Based on EA's GameState.cpp (GameState::xferSaveData: each snapshot as a
// named block, ended by "SG_EOF"); see
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/Common/System/SaveGame/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The game's logic snapshot as one buffer: what a save game's logic
//! blocks hold, and what a LAN game sends a desynced peer to resync.
//!
//! [`save`] writes retail's block framing (each block's name, then its
//! data in a sized block, then `SG_EOF`): `CHUNK_GameLogic` in retail's
//! layout, then the port's own `CHUNK_IronDunesObjects` with what retail's
//! layout does not carry. [`load`] reads the blocks it knows and skips
//! the others, as `GameState::xferSaveData` does.
//!
//! The snapshot grows subsystem by subsystem (players, AI, partition,
//! pathfinder, scripts, teams, radar). Until it covers them all, a load
//! is in place: the game it loads into must hold the same objects, as the
//! game that saved does. [`LoadReport::missing`] lists the module classes
//! whose state did not travel.
use crate::game_logic_xfer::{game_logic_load_post_process, xfer_game_logic, GameLogicExtras};
use crate::object::{NewObjectContext, ObjectList};
use crate::object_xfer::{invalid, xfer_object_extras, ObjectsSnapshot};
use iron_dunes_core::xfer::{Snapshot, Xfer, XferLoad, XferMode, XferSave};
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use std::collections::BTreeSet;
use std::io::{self, Cursor};

/// The end of the blocks.
const EOF_BLOCK: &[u8] = b"SG_EOF";
const GAME_LOGIC_BLOCK: &[u8] = b"CHUNK_GameLogic";
const OBJECTS_BLOCK: &[u8] = b"CHUNK_IronDunesObjects";

/// The game a snapshot is taken of or loaded into.
pub struct GameState<'a, 'c> {
    pub list: &'a mut ObjectList,
    pub ctx: &'a mut NewObjectContext<'c>,
    /// The map's polygon triggers.
    pub triggers: &'a [PolygonTrigger],
    /// `TheCampaignManager`, which the client keeps.
    pub campaign: &'a mut dyn Snapshot,
    /// `m_rankPointsToAddAtGameStart`.
    pub rank_points_to_add: i32,
}

/// What a load could not restore.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct LoadReport {
    /// Module classes saved without a layout of their own; their state is
    /// whatever the game loaded into had.
    pub missing: BTreeSet<Vec<u8>>,
    /// Blocks the snapshot had that this build does not know.
    pub skipped: Vec<Vec<u8>>,
}

fn block(
    xfer: &mut dyn Xfer,
    name: &[u8],
    body: impl FnOnce(&mut dyn Xfer) -> io::Result<()>,
) -> io::Result<()> {
    xfer.xfer_ascii_string(&mut name.to_vec())?;
    xfer.begin_block()?;
    body(xfer)?;
    xfer.end_block()
}

/// The game's snapshot. Saving changes nothing; it takes `&mut` because a
/// snapshot's `xfer` saves and loads through one body.
pub fn save(state: &mut GameState<'_, '_>) -> io::Result<Vec<u8>> {
    Ok(save_reporting(state)?.0)
}

/// [`save`], with the module classes saved without their state.
pub fn save_reporting(state: &mut GameState<'_, '_>) -> io::Result<(Vec<u8>, BTreeSet<Vec<u8>>)> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    let mut objects = ObjectsSnapshot::new(state.triggers);
    let mut extras = GameLogicExtras {
        rank_points_to_add: state.rank_points_to_add,
    };
    block(&mut xfer, GAME_LOGIC_BLOCK, |x| {
        xfer_game_logic(
            x,
            state.list,
            state.ctx,
            &mut objects,
            state.campaign,
            state.triggers,
            &mut extras,
        )
        .map(drop)
    })?;
    block(&mut xfer, OBJECTS_BLOCK, |x| {
        xfer_object_extras(x, state.list, state.ctx)
    })?;
    xfer.xfer_ascii_string(&mut EOF_BLOCK.to_vec())?;
    Ok((xfer.into_inner().into_inner(), objects.missing))
}

/// Loads a snapshot [`save`] made into the game, then runs the load's
/// post processes.
pub fn load(state: &mut GameState<'_, '_>, bytes: &[u8]) -> io::Result<LoadReport> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    debug_assert_eq!(xfer.mode(), XferMode::Load);
    let mut report = LoadReport::default();
    let mut objects = ObjectsSnapshot::new(state.triggers);
    let mut extras = GameLogicExtras {
        rank_points_to_add: state.rank_points_to_add,
    };
    let mut pending = None;
    let mut extras_loaded = false;
    loop {
        let mut name = Vec::new();
        xfer.xfer_ascii_string(&mut name)?;
        if name == EOF_BLOCK {
            break;
        }
        let size = xfer.begin_block()?;
        match name.as_slice() {
            GAME_LOGIC_BLOCK => {
                pending = Some(xfer_game_logic(
                    &mut xfer,
                    state.list,
                    state.ctx,
                    &mut objects,
                    state.campaign,
                    state.triggers,
                    &mut extras,
                )?);
            }
            OBJECTS_BLOCK => {
                if pending.is_none() {
                    return Err(invalid("the objects' extras before CHUNK_GameLogic"));
                }
                xfer_object_extras(&mut xfer, state.list, state.ctx)?;
                extras_loaded = true;
            }
            _ => {
                xfer.skip(size)?;
                report.skipped.push(name);
            }
        }
        xfer.end_block()?;
    }
    let pending = pending.ok_or_else(|| invalid("a snapshot without CHUNK_GameLogic"))?;
    if !extras_loaded {
        return Err(invalid("a snapshot without CHUNK_IronDunesObjects"));
    }
    objects.load_post_process(state.list)?;
    game_logic_load_post_process(pending, state.list)?;
    state.rank_points_to_add = extras.rank_points_to_add;
    report.missing = std::mem::take(&mut objects.missing);
    Ok(report)
}
