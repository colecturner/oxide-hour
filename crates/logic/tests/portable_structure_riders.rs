//! A mobile portable structure that can attack rides on its container and
//! cannot steer it. `AIAttackState` gives that rider a `ContinueState` for
//! `CHASE_TARGET` that waits for the victim to come back into range instead
//! of pursuing. A Helix's own portable structure is not enclosed, so its
//! aim asks the weapon's normal range check rather than a fire point.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::body::{health, BodyGlobals};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  Surfaces = GROUND
  Speed = 30
  Acceleration = 100
  Braking = 100
  TurnRate = 360
  MinSpeed = 1
  MinTurnSpeed = 0
End
Weapon LongGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
End
Weapon ShortGun
  AttackRange = 40.0
  PrimaryDamage = 10.0
End
Weapon DelayedGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  PreAttackDelay = 2000
End
Object OverlordRider
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK ATTACK_NEEDS_LINE_OF_SIGHT
  TransportSlotCount = 1
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY LongGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object DelayedRider
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 1
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY DelayedGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object DelayedCarrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = DelayedRider
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 5.0
End
Object MobileRider
  KindOf = VEHICLE CAN_ATTACK
  CrusherLevel = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY LongGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
    End
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 5.0
End
Object Carrier
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
    PassengersAllowedToFire = Yes
    PayloadTemplateName = OverlordRider
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 5.0
End
Object Helix
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300.0
    InitialHealth = 300.0
  End
  Behavior = HelixContain ModuleTag_Contain
    Slots = 5
    AllowInsideKindOf = INFANTRY VEHICLE PORTABLE_STRUCTURE
    PassengersAllowedToFire = No
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 8.0
  GeometryHeight = 6.0
End
Object HelixGattlingCannon
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 1
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY LongGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object HelixGattlingCannonShort
  KindOf = PORTABLE_STRUCTURE CAN_ATTACK
  TransportSlotCount = 1
  Body = StructureBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY ShortGun
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Geometry = BOX
  GeometryMajorRadius = 6.0
  GeometryMinorRadius = 6.0
  GeometryHeight = 8.0
End
Object Target
  KindOf = VEHICLE
  CrushableLevel = 0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
  GeometryHeight = 5.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A neutral player and a computer `Player_1`, both America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.ai_data.ai_crushes_infantry = true;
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

/// Runs `f` with a flat map, the player's team and player 0's team.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let mine = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
    // The pursuit test needs a computer crusher; `PlayerList::new_game`
    // otherwise makes the first side after the neutral one human.
    players.players[1].set_player_type(PlayerType::Computer, false, false);
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 81,
        height: 81,
        data: vec![0; 81 * 81],
        boundaries: vec![(80, 80)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    f(&mut list, &mut ctx, mine, theirs);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn contained(list: &ObjectList, object: usize) -> Vec<usize> {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                m.state,
                ModuleState::Transport(_) | ModuleState::Overlord(_)
            )
        })
        .expect("a contain module");
    match &list.objects[object].modules[module].state {
        ModuleState::Transport(contain) | ModuleState::Overlord(contain) => {
            contain.contained.clone()
        }
        _ => unreachable!("a contain module"),
    }
}

fn attacker_stage(list: &ObjectList, object: usize) -> Option<AttackStage> {
    let module = pathfind::ai_module(list, object)?;
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        return None;
    };
    let state = &ai.machine.as_ref()?.state;
    match state {
        AiStateId::Attack(attack) => Some(attack.stage),
        AiStateId::AttackMoveTo(state) => state.attack.as_ref().map(|a| a.stage),
        AiStateId::Hunt(state) => state.attack.as_ref().map(|a| a.stage),
        AiStateId::Guard(state) => state.attack.as_ref().map(|a| a.stage),
        AiStateId::FollowWaypointPath(state) => state.attack.as_ref().map(|a| a.stage),
        _ => None,
    }
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

#[test]
fn a_mobile_portable_structure_rider_waits_in_aim_instead_of_pursuing() {
    with_game(|list, ctx, mine, theirs| {
        let carrier = spawn(list, ctx, b"Carrier", mine, [100.0, 100.0, 0.0]);
        let rider = contained(list, carrier)[0];
        let victim = spawn(list, ctx, b"Target", theirs, [180.0, 100.0, 0.0]);
        set_position(list, ctx, rider, [100.0, 100.0, 0.0]).unwrap();
        for _ in 0..2 {
            update(list, ctx);
        }
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
        let full = health(&list.objects[victim]);

        ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            update(list, ctx);
            if health(&list.objects[victim]) < full {
                break;
            }
        }
        assert!(health(&list.objects[victim]) < full, "the rider fired");

        // The victim leaves the portable structure's weapon range.
        set_position(list, ctx, victim, [320.0, 100.0, 0.0]).unwrap();
        // A pending fire state may finish its transition first.
        update(list, ctx);
        assert_ne!(attacker_stage(list, rider), Some(AttackStage::Pursue));
        for _ in 0..7 {
            update(list, ctx);
            // Not a single frame was spent pursuing: a rider cannot steer
            // its container, and `CHASE_TARGET` only waits.
            assert_eq!(attacker_stage(list, rider), Some(AttackStage::Aim));
        }
        assert_eq!(list.objects[rider].contained_by, Some(carrier));
    });
}

