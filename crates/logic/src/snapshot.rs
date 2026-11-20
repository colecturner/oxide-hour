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
//! data in a sized block, then `SG_EOF`). The port's
//! `CHUNK_IronDunesSlab` comes first, then `CHUNK_TeamFactory`,
//! `CHUNK_Players`, `CHUNK_GameLogic`, `CHUNK_ScriptEngine`,
//! `CHUNK_SidesList` and `CHUNK_Partition` in retail's layouts and order,
//! then the port's own `CHUNK_IronDunesObjects`, `CHUNK_IronDunesLogic`,
//! `CHUNK_IronDunesPlayers`, `CHUNK_IronDunesScripts` and
//! `CHUNK_IronDunesWorld` with what retail's layouts do not carry. The
//! port's blocks come last, so a load restores them over what retail's
//! loads reset. [`load`] reads the blocks it knows and skips the others,
//! as `GameState::xferSaveData` does.
//!
//! A load need not be into the game that saved: any game of the same map,
//! players and teams takes it, its own objects going as retail's
//! `prepareLogicForObjectLoad` clears them, and the saved objects made
//! again in their places ([`crate::world_xfer`]). A LAN peer that
//! desynced loads its peers' snapshot this way. [`LoadReport::missing`]
//! lists the module classes whose state did not travel; such a module
//! keeps what its constructor made.
use crate::game_logic_xfer::{game_logic_load_post_process, xfer_game_logic, GameLogicExtras};
use crate::object::{NewObjectContext, ObjectList};
use crate::object_xfer::{invalid, xfer_object_extras, ObjectsSnapshot};
use crate::player_xfer::{players_load_post_process, xfer_player_extras, xfer_players};
use crate::world_xfer::{xfer_slab, xfer_world, SLAB_BLOCK, WORLD_BLOCK};
use oxide_hour_core::xfer::{Snapshot, Xfer, XferLoad, XferMode, XferSave};
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::terrain_logic::Waypoint;
use std::collections::BTreeSet;
use std::io::{self, Cursor};

/// The end of the blocks.
const EOF_BLOCK: &[u8] = b"SG_EOF";
const TEAM_FACTORY_BLOCK: &[u8] = b"CHUNK_TeamFactory";
const PLAYERS_BLOCK: &[u8] = b"CHUNK_Players";
const GAME_LOGIC_BLOCK: &[u8] = b"CHUNK_GameLogic";
const SCRIPT_ENGINE_BLOCK: &[u8] = b"CHUNK_ScriptEngine";
const SIDES_LIST_BLOCK: &[u8] = b"CHUNK_SidesList";
const PARTITION_BLOCK: &[u8] = b"CHUNK_Partition";
// Save block names are wire names, kept from Iron Dunes for 1.0.0 compatibility: saves name
// their blocks, so 1.0.0 saves load and 1.0.0 builds read ours.
const OBJECTS_BLOCK: &[u8] = b"CHUNK_IronDunesObjects";
const LOGIC_BLOCK: &[u8] = b"CHUNK_IronDunesLogic";
const PLAYER_EXTRAS_BLOCK: &[u8] = b"CHUNK_IronDunesPlayers";
const SCRIPTS_BLOCK: &[u8] = b"CHUNK_IronDunesScripts";

/// What the port keeps of the logic as a whole that retail's layouts do
/// not carry, version 1:
/// - the partition manager's `m_updatedSinceLastReset`, which retail's
///   load clears though the game that saved had it set;
/// - which teams have their `m_shouldAttemptGenericScript` flags made: the
///   team factory's load makes every team's, where the port makes them on
///   first use (a team without them has them all set);
/// - each team prototype's production condition script as found, and the
///   frame it is next evaluated at, which retail keeps in the script's
///   copy and loses on a load.
fn xfer_logic_extras(
    xfer: &mut dyn Xfer,
    list: &mut ObjectList,
    teams: &mut crate::team::TeamFactory,
) -> io::Result<()> {
    // Version 2 only in a game that loaded the secret unit's content, so
    // every other game's block is as before.
    let current = if xfer.mode() == XferMode::Load || list.kaiju.attempted {
        2
    } else {
        1
    };
    let version = crate::object_xfer::version(xfer, current)?;
    if version >= 2 {
        xfer_kaiju(xfer, &mut list.kaiju)?;
    } else if xfer.mode() == XferMode::Load {
        list.kaiju = crate::kaiju::KaijuState::default();
    }
    xfer.xfer_bool(&mut list.partition.updated_since_last_reset)?;
    let mut made: Vec<u32> = list
        .team_generic_script_attempted
        .keys()
        .map(|&t| t as u32)
        .collect();
    let mut count = made.len() as u32;
    xfer.xfer_unsigned_int(&mut count)?;
    if xfer.mode() == XferMode::Load {
        made = vec![0; count as usize];
    }
    for team in &mut made {
        xfer.xfer_unsigned_int(team)?;
    }
    if xfer.mode() == XferMode::Load {
        let made: BTreeSet<usize> = made.into_iter().map(|t| t as usize).collect();
        let flags = &mut list.team_generic_script_attempted;
        flags.retain(|team, _| made.contains(team));
        for team in made {
            flags
                .entry(team)
                .or_insert([true; crate::team::MAX_GENERIC_SCRIPTS]);
        }
    }
    let mut prototypes = teams.prototypes.len() as u32;
    xfer.xfer_unsigned_int(&mut prototypes)?;
    if prototypes as usize != teams.prototypes.len() {
        return Err(invalid("the extras' team prototypes are not the factory's"));
    }
    for proto in &mut teams.prototypes {
        let mut found = proto.production_condition_script.is_some();
        xfer.xfer_bool(&mut found)?;
        xfer.xfer_unsigned_int(&mut proto.production_condition_frame)?;
        if xfer.mode() == XferMode::Load {
            proto.production_condition_script = if found {
                let name = proto.template.production_condition.clone();
                Some(
                    crate::script_engine::find_script_by_name(list, &name)
                        .ok_or_else(|| invalid("a production condition script is gone"))?,
                )
            } else {
                None
            };
        }
    }
    Ok(())
}

