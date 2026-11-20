// `AttackNugget::create` through an `OCLSpecialPower` at a location and
// through a `FireSpreadUpdate` with no target: the stock GLA Scud Storm
// list locks its primary weapon and an AI source attacks the secondary
// position with the stock nine shots, while a nugget with no secondary is
// a no-op. The stock source is `IMMOBILE`; its own AI attack is covered by
// `scud_storm_immobile_attack.rs`. A continue-range position attack remains
// unsupported and leaves the primary as it was; a turret position attack
// keeps its locked secondary slot, takes the point and fires it. The
// primary's `RadiusDecalUpdate` wakes every frame while the decal the
// nugget made lasts, and sleeps forever once the attack ends or when the
// nugget has no decal. The original is
// `reference/ea-ObjectCreationList.cpp:175-230` and `RadiusDecalUpdate.cpp`.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::ocl::OclNugget;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, AttackStage, ModuleState, Turret, TurretState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_power::do_special_power_at_location;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::weapon::WeaponLock;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
  ScatterRadius = 0
  ScatterTargetScalar = 120
  ScatterTarget = X: 0.000 Y: 0.133
  ScatterTarget = X: 0.133 Y:-0.200
  ScatterTarget = X:-0.067 Y: 0.667
  ScatterTarget = X: 0.300 Y: 0.300
  ScatterTarget = X: 0.767 Y: 0.000
  ScatterTarget = X: 0.500 Y:-0.567
End
Weapon ScudStormClipWeapon
  PrimaryDamage = 0
  PrimaryDamageRadius = 0
  AttackRange = 999999
  DamageType = EXPLOSION
  DeathType = EXPLODED
  WeaponSpeed = 99999
  ProjectileObject = ScudStormMissile
  DelayBetweenShots = 100
  ClipSize = 9
  ClipReloadTime = 10000
  AutoReloadsClip = Yes
  PreAttackDelay = 3000
  PreAttackType = PER_CLIP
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
    DeliveryDecal
      Texture = SCCScudStorm_GLA
      Style = SHADOW_ALPHA_DECAL
      OpacityMin = 25%
      OpacityMax = 50%
      OpacityThrobTime = 500
      Color = R:33 G:255 B:67 A:255
      OnlyVisibleToOwningPlayer = Yes
    End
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
Object ScudStormSource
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
Object ScudStormDecalSource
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
  Behavior = OCLSpecialPower ModuleTag_Power2
    SpecialPowerTemplate = SuperweaponSecondaryAttack
    OCL = TEST_SecondaryAttack
  End
  Behavior = RadiusDecalUpdate ModuleTag_Decal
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
Object ScudStormDecalOnlySource
  KindOf = STRUCTURE
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponScudStorm
    OCL = SUPERWEAPON_ScudStorm
  End
  Behavior = RadiusDecalUpdate ModuleTag_Decal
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
Object ScudStormPerClipSource
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormClipWeapon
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
Object ScudStormBurningSource
  KindOf = STRUCTURE
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY ScudStormWeapon
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = FireSpreadUpdate ModuleTag_Spread
    OCLEmbers = SUPERWEAPON_ScudStorm
    MinSpreadDelay = 1
    MaxSpreadDelay = 1
    SpreadTryRange = 0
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

fn machine(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiMachine {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("a machine"),
        _ => unreachable!("an AI module"),
    }
}

fn turret(list: &ObjectList, object: usize, slot: usize) -> Turret {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai.turrets[slot].clone().expect("a turret"),
        _ => unreachable!("an AI module"),
    }
}

