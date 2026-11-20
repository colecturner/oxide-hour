// `AISkirmishPlayer::buildSpecificAIBuilding` and its `processBaseBuilding`
// build-list choice, through the real map build list, INI templates and
// object lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::skirmish_build::{
    build_specific_ai_building, process_skirmish_base_building,
};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
  Poor = 2000
  Wealthy = 100000
  StructuresPoorRate = 2.0
  StructuresWealthyRate = 2.0
  SupplyCenterSafeRadius = 100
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
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 50
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PowerPlant
  KindOf = STRUCTURE IMMOBILE FS_POWER
  BuildCost = 50
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Factory
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  BuildCost = 100
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:20 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EnemyTower
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Hole
  KindOf = STRUCTURE IMMOBILE REBUILD_HOLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Dozer
    WorkerRespawnDelay = 100000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Dozer
  KindOf = DOZER VEHICLE
  BuildCost = 100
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
CommandButton Command_Barracks
  Command = DOZER_CONSTRUCT
  Object = Barracks
End
CommandButton Command_PowerPlant
  Command = DOZER_CONSTRUCT
  Object = PowerPlant
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandSet DozerSet
  1 = Command_Barracks
  2 = Command_PowerPlant
End
CommandSet FactorySet
  1 = Command_Dozer
End
";

fn entry(
    name: &[u8],
    location: [f32; 3],
    automatically_build: bool,
    priority_build: bool,
    num_rebuilds: i32,
) -> BuildListInfo {
    BuildListInfo {
        building_name: b"AiBuilding".to_vec(),
        template_name: name.to_vec(),
        location,
        angle: 0.0,
        is_initially_built: false,
        num_rebuilds,
        automatically_build,
        priority_build,
        health: 100,
        ..BuildListInfo::default()
    }
}

/// A three-player game (neutral, a human, a computer) with the computer's
/// build list and flat ground at raw height 16 (ground 10). The computer is
/// a skirmish AI unless `skirmish` is false.
fn with_skirmish_game<F>(build_list: Vec<BuildListInfo>, skirmish: bool, f: F)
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
        force_skirmish_ai: skirmish,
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
    f(&mut list, &mut ctx, computer);
}

fn object_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

fn live_of_template(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    let template = ctx.things.find_index(name).unwrap();
    (0..list.objects.len())
        .filter(|&o| list.is_live(o) && list.objects[o].template == template)
        .collect()
}

fn ready_and_process(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
) -> std::io::Result<()> {
    ctx.players.players[player]
        .ai
        .as_mut()
        .expect("a computer player")
        .ready_to_build_structure = true;
    process_skirmish_base_building(list, ctx, player)
}

#[test]
fn build_specific_marks_the_first_unbuilt_matching_entry_and_resets_the_delay() {
    with_skirmish_game(
        vec![
            entry(b"Barracks", [10.0, 10.0, 0.0], true, false, 1),
            entry(b"Barracks", [20.0, 10.0, 0.0], true, true, 1),
            entry(b"Barracks", [30.0, 10.0, 0.0], true, false, 1),
            entry(b"Barracks", [40.0, 10.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let built = object_at(list, ctx, b"Barracks", team, [10.0, 10.0, 10.0]);
            ctx.players.players[computer].build_list[0].object_id = list.objects[built].id;
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .build_delay = 777;

            build_specific_ai_building(list, ctx, computer, b"Barracks").unwrap();
            let info = &ctx.players.players[computer].build_list;
            assert!(!info[0].priority_build);
            assert!(info[1].priority_build);
            assert!(info[2].priority_build);
            assert!(!info[3].priority_build);
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .build_delay,
                0
            );

            // The already marked entries are skipped, the next unbuilt one
            // is marked, and the delay restarts again.
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .build_delay = 88;
            build_specific_ai_building(list, ctx, computer, b"Barracks").unwrap();
            assert!(ctx.players.players[computer].build_list[1].priority_build);
            assert!(ctx.players.players[computer].build_list[3].priority_build);
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .build_delay,
                0
            );

            // An unknown name leaves every entry and the delay alone.
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .build_delay = 55;
            build_specific_ai_building(list, ctx, computer, b"NotAnObject").unwrap();
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .build_delay,
                55
            );
            assert!(
                ctx.players.players[computer]
                    .build_list
                    .iter()
                    .filter(|info| info.priority_build)
                    .count()
                    == 3
            );
        },
    );
}

#[test]
fn build_specific_does_nothing_for_a_campaign_ai() {
    with_skirmish_game(
        vec![entry(b"Barracks", [10.0, 10.0, 0.0], true, false, 1)],
        false,
        |list, ctx, computer| {
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .build_delay = 77;
            build_specific_ai_building(list, ctx, computer, b"Barracks").unwrap();
            assert!(!ctx.players.players[computer].build_list[0].priority_build);
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .build_delay,
                77
            );
        },
    );
}

