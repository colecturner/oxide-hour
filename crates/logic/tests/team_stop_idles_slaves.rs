//! `ScriptActions::doTeamStop` idles its team through `AIGroup::groupIdle`
//! (`ScriptActions.cpp:4568-4576` in the EA checkout), and so do
//! `doTeamStartSequentialScript` and `doTeamIdleForFramecount`
//! (`:4783-4790`, `:4888-4897`). Besides `aiIdle` on every member,
//! `groupIdle` tells a spawner's slaves to go idle
//! (`SpawnBehavior::orderSlavesToGoIdle`) and stops the riders of a member
//! with no AI (`AIGroup.cpp:2051-2106`). In 05-01-50 a script stopped a
//! team with an angry mob nexus twice at frame 14403; retail idled each of
//! its ten members twice more through the nexus, drawing their idle
//! offsets, and the port, idling only the team's members, drew 20 fewer.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// The stock angry mob's block, with the ratio under test substituted.
fn objects(squirrelliness: &str) -> String {
    format!(
        "\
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
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DeathType = NORMAL
End
Object MobNexus
  KindOf = INFANTRY MOB_NEXUS
  VisionRange = 150.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = SpawnBehavior ModuleTag_Spawn
    SpawnNumber = 1
    SpawnTemplateName = MobMember
    InitialBurst = 1
    ExitByBudding = Yes
  End
  Behavior = QueueProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X: 0 Y: 0 Z: 0
    NaturalRallyPoint = X: 0 Y: 0 Z: 0
    ExitDelay = 0
    InitialBurst = 1
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_WANDER Legs
  Locomotor = SET_PANIC Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
Object MobMember
  KindOf = INFANTRY
  VisionRange = 150.0
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes
    MoodAttackCheckRate = 1
  End
  Behavior = MobMemberSlavedUpdate ModuleTag_Mob
    MustCatchUpRadius = 40
    NoNeedToCatchUpRadius = 15
    Squirrelliness = {squirrelliness}
    CatchUpCrisisBailTime = 30
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_WANDER Legs
  Locomotor = SET_PANIC Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
Object Enemy
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
  GeometryHeight = 4.0
End
"
    )
}

fn with_game<F>(squirrelliness: &str, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(
        objects(squirrelliness).as_bytes(),
        LoadType::Overwrite,
        None,
    )
    .unwrap();
    // A mood's range is vision times this modifier; the game data's is 0.
    data.ai_data.guard_outer_modifier_ai = 2.0;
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
        .position(|p| p.name == b"Human")
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name == b"Computer")
        .expect("a computer player");
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    players.players[computer]
        .relations
        .insert(human, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn mob_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::MobMemberSlaved { .. }))
        .expect("a MobMemberSlavedUpdate module")
}

/// The nexus's spawner, off so it cannot make members of its own, with
/// the counts the self-tasking test wants.
fn set_spawn_counts(
    list: &mut ObjectList,
    nexus: usize,
    spawn_count: u32,
    self_tasking_spawn_count: u32,
) {
    let module = list.objects[nexus]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Spawn(_)))
        .expect("a SpawnBehavior");
    let ModuleState::Spawn(state) = &mut list.objects[nexus].modules[module].state else {
        unreachable!("a SpawnBehavior module");
    };
    state.active = false;
    state.spawn_count = spawn_count;
    state.self_tasking_spawn_count = self_tasking_spawn_count;
}

fn enslave(list: &mut ObjectList, member: usize, nexus: usize) {
    let module = mob_module(list, member);
    let slaver = list.objects[nexus].id;
    let ModuleState::MobMemberSlaved { slaver: field, .. } =
        &mut list.objects[member].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *field = slaver;
}

fn team_name(ctx: &NewObjectContext<'_>, team: usize) -> Vec<u8> {
    ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .name
        .clone()
}

