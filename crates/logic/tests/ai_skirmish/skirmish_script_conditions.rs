// `PLAYER_HAS_SCIENCEPURCHASEPOINTS`, `PLAYER_CAN_PURCHASE_SCIENCE`,
// `SKIRMISH_NAMED_AREA_EXIST` and `SKIRMISH_COMMAND_BUTTON_READY_ALL`/
// `PARTIAL`: EA `evaluateSciencePurchasePoints`,
// `evaluateCanPurchaseScience`, `evaluateSkirmishNamedAreaExists` and
// `evaluateSkirmishCommandButtonIsReady`. These tests use real INI, the
// script engine, team prototypes, polygon triggers and the object lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::upgrade::{on_build_complete, template_mask};
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_Base
End
Science SCIENCE_Alpha
  PrerequisiteSciences = SCIENCE_Base
  SciencePurchasePointCost = 2
End
Science SCIENCE_Beta
  PrerequisiteSciences = SCIENCE_Base
  SciencePurchasePointCost = 5
End
SpecialPower SuperweaponTest
  ReloadTime = 3000
End
SpecialPower SuperweaponLocked
  ReloadTime = 3000
  RequiredScience = SCIENCE_Base
End
CommandButton Command_TestPower
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponTest
End
CommandButton Command_LockedPower
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponLocked
End
CommandButton Command_Plain
  Command = STOP
End
CommandSet PowerSet
  1 = Command_TestPower
End
CommandSet LockedSet
  1 = Command_LockedPower
End
Upgrade Upgrade_Test
  Type = OBJECT
End
CommandButton Command_TestUpgrade
  Command = OBJECT_UPGRADE
  Upgrade = Upgrade_Test
End
CommandSet UpgradeSet
  1 = Command_TestUpgrade
End
Object PowerUnit
  KindOf = INFANTRY
  CommandSet = PowerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CashHackSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponTest
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object LockedPowerUnit
  KindOf = INFANTRY
  CommandSet = LockedSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = CashHackSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponLocked
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BuiltPowerStructure
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCreate ModuleTag_Create
  End
  Behavior = CashHackSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponTest
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PlainUnit
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object UpgradeReadyUnit
  KindOf = INFANTRY
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MaxHealthUpgrade ModuleTag_Upgrade
    TriggeredBy = Upgrade_Test
    AddMaxHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object UpgradeDoneUnit
  KindOf = INFANTRY
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Test
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = MaxHealthUpgrade ModuleTag_Upgrade
    TriggeredBy = Upgrade_Test
    AddMaxHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object UpgradePendingUnit
  KindOf = INFANTRY
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Test
  End
  Behavior = MaxHealthUpgrade ModuleTag_Upgrade
    TriggeredBy = Upgrade_Test
    AddMaxHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A two-player game on a 100 by 100 map, with the named teams of
/// `Player_1` created before `setup`. The scripts run through the real
/// per-frame engine once `run` is entered.
fn with_game<S, R>(
    scripts: Vec<Script>,
    triggers: &[PolygonTrigger],
    team_names: &[&str],
    setup: S,
    run: R,
) where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
    R: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let scripts = ScriptList {
        scripts,
        groups: Vec::new(),
    };
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    for name in team_names {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"teamName"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        dict.set(
            keys.name_to_key(b"teamOwner"),
            DictValue::AsciiString(b"Player_1".to_vec()),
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
    for name in team_names {
        teams.create_team(name.as_bytes(), &mut keys).unwrap();
    }

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, triggers, false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    {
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
        setup(&mut list, &mut ctx, 1);
    }

    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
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
    run(&mut list, &mut ctx, 1);
}

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

fn script(name: &[u8], condition_type: i32, parameters: Vec<Parameter>) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type,
            parameters,
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(name), int_parameter(1)],
        }],
        false_actions: Vec::new(),
    }
}

fn flag(list: &ObjectList, name: &[u8]) -> Option<bool> {
    list.scripts.as_ref().expect("the script engine").flag(name)
}

fn clear_flags(list: &mut ObjectList) {
    if let Some(engine) = list.scripts.as_mut() {
        for flag in &mut engine.flags {
            flag.1 = false;
        }
    }
}

fn advance_to(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frame: u32) {
    while ctx.frame < frame {
        update_objects(list, ctx).unwrap();
    }
    assert_eq!(ctx.frame, frame);
}

