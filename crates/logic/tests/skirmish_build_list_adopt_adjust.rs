// `AISkirmishPlayer::newMap`'s build-list adoption and `adjustBuildList`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::destroy::process_destroy_list;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};
use std::f32::consts::PI;
use std::fmt::Write as _;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object AmericaCommandCenter
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object AmericaBarracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

type Structure = (&'static str, f32, f32, bool);

struct Setup {
    structures: &'static [Structure],
    rotate: bool,
    include_list: bool,
    old_center: Option<[f32; 3]>,
    existing: Option<Vec<BuildListInfo>>,
}

fn game_ini(setup: &Setup) -> String {
    let mut ini = String::new();
    ini.push_str(OBJECTS);
    ini.push_str("AIData\n");
    if setup.rotate {
        ini.push_str("  RotateSkirmishBases = Yes\n");
    }
    if setup.include_list {
        ini.push_str("  SkirmishBuildList America\n");
        for (index, (name, x, y, initially_built)) in setup.structures.iter().enumerate() {
            let rebuilds = if *name == "AmericaCommandCenter" {
                "-1"
            } else {
                "2"
            };
            writeln!(ini, "    Structure {name}").unwrap();
            writeln!(ini, "      Name = Entry{index}").unwrap();
            writeln!(ini, "      Location = X:{x} Y:{y}").unwrap();
            writeln!(ini, "      Rebuilds = {rebuilds}").unwrap();
            writeln!(ini, "      Angle = 45").unwrap();
            writeln!(
                ini,
                "      InitiallyBuilt = {}",
                if *initially_built { "Yes" } else { "No" }
            )
            .unwrap();
            ini.push_str("    End\n");
        }
        ini.push_str("  End\n");
    }
    ini.push_str("End\n");
    ini
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let team = ctx.players.players[player].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// A skirmish game on a 111x111 map, so its pathfind extent is 1100 by
/// 1100 and the start's 3x3 grid cell is the one `adjustBuildList` wants.
fn with_game<F>(setup: Setup, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, Option<usize>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    let ini = game_ini(&setup);
    data.load_ini(ini.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    if !setup.include_list {
        data.ai_data.side_build_lists.clear();
    }
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(
        b"playerName",
        DictValue::AsciiString("AmericaPlayer".into()),
    );
    set(b"playerIsHuman", DictValue::Bool(false));
    set(b"multiplayerIsLocal", DictValue::Bool(true));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
    sides.validate_sides(&mut keys).unwrap();
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let player = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a skirmish computer player");
    assert_eq!(players.players[player].side, b"America");
    if let Some(existing) = setup.existing {
        players.players[player].build_list = existing;
    }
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
    pathfind::new_map(&mut list, &ctx);
    let old = setup.old_center.map(|position| {
        spawn(
            &mut list,
            &mut ctx,
            b"AmericaCommandCenter",
            player,
            position,
        )
    });
    f(&mut list, &mut ctx, player, old);
}

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 0.001
}

fn live_positions(list: &ObjectList, template: usize) -> Vec<[f32; 3]> {
    list.objects
        .iter()
        .filter(|o| o.id != INVALID_ID && o.template == template)
        .map(|o| o.position)
        .collect()
}

const BOTH: &[Structure] = &[
    ("AmericaCommandCenter", 100.0, 100.0, false),
    ("AmericaBarracks", 150.0, 100.0, true),
];

#[test]
fn the_side_list_moves_around_the_start_and_its_old_command_center_is_destroyed() {
    with_game(
        Setup {
            structures: BOTH,
            rotate: false,
            include_list: true,
            old_center: Some([500.0, 500.0, 0.0]),
            existing: None,
        },
        |list, ctx, player, old| {
            ai_player::new_map(list, ctx).unwrap();
            let old = old.expect("the map's command center");
            assert_ne!(list.objects[old].status & OBJECT_STATUS_DESTROYED, 0);
            process_destroy_list(list, ctx).unwrap();
            assert!(!list.is_live(old));

            let entries = &ctx.players.players[player].build_list;
            assert_eq!(entries.len(), 2);
            // The list's command center is built where the map's was and
            // the barracks keeps its offset, rotated by 3*PI/4.
            assert!(entries[0].is_initially_built);
            assert_eq!(entries[0].location, [500.0, 500.0, 0.0]);
            assert_eq!(entries[0].num_rebuilds, -1);
            assert_eq!(entries[1].building_name, b"Entry1");
            assert_eq!(entries[1].num_rebuilds, 2);
            assert!(near(entries[1].angle, PI / 4.0));
            assert!(near(
                entries[1].location[0],
                500.0 - 50.0 * (PI / 4.0).cos()
            ));
            assert!(near(
                entries[1].location[1],
                500.0 + 50.0 * (PI / 4.0).sin()
            ));
            assert_eq!(entries[1].location[2], 0.0);

            // The base was measured over the adjusted list before its
            // initially built entries were made.
            let ai = ctx.players.players[player].ai.as_ref().unwrap();
            assert!(ai.base_center_set);
            assert!(near(ai.base_center[0], 500.0 - 25.0 * (PI / 4.0).cos()));
            assert!(near(ai.base_center[1], 500.0 + 25.0 * (PI / 4.0).sin()));

            let center = ctx.things.find_index(b"AmericaCommandCenter").unwrap();
            let barracks = ctx.things.find_index(b"AmericaBarracks").unwrap();
            let centers = live_positions(list, center);
            let barracks_positions = live_positions(list, barracks);
            assert_eq!(centers, vec![[500.0, 500.0, 0.0]]);
            assert_eq!(barracks_positions.len(), 1);
            assert!(near(
                barracks_positions[0][0],
                500.0 - 50.0 * (PI / 4.0).cos()
            ));
            assert!(near(
                barracks_positions[0][1],
                500.0 + 50.0 * (PI / 4.0).sin()
            ));
        },
    );
}

#[test]
fn rotating_the_base_turns_the_offset_by_7_pi_over_4_in_the_far_corner() {
    with_game(
        Setup {
            structures: BOTH,
            rotate: true,
            include_list: true,
            old_center: Some([900.0, 900.0, 0.0]),
            existing: None,
        },
        |list, ctx, player, old| {
            ai_player::new_map(list, ctx).unwrap();
            let old = old.expect("the map's command center");
            process_destroy_list(list, ctx).unwrap();
            assert!(!list.is_live(old));

            let entries = &ctx.players.players[player].build_list;
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].location, [900.0, 900.0, 0.0]);
            // [50, 0] turned by 7*PI/4, then moved to the start.
            assert!(near(
                entries[1].location[0],
                900.0 + 50.0 * (PI / 4.0).cos()
            ));
            assert!(near(
                entries[1].location[1],
                900.0 - 50.0 * (PI / 4.0).sin()
            ));

            let center = ctx.things.find_index(b"AmericaCommandCenter").unwrap();
            let barracks = ctx.things.find_index(b"AmericaBarracks").unwrap();
            assert_eq!(live_positions(list, center), vec![[900.0, 900.0, 0.0]]);
            let barracks_positions = live_positions(list, barracks);
            assert_eq!(barracks_positions.len(), 1);
            assert!(near(
                barracks_positions[0][0],
                900.0 + 50.0 * (PI / 4.0).cos()
            ));
            assert!(near(
                barracks_positions[0][1],
                900.0 - 50.0 * (PI / 4.0).sin()
            ));
        },
    );
}

