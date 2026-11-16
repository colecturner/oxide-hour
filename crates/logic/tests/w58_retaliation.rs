// Player retaliation (`MSG_ENABLE_RETALIATION_MODE`, 1097) and its
// consumer: `ActiveBody::attemptDamage`'s retaliation tail, with
// `shouldRetaliateAgainstAggressor` and `shouldRetaliate`
// (reference/ea-ActiveBody.cpp:688-791), and the `AIGuardRetaliateMachine`
// (`reference/ea-AIGuardRetaliate.cpp`, `AIStates.cpp:6845-6884`) reached
// through `AIUpdateInterface::privateGuardRetaliate` (`AIUpdate.cpp:3463-3474`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::guard::{ai_guard, ai_guard_retaliate};
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiStateId, CommandSource, GuardMode, GuardStage, GuardState, GuardTarget, ModuleState,
};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use iron_dunes_logic::properties::DISABLED_HELD;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Weapon Rifle
  AttackRange = 200.0
  PrimaryDamage = 10.0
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
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
End
Object Raider
  KindOf = VEHICLE
  TransportSlotCount = 1
  VisionRange = 250
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 5
  GeometryHeight = 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
End
Object CrushingRaider
  KindOf = VEHICLE
  CrusherLevel = 2
  CrushableLevel = 2
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 7
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
End
Object CrushableRifleman
  KindOf = INFANTRY
  CrusherLevel = 0
  CrushableLevel = 0
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Legs
End
Object HumanBunker
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 0
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500
    InitialHealth = 500
  End
End
Object ImmobileFriend
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 250
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
End
Object DroneFriend
  KindOf = INFANTRY DRONE
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
Object PacifistFriend
  KindOf = INFANTRY CANNOT_RETALIATE
  VisionRange = 250
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryMinorRadius = 3
  GeometryHeight = 8
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  WeaponSet
    Weapon = PRIMARY Rifle
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// The neutral player, a human and a computer, all America.
fn new_game() -> Game {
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
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.ai_data.guard_inner_modifier_ai = 1.0;
    data.ai_data.guard_inner_modifier_human = 1.0;
    data.ai_data.guard_outer_modifier_ai = 1.0;
    data.ai_data.guard_outer_modifier_human = 1.0;
    data.ai_data.guard_enemy_scan_rate = 1;
    data.ai_data.guard_enemy_return_scan_rate = 1;
    data.ai_data.guard_chase_unit_frames = 30;
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
    assert_ne!(computer, 0);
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn ai(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai
}

fn guard_of(list: &ObjectList, object: usize) -> Option<GuardState> {
    match &ai(list, object).machine.as_ref()?.state {
        AiStateId::Guard(guard) => Some((**guard).clone()),
        _ => None,
    }
}

fn damage_type(name: &str) -> usize {
    iron_dunes_data::armor::DAMAGE_TYPE_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a damage type")
}

fn damage(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, source: usize) {
    attempt_damage(
        list,
        ctx,
        object,
        &DamageInfo {
            damage_type: damage_type("EXPLOSION"),
            death_type: 0,
            source: Some(source),
            amount: 5.0,
            kill: false,
            status_type: 0,
        },
    )
    .unwrap();
}

/// The flag is off in a new game; the setter and getter are the ones the
/// message dispatcher uses.
#[test]
fn retaliation_mode_defaults_off_and_round_trips() {
    let Game { mut players, .. } = new_game();
    assert!(players.players.iter().all(|p| !p.retaliation_mode_enabled));
    assert!(!players.players[1].is_retaliation_mode_enabled());
    players.players[1].set_retaliation_mode_enabled(true);
    assert!(players.players[1].is_retaliation_mode_enabled());
    players.players[1].set_retaliation_mode_enabled(false);
    assert!(!players.players[1].is_retaliation_mode_enabled());
}

#[test]
fn damage_orders_an_idle_friend_to_guard_retaliate() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        let aggressor_id = list.objects[aggressor].id;
        partition::update(list, ctx).unwrap();

        damage(list, ctx, bunker, aggressor);

        let guard = guard_of(list, friend).expect("the friend retaliates");
        assert_eq!(guard.nemesis, aggressor_id);
        assert_eq!(guard.stage, GuardStage::AttackAggressor);
        assert!(guard.retaliate);
        assert_eq!(guard.area, None);
        assert_eq!(guard.position, [110.0, 100.0, 0.0]);
        let machine = ai(list, friend).machine.as_ref().unwrap();
        assert_eq!(machine.goal_object, aggressor_id);
        assert_eq!(machine.goal_position, [110.0, 100.0, 0.0]);
        assert_eq!(ai(list, friend).last_command_source, CommandSource::Ai);
    });
}

