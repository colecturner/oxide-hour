//! A nested attack's owning machine keeps the victim it gave. When a shot
//! destroys a GLA building, `RebuildHoleExposeDie`'s `transferAttack` moves
//! the attacker's current victim and the AI machine's goal to the hole, and
//! the fire state's patch 1.01 retarget points the attack machine at it
//! (`reference/community-AIStates.cpp:5289-5299`). An attack move's
//! sub-machine still names the building, so the next `AIAttackState::update`
//! finds it gone and ends the attack ("my, that was easy",
//! `reference/community-AIStates.cpp:5643-5648`); a new attack re-enters
//! with `setMaxShotCount(NO_MAX_SHOTS_LIMIT)`. 15-07-24 frame 15427: Colonel
//! Burton attack-moving past a Stinger site.
//!
//! A hunt that scans on the next frame names the hole itself:
//! `m_huntMachine->setGoalObject(victim)` replaces the building as the goal
//! `AIAttackState::update` reads, so the attack goes on at the hole
//! (`reference/ea-AIStates.cpp:7219,5596-5656`). d3 frame 24450: Rangers
//! hunting a Stinger site.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::hunt::ai_hunt;
use iron_dunes_logic::ai::moving::ai_attack_move_to_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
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
Weapon SniperRifle
  AttackRange = 150.0
  PrimaryDamage = 500.0
  DelayBetweenShots = 1000
End
Object Sniper
  KindOf = INFANTRY SELECTABLE
  VisionRange = 200
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = Yes ATTACK_BUILDINGS
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY SniperRifle
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Shack
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RebuildHoleExposeDie ModuleTag_Hole
    HoleName = ShackHole
    HoleMaxHealth = 50.0
  End
  Geometry = BOX
  GeometryMajorRadius = 15
  GeometryMinorRadius = 12
  GeometryHeight = 10
End
Object ShackHole
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50
    InitialHealth = 50
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Sniper
    WorkerRespawnDelay = 100000
    HoleHealthRegen%PerSecond = 0%
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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

/// The attack move's attack goal, if it has one, and the sniper's
/// `m_maxShotCount`.
fn attack_and_shots(list: &ObjectList, object: usize) -> (Option<ObjectId>, i32) {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let goal = match ai.machine.as_ref().map(|m| &m.state) {
        Some(AiStateId::AttackMoveTo(state)) => state.attack.as_ref().map(|a| a.goal),
        _ => None,
    };
    let set = &list.objects[object].weapon_set;
    let shots = set.weapons[set.current]
        .as_ref()
        .expect("a weapon")
        .max_shot_count;
    (goal, shots)
}

#[test]
fn an_attack_move_ends_its_attack_when_the_building_it_shot_becomes_a_hole() {
    with_game(|list, ctx, human, computer| {
        for (a, b) in [(human, computer), (computer, human)] {
            ctx.players.players[a]
                .relations
                .insert(b, Relationship::Enemies);
        }
        let sniper = spawn(
            list,
            ctx,
            b"Sniper",
            team(ctx, computer),
            [50.0, 100.0, 0.0],
        );
        let shack = spawn(list, ctx, b"Shack", team(ctx, human), [150.0, 100.0, 0.0]);
        let shack_id = list.objects[shack].id;
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, sniper).expect("an AI module");
        ai_attack_move_to_position(
            list,
            ctx,
            sniper,
            module,
            [60.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        let mut killed_at = None;
        let mut frames = Vec::new();
        for _ in 0..150 {
            ctx.frame += 1;
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
            let shack_gone = list
                .find(shack_id)
                .is_none_or(|s| list.objects[s].effectively_dead);
            if shack_gone && killed_at.is_none() {
                killed_at = Some(ctx.frame);
            }
            frames.push((ctx.frame, attack_and_shots(list, sniper)));
        }
        let killed_at = killed_at.unwrap_or_else(|| panic!("no kill: {frames:?}"));
        // The attack that killed the shack ends on the next update: no
        // attack, or a fresh one whose max shot count was reset.
        let next = frames
            .iter()
            .find(|(f, _)| *f > killed_at)
            .map(|(_, s)| *s)
            .unwrap_or_else(|| panic!("killed at {killed_at}: {frames:?}"));
        assert!(
            next.0.is_none() || next.1 == i32::MAX,
            "the attack on {shack_id} went on at the hole: {frames:?}"
        );
    });
}

/// The hunt's attack goal and its next scan time.
fn hunt_attack(list: &mut ObjectList, object: usize) -> (Option<ObjectId>, Option<&mut u32>) {
    let module = pathfind::ai_module(list, object).expect("an AI module");
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    match ai.machine.as_mut().map(|m| &mut m.state) {
        Some(AiStateId::Hunt(state)) => (
            state.attack.as_ref().map(|a| a.goal),
            Some(&mut state.next_enemy_scan_time),
        ),
        _ => (None, None),
    }
}

#[test]
fn a_hunt_that_scans_after_the_kill_attacks_the_hole() {
    with_game(|list, ctx, human, computer| {
        for (a, b) in [(human, computer), (computer, human)] {
            ctx.players.players[a]
                .relations
                .insert(b, Relationship::Enemies);
        }
        let sniper = spawn(
            list,
            ctx,
            b"Sniper",
            team(ctx, computer),
            [50.0, 100.0, 0.0],
        );
        let shack = spawn(list, ctx, b"Shack", team(ctx, human), [150.0, 100.0, 0.0]);
        let shack_id = list.objects[shack].id;
        update_objects(list, ctx).unwrap();
        let module = pathfind::ai_module(list, sniper).expect("an AI module");
        ai_hunt(list, ctx, sniper, module, CommandSource::Ai).unwrap();
        let mut hole = None;
        for _ in 0..150 {
            ctx.frame += 1;
            pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
            update_objects(list, ctx).unwrap();
            let shack_gone = list
                .find(shack_id)
                .is_none_or(|s| list.objects[s].effectively_dead);
            if shack_gone {
                hole = hunt_attack(list, sniper).0;
                break;
            }
        }
        let hole = hole.expect("the fire state moved the attack to the hole");
        assert_ne!(hole, shack_id);
        // The next update scans first.
        let now = ctx.frame + 1;
        *hunt_attack(list, sniper).1.expect("hunting") = now;
        ctx.frame = now;
        pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(
            hunt_attack(list, sniper).0,
            Some(hole),
            "the scan's goal keeps the attack on the hole"
        );
    });
}
