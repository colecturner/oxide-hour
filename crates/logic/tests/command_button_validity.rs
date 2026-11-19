// `CommandButton::isValidToUseOn` with no target: an upgrade's queue and
// effect, a button that needs a target, and otherwise
// `ActionManager::canDoSpecialPower`'s module and no-target power-kind
// checks. The stock `Command_ColonelBurtonDetonateCharges` is one of the
// twelve no-target `SPECIAL_POWER` buttons; `TEAM_PARTIAL_USE_COMMANDBUTTON`
// uses this gate directly. These tests use the real INI, script engine,
// object lifecycle and OCL special power. `ControlBar.cpp`, `SpecialPower.cpp`,
// `ActionManager.cpp` and `ScriptActions.cpp`.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::client_action::{command_availability, Availability};
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::CommandSource;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::production::production;
use iron_dunes_logic::script_engine::new_map;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::upgrade::template_mask;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const POWER: &[u8] = b"SpecialPower_ColonelBurtonDetonateCharges";
const LOCKED_POWER: &[u8] = b"SpecialPower_ColonelBurtonDetonateChargesLocked";

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Science SCIENCE_ColonelBurton
End
SpecialPower SpecialPower_ColonelBurtonDetonateCharges
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 1000
End
SpecialPower SpecialPower_ColonelBurtonDetonateChargesLocked
  Enum = SPECIAL_REMOTE_CHARGES
  ReloadTime = 1000
  RequiredScience = SCIENCE_ColonelBurton
End
SpecialPower SpecialPower_SneakAttack
  Enum = SPECIAL_SNEAK_ATTACK
  ReloadTime = 1000
End
ObjectCreationList OCL_ColonelBurtonDetonateCharges
  CreateObject
    ObjectNames = ColonelBurtonChargeMarker
  End
End
Object ColonelBurtonChargeMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
CommandButton Command_ColonelBurtonDetonateCharges
  Command = SPECIAL_POWER
  SpecialPower = SpecialPower_ColonelBurtonDetonateCharges
  Options = OK_FOR_MULTI_SELECT
End
CommandButton Command_ColonelBurtonDetonateChargesAtObject
  Command = SPECIAL_POWER
  SpecialPower = SpecialPower_ColonelBurtonDetonateCharges
  Options = NEED_TARGET_ENEMY_OBJECT
End
CommandButton Command_ColonelBurtonDetonateChargesAtPosition
  Command = SPECIAL_POWER
  SpecialPower = SpecialPower_ColonelBurtonDetonateCharges
  Options = NEED_TARGET_POS
End
CommandButton Command_ColonelBurtonDetonateChargesLocked
  Command = SPECIAL_POWER
  SpecialPower = SpecialPower_ColonelBurtonDetonateChargesLocked
  Options = OK_FOR_MULTI_SELECT
End
CommandButton Command_SneakAttack
  Command = SPECIAL_POWER
  SpecialPower = SpecialPower_SneakAttack
  Options = OK_FOR_MULTI_SELECT
End
CommandSet BurtonSet
  1 = Command_ColonelBurtonDetonateCharges
End
CommandSet BurtonTargetSet
  1 = Command_ColonelBurtonDetonateChargesAtObject
  2 = Command_ColonelBurtonDetonateChargesAtPosition
End
CommandSet BurtonLockedSet
  1 = Command_ColonelBurtonDetonateChargesLocked
End
CommandSet SneakSet
  1 = Command_SneakAttack
End
Object ColonelBurton
  KindOf = INFANTRY
  CommandSet = BurtonSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Charges
    SpecialPowerTemplate = SpecialPower_ColonelBurtonDetonateCharges
    OCL = OCL_ColonelBurtonDetonateCharges
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object ColonelBurtonWithoutModule
  KindOf = INFANTRY
  CommandSet = BurtonSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object ColonelBurtonTargeted
  KindOf = INFANTRY
  CommandSet = BurtonTargetSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Charges
    SpecialPowerTemplate = SpecialPower_ColonelBurtonDetonateCharges
    OCL = OCL_ColonelBurtonDetonateCharges
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object ColonelBurtonLocked
  KindOf = INFANTRY
  CommandSet = BurtonLockedSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Charges
    SpecialPowerTemplate = SpecialPower_ColonelBurtonDetonateChargesLocked
    OCL = OCL_ColonelBurtonDetonateCharges
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object SneakAttackUnit
  KindOf = INFANTRY
  CommandSet = SneakSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Sneak
    SpecialPowerTemplate = SpecialPower_SneakAttack
    OCL = OCL_ColonelBurtonDetonateCharges
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Upgrade Upgrade_Armor
  Type = OBJECT
  BuildCost = 100
  BuildTime = 10.0
