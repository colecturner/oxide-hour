//! `AIUpdateInterface::privateAttackPosition`'s remaining position-order
//! branches: a player's goal-position clip, a continue-range weapon's nearby
//! target search, and an airborne weapon's straight path to a position
//! (`reference/ea-AIUpdate.cpp:3508-3573`, `reference/ea-Weapon.cpp:2001-2130`).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Locomotor Rotor
  Surfaces = AIR
  Appearance = THRUST
  PreferredHeight = 100
  Speed = 60
  MinSpeed = 0
  Acceleration = 300
  Braking = 300
  TurnRate = 360
End
Locomotor Hover
  Surfaces = AIR
  Appearance = HOVER
  PreferredHeight = 100
  Speed = 60
  MinSpeed = 0
  Acceleration = 300
  Braking = 300
  TurnRate = 360
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon CloseGun
  AttackRange = 100.0
  MinimumAttackRange = 12.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon ContinueGun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
  ContinueAttackRange = 100.0
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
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
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Flyer
  KindOf = VEHICLE AIRCRAFT
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object CloseFlyer
  KindOf = VEHICLE AIRCRAFT
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Rotor
  WeaponSet
    Weapon = PRIMARY CloseGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object HoverFlyer
  KindOf = VEHICLE AIRCRAFT
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Hover
  WeaponSet
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Retargeter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Weapon = PRIMARY ContinueGun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
End
Object Target
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 4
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
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    // Half a partition cell is 10; the aircraft's preferred height is 100.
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
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
    f(&mut list, &mut ctx, own, theirs);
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
    iron_dunes_logic::object::set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn attack_state(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AttackState {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state,
        other => panic!("not an attack: {other:?}"),
    }
}

fn weapon(list: &ObjectList, object: usize) -> &iron_dunes_logic::weapon::Weapon {
    list.objects[object].weapon_set.weapons[0]
        .as_ref()
        .expect("a loaded weapon")
}