#[test]
fn the_flag_and_a_human_controller_gate_retaliation() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        damage(list, ctx, bunker, aggressor);
        assert!(guard_of(list, friend).is_none());

        ctx.players.players[human].set_retaliation_mode_enabled(true);
        ctx.players.players[human].player_type = PlayerType::Computer;
        damage(list, ctx, bunker, aggressor);
        assert!(guard_of(list, friend).is_none());
    });
}

#[test]
fn airborne_aggressors_and_ones_out_of_range_do_not_trigger() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();

        list.objects[aggressor].status |= iron_dunes_logic::death::status_bit("AIRBORNE_TARGET");
        damage(list, ctx, bunker, aggressor);
        assert!(guard_of(list, friend).is_none());

        list.objects[aggressor].status &= !iron_dunes_logic::death::status_bit("AIRBORNE_TARGET");
        set_position(list, ctx, aggressor, [400.0, 400.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        damage(list, ctx, bunker, aggressor);
        assert!(guard_of(list, friend).is_none());
    });
}

#[test]
fn friends_that_may_not_retaliate_are_skipped() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let plain = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let immobile = spawn(
            list,
            ctx,
            b"ImmobileFriend",
            human_team,
            [120.0, 100.0, 0.0],
        );
        let busy = spawn(list, ctx, b"Rifleman", human_team, [130.0, 100.0, 0.0]);
        let stealthed = spawn(list, ctx, b"Rifleman", human_team, [140.0, 100.0, 0.0]);
        let using_ability = spawn(list, ctx, b"Rifleman", human_team, [150.0, 100.0, 0.0]);
        let drone = spawn(list, ctx, b"DroneFriend", human_team, [160.0, 100.0, 0.0]);
        let pacifist = spawn(
            list,
            ctx,
            b"PacifistFriend",
            human_team,
            [170.0, 100.0, 0.0],
        );
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        let busy_module = pathfind::ai_module(list, busy).unwrap();
        if let ModuleState::Ai(ai) = &mut list.objects[busy].modules[busy_module].state {
            ai.machine.as_mut().unwrap().state = AiStateId::Busy;
        }
        list.objects[stealthed].status |= iron_dunes_logic::death::status_bit("STEALTHED");
        list.objects[using_ability].status |= iron_dunes_logic::death::status_bit("USING_ABILITY");
        partition::update(list, ctx).unwrap();

        damage(list, ctx, bunker, aggressor);

        assert!(
            guard_of(list, plain).is_some(),
            "the plain friend retaliates"
        );
        for (object, why) in [
            (immobile, "immobile"),
            (busy, "busy"),
            (stealthed, "stealthed and undetected"),
            (using_ability, "using an ability"),
            (drone, "a drone"),
            (pacifist, "cannot retaliate"),
        ] {
            assert!(
                guard_of(list, object).is_none(),
                "{why} friends must not retaliate"
            );
        }
    });
}

