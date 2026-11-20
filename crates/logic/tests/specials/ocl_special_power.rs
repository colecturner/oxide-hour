// `OCLSpecialPower` at a location, at an object and with no target: the
// science's `UpgradeOCL`, the base timer's paused gate, and every
// `CreateLocation` the module can use.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::DEATH_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind::CellType;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::{
    do_special_power, do_special_power_at_location, do_special_power_at_object, SpecialPowerTimer,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_EmergencyRepair2
End
Science SCIENCE_EmergencyRepair3
End
Locomotor DeliveryPlane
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
SpecialPower SuperweaponEmergencyRepair
  ReloadTime = 240000
End
SpecialPower SuperweaponEmergencyRepairView
  ReloadTime = 240000
  ViewObjectRange = 250
  ViewObjectDuration = 1000
End
ObjectCreationList SUPERWEAPON_RepairVehicles1
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level1
  End
End
ObjectCreationList SUPERWEAPON_RepairVehicles2
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level2
  End
End
ObjectCreationList SUPERWEAPON_RepairVehicles3
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level3
  End
End
ObjectCreationList SUPERWEAPON_RepairVehiclesKeepZ
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level1
    Disposition = LIKE_EXISTING
  End
End
ObjectCreationList SUPERWEAPON_RepairVehiclesDeliver
  DeliverPayload
    Transport = RepairTransport
    MaxAttempts = 1
    DeliveryDistance = 20
    Payload = RepairPayload 1
  End
End
ObjectCreationList SUPERWEAPON_OwnerDelivery
  DeliverPayload
    Transport = RepairTransport
    MaxAttempts = 1
    DeliveryDistance = 20
    PutInContainer = OwnerDeliveryChute
    Payload = OwnerDeliveryPayload 1
  End
End
ObjectCreationList SUPERWEAPON_OwnerDeliveryMixed
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level1
  End
  DeliverPayload
    Transport = RepairTransport
    MaxAttempts = 1
    DeliveryDistance = 20
    PutInContainer = OwnerDeliveryChute
    Payload = OwnerDeliveryPayload 1
  End
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level2
  End
End
Object RepairVehiclesInArea_InvisibleMarker_Level1
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object RepairVehiclesInArea_InvisibleMarker_Level2
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object RepairVehiclesInArea_InvisibleMarker_Level3
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object RepairTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object RepairPayload
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object OwnerDeliveryPayload
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponEmergencyRepair
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object OwnerDeliveryChute
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponEmergencyRepair
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object EmergencyRepair
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    UpgradeOCL = SCIENCE_EmergencyRepair3 SUPERWEAPON_RepairVehicles3
    UpgradeOCL = SCIENCE_EmergencyRepair2 SUPERWEAPON_RepairVehicles2
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairPaused
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
    StartsPaused = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairView
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepairView
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairEdgeNearTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_EDGE_NEAR_TARGET
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairEdgeNearSource
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_EDGE_NEAR_SOURCE
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairEdgeFarthest
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehiclesKeepZ
    CreateLocation = CREATE_AT_EDGE_FARTHEST_FROM_TARGET
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairAbove
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehiclesKeepZ
    CreateLocation = CREATE_ABOVE_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairOwner
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = USE_OWNER_OBJECT
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairOwnerDeliver
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_OwnerDelivery
    CreateLocation = USE_OWNER_OBJECT
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Delivery
  End
  Locomotor = SET_NORMAL DeliveryPlane
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY PARACHUTE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairOwnerMixed
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_OwnerDeliveryMixed
    CreateLocation = USE_OWNER_OBJECT
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_Delivery
  End
  Locomotor = SET_NORMAL DeliveryPlane
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY PARACHUTE
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object EmergencyRepairAdjust
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
    OCLAdjustPositionToPassable = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// A three-player game on a 200 by 200 map.
