// `Object::onDie`'s RECONSTRUCTING branch: a lost reconstruction restarts
// its hole's rebuild process and hands its attackers back to the hole.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy::process_destroy_list;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::rebuild_hole::RebuildHole;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
Object Depot
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 100
  BuildTime = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DepotHole
  KindOf = STRUCTURE IMMOBILE REBUILD_HOLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = RebuildHoleBehavior ModuleTag_Rebuild
    WorkerObjectName = Worker
    WorkerRespawnDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Target
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 5
    InitialHealth = 5
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Worker
  KindOf = DOZER IMMOBILE
  BuildCost = 300
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WorkerAIUpdate ModuleTag_AI
    BoredTime = 100000
  End
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

/// A three-player game with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn module_of(list: &ObjectList, hole: usize) -> usize {
    list.objects[hole]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::RebuildHole(_)))
        .expect("a RebuildHoleBehavior")
}

fn hole_state(list: &mut ObjectList, hole: usize) -> &mut RebuildHole {
    let module = module_of(list, hole);
    let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state else {
        unreachable!("a RebuildHoleBehavior")
    };
    state
}

fn respawn_delay(ctx: &NewObjectContext<'_>) -> u32 {
    let hole_template = template(ctx, b"DepotHole");
    ctx.things.templates[hole_template]
        .behavior_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::RebuildHoleBehavior(d) => Some(d.worker_respawn_delay as u32),
            _ => None,
        })
        .expect("RebuildHoleBehavior data")
}

/// A hole for `Depot` on `team`, with its rebuild template started.
fn make_hole(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    team: usize,
    pos: [f32; 3],
) -> (usize, usize) {
    let depot = template(ctx, b"Depot");
    let hole_template = template(ctx, b"DepotHole");
    let delay = respawn_delay(ctx);
    let hole = new_object(list, ctx, hole_template, Some(team), 0).unwrap();
    set_position(list, ctx, hole, pos).unwrap();
    let module = module_of(list, hole);
    let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state else {
        unreachable!("a RebuildHoleBehavior")
    };
    state.rebuild_template = Some(depot);
    state.worker_wait_counter = delay;
    (hole, module)
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, frames: usize) {
    for _ in 0..frames {
        update_objects(list, ctx).unwrap();
    }
}

/// Spawn a hole at the human player's default team and run through its
/// delay (the hole first updates one frame after it is made).
fn spawned_hole(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    human: usize,
) -> (usize, usize, usize) {
    let team = ctx.players.players[human].default_team.unwrap();
    let (hole, _) = make_hole(list, ctx, team, [100.0, 50.0, 0.0]);
    run(list, ctx, 4);
    let worker = list
        .objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == template(ctx, b"Worker"))
        .expect("a worker");
    let reconstructing = hole_state(list, hole).reconstructing_id;
    let reconstructing = list.find(reconstructing).expect("a reconstruction");
    (hole, worker, reconstructing)
}

fn ai_state(list: &mut ObjectList, object: usize) -> &mut AiState {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdate");
    let ModuleState::Ai(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AIUpdate")
    };
    state
}

/// A worker that can hold an AI victim without running its update.
fn attacker(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, team: usize) -> usize {
    let worker = template(ctx, b"Worker");
    new_object(list, ctx, worker, Some(team), 0).unwrap()
}

/// `Object::kill`: unresistable normal damage for the whole health.
fn die(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    let info = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|n| *n == "UNRESISTABLE")
            .expect("a damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|n| *n == "NORMAL")
            .expect("a death type"),
        source: None,
        amount: oxide_hour_logic::body::max_health(&list.objects[object]),
        kill: true,
        status_type: 0,
    };
    attempt_damage(list, ctx, object, &info).unwrap();
    process_destroy_list(list, ctx).unwrap();
}

