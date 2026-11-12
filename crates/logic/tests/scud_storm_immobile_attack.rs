//! A stock-shaped Scud Storm source, `IMMOBILE`, ordered through
//! `OCLSpecialPower` at a location: `AIUpdateInterface::privateAttackPosition`
//! reaches the position aim and fire states instead of ending idle
//! (`reference/ea-AIUpdate.cpp:3508-3560`, `reference/ea-AIStates.cpp:270-400`,
//! `:4904-5320`). The weapon's pre-attack delay, clip and reload are the real
//! INI fields. A mobile source still starts in the approach, a continue-range
//! position attack still stops by name, and a turret position attack takes
//! the point and fires.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, AttackStage, ModuleState, Turret, TurretState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::special_power::do_special_power_at_location;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::{Weapon, WeaponLock, WeaponStatus};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponScudStorm
  ReloadTime = 360000
End
SpecialPower SuperweaponSecondaryAttack
  ReloadTime = 360000
End
Weapon ScudStormWeapon
  PrimaryDamage = 0
  PrimaryDamageRadius = 0
  AttackRange = 999999
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999
  ProjectileObject = ScudStormMissile
  DelayBetweenShots = Min:100 Max:1000
  ClipSize = 9
  ClipReloadTime = 10000
  AutoReloadsClip = Yes
  AcceptableAimDelta = 180
  PreAttackDelay = 3000
  PreAttackType = PER_SHOT
  ScatterRadius = 0
  ScatterTargetScalar = 120
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
End
Weapon WorkerMineDisarmingWeapon
  PrimaryDamage = 1.0
  AttackRange = 5.0
  DamageType = DISARM
  DeathType = NORMAL
  ProjectileObject = NONE
  DelayBetweenShots = 1000
  ClipSize = 0
  ClipReloadTime = 0
  AntiGround = No
  AntiProjectile = No
  AntiSmallMissile = No
  AntiMine = Yes
  PreAttackDelay = 1000
  PreAttackType = PER_SHOT
  ContinueAttackRange = 100
End
ObjectCreationList SUPERWEAPON_ScudStorm
  Attack
    WeaponSlot = PRIMARY
    NumberOfShots = 9
    DeliveryDecalRadius = 200
  End
End
ObjectCreationList TEST_SecondaryAttack
  Attack
    WeaponSlot = SECONDARY
    NumberOfShots = 1
  End
End
Object ScudStormMissile
  KindOf = PROJECTILE
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object ScudStormImmobileSource
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponScudStorm
    OCL = SUPERWEAPON_ScudStorm
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 4000
    InitialHealth = 4000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ScudStormMobileSource
  KindOf = STRUCTURE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponScudStorm
    OCL = SUPERWEAPON_ScudStorm
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 4000
    InitialHealth = 4000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ScudStormContinueRangeSource
  KindOf = STRUCTURE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormWeapon
    Weapon = SECONDARY WorkerMineDisarmingWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponSecondaryAttack
    OCL = TEST_SecondaryAttack
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 4000
    InitialHealth = 4000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ScudStormTurretSource
  KindOf = STRUCTURE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormWeapon
    Weapon = SECONDARY ScudStormWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = SECONDARY
      TurretTurnRate = 0.05
    End
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponSecondaryAttack
    OCL = TEST_SecondaryAttack
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 4000
    InitialHealth = 4000
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn turret(list: &ObjectList, object: usize, slot: usize) -> Turret {
    ai_state(list, object).turrets[slot]
        .clone()
        .expect("a turret")
}

fn attack_stage(list: &ObjectList, object: usize) -> Option<AttackStage> {
    match &machine(list, object).state {
        AiStateId::Attack(state) => Some(state.stage),
        _ => None,
    }
}

fn weapon(list: &ObjectList, object: usize) -> &Weapon {
    list.objects[object].weapon_set.weapons[0]
        .as_ref()
        .expect("a loaded weapon")
}

fn missile_count(list: &ObjectList, ctx: &NewObjectContext<'_>) -> usize {
    let template = ctx
        .things
        .find_index(b"ScudStormMissile")
        .expect("the missile template");
    list.objects
        .iter()
        .filter(|o| o.id != INVALID_ID && o.template == template)
        .count()
}

