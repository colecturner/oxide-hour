// `SmartBombTargetHomingUpdate`: a delivered smart bomb keeps the delivery
// order's move-to position as its target and, while significantly above the
// terrain, moves its horizontal position a `CourseCorrectionScalar` fraction
// of the way from that target toward where it is, keeping its height. See
// `reference/ea-SmartBombTargetHomingUpdate.cpp:76-113` and
// `reference/ea-DeliverPayloadAIUpdate.cpp:773-790`.
//
// The module stores its target in its own state, as the original does, and
// `frame::update_objects` dispatches its update.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{ModuleData, SmartBombTargetHomingUpdateModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::{set_smart_bomb_target, update_smart_bomb};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::UPDATE_SLEEP_NONE;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
Locomotor BombFall
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 1
  MinSpeed = 1
  Acceleration = 1
  Braking = 1
  TurnRate = 90
End
Object MOAB
  KindOf = PROJECTILE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL BombFall
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 10.0
  End
  Behavior = SmartBombTargetHomingUpdate ModuleTag_Homing
    CourseCorrectionScalar = 0.99
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 2.0
End
Object MOABNoAi
  KindOf = PROJECTILE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 10.0
  End
  Behavior = SmartBombTargetHomingUpdate ModuleTag_Homing
    CourseCorrectionScalar = 0.99
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 2.0
End
Object DeliveryPlane
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = PROJECTILE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
ObjectCreationList OCL_SmartBomb
  DeliverPayload
    Transport = DeliveryPlane
    StartAtPreferredHeight = No
    StartAtMaxSpeed = No
    MaxAttempts = 1
    DeliveryDistance = 20
    DropDelay = 0
    Payload = MOAB 1
  End
End
Object SmartBombSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_SmartBomb
    MinDelay = 10000
    MaxDelay = 10000
  End
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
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
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn found(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects.iter().position(|o| o.template == template)
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> Result<(), (u32, String)> {
    update_objects(list, ctx).map_err(|error| (ctx.frame, error.to_string()))
}

/// The object's `SmartBombTargetHomingUpdate` module and its parsed data.
fn homing<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
) -> (usize, &'a SmartBombTargetHomingUpdateModuleData) {
    let thing = &ctx.things.templates[list.objects[object].template];
    let nugget = thing
        .behavior_modules
        .iter()
        .position(|nugget| nugget.name == b"SmartBombTargetHomingUpdate")
        .expect("a SmartBombTargetHomingUpdate");
    let data = match &ctx.things.module_data[thing.behavior_modules[nugget].data].data {
        ModuleData::SmartBombTargetHomingUpdate(data) => data,
        _ => panic!("a SmartBombTargetHomingUpdateModuleData"),
    };
    let module = list.objects[object]
        .modules
        .iter()
        .position(|module| module.kind == ModuleKind::Behavior(nugget))
        .expect("the made SmartBombTargetHomingUpdate");
    (module, data)
}

fn smart_bomb_state(list: &ObjectList, object: usize, module: usize) -> (bool, [f32; 3]) {
    match &list.objects[object].modules[module].state {
        ModuleState::SmartBombTargetHoming {
            target_received,
            target,
        } => (*target_received, *target),
        _ => panic!("a SmartBombTargetHomingUpdate state"),
    }
}

#[test]
fn homing_moves_a_fraction_toward_the_stored_target_and_never_sleeps() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let bomb = spawn(list, ctx, b"MOAB", [0.0, 0.0, 100.0], team);
        let (module, data) = homing(list, ctx, bomb);
        assert!(set_smart_bomb_target(list, bomb, module, [100.0, 0.0, 0.0]));
        assert_eq!(
            smart_bomb_state(list, bomb, module),
            (true, [100.0, 0.0, 0.0])
        );

        assert_eq!(
            update_smart_bomb(list, ctx, bomb, module, data).unwrap(),
            UPDATE_SLEEP_NONE,
            "the update never sleeps"
        );
        let [x, y, z] = list.objects[bomb].position;
        // 100 * (1 - 0.99) + 0 * 0.99.
        assert!((x - 1.0).abs() < 1e-4, "x was {x}");
        assert_eq!(y, 0.0);
        assert_eq!(z, 100.0, "the height is kept");

        assert_eq!(
            update_smart_bomb(list, ctx, bomb, module, data).unwrap(),
            UPDATE_SLEEP_NONE
        );
        let [x, y, z] = list.objects[bomb].position;
        // 100 * (1 - 0.99) + 1 * 0.99, in f32 arithmetic.
        assert!((x - 1.99).abs() < 1e-4, "x was {x}");
        assert_eq!(y, 0.0);
        assert_eq!(z, 100.0, "the height is kept");
    });
}