#[test]
fn a_players_position_attack_clips_the_goal_into_the_map() {
    with_game(|list, ctx, own, _theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let module = ai_module(list, shooter);
        // Half a partition cell (20 / 2) inside the extent's low corner.
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [-50.0, -50.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(machine(list, shooter).goal_position, [10.0, 10.0, 0.0]);
        assert_eq!(
            attack_state(list, shooter).original_victim_pos,
            [10.0, 10.0, 0.0]
        );

        // The high corner is the map boundary (60 cells * 10) less the same
        // fudge; the original checks the low edge first, then the high one.
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [10_000.0, 10_000.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(machine(list, shooter).goal_position, [590.0, 590.0, 0.0]);

        // An aircraft significantly above the terrain keeps at least its
        // locomotor's preferred height (100, larger than the 10 fudge).
        let flyer = spawn(list, ctx, b"Flyer", own, [100.0, 100.0, 80.0]);
        let module = ai_module(list, flyer);
        ai_attack_position(
            list,
            ctx,
            flyer,
            module,
            [-50.0, -50.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(machine(list, flyer).goal_position, [100.0, 100.0, 0.0]);
    });
}

#[test]
fn a_continue_range_position_attack_retargets_or_limits_itself_to_one_shot() {
    with_game(|list, ctx, own, theirs| {
        let source = spawn(list, ctx, b"Retargeter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Target", theirs, [150.0, 100.0, 0.0]);
        let lonely = spawn(list, ctx, b"Retargeter", own, [300.0, 300.0, 0.0]);
        // 120 from the requested point, outside the weapon's 100 continue
        // range; the source itself is at exactly 100 and is not attackable.
        let _decoy = spawn(list, ctx, b"Target", theirs, [520.0, 300.0, 0.0]);
        // A stealthed, undetected target is found only because the search
        // sets IGNORING_STEALTH for its duration.
        let hidden = spawn(list, ctx, b"Retargeter", own, [500.0, 500.0, 0.0]);
        let phantom = spawn(list, ctx, b"Target", theirs, [580.0, 500.0, 0.0]);
        list.objects[phantom].status |= status_bit("STEALTHED");
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        let module = ai_module(list, source);
        ai_attack_position(
            list,
            ctx,
            source,
            module,
            [200.0, 100.0, 0.0],
            7,
            CommandSource::Script,
        )
        .unwrap();
        let victim_id = list.objects[victim].id;
        assert_eq!(attack_state(list, source).goal, victim_id);
        assert_eq!(
            weapon(list, source).max_shot_count,
            7,
            "the object attack keeps the order's shot limit"
        );
        assert_ne!(
            list.objects[source].status & status_bit("IGNORING_STEALTH"),
            0,
            "the continue-range attack state ignores stealth"
        );

        let module = ai_module(list, lonely);
        ai_attack_position(
            list,
            ctx,
            lonely,
            module,
            [400.0, 300.0, 0.0],
            7,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(machine(list, lonely).goal_object, INVALID_ID);
        assert_eq!(attack_state(list, lonely).goal, INVALID_ID);
        // The position is exactly at the gun's 100 range, so the machine's
        // default aim state keeps it without an approach.
        assert_eq!(attack_state(list, lonely).stage, AttackStage::Aim);
        assert_eq!(
            weapon(list, lonely).max_shot_count,
            1,
            "no nearby target limits the position attack to one shot"
        );
        assert_ne!(
            list.objects[lonely].status & status_bit("IGNORING_STEALTH"),
            0,
            "the continue-range position attack ignores stealth"
        );

        let module = ai_module(list, hidden);
        ai_attack_position(
            list,
            ctx,
            hidden,
            module,
            [550.0, 500.0, 0.0],
            3,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(
            attack_state(list, hidden).goal,
            list.objects[phantom].id,
            "the search temporarily ignores the target's stealth"
        );
        assert_eq!(weapon(list, hidden).max_shot_count, 3);
    });
}

#[test]
fn an_airborne_position_attack_builds_a_straight_approach_path() {
    with_game(|list, ctx, own, _theirs| {
        let flyer = spawn(list, ctx, b"Flyer", own, [100.0, 100.0, 80.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, flyer);
        ai_attack_position(
            list,
            ctx,
            flyer,
            module,
            [400.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(attack_state(list, flyer).stage, AttackStage::Approach);
        assert!(ai_state(list, flyer).waiting_for_path);

        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if ai_state(list, flyer).path.is_some() {
                break;
            }
        }
        let path = ai_state(list, flyer)
            .path
            .as_ref()
            .expect("the airborne straight path");
        assert_eq!(path.nodes.len(), 2);
        let first = path.nodes[path.first().expect("a node")].position;
        let last = path.nodes[path.last().expect("a node")].position;
        // The first node is the unit at the position's layer height; the
        // last is 0.9 * getAttackRange (100 - PATHFIND_CELL_SIZE_F / 4,
        // so 87.75) from the position along the line.
        assert_eq!(first, [100.0, 100.0, 0.0]);
        assert!((last[0] - 312.25).abs() < 0.001, "last x: {last:?}");
        assert!((last[1] - 100.0).abs() < 0.001, "last y: {last:?}");
        assert!((last[2] - 0.0).abs() < 0.001, "last z: {last:?}");
    });
}

#[test]
fn a_players_continue_range_position_attack_does_not_take_an_ally() {
    with_game(|list, ctx, own, _theirs| {
        let source = spawn(list, ctx, b"Retargeter", own, [100.0, 100.0, 0.0]);
        // 50 from the point, inside the weapon's 100 continue range, but an
        // ally: `getAbleToAttackSpecificObject` rejects it for a player.
        let _ally = spawn(list, ctx, b"Target", own, [150.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();

        let module = ai_module(list, source);
        ai_attack_position(
            list,
            ctx,
            source,
            module,
            [200.0, 100.0, 0.0],
            7,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            machine(list, source).goal_object,
            INVALID_ID,
            "the ally was not taken as a victim"
        );
        assert_eq!(attack_state(list, source).goal, INVALID_ID);
        assert_eq!(
            weapon(list, source).max_shot_count,
            1,
            "a failed retarget limits the position attack to one shot"
        );
    });
}

#[test]
fn an_airborne_position_attack_uses_the_undersized_minimum_range() {
    with_game(|list, ctx, own, _theirs| {
        let flyer = spawn(list, ctx, b"CloseFlyer", own, [100.0, 100.0, 80.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, flyer);
        // The requested point is 10 away, 6 past the unit's 4-radius
        // bounds. The raw minimum, 12, would back off; getMinimumAttackRange
        // is 9.5, which is not above a pathfind cell, so the ordinary
        // 0.9-range approach is used: 110 - 0.9 * (100 - 2.5) = 22.25.
        ai_attack_position(
            list,
            ctx,
            flyer,
            module,
            [110.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if ai_state(list, flyer).path.is_some() {
                break;
            }
        }
        let path = ai_state(list, flyer)
            .path
            .as_ref()
            .expect("the airborne straight path");
        let last = path.nodes[path.last().expect("a node")].position;
        assert!((last[0] - 22.25).abs() < 0.001, "last x: {last:?}");
        assert!((last[1] - 100.0).abs() < 0.001, "last y: {last:?}");
        assert!((last[2] - 0.0).abs() < 0.001, "last z: {last:?}");
    });
}

#[test]
fn a_hovering_position_attack_unstacks_its_approach_destination() {
    with_game(|list, ctx, own, _theirs| {
        let flyer = spawn(list, ctx, b"HoverFlyer", own, [100.0, 100.0, 80.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, flyer);
        ai_attack_position(
            list,
            ctx,
            flyer,
            module,
            [400.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if ai_state(list, flyer).path.is_some() {
                break;
            }
        }
        let path = ai_state(list, flyer)
            .path
            .as_ref()
            .expect("the airborne straight path");
        let last = path.nodes[path.last().expect("a node")].position;
        // The approach target is 400 - 87.75 = 312.25; adjustTargetDestination
        // spirals over cell corners (the box's clamped radius is one cell
        // across, so it sits on corners). Cell 31 at (310.5, 100.5) is too
        // close to the target for the goal's quarter-cell minimum, 2.5, so
        // the first accepted cell is 32 at (320.5, 100.5): 8.27 away, 2.61
        // past the box's sqrt(32)-radius bounds.
        assert!((last[0] - 320.5).abs() < 0.001, "last x: {last:?}");
        assert!((last[1] - 100.5).abs() < 0.001, "last y: {last:?}");
        assert!((last[2] - 0.0).abs() < 0.001, "last z: {last:?}");
    });
}

#[test]
fn an_attack_that_ends_on_entry_still_takes_the_shot_limit() {
    with_game(|list, ctx, own, _theirs| {
        let source = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let module = ai_module(list, source);
        ai_attack_position(
            list,
            ctx,
            source,
            module,
            [300.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(weapon(list, source).max_shot_count, 60);

        // Leave a stale limit, then end the next attack on entering it.
        list.objects[source].weapon_set.weapons[0]
            .as_mut()
            .expect("a loaded weapon")
            .max_shot_count = 99;
        list.objects[source].status |= status_bit("UNDER_CONSTRUCTION");
        ai_attack_position(
            list,
            ctx,
            source,
            module,
            [300.0, 100.0, 0.0],
            7,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(
            weapon(list, source).max_shot_count,
            7,
            "privateAttackPosition sets the limit even when the entry ended"
        );
    });
}

/// `AttackStateMachine::initDefaultState` starts in `AIM_AT_TARGET`: a
/// ground unit ordered to fire at a position already in range aims at once
/// and asks the pathfinder for nothing; one out of range moves on to the
/// approach and queues an attack path.
#[test]
fn a_position_attack_in_range_aims_without_a_path() {
    with_game(|list, ctx, own, _theirs| {
        let near = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let far = spawn(list, ctx, b"Shooter", own, [100.0, 300.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, near);
        ai_attack_position(
            list,
            ctx,
            near,
            module,
            [150.0, 100.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(attack_state(list, near).stage, AttackStage::Aim);
        assert!(!ai_state(list, near).waiting_for_path);

        let module = ai_module(list, far);
        ai_attack_position(
            list,
            ctx,
            far,
            module,
            [400.0, 300.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(attack_state(list, far).stage, AttackStage::Approach);
        assert!(ai_state(list, far).waiting_for_path);
    });
}

/// `friend_checkForTransitions` shares one depth counter across every
/// state machine and fails a check entered at 20. An attack set from
/// inside 19 checks already in progress (another machine's transitions)
/// has none left, so it fails out rather than aiming; from none it aims.
#[test]
fn an_attack_set_inside_other_transitions_has_fewer_checks() {
    with_game(|list, ctx, own, _theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        list.transition_depth = 19;
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [150.0, 100.0, 0.0],
            60,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(list.transition_depth, 19, "the depth unwinds");
        let state = &machine(list, shooter).state;
        assert!(
            !matches!(state, AiStateId::Attack(_)),
            "no check is left to aim: {state:?}"
        );
    });
}
