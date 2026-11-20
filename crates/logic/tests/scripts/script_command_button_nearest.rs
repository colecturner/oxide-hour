// `TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE`: the closest enemy or
// neutral object of the named template, or of the named `ObjectTypes` list
// when no template has that name, from the team group's center, then the
// command button at it for every group member. These tests use the real INI,
// script engine, partition and object lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, Object, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::new_map;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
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
Weapon RPGWeapon
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
SpecialPower SuperweaponEmergencyRepair
  ReloadTime = 240000
End
CommandButton Command_RPG
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ENEMY_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 1
End
CommandButton Command_RPG_Neutral
  Command = FIRE_WEAPON
  Options = NEED_TARGET_ENEMY_OBJECT NEED_TARGET_NEUTRAL_OBJECT
  WeaponSlot = PRIMARY
  MaxShotsToFire = 1
End
CommandButton Command_Stop
  Command = STOP
End
CommandButton Command_EmergencyRepair
  Command = SPECIAL_POWER
  SpecialPower = SuperweaponEmergencyRepair
End
CommandSet RPGSet
  1 = Command_RPG
  2 = Command_Stop
End
CommandSet RPGNeutralSet
  1 = Command_RPG_Neutral
End
CommandSet EmergencyRepairSet
  1 = Command_EmergencyRepair
End
ObjectCreationList SUPERWEAPON_RepairVehicles1
  CreateObject
    ObjectNames = RepairVehiclesInArea_InvisibleMarker_Level1
  End
End
Object RepairVehiclesInArea_InvisibleMarker_Level1
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object AmericaInfantryRPGTrooper
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RPGWeapon
  End
  CommandSet = RPGSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object AmericaInfantryRPGTrooperNeutralButtons
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY RPGWeapon
  End
  CommandSet = RPGNeutralSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object EnemyTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
Object TargetA
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
Object TargetC
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
End
Object EnemyPowerTarget
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PowerSource
  KindOf = STRUCTURE IMMOBILE
  CommandSet = EmergencyRepairSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = SuperweaponEmergencyRepair
    OCL = SUPERWEAPON_RepairVehicles1
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object StructureNoPower
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// The neutral player, `Player_1`, its enemy and its ally, each America, and
/// a two-member `TeamA` of `Player_1`. `Player_1` calls `Enemy` an enemy and
/// `Ally` an ally; every other pair is neutral.
fn with_game<F>(scripts: ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, enemies, allies) in [
        ("", false, "", ""),
        ("Player_1", true, "Enemy", "Ally"),
        ("Enemy", false, "Player_1", ""),
        ("Ally", false, "", "Player_1"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        if !enemies.is_empty() {
            set(
                b"playerEnemies",
                DictValue::AsciiString(enemies.as_bytes().to_vec()),
            );
        }
        if !allies.is_empty() {
            set(
                b"playerAllies",
                DictValue::AsciiString(allies.as_bytes().to_vec()),
            );
        }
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
    let team = teams
        .create_team(b"TeamA", &mut keys)
        .expect("the TeamA instance");

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);

    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.scripts = Some(new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts), None, None],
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
    list.partition.init(&data.global_data, Some(&terrain));
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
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

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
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
            name: b"CommandButtonNearest".to_vec(),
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    template: &[u8],
    at: [f32; 3],
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    spawn_on_team(list, ctx, team, template, at)
}

fn spawn_on_team(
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

fn ai(object: &Object) -> &AiState {
    let module = object
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    match &object.modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!(),
    }
}

fn attack_goal(object: &Object) -> oxide_hour_logic::object::ObjectId {
    match &ai(object).machine.as_ref().expect("a machine").state {
        AiStateId::Attack(state) => state.goal,
        other => panic!("not attacking: {other:?}"),
    }
}