#[test]
fn a_scud_storm_attack_nugget_locks_primary_and_attacks_the_target_position() {
    with_game(|list, ctx, own| {
        // The stock list itself: one PRIMARY Attack of nine shots.
        let key = ctx.name_keys.name_to_key(b"SUPERWEAPON_ScudStorm");
        let ocl = ctx.ocls.lists.get(&key).expect("the stock list");
        let OclNugget::Attack(attack) = &ocl.nuggets[0] else {
            panic!("not an attack: {:?}", ocl.nuggets[0]);
        };
        assert_eq!(
            (
                attack.number_of_shots,
                attack.weapon_slot,
                attack.delivery_decal_radius
            ),
            (9, 0, 200.0)
        );

        let source = spawn(list, ctx, b"ScudStormSource", own, [100.0, 100.0, 0.0]);
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();

        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 0, "the PRIMARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        let weapon = set.weapons[0].as_ref().expect("the primary weapon");
        assert_eq!(weapon.max_shot_count, 9);
        assert_eq!(weapon.ammo_in_clip, 9);
        let template = ctx.weapons.get(weapon.template).expect("the template");
        assert_eq!((template.clip_size, template.clip_reload_time), (9, 300));

        let machine = machine(list, source);
        assert_eq!(machine.goal_position, target);
        assert_eq!(machine.goal_object, INVALID_ID);
        let AiStateId::Attack(state) = &machine.state else {
            panic!("not an attack: {:?}", machine.state);
        };
        // The weapon's range covers the target, so the attack machine's
        // default aim state keeps it: no approach and no path.
        assert_eq!(state.stage, AttackStage::Aim);
        assert_eq!(state.goal, INVALID_ID);
        assert!(!state.approach_move.waiting_for_path);
    });
}

#[test]
fn an_attack_nugget_with_no_secondary_changes_nothing() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormBurningSource",
            own,
            [100.0, 100.0, 0.0],
        );
        list.objects[source].status |= status_bit("AFLAME");
        update_objects(list, ctx).unwrap();

        let set = &list.objects[source].weapon_set;
        assert_eq!(set.lock, WeaponLock::NotLocked);
        assert_eq!(set.current, 0);
        assert!(matches!(machine(list, source).state, AiStateId::Idle));
    });
}

#[test]
fn an_immobile_scud_storm_attack_nugget_locks_its_primary_weapon() {
    with_game(|list, ctx, own| {
        // The stock `GLAScudStorm` is `IMMOBILE`. The nugget itself locks the
        // requested slot; whether the AI then starts an immobile position
        // attack at aim rather than approach belongs to
        // `ai::chase::ai_attack_position`, which is outside this file.
        let source = spawn(
            list,
            ctx,
            b"ScudStormImmobileSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();

        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 0, "the PRIMARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
    });
}

#[test]
fn a_continue_range_attack_nugget_locks_its_secondary_and_attacks_the_position() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormContinueRangeSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [300.0, 100.0, 0.0];
        // `AttackNugget` locks its slot, then `aiAttackPosition`: a
        // continue-range weapon attacks the position like any other.
        do_special_power_at_location(list, ctx, source, b"SuperweaponSecondaryAttack", target)
            .unwrap();

        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 1, "the nugget's SECONDARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        let attack_machine = machine(list, source);
        assert_eq!(attack_machine.goal_position, target);
        assert_eq!(attack_machine.goal_object, INVALID_ID);
        assert!(
            matches!(attack_machine.state, AiStateId::Attack(_)),
            "not an attack: {:?}",
            attack_machine.state
        );
    });
}

