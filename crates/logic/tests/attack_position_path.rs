//! A ranged attack on a fixed position: `Pathfinder::findAttackPath` with no
//! victim object (`Pathfinder::findAttackPath(obj, NULL, victimPos)`), and the
//! position aim/fire states the real attack update dispatches to
//! (`AIAttackAimAtTargetState`, `AIAttackFireWeaponState`).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, AttackStage, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::pathfind::search::find_attack_path_to_position;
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
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Weapon ShortGun
  AttackRange = 100.0
  MinimumAttackRange = 60.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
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
  GeometryHeight = 4
End
Object ShortShooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY ShortGun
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

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    (dx * dx + dy * dy).sqrt()
}

/// The weapon's key, found through the real INI-loaded store.
fn weapon_key(ctx: &mut NewObjectContext<'_>, name: &[u8]) -> iron_dunes_core::name_key::NameKey {
    ctx.weapons.find(name, ctx.name_keys).expect("a weapon")
}

#[test]
fn the_victimless_attack_search_finds_a_firing_position() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        list.pathfinder.logical_extent = [[0, 0], list.pathfinder.extent_hi];
        let position = [300.0, 100.0, 0.0];
        let surfaces = ai_state(list, shooter).locomotor_set.valid_surfaces;
        let from = list.objects[shooter].position;
        let gun_key = weapon_key(ctx, b"Gun");
        let gun = ctx.weapons.get(gun_key).expect("Gun's template");
        let path = find_attack_path_to_position(list, ctx, shooter, surfaces, from, position, gun)
            .unwrap()
            .expect("a firing position this side of the target");
        let first = path.nodes[path.first().expect("a node")].position;
        let last = path.nodes[path.last().expect("a node")].position;
        assert!(distance(first, from) < 0.01, "the path starts at the unit");
        assert!(
            distance(last, first) > 0.0,
            "the search moved off the start cell"
        );
        // `isGoalPosWithinAttackRange` with no victim: the goal's distance to
        // the position, shrunk by the unit's bounding circle, within
        // AttackRange - cell/4. A box 4 by 4 has radius sqrt(32).
        let radius = (4.0f32 * 4.0 + 4.0 * 4.0).sqrt();
        assert!(
            distance(last, position) <= 100.0 - 2.5 + radius,
            "the firing position is within the weapon's range: {}",
            distance(last, position)
        );
    });
}

#[test]
fn the_victimless_attack_search_takes_the_quick_step_when_already_in_range() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [250.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        list.pathfinder.logical_extent = [[0, 0], list.pathfinder.extent_hi];
        let position = [300.0, 100.0, 0.0];
        let surfaces = ai_state(list, shooter).locomotor_set.valid_surfaces;
        let from = list.objects[shooter].position;
        let gun_key = weapon_key(ctx, b"Gun");
        let gun = ctx.weapons.get(gun_key).expect("Gun's template");
        let path = find_attack_path_to_position(list, ctx, shooter, surfaces, from, position, gun)
            .unwrap()
            .expect("the quick check reaches the position");
        // The quick check moves a fraction of a cell at a time: a two-node
        // path at the first test point in range, not a full search.
        assert_eq!(path.nodes.len(), 2);
        let last = path.nodes[path.last().expect("a node")].position;
        assert!(distance(from, last) > 0.0);
        assert!(distance(last, position) < distance(from, position));
    });
}

#[test]
fn the_victimless_attack_search_minimum_is_get_minimum_attack_range_plus_a_quarter_cell() {
    with_game(|list, ctx, own| {
        // ShortGun's raw minimum is 60. `getMinimumAttackRange()` takes a
        // quarter cell off (57.5) and `isGoalPosWithinAttackRange` puts that
        // quarter back, so 60; only 2D ranges are used. The nearest
        // acceptable cell centre here sits at a shrunken distance of about
        // 60.85, in the 60..62.5 band that a raw minimum plus a quarter cell
        // would reject.
        let shooter = spawn(list, ctx, b"ShortShooter", own, [200.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        list.pathfinder.logical_extent = [[0, 0], list.pathfinder.extent_hi];
        let position = [257.0, 100.0, 0.0];
        let surfaces = ai_state(list, shooter).locomotor_set.valid_surfaces;
        let from = list.objects[shooter].position;
        let gun_key = weapon_key(ctx, b"ShortGun");
        let gun = ctx.weapons.get(gun_key).expect("ShortGun's template");
        let path = find_attack_path_to_position(list, ctx, shooter, surfaces, from, position, gun)
            .unwrap()
            .expect("a firing position between the ranges");
        let last = path.nodes[path.last().expect("a node")].position;
        // The unit's bounding circle is sqrt(32); the position has none.
        let radius = (4.0f32 * 4.0 + 4.0 * 4.0).sqrt();
        let actual = distance(last, position);
        let shrunken = actual - radius;
        let minimum = 60.0;
        assert!(
            shrunken >= minimum,
            "not inside the minimum range: {actual} (shrunken {shrunken})"
        );
        // This is the quarter-cell band that a raw minimum plus a quarter
        // cell (62.5) would wrongly reject: the minimum is the rationalized
        // one plus the oversize, not the raw one plus the oversize.
        assert!(
            shrunken < minimum + 2.5,
            "a cell inside the quarter-cell band was not accepted: {shrunken}"
        );
    });
}

#[test]
fn a_ranged_position_attack_in_range_aims_and_fires_through_the_update_dispatch() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [200.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        let position = [280.0, 100.0, 0.0];
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            position,
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        // The real per-frame dispatch walks the position attack: approach to
        // the aim state, then the fire state, which fires at the position.
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            let fired = list.objects[shooter].weapon_set.weapons[0]
                .as_ref()
                .is_some_and(|w| w.last_fire_frame > 0);
            if fired {
                break;
            }
        }
        let weapon = list.objects[shooter].weapon_set.weapons[0]
            .as_ref()
            .expect("a loaded weapon");
        assert!(
            weapon.last_fire_frame > 0,
            "the position attack fired without a victim object"
        );
        assert_eq!(ai_state(list, shooter).current_victim, INVALID_ID);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(attack_stage(list, shooter), AttackStage::Aim);
    });
}

#[test]
fn a_position_attack_whose_approach_finds_no_path_fails_even_in_range() {
    with_game(|list, ctx, own| {
        let shooter = spawn(list, ctx, b"Shooter", own, [200.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        ai_attack_position(
            list,
            ctx,
            shooter,
            module,
            [280.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        // The approach asked for an attack path and the pathfinder answered
        // with none (as for Golden's Aurora 9338 at 40705), while the
        // position is in the weapon's range. `AIInternalMoveToState::update`
        // fails a move waiting for a path that did not come, and
        // `APPROACH_TARGET` exits the sub-machine with failure
        // (`ea-AIStates.cpp:367-373`), so the attack ends and the unit
        // idles; it does not drop back into aim.
        let ModuleState::Ai(ai) = &mut list.objects[shooter].modules[module].state else {
            unreachable!("an AI module");
        };
        ai.waiting_for_path = false;
        ai.is_attack_path = true;
        ai.path = None;
        let AiStateId::Attack(attack) = &mut ai.machine.as_mut().expect("a machine").state else {
            unreachable!("an attack");
        };
        attack.stage = AttackStage::Approach;
        attack.approach_move.waiting_for_path = true;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if !matches!(machine(list, shooter).state, AiStateId::Attack(_)) {
                break;
            }
        }
        assert!(
            matches!(machine(list, shooter).state, AiStateId::Idle),
            "the failed approach ended the attack: {:?}",
            machine(list, shooter).state
        );
    });
}
