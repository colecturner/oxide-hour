//! A deploy-style unit following an attack path counts as attacking, so it
//! unpacks when its victim is in range, then packs again once the attack
//! ends and goes on along the waypoint path.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_attack_follow_waypoint_path;
use oxide_hour_logic::body::{self, BodyGlobals};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, DeployStage, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Rifle
  AttackRange = 100.0
  PrimaryDamage = 10.0
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Object Rocketeer
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
  End
  VisionRange = 400.0
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = DeployStyleAIUpdate ModuleTag_AI
    PackTime = 100
    UnpackTime = 100
    MoodAttackCheckRate = 1
    TurretsFunctionOnlyWhenDeployed = Yes
    Turret
      ControlledWeaponSlots = PRIMARY
      TurretTurnRate = 1800
    End
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Rookie
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  VisionRange = 50.0
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// A new game with a neutral player and a computer-controlled `Player_1`,
/// both America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    let mut ctx = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 0,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
    players.players[1].player_type = PlayerType::Computer;
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

#[test]
fn an_attack_follow_deploy_style_unit_unpacks_in_range_and_packs_again() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.alert_range_modifier = 1.0;
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 300.0, vec![1]), waypoint(2, 500.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let theirs = players.players[0].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let unit = new_object(&mut list, &mut ctx, rocketeer, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    // Far outside the weapon's range, but within the unit's vision.
    set_position(&mut list, &ctx, victim, [360.0, 200.0, 0.0]).unwrap();
    oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    let step = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        oxide_hour_logic::partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
    };
    let stage = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(state) => state.deploy_stage,
        _ => unreachable!("an AI module"),
    };
    let attack_is_some = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(state) => match state.machine.as_ref().map(|m| &m.state) {
            Some(AiStateId::FollowWaypointPath(follow)) => follow.attack.is_some(),
            _ => false,
        },
        _ => unreachable!("an AI module"),
    };
    let victim_is_set = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(state) => state.current_victim != INVALID_ID,
        _ => unreachable!("an AI module"),
    };
    let in_follow = |list: &ObjectList| match &list.objects[unit].modules[module].state {
        ModuleState::Ai(state) => matches!(
            state.machine.as_ref().map(|m| &m.state),
            Some(AiStateId::FollowWaypointPath(_))
        ),
        _ => unreachable!("an AI module"),
    };
    ai_attack_follow_waypoint_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        0,
        false,
        i32::MAX, // `NO_MAX_SHOTS_LIMIT`
        CommandSource::Script,
    )
    .unwrap();
    let mut armed = false;
    for _ in 0..60 {
        step(&mut list, &mut ctx);
        if attack_is_some(&list) && victim_is_set(&list) {
            armed = true;
            break;
        }
    }
    assert!(armed, "attack-follow acquires a target");
    assert!(in_follow(&list), "the attack stays inside the follow state");
    // Out of range, the attack is active but the unit stays packed.
    assert_eq!(
        stage(&list),
        DeployStage::ReadyToMove,
        "an out-of-range attack-follow unit does not unpack"
    );
    let health = |list: &ObjectList| body::health(&list.objects[victim]);
    let full = health(&list);
    assert_eq!(health(&list), full);
    // Put the victim inside the weapon's range, beside the unit now.
    let at = list.objects[unit].position;
    set_position(&mut list, &ctx, victim, [at[0] + 50.0, at[1], 0.0]).unwrap();
    oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
    // It unpacks, then is ready to attack and fires.
    let mut saw_deploy = false;
    for _ in 0..400 {
        step(&mut list, &mut ctx);
        match stage(&list) {
            DeployStage::Deploy => saw_deploy = true,
            DeployStage::ReadyToAttack => break,
            _ => {}
        }
    }
    assert!(saw_deploy, "the in-range unit runs Deploy");
    assert_eq!(stage(&list), DeployStage::ReadyToAttack);
    assert_ne!(
        list.objects[unit].status & status_bit("DEPLOYED"),
        0,
        "the unit is deployed"
    );
    let mut damaged = false;
    for _ in 0..120 {
        step(&mut list, &mut ctx);
        if health(&list) < full {
            damaged = true;
            break;
        }
    }
    assert!(damaged, "the deployed unit damages its victim");
    // Destroying the victim ends the attack; it packs up and follows on.
    // A fresh attack's move does not wait for a path (a zeroed pool block,
    // `reference/ea-GameMemory.cpp:1700-1704`), so the deployed unit keeps
    // its follow path and may already pack up while the attack clears.
    destroy_object(&mut list, &mut ctx, victim).unwrap();
    let mut cleared = false;
    let mut saw_undeploy = false;
    for _ in 0..120 {
        step(&mut list, &mut ctx);
        saw_undeploy |= stage(&list) == DeployStage::Undeploy;
        if in_follow(&list) && !attack_is_some(&list) {
            cleared = true;
            break;
        }
    }
    assert!(cleared, "the attack clears when the victim dies");
    for _ in 0..200 {
        if stage(&list) == DeployStage::ReadyToMove && saw_undeploy {
            break;
        }
        step(&mut list, &mut ctx);
        match stage(&list) {
            DeployStage::Undeploy => saw_undeploy = true,
            DeployStage::ReadyToMove => break,
            _ => {}
        }
    }
    assert!(saw_undeploy, "the unit packs up after the attack");
    assert_eq!(stage(&list), DeployStage::ReadyToMove);
    let before = list.objects[unit].position[0];
    for _ in 0..300 {
        step(&mut list, &mut ctx);
    }
    assert!(
        list.objects[unit].position[0] > before + 10.0,
        "the waypoint path resumes"
    );
}