#[test]
fn a_turret_position_attack_nugget_keeps_the_primary_and_fires_the_secondary() {
    with_game(|list, ctx, own| {
        let source = spawn(
            list,
            ctx,
            b"ScudStormTurretSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponSecondaryAttack", target)
            .unwrap();

        // The nugget locks its SECONDARY slot; the turret takes the
        // position and the attack enters its aim.
        let set = &list.objects[source].weapon_set;
        assert_eq!(set.current, 1, "the nugget's SECONDARY slot");
        assert_eq!(set.lock, WeaponLock::Temporarily);
        let secondary = set.weapons[1].as_ref().expect("the secondary weapon");
        assert_eq!(secondary.max_shot_count, 1);
        let primary = set.weapons[0].as_ref().expect("the primary weapon");
        assert_eq!(primary.last_fire_frame, 0);
        assert_eq!(primary.ammo_in_clip, 9, "the primary kept its clip");
        let attack_machine = machine(list, source);
        assert_eq!(attack_machine.goal_position, target);
        assert_eq!(attack_machine.goal_object, INVALID_ID);
        let AiStateId::Attack(state) = &attack_machine.state else {
            panic!("not an attack: {:?}", attack_machine.state);
        };
        // The position is in range, so the body stays in the machine's
        // default aim state while the turret takes the position.
        assert_eq!(state.stage, AttackStage::Aim);
        assert_eq!(state.goal, INVALID_ID);
        let t = turret(list, source, 0);
        assert!(t.has_target);
        assert_eq!(t.target, INVALID_ID);
        assert_eq!(t.state, TurretState::Aim);

        // The turret's own fire state shoots the locked secondary slot at
        // the position; the primary never fires.
        let mut fired = false;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            let set = &list.objects[source].weapon_set;
            if set.weapons[1]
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

fn decal_wake(list: &ObjectList, object: usize) -> u32 {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::RadiusDecal { .. }))
        .expect("a RadiusDecalUpdate module");
    list.objects[object].modules[module]
        .update
        .expect("an update module")
        .next_call_frame()
}

#[test]
fn an_attack_nugget_wakes_the_radius_decal_until_the_attack_ends() {
    with_game(|list, ctx, own| {
        let source = spawn(list, ctx, b"ScudStormDecalSource", own, [100.0, 100.0, 0.0]);
        // The constructor sleeps it forever.
        assert_eq!(decal_wake(list, source), 0x3fff_ffff);
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();
        // `createRadiusDecal` made the 200-radius decal: awake next frame.
        assert_eq!(decal_wake(list, source), ctx.frame + 1);
        // Attacking, it updates every frame; once the source stops
        // attacking, it sleeps forever.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
            assert!(list.objects[source].status & status_bit("IS_ATTACKING") != 0);
            assert_eq!(decal_wake(list, source), ctx.frame);
        }
    });
}

#[test]
fn a_radius_decal_with_no_attack_sleeps_forever_after_one_update() {
    with_game(|list, ctx, own| {
        // With no AI the nugget attacks nothing, but it still makes the
        // decal; the first update finds no attack and sleeps forever.
        let source = spawn(
            list,
            ctx,
            b"ScudStormDecalOnlySource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();
        assert_eq!(decal_wake(list, source), ctx.frame + 1);
        update_objects(list, ctx).unwrap();
        assert_eq!(decal_wake(list, source), ctx.frame, "not yet woken");
        update_objects(list, ctx).unwrap();
        assert_eq!(decal_wake(list, source), 0x3fff_ffff);
    });
}

#[test]
fn an_attack_nugget_without_a_decal_leaves_the_radius_decal_asleep() {
    with_game(|list, ctx, own| {
        let source = spawn(list, ctx, b"ScudStormDecalSource", own, [100.0, 100.0, 0.0]);
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponSecondaryAttack", target)
            .unwrap();
        assert_eq!(decal_wake(list, source), 0x3fff_ffff);
    });
}

#[test]
fn a_per_clip_pre_attack_delay_waits_only_before_the_clips_first_shot() {
    with_game(|list, ctx, own| {
        // `Weapon::getPreAttackDelay`: PER_CLIP skips the delay once the
        // clip is no longer full, so the stock Scud Storm's 90-frame wait
        // comes before its first missile only.
        let source = spawn(
            list,
            ctx,
            b"ScudStormPerClipSource",
            own,
            [100.0, 100.0, 0.0],
        );
        let target = [300.0, 100.0, 0.0];
        do_special_power_at_location(list, ctx, source, b"SuperweaponScudStorm", target).unwrap();
        let ammo = |list: &ObjectList| {
            list.objects[source].weapon_set.weapons[0]
                .as_ref()
                .unwrap()
                .ammo_in_clip
        };
        let mut first = None;
        for _ in 0..200 {
            update_objects(list, ctx).unwrap();
            if ammo(list) == 8 {
                first = Some(ctx.frame);
                break;
            }
        }
        let first = first.expect("the first missile never fired");
        assert!(first > 90, "the first shot waited out the delay: {first}");
        let mut second = None;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if ammo(list) == 7 {
                second = Some(ctx.frame);
                break;
            }
        }
        let second = second.expect("the second missile waited for another pre-attack delay");
        assert!(second - first <= 10, "{first} then {second}");
    });
}
