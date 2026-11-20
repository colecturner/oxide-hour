// `GameLogic::startNewGame`'s campaign branch: the observer side and team,
// `validateSides`, `TeamFactory::reset`, `PlayerList::newGame`,
// `ScriptEngine::newMap` and `VICTORY_NOBUILDINGS`
// (`reference/ea-GameLogic.cpp:1460-1498`, `:1628-1630`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::multiplayer::MultiplayerColor;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::game_logic::start_campaign_game;
use iron_dunes_logic::player::{
    AiKind, NewGameContext, PlayerList, PlayerType, VICTORY_NOBUILDINGS,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const TEMPLATES: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
End
PlayerTemplate FactionGLA
  Side = GLA
  PreferredColor = R:0 G:255 B:0
End
PlayerTemplate FactionObserver
  Side = Observer
  IsObserver = Yes
End
";

fn dict(name_keys: &mut NameKeyGenerator, pairs: &[(&str, DictValue)]) -> Dict {
    let mut dict = Dict::default();
    for (name, value) in pairs {
        dict.set(name_keys.name_to_key(name.as_bytes()), value.clone());
    }
    dict
}

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.into())
}

fn side(dict: Dict) -> SidesInfo {
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn read(name_keys: &mut NameKeyGenerator, dict: &Dict, name: &str) -> Option<Vec<u8>> {
    iron_dunes_logic::dict::ascii(dict, name_keys.name_to_key(name.as_bytes()))
}

fn output_color(data: &mut GameData) {
    let color = MultiplayerColor {
        color: 0xff00_ff00,
        color_night: 0xff00_00ff,
        ..MultiplayerColor::default()
    };
    data.multiplayer.colors.push(color);
}

#[test]
fn the_campaign_branch_adds_the_observer_players_teams_and_scripts() {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    output_color(&mut data);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides
        .sides
        .push(side(dict(&mut keys, &[("playerName", text(""))])));
    sides.sides.push(side(dict(
        &mut keys,
        &[
            ("playerName", text("Player_1")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
            ("playerEnemies", text("Player_2")),
        ],
    )));
    sides.sides.push(side(dict(
        &mut keys,
        &[
            ("playerName", text("Player_2")),
            ("playerFaction", text("FactionGLA")),
            ("playerIsHuman", DictValue::Bool(false)),
        ],
    )));

    // A previous game's ids and recorded conditions: `TeamFactory::reset`
    // starts both ids over before `newGame` builds the map's teams
    // (`reference/ea-GameLogic.cpp:1491-1492`).
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    teams.unique_team_prototype_id = 40;
    teams.unique_team_id = 40;
    teams.actions_on_create.push(b"Stale".to_vec());
    let mut random = Random::new(7);
    let scripts = {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        start_campaign_game(
            &mut players,
            &mut teams,
            &mut sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
        )
        .unwrap()
    };

    // The observer was added after the map's sides and before validation.
    let side_names: Vec<_> = sides
        .sides
        .iter()
        .map(|side| read(&mut keys, &side.dict, "playerName").unwrap())
        .collect();
    assert_eq!(
        side_names,
        [
            b"".to_vec(),
            b"Player_1".to_vec(),
            b"Player_2".to_vec(),
            b"ReplayObserver".to_vec()
        ]
    );
    let observer = &sides.sides[3].dict;
    assert_eq!(
        read(&mut keys, observer, "playerFaction").unwrap(),
        b"FactionObserver"
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"playerIsHuman")),
        Some(&DictValue::Bool(true))
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"playerDisplayName")),
        Some(&DictValue::UnicodeString(
            "Observer".encode_utf16().collect()
        ))
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"playerColor")),
        Some(&DictValue::Int(0xff00_ff00u32 as i32))
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"playerNightColor")),
        Some(&DictValue::Int(0xff00_00ffu32 as i32))
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"multiplayerStartIndex")),
        Some(&DictValue::Int(0))
    );
    assert_eq!(
        observer.get(keys.name_to_key(b"multiplayerIsLocal")),
        Some(&DictValue::Bool(false))
    );

    // The observer's team was added before `validateSides` created the
    // default team of every side, so it is first; all are singletons.
    let team_names: Vec<_> = sides
        .teams
        .iter()
        .map(|team| read(&mut keys, team, "teamName").unwrap())
        .collect();
    assert_eq!(
        team_names,
        [
            b"teamReplayObserver".to_vec(),
            b"team".to_vec(),
            b"teamPlayer_1".to_vec(),
            b"teamPlayer_2".to_vec()
        ]
    );
    for team in &sides.teams {
        assert_eq!(
            team.get(keys.name_to_key(b"teamIsSingleton")),
            Some(&DictValue::Bool(true))
        );
    }
    assert_eq!(
        read(&mut keys, &sides.teams[0], "teamOwner").unwrap(),
        b"ReplayObserver"
    );

    // The reset ids, not the stale ones, are reused by the new prototypes
    // and teams.
    assert_eq!(
        teams
            .prototypes
            .iter()
            .map(|prototype| prototype.id)
            .collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert_eq!(
        teams.teams.iter().map(|team| team.id).collect::<Vec<_>>(),
        [1, 2, 3, 4]
    );
    assert!(teams.actions_on_create.is_empty());

    assert_eq!(players.player_count, 4);
    let player_names: Vec<_> = players.players[..4]
        .iter()
        .map(|player| player.name.clone())
        .collect();
    assert_eq!(
        player_names,
        [
            b"".to_vec(),
            b"Player_1".to_vec(),
            b"Player_2".to_vec(),
            b"ReplayObserver".to_vec()
        ]
    );
    assert_eq!(players.local, 1);
    assert_eq!(players.players[1].player_type, PlayerType::Human);
    assert_eq!(players.players[2].player_type, PlayerType::Computer);
    assert_eq!(
        players.players[2].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Campaign)
    );
    assert!(!players.players[2].can_build_units);
    assert!(players.players[3].observer);
    assert!(players.players[3].is_player_dead);
    for player in &players.players[..4] {
        assert!(player.default_team.is_some());
    }
    assert_eq!(players.victory_conditions, VICTORY_NOBUILDINGS);

    // `ScriptEngine::newMap` ran over every live side, with each side
    // resolved to the player its `playerName` names.
    assert_eq!(scripts.sides.len(), sides.sides.len());
    assert_eq!(scripts.side_players, [Some(0), Some(1), Some(2), Some(3)]);
}