/// Version 2 of the logic block starts with the secret unit's state
/// ([`crate::kaiju::KaijuState`]): whether its content was asked for, and
/// which players have summoned.
fn xfer_kaiju(xfer: &mut dyn Xfer, state: &mut crate::kaiju::KaijuState) -> io::Result<()> {
    xfer.xfer_bool(&mut state.attempted)?;
    xfer.xfer_unsigned_int(&mut state.summoned)
}

/// Whether the game that took the snapshot had loaded the secret unit's
/// content: its logic block's version 2 flag, read before the snapshot is
/// loaded so the content can be added first ([`crate::kaiju`]).
pub fn kaiju_attempted(bytes: &[u8]) -> io::Result<bool> {
    let mut xfer = XferLoad::new(Cursor::new(bytes));
    loop {
        let mut name = Vec::new();
        xfer.xfer_ascii_string(&mut name)?;
        if name == EOF_BLOCK {
            return Ok(false);
        }
        let size = xfer.begin_block()?;
        if name == LOGIC_BLOCK {
            let version = crate::object_xfer::version(&mut xfer, 2)?;
            if version < 2 {
                return Ok(false);
            }
            let mut state = crate::kaiju::KaijuState::default();
            xfer_kaiju(&mut xfer, &mut state)?;
            return Ok(state.attempted);
        }
        xfer.skip(size)?;
        xfer.end_block()?;
    }
}

/// The game a snapshot is taken of or loaded into.
pub struct GameState<'a, 'c> {
    pub list: &'a mut ObjectList,
    pub ctx: &'a mut NewObjectContext<'c>,
    /// The map's polygon triggers.
    pub triggers: &'a [PolygonTrigger],
    /// The map's waypoints.
    pub waypoints: &'a [Waypoint],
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
    block(&mut xfer, SLAB_BLOCK, |x| {
        xfer_slab(x, state.list, state.ctx).map(drop)
    })?;
    block(&mut xfer, TEAM_FACTORY_BLOCK, |x| {
        state
            .ctx
            .teams
            .xfer(x, state.list, state.waypoints)
            .map(drop)
    })?;
    block(&mut xfer, PLAYERS_BLOCK, |x| {
        xfer_players(x, state.list, state.ctx).map(drop)
    })?;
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
    block(&mut xfer, SCRIPT_ENGINE_BLOCK, |x| {
        crate::script_xfer::xfer_script_engine(x, state.list, state.ctx)
    })?;
    block(&mut xfer, SIDES_LIST_BLOCK, |x| {
        crate::script_xfer::xfer_sides_list(x, state.list)
    })?;
    block(&mut xfer, PARTITION_BLOCK, |x| state.list.partition.xfer(x))?;
    block(&mut xfer, OBJECTS_BLOCK, |x| {
        xfer_object_extras(x, state.list, state.ctx)
    })?;
    block(&mut xfer, LOGIC_BLOCK, |x| {
        xfer_logic_extras(x, state.list, state.ctx.teams)
    })?;
    block(&mut xfer, PLAYER_EXTRAS_BLOCK, |x| {
        xfer_player_extras(x, state.ctx)
    })?;
    block(&mut xfer, SCRIPTS_BLOCK, |x| {
        crate::script_xfer::xfer_script_extras(x, state.list, state.ctx)
    })?;
    block(&mut xfer, WORLD_BLOCK, |x| {
        xfer_world(x, state.list, state.ctx)
    })?;
    xfer.xfer_ascii_string(&mut EOF_BLOCK.to_vec())?;
    Ok((xfer.into_inner().into_inner(), objects.missing))
}

/// A snapshot's blocks, each its name and payload, in order.
pub type Blocks = Vec<(Vec<u8>, Vec<u8>)>;

