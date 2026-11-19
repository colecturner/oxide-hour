// `DeliverPayloadAIUpdate`'s contained-payload drop and
// `GenerateMinefieldBehavior::setMinefieldTarget`: a delivered minefield takes
// the delivery AI's move-to position, so the stock ClusterMinesBomb lays its
// mines around the order's destination instead of returning `Unsupported`.
// The normal parachute path (`ParachuteDirectly` -> `setOverrideDestination`)
// is untouched.
//
// `HeightDieUpdate` is not ported in `crates/logic`; the stock bomb's
// `TargetHeight = 60` death is represented by killing the bomb while it is at
// height 60, through the ordinary `attempt_damage`/`onDie` entry point.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::{GenerateMinefield, MinefieldGlobals};
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
; A mine whose 5-unit cylinder gives the exact ring counts of the fixture.
Weapon TestMineBlast
  PrimaryDamage = 0.0
  DamageType = EXPLOSION
  DeathType = NORMAL
  ClipSize = 0
End
Object TestMine
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = MinefieldBehavior ModuleTag_Mines
    DetonationWeapon = TestMineBlast
    NumVirtualMines = 8
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 1.0
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 60
  Lift = 3600
  Speed = 1
  MinSpeed = 1
  Acceleration = 1
  Braking = 1
  TurnRate = 90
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
    AllowInsideKindOf = INFANTRY PARACHUTE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
FXList TestMinesLaid
  Sound
    Name = TestMinesLaidSound
  End
End
Object ClusterMinesBomb
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GenerateMinefieldBehavior ModuleTag_Field
    MineName = TestMine
    DistanceAroundObject = 30
    GenerateOnlyOnDeath = Yes
    SmartBorder = Yes
    SmartBorderSkipInterior = No
    AlwaysCircular = Yes
    RandomJitter = 0
    GenerationFX = TestMinesLaid
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2
End
Object ParachuteRider
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object Chute
  KindOf = PARACHUTE UNATTACKABLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
ObjectCreationList OCL_ClusterMines
  DeliverPayload
    Transport = DeliveryPlane
    StartAtPreferredHeight = No
    StartAtMaxSpeed = No
    MaxAttempts = 1
    DeliveryDistance = 20
    DropDelay = 0
    Payload = ClusterMinesBomb 1
  End
End
ObjectCreationList OCL_ParachuteDeliver
  DeliverPayload
    Transport = DeliveryPlane
    StartAtPreferredHeight = No
    StartAtMaxSpeed = No
    MaxAttempts = 1
    DeliveryDistance = 20
    DropDelay = 0
    ParachuteDirectly = Yes
    PutInContainer = Chute
    Payload = ParachuteRider 1
  End
End
Object ClusterMinesSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ClusterMines
    MinDelay = 10000
    MaxDelay = 10000
  End
End
Object ParachuteSite
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ParachuteDeliver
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
            DictValue::AsciiString("FactionChina".into()),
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
    update_objects(list, ctx).map_err(|e| (ctx.frame, e.to_string()))
}

/// The drop delivery's state, from the OCL-created transport's AI module.
fn deliver(list: &mut ObjectList, plane: usize) -> &mut iron_dunes_logic::ai::deliver::Deliver {
    let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
    let ModuleState::Ai(state) = &mut list.objects[plane].modules[ai].state else {
        unreachable!("an AI module")
    };
    state.deliver.as_deref_mut().expect("a delivery")
}

fn minefield(list: &ObjectList, object: usize) -> Option<&GenerateMinefield> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::GenerateMinefield(state) => Some(&**state),
            _ => None,
        })
}

fn mine_scooting(list: &ObjectList, object: usize) -> bool {
    list.objects[object].modules.iter().any(|m| match &m.state {
        ModuleState::Minefield(state) => state.scoot_frames_left > 0,
        _ => false,
    })
}

/// Advance until the OCL site has made its delivery, then fix the delivery's
/// move-to and target and place the aircraft within `DeliveryDistance` of the
/// target so the next update opens the doors. The target comes from the OCL
/// (the site's secondary position); the move-to is overridden because
/// `OCLUpdate` passes the same place for both.
fn prepare_delivery(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    site: &[u8],
    payload: &[u8],
) -> (usize, usize) {
    let team = ctx.players.players[1].default_team.unwrap();
    spawn(list, ctx, site, [300.0, 100.0, 0.0], team);
    let mut made = None;
    while ctx.frame < 500 {
        if let Err((frame, message)) = step(list, ctx) {
            panic!("frame {frame}: {message}");
        }
        if let (Some(plane), Some(payload)) = (
            found(list, ctx, b"DeliveryPlane"),
            found(list, ctx, payload),
        ) {
            made = Some((plane, payload));
            break;
        }
    }
    let (plane, payload) = made.expect("the OCL delivery was never made");
    let d = deliver(list, plane);
    assert_eq!(
        d.target,
        [300.0, 100.0, 0.0],
        "the OCL secondary position is the delivery target"
    );
    d.move_to = [200.0, 100.0, 0.0];
    set_position(list, ctx, plane, [299.0, 100.0, 0.0]).unwrap();
    (plane, payload)
}

fn kill_info() -> DamageInfo {
    DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "UNRESISTABLE")
            .expect("the unresistable damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("the normal death type"),
        source: None,
        amount: 1000.0,
        kill: true,
        status_type: 0,
    }
}

