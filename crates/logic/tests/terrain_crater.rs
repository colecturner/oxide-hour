//! A script spawning a `KINDOF_BLAST_CRATER` digs its footprint into the
//! terrain and adds it to the pathfinder, as
//! `TerrainLogic::createCraterInTerrain` and the script action do.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind::{self, CellType};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine::new_map as new_scripts;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Crater
  KindOf = STRUCTURE IMMOBILE BLAST_CRATER
  Geometry = SPHERE
  GeometryMajorRadius = 5
End
Object BigCrater
  KindOf = STRUCTURE IMMOBILE BLAST_CRATER
  Geometry = SPHERE
  GeometryMajorRadius = 30
End
Object SmallCrater
  KindOf = STRUCTURE IMMOBILE BLAST_CRATER
  Geometry = SPHERE
  GeometryIsSmall = Yes
  GeometryMajorRadius = 5
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and `Player_1`, both America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn real_parameter(real: f32) -> Parameter {
    Parameter {
        real,
        ..int_parameter(0)
    }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..int_parameter(0)
    }
}

fn coord_parameter(coord: [f32; 3]) -> Parameter {
    Parameter {
        coord,
        ..int_parameter(0)
    }
}

fn script(actions: Vec<ScriptAction>) -> Script {
    Script {
        name: b"Crater".to_vec(),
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
        actions,
        false_actions: Vec::new(),
    }
}

fn spawn(name: &[u8], object: &[u8], position: [f32; 3]) -> ScriptAction {
    ScriptAction {
        action_type: action::UNIT_SPAWN_NAMED_LOCATION_ORIENTATION,
        parameters: vec![
            name_parameter(name),
            name_parameter(object),
            name_parameter(b"teamPlayer_1"),
            coord_parameter(position),
            real_parameter(0.0),
        ],
    }
}

fn object_named(list: &ObjectList, name: &[u8]) -> usize {
    list.objects
        .iter()
        .position(|object| object.name == name)
        .unwrap_or_else(|| panic!("no object named {}", String::from_utf8_lossy(name)))
}

/// A flat 31 by 31-cell map whose `Player_1` scripts run the actions on the
/// first update.
fn with_scripts(
    actions: Vec<ScriptAction>,
    check: impl FnOnce(&Terrain<'_>, &mut ObjectList, &mut NewObjectContext<'_>),
) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 31,
        height: 31,
        data: vec![16; 31 * 31],
        boundaries: vec![(30, 30)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    let scripts = ScriptList {
        scripts: vec![script(actions)],
        groups: Vec::new(),
    };
    list.scripts = Some(new_scripts(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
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
    check(&terrain, &mut list, &mut ctx);
}

#[test]
fn a_script_spawned_crater_lowers_the_terrain_and_registers_its_footprint() {
    with_scripts(
        vec![spawn(b"Crater1", b"Crater", [10.0, 10.0, 10.0])],
        |terrain, list, ctx| {
            assert_eq!(terrain.ground_height(10.0, 10.0), 10.0);
            update_objects(list, ctx).unwrap();
            let crater = object_named(list, b"Crater1");
            assert!(!list.objects[crater].effectively_dead);
            // A radius of 5 lowers the centre cell from 16 to
            // max(1, 16 - 5) = 11; the cell is 5/8 world units high.
            assert_eq!(terrain.ground_height(10.0, 10.0), 11.0 * 0.625);
            // Cells outside the circle are left alone.
            assert_eq!(terrain.ground_height(20.0, 20.0), 10.0);
            assert_eq!(terrain.ground_height(10.0, 0.0), 10.0);
            // The script action adds the permanent footprint.
            assert_ne!(
                list.pathfinder.cell(1, 1).expect("in extent").kind,
                CellType::Clear
            );
        },
    );
}

#[test]
fn craters_at_one_point_compose_downward_and_only_lower() {
    with_scripts(
        vec![
            spawn(b"Crater1", b"Crater", [10.0, 10.0, 10.0]),
            spawn(b"Crater2", b"Crater", [10.0, 10.0, 10.0]),
        ],
        |terrain, list, ctx| {
            let before: Vec<f32> = (0..31)
                .flat_map(|j| {
                    (0..31).map(move |i| terrain.ground_height(i as f32 * 10.0, j as f32 * 10.0))
                })
                .collect();
            update_objects(list, ctx).unwrap();
            object_named(list, b"Crater1");
            object_named(list, b"Crater2");
            // The second crater reads the first one's raw height: 16 -> 11
            // -> 6, so the centre is at 6 * 5/8.
            assert_eq!(terrain.ground_height(10.0, 10.0), 6.0 * 0.625);
            let after: Vec<f32> = (0..31)
                .flat_map(|j| {
                    (0..31).map(move |i| terrain.ground_height(i as f32 * 10.0, j as f32 * 10.0))
                })
                .collect();
            for (cell, (before, after)) in before.iter().zip(&after).enumerate() {
                assert!(after <= before, "cell {cell} rose from {before} to {after}");
            }
        },
    );
}

#[test]
fn a_large_crater_opens_a_line_of_sight_and_small_geometry_does_not_dig() {
    with_scripts(
        vec![
            spawn(b"Big", b"BigCrater", [60.0, 60.0, 10.0]),
            spawn(b"Small", b"SmallCrater", [10.0, 10.0, 10.0]),
        ],
        |terrain, list, ctx| {
            // Before the crater the ground across the line is 10 high,
            // above a line at 5.
            assert!(!terrain.is_clear_line_of_sight([60.0, 60.0, 5.0], [70.0, 60.0, 5.0]));
            update_objects(list, ctx).unwrap();
            object_named(list, b"Big");
            object_named(list, b"Small");
            // The radius of 30 leaves the centre at the map's floor, 1 *
            // 5/8, and the lowered line is clear.
            assert_eq!(terrain.ground_height(60.0, 60.0), 0.625);
            assert!(terrain.is_clear_line_of_sight([60.0, 60.0, 5.0], [70.0, 60.0, 5.0]));
            // A cell exactly at the radius and a far one do not change.
            assert_eq!(terrain.ground_height(90.0, 60.0), 10.0);
            assert_eq!(terrain.ground_height(0.0, 0.0), 10.0);
            // `GeometryIsSmall` returns before digging.
            assert_eq!(terrain.ground_height(10.0, 10.0), 10.0);
        },
    );
}
