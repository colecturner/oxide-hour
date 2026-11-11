//! `DeployStyleAIUpdate::update` measures an attack on a position against the
//! machine's goal position (`AIUpdateInterface::getCurrentVictimPos`), so a
//! deploy-style unit unpacks for a position attack in range just as it does
//! for a victim object. An attack on an object keeps its victim path.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::attack::ai_attack_object_with_max_shots;
use iron_dunes_logic::ai::chase::ai_attack_position;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, DeployStage, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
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
  End
  Locomotor = SET_NORMAL Stride
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Rookie
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100000.0
    InitialHealth = 100000.0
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Option<usize>, Option<usize>),
{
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
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team;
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
    f(&mut list, &mut ctx, own, theirs);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn stage(list: &ObjectList, unit: usize) -> DeployStage {
    let module = pathfind::ai_module(list, unit).expect("an AI module");
    match &list.objects[unit].modules[module].state {
        ModuleState::Ai(state) => state.deploy_stage,
        _ => unreachable!("an AI module"),
    }
}

fn is_deployed(list: &ObjectList, unit: usize) -> bool {
    list.objects[unit].status & status_bit("DEPLOYED") != 0
}

fn settle(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// Runs until the unit is ready to attack, returning whether it passed
/// through `Deploy`.
fn deploy_steps(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    unit: usize,
    frames: usize,
) -> (bool, bool) {
    let mut saw_deploy = false;
    for _ in 0..frames {
        step(list, ctx);
        match stage(list, unit) {
            DeployStage::Deploy => saw_deploy = true,
            DeployStage::ReadyToAttack => return (saw_deploy, true),
            _ => {}
        }
    }
    (saw_deploy, false)
}

#[test]
fn a_position_attack_in_range_deploys_the_unit() {
    with_game(|list, ctx, own, _theirs| {
        let unit = spawn(list, ctx, b"Rocketeer", own, [100.0, 200.0, 0.0]);
        settle(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_attack_position(
            list,
            ctx,
            unit,
            module,
            [150.0, 200.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        assert_eq!(stage(list, unit), DeployStage::ReadyToMove);
        let (saw_deploy, ready) = deploy_steps(list, ctx, unit, 150);
        assert!(saw_deploy, "the in-range position attack runs Deploy");
        assert!(ready, "the unit reaches ReadyToAttack within 150 frames");
        assert_eq!(stage(list, unit), DeployStage::ReadyToAttack);
        assert!(is_deployed(list, unit), "the unit is deployed");
    });
}

#[test]
fn a_position_attack_out_of_range_keeps_the_unit_packed_until_reordered() {
    with_game(|list, ctx, own, _theirs| {
        let unit = spawn(list, ctx, b"Rocketeer", own, [100.0, 200.0, 0.0]);
        settle(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_attack_position(
            list,
            ctx,
            unit,
            module,
            [500.0, 200.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..60 {
            step(list, ctx);
        }
        assert_eq!(
            stage(list, unit),
            DeployStage::ReadyToMove,
            "400 away is outside the 100 range"
        );
        assert!(!is_deployed(list, unit), "the unit stays packed");
        // Re-evaluated each update against the new goal position: now in
        // range, it deploys even though the command was given earlier.
        ai_attack_position(
            list,
            ctx,
            unit,
            module,
            [150.0, 200.0, 0.0],
            60,
            CommandSource::Script,
        )
        .unwrap();
        let (saw_deploy, ready) = deploy_steps(list, ctx, unit, 300);
        assert!(saw_deploy, "the reordered position attack runs Deploy");
        assert!(ready, "the unit reaches ReadyToAttack");
        assert_eq!(stage(list, unit), DeployStage::ReadyToAttack);
        assert!(is_deployed(list, unit), "the unit is deployed");
    });
}

#[test]
fn a_destroyed_victim_with_a_stale_id_does_not_deploy_the_unit() {
    with_game(|list, ctx, own, theirs| {
        let unit = spawn(list, ctx, b"Rocketeer", own, [100.0, 200.0, 0.0]);
        let victim = spawn(list, ctx, b"Rookie", theirs, [600.0, 200.0, 0.0]);
        settle(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        // A move gives the machine a goal position near the unit's approach;
        // the attack order leaves that goal in place.
        let goal = [400.0, 200.0, 0.0];
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Script).unwrap();
        ai_attack_object_with_max_shots(
            list,
            ctx,
            unit,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        // Approach until the old move goal is in range while the victim is
        // still well outside it; the unit has not deployed.
        let mut near_goal = false;
        for _ in 0..300 {
            step(list, ctx);
            let at = list.objects[unit].position;
            let to_goal = [at[0] - goal[0], at[1] - goal[1]];
            let to_victim = [
                at[0] - list.objects[victim].position[0],
                at[1] - list.objects[victim].position[1],
            ];
            if to_goal[0] * to_goal[0] + to_goal[1] * to_goal[1] <= 80.0 * 80.0
                && to_victim[0] * to_victim[0] + to_victim[1] * to_victim[1] > 150.0 * 150.0
            {
                near_goal = true;
                break;
            }
        }
        assert!(near_goal, "the unit approaches past the old move goal");
        assert_eq!(stage(list, unit), DeployStage::ReadyToMove);
        assert!(!is_deployed(list, unit), "the unit is still packed");
        // The victim leaves the lookup, but the attack state keeps its id
        // until its next update, as `m_currentVictimID` does.
        destroy_object(list, ctx, victim).unwrap();
        process_destroy_list(list, ctx).unwrap();
        for _ in 0..150 {
            step(list, ctx);
        }
        assert_eq!(
            stage(list, unit),
            DeployStage::ReadyToMove,
            "a stale victim id is not an attack on a position"
        );
        assert!(!is_deployed(list, unit), "the unit stays packed");
    });
}

#[test]
fn an_object_attack_still_deploys_the_unit() {
    with_game(|list, ctx, own, theirs| {
        let unit = spawn(list, ctx, b"Rocketeer", own, [100.0, 200.0, 0.0]);
        let victim = spawn(list, ctx, b"Rookie", theirs, [150.0, 200.0, 0.0]);
        settle(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_attack_object_with_max_shots(
            list,
            ctx,
            unit,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        let (saw_deploy, ready) = deploy_steps(list, ctx, unit, 150);
        assert!(saw_deploy, "the object attack runs Deploy");
        assert!(ready, "the unit reaches ReadyToAttack within 150 frames");
        assert_eq!(stage(list, unit), DeployStage::ReadyToAttack);
        assert!(is_deployed(list, unit), "the unit is deployed");
    });
}

/// `AIBusyState::update` always continues (`ea-AIStateMachine.h:350`), and
/// `AIUpdateInterface::update` handles death only after the machine has
/// updated (`ea-AIUpdate.cpp:1108-1117`). So a deploy-style unit killed
/// while it unpacks stays busy that frame, and its attack does not run:
/// in `15-07-24` a sentry drone dying while it unpacked did not ask for an
/// attack path to its moved victim.
#[test]
fn a_unit_dying_while_it_unpacks_stays_busy() {
    with_game(|list, ctx, own, theirs| {
        let unit = spawn(list, ctx, b"Rocketeer", own, [100.0, 200.0, 0.0]);
        let victim = spawn(list, ctx, b"Rookie", theirs, [150.0, 200.0, 0.0]);
        settle(list, ctx);
        let module = pathfind::ai_module(list, unit).expect("an AI module");
        ai_attack_object_with_max_shots(
            list,
            ctx,
            unit,
            module,
            victim,
            i32::MAX,
            CommandSource::Script,
        )
        .unwrap();
        for _ in 0..20 {
            step(list, ctx);
            if stage(list, unit) == DeployStage::Deploy {
                break;
            }
        }
        assert_eq!(stage(list, unit), DeployStage::Deploy);
        // Effectively dead before its own update; the AI's dead state is
        // left out so that only the busy state's update is seen.
        list.objects[unit].effectively_dead = true;
        step(list, ctx);
        let ModuleState::Ai(ai) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        let machine = ai.machine.as_ref().expect("a machine");
        assert!(
            machine.temporary.as_ref().is_some_and(|t| t.busy),
            "the dead unit's busy state continues in place of its attack"
        );
    });
}