fn team_instance(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> usize {
    let proto = ctx
        .teams
        .find_team_prototype(name, ctx.name_keys)
        .expect("a team prototype");
    ctx.teams.prototypes[proto].instances[0]
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize, name: &[u8]) -> usize {
    spawn_with_status(list, ctx, team, name, 0)
}

fn spawn_with_status(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    name: &[u8],
    status: u128,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), status).expect("an object")
}

fn science(ctx: &mut NewObjectContext<'_>, player: usize, name: &[u8]) {
    let key = ctx.name_keys.name_to_key(name);
    ctx.players.players[player].sciences.push(key);
}

#[test]
fn science_purchase_conditions_follow_prerequisites_and_points() {
    with_game(
        vec![
            script(
                b"CanAlpha",
                condition::PLAYER_CAN_PURCHASE_SCIENCE,
                vec![
                    name_parameter(b"Player_1"),
                    name_parameter(b"SCIENCE_Alpha"),
                ],
            ),
            script(
                b"CanBeta",
                condition::PLAYER_CAN_PURCHASE_SCIENCE,
                vec![name_parameter(b"Player_1"), name_parameter(b"SCIENCE_Beta")],
            ),
        ],
        &[],
        &[],
        |_, ctx, player| {
            ctx.players.players[player].science_purchase_points = 3;
            science(ctx, player, b"SCIENCE_Base");
        },
        |list, ctx, player| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"CanAlpha"), Some(true));
            assert_eq!(flag(list, b"CanBeta"), None);

            ctx.players.players[player].science_purchase_points = 5;
            clear_flags(list);
            advance_to(list, ctx, 4);
            assert_eq!(flag(list, b"CanBeta"), Some(true));

            science(ctx, player, b"SCIENCE_Alpha");
            clear_flags(list);
            advance_to(list, ctx, 6);
            assert_eq!(flag(list, b"CanAlpha"), Some(false));
            assert_eq!(flag(list, b"CanBeta"), Some(true));
        },
    );
}

#[test]
fn science_purchase_conditions_require_the_prerequisite_science() {
    with_game(
        vec![
            script(
                b"CanAlpha",
                condition::PLAYER_CAN_PURCHASE_SCIENCE,
                vec![
                    name_parameter(b"Player_1"),
                    name_parameter(b"SCIENCE_Alpha"),
                ],
            ),
            script(
                b"CanBeta",
                condition::PLAYER_CAN_PURCHASE_SCIENCE,
                vec![name_parameter(b"Player_1"), name_parameter(b"SCIENCE_Beta")],
            ),
            script(
                b"CanMissing",
                condition::PLAYER_CAN_PURCHASE_SCIENCE,
                vec![
                    name_parameter(b"Player_1"),
                    name_parameter(b"SCIENCE_Missing"),
                ],
            ),
        ],
        &[],
        &[],
        |_, ctx, player| ctx.players.players[player].science_purchase_points = 5,
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"CanAlpha"), None);
            assert_eq!(flag(list, b"CanBeta"), None);
            assert_eq!(flag(list, b"CanMissing"), None);
        },
    );
}

#[test]
fn science_purchase_points_compare_at_least_the_requirement() {
    with_game(
        vec![
            script(
                b"AtThree",
                condition::PLAYER_HAS_SCIENCEPURCHASEPOINTS,
                vec![name_parameter(b"Player_1"), int_parameter(3)],
            ),
            script(
                b"AtFour",
                condition::PLAYER_HAS_SCIENCEPURCHASEPOINTS,
                vec![name_parameter(b"Player_1"), int_parameter(4)],
            ),
        ],
        &[],
        &[],
        |_, ctx, player| ctx.players.players[player].science_purchase_points = 3,
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"AtThree"), Some(true));
            assert_eq!(flag(list, b"AtFour"), None);
        },
    );
}

#[test]
fn named_area_exist_uses_the_qualified_trigger_lookup() {
    let triggers = [PolygonTrigger {
        trigger_name: b"AreaAlpha".to_vec(),
        points: vec![[0, 0, 0], [10, 0, 0], [10, 10, 0], [0, 10, 0]],
        ..PolygonTrigger::default()
    }];
    with_game(
        vec![
            script(
                b"ExistingArea",
                condition::SKIRMISH_NAMED_AREA_EXIST,
                vec![name_parameter(b"Player_1"), name_parameter(b"AreaAlpha")],
            ),
            script(
                b"MissingArea",
                condition::SKIRMISH_NAMED_AREA_EXIST,
                vec![name_parameter(b"Player_1"), name_parameter(b"MissingArea")],
            ),
        ],
        &triggers,
        &[],
        |_, _, _| {},
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"ExistingArea"), Some(true));
            assert_eq!(flag(list, b"MissingArea"), None);
        },
    );
}

