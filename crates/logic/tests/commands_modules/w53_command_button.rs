//! `Object::doCommandButton`'s `HACK_INTERNET` arm
//! (`reference/ea-Object.cpp:5501-5508`). The stock
//! `Command_ChinaInfantryHackerInternetHack` is the only stock button of that
//! kind (`Data\INI\CommandButton.ini`, used by
//! `ChinaInfantryHackerCommandSet`). Its work lives in
//! `AIUpdateInterface::privateHackInternet` (`reference/ea-AIUpdate.cpp:4144`)
//! and `HackInternetAIUpdate::hackInternet`
//! (`reference/ea-HackInternetAIUpdate.cpp:158`): the AI machine clears, the
//! command source is kept, and the object's `HackInternetAIUpdate` starts its
//! UNPACKING state. A unit with an AI but without that module only keeps the
//! cleared machine; a unit without an AI is left alone. These tests use the
//! real INI, object factory, AI machine and script engine.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_to_position;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::{
    do_command_button, do_command_button_at_object, do_command_button_at_position,
};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const BUTTON: &[u8] = b"Command_ChinaInfantryHackerInternetHack";

/// The stock button values (`Command = HACK_INTERNET`,
/// `Options = OK_FOR_MULTI_SELECT`) and the stock China Hacker's
/// `HackInternetAIUpdate` values (`UnpackTime = 7300`, `PackTime = 5133`,
/// `CashUpdateDelay = 2000`, `CashUpdateDelayFast = 1800`). The two plain
/// objects stand in for any AI unit a script can hand the stock button to.
const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
CommandButton Command_ChinaInfantryHackerInternetHack
  Command = HACK_INTERNET
  Options = OK_FOR_MULTI_SELECT
  TextLabel = CONTROLBAR:InternetHack
End
CommandSet HackerSet
  1 = Command_ChinaInfantryHackerInternetHack
End
Object ChinaInfantryHacker
  KindOf = INFANTRY MONEY_HACKER
  CommandSet = HackerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    UnpackTime = 7300
    PackTime = 5133
    CashUpdateDelay = 2000
    CashUpdateDelayFast = 1800
    RegularCashAmount = 5
    VeteranCashAmount = 6
    EliteCashAmount = 8
    HeroicCashAmount = 10
    XpPerCashUpdate = 1
    PackUnpackVariationFactor = 0.5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object PlainInfantry
  KindOf = INFANTRY
  CommandSet = HackerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object NoAiInfantry
  KindOf = INFANTRY
  CommandSet = HackerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
End
Object ForbiddenHacker
  KindOf = INFANTRY MONEY_HACKER
  CommandSet = HackerSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = HackInternetAIUpdate ModuleTag_AI
    ForbidPlayerCommands = Yes
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4.0
  GeometryHeight = 8.0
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, player, team);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn machine_state(list: &ObjectList, object: usize) -> AiStateId {
    let ModuleState::Ai(state) = &list.objects[object].modules[ai_module(list, object)].state
    else {
        unreachable!("an AI module")
    };
    state.machine.as_ref().expect("a machine").state.clone()
}

fn last_source(list: &ObjectList, object: usize) -> CommandSource {
    let ModuleState::Ai(state) = &list.objects[object].modules[ai_module(list, object)].state
    else {
        unreachable!("an AI module")
    };
    state.last_command_source
}

fn idle_inited(list: &ObjectList, object: usize) -> bool {
    let ModuleState::Ai(state) = &list.objects[object].modules[ai_module(list, object)].state
    else {
        unreachable!("an AI module")
    };
    state.machine.as_ref().expect("a machine").idle_inited
}

