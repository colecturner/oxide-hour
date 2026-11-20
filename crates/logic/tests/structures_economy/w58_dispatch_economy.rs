//! Wave 058: the build, economy and beacon dispatcher cases
//! (`GameLogicDispatch.cpp:1249-1830,1977-1998`).

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{health, BodyGlobals};
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::economy::{
    handle, MSG_CANCEL_UNIT_CREATE, MSG_CANCEL_UPGRADE, MSG_DOZER_CANCEL_CONSTRUCT,
    MSG_PLACE_BEACON, MSG_QUEUE_UNIT_CREATE, MSG_QUEUE_UPGRADE, MSG_REMOVE_BEACON,
    MSG_SELF_DESTRUCT, MSG_SELL, MSG_SET_RALLY_POINT, MSG_TOGGLE_OVERCHARGE,
};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::parking_place::{get_rally_point, set_rally_point};
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::production::{production, ProductionEntry};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const HUMAN: usize = 1;
const ALLY: usize = 2;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;
const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
  BeaconName = TestBeacon
End
Locomotor BasicHumanLocomotor
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Science SCIENCE_Test
  SciencePurchasePointCost = 10
End
Upgrade Upgrade_A
  Type = PLAYER
  BuildTime = 0.1
  BuildCost = 50
End
Upgrade Upgrade_Kit
  Type = OBJECT
  BuildTime = 0.1
  BuildCost = 400
End
Object KitCarrier
  KindOf = VEHICLE
  CommandSet = KitSet
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ArmorUpgrade ModuleTag_Kit
    TriggeredBy = Upgrade_Kit
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Factory
  KindOf = STRUCTURE IMMOBILE
  CommandSet = FactorySet
  BuildCost = 500
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:0 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Tank
  KindOf = VEHICLE
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object QueueFactory
  KindOf = STRUCTURE IMMOBILE
  CommandSet = FactorySet
  BuildCost = 500
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:0 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object SupplyFactory
  KindOf = STRUCTURE IMMOBILE
  CommandSet = FactorySet
  BuildCost = 500
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = SupplyCenterProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:0 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object TestAirfield
  KindOf = STRUCTURE IMMOBILE
  CommandSet = AirfieldSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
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
Object HeliTank
  KindOf = VEHICLE PRODUCED_AT_HELIPAD
  BuildCost = 100
  BuildTime = 0.1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object TestBeacon
  KindOf = STRUCTURE IMMOBILE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50
    InitialHealth = 50
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object DrainingPlant
  KindOf = STRUCTURE IMMOBILE
  EnergyBonus = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OverchargeBehavior ModuleTag_Overcharge
    HealthPercentToDrainPerSecond = 30%
    NotAllowedWhenHealthBelowPercent = 97.5%
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PowerPlant
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OverchargeBehavior ModuleTag_Overcharge
    HealthPercentToDrainPerSecond = 0.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandButton Command_Upgrade
  Command = PLAYER_UPGRADE
  Upgrade = Upgrade_A
End
CommandSet FactorySet
  1 = Command_Tank
  2 = Command_Upgrade
End
CommandButton Command_Kit
  Command = OBJECT_UPGRADE
  Upgrade = Upgrade_Kit
End
CommandSet KitSet
  1 = Command_Kit
End
CommandButton Command_HeliTank
  Command = UNIT_BUILD
  Object = HeliTank