#[test]
fn a_mobile_portable_structure_rider_does_not_fire_when_its_victim_leaves_during_the_pre_attack_delay(
) {
    with_game(|list, ctx, mine, theirs| {
        let carrier = spawn(list, ctx, b"DelayedCarrier", mine, [100.0, 100.0, 0.0]);
        let rider = contained(list, carrier)[0];
        let victim = spawn(list, ctx, b"Target", theirs, [180.0, 100.0, 0.0]);
        set_position(list, ctx, rider, [100.0, 100.0, 0.0]).unwrap();
        let full = health(&list.objects[victim]);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        // The aim succeeds and the fire state starts the weapon's pre-attack
        // delay. `AIAttackFireWeaponState::update` continues while it runs.
        let mut fired = false;
        for _ in 0..10 {
            update(list, ctx);
            match attacker_stage(list, rider) {
                Some(AttackStage::Fire) => {
                    fired = true;
                    break;
                }
                Some(AttackStage::Aim) => {}
                stage => panic!("the rider did not reach fire: {stage:?}"),
            }
        }
        assert!(fired, "the weapon started its pre-attack delay");
        set_position(list, ctx, victim, [320.0, 100.0, 0.0]).unwrap();
        // Fire's out-of-range condition moves to the portable structure's
        // `CHASE_TARGET` wait. Fire's onExit cancels the pre-attack delay, and
        // the wait must not leave the stage reading fire, or the next frame
        // would fire the cancelled shot at the now out-of-range victim.
        update(list, ctx);
        assert_eq!(attacker_stage(list, rider), Some(AttackStage::Aim));
        for _ in 0..4 {
            update(list, ctx);
            assert_eq!(attacker_stage(list, rider), Some(AttackStage::Aim));
        }
        assert_eq!(
            health(&list.objects[victim]),
            full,
            "the rider did not fire at the out-of-range victim"
        );
        assert_ne!(attacker_stage(list, rider), Some(AttackStage::Pursue));
    });
}

#[test]
fn a_mobile_non_portable_rider_still_pursues() {
    with_game(|list, ctx, mine, theirs| {
        let rider = spawn(list, ctx, b"MobileRider", mine, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Target", theirs, [320.0, 100.0, 0.0]);
        for _ in 0..2 {
            update(list, ctx);
        }
        ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(attacker_stage(list, rider), Some(AttackStage::Pursue));
        update(list, ctx);
        assert_eq!(attacker_stage(list, rider), Some(AttackStage::Pursue));
    });
}

/// Puts `rider` in `helix` without the unsupported portable-structure
/// payload path: the container list and the rider's `contained_by` are the
/// state that path would leave.
fn carry_portable_structure(list: &mut ObjectList, helix: usize, rider: usize) {
    let module = list.objects[helix]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a helix contain module");
    let ModuleState::Transport(contain) = &mut list.objects[helix].modules[module].state else {
        panic!("a transport-shaped helix");
    };
    contain.contained.push(rider);
    list.objects[rider].contained_by = Some(helix);
}

#[test]
fn a_helix_portable_structure_aims_with_its_weapon_range_and_fires() {
    with_game(|list, ctx, mine, theirs| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let rider = spawn(list, ctx, b"HelixGattlingCannon", mine, [100.0, 100.0, 0.0]);
        carry_portable_structure(list, helix, rider);
        let victim = spawn(list, ctx, b"Target", theirs, [180.0, 100.0, 0.0]);
        let full = health(&list.objects[victim]);
        for _ in 0..2 {
            update(list, ctx);
        }
        ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            update(list, ctx);
            if health(&list.objects[victim]) < full {
                break;
            }
        }
        assert!(health(&list.objects[victim]) < full, "the rider fired");
    });
}

#[test]
fn a_helix_portable_structure_out_of_range_does_not_fire() {
    with_game(|list, ctx, mine, theirs| {
        let helix = spawn(list, ctx, b"Helix", mine, [100.0, 100.0, 0.0]);
        let rider = spawn(
            list,
            ctx,
            b"HelixGattlingCannonShort",
            mine,
            [100.0, 100.0, 0.0],
        );
        carry_portable_structure(list, helix, rider);
        let victim = spawn(list, ctx, b"Target", theirs, [180.0, 100.0, 0.0]);
        let full = health(&list.objects[victim]);
        for _ in 0..2 {
            update(list, ctx);
        }
        ai_attack_object_with_max_shots(
            list,
            ctx,
            rider,
            ai_module(list, rider),
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            update(list, ctx);
        }
        assert_eq!(health(&list.objects[victim]), full);
        assert_eq!(attacker_stage(list, rider), Some(AttackStage::Aim));
    });
}
