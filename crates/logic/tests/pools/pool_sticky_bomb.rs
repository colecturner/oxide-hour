// Focused tests for `StickyBombUpdate::initStickyBomb` placement, based on
// EA's StickyBombUpdate.cpp; see reference/ea-StickyBombUpdate.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::special_power::{do_special_power, do_special_power_at_object};
use oxide_hour_logic::sticky_bomb::{place_on_target, set_boobytrapped};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::{partition, pathfind};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = r#"
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
SpecialPower RemoteCharges
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 0
End
SpecialPower BlastCharges
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 0
End
Weapon RemoteBlast
  PrimaryDamage = 500.0
  PrimaryDamageRadius = 10.0
End
Object Bomber
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End

Object BlastTarget
  KindOf = INFANTRY
  ExperienceValue = 7 7 7 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End

Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Geometry = BOX
  GeometryMajorRadius = 20.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
End

Object Truck
  KindOf = VEHICLE
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
End

Object Saboteur
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Stride
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = RemoteCharges
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = RemoteCharges
    StartAbilityRange = 150
    PreparationTime = 0
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = RemoteCharge
    MaxSpecialObjects = 8
    SpecialObjectsPersistent = Yes
    SkipPackingWithNoTarget = Yes
    LoseStealthOnTrigger = Yes
    FleeRangeAfterCompletion = 100
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End

Object Boomer
  KindOf = INFANTRY
  IsTrainable = Yes
  ExperienceRequired = 0 10 20 30
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Stride
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BlastCharges
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = BlastCharges
    StartAbilityRange = 150
    PreparationTime = 0
    UnpackTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = BlastCharge
    MaxSpecialObjects = 8
    SpecialObjectsPersistent = Yes
    SkipPackingWithNoTarget = Yes
    FleeRangeAfterCompletion = 100
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End

Object RemoteCharge
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5.0
  End
End

Object BlastCharge
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5.0
    GeometryBasedDamageWeapon = RemoteBlast
  End
End

Object MineCharge
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1.0
    InitialHealth = 1.0
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5.0
  End
  UnitSpecificSounds
    UnitBombPing = TestBombTick
  End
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
    for name in ["Player_0", "Player_1"] {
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

struct Ids {
    bomber: usize,
    bunker: usize,
    truck: usize,
    bomb: usize,
}

fn with_game(f: impl FnOnce(&mut ObjectList, &mut NewObjectContext<'_>, Ids)) {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let team = players.players[1].default_team;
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
    pathfind::new_map(&mut list, &ctx);
    let ids = Ids {
        bomber: data.things.find_index(b"Bomber").unwrap(),
        bunker: data.things.find_index(b"Bunker").unwrap(),
        truck: data.things.find_index(b"Truck").unwrap(),
        bomb: data.things.find_index(b"MineCharge").unwrap(),
    };
    let bomber = new_object(&mut list, &mut ctx, ids.bomber, team, 0).unwrap();
    let bunker = new_object(&mut list, &mut ctx, ids.bunker, team, 0).unwrap();
    let truck = new_object(&mut list, &mut ctx, ids.truck, team, 0).unwrap();
    set_position(&mut list, &ctx, bomber, [100.0, 100.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, bunker, [300.0, 300.0, 0.0]).unwrap();
    set_position(&mut list, &ctx, truck, [300.0, 300.0, 0.0]).unwrap();
    partition::update(&mut list, &mut ctx).unwrap();
    f(
        &mut list,
        &mut ctx,
        Ids {
            bomber,
            bunker,
            truck,
            bomb: ids.bomb,
        },
    );
}

/// `StickyBombUpdate::update` plays the template's `UnitBombPing` on the
/// bomb once a second, as its ping frame comes round.
#[test]
fn a_charge_pings_its_unit_bomb_ping_once_a_second() {
    use oxide_hour_logic::fx_events::FxEvent;
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team;
        let bomb = new_object(list, ctx, ids.bomb, team, 0).unwrap();
        assert!(place_on_target(list, ctx, bomb, ids.truck, Some(ids.bomber)).unwrap());
        let id = list.objects[bomb].id;
        let mut pings = Vec::new();
        for frame in 1..=95 {
            ctx.frame = frame;
            list.fx_events.clear();
            update_objects(list, ctx).unwrap();
            for e in &list.fx_events.0 {
                if let FxEvent::Sound {
                    event,
                    object: Some(o),
                    ..
                } = e
                {
                    if *o == id && event.as_slice() == b"TestBombTick" {
                        pings.push(frame);
                    }
                }
            }
        }
        assert!(pings.len() >= 3, "{pings:?}");
        assert!(pings.windows(2).all(|w| w[1] - w[0] == 30), "{pings:?}");
    });
}

#[test]
fn an_immobile_targets_charge_stays_where_its_bomber_was() {
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team;
        let bomb = new_object(list, ctx, ids.bomb, team, 0).unwrap();
        assert!(place_on_target(list, ctx, bomb, ids.bunker, Some(ids.bomber)).unwrap());
        // The bomber's ground position, not the structure's centre.
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.0]);
        assert_eq!(list.objects[bomb].producer, list.objects[ids.bunker].id);
        // It stays on the ground there as the immobile target is updated.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.0]);
    });
}

