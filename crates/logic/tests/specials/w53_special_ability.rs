// Wave 53: `SpecialAbilityUpdate`'s owner-death cleanup for stock charges,
// based on EA's SpecialAbilityUpdate.cpp; see
// reference/ea-SpecialAbilityUpdate.cpp:603-624 and :1922-2008.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The stock Colonel Burton remote- and timed-charge values from
/// `WeaponObjects.ini` and `AmericaInfantry.ini`: 5500 frames to unpack,
/// eight remote charges that do not persist when their owner dies, and ten
/// timed charges that do. The abilities start in range and do not flee (test
/// adaptations from the stock zero range and 100-unit flee); the cleanup under
/// test does not depend on either.
const OBJECTS: &str = r#"
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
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
SpecialPower RemoteCharges
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 0
End
SpecialPower TimedCharges
  Enum = SPECIAL_TIMED_CHARGES
  ReloadTime = 0
End
Object RemoteCharge
  KindOf = PROJECTILE MINE NO_COLLIDE
  Body = HighlanderBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
  End
End
Object TimedCharge
  KindOf = PROJECTILE MINE NO_COLLIDE
  Body = HighlanderBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Behavior = LifetimeUpdate ModuleTag_Life
    MinLifetime = 20000
    MaxLifetime = 20000
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
  End
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object RemoteBomber
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = RemoteCharges
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = RemoteCharges
    StartAbilityRange = 150.0
    ApproachRequiresLOS = No
    NeedToFaceTarget = No
    PreparationTime = 0
    SpecialObject = RemoteCharge
    MaxSpecialObjects = 8
    SpecialObjectsPersistWhenOwnerDies = No
    AlwaysValidateSpecialObjects = Yes
    SpecialObjectsPersistent = Yes
    UniqueSpecialObjectTargets = Yes
    UnpackTime = 5500
    PackTime = 0
    SkipPackingWithNoTarget = Yes
    FlipOwnerAfterUnpacking = Yes
    FleeRangeAfterCompletion = 0.0
    LoseStealthOnTrigger = Yes
    PreTriggerUnstealthTime = 5000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TimedBomber
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = TimedCharges
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = TimedCharges
    StartAbilityRange = 150.0
    ApproachRequiresLOS = No
    NeedToFaceTarget = No
    PreparationTime = 0
    SpecialObject = TimedCharge
    MaxSpecialObjects = 10
    SpecialObjectsPersistWhenOwnerDies = Yes
    SpecialObjectsPersistent = Yes
    UniqueSpecialObjectTargets = Yes
    UnpackTime = 5500
    PackTime = 0
    SkipPackingWithNoTarget = Yes
    FlipOwnerAfterUnpacking = Yes
    FleeRangeAfterCompletion = 0.0
    LoseStealthOnTrigger = Yes
    PreTriggerUnstealthTime = 5000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
"#;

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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// The human's team, the remote and timed bombers, and a bunker they both
/// charge, inside the abilities' start range.
fn with_game(f: impl FnOnce(&mut ObjectList, &mut NewObjectContext<'_>, [usize; 3])) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let team = players.players[human].default_team.unwrap();
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    let remote = new_object(
        &mut list,
        &mut ctx,
        data.things.find_index(b"RemoteBomber").unwrap(),
        Some(team),
        0,
    )
    .unwrap();
    let timed = new_object(
        &mut list,
        &mut ctx,
        data.things.find_index(b"TimedBomber").unwrap(),
        Some(team),
        0,
    )
    .unwrap();
    let bunker = new_object(
        &mut list,
        &mut ctx,
        data.things.find_index(b"Bunker").unwrap(),
        Some(team),
        0,
    )
    .unwrap();
    for at in [remote, timed] {
        set_position(&mut list, &ctx, at, [250.0, 300.0, 0.0]).unwrap();
    }
    set_position(&mut list, &ctx, bunker, [300.0, 300.0, 0.0]).unwrap();
    oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, [remote, timed, bunker]);
}

fn special_ability_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn special_object_ids(list: &ObjectList, object: usize, module: usize) -> Vec<u32> {
    let ModuleState::SpecialAbility(state) = &list.objects[object].modules[module].state else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state.special_object_ids.clone()
}

/// The production entry point: `doSpecialPowerAtObject` runs the stock unpack
/// and places the charge; return the charge's template index and object id.
fn place_charge(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bomber: usize,
    target: usize,
    power: &[u8],
    charge_template: &[u8],
) -> (usize, u32) {
    let template = ctx.things.find_index(charge_template).unwrap();
    do_special_power_at_object(list, ctx, bomber, power, target).unwrap();
    for _ in 0..6000 {
        if let Some(charge) = list
            .objects
            .iter()
            .position(|o| o.template == template && !o.effectively_dead)
        {
            return (charge, list.objects[charge].id);
        }
        update_objects(list, ctx).unwrap();
    }
    panic!("the stock 5500-frame unpack placed a charge");
}

fn kill_owner(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    attempt_damage(
        list,
        ctx,
        object,
        &DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 1000.0,
            kill: true,
            status_type: 0,
        },
    )
    .unwrap();
    assert!(list.objects[object].effectively_dead);
}