/// `privateAttackFollowWaypointPath` puts the command's shot limit on the
/// current weapon after entering the state (`ea-AIUpdate.cpp:3608-3628`).
/// A mood turning a waypoint path into an attack-follow one passes
/// `NO_MAX_SHOTS_LIMIT` (`ea-AIStates.cpp:4126-4131`), so a limit left
/// by an earlier attack is lifted. In 00-41-30 at frame 6517 rebel 1288's
/// gun went from 2147483608 back to `NO_MAX_SHOTS_LIMIT` that way.
#[test]
fn an_attack_follow_command_sets_the_current_weapon_s_shot_limit() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
    data.ai_data.guard_outer_modifier_ai = 2.0;
    data.ai_data.alert_range_modifier = 1.0;
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let waypoint = |id: u32, x: f32, links: Vec<usize>| Waypoint {
        id,
        name: Vec::new(),
        location: [x, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links,
    };
    let waypoints = [waypoint(1, 300.0, vec![1]), waypoint(2, 500.0, Vec::new())];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let theirs = players.players[0].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
    let rookie = data.things.find_index(b"Rookie").unwrap();
    let unit = new_object(&mut list, &mut ctx, rocketeer, mine, 0).unwrap();
    let victim = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
    set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
    // Far outside the weapon's range, but within the unit's vision.
    set_position(&mut list, &ctx, victim, [360.0, 200.0, 0.0]).unwrap();
    oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
    update_objects(&mut list, &mut ctx).unwrap();
    let module = pathfind::ai_module(&list, unit).unwrap();
    let shots = |list: &ObjectList| {
        let set = &list.objects[unit].weapon_set;
        set.weapons[set.current].as_ref().unwrap().max_shot_count
    };
    let set_shots = |list: &mut ObjectList, n: i32| {
        let set = &mut list.objects[unit].weapon_set;
        let current = set.current;
        set.weapons[current].as_mut().unwrap().max_shot_count = n;
    };
    let _ = (victim, module);
    set_shots(&mut list, 2_147_483_608);
    ai_attack_follow_waypoint_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        0,
        false,
        i32::MAX, // `NO_MAX_SHOTS_LIMIT`
        CommandSource::Ai,
    )
    .unwrap();
    assert_eq!(shots(&list), i32::MAX, "the limit is lifted");
    ai_attack_follow_waypoint_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        0,
        true,
        3,
        CommandSource::Script,
    )
    .unwrap();
    assert_eq!(shots(&list), 3, "the command's limit is set");
}

/// `AIAttackFollowWaypointPathState::onEnter` puts its sub-machine in idle
/// before the base `onEnter` (`community-AIStates.cpp:4451-4457`). When the
/// base fails, the machine's failure transition is `AI_IDLE`, and the
/// attack state's `onExit` sets the sub-machine to `AI_IDLE` again before
/// the main idle's `onEnter` (`:4524-4528`): three idle draws, sub, sub,
/// main. In stock crafted10 o4 at frame 9042 rebel 1860's mood turned its
/// team waypoint path into an attack-follow one whose last waypoint no
/// destination could be adjusted to; retail drew three times, the port once.
#[test]
fn a_failed_attack_follow_enters_its_sub_machine_s_idle_on_entry_and_exit() {
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 81,
        height: 41,
        data: vec![0; 81 * 41],
        boundaries: vec![(80, 40)],
        ..WorldHeightMap::default()
    };
    let waypoints = [Waypoint {
        id: 1,
        name: Vec::new(),
        location: [500.0, 200.0, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }];
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mine = players.players[1].default_team;
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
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
    let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
    let make = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
        let unit = new_object(list, ctx, rocketeer, mine, 0).unwrap();
        set_position(list, ctx, unit, [100.0, 200.0, 0.0]).unwrap();
        unit
    };
    let offsets = |list: &ObjectList, unit: usize| {
        let module = pathfind::ai_module(list, unit).unwrap();
        let ModuleState::Ai(ai) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module");
        };
        let machine = ai.machine.as_ref().unwrap();
        (
            machine.state.clone(),
            machine.attack_follow_individuals_idle_sleep_offset,
            machine.idle_initial_sleep_offset,
        )
    };
    let draw = |random: &mut Random| random.inclusive_i32(0, 60) as u16;

    // A unit that can move: the attack state takes, after one draw.
    let unit = make(&mut list, &mut ctx);
    let module = pathfind::ai_module(&list, unit).unwrap();
    let mut expected = ctx.random.clone();
    let sub = draw(&mut expected);
    ai_attack_follow_waypoint_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        0,
        false,
        i32::MAX,
        CommandSource::Ai,
    )
    .unwrap();
    let (state, sub_offset, _) = offsets(&list, unit);
    assert!(
        matches!(&state, AiStateId::FollowWaypointPath(f) if f.attack_follow),
        "an attack-follow path: {state:?}"
    );
    assert_eq!(sub_offset, sub, "the sub-machine's idle drew on entry");
    assert_eq!(*ctx.random, expected, "one draw");

    // An immobile unit: the base `onEnter` fails.
    let unit = make(&mut list, &mut ctx);
    list.objects[unit].status |= status_bit("IMMOBILE");
    let module = pathfind::ai_module(&list, unit).unwrap();
    let mut expected = ctx.random.clone();
    let _entry = draw(&mut expected);
    let exit = draw(&mut expected);
    let main = draw(&mut expected);
    ai_attack_follow_waypoint_path(
        &mut list,
        &mut ctx,
        unit,
        module,
        0,
        false,
        i32::MAX,
        CommandSource::Ai,
    )
    .unwrap();
    let (state, sub_offset, main_offset) = offsets(&list, unit);
    assert_eq!(state, AiStateId::Idle, "the failure transition is idle");
    assert_eq!(sub_offset, exit, "the sub-machine re-entered idle on exit");
    assert_eq!(main_offset, main, "the main idle drew last");
    assert_eq!(*ctx.random, expected, "three draws: sub, sub, main");
}

