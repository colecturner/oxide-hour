// `SpecialPowerModule`'s location and waypoint forms for the stock module
// classes that inherit them, `FireWeaponPower`'s extension, an
// `OCLSpecialPower` delivery that reuses its owner as the transport, and a
// location-less view object. The values are retail's: `ReloadTime = 3000`
// is 90 frames at 30 Hz and `ViewObjectDuration = 30000` is 900 frames.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState, TurretState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::{
    do_special_power, do_special_power_at_location, do_special_power_at_object,
    do_special_power_using_waypoints, set_special_power_view_object_name, SpecialPowerTimer,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower PlainPower
  ReloadTime = 3000
End
SpecialPower ViewPower
  ReloadTime = 3000
  ViewObjectRange = 250
  ViewObjectDuration = 30000
End
SpecialPower BountyPower
  ReloadTime = 3000
End
SpecialPower SpyPower
  ReloadTime = 3000
End
SpecialPower FirePower
  ReloadTime = 3000
End
SpecialPower DeliveryPower
  ReloadTime = 3000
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
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon TestGun
  AttackRange = 500
  PrimaryDamage = 1
  ClipSize = 2
  ClipReloadTime = 1000
End
ObjectCreationList OCL_OwnerDelivery
  DeliverPayload
    Transport = OwnerTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    PutInContainer = TestChute
    Payload = OwnerPayload 1
  End
End
Object TestPing
  ShroudClearingRange = 150.0
  EditorSorting = SYSTEM
  KindOf = NO_COLLIDE IMMOBILE UNATTACKABLE INERT
  Body = ImmortalBody ModuleTag_01
    MaxHealth = 1
    InitialHealth = 1
  End
  Behavior = DeletionUpdate ModuleTag_02
    MinLifetime = 10000
    MaxLifetime = 10000
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 1.0
  GeometryHeight = 3.0
  GeometryIsSmall = No
End
Object PlainTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = PlainPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ViewTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = ViewPower
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object BountyTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CashBountyPower ModuleTag_Power
    SpecialPowerTemplate = BountyPower
    Bounty = 5%
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SpyTower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpyVisionSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SpyPower
    BaseDuration = 30000
    BonusDurationPerCaptured = 10000
    MaxDuration = 240000
  End
  Behavior = SpyVisionUpdate ModuleTag_Spy
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object FirePad
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    TurretsLinked = Yes
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      FirePitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
    AltTurret
      ControlledWeaponSlots = SECONDARY
      TurretTurnRate = 1800
      TurretPitchRate = 1800
      NaturalTurretAngle = 0
      NaturalTurretPitch = 0
      AllowsPitch = Yes
      FirePitch = 0
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY TestGun
    Weapon = SECONDARY TestGun
  End
  Behavior = FireWeaponPower ModuleTag_Power
    SpecialPowerTemplate = FirePower
    MaxShotsToFire = 3
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object TargetDummy
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object OwnerTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = DeliveryPower
    OCL = OCL_OwnerDelivery
    CreateLocation = USE_OWNER_OBJECT
    ScriptedSpecialPowerOnly = Yes
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Delivery
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY PARACHUTE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object OwnerPayload
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = DeliveryPower
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object TestChute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
";

/// A two-player game on a 200 by 200 map, with `TestPing` as the global
/// special-power view object.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let text = format!(
        "{OBJECTS}
GameData
  SpecialPowerViewObject = TestPing
End
"
    );
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(text.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    set_special_power_view_object_name(&data.global_data.special_power_view_object_name);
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(20, 20)],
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
}

fn spawn_for(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn template_name<'a>(list: &ObjectList, ctx: &'a NewObjectContext<'_>, object: usize) -> &'a [u8] {
    &ctx.things.templates[list.objects[object].template].name
}

fn objects_named(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Vec<usize> {
    (0..list.objects.len())
        .filter(|&object| list.is_live(object) && template_name(list, ctx, object) == name)
        .collect()
}

fn timer(list: &ObjectList, object: usize) -> &SpecialPowerTimer {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer),
            _ => None,
        })
        .expect("a SpecialPowerModule")
}

fn assert_all_turrets_aim(list: &ObjectList, object: usize, pos: [f32; 3]) {
    let ai = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Ai(ai) => Some(ai),
            _ => None,
        })
        .expect("an AI module");
    assert_eq!(
        ai.machine.as_ref().expect("a machine").goal_position,
        pos,
        "the position order"
    );
    for slot in 0..2 {
        let turret = ai.turrets[slot].as_ref().expect("a turret");
        assert!(turret.has_target, "turret {slot} takes the position");
        assert_eq!(turret.state, TurretState::Aim, "turret {slot} aims");
    }
}

#[test]
fn a_plain_special_power_at_a_location_triggers_and_recharges() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"PlainTower", [100.0, 100.0, 0.0]);

        do_special_power_at_location(list, ctx, source, b"PlainPower", [500.0, 600.0, 0.0])
            .unwrap();

        // 3000 ms of ReloadTime is 90 frames.
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
    });
}

#[test]
fn a_plain_special_power_using_waypoints_triggers_with_no_location() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"PlainTower", [100.0, 100.0, 0.0]);

        do_special_power_using_waypoints(list, ctx, source, b"PlainPower", 0).unwrap();

        // The base waypoint form triggers with no location; the plain power
        // has no view object to place, so it just recharges.
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
        assert!(objects_named(list, ctx, b"TestPing").is_empty());
    });
}

