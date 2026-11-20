// `DeliverPayloadAIUpdate`'s visible payload fired through a projectile
// interface, which the delivery asks every behavior module for whatever the
// payload's KindOf (`reference/ea-DeliverPayloadAIUpdate.cpp:858-872`), so ShockWave's
// V1FlyingBomb (BALLISTIC_MISSILE AIRCRAFT, a MissileAIUpdate) is fired too.
// `NeutronMissileUpdate::projectileFireAtObjectOrPosition` takes
// no launcher, so the delivered payload fires in place with the
// constructor's invalid launcher, and its first update destroys it. The
// neutron values follow the retail `NeutronMissile`
// (target/ini_dump/Data_INI_Object_weaponobjects.ini:1843-1865); the
// delivery drops its visible payload on the target's position.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::ocl::{DeliverPayloadData, OclNugget};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::{deliver_payload, Deliver, DeliverState};
use iron_dunes_logic::ai::missile::NeutronMissileState;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList, INVALID_ID,
    OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::Phase;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon BombWeapon
  AttackRange = 500.0
  PrimaryDamage = 10.0
  PrimaryDamageRadius = 1.0
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 150.0
  DelayBetweenShots = 10000
  ClipSize = 0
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
Object A10Plane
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
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object VisibleNeutron
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = NeutronMissileUpdate ModuleTag_Neutron
    DistanceToTravelBeforeTurning = 300
    MaxTurnRate = 7200
    ForwardDamping = 0.1
    RelativeSpeed = 2.0
    TargetFromDirectlyAbove = 500
    SpecialAccelFactor = 1
    SpecialSpeedTime = 1500
    SpecialSpeedHeight = 160
    SpecialJitterDistance = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 60
End
Locomotor BombLocomotor
  Surfaces = AIR
  Speed = 120
  Acceleration = 120
  Braking = 120
  TurnRate = 90
  Appearance = THRUST
End
Object VisibleFlyingBomb
  KindOf = BALLISTIC_MISSILE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = MissileAIUpdate ModuleTag_Missile
    InitialVelocity = 50
    DistanceToTargetBeforeDiving = 600
  End
  Locomotor = SET_NORMAL BombLocomotor
  Geometry = CYLINDER
  GeometryMajorRadius = 7
  GeometryHeight = 10
End
ObjectCreationList OCL_FlyingBombDeliver
  DeliverPayload
    Transport = A10Plane
    MaxAttempts = 1
    DeliveryDistance = 500
    DropDelay = 0
    VisibleNumBones = 1
    VisibleItemsDroppedPerInterval = 1
    VisiblePayloadTemplateName = VisibleFlyingBomb
    VisiblePayloadWeaponTemplate = BombWeapon
  End
End
ObjectCreationList OCL_ProjectileDeliver
  DeliverPayload
    Transport = A10Plane
    MaxAttempts = 1
    DeliveryDistance = 500
    DropDelay = 0
    VisibleNumBones = 1
    VisibleItemsDroppedPerInterval = 1
    VisiblePayloadTemplateName = VisibleNeutron
    VisiblePayloadWeaponTemplate = BombWeapon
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
    // The delivery target sits at the origin of the terrain-less world, whose
    // partition is one cell wide; make that cell cover the shot's offset.
    data.global_data.partition_cell_size = 1000.0;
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
    list.partition.init(&data.global_data, None);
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

fn deliver_data(ctx: &mut NewObjectContext<'_>, ocl: &[u8]) -> DeliverPayloadData {
    let key = ctx.name_keys.name_to_key(ocl);
    let list = ctx.ocls.lists.get(&key).expect("an object creation list");
    list.nuggets
        .iter()
        .find_map(|nugget| match nugget {
            OclNugget::DeliverPayload(deliver) => Some(deliver.data.clone()),
            _ => None,
        })
        .expect("a delivery")
}

fn deliver_of(list: &ObjectList, object: usize) -> Option<&Deliver> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::Ai(ai) => ai.deliver.as_deref(),
            _ => None,
        })
}

fn deliver_mut(list: &mut ObjectList, object: usize) -> &mut Deliver {
    list.objects[object]
        .modules
        .iter_mut()
        .find_map(|module| match &mut module.state {
            ModuleState::Ai(ai) => ai.deliver.as_deref_mut(),
            _ => None,
        })
        .expect("a delivery")
}

fn neutron_state(
    list: &ObjectList,
    object: usize,
) -> Option<&iron_dunes_logic::ai::missile::NeutronMissile> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            ModuleState::NeutronMissile(state) => Some(state.as_ref()),
            _ => None,
        })
}

fn payload_indices(list: &ObjectList, template: usize) -> Vec<usize> {
    list.objects
        .iter()
        .enumerate()
        .filter(|(_, object)| object.template == template)
        .map(|(index, _)| index)
        .collect()
}

fn step(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frame: u32,
) -> Result<(), (u32, String)> {
    update_objects(list, ctx).map_err(|error| (frame, error.to_string()))
}

fn start_delivery(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    plane_position: [f32; 3],
    target: [f32; 3],
) -> usize {
    start_delivery_of(list, ctx, b"OCL_ProjectileDeliver", plane_position, target)
}