fn command_button_script(name: &[u8], condition_type: i32, team: &[u8], button: &[u8]) -> Script {
    script(
        name,
        condition_type,
        vec![
            name_parameter(b"Player_1"),
            name_parameter(team),
            name_parameter(button),
        ],
    )
}

#[test]
fn command_button_ready_partial_and_all_follow_each_member_timer() {
    with_game(
        vec![
            command_button_script(
                b"Partial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"ReadyTeam",
                b"Command_TestPower",
            ),
            command_button_script(
                b"All",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"ReadyTeam",
                b"Command_TestPower",
            ),
            command_button_script(
                b"MissingButton",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"ReadyTeam",
                b"Command_Missing",
            ),
        ],
        &[],
        &["ReadyTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"ReadyTeam");
            spawn(list, ctx, team, b"PowerUnit");
        },
        |list, ctx, _| {
            advance_to(list, ctx, 100);
            let team = team_instance(ctx, b"ReadyTeam");
            spawn(list, ctx, team, b"PowerUnit");
            // Only the first unit existed for the earlier frames.
            clear_flags(list);

            advance_to(list, ctx, 110);
            assert_eq!(flag(list, b"Partial"), Some(true));
            assert_eq!(flag(list, b"All"), Some(false));
            assert_eq!(flag(list, b"MissingButton"), None);

            advance_to(list, ctx, 200);
            assert_eq!(flag(list, b"All"), Some(true));
        },
    );
}

#[test]
fn command_button_ready_with_an_upgrade_needs_it_to_apply_and_not_be_owned() {
    with_game(
        vec![
            command_button_script(
                b"ReadyAll",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"UpgradeReady",
                b"Command_TestUpgrade",
            ),
            command_button_script(
                b"ReadyPartial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"UpgradeReady",
                b"Command_TestUpgrade",
            ),
            command_button_script(
                b"DoneAll",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"UpgradeDone",
                b"Command_TestUpgrade",
            ),
            command_button_script(
                b"DonePartial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"UpgradeDone",
                b"Command_TestUpgrade",
            ),
            command_button_script(
                b"PendingAll",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"UpgradePending",
                b"Command_TestUpgrade",
            ),
            command_button_script(
                b"PendingPartial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"UpgradePending",
                b"Command_TestUpgrade",
            ),
        ],
        &[],
        &["UpgradeReady", "UpgradeDone", "UpgradePending"],
        |list, ctx, _| {
            let ready = team_instance(ctx, b"UpgradeReady");
            spawn(list, ctx, ready, b"UpgradeReadyUnit");
            let done = team_instance(ctx, b"UpgradeDone");
            spawn(list, ctx, done, b"UpgradeDoneUnit");
            let pending = team_instance(ctx, b"UpgradePending");
            let object = spawn_with_status(
                list,
                ctx,
                pending,
                b"UpgradePendingUnit",
                OBJECT_STATUS_UNDER_CONSTRUCTION,
            );
            // The grant while under construction sets the object's mask,
            // but `Object::updateUpgradeModules` returns before running
            // its `MaxHealthUpgrade`.
            on_build_complete(list, object, ctx).unwrap();
            let mask = template_mask(
                ctx.upgrades
                    .find(b"Upgrade_Test", ctx.name_keys)
                    .expect("the test upgrade"),
            );
            assert_eq!(list.objects[object].upgrades_completed & mask, mask);
            assert!(list.objects[object]
                .modules
                .iter()
                .filter_map(|module| module.upgrade.as_ref())
                .all(|upgrade| !upgrade.executed));
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"ReadyAll"), Some(true));
            assert_eq!(flag(list, b"ReadyPartial"), Some(true));
            // `GrantUpgradeCreate` gave the object the upgrade and its
            // `MaxHealthUpgrade` ran, so `affectedByUpgrade` is false.
            assert_eq!(flag(list, b"DoneAll"), None);
            assert_eq!(flag(list, b"DonePartial"), None);
            // An owned upgrade whose module has not run: `affectedByUpgrade`
            // is true, and only `!hasUpgrade` refuses it.
            assert_eq!(flag(list, b"PendingAll"), None);
            assert_eq!(flag(list, b"PendingPartial"), None);
        },
    );
}