fn button(ctx: &NewObjectContext<'_>) -> usize {
    ctx.commands.find_button(BUTTON).expect("the stock button")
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

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"CommandButtonHack".to_vec(),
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

/// The stock button on the stock hacker: `privateHackInternet` clears the
/// machine and keeps the source, then `HackInternetAIUpdate::hackInternet`
/// enters UNPACKING (`reference/ea-HackInternetAIUpdate.cpp:158-170`).
/// `UnpackingState::onEnter`
/// (`reference/ea-HackInternetAIUpdate.cpp:285-309`) draws the variation and
/// assigns `getUnpackTime() * variation` to an `UnsignedInt`, truncating.
/// `UnpackTime = 7300` msec is `ceil(7300 * 30 / 1000) = 219` frames
/// (`reference/ea-INI.cpp:1717-1721`, `reference/ea-GameCommon.h:78-86`).
/// Making the object draws the locomotor's wander angle, wander length
/// factor and wander direction (`crates/logic/src/locomotor.rs:59-68`),
/// then the AI machine's four idle countdown offsets: three for the
/// attack-move sub-machines and one for the machine itself
/// (`crates/logic/src/module.rs:1745-1774`, `reference/ea-AIStates.cpp:690-696`,
/// `:1328`, `:3518-3519`, `:4373-4374`). The eighth draw is the variation;
/// with seed 1 it is `0.8963189`, so 219 frames truncate to 196.
#[test]
fn a_stock_hacker_enters_unpacking_with_the_retail_timing() {
    with_game(ScriptList::default(), |list, ctx, _, team| {
        let mut expected = Random::new(1);
        let pi = std::f32::consts::PI;
        expected.real_f32(-pi / 6.0, pi / 6.0);
        expected.real_f32(0.8, 1.2);
        expected.inclusive_i32(0, 1);
        for _ in 0..4 {
            expected.inclusive_i32(0, 60);
        }
        let variation = expected.real_f32(0.5, 1.5);
        let expected_frames = (219.0 * variation) as u32;

        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let button = button(ctx);
        do_command_button(list, ctx, hacker, button, CommandSource::Script)
            .expect("the stock hacker starts its hack");
        assert_eq!(ctx.random.state(), expected.state());
        match machine_state(list, hacker) {
            AiStateId::HackInternetUnpacking { frames_remaining } => {
                assert_eq!(frames_remaining, expected_frames);
            }
            other => panic!("expected UNPACKING, got {other:?}"),
        }
        assert_eq!(last_source(list, hacker), CommandSource::Script);
    });
}

/// `privateHackInternet` clears the machine and records the command source
/// before it looks for the module. An AI unit without a
/// `HackInternetAIUpdate` has nothing to start, and the original then only
/// debug-crashes: the port leaves the cleared machine, as a script's order to
/// the stock button on a non-hacker must not stop the map.
#[test]
fn a_hack_button_on_an_ai_without_the_module_clears_to_idle() {
    with_game(ScriptList::default(), |list, ctx, _, team| {
        let unit = spawn(list, ctx, b"PlainInfantry", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [200.0, 200.0, 0.0],
            CommandSource::Player,
        )
        .expect("the unit moves");
        assert!(matches!(machine_state(list, unit), AiStateId::MoveTo(_)));
        let random_before = ctx.random.state();
        let idle_before = idle_inited(list, unit);
        let button = button(ctx);
        do_command_button(list, ctx, unit, button, CommandSource::Script)
            .expect("a unit without the hack module is not an unported button");
        assert_eq!(machine_state(list, unit), AiStateId::Idle);
        assert_eq!(last_source(list, unit), CommandSource::Script);
        // `StateMachine::clear` calls the old state's `onExit` but not
        // `AIIdleState::onEnter`, so no initial sleep offset is drawn and the
        // idle state is not initialised.
        assert_eq!(ctx.random.state(), random_before);
        assert_eq!(idle_inited(list, unit), idle_before);
    });
}

/// `aiHackInternet` goes through `AIUpdateInterface::aiDoCommand`, whose
/// `isAllowedToRespondToAiCommands` gate runs before `privateHackInternet`
/// clears anything (`reference/ea-AIUpdate.cpp:2626-2629,4144-4149`). A
/// player's hack on a `ForbidPlayerCommands` hacker and any hack on a dead
/// hacker are ignored, so neither reaches the hack state machine.
#[test]
fn a_hack_button_ignored_by_the_ai_gate_does_not_stop() {
    with_game(ScriptList::default(), |list, ctx, _, team| {
        let forbidden = spawn(list, ctx, b"ForbiddenHacker", team, [100.0, 100.0, 0.0]);
        let before = machine_state(list, forbidden);
        let source = last_source(list, forbidden);
        let button = button(ctx);
        do_command_button(list, ctx, forbidden, button, CommandSource::Player)
            .expect("a player's command to a forbidden hacker is ignored");
        assert_eq!(machine_state(list, forbidden), before);
        assert_eq!(last_source(list, forbidden), source);

        let dead = spawn(list, ctx, b"ChinaInfantryHacker", team, [200.0, 100.0, 0.0]);
        list.objects[dead].effectively_dead = true;
        let before = machine_state(list, dead);
        let source = last_source(list, dead);
        do_command_button(list, ctx, dead, button, CommandSource::Script)
            .expect("a dead hacker ignores the button");
        assert_eq!(machine_state(list, dead), before);
        assert_eq!(last_source(list, dead), source);
    });
}

/// `Object::doCommandButton` only runs the hack when the object has an AI
/// (`reference/ea-Object.cpp:5502`); otherwise it falls through to the
/// original's debug no-op.
#[test]
fn a_hack_button_without_an_ai_does_nothing() {
    with_game(ScriptList::default(), |list, ctx, _, team| {
        let unit = spawn(list, ctx, b"NoAiInfantry", team, [100.0, 100.0, 0.0]);
        let button = button(ctx);
        do_command_button(list, ctx, unit, button, CommandSource::Script)
            .expect("a unit without an AI is a no-op");
    });
}

/// `doCommandButtonAtObject` and `doCommandButtonAtPosition` list
/// `GUI_COMMAND_HACK_INTERNET` among the commands they do not implement, so
/// both are no-ops even for the stock hacker. The machine is untouched.
#[test]
fn a_hack_button_at_a_position_or_object_does_nothing() {
    with_game(ScriptList::default(), |list, ctx, _, team| {
        let hacker = spawn(list, ctx, b"ChinaInfantryHacker", team, [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"PlainInfantry", team, [200.0, 100.0, 0.0]);
        let module = ai_module(list, hacker);
        ai_move_to_position(
            list,
            ctx,
            hacker,
            module,
            [150.0, 150.0, 0.0],
            CommandSource::Player,
        )
        .expect("the hacker moves");
        let before = machine_state(list, hacker);
        let button = button(ctx);
        do_command_button_at_position(
            list,
            ctx,
            hacker,
            button,
            [200.0, 200.0, 0.0],
            CommandSource::Script,
        )
        .expect("a position hack is a no-op");
        assert_eq!(machine_state(list, hacker), before);
        do_command_button_at_object(list, ctx, hacker, button, target, CommandSource::Script)
            .expect("an object hack is a no-op");
        assert_eq!(machine_state(list, hacker), before);
        assert_eq!(last_source(list, hacker), CommandSource::Player);
    });
}

/// A script's `TEAM_USE_COMMANDBUTTON_ABILITY` walks every team member and
/// calls `doCommandButton` with `CMD_FROM_SCRIPT`. With the stock hack button
/// on a team of units without `HackInternetAIUpdate`, each member clears to
/// idle and keeps the script source; the team is not stopped by name.
#[test]
fn a_script_team_hack_button_clears_non_hackers() {
    let scripts = script(vec![then(
        action::TEAM_USE_COMMANDBUTTON_ABILITY,
        vec![
            name_parameter(parameter::TEAM, b"TeamA"),
            name_parameter(parameter::COMMANDBUTTON_ABILITY, BUTTON),
        ],
    )]);
    with_game(scripts, |list, ctx, _, team| {
        let first = spawn(list, ctx, b"PlainInfantry", team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"PlainInfantry", team, [120.0, 100.0, 0.0]);
        for unit in [first, second] {
            let module = ai_module(list, unit);
            ai_move_to_position(
                list,
                ctx,
                unit,
                module,
                [200.0, 200.0, 0.0],
                CommandSource::Player,
            )
            .expect("the unit moves");
        }
        ctx.frame = 1;
        script_engine::update(list, ctx).expect("the script issues the stock button");
        for unit in [first, second] {
            assert_eq!(machine_state(list, unit), AiStateId::Idle);
            assert_eq!(last_source(list, unit), CommandSource::Script);
        }
    });
}