fn start_delivery_of(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    ocl: &[u8],
    plane_position: [f32; 3],
    target: [f32; 3],
) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let plane = spawn(list, ctx, b"A10Plane", plane_position, team);
    set_orientation(list, ctx, plane, 0.0).unwrap();
    let ai = pathfind::ai_module(list, plane).expect("the delivery AI");
    let data = deliver_data(ctx, ocl);
    deliver_payload(list, ctx, plane, ai, [0.0, 0.0, 0.0], target, &data).unwrap();
    plane
}

/// Put the transport in its delivering state for frame zero, so the payload
/// made during that frame is scheduled for the next one and its fired state
/// can be observed before the original's missing-launcher destroy.
fn drop_on_frame_zero(list: &mut ObjectList, plane: usize) {
    let module = pathfind::ai_module(list, plane).expect("the delivery AI");
    let update = list.objects[plane].modules[module]
        .update
        .as_mut()
        .expect("a scheduled delivery");
    let at = update.index_in_logic as usize;
    update.set_next_call_frame(0, Phase::Initial);
    list.sleepy_updates.rebalance(&mut list.objects, at);
    let d = deliver_mut(list, plane);
    d.state = DeliverState::Delivering;
    d.drop_delay_left = 0;
}

#[test]
fn a_delivered_neutron_payload_fires_in_place_at_the_delivery_target() {
    with_game(|list, ctx| {
        let plane = start_delivery(list, ctx, [0.0, 0.0, 0.0], [300.0, 0.0, 0.0]);
        drop_on_frame_zero(list, plane);
        step(list, ctx, ctx.frame).unwrap();

        let payload_template = ctx
            .things
            .find_index(b"VisibleNeutron")
            .expect("the payload");
        let payloads = payload_indices(list, payload_template);
        assert_eq!(payloads.len(), 1, "one visible payload was made");
        let payload = payloads[0];
        let state = neutron_state(list, payload).expect("a neutron missile");
        assert_eq!(state.state, NeutronMissileState::Launch);
        assert_eq!(state.state_timestamp, 0, "fired in frame zero");
        assert_eq!(state.target_pos, [300.0, 0.0, 0.0]);
        assert_eq!(state.intermed_pos, [300.0, 0.0, 500.0]);
        assert_eq!(
            state.launcher, INVALID_ID,
            "the fire path takes no launcher"
        );
        assert_eq!(
            state.vel, [0.0; 3],
            "the fire path takes no launcher velocity"
        );
        assert_eq!(state.launch_transform, None);
        assert_eq!(state.launch_attach, None);
        assert!(!state.is_launched);
        assert!(!state.is_armed);
        assert_eq!(state.no_turn_dist_left, 300.0);
        assert!(state.reached_intermediate_pos);
        assert_eq!(state.frame_at_launch, 0);
        assert_eq!(state.height_at_launch, 0.0);
        assert_eq!(list.objects[payload].producer, list.objects[plane].id);
        assert_eq!(list.objects[payload].experience_sink, INVALID_ID);
    });
}

#[test]
fn a_delivered_neutron_payload_is_destroyed_by_its_first_update() {
    with_game(|list, ctx| {
        let plane = start_delivery(list, ctx, [0.0, 0.0, 0.0], [300.0, 0.0, 0.0]);
        let payload_template = ctx
            .things
            .find_index(b"VisibleNeutron")
            .expect("the payload");
        let mut shell = None;
        for _ in 0..10 {
            let before = payload_indices(list, payload_template).len();
            if let Err((frame, message)) = step(list, ctx, ctx.frame) {
                panic!("frame {frame}: {message}");
            }
            let after = payload_indices(list, payload_template);
            if after.len() > before {
                assert_eq!(after.len(), before + 1, "one payload per drop interval");
                shell = after.last().copied();
                break;
            }
        }
        let shell = shell.expect("the visible payload was made");
        assert_eq!(
            list.objects[shell].status & OBJECT_STATUS_DESTROYED,
            OBJECT_STATUS_DESTROYED,
            "the in-place fire left no launcher, so its first update destroyed it"
        );
        assert!(!list.is_live(shell));
        assert_eq!(list.objects[shell].producer, list.objects[plane].id);
        assert_eq!(
            deliver_of(list, plane).map(|d| d.visible_items_delivered),
            Some(1)
        );
        assert!(
            neutron_state(list, shell).is_none(),
            "the destroyed payload's modules are gone"
        );
    });
}

#[test]
fn a_delivered_missile_payload_without_the_projectile_kind_is_fired() {
    with_game(|list, ctx| {
        let plane = start_delivery_of(
            list,
            ctx,
            b"OCL_FlyingBombDeliver",
            [0.0, 0.0, 100.0],
            [300.0, 0.0, 0.0],
        );
        drop_on_frame_zero(list, plane);
        step(list, ctx, ctx.frame).unwrap();

        let template = ctx
            .things
            .find_index(b"VisibleFlyingBomb")
            .expect("the payload");
        let payloads = payload_indices(list, template);
        assert_eq!(payloads.len(), 1, "one visible payload was made");
        let missile = list.objects[payloads[0]]
            .modules
            .iter()
            .find_map(|module| match &module.state {
                ModuleState::Ai(ai) => ai.missile.as_deref(),
                _ => None,
            })
            .expect("a missile");
        assert_eq!(
            missile.state,
            iron_dunes_logic::ai::missile::MissileState::Launch,
            "projectileFireAtObjectOrPosition switched it to LAUNCH"
        );
        assert!(missile.detonation_weapon.is_some());
    });
}