/// `AIStateMachine::isInGuardIdleState` asks the current state, and only
/// `AIGuardState` overrides `isGuardIdle`: a unit retaliating
/// (`AI_GUARD_RETALIATE`) is never guard-idle, even in its machine's idle
/// state, so a deploy-style unit does not unpack there, and a deploy's busy
/// temporary state does not keep its guard from scanning. A plain guard's
/// idle unpacks.
#[test]
fn a_retaliating_deploy_style_unit_does_not_unpack_while_its_guard_idles() {
    for retaliate in [true, false] {
        let Game {
            mut data,
            mut players,
            mut teams,
        } = new_game();
        players.players[1]
            .relations
            .insert(0, Relationship::Enemies);
        let height_map = WorldHeightMap {
            width: 81,
            height: 41,
            data: vec![0; 81 * 41],
            boundaries: vec![(80, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let mine = players.players[1].default_team;
        let theirs = players.players[0].default_team;
        let mut random = Random::new(1);
        let mut keys = std::mem::take(&mut data.name_keys);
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
        let rocketeer = data.things.find_index(b"Rocketeer").unwrap();
        let rookie = data.things.find_index(b"Rookie").unwrap();
        let unit = new_object(&mut list, &mut ctx, rocketeer, mine, 0).unwrap();
        let victim = new_object(&mut list, &mut ctx, rookie, theirs, 0).unwrap();
        set_position(&mut list, &ctx, unit, [100.0, 200.0, 0.0]).unwrap();
        set_position(&mut list, &ctx, victim, [700.0, 200.0, 0.0]).unwrap();
        oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
        update_objects(&mut list, &mut ctx).unwrap();
        let module = pathfind::ai_module(&list, unit).unwrap();
        let position = list.objects[unit].position;
        if retaliate {
            let id = list.objects[victim].id;
            oxide_hour_logic::ai::guard::ai_guard_retaliate(
                &mut list,
                &mut ctx,
                unit,
                module,
                id,
                position,
                CommandSource::Ai,
            )
            .unwrap();
        } else {
            oxide_hour_logic::ai::guard::ai_guard(
                &mut list,
                &mut ctx,
                unit,
                module,
                oxide_hour_logic::module::GuardTarget::Position(position),
                oxide_hour_logic::module::GuardMode::Normal,
                CommandSource::Ai,
            )
            .unwrap();
        }
        destroy_object(&mut list, &mut ctx, victim).unwrap();
        let state = |list: &ObjectList| match &list.objects[unit].modules[module].state {
            ModuleState::Ai(state) => {
                let idle = matches!(
                    state.machine.as_ref().map(|m| &m.state),
                    Some(AiStateId::Guard(g)) if g.stage == oxide_hour_logic::module::GuardStage::Idle
                );
                (idle, state.deploy_stage)
            }
            _ => unreachable!("an AI module"),
        };
        let mut idled = false;
        let mut unpacked = false;
        for _ in 0..60 {
            oxide_hour_logic::partition::update(&mut list, &mut ctx).unwrap();
            update_objects(&mut list, &mut ctx).unwrap();
            let (idle, stage) = state(&list);
            idled |= idle;
            unpacked |= stage != DeployStage::ReadyToMove;
        }
        assert!(
            idled,
            "the guard (retaliate {retaliate}) reaches its idle state"
        );
        assert_eq!(unpacked, !retaliate, "retaliate {retaliate}");
    }
}