#[test]
fn a_priority_entry_with_no_rebuilds_or_automatic_build_is_built_once() {
    with_skirmish_game(
        vec![entry(b"Barracks", [100.0, 100.0, 0.0], false, true, 0)],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"Barracks").len(), 1);
            let info = &ctx.players.players[computer].build_list[0];
            assert_eq!(info.num_rebuilds, 0);
            assert_ne!(info.object_id, INVALID_ID);
            assert!(info.under_construction);
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            assert!(!ai.ready_to_build_structure);
            // 10 seconds, divided by the poor rate because the cost left
            // the player below `Poor`.
            assert_eq!(ai.structure_timer, 150);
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
                .expect("the dozer was given the structure");
            assert_eq!(task.target, info.object_id);

            // A second pass finds the entry built and adds nothing.
            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"Barracks").len(), 1);
        },
    );
}

#[test]
fn an_under_powered_player_forces_an_automatic_power_plant() {
    with_skirmish_game(
        vec![
            entry(b"Barracks", [100.0, 100.0, 0.0], true, false, 1),
            entry(b"PowerPlant", [200.0, 100.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 0;
            ctx.players.players[computer].energy_consumption = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"PowerPlant").len(), 1);
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
        },
    );
}

#[test]
fn a_different_power_plan_overrides_a_priority_entry() {
    with_skirmish_game(
        vec![
            entry(b"Barracks", [100.0, 100.0, 0.0], false, true, 0),
            entry(b"PowerPlant", [200.0, 100.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            ctx.players.players[computer].energy_consumption = 0;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"PowerPlant").len(), 1);
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
        },
    );
}