#[test]
fn an_immobile_scud_storm_position_attack_aims_fires_its_clip_and_reloads() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormImmobileSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [400.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();

        // `AttackNugget::create` locked the primary slot. `privateAttackPosition`
        // starts the attack sub-machine in `AIM_AT_TARGET`; an immobile source
        // cannot take the port's approach, so the same aim state is entered
        // directly, with the nine-shot limit and the goal position kept.
        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 0, "the PRIMARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert_eq!(weapon(list, source).max_shot_count, 9);
        assert_eq!(weapon(list, source).ammo_in_clip, 9);
        assert_eq!(
            list.objects[source].status & status_bit("IS_ATTACKING"),
            status_bit("IS_ATTACKING")
        );
        let attack_machine = machine(list, source);
        assert_eq!(attack_machine.goal_position, target);
        assert_eq!(attack_machine.goal_object, INVALID_ID);
        let AiStateId::Attack(state) = &attack_machine.state else {
            panic!("not an attack: {:?}", attack_machine.state);
        };
        assert_eq!(state.stage, AttackStage::Aim);
        assert_eq!(state.goal, INVALID_ID);
        assert!(ai_state(list, source).path.is_none());

        // The first shot comes after the 90-frame (3000 ms) pre-attack
        // delay. Every shot returns to the position aim, and the attack
        // never leaves for idle while its nine-shot clip remains.
        let mut first_shot_frame = None;
        let mut fire_entered_frame = None;
        let mut saw_aim = attack_stage(list, source) == Some(AttackStage::Aim);
        let mut saw_fire = false;
        let mut left_attack = false;
        for _ in 0..4000 {
            update_objects(list, ctx).unwrap();
            if first_shot_frame.is_none() && missile_count(list, ctx) > 0 {
                first_shot_frame = Some(ctx.frame - 1);
            }
            match attack_stage(list, source) {
                Some(AttackStage::Aim) => saw_aim = true,
                Some(AttackStage::Fire) => {
                    if fire_entered_frame.is_none() {
                        fire_entered_frame = Some(ctx.frame - 1);
                    }
                    saw_fire = true;
                }
                Some(AttackStage::Pursue | AttackStage::Approach) => {}
                None => {
                    left_attack = true;
                    break;
                }
            }
            if missile_count(list, ctx) >= 9 {
                break;
            }
        }
        assert!(
            first_shot_frame.is_some() && fire_entered_frame.is_some(),
            "the position attack fired"
        );
        assert_eq!(
            first_shot_frame.unwrap() - fire_entered_frame.unwrap(),
            90,
            "the 3000 ms pre-attack delay"
        );
        assert!(saw_aim, "the position aim state is entered");
        assert!(saw_fire, "the position fire state is entered");
        assert!(!left_attack, "the attack left for idle before its clip");
        assert_eq!(missile_count(list, ctx), 9, "one missile per clip round");

        // The ninth shot empties the clip: `reloadWithBonus` refills it and
        // starts the 10000 ms reload, and `fireCurrentWeapon` releases the
        // temporary lock.
        let fired = weapon(list, source);
        assert_eq!(fired.ammo_in_clip, 9);
        assert_eq!(fired.max_shot_count, 0);
        assert_eq!(fired.status, WeaponStatus::ReloadingClip);
        let reload_started = fired.when_last_reload_started;
        assert_eq!(fired.when_we_can_fire_again, reload_started + 300);
        assert_eq!(list.objects[source].weapon_set.lock, WeaponLock::NotLocked);

        // 300 frames later the reload delay is over.
        for _ in 0..300 {
            update_objects(list, ctx).unwrap();
        }
        let reloaded = weapon(list, source);
        assert_eq!(reloaded.ammo_in_clip, 9);
        assert!(
            ctx.frame >= reloaded.when_we_can_fire_again,
            "the 10000 ms reload delay has passed"
        );
        assert!(matches!(machine(list, source).state, AiStateId::Idle));
    });
}

#[test]
fn a_mobile_source_in_range_aims_at_its_position_without_a_path() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormMobileSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [400.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();

        // `AttackStateMachine` starts in `AIM_AT_TARGET` for a mobile source
        // too; the target is in range, so it never moves to the approach.
        let attack_machine = machine(list, source);
        assert_eq!(attack_machine.goal_position, target);
        assert_eq!(attack_machine.goal_object, INVALID_ID);
        let AiStateId::Attack(state) = &attack_machine.state else {
            panic!("not an attack: {:?}", attack_machine.state);
        };
        assert_eq!(state.stage, AttackStage::Aim);
        assert_eq!(state.goal, INVALID_ID);
        assert!(!state.approach_move.waiting_for_path);
        assert_eq!(
            list.objects[source].weapon_set.lock,
            WeaponLock::Temporarily
        );
        assert_eq!(weapon(list, source).max_shot_count, 9);
    });
}

