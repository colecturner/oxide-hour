// `GameLogic::startNewGame`'s locked-general check on the initial network
// buildings: a slot whose `PlayerTemplate` names a challenge general with
// `StartsEnabled = No` gets no starting objects, while a template with no
// persona, an enabled general and the ungated loop still place theirs
// (`reference/ea-GameLogic.cpp:1976-1980`,
// `reference/ea-ChallengeGenerals.cpp:156-169`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::challenge::ChallengeGenerals;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::network_start::{
    place_challenge_network_buildings, place_network_buildings, NetworkStartSlot,
};
use oxide_hour_logic::object::{NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;
use std::io;

/// One base faction and three general-named player templates, each with its
/// own starting building so a test can tell which slot placed one.
fn ini(challenge_generals: &str) -> String {
    let mut text = String::new();
    for (template, building) in [
        ("FactionTestBase", "TestBaseCommandCenter"),
        ("FactionTestLockedGeneral", "TestLockedCommandCenter"),
        ("FactionTestEnabledGeneral", "TestEnabledCommandCenter"),
        ("FactionTestNoPersonaGeneral", "TestNoPersonaCommandCenter"),
    ] {
        text.push_str(&format!(
            "\
PlayerTemplate {template}
  Side = Test
  BaseSide = Test
  PlayableSide = Yes
  StartMoney = 0
  PreferredColor = R:0 G:0 B:255
  DisplayName = INI:{template}
  StartingBuilding = {building}
End
Object {building}
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  PlacementViewAngle = 90
End
"
        ));
    }
    text.push_str(challenge_generals);
    text
}

fn waypoint(id: u32, name: &str, location: [f32; 3]) -> Waypoint {
    Waypoint {
        id,
        name: name.into(),
        location,
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }
}

fn load_ini(ini: &str) -> GameData {
    let mut data = GameData::default();
    data.load_ini(ini.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

fn template_index(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let key = ctx.name_keys.name_to_key(name);
    ctx.player_templates
        .templates
        .iter()
        .position(|template| template.name_key == key)
        .unwrap_or_else(|| panic!("missing player template {}", String::from_utf8_lossy(name)))
}

fn live_of_template(list: &ObjectList, template: usize) -> Vec<usize> {
    (0..list.objects.len())
        .filter(|&o| list.objects[o].id != INVALID_ID && list.objects[o].template == template)
        .collect()
}

/// A 111x111 empty map and one player of `faction` with a default team.
fn with_game<F>(mut data: GameData, faction: &str, waypoints: &[Waypoint], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, &ChallengeGenerals, usize, usize),
{
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString("player1".into()));
    set(b"playerIsHuman", DictValue::Bool(false));
    set(b"playerFaction", DictValue::AsciiString(faction.into()));
    set(b"multiplayerStartIndex", DictValue::Int(1));
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
    let mut team = Dict::default();
    team.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString("teamplayer1".into()),
    );
    team.set(
        keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString("player1".into()),
    );
    team.set(keys.name_to_key(b"teamIsSingleton"), DictValue::Bool(true));
    sides.teams.push(team);

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let player = players
        .players
        .iter()
        .position(|p| p.name == b"player1")
        .expect("the occupied slot's player");
    let template = players.players[player]
        .template
        .expect("the base player template");

    let height_map = WorldHeightMap {
        width: 111,
        height: 111,
        data: vec![0; 111 * 111],
        boundaries: vec![(110, 110)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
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
    let generals = &data.challenge_generals;
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, generals, player, template);
}

const GENERALS: &str = "\
ChallengeGenerals
  GeneralPersona0
    StartsEnabled = No
    PlayerTemplate = factiontestlockedgeneral
  End
  GeneralPersona1
    StartsEnabled = Yes
    PlayerTemplate = FactionTestEnabledGeneral
  End
End
";

#[test]
fn a_locked_general_slot_places_nothing() {
    let waypoints = [waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini(GENERALS)),
        "FactionTestBase",
        &waypoints,
        |list, ctx, generals, player, _| {
            let locked = template_index(ctx, b"FactionTestLockedGeneral");
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template: locked,
            };
            let before = list.objects.len();
            place_challenge_network_buildings(list, ctx, &waypoints, &[slot], generals).unwrap();
            assert_eq!(list.objects.len(), before);
            assert!(live_of_template(
                list,
                ctx.things.find_index(b"TestLockedCommandCenter").unwrap()
            )
            .is_empty());
        },
    );
}

#[test]
fn only_a_locked_persona_is_skipped() {
    let waypoints = [waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini(GENERALS)),
        "FactionTestBase",
        &waypoints,
        |list, ctx, generals, player, _| {
            let slots: Vec<_> = [
                b"FactionTestLockedGeneral".as_slice(),
                b"FactionTestEnabledGeneral",
                b"FactionTestNoPersonaGeneral",
            ]
            .into_iter()
            .map(|name| NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template: template_index(ctx, name),
            })
            .collect();
            let before = list.objects.len();
            place_challenge_network_buildings(list, ctx, &waypoints, &slots, generals).unwrap();
            // The locked general is skipped; the enabled general and the
            // general template no persona names still place a building.
            assert_eq!(list.objects.len(), before + 2);
            for (building, expected) in [
                ("TestLockedCommandCenter", 0),
                ("TestEnabledCommandCenter", 1),
                ("TestNoPersonaCommandCenter", 1),
            ] {
                let template = ctx.things.find_index(building.as_bytes()).unwrap();
                assert_eq!(
                    live_of_template(list, template).len(),
                    expected,
                    "{building}"
                );
            }
        },
    );
}

#[test]
fn the_ungated_loop_still_places_a_locked_general() {
    let waypoints = [waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini(GENERALS)),
        "FactionTestBase",
        &waypoints,
        |list, ctx, _, player, _| {
            let locked = template_index(ctx, b"FactionTestLockedGeneral");
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template: locked,
            };
            let before = list.objects.len();
            place_network_buildings(list, ctx, &waypoints, &[slot]).unwrap();
            let template = ctx.things.find_index(b"TestLockedCommandCenter").unwrap();
            assert_eq!(list.objects.len(), before + 1);
            assert_eq!(live_of_template(list, template).len(), 1);
        },
    );
}

#[test]
fn an_out_of_range_slot_template_is_invalid_data() {
    let waypoints = [waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini("")),
        "FactionTestBase",
        &waypoints,
        |list, ctx, generals, player, _| {
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template: ctx.player_templates.templates.len(),
            };
            let before = list.objects.len();
            let error = place_challenge_network_buildings(list, ctx, &waypoints, &[slot], generals)
                .unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidData);
            assert_eq!(list.objects.len(), before);
        },
    );
}
