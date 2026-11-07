//! `Object::doCommandButton`'s remaining button types
//! (`reference/ea-Object.cpp:5419-5547`) and their no-op counterparts in
//! `doCommandButtonAtObject`/`doCommandButtonAtPosition`
//! (`reference/ea-Object.cpp:5548-5758`): `SELL` starts
//! `BuildAssistant::sellObject`, a `FIRE_WEAPON` button with no target
//! attacks the object's own position (the community crash fix), and a
//! `FIRE_WEAPON` button that needs a target does nothing without one.
//! The client-only commands are faithful no-ops. These tests use the real
//! INI, object lifecycle and AI machine.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::{
    do_command_button, do_command_button_at_object, do_command_button_at_position,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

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
Weapon ButtonGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 1
  ClipSize = 2
  ClipReloadTime = 100
  AutoReloadsClip = Yes
End
CommandButton Command_Sell
  Command = SELL
End
CommandButton Command_FireNoTarget
  Command = FIRE_WEAPON
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_FireAtPosition
  Command = FIRE_WEAPON
  Options = NEED_TARGET_POS
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_FireAtEnemyObject
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ENEMY_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_FireAtNeutralObject
  Command = FIRE_WEAPON
  Options = NEED_TARGET_NEUTRAL_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_FireAtAllyObject
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ALLY_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 2
End
CommandButton Command_Guard
  Command = GUARD
End
CommandButton Command_GuardWithoutPursuit
  Command = GUARD_WITHOUT_PURSUIT
End
CommandButton Command_GuardFlyingUnitsOnly
  Command = GUARD_FLYING_UNITS_ONLY
End
CommandButton Command_Waypoints
  Command = WAYPOINTS
End
CommandButton Command_ExitContainer
  Command = EXIT_CONTAINER
End
CommandButton Command_Evacuate
  Command = EVACUATE
End
CommandButton Command_ExecuteRailedTransport
  Command = EXECUTE_RAILED_TRANSPORT
End
CommandButton Command_BeaconDelete
  Command = BEACON_DELETE
End
CommandButton Command_SetRallyPoint
  Command = SET_RALLY_POINT
End
CommandButton Command_ToggleOvercharge
  Command = TOGGLE_OVERCHARGE
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
CommandButton Command_AttackMove
  Command = ATTACK_MOVE
End
CommandButton Command_HijackVehicle
  Command = HIJACK_VEHICLE
End
CommandButton Command_ConvertToCarBomb
  Command = CONVERT_TO_CARBOMB
End
CommandButton Command_SabotageBuilding
  Command = SABOTAGE_BUILDING
End
CommandButton Command_DozerConstructCancel
  Command = DOZER_CONSTRUCT_CANCEL
End
CommandButton Command_CancelUnitBuild
  Command = CANCEL_UNIT_BUILD
End
CommandButton Command_CancelUpgrade
  Command = CANCEL_UPGRADE
End
CommandButton Command_PurchaseScience
  Command = PURCHASE_SCIENCE
End
CommandButton Command_PlaceBeacon
  Command = PLACE_BEACON
End
CommandButton Command_SpecialPowerFromShortcut
  Command = SPECIAL_POWER_FROM_SHORTCUT
End
CommandButton Command_SpecialPowerConstruct
  Command = SPECIAL_POWER_CONSTRUCT
End
CommandButton Command_SpecialPowerConstructFromShortcut
  Command = SPECIAL_POWER_CONSTRUCT_FROM_SHORTCUT
End
CommandButton Command_SelectAllUnitsOfType
  Command = SELECT_ALL_UNITS_OF_TYPE
End
CommandSet ShooterSet
  1 = Command_FireNoTarget
  2 = Command_FireAtPosition
  3 = Command_Guard
  4 = Command_Sell
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
  CommandSet = ShooterSet
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ButtonGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object NoAi
  KindOf = VEHICLE
  VisionRange = 200
  CommandSet = ShooterSet
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ButtonGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object SaleBuilding
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 500
  CommandSet = ShooterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object SaleUnit
  KindOf = VEHICLE
  CommandSet = ShooterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
