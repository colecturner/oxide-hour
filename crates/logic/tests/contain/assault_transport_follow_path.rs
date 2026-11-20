// `AssaultTransportAIUpdate`'s base movement commands. Its `aiDoCommand`
// resets the transport for every non-AI command it does not specially
// handle (attack move and attack object reset it too, then record their own
// state), and then lets the base `AIUpdateInterface::aiDoCommand` dispatch.
// `AICMD_MOVE_TO_POSITION`, `AICMD_MOVE_TO_OBJECT` and `AICMD_FOLLOW_PATH`
// enter the plain machine's `AI_MOVE_TO` and `AI_FOLLOW_PATH`; a guard or a
// force-fire at a position resets an earlier attack move.
// References: reference/ea-AssaultTransportAIUpdate.h:83-104,
// reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/Object/
// Update/AIUpdate/AssaultTransportAIUpdate.cpp:88-124,
// reference/ea-AIUpdate.cpp:2626-2700,2888-2930,3383-3415.
//
// The template is shaped like the retail `ChinaVehicleTroopCrawler`: its
// `AssaultTransportAIUpdate` heals members below half health and its
// `TransportContain` has eight slots whose initial payload is the retail
// eight Redguards. The test builds it from INI and drives the real object
// lifecycle so it needs no game installation.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::ai::guard::ai_guard;
use iron_dunes_logic::ai::moving::{
    ai_attack_move_to_position, ai_follow_path, ai_move_to_position,
};
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, AssaultTransport, CommandSource, GuardMode, GuardTarget, ModuleState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::polygon_trigger::PolygonTrigger;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor TroopCrawlerLocomotor
  Surfaces = GROUND
  Speed = 40
  TurnRate = 120
  Acceleration = 1000
  Braking = 1000
  Appearance = FOUR_WHEELS
End
Locomotor RedguardLocomotor
  Surfaces = GROUND
  Speed = 25
  TurnRate = 500
  Acceleration = 100
  Braking = 150
  Appearance = TWO_LEGS
End
Weapon RedguardRifle
  AttackRange = 100.0
  PrimaryDamage = 5.0
End
Object ChinaInfantryRedguard
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL RedguardLocomotor
  WeaponSet
    Weapon = PRIMARY RedguardRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
Object ChinaVehicleTroopCrawler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 240.0
    InitialHealth = 240.0
  End
  Behavior = AssaultTransportAIUpdate ModuleTag_NewAI
    MembersGetHealedAtLifeRatio = 0.5
  End
  Locomotor = SET_NORMAL TroopCrawlerLocomotor
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 50.0
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 8
    InitialPayload = ChinaInfantryRedguard 8
    ScatterNearbyOnExit = No
    HealthRegen%PerSec = 10
    DamagePercentToUnits = 10%
    AllowInsideKindOf = INFANTRY
    ExitDelay = 250
    NumberOfExitPaths = 3
    GoAggressiveOnExit = Yes
  End
  Geometry = BOX
  GeometryMajorRadius = 22.0
  GeometryMinorRadius = 9.0
  GeometryHeight = 13.0
  GeometryIsSmall = No
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    with_game_and_scripts(None, f);
}

fn with_script_game<F>(scripts: ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    with_game_and_scripts(Some(scripts), f);
}

fn with_game_and_scripts<F>(scripts: Option<ScriptList>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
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
            DictValue::AsciiString("FactionChina".into()),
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
    let team = players.players[1].default_team.expect("the human's team");
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let triggers = if scripts.is_some() {
        vec![PolygonTrigger {
            trigger_name: b"Zone".to_vec(),
            points: vec![[0, 0, 0], [300, 0, 0], [300, 300, 0], [0, 300, 0]],
            ..PolygonTrigger::default()
        }]
    } else {
        Vec::new()
    };
    let terrain = Terrain::new(&height_map, &triggers, false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    if let Some(scripts) = scripts {
        list.scripts = Some(script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(&scripts), None],
        ));
    }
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
        // Keep idle moods from looking for targets; only the transport's
        // own updates should change its membership.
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, team);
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
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