#[test]
fn a_mobile_targets_charge_rides_it_even_when_a_bomber_placed_it() {
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team;
        let bomb = new_object(list, ctx, ids.bomb, team, 0).unwrap();
        assert!(place_on_target(list, ctx, bomb, ids.truck, Some(ids.bomber)).unwrap());
        assert_eq!(list.objects[bomb].position, [300.0, 300.0, 5.0]);
        set_position(list, ctx, ids.truck, [320.0, 300.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[bomb].position, [320.0, 300.0, 5.0]);
    });
}

#[test]
fn a_charge_without_a_bomber_rides_an_immobile_target() {
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team;
        let bomb = new_object(list, ctx, ids.bomb, team, 0).unwrap();
        // The script path passes a specific position; with neither, `bomber`
        // null takes the ordinary offset branch even on an immobile target.
        assert!(place_on_target(list, ctx, bomb, ids.bunker, None).unwrap());
        assert_eq!(list.objects[bomb].position, [300.0, 300.0, 5.0]);
    });
}

#[test]
fn a_charge_without_a_sticky_bomb_module_is_reported() {
    with_game(|list, ctx, ids| {
        // The bunker is not a charge: there is no module to initialise.
        assert!(!place_on_target(list, ctx, ids.bunker, ids.bunker, None).unwrap());
    });
}

#[test]
fn a_scripted_booby_trap_is_placed_on_the_target() {
    with_game(|list, ctx, ids| {
        let before = list.objects.len();
        set_boobytrapped(list, ctx, b"MineCharge", ids.truck).unwrap();
        let bomb = before;
        // A cylinder has no perimeter offset, so the charge is at the
        // truck's own position, on the ground; the script path does not use
        // the bomber's position.
        assert_eq!(list.objects[bomb].position, [300.0, 300.0, 0.0]);
        assert_eq!(list.objects[bomb].producer, list.objects[ids.truck].id);
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[bomb].position, [300.0, 300.0, 5.0]);
    });
}

/// The production entry point: `SpecialAbilityUpdate::triggerAbilityEffect`
/// makes the module's special object and calls `initStickyBomb`, and a
/// no-target remote trigger detonates the charges already made.
#[test]
fn a_remote_charge_ability_makes_its_charge_and_detonates_it() {
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team.unwrap();
        let saboteur = new_object(
            list,
            ctx,
            ctx.things.find_index(b"Saboteur").unwrap(),
            Some(team),
            0,
        )
        .unwrap();
        set_position(list, ctx, saboteur, [300.0, 300.0, 0.0]).unwrap();
        let charge_template = ctx.things.find_index(b"RemoteCharge").unwrap();

        do_special_power_at_object(list, ctx, saboteur, b"RemoteCharges", ids.truck).unwrap();
        // The ability wakes for the frame after the one that initiated it.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();

        let charge = list
            .objects
            .iter()
            .position(|o| o.template == charge_template)
            .expect("the ability made a charge");
        let charge_id = list.objects[charge].id;
        assert_eq!(list.objects[charge].producer, list.objects[ids.truck].id);
        assert_eq!(list.objects[charge].position, [300.0, 300.0, 5.0]);
        let module = list.objects[saboteur]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
            .expect("a SpecialAbilityUpdate");
        let ModuleState::SpecialAbility(state) = &list.objects[saboteur].modules[module].state
        else {
            unreachable!("a SpecialAbilityUpdate")
        };
        assert_eq!(state.special_object_ids, [charge_id]);

        // A no-target remote trigger detonates the tracked charges.
        do_special_power(list, ctx, saboteur, b"RemoteCharges").unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        // `StickyBombUpdate::detonate` kills the charge; the dead object may
        // stay in the list until its death modules finish.
        if let Some(charge) = list.find(charge_id) {
            assert!(list.objects[charge].effectively_dead);
        }
    });
}

fn status_bit(list: &ObjectList, object: usize, name: &str) -> bool {
    list.objects[object].status & oxide_hour_logic::death::status_bit(name) != 0
}