";

const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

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
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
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
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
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
    f(&mut list, &mut ctx, own);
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

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn ai_module(list: &ObjectList, object: usize) -> Option<usize> {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    let module = ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn weapon(list: &ObjectList, object: usize) -> &iron_dunes_logic::weapon::Weapon {
    let set = &list.objects[object].weapon_set;
    set.weapons[set.current]
        .as_ref()
        .expect("the button's weapon")
}

/// `Object::doCommandButton`'s `SELL` case calls
/// `BuildAssistant::sellObject`, which starts the structure's sale: it is
/// put at 99.9 percent construction, `SOLD` and `UNSELECTABLE`, and enters
/// the sell list. A second press does not add it again.
#[test]
fn a_sell_button_starts_the_structure_s_sale() {
    with_game(|list, ctx, own| {
        let building = spawn(list, ctx, b"SaleBuilding", own, [100.0, 100.0, 0.0]);
        let sell = button(ctx, b"Command_Sell");
        do_command_button(list, ctx, building, sell, CommandSource::Script).unwrap();

        assert_eq!(list.objects[building].construction_percent, 99.9);
        let status = list.objects[building].status;
        assert_ne!(status & OBJECT_STATUS_SOLD, 0);
        assert_ne!(status & OBJECT_STATUS_UNSELECTABLE, 0);
        assert_eq!(list.sell_list.len(), 1);
        assert_eq!(list.sell_list[0].id, list.objects[building].id);
        assert_eq!(list.sell_list[0].sell_frame, 0);

        do_command_button(list, ctx, building, sell, CommandSource::Script).unwrap();
        assert_eq!(list.sell_list.len(), 1, "the sale is not entered twice");
    });
}

/// `BuildAssistant::sellObject` returns at once for a non-structure, so the
/// button does nothing to a vehicle.
#[test]
fn a_sell_button_on_a_non_structure_does_nothing() {
    with_game(|list, ctx, own| {
        let unit = spawn(list, ctx, b"SaleUnit", own, [100.0, 100.0, 0.0]);
        let sell = button(ctx, b"Command_Sell");
        do_command_button(list, ctx, unit, sell, CommandSource::Player).unwrap();
        assert!(list.sell_list.is_empty());
        assert_eq!(
            list.objects[unit].construction_percent,
            CONSTRUCTION_COMPLETE
        );
    });
}

/// The original's `FIRE_WEAPON` branch with neither an object nor a
/// position requirement locks the weapon slot temporarily and calls
/// `aiAttackPosition`. The community fix passes `getPosition()` instead of
/// the crashing null pointer, so the goal is the object's own position.
#[test]
fn a_fire_button_with_no_target_attacks_the_object_s_position() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        do_command_button(
            list,
            ctx,
            shooter,
            button(ctx, b"Command_FireNoTarget"),
            CommandSource::Script,
        )
        .unwrap();

        let set = &list.objects[shooter].weapon_set;
        assert_eq!(set.current, 0);
        assert_eq!(set.lock, WeaponLock::Temporarily);
        let goal = machine(list, shooter).goal_position;
        assert_eq!(goal, [100.0, 100.0, 0.0]);
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        let attack = attack_state(list, shooter);
        assert_eq!(attack.original_victim_pos, [100.0, 100.0, 0.0]);
        assert_eq!(attack.approach_move.goal_position, [100.0, 100.0, 0.0]);
        assert_eq!(attack.stage, AttackStage::Approach);
        assert_eq!(weapon(list, shooter).max_shot_count, 2);
    });
}

/// A `FIRE_WEAPON` button that needs a position or an enemy, neutral or ally
/// object has no target here: the original only debug-crashes and returns,
/// leaving the weapon and AI untouched.
#[test]
fn a_fire_button_that_needs_a_target_does_nothing_without_one() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for name in [
            b"Command_FireAtPosition".as_slice(),
            b"Command_FireAtEnemyObject",
            b"Command_FireAtNeutralObject",
            b"Command_FireAtAllyObject",
        ] {
            do_command_button(list, ctx, shooter, button(ctx, name), CommandSource::Script)
                .unwrap();
            assert_eq!(
                list.objects[shooter].weapon_set.lock,
                WeaponLock::NotLocked,
                "{}",
                String::from_utf8_lossy(name)
            );
            assert!(
                matches!(machine(list, shooter).state, AiStateId::Idle),
                "{}",
                String::from_utf8_lossy(name)
            );
        }
    });
}