End
CommandSet AirfieldSet
  1 = Command_HeliTank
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
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
    for (name, owner) in [
        ("teamNeutral", ""),
        ("teamHuman", "Human"),
        ("teamComputer", "Computer"),
    ] {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(name.into()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(owner.into()),
        );
        sides.teams.push(dict);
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
    players.players[HUMAN].money = 1000;
    players.players[HUMAN].can_build_units = true;
    players.players[HUMAN].can_build_base = true;
    players.players[HUMAN].energy_production = 1;
    players.players[HUMAN].set_player_relationship(ALLY, Relationship::Allies);
    players.players[ALLY].set_player_relationship(HUMAN, Relationship::Allies);

    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn create(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[player].default_team;
    new_object(list, ctx, template, team, 0).unwrap()
}

fn group_with(list: &mut ObjectList, objects: &[usize]) -> u32 {
    let group = list.ai_groups.create_group();
    for &object in objects {
        let id = list.objects[object].id;
        list.ai_groups.add_member(group, id);
    }
    group
}

fn send(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    msg: &GameMessage,
    group: u32,
) -> bool {
    let mut group = Some(group);
    handle(list, ctx, msg, &mut group).unwrap()
}

#[test]
fn queue_unit_create_uses_template_and_production_ids() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        let tank = ctx.things.find_index(b"Tank").unwrap();
        let template_id = i32::from(ctx.things.templates[tank].template_id);
        let group = group_with(list, &[factory]);
        let mut msg = GameMessage::new(MSG_QUEUE_UNIT_CREATE, HUMAN as i32);
        msg.append_integer_argument(template_id);
        msg.append_integer_argument(42);
        assert!(send(list, ctx, &msg, group));
        let queued = production(list, ctx, factory).expect("a production queue");
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(
            queued.queue[0],
            ProductionEntry {
                unit: tank,
                production_id: 42,
                quantity_total: 1,
                ..ProductionEntry::default()
            }
        );
        assert_eq!(ctx.players.players[HUMAN].money, 900);
    });
}

#[test]
fn cancel_unit_create_refunds_and_leaks_without_a_production_module() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        let tank = ctx.things.find_index(b"Tank").unwrap();
        let group = group_with(list, &[factory]);
        let mut queue = GameMessage::new(MSG_QUEUE_UNIT_CREATE, HUMAN as i32);
        queue
            .append_integer_argument(i32::from(ctx.things.templates[tank].template_id))
            .append_integer_argument(7);
        assert!(send(list, ctx, &queue, group));
        assert_eq!(ctx.players.players[HUMAN].money, 900);
        let mut cancel = GameMessage::new(MSG_CANCEL_UNIT_CREATE, HUMAN as i32);
        cancel.append_integer_argument(7);
        assert!(send(list, ctx, &cancel, group));
        assert!(production(list, ctx, factory).unwrap().queue.is_empty());
        assert_eq!(ctx.players.players[HUMAN].money, 1000);

        // A first selection without a production module returns before the
        // epilogue; the transient group stays in the AI's list.
        let plain = create(list, ctx, b"Tank", HUMAN);
        let leaked = group_with(list, &[plain]);
        let mut cancel = GameMessage::new(MSG_CANCEL_UNIT_CREATE, HUMAN as i32);
        cancel.append_integer_argument(7);
        let mut group = Some(leaked);
        assert!(handle(list, ctx, &cancel, &mut group).unwrap());
        assert_eq!(group, None);
        let kept = list.ai_groups.group(leaked).expect("the leaked group");
        assert_eq!(kept.members(), &[list.objects[plain].id]);
    });
}

#[test]
fn queue_and_cancel_upgrade_refund_and_clear_in_production() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .position(|template| template.name == b"Upgrade_A")
            .unwrap();
        let key = ctx.upgrades.templates[upgrade].name_key;
        let mask = 1u128 << ctx.upgrades.templates[upgrade].mask_bit;
        let group = group_with(list, &[factory]);
        let mut queue = GameMessage::new(MSG_QUEUE_UPGRADE, HUMAN as i32);
        queue
            .append_integer_argument(0)
            .append_integer_argument(key as i32);
        assert!(send(list, ctx, &queue, group));
        assert_eq!(production(list, ctx, factory).unwrap().queue.len(), 1);
        assert_eq!(ctx.players.players[HUMAN].money, 950);
        assert_ne!(ctx.players.players[HUMAN].upgrades_in_progress & mask, 0);

        let mut cancel = GameMessage::new(MSG_CANCEL_UPGRADE, HUMAN as i32);
        cancel.append_integer_argument(key as i32);
        assert!(send(list, ctx, &cancel, group));
        assert!(production(list, ctx, factory).unwrap().queue.is_empty());
        assert_eq!(ctx.players.players[HUMAN].money, 1000);
        assert_eq!(ctx.players.players[HUMAN].upgrades_in_progress & mask, 0);
        assert!(!ctx.players.players[HUMAN]
            .upgrades
            .iter()
            .any(|u| u.template == upgrade));
    });
}

