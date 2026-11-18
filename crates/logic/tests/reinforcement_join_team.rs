// `AIUpdateInterface::joinTeam` for a computer player's reinforcement: the
// first other member of the team it can join decides what it does, through
// `AIPlayer::checkReadyTeams` and a real frame.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::face::ai_face_command;
use iron_dunes_logic::ai::mood::is_in_attack_state;
use iron_dunes_logic::ai_player::{new_map, TeamInQueue};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiMachine, AiState, AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind::{self, ai_module};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::update::{Phase, UpdateRef};
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// `IDLE_COUNTDOWN_DELAY`: two seconds at 30 logic frames per second.
const IDLE_COUNTDOWN_DELAY: i32 = 2 * 30;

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
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 10
End
Object Raider
  KindOf = INFANTRY
  VisionRange = 200
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bystander
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000
    InitialHealth = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object HurtRaider
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 40
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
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

fn ai_state(list: &ObjectList, object: usize) -> (&AiState, usize) {
    let module = ai_module(list, object).expect("an AIUpdateInterface");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    (state, module)
}

fn machine(list: &ObjectList, object: usize) -> &AiMachine {
    ai_state(list, object)
        .0
        .machine
        .as_ref()
        .expect("a machine")
}

fn queue_reinforcement(
    ctx: &mut NewObjectContext<'_>,
    computer: usize,
    team: usize,
    reinforcement: &ObjectList,
    id: usize,
) {
    let reinforcement_id = reinforcement.objects[id].id;
    ctx.players.players[computer]
        .ai
        .as_mut()
        .expect("a computer player")
        .team_ready_queue
        .push(TeamInQueue {
            team,
            reinforcement: true,
            reinforcement_id,
            frame_started: ctx.frame,
            ..TeamInQueue::default()
        });
}

