// Setup-only runs of the stock skirmish maps whose own sides survive
// `GameLogic::startNewGame`'s player assembly. The retail rules are that
// only the occupied computer slot gets an `AISkirmishPlayer`, a civilian
// side keeps the type the map gave it (campaign computer or human), and a
// missing starting waypoint is a map-level skip for the setup-only path
// (`reference/ea-GameLogic.cpp:1418-1430`, `reference/ea-Player.cpp:768-787`,
// `reference/ea-AI.cpp:927`, `reference/ea-GameLogic.cpp:548-566`,
// `:1935-2002`). The full gate refuses that skip instead of passing without
// running frames.
//
// `skirmish_headless_gate.rs` is included as a module so these runs use the
// gate's real INI, map, sides, script and object-placement path. Its
// standalone `#[test]` skips itself here through `CARGO_CRATE_NAME`.
#[path = "../skirmish_headless_gate.rs"]
mod gate;

use gate::{RunMode, SetupReport};
use oxide_hour_logic::player::{AiKind, PlayerType};
use std::io;

fn assert_civilian_rules(report: &SetupReport) {
    for &index in &report.civilians {
        let player = &report.players[index];
        let name = String::from_utf8_lossy(&player.name);
        assert_ne!(
            player.ai,
            Some(AiKind::Skirmish),
            "{}: civilian {name} must not use AISkirmishPlayer",
            report.map_name
        );
        match player.player_type {
            PlayerType::Human => assert_eq!(
                player.ai, None,
                "{}: human civilian {name} must have no AI",
                report.map_name
            ),
            PlayerType::Computer => assert_eq!(
                player.ai,
                Some(AiKind::Campaign),
                "{}: computer civilian {name} must stay campaign",
                report.map_name
            ),
        }
    }
    // Both occupied slots are skirmish-marked, but only the computer slot
    // gets the skirmish AI (`reference/ea-GameLogic.cpp:1418-1430`).
    assert_eq!(
        report.skirmish_ais.as_slice(),
        &[report.computer],
        "{}: only the occupied computer slot may use AISkirmishPlayer",
        report.map_name
    );
}

fn assert_no_missing_start(report: &SetupReport, map: &str) {
    assert!(
        report.missing_start_slot.is_none(),
        "{map}: every occupied slot must place a starting building, missing {:?}",
        report.missing_start_slot
    );
}