#[test]
fn a_cash_bounty_power_with_no_target_runs_the_base_action() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"BountyTower", [100.0, 100.0, 0.0]);

        do_special_power(list, ctx, source, b"BountyPower").unwrap();

        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
    });
}

#[test]
fn a_spy_vision_power_with_no_target_activates_and_recharges() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"SpyTower", [100.0, 100.0, 0.0]);

        do_special_power(list, ctx, source, b"SpyPower").unwrap();

        // ReloadTime 3000 ms recharges at 100 + 90; BaseDuration 30000 ms
        // is 900 frames, so the module deactivates and wakes at 1000.
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
        let module = list.objects[source]
            .modules
            .iter()
            .position(|module| matches!(module.state, ModuleState::SpyVision(_)))
            .expect("a SpyVisionUpdate");
        let ModuleState::SpyVision(state) = &list.objects[source].modules[module].state else {
            panic!("a SpyVisionUpdate");
        };
        assert!(state.currently_active);
        assert_eq!(state.deactivate_frame, 100 + 900);
        assert_eq!(
            list.objects[source].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            100 + 900,
            "the activation wakes at the deactivation frame"
        );
    });
}

#[test]
fn a_fire_weapon_power_at_a_location_reloads_its_weapons() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"FirePad", [100.0, 100.0, 0.0]);
        // initObject loads the set at creation; the power's reloadAllAmmo(TRUE)
        // must leave a whole clip, not an empty one.
        let set = &list.objects[source].weapon_set;
        assert!(set.made, "initObject loaded the weapon set at creation");
        assert_eq!(set.set, Some(0));
        for slot in 0..2 {
            let weapon = set.weapons[slot].as_ref().expect("a loaded weapon");
            assert_eq!(weapon.ammo_in_clip, 2, "slot {slot}: a whole clip");
            assert_eq!(
                weapon.when_we_can_fire_again, 100,
                "slot {slot}: loaded at the creation frame"
            );
        }

        do_special_power_at_location(list, ctx, source, b"FirePower", [200.0, 200.0, 0.0]).unwrap();

        let weapon = list.objects[source].weapon_set.weapons[0]
            .as_ref()
            .expect("the primary weapon");
        assert_eq!(weapon.ammo_in_clip, 2);
        let ai = list.objects[source]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai),
                _ => None,
            })
            .expect("an AI module");
        assert!(matches!(
            ai.machine.as_ref().expect("a machine").state,
            AiStateId::Attack(_)
        ));
        assert_eq!(weapon.max_shot_count, 3, "MaxShotsToFire");
        assert_all_turrets_aim(list, source, [200.0, 200.0, 0.0]);
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
    });
}

#[test]
fn a_fire_weapon_power_with_no_target_aims_every_turret_at_the_source() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"FirePad", [125.0, 175.0, 0.0]);

        do_special_power(list, ctx, source, b"FirePower").unwrap();

        assert_all_turrets_aim(list, source, [125.0, 175.0, 0.0]);
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
    });
}

#[test]
fn a_fire_weapon_power_at_an_object_orders_its_attack() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"FirePad", [100.0, 100.0, 0.0]);
        let target = spawn_for(list, ctx, player, b"TargetDummy", [200.0, 200.0, 0.0]);

        do_special_power_at_object(list, ctx, source, b"FirePower", target).unwrap();

        let weapon = list.objects[source].weapon_set.weapons[0]
            .as_ref()
            .expect("the primary weapon");
        assert_eq!(weapon.ammo_in_clip, 2);
        let ai = list.objects[source]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai),
                _ => None,
            })
            .expect("an AI module");
        assert!(matches!(
            ai.machine.as_ref().expect("a machine").state,
            AiStateId::Attack(_)
        ));
        assert_eq!(weapon.max_shot_count, 3, "MaxShotsToFire");
        assert_eq!(timer(list, source).available_on_frame, 100 + 90);
    });
}

#[test]
fn an_ocl_delivery_uses_its_owner_as_the_transport() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let transport = spawn_for(list, ctx, player, b"OwnerTransport", [150.0, 150.0, 0.0]);
        let transport_id = list.objects[transport].id;
        let before = list.objects.len();

        do_special_power(list, ctx, transport, b"DeliveryPower").unwrap();

        // No second transport: the owner is the delivery's transport. Its
        // payload and the put-in container are the only objects made.
        assert_eq!(objects_named(list, ctx, b"OwnerTransport").len(), 1);
        assert_eq!(list.objects.len(), before + 2);
        let payload = *objects_named(list, ctx, b"OwnerPayload")
            .last()
            .expect("the payload");
        let chute = *objects_named(list, ctx, b"TestChute")
            .last()
            .expect("the container");
        assert_eq!(list.objects[payload].contained_by, Some(chute));
        assert_eq!(list.objects[chute].contained_by, Some(transport));
        assert_eq!(list.objects[payload].producer, transport_id);
        assert_eq!(list.objects[chute].producer, transport_id);
        assert_eq!(timer(list, transport).available_on_frame, 100 + 90);
    });
}

#[test]
fn a_locationless_view_object_still_stops_by_name() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"ViewTower", [100.0, 200.0, 0.0]);
        let before = timer(list, source).available_on_frame;

        let error = do_special_power(list, ctx, source, b"ViewPower")
            .expect_err("no location to place the view object");

        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert!(error.to_string().contains("view object"));
        assert!(objects_named(list, ctx, b"TestPing").is_empty());
        // The stop comes before the recharge, as the original's crash would.
        assert_eq!(timer(list, source).available_on_frame, before);
    });
}
