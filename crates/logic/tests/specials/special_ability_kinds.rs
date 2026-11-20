// `SpecialAbilityUpdate`'s stock power types: every `SpecialPowerType` the
// original's switches name is admitted, an unnamed power type still stops, and
// the hidden-target abort covers the charge kinds as well. See
// reference/ea-SpecialAbilityUpdate.cpp.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::module::{ModuleData, SpecialAbilityUpdateModuleData};
use oxide_hour_data::special_power::SPECIAL_POWER_NAMES;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleKind, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::SpecialAbility;
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// The twelve power types `SpecialAbilityUpdate` switches on in the original
/// (`initiateIntentToDoSpecialPower`, `update`, `startPreparation`,
/// `continuePreparation`, `triggerAbilityEffect` and `endPreparation`), plus a
/// power type those switches do not name.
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
SpecialPower DisguiseAbility
  Enum = SPECIAL_DISGUISE_AS_VEHICLE
  ReloadTime = 0
End
SpecialPower LotusCaptureAbility
  Enum = SPECIAL_BLACKLOTUS_CAPTURE_BUILDING
  ReloadTime = 0
End
SpecialPower LotusCashAbility
  Enum = SPECIAL_BLACKLOTUS_STEAL_CASH_HACK
  ReloadTime = 0
End
SpecialPower LotusDisableAbility
  Enum = SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK
  ReloadTime = 0
End
SpecialPower HackerAbility
  Enum = SPECIAL_HACKER_DISABLE_BUILDING
  ReloadTime = 0
End
SpecialPower InfantryCaptureAbility
  Enum = SPECIAL_INFANTRY_CAPTURE_BUILDING
  ReloadTime = 0
End
SpecialPower HelixBombAbility
  Enum = SPECIAL_HELIX_NAPALM_BOMB
  ReloadTime = 0
End
SpecialPower MissileDefenderAbility
  Enum = SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES
  ReloadTime = 0
End
SpecialPower TntAbility
  Enum = SPECIAL_TANKHUNTER_TNT_ATTACK
  ReloadTime = 0
End
SpecialPower TimedAbility
  Enum = SPECIAL_TIMED_CHARGES
  ReloadTime = 0
End
SpecialPower BoobyAbility
  Enum = SPECIAL_BOOBY_TRAP
  ReloadTime = 0
End
SpecialPower RemoteAbility
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 0
End
SpecialPower MysteryAbility
  Enum = SPECIAL_FRENZY
  ReloadTime = 0
End
Object Charge
  KindOf = BOOBY_TRAP
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
  Behavior = StickyBombUpdate ModuleTag_Bomb
    OffsetZ = 5
  End
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object UniversalAbility
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power_01
    SpecialPowerTemplate = DisguiseAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_01
    SpecialPowerTemplate = DisguiseAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_02
    SpecialPowerTemplate = LotusCaptureAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_02
    SpecialPowerTemplate = LotusCaptureAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_03
    SpecialPowerTemplate = LotusCashAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_03
    SpecialPowerTemplate = LotusCashAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_04
    SpecialPowerTemplate = LotusDisableAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_04
    SpecialPowerTemplate = LotusDisableAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_05
    SpecialPowerTemplate = HackerAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_05
    SpecialPowerTemplate = HackerAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_06
    SpecialPowerTemplate = InfantryCaptureAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_06
    SpecialPowerTemplate = InfantryCaptureAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_07
    SpecialPowerTemplate = HelixBombAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_07
    SpecialPowerTemplate = HelixBombAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_08
    SpecialPowerTemplate = MissileDefenderAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_08
    SpecialPowerTemplate = MissileDefenderAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_09
    SpecialPowerTemplate = TntAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_09
    SpecialPowerTemplate = TntAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
  End
  Behavior = SpecialAbility ModuleTag_Power_10
    SpecialPowerTemplate = TimedAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_10
    SpecialPowerTemplate = TimedAbility
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = Charge
    MaxSpecialObjects = 8
    SpecialObjectsPersistent = Yes
  End
  Behavior = SpecialAbility ModuleTag_Power_11
    SpecialPowerTemplate = BoobyAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_11
    SpecialPowerTemplate = BoobyAbility
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = Charge
    MaxSpecialObjects = 8
    SpecialObjectsPersistent = Yes
  End
  Behavior = SpecialAbility ModuleTag_Power_12
    SpecialPowerTemplate = RemoteAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_12
    SpecialPowerTemplate = RemoteAbility
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = Charge
    MaxSpecialObjects = 8
    SpecialObjectsPersistent = Yes
  End
  Behavior = SpecialAbility ModuleTag_Power_13
    SpecialPowerTemplate = MysteryAbility
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Update_13
    SpecialPowerTemplate = MysteryAbility
    StartAbilityRange = 150
    PreparationTime = 0
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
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

