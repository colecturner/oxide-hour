// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A report of how a retail save game's blocks compare with the port's
//! snapshot of the same game, block for block. Retail compatibility is a
//! stretch goal, so this reports rather than asserts.
//!
//! `OXIDE_HOUR_RETAIL_SAV` names a `.sav` the retail oracle wrote while
//! playing the corpus replay `OXIDE_HOUR_RETAIL_SAV_REPLAY` (default
//! 12-11-35), before frame `OXIDE_HOUR_RETAIL_SAV_FRAME` (default 3000) ran.
//! The port plays the same replay to that frame, takes its snapshot and:
//! - compares each block both have, byte for byte, printing the first
//!   difference;
//! - loads its own snapshot with one retail block in place of its own, for
//!   each retail block the port knows, printing whether the load took it
//!   and the logic CRC after;
//! - loads the retail blocks alone, without the port's own.
//!
//! `OXIDE_HOUR_SAV_OUT_DIR` names a directory to write saves for the
//! oracle to try loading, each with `CHUNK_GameStateMap` rewritten as a
//! skirmish's (with the replay's slots as its `SkirmishGameInfo`), since a
//! save made while a replay plays restarts as a replay and fails to load:
//! - `retail-skirmish.sav`: the retail file's own blocks;
//! - `port-with-client.sav`: the port's blocks in place of retail's six
//!   logic blocks, retail's terrain, radar, view and client blocks kept,
//!   the port's own blocks after;
//! - `port-logic-only.sav`: retail's three header blocks, then only the
//!   port's blocks.

use oxide_hour_core::xfer::{XferLoad, XferSave};
use oxide_hour_formats::game_info::{GameInfo, SlotState};
use oxide_hour_formats::save_game::{
    GameStateMap, MapDirectories, SkirmishGameInfo, SkirmishSlot, GAME_SKIRMISH,
};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::snapshot::{self, GameState};
use oxide_hour_tools::headless::{InstallPaths, LiveFrame};
use oxide_hour_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
use oxide_hour_tools::save_game::{blocks, CampaignBlock};
use std::io::{self, Cursor};
use std::path::PathBuf;

const CORPUS: &str =
    "/var/home/cole/Documents/Projects/iron-dunes/reference/checkouts/GeneralsReplays-src/GeneralsZH/1.04";

/// The blocks the port's snapshot writes in retail's layout.
const RETAIL_LAYOUT: [&[u8]; 6] = [
    b"CHUNK_TeamFactory",
    b"CHUNK_Players",
    b"CHUNK_GameLogic",
    b"CHUNK_ScriptEngine",
    b"CHUNK_SidesList",
    b"CHUNK_Partition",
];