#[test]
fn command_button_ready_skips_ineligible_members_and_empty_sets() {
    with_game(
        vec![
            command_button_script(
                b"EmptyAll",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"EmptyTeam",
                b"Command_TestPower",
            ),
            command_button_script(
                b"EmptyPartial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"EmptyTeam",
                b"Command_TestPower",
            ),
            command_button_script(
                b"PlainAll",
                condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
                b"PlainTeam",
                b"Command_Plain",
            ),
            command_button_script(
                b"PlainPartial",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"PlainTeam",
                b"Command_Plain",
            ),
        ],
        &[],
        &["EmptyTeam", "PlainTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"PlainTeam");
            spawn(list, ctx, team, b"PlainUnit");
        },
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            // No eligible members: all is vacuously true, partial false.
            assert_eq!(flag(list, b"EmptyAll"), Some(true));
            assert_eq!(flag(list, b"EmptyPartial"), None);
            // A member with neither a power nor an upgrade is skipped.
            assert_eq!(flag(list, b"PlainAll"), Some(true));
            assert_eq!(flag(list, b"PlainPartial"), None);
        },
    );
}

#[test]
fn command_button_ready_does_not_require_the_power_s_science() {
    with_game(
        vec![command_button_script(
            b"LockedReady",
            condition::SKIRMISH_COMMAND_BUTTON_READY_ALL,
            b"LockedTeam",
            b"Command_LockedPower",
        )],
        &[],
        &["LockedTeam"],
        |list, ctx, _| {
            let team = team_instance(ctx, b"LockedTeam");
            spawn(list, ctx, team, b"LockedPowerUnit");
        },
        |list, ctx, _| {
            advance_to(list, ctx, 100);
            // `CommandButton::isReady` asks the module's `getPercentReady`,
            // not `canUseSpecialPower`: the missing `RequiredScience`
            // does not make the timer unready.
            assert_eq!(flag(list, b"LockedReady"), Some(true));
        },
    );
}

#[test]
fn command_button_ready_is_false_for_an_unknown_team_or_button() {
    with_game(
        vec![
            command_button_script(
                b"UnknownTeam",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"NoSuchTeam",
                b"Command_TestPower",
            ),
            command_button_script(
                b"UnknownButton",
                condition::SKIRMISH_COMMAND_BUTTON_READY_PARTIAL,
                b"ReadyTeam",
                b"NoSuchButton",
            ),
        ],
        &[],
        &["ReadyTeam"],
        |_, _, _| {},
        |list, ctx, _| {
            advance_to(list, ctx, 2);
            assert_eq!(flag(list, b"UnknownTeam"), None);
            assert_eq!(flag(list, b"UnknownButton"), None);
        },
    );
}

fn power_timer(list: &ObjectList, object: usize) -> (u32, u32) {
    list.objects[object]
        .modules
        .iter()
        .find_map(|module| match &module.state {
            oxide_hour_logic::module::ModuleState::SpecialPower(timer) => {
                Some((timer.available_on_frame, timer.paused_count))
            }
            _ => None,
        })
        .expect("a special power timer")
}

#[test]
fn special_power_create_starts_the_countdown_when_built() {
    // `SpecialPowerModule`'s constructor leaves the power of an object
    // under construction ready from frame 0. `SpecialPowerCreate::
    // onBuildComplete` calls `onSpecialPowerCreation`, whose
    // `startPowerRecharge` makes it ready a reload time (90 frames) after
    // completion. It runs once, so a second completion changes nothing.
    with_game(
        Vec::new(),
        &[],
        &["BuiltTeam"],
        |_, _, _| {},
        |list, ctx, _| {
            let team = team_instance(ctx, b"BuiltTeam");
            let object = spawn_with_status(
                list,
                ctx,
                team,
                b"BuiltPowerStructure",
                OBJECT_STATUS_UNDER_CONSTRUCTION,
            );
            assert_eq!(power_timer(list, object), (0, 0));
            advance_to(list, ctx, 50);
            list.objects[object].status &= !OBJECT_STATUS_UNDER_CONSTRUCTION;
            on_build_complete(list, object, ctx).unwrap();
            assert_eq!(power_timer(list, object), (140, 0));
            advance_to(list, ctx, 60);
            on_build_complete(list, object, ctx).unwrap();
            assert_eq!(power_timer(list, object), (140, 0));
        },
    );
}
