//! `~AIUpdateInterface` halts the AI machine, so a deleted unit's
//! current state does not exit, but deleting its `AIDockState` halts the
//! dock machine, and `AIDockMachine::halt` calls `cancelDock`
//! (`reference/ea-AIUpdate.cpp:640-661`; `AIStates.cpp:6030-6036` and
//! `AIDock.cpp:70-86` in the EA checkout). In 366648, GLA worker 388 died
//! waiting at supply dock 214's first approach position, and its slow
//! death removed it before its AI saw the death. Retail freed the place;
//! the port made the deleted worker the dock's active docker, so worker
//! 4127 behind it never got clearance and did not ask for its path at
//! frame 9998.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::docking::ai_dock;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::destroy::{destroy_object, process_destroy_list};
use oxide_hour_logic::dock::Dock;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, DockStage, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
End
Object SupplyDepot
  KindOf = STRUCTURE IMMOBILE
  Behavior = SupplyCenterDockUpdate ModuleTag_Dock
    NumberApproachPositions = 2
    AllowsPassthrough = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20.0
End
Object GroundUnit
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
    for (name, human) in [("", false), ("Human", true)] {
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
    assert_eq!(
        players
            .players
            .iter()
            .position(|p| p.player_type == PlayerType::Human),
        Some(1),
        "player 1"
    );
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
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = oxide_hour_logic::terrain::Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team.expect("a team");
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
    f(&mut list, &mut ctx, team);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn machine_state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai(list, object).machine.as_ref().expect("a machine").state
}

fn id(list: &ObjectList, object: usize) -> ObjectId {
    list.objects[object].id
}

fn make(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template_name: &[u8],
    at: [f32; 3],
    team: usize,
) -> usize {
    let made = new_object(list, ctx, template(ctx, template_name), Some(team), 0).unwrap();
    set_position(list, ctx, made, at).unwrap();
    made
}

fn make_depot(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let depot = make(list, ctx, b"SupplyDepot", [150.0, 100.0, 0.0], team);
    oxide_hour_logic::upgrade::on_build_complete(list, depot, ctx).unwrap();
    depot
}

fn dock(list: &ObjectList, depot: usize) -> &Dock {
    list.objects[depot]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Dock(d) => Some(&**d),
            _ => None,
        })
        .expect("a dock")
}

fn dock_mut(list: &mut ObjectList, depot: usize) -> &mut Dock {
    list.objects[depot]
        .modules
        .iter_mut()
        .find_map(|m| match &mut m.state {
            ModuleState::Dock(d) => Some(&mut **d),
            _ => None,
        })
        .expect("a dock")
}

fn start_docking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    docker: usize,
    depot: usize,
) {
    let module = ai_module(list, docker);
    ai_dock(list, ctx, docker, module, depot, CommandSource::Player).unwrap();
    let AiStateId::Dock(state) = machine_state(list, docker) else {
        panic!("not docking: {:?}", machine_state(list, docker));
    };
    assert_eq!(state.stage, DockStage::Approach);
}

#[test]
fn deleting_a_docking_unit_gives_up_its_dock() {
    with_world(|list, ctx, team| {
        let unit = make(list, ctx, b"GroundUnit", [100.0, 100.0, 0.0], team);
        let next = make(list, ctx, b"GroundUnit", [100.0, 140.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        start_docking(list, ctx, unit, depot);
        start_docking(list, ctx, next, depot);
        let (unit_id, next_id) = (id(list, unit), id(list, next));
        assert_eq!(
            dock(list, depot).approach_position_owners,
            [unit_id, next_id]
        );
        // The first has reached its place and been let in, as dock 214 let
        // in worker 388.
        let d = dock_mut(list, depot);
        d.approach_position_reached[0] = true;
        d.active_docker = unit_id;

        // Removed without another AI update, as its slow death removed 388.
        list.objects[unit].effectively_dead = true;
        destroy_object(list, ctx, unit).unwrap();
        process_destroy_list(list, ctx).unwrap();

        let d = dock(list, depot);
        assert_eq!(d.approach_position_owners, [INVALID_ID, next_id]);
        assert_eq!(d.approach_position_reached, [false, false]);
        assert_eq!(d.active_docker, INVALID_ID, "the next docker can be let in");
        assert!(!d.docker_inside);
    });
}

#[test]
fn deleting_a_unit_that_is_not_docking_leaves_the_dock_alone() {
    with_world(|list, ctx, team| {
        let docker = make(list, ctx, b"GroundUnit", [100.0, 100.0, 0.0], team);
        let other = make(list, ctx, b"GroundUnit", [100.0, 140.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        start_docking(list, ctx, docker, depot);
        let docker_id: ObjectId = id(list, docker);
        let idle: &AiState = ai(list, other);
        assert!(matches!(
            idle.machine.as_ref().map(|m| &m.state),
            Some(AiStateId::Idle)
        ));
        destroy_object(list, ctx, other).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(
            dock(list, depot).approach_position_owners,
            [docker_id, INVALID_ID]
        );
    });
}
