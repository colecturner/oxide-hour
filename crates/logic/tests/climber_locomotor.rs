// `Locomotor::moveTowardsPositionClimb` and the `LOCO_CLIMBER` arm: a
// climbing locomotor sets CLIMBING when its goal is more than a cell
// above or below it, backs down a drop, and hands the unit back to its
// ground locomotor once it reaches clear ground.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::locomotor::{CLIMBING, MOVING_BACKWARDS};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const WIDTH: i32 = 71;
const HEIGHT: i32 = 71;
const FLIP_WIDTH: i32 = 9;
const HIGH_RAW: u8 = 80;
const LOW_RAW: u8 = 16;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor CliffClimber
  MinSpeed = 0
  Surfaces = CLIFF
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 1080
  Acceleration = 20
  Braking = 20
  StickToGround = Yes
  Appearance = CLIMBER
End
Locomotor GroundLegs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 1080
  Acceleration = 20
  Braking = 20
  StickToGround = Yes
  Appearance = TWO_LEGS
End
Object Climber
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL CliffClimber GroundLegs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A map high on the left and low on the right, with the height-map cell
/// at the step marked as a cliff. Its ground rises from 10 to 50 over
/// world x 190..200; pathfinder cliffs cover cells 18..20.
fn height_map() -> WorldHeightMap {
    let mut heights = vec![LOW_RAW; (WIDTH * HEIGHT) as usize];
    for y in 0..HEIGHT {
        for x in 0..20 {
            heights[(y * WIDTH + x) as usize] = HIGH_RAW;
        }
    }
    let mut cliff = vec![0u8; (FLIP_WIDTH * HEIGHT) as usize];
    let x = 19;
    for y in 0..HEIGHT {
        let at = (y * FLIP_WIDTH + (x >> 3)) as usize;
        cliff[at] |= 1 << (x & 7);
    }
    WorldHeightMap {
        width: WIDTH,
        height: HEIGHT,
        data: heights,
        boundaries: vec![(WIDTH - 1, HEIGHT - 1)],
        flip_state_width: FLIP_WIDTH,
        cell_cliff_state: cliff,
        ..WorldHeightMap::default()
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    let height_map = height_map();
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, pos: [f32; 3]) -> usize {
    let template = ctx.things.find_index(b"Climber").expect("a Climber");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    partition::update(list, ctx).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn current_flags(list: &ObjectList, object: usize) -> u32 {
    let state = ai_state(list, object);
    let current = state.current_locomotor.expect("a current locomotor");
    state.locomotor_set.locomotors[current].flags
}

fn current_name(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<u8> {
    let state = ai_state(list, object);
    let current = state.current_locomotor.expect("a current locomotor");
    let key = state.locomotor_set.locomotors[current].template;
    ctx.locomotors.templates[&key].name.clone()
}

fn set_current_flags(list: &mut ObjectList, object: usize, flags: u32) {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    let current = state.current_locomotor.expect("a current locomotor");
    state.locomotor_set.locomotors[current].flags |= flags;
}

/// Two idle frames let `chooseGoodLocomotorFromCurrentSet` pick the
/// locomotor for the cell the object stands on.
fn settle(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn command(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, goal: [f32; 3]) {
    let module = ai_module(list, object);
    ai_move_to_position(list, ctx, object, module, goal, CommandSource::Script).unwrap();
}

#[test]
fn a_steep_goal_sets_climbing_and_advances() {
    with_game(|list, ctx| {
        let ground = ctx.terrain.expect("terrain");
        let object = spawn(
            list,
            ctx,
            [205.0, 200.0, ground.ground_height(205.0, 200.0)],
        );
        settle(list, ctx);
        assert_eq!(current_name(list, ctx, object), b"CliffClimber");
        command(
            list,
            ctx,
            object,
            [105.0, 205.0, ground.ground_height(105.0, 205.0)],
        );
        let start = list.objects[object].position;
        let mut climbing = false;
        for _ in 0..40 {
            update_objects(list, ctx).expect("a climbing locomotor does not abort the frame");
            if current_flags(list, object) & CLIMBING != 0 {
                climbing = true;
                break;
            }
        }
        assert!(climbing, "a goal 40 units uphill sets CLIMBING");
        // The force set this frame is integrated by the next physics update,
        // after it has turned to within 45 degrees of the goal.
        for _ in 0..12 {
            update_objects(list, ctx).expect("a climbing locomotor does not abort the frame");
        }
        assert!(
            list.objects[object].position[0] < start[0],
            "the climb advances toward the uphill goal"
        );
    });
}

#[test]
fn a_level_goal_clears_climbing_and_moving_backwards() {
    with_game(|list, ctx| {
        let ground = ctx.terrain.expect("terrain");
        let object = spawn(
            list,
            ctx,
            [205.0, 200.0, ground.ground_height(205.0, 200.0)],
        );
        settle(list, ctx);
        assert_eq!(current_name(list, ctx, object), b"CliffClimber");
        // As if the previous frame were still climbing down the slope.
        set_current_flags(list, object, CLIMBING | MOVING_BACKWARDS);
        // A level goal along the low ground, far enough away that the move
        // does not arrive before running the locomotor.
        command(
            list,
            ctx,
            object,
            [305.0, 205.0, ground.ground_height(305.0, 205.0)],
        );
        let mut cleared = false;
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            let flags = current_flags(list, object);
            if current_name(list, ctx, object) == b"CliffClimber"
                && flags & (CLIMBING | MOVING_BACKWARDS) == 0
            {
                cleared = true;
                break;
            }
        }
        assert!(cleared, "a level goal clears CLIMBING and MOVING_BACKWARDS");
    });
}

#[test]
fn a_descending_goal_backs_with_the_reversed_angle() {
    with_game(|list, ctx| {
        let ground = ctx.terrain.expect("terrain");
        let object = spawn(
            list,
            ctx,
            [195.0, 200.0, ground.ground_height(195.0, 200.0)],
        );
        settle(list, ctx);
        assert_eq!(current_name(list, ctx, object), b"CliffClimber");
        let start = list.objects[object].position;
        assert_eq!(list.objects[object].orientation, 0.0);
        command(
            list,
            ctx,
            object,
            [400.0, 205.0, ground.ground_height(400.0, 205.0)],
        );
        let mut backwards = false;
        for _ in 0..30 {
            update_objects(list, ctx).unwrap();
            if current_flags(list, object) & MOVING_BACKWARDS != 0 {
                backwards = true;
            }
        }
        assert!(backwards, "the drop ahead is backed down");
        let o = &list.objects[object];
        // The desired angle is flipped by PI: the goal is to the right,
        // the unit faces left. Its motive force still carries it right,
        // so it moves against its facing.
        assert!(
            o.orientation.cos() < -0.9,
            "the reversed desired angle turns the unit away from the goal"
        );
        assert!(
            o.position[0] > start[0],
            "the inverted speed delta and force push the backing unit toward the goal"
        );
        let physics = o
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Physics(p) => Some(p),
                _ => None,
            })
            .expect("physics");
        assert!(
            physics.vel[0] * o.orientation.cos() + physics.vel[1] * o.orientation.sin() < 0.0,
            "the unit moves backwards along its facing"
        );
    });
}

#[test]
fn reaching_clear_ground_reselects_the_ground_locomotor() {
    with_game(|list, ctx| {
        let ground = ctx.terrain.expect("terrain");
        let object = spawn(
            list,
            ctx,
            [195.0, 200.0, ground.ground_height(195.0, 200.0)],
        );
        settle(list, ctx);
        assert_eq!(current_name(list, ctx, object), b"CliffClimber");
        command(
            list,
            ctx,
            object,
            [55.0, 205.0, ground.ground_height(55.0, 205.0)],
        );
        let mut reached_ground = false;
        let mut climbed = false;
        for _ in 0..1200 {
            update_objects(list, ctx).unwrap();
            climbed |= current_flags(list, object) & CLIMBING != 0;
            if current_name(list, ctx, object) == b"GroundLegs" {
                reached_ground = true;
                break;
            }
        }
        assert!(
            climbed,
            "the cliff cell climbs before reaching clear ground"
        );
        assert!(reached_ground, "clear ground reselects the legs locomotor");
        assert_eq!(current_flags(list, object) & CLIMBING, 0);
        // The climb ends level, so the climber's own flag is clear too,
        // not merely hidden behind the reselected ground locomotor.
        let state = ai_state(list, object);
        let climber = state
            .locomotor_set
            .locomotors
            .iter()
            .find(|l| ctx.locomotors.templates[&l.template].name == b"CliffClimber")
            .expect("the climbing locomotor");
        assert_eq!(climber.flags & CLIMBING, 0);
        let before = list.objects[object].position;
        update_objects(list, ctx).unwrap();
        assert!(
            list.objects[object].position[0] < before[0],
            "the ground locomotor keeps moving toward the goal"
        );
    });
}
