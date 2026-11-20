// `AIUpdateInterface::privateEnter` and `JetAIUpdate::privateEnter`
// (reference/ea-AIUpdate.cpp:3767-3786,
// reference/ea-JetAIUpdate.cpp:2301-2366), the aircraft/airfield case of
// `ActionManager::canEnterObject` (already ported in
// `crates/logic/src/ai/guard.rs`), `AIUpdateInterface::privateGetHealed`
// (reference/ea-AIUpdate.cpp:3735-3747) and
// `AIUpdateInterface::privateMoveAwayFromUnit`
// (reference/ea-AIUpdate.cpp:3211-3270).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::{ai_enter, ai_move_away_from_unit, ai_move_to_position};
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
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
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Fighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object OtherFighter
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    NeedsRunway = No
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object Assault
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object HealPad
  KindOf = HEAL_PAD STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = HealContain ModuleTag_Contain
    TimeForFullHeal = 30
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
End
Object HurtAssaultTrooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 50
  End
  Behavior = AutoFindHealingUpdate ModuleTag_Heal
    ScanRate = 100
    ScanRange = 300
    NeverHeal = 0.85
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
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
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    // The test objects clear no shroud, and a human's unit may not enter
    // what is fogged for it (`isObjectShroudedForAction`): every player
    // sees the whole map.
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn parking_module(list: &ObjectList, airfield: usize) -> usize {
    list.objects[airfield]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
        .expect("a parking place")
}

/// The parking place's own update builds its spaces; no art gives it bones,
/// so they sit on the airfield's transform.
fn build_parking(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    airfield: usize,
    module: usize,
) {
    for _ in 0..8 {
        update_objects(list, ctx).unwrap();
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[module].state else {
            unreachable!("a parking place");
        };
        if state.got_info {
            return;
        }
    }
    panic!("the parking place never built its info");
}

fn ai_of(list: &ObjectList, object: usize, module: usize) -> AiState {
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.as_ref().clone(),
        _ => unreachable!("an AI module"),
    }
}

#[test]
fn an_aircraft_entering_an_airfield_lands_at_its_parking_place() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let airfield = spawn(list, ctx, b"Airfield", team, [205.0, 205.0, 0.0]);
        let parking = parking_module(list, airfield);
        build_parking(list, ctx, airfield, parking);
        let expected_space = {
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
            else {
                unreachable!("a parking place");
            };
            state.spaces[0].location
        };
        let fighter = spawn(list, ctx, b"Fighter", team, [105.0, 205.0, 100.0]);
        let module = pathfind::ai_module(list, fighter).unwrap();

        ai_enter(list, ctx, fighter, module, airfield, CommandSource::Player).unwrap();

        assert_eq!(list.objects[fighter].producer, list.objects[airfield].id);
        {
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
            else {
                unreachable!("a parking place");
            };
            assert_eq!(state.spaces[0].object_in_space, list.objects[fighter].id);
        }
        let state = ai_of(list, fighter, module);
        let AiStateId::ReturningForLanding(move_to) = &state.machine.as_ref().unwrap().state else {
            panic!("not returning for landing: {:?}", state.machine);
        };
        assert_eq!(move_to.goal_position, expected_space);
        assert_eq!(state.last_command_source, CommandSource::Player);
        assert!(!state.jet.as_ref().unwrap().use_special_return_loco);
    });
}

#[test]
fn an_airfield_with_no_free_space_refuses_the_aircraft_without_stopping() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let airfield = spawn(list, ctx, b"Airfield", team, [205.0, 205.0, 0.0]);
        let parking = parking_module(list, airfield);
        build_parking(list, ctx, airfield, parking);
        let fighter = spawn(list, ctx, b"Fighter", team, [105.0, 205.0, 100.0]);
        let module = pathfind::ai_module(list, fighter).unwrap();
        let other = spawn(list, ctx, b"OtherFighter", team, [205.0, 225.0, 0.0]);
        let other_id = list.objects[other].id;
        {
            let ModuleState::ParkingPlace(state) =
                &mut list.objects[airfield].modules[parking].state
            else {
                unreachable!("a parking place");
            };
            state.spaces[0].object_in_space = other_id;
        }
        let before = ai_of(list, fighter, module).machine.unwrap().state;

        ai_enter(list, ctx, fighter, module, airfield, CommandSource::Player).unwrap();

        let state = ai_of(list, fighter, module);
        assert_eq!(state.machine.unwrap().state, before);
        assert_eq!(list.objects[fighter].producer, INVALID_ID);
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert_eq!(state.spaces[0].object_in_space, list.objects[other].id);
    });
}