fn parameter(name: &[u8], int: i32) -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int,
        real: 0.0,
        string: name.to_vec(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

/// One script that runs `action_type` once, then a frame of updates.
fn run_team_action(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    action_type: i32,
    parameters: Vec<Parameter>,
) {
    let scripts = ScriptList {
        scripts: vec![Script {
            name: b"Stop".to_vec(),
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
            actions: vec![ScriptAction {
                action_type,
                parameters,
            }],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    };
    list.scripts = Some(iron_dunes_logic::script_engine::new_map(
        &*ctx.teams,
        &mut *ctx.name_keys,
        &mut *ctx.random,
        &[None, Some(&scripts)],
    ));
    update_objects(list, ctx).unwrap();
}

/// A nexus in the computer's team and its member in the human's: only the
/// nexus is in the stopped team, so only `orderSlavesToGoIdle` reaches the
/// member, which is busy from the AI until something idles it.
fn nexus_and_member(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    human: usize,
    computer: usize,
) -> (usize, usize) {
    let computer_team = ctx.players.players[computer].default_team.unwrap();
    let human_team = ctx.players.players[human].default_team.unwrap();
    let nexus = spawn(list, ctx, b"MobNexus", computer_team, [200.0, 200.0, 0.0]);
    let member = spawn(list, ctx, b"MobMember", human_team, [210.0, 200.0, 0.0]);
    set_spawn_counts(list, nexus, 1, 0);
    let id = list.objects[member].id;
    let module = list.objects[nexus]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Spawn(_)))
        .expect("a SpawnBehavior");
    let ModuleState::Spawn(state) = &mut list.objects[nexus].modules[module].state else {
        unreachable!("a SpawnBehavior module");
    };
    state.spawn_ids = vec![id];
    enslave(list, member, nexus);
    let module = ai_module(list, member);
    let ModuleState::Ai(ai) = &mut list.objects[member].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_mut().expect("a machine").state = AiStateId::Busy;
    ai.last_command_source = CommandSource::Ai;
    (member, computer_team)
}

fn member_state(list: &ObjectList, member: usize) -> (bool, CommandSource) {
    let module = ai_module(list, member);
    let ModuleState::Ai(ai) = &list.objects[member].modules[module].state else {
        unreachable!("an AI module");
    };
    (
        ai.machine.as_ref().expect("a machine").state == AiStateId::Idle,
        ai.last_command_source,
    )
}

#[test]
fn a_team_stop_idles_its_spawners_slaves() {
    with_game("0.0", |list, ctx, human, computer| {
        let (member, team) = nexus_and_member(list, ctx, human, computer);
        let name = team_name(ctx, team);
        run_team_action(list, ctx, action::TEAM_STOP, vec![parameter(&name, 0)]);
        assert_eq!(member_state(list, member), (true, CommandSource::Script));
    });
}

#[test]
fn a_team_idle_for_framecount_idles_its_spawners_slaves() {
    with_game("0.0", |list, ctx, human, computer| {
        let (member, team) = nexus_and_member(list, ctx, human, computer);
        let name = team_name(ctx, team);
        run_team_action(
            list,
            ctx,
            action::TEAM_IDLE_FOR_FRAMECOUNT,
            vec![parameter(&name, 0), parameter(b"", 30)],
        );
        assert_eq!(member_state(list, member), (true, CommandSource::Script));
    });
}

/// `privateIdle`'s `clear()` ends in `StateMachine::internalClear`, which
/// forgets the goal object and zeroes the goal position
/// (`StateMachine.cpp:333-338`). In d5 a mob member idled by its stopped
/// nexus kept the victim position it had attacked, so its catch-up found
/// itself already headed near the nexus's goal and asked for no path, where
/// retail's zeroed goal made it move.
#[test]
fn idling_a_slave_clears_its_goal() {
    with_game("0.0", |list, ctx, human, computer| {
        let (member, team) = nexus_and_member(list, ctx, human, computer);
        let module = ai_module(list, member);
        let ModuleState::Ai(ai) = &mut list.objects[member].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = ai.machine.as_mut().expect("a machine");
        machine.goal_position = [300.0, 250.0, 10.0];
        machine.goal_object = 12345;
        let name = team_name(ctx, team);
        run_team_action(list, ctx, action::TEAM_STOP, vec![parameter(&name, 0)]);
        let ModuleState::Ai(ai) = &list.objects[member].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = ai.machine.as_ref().expect("a machine");
        assert_eq!(machine.state, AiStateId::Idle);
        assert_eq!(machine.goal_position, [0.0; 3]);
        assert_eq!(machine.goal_object, iron_dunes_logic::object::INVALID_ID);
    });
}
