// `AIPlayer::newMap` building a build-list entry whose template is a unit
// through `BuildAssistant::buildObjectNow`'s no-constructor branch: the unit
// is made on the player's default team, with no starting status, on the
// ground, and its create modules and partition cells are run. A structure
// entry in the same list still takes the existing structure path, its entry
// script runs as the made object, a missing template is skipped, and an
// entry not initially built only gains a rebuild.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind::{self, CellType};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object TestRanger
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyCenterCreate ModuleTag_Create
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Reactor
  KindOf = STRUCTURE IMMOBILE
  EnergyProduction = 8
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

fn build_entry(
    name: &[u8],
    location: [f32; 3],
    initially_built: bool,
    health: i32,
) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: initially_built,
        num_rebuilds: 1,
        health,
        ..BuildListInfo::default()
    }
}

/// A subroutine named `name` that sets `flag`, so a test can see that the
/// entry's `objectScriptAttachment` was looked up and run.
fn flag_subroutine(name: &[u8], flag: &[u8]) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: true,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::CONDITION_TRUE,
            parameters: Vec::new(),
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![
                Parameter {
                    string: flag.to_vec(),
                    ..Parameter::new(parameter::FLAG, 0)
                },
                Parameter::new(parameter::BOOLEAN, 1),
            ],
        }],
        false_actions: Vec::new(),
    }
}

/// A three-player game with the computer's build list and flat ground whose
/// raw height is 16 (ground 10). `new_map` runs before the closure.
fn with_ai_game<F>(build_list: Vec<BuildListInfo>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    with_ai_game_scripts(build_list, None, f);
}

/// [`with_ai_game`], with an optional script list for the computer's side
/// loaded before the build list is built.
fn with_ai_game_scripts<F>(build_list: Vec<BuildListInfo>, scripts: Option<ScriptList>, f: F)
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
    if let Some(scripts) = &scripts {
        list.scripts = Some(script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, None, Some(scripts)],
        ));
    }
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
    new_map(&mut list, &mut ctx).expect("a build-list unit is ported");
    f(&mut list, &mut ctx, computer);
}

fn live_of_template(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    let template = ctx.things.find_index(name).unwrap();
    (0..list.objects.len())
        .filter(|&o| list.is_live(o) && list.objects[o].template == template)
        .collect()
}

#[test]
fn an_initially_built_unit_is_made_on_the_default_team_on_the_ground() {
    with_ai_game(
        vec![build_entry(b"TestRanger", [120.0, 130.0, 0.0], true, 100)],
        |list, ctx, computer| {
            // Exactly the one entry was made, not a structure under
            // construction and not anything else.
            assert_eq!(list.objects.len(), 1);
            let rangers = live_of_template(list, ctx, b"TestRanger");
            assert_eq!(rangers.len(), 1);
            let ranger = rangers[0];
            let o = &list.objects[ranger];
            assert_eq!(o.template, ctx.things.find_index(b"TestRanger").unwrap());
            assert_eq!(
                Some(o.team),
                ctx.players.players[computer].default_team,
                "the player's default team"
            );
            // A unit starts finished: no UNDER_CONSTRUCTION, and no
            // constructor to be its producer.
            assert_eq!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
            assert_eq!(o.producer, INVALID_ID);
            assert_eq!(o.builder, INVALID_ID);
            assert_ne!(o.id, INVALID_ID);
            assert_eq!(body::max_health(o), 100.0);
            assert_eq!(body::health(o), 100.0);
            // Its create module's `onBuildComplete` ran once.
            assert_eq!(ctx.players.players[computer].supply_centers, [o.id]);

            // It is on the ground at the entry's point.
            let ground = ctx.terrain.unwrap().ground_height(120.0, 130.0);
            assert_eq!(o.position, [120.0, 130.0, ground]);

            // `buildStructureNow` stored the entry's object and timestamp.
            let entry = &ctx.players.players[computer].build_list[0];
            assert_eq!(entry.object_id, o.id);
            assert_eq!(entry.object_timestamp, 1);
            assert_eq!(entry.object_timestamp, ctx.frame + 1);

            // Its position is registered in the pathfinder's cells, and as a
            // mobile unit it is no obstacle there.
            assert!(list.pathfinder.map_ready);
            let cell = list.pathfinder.cell(12, 13).expect("inside the map");
            assert_eq!(cell.kind, CellType::Clear);
            assert_eq!(cell.info.expect("a cell info").pos_unit, o.id);
        },
    );
}

