//! A projectile's `AIAttackApproachTargetState` makes its current locomotor
//! keep its own height while the approach lasts and gives it back on exit
//! (`reference/ea-AIStates.cpp:2555-2566`, `:2806-2811`,
//! `reference/ea-Locomotor.h:335`). A computer player's unit leaves an
//! airborne aircraft alone in the approach unless it is hunting
//! (`AI_HUNT`; `reference/ea-AIStates.cpp:2622-2627`, `:2682-2689`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::chase::ai_attack_position;
use oxide_hour_logic::ai::hunt::ai_hunt;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::locomotor::PRECISE_Z_POS;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{
    AiStateId, AttackStage, CommandSource, LocomotorGoalType, ModuleState,
};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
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
Locomotor Legs
  Surfaces = GROUND
  Speed = 60
  TurnRate = 360
  Acceleration = 200
  Braking = 200
End
Locomotor Thrust
  Surfaces = AIR
  Appearance = THRUST
  Speed = 60
  TurnRate = 360
  Acceleration = 300
  Braking = 300
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon AntiAirGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
  AntiGround = No
  AntiAirborneVehicle = Yes
End
Object TestMissile
  KindOf = PROJECTILE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Thrust
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object TestTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryMinorRadius = 5.0
  GeometryHeight = 5.0
End
Object TestHunter
  KindOf = VEHICLE
  VisionRange = 200.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY AntiAirGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 4.0
