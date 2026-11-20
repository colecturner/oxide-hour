//! `MobMemberSlavedUpdate::update`'s `maySpawnSelfTaskAI` branch: a
//! standing mob member whose nexus is busy may pick its own mood target
//! while fewer than `Squirrelliness` of the nexus's members are already
//! self tasking, attack it with 999 shots from the AI, and mark itself
//! self tasking. The nexus's command source, its spawned count and the
//! clamped ratio all gate the branch. The values below come from the
//! stock angry mob's blocks; the objects go through the real INI and
//! object lifecycle.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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

/// A standing, idle member; the nexus busy, so it is not idle and its
/// last order is the one under test.
fn set_commands(
    list: &mut ObjectList,
    nexus: usize,
    member: usize,
    nexus_source: CommandSource,
    member_source: CommandSource,
) {
    let module = ai_module(list, nexus);
    let ModuleState::Ai(ai) = &mut list.objects[nexus].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_mut().expect("a machine").state = AiStateId::Busy;
    ai.last_command_source = nexus_source;
    let module = ai_module(list, member);
    let ModuleState::Ai(ai) = &mut list.objects[member].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.last_command_source = member_source;
    // Its own idle mood check is later, so the AI does not attack before
    // `update_mob_member` asks for a target outside the idle path.
    ai.next_mood_check_time = 100;
}

fn set_frames_to_wait(list: &mut ObjectList, member: usize, frames: i32) {
    let module = mob_module(list, member);
    let ModuleState::MobMemberSlaved { frames_to_wait, .. } =
        &mut list.objects[member].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *frames_to_wait = frames;
}

/// One nexus, its member and a nearby enemy, ready for the member's next
/// update. Positions are close enough for the mood scan and the nexus
/// radius.
fn prepare(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    (human_team, computer_team): (usize, usize),
    (spawn_count, self_tasking_spawn_count): (u32, u32),
    nexus_source: CommandSource,
    member_source: CommandSource,
) -> (usize, usize, usize) {
    let nexus = spawn(list, ctx, b"MobNexus", computer_team, [100.0, 100.0, 0.0]);
    let member = spawn(list, ctx, b"MobMember", computer_team, [100.0, 100.0, 0.0]);
    let enemy = spawn(list, ctx, b"Enemy", human_team, [110.0, 100.0, 0.0]);
    set_spawn_counts(list, nexus, spawn_count, self_tasking_spawn_count);
    enslave(list, member, nexus);
    set_commands(list, nexus, member, nexus_source, member_source);
    set_frames_to_wait(list, member, 15);
    // Modules registered at frame 0 wake at frame 1; this is the one
    // update that runs them.
    ctx.frame = 1;
    partition::update(list, ctx).unwrap();
    (nexus, member, enemy)
}

fn attack_goal(list: &ObjectList, member: usize) -> Option<ObjectId> {
    let module = ai_module(list, member);
    let ModuleState::Ai(ai) = &list.objects[member].modules[module].state else {
        unreachable!("an AI module");
    };
    match ai.machine.as_ref().map(|machine| &machine.state) {
        Some(AiStateId::Attack(state)) => Some(state.goal),
        _ => None,
    }
}

fn current_victim(list: &ObjectList, member: usize) -> ObjectId {
    let module = ai_module(list, member);
    let ModuleState::Ai(ai) = &list.objects[member].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.current_victim
}

fn weapon_max_shots(list: &ObjectList, member: usize) -> i32 {
    let current = list.objects[member].weapon_set.current;
    list.objects[member].weapon_set.weapons[current]
        .as_ref()
        .expect("a current weapon")
        .max_shot_count
}

fn is_self_tasking(list: &ObjectList, member: usize) -> bool {
    let module = mob_module(list, member);
    let ModuleState::MobMemberSlaved {
        is_self_tasking, ..
    } = &list.objects[member].modules[module].state
    else {
        unreachable!("a MobMemberSlavedUpdate module");
    };
    *is_self_tasking
}

#[test]
fn a_member_the_nexus_allows_self_tasks_at_an_enemy() {
    with_game("0.5", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, enemy) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), Some(list.objects[enemy].id));
        assert_eq!(weapon_max_shots(list, member), 999);
        assert!(is_self_tasking(list, member));
    });
}

#[test]
fn no_self_task_without_squirrelliness() {
    with_game("0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert_eq!(
            current_victim(list, member),
            oxide_hour_logic::object::INVALID_ID
        );
        assert!(!is_self_tasking(list, member));
    });
}

#[test]
fn no_self_task_once_the_ratio_is_reached() {
    with_game("0.5", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 1),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert!(!is_self_tasking(list, member));
    });
}

