//! An attack move's attack keeps its victim on the attack move's own
//! sub-machine (`AIAttackMoveToState::update`'s
//! `m_attackMoveMachine->setGoalObject`, `reference/checkouts/ea/GeneralsMD/
//! Code/GameEngine/Source/GameLogic/AI/AIStates.cpp:3641-3646`), and
//! `privateAttackMoveToPosition` clears the AI machine's own goal
//! (`Object/Update/AIUpdate.cpp:3593`). So `AIUpdateInterface::getGoalObject`
//! names no victim and `TurretAIAimTurretState::update`'s `isPrimaryEnemy` is
//! false (`AI/TurretAI.cpp:997-1020`): the turret the pursue state hands the
//! victim does not turn while no weapon is in range of it.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_attack_move_to_position;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Treads
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 10
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TREADS
End
Weapon TankGun
  AttackRange = 50.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 1000
End
Object Tank
  KindOf = VEHICLE SELECTABLE
  VisionRange = 300
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    Turret
      TurretTurnRate = 100
      ControlledWeaponSlots = PRIMARY
    End
    AutoAcquireEnemiesWhenIdle = Yes
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  WeaponSet
    Conditions = None
    Weapon = PRIMARY TankGun
  End
  Locomotor = SET_NORMAL Treads
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Target
  KindOf = VEHICLE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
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
    data.ai_data.guard_outer_modifier_ai = 1.0;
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

/// A 41x41 flat map with its pathfinder and partition ready; the closure is
/// handed the human's and the computer's player.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let find = |kind| {
        players
            .players
            .iter()
            .position(|p| p.player_type == kind)
            .expect("a player")
    };
    let (human, computer) = (find(PlayerType::Human), find(PlayerType::Computer));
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

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn distance_2d(list: &ObjectList, a: usize, b: usize) -> f32 {
    let (p, q) = (list.objects[a].position, list.objects[b].position);
    ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt()
}

/// A computer tank attack-moving past an enemy well out of its gun's range
/// attacks it through the attack move's machine; its turret has the victim
/// but holds still until the gun is in range, and only then turns to it.
#[test]
fn an_attack_moves_turret_waits_for_range_before_turning() {
    with_game(|list, ctx, human, computer| {
        for (a, b) in [(human, computer), (computer, human)] {
            ctx.players.players[a]
                .relations
                .insert(b, Relationship::Enemies);
        }
        let tank = spawn(list, ctx, b"Tank", team(ctx, computer), [100.0, 100.0, 0.0]);
        let target = spawn(list, ctx, b"Target", team(ctx, human), [200.0, 160.0, 0.0]);
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, tank).expect("an AI module");
        ai_attack_move_to_position(
            list,
            ctx,
            tank,
            module,
            [300.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        let target_id = list.objects[target].id;
        let mut attacked_out_of_range = 0;
        let mut turned_in_range = false;
        for _ in 0..1200 {
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
            let state = ai_state(list, tank);
            let machine = state.machine.as_ref().expect("a machine");
            let AiStateId::AttackMoveTo(attack_move) = &machine.state else {
                continue;
            };
            let Some(attack) = &attack_move.attack else {
                continue;
            };
            assert_eq!(attack.goal, target_id);
            let turret = state.turrets[0].as_ref().expect("a turret");
            // The gun's range is measured between bounding circles; stay
            // well clear of its edge.
            if distance_2d(list, tank, target) > 70.0 {
                attacked_out_of_range += 1;
                assert_eq!(
                    turret.angle, 0.0,
                    "the turret turned at frame {} with no weapon in range",
                    ctx.frame
                );
            } else if turret.angle != 0.0 {
                turned_in_range = true;
                break;
            }
        }
        assert!(
            attacked_out_of_range > 10,
            "the attack move never attacked the target out of range"
        );
        assert!(turned_in_range, "the turret never turned to the target");
    });
}
