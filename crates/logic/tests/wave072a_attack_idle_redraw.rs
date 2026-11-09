//! Retail-compatible temporary move / attack idle draws.
//!
//! `AIStateMachine::clear` keeps the machine's temporary state when
//! `RETAIL_COMPATIBLE_CRC` is on (`reference/community-AIStates.cpp:1025-1045`),
//! and `privateAttackMoveToPosition` runs `getStateMachine()->clear()`
//! before setting `AI_ATTACK_MOVE_TO` (`reference/ea-AIUpdate.cpp:3060-3093`).
//! A temporary `AI_MOVE_TO` that its mood turns into an attack move on every
//! update therefore clears the previous attack state (whose sub-machine
//! enters idle, drawing) and enters a new one (drawing again), two
//! `AIIdleState::onEnter` draws per frame (`reference/ea-AIStates.cpp:3580,
//! 3591, 1328`). This is the two-draw loop retail shows from Kana's frame 498.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::{install_logic_rng_log, take_logic_rng_log, Random};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::face::ai_face_command;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, CommandSource, ModuleState, IDLE_COUNTDOWN_DELAY,
};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::Write;
use std::sync::{Arc, Mutex};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Trooper
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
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
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let computer = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Computer)
        .expect("a computer player");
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
    f(&mut list, &mut ctx, computer);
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

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

struct Sink(Arc<Mutex<Vec<u8>>>);

impl Write for Sink {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Every logic draw made by one object update, as the port's RNG log lines.
fn update_with_draws(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) -> Vec<String> {
    let buffer = Arc::new(Mutex::new(Vec::new()));
    install_logic_rng_log(Sink(buffer.clone()));
    update_objects(list, ctx).unwrap();
    take_logic_rng_log();
    let text = String::from_utf8(buffer.lock().unwrap().clone()).unwrap();
    let lines: Vec<String> = text.lines().map(str::to_string).collect();
    lines
}

/// The attack sub-machine's two `AIIdleState::onEnter` draws.
fn attack_idle_draws(lines: &[String]) -> Vec<&String> {
    lines
        .iter()
        .filter(|line| line.contains("crates/logic/src/module.rs line"))
        .collect()
}

/// A continuing temporary `AI_MOVE_TO` converted to an attack move every
/// frame: retail clears the old attack state (attack sub-machine idle,
/// drawing) and enters the new one (drawing again), so exactly two logic
/// draws occur per frame while it lasts.
#[test]
fn a_continuing_temporary_attack_move_draws_two_idle_offsets_each_frame() {
    with_game(|list, ctx, computer| {
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, b"Trooper", team(ctx, computer), start);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        {
            let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module")
            };
            state.attitude = 2; // AI_AGGRESSIVE
        }
        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        // Not idle: the move becomes the 20-second temporary `AI_MOVE_TO`.
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();

        // First update: the temporary's mood matrix turns it into an attack
        // move (clear + enter, two attack-idle draws).
        let lines = update_with_draws(list, ctx);
        assert_eq!(
            attack_idle_draws(&lines).len(),
            1,
            "the face state's exit draws nothing; the attack enter draws one: {lines:?}"
        );
        let before = ctx.random.state();
        {
            let state = ai_state(list, unit);
            let machine = state.machine.as_ref().expect("a machine");
            assert!(
                matches!(machine.state, AiStateId::AttackMoveTo(_)),
                "{:?}",
                machine.state
            );
            assert!(
                machine.temporary.as_ref().is_some_and(|t| t.is_move_to),
                "retail-compatible clear keeps the temporary state"
            );
        }

        // Later updates: the temporary move still continues (the harness does
        // not run the pathfinder queue), so each frame clears the previous
        // attack state and enters a fresh one: two attack-idle draws again.
        for frame in 0..3 {
            let lines = update_with_draws(list, ctx);
            assert_eq!(
                attack_idle_draws(&lines).len(),
                2,
                "frame {frame} of the continuing temporary attack move: {lines:?}"
            );
            let state = ai_state(list, unit);
            let machine = state.machine.as_ref().expect("a machine");
            assert!(matches!(machine.state, AiStateId::AttackMoveTo(_)));
            assert!(machine.temporary.as_ref().is_some_and(|t| t.is_move_to));
        }
        assert_ne!(ctx.random.state(), before, "each frame redraws the offsets");
    });
}

/// `StateMachine::clear` on an attack-move state runs its `onExit`, whose
/// sub-machine enters idle and draws one offset; the following plain
/// `AI_MOVE_TO` draws none.
#[test]
fn clearing_an_attack_move_draws_its_sub_machine_idle() {
    with_game(|list, ctx, computer| {
        let start = [100.0, 100.0, 0.0];
        let goal = [200.0, 200.0, 0.0];
        let unit = spawn(list, ctx, b"Trooper", team(ctx, computer), start);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        {
            let ModuleState::Ai(state) = &mut list.objects[unit].modules[module].state else {
                unreachable!("an AI module")
            };
            state.attitude = 2;
        }
        ai_face_command(
            list,
            ctx,
            unit,
            module,
            None,
            [start[0], start[1] + 100.0, 0.0],
            CommandSource::Script,
        )
        .unwrap();
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Ai).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(matches!(
            ai_state(list, unit).machine.as_ref().unwrap().state,
            AiStateId::AttackMoveTo(_)
        ));

        // A player's move clears the attack move: one attack-idle draw.
        let before = ctx.random.state();
        ai_move_to_position(list, ctx, unit, module, goal, CommandSource::Player).unwrap();
        let mut probe = Random::from_state(before);
        let offset = probe.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
        assert_eq!(ctx.random.state(), probe.state(), "one sub-machine idle");
        let state = ai_state(list, unit);
        let machine = state.machine.as_ref().expect("a machine");
        assert!(matches!(machine.state, AiStateId::MoveTo(_)));
        assert_eq!(machine.attack_move_idle_sleep_offset, offset);
    });
}
