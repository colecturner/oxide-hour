//! `Player::crc` with strategy-center battle plans, through the real
//! `BattlePlanUpdate` transition machine and command buttons. The expected
//! digests are retail `XferCRC` values over the documented field order:
//! `PlayerList::crc`'s count, the neutral player (presence 0), then the
//! human player. An allocated plan hashes presence 1, its armor/sight
//! scalars, bombardment/hold-the-line/search-and-destroy flags, and both
//! kind masks (`BitFlags::xfer`'s CRC mode adds version 1 then the low 32
//! bits), followed by skill and science-purchase points.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{LoadType, XferCrc};
use oxide_hour_logic::battle_plan::{BattlePlan, TransitionStatus};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{BattlePlanBonuses, NewGameContext, PlayerList};
use oxide_hour_logic::team::player_crc::crc_player_list;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::weapon::{fire_weapon_at_object, WeaponStatus};
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The stock StrategyCenter `ValidMemberKindOf`: INFANTRY, CAN_ATTACK and
/// VEHICLE (`target/ini_dump/Data_INI_Object_factionbuilding.ini:7045`).
const VALID_KIND_OF: u128 = (1 << 3) | (1 << 8) | (1 << 9);
/// The stock `InvalidMemberKindOf`: DOZER, STRUCTURE, AIRCRAFT and DRONE
/// (`...:7046`); only the low 32 bits are in the CRC.
const INVALID_KIND_OF: u128 = (1 << 7) | (1 << 10) | (1 << 12) | (1 << 68);

fn neutral_allocated_bonus() -> BattlePlanBonuses {
    BattlePlanBonuses {
        valid_kind_of: VALID_KIND_OF,
        invalid_kind_of: INVALID_KIND_OF,
        ..BattlePlanBonuses::default()
    }
}

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower BattlePlanPower
  ReloadTime = 1000
End
Weapon SoldierGun
  PrimaryDamage = 1.0
  AttackRange = 300.0
  DelayBetweenShots = 100000
  ClipSize = 5
  ClipReloadTime = 1000
End
CommandButton Command_Bombardment
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_ONE
End
CommandButton Command_HoldTheLine
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_TWO
End
CommandButton Command_SearchAndDestroy
  Command = SPECIAL_POWER
  SpecialPower = BattlePlanPower
  Options = OPTION_THREE
End
CommandSet StrategyCenterSet
  1 = Command_Bombardment
  2 = Command_HoldTheLine
  3 = Command_SearchAndDestroy
End
Object StrategyCenter
  KindOf = STRUCTURE IMMOBILE
  CommandSet = StrategyCenterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BattlePlanPower
  End
  Behavior = BattlePlanUpdate ModuleTag_Plan
    SpecialPowerTemplate = BattlePlanPower
    BombardmentPlanAnimationTime = 1000
    HoldTheLinePlanAnimationTime = 1000
    SearchAndDestroyPlanAnimationTime = 1000
    TransitionIdleTime = 0
    ValidMemberKindOf = INFANTRY CAN_ATTACK VEHICLE
    InvalidMemberKindOf = DOZER STRUCTURE AIRCRAFT DRONE
    BattlePlanChangeParalyzeTime = 5000
    HoldTheLinePlanArmorDamageScalar = 0.9
    SearchAndDestroyPlanSightRangeScalar = 1.2
    StrategyCenterSearchAndDestroySightRangeScalar = 1.5
    StrategyCenterSearchAndDestroyDetectsStealth = Yes
    StrategyCenterHoldTheLineMaxHealthScalar = 2.0
  End
  Behavior = StealthDetectorUpdate ModuleTag_Detector
    DetectionRate = 500
    DetectionRange = 500
    InitiallyDisabled = Yes
  End
  VisionRange = 100
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Soldier
  KindOf = INFANTRY CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY SoldierGun
  End
  VisionRange = 100
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Tank
  KindOf = VEHICLE CAN_ATTACK
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  VisionRange = 100
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 8
  GeometryHeight = 8