/// `AIGuardRetaliateState::onEnter` starts at
/// `AI_GUARD_RETALIATE_ATTACK_AGGRESSOR`; a dead nemesis makes that state
/// succeed at once, so the machine enters `AI_GUARD_RETALIATE_RETURN` and
/// draws exactly one `GameLogicRandomValue(0, guardEnemyReturnScanRate)`.
#[test]
fn guard_retaliate_starts_at_attack_aggressor_and_draws_the_return_scan() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let defender = spawn(list, ctx, b"Rifleman", human_team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Raider", computer_team, [130.0, 100.0, 0.0]);
        let victim_id = list.objects[victim].id;
        list.objects[victim].effectively_dead = true;
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, defender).unwrap();
        ctx.frame = 40;
        let rate = ctx.ai_data.guard_enemy_return_scan_rate as i32;
        let mut expected = ctx.random.clone();
        let draw = expected.inclusive_i32(0, rate) as u32;

        ai_guard_retaliate(
            list,
            ctx,
            defender,
            module,
            victim_id,
            [120.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        assert_eq!(*ctx.random, expected, "exactly one logic draw");
        let guard = guard_of(list, defender).unwrap();
        assert_eq!(guard.stage, GuardStage::Return);
        assert!(guard.retaliate);
        assert_eq!(guard.area, None);
        assert_eq!(guard.next_scan_time, 40 + draw);
        assert_eq!(list.objects[defender].weapon_set.lock, Default::default());
    });
}

/// The retaliate machine's three attack radii differ from the plain
/// guard's (`AIGuardRetaliate.cpp:360-378, 470-500, 585-640`).
#[test]
fn guard_retaliate_attack_radii_follow_the_retaliate_machine() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let defender = spawn(list, ctx, b"Rifleman", human_team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Raider", computer_team, [180.0, 100.0, 0.0]);
        let victim_id = list.objects[victim].id;
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, defender).unwrap();

        ai_guard_retaliate(
            list,
            ctx,
            defender,
            module,
            victim_id,
            [100.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        let guard = guard_of(list, defender).unwrap();
        assert_eq!(guard.stage, GuardStage::AttackAggressor);
        // (adjusted vision 250 + std guard range 250)^2.
        assert!((guard.exit.radius_sqr - 250_000.0).abs() < 0.5);

        // Entering the inner state uses 1.5 * std guard range (250).
        let machine = pathfind::ai_module(list, defender).unwrap();
        if let ModuleState::Ai(ai) = &mut list.objects[defender].modules[machine].state {
            let AiStateId::Guard(guard) = &mut ai.machine.as_mut().unwrap().state else {
                unreachable!("a guard")
            };
            guard.stage = GuardStage::Idle;
            guard.next_scan_time = 0;
        }
        let guard = run_until_stage_change(list, ctx, defender, GuardStage::Idle);
        assert_eq!(guard.stage, GuardStage::Inner);
        assert!((guard.exit.radius_sqr - 140_625.0).abs() < 0.5);

        // A failed inner attack enters the outer state: 0.67 * (250 + 250).
        let machine = pathfind::ai_module(list, defender).unwrap();
        if let ModuleState::Ai(ai) = &mut list.objects[defender].modules[machine].state {
            let AiStateId::Guard(guard) = &mut ai.machine.as_mut().unwrap().state else {
                unreachable!("a guard")
            };
            guard.attack = None;
        }
        let guard = run_until_stage_change(list, ctx, defender, GuardStage::Inner);
        assert_eq!(guard.stage, GuardStage::Outer);
        assert!((guard.exit.radius_sqr - 112_225.0).abs() < 0.5);

        // `GuardRetaliateExitConditions::shouldExit`: never go beyond the
        // standard guard radius from the center.
        set_position(list, ctx, defender, [500.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        let guard = run_until_stage_change(list, ctx, defender, GuardStage::Outer);
        assert_eq!(guard.stage, GuardStage::Return);
    });
}

/// `AIGuardRetaliateIdleState::update` fails as soon as a scan finds no
/// one (`AIGuardRetaliate.cpp`), and its failure is
/// `EXIT_MACHINE_WITH_SUCCESS`: the unit leaves the guard for `AI_IDLE`
/// that frame instead of sleeping until the next scan like a plain guard.
#[test]
fn an_idle_retaliator_that_finds_no_one_stops_guarding() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let defender = spawn(list, ctx, b"Rifleman", human_team, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Raider", computer_team, [130.0, 100.0, 0.0]);
        let victim_id = list.objects[victim].id;
        list.objects[victim].effectively_dead = true;
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, defender).unwrap();
        ai_guard_retaliate(
            list,
            ctx,
            defender,
            module,
            victim_id,
            [100.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        if let ModuleState::Ai(ai) = &mut list.objects[defender].modules[module].state {
            let AiStateId::Guard(guard) = &mut ai.machine.as_mut().unwrap().state else {
                unreachable!("a guard")
            };
            guard.stage = GuardStage::Idle;
            guard.next_scan_time = 0;
        }
        for _ in 0..5 {
            iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
            if guard_of(list, defender).is_none() {
                break;
            }
            let guard = guard_of(list, defender).unwrap();
            assert_eq!(guard.stage, GuardStage::Idle, "it never sleeps on");
        }
        assert!(
            matches!(
                ai(list, defender).machine.as_ref().map(|m| &m.state),
                Some(AiStateId::Idle)
            ),
            "the empty scan ends the retaliation"
        );
    });
}

