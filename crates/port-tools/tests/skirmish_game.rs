// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! A shell skirmish from its `GameInfo`: four occupied slots on a
//! four-player map, all random, in two teams. `startNewGame` resolves the
//! random factions, colours and start positions, allies each team's
//! players and makes the other team their enemies.

use oxide_hour_formats::game_info::{GameInfo, GameSlot, SlotState};
use oxide_hour_logic::player::Relationship;
use oxide_hour_tools::headless::{run_skirmish_game, InstallPaths, SkirmishGame};
use std::path::PathBuf;

fn opt_in_install() -> Option<InstallPaths> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return None;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL").map(PathBuf::from);
    Some(InstallPaths::new(PathBuf::from(game), base))
}

#[test]
fn four_random_slots_in_two_teams_start_apart_and_allied() {
    let Some(paths) = opt_in_install() else {
        return;
    };
    let mut game_info = GameInfo {
        map: b"maps\\bear town beatdown\\bear town beatdown.map".to_vec(),
        seed: 12345,
        starting_cash: 10000,
        superweapon_restriction: 1,
        ..GameInfo::default()
    };
    let states = [
        SlotState::Player,
        SlotState::EasyAi,
        SlotState::MedAi,
        SlotState::BrutalAi,
    ];
    for (slot, state) in states.into_iter().enumerate() {
        game_info.slots[slot] = GameSlot {
            state,
            name: format!("Slot {slot}").encode_utf16().collect(),
            team_number: (slot / 2) as i32,
            ..GameSlot::default()
        };
    }
    let game = SkirmishGame {
        game_info,
        local_slot: 0,
    };
    let mut seen = None;
    let summary = run_skirmish_game(&paths, &game, |frame| {
        let players = &frame.ctx.players;
        let mut found = Vec::new();
        for slot in 0..4 {
            let key = frame
                .ctx
                .name_keys
                .name_to_key(format!("player{slot}").as_bytes());
            let p = players
                .find_player_with_name_key(key)
                .expect("each occupied slot has a player");
            found.push(p);
        }
        let relation = |a: usize, b: usize| {
            let team = players.players[b].default_team.expect("a default team");
            players.players[a].get_relationship(frame.ctx.teams, team)
        };
        seen = Some((
            found
                .iter()
                .map(|&p| {
                    let p = &players.players[p];
                    (p.mp_start_index, p.color, p.template.is_some())
                })
                .collect::<Vec<_>>(),
            [relation(found[0], found[1]), relation(found[0], found[2])],
            [relation(found[2], found[3]), relation(found[3], found[1])],
            frame.human == found[0] && frame.computer == found[1],
            frame.list.superweapon_restriction,
        ));
        Ok(frame.ctx.frame < 5)
    })
    .expect("the skirmish runs");
    assert!(summary.stop.is_none(), "{:?}", summary.stop);
    let (slots, first, second, seats, restriction) = seen.expect("a frame ran");
    let mut starts: Vec<i32> = slots.iter().map(|s| s.0).collect();
    starts.sort();
    assert_eq!(starts, [0, 1, 2, 3], "every slot takes its own start");
    let mut colours: Vec<u32> = slots.iter().map(|s| s.1).collect();
    colours.sort();
    colours.dedup();
    assert_eq!(colours.len(), 4, "every slot takes its own colour");
    assert!(
        slots.iter().all(|s| s.2),
        "every random faction is resolved"
    );
    assert_eq!(first, [Relationship::Allies, Relationship::Enemies]);
    assert_eq!(second, [Relationship::Allies, Relationship::Enemies]);
    assert!(seats, "the human is slot 0, the first computer slot 1");
    assert_eq!(restriction, 1);
}