fn with_game<F>(f: F)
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
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn_for(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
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

fn created_name(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<u8> {
    ctx.things.templates[list.objects[object].template]
        .name
        .clone()
}

fn last_created(list: &ObjectList) -> usize {
    list.objects.len() - 1
}

fn completion_notes(list: &ObjectList) -> &[(usize, Vec<u8>, u32)] {
    &list
        .scripts
        .as_ref()
        .expect("the script engine")
        .finished_special_powers
}

fn lethal() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|name| *name == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

#[test]
fn an_ocl_power_at_a_location_makes_its_default_list_and_recharges() {
    with_game(|list, ctx, player| {
        ctx.frame = 50;
        let source = spawn_for(list, ctx, player, b"EmergencyRepair", [100.0, 200.0, 0.0]);
        let team = list.objects[source].team;
        let source_id = list.objects[source].id;
        let before = timer(list, source).available_on_frame;
        assert_eq!(before, 50 + 7200);

        ctx.frame = 100;
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();

        let made = last_created(list);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(list.objects[made].position, [100.0, 200.0, 0.0]);
        assert_eq!(list.objects[made].team, team);
        assert_eq!(list.objects[made].producer, source_id);
        assert_eq!(timer(list, source).available_on_frame, 100 + 7200);
    });
}

#[test]
fn upgrade_ocl_takes_the_first_science_in_file_order() {
    with_game(|list, ctx, player| {
        ctx.frame = 10;
        let level2 = ctx.name_keys.name_to_key(b"SCIENCE_EmergencyRepair2");
        let level3 = ctx.name_keys.name_to_key(b"SCIENCE_EmergencyRepair3");

        let source = spawn_for(list, ctx, player, b"EmergencyRepair", [100.0, 200.0, 0.0]);
        ctx.players.players[player].sciences.push(level2);
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level2"
        );

        ctx.players.players[player].sciences.clear();
        ctx.players.players[player].sciences.push(level3);
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level3"
        );

        // Both are known: the file's first UpgradeOCL wins.
        ctx.players.players[player].sciences.push(level2);
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level3"
        );
    });
}

#[test]
fn a_disabled_ocl_power_makes_nothing_and_keeps_its_timer() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"EmergencyRepair", [100.0, 200.0, 0.0]);
        let before = timer(list, source).available_on_frame;
        let count = list.objects.len();
        list.objects[source].disabled_mask = 1;
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(list.objects.len(), count);
        assert_eq!(timer(list, source).available_on_frame, before);
    });
}

#[test]
fn a_paused_ocl_power_makes_its_list_but_does_not_recharge() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairPaused",
            [100.0, 200.0, 0.0],
        );
        let before = timer(list, source).available_on_frame;
        assert_eq!(timer(list, source).paused_count, 1);

        // `OCLSpecialPower::doSpecialPowerAtLocation` calls the base,
        // which returns while paused, and then still runs its OCL.
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(
            created_name(list, ctx, last_created(list)),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(timer(list, source).available_on_frame, before);
    });
}

#[test]
fn a_missing_power_is_a_no_op_and_an_empty_view_object_name_makes_the_list() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(list, ctx, player, b"EmergencyRepair", [100.0, 200.0, 0.0]);
        let count = list.objects.len();
        // `Object::getSpecialPowerModule` finds nothing for a power the
        // store does not have: a no-op.
        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepairMissing",
            [100.0, 200.0, 0.0],
        )
        .unwrap();
        assert_eq!(list.objects.len(), count);

        // `SuperweaponEmergencyRepairView` has `ViewObjectRange` 250 and
        // `ViewObjectDuration` 1000 (30 frames), but the game data names no
        // `SpecialPowerViewObject`. `createViewObject` returns at its empty
        // name guard, so the base still recharges and the OCL still runs.
        let view = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairView",
            [100.0, 200.0, 0.0],
        );
        let view_team = list.objects[view].team;
        let view_id = list.objects[view].id;
        assert_eq!(list.objects.len(), count + 1);
        assert_eq!(timer(list, view).available_on_frame, 100 + 7200);

        ctx.frame = 150;
        do_special_power_at_location(
            list,
            ctx,
            view,
            b"SuperweaponEmergencyRepairView",
            [150.0, 175.0, 0.0],
        )
        .unwrap();

        // No view object, only the list's marker, at the trigger location.
        assert_eq!(list.objects.len(), count + 2);
        let made = last_created(list);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(list.objects[made].position, [150.0, 175.0, 0.0]);
        assert_eq!(list.objects[made].team, view_team);
        assert_eq!(list.objects[made].producer, view_id);
        // `startPowerRecharge` ran after the empty-name `createViewObject`.
        assert_eq!(timer(list, view).available_on_frame, 150 + 7200);
    });
}

