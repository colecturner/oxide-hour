// Based on EA's GameLogic.cpp, PlayerList.cpp and Player.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PlayerList::apply_challenge_relationships` after `newMap` on a challenge
//! campaign map (`reference/ea-GameLogic.cpp:2097-2144`).

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::GameData;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// A player list and team factory as `PlayerList::new_game` makes them for
/// one named side per entry, with each side's `team<playerName>` default
/// team.
fn new_game(names: &[&str]) -> (PlayerList, TeamFactory, NameKeyGenerator) {
    let mut data = GameData::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for &name in names {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        if name == "Local" {
            dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(true));
        }
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    for &name in names {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(format!("team{name}").into_bytes()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        dict.set(keys.name_to_key(b"teamIsSingleton"), DictValue::Bool(true));
        sides.teams.push(dict);
    }

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    (players, teams, keys)
}

#[test]
fn the_player_placeholder_copies_only_its_enemies() {
    let (mut players, teams, mut keys) = new_game(&[
        "",
        "ThePlayer",
        "DirectEnemy",
        "TeamEnemy",
        "Ally",
        "NoDefaultTeam",
        "Local",
    ]);
    let (neutral, placeholder, direct, by_team, ally, no_team, local) = (0, 1, 2, 3, 4, 5, 6);
    assert_eq!(players.player_count, 7);

    // The local player keeps its existing relationship with the placeholder
    // and the placeholder with the local player; neither side is copied.
    players.players[local].set_player_relationship(placeholder, Relationship::Allies);
    players.players[placeholder].set_player_relationship(local, Relationship::Allies);

    // One enemy by player relationship, one by a team override that wins
    // over the player relationship, and the neutral player by its default
    // team.
    players.players[placeholder].set_player_relationship(direct, Relationship::Enemies);
    players.players[placeholder].set_player_relationship(by_team, Relationship::Allies);
    let by_team_default = players.players[by_team].default_team.unwrap();
    players.players[placeholder]
        .team_relations
        .insert(by_team_default, Relationship::Enemies);
    let neutral_default = players.players[neutral].default_team.unwrap();
    players.players[placeholder]
        .team_relations
        .insert(neutral_default, Relationship::Enemies);

    // An ally, and an enemy whose player has no default team: neither is
    // copied. Give both a relationship copying would change.
    players.players[placeholder].set_player_relationship(ally, Relationship::Allies);
    players.players[local].set_player_relationship(ally, Relationship::Enemies);
    players.players[ally].set_player_relationship(local, Relationship::Enemies);
    players.players[placeholder].set_player_relationship(no_team, Relationship::Enemies);
    players.players[no_team].default_team = None;
    players.players[local].set_player_relationship(no_team, Relationship::Allies);
    players.players[no_team].set_player_relationship(local, Relationship::Allies);

    // The source player is skipped even when it calls itself an enemy.
    players.players[placeholder].set_player_relationship(placeholder, Relationship::Enemies);

    players.apply_challenge_relationships(
        &teams,
        local,
        Some(placeholder),
        keys.name_to_key(b"PlyrCivilian"),
    );

    for enemy in [neutral, direct, by_team] {
        assert_eq!(
            players.players[enemy].relations[&local],
            Relationship::Enemies
        );
        assert_eq!(
            players.players[local].relations[&enemy],
            Relationship::Enemies
        );
    }
    // The ally keeps the enemies both sides already had, and the player
    // without a default team keeps the allies both sides already had.
    assert_eq!(
        players.players[ally].relations[&local],
        Relationship::Enemies
    );
    assert_eq!(
        players.players[local].relations[&ally],
        Relationship::Enemies
    );
    assert_eq!(
        players.players[no_team].relations[&local],
        Relationship::Allies
    );
    assert_eq!(
        players.players[local].relations[&no_team],
        Relationship::Allies
    );
    assert_eq!(
        players.players[local].relations[&placeholder],
        Relationship::Allies
    );
    assert_eq!(
        players.players[placeholder].relations[&local],
        Relationship::Allies
    );
    // The relationship to itself is not in the enemy mask (ALLOW_SAME_PLAYER
    // is not allowed), and the loop skips the source player.
    assert_eq!(
        players.players[local].relations[&local],
        Relationship::Allies
    );
}

#[test]
fn without_the_player_the_local_player_is_enemy_to_everyone_else() {
    let (mut players, teams, mut keys) =
        new_game(&["", "Local", "Enemy", "PlyrCivilian", "OtherEnemy"]);
    let (neutral, local, enemy, civilian, other) = (0, 1, 2, 3, 4);
    assert_eq!(players.player_count, 5);

    // The pass sets both directions, overwriting what the sides set.
    for player in [neutral, enemy, civilian, other] {
        players.players[local].set_player_relationship(player, Relationship::Enemies);
        players.players[player].set_player_relationship(local, Relationship::Enemies);
    }

    players.apply_challenge_relationships(&teams, local, None, keys.name_to_key(b"PlyrCivilian"));

    for player in 0..players.player_count {
        let expected = if player == local {
            Relationship::Allies
        } else if player == neutral || player == civilian {
            Relationship::Neutral
        } else {
            Relationship::Enemies
        };
        assert_eq!(players.players[local].relations[&player], expected);
        assert_eq!(players.players[player].relations[&local], expected);
    }
    assert_eq!(
        players.players[local].relations[&local],
        Relationship::Allies
    );
    assert_eq!(
        players.players[enemy].relations[&local],
        Relationship::Enemies
    );
    assert_eq!(
        players.players[other].relations[&local],
        Relationship::Enemies
    );
}

#[test]
fn a_civilian_name_no_player_has_exempts_no_one() {
    let (mut players, teams, mut keys) = new_game(&["", "Local", "Other"]);
    let local = 1;
    players.apply_challenge_relationships(&teams, local, None, keys.name_to_key(b"PlyrCivilian"));
    assert_eq!(players.players[0].relations[&local], Relationship::Neutral);
    assert_eq!(players.players[2].relations[&local], Relationship::Enemies);
}

#[test]
fn a_missing_local_player_changes_nothing() {
    let (mut players, teams, mut keys) = new_game(&["", "ThePlayer", "Local"]);
    players.players[1].set_player_relationship(2, Relationship::Enemies);
    let before: Vec<_> = players
        .players
        .iter()
        .map(|player| player.relations.clone())
        .collect();
    let civilian = keys.name_to_key(b"PlyrCivilian");

    players.apply_challenge_relationships(&teams, players.player_count, Some(1), civilian);
    assert_eq!(
        players
            .players
            .iter()
            .map(|player| player.relations.clone())
            .collect::<Vec<_>>(),
        before
    );

    players.apply_challenge_relationships(&teams, 99, None, civilian);
    assert_eq!(
        players
            .players
            .iter()
            .map(|player| player.relations.clone())
            .collect::<Vec<_>>(),
        before
    );
}
