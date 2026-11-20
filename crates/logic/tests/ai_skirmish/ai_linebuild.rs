// `BuildAssistant::buildObjectNow`'s instant branch through
// `AIPlayer::buildStructureWithDozer`: a LINEBUILD template is made as one
// object at once (not a line of objects), while an ordinary structure still
// takes the dozer's construct task.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::{self, CellType};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor DozerLocomotor
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object Wall
  KindOf = STRUCTURE LINEBUILD IMMOBILE
  BuildCost = 100
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SupplyCenterCreate ModuleTag_Create
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 100
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DozerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL DozerLocomotor
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
CommandButton Command_Wall
  Command = DOZER_CONSTRUCT
  Object = Wall
End
CommandButton Command_Depot
  Command = DOZER_CONSTRUCT
  Object = Depot
End
CommandSet DozerSet
  1 = Command_Wall
  2 = Command_Depot
End
CommandSet PlainSet
  1 = Command_Depot
End
";

fn build_entry(name: &[u8], location: [f32; 3]) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: false,
        num_rebuilds: 1,
        health: 50,
        ..BuildListInfo::default()
    }
}

/// A three-player game with the computer's build list, a dozer on flat
/// ground at raw height 16 (ground 10), and an empty pathfinder map.
fn with_dozer_game<F>(build_list: Vec<BuildListInfo>, command_set: Option<&[u8]>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    sides.sides[2].build_list = build_list;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer].default_team;
    players.players[computer].money = 1_000;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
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
        force_idle_frames: 0,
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
    let template = data.things.find_index(b"Dozer").unwrap();
    let dozer = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
    set_position(&mut list, &ctx, dozer, [300.0, 300.0, 10.0]).unwrap();
    if let Some(set) = command_set {
        list.objects[dozer].command_set_override = set.to_vec();
    }
    partition::update(&mut list, &mut ctx).unwrap();
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, computer);
}

fn live_of_template(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    let template = ctx.things.find_index(name).unwrap();
    (0..list.objects.len())
        .filter(|&o| list.is_live(o) && list.objects[o].template == template)
        .collect()
}

#[test]
fn a_dozer_makes_one_line_build_object_at_once() {
    with_dozer_game(
        vec![build_entry(b"Wall", [100.0, 100.0, 0.0])],
        None,
        |list, ctx, computer| {
            assert!(live_of_template(list, ctx, b"Wall").is_empty());
            let before = list.objects.len();
            // Frames 0 and 1: the AI's structure timer comes ready on frame
            // 1 and builds the entry; the instant branch must not error.
            update_objects(list, ctx).expect("no Unsupported on the first frame");
            update_objects(list, ctx).expect("the instant line build must not be Unsupported");

            // Exactly one object, not a line, at the entry's place on the
            // ground.
            assert_eq!(list.objects.len(), before + 1);
            let walls = live_of_template(list, ctx, b"Wall");
            assert_eq!(walls.len(), 1);
            let wall = walls[0];
            let o = &list.objects[wall];
            assert_eq!(o.template, ctx.things.find_index(b"Wall").unwrap());
            let ground = ctx.terrain.unwrap().ground_height(100.0, 100.0);
            assert_eq!(o.position, [100.0, 100.0, ground]);
            assert_eq!(
                o.team,
                ctx.players.players[computer]
                    .default_team
                    .expect("the computer's default team")
            );
            // It starts under construction, but no construct task was made:
            // the dozer is its producer, not its builder.
            assert_ne!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
            let dozer_template = ctx.things.find_index(b"Dozer").unwrap();
            let dozer = (0..list.objects.len())
                .find(|&d| list.objects[d].template == dozer_template)
                .unwrap();
            assert_eq!(o.producer, list.objects[dozer].id);
            assert_eq!(o.builder, INVALID_ID);

            // It is on the pathfinder's map under its footprint.
            let cell = list.pathfinder.cell(10, 10).expect("inside the map");
            assert_eq!(cell.kind, CellType::Obstacle);

            // The build list entry is stored as the normal dozer path does.
            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, o.id);
            assert_eq!(entry.object_timestamp, 2);
            assert!(entry.under_construction);

            // Its create modules ran onBuildComplete once: the create module
            // is consumed and the player knows one supply center.
            assert_eq!(
                ctx.players.players[computer].supply_centers,
                [list.objects[wall].id]
            );
            let create_ran = list.objects[wall].modules.iter().any(|m| {
                matches!(
                    m.state,
                    ModuleState::Create {
                        need_to_run_on_build_complete: false
                    }
                )
            });
            assert!(create_ran);
            // The AI's team delay was restarted as a finished structure
            // does (the build delay is then reset by the AI loop), and the
            // dozer was not sent to a build task.
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            assert_eq!(ai.team_delay, 0);
            let module = pathfind::ai_module(list, dozer).unwrap();
            let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
                unreachable!("a dozer's AI");
            };
            assert!(state.dozer.as_ref().unwrap().build_task.is_none());
        },
    );
}