End
Object TestGroundHunter
  KindOf = VEHICLE
  VisionRange = 200.0
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 4.0
End
Object TestAircraft
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4.0
  GeometryMinorRadius = 4.0
  GeometryHeight = 4.0
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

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
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// A three-player game: player 1 is the human, player 2 the computer.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    data.global_data.partition_cell_size = 20.0;
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let human = players.players[1].default_team.unwrap();
    let computer = players.players[2].default_team.unwrap();
    players.players[1].set_player_relationship(2, Relationship::Enemies);
    players.players[2].set_player_relationship(1, Relationship::Enemies);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn attack_state(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AttackState {
    match &ai_state(list, object)
        .machine
        .as_ref()
        .expect("a machine")
        .state
    {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn has_precise_z(list: &ObjectList, object: usize) -> bool {
    let state = ai_state(list, object);
    let current = state.current_locomotor.expect("a current locomotor");
    state.locomotor_set.locomotors[current].flags & PRECISE_Z_POS != 0
}

fn approach_path(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    for _ in 0..5 {
        update_objects(list, ctx).unwrap();
        if ai_state(list, object).path.is_some() {
            return;
        }
    }
    panic!("the approach path was not computed");
}

/// `AIAttackApproachTargetState::onEnter` gives a projectile's locomotor
/// precise height before it does anything else; its object approach then
/// builds the airborne two-node straight path.
#[test]
fn a_projectile_entering_the_object_approach_makes_its_height_precise() {
    with_game(|list, ctx, human, computer| {
        let missile = spawn(list, ctx, b"TestMissile", computer, [100.0, 100.0, 100.0]);
        let victim = spawn(list, ctx, b"TestTank", human, [400.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, missile);
        assert!(
            !has_precise_z(list, missile),
            "the locomotor starts imprecise"
        );

        ai_attack_object_with_max_shots(
            list,
            ctx,
            missile,
            module,
            victim,
            i32::MAX,
            CommandSource::Ai,
        )
        .expect("a missile's approach is ported");
        assert_eq!(
            attack_state(list, missile).stage,
            AttackStage::Approach,
            "the out-of-range missile goes to the approach"
        );
        assert!(
            has_precise_z(list, missile),
            "the projectile's height is precise during the approach"
        );

        approach_path(list, ctx, missile);
        let path = ai_state(list, missile).path.as_ref().expect("a path");
        assert_eq!(path.nodes.len(), 2, "an airborne straight path");
        let first = path.nodes[path.first().expect("a node")].position;
        let last = path.nodes[path.last().expect("a node")].position;
        // 0.9 * (AttackRange - PATHFIND_CELL_SIZE_F / 4) from the victim,
        // along the line: 400 - 0.9 * 97.5 = 312.25.
        assert_eq!(first, [100.0, 100.0, 0.0]);
        assert!((last[0] - 312.25).abs() < 0.001, "last x: {last:?}");
        assert!((last[1] - 100.0).abs() < 0.001, "last y: {last:?}");
        assert!((last[2] - 0.0).abs() < 0.001, "last z: {last:?}");
    });
}

/// The position form of the projectile approach follows the same rule, and
/// builds the victimless airborne straight path to a place in range.
#[test]
fn a_projectiles_position_approach_makes_its_height_precise() {
    with_game(|list, ctx, _human, computer| {
        let missile = spawn(list, ctx, b"TestMissile", computer, [100.0, 100.0, 100.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, missile);
        ai_attack_position(
            list,
            ctx,
            missile,
            module,
            [400.0, 100.0, 0.0],
            1,
            CommandSource::Script,
        )
        .expect("a missile's position approach is ported");
        assert_eq!(attack_state(list, missile).stage, AttackStage::Approach);
        assert!(has_precise_z(list, missile));

        approach_path(list, ctx, missile);
        let path = ai_state(list, missile).path.as_ref().expect("a path");
        assert_eq!(path.nodes.len(), 2, "an airborne straight path");
        let first = path.nodes[path.first().expect("a node")].position;
        let last = path.nodes[path.last().expect("a node")].position;
        // The last node is 0.9 * getAttackRange (100 - PATHFIND_CELL_SIZE_F
        // / 4, so 87.75) from the position along the line: 400 - 87.75.
        assert_eq!(first, [100.0, 100.0, 0.0]);
        assert!((last[0] - 312.25).abs() < 0.001, "last x: {last:?}");
        assert!((last[1] - 100.0).abs() < 0.001, "last y: {last:?}");
        assert!((last[2] - 0.0).abs() < 0.001, "last z: {last:?}");
    });
}

/// `AIAttackApproachTargetState::onExit` clears the projectile's precise
/// height when the approach succeeds into the aim.
#[test]
fn leaving_a_projectiles_approach_clears_its_precise_height() {
    with_game(|list, ctx, human, computer| {
        let missile = spawn(list, ctx, b"TestMissile", computer, [100.0, 100.0, 100.0]);
        let victim = spawn(list, ctx, b"TestTank", human, [400.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, missile);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            missile,
            module,
            victim,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        assert_eq!(attack_state(list, missile).stage, AttackStage::Approach);
        assert!(has_precise_z(list, missile));

        // Bring the victim within range: the next approach update succeeds
        // into the aim, not merely ending the attack.
        set_position(list, ctx, victim, [180.0, 100.0, 0.0]).unwrap();
        partition::update(list, ctx).unwrap();
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            let state = &ai_state(list, missile)
                .machine
                .as_ref()
                .expect("a machine")
                .state;
            if matches!(state, AiStateId::Attack(attack) if attack.stage != AttackStage::Approach) {
                break;
            }
        }
        let state = &ai_state(list, missile)
            .machine
            .as_ref()
            .expect("a machine")
            .state;
        assert!(
            matches!(
                state,
                AiStateId::Attack(attack)
                    if matches!(attack.stage, AttackStage::Aim | AttackStage::Fire)
            ),
            "the in-range approach succeeds into aim, not idle: {state:?}"
        );
        assert!(
            !has_precise_z(list, missile),
            "the projectile's height is imprecise after the approach"
        );
    });
}

/// `AIAttackApproachTargetState::onEnter`/`updateInternal` exempt `AI_HUNT`
/// from the computer player's refusal to chase airborne aircraft.
#[test]
fn a_computer_hunting_an_airborne_aircraft_keeps_chasing_it() {
    with_game(|list, ctx, human, computer| {
        let hunter = spawn(list, ctx, b"TestHunter", computer, [100.0, 100.0, 0.0]);
        let aircraft = spawn(list, ctx, b"TestAircraft", human, [400.0, 100.0, 100.0]);
        list.objects[aircraft].status |= status_bit("AIRBORNE_TARGET");
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, hunter);
        ai_hunt(list, ctx, hunter, module, CommandSource::Script).unwrap();

        let mut chased = false;
        for _ in 0..60 {
            update_objects(list, ctx).unwrap();
            let AiStateId::Hunt(hunt) = &ai_state(list, hunter)
                .machine
                .as_ref()
                .expect("a machine")
                .state
            else {
                panic!("the hunt ended");
            };
            let Some(attack) = &hunt.attack else {
                continue;
            };
            assert_eq!(attack.goal, list.objects[aircraft].id);
            if attack.stage == AttackStage::Approach {
                chased = true;
                break;
            }
        }
        assert!(
            chased,
            "the hunting unit entered the approach on the airborne aircraft"
        );
        let AiStateId::Hunt(hunt) = &ai_state(list, hunter)
            .machine
            .as_ref()
            .expect("a machine")
            .state
        else {
            panic!("the hunt ended after the approach");
        };
        let attack = hunt
            .attack
            .as_ref()
            .expect("the hunt retains the aircraft attack");
        assert_eq!(attack.stage, AttackStage::Approach);
        assert_eq!(attack.goal, list.objects[aircraft].id);
    });
}

/// The hunt exemption is only for `AI_HUNT`: an ordinary computer attack
/// still ends rather than chasing an airborne aircraft.
#[test]
fn a_computer_attack_still_leaves_an_airborne_aircraft_alone() {
    with_game(|list, ctx, human, computer| {
        let hunter = spawn(list, ctx, b"TestHunter", computer, [100.0, 100.0, 0.0]);
        let aircraft = spawn(list, ctx, b"TestAircraft", human, [400.0, 100.0, 100.0]);
        list.objects[aircraft].status |= status_bit("AIRBORNE_TARGET");
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, hunter);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            hunter,
            module,
            aircraft,
            i32::MAX,
            CommandSource::Ai,
        )
        .unwrap();
        assert!(
            matches!(
                ai_state(list, hunter)
                    .machine
                    .as_ref()
                    .expect("a machine")
                    .state,
                AiStateId::Idle
            ),
            "the non-hunting attack left the aircraft alone"
        );
    });
}

/// The hunt's `AIAttackThenIdleStateMachine` goes to its own idle state when
/// an attack ends, and that state's first update (`doInitIdleState`) clears
/// the locomotor goal and current victim even though the outer machine is
/// hunting (`reference/community-AIStates.cpp:1340-1389`, `:7301`). A jet
/// whose attack ended then circles rather than flying on at its target.
#[test]
fn a_hunts_idle_sub_state_clears_the_locomotor_goal_on_its_first_update() {
    with_game(|list, ctx, human, computer| {
        let hunter = spawn(
            list,
            ctx,
            b"TestGroundHunter",
            computer,
            [100.0, 100.0, 0.0],
        );
        let tank = spawn(list, ctx, b"TestTank", human, [500.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, hunter);
        ai_hunt(list, ctx, hunter, module, CommandSource::Script).unwrap();
        let hunt = |list: &ObjectList| match &ai_state(list, hunter)
            .machine
            .as_ref()
            .expect("a machine")
            .state
        {
            AiStateId::Hunt(hunt) => hunt.clone(),
            other => panic!("not hunting: {other:?}"),
        };
        let mut moving = false;
        for _ in 0..90 {
            update_objects(list, ctx).unwrap();
            ctx.frame += 1;
            if hunt(list).attack.is_some()
                && ai_state(list, hunter).locomotor_goal != LocomotorGoalType::None
            {
                moving = true;
                break;
            }
        }
        assert!(moving, "the hunter moves on its victim");
        // The victim gone: the attack ends in the next update, before the
        // hunt's next scan.
        let scan = hunt(list).next_enemy_scan_time;
        list.objects[tank].effectively_dead = true;
        let mut ended = false;
        while ctx.frame + 1 < scan {
            update_objects(list, ctx).unwrap();
            ctx.frame += 1;
            if hunt(list).attack.is_none() {
                ended = true;
                break;
            }
        }
        assert!(ended, "the attack ended before the next scan");
        assert!(hunt(list).idle_inited);
        // Force a locomotor goal the idle state's first update must clear.
        let ai_module = ai_module(list, hunter);
        let oxide_hour_logic::module::ModuleState::Ai(state) =
            &mut list.objects[hunter].modules[ai_module].state
        else {
            unreachable!()
        };
        state.locomotor_goal = LocomotorGoalType::PositionExplicit([500.0, 100.0, 0.0]);
        assert!(ctx.frame + 1 < scan, "no scan in the next update");
        update_objects(list, ctx).unwrap();
        assert_eq!(
            ai_state(list, hunter).locomotor_goal,
            LocomotorGoalType::None,
            "the idle sub-state's first update cleared the locomotor goal"
        );
        assert!(!hunt(list).idle_inited);
    });
}