#[test]
fn create_locations_use_the_module_s_coordinates() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let target = [10.0, 10.0, 0.0];

        let near_target = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairEdgeNearTarget",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_location(
            list,
            ctx,
            near_target,
            b"SuperweaponEmergencyRepair",
            target,
        )
        .unwrap();
        assert_eq!(
            list.objects[last_created(list)].position,
            [10.0, 0.0, 0.0],
            "the top edge wins the tie"
        );

        let farthest = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairEdgeFarthest",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_location(list, ctx, farthest, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        assert_eq!(
            list.objects[last_created(list)].position,
            [200.0, 200.0, 300.0]
        );

        let above = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairAbove",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_location(list, ctx, above, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        assert_eq!(
            list.objects[last_created(list)].position,
            [10.0, 10.0, 300.0]
        );

        // `USE_OWNER_OBJECT` creates at the target too; it does not turn
        // off owner creation (see the delivery test below).
        let owner = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairOwner",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_location(list, ctx, owner, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        assert_eq!(list.objects[last_created(list)].position, [10.0, 10.0, 0.0]);

        let near_source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairEdgeNearSource",
            [190.0, 190.0, 0.0],
        );
        do_special_power_at_location(
            list,
            ctx,
            near_source,
            b"SuperweaponEmergencyRepair",
            target,
        )
        .unwrap();
        assert_eq!(
            list.objects[last_created(list)].position,
            [200.0, 190.0, 0.0],
            "the right edge is nearest"
        );
    });
}

#[test]
fn use_owner_object_creates_a_delivery_transport() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairOwnerDeliver",
            [150.0, 150.0, 0.0],
        );
        let team = list.objects[source].team;
        let source_id = list.objects[source].id;
        let before = list.objects.len();

        do_special_power_at_location(
            list,
            ctx,
            source,
            b"SuperweaponEmergencyRepair",
            [10.0, 10.0, 0.0],
        )
        .unwrap();

        // Retail's six-argument `create` call with `false` resolves to the
        // `Real angle` overload: `false` is the unused lifetime, not
        // `createOwner`, so the delivery still makes its transport. It
        // starts 1.5 times its 20-unit delivery distance back from the
        // creation point, along the zero angle to the target.
        let transport = before;
        assert_eq!(created_name(list, ctx, transport), b"RepairTransport");
        assert_eq!(list.objects[transport].position, [-20.0, 10.0, 0.0]);
        assert_eq!(list.objects[transport].team, team);
        assert_eq!(list.objects[transport].producer, source_id);
    });
}

#[test]
fn a_locationless_delivery_reuses_its_owner_as_the_transport() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairOwnerDeliver",
            [150.0, 150.0, 0.0],
        );
        let source_id = list.objects[source].id;
        let before = list.objects.len();

        // `OCLSpecialPower::doSpecialPower` passes `createOwner=false`
        // through the five-argument `Bool` overload, so the owner itself is
        // the delivery's transport. Only its payload and put-in container
        // are made; the owner's own DeliverPayloadAIUpdate runs the drop.
        do_special_power(list, ctx, source, b"SuperweaponEmergencyRepair").unwrap();

        assert_eq!(list.objects.len(), before + 2, "no second transport");
        let payload = before;
        let chute = before + 1;
        assert_eq!(created_name(list, ctx, payload), b"OwnerDeliveryPayload");
        assert_eq!(created_name(list, ctx, chute), b"OwnerDeliveryChute");
        assert_eq!(list.objects[payload].contained_by, Some(chute));
        assert_eq!(list.objects[chute].contained_by, Some(source));
        assert_eq!(list.objects[payload].producer, source_id);
        assert_eq!(list.objects[chute].producer, source_id);
        assert_eq!(timer(list, source).available_on_frame, 100 + 7200);

        // Both dies name the source as creator, so each notes the completed
        // power for the owner's player.
        list.scripts = Some(Box::default());
        attempt_damage(list, ctx, payload, &lethal()).unwrap();
        attempt_damage(list, ctx, chute, &lethal()).unwrap();
        assert_eq!(
            completion_notes(list),
            [
                (player, b"SuperweaponEmergencyRepair".to_vec(), source_id),
                (player, b"SuperweaponEmergencyRepair".to_vec(), source_id),
            ]
        );
    });
}

