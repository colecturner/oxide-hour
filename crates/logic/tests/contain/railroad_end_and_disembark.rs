// `RailroadBehavior`'s end of line and container disembark:
// `FindPosByPathDistance` clamps a non-looping track's distance to its length;
// its strict test leaves out the last point, whose distance is that length, so
// the car stops at the point before it (the original reads one point past the
// list there), a contain of any kind is asked to order its riders out through
// their AI (one without a written rider accessor is left alone), and a car
// that sticks to the terrain is placed on the ground instead of stopping by
// name.
// The references are RailroadGuideAIUpdate.cpp's `FindPosByPathDistance`,
// `disembark` and `updatePositionTrackDistance`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::railroad::{ConductorState, Railroad, TrackPoint, TrainTrack};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::{Phase, UpdateRef};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::rc::Rc;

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
Object GarrisonLocomotive
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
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
Object GarrisonCarriage
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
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
Object SlopeTrainCar
  KindOf = VEHICLE STICK_TO_TERRAIN_SLOPE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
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
Object TunnelTrainCar
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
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
Object HealLocomotive
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = HealContain ModuleTag_Contain
    ContainMax = 2
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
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
Object HurtTrainRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// Builds a game with the flat height map `height` (16 is ten units) and
/// hands the human team to `f`.
fn with_game<F>(height: u8, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let team = players.players[human].default_team.expect("a team");
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![height; 81 * 41],
        boundaries: vec![(80, 40)],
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
    new_map(&mut list, &mut ctx).unwrap();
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
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn railroad_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Railroad(_)))
        .expect("a RailroadBehavior")
}

fn railroad_state(list: &mut ObjectList, object: usize) -> &mut Railroad {
    let module = railroad_module(list, object);
    match &mut list.objects[object].modules[module].state {
        ModuleState::Railroad(r) => r,
        _ => unreachable!("a RailroadBehavior"),
    }
}

fn point(distance: f32, position: [f32; 3], handle: i32, tunnel: bool) -> TrackPoint {
    TrackPoint {
        position,
        distance_from_prev: 0.0,
        distance_from_first: distance,
        handle,
        is_first_point: distance == 0.0,
        is_last_point: false,
        is_tunnel_or_bridge: tunnel,
        is_station: false,
        is_disembark: false,
        is_ping_pong: false,
    }
}

/// A track whose geometry matches its distances, so an interpolation lands
/// on an exact coordinate.
fn line(points: Vec<TrackPoint>, length: f32, is_looping: bool) -> Rc<TrainTrack> {
    Rc::new(TrainTrack {
        points,
        is_looping,
        length,
    })
}

/// Couples a leading car to `trailer` before either has loaded a track, and
/// keeps the railroad from making or adopting a car on its own.
fn couple(list: &mut ObjectList, leader: usize, trailer: usize) {
    let trailer_id = list.objects[trailer].id;
    {
        let r = railroad_state(list, leader);
        r.track_data_loaded = true;
        r.carriages_created = true;
        r.trailer_id = trailer_id;
        r.waiting_in_wings = false;
        r.end_of_line = false;
        r.is_lead_carriage = true;
    }
    {
        let r = railroad_state(list, trailer);
        r.track_data_loaded = true;
        r.carriages_created = true;
        r.trailer_id = INVALID_ID;
        r.waiting_in_wings = false;
        r.end_of_line = false;
        r.is_lead_carriage = false;
    }
}

/// The brake branch's stop with `disembark` set, so the next update orders
/// every car's riders out exactly as a station stop does.
fn force_disembark(list: &mut ObjectList, locomotive: usize) {
    let r = railroad_state(list, locomotive);
    r.track = Some(line(
        vec![
            point(0.0, [300.0, 200.0, 10.0], 1, false),
            point(100.0, [400.0, 200.0, 10.0], 2, false),
        ],
        100.0,
        false,
    ));
    r.track_data_loaded = true;
    r.waiting_in_wings = false;
    r.end_of_line = false;
    r.conductor_state = ConductorState::ApplyBrakes;
    r.conductor.speed = 0.0;
    r.conductor.track_distance = 50.0;
    r.disembark = true;
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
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

/// Holds a rider's AI update off for `frames`, so the exit order can be seen
/// before the update that carries it out.
fn sleep_ai(list: &mut ObjectList, ctx: &NewObjectContext<'_>, object: usize, frames: u32) {
    let module = ai_module(list, object);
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

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Garrison(state) => Some(state.contain.contained.clone()),
            _ => None,
        })
        .expect("a GarrisonContain")
}

