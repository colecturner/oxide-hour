// `AITNGuardMachine::lookForInnerTarget` asks whether a guard can attack a
// tunnel's attacker as `ATTACK_TUNNEL_NETWORK_GUARD`, which skips the range
// test `WeaponSet::getAbleToUseWeaponAgainstTarget` makes of a contained
// source (`WeaponSet.cpp:736-740`): the guard leaves by the tunnel nearest
// the attacker rather than shooting from where it sits.
//
// A computer player's unit whose kill made a crate is told of it
// (`CreateCrateDie.cpp:110-121`); a tunnel guard's idle scan then goes
// through its crate state, whose `checkForCrateToPickup` clears the crate
// before looking it up, back to returning to the tunnel
// (`AITNGuard.cpp:700-704,750-764`, `AIUpdate.cpp:900-918`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::contain::add_to_transport;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
CrateData Crate_Plain
  CreationChance = 1.0
  CrateObject = Goods 1.0
End
Object Goods
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 3
End
Object CrateMaker
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = CreateCrateDie ModuleTag_Death
    CrateData = Crate_Plain
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object Tunnel
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    PassengersAllowedToFire = Yes
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 10
End
Object Rifleman
  KindOf = INFANTRY SELECTABLE
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  TransportSlotCount = 1
  VisionRange = 100
  ShroudClearingRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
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
Object Guard
  KindOf = INFANTRY SELECTABLE
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  TransportSlotCount = 1
  VisionRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Locomotor Walk
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Walker
  KindOf = INFANTRY SELECTABLE
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Walk
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Sentry
  KindOf = INFANTRY SELECTABLE
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Walk
  TransportSlotCount = 1
  VisionRange = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000
    InitialHealth = 100000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 8
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    with_game_chasing(0, f)
}