/// The stock power types and their template names, in the order the original's
/// switches name them.
const STOCK_POWERS: [(&[u8], &str); 12] = [
    (b"DisguiseAbility", "SPECIAL_DISGUISE_AS_VEHICLE"),
    (
        b"LotusCaptureAbility",
        "SPECIAL_BLACKLOTUS_CAPTURE_BUILDING",
    ),
    (b"LotusCashAbility", "SPECIAL_BLACKLOTUS_STEAL_CASH_HACK"),
    (
        b"LotusDisableAbility",
        "SPECIAL_BLACKLOTUS_DISABLE_VEHICLE_HACK",
    ),
    (b"HackerAbility", "SPECIAL_HACKER_DISABLE_BUILDING"),
    (
        b"InfantryCaptureAbility",
        "SPECIAL_INFANTRY_CAPTURE_BUILDING",
    ),
    (b"HelixBombAbility", "SPECIAL_HELIX_NAPALM_BOMB"),
    (
        b"MissileDefenderAbility",
        "SPECIAL_MISSILE_DEFENDER_LASER_GUIDED_MISSILES",
    ),
    (b"TntAbility", "SPECIAL_TANKHUNTER_TNT_ATTACK"),
    (b"TimedAbility", "SPECIAL_TIMED_CHARGES"),
    (b"BoobyAbility", "SPECIAL_BOOBY_TRAP"),
    (b"RemoteAbility", "SPECIAL_REMOTE_CHARGES"),
];

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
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

/// `SpecialAbilityUpdate::module_data` for the test: the behavior module whose
/// parsed data names the power, with its index into the object's modules.
fn ability_module<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    power: &[u8],
) -> (usize, &'a SpecialAbilityUpdateModuleData) {
    (0..list.objects[object].modules.len())
        .find_map(|module| {
            let ModuleKind::Behavior(nugget) = list.objects[object].modules[module].kind else {
                return None;
            };
            let data = &ctx.things.module_data
                [ctx.things.templates[list.objects[object].template].behavior_modules[nugget].data]
                .data;
            match data {
                ModuleData::SpecialAbilityUpdate(data)
                    if data.special_power.as_deref() == Some(power) =>
                {
                    Some((module, data))
                }
                _ => None,
            }
        })
        .expect("a SpecialAbilityUpdate for the power")
}

fn ability(list: &ObjectList, object: usize, module: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) = &list.objects[object].modules[module].state else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

/// Step until `startPreparation` has set the stock preparation countdown,
/// returning the frame it did.
fn run_to_preparation_start(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    frames: u32,
) -> u32 {
    for _ in 0..10 {
        update_objects(list, ctx).unwrap();
        if ability(list, object, module).prep_frames != 0 {
            assert_eq!(ability(list, object, module).prep_frames, frames);
            return ctx.frame - 1;
        }
    }
    panic!("the {frames}-frame preparation started");
}

#[test]
fn every_stock_special_ability_update_power_is_admitted() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let actor = spawn(
            list,
            ctx,
            b"UniversalAbility",
            human_team,
            [200.0, 200.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        for (power, kind) in STOCK_POWERS {
            let template = ctx.special_powers.find(power).expect("the stock power");
            assert_eq!(SPECIAL_POWER_NAMES[template.power_type], kind);
            do_special_power_at_object(list, ctx, actor, power, target).unwrap_or_else(|e| {
                panic!("{kind} is a stock SpecialAbilityUpdate power and must be admitted: {e}")
            });
            let (module, _) = ability_module(list, ctx, actor, power);
            assert!(
                ability(list, actor, module).active,
                "{kind} started its ability"
            );
        }
    });
}

#[test]
fn a_power_type_the_original_does_not_switch_on_still_stops_by_name() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let actor = spawn(
            list,
            ctx,
            b"UniversalAbility",
            human_team,
            [200.0, 200.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        // `SPECIAL_FRENZY` is a real power type, but `SpecialAbilityUpdate`'s
        // switches never name it, so this module still reports the stop.
        let error = do_special_power_at_object(list, ctx, actor, b"MysteryAbility", target)
            .expect_err("a power type outside the original's switches still stops");
        assert_eq!(
            error.to_string(),
            "the special ability SPECIAL_FRENZY is not ported"
        );
    });
}

#[test]
fn an_undetected_hidden_charge_target_aborts_before_the_trigger() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let actor = spawn(
            list,
            ctx,
            b"UniversalAbility",
            human_team,
            [200.0, 200.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"EnemyStructure",
            computer_team,
            [250.0, 200.0, 0.0],
        );

        // `SPECIAL_BOOBY_TRAP`, `SPECIAL_TIMED_CHARGES` and
        // `SPECIAL_REMOTE_CHARGES` fall through the original's dead-target
        // switch into the stealth test once preparation is under way.
        let powers: [&[u8]; 3] = [b"BoobyAbility", b"TimedAbility", b"RemoteAbility"];
        for power in powers {
            list.objects[target].status &= !(status_bit("STEALTHED") | status_bit("BOOBY_TRAPPED"));
            let (module, _) = ability_module(list, ctx, actor, power);
            do_special_power_at_object(list, ctx, actor, power, target).unwrap();
            run_to_preparation_start(list, ctx, actor, module, 5);

            list.objects[target].status |= status_bit("STEALTHED");
            list.objects[target].status &= !status_bit("DETECTED");
            update_objects(list, ctx).unwrap();

            // The abort runs before the countdown, so no preparation frame was
            // spent and no charge was made. Without the stealth case the
            // ability would keep preparing and place its charge.
            assert!(
                !ability(list, actor, module).active,
                "the hidden target aborted the ability"
            );
            assert_eq!(ability(list, actor, module).prep_frames, 5);
            assert!(ability(list, actor, module).special_object_ids.is_empty());
            assert_eq!(list.objects[target].status & status_bit("BOOBY_TRAPPED"), 0);
        }
    });
}