End
CommandButton Command_Armor
  Command = OBJECT_UPGRADE
  Upgrade = Upgrade_Armor
End
CommandSet UpgradeSet
  1 = Command_Armor
End
Object UpgradePending
  KindOf = STRUCTURE IMMOBILE
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = ArmorUpgrade ModuleTag_Armor
    TriggeredBy = Upgrade_Armor
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object UpgradeAlreadyDone
  KindOf = STRUCTURE IMMOBILE
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = GrantUpgradeCreate ModuleTag_Grant
    UpgradeToGrant = Upgrade_Armor
    ExemptStatus = UNDER_CONSTRUCTION
  End
  Behavior = ArmorUpgrade ModuleTag_Armor
    TriggeredBy = Upgrade_Armor
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Recruit
  KindOf = INFANTRY
  BuildCost = 50
  BuildTime = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
CommandButton Command_Recruit
  Command = UNIT_BUILD
  Object = Recruit
End
CommandSet BusySet
  1 = Command_Armor
  2 = Command_Recruit
End
Object UpgradeBusy
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BusySet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Behavior = ArmorUpgrade ModuleTag_Armor
    TriggeredBy = Upgrade_Armor
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object UpgradeUnaffected
  KindOf = STRUCTURE IMMOBILE
  CommandSet = UpgradeSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object NeverBuilt
  KindOf = INFANTRY
  Buildable = No
  BuildCost = 50
  BuildTime = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object BuiltByAi
  KindOf = INFANTRY
  Buildable = Only_By_AI
  BuildCost = 50
  BuildTime = 10.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
CommandButton Command_NeverBuilt
  Command = UNIT_BUILD
  Object = NeverBuilt
End
CommandButton Command_BuiltByAi
  Command = UNIT_BUILD
  Object = BuiltByAi
End
CommandButton Command_ConstructNeverBuilt
  Command = DOZER_CONSTRUCT
  Object = NeverBuilt