#[test]
fn a_reinforcement_adopts_a_busy_members_goal_object() {
    with_game(|list, ctx, human, computer| {
        let theirs = ctx.players.players[human].default_team.unwrap();
        let ours = ctx.players.players[computer].default_team.unwrap();
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let victim = spawn(list, ctx, b"Bystander", theirs, [250.0, 200.0, 0.0]);
        let member = spawn(list, ctx, b"Raider", ours, [200.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);

        // Face a place first, then attack the victim: the attack order
        // replaces the face's goal position, and an attack keeps its victim
        // in `AttackState`, not on the machine's goal object.
        let (_, member_ai) = ai_state(list, member);
        ai_face_command(
            list,
            ctx,
            member,
            member_ai,
            None,
            [900.0, 900.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            member,
            member_ai,
            victim,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        let victim_id = list.objects[victim].id;
        let member_machine = machine(list, member);
        let AiStateId::Attack(member_attack) = &member_machine.state else {
            panic!("the member is attacking");
        };
        assert_eq!(member_attack.goal, victim_id);
        // The port keeps an attack's victim in its state, so this proves the
        // copy comes from the state rather than a stale machine goal.
        assert_eq!(member_machine.goal_object, INVALID_ID);
        // `privateAttackObject` clears the machine and `setGoalObject` takes
        // the victim's position as it stands now.
        assert_eq!(member_machine.goal_position, [250.0, 200.0, 0.0]);
        assert!(!ai_state(list, member).0.is_idle());
        // The victim moves on: its new position, not the member's stored
        // one, must come across.
        set_position(list, ctx, victim, [260.0, 200.0, 0.0]).unwrap();

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();

        let (state, _) = ai_state(list, reinforcement);
        let reinforcement_machine = machine(list, reinforcement);
        // The goal object is taken, and `setGoalObject` takes its position too.
        assert_eq!(reinforcement_machine.goal_object, victim_id);
        assert_eq!(reinforcement_machine.goal_position, [260.0, 200.0, 0.0]);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        // `joinTeam` captures `getCurrentStateID()` after `clear()`, when the
        // machine has no current state, so `setState` enters the machine's
        // default state, `AI_IDLE`, and `AIIdleState::onEnter` runs.
        assert_eq!(reinforcement_machine.state, AiStateId::Idle);
        assert!(reinforcement_machine.idle_inited);
        assert!(state.is_idle());
    });
}

#[test]
fn a_reinforcement_adopts_a_busy_members_goal_position_without_a_goal_object() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let member = spawn(list, ctx, b"Raider", ours, [200.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        let (_, member_ai) = ai_state(list, member);
        // A face at a place perpendicular to its facing: no goal object, a
        // goal position, and still busy when the reinforcement joins.
        ai_face_command(
            list,
            ctx,
            member,
            member_ai,
            None,
            [200.0, 500.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        let member_machine = machine(list, member);
        assert!(matches!(member_machine.state, AiStateId::Face { .. }));
        assert_eq!(member_machine.goal_object, INVALID_ID);
        assert_eq!(member_machine.goal_position, [200.0, 500.0, 0.0]);

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        // `setState` enters `AI_IDLE`, whose `onEnter` is the frame's only
        // logic random draw: `GameLogicRandomValue(0, IDLE_COUNTDOWN_DELAY)`.
        let mut expected = Random::from_state(ctx.random.state());
        expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY);
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.random.state(), expected.state());

        let (state, _) = ai_state(list, reinforcement);
        let reinforcement_machine = machine(list, reinforcement);
        assert_eq!(reinforcement_machine.goal_object, INVALID_ID);
        assert_eq!(reinforcement_machine.goal_position, [200.0, 500.0, 0.0]);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        // The state ID captured after the clear is invalid, so the default
        // idle state is entered, as for a goal object.
        assert_eq!(reinforcement_machine.state, AiStateId::Idle);
        assert!(state.is_idle());
    });
}

#[test]
fn a_reinforcement_adopts_a_busy_members_enter_goal_object() {
    with_game(|list, ctx, _human, computer| {
        use iron_dunes_logic::ai::moving::ai_enter;

        let ours = ctx.players.players[computer].default_team.unwrap();
        let pad = spawn(list, ctx, b"HealPad", ours, [900.0, 900.0, 0.0]);
        let member = spawn(list, ctx, b"HurtRaider", ours, [200.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        let (_, member_ai) = ai_state(list, member);
        // `privateEnter` clears the machine and sets the object it heads for
        // as the machine's goal object (`setGoalObject`), which `AIEnterState`
        // also keeps.
        ai_enter(list, ctx, member, member_ai, pad, CommandSource::Ai).unwrap();
        let pad_id = list.objects[pad].id;
        let member_machine = machine(list, member);
        let AiStateId::Enter(enter) = &member_machine.state else {
            panic!("the member is entering");
        };
        assert_eq!(enter.goal, pad_id);
        assert_eq!(member_machine.goal_object, pad_id);
        assert!(!ai_state(list, member).0.is_idle());

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();

        let (state, _) = ai_state(list, reinforcement);
        let reinforcement_machine = machine(list, reinforcement);
        // `getGoalObject` sees the state's goal, and `setGoalObject` brings
        // its position along.
        assert_eq!(reinforcement_machine.goal_object, pad_id);
        assert_eq!(reinforcement_machine.goal_position, [900.0, 900.0, 0.0]);
        assert_eq!(state.last_command_source, CommandSource::Ai);
        // Captured after the clear, the state ID is invalid, so the default
        // idle state is entered.
        assert_eq!(reinforcement_machine.state, AiStateId::Idle);
        assert!(state.is_idle());
    });
}

#[test]
fn an_idle_member_is_still_joined_by_moving_to_it() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let member = spawn(list, ctx, b"Raider", ours, [300.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        assert!(ai_state(list, member).0.is_idle());

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();

        let (state, _) = ai_state(list, reinforcement);
        let reinforcement_machine = machine(list, reinforcement);
        assert!(matches!(reinforcement_machine.state, AiStateId::MoveTo(_)));
        assert_eq!(reinforcement_machine.goal_position, [300.0, 200.0, 0.0]);
        assert_eq!(state.last_command_source, CommandSource::Ai);
    });
}

#[test]
fn a_team_with_no_other_eligible_member_leaves_the_reinforcement_alone() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        // The clear forgets the goal; no member is there to give a new one.
        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();

        let (state, _) = ai_state(list, reinforcement);
        let reinforcement_machine = machine(list, reinforcement);
        assert_eq!(reinforcement_machine.goal_object, INVALID_ID);
        assert_eq!(reinforcement_machine.goal_position, [0.0; 3]);
        // Nothing sets a state after the clear, so the machine has none:
        // `getCurrentStateID()` is invalid, yet a stateless machine is idle.
        assert_eq!(reinforcement_machine.state, AiStateId::Stateless);
        assert!(state.is_idle());
    });
}

