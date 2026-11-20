use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_data::GameData;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_formats::vfs::{find_archives, FileSystem};
use oxide_hour_logic::game_logic::add_replay_observer;
use oxide_hour_logic::player::{
    AiKind, NewGameContext, PlayerList, PlayerType, Relationship, NEUTRAL_PLAYER_COLOR,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::{TerrainLogic, Waypoint};
use std::io;
use std::path::Path;

const TEMPLATES: &str = "\
Science SCIENCE_America
End
Science SCIENCE_Paladin
End
Rank 1
  SkillPointsNeeded = 0
  SciencesGranted = SCIENCE_Paladin SCIENCE_America
  SciencePurchasePointsGranted = 1
End
Rank 2
  SkillPointsNeeded = 200
End
PlayerTemplate FactionAmerica
  Side = America
  PreferredColor = R:0 G:0 B:255
  IntrinsicSciences = SCIENCE_America
  IntrinsicSciencePurchasePoints = 2
End
PlayerTemplate FactionGLA
  Side = GLA
  StartMoney = 1000
  PreferredColor = R:0 G:255 B:0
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

#[test]
fn new_game_follows_the_original() {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let neutral = dict(&mut keys, &[("playerName", text(""))]);
    let mut human = dict(
        &mut keys,
        &[
            ("playerName", text("Player_1")),
            ("playerFaction", text("FactionAmerica")),
            ("playerIsHuman", DictValue::Bool(true)),
            ("playerIsPreorder", DictValue::Bool(false)),
            ("playerEnemies", text(" Player_2  Nobody\t")),
            ("playerColor", DictValue::Int(0x12_3456)),
            ("playerStartMoney", DictValue::Int(-1)),
        ],
    );
    human.set(
        keys.name_to_key(b"playerDisplayName"),
        DictValue::UnicodeString(vec![0x41]),
    );
    let computer = dict(
        &mut keys,
        &[
            ("playerName", text("Player_2")),
            ("playerFaction", text("FactionGLA")),
            ("playerAllies", text("Player_1")),
            ("playerNightColor", DictValue::Int(7)),
            ("HANDICAP_BUILDTIME_BUILDINGS", DictValue::Real(0.5)),
            ("multiplayerStartIndex", DictValue::Int(3)),
        ],
    );
    let skirmish = dict(
        &mut keys,
        &[
            ("playerName", text("Player_3")),
            ("playerFaction", text("FactionUnknown")),
            ("playerIsSkirmish", DictValue::Bool(true)),
        ],
    );
    let mut sides = SidesList {
        sides: vec![side(neutral), side(human), side(computer), side(skirmish)],
        teams: Vec::new(),
    };
    sides.sides[1].build_list = vec![BuildListInfo::default()];
    for (name, owner) in [
        ("team", ""),
        ("teamPlayer_1", "Player_1"),
        ("teamPlayer_2", "Player_2"),
        ("teamPlayer_3", "Player_3"),
    ] {
        let team = dict(
            &mut keys,
            &[
                ("teamName", text(name)),
                ("teamOwner", text(owner)),
                ("teamIsSingleton", DictValue::Bool(true)),
            ],
        );
        sides.teams.push(team);
    }
    let attackers = dict(
        &mut keys,
        &[
            ("teamName", text("Attackers")),
            ("teamOwner", text("Nobody")),
            ("teamUnitMaxCount1", DictValue::Int(3)),
            ("teamUnitType1", text("GLAInfantryRebel")),
            ("teamUnitMinCount2", DictValue::Int(1)),
            ("teamUnitType2", text("GLATankScorpion")),
            ("teamUnitMaxCount3", DictValue::Int(2)),
            ("teamUnitType3", text("GLAVehicleTechnical")),
            ("teamHome", text("Home")),
            ("teamAllClearScript", text("Clear")),
            ("teamGenericScriptHook15", text("Hook")),
            ("teamProductionCondition", text("Build")),
            ("teamExecutesActionsOnCreate", DictValue::Bool(true)),
        ],
    );
    sides.teams.push(attackers);
    let singleton_actions = dict(
        &mut keys,
        &[
            ("teamName", text("Ambush")),
            ("teamOwner", text("Player_2")),
            ("teamIsSingleton", DictValue::Bool(true)),
            ("teamProductionCondition", text("Spring")),
            ("teamExecutesActionsOnCreate", DictValue::Bool(true)),
        ],
    );
    sides.teams.push(singleton_actions);
    let waypoint = |name: &str, x: f32| Waypoint {
        id: 1,
        name: name.into(),
        location: [x, 0.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    };
    let waypoints = [
        waypoint("Home", 1.0),
        waypoint("Away", 2.0),
        waypoint("Home", 3.0),
    ];

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 10000,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();

    assert_eq!(players.player_count, 4);
    assert_eq!(players.local, 1);
    let [neutral, human, computer, skirmish] = [0, 1, 2, 3].map(|i| &players.players[i]);
    assert_eq!(neutral.color, NEUTRAL_PLAYER_COLOR);
    assert_eq!(neutral.relations.len(), 1);
    // Rank 1: the template's sciences, then those rank 1 grants that are
    // new, and the purchase points of both.
    let mut key = |name: &[u8]| keys.name_to_key(name);
    let (america, paladin) = (key(b"SCIENCE_America"), key(b"SCIENCE_Paladin"));
    assert_eq!(neutral.sciences, [paladin, america]);
    assert_eq!(human.sciences, [america, paladin]);
    assert_eq!(
        (
            human.rank_level,
            human.science_purchase_points,
            human.level_up
        ),
        (1, 3, 200)
    );
    assert_eq!(neutral.science_purchase_points, 1);

    assert_eq!(human.player_type, PlayerType::Human);
    assert_eq!(human.ai, None);
    assert!(!human.is_preorder);
    assert_eq!(human.display_name, [0x41]);
    assert_eq!(human.side, b"America");
    assert_eq!((human.color, human.night_color), (0xff12_3456, 0xff12_3456));
    // The template's 0 becomes the default cash; -1 is deposited unsigned.
    assert_eq!(human.money, 10000u32.wrapping_sub(1));
    assert_eq!(human.build_list.len(), 1);
    assert!(sides.sides[1].build_list.is_empty());
    // Unknown names are skipped.
    assert_eq!(
        human.relations.iter().collect::<Vec<_>>(),
        [
            (&0, &Relationship::Neutral),
            (&1, &Relationship::Allies),
            (&2, &Relationship::Enemies)
        ]
    );

    assert_eq!(computer.player_type, PlayerType::Computer);
    assert_eq!(
        computer.ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Campaign)
    );
    assert!(!computer.can_build_units);
    assert_eq!(computer.money, 1000);
    assert_eq!(computer.color, 0xff00_ff00);
    assert_eq!(computer.night_color, 0xff00_0007);
    assert_eq!(computer.handicap, [[1.0, 1.0], [1.0, 0.5]]);
    assert_eq!(computer.mp_start_index, 3);
    assert_eq!(computer.relations[&1], Relationship::Allies);

    // Skirmish without skirmish sides is human; an unknown faction leaves
    // the player neutral-like.
    assert_eq!(skirmish.player_type, PlayerType::Human);
    assert_eq!(skirmish.template, None);
    assert_eq!(skirmish.color, NEUTRAL_PLAYER_COLOR);
    assert_eq!(skirmish.name, b"Player_3");

    // The prototypes in order, with a team made for each singleton.
    let names: Vec<_> = teams.prototypes.iter().map(|p| p.name.clone()).collect();
    assert_eq!(names.len(), 6);
    assert_eq!(
        teams.prototypes.iter().map(|p| p.id).collect::<Vec<_>>(),
        [1, 2, 3, 4, 5, 6]
    );
    assert_eq!(teams.teams.len(), 5);
    let attackers = &teams.prototypes[4];
    assert_eq!(attackers.owner, 0);
    assert!(attackers.instances.is_empty());
    let units: Vec<_> = attackers
        .template
        .units_info
        .iter()
        .map(|u| (u.min_units, u.max_units, u.unit_thing_name.clone()))
        .collect();
    assert_eq!(
        units,
        [
            (0, 3, b"GLAInfantryRebel".to_vec()),
            (0, 2, b"GLAVehicleTechnical".to_vec())
        ]
    );
    assert!(attackers.template.has_home_location);
    assert_eq!(attackers.template.home_location, [3.0, 0.0, 0.0]);
    assert_eq!(attackers.template.team_generic_scripts[15], b"Hook");
    assert_eq!(players.players[0].team_prototypes, [0, 4]);
    assert_eq!(players.players[2].team_prototypes, [2, 5]);
    // Each singleton with actions records its condition once created.
    assert_eq!(teams.actions_on_create, [b"Spring".to_vec()]);
    for (p, team) in [(0, 0), (1, 1), (2, 2), (3, 3)] {
        assert_eq!(players.players[p].default_team, Some(team));
        assert!(teams.teams[team].active);
        assert_eq!(teams.teams[team].id, team as u32 + 1);
    }
    assert!(!teams.teams[4].active);
    assert_eq!(teams.find_team_by_id(5), Some(4));
    assert_eq!(teams.find_team_prototype_by_id(5), Some(4));

    // A non-singleton team gets a new inactive team when found.
    let found = teams.find_team(b"Attackers", &mut keys).unwrap();
    assert_eq!(teams.teams[found].id, 6);
    assert!(teams.teams[found].check_enemy_sighted);
    assert_eq!(teams.actions_on_create.len(), 2);
    assert_eq!(teams.find_team(b"Attackers", &mut keys), Some(found));
}

#[test]
fn a_map_without_a_human_gives_the_first_player_control() {
    let mut data = GameData::default();
    data.load_ini(TEMPLATES.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "", "Player_1"] {
        let d = dict(
            &mut keys,
            &[
                ("playerName", text(name)),
                ("playerFaction", text("FactionGLA")),
            ],
        );
        sides.sides.push(side(d));
    }
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: Some(5000),
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    assert_eq!(players.player_count, 2);
    // By side index, the player made human is index 1, here Player_1.
    assert_eq!(players.local, 1);
    assert_eq!(players.players[1].player_type, PlayerType::Human);
    assert_eq!(players.players[1].money, 1000);
    // No default team exists.
    assert_eq!(players.players[1].default_team, None);
}

#[test]
fn the_replay_observer_follows_the_original() {
    let mut data = GameData::default();
    let observer = "PlayerTemplate FactionObserver\n  Side = Observer\n  IsObserver = Yes\nEnd\n";
    data.load_ini(observer.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let no_colors = add_replay_observer(
        &mut sides,
        &mut keys,
        &mut data.player_templates,
        &data.multiplayer,
    );
    assert!(no_colors.is_err());
    data.multiplayer.colors.push(Default::default());
    add_replay_observer(
        &mut sides,
        &mut keys,
        &mut data.player_templates,
        &data.multiplayer,
    )
    .unwrap();
    let faction = keys.name_to_key(b"playerFaction");
    assert_eq!(
        sides.sides[0].dict.get(faction),
        Some(&DictValue::AsciiString(b"FactionObserver".to_vec()))
    );
    assert_eq!(sides.teams.len(), 1);
    // A full list keeps only the team.
    sides.sides.resize(16, SidesInfo::default());
    add_replay_observer(
        &mut sides,
        &mut keys,
        &mut data.player_templates,
        &data.multiplayer,
    )
    .unwrap();
    assert_eq!((sides.sides.len(), sides.teams.len()), (16, 2));
}

fn read(fs: &mut FileSystem, name: &[u8]) -> Vec<u8> {
    let mut data = Vec::new();
    let found = fs.copy(name, &mut data).unwrap();
    assert!(found.is_some(), "missing {}", String::from_utf8_lossy(name));
    data
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Starts a campaign-style new game on every stock map, after the game
/// data files the players need. Reads only.
#[test]
fn starts_a_new_game_on_every_map_in_a_local_installation() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
    let mut data = GameData::default();
    for name in [
        b"Data\\INI\\Default\\GameData.ini".as_slice(),
        b"Data\\INI\\GameData.ini",
        b"Data\\INI\\Default\\Science.ini",
        b"Data\\INI\\Science.ini",
        b"Data\\INI\\Default\\Multiplayer.ini",
        b"Data\\INI\\Multiplayer.ini",
        b"Data\\INI\\Default\\PlayerTemplate.ini",
        b"Data\\INI\\PlayerTemplate.ini",
    ] {
        let bytes = read(&mut fs, name);
        data.load_ini(&bytes, LoadType::Overwrite, None).unwrap();
    }

    let mut paths = find_archives(Path::new(&game))?;
    if let Some(base) = &base {
        paths.extend(find_archives(Path::new(base))?);
    }
    paths.sort();
    paths.dedup();
    let (mut maps, mut players_in_use, mut humans, mut prototypes, mut teams_made) =
        (0, 0, 0, 0, 0);
    let mut observer_local = 0;
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map") {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(bytes) = read_chunk_file(stored) else {
                continue;
            };
            let mut keys = std::mem::take(&mut data.name_keys);
            let templates = ScriptTemplateKeys::new(&mut keys);
            let mut map = LogicalMap::new(keys, templates);
            map.load(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
            let logic = TerrainLogic::load_map(&mut map, &bytes, None)?;
            let had_human = map.sides.sides.iter().any(|s| {
                let key = map.name_keys.name_to_key(b"playerIsHuman");
                s.dict.get(key) == Some(&DictValue::Bool(true))
            });
            add_replay_observer(
                &mut map.sides,
                &mut map.name_keys,
                &mut data.player_templates,
                &data.multiplayer,
            )?;
            map.sides.validate_sides(&mut map.name_keys)?;
            let mut players = PlayerList::new(&mut map.name_keys);
            let mut teams = TeamFactory::default();
            let mut ctx = NewGameContext {
                name_keys: &mut map.name_keys,
                player_templates: &mut data.player_templates,
                default_starting_cash: data.global_data.default_starting_cash,
                game_info_starting_cash: None,
                force_skirmish_ai: data.ai_data.force_skirmish_ai,
                ranks: &data.ranks,
                network: false,
                waypoints: &logic.waypoints,
            };
            players
                .new_game(&mut teams, &mut map.sides, &mut ctx)
                .unwrap_or_else(|e| panic!("{name}: {e}"));
            data.name_keys = std::mem::take(&mut map.name_keys);

            let in_use = &players.players[..players.player_count];
            assert!(
                in_use.iter().all(|p| p.default_team.is_some()),
                "{name}: a player without a default team"
            );
            let local = &players.players[players.local];
            // Without a human side, the observer is the first human.
            let observer = &players.players[players.player_count - 1];
            if !had_human {
                assert_eq!(players.local, players.player_count - 1, "{name}");
                observer_local += 1;
            }
            assert!(observer.observer && observer.is_player_dead, "{name}");
            assert!(
                players.local == 0 || local.player_type == PlayerType::Human,
                "{name}"
            );
            maps += 1;
            players_in_use += players.player_count;
            humans += in_use
                .iter()
                .filter(|p| p.player_type == PlayerType::Human)
                .count();
            prototypes += teams.prototypes.len();
            teams_made += teams.teams.len();
        }
    }
    eprintln!(
        "{maps} maps: {players_in_use} players ({humans} human), {prototypes} team prototypes, \
         {teams_made} teams, {observer_local} maps where the observer is local"
    );
    assert_eq!(maps, 171);
    // As many players and prototypes as the maps have sides and teams,
    // plus the observer's.
    assert_eq!(
        (
            players_in_use,
            humans,
            prototypes,
            teams_made,
            observer_local
        ),
        (1907, 366, 7981, 2592, 89)
    );
    Ok(())
}