#[test]
fn a_first_entry_that_is_not_a_command_center_moves_no_entry() {
    const LIST: &[Structure] = &[
        ("AmericaBarracks", 150.0, 100.0, false),
        ("AmericaCommandCenter", 100.0, 100.0, false),
    ];
    with_game(
        Setup {
            structures: LIST,
            rotate: false,
            include_list: true,
            old_center: Some([500.0, 500.0, 0.0]),
            existing: None,
        },
        |list, ctx, player, old| {
            ai_player::new_map(list, ctx).unwrap();
            let old = old.expect("the map's command center");
            assert_ne!(list.objects[old].status & OBJECT_STATUS_DESTROYED, 0);
            process_destroy_list(list, ctx).unwrap();
            assert!(!list.is_live(old));

            let entries = &ctx.players.players[player].build_list;
            assert_eq!(entries.len(), 2);
            // The original's second loop looks up the head's template, so
            // the later command center does not move the list.
            assert_eq!(entries[0].location, [150.0, 100.0, 0.0]);
            assert!(!entries[0].is_initially_built);
            // Its first build consumes a rebuild even though none is made
            // now. The command center is marked initially built, so it is
            // made where the list put it.
            assert_eq!(entries[0].num_rebuilds, 3);
            assert_eq!(entries[1].location, [100.0, 100.0, 0.0]);
            assert!(entries[1].is_initially_built);
            assert!(near(entries[1].angle, PI / 4.0));

            let center = ctx.things.find_index(b"AmericaCommandCenter").unwrap();
            let barracks = ctx.things.find_index(b"AmericaBarracks").unwrap();
            assert_eq!(live_positions(list, center), vec![[100.0, 100.0, 0.0]]);
            assert!(live_positions(list, barracks).is_empty());
        },
    );
}