#[test]
fn a_lost_reconstruction_restarts_the_hole_unmasks_it_and_transfers_attackers() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let hole_id = list.objects[hole].id;
        let worker_id = list.objects[worker].id;
        let reconstructing_id = list.objects[reconstructing].id;
        let delay = respawn_delay(ctx);
        let team = ctx.players.players[human].default_team.unwrap();
        let watcher = attacker(list, ctx, team);
        ai_state(list, watcher).current_victim = reconstructing_id;

        assert_ne!(list.objects[hole].status & status_bit("MASKED"), 0);
        assert_eq!(hole_state(list, hole).worker_wait_counter, 0);

        die(list, ctx, reconstructing);

        assert!(list.find(reconstructing_id).is_none());
        // The hole's existing worker is killed and the wait starts over.
        assert!(list.find(worker_id).is_none());
        let state = hole_state(list, hole);
        assert_eq!(state.worker_wait_counter, delay);
        assert_eq!(state.worker_id, INVALID_ID);
        assert_eq!(state.spawner_id, reconstructing_id);
        assert_eq!(state.rebuild_template, Some(template(ctx, b"Depot")));
        // The hole is selectable and targetable again.
        assert_eq!(list.objects[hole].status & status_bit("MASKED"), 0);
        // Attackers of the lost reconstruction now attack the hole.
        assert_eq!(ai_state(list, watcher).current_victim, hole_id);
    });
}

#[test]
fn a_reconstruction_without_a_producer_does_nothing() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let dying = new_object(list, ctx, template(ctx, b"Target"), Some(team), 0).unwrap();
        let dying_id = list.objects[dying].id;
        list.objects[dying].status |= status_bit("RECONSTRUCTING");
        assert_eq!(list.objects[dying].producer, INVALID_ID);
        let watcher = attacker(list, ctx, team);
        ai_state(list, watcher).current_victim = dying_id;

        die(list, ctx, dying);

        assert!(list.find(dying_id).is_none());
        // No producer means no transfer.
        assert_eq!(ai_state(list, watcher).current_victim, dying_id);
    });
}

#[test]
fn a_producer_without_rebuild_behavior_skips_the_restart_but_gets_the_attackers() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        let producer = new_object(list, ctx, template(ctx, b"Depot"), Some(team), 0).unwrap();
        let producer_id = list.objects[producer].id;
        let dying = new_object(list, ctx, template(ctx, b"Target"), Some(team), 0).unwrap();
        let dying_id = list.objects[dying].id;
        list.objects[dying].status |= status_bit("RECONSTRUCTING");
        list.objects[dying].producer = producer_id;
        let watcher = attacker(list, ctx, team);
        ai_state(list, watcher).current_victim = dying_id;

        die(list, ctx, dying);

        assert!(list.find(dying_id).is_none());
        assert!(list.find(producer_id).is_some());
        // Missing behavior skips `startRebuildProcess` but not the transfer.
        assert_eq!(ai_state(list, watcher).current_victim, producer_id);
    });
}

#[test]
fn an_ordinary_death_leaves_the_hole_alone() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, _reconstructing) = spawned_hole(list, ctx, human);
        let hole_id = list.objects[hole].id;
        let worker_id = list.objects[worker].id;
        let before = *hole_state(list, hole);
        let team = ctx.players.players[human].default_team.unwrap();
        let dying = new_object(list, ctx, template(ctx, b"Target"), Some(team), 0).unwrap();
        let dying_id = list.objects[dying].id;
        list.objects[dying].producer = hole_id;
        let watcher = attacker(list, ctx, team);
        ai_state(list, watcher).current_victim = dying_id;

        die(list, ctx, dying);

        assert!(list.find(dying_id).is_none());
        assert_eq!(*hole_state(list, hole), before);
        assert!(list.find(worker_id).is_some());
        // Without RECONSTRUCTING there is no transfer, even with a producer.
        assert_eq!(ai_state(list, watcher).current_victim, dying_id);
    });
}