#[test]
fn a_structure_in_the_same_list_still_takes_the_structure_path() {
    with_ai_game(
        vec![
            build_entry(b"TestRanger", [120.0, 130.0, 0.0], true, 100),
            build_entry(b"Depot", [200.0, 100.0, 0.0], true, 100),
        ],
        |list, ctx, computer| {
            assert_eq!(list.objects.len(), 2);
            let depots = live_of_template(list, ctx, b"Depot");
            assert_eq!(depots.len(), 1);
            let depot = depots[0];
            let o = &list.objects[depot];
            assert_eq!(Some(o.team), ctx.players.players[computer].default_team);
            // The existing structure path clears UNDER_CONSTRUCTION.
            assert_eq!(o.status & OBJECT_STATUS_UNDER_CONSTRUCTION, 0);
            let ground = ctx.terrain.unwrap().ground_height(200.0, 100.0);
            assert_eq!(o.position, [200.0, 100.0, ground]);
            // The structure path's footprint still reaches the pathfinder.
            let cell = list.pathfinder.cell(20, 10).expect("inside the map");
            assert_eq!(cell.kind, CellType::Obstacle);
            assert_eq!(body::max_health(o), 200.0);
            assert_eq!(body::health(o), 200.0);

            // `checkForSupplyCenter` still makes the entry want the side's
            // normal gatherers and the one that comes with the center.
            let entry = &ctx.players.players[computer].build_list[1];
            assert_eq!(entry.object_id, o.id);
            assert_eq!(entry.object_timestamp, 1);
            assert!(entry.is_supply_building);
            assert_eq!(entry.current_gatherers, -1);
            assert_eq!(entry.desired_gatherers, 4);
            // And the unit in the same list was made too.
            assert_eq!(live_of_template(list, ctx, b"TestRanger").len(), 1);
        },
    );
}

/// `buildObjectNow`'s simulated `onStructureConstructionComplete` calls
/// `friend_adjustPowerForPlayer(TRUE)` (`reference/ea-Player.cpp:1685`), so
/// an initially built power plant counts at once; its creation under
/// construction did not (`becomingTeamMember`). A ShockWave challenge
/// map's AI base of plants otherwise read as unpowered at frame 0.
#[test]
fn an_initially_built_power_plant_counts_its_energy() {
    with_ai_game(
        vec![
            build_entry(b"Reactor", [200.0, 100.0, 0.0], true, 100),
            build_entry(b"Reactor", [100.0, 100.0, 0.0], true, 100),
        ],
        |list, ctx, computer| {
            assert_eq!(live_of_template(list, ctx, b"Reactor").len(), 2);
            let player = &ctx.players.players[computer];
            assert_eq!(player.energy_production, 16);
            assert_eq!(player.energy_consumption, 0);
        },
    );
}

#[test]
fn an_initially_built_entry_runs_the_script_it_attaches() {
    let mut entry = build_entry(b"TestRanger", [120.0, 130.0, 0.0], true, 100);
    entry.script = b"MarkBuilt".to_vec();
    let scripts = ScriptList {
        scripts: vec![flag_subroutine(b"MarkBuilt", b"EntryBuilt")],
        groups: Vec::new(),
    };
    with_ai_game_scripts(vec![entry], Some(scripts), |list, ctx, computer| {
        // `buildStructureNow` runs the attachment as the object it made,
        // after the entry's properties and upgrades are in place.
        assert_eq!(live_of_template(list, ctx, b"TestRanger").len(), 1);
        assert_eq!(
            ctx.players.players[computer].build_list[0].object_id,
            list.objects[0].id
        );
        let engine = list.scripts.as_ref().expect("the loaded script engine");
        assert_eq!(engine.flags, [(b"EntryBuilt".to_vec(), true)]);
    });
}

#[test]
fn a_missing_template_is_skipped_and_an_unbuilt_entry_only_gains_a_rebuild() {
    with_ai_game(
        vec![
            build_entry(b"Missing", [10.0, 10.0, 0.0], true, 100),
            build_entry(b"TestRanger", [120.0, 130.0, 0.0], false, 100),
        ],
        |list, ctx, computer| {
            assert!(list.objects.is_empty(), "nothing was made");
            let p = &ctx.players.players[computer];
            // The missing template never reaches the initially-built branch.
            assert_eq!(p.build_list[0].object_id, INVALID_ID);
            assert_eq!(p.build_list[0].num_rebuilds, 1);
            // The entry not initially built gains the rebuild its first
            // build consumes, and makes nothing now.
            assert_eq!(p.build_list[1].object_id, INVALID_ID);
            assert_eq!(p.build_list[1].num_rebuilds, 2);
            assert!(live_of_template(list, ctx, b"TestRanger").is_empty());
        },
    );
}
