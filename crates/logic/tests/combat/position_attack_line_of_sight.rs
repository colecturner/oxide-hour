//! A ranged attack on a fixed position whose view check has no victim
//! object: `Pathfinder::isAttackViewBlockedByObstacle(source,
//! *source->getPosition(), NULL, m_goalPosition)` in
//! `AIAttackApproachTargetState::updateInternal` and
//! `AIUpdateInterface::computeAttackPath`, both gated by
//! `isDoingGroundMovement` (AIStates.cpp/AIUpdate.cpp).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind::{self, CellType, PATHFIND_CELL_SIZE_F};
use iron_dunes_logic::physics::is_doing_ground_movement;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

/// The original's `PATHFIND_CELL_SIZE_F`, for the cells a ground attacker
/// checks (skipCount = 0; an off-ground one skips 3).
const CELL: f32 = PATHFIND_CELL_SIZE_F;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  AttackUsesLineOfSight = Yes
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
Locomotor Wings
  Surfaces = AIR
  Speed = 60
  MinSpeed = 30
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = WINGS
End
Weapon Gun
  AttackRange = 350.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Shooter
  KindOf = VEHICLE ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 400
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object Flyer
  KindOf = VEHICLE ATTACK_NEEDS_LINE_OF_SIGHT
  VisionRange = 400
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wings
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = BOX
  GeometryMajorRadius = 4
  GeometryMinorRadius = 4
  GeometryHeight = 8
End
Object TallBlocker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000.0
    InitialHealth = 1000.0
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 30
  GeometryHeight = 60
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    assert_eq!(CELL, 10.0, "the original's pathfinder cell size");
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    assert!(
        data.ai_data.attack_uses_line_of_sight,
        "the test INI turns attack line-of-sight on"
    );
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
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
    f(&mut list, &mut ctx, own);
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

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn machine(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiMachine {
    ai_state(list, object).machine.as_ref().expect("a machine")
}

fn attack_stage(list: &ObjectList, object: usize) -> AttackStage {
    match &machine(list, object).state {
        AiStateId::Attack(state) => state.stage,
        other => panic!("not an attack: {other:?}"),
    }
}

fn fires_any(list: &ObjectList, object: usize) -> bool {
    list.objects[object]
        .weapon_set
        .weapons
        .iter()
        .flatten()
        .any(|weapon| weapon.last_fire_frame > 0)
}

/// The blocker's footprint is on the line: a 60 by 60 BOX at (250, 300)
/// covers pathfinder cells 24..26 by 27..33, so the ground line from the
/// shooter's cell (10, 30) to the position's cell (40, 30) is blocked.
fn assert_blocker_marks_the_line(list: &ObjectList, blocker: usize) {
    let id = list.objects[blocker].id;
    let cell = list
        .pathfinder
        .cell(25, 30)
        .expect("the blocker's cell is on the map");
    assert_eq!(cell.kind, CellType::Obstacle);
    assert_eq!(cell.info.expect("an obstacle info").obstacle, id);
    let around = list
        .pathfinder
        .cell(25, 27)
        .expect("the blocker's edge is on the map");
    assert_eq!(around.kind, CellType::Obstacle);
}

#[test]
fn an_in_range_position_behind_a_structure_approaches_without_unsupported() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [10.0 * CELL, 30.0 * CELL, 0.0]);
        let blocker = spawn(
            list,
            ctx,
            b"TallBlocker",
            own,
            [25.0 * CELL, 30.0 * CELL, 0.0],
        );
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        assert_blocker_marks_the_line(list, blocker);
        assert!(
            is_doing_ground_movement(list, ctx, shooter, ai_state(list, shooter)).unwrap(),
            "the shooter's ground locomotor takes the position view check"
        );
        // [400, 300] is 300 away, inside the 350 range, and the structure
        // blocks the view from the shooter's cell (10, 30).
        let module = ai_module(list, shooter);
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [40.0 * CELL, 30.0 * CELL, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(attack_stage(list, shooter), AttackStage::Approach);
        // The original's position form checks the same view as its victim
        // form: with no sight the approach keeps a path around the blocker
        // instead of stopping the frame with Unsupported.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
        }
        assert!(
            matches!(machine(list, shooter).state, AiStateId::Attack(_)),
            "the blocked position attack left the attack machine"
        );
        assert_eq!(
            attack_stage(list, shooter),
            AttackStage::Approach,
            "the blocked position attack should still be approaching"
        );
        assert!(
            ai_state(list, shooter).path.is_some(),
            "the search found a firing position around the blocker"
        );
        assert!(!fires_any(list, shooter), "no shot through the structure");
    });
}

