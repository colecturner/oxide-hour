//! `Object::doCommandButtonAtPosition`'s `DOZER_CONSTRUCT` branch:
//! `BuildAssistant::buildObjectNow` gives a dozer the construct task and
//! instantiates for every other constructor, leaving the starting
//! under-construction status for the dozer (or a matching AI build-list
//! entry) to clear. Object.cpp; BuildAssistant.cpp; AIPlayer.cpp.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_position;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, DozerIdle, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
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
AIData
  StructureSeconds = 10
  Wealthy = 100000
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object SmallStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 10
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Builder
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BuilderSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Dozer
  KindOf = DOZER VEHICLE
  CommandSet = DozerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    RepairHealthPercentPerSecond = 30
    BoredTime = 100000
    BoredRange = 1000
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
CommandButton Command_ConstructSmall
  Command = DOZER_CONSTRUCT
  Object = SmallStructure
End
CommandButton Command_ConstructNothing
  Command = DOZER_CONSTRUCT
End
CommandSet BuilderSet
  1 = Command_ConstructSmall
  2 = Command_ConstructNothing
End
CommandSet DozerSet
  1 = Command_ConstructSmall
  2 = Command_ConstructNothing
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let computer_team = players.players[computer]
        .default_team
        .expect("the computer's team");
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, computer_team);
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

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

/// `Object::getControllingPlayer`: the source of the team's prototype.
fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}

fn dozer_state(list: &ObjectList, object: usize) -> &DozerIdle {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state.dozer.as_ref().expect("a dozer's primary machine")
}

fn make_at(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    button: usize,
    pos: [f32; 3],
    command_source: CommandSource,
) {
    do_command_button_at_position(list, ctx, source, button, pos, command_source).unwrap();
}

/// The one structure of the button's template in the world, other than the
/// source object itself.
fn made_structure(list: &ObjectList, ctx: &NewObjectContext<'_>, source: usize) -> Option<usize> {
    let template = ctx.things.find_index(b"SmallStructure")?;
    (0..list.objects.len()).find(|&i| i != source && list.objects[i].template == template)
}

#[test]
fn a_worker_whose_build_target_is_gone_moves_to_where_it_stands() {
    with_game(|list, ctx, team| {
        let worker = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, worker);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.frame = 1;

        make_at(
            list,
            ctx,
            worker,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        );
        let target = made_structure(list, ctx, worker).expect("the structure");
        assert!(
            dozer_state(list, worker).build_task.is_some(),
            "the worker takes the construct task"
        );

        // Let the worker enter its move-to state; `privateMoveToPosition`
        // only uses the temporary state when the unit is not idle.
        for frame in 2..6 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
        }
        let module = list.objects[worker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        assert!(!state.is_idle(), "the worker is moving to the structure");

        // `DozerActionPickActionPosState::update` finds the target gone and
        // calls `cancelTask`: `WorkerAIUpdate::internalCancelTask` issues
        // `aiMoveToPosition(getPosition(), CMD_FROM_AI)` before the primary
        // machine resets to idle (`ea-DozerAIUpdate.cpp:175-185`,
        // `ea-WorkerAIUpdate.cpp:774-801`).
        destroy_object(list, ctx, target).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(list.objects[target].id).is_none());

        ctx.frame = 6;
        update_objects(list, ctx).unwrap();
        if dozer_state(list, worker).build_task.is_some() {
            ctx.frame = 7;
            update_objects(list, ctx).unwrap();
        }

        assert!(
            dozer_state(list, worker).build_task.is_none(),
            "the missing target cancels the task"
        );
        let ModuleState::Ai(state) = &list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        let temporary = state
            .machine
            .as_ref()
            .and_then(|machine| machine.temporary.as_ref())
            .expect("the worker gets a temporary move-to");
        assert!(temporary.is_move_to);
        assert!(!temporary.busy);
    });
}

#[test]
fn a_worker_acting_as_a_supply_truck_leaves_that_state_when_told_to_build() {
    with_game(|list, ctx, team| {
        let worker = spawn(list, ctx, b"Dozer", team, [500.0, 500.0, 0.0]);
        partition::update(list, ctx).unwrap();
        new_map(list, ctx).unwrap();
        let owner = controlling_player(list, ctx, worker);
        ctx.players.players[owner].money = 1_000;
        ctx.players.players[owner].energy_production = 1;
        ctx.frame = 1;
        let module = list.objects[worker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &mut list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        state.worker_as_supply_truck = true;

        // `WorkerAIUpdate::construct` calls `exitingSupplyTruckState` as soon
        // as the structure is made, before `newTask`, so the worker is a
        // dozer again without waiting for its worker machine's update
        // (`ea-WorkerAIUpdate.cpp` construct, :464-478).
        make_at(
            list,
            ctx,
            worker,
            button(ctx, b"Command_ConstructSmall"),
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        );
        assert!(made_structure(list, ctx, worker).is_some());
        let ModuleState::Ai(state) = &list.objects[worker].modules[module].state else {
            unreachable!("an AI module")
        };
        assert!(
            !state.worker_as_supply_truck,
            "the worker acts as a dozer at once"
        );
        assert!(dozer_state(list, worker).build_task.is_some());
        // The idle's sleep-offset draw comes right after the structure is
        // made, before `newTask` searches for a build position, so it takes
        // the value that order gives (18 when it was drawn after the search).
        let machine = state.machine.as_ref().expect("an AI machine");
        assert_eq!(machine.idle_initial_sleep_offset, 8);
    });
}