/// Run frames until `done`, at most `limit` updates; whether it is.
fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    limit: u32,
    mut done: impl FnMut(&ObjectList) -> bool,
) -> bool {
    for _ in 0..limit {
        if done(list) {
            return true;
        }
        update_objects(list, ctx).unwrap();
    }
    done(list)
}

/// `createSpecialObject` gives the charge to the ability's owner as its
/// experience sink, so a remote charge's kill credits that owner.
#[test]
fn a_charge_kill_credits_the_ability_owners_experience() {
    with_game(|list, ctx, _ids| {
        let owner_team = ctx.players.players[1].default_team.unwrap();
        // Only `Player_0` and `Player_1` are in use: the neutral player is 0.
        let enemy_team = ctx.players.players[2].default_team.unwrap();
        ctx.players.players[1]
            .relations
            .insert(2, Relationship::Enemies);
        let boomer = new_object(
            list,
            ctx,
            ctx.things.find_index(b"Boomer").unwrap(),
            Some(owner_team),
            0,
        )
        .unwrap();
        let victim = new_object(
            list,
            ctx,
            ctx.things.find_index(b"BlastTarget").unwrap(),
            Some(enemy_team),
            0,
        )
        .unwrap();
        set_position(list, ctx, boomer, [260.0, 300.0, 0.0]).unwrap();
        set_position(list, ctx, victim, [300.0, 300.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();

        do_special_power_at_object(list, ctx, boomer, b"BlastCharges", victim).unwrap();
        let charge_template = ctx.things.find_index(b"BlastCharge").unwrap();
        assert!(run_until(list, ctx, 10, |list| {
            list.objects
                .iter()
                .any(|o| o.template == charge_template && !o.effectively_dead)
        }));
        let charge = list
            .objects
            .iter()
            .position(|o| o.template == charge_template)
            .expect("the ability made a charge");
        // The link EA sets after position and orientation.
        assert_eq!(
            list.objects[charge].experience_sink,
            list.objects[boomer].id
        );

        // A targetless trigger detonates it; the blast kills the victim.
        do_special_power(list, ctx, boomer, b"BlastCharges").unwrap();
        assert!(run_until(list, ctx, 10, |list| {
            list.objects[victim].effectively_dead
        }));
        // The victim's ExperienceValue, through the charge's sink.
        assert_eq!(list.objects[boomer].experience, 7);
        assert_eq!(list.objects[boomer].veterancy_level, 0);
    });
}

/// `okToLoseStealth` is true for a placement but false when the targetless
/// trigger blows up charges already placed: only the placement reveals a
/// `LoseStealthOnTrigger` user.
#[test]
fn a_remote_detonation_does_not_reveal_a_lose_stealth_on_trigger_saboteur() {
    with_game(|list, ctx, ids| {
        let team = ctx.players.players[1].default_team.unwrap();
        let saboteur = new_object(
            list,
            ctx,
            ctx.things.find_index(b"Saboteur").unwrap(),
            Some(team),
            0,
        )
        .unwrap();
        set_position(list, ctx, saboteur, [300.0, 300.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        // Innate stealth engages first.
        assert!(run_until(list, ctx, 10, |list| {
            status_bit(list, saboteur, "STEALTHED")
        }));
        assert!(!status_bit(list, saboteur, "DETECTED"));

        do_special_power_at_object(list, ctx, saboteur, b"RemoteCharges", ids.truck).unwrap();
        let charge_template = ctx.things.find_index(b"RemoteCharge").unwrap();
        assert!(run_until(list, ctx, 10, |list| {
            list.objects
                .iter()
                .any(|o| o.template == charge_template && !o.effectively_dead)
        }));
        let charge = list
            .objects
            .iter()
            .position(|o| o.template == charge_template)
            .expect("the ability made a charge");
        let charge_id = list.objects[charge].id;
        // Placing a charge is a revealing trigger.
        assert!(run_until(list, ctx, 5, |list| {
            status_bit(list, saboteur, "DETECTED")
        }));

        // Once the reveal has expired and stealth has resumed, detonate the
        // charge: it must not reveal the saboteur again.
        assert!(run_until(list, ctx, 60, |list| {
            !status_bit(list, saboteur, "DETECTED") && status_bit(list, saboteur, "STEALTHED")
        }));
        do_special_power(list, ctx, saboteur, b"RemoteCharges").unwrap();
        assert!(run_until(list, ctx, 5, |list| {
            list.find(charge_id)
                .is_none_or(|charge| list.objects[charge].effectively_dead)
        }));
        // The stealth module applies a reveal on the frame after it is set.
        update_objects(list, ctx).unwrap();
        assert!(
            !status_bit(list, saboteur, "DETECTED"),
            "blowing up the charges must not reveal the saboteur"
        );
        assert!(status_bit(list, saboteur, "STEALTHED"));
    });
}