fn assault_state(list: &ObjectList, object: usize) -> &AssaultTransport {
    ai_state(list, object)
        .assault_transport
        .as_ref()
        .expect("an assault transport")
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

fn spawn_named(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = spawn(list, ctx, template, team, pos);
    list.objects[object].name = name.to_vec();
    object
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

/// A script kept inactive until the test has let the transport take its
/// initial payload on board.
fn script_list(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"MoveCrawler".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: false,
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

/// The base dispatch now admits `AssaultTransportAIUpdate`, whose machine is
/// the plain `AIStateMachine`: a player's move enters `AI_MOVE_TO` and a
/// player's path enters `AI_FOLLOW_PATH`, keeping the command's source, with
/// no `Unsupported`.
#[test]
fn an_assault_transport_takes_move_to_and_follow_path_commands() {
    with_game(|list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, crawler);
        ai_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("a troop crawler's move takes the base path");
        assert_eq!(
            ai_state(list, crawler).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(
                ai_state(list, crawler)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::MoveTo(_)
            ),
            "{:?}",
            ai_state(list, crawler).machine
        );

        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, crawler);
        ai_follow_path(
            list,
            ctx,
            crawler,
            module,
            vec![[200.0, 200.0, 0.0], [220.0, 220.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .expect("a troop crawler's path command takes the base path");
        assert_eq!(
            ai_state(list, crawler).last_command_source,
            CommandSource::Player
        );
        assert!(
            matches!(
                ai_state(list, crawler)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::FollowPath(_)
            ),
            "{:?}",
            ai_state(list, crawler).machine
        );
    });
}

/// The retail `aiDoCommand` resets the transport before the base dispatch
/// for every non-AI command. Its eight initial passengers have joined as
/// members by the transport's second update; a player's move then forgets
/// them, its next update takes them on again, and a script's path does the
/// same. An AI command leaves them alone, as `CMD_FROM_AI` never resets.
#[test]
fn a_non_ai_command_resets_the_transports_members() {
    with_game(|list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, crawler);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates are ported");
        }
        let joined = assault_state(list, crawler);
        assert_eq!(joined.members.len(), 8, "the retail initial payload");
        assert!(joined.new_occupants_are_new_members);

        ai_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [300.0, 300.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's move resets and then takes the base path");
        assert_eq!(
            assault_state(list, crawler),
            &AssaultTransport::default(),
            "a player's command forgets the transport's members"
        );

        update_objects(list, ctx).expect("the next update takes the riders on again");
        assert_eq!(
            assault_state(list, crawler).members.len(),
            8,
            "the container still holds its passengers"
        );

        ai_follow_path(
            list,
            ctx,
            crawler,
            module,
            vec![[300.0, 320.0, 0.0]],
            INVALID_ID,
            CommandSource::Script,
            false,
        )
        .expect("a script's path resets and then takes the base path");
        assert_eq!(
            assault_state(list, crawler),
            &AssaultTransport::default(),
            "a script's command forgets the transport's members too"
        );

        update_objects(list, ctx).expect("the next update takes the riders on again");
        let members = assault_state(list, crawler).clone();
        assert_eq!(members.members.len(), 8);
        ai_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [320.0, 320.0, 0.0],
            CommandSource::Ai,
        )
        .expect("an AI move takes the base path");
        assert_eq!(
            assault_state(list, crawler),
            &members,
            "an AI command does not reset the transport"
        );
    });
}

/// A script's move to the nearest object is `AICMD_MOVE_TO_OBJECT` from
/// `CMD_FROM_SCRIPT`; the assault transport's default command resets it
/// before the base dispatch, so the members are gone as the move begins.
/// The script runs after the initial payload has joined, and only the
/// script engine is updated so the reset is visible before the transport's
/// next update takes the riders on again.
#[test]
fn a_script_move_to_object_resets_the_transports_members() {
    let scripts = script_list(vec![then(
        action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
        vec![
            name_parameter(b"Crawler"),
            name_parameter(b"ChinaInfantryRedguard"),
            name_parameter(b"Zone"),
        ],
    )]);
    with_script_game(scripts, |list, ctx, team| {
        let neutral = ctx.players.players[0]
            .default_team
            .expect("the neutral player's team");
        let crawler = spawn_named(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            b"Crawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let target = spawn(
            list,
            ctx,
            b"ChinaInfantryRedguard",
            neutral,
            [150.0, 100.0, 0.0],
        );
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates are ported");
        }
        assert_eq!(
            assault_state(list, crawler).members.len(),
            8,
            "the retail initial payload joined before the script runs"
        );
        list.scripts.as_mut().expect("the script engine").sides[1].scripts[0].active = true;
        script_engine::update(list, ctx).expect("the script's move-to-object is ported");
        assert_eq!(
            assault_state(list, crawler),
            &AssaultTransport::default(),
            "a script's command forgets the transport's members"
        );
        let state = ai_state(list, crawler);
        assert_eq!(state.last_command_source, CommandSource::Script);
        assert!(
            matches!(
                state.machine.as_ref().expect("a machine").state,
                AiStateId::MoveTo(_)
            ),
            "{:?}",
            state.machine
        );
        assert_eq!(
            state.machine.as_ref().expect("a machine").goal_object,
            list.objects[target].id
        );
    });
}