/// A command wakes the module on the next frame; keep updating until its
/// stage leaves `from`.
fn run_until_stage_change(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    from: GuardStage,
) -> GuardState {
    for _ in 0..5 {
        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        let guard = guard_of(list, object).expect("still guarding");
        if guard.stage != from {
            return guard;
        }
    }
    panic!("the guard never left {from:?}");
}

/// `AIGuardRetaliateState::isAttack` asks its `AIGuardRetaliateMachine`,
/// none of whose states override `State::isAttack` (`AIGuardRetaliate.h`),
/// so a retaliating unit is never attacking, even while it fires on its
/// aggressor, and `Pathfinder::moveAllies` moves it out of an ally's way
/// (`ea-AIPathfind.cpp:10171-10181`). The tunnel network's `AITNGuardMachine`
/// is the same (`AITNGuard.h`); only a plain `AIGuardMachine`'s attacking
/// states say they attack. In 00-03-45 at frame 9363 quad cannon 1711's
/// path moved the retaliating quad cannon 1990 out of its way.
#[test]
fn a_retaliating_or_tunnel_guard_is_not_in_an_attack_state() {
    use iron_dunes_logic::ai::mood::is_in_attack_state;
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        damage(list, ctx, bunker, aggressor);
        let module = pathfind::ai_module(list, friend).unwrap();
        let guard = guard_of(list, friend).expect("the friend retaliates");
        assert_eq!(guard.stage, GuardStage::AttackAggressor);
        assert!(guard.retaliate);
        assert!(guard.attack.is_some(), "it attacks its aggressor");
        assert!(!is_in_attack_state(list, friend, module));

        let set = |list: &mut ObjectList, retaliate: bool, tunnel: bool| {
            let ModuleState::Ai(ai) = &mut list.objects[friend].modules[module].state else {
                unreachable!("an AI module")
            };
            let Some(AiStateId::Guard(guard)) = ai.machine.as_mut().map(|m| &mut m.state) else {
                unreachable!("a guard")
            };
            guard.retaliate = retaliate;
            guard.tunnel_network = tunnel;
        };
        set(list, false, false);
        assert!(
            is_in_attack_state(list, friend, module),
            "a plain guard's attack aggressor state attacks"
        );
        set(list, false, true);
        assert!(!is_in_attack_state(list, friend, module));
    });
}