#[test]
fn cancel_dozer_construct_refunds_unless_reconstructing_and_kills() {
    with_game(|list, ctx| {
        ctx.players.players[HUMAN].money = 0;
        let building = create(list, ctx, b"Factory", HUMAN);
        list.objects[building].status |= OBJECT_STATUS_UNDER_CONSTRUCTION;
        let group = group_with(list, &[building]);
        let msg = GameMessage::new(MSG_DOZER_CANCEL_CONSTRUCT, HUMAN as i32);
        assert!(send(list, ctx, &msg, group));
        assert_eq!(ctx.players.players[HUMAN].money, 500);
        assert_eq!(health(&list.objects[building]), 0.0);

        ctx.players.players[HUMAN].money = 0;
        let hole = create(list, ctx, b"Factory", HUMAN);
        list.objects[hole].status |=
            OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_RECONSTRUCTING;
        let group = group_with(list, &[hole]);
        let msg = GameMessage::new(MSG_DOZER_CANCEL_CONSTRUCT, HUMAN as i32);
        assert!(send(list, ctx, &msg, group));
        assert_eq!(ctx.players.players[HUMAN].money, 0, "no rebuild refund");
        assert_eq!(health(&list.objects[hole]), 0.0);
    });
}

#[test]
fn sell_marks_the_structure_for_sale() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        let group = group_with(list, &[factory]);
        let msg = GameMessage::new(MSG_SELL, HUMAN as i32);
        assert!(send(list, ctx, &msg, group));
        assert_ne!(list.objects[factory].status & OBJECT_STATUS_SOLD, 0);
        assert_eq!(list.sell_list.len(), 1);
        assert_eq!(list.sell_list[0].id, list.objects[factory].id);
    });
}

#[test]
fn toggle_overcharge_flips_the_module() {
    with_game(|list, ctx| {
        let plant = create(list, ctx, b"PowerPlant", HUMAN);
        let group = group_with(list, &[plant]);
        let msg = GameMessage::new(MSG_TOGGLE_OVERCHARGE, HUMAN as i32);
        assert!(send(list, ctx, &msg, group));
        let active = |list: &ObjectList| {
            list.objects[plant]
                .modules
                .iter()
                .any(|module| matches!(module.state, ModuleState::Overcharge { active: true }))
        };
        assert!(active(list));
        assert!(send(list, ctx, &msg, group));
        assert!(!active(list));
    });
}