fn ai_next_call_frame(list: &ObjectList, object: usize) -> u32 {
    let module = ai_module(list, object).expect("an AIUpdateInterface");
    list.objects[object].modules[module]
        .update
        .expect("an update module")
        .next_call_frame()
}

#[test]
fn a_stateless_reinforcement_updates_every_frame_until_given_a_state() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();
        assert_eq!(machine(list, reinforcement).state, AiStateId::Stateless);

        // `updateStateMachine` fails with no current state, so
        // `AIUpdateInterface::update` never sleeps; as an idle state the
        // AI would sleep until its next idle check. Retail 05-01-50: the
        // quad cannon 1395 joins its team alone at frame 9540 and its
        // AIUpdate runs every frame from then on.
        // `update_objects` ends by advancing the frame, so an AI that does
        // not sleep is due on the frame now current.
        assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame);
        for _ in 0..12 {
            update_objects(list, ctx).unwrap();
            assert_eq!(machine(list, reinforcement).state, AiStateId::Stateless);
            assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame);
        }
        assert!(ai_state(list, reinforcement).0.is_idle());

        // A command sets a state as usual: there is no state to leave.
        let (_, module) = ai_state(list, reinforcement);
        ai_face_command(
            list,
            ctx,
            reinforcement,
            module,
            None,
            [100.0, 500.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(matches!(
            machine(list, reinforcement).state,
            AiStateId::Face { .. }
        ));
    });
}

#[test]
fn a_sleeping_reinforcement_wakes_when_its_machine_is_cleared() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let member = spawn(list, ctx, b"Raider", ours, [200.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        // Put the reinforcement's AI to sleep past the next frame, as an idle
        // unit between its idle checks is.
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, reinforcement).expect("an AIUpdateInterface");
        let at = iron_dunes_logic::update::UpdateRef {
            object: reinforcement,
            module,
        };
        let phase = match list.objects[reinforcement].modules[module]
            .update
            .expect("an update module")
            .phase()
        {
            0 => Phase::Initial,
            1 => Phase::Physics,
            2 => Phase::Normal,
            _ => Phase::Final,
        };
        list.sleepy_updates
            .set_wake_frame(&mut list.objects, at, ctx.frame, 30, phase);
        assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame + 30);
        // A busy member: `joinTeam` then copies its goal and `setState`
        // enters `AI_IDLE` rather than moving.
        let (_, member_ai) = ai_state(list, member);
        ai_face_command(
            list,
            ctx,
            member,
            member_ai,
            None,
            [200.0, 500.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();
        assert_eq!(machine(list, reinforcement).state, AiStateId::Idle);
        // `AIStateMachine::clear` ends with
        // `friend_notifyStateMachineChanged`, so the AI wakes for the next
        // frame, now current. Retail e3 (crafted 3): MiniGunner 6895 slept
        // from 34045 to 34047, joined its team at 34045 and updated at 34046.
        assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame);
    });
}