/// Sends a rider into `container` through `AIEnterState`, as a player order
/// does, and waits until it is inside.
fn enter(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, container: usize, rider: usize) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

#[test]
fn a_non_looping_track_stops_before_its_end_and_a_looping_one_wraps() {
    with_game(0, |list, ctx, team| {
        let locomotive = spawn(list, ctx, b"TrainLocomotive", team, [0.0, 0.0, 0.0]);
        let carriage = spawn(list, ctx, b"TrainCarriage", team, [-100.0, 0.0, 0.0]);
        couple(list, locomotive, carriage);
        {
            let r = railroad_state(list, locomotive);
            r.track = Some(line(
                vec![
                    point(0.0, [0.0, 0.0, 10.0], 1, false),
                    point(50.0, [100.0, 0.0, 10.0], 2, false),
                    point(100.0, [200.0, 0.0, 10.0], 3, false),
                ],
                100.0,
                false,
            ));
            r.conductor_state = ConductorState::Coast;
            r.conductor.speed = 0.0;
            r.conductor.track_distance = 100.0;
        }

        ctx.frame = 1;
        update_objects(list, ctx).expect("the distance reaches the clamped end");
        assert!(
            railroad_state(list, locomotive).end_of_line,
            "the end of a non-looping line is flagged"
        );
        assert_eq!(
            railroad_state(list, locomotive)
                .conductor
                .tow_hitch_position,
            [100.0, 0.0, 10.0],
            "the strict test stops at the point before the clamped end"
        );
        assert!(list.is_live(locomotive));

        {
            let r = railroad_state(list, locomotive);
            r.end_of_line = false;
            r.conductor.track_distance = 150.0;
        }
        update_objects(list, ctx).expect("the distance passes the clamped end");
        assert!(railroad_state(list, locomotive).end_of_line);
        assert_eq!(
            railroad_state(list, locomotive)
                .conductor
                .tow_hitch_position,
            [100.0, 0.0, 10.0],
            "the clamp still stops at the point before the end"
        );

        {
            // A looping track wraps 125 to 25, between its two points.
            let r = railroad_state(list, locomotive);
            r.track = Some(line(
                vec![
                    point(0.0, [0.0, 0.0, 10.0], 1, false),
                    point(100.0, [100.0, 0.0, 10.0], 2, false),
                ],
                100.0,
                true,
            ));
            r.end_of_line = false;
            r.conductor.track_distance = 125.0;
        }
        update_objects(list, ctx).expect("a looping track wraps");
        assert!(!railroad_state(list, locomotive).end_of_line);
        assert_eq!(
            railroad_state(list, locomotive)
                .conductor
                .tow_hitch_position,
            [25.0, 0.0, 10.0],
            "the wrapped distance is found on its segment"
        );
    });
}