/// The no-target `FIRE_WEAPON` branch is inside the original's `if (ai)`;
/// without an AI module the button does nothing.
#[test]
fn a_no_target_fire_button_without_an_ai_does_nothing() {
    with_game(|list, ctx, own| {
        let no_ai = spawn(list, ctx, b"NoAi", own, [100.0, 100.0, 0.0]);
        do_command_button(
            list,
            ctx,
            no_ai,
            button(ctx, b"Command_FireNoTarget"),
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(list.objects[no_ai].weapon_set.lock, WeaponLock::NotLocked);
        assert!(ai_module(list, no_ai).is_none());
    });
}

/// `SELL` and the client-only guard are listed among the buttons that
/// `doCommandButtonAtObject` and `doCommandButtonAtPosition` do nothing
/// for, even with a valid target or position.
#[test]
fn sell_and_guard_buttons_at_a_target_do_nothing() {
    with_game(|list, ctx, own| {
        let building = spawn(list, ctx, b"SaleBuilding", own, [100.0, 100.0, 0.0]);
        let shooter = spawn(list, ctx, b"Shooter", own, [120.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let sell = button(ctx, b"Command_Sell");
        let guard = button(ctx, b"Command_Guard");

        do_command_button_at_object(list, ctx, building, sell, building, CommandSource::Script)
            .unwrap();
        do_command_button_at_position(
            list,
            ctx,
            building,
            sell,
            [140.0, 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        assert!(list.sell_list.is_empty());

        do_command_button_at_object(list, ctx, shooter, guard, building, CommandSource::Script)
            .unwrap();
        do_command_button_at_position(
            list,
            ctx,
            shooter,
            guard,
            [140.0, 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(list.objects[shooter].weapon_set.lock, WeaponLock::NotLocked);
        assert!(matches!(machine(list, shooter).state, AiStateId::Idle));
    });
}

/// The remaining stock commands `Object::doCommandButton` has no logic for
/// (the original groups them under "Feel free to implement object based
/// command buttons" or leaves them to the control bar) do nothing.
#[test]
fn client_only_command_buttons_do_nothing() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        for name in [
            b"Command_Guard".as_slice(),
            b"Command_GuardWithoutPursuit",
            b"Command_GuardFlyingUnitsOnly",
            b"Command_Waypoints",
            b"Command_ExitContainer",
            b"Command_Evacuate",
            b"Command_ExecuteRailedTransport",
            b"Command_BeaconDelete",
            b"Command_SetRallyPoint",
            b"Command_ToggleOvercharge",
            b"Command_CombatDrop",
            b"Command_AttackMove",
            b"Command_HijackVehicle",
            b"Command_ConvertToCarBomb",
            b"Command_SabotageBuilding",
            b"Command_DozerConstructCancel",
            b"Command_CancelUnitBuild",
            b"Command_CancelUpgrade",
            b"Command_PurchaseScience",
            b"Command_PlaceBeacon",
            b"Command_SpecialPowerFromShortcut",
            b"Command_SpecialPowerConstruct",
            b"Command_SpecialPowerConstructFromShortcut",
            b"Command_SelectAllUnitsOfType",
        ] {
            let Some(button) = ctx.commands.find_button(name) else {
                panic!("missing button {}", String::from_utf8_lossy(name));
            };
            do_command_button(list, ctx, shooter, button, CommandSource::Script).unwrap();
            assert_eq!(
                list.objects[shooter].weapon_set.lock,
                WeaponLock::NotLocked,
                "{}",
                String::from_utf8_lossy(name)
            );
            assert!(
                matches!(machine(list, shooter).state, AiStateId::Idle),
                "{}",
                String::from_utf8_lossy(name)
            );
        }
    });
}