/// [`save_reporting`] as its blocks, for a save file to write among its
/// own (`GameState::xferSaveData` frames each block the same way).
pub fn save_blocks(state: &mut GameState<'_, '_>) -> io::Result<(Blocks, BTreeSet<Vec<u8>>)> {
    let (bytes, missing) = save_reporting(state)?;
    let mut xfer = XferLoad::new(Cursor::new(&bytes[..]));
    let mut blocks = Vec::new();
    loop {
        let mut name = Vec::new();
        xfer.xfer_ascii_string(&mut name)?;
        if name == EOF_BLOCK {
            return Ok((blocks, missing));
        }
        let size = xfer.begin_block()?;
        let mut payload = vec![0; usize::try_from(size).map_err(|_| invalid("a block's size"))?];
        xfer.xfer_user(&mut payload)?;
        xfer.end_block()?;
        blocks.push((name, payload));
    }
}

/// [`load`] from blocks as [`save_blocks`] gave them, in their order. A
/// block this build does not know is skipped and reported.
pub fn load_blocks(
    state: &mut GameState<'_, '_>,
    blocks: &[(Vec<u8>, Vec<u8>)],
) -> io::Result<LoadReport> {
    load(state, &frame_blocks(blocks)?)
}

/// Blocks as [`save_blocks`] gave them, framed again as [`save`] writes
/// them.
pub fn frame_blocks(blocks: &[(Vec<u8>, Vec<u8>)]) -> io::Result<Vec<u8>> {
    let mut xfer = XferSave::new(Cursor::new(Vec::new()));
    for (name, payload) in blocks {
        xfer.xfer_ascii_string(&mut name.clone())?;
        xfer.begin_block()?;
        xfer.xfer_user(&mut payload.clone())?;
        xfer.end_block()?;
    }
    xfer.xfer_ascii_string(&mut EOF_BLOCK.to_vec())?;
    Ok(xfer.into_inner().into_inner())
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
    let mut team_members = Vec::new();
    let mut players = None;
    let mut extras_loaded = false;
    let (mut scripts_loaded, mut script_extras_loaded) = (false, false);
    loop {
        let mut name = Vec::new();
        xfer.xfer_ascii_string(&mut name)?;
        if name == EOF_BLOCK {
            break;
        }
        let size = xfer.begin_block()?;
        match name.as_slice() {
            SLAB_BLOCK => {
                if pending.is_some() {
                    return Err(invalid("the slab after CHUNK_GameLogic"));
                }
                objects.slab = Some(xfer_slab(&mut xfer, state.list, state.ctx)?);
            }
            WORLD_BLOCK => {
                if !extras_loaded {
                    return Err(invalid("the world before the objects' extras"));
                }
                xfer_world(&mut xfer, state.list, state.ctx)?;
            }
            TEAM_FACTORY_BLOCK => {
                team_members = state
                    .ctx
                    .teams
                    .xfer(&mut xfer, state.list, state.waypoints)?;
            }
            PLAYERS_BLOCK => players = Some(xfer_players(&mut xfer, state.list, state.ctx)?),
            PLAYER_EXTRAS_BLOCK => xfer_player_extras(&mut xfer, state.ctx)?,
            PARTITION_BLOCK => state.list.partition.xfer(&mut xfer)?,
            // The scripts' blocks need the objects loaded.
            SCRIPT_ENGINE_BLOCK | SIDES_LIST_BLOCK | SCRIPTS_BLOCK if pending.is_none() => {
                return Err(invalid("the scripts before CHUNK_GameLogic"));
            }
            SCRIPT_ENGINE_BLOCK => {
                crate::script_xfer::xfer_script_engine(&mut xfer, state.list, state.ctx)?;
                scripts_loaded = true;
            }
            SIDES_LIST_BLOCK => crate::script_xfer::xfer_sides_list(&mut xfer, state.list)?,
            SCRIPTS_BLOCK => {
                if !scripts_loaded {
                    return Err(invalid("the scripts' extras before CHUNK_ScriptEngine"));
                }
                crate::script_xfer::xfer_script_extras(&mut xfer, state.list, state.ctx)?;
                script_extras_loaded = true;
            }
            LOGIC_BLOCK => xfer_logic_extras(&mut xfer, state.list, state.ctx.teams)?,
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
    if scripts_loaded && !script_extras_loaded {
        return Err(invalid("a snapshot without CHUNK_IronDunesScripts"));
    }
    objects.load_post_process(state.list)?;
    for p in team_members {
        state.ctx.teams.teams[p.team].load_post_process(state.list, &p.member_ids)?;
    }
    if let Some(players) = players {
        players_load_post_process(players, state.list, state.ctx)?;
    }
    game_logic_load_post_process(pending, state.list)?;
    if scripts_loaded {
        crate::script_xfer::script_engine_load_post_process(state.list);
    }
    // Making the objects drew name keys the game that saved had not; its
    // table goes back as it was.
    if let Some(slab) = &objects.slab {
        slab.restore_names(state.ctx)?;
    }
    state.rank_points_to_add = extras.rank_points_to_add;
    report.missing = std::mem::take(&mut objects.missing);
    Ok(report)
}