End
Object StrategyCenterWithTurret
  KindOf = STRUCTURE IMMOBILE CAN_ATTACK
  CommandSet = StrategyCenterSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = BattlePlanPower
  End
  Behavior = BattlePlanUpdate ModuleTag_Plan
    SpecialPowerTemplate = BattlePlanPower
    BombardmentPlanAnimationTime = 1000
    HoldTheLinePlanAnimationTime = 1000
    SearchAndDestroyPlanAnimationTime = 1000
    TransitionIdleTime = 0
    ValidMemberKindOf = INFANTRY CAN_ATTACK VEHICLE
    InvalidMemberKindOf = DOZER STRUCTURE AIRCRAFT DRONE
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 60
      TurretPitchRate = 60
      AllowsPitch = Yes
      NaturalTurretPitch = 45
      NaturalTurretAngle = -90
      FirePitch = 45
      MinIdleScanInterval = 500
      MaxIdleScanInterval = 1000
      MinIdleScanAngle = 0
      MaxIdleScanAngle = 60
    End
    AutoAcquireEnemiesWhenIdle = Yes
  End
  WeaponSet
    Weapon = PRIMARY SoldierGun
  End
  VisionRange = 100
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    let player = players.local;
    let mut list = ObjectList::default();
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
    f(&mut list, &mut ctx, player);
}

fn crc(players: &PlayerList) -> u32 {
    let mut crc = XferCrc::new();
    crc_player_list(players, &mut crc);
    crc.crc()
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn plan_state(list: &ObjectList, object: usize) -> BattlePlan {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::BattlePlan(_)))
        .expect("a BattlePlanUpdate");
    match &list.objects[object].modules[module].state {
        ModuleState::BattlePlan(plan) => plan.clone(),
        _ => panic!("a BattlePlanUpdate"),
    }
}

fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
}

fn button(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.commands.find_button(name).expect("a command button")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn set_turret_offsets(list: &mut ObjectList, object: usize, module: usize, angle: f32, pitch: f32) {
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        panic!("an AI module");
    };
    let turret = ai.turrets[0].as_mut().expect("a turret");
    turret.angle = angle;
    turret.pitch = pitch;
}

fn detector_enabled(list: &ObjectList, object: usize) -> bool {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::StealthDetector { enabled } => Some(*enabled),
            _ => None,
        })
        .expect("a StealthDetectorUpdate")
}

/// Activate `command` from idle and return the player CRC plus the
/// player's allocated bonus after the plan is active.
fn activate(command: &[u8]) -> (u32, BattlePlanBonuses) {
    let mut result = None;
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let command = button(ctx, command);
        do_command_button(list, ctx, center, command, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);
        result = Some((
            crc(ctx.players),
            ctx.players.players[player]
                .battle_plan_bonuses
                .expect("an allocated battle plan bonus"),
        ));
    });
    result.unwrap()
}

#[test]
fn no_plan_hashes_presence_zero_then_skill_and_purchase_points() {
    with_game(|_list, ctx, player| {
        assert_eq!(ctx.players.player_count, 2);
        assert!(ctx.players.players[0].battle_plan_bonuses.is_none());
        assert!(ctx.players.players[player].battle_plan_bonuses.is_none());
        // Count 2, the neutral player, then the human player with presence
        // 0, skill 0 and purchase points 0.
        assert_eq!(crc(ctx.players), 0x0000_0080);
        // The last two Ints are the human's; changing them moves the
        // digest exactly as the existing Player::crc test's 0x76 value.
        ctx.players.players[player].skill_points = 250;
        ctx.players.players[player].science_purchase_points = 2;
        assert_eq!(crc(ctx.players), 0x0000_0076);
    });
}

#[test]
fn each_active_plan_hashes_its_own_bonus_fields() {
    let (bombardment_crc, bombardment) = activate(b"Command_Bombardment");
    assert_eq!(
        bombardment,
        BattlePlanBonuses {
            armor_scalar: 1.0,
            sight_range_scalar: 1.0,
            bombardment: 1,
            hold_the_line: 0,
            search_and_destroy: 0,
            valid_kind_of: VALID_KIND_OF,
            invalid_kind_of: INVALID_KIND_OF,
        }
    );
    assert_eq!(bombardment_crc, 0x2B83_8183);

    let (hold_crc, hold) = activate(b"Command_HoldTheLine");
    assert_eq!(
        hold,
        BattlePlanBonuses {
            armor_scalar: 0.9,
            sight_range_scalar: 1.0,
            bombardment: 0,
            hold_the_line: 1,
            search_and_destroy: 0,
            valid_kind_of: VALID_KIND_OF,
            invalid_kind_of: INVALID_KIND_OF,
        }
    );
    assert_eq!(hold_crc, 0xC084_199B);

    let (search_crc, search) = activate(b"Command_SearchAndDestroy");
    assert_eq!(
        search,
        BattlePlanBonuses {
            armor_scalar: 1.0,
            sight_range_scalar: 1.2,
            bombardment: 0,
            hold_the_line: 0,
            search_and_destroy: 1,
            valid_kind_of: VALID_KIND_OF,
            invalid_kind_of: INVALID_KIND_OF,
        }
    );
    assert_eq!(search_crc, 0x5F82_B3F5);
}