#[test]
fn homing_does_nothing_at_or_below_terrain() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let at_ground = spawn(list, ctx, b"MOAB", [10.0, 20.0, 0.0], team);
        let below_ground = spawn(list, ctx, b"MOAB", [-10.0, -20.0, -5.0], team);
        for bomb in [at_ground, below_ground] {
            let (module, data) = homing(list, ctx, bomb);
            assert!(set_smart_bomb_target(list, bomb, module, [100.0, 0.0, 0.0]));
            let before = list.objects[bomb].position;
            assert_eq!(
                update_smart_bomb(list, ctx, bomb, module, data).unwrap(),
                UPDATE_SLEEP_NONE
            );
            assert_eq!(
                list.objects[bomb].position, before,
                "a bomb at or below the terrain does not home"
            );
        }
    });
}

#[test]
fn homing_does_not_need_an_ai() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let bomb = spawn(list, ctx, b"MOABNoAi", [0.0, 0.0, 100.0], team);
        let (module, data) = homing(list, ctx, bomb);
        assert!(set_smart_bomb_target(list, bomb, module, [100.0, 0.0, 0.0]));
        assert_eq!(
            update_smart_bomb(list, ctx, bomb, module, data).unwrap(),
            UPDATE_SLEEP_NONE
        );
        let [x, y, z] = list.objects[bomb].position;
        assert!((x - 1.0).abs() < 1e-4, "x was {x}");
        assert_eq!(y, 0.0);
        assert_eq!(z, 100.0, "the height is kept");
    });
}

#[test]
fn frame_dispatch_runs_the_homing_update() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        // No AI or locomotor: physics moves only z, so the frame's homing
        // arithmetic is not mixed with another system's x motion.
        let bomb = spawn(list, ctx, b"MOABNoAi", [0.0, 0.0, 100.0], team);
        let (module, _) = homing(list, ctx, bomb);
        assert!(set_smart_bomb_target(list, bomb, module, [100.0, 0.0, 0.0]));

        let mut homed = false;
        for _ in 0..5 {
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
            if list.objects[bomb].position[0] != 0.0 {
                homed = true;
                break;
            }
        }
        assert!(homed, "the frame dispatch never ran the homing update");
        let [x, y, z] = list.objects[bomb].position;
        assert!((x - 1.0).abs() < 1e-4, "x was {x}");
        assert_eq!(y, 0.0);
        assert!(z > 50.0, "the bomb is still above the terrain");

        if let Err((frame, message)) = step(list, ctx) {
            panic!("frame {frame}: {message}");
        }
        let [x, _, _] = list.objects[bomb].position;
        assert!((x - 1.99).abs() < 1e-4, "x was {x}");
    });
}

#[test]
fn a_delivered_smart_bomb_takes_the_delivery_move_to() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"SmartBombSite", [300.0, 100.0, 0.0], team);
        let mut made = None;
        while ctx.frame < 500 {
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
            if let (Some(plane), Some(bomb)) = (
                found(list, ctx, b"DeliveryPlane"),
                found(list, ctx, b"MOAB"),
            ) {
                made = Some((plane, bomb));
                break;
            }
        }
        let (plane, bomb) = made.expect("the OCL delivery was never made");
        let module = homing(list, ctx, bomb).0;
        let move_to = [200.0, 100.0, 0.0];
        {
            let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
            let ModuleState::Ai(state) = &mut list.objects[plane].modules[ai].state else {
                panic!("an AI module")
            };
            let deliver = state.deliver.as_deref_mut().expect("a delivery");
            assert_eq!(deliver.target, [300.0, 100.0, 0.0]);
            deliver.move_to = move_to;
        }
        // Within DeliveryDistance of the target, so the next delivery update
        // opens the doors and drops the payload.
        set_position(list, ctx, plane, [299.0, 100.0, 0.0]).unwrap();

        let mut dropped = false;
        for _ in 0..20 {
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
            let (received, target) = smart_bomb_state(list, bomb, module);
            if received {
                assert_eq!(target, move_to);
                dropped = true;
                break;
            }
        }
        assert!(dropped, "the delivered bomb never took the move-to target");
        assert_eq!(
            smart_bomb_state(list, bomb, module),
            (true, move_to),
            "the payload stores the delivery's move-to position as its target"
        );
    });
}
