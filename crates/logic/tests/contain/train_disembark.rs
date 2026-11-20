// `RailroadBehavior::disembark`: a train stopped at a station orders every
// car's riders out through their AI, then its trailer's, before clearing
// its own `disembark` flag. The reference is RailroadGuideAIUpdate.cpp's
// station branch and `disembark`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::railroad::{ConductorState, Railroad};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::{Phase, UpdateRef};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
Object TrainRider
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
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TrainLocomotive
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    InitialPayload = TrainRider 1
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = Yes
    WaitAtStationTime = 100
    SpeedMax = 20.0
    Acceleration = 0.5
    Braking = 0.5
    Friction = 0.5
  End
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TrainCarriage
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    InitialPayload = TrainRider 1
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = No
    WaitAtStationTime = 100
    SpeedMax = 20.0
    Acceleration = 0.5
    Braking = 0.5
    Friction = 0.5
  End
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmptyTrainLocomotive
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = Yes
    WaitAtStationTime = 100
    SpeedMax = 20.0
    Acceleration = 0.5
    Braking = 0.5
    Friction = 0.5
  End
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmptyTrainCarriage
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
  End
  Behavior = RailroadBehavior ModuleTag_Railroad
    IsLocomotive = No
    WaitAtStationTime = 100
    SpeedMax = 20.0
    Acceleration = 0.5
    Braking = 0.5
    Friction = 0.5
  End
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let team = players.players[human].default_team.expect("a team");
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, name: &[u8], location: [f32; 3], links: Vec<usize>| Waypoint {
        id,
        name: name.to_vec(),
        location,
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    // A disembark point at 300, the end of the line at 500.
    let waypoints = [
        waypoint(1, b"Disembark", [300.0, 200.0, 0.0], vec![1]),
        waypoint(2, b"StationEnd", [500.0, 200.0, 0.0], Vec::new()),
    ];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    f(&mut list, &mut ctx, team);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = template(ctx, name);
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn railroad_state(list: &mut ObjectList, object: usize) -> &mut Railroad {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Railroad(_)))
        .expect("a RailroadBehavior");
    match &mut list.objects[object].modules[module].state {
        ModuleState::Railroad(r) => r,
        _ => unreachable!("a RailroadBehavior"),
    }
}

fn transport_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a TransportContain")
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    match &list.objects[object].modules[transport_module(list, object)].state {
        ModuleState::Transport(contain) => contain.contained.clone(),
        _ => unreachable!("a TransportContain"),
    }
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn exit_goal(list: &ObjectList, object: usize) -> Option<oxide_hour_logic::object::ObjectId> {
    match ai_state(list, object).machine.as_ref()?.state {
        AiStateId::Exit { goal } => Some(goal),
        _ => None,
    }
}

/// Holds the riders' AI updates off the frame the train disembarks, so the
/// exit order can be observed before the update that carries it out.
fn sleep_ai(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, frames: u32) {
    let module = list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let phase = match list.objects[object].modules[module]
        .update
        .as_ref()
        .expect("an AI update module")
        .phase()
    {
        0 => Phase::Initial,
        1 => Phase::Physics,
        2 => Phase::Normal,
        _ => Phase::Final,
    };
    list.sleepy_updates.set_wake_frame(
        &mut list.objects,
        UpdateRef { object, module },
        ctx.frame,
        frames,
        phase,
    );
}

/// Couples a locomotive and one carriage before the first update, while
/// neither has loaded the track, and keeps the railroad from making or
/// adopting a carriage on its own.
fn couple(list: &mut ObjectList, locomotive: usize, carriage: usize) {
    let carriage_id = list.objects[carriage].id;
    {
        let r = railroad_state(list, locomotive);
        r.track_data_loaded = true;
        r.carriages_created = true;
        r.trailer_id = carriage_id;
        r.waiting_in_wings = false;
        r.end_of_line = false;
        r.is_lead_carriage = true;
    }
    {
        let r = railroad_state(list, carriage);
        r.trailer_id = INVALID_ID;
        r.waiting_in_wings = false;
        r.end_of_line = false;
    }
}

/// Three frames with no track loaded, so each `TransportContain` has made
/// and updated its `InitialPayload`.
fn load_payloads(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    for _ in 0..3 {
        update_objects(list, ctx).unwrap();
    }
}

/// Puts the train just past a `Disembark` waypoint, rolling slowly enough
/// that the next two updates sniff the point, set `disembark`, brake to a
/// stop and order the riders out. The first update also builds the real
/// track from the terrain waypoints.
fn approach_disembark(list: &mut ObjectList, locomotive: usize, carriage: usize) {
    let carriage_id = list.objects[carriage].id;
    let r = railroad_state(list, locomotive);
    r.track_data_loaded = false;
    r.carriages_created = true;
    r.trailer_id = carriage_id;
    r.conductor_state = ConductorState::Accelerate;
    r.conductor.speed = 0.0;
    r.conductor.direction = 1.0;
    // The locomotive's own place is two radii behind its conductor hitch;
    // a little past the first point, where `FindPosByPathDistance` has a
    // segment to interpolate rather than the origin.
    r.conductor.track_distance = 30.0;
    r.waiting_in_wings = false;
    r.end_of_line = false;
    r.is_lead_carriage = true;
    r.disembark = false;
}