#[test]
fn packing_the_last_plan_keeps_the_bonus_allocated_and_neutral() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        let ai = ai_module(list, center);
        set_turret_offsets(list, center, ai, 0.0, 0.0);
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);

        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, center, hold, CommandSource::Script).unwrap();
        update_objects(list, ctx).unwrap();
        while plan_state(list, center).status != TransitionStatus::Packing {
            update_objects(list, ctx).unwrap();
        }

        // `changeBattlePlan` removed the bonus: the object stays allocated
        // (presence 1) with no change, exactly as the original never frees
        // `m_battlePlanBonuses`.
        let bonus = ctx.players.players[player]
            .battle_plan_bonuses
            .expect("the bonus object remains allocated");
        assert_eq!(bonus, neutral_allocated_bonus());
        assert_eq!(ctx.players.players[player].bombard_battle_plans, 0);
        assert_eq!(crc(ctx.players), 0x2A83_8183);
    });
}

#[test]
fn deleting_an_active_plan_removes_its_player_bonus() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();

        // `BattlePlanUpdate::onDelete`, through the real destroy path.
        destroy_object(list, ctx, center).unwrap();
        assert_eq!(ctx.players.players[player].bombard_battle_plans, 0);
        assert_eq!(
            ctx.players.players[player].battle_plan_bonuses,
            Some(neutral_allocated_bonus())
        );
        assert_eq!(crc(ctx.players), 0x2A83_8183);
    });
}

#[test]
fn plan_change_applies_and_removes_armor_health_and_weapon_bonuses() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let soldier = spawn(list, ctx, b"Soldier", team);
        let tank = spawn(list, ctx, b"Tank", team);

        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, center, hold, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);

        // Hold-the-line's armor scalar reaches every valid member, and the
        // strategy center doubles its own maximum health preserving ratio.
        for object in [soldier, tank] {
            assert_eq!(
                oxide_hour_logic::body::damage_scalar(&list.objects[object]),
                0.9
            );
            assert_eq!(
                list.objects[object].weapon_bonus_condition & (1 << 13),
                1 << 13
            );
            assert_eq!(list.objects[object].weapon_bonus_condition & (1 << 12), 0);
            assert_eq!(list.objects[object].weapon_bonus_condition & (1 << 14), 0);
        }
        assert_eq!(
            oxide_hour_logic::body::max_health(&list.objects[center]),
            200.0
        );
        assert_eq!(oxide_hour_logic::body::health(&list.objects[center]), 200.0);

        // Selecting bombardment packs hold-the-line: the armor scalar is
        // divided back out and the weapon flag clears; the center's maximum
        // health returns to 100 with its current health.
        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Packing);
        for object in [soldier, tank] {
            assert_eq!(
                oxide_hour_logic::body::damage_scalar(&list.objects[object]),
                1.0
            );
            assert_eq!(list.objects[object].weapon_bonus_condition & (1 << 13), 0);
        }
        assert_eq!(
            oxide_hour_logic::body::max_health(&list.objects[center]),
            100.0
        );
        assert_eq!(oxide_hour_logic::body::health(&list.objects[center]), 100.0);
    });
}