/// `PhysicsBehavior::checkForOverlapCollision`'s first touch gives the
/// crushee a zero-amount `DAMAGE_CRUSH` through the whole `attemptDamage`
/// (`ea-PhysicsUpdate.cpp:1490-1499`), whose retaliation tail runs whatever
/// the amount (`ea-ActiveBody.cpp:688-726`): the touched, idle infantry of
/// a human with retaliation on goes after the crusher, unhurt.
#[test]
fn a_crusher_s_first_touch_makes_its_crushee_retaliate() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let crushee = spawn(
            list,
            ctx,
            b"CrushableRifleman",
            human_team,
            [105.0, 100.0, 0.0],
        );
        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        // Touching but not past the crush point, so only the zero-amount hit.
        let crusher = spawn(
            list,
            ctx,
            b"CrushingRaider",
            computer_team,
            [100.0, 100.0, 0.0],
        );
        let crusher_id = list.objects[crusher].id;
        let module = list.objects[crusher]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .expect("a physics module");
        let ModuleState::Physics(p) = &mut list.objects[crusher].modules[module].state else {
            unreachable!("a physics module")
        };
        p.vel = [1.0, 0.0, 0.0];
        assert!(guard_of(list, crushee).is_none());

        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();

        assert_eq!(
            iron_dunes_logic::body::health(&list.objects[crushee]),
            100.0
        );
        let ModuleState::Physics(p) = &list.objects[crusher].modules[module].state else {
            unreachable!("a physics module")
        };
        assert_eq!(p.current_overlap, list.objects[crushee].id, "it touched");
        let guard = guard_of(list, crushee).expect("the crushee retaliates");
        assert_eq!(guard.nemesis, crusher_id);
        assert!(guard.retaliate);
    });
}

/// `aiDoCommand`'s guard cases clear a retaliating machine before the
/// `private` form refuses a unit that is not `isMobile`
/// (`ea-AIUpdate.cpp:2770-2833, 4040-4041`): a held retaliator ordered to
/// guard is left with no state, which `isInIdleState` counts as idle
/// (`ea-StateMachine.h:267`), so the next damage nearby recruits it again.
#[test]
fn a_held_retaliator_told_to_guard_is_left_stateless_and_retaliates_again() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        ctx.players.players[human].set_retaliation_mode_enabled(true);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let bunker = spawn(list, ctx, b"HumanBunker", human_team, [100.0, 100.0, 0.0]);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        let aggressor = spawn(list, ctx, b"Raider", computer_team, [200.0, 100.0, 0.0]);
        let aggressor_id = list.objects[aggressor].id;
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, friend).unwrap();
        ai_guard_retaliate(
            list,
            ctx,
            friend,
            module,
            aggressor_id,
            [110.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(guard_of(list, friend).is_some_and(|g| g.retaliate));
        list.objects[friend].disabled_mask |= 1 << DISABLED_HELD;

        ai_guard(
            list,
            ctx,
            friend,
            module,
            GuardTarget::Position([150.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Player,
        )
        .unwrap();

        let machine = ai(list, friend).machine.as_ref().unwrap();
        assert!(matches!(machine.state, AiStateId::Stateless));
        assert_eq!(machine.goal_object, iron_dunes_logic::object::INVALID_ID);
        assert!(ai(list, friend).is_idle());

        damage(list, ctx, bunker, aggressor);

        let guard = guard_of(list, friend).expect("the stateless friend retaliates");
        assert!(guard.retaliate);
        assert_eq!(guard.nemesis, aggressor_id);
    });
}

/// A held unit that is not retaliating keeps its state: only
/// `AI_GUARD_RETALIATE` is cleared before the guard order is refused.
#[test]
fn a_held_unit_not_retaliating_ignores_a_guard_order() {
    with_game(|list, ctx, human, _computer| {
        let human_team = team(ctx, human);
        let friend = spawn(list, ctx, b"Rifleman", human_team, [110.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let module = pathfind::ai_module(list, friend).unwrap();
        list.objects[friend].disabled_mask |= 1 << DISABLED_HELD;
        let before = format!("{:?}", ai(list, friend).machine.as_ref().map(|m| &m.state));

        ai_guard(
            list,
            ctx,
            friend,
            module,
            GuardTarget::Position([150.0, 100.0, 0.0]),
            GuardMode::Normal,
            CommandSource::Player,
        )
        .unwrap();

        let after = format!("{:?}", ai(list, friend).machine.as_ref().map(|m| &m.state));
        assert_eq!(before, after);
    });
}