/// `OverchargeBehavior::toggle` goes through `enable`, which wakes the
/// module every frame and adds the template's `EnergyBonus`
/// (`reference/checkouts/ea/GeneralsMD/.../OverchargeBehavior.cpp`). Each
/// update then drains `MaxHealth * 0.3 / 30` = 1 health, and once health is
/// below 97.5% `enable(FALSE)` takes the bonus back and stops the drain.
#[test]
fn toggled_overcharge_drains_every_frame_and_gives_its_power_bonus() {
    with_game(|list, ctx| {
        let plant = create(list, ctx, b"DrainingPlant", HUMAN);
        let health = |list: &ObjectList| {
            list.objects[plant]
                .modules
                .iter()
                .find_map(|module| match &module.state {
                    ModuleState::ActiveBody(body) => Some(body.current_health),
                    _ => None,
                })
                .expect("a body")
        };
        let production = ctx.players.players[HUMAN].energy_production;
        let group = group_with(list, &[plant]);
        let msg = GameMessage::new(MSG_TOGGLE_OVERCHARGE, HUMAN as i32);
        assert!(send(list, ctx, &msg, group));
        assert_eq!(ctx.players.players[HUMAN].energy_production, production + 5);
        // Woken for the next frame, so the toggle's own frame drains nothing.
        update_objects(list, ctx).unwrap();
        assert_eq!(health(list), 100.0);
        let mut drained = vec![];
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            drained.push(health(list));
        }
        assert!(
            (drained[0] - 99.0).abs() < 1e-4
                && (drained[1] - 98.0).abs() < 1e-4
                && (drained[2] - 97.0).abs() < 1e-4,
            "{drained:?}"
        );
        assert_eq!(ctx.players.players[HUMAN].energy_production, production);
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(health(list), drained[2]);
    });
}

#[test]
fn place_beacon_clamps_to_the_extent_and_stops_at_the_cap() {
    with_game(|list, ctx| {
        let beacon = ctx.things.find_index(b"TestBeacon").unwrap();
        let live = |list: &ObjectList| {
            (0..list.objects.len())
                .filter(|&object| list.objects[object].template == beacon)
                .count()
        };
        let mut msg = GameMessage::new(MSG_PLACE_BEACON, HUMAN as i32);
        msg.append_location_argument([1000.0, 1000.0, 0.0]);
        let group = group_with(list, &[]);
        assert!(send(list, ctx, &msg, group));
        assert_eq!(live(list), 1);
        let placed = (0..list.objects.len())
            .find(|&object| list.objects[object].template == beacon)
            .unwrap();
        // `findClosestEdgePoint` moves only the nearest axis: x is clamped
        // toward the map, y is left as requested.
        assert!(list.objects[placed].position[0] < 1000.0);
        assert!(list.objects[placed].position[0] >= 0.0);
        assert_eq!(list.objects[placed].position[1], 1000.0);

        for _ in 0..2 {
            let mut msg = GameMessage::new(MSG_PLACE_BEACON, HUMAN as i32);
            msg.append_location_argument([5.0, 5.0, 0.0]);
            assert!(send(list, ctx, &msg, group));
        }
        assert_eq!(live(list), 3);
        let mut fourth = GameMessage::new(MSG_PLACE_BEACON, HUMAN as i32);
        fourth.append_location_argument([5.0, 5.0, 0.0]);
        assert!(send(list, ctx, &fourth, group));
        assert_eq!(live(list), 3, "maxBeaconsPerPlayer");
    });
}

#[test]
fn remove_beacon_destroys_own_and_leaks_its_group() {
    with_game(|list, ctx| {
        let beacon = create(list, ctx, b"TestBeacon", HUMAN);
        list.selections
            .current_mut(HUMAN)
            .unwrap()
            .add_object_id(list.objects[beacon].id);
        let selection = group_with(list, &[beacon]);
        let msg = GameMessage::new(MSG_REMOVE_BEACON, HUMAN as i32);
        assert!(send(list, ctx, &msg, selection));
        assert_ne!(list.objects[beacon].status & OBJECT_STATUS_DESTROYED, 0);
        // Copying the selection emptied and destroyed the prologue group;
        // the beacon's own group remains, exactly as the original leaks it.
        assert!(list.ai_groups.group(selection).is_none());
        assert_eq!(list.ai_groups.len(), 1);
        assert_eq!(
            list.ai_groups.list()[0].members(),
            &[list.objects[beacon].id]
        );
    });
}