#[test]
fn a_garrison_car_orders_each_rider_out_and_visits_its_trailer_once() {
    with_game(0, |list, ctx, team| {
        let locomotive = spawn(list, ctx, b"GarrisonLocomotive", team, [300.0, 200.0, 0.0]);
        let carriage = spawn(list, ctx, b"GarrisonCarriage", team, [100.0, 200.0, 0.0]);
        couple(list, locomotive, carriage);

        let front_rider = spawn(list, ctx, b"TrainRider", team, [300.0, 200.0, 0.0]);
        let rear_rider = spawn(list, ctx, b"TrainRider", team, [100.0, 200.0, 0.0]);
        enter(list, ctx, locomotive, front_rider);
        enter(list, ctx, carriage, rear_rider);
        assert_eq!(contained(list, locomotive), vec![front_rider]);
        assert_eq!(contained(list, carriage), vec![rear_rider]);
        sleep_ai(list, ctx, front_rider, 5);
        sleep_ai(list, ctx, rear_rider, 5);

        force_disembark(list, locomotive);
        update_objects(list, ctx).expect("a garrison car lets its riders out");

        for (rider, car) in [(front_rider, locomotive), (rear_rider, carriage)] {
            assert_eq!(
                exit_goal(list, rider),
                Some(list.objects[car].id),
                "the rider leaves its own car"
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
            "the flag clears after the chain was walked"
        );
        let carriage_id = list.objects[carriage].id;
        assert_eq!(
            railroad_state(list, locomotive).trailer_id,
            carriage_id,
            "the trailer stays coupled"
        );
    });
}

#[test]
fn a_contain_without_a_rider_accessor_is_left_untouched() {
    with_game(0, |list, ctx, team| {
        let locomotive = spawn(list, ctx, b"HealLocomotive", team, [300.0, 200.0, 0.0]);
        let rider = spawn(list, ctx, b"HurtTrainRider", team, [300.0, 200.0, 0.0]);
        enter(list, ctx, locomotive, rider);
        assert_eq!(list.objects[rider].contained_by, Some(locomotive));

        force_disembark(list, locomotive);
        update_objects(list, ctx).expect("a contain without a rider accessor is left alone");

        assert_eq!(
            list.objects[rider].contained_by,
            Some(locomotive),
            "the unported accessor leaves its rider inside"
        );
        assert!(!railroad_state(list, locomotive).disembark);
        assert!(list.is_live(rider));
    });
}

#[test]
fn a_car_without_a_contain_and_a_train_without_a_trailer_are_no_ops() {
    with_game(0, |list, ctx, team| {
        let locomotive = spawn(list, ctx, b"TrainLocomotive", team, [300.0, 200.0, 0.0]);
        let carriage = spawn(list, ctx, b"TrainCarriage", team, [280.0, 200.0, 0.0]);
        couple(list, locomotive, carriage);
        let count = list.objects.len();

        force_disembark(list, locomotive);
        ctx.frame = 1;
        update_objects(list, ctx).expect("a car without a contain lets nobody out");
        assert!(!railroad_state(list, locomotive).disembark);
        let carriage_id = list.objects[carriage].id;
        assert_eq!(railroad_state(list, locomotive).trailer_id, carriage_id);
        assert_eq!(list.objects.len(), count, "nothing was made or removed");
        assert!(list.is_live(locomotive));
        assert!(list.is_live(carriage));

        {
            let r = railroad_state(list, locomotive);
            r.trailer_id = INVALID_ID;
            r.conductor_state = ConductorState::ApplyBrakes;
            r.conductor.speed = 0.0;
            r.disembark = true;
        }
        update_objects(list, ctx).expect("a train with no trailer walks only itself");
        assert!(!railroad_state(list, locomotive).disembark);
        assert_eq!(list.objects.len(), count);
        assert!(list.is_live(locomotive));
    });
}

#[test]
fn a_slope_car_takes_the_ground_height_and_a_tunnel_car_keeps_its_height() {
    with_game(16, |list, ctx, team| {
        // Sixteen is ten world units on the height map.
        let slope = spawn(list, ctx, b"SlopeTrainCar", team, [100.0, 100.0, 0.0]);
        assert_eq!(
            list.objects[slope].position[2], 10.0,
            "the spawn already aligns it to the ground"
        );
        // A stale transform height is only put back by the update's ground
        // write, not by the spawn's alignment.
        list.objects[slope].position[2] = 0.0;
        {
            let r = railroad_state(list, slope);
            r.track = Some(line(
                vec![
                    point(0.0, [100.0, 100.0, 10.0], 1, false),
                    point(100.0, [200.0, 100.0, 10.0], 2, false),
                ],
                100.0,
                false,
            ));
            r.track_data_loaded = true;
            r.waiting_in_wings = false;
            r.end_of_line = false;
            r.is_lead_carriage = true;
            r.in_tunnel = false;
            r.conductor_state = ConductorState::Coast;
            r.conductor.speed = 0.0;
            r.conductor.track_distance = 50.0;
        }
        ctx.frame = 1;
        update_objects(list, ctx).expect("a car on the terrain is placed on it");
        assert_eq!(
            list.objects[slope].position[2], 10.0,
            "it takes the ground's height"
        );

        let tunnel = spawn(list, ctx, b"TunnelTrainCar", team, [100.0, 100.0, 5.0]);
        {
            let r = railroad_state(list, tunnel);
            r.track = Some(line(
                vec![
                    point(0.0, [100.0, 100.0, 10.0], 1, true),
                    point(100.0, [200.0, 100.0, 10.0], 2, false),
                ],
                100.0,
                false,
            ));
            r.track_data_loaded = true;
            r.waiting_in_wings = false;
            r.end_of_line = false;
            r.is_lead_carriage = true;
            r.in_tunnel = true;
            r.conductor_state = ConductorState::Coast;
            r.conductor.speed = 0.0;
            r.conductor.track_distance = 50.0;
        }
        update_objects(list, ctx).expect("a tunnel car is not put on the ground");
        assert_eq!(
            list.objects[tunnel].position[2], 5.0,
            "the tunnel's own height is kept"
        );
    });
}

/// `RailroadBehavior::xfer` keeps the train (its physics base, trailer,
/// conductor and pull, the anchor waypoint, `m_held`) and not its track:
/// the load leaves the track unloaded, so the locomotive's next update
/// rebuilds it from the saved anchor, as `loadPostProcess` does.
#[test]
fn a_save_keeps_the_train_and_rebuilds_its_track_from_the_anchor() {
    use oxide_hour_core::xfer::{XferLoad, XferSave};
    use oxide_hour_logic::module_xfer::{module_xfer, ModuleXferArgs};
    use std::io::Cursor;
    with_game(0, |list, ctx, team| {
        let locomotive = spawn(list, ctx, b"TrainLocomotive", team, [0.0, 0.0, 0.0]);
        let carriage = spawn(list, ctx, b"TrainCarriage", team, [-100.0, 0.0, 0.0]);
        couple(list, locomotive, carriage);
        let module = railroad_module(list, locomotive);
        {
            let r = railroad_state(list, locomotive);
            r.track = Some(line(
                vec![
                    point(0.0, [0.0, 0.0, 10.0], 1, false),
                    point(100.0, [100.0, 0.0, 10.0], 2, false),
                ],
                100.0,
                false,
            ));
            r.track_data_loaded = true;
            r.anchor_waypoint_id = Some(7);
            r.conductor.speed = 3.5;
            r.conductor.track_distance = 42.0;
            r.pull.tow_hitch_position = [1.0, 2.0, 3.0];
            r.pull.current_waypoint = 2;
            r.wait_at_station_timer = 11;
            r.wants_to_be_lead_carriage = 4;
            r.conductor_state = ConductorState::WaitAtStation;
            r.held = true;
            r.in_tunnel = true;
            r.physics.vel = [0.25, -0.5, 0.0];
        }
        let before = railroad_state(list, locomotive).clone();

        let class = module_xfer(b"RailroadBehavior").expect("a RailroadBehavior xfer");
        let mut save = XferSave::new(Cursor::new(Vec::new()));
        let mut args = ModuleXferArgs {
            list: &mut *list,
            ctx: &mut *ctx,
            object: locomotive,
            module,
        };
        (class.retail)(&mut save, &mut args).unwrap();
        let bytes = save.into_inner().into_inner();

        {
            let r = railroad_state(list, locomotive);
            r.trailer_id = INVALID_ID;
            r.anchor_waypoint_id = None;
            r.conductor.speed = 0.0;
            r.conductor_state = ConductorState::Coast;
            r.held = false;
            r.physics.vel = [0.0; 3];
        }
        let mut load = XferLoad::new(Cursor::new(&bytes[..]));
        let mut args = ModuleXferArgs {
            list: &mut *list,
            ctx: &mut *ctx,
            object: locomotive,
            module,
        };
        (class.retail)(&mut load, &mut args).unwrap();

        let after = railroad_state(list, locomotive).clone();
        assert!(after.track.is_none(), "the track is rebuilt, not loaded");
        assert!(!after.track_data_loaded);
        assert_eq!(after.anchor_waypoint_id, Some(7));
        assert_eq!(after.trailer_id, list.objects[carriage].id);
        let mut expected = before;
        expected.track = None;
        expected.track_data_loaded = false;
        assert_eq!(after, expected);
    });
}