#[test]
fn a_skirmish_marked_side_is_not_prepared_by_the_campaign_branch() {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    output_color(&mut data);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    sides
        .sides
        .push(side(dict(&mut keys, &[("playerName", text(""))])));
    sides.sides.push(side(dict(
        &mut keys,
        &[
            ("playerName", text("AI")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(false)),
            ("playerIsSkirmish", DictValue::Bool(true)),
        ],
    )));
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(7);
    let scripts = {
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 10000,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        start_campaign_game(
            &mut players,
            &mut teams,
            &mut sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
        )
        .unwrap()
    };

    // No `prepare_skirmish_game_sides` and no slot sides: the map's own
    // side remains, with only the observer appended.
    let side_names: Vec<_> = sides
        .sides
        .iter()
        .map(|side| read(&mut keys, &side.dict, "playerName").unwrap())
        .collect();
    assert_eq!(
        side_names,
        [b"".to_vec(), b"AI".to_vec(), b"ReplayObserver".to_vec()]
    );
    let ai_side = &sides.sides[1].dict;
    assert_eq!(
        ai_side.get(keys.name_to_key(b"playerIsSkirmish")),
        Some(&DictValue::Bool(true))
    );
    // Without a staged skirmish side, `Player::initFromDict`'s marked
    // branch makes the player human, as a direct `new_game` does.
    assert_eq!(players.players[1].player_type, PlayerType::Human);
    assert!(players.players[1].ai.is_none());
    let team_names: Vec<_> = sides
        .teams
        .iter()
        .map(|team| read(&mut keys, team, "teamName").unwrap())
        .collect();
    assert_eq!(
        team_names,
        [
            b"teamReplayObserver".to_vec(),
            b"team".to_vec(),
            b"teamAI".to_vec()
        ]
    );
    assert_eq!(scripts.sides.len(), 3);
    assert_eq!(scripts.side_players, [Some(0), Some(1), Some(2)]);
}

#[test]
fn more_named_sides_than_players_fit_returns_an_error() {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    output_color(&mut data);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for index in 1..=16 {
        let name = format!("Player_{index}");
        sides.sides.push(side(dict(
            &mut keys,
            &[
                ("playerName", text(&name)),
                ("playerFaction", text("FactionAmerica")),
                ("playerIsHuman", DictValue::Bool(index == 1)),
            ],
        )));
    }
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(7);
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 10000,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    let error = start_campaign_game(
        &mut players,
        &mut teams,
        &mut sides,
        &mut ctx,
        &data.multiplayer,
        &mut random,
    )
    .expect_err("16 named sides plus the neutral player do not fit");
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
    assert_eq!(error.to_string(), "more players than fit");
}