#[test]
fn a_clear_position_in_range_reaches_aim_and_fires() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [20.0 * CELL, 30.0 * CELL, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [40.0 * CELL, 30.0 * CELL, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        let mut aimed_or_fired = attack_stage(list, shooter) == AttackStage::Aim;
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
            if attack_stage(list, shooter) == AttackStage::Aim || fires_any(list, shooter) {
                aimed_or_fired = true;
                break;
            }
        }
        assert!(
            aimed_or_fired,
            "an unblocked position attack in range should aim or fire"
        );
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
    });
}

#[test]
fn a_non_ground_attacker_does_not_check_the_position_view() {
    with_game(|list, ctx, own| {
        let flyer = spawn(list, ctx, b"Flyer", own, [10.0 * CELL, 30.0 * CELL, 0.0]);
        let blocker = spawn(
            list,
            ctx,
            b"TallBlocker",
            own,
            [25.0 * CELL, 30.0 * CELL, 0.0],
        );
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        assert_blocker_marks_the_line(list, blocker);
        let module = ai_module(list, flyer);
        assert!(
            !is_doing_ground_movement(list, ctx, flyer, ai_state(list, flyer)).unwrap(),
            "the flyer is not doing ground movement"
        );
        ai_attack_position(
            list,
            ctx,
            flyer,
            module,
            [40.0 * CELL, 30.0 * CELL, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        // `AIAttackApproachTargetState::updateInternal` only asks the
        // pathfinder while `isDoingGroundMovement()`: the same blocker does
        // not hold this attacker in the approach.
        let mut aimed_or_fired = attack_stage(list, flyer) == AttackStage::Aim;
        for _ in 0..20 {
            update_objects(list, ctx).unwrap();
            if attack_stage(list, flyer) == AttackStage::Aim || fires_any(list, flyer) {
                aimed_or_fired = true;
                break;
            }
        }
        assert!(
            aimed_or_fired,
            "a non-ground attacker ignores the position view check"
        );
        assert!(matches!(machine(list, flyer).state, AiStateId::Attack(_)));
    });
}

/// `AIUpdateInterface::computeAttackPath` with no victim object checks the
/// view of the position it was asked to attack (`*victimPos`,
/// `reference/community-AIUpdate.cpp:1851-1858`), not the machine's goal
/// position. A queued attack path whose victim has since died is such a
/// call, and the unit's machine may be hunting another goal by then. In
/// MD_ShellMap a ranger's attack path for a dead combat bike was in range
/// and in view, so retail destroyed its path and went back to approaching
/// its new victim. The port looked at the machine's goal position, judged
/// the view blocked and searched a path, so the ranger set off a frame
/// early (25490).
#[test]
fn a_position_attack_path_checks_the_view_of_its_own_position() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [10.0 * CELL, 30.0 * CELL, 0.0]);
        let blocker = spawn(
            list,
            ctx,
            b"TallBlocker",
            own,
            [25.0 * CELL, 30.0 * CELL, 0.0],
        );
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        assert_blocker_marks_the_line(list, blocker);
        // The requested position is 200 away along a clear line; the
        // machine's goal is behind the blocker.
        let clear = [10.0 * CELL, 50.0 * CELL, 0.0];
        let module = ai_module(list, shooter);
        match &mut list.objects[shooter].modules[module].state {
            ModuleState::Ai(ai) => {
                ai.machine.as_mut().expect("a machine").goal_position =
                    [40.0 * CELL, 30.0 * CELL, 0.0];
                ai.waiting_for_path = true;
                ai.is_attack_path = true;
                ai.requested_victim = iron_dunes_logic::object::INVALID_ID;
                ai.requested_destination = clear;
            }
            _ => unreachable!("an AI module"),
        }
        let shooter_id = list.objects[shooter].id;
        list.pathfinder.queue.push(shooter_id);
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();

        let ai = ai_state(list, shooter);
        assert!(
            ai.path.is_none(),
            "a position in range and in view needs no path: {:?}",
            ai.path.as_ref().map(|p| p.nodes.len())
        );
        assert!(ai.is_attack_path, "computeAttackPath answered TRUE");
    });
}