fn settle(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    locomotive: usize,
    carriage: usize,
) {
    for _ in 0..30 {
        update_objects(list, ctx).unwrap();
        if contained(list, locomotive).is_empty() && contained(list, carriage).is_empty() {
            return;
        }
    }
    panic!("the riders left both cars");
}

#[test]
fn a_two_car_train_orders_each_cars_rider_out_then_clears_disembark() {
    with_game(|list, ctx, team| {
        let locomotive = spawn(list, ctx, b"TrainLocomotive", team, [300.0, 200.0, 0.0]);
        let carriage = spawn(list, ctx, b"TrainCarriage", team, [280.0, 200.0, 0.0]);
        couple(list, locomotive, carriage);
        load_payloads(list, ctx);

        let locomotive_riders = contained(list, locomotive);
        let carriage_riders = contained(list, carriage);
        assert_eq!(locomotive_riders.len(), 1);
        assert_eq!(carriage_riders.len(), 1);
        for &rider in locomotive_riders.iter().chain(&carriage_riders) {
            sleep_ai(list, ctx, rider, 5);
        }

        approach_disembark(list, locomotive, carriage);
        update_objects(list, ctx).expect("the train sniffs the disembark point");
        assert!(
            railroad_state(list, locomotive).disembark,
            "the disembark point sets the flag"
        );
        assert_eq!(exit_goal(list, locomotive_riders[0]), None);
        update_objects(list, ctx).expect("the train disembarks its riders");

        for (rider, car) in locomotive_riders
            .iter()
            .map(|&r| (r, locomotive))
            .chain(carriage_riders.iter().map(|&r| (r, carriage)))
        {
            assert_eq!(
                exit_goal(list, rider),
                Some(list.objects[car].id),
                "the rider is told to leave its own car"
            );
            assert_eq!(
                ai_state(list, rider).last_command_source,
                CommandSource::Ai,
                "CMD_FROM_AI"
            );
            assert_eq!(
                list.objects[rider].contained_by,
                Some(car),
                "the order does not remove the rider synchronously"
            );
            assert!(list.is_live(rider));
        }
        assert!(
            !railroad_state(list, locomotive).disembark,
            "the train clears its flag after the whole chain was ordered out"
        );
        let carriage_id = list.objects[carriage].id;
        assert_eq!(
            railroad_state(list, locomotive).trailer_id,
            carriage_id,
            "the trailer is still coupled"
        );

        settle(list, ctx, locomotive, carriage);
        for rider in locomotive_riders.into_iter().chain(carriage_riders) {
            assert_eq!(list.objects[rider].contained_by, None);
        }
        assert_eq!(
            railroad_state(list, locomotive).trailer_id,
            carriage_id,
            "the locomotive and trailer stay coupled after the riders leave"
        );
        assert_eq!(railroad_state(list, carriage).trailer_id, INVALID_ID);
        assert!(list.find(list.objects[locomotive].id).is_some());
        assert!(list.find(list.objects[carriage].id).is_some());
    });
}

#[test]
fn an_empty_train_at_the_station_clears_disembark_without_touching_anything() {
    with_game(|list, ctx, team| {
        let locomotive = spawn(
            list,
            ctx,
            b"EmptyTrainLocomotive",
            team,
            [300.0, 200.0, 0.0],
        );
        let carriage = spawn(list, ctx, b"EmptyTrainCarriage", team, [280.0, 200.0, 0.0]);
        couple(list, locomotive, carriage);
        load_payloads(list, ctx);
        assert!(contained(list, locomotive).is_empty());
        assert!(contained(list, carriage).is_empty());

        approach_disembark(list, locomotive, carriage);
        let count = list.objects.len();

        update_objects(list, ctx).expect("the empty train sniffs the disembark point");
        assert!(railroad_state(list, locomotive).disembark);
        update_objects(list, ctx).expect("an empty train disembarks nobody");

        assert!(!railroad_state(list, locomotive).disembark);
        assert_eq!(list.objects.len(), count, "no object was made or removed");
        assert!(list.find(list.objects[locomotive].id).is_some());
        assert!(list.find(list.objects[carriage].id).is_some());
        assert!(contained(list, locomotive).is_empty());
        assert!(contained(list, carriage).is_empty());
        let carriage_id = list.objects[carriage].id;
        assert_eq!(railroad_state(list, locomotive).trailer_id, carriage_id);
    });
}