#[test]
fn an_ordinary_structure_still_goes_through_the_construct_task() {
    with_dozer_game(
        vec![build_entry(b"Depot", [100.0, 100.0, 0.0])],
        None,
        |list, ctx, computer| {
            update_objects(list, ctx).expect("no Unsupported on the first frame");
            update_objects(list, ctx).expect("an ordinary structure is still ported");

            let depots = live_of_template(list, ctx, b"Depot");
            assert_eq!(depots.len(), 1);
            let depot = depots[0];
            let o = &list.objects[depot];
            let dozer_template = ctx.things.find_index(b"Dozer").unwrap();
            let dozer = (0..list.objects.len())
                .find(|&d| list.objects[d].template == dozer_template)
                .unwrap();
            let dozer_id = list.objects[dozer].id;
            // The construct path: under construction, builder set, at no
            // percent and one hit point, and the dozer has its task.
            assert_ne!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
            assert_eq!((o.producer, o.builder), (dozer_id, dozer_id));
            assert_eq!(o.construction_percent, 0.0);
            assert_eq!(iron_dunes_logic::body::health(o), 1.0);
            let ground = ctx.terrain.unwrap().ground_height(100.0, 100.0);
            assert_eq!(o.position, [100.0, 100.0, ground]);
            let module = pathfind::ai_module(list, dozer).unwrap();
            let ModuleState::Ai(state) = &list.objects[dozer].modules[module].state else {
                unreachable!("a dozer's AI");
            };
            let task = state
                .dozer
                .as_ref()
                .unwrap()
                .build_task
                .as_ref()
                .expect("a build task");
            assert_eq!(task.target, o.id);
            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, o.id);
            assert_eq!(entry.object_timestamp, 2);
            assert!(entry.under_construction);
        },
    );
}

#[test]
fn a_dozer_without_the_line_build_button_is_refused() {
    with_dozer_game(
        vec![build_entry(b"Wall", [100.0, 100.0, 0.0])],
        Some(b"PlainSet"),
        |list, ctx, computer| {
            // The dozer can build a Depot, not the Wall its list names.
            for _ in 0..5 {
                update_objects(list, ctx).expect("a refused build is not an error");
            }
            assert!(live_of_template(list, ctx, b"Wall").is_empty());
            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, INVALID_ID);
            assert_eq!(entry.object_timestamp, 0);
            assert!(ctx.players.players[computer].supply_centers.is_empty());
        },
    );
}

#[test]
fn a_player_without_a_build_list_entry_builds_nothing() {
    with_dozer_game(vec![], None, |list, ctx, _computer| {
        let before = list.objects.len();
        for _ in 0..5 {
            update_objects(list, ctx).expect("an empty build list is not an error");
        }
        assert_eq!(list.objects.len(), before);
        assert!(live_of_template(list, ctx, b"Wall").is_empty());
        assert!(live_of_template(list, ctx, b"Depot").is_empty());
    });
}
