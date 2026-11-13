// `AIUpdateInterface::privateDock` has no aircraft branch: a jet takes the
// same `AI_DOCK` path as any mobile unit. `JetAIUpdate::aiDoCommand` only
// keeps commands for later while it takes off, lands, idles in the air or
// has no air locomotor yet. `AIDockState::onEnter` then ignores the dock as
// an obstacle and starts the base dock machine. `ai_dock` passes the
// command through the jet's `aiDoCommand` as `AiCommand::Dock`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::docking::ai_dock;
use iron_dunes_logic::ai::moving::ai_move_to_position_even_if_sleeping;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, DockStage, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

// A real repair depot's `RepairDockUpdate` is not a ported module state yet
// (only supply docks get `ModuleState::Dock`); the base `AIDockState` only
// needs a docked object's `DockUpdateInterface`, so these tests use the
// ported `SupplyCenterDockUpdate`. Repair docking remains an outside
// prerequisite, not something removing the jet branch can supply.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Taxi
  Surfaces = GROUND
  Speed = 30
  MinSpeed = 1
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinTurnSpeed = 0
  Appearance = FOUR_WHEELS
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
Object Jet
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Taxi
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ImmobileJet
  KindOf = IMMOBILE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Locomotor = SET_NORMAL Taxi
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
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
Object SupplyTruck
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 1000
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object ImmobileSupplyTruck
  KindOf = IMMOBILE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = SupplyTruckAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 1000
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
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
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
    iron_dunes_logic::upgrade::on_build_complete(list, depot, ctx).unwrap();
    depot
}

fn assert_entered_dock(list: &ObjectList, object: usize, depot: usize) {
    let state = ai(list, object);
    let machine = state.machine.as_ref().expect("a machine");
    let AiStateId::Dock(dock) = &machine.state else {
        panic!("not in the dock state: {:?}", machine.state);
    };
    assert_eq!(state.last_command_source, CommandSource::Player);
    // `AI_DOCK`'s `onEnter` ignores the dock, but the approach state clears
    // that again after it reserves an approach position, exactly as it does
    // for a ground unit. The goal is kept by the dock machine itself.
    assert_eq!(state.ignore_obstacle, INVALID_ID);
    assert_eq!(machine.goal_position, [150.0, 100.0, 0.0]);
    assert_eq!(dock.goal, id(list, depot));
    assert_eq!(dock.stage, DockStage::Approach);
}

#[test]
fn a_jet_enters_the_base_dock_state() {
    with_world(|list, ctx, team| {
        let jet = make(list, ctx, b"Jet", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, jet);
        ai_dock(list, ctx, jet, module, depot, CommandSource::Player).unwrap();
        assert_entered_dock(list, jet, depot);
    });
}

#[test]
fn a_busy_jet_leaves_its_move_before_docking() {
    with_world(|list, ctx, team| {
        let jet = make(list, ctx, b"Jet", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, jet);
        ai_move_to_position_even_if_sleeping(
            list,
            ctx,
            jet,
            module,
            [120.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert!(
            matches!(machine_state(list, jet), AiStateId::MoveTo(_)),
            "a move: {:?}",
            machine_state(list, jet)
        );
        ai_dock(list, ctx, jet, module, depot, CommandSource::Player).unwrap();
        assert_entered_dock(list, jet, depot);
    });
}

#[test]
fn a_dead_jet_does_not_dock() {
    with_world(|list, ctx, team| {
        let jet = make(list, ctx, b"Jet", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, jet);
        list.objects[jet].effectively_dead = true;
        let before = ai(list, jet).clone();
        ai_dock(list, ctx, jet, module, depot, CommandSource::Player).unwrap();
        assert_eq!(ai(list, jet), &before, "a dead jet stays unchanged");
        assert!(matches!(machine_state(list, jet), AiStateId::Idle));
    });
}

/// `JetAIUpdate::aiDoCommand` always stores the command
/// (`m_mostRecentCommand.store`, `JetAIUpdate.cpp:2412-2413`) before the
/// base `privateDock` returns for an immobile or disabled unit, so the jet
/// keeps the dock as its most recent command and does not dock.
fn assert_jet_kept_the_command_only(list: &ObjectList, jet: usize, depot: usize) {
    assert!(matches!(machine_state(list, jet), AiStateId::Idle));
    let kept = ai(list, jet)
        .jet
        .as_ref()
        .expect("a jet")
        .most_recent_command
        .clone();
    assert_eq!(
        kept,
        Some((
            iron_dunes_logic::module::AiCommand::Dock(list.objects[depot].id),
            CommandSource::Player
        ))
    );
}

#[test]
fn an_immobile_jet_does_not_dock() {
    with_world(|list, ctx, team| {
        let jet = make(list, ctx, b"ImmobileJet", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, jet);
        ai_dock(list, ctx, jet, module, depot, CommandSource::Player).unwrap();
        assert_jet_kept_the_command_only(list, jet, depot);
    });
}

#[test]
fn a_disabled_jet_does_not_dock() {
    with_world(|list, ctx, team| {
        let jet = make(list, ctx, b"Jet", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, jet);
        list.objects[jet].disabled_mask = 1;
        ai_dock(list, ctx, jet, module, depot, CommandSource::Player).unwrap();
        assert_jet_kept_the_command_only(list, jet, depot);
    });
}

#[test]
fn a_player_dock_is_still_a_supply_trucks_preferred_dock() {
    with_world(|list, ctx, team| {
        let truck = make(list, ctx, b"SupplyTruck", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, truck);
        assert!(ai(list, truck).supply_truck.is_some());
        ai_dock(list, ctx, truck, module, depot, CommandSource::Player).unwrap();
        assert_eq!(ai(list, truck).preferred_dock, id(list, depot));
        assert_entered_dock(list, truck, depot);
    });
}

#[test]
fn a_disabled_supply_truck_still_remembers_the_players_dock() {
    with_world(|list, ctx, team| {
        let truck = make(list, ctx, b"SupplyTruck", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, truck);
        list.objects[truck].disabled_mask = 1;
        let mut expected = ai(list, truck).clone();
        expected.preferred_dock = id(list, depot);
        ai_dock(list, ctx, truck, module, depot, CommandSource::Player).unwrap();
        assert_eq!(
            ai(list, truck),
            &expected,
            "a disabled truck only remembers the dock"
        );
        assert!(matches!(machine_state(list, truck), AiStateId::Idle));
    });
}

#[test]
fn an_immobile_supply_truck_still_remembers_the_players_dock() {
    with_world(|list, ctx, team| {
        let truck = make(list, ctx, b"ImmobileSupplyTruck", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, truck);
        let mut expected = ai(list, truck).clone();
        expected.preferred_dock = id(list, depot);
        ai_dock(list, ctx, truck, module, depot, CommandSource::Player).unwrap();
        assert_eq!(
            ai(list, truck),
            &expected,
            "an immobile truck only remembers the dock"
        );
        assert!(matches!(machine_state(list, truck), AiStateId::Idle));
    });
}

#[test]
fn a_ground_unit_still_enters_the_base_dock_state() {
    with_world(|list, ctx, team| {
        let unit = make(list, ctx, b"GroundUnit", [100.0, 100.0, 0.0], team);
        let depot = make_depot(list, ctx, team);
        let module = ai_module(list, unit);
        ai_dock(list, ctx, unit, module, depot, CommandSource::Player).unwrap();
        assert_entered_dock(list, unit, depot);
    });
}