#[test]
fn search_and_destroy_scales_sight_enables_detection_and_packing_paralyzes() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let soldier = spawn(list, ctx, b"Soldier", team);

        let search = button(ctx, b"Command_SearchAndDestroy");
        do_command_button(list, ctx, center, search, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);

        // The center's own 1.5 sight scalar and the army's 1.2 sight scalar.
        assert_eq!(list.objects[center].vision_range, 150.0);
        assert_eq!(list.objects[center].shroud_clearing_range, 150.0);
        assert_eq!(list.objects[soldier].vision_range, 100.0f32 * 1.2);
        assert_eq!(list.objects[soldier].shroud_clearing_range, 100.0f32 * 1.2);
        assert!(detector_enabled(list, center));
        assert_eq!(
            list.objects[soldier].weapon_bonus_condition & (1 << 14),
            1 << 14
        );

        // Packing removes the sight bonus and stealth detection immediately,
        // then paralyzes every valid member of the player for 5000 ms.
        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, center, hold, CommandSource::Script).unwrap();
        let packing_frame = ctx.frame;
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Packing);
        assert_eq!(list.objects[center].vision_range, 100.0);
        assert_eq!(list.objects[center].shroud_clearing_range, 100.0);
        assert_eq!(
            list.objects[soldier].vision_range,
            100.0f32 * 1.2 * (1.0f32 / 1.2)
        );
        assert_eq!(
            list.objects[soldier].shroud_clearing_range,
            100.0f32 * 1.2 * (1.0f32 / 1.2)
        );
        assert!(!detector_enabled(list, center));
        assert_eq!(list.objects[soldier].weapon_bonus_condition & (1 << 14), 0);
        assert_eq!(list.objects[soldier].disabled_mask & (1 << 4), 1 << 4);
        assert_eq!(
            list.objects[soldier].disabled_till_frame[4],
            packing_frame + 150
        );
        // The strategy center itself is STRUCTURE, an invalid member kind.
        assert_eq!(list.objects[center].disabled_mask & (1 << 4), 0);
    });
}

#[test]
fn a_bonus_condition_change_restarts_between_shot_reload_timing() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenter", team);
        let soldier = spawn(list, ctx, b"Soldier", team);
        let tank = spawn(list, ctx, b"Tank", team);

        fire_weapon_at_object(list, ctx, soldier, 0, tank).unwrap();
        let weapon = list.objects[soldier].weapon_set.weapons[0]
            .as_ref()
            .expect("the soldier's gun");
        assert_eq!(weapon.status, WeaponStatus::BetweenFiringShots);

        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        let activation_frame = ctx.frame;
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);

        // The new condition bit rescans the weapon set: the between-shots
        // delay restarts from the activation frame with the same ROF bonus.
        let weapon = list.objects[soldier].weapon_set.weapons[0]
            .as_ref()
            .expect("the soldier's gun");
        assert_eq!(weapon.status, WeaponStatus::BetweenFiringShots);
        assert_eq!(weapon.when_last_reload_started, activation_frame);
        assert_eq!(weapon.when_we_can_fire_again, activation_frame + 3000);
    });
}

#[test]
fn a_bombardment_turret_recenters_before_packing() {
    with_game(|list, ctx, player| {
        let team = ctx.players.players[player].default_team.unwrap();
        let center = spawn(list, ctx, b"StrategyCenterWithTurret", team);
        let module = ai_module(list, center);
        set_turret_offsets(list, center, module, 0.0, 0.0);

        let bombardment = button(ctx, b"Command_Bombardment");
        do_command_button(list, ctx, center, bombardment, CommandSource::Script).unwrap();
        advance_to(list, ctx, 1);
        update_objects(list, ctx).unwrap();
        advance_to(list, ctx, 31);
        update_objects(list, ctx).unwrap();
        assert_eq!(plan_state(list, center).status, TransitionStatus::Active);

        let hold = button(ctx, b"Command_HoldTheLine");
        do_command_button(list, ctx, center, hold, CommandSource::Script).unwrap();
        update_objects(list, ctx).unwrap();
        let plan = plan_state(list, center);
        assert_eq!(plan.status, TransitionStatus::Active);
        assert!(plan.centering_turret);

        // The update waits until the turret reaches its natural offsets,
        // then enters packing.
        let mut frames = 0;
        while plan_state(list, center).status != TransitionStatus::Packing {
            update_objects(list, ctx).unwrap();
            frames += 1;
            assert!(frames < 600, "the turret never recentered");
        }
        assert!(!plan_state(list, center).centering_turret);
        assert!(frames > 0);
    });
}