#[test]
fn a_stateless_reinforcement_counts_as_attacking() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        let (_, module) = ai_state(list, reinforcement);
        assert!(!is_in_attack_state(list, reinforcement, module));
        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();
        assert_eq!(machine(list, reinforcement).state, AiStateId::Stateless);

        // `StateMachine::isInAttackState` is `m_currentState ?
        // m_currentState->isAttack() : true` (`ea-StateMachine.h:268`), so
        // `Pathfinder::moveAllies` leaves a stateless ally where it is.
        // Retail 05-01-50: the lone quad cannon 1395 stays put at frame
        // 10804 while a passing ally's path runs through its cell.
        assert!(is_in_attack_state(list, reinforcement, module));
        assert!(ai_state(list, reinforcement).0.is_idle());
    });
}

#[test]
fn a_reinforcement_entry_activates_its_team_when_deleted() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        // A team still waiting in the ready queue for its members to idle.
        ctx.teams.teams[ours].active = false;
        ctx.teams.teams[ours].created = false;
        // A reinforcement whose unit was never built: no object answers its
        // ID, so `checkReadyTeams` finds it all idle and deletes the entry.
        ctx.players.players[computer]
            .ai
            .as_mut()
            .expect("a computer player")
            .team_ready_queue
            .push(TeamInQueue {
                team: ours,
                reinforcement: true,
                reinforcement_id: INVALID_ID,
                frame_started: ctx.frame,
                ..TeamInQueue::default()
            });
        update_objects(list, ctx).unwrap();

        let ai = ctx.players.players[computer].ai.as_ref().unwrap();
        assert!(ai.team_ready_queue.is_empty());
        // `TeamInQueue::~TeamInQueue` activates the entry's team
        // (`AIPlayer.cpp:3533-3534`), which then runs its OnCreate script.
        // Retail crafted d5: the GLA tunnel guards start at frame 9058 this
        // way, 88 frames before their own entry's minute runs out.
        assert!(ctx.teams.teams[ours].active);
        assert!(ctx.teams.teams[ours].created);
    });
}

#[test]
fn joining_a_team_wakes_a_sleeping_reinforcement() {
    with_game(|list, ctx, _human, computer| {
        let ours = ctx.players.players[computer].default_team.unwrap();
        let member = spawn(list, ctx, b"Raider", ours, [200.0, 200.0, 0.0]);
        let reinforcement = spawn(list, ctx, b"Raider", ours, [100.0, 200.0, 0.0]);
        // Its AI asleep well past next frame, as an idle unit waits for its
        // next mood check.
        let (_, module) = ai_state(list, reinforcement);
        let phase = match list.objects[reinforcement].modules[module]
            .update
            .unwrap()
            .phase()
        {
            0 => Phase::Initial,
            1 => Phase::Physics,
            2 => Phase::Normal,
            _ => Phase::Final,
        };
        list.sleepy_updates.set_wake_frame(
            &mut list.objects,
            UpdateRef {
                object: reinforcement,
                module,
            },
            ctx.frame,
            14,
            phase,
        );
        assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame + 14);
        let (_, member_ai) = ai_state(list, member);
        ai_face_command(
            list,
            ctx,
            member,
            member_ai,
            None,
            [200.0, 500.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        queue_reinforcement(ctx, computer, ours, list, reinforcement);
        update_objects(list, ctx).unwrap();
        // `joinTeam`'s `AIStateMachine::clear` ends with
        // `friend_notifyStateMachineChanged`, whose `wakeUpNow` wakes the AI
        // for the next frame. Retail crafted f6: the hard AI's reinforcement
        // Scorpion 11227 joins its team at frame 33115 and its AIUpdate runs
        // at 33116 instead of sleeping to 33129.
        assert_eq!(machine(list, reinforcement).state, AiStateId::Idle);
        assert_eq!(ai_next_call_frame(list, reinforcement), ctx.frame);
    });
}