#[test]
fn no_self_task_with_no_spawned_members() {
    with_game("0.5", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (0, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert!(!is_self_tasking(list, member));
    });
}

#[test]
fn no_self_task_when_the_nexus_was_ordered_by_a_player_or_script() {
    for source in [CommandSource::Player, CommandSource::Script] {
        with_game("0.5", move |list, ctx, human, computer| {
            let human_team = ctx.players.players[human].default_team.unwrap();
            let computer_team = ctx.players.players[computer].default_team.unwrap();
            let (_, member, _) = prepare(
                list,
                ctx,
                (human_team, computer_team),
                (1, 0),
                source,
                CommandSource::Player,
            );
            update_objects(list, ctx).unwrap();
            assert_eq!(attack_goal(list, member), None);
            assert!(!is_self_tasking(list, member));
        });
    }
}

#[test]
fn no_new_target_for_a_member_the_ai_last_ordered() {
    with_game("0.5", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Ai,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert!(!is_self_tasking(list, member));
    });
}

#[test]
fn squirrelliness_is_clamped_to_one_and_zero() {
    // 2.0 is 1.0: one of one already self tasking is not below the ratio.
    with_game("2.0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 1),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert!(!is_self_tasking(list, member));
    });
    // But below 1.0, 2.0 still allows it.
    with_game("2.0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert!(is_self_tasking(list, member));
    });
    // -1.0 is 0.0, which allows nothing.
    with_game("-1.0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (_, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), None);
        assert!(!is_self_tasking(list, member));
    });
}

/// `MobMemberSlavedUpdate::update`'s catch-up branch compares the
/// member's `AIUpdateInterface::getGoalPosition` with its moving nexus's,
/// and both are the state machine's goal position
/// (`reference/ea-MobMemberSlavedUpdate.cpp:227-241`,
/// `reference/ea-AIUpdate.h:656`), not the pathfinder's goal cell. A
/// member already headed within five cells of the nexus's goal is left to
/// it. In 00-03-45 a lagging rock-throwing mob member moving out of the
/// way had no goal cell of its own, so the port sent it to the nexus's
/// goal and queued a path retail never asked for.
#[test]
fn a_lagging_member_headed_near_its_nexus_goal_keeps_its_move() {
    with_game("0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (nexus, member, _) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Ai,
        );
        // Far enough behind to have to catch up (`MustCatchUpRadius` 40).
        set_position(list, ctx, member, [200.0, 100.0, 0.0]).unwrap();
        let nexus_goal = [300.0, 300.0, 0.0];
        let member_goal = [310.0, 300.0, 0.0];
        let module = ai_module(list, nexus);
        let ModuleState::Ai(ai) = &mut list.objects[nexus].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.is_moving = true;
        ai.machine.as_mut().expect("a machine").goal_position = nexus_goal;
        let module = ai_module(list, member);
        let ModuleState::Ai(ai) = &mut list.objects[member].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.machine.as_mut().expect("a machine").goal_position = member_goal;
        list.pathfinder.queue.clear();
        update_objects(list, ctx).unwrap();
        let ModuleState::Ai(ai) = &list.objects[member].modules[module].state else {
            unreachable!("an AI module");
        };
        assert_eq!(
            ai.machine.as_ref().expect("a machine").goal_position,
            member_goal
        );
        assert!(!list.pathfinder.queue.contains(&list.objects[member].id));
    });
}

/// `MobMemberSlavedUpdate::update` remembers the nexus's current victim as
/// `m_primaryVictimID`, and a member left with no victim of its own attacks
/// it with 999 shots from the AI (`reference/ea-MobMemberSlavedUpdate.cpp:198-207,
/// 334-345`). In 00-03-45 a rock-throwing member's weapon took that
/// 999-shot limit in retail at frame 13277.
#[test]
fn a_member_with_no_victim_attacks_the_nexus_victim() {
    with_game("0", |list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let (nexus, member, enemy) = prepare(
            list,
            ctx,
            (human_team, computer_team),
            (1, 0),
            CommandSource::Ai,
            CommandSource::Player,
        );
        let module = ai_module(list, nexus);
        let enemy_id = list.objects[enemy].id;
        let ModuleState::Ai(ai) = &mut list.objects[nexus].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.current_victim = enemy_id;
        update_objects(list, ctx).unwrap();
        assert_eq!(attack_goal(list, member), Some(enemy_id));
        assert_eq!(weapon_max_shots(list, member), 999);
        assert!(!is_self_tasking(list, member));
    });
}