#[test]
fn self_destruct_transfers_assets_to_a_living_mutual_ally() {
    with_game(|list, ctx| {
        let tank = create(list, ctx, b"Tank", HUMAN);
        ctx.players.players[HUMAN].money = 500;
        ctx.players.players[ALLY].money = 0;
        let group = group_with(list, &[]);
        let mut msg = GameMessage::new(MSG_SELF_DESTRUCT, HUMAN as i32);
        msg.append_boolean_argument(true);
        assert!(send(list, ctx, &msg, group));
        assert_eq!(
            Some(list.objects[tank].team),
            ctx.players.players[ALLY].default_team
        );
        assert_eq!(ctx.players.players[ALLY].money, 500);
        assert!(ctx.players.players[HUMAN].is_player_dead);
    });
}

#[test]
fn purchase_science_spends_points() {
    with_game(|list, ctx| {
        let science = ctx.name_keys.name_to_key(b"SCIENCE_Test");
        ctx.players.players[HUMAN].science_purchase_points = 10;
        let group = group_with(list, &[]);
        let mut msg = GameMessage::new(
            oxide_hour_logic::dispatch::economy::MSG_PURCHASE_SCIENCE,
            HUMAN as i32,
        );
        msg.append_integer_argument(science as i32);
        assert!(send(list, ctx, &msg, group));
        assert!(ctx.players.players[HUMAN].has_science(science));
        assert_eq!(ctx.players.players[HUMAN].science_purchase_points, 0);
    });
}

#[test]
fn set_rally_point_without_an_exit_interface_is_a_no_op() {
    with_game(|list, ctx| {
        let tank = create(list, ctx, b"Tank", HUMAN);
        let group = group_with(list, &[]);
        let mut msg = GameMessage::new(MSG_SET_RALLY_POINT, HUMAN as i32);
        msg.append_object_id_argument(list.objects[tank].id)
            .append_location_argument([0.0, 0.0, 0.0]);
        assert!(send(list, ctx, &msg, group));
    });
}

#[test]
fn set_rally_point_constructs_the_basic_human_locomotor() {
    with_game(|list, ctx| {
        let tank = create(list, ctx, b"Tank", HUMAN);
        let before = ctx.random.state();
        let group = group_with(list, &[]);
        let mut msg = GameMessage::new(MSG_SET_RALLY_POINT, HUMAN as i32);
        msg.append_object_id_argument(list.objects[tank].id)
            .append_location_argument([0.0, 0.0, 0.0]);
        assert!(send(list, ctx, &msg, group));

        // `doSetRallyPoint` builds a temporary `LocomotorSet`, adds
        // `BasicHumanLocomotor`, and only then tests the path
        // (`GameLogicDispatch.cpp:137-154`). `Locomotor`'s constructor draws
        // angle, offset increment and the offset-increasing flag.
        let mut expected = Random::from_state(before);
        expected.real_f32(-std::f32::consts::PI / 6.0, std::f32::consts::PI / 6.0);
        expected.real_f32(0.8, 1.2);
        expected.inclusive_i32(0, 1);
        assert_eq!(ctx.random.state(), expected.state());
    });
}

#[test]
fn set_rally_point_stores_per_exit_interface() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        assert!(set_rally_point(list, ctx, factory, [40.0, 10.0, 0.0]));
        assert_eq!(get_rally_point(list, ctx, factory), Some([40.0, 10.0, 0.0]));

        let airfield = create(list, ctx, b"TestAirfield", HUMAN);
        assert!(set_rally_point(list, ctx, airfield, [60.0, 20.0, 0.0]));
        assert_eq!(
            get_rally_point(list, ctx, airfield),
            Some([60.0, 20.0, 0.0])
        );
    });
}