#[test]
fn an_unsafe_location_skips_priority_and_ordinary_entries() {
    with_skirmish_game(
        vec![
            entry(b"Barracks", [100.0, 100.0, 0.0], false, true, 0),
            entry(b"Barracks", [100.0, 100.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            let human = ctx
                .players
                .players
                .iter()
                .position(|p| p.player_type == PlayerType::Human)
                .unwrap();
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            let enemy_team = ctx.players.players[human].default_team;
            let _enemy = object_at(list, ctx, b"EnemyTower", enemy_team, [100.0, 100.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer]
                .relations
                .insert(human, Relationship::Enemies);
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
        },
    );
}

#[test]
fn a_missing_dozer_while_under_powered_queues_exactly_one() {
    with_skirmish_game(
        vec![
            entry(b"Factory", [100.0, 100.0, 0.0], true, false, 1),
            entry(b"Barracks", [200.0, 100.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let factory = object_at(list, ctx, b"Factory", team, [100.0, 100.0, 10.0]);
            list.objects[factory].command_set_override = b"FactorySet".to_vec();
            ctx.players.players[computer].build_list[0].object_id = list.objects[factory].id;
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 0;
            ctx.players.players[computer].energy_consumption = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
            let queue = &ctx.players.players[computer]
                .ai
                .as_ref()
                .unwrap()
                .team_build_queue;
            assert_eq!(queue.len(), 1);
            assert_eq!(queue[0].work_orders.len(), 1);
            assert_eq!(
                queue[0].work_orders[0].thing,
                ctx.things.find_index(b"Dozer").unwrap()
            );

            // `findDozer` and the under-powered retry both queue, but the
            // queued dozer makes the second call a no-op.
            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .team_build_queue
                    .len(),
                1
            );
        },
    );
}

#[test]
fn one_frame_builds_at_most_one_entry_and_updates_the_structure_timer() {
    // Priority entries: `canMakeUnit(dozer, bldgPlan)` is asked about the
    // plan chosen so far (retail 0x76ba2d), so with none chosen an ordinary
    // entry is never taken.
    with_skirmish_game(
        vec![
            entry(b"Barracks", [100.0, 100.0, 0.0], true, true, 1),
            entry(b"Barracks", [200.0, 200.0, 0.0], true, false, 1),
        ],
        true,
        |list, ctx, computer| {
            // The entry is a priority build because `AISkirmishPlayer`'s
            // selection asks `canMakeUnit(dozer, bldgPlan)` with the plan
            // chosen so far: `bldgPlan` is NULL until a priority entry is
            // chosen, and `canMakeUnit` returns CANMAKE_NO_PREREQ for a NULL
            // template (`ea-AISkirmishPlayer.cpp:224`,
            // `ea-BuildAssistant.cpp:1307-1308`), so retail takes an
            // ordinary entry only after one.
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();
            ctx.players.players[computer]
                .ai
                .as_mut()
                .unwrap()
                .ready_to_build_structure = true;

            // The real frame path: `update_objects` reaches the skirmish
            // AI's base building.
            update_objects(list, ctx).unwrap();
            assert_eq!(live_of_template(list, ctx, b"Barracks").len(), 1);
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            assert!(!ai.ready_to_build_structure);
            assert_eq!(ai.structure_timer, 150);
            // Only one of the two entries was started.
            let built_entries = ctx.players.players[computer]
                .build_list
                .iter()
                .filter(|info| list.find(info.object_id).is_some())
                .count();
            assert_eq!(built_entries, 1);
        },
    );
}

// `AISkirmishPlayer::doBaseBuilding` (retail 0x76d170) caps the running
// structure timer at 3 seconds (0x76d19f-0x76d1a4); `AIPlayer`'s does not.
// e3-stealth-garrison-ffa3's player 4 rebuilt at 11815, not 11874.
#[test]
fn a_skirmish_ai_caps_its_structure_timer_at_three_seconds() {
    for (skirmish, expected) in [(true, 90), (false, 149)] {
        with_skirmish_game(vec![], skirmish, |list, ctx, computer| {
            let ai = ctx.players.players[computer].ai.as_mut().unwrap();
            ai.ready_to_build_structure = false;
            ai.structure_timer = 150;
            update_objects(list, ctx).unwrap();
            let ai = ctx.players.players[computer].ai.as_ref().unwrap();
            assert_eq!(ai.structure_timer, expected, "skirmish {skirmish}");
            assert!(!ai.ready_to_build_structure);
        });
    }
}

#[test]
fn a_destroyed_entry_waits_out_the_rebuild_delay() {
    // A priority entry, for the reason above.
    with_skirmish_game(
        vec![entry(b"Barracks", [100.0, 100.0, 0.0], true, true, 1)],
        true,
        |list, ctx, computer| {
            // The entry is a priority build because `AISkirmishPlayer`'s
            // selection asks `canMakeUnit(dozer, bldgPlan)` with the plan
            // chosen so far: `bldgPlan` is NULL until a priority entry is
            // chosen, and `canMakeUnit` returns CANMAKE_NO_PREREQ for a NULL
            // template (`ea-AISkirmishPlayer.cpp:224`,
            // `ea-BuildAssistant.cpp:1307-1308`), so retail takes an
            // ordinary entry only after one.
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            // An old object id that no longer resolves: `AIData`'s default
            // rebuild delay is ten seconds.
            ctx.players.players[computer].build_list[0].object_id = 12_345;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
            let info = &ctx.players.players[computer].build_list[0];
            assert_eq!(info.object_id, INVALID_ID);
            assert_eq!(info.object_timestamp, 1);

            // `objectTimestamp + 10 * 30 > frame` still holds at frame 300.
            ctx.frame = 300;
            ready_and_process(list, ctx, computer).unwrap();
            assert!(live_of_template(list, ctx, b"Barracks").is_empty());
            assert_eq!(
                ctx.players.players[computer].build_list[0].object_timestamp,
                1
            );

            ctx.frame = 301;
            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"Barracks").len(), 1);
            assert_eq!(
                ctx.players.players[computer].build_list[0].object_timestamp,
                302
            );
        },
    );
}

#[test]
fn a_destroyed_priority_entry_adopts_its_hole_and_is_still_selected() {
    with_skirmish_game(
        vec![entry(b"Barracks", [100.0, 100.0, 0.0], false, true, 0)],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            let hole = object_at(list, ctx, b"Hole", team, [50.0, 50.0, 10.0]);
            let prior = 12_345;
            let module = list.objects[hole]
                .modules
                .iter()
                .position(|m| matches!(m.state, ModuleState::RebuildHole(_)))
                .expect("the hole's behavior");
            let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state
            else {
                unreachable!("a rebuild hole");
            };
            state.spawner_id = prior;
            ctx.players.players[computer].build_list[0].object_id = prior;
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            // The old building is gone, but its hole is adopted. The
            // pre-hole-scan `bldg` stays null, so the priority entry is
            // selected in the same pass and overwrites the hole id with
            // the reconstruction.
            ready_and_process(list, ctx, computer).unwrap();
            let barracks = live_of_template(list, ctx, b"Barracks");
            assert_eq!(barracks.len(), 1);
            assert_eq!(
                ctx.players.players[computer].build_list[0].object_id,
                list.objects[barracks[0]].id
            );
            assert_ne!(
                ctx.players.players[computer].build_list[0].object_id,
                list.objects[hole].id
            );
        },
    );
}

#[test]
fn a_built_entry_is_not_rebuilt() {
    with_skirmish_game(
        vec![entry(b"Barracks", [100.0, 100.0, 0.0], true, false, 1)],
        true,
        |list, ctx, computer| {
            let team = ctx.players.players[computer].default_team;
            let _dozer = object_at(list, ctx, b"Dozer", team, [300.0, 300.0, 10.0]);
            let built = object_at(list, ctx, b"Barracks", team, [100.0, 100.0, 10.0]);
            ctx.players.players[computer].build_list[0].object_id = list.objects[built].id;
            ctx.players.players[computer].money = 1_000;
            ctx.players.players[computer].energy_production = 10;
            oxide_hour_logic::partition::update(list, ctx).unwrap();

            ready_and_process(list, ctx, computer).unwrap();
            assert_eq!(live_of_template(list, ctx, b"Barracks").len(), 1);
            assert_eq!(
                ctx.players.players[computer].build_list[0].object_id,
                list.objects[built].id
            );
            assert!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .unwrap()
                    .ready_to_build_structure
            );
        },
    );
}