#[test]
fn cluster_mines_take_the_delivery_move_to_position() {
    with_game(|list, ctx| {
        let (plane, bomb) = prepare_delivery(list, ctx, b"ClusterMinesSite", b"ClusterMinesBomb");
        assert_eq!(
            list.objects[bomb].contained_by,
            Some(plane),
            "the OCL put the bomb in the transport"
        );
        assert!(
            !minefield(list, bomb)
                .expect("the bomb's GenerateMinefieldBehavior")
                .has_target,
            "the delivery has not set a target before the drop"
        );

        // The dropped bomb leaves the delivery over (300,100) but is ordered
        // to (200,100); it lays its field at the order's destination.
        let mut dropped = None;
        for _ in 0..20 {
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
            let state = minefield(list, bomb).expect("the bomb's GenerateMinefieldBehavior");
            if state.has_target {
                dropped = Some(state.target);
                assert!(
                    !state.generated,
                    "GenerateOnlyOnDeath must not place the field on the drop"
                );
                break;
            }
        }
        assert_eq!(
            dropped,
            Some([200.0, 100.0, 0.0]),
            "the minefield target is the delivery AI's move-to position"
        );

        // `HeightDieUpdate` TargetHeight 60 is not ported; kill at that height.
        let [x, y, _] = list.objects[bomb].position;
        set_position(list, ctx, bomb, [x, y, 60.0]).unwrap();
        attempt_damage(list, ctx, bomb, &kill_info()).unwrap();
        // `placeMines` ends with `FXList::doFXObj(m_genFX, obj)`.
        let bomb_id = list.objects[bomb].id;
        let laid: Vec<_> = list
            .fx_events
            .iter()
            .filter_map(|e| match e {
                iron_dunes_logic::fx_events::FxEvent::Fx {
                    cause: iron_dunes_logic::fx_events::FxCause::MinefieldGenerated,
                    primary,
                    ..
                } => Some(*primary),
                _ => None,
            })
            .collect();
        assert_eq!(
            laid,
            vec![Some(bomb_id)],
            "the field's GenerationFX, once, on the bomb"
        );

        let mine_template = ctx.things.find_index(b"TestMine").expect("the mine");
        let mines: Vec<usize> = list
            .objects
            .iter()
            .enumerate()
            .filter(|(_, o)| o.template == mine_template)
            .map(|(index, _)| index)
            .collect();
        // `placeMineAt` starts each mine at the dying producer and scoots it
        // to its field position; run that lifecycle to completion.
        for _ in 0..30 {
            let scooting = mines.iter().any(|&mine| mine_scooting(list, mine));
            if !scooting {
                break;
            }
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
        }
        assert!(
            mines.iter().all(|&mine| !mine_scooting(list, mine)),
            "the mines never finished scooting"
        );
        // One at the centre, then 7 and 13 on the rings of radii 10 and 20.
        assert_eq!(mines.len(), 21, "centre plus 7 and 13 ring mines");

        let (mut centre, mut ring_10, mut ring_20) = (0, 0, 0);
        let mut first_ring_10 = None;
        for &mine in &mines {
            let [x, y, z] = list.objects[mine].position;
            let distance_sqr = (x - 200.0) * (x - 200.0) + (y - 100.0) * (y - 100.0);
            if distance_sqr < 1e-4 {
                centre += 1;
                assert!(
                    (x - 200.0).abs() < 1e-2 && (y - 100.0).abs() < 1e-2 && z.abs() < 1e-2,
                    "the centre mine is at the move-to position: {:?}",
                    [x, y, z]
                );
            } else if (distance_sqr - 100.0).abs() < 1e-2 {
                ring_10 += 1;
                first_ring_10.get_or_insert([x, y, z]);
            } else if (distance_sqr - 400.0).abs() < 1e-2 {
                ring_20 += 1;
            } else {
                panic!("a mine outside the field's rings: {:?}", [x, y, z]);
            }
        }
        assert_eq!((centre, ring_10, ring_20), (1, 7, 13));
        // Angle zero, jitter zero, at radius 10 from the move-to position.
        let first_ring_10 = first_ring_10.expect("a mine on the first ring");
        assert!(
            (first_ring_10[0] - 210.0).abs() < 1e-2
                && (first_ring_10[1] - 100.0).abs() < 1e-2
                && first_ring_10[2].abs() < 1e-2,
            "the first ring starts at angle zero: {first_ring_10:?}"
        );
    });
}

#[test]
fn a_delivered_parachute_payload_is_unchanged() {
    with_game(|list, ctx| {
        let (plane, chute) = prepare_delivery(list, ctx, b"ParachuteSite", b"Chute");
        assert_eq!(
            list.objects[chute].contained_by,
            Some(plane),
            "the OCL put the chute in the transport"
        );

        // The parachute branch uses the delivery target, not the move-to,
        // and the drop no longer stops at a delivered-minefield error.
        let mut landing = None;
        for _ in 0..20 {
            if let Err((frame, message)) = step(list, ctx) {
                panic!("frame {frame}: {message}");
            }
            landing = list.objects[chute]
                .modules
                .iter()
                .find_map(|m| match &m.state {
                    ModuleState::ParachuteContain(state) => state.landing_override,
                    _ => None,
                });
            if landing.is_some() {
                break;
            }
        }
        assert_eq!(
            landing,
            Some([300.0, 100.0, 0.0]),
            "ParachuteDirectly still follows the delivery target"
        );
        assert!(
            list.objects
                .iter()
                .flat_map(|object| object.modules.iter())
                .all(|module| !matches!(module.state, ModuleState::GenerateMinefield(_))),
            "a plain parachute payload sets no minefield target"
        );
    });
}