/// `~SpecialAbilityUpdate` calls `onExit(TRUE)`, which in turn calls
/// `killSpecialObjects` for a persistent special object whose
/// `SpecialObjectsPersistWhenOwnerDies` is false. Stock remote C4 sets
/// exactly that pair of fields and `AlwaysValidateSpecialObjects = Yes`, so
/// the dormant ability still updates every frame and can clean up.
#[test]
fn remote_charges_are_removed_when_their_owner_dies() {
    with_game(|list, ctx, [bomber, _, target]| {
        let (charge, charge_id) =
            place_charge(list, ctx, bomber, target, b"RemoteCharges", b"RemoteCharge");
        let module = special_ability_module(list, bomber);
        let bomber_id = list.objects[bomber].id;
        assert_eq!(special_object_ids(list, bomber, module), [charge_id]);
        assert!(!list.objects[charge].effectively_dead);

        kill_owner(list, ctx, bomber);
        update_objects(list, ctx).unwrap();

        assert!(
            list.find(charge_id)
                .is_none_or(|charge| list.objects[charge].effectively_dead),
            "the remote charge does not outlive its owner"
        );
        // The owner itself is removed by its `DestroyDie` in the same frame;
        // its ability state, with the now-cleared list, is gone with it.
        assert!(list.find(bomber_id).is_none());
    });
}

/// A timed C4's stock `SpecialObjectsPersistWhenOwnerDies = Yes` keeps it in
/// the world after its owner dies; the same cleanup must leave it alone.
#[test]
fn timed_charges_persist_when_their_owner_dies() {
    with_game(|list, ctx, [_, bomber, target]| {
        let (charge, charge_id) =
            place_charge(list, ctx, bomber, target, b"TimedCharges", b"TimedCharge");
        assert!(!list.objects[charge].effectively_dead);

        kill_owner(list, ctx, bomber);
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }

        let charge = list
            .find(charge_id)
            .expect("the timed charge persists when its owner dies");
        assert!(!list.objects[charge].effectively_dead);
    });
}

/// `AlwaysValidateSpecialObjects` is the reason retail can keep the remote
/// charge ability asleep-but-updating: once a tracked charge is gone, the
/// module keeps the count of the live special objects, not the stale ids.
#[test]
fn a_dormant_always_validate_ability_drops_a_gone_special_object() {
    with_game(|list, ctx, [bomber, _, target]| {
        let (charge, charge_id) =
            place_charge(list, ctx, bomber, target, b"RemoteCharges", b"RemoteCharge");
        let module = special_ability_module(list, bomber);
        // The stock remote-charge ability is not active after placing a charge
        // (PackTime is zero and the place trigger finished it).
        let ModuleState::SpecialAbility(state) = &list.objects[bomber].modules[module].state else {
            unreachable!("a SpecialAbilityUpdate")
        };
        assert!(!state.active);
        assert_eq!(state.special_object_ids, [charge_id]);

        oxide_hour_logic::destroy::destroy_object(list, ctx, charge).unwrap();
        // The end-of-frame destroy pass removes the tracked object; the next
        // update must drop its stale id before the inactive early return,
        // because the original validates first in `update`.
        oxide_hour_logic::destroy::process_destroy_list(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(special_object_ids(list, bomber, module).is_empty());
    });
}

/// `~SpecialAbilityUpdate` is a destructor: a live owner removed directly
/// (sell, script or `destroyObject`) runs `onExit(TRUE)` as it leaves the
/// world, even though its dormant ability never gets a dead update. The
/// stock remote C4 is removed; the timed C4's `Yes` keeps it.
#[test]
fn remote_charges_are_removed_when_their_owner_is_destroyed_directly() {
    with_game(|list, ctx, [bomber, _, target]| {
        let (charge, charge_id) =
            place_charge(list, ctx, bomber, target, b"RemoteCharges", b"RemoteCharge");
        let bomber_id = list.objects[bomber].id;
        assert!(!list.objects[charge].effectively_dead);

        oxide_hour_logic::destroy::destroy_object(list, ctx, bomber).unwrap();
        update_objects(list, ctx).unwrap();

        assert!(
            list.find(charge_id)
                .is_none_or(|charge| list.objects[charge].effectively_dead),
            "the destructor removes the remote charge with its owner"
        );
        assert!(list.find(bomber_id).is_none());
    });
}

/// The same destructor leaves a timed charge that persists when its owner
/// dies alone.
#[test]
fn timed_charges_persist_when_their_owner_is_destroyed_directly() {
    with_game(|list, ctx, [_, bomber, target]| {
        let (_charge, charge_id) =
            place_charge(list, ctx, bomber, target, b"TimedCharges", b"TimedCharge");
        let bomber_id = list.objects[bomber].id;

        oxide_hour_logic::destroy::destroy_object(list, ctx, bomber).unwrap();
        update_objects(list, ctx).unwrap();

        assert!(list.find(bomber_id).is_none());
        let charge = list
            .find(charge_id)
            .expect("the timed charge outlives a directly destroyed owner");
        assert!(!list.objects[charge].effectively_dead);
    });
}

/// The behavior module data is still the stock one, as parsed by the data
/// crate: an ability kind outside the original's switches is the only one
/// that still reaches the explicit stop.
#[test]
fn the_stock_charge_ability_data_is_persistent_with_its_owner_death_flags() {
    with_game(|list, ctx, [remote, timed, _target]| {
        for (object, persistent_when_owner_dies, max) in [(remote, false, 8), (timed, true, 10)] {
            let module = special_ability_module(list, object);
            let ModuleKind::Behavior(nugget) = list.objects[object].modules[module].kind else {
                unreachable!("a behavior")
            };
            let data = &ctx.things.module_data
                [ctx.things.templates[list.objects[object].template].behavior_modules[nugget].data]
                .data;
            let ModuleData::SpecialAbilityUpdate(data) = data else {
                unreachable!("a SpecialAbilityUpdate")
            };
            assert!(data.special_objects_persistent);
            assert_eq!(
                data.special_objects_persist_when_owner_dies,
                persistent_when_owner_dies
            );
            assert_eq!(data.max_special_objects, max);
        }
    });
}