#[test]
fn stock_skirmish_maps_keep_their_player_types() -> io::Result<()> {
    const MAPS: [&str; 5] = [
        "Tournament Desert",
        "Eastern Everglades",
        "Mountain Guns",
        "Rocky Rampage",
        "Hovercraft",
    ];
    for map in MAPS {
        let Some(report) = gate::run_skirmish(Some(map), RunMode::SetupOnly)? else {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            return Ok(());
        };
        let wanted = map.to_ascii_lowercase();
        assert!(
            report.map_name.to_ascii_lowercase().contains(&wanted),
            "{map}: loaded {}",
            report.map_name
        );
        assert_civilian_rules(&report);
        match map {
            "Tournament Desert" => {
                // The default gate map's own civilian side: the old
                // standalone check required exactly this one campaign
                // computer, and the map-generic loop must not let it
                // disappear or change type unnoticed.
                assert_eq!(
                    report.civilians.len(),
                    1,
                    "Tournament Desert: its one civilian side must survive, found {:?}",
                    report.civilians
                );
                let civilian = &report.players[report.civilians[0]];
                assert_eq!(
                    civilian.player_type,
                    PlayerType::Computer,
                    "Tournament Desert: its civilian side stays a computer"
                );
                assert_eq!(
                    civilian.ai,
                    Some(AiKind::Campaign),
                    "Tournament Desert: its civilian computer stays campaign"
                );
                assert_no_missing_start(&report, map);
            }
            "Eastern Everglades" | "Rocky Rampage" => {
                assert_eq!(
                    report.civilians.len(),
                    2,
                    "{map}: both civilian sides must survive, found {:?}",
                    report.civilians
                );
                for &index in &report.civilians {
                    let player = &report.players[index];
                    assert_eq!(
                        player.player_type,
                        PlayerType::Computer,
                        "{map}: civilian {} must stay a computer",
                        String::from_utf8_lossy(&player.name)
                    );
                    assert_eq!(
                        player.ai,
                        Some(AiKind::Campaign),
                        "{map}: civilian {} must stay campaign",
                        String::from_utf8_lossy(&player.name)
                    );
                }
                assert_no_missing_start(&report, map);
            }
            "Mountain Guns" => {
                assert_eq!(
                    report.civilians.len(),
                    2,
                    "Mountain Guns: both civilian sides must survive, found {:?}",
                    report.civilians
                );
                let human = report
                    .civilians
                    .iter()
                    .find(|&&index| report.players[index].player_type == PlayerType::Human);
                let computer = report
                    .civilians
                    .iter()
                    .find(|&&index| report.players[index].player_type == PlayerType::Computer);
                let Some(&human) = human else {
                    panic!("Mountain Guns: the human civilian side is missing");
                };
                let Some(&computer) = computer else {
                    panic!("Mountain Guns: the campaign civilian side is missing");
                };
                assert_eq!(
                    report.players[human].ai, None,
                    "Mountain Guns: the human civilian must have no AI"
                );
                assert_eq!(
                    report.players[computer].ai,
                    Some(AiKind::Campaign),
                    "Mountain Guns: the computer civilian must stay campaign"
                );
                assert_no_missing_start(&report, map);
            }
            "Hovercraft" => {
                assert_eq!(
                    report.civilians.len(),
                    1,
                    "Hovercraft: its one civilian side must survive, found {:?}",
                    report.civilians
                );
                let civilian = &report.players[report.civilians[0]];
                assert_eq!(
                    civilian.player_type,
                    PlayerType::Human,
                    "Hovercraft: its civilian side is human"
                );
                assert_eq!(
                    civilian.ai, None,
                    "Hovercraft: its human civilian must have no AI"
                );
                // Hovercraft has no `Player_1_Start`; the occupied human
                // slot's missing starting building is a reported skip.
                assert_eq!(
                    report.missing_start_slot,
                    Some(0),
                    "Hovercraft: the missing Player_1_Start must be reported"
                );
                assert!(
                    report.start_buildings[0].is_none(),
                    "Hovercraft: slot 0 placed a starting building"
                );
                assert_eq!(
                    report.start_slots[0].start_pos, 0,
                    "Hovercraft: the human slot starts at Player_1"
                );
            }
            _ => unreachable!(),
        }
        eprintln!(
            "{map}: {} players, {} civilians {:?}, skirmish AI {}, missing start {:?}",
            report.players.len(),
            report.civilians.len(),
            report.civilians,
            report.computer,
            report.missing_start_slot
        );
    }
    Ok(())
}

#[test]
fn the_full_gate_refuses_a_map_without_a_starting_waypoint() -> io::Result<()> {
    // Hovercraft has no `Player_1_Start`. Retail returns from
    // `placeNetworkBuildingsForPlayer` and keeps going
    // (`reference/ea-GameLogic.cpp:548-566`), so the setup-only run above
    // reports the skip. The full gate must not return that setup report as a
    // success: it would pass without advancing a single frame.
    match gate::run_skirmish(Some("Hovercraft"), RunMode::Full) {
        Ok(None) => {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            Ok(())
        }
        Ok(Some(report)) => panic!(
            "Hovercraft: the full gate returned a setup report instead of failing (missing start {:?})",
            report.missing_start_slot
        ),
        Err(error) => {
            let message = error.to_string();
            assert!(
                message.contains("Hovercraft")
                    && message.contains("slot 0")
                    && message.contains("no starting building"),
                "Hovercraft: unexpected full-gate error: {message}"
            );
            eprintln!("Hovercraft: the full gate refused the missing start: {message}");
            Ok(())
        }
    }
}