#[test]
fn a_hurt_assault_transport_infantry_enters_a_heal_pad() {
    with_game(|list, ctx, _human, computer| {
        let team = team(ctx, computer);
        let pad = spawn(list, ctx, b"HealPad", team, [205.0, 205.0, 0.0]);
        let soldier = spawn(list, ctx, b"HurtAssaultTrooper", team, [105.0, 205.0, 0.0]);
        let module = pathfind::ai_module(list, soldier).unwrap();

        for _ in 0..3 {
            let result = update_objects(list, ctx);
            assert!(result.is_ok(), "{result:?}");
        }

        let state = ai_of(list, soldier, module);
        let machine = state.machine.as_ref().unwrap();
        let AiStateId::Enter(enter) = &machine.state else {
            panic!("not entering: {:?}", machine.state);
        };
        assert_eq!(enter.goal, list.objects[pad].id);
        assert_eq!(enter.move_to.goal_position, [205.0, 205.0, 0.0]);
        assert_eq!(state.last_command_source, CommandSource::Ai);
    });
}

#[test]
fn an_assault_transport_moves_out_of_the_way_of_an_allys_path() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let mover = spawn(list, ctx, b"Trooper", team, [55.0, 205.0, 0.0]);
        let assault = spawn(list, ctx, b"Assault", team, [205.0, 205.0, 0.0]);
        let mover_module = pathfind::ai_module(list, mover).unwrap();
        let assault_module = pathfind::ai_module(list, assault).unwrap();

        // The mover's path runs along a row of cells, past the assault
        // transport.
        ai_move_to_position(
            list,
            ctx,
            mover,
            mover_module,
            [355.0, 205.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        for _ in 0..2 {
            let result = update_objects(list, ctx);
            assert!(result.is_ok(), "{result:?}");
        }
        assert!(ai_of(list, mover, mover_module).path.is_some());

        ai_move_away_from_unit(list, ctx, assault, assault_module, mover).unwrap();

        let state = ai_of(list, assault, assault_module);
        assert_eq!(state.move_out_of_way[0], list.objects[mover].id);
        let machine = state.machine.as_ref().unwrap();
        let temporary = machine.temporary.as_ref().expect("a temporary state");
        assert!(!temporary.is_move_to);
        assert_eq!(temporary.frame_end, ctx.frame + 300);
        assert!(temporary.move_to.waiting_for_path);
        assert!(state.path.is_some());
    });
}

/// `aiAttackPosition` runs `JetAIUpdate::aiDoCommand` like any other order
/// (`reference/ea-JetAIUpdate.cpp:2467-2482`): an attack-position order is
/// not a guard or a hunt, so it ends the interrupt-for-reload a guard set,
/// and a jet out of ammo after that attack idles rather than leaving its
/// guard to reload.
#[test]
fn an_attack_position_order_ends_a_jets_guard_reload_interrupt() {
    with_game(|list, ctx, human, _computer| {
        let team = team(ctx, human);
        let jet = spawn(list, ctx, b"Fighter", team, [105.0, 105.0, 0.0]);
        let module = list.objects[jet]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(state) = &mut list.objects[jet].modules[module].state else {
            unreachable!("an AI module");
        };
        let flags = state.jet.as_mut().expect("a jet");
        flags.allow_air_loco = true;
        flags.allow_interrupt_for_reload = true;
        iron_dunes_logic::ai::chase::ai_attack_position(
            list,
            ctx,
            jet,
            module,
            [150.0, 150.0, 0.0],
            -1,
            CommandSource::Player,
        )
        .unwrap();
        let jet_state = ai_of(list, jet, module).jet.expect("a jet");
        assert!(!jet_state.allow_interrupt_for_reload);
        assert!(!jet_state.has_pending_command);
        assert!(matches!(
            jet_state.most_recent_command,
            Some((
                iron_dunes_logic::module::AiCommand::AttackPosition { .. },
                CommandSource::Player
            ))
        ));
    });
}