fn crc(list: &ObjectList, ctx: &NewObjectContext<'_>) -> u32 {
    oxide_hour_logic::logic_crc::logic_crc(
        list,
        ctx.weapons,
        ctx.random,
        ctx.players,
        ctx.ai_data,
        &[],
        &mut |crc| oxide_hour_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

fn frame_blocks(bytes: &[u8]) -> io::Result<Vec<(Vec<u8>, Vec<u8>)>> {
    blocks(bytes)
}

/// The blocks back in the snapshot's framing.
fn framed(blocks: &[(Vec<u8>, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (name, payload) in blocks {
        out.push(name.len() as u8);
        out.extend_from_slice(name);
        out.extend_from_slice(&(payload.len() as i32).to_le_bytes());
        out.extend_from_slice(payload);
    }
    out.push(6);
    out.extend_from_slice(b"SG_EOF");
    out
}

fn hex(bytes: &[u8]) -> String {
    bytes
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(" ")
}

fn name(n: &[u8]) -> String {
    String::from_utf8_lossy(n).into_owned()
}

fn compare(block: &[u8], retail: &[u8], port: &[u8]) {
    let at = retail.iter().zip(port).position(|(a, b)| a != b);
    match at {
        None if retail.len() == port.len() => {
            println!("  {}: identical, {} bytes", name(block), retail.len())
        }
        _ => {
            let at = at.unwrap_or(retail.len().min(port.len()));
            let lo = at.saturating_sub(16);
            println!(
                "  {}: retail {} bytes, port {}; first difference at {at:#x}\n    retail {:#x}: {}\n    port   {:#x}: {}",
                name(block),
                retail.len(),
                port.len(),
                lo,
                hex(&retail[lo.min(retail.len())..(at + 32).min(retail.len())]),
                lo,
                hex(&port[lo.min(port.len())..(at + 32).min(port.len())]),
            );
        }
    }
}

fn state<'a, 'c>(
    frame: &'a mut LiveFrame<'_, 'c>,
    campaign: &'a mut CampaignBlock,
) -> GameState<'a, 'c> {
    GameState {
        list: frame.list,
        ctx: frame.ctx,
        triggers: frame.triggers,
        waypoints: frame.waypoints,
        campaign,
        rank_points_to_add: 0,
    }
}

fn report(
    frame: &mut LiveFrame<'_, '_>,
    retail_file: &[u8],
    game_info: Option<&GameInfo>,
) -> io::Result<()> {
    let mut campaign = CampaignBlock::default();
    let port_bytes = snapshot::save(&mut state(frame, &mut campaign))?;
    let port = frame_blocks(&port_bytes)?;
    let retail = frame_blocks(retail_file)?;
    let crc_port = crc(frame.list, frame.ctx);
    if let Some(e) = &frame.list.scripts {
        let sides: Vec<_> = e
            .sides
            .iter()
            .map(|s| (s.has_list, s.groups.len()))
            .collect();
        println!(
            "port sides (has list, groups) {sides:?}; players {:?}",
            e.side_players
        );
    }
    println!("retail save blocks:");
    for (n, p) in &retail {
        println!("  {} {} bytes", name(n), p.len());
    }
    println!("port snapshot blocks:");
    for (n, p) in &port {
        println!("  {} {} bytes", name(n), p.len());
    }
    println!("byte comparison, blocks in both:");
    for (n, p) in &port {
        if let Some((_, r)) = retail.iter().find(|(rn, _)| rn == n) {
            compare(n, r, p);
        }
    }
    println!("the port's snapshot with one retail block in place of its own:");
    for block in RETAIL_LAYOUT {
        let Some((_, payload)) = retail.iter().find(|(n, _)| n == block) else {
            println!("  {}: not in the retail save", name(block));
            continue;
        };
        let swapped: Vec<_> = port
            .iter()
            .map(|(n, p)| {
                if n == block {
                    (n.clone(), payload.clone())
                } else {
                    (n.clone(), p.clone())
                }
            })
            .collect();
        let result = snapshot::load(&mut state(frame, &mut campaign), &framed(&swapped));
        match result {
            Ok(r) => {
                let after = crc(frame.list, frame.ctx);
                println!(
                    "  {}: loads; logic CRC {} ({after:08x} vs {crc_port:08x}); {} classes missing",
                    name(block),
                    if after == crc_port {
                        "the same"
                    } else {
                        "differs"
                    },
                    r.missing.len()
                );
            }
            Err(e) => println!("  {}: refused: {e}", name(block)),
        }
        snapshot::load(&mut state(frame, &mut campaign), &port_bytes)?;
        assert_eq!(
            crc(frame.list, frame.ctx),
            crc_port,
            "restoring the port's snapshot"
        );
    }
    let retail_only: Vec<_> = retail
        .iter()
        .filter(|(n, _)| RETAIL_LAYOUT.contains(&n.as_slice()))
        .cloned()
        .collect();
    match snapshot::load(&mut state(frame, &mut campaign), &framed(&retail_only)) {
        Ok(_) => println!(
            "retail blocks alone: load; logic CRC {:08x} vs {crc_port:08x}",
            crc(frame.list, frame.ctx)
        ),
        Err(e) => println!("retail blocks alone: refused: {e}"),
    }
    snapshot::load(&mut state(frame, &mut campaign), &port_bytes)?;

    if let Some(dir) = oxide_hour_core::env::var_os("OXIDE_HOUR_SAV_OUT_DIR").map(PathBuf::from) {
        write_saves(&dir, &retail, &port, game_info)?;
    }
    Ok(())
}

#[test]
fn a_retail_save_against_the_ports_snapshot() -> io::Result<()> {
    let Some(sav) = oxide_hour_core::env::var_os("OXIDE_HOUR_RETAIL_SAV").map(PathBuf::from) else {
        eprintln!("skipped: set OXIDE_HOUR_RETAIL_SAV to a retail .sav");
        return Ok(());
    };
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL");
        return Ok(());
    };
    let paths = InstallPaths::new(
        PathBuf::from(game),
        oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from),
    );
    let key = oxide_hour_core::env::var("OXIDE_HOUR_RETAIL_SAV_REPLAY")
        .unwrap_or_else(|_| "12-11-35".into());
    let at: u32 = oxide_hour_core::env::var("OXIDE_HOUR_RETAIL_SAV_FRAME")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(3000);
    let corpus = PathBuf::from(CORPUS);
    let replay_name = std::fs::read_dir(corpus.join("Replays"))?
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .find(|n| n.contains(&key))
        .expect("the replay is in the corpus");
    let bytes = std::fs::read(corpus.join("Replays").join(&replay_name))?;
    let replay = oxide_hour_formats::replay::parse_replay_strict(&bytes)?;
    let retail_file = std::fs::read(&sav)?;
    let mut done = false;
    let mut hook = |frame: &mut LiveFrame<'_, '_>| {
        if frame.ctx.frame == at {
            report(frame, &retail_file, replay.header.game_info.as_ref())?;
            done = true;
            return Ok(false);
        }
        Ok(true)
    };
    let mut seat = LiveSeat {
        human_slot: 0,
        computer_slot: 1,
        hook: &mut hook,
        recorded: Vec::new(),
    };
    let options = ReplayOptions {
        user_data_root: Some(corpus.clone()).filter(|root| root.join("Maps").is_dir()),
        ..ReplayOptions::default()
    };
    run_replay_file(
        &paths,
        &replay,
        &options,
        &mut |_, _, _| Ok(true),
        Some(&mut seat),
    )?;
    assert!(done, "the replay reached frame {at}");
    Ok(())
}

/// `GameInfo::xfer`'s slot state numbers.
fn slot_state_number(state: SlotState) -> i32 {
    [
        SlotState::Open,
        SlotState::Closed,
        SlotState::EasyAi,
        SlotState::MedAi,
        SlotState::BrutalAi,
        SlotState::Player,
    ]
    .iter()
    .position(|&s| s == state)
    .unwrap_or(1) as i32
}

/// The replay's game as the `SkirmishGameInfo` a skirmish save carries.
fn skirmish_info(game: &GameInfo) -> SkirmishGameInfo {
    let mut info = SkirmishGameInfo::new(MapDirectories::default(), game.starting_cash);
    for (to, from) in info.slots.iter_mut().zip(&game.slots) {
        *to = SkirmishSlot {
            state: slot_state_number(from.state),
            name: from.name.clone(),
            accepted: from.is_accepted,
            muted: from.is_muted,
            color: from.color,
            start_pos: from.start_pos,
            player_template: from.player_template,
            team_number: from.team_number,
            original_color: from.orig_color,
            original_start_pos: from.orig_start_pos,
            original_player_template: from.orig_player_template,
        };
    }
    info.crc_interval = game.crc_interval;
    info.in_game = true;
    info.in_progress = true;
    info.map_name = game.map.clone();
    info.map_crc = game.map_crc;
    info.map_size = game.map_size;
    info.map_mask = game.map_contents_mask;
    info.seed = game.seed;
    info.superweapon_restriction = game.superweapon_restriction;
    info
}

/// `CHUNK_GameStateMap` as a skirmish's.
fn as_skirmish(payload: &[u8], game: &GameInfo) -> io::Result<Vec<u8>> {
    let mut map = GameStateMap::new(MapDirectories::default(), game.starting_cash);
    map.xfer(&mut XferLoad::new(Cursor::new(payload)))?;
    let mut again = XferSave::new(Cursor::new(Vec::new()));
    map.clone().xfer(&mut again)?;
    assert_eq!(
        again.into_inner().into_inner(),
        payload,
        "GameStateMap round trip"
    );
    map.game_mode = GAME_SKIRMISH;
    map.skirmish_game_info = Some(skirmish_info(game));
    let mut out = XferSave::new(Cursor::new(Vec::new()));
    map.xfer(&mut out)?;
    Ok(out.into_inner().into_inner())
}

fn write_saves(
    dir: &std::path::Path,
    retail: &[(Vec<u8>, Vec<u8>)],
    port: &[(Vec<u8>, Vec<u8>)],
    game: Option<&GameInfo>,
) -> io::Result<()> {
    let game = game.expect("the replay's game info");
    let header = |n: &[u8]| {
        matches!(
            n,
            b"CHUNK_GameState" | b"CHUNK_Campaign" | b"CHUNK_GameStateMap"
        )
    };
    let skirmish: Vec<_> = retail
        .iter()
        .map(|(n, p)| {
            if n == b"CHUNK_GameStateMap" {
                as_skirmish(p, game).map(|p| (n.clone(), p))
            } else {
                Ok((n.clone(), p.clone()))
            }
        })
        .collect::<io::Result<_>>()?;
    let port_own: Vec<_> = port
        .iter()
        .filter(|(n, _)| !RETAIL_LAYOUT.contains(&n.as_slice()))
        .cloned()
        .collect();
    let swapped = |keep_client: bool| -> Vec<(Vec<u8>, Vec<u8>)> {
        let mut file: Vec<_> = skirmish
            .iter()
            .filter(|(n, _)| keep_client || header(n) || RETAIL_LAYOUT.contains(&n.as_slice()))
            .map(|(n, p)| match port.iter().find(|(pn, _)| pn == n) {
                Some(ported) => ported.clone(),
                None => (n.clone(), p.clone()),
            })
            .collect();
        file.extend(port_own.iter().cloned());
        file
    };
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join("retail-skirmish.sav"), framed(&skirmish))?;
    std::fs::write(dir.join("port-with-client.sav"), framed(&swapped(true)))?;
    std::fs::write(dir.join("port-logic-only.sav"), framed(&swapped(false)))?;
    println!("wrote the saves to {}", dir.display());
    Ok(())
}
