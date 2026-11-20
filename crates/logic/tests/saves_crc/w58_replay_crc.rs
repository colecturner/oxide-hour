// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The replay frame hook's retail ordering and `CRCInfo`'s FIFO semantics.
//!
//! `reference/ea-GameLogic.cpp:3651-3693`: the CRC is computed before the
//! recorder appends this frame's commands and before `processCommandList`,
//! and the locally computed `MSG_LOGIC_CRC(playback=true)` reaches the
//! command list one frame later. `reference/checkouts/ea/GeneralsMD/Code/
//! GameEngine/Source/Common/Recorder.cpp:927-1016`: playback CRCs are queued
//! and a recorded message pops and compares the oldest.
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::command_list::{
    CommandList, GameMessage, MessageArgument, MSG_CLEAR_GAME_DATA, MSG_LOGIC_CRC,
};
use oxide_hour_logic::dispatch::{self, misc};
use oxide_hour_logic::frame::{update_frame, FrameHooks, LogicCrc};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::player::PlayerList;
use oxide_hour_logic::team::TeamFactory;

fn with_world<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 0,
        base_regen_health_percent_per_second: 0.0,
        force_idle_frames: 1000,
        base_value_per_supply_box: 100,
        max_tunnel_capacity: 0,
        upgrades: &data.upgrades,
        commands: &data.commands,
        ai_data: &data.ai_data,
        weapons: &data.weapons,
        ocls: &data.ocls,
        fx_lists: &data.fx_lists,
        crates: &data.crates,
        ranks: &data.ranks,
        special_powers: &data.special_powers,
        sciences: &data.sciences,
        armors: &data.armor,
        player_templates: &data.player_templates,
        body: oxide_hour_logic::body::BodyGlobals::new(&data.global_data),
        minefield: oxide_hour_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: None,
        art: None,
    };
    f(&mut list, &mut ctx);
}

fn crc_message(value: u32, playback: bool) -> GameMessage {
    let mut message = GameMessage::new(MSG_LOGIC_CRC, 0);
    message
        .append_integer_argument(value as i32)
        .append_boolean_argument(playback);
    message
}

/// `map.ini`'s `AIData` blocks become override links, not mutations of the
/// base `AIData` (`reference/ea-AI.cpp:383-410`).
#[test]
fn map_ini_ai_data_overrides_are_retained() {
    let mut data = GameData::default();
    let base = data.ai_data.structure_seconds;
    data.load_ini(
        b"AIData\n  StructureSeconds = 2.5\nEnd\n",
        LoadType::CreateOverrides,
        None,
    )
    .unwrap();
    assert_eq!(data.ai_data_overrides.len(), 1);
    assert_eq!(data.ai_data.structure_seconds, base);
    assert_eq!(data.ai_data_overrides[0].structure_seconds, 2.5);
}

/// The CRC is recorded before the command list is dispatched, and the
/// playback message it posts is dispatched one frame later.
#[test]
fn frame_hook_records_crc_and_defers_its_message_one_frame() {
    with_world(|list, ctx| {
        misc::reset_crc_info(-1);
        let mut commands = CommandList::default();
        let mut crc = LogicCrc::new(10);
        {
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: &[],
                ai_base: None,
            };
            update_frame(list, ctx, Some(&mut hooks)).unwrap();
        }
        assert_eq!(ctx.frame, 1);
        let history = misc::crc_history();
        assert_eq!(history.len(), 1);
        assert_eq!(history[0].0, 0);
        let value = history[0].1;
        // The computed playback message waits for the next frame.
        assert_eq!(commands.len(), 1);
        assert_eq!(commands.iter().next().unwrap().kind, MSG_LOGIC_CRC);
        assert_eq!(
            commands.iter().next().unwrap().arguments[0],
            MessageArgument::Integer(value as i32)
        );

        // Frame 1 dispatches the queued playback CRC, then a recorded copy
        // with the same value: the FIFO comparison sees no mismatch.
        commands.append(crc_message(value, false));
        {
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: &[],
                ai_base: None,
            };
            update_frame(list, ctx, Some(&mut hooks)).unwrap();
        }
        assert!(commands.is_empty());
        assert!(misc::crc_mismatch().is_none());
    });
}

/// A recorded value that differs from the queued computed value is reported
/// with both values and the delivery frame.
#[test]
fn crc_info_reports_the_first_mismatch() {
    with_world(|list, ctx| {
        misc::reset_crc_info(-1);
        let mut commands = CommandList::default();
        let mut crc = LogicCrc::new(10);
        {
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: &[],
                ai_base: None,
            };
            update_frame(list, ctx, Some(&mut hooks)).unwrap();
        }
        let value = misc::crc_history()[0].1;
        commands.append(crc_message(value ^ 0x8000_0000, false));
        {
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: &[],
                ai_base: None,
            };
            update_frame(list, ctx, Some(&mut hooks)).unwrap();
        }
        let mismatch = misc::crc_mismatch().expect("a mismatch");
        assert_eq!(mismatch.frame, 1);
        assert_eq!(mismatch.computed, value);
        assert_eq!(mismatch.recorded, value ^ 0x8000_0000);
    });
}

/// `1097` stores its flag; `1091` is a registered game-logic no-op; `27` is
/// an explicit `Unsupported` because `clearGameData` is not ported.
#[test]
fn misc_handlers_are_explicit() {
    with_world(|list, ctx| {
        let mut message = GameMessage::new(1097, 3);
        message
            .append_integer_argument(3)
            .append_boolean_argument(true);
        let mut group = None;
        assert!(misc::handle(list, ctx, &message, &mut group).unwrap());
        assert!(ctx.players.players[3].is_retaliation_mode_enabled());

        let message = GameMessage::new(1091, 0);
        let mut group = None;
        assert!(misc::handle(list, ctx, &message, &mut group).unwrap());

        let message = GameMessage::new(MSG_CLEAR_GAME_DATA, 0);
        let mut group = None;
        let error = misc::handle(list, ctx, &message, &mut group).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("clearGameData"));

        // Through the real dispatch entry point, a type the release switch
        // has no case for does nothing: the switch has no default.
        let message = GameMessage::new(4242, 0);
        dispatch::dispatch(list, ctx, &message).unwrap();
    });
}

/// `record_crc` keeps every interval, in frame order.
#[test]
fn crc_history_is_in_frame_order() {
    with_world(|list, ctx| {
        misc::reset_crc_info(-1);
        let mut commands = CommandList::default();
        let mut crc = LogicCrc::new(5);
        for _ in 0..12 {
            let mut hooks = FrameHooks {
                commands: Some(&mut commands),
                scheduled: None,
                crc: Some(&mut crc),
                ai_overrides: &[],
                ai_base: None,
            };
            update_frame(list, ctx, Some(&mut hooks)).unwrap();
        }
        let frames: Vec<u32> = misc::crc_history()
            .iter()
            .map(|(frame, _)| *frame)
            .collect();
        assert_eq!(frames, vec![0, 5, 10]);
    });
}