/// `AssaultTransportAIUpdate::aiDoCommand`'s default arm resets the
/// transport for a guard and for a force-fire at a position, as it does for
/// a move. In the Golden replay at frame 21193 a player's guard order to a
/// selection holding an attack-moving Troop Crawler left its attack move
/// recorded; its next update ordered it back onto the attack move and drew
/// an extra idle offset.
#[test]
fn a_guard_or_attack_position_forgets_an_attack_move() {
    with_game(|list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, crawler);
        let attack_move = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
            ai_attack_move_to_position(
                list,
                ctx,
                crawler,
                module,
                [300.0, 300.0, 0.0],
                CommandSource::Player,
            )
            .expect("a player's attack move");
            assert!(assault_state(list, crawler).is_attack_move);
        };

        attack_move(list, ctx);
        ai_guard(
            list,
            ctx,
            crawler,
            module,
            GuardTarget::Position([120.0, 120.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Player,
        )
        .expect("a player's guard");
        assert_eq!(
            assault_state(list, crawler),
            &AssaultTransport::default(),
            "a guard forgets the attack move"
        );
        assert!(matches!(
            ai_state(list, crawler)
                .machine
                .as_ref()
                .expect("a machine")
                .state,
            AiStateId::Guard(_)
        ));
        update_objects(list, ctx).expect("the transport's update");
        assert!(
            matches!(
                ai_state(list, crawler)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::Guard(_)
            ),
            "the update does not resume the attack move"
        );

        attack_move(list, ctx);
        ai_attack_position(
            list,
            ctx,
            crawler,
            module,
            [150.0, 150.0, 0.0],
            1,
            CommandSource::Player,
        )
        .expect("a player's force-fire");
        assert!(!assault_state(list, crawler).is_attack_move);
    });
}

/// A player's evacuate is `aiEvacuate(FALSE, CMD_FROM_PLAYER)` through
/// `aiDoCommand`, so the assault transport's default arm resets it too: an
/// attack move it was on is forgotten, and once it arrives it does not take
/// the attack move up again (`AssaultTransportAIUpdate.cpp:83-115,316-322`,
/// `AIGroup.cpp:2475-2508`). In a crafted Defcon 6 replay a Listening
/// Outpost told to attack-move and then to evacuate went back onto the
/// attack move when it arrived, drawing an extra idle offset at frame 3995.
#[test]
fn a_player_evacuate_forgets_an_attack_move() {
    with_game(|list, ctx, team| {
        let crawler = spawn(
            list,
            ctx,
            b"ChinaVehicleTroopCrawler",
            team,
            [100.0, 100.0, 0.0],
        );
        let module = ai_module(list, crawler);
        for _ in 0..4 {
            update_objects(list, ctx).expect("the troop crawler's updates are ported");
        }
        assert_eq!(assault_state(list, crawler).members.len(), 8);
        ai_attack_move_to_position(
            list,
            ctx,
            crawler,
            module,
            [160.0, 100.0, 0.0],
            CommandSource::Player,
        )
        .expect("a player's attack move");
        assert!(assault_state(list, crawler).is_attack_move);

        iron_dunes_logic::ai::evacuate::group_evacuate(
            list,
            ctx,
            &[crawler],
            CommandSource::Player,
        )
        .expect("a player's evacuate");
        assert!(
            !assault_state(list, crawler).is_attack_move,
            "an evacuate forgets the attack move"
        );
        let attack_moving = |list: &ObjectList| {
            matches!(
                ai_state(list, crawler)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::AttackMoveTo(_)
            )
        };
        assert!(
            attack_moving(list),
            "privateEvacuate leaves the transport's own move alone"
        );
        let mut frames = 0;
        while attack_moving(list) {
            update_objects(list, ctx).expect("the transport's update");
            frames += 1;
            assert!(frames < 900, "the attack move ends");
        }
        for _ in 0..30 {
            update_objects(list, ctx).expect("the transport's update");
            assert!(
                !attack_moving(list),
                "the update does not resume the attack move: {:?}",
                ai_state(list, crawler).machine
            );
        }
    });
}