fn run_script(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> std::io::Result<()> {
    partition::update(list, ctx)?;
    update_objects(list, ctx)
}

#[test]
fn a_team_fires_a_button_at_the_closest_enemy_of_the_named_template() {
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_RPG"),
            name_parameter(b"EnemyTank"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let near = spawn(list, ctx, 2, b"EnemyTank", [150.0, 100.0, 0.0]);
        let far = spawn(list, ctx, 2, b"EnemyTank", [200.0, 100.0, 0.0]);
        let first = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let second = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the action is ported");
        // The first AI update aims; the next sets the victim it fires at.
        update_objects(list, ctx).expect("the attack is ported");

        let near_id = list.objects[near].id;
        let far_id = list.objects[far].id;
        for member in [first, second] {
            assert_eq!(attack_goal(&list.objects[member]), near_id);
            assert_eq!(ai(&list.objects[member]).current_victim, near_id);
            assert_eq!(
                ai(&list.objects[member]).last_command_source,
                CommandSource::Script
            );
        }
        assert_ne!(near_id, far_id);
    });
}

#[test]
fn the_object_types_fallback_keeps_the_nearest_of_each_type_in_list_order() {
    let scripts = script_list(vec![
        then(
            action::OBJECTLIST_ADDOBJECTTYPE,
            vec![
                name_parameter(b"MyTargets"),
                name_parameter(b"GLAVehicleTechnical"),
            ],
        ),
        then(
            action::OBJECTLIST_ADDOBJECTTYPE,
            vec![name_parameter(b"MyTargets"), name_parameter(b"TargetA")],
        ),
        then(
            action::OBJECTLIST_ADDOBJECTTYPE,
            vec![name_parameter(b"MyTargets"), name_parameter(b"TargetC")],
        ),
        then(
            action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
            vec![
                name_parameter(b"TeamA"),
                name_parameter(b"Command_RPG"),
                name_parameter(b"MyTargets"),
            ],
        ),
        // A missing template and a missing list are not errors; a weapon
        // button at the fallback's null target does nothing.
        then(
            action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
            vec![
                name_parameter(b"TeamA"),
                name_parameter(b"Command_RPG"),
                name_parameter(b"NoSuchType"),
            ],
        ),
    ]);
    with_game(scripts, |list, ctx, team| {
        spawn(list, ctx, 2, b"TargetA", [180.0, 100.0, 0.0]);
        let near = spawn(list, ctx, 2, b"TargetC", [150.0, 100.0, 0.0]);
        let first = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let second = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the list fallback and the missing list are ported");

        let near_id = list.objects[near].id;
        for member in [first, second] {
            assert_eq!(attack_goal(&list.objects[member]), near_id);
        }
    });
}

#[test]
fn a_missing_object_types_list_issues_stop_with_no_target() {
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_Stop"),
            name_parameter(b"NoSuchList"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let first = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let second = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("STOP with the fallback's null target is ported");

        for member in [first, second] {
            assert!(matches!(
                ai(&list.objects[member])
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::Idle
            ));
            assert_eq!(
                ai(&list.objects[member]).last_command_source,
                CommandSource::Script
            );
        }
    });
}

#[test]
fn a_template_with_no_match_returns_without_issuing_stop() {
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_Stop"),
            name_parameter(b"TargetA"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let first = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let second = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the template branch returns without a target");

        for member in [first, second] {
            assert_ne!(
                ai(&list.objects[member]).last_command_source,
                CommandSource::Script
            );
        }
    });
}

#[test]
fn a_group_with_no_ai_uses_the_centroid_of_all_its_members() {
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_EmergencyRepair"),
            name_parameter(b"EnemyPowerTarget"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        spawn_on_team(list, ctx, team, b"PowerSource", [100.0, 100.0, 0.0]);
        spawn_on_team(list, ctx, team, b"StructureNoPower", [300.0, 100.0, 0.0]);
        let near_first = spawn(list, ctx, 2, b"EnemyPowerTarget", [140.0, 100.0, 0.0]);
        let near_center = spawn(list, ctx, 2, b"EnemyPowerTarget", [220.0, 100.0, 0.0]);
        let before = list.objects.len();

        run_script(list, ctx).expect("the no-AI group center is ported");

        assert_eq!(list.objects.len(), before + 1);
        let made = list.objects.len() - 1;
        assert_eq!(
            list.objects[made].position[0],
            list.objects[near_center].position[0]
        );
        assert_ne!(
            list.objects[made].position[0],
            list.objects[near_first].position[0]
        );
    });
}

