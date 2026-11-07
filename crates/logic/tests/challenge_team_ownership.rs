// A challenge game keeps the map's own sides and unqualified teams: its only
// occupied slot is human, so `isSkirmishOrSkirmishReplay` is false and
// `prepareForMP_or_Skirmish` does not run (`reference/ea-GameLogic.cpp:1313-1316`,
// `:1368-1514`). The opponent general's `originalOwner` teams therefore still
// exist when map objects are placed (`reference/ea-GameLogic.cpp:1877-1879`).
//
// The old `prepare_skirmish_game_sides` path does not preserve them:
// `prepareForMP_or_Skirmish` clears every authored team
// (`reference/ea-SidesList.cpp:478-487`), and a computer skirmish slot copies
// only the saved teams owned by its skirmish side, renaming them with the
// start index (`reference/ea-Player.cpp:923-955`). Map objects keep the
// unqualified `originalOwner`, so `validateTeam` falls back to the neutral
// player. `start_challenge_game` avoids that path.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::multiplayer::MultiplayerColor;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::game_logic::{
    place_map_objects, prepare_skirmish_game_sides, start_challenge_game, PlacementOptions,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::player::{GameMode, NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::map_object::MapObject;
use iron_dunes_map::script::{Condition, Script, ScriptList, ScriptTemplateKeys};
use iron_dunes_map::script_templates::condition;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const TEMPLATES: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
End
PlayerTemplate FactionGLA
  Side = GLA
  PreferredColor = R:255 G:0 B:0
End
PlayerTemplate FactionObserver
  Side = Observer
  IsObserver = Yes
End
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Tank
End
";

fn text(value: &str) -> DictValue {
    DictValue::AsciiString(value.as_bytes().to_vec())
}

fn dict(name_keys: &mut NameKeyGenerator, pairs: &[(&str, DictValue)]) -> Dict {
    let mut dict = Dict::default();
    for (name, value) in pairs {
        dict.set(name_keys.name_to_key(name.as_bytes()), value.clone());
    }
    dict
}

fn read(name_keys: &mut NameKeyGenerator, dict: &Dict, name: &str) -> Option<Vec<u8>> {
    iron_dunes_logic::dict::ascii(dict, name_keys.name_to_key(name.as_bytes()))
}

fn side(dict: Dict) -> SidesInfo {
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

fn script(name: &str) -> Script {
    Script {
        name: name.as_bytes().to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: true,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions: Vec::new(),
        false_actions: Vec::new(),
    }
}

/// A challenge map: neutral, the dummy `ThePlayer`, the opponent general,
/// and a trailing civilian. The opponent has its default team and a
/// non-default `teamGLAVeterans` team with a team-only property.
fn challenge_map(name_keys: &mut NameKeyGenerator) -> SidesList {
    let sides = SidesList {
        sides: vec![
            side(dict(name_keys, &[("playerName", text(""))])),
            side(dict(
                name_keys,
                &[
                    ("playerName", text("ThePlayer")),
                    ("playerFaction", text("FactionAmerica")),
                ],
            )),
            SidesInfo {
                dict: dict(
                    name_keys,
                    &[
                        ("playerName", text("AirGen_Grainger")),
                        ("playerFaction", text("FactionGLA")),
                    ],
                ),
                // A map script keeps `prepareForMP_or_Skirmish` from
                // replacing the authored teams with the standard skirmish
                // teams; challenge maps have scripts.
                scripts: Some(ScriptList {
                    scripts: vec![script("ChallengeMapScript")],
                    groups: Vec::new(),
                }),
                ..SidesInfo::default()
            },
            side(dict(
                name_keys,
                &[
                    ("playerName", text("Civilian")),
                    ("playerFaction", text("FactionCivilian")),
                ],
            )),
        ],
        teams: vec![
            dict(
                name_keys,
                &[
                    ("teamName", text("teamThePlayer")),
                    ("teamOwner", text("ThePlayer")),
                    ("teamIsSingleton", DictValue::Bool(true)),
                ],
            ),
            dict(
                name_keys,
                &[
                    ("teamName", text("teamAirGen_Grainger")),
                    ("teamOwner", text("AirGen_Grainger")),
                    ("teamIsSingleton", DictValue::Bool(true)),
                ],
            ),
            dict(
                name_keys,
                &[
                    ("teamName", text("teamGLAVeterans")),
                    ("teamOwner", text("AirGen_Grainger")),
                    ("teamIsSingleton", DictValue::Bool(false)),
                    ("teamMaxInstances", DictValue::Int(7)),
                    ("teamUnitType1", text("Tank")),
                    ("teamUnitMinCount1", DictValue::Int(1)),
                    ("teamUnitMaxCount1", DictValue::Int(1)),
                ],
            ),
            dict(
                name_keys,
                &[
                    ("teamName", text("teamCivilian")),
                    ("teamOwner", text("Civilian")),
                    ("teamIsSingleton", DictValue::Bool(true)),
                ],
            ),
        ],
    };
    // `startNewGame` validates after adding the slot and observer; the test
    // does not pre-validate so both paths see the same map.
    sides
}

/// `setGeneralCampaign`'s challenge slot: the local human general.
fn challenge_slot(name_keys: &mut NameKeyGenerator) -> Dict {
    dict(
        name_keys,
        &[
            ("playerName", text("player0")),
            ("playerIsHuman", DictValue::Bool(true)),
            (
                "playerDisplayName",
                DictValue::UnicodeString("General".encode_utf16().collect()),
            ),
            ("playerFaction", text("FactionAmerica")),
            ("playerAllies", text("")),
            ("playerEnemies", text("")),
            ("playerColor", DictValue::Int(0xff00_ff00u32 as i32)),
            ("playerNightColor", DictValue::Int(0xff00_00ffu32 as i32)),
            ("multiplayerStartIndex", DictValue::Int(0)),
            ("multiplayerIsLocal", DictValue::Bool(true)),
        ],
    )
}

/// The computer skirmish slot the old challenge setup incorrectly used for
/// the opponent general. It triggers the qualified team copy.
fn opponent_skirmish_slot(name_keys: &mut NameKeyGenerator) -> Dict {
    dict(
        name_keys,
        &[
            ("playerName", text("player1")),
            ("playerIsHuman", DictValue::Bool(false)),
            ("playerIsSkirmish", DictValue::Bool(true)),
            ("playerFaction", text("FactionGLA")),
            ("playerAllies", text("")),
            ("playerEnemies", text("")),
            ("multiplayerStartIndex", DictValue::Int(1)),
        ],
    )
}

fn game_data() -> GameData {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.multiplayer.colors.push(MultiplayerColor {
        color: 0xff00_ff00,
        color_night: 0xff00_00ff,
        ..MultiplayerColor::default()
    });
    data
}

#[test]
fn the_challenge_opponent_keeps_its_authored_teams_and_objects() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = challenge_map(&mut keys);
    let slot = challenge_slot(&mut keys);

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(7);
    {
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
        start_challenge_game(
            &mut players,
            &mut teams,
            &mut sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
            &slot,
        )
        .unwrap();
    }

    assert_eq!(players.game_mode, GameMode::SinglePlayer);
    // The challenge slot side is the local player; the map's dummy
    // `ThePlayer` is only a relationship placeholder.
    assert_eq!(players.players[players.local].name, b"player0");
    assert_eq!(
        players.players[players.local].name_key,
        keys.name_to_key(b"player0")
    );

    let opponent = players
        .find_player_with_name_key(keys.name_to_key(b"AirGen_Grainger"))
        .expect("the opponent general's player");
    let default_team = players.players[opponent]
        .default_team
        .expect("the opponent general's default team");
    let default_prototype = &teams.prototypes[teams.teams[default_team].prototype];
    assert_eq!(default_prototype.name, b"teamAirGen_Grainger");
    assert_eq!(default_prototype.owner, opponent);

    // The non-default authored team survives under its unqualified name,
    // with its team-only property, and still belongs to the opponent.
    let veterans = teams
        .prototypes
        .iter()
        .position(|prototype| prototype.name == b"teamGLAVeterans")
        .expect("the authored non-default opponent team");
    assert_eq!(teams.prototypes[veterans].owner, opponent);
    assert_eq!(teams.prototypes[veterans].template.max_instances, 7);
    assert_eq!(
        teams.prototypes[veterans].template.units_info[0].unit_thing_name,
        b"Tank"
    );
    let team_names: Vec<Vec<u8>> = sides
        .teams
        .iter()
        .map(|team| read(&mut keys, team, "teamName").unwrap_or_default())
        .collect();
    assert!(team_names.iter().any(|name| name == b"teamAirGen_Grainger"));
    assert!(team_names.iter().any(|name| name == b"teamGLAVeterans"));
    assert!(!team_names
        .iter()
        .any(|name| name.ends_with(b"1") && name.starts_with(b"teamGLAVeterans")));

    // `place_map_objects` asks `PlayerList::validateTeam(originalOwner)`;
    // both the default and the authored non-default team find the opponent,
    // not the neutral player.
    let height_map = WorldHeightMap {
        width: 16,
        height: 16,
        data: vec![0; 16 * 16],
        boundaries: vec![(15, 15)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut objects = vec![
        MapObject {
            location: [8.0, 8.0, 0.0],
            name: b"Tank".to_vec(),
            angle: 0.0,
            flags: 0,
            properties: dict(&mut keys, &[("originalOwner", text("teamAirGen_Grainger"))]),
            runtime_flags: 0,
        },
        MapObject {
            location: [10.0, 10.0, 0.0],
            name: b"Tank".to_vec(),
            angle: 0.0,
            flags: 0,
            properties: dict(&mut keys, &[("originalOwner", text("teamGLAVeterans"))]),
            runtime_flags: 0,
        },
    ];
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
        max_tunnel_capacity: 10,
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
        body: BodyGlobals::new(&data.global_data),
        minefield: MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    let placements = place_map_objects(
        &mut objects,
        &mut list,
        &mut ctx,
        PlacementOptions {
            use_trees: false,
            force_fluff_to_prop: false,
        },
    )
    .unwrap();
    assert_eq!(placements.len(), 2);
    assert_eq!(list.objects.len(), 2);
    let placed_teams: Vec<usize> = list.objects.iter().map(|object| object.team).collect();
    assert_eq!(
        placed_teams
            .iter()
            .map(|&team| teams.prototypes[teams.teams[team].prototype].name.clone())
            .collect::<Vec<_>>(),
        [b"teamAirGen_Grainger".to_vec(), b"teamGLAVeterans".to_vec()]
    );
    for &team in &placed_teams {
        assert_eq!(
            teams.prototypes[teams.teams[team].prototype].owner,
            opponent
        );
        assert_ne!(Some(team), players.players[0].default_team);
    }
}

/// The old `prepare_skirmish_game_sides` path for a challenge-like map with
/// an opponent computer slot: `prepareForMP_or_Skirmish` clears the authored
/// teams, the computer branch copies `teamGLAVeterans` as
/// `teamGLAVeterans1`, and the object's unqualified `originalOwner` falls
/// back to neutral. This is the failure `start_challenge_game` avoids.
#[test]
fn the_old_skirmish_preparation_loses_the_authored_team() {
    let mut data = game_data();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = challenge_map(&mut keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let slots = [challenge_slot(&mut keys), opponent_skirmish_slot(&mut keys)];

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    {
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
        prepare_skirmish_game_sides(&mut sides, &slots, None, &templates, &mut ctx).unwrap();
    }
    sides.validate_sides(&mut keys).unwrap();
    {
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
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    }

    // The computer slot's copy is qualified; the authored name is gone.
    assert!(teams
        .prototypes
        .iter()
        .any(|prototype| prototype.name == b"teamGLAVeterans1"));
    assert!(!teams
        .prototypes
        .iter()
        .any(|prototype| prototype.name == b"teamGLAVeterans"));
    // The map object's `originalOwner` would find no team and use neutral.
    let neutral = players.players[0].default_team;
    assert_eq!(
        players.validate_team(b"teamGLAVeterans", &mut teams, &mut keys),
        neutral
    );
}
