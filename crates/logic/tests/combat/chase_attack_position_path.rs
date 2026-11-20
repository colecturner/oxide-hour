//! A ranged attack on a fixed position through the real pathfinder queue
//! (`AIUpdateInterface::computeAttackPath` with `findAttackPath(obj, NULL,
//! victimPos)`), and the approach-to-aim/fire handoff through the ordinary
//! update dispatch.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::attack::ai_attack_object_with_max_shots;
use oxide_hour_logic::ai::chase::{ai_attack_position, is_goal_pos_within_attack_range};
use oxide_hour_logic::ai::guard::ai_guard_retaliate;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, AttackStage, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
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
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Shooter
  KindOf = VEHICLE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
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
Object Tower
  KindOf = STRUCTURE IMMOBILE
  VisionRange = 200
  Behavior = AIUpdateInterface ModuleTag_AI
  End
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
Object Victim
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
    data.ai_data.guard_chase_unit_frames = 300;
    data.ai_data.guard_outer_modifier_human = 1.0;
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
    oxide_hour_logic::object::set_position(list, ctx, object, pos).unwrap();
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
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn machine(list: &ObjectList, object: usize) -> &oxide_hour_logic::module::AiMachine {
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

fn weapon(list: &ObjectList, object: usize) -> &oxide_hour_logic::weapon::Weapon {
    list.objects[object].weapon_set.weapons[0]
        .as_ref()
        .expect("a loaded weapon")
}

#[test]
fn an_out_of_range_position_attack_paths_then_aims_and_fires() {
    with_game(|list, ctx, own, _theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        let position = [300.0, 100.0, 0.0];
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
        // The real queue computes the victimless attack path: no Unsupported.
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if ai_state(list, shooter).path.is_some() {
                break;
            }
        }
        let last = {
            let path = ai_state(list, shooter)
                .path
                .as_ref()
                .expect("a firing-position path");
            path.nodes[path.last().expect("a node")].position
        };
        // `isGoalPosWithinAttackRange` with no victim: the goal's distance
        // to the position, shrunk by the unit's bounding circle, within
        // AttackRange - PATHFIND_CELL_SIZE_F/4. A box 4 by 4 has radius
        // sqrt(32).
        let radius = (4.0f32 * 4.0 + 4.0 * 4.0).sqrt();
        let shrunken = distance(last, position) - radius;
        assert!(
            shrunken <= 100.0 - 2.5 + 0.001,
            "the path's last node is a firing position: {shrunken}"
        );
        assert!(
            shrunken >= 0.0,
            "the goal is not inside the minimum range: {shrunken}"
        );
        // Then the approach moves the unit into range, aims at the position
        // and fires with no victim object.
        let mut fired = false;
        for _ in 0..400 {
            update_objects(list, ctx).unwrap();
            if weapon(list, shooter).last_fire_frame > 0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the position attack never fired");
        assert_eq!(ai_state(list, shooter).current_victim, INVALID_ID);
        assert_eq!(machine(list, shooter).goal_object, INVALID_ID);
        assert!(matches!(machine(list, shooter).state, AiStateId::Attack(_)));
        assert_eq!(attack_stage(list, shooter), AttackStage::Aim);
    });
}

#[test]
fn an_in_range_position_attack_has_no_path_and_fires_at_once() {
    with_game(|list, ctx, own, _theirs| {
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
        update_objects(list, ctx).unwrap();
        assert!(
            ai_state(list, shooter).path.is_none(),
            "a position already in range needs no path"
        );
        let mut fired = false;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if weapon(list, shooter).last_fire_frame > 0 {
                fired = true;
                break;
            }
        }
        assert!(fired, "the in-range position attack never fired");
        assert!(ai_state(list, shooter).path.is_none());
        assert_eq!(ai_state(list, shooter).current_victim, INVALID_ID);
        assert_eq!(attack_stage(list, shooter), AttackStage::Aim);
    });
}

#[test]
fn an_immobile_units_position_attack_still_ends_idle() {
    with_game(|list, ctx, own, _theirs| {
        let tower = spawn(list, ctx, b"Tower", own, [100.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, tower);
        ai_attack_position(
            list,
            ctx,
            tower,
            module,
            [300.0, 100.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(machine(list, tower).state, AiStateId::Idle));
        update_objects(list, ctx).unwrap();
        assert!(matches!(machine(list, tower).state, AiStateId::Idle));
        assert!(ai_state(list, tower).path.is_none());
    });
}

#[test]
fn a_victim_attack_still_uses_the_victim_path() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [300.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        ai_attack_object_with_max_shots(
            list,
            ctx,
            shooter,
            module,
            victim,
            60,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..5 {
            update_objects(list, ctx).unwrap();
            if ai_state(list, shooter).path.is_some() {
                break;
            }
        }
        let victim_id = list.objects[victim].id;
        assert_eq!(ai_state(list, shooter).requested_victim, victim_id);
        let last = {
            let path = ai_state(list, shooter)
                .path
                .as_ref()
                .expect("a victim attack path");
            path.nodes[path.last().expect("a node")].position
        };
        let gun_key = ctx.weapons.find(b"Gun", ctx.name_keys).expect("Gun");
        let gun = ctx.weapons.get(gun_key).expect("Gun's template");
        assert!(
            is_goal_pos_within_attack_range(list, ctx, shooter, last, victim, gun).unwrap(),
            "the victim form's range check accepts the path's last node"
        );
        assert!(
            distance(last, list.objects[shooter].position) > 0.0,
            "the victim attack path moved off the start"
        );
    });
}
#[test]
fn a_human_ai_source_guard_retaliate_chases_its_aggressor() {
    with_game(|list, ctx, own, theirs| {
        let shooter = spawn(list, ctx, b"Shooter", own, [100.0, 100.0, 0.0]);
        let victim = spawn(list, ctx, b"Victim", theirs, [300.0, 100.0, 0.0]);
        pathfind::new_map(list, ctx);
        partition::update(list, ctx).unwrap();
        let module = ai_module(list, shooter);
        let victim_id = list.objects[victim].id;
        let position = list.objects[shooter].position;
        ai_guard_retaliate(
            list,
            ctx,
            shooter,
            module,
            victim_id,
            position,
            CommandSource::Ai,
        )
        .unwrap();

        let AiStateId::Guard(guard) = &machine(list, shooter).state else {
            panic!("the shooter did not enter guard");
        };
        assert!(guard.retaliate, "the retaliate guard flag is set");
        let attack = guard
            .attack
            .as_ref()
            .expect("retaliating against a human-owned unit ignores the AI source and chases");
        assert!(
            matches!(attack.stage, AttackStage::Pursue | AttackStage::Approach),
            "the retaliate guard chases instead of bailing out: {:?}",
            attack.stage
        );
    });
}