/// The game, with `GuardChaseUnitsDuration` of `chase` frames.
fn with_game_chasing<F>(chase: u32, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.ai_data.guard_chase_unit_frames = chase;
    data.global_data.partition_cell_size = 40.0;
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
    players.players[human]
        .relations
        .insert(computer, Relationship::Enemies);
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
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

#[test]
fn a_tunnel_guard_may_go_after_an_attacker_out_of_its_range() {
    use oxide_hour_logic::ai::mood::{
        is_able_to_attack_specific_object, is_able_to_attack_specific_object_as_tunnel_guard,
    };
    use oxide_hour_logic::module::CommandSource;
    with_game(|list, ctx, human, computer| {
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let ours = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", ours, [200.0, 200.0, 0.0]);
        let guard = spawn(list, ctx, b"Rifleman", ours, [200.0, 200.0, 0.0]);
        add_to_transport(list, ctx, tunnel, guard).unwrap();
        assert_eq!(list.objects[guard].contained_by, Some(tunnel));
        // Well beyond the rifle's 100 from the tunnel.
        let attacker = spawn(list, ctx, b"Rifleman", theirs, [600.0, 200.0, 0.0]);

        assert!(
            !is_able_to_attack_specific_object(list, ctx, guard, attacker, CommandSource::Ai)
                .unwrap()
        );
        assert!(is_able_to_attack_specific_object_as_tunnel_guard(
            list,
            ctx,
            guard,
            attacker,
            CommandSource::Ai
        )
        .unwrap());
    });
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let oxide_hour_logic::module::ModuleState::Ai(ai) = &list.objects[object].modules[module].state
    else {
        unreachable!("an AI module");
    };
    ai
}

fn crate_created(list: &ObjectList, object: usize) -> u32 {
    ai_state(list, object).crate_created
}

fn kill(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, victim: usize, killer: usize) {
    use oxide_hour_logic::body::{attempt_damage, DamageInfo};
    let info = DamageInfo {
        damage_type: 0,
        death_type: oxide_hour_data::armor::DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: Some(killer),
        amount: 1000.0,
        kill: false,
        status_type: 0,
    };
    attempt_damage(list, ctx, victim, &info).unwrap();
}

#[test]
fn a_kill_tells_a_computer_killer_of_its_crate() {
    with_game(|list, ctx, human, computer| {
        let ours = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let goods = ctx.things.find_index(b"Goods").unwrap();
        let crate_of = |list: &ObjectList, made_before: usize| {
            list.objects
                .iter()
                .skip(made_before)
                .find(|o| o.template == goods)
                .map(|o| o.id)
                .expect("a crate")
        };

        let computers = spawn(list, ctx, b"Guard", theirs, [100.0, 100.0, 0.0]);
        let maker = spawn(list, ctx, b"CrateMaker", ours, [150.0, 100.0, 0.0]);
        let before = list.objects.len();
        kill(list, ctx, maker, computers);
        assert_eq!(crate_created(list, computers), crate_of(list, before));

        // A human's killer is not told.
        let humans = spawn(list, ctx, b"Guard", ours, [300.0, 100.0, 0.0]);
        let maker = spawn(list, ctx, b"CrateMaker", theirs, [350.0, 100.0, 0.0]);
        kill(list, ctx, maker, humans);
        assert_eq!(
            crate_created(list, humans),
            oxide_hour_logic::object::INVALID_ID
        );
    });
}

#[test]
fn a_tunnel_guard_told_of_a_crate_goes_through_its_crate_state() {
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage};
    with_game(|list, ctx, _human, computer| {
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", theirs, [200.0, 200.0, 0.0]);
        let guard = spawn(list, ctx, b"Guard", theirs, [205.0, 200.0, 0.0]);
        let module = pathfind::ai_module(list, guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        let state = |list: &ObjectList| match &ai_state(list, guard).machine.as_ref().unwrap().state
        {
            AiStateId::Guard(g) => (g.stage, g.next_scan_time),
            other => panic!("not guarding: {other:?}"),
        };
        // Its return walks it into the tunnel; inside, it goes idle.
        for _ in 0..300 {
            if list.objects[guard].contained_by == Some(tunnel) && state(list).0 == GuardStage::Idle
            {
                break;
            }
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(list.objects[guard].contained_by, Some(tunnel));
        let (stage, scan) = state(list);
        assert_eq!(stage, GuardStage::Idle);

        let cleared =
            |list: &ObjectList| crate_created(list, guard) == oxide_hour_logic::object::INVALID_ID;
        let module = pathfind::ai_module(list, guard).unwrap();
        let oxide_hour_logic::module::ModuleState::Ai(ai) =
            &mut list.objects[guard].modules[module].state
        else {
            unreachable!("an AI module");
        };
        ai.crate_created = 12345;
        // `update_objects` runs the frame `ctx.frame`, then counts it. The
        // scan due may already be past, so the next update makes it.
        let scan = scan.max(ctx.frame);
        while ctx.frame <= scan {
            let frame = ctx.frame;
            update_objects(list, ctx).unwrap();
            assert!(!cleared(list) || frame == scan, "cleared before its scan");
        }
        assert!(cleared(list), "the crate state cleared the crate");
        // Through the crate state and the return, which succeeds inside the
        // tunnel, idle is entered anew: its scan time is drawn again, within
        // the scan rate, rather than set a full rate ahead.
        let (stage, next) = state(list);
        assert_eq!(stage, GuardStage::Idle);
        let rate = ctx.ai_data.guard_enemy_scan_rate;
        assert!(next >= scan && next <= scan + rate, "{scan} {next} {rate}");
        assert_ne!(next, scan + rate, "idle was not entered anew");
    });
}

/// `StateMachine::updateStateMachine` (`ea-StateMachine.cpp:446-455`): an
/// update that changed the current state has its sleep ignored, so the new
/// state runs on the next frame. An idle guard told of a crate returns
/// `STATE_SLEEP` after `setState(..._GET_CRATE)` (`AIGuard.cpp:730-734`,
/// `AITNGuard.cpp:700-704`); out in the open, the crate state goes back to
/// the return, which must walk at once, not after the idle scan's sleep.
/// Crafted h1-toxin-scud-3v3: the Demolition AI's quad cannon, idle by a
/// tunnel after its kill made a crate, set out for the tunnel at 19552.
#[test]
fn an_idle_guard_sent_back_by_its_crate_does_not_sleep() {
    use oxide_hour_logic::ai::guard::ai_guard;
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{
        AiStateId, CommandSource, GuardMode, GuardStage, GuardTarget, ModuleState,
    };
    with_game(|list, ctx, _human, computer| {
        let theirs = ctx.players.players[computer].default_team.unwrap();
        spawn(list, ctx, b"Tunnel", theirs, [300.0, 300.0, 0.0]);
        let tunnel_guard = spawn(list, ctx, b"Walker", theirs, [200.0, 200.0, 0.0]);
        let guard = spawn(list, ctx, b"Walker", theirs, [100.0, 300.0, 0.0]);
        let module = pathfind::ai_module(list, tunnel_guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            tunnel_guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        let module = pathfind::ai_module(list, guard).unwrap();
        ai_guard(
            list,
            ctx,
            guard,
            module,
            GuardTarget::Position([150.0, 350.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        // A frame for the new units to start their updates; then both idle
        // where they stand, their scans due, a crate made.
        update_objects(list, ctx).unwrap();
        let now = ctx.frame;
        for unit in [tunnel_guard, guard] {
            let module = pathfind::ai_module(list, unit).unwrap();
            let ModuleState::Ai(ai) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module");
            };
            ai.crate_created = 12345;
            let machine = ai.machine.as_mut().unwrap();
            machine.sleep_till = 0;
            let AiStateId::Guard(g) = &mut machine.state else {
                panic!("not guarding");
            };
            g.stage = GuardStage::Idle;
            g.next_scan_time = now;
        }
        let at = |list: &ObjectList| [tunnel_guard, guard].map(|unit| list.objects[unit].position);
        update_objects(list, ctx).unwrap();
        for unit in [tunnel_guard, guard] {
            let machine = ai_state(list, unit).machine.as_ref().unwrap();
            let AiStateId::Guard(g) = &machine.state else {
                panic!("not guarding");
            };
            assert_eq!(g.stage, GuardStage::Return, "{unit}");
            assert_eq!(machine.sleep_till, 0, "{unit} slept after its crate");
        }
        let start = at(list);
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        let end = at(list);
        for i in 0..2 {
            assert_ne!(start[i], end[i], "unit {i} did not set out");
        }
    });
}

/// `m_guardTargetType[2]` (`AIUpdate.cpp:4078-4082`, `AIUpdate.h:364-365`,
/// `AIStates.cpp:6766-6771, 7061-7068`): a guard command to a unit in a
/// tunnel-network guard fills the free `[1]`, then the tunnel state's
/// `onExit` moves the empty `[0]` over it, so `AIGuardState::onEnter`
/// guards nothing: the origin. Crafted h1-toxin-scud-3v3: the Demolition
/// AI's tunnel defenders, sent from their tunnels to guard an area at
/// 8847, set out for the map's corner. A unit that was not guarding guards
/// the spot, and a second order while it guards it takes the new one.
#[test]
fn a_guard_order_to_a_tunnel_guard_guards_nothing() {
    use oxide_hour_logic::ai::guard::ai_guard;
    use oxide_hour_logic::module::{AiStateId, CommandSource, GuardMode, GuardTarget};
    with_game(|list, ctx, _human, computer| {
        let theirs = ctx.players.players[computer].default_team.unwrap();
        spawn(list, ctx, b"Tunnel", theirs, [200.0, 200.0, 0.0]);
        let guarded = |list: &ObjectList, unit: usize| match &ai_state(list, unit)
            .machine
            .as_ref()
            .unwrap()
            .state
        {
            AiStateId::Guard(g) => (g.tunnel_network, g.position),
            other => panic!("not guarding: {other:?}"),
        };
        let spot = [100.0, 120.0, 0.0];
        let order = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, unit, at| {
            let module = pathfind::ai_module(list, unit).unwrap();
            ai_guard(
                list,
                ctx,
                unit,
                module,
                GuardTarget::Position(at),
                GuardMode::Normal,
                CommandSource::Script,
            )
            .unwrap();
        };

        let fresh = spawn(list, ctx, b"Guard", theirs, [150.0, 150.0, 0.0]);
        order(list, ctx, fresh, spot);
        assert_eq!(guarded(list, fresh), (false, spot));
        let again = [130.0, 90.0, 0.0];
        order(list, ctx, fresh, again);
        assert_eq!(guarded(list, fresh), (false, again));

        let guard = spawn(list, ctx, b"Guard", theirs, [205.0, 200.0, 0.0]);
        let module = pathfind::ai_module(list, guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        assert!(guarded(list, guard).0);
        order(list, ctx, guard, spot);
        assert_eq!(guarded(list, guard), (false, [0.0; 3]));
    });
}

/// `AITNGuardAttackAggressorState::update` (`AITNGuard.cpp:840-851`) means
/// to refresh the tunnel system's nemesis while its attack fires, but asks
/// `m_attackState->getMachine()`: the guard machine the attack state belongs
/// to, whose current state is `AI_TN_GUARD_ATTACK_AGGRESSOR` (5005), never
/// `AttackStateMachine::FIRE_WEAPON` (3). Only entering the state stamps the
/// nemesis, which then lapses `4*LOGICFRAMES_PER_SECOND` later however long
/// the guard keeps shooting. Crafted k3-whiteout-garrison-3v3: a Stealth
/// general's tunnel defender, its chase given up at 26008, failed its return
/// to the tunnel for the refreshed nemesis and stood to shoot, where retail's
/// had lapsed and it walked home.
#[test]
fn a_tunnel_guard_shooting_its_aggressor_does_not_refresh_the_nemesis() {
    use oxide_hour_logic::body::{attempt_damage, DamageInfo};
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage};
    // Long enough to chase its aggressor well past the nemesis's four seconds.
    with_game_chasing(1000, |list, ctx, human, computer| {
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let ours = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        spawn(list, ctx, b"Tunnel", theirs, [400.0, 400.0, 0.0]);
        let guard = spawn(list, ctx, b"Walker", theirs, [200.0, 200.0, 0.0]);
        // An aggressor in the rifle's range, alive for the whole test.
        let aggressor = spawn(list, ctx, b"Bunker", ours, [260.0, 200.0, 0.0]);
        let module = pathfind::ai_module(list, guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        update_objects(list, ctx).unwrap();
        let info = DamageInfo {
            damage_type: 0,
            death_type: oxide_hour_data::armor::DEATH_NAMES
                .iter()
                .position(|n| *n == "NORMAL")
                .expect("a death type"),
            source: Some(aggressor),
            amount: 1.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, guard, &info).unwrap();
        let stage = |list: &ObjectList| match &ai_state(list, guard).machine.as_ref().unwrap().state
        {
            AiStateId::Guard(g) => g.stage,
            other => panic!("not guarding: {other:?}"),
        };
        let mut entered = None;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if stage(list) == GuardStage::AttackAggressor {
                entered = Some(ctx.frame);
                break;
            }
        }
        entered.expect("the guard turned on its aggressor");
        let stamp = |ctx: &NewObjectContext<'_>| {
            let t = ctx.players.players[computer]
                .tunnel_system
                .as_ref()
                .unwrap();
            (t.cur_nemesis, t.nemesis_timestamp)
        };
        let id = list.objects[aggressor].id;
        let stamped = stamp(ctx);
        assert_eq!(stamped.0, id);
        let health = |list: &ObjectList| oxide_hour_logic::body::health(&list.objects[aggressor]);
        let before = health(list);
        for _ in 0..150 {
            update_objects(list, ctx).unwrap();
            assert_eq!(stage(list), GuardStage::AttackAggressor);
        }
        assert!(health(list) < before, "the guard never fired");
        assert_eq!(stamp(ctx), stamped, "the nemesis was refreshed");
    });
}

/// `AIAttackState::onExit` ends with `friend_setGoalObject(NULL)`
/// (`ea-AIStates.cpp:5723`): whichever machine the attack ran in, the AI's
/// own machine forgets its goal object. A tunnel guard returning to its
/// tunnel has that tunnel as the goal (`AITNGuard.cpp:594`), which is what
/// `getEnterTarget` hands `OpenContain::onCollide`. When the return fails
/// for the system's nemesis, the inner state's attack starts, and an
/// aggressor sends it on to the aggressor state at once, the inner attack's
/// exit drops the tunnel: the guard no longer enters it on touch. Crafted
/// ShockWave a6-dogsofwar-2v2: a quad cannon by its tunnel at 11122 went in
/// on touch at 11130 and drew its idle scans; retail's kept fighting.
#[test]
fn a_tunnel_guard_inner_attack_giving_way_to_an_aggressor_forgets_the_tunnel() {
    use oxide_hour_logic::body::{attempt_damage, DamageInfo};
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage};
    with_game_chasing(1000, |list, ctx, human, computer| {
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let ours = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", theirs, [400.0, 400.0, 0.0]);
        let guard = spawn(list, ctx, b"Walker", theirs, [200.0, 200.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Bunker", ours, [260.0, 200.0, 0.0]);
        let module = pathfind::ai_module(list, guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        update_objects(list, ctx).unwrap();
        let machine = |list: &ObjectList| {
            let m = ai_state(list, guard).machine.as_ref().unwrap();
            let AiStateId::Guard(g) = &m.state else {
                panic!("not guarding: {:?}", m.state);
            };
            (g.stage, m.goal_object)
        };
        let tunnel_id = list.objects[tunnel].id;
        assert_eq!(machine(list), (GuardStage::Return, tunnel_id));
        // The system's nemesis fails the return to the inner attack; the
        // aggressor's hit then sends that on to the aggressor state.
        let id = list.objects[aggressor].id;
        let tunnels = ctx.players.players[computer]
            .tunnel_system
            .as_mut()
            .unwrap();
        tunnels.cur_nemesis = id;
        tunnels.nemesis_timestamp = ctx.frame;
        let info = DamageInfo {
            damage_type: 0,
            death_type: oxide_hour_data::armor::DEATH_NAMES
                .iter()
                .position(|n| *n == "NORMAL")
                .expect("a death type"),
            source: Some(aggressor),
            amount: 1.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, guard, &info).unwrap();
        update_objects(list, ctx).unwrap();
        let (stage, goal) = machine(list);
        assert_eq!(stage, GuardStage::AttackAggressor);
        assert_eq!(
            goal,
            oxide_hour_logic::object::INVALID_ID,
            "the tunnel is still the goal"
        );
    });
}

/// `AIAttackState::onExit` ends with `ai->friend_setGoalObject(nullptr)`
/// (`AIStates.cpp:5738-5767`), on the AI's own machine whichever machine
/// the attack state belongs to. A tunnel network guard's return sets that
/// goal to its tunnel (`AITNGuard.cpp:593-594`); its inner attack, given
/// up, clears it on the way to the outer one. Crafted
/// p1-fallenempire-hard-ffa4: a Stealth general's tunnel defender, recruited
/// at 8925 by a team being built, took the temporary move to its new team's
/// home rather than to its old tunnel, as retail's machine had no goal
/// object left from the return.
#[test]
fn a_tunnel_guards_given_up_attack_forgets_the_tunnel() {
    use oxide_hour_logic::frame::update_objects;
    use oxide_hour_logic::module::{AiStateId, CommandSource, GuardMode, GuardStage};
    with_game_chasing(5, |list, ctx, human, computer| {
        ctx.players.players[computer]
            .relations
            .insert(human, Relationship::Enemies);
        let ours = ctx.players.players[human].default_team.unwrap();
        let theirs = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", theirs, [400.0, 400.0, 0.0]);
        let guard = spawn(list, ctx, b"Sentry", theirs, [200.0, 200.0, 0.0]);
        let module = pathfind::ai_module(list, guard).unwrap();
        oxide_hour_logic::ai::tunnel_guard::ai_guard_tunnel_network(
            list,
            ctx,
            guard,
            module,
            GuardMode::Normal,
            CommandSource::Script,
        )
        .unwrap();
        update_objects(list, ctx).unwrap();
        let goal = |list: &ObjectList| ai_state(list, guard).machine.as_ref().unwrap().goal_object;
        let tunnel_id = list.objects[tunnel].id;
        assert_eq!(goal(list), tunnel_id, "the return set the tunnel");
        // On its way back, the tunnels learn of an enemy close by: the
        // return fails to the inner attack.
        let enemy = spawn(list, ctx, b"Rifleman", ours, [260.0, 200.0, 0.0]);
        let now = ctx.frame;
        let tunnels = ctx.players.players[computer]
            .tunnel_system
            .as_mut()
            .unwrap();
        tunnels.cur_nemesis = list.objects[enemy].id;
        tunnels.nemesis_timestamp = now;
        let stage = |list: &ObjectList| match &ai_state(list, guard).machine.as_ref().unwrap().state
        {
            AiStateId::Guard(g) => g.stage,
            other => panic!("not guarding: {other:?}"),
        };
        let mut inner = false;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            match stage(list) {
                GuardStage::Inner => {
                    inner = true;
                    assert_eq!(goal(list), tunnel_id, "the inner attack kept the goal");
                }
                GuardStage::Outer => break,
                _ => {}
            }
        }
        assert!(inner, "the guard never attacked");
        assert_eq!(stage(list), GuardStage::Outer, "the chase was not given up");
        assert_eq!(
            goal(list),
            oxide_hour_logic::object::INVALID_ID,
            "the given-up attack kept the tunnel as the machine's goal"
        );
    });
}