#[test]
fn affiliation_and_map_status_filter_the_candidates() {
    // Same-player allies pass `PartitionFilterPlayerAffiliation`'s final
    // same-player check; a different player's ally does not.
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_RPG"),
            name_parameter(b"EnemyTank"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        spawn(list, ctx, 3, b"EnemyTank", [120.0, 100.0, 0.0]);
        let enemy = spawn(list, ctx, 2, b"EnemyTank", [200.0, 100.0, 0.0]);
        let member = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the ally is filtered out");
        assert_eq!(attack_goal(&list.objects[member]), list.objects[enemy].id);
    });

    // A neutral target closer than an enemy is chosen with the neutral bit.
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_RPG_Neutral"),
            name_parameter(b"EnemyTank"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let neutral = spawn(list, ctx, 0, b"EnemyTank", [130.0, 100.0, 0.0]);
        spawn(list, ctx, 2, b"EnemyTank", [200.0, 100.0, 0.0]);
        let member = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooperNeutralButtons",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the neutral target is allowed");
        assert_eq!(attack_goal(&list.objects[member]), list.objects[neutral].id);
    });

    // An object with the other map status is skipped.
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_RPG"),
            name_parameter(b"EnemyTank"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let off_map = spawn(list, ctx, 2, b"EnemyTank", [130.0, 100.0, 0.0]);
        list.objects[off_map].off_map = true;
        let on_map = spawn(list, ctx, 2, b"EnemyTank", [200.0, 100.0, 0.0]);
        let member = spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );

        run_script(list, ctx).expect("the off-map target is filtered out");
        assert_eq!(attack_goal(&list.objects[member]), list.objects[on_map].id);
    });
}

#[test]
fn a_special_power_button_runs_at_the_object_but_other_actions_still_stop() {
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_OBJECTTYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"Command_EmergencyRepair"),
            name_parameter(b"EnemyPowerTarget"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let target = spawn(list, ctx, 2, b"EnemyPowerTarget", [200.0, 100.0, 0.0]);
        let source = spawn_on_team(list, ctx, team, b"PowerSource", [100.0, 100.0, 0.0]);
        spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let before = list.objects.len();

        run_script(list, ctx).expect("the special power button is ported");
        assert_eq!(list.objects.len(), before + 1);
        let made = list.objects.len() - 1;
        assert_eq!(
            ctx.things.templates[list.objects[made].template].name,
            b"RepairVehiclesInArea_InvisibleMarker_Level1"
        );
        assert_eq!(
            [
                list.objects[made].position[0],
                list.objects[made].position[1]
            ],
            [
                list.objects[target].position[0],
                list.objects[target].position[1]
            ]
        );
        assert!(list.objects[source].modules.iter().any(|m| matches!(
            &m.state,
            ModuleState::SpecialPower(timer)
                if timer.power == b"SuperweaponEmergencyRepair" && timer.available_on_frame > 0
        )));
    });

    // Another unported action keeps its named stop.
    let scripts = script_list(vec![then(
        action::TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_ENEMY_UNIT,
        vec![name_parameter(b"TeamA"), name_parameter(b"Command_RPG")],
    )]);
    with_game(scripts, |list, ctx, team| {
        spawn_on_team(
            list,
            ctx,
            team,
            b"AmericaInfantryRPGTrooper",
            [100.0, 100.0, 0.0],
        );
        let error = run_script(list, ctx).expect_err("the other action is unported");
        assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        assert_eq!(
            error.to_string(),
            "the script action TEAM_ALL_USE_COMMANDBUTTON_ON_NEAREST_ENEMY_UNIT is not ported"
        );
    });
}