#[test]
fn produced_unit_follows_the_natural_exit_point_then_the_rally_point() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        let rally = [40.0, 10.0, 0.0];
        assert!(set_rally_point(list, ctx, factory, rally));
        let tank = ctx.things.find_index(b"Tank").unwrap();
        let group = group_with(list, &[factory]);
        let mut queue = GameMessage::new(MSG_QUEUE_UNIT_CREATE, HUMAN as i32);
        queue
            .append_integer_argument(i32::from(ctx.things.templates[tank].template_id))
            .append_integer_argument(1);
        assert!(send(list, ctx, &queue, group));

        let mut made = None;
        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
            if let Some(object) =
                (0..list.objects.len()).find(|&object| list.objects[object].template == tank)
            {
                made = Some(object);
                break;
            }
        }
        let made = made.expect("the Tank was never produced");
        let module = list.objects[made]
            .modules
            .iter()
            .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
            .expect("the Tank's AI module");
        let ModuleState::Ai(ai) = &list.objects[made].modules[module].state else {
            unreachable!("an AI module");
        };
        let path = &ai.machine.as_ref().expect("an AI machine").goal_path;
        assert_eq!(path.len(), 2);
        assert_eq!(path[0], [50.0, 0.0, 0.0]);
        // `adjustDestination` moves the rally point to a free cell.
        assert!((path[1][0] - rally[0]).abs() <= 10.0);
        assert!((path[1][1] - rally[1]).abs() <= 10.0);
    });
}

fn produce(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    unit: usize,
) -> usize {
    let group = group_with(list, &[factory]);
    let mut queue = GameMessage::new(MSG_QUEUE_UNIT_CREATE, HUMAN as i32);
    queue
        .append_integer_argument(i32::from(ctx.things.templates[unit].template_id))
        .append_integer_argument(1);
    assert!(send(list, ctx, &queue, group));
    let mut made = None;
    for _ in 0..300 {
        update_objects(list, ctx).unwrap();
        if let Some(object) = (0..list.objects.len()).find(|&object| {
            list.objects[object].template == unit
                && list.objects[object].producer == list.objects[factory].id
        }) {
            made = Some(object);
            break;
        }
    }
    made.expect("the unit was never produced")
}

fn produced_path(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    unit: usize,
) -> Vec<[f32; 3]> {
    let made = produce(list, ctx, factory, unit);
    let module = list.objects[made]
        .modules
        .iter()
        .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[made].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine
        .as_ref()
        .expect("an AI machine")
        .goal_path
        .clone()
}

#[test]
fn queue_exit_uses_the_snapped_natural_point_then_the_rally_point() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"QueueFactory", HUMAN);
        let tank = ctx.things.find_index(b"Tank").unwrap();
        assert!(set_rally_point(list, ctx, factory, [40.0, 10.0, 0.0]));
        let path = produced_path(list, ctx, factory, tank);
        assert_eq!(path.len(), 2);
        // `snapPosition` puts the natural point in its cell.
        assert!((path[0][0] - 50.0).abs() <= 10.0);
        assert!((path[0][1] - 0.0).abs() <= 10.0);
        assert!((path[1][0] - 40.0).abs() <= 10.0);
        assert!((path[1][1] - 10.0).abs() <= 10.0);
    });
}

#[test]
fn supply_exit_uses_the_transformed_natural_point_then_the_rally_point() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"SupplyFactory", HUMAN);
        let tank = ctx.things.find_index(b"Tank").unwrap();
        let rally = [40.0, 10.0, 0.0];
        assert!(set_rally_point(list, ctx, factory, rally));
        let path = produced_path(list, ctx, factory, tank);
        assert_eq!(path, vec![[30.0, 0.0, 0.0], rally]);
    });
}

#[test]
fn helipad_unit_moves_to_the_parking_exits_rally_point() {
    with_game(|list, ctx| {
        let airfield = create(list, ctx, b"TestAirfield", HUMAN);
        let rally = [60.0, 20.0, 0.0];
        assert!(set_rally_point(list, ctx, airfield, rally));
        let heli = ctx.things.find_index(b"HeliTank").unwrap();
        let made = produce(list, ctx, airfield, heli);
        let module = list.objects[made]
            .modules
            .iter()
            .rposition(|module| matches!(module.state, ModuleState::Ai(_)))
            .expect("an AI module");
        let ModuleState::Ai(ai) = &list.objects[made].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = ai.machine.as_ref().expect("an AI machine");
        assert!(machine.goal_path.is_empty());
        assert!((machine.goal_position[0] - rally[0]).abs() <= 10.0);
        assert!((machine.goal_position[1] - rally[1]).abs() <= 10.0);
    });
}