#[test]
fn a_side_without_a_skirmish_build_list_keeps_the_existing_list() {
    let existing = vec![BuildListInfo {
        building_name: b"Kept".to_vec(),
        template_name: b"AmericaBarracks".to_vec(),
        location: [42.0, 43.0, 0.0],
        ..BuildListInfo::default()
    }];
    with_game(
        Setup {
            structures: &[],
            rotate: false,
            include_list: false,
            old_center: Some([500.0, 500.0, 0.0]),
            existing: Some(existing.clone()),
        },
        |list, ctx, player, old| {
            ai_player::new_map(list, ctx).unwrap();
            // With no side list the factory scan and center calculation are
            // skipped, but the list already there still takes its first
            // build's rebuild.
            let mut expected = existing.clone();
            expected[0].num_rebuilds = 1;
            assert_eq!(ctx.players.players[player].build_list, expected);
            let ai = ctx.players.players[player].ai.as_ref().unwrap();
            assert!(!ai.base_center_set);
            let old = old.expect("the map's command center");
            assert_eq!(list.objects[old].status & OBJECT_STATUS_DESTROYED, 0);
            assert!(list.is_live(old));
        },
    );
}

#[test]
fn without_a_command_center_object_the_adopted_list_is_not_adjusted() {
    const UNBUILT: &[Structure] = &[
        ("AmericaCommandCenter", 100.0, 100.0, false),
        ("AmericaBarracks", 150.0, 100.0, false),
    ];
    with_game(
        Setup {
            structures: UNBUILT,
            rotate: false,
            include_list: true,
            old_center: None,
            existing: None,
        },
        |list, ctx, player, _| {
            ai_player::new_map(list, ctx).unwrap();
            let entries = &ctx.players.players[player].build_list;
            assert_eq!(entries.len(), 2);
            assert_eq!(entries[0].location, [100.0, 100.0, 0.0]);
            assert!(!entries[0].is_initially_built);
            assert_eq!(entries[0].num_rebuilds, -1);
            assert_eq!(entries[1].location, [150.0, 100.0, 0.0]);
            assert!(!entries[1].is_initially_built);
            assert_eq!(entries[1].num_rebuilds, 3);
            // The side list was found, so its center is measured even
            // though there was no object to give the list a start.
            let ai = ctx.players.players[player].ai.as_ref().unwrap();
            assert!(ai.base_center_set);
            assert_eq!(ai.base_center, [125.0, 100.0]);
            assert!(list.objects_to_destroy.is_empty());
            assert!(list.objects.is_empty());
        },
    );
}
