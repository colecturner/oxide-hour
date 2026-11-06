//! `Pathfinder::updateAircraftGoal`: an air-only aircraft whose current
//! locomotor is unknown (`m_curLocomotor == NULL`) is not an aircraft that
//! adjusts its destination, so after giving up its own old goal (the
//! original calls `removeGoal` before the checks) it claims nothing.
//! Other units' claims on the map stay. Known hover locomotors still claim
//! their goal cells, and ground units keep the ground path.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind::{self, PATHFIND_CELL_SIZE_F};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Object HoverAircraft
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object GroundUnit
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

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
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.validate_sides(&mut keys).unwrap();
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
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_world<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    f(&mut list, &mut ctx, own);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

/// `Pathfinder::updateGoal` on the ground layer, failing on any error (in
/// particular the removed unknown-locomotor `Unsupported`).
fn update_goal_ground(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    pos: [f32; 3],
) {
    match pathfind::update_goal(list, ctx, object, pos, LAYER_GROUND) {
        Ok(()) => {}
        Err(e) => panic!("updateGoal on the ground returned {:?}: {e}", e.kind()),
    }
}

fn goal_aircraft(list: &ObjectList, cell: [i32; 2]) -> Option<ObjectId> {
    list.pathfinder
        .cell(cell[0], cell[1])
        .expect("a mapped cell")
        .info
        .map(|info| info.goal_aircraft)
}

fn goal_unit(list: &ObjectList, cell: [i32; 2]) -> Option<ObjectId> {
    list.pathfinder
        .cell(cell[0], cell[1])
        .expect("a mapped cell")
        .info
        .map(|info| info.goal_unit)
}

#[test]
fn an_unknown_aircraft_locomotor_claims_nothing_and_leaves_other_goal_cells() {
    with_world(|list, ctx, own| {
        // Made before the map is classified, where the original's
        // `chooseBestLocomotorForPosition` finds no cell to read: the AI is
        // left with `m_curLocomotor == NULL`.
        let unknown = spawn(list, ctx, b"HoverAircraft", own, [0.0, 0.0, 0.0]);
        pathfind::new_map(list, ctx);
        set_position(list, ctx, unknown, [250.0, 250.0, 0.0]).unwrap();
        let unknown_id = list.objects[unknown].id;

        // A known hover aircraft's older claim on the same cell must not be
        // cleared by the unknown one: with no goal cell of its own,
        // `removeGoal` finds nothing to remove.
        let known = spawn(list, ctx, b"HoverAircraft", own, [0.0, 0.0, 0.0]);
        set_position(list, ctx, known, [250.0, 250.0, 0.0]).unwrap();
        update_goal_ground(list, ctx, known, [250.0, 250.0, 0.0]);
        let known_id = list.objects[known].id;
        assert_eq!(ai_state(list, known).pathfind_goal_cell, [25, 25]);
        assert_eq!(goal_aircraft(list, [25, 25]), Some(known_id));
        assert!(list.pathfinder.cell(25, 25).unwrap().aircraft_goal);

        let ai = ai_state(list, unknown);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);

        update_goal_ground(list, ctx, unknown, [250.0, 250.0, 0.0]);

        let ai = ai_state(list, unknown);
        assert_eq!(ai.pathfind_goal_cell, [-1, -1]);
        assert_eq!(ai.destination_layer, None);
        assert_eq!(goal_aircraft(list, [25, 25]), Some(known_id));
        assert!(list.pathfinder.cell(25, 25).unwrap().aircraft_goal);
        for i in 23..=27 {
            for j in 23..=27 {
                assert_ne!(
                    goal_aircraft(list, [i, j]),
                    Some(unknown_id),
                    "the unknown-locomotor aircraft claimed ({i},{j}) as an aircraft goal"
                );
                assert_ne!(
                    goal_unit(list, [i, j]),
                    Some(unknown_id),
                    "the unknown-locomotor aircraft claimed ({i},{j}) as a ground goal"
                );
            }
        }
    });
}

#[test]
fn a_known_hover_locomotor_claims_the_goal_cell() {
    with_world(|list, ctx, own| {
        pathfind::new_map(list, ctx);
        let aircraft = spawn(list, ctx, b"HoverAircraft", own, [0.0, 0.0, 0.0]);
        set_position(list, ctx, aircraft, [250.0, 250.0, 0.0]).unwrap();
        let id = list.objects[aircraft].id;

        let ai = ai_state(list, aircraft);
        assert_eq!(ai.current_locomotor, Some(0));
        assert!(ai.current_locomotor_known);

        update_goal_ground(list, ctx, aircraft, [250.0, 250.0, 0.0]);

        assert_eq!(PATHFIND_CELL_SIZE_F, 10.0);
        // 250 / 10 is cell 25: a cylinder of radius 5 is one cell across.
        assert_eq!(ai_state(list, aircraft).pathfind_goal_cell, [25, 25]);
        let cell = list.pathfinder.cell(25, 25).expect("a mapped cell");
        assert!(cell.aircraft_goal);
        assert_eq!(cell.info.unwrap().goal_aircraft, id);
    });
}

#[test]
fn ground_units_keep_the_ground_path_known_or_not() {
    with_world(|list, ctx, own| {
        // Unknown: made before the map, like the aircraft above.
        let unknown = spawn(list, ctx, b"GroundUnit", own, [0.0, 0.0, 0.0]);
        pathfind::new_map(list, ctx);
        set_position(list, ctx, unknown, [250.0, 250.0, 0.0]).unwrap();
        let unknown_id = list.objects[unknown].id;
        let ai = ai_state(list, unknown);
        assert_eq!(ai.current_locomotor, None);
        assert!(!ai.current_locomotor_known);

        // Known: made after the map chooses the ground locomotor.
        let known = spawn(list, ctx, b"GroundUnit", own, [0.0, 0.0, 0.0]);
        set_position(list, ctx, known, [300.0, 300.0, 0.0]).unwrap();
        let known_id = list.objects[known].id;
        let ai = ai_state(list, known);
        assert_eq!(ai.current_locomotor, Some(0));
        assert!(ai.current_locomotor_known);

        update_goal_ground(list, ctx, unknown, [250.0, 250.0, 0.0]);
        update_goal_ground(list, ctx, known, [300.0, 300.0, 0.0]);

        // Both take `updateGoal`'s ground branch: a ground goal cell and
        // destination layer, not the aircraft branch's aircraft goal.
        let ai = ai_state(list, unknown);
        assert_eq!(ai.pathfind_goal_cell, [25, 25]);
        assert_eq!(ai.destination_layer, Some(LAYER_GROUND));
        assert_eq!(goal_unit(list, [25, 25]), Some(unknown_id));
        assert!(!list.pathfinder.cell(25, 25).unwrap().aircraft_goal);

        let ai = ai_state(list, known);
        assert_eq!(ai.pathfind_goal_cell, [30, 30]);
        assert_eq!(ai.destination_layer, Some(LAYER_GROUND));
        assert_eq!(goal_unit(list, [30, 30]), Some(known_id));
        assert!(!list.pathfinder.cell(30, 30).unwrap().aircraft_goal);
    });
}