#[test]
fn a_continue_range_and_a_turret_position_attack_both_take_the_secondary() {
    with_game(|list, ctx, own| {
        // A continue-range weapon's position attack is ported: the
        // nugget's SECONDARY slot is current and locked and the AI attacks
        // the position.
        let source = spawn(
            list,
            ctx,
            b"ScudStormContinueRangeSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [400.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponSecondaryAttack", target)
            .unwrap();
        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 1, "the nugget's SECONDARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert_eq!(machine(list, source).goal_position, target);
        assert!(matches!(machine(list, source).state, AiStateId::Attack(_)));

        // A turret position attack is ported: the nugget's SECONDARY slot
        // stays current and locked, the turret takes the position, and its
        // fire state shoots the secondary after the stock pre-attack delay.
        let source = spawn(
            list,
            ctx,
            b"ScudStormTurretSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [400.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponSecondaryAttack", target)
            .unwrap();
        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 1, "the nugget's SECONDARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        assert_eq!(
            set.weapons[1].as_ref().unwrap().max_shot_count,
            1,
            "the nugget's single shot"
        );
        let attack_machine = machine(list, source);
        assert_eq!(attack_machine.goal_position, target);
        assert_eq!(attack_machine.goal_object, INVALID_ID);
        // The position is in range, so the body stays in the machine's
        // default aim state while the turret takes the position.
        assert_eq!(attack_stage(list, source), Some(AttackStage::Aim));
        let t = turret(list, source, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
        assert_eq!(t.state, TurretState::Aim);

        let mut fired = false;
        for _ in 0..200 {
            update_objects(list, ctx).unwrap();
            if list.objects[source].weapon_set.weapons[1]
                .as_ref()
                .is_some_and(|weapon| weapon.last_fire_frame != 0)
            {
                fired = true;
                break;
            }
        }
        assert!(
            fired,
            "the turret never fired the secondary at the position"
        );
        let set = &list.objects[source].weapon_set;
        assert_eq!(set.weapons[1].as_ref().unwrap().ammo_in_clip, 8);
        assert_eq!(set.weapons[0].as_ref().unwrap().last_fire_frame, 0);
        assert_eq!(set.weapons[0].as_ref().unwrap().ammo_in_clip, 9);

        // The nugget allowed one shot; the attack then ends idle.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if matches!(machine(list, source).state, AiStateId::Idle) {
                break;
            }
        }
        assert!(matches!(machine(list, source).state, AiStateId::Idle));
    });
}

/// `AIAttackFireWeaponState::onExit` cancels a pre-attack only while the
/// current weapon's `getStatus` is still `PRE_ATTACK`
/// (`reference/ea-AIStates.cpp:5320-5336`). A weapon that has just fired is
/// between shots, so the fire state's exit back to the aim keeps the frame
/// its pre-attack finished, as the object CRC's weapon line records it. In
/// 05-01-50 a SCUD launcher's weapon kept its `m_whenPreAttackFinished` of
/// 13123 after firing in retail and lost it in the port.
#[test]
fn a_fired_weapon_keeps_its_pre_attack_frame_when_the_fire_state_exits() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormImmobileSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [400.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();

        let mut fired_at = None;
        for _ in 0..400 {
            update_objects(list, ctx).unwrap();
            if fired_at.is_none() && missile_count(list, ctx) > 0 {
                fired_at = Some(weapon(list, source).last_fire_frame);
            }
            if fired_at.is_some() && attack_stage(list, source) != Some(AttackStage::Fire) {
                break;
            }
        }
        let fired_at = fired_at.expect("the first shot");
        assert_ne!(
            attack_stage(list, source),
            Some(AttackStage::Fire),
            "the fire state has exited after the shot"
        );
        let w = weapon(list, source);
        assert_eq!(w.last_fire_frame, fired_at, "no second shot yet");
        assert_eq!(
            w.pre_attack_finished_frame, fired_at,
            "the shot came as the pre-attack finished, and the exit keeps it"
        );
    });
}