#[test]
fn a_locationless_list_mixing_a_delivery_runs_every_nugget_in_order() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairOwnerMixed",
            [150.0, 150.0, 0.0],
        );
        let before = list.objects.len();

        // `createInternal` with `createOwner=false` walks the list in
        // order: the plain nuggets go through the base `Bool` overload
        // (their location form at the source, `INVALID_ANGLE`) and the
        // delivery uses the owner as its transport.
        do_special_power(list, ctx, source, b"SuperweaponEmergencyRepair").unwrap();

        assert_eq!(list.objects.len(), before + 4, "no transport is made");
        let names: Vec<Vec<u8>> = (before..before + 4)
            .map(|i| created_name(list, ctx, i))
            .collect();
        assert_eq!(
            names,
            [
                b"RepairVehiclesInArea_InvisibleMarker_Level1".to_vec(),
                b"OwnerDeliveryPayload".to_vec(),
                b"OwnerDeliveryChute".to_vec(),
                b"RepairVehiclesInArea_InvisibleMarker_Level2".to_vec(),
            ]
        );
        assert_eq!(list.objects[before].position, [150.0, 150.0, 0.0]);
        assert_eq!(list.objects[before + 3].position, [150.0, 150.0, 0.0]);
        assert_eq!(list.objects[before + 2].contained_by, Some(source));
        assert_eq!(timer(list, source).available_on_frame, 100 + 7200);
    });
}

#[test]
fn the_object_target_and_no_target_forms_run_the_same_list() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let target = spawn_for(list, ctx, player, b"EmergencyRepair", [10.0, 10.0, 0.0]);

        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairEdgeNearTarget",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_object(list, ctx, source, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        assert_eq!(list.objects[last_created(list)].position, [10.0, 0.0, 0.0]);

        // A location-less `doSpecialPower` ignores the module's
        // `CreateLocation`: it creates at the source.
        let source = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairEdgeFarthest",
            [100.0, 200.0, 0.0],
        );
        do_special_power(list, ctx, source, b"SuperweaponEmergencyRepair").unwrap();
        let made = last_created(list);
        assert_eq!(list.objects[made].position, [100.0, 200.0, 0.0]);
        assert_eq!(
            created_name(list, ctx, made),
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
    });
}

#[test]
fn the_passable_adjustment_runs_only_when_the_module_asks() {
    with_game(|list, ctx, player| {
        ctx.frame = 100;
        let target = [55.0, 55.0, 0.0];
        // Make the target cell an obstacle; the map classification is live.
        let [_, hy] = list.pathfinder.extent_hi;
        let cell = 5 * (hy + 1) + 5;
        list.pathfinder.cells[cell as usize].kind = CellType::Obstacle;

        let plain = spawn_for(list, ctx, player, b"EmergencyRepair", [150.0, 150.0, 0.0]);
        do_special_power_at_location(list, ctx, plain, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        assert_eq!(list.objects[last_created(list)].position, target);

        let adjust = spawn_for(
            list,
            ctx,
            player,
            b"EmergencyRepairAdjust",
            [150.0, 150.0, 0.0],
        );
        do_special_power_at_location(list, ctx, adjust, b"SuperweaponEmergencyRepair", target)
            .unwrap();
        let made = last_created(list);
        assert_ne!(list.objects[made].position, target);
        let [x, y, _] = list.objects[made].position;
        let cell = |v: f32| (v / 10.0) as i32;
        let kind = list.pathfinder.cell(cell(x), cell(y)).unwrap().kind;
        assert_eq!(kind, CellType::Clear);
    });
}