#[test]
fn set_rally_point_message_stores_after_the_quick_path_check() {
    with_game(|list, ctx| {
        let factory = create(list, ctx, b"Factory", HUMAN);
        oxide_hour_logic::object::set_position(list, ctx, factory, [20.0, 20.0, 0.0]).unwrap();
        let group = group_with(list, &[factory]);
        let mut group = Some(group);
        let mut msg = GameMessage::new(MSG_SET_RALLY_POINT, HUMAN as i32);
        msg.append_object_id_argument(list.objects[factory].id)
            .append_location_argument([20.0, 20.0, 0.0]);
        assert!(handle(list, ctx, &msg, &mut group).unwrap());
        assert_eq!(get_rally_point(list, ctx, factory), Some([20.0, 20.0, 0.0]));
    });
}

#[test]
fn queue_upgrade_skips_a_selected_member_without_production() {
    // `AIGroup::queueUpgrade` skips a member with no production update, so
    // a selection of a tank and a factory queues at the factory alone.
    with_game(|list, ctx| {
        let tank = create(list, ctx, b"Tank", HUMAN);
        let factory = create(list, ctx, b"Factory", HUMAN);
        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .position(|template| template.name == b"Upgrade_A")
            .unwrap();
        let key = ctx.upgrades.templates[upgrade].name_key;
        let group = group_with(list, &[tank, factory]);
        let mut queue = GameMessage::new(MSG_QUEUE_UPGRADE, HUMAN as i32);
        queue
            .append_integer_argument(0)
            .append_integer_argument(key as i32);
        assert!(send(list, ctx, &queue, group));
        assert_eq!(production(list, ctx, factory).unwrap().queue.len(), 1);
        assert_eq!(ctx.players.players[HUMAN].money, 950);
    });
}

/// `AIGroup::queueUpgrade` asks `UpgradeCenter::canAffordUpgrade` for each
/// selected member in turn, after the members before it have paid
/// (`GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp:3068-3107`),
/// so a selection queues only as many object upgrades as the money covers.
/// `ProductionUpdate::queueUpgrade` itself does not ask for an object
/// upgrade and would take whatever money is left. Retail 18-13-02 frame
/// 14936: seven selected Humvees and 2,370 credits queue four 500-credit
/// Hellfire drones, which come out together at frame 15085.
#[test]
fn queue_upgrade_skips_selected_members_the_player_cannot_pay_for() {
    with_game(|list, ctx| {
        ctx.players.players[HUMAN].money = 1000;
        let carriers = [
            create(list, ctx, b"KitCarrier", HUMAN),
            create(list, ctx, b"KitCarrier", HUMAN),
            create(list, ctx, b"KitCarrier", HUMAN),
        ];
        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .position(|template| template.name == b"Upgrade_Kit")
            .unwrap();
        let key = ctx.upgrades.templates[upgrade].name_key;
        let group = group_with(list, &carriers);
        let mut queue = GameMessage::new(MSG_QUEUE_UPGRADE, HUMAN as i32);
        queue
            .append_integer_argument(0)
            .append_integer_argument(key as i32);
        assert!(send(list, ctx, &queue, group));
        let queued: Vec<usize> = carriers
            .iter()
            .map(|&carrier| production(list, ctx, carrier).unwrap().queue.len())
            .collect();
        assert_eq!(queued, [1, 1, 0]);
        assert_eq!(ctx.players.players[HUMAN].money, 200);
    });
}