End
CommandSet BarracksSet
  1 = Command_Recruit
  2 = Command_NeverBuilt
  3 = Command_BuiltByAi
  4 = Command_ConstructNeverBuilt
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  CommandSet = BarracksSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 9
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// The neutral player and `Player_1`, who owns `TeamA`. The script side is
/// `Player_1`.
fn with_game<F>(scripts: ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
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
    let mut team_dict = Dict::default();
    team_dict.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString(b"TeamA".to_vec()),
    );
    team_dict.set(
        keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString(b"Player_1".to_vec()),
    );
    sides.teams.push(team_dict);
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
    let team = teams
        .create_team(b"TeamA", &mut keys)
        .expect("the TeamA instance");

    let height_map = WorldHeightMap {
        width: 200,
        height: 200,
        data: vec![0; 200 * 200],
        boundaries: vec![(100, 100)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);

    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.scripts = Some(new_map(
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, player, team);
}

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

fn real_parameter(value: f32) -> Parameter {
    Parameter {
        real: value,
        ..parameter(parameter::REAL)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script_list(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"CommandButtonValidity".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: true,
            easy: true,
            normal: true,
            hard: true,
            is_subroutine: false,
            delay_evaluation_seconds: 0,
            or_conditions: vec![vec![Condition {
                condition_type: condition::CONDITION_TRUE,
                parameters: Vec::new(),
            }]],
            actions,
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    }
}

fn partial_use(button: &[u8]) -> ScriptAction {
    then(
        action::TEAM_PARTIAL_USE_COMMANDBUTTON,
        vec![
            real_parameter(100.0),
            name_parameter(parameter::TEAM, b"TeamA"),
            name_parameter(parameter::COMMANDBUTTON_ALL_ABILITIES, button),
        ],
    )
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    template: &[u8],
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn markers(list: &ObjectList, ctx: &NewObjectContext<'_>) -> usize {
    let template = ctx
        .things
        .find_index(b"ColonelBurtonChargeMarker")
        .expect("a marker template");
    list.objects
        .iter()
        .filter(|object| object.template == template)
        .count()
}

#[test]
fn a_no_target_special_power_button_is_valid_to_use() {
    let scripts = script_list(vec![partial_use(b"Command_ColonelBurtonDetonateCharges")]);
    with_game(scripts, |list, ctx, player, team| {
        let burton = spawn(list, ctx, team, b"ColonelBurton", [100.0, 100.0, 0.0]);

        update_objects(list, ctx).expect("the no-target power is ported");

        assert_eq!(markers(list, ctx), 1);
        assert_eq!(
            list.scripts.as_ref().unwrap().triggered_special_powers,
            vec![(player, POWER.to_vec(), list.objects[burton].id)]
        );
    });
}

#[test]
fn a_no_target_special_power_button_without_the_module_is_invalid() {
    let scripts = script_list(vec![partial_use(b"Command_ColonelBurtonDetonateCharges")]);
    with_game(scripts, |list, ctx, _, team| {
        spawn(
            list,
            ctx,
            team,
            b"ColonelBurtonWithoutModule",
            [100.0, 100.0, 0.0],
        );

        update_objects(list, ctx).expect("an absent module is a false answer");

        assert_eq!(markers(list, ctx), 0);
        assert!(list
            .scripts
            .as_ref()
            .unwrap()
            .triggered_special_powers
            .is_empty());
    });
}

#[test]
fn a_no_target_special_power_does_not_check_science_for_validity() {
    let scripts = script_list(vec![partial_use(
        b"Command_ColonelBurtonDetonateChargesLocked",
    )]);
    with_game(scripts, |list, ctx, player, team| {
        let burton = spawn(list, ctx, team, b"ColonelBurtonLocked", [100.0, 100.0, 0.0]);

        update_objects(list, ctx).expect("a script forces the power");

        let science = ctx.name_keys.name_to_key(b"SCIENCE_ColonelBurton");
        assert!(!ctx.players.players[player].has_science(science));
        // `isValidToUseOn` passes `checkSourceRequirements` false, and
        // `doCommandButton` forces a script's power, so the missing science
        // does not stop the first use.
        assert_eq!(markers(list, ctx), 1);
        assert_eq!(
            list.scripts.as_ref().unwrap().triggered_special_powers,
            vec![(player, LOCKED_POWER.to_vec(), list.objects[burton].id)]
        );
    });
}

#[test]
fn a_non_script_special_power_still_needs_the_required_science() {
    let scripts = script_list(vec![then(
        action::PLAYER_GRANT_SCIENCE,
        vec![
            name_parameter(parameter::SIDE, b"Player_1"),
            name_parameter(parameter::SCIENCE, b"SCIENCE_ColonelBurton"),
        ],
    )]);
    with_game(scripts, |list, ctx, player, team| {
        let burton = spawn(list, ctx, team, b"ColonelBurtonLocked", [100.0, 100.0, 0.0]);
        let button = ctx
            .commands
            .find_button(b"Command_ColonelBurtonDetonateChargesLocked")
            .expect("the locked button");

        do_command_button(list, ctx, burton, button, CommandSource::Player)
            .expect("a missing science is a false answer");
        assert_eq!(markers(list, ctx), 0);

        update_objects(list, ctx).expect("the science is granted");
        let science = ctx.name_keys.name_to_key(b"SCIENCE_ColonelBurton");
        assert!(ctx.players.players[player].has_science(science));

        do_command_button(list, ctx, burton, button, CommandSource::Player)
            .expect("the science gate is ported");
        assert_eq!(markers(list, ctx), 1);
    });
}

#[test]
fn a_no_target_power_that_needs_a_target_is_invalid() {
    let scripts = script_list(vec![partial_use(b"Command_SneakAttack")]);
    with_game(scripts, |list, ctx, _, team| {
        spawn(list, ctx, team, b"SneakAttackUnit", [100.0, 100.0, 0.0]);

        update_objects(list, ctx).expect("a power that needs a target is a false answer");

        assert_eq!(markers(list, ctx), 0);
        assert!(list
            .scripts
            .as_ref()
            .unwrap()
            .triggered_special_powers
            .is_empty());
    });
}

#[test]
fn targeted_special_power_buttons_still_need_their_target() {
    let scripts = script_list(vec![
        partial_use(b"Command_ColonelBurtonDetonateChargesAtObject"),
        partial_use(b"Command_ColonelBurtonDetonateChargesAtPosition"),
    ]);
    with_game(scripts, |list, ctx, _, team| {
        spawn(
            list,
            ctx,
            team,
            b"ColonelBurtonTargeted",
            [100.0, 100.0, 0.0],
        );

        update_objects(list, ctx).expect("a missing target is a false answer");

        assert_eq!(markers(list, ctx), 0);
        assert!(list
            .scripts
            .as_ref()
            .unwrap()
            .triggered_special_powers
            .is_empty());
    });
}

#[test]
fn the_upgrade_branch_keeps_its_queue_and_effect_checks() {
    let scripts = script_list(vec![
        partial_use(b"Command_Armor"),
        // The first use queues the pending object's upgrade; the second
        // sees that upgrade in its queue and refuses it.
        partial_use(b"Command_Armor"),
    ]);
    with_game(scripts, |list, ctx, player, team| {
        ctx.players.players[player].money = 1000;
        let pending = spawn(list, ctx, team, b"UpgradePending", [100.0, 100.0, 0.0]);
        let done = spawn(list, ctx, team, b"UpgradeAlreadyDone", [130.0, 100.0, 0.0]);
        let unaffected = spawn(list, ctx, team, b"UpgradeUnaffected", [160.0, 100.0, 0.0]);

        update_objects(list, ctx).expect("the upgrade branch is unchanged");

        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .position(|upgrade| upgrade.name == b"Upgrade_Armor")
            .expect("Upgrade_Armor");
        let mask = template_mask(&ctx.upgrades.templates[upgrade]);
        let queue = |object| production(list, ctx, object).unwrap().queue.clone();

        assert_eq!(queue(pending).len(), 1);
        assert_eq!(queue(pending)[0].upgrade, Some(upgrade));
        assert_eq!(list.objects[pending].upgrades_completed & mask, 0);
        assert!(queue(done).is_empty());
        assert_eq!(list.objects[done].upgrades_completed & mask, mask);
        assert!(queue(unaffected).is_empty());
        assert_eq!(list.objects[unaffected].upgrades_completed & mask, 0);
        assert_eq!(ctx.players.players[player].money, 900);
    });
}

#[test]
fn a_unit_in_production_makes_an_upgrade_button_invalid() {
    // `ProductionEntry` keeps `m_objectToProduce` and `m_upgradeToResearch`
    // in one union, so `isValidToUseOn`'s `getProductionUpgrade() != NULL`
    // also refuses an object building a unit (ShockWave z6, frame 25209:
    // retail skips two war factories and a barracks, so 50% of the
    // remaining twelve never reaches the propaganda center).
    let scripts = script_list(vec![partial_use(b"Command_Armor")]);
    with_game(scripts, |list, ctx, player, team| {
        ctx.players.players[player].money = 1000;
        let busy = spawn(list, ctx, team, b"UpgradeBusy", [100.0, 100.0, 0.0]);
        let idle = spawn(list, ctx, team, b"UpgradePending", [130.0, 100.0, 0.0]);
        let recruit = ctx
            .commands
            .find_button(b"Command_Recruit")
            .expect("the recruit button");
        do_command_button(list, ctx, busy, recruit, CommandSource::Player)
            .expect("a unit is queued");
        let queue = |list: &ObjectList, ctx: &NewObjectContext<'_>, object| {
            production(list, ctx, object).unwrap().queue.clone()
        };
        assert_eq!(queue(list, ctx, busy).len(), 1);
        assert_eq!(queue(list, ctx, busy)[0].upgrade, None);
        assert_eq!(ctx.players.players[player].money, 950);

        update_objects(list, ctx).expect("the partial use runs");

        let upgrade = ctx
            .upgrades
            .templates
            .iter()
            .position(|upgrade| upgrade.name == b"Upgrade_Armor")
            .expect("Upgrade_Armor");
        let busy_queue = queue(list, ctx, busy);
        assert_eq!(busy_queue.len(), 1);
        assert_eq!(busy_queue[0].upgrade, None);
        let idle_queue = queue(list, ctx, idle);
        assert_eq!(idle_queue.len(), 1);
        assert_eq!(idle_queue[0].upgrade, Some(upgrade));
        assert_eq!(ctx.players.players[player].money, 850);
    });
}

#[test]
fn a_different_unported_script_action_still_stops_by_name() {
    let scripts = script_list(vec![then(
        action::PLAYER_DISABLE_FACTORIES,
        vec![name_parameter(parameter::SIDE, b"Player_1")],
    )]);
    with_game(scripts, |list, ctx, _, _| {
        let error = update_objects(list, ctx).expect_err("the action is not ported");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "the script action PLAYER_DISABLE_FACTORIES is not ported"
        );
    });
}

/// `getCommandAvailability` hides a `UNIT_BUILD` or `DOZER_CONSTRUCT`
/// button whose template is `Buildable = No`, or `Only_By_AI` for a human
/// player (`ControlBarCommand.cpp:1143, 1199`): the USA barracks' set
/// names the unbuildable AmericaInfantryBiohazardTech. A buildable unit
/// stays a plain button, and the hidden construct button outranks the
/// non-dozer's restriction.
#[test]
fn an_unbuildable_template_hides_its_build_button() {
    with_game(script_list(Vec::new()), |list, ctx, player, team| {
        ctx.players.players[player].money = 1000;
        let barracks = spawn(list, ctx, team, b"Barracks", [100.0, 100.0, 0.0]);
        let mut availability = |name: &[u8]| {
            let button = ctx.commands.find_button(name).expect("a button");
            command_availability(list, ctx, barracks, button)
        };
        assert_eq!(availability(b"Command_Recruit"), Availability::Available);
        assert_eq!(availability(b"Command_NeverBuilt"), Availability::Hidden);
        assert_eq!(availability(b"Command_BuiltByAi"), Availability::Hidden);
        assert_eq!(
            availability(b"Command_ConstructNeverBuilt"),
            Availability::Hidden
        );
    });
}
