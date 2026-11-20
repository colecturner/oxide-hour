// `RebuildHoleBehavior`'s worker spawn and reconstruction lifecycle.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, CONSTRUCTION_COMPLETE, INVALID_ID,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::rebuild_hole::RebuildHole;
use iron_dunes_logic::sticky_bomb::set_boobytrapped;
use iron_dunes_logic::team::TeamFactory;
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
Object Depot
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 100
  BuildTime = 0.04
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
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
Object WorkerNoAI
  KindOf = DOZER IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
Object Mine
  KindOf = MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
  Behavior = StickyBombUpdate ModuleTag_Sticky
    OffsetZ = 0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 2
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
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

fn live_with_template(list: &ObjectList, template: usize) -> Option<usize> {
    list.objects
        .iter()
        .position(|o| o.id != INVALID_ID && o.template == template)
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
        unreachable!("a RebuildHoleBehavior");
    };
    state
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
    let delay = ctx.things.templates[hole_template]
        .behavior_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::RebuildHoleBehavior(d) => Some(d.worker_respawn_delay),
            _ => None,
        })
        .expect("RebuildHoleBehavior data");
    let hole = new_object(list, ctx, hole_template, Some(team), 0).unwrap();
    set_position(list, ctx, hole, pos).unwrap();
    let module = module_of(list, hole);
    let ModuleState::RebuildHole(state) = &mut list.objects[hole].modules[module].state else {
        unreachable!("a RebuildHoleBehavior");
    };
    state.rebuild_template = Some(depot);
    // startRebuildProcess: the parsed delay, three frames for 100 ms.
    state.worker_wait_counter = delay as u32;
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
    let worker = live_with_template(list, template(ctx, b"Worker")).expect("a worker");
    let reconstructing = hole_state(list, hole).reconstructing_id;
    let reconstructing = list.find(reconstructing).expect("a reconstruction");
    (hole, worker, reconstructing)
}

#[test]
fn a_hole_spawns_a_free_worker_and_reconstruction_after_its_delay() {
    with_game(|list, ctx, human, _computer| {
        let team = ctx.players.players[human].default_team.unwrap();
        ctx.players.players[human].money = 1000;
        let (hole, _) = make_hole(list, ctx, team, [100.0, 50.0, 0.0]);
        let hole_id = list.objects[hole].id;
        set_boobytrapped(list, ctx, b"Mine", hole).unwrap();
        let mine = live_with_template(list, template(ctx, b"Mine")).expect("a mine");

        // One frame passes before a new module's first update; three
        // updates take the delay from 3 to 1 without spawning.
        run(list, ctx, 3);
        assert!(live_with_template(list, template(ctx, b"Worker")).is_none());
        assert_eq!(hole_state(list, hole).worker_wait_counter, 1);
        assert!(mine_is_on(list, mine, hole_id));

        run(list, ctx, 1);
        let worker = live_with_template(list, template(ctx, b"Worker")).expect("a worker");
        let worker_id = list.objects[worker].id;
        let reconstructing_id = hole_state(list, hole).reconstructing_id;
        let reconstructing = list.find(reconstructing_id).expect("a reconstruction");

        // Free: neither the worker nor the reconstruction is paid for.
        assert_eq!(ctx.players.players[human].money, 1000);
        // The worker is on the hole's team, at the hole, and unselectable.
        assert_eq!(list.objects[worker].team, team);
        assert_eq!(
            ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner,
            human
        );
        assert_eq!(list.objects[worker].position, [100.0, 50.0, 0.0]);
        assert_ne!(list.objects[worker].status & status_bit("UNSELECTABLE"), 0);
        // The reconstruction is under construction and reconstructing, on
        // the player's default team, at the hole, produced by the hole.
        assert_eq!(list.objects[reconstructing].team, team);
        assert_eq!(list.objects[reconstructing].position, [100.0, 50.0, 0.0]);
        assert_ne!(
            list.objects[reconstructing].status & OBJECT_STATUS_UNDER_CONSTRUCTION,
            0
        );
        assert_ne!(
            list.objects[reconstructing].status & status_bit("RECONSTRUCTING"),
            0
        );
        assert_eq!(list.objects[reconstructing].producer, hole_id);
        // The hole is masked but stays registered in the partition.
        assert_ne!(list.objects[hole].status & status_bit("MASKED"), 0);
        assert!(list.partition.data[hole].is_some());
        // Mines stuck to the hole follow the reconstruction.
        assert!(mine_is_on(list, mine, reconstructing_id));
        assert_ne!(worker_id, INVALID_ID);
    });
}

fn mine_is_on(list: &ObjectList, mine: usize, target: u32) -> bool {
    list.objects[mine].modules.iter().any(|m| match m.state {
        ModuleState::StickyBomb { target: t, .. } => t == target,
        _ => false,
    })
}

#[test]
fn a_lost_worker_resumes_the_same_reconstruction() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let old_worker = list.objects[worker].id;
        let reconstruction_id = list.objects[reconstructing].id;
        destroy_object(list, ctx, worker).unwrap();

        run(list, ctx, 4);
        let new_worker = live_with_template(list, template(ctx, b"Worker")).expect("a worker");
        assert_ne!(list.objects[new_worker].id, old_worker);
        // Resumption reuses the reconstruction rather than making another.
        assert_eq!(hole_state(list, hole).reconstructing_id, reconstruction_id);
        assert!(list.find(reconstruction_id).is_some());
        assert_eq!(
            list.objects[reconstructing].builder,
            list.objects[new_worker].id
        );
        // The hole is masked again while reconstruction continues.
        assert_ne!(list.objects[hole].status & status_bit("MASKED"), 0);
    });
}

#[test]
fn a_lost_reconstruction_replaces_the_worker_and_starts_over() {
    with_game(|list, ctx, human, _computer| {
        let (_hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let old_worker = list.objects[worker].id;
        let old_reconstruction = list.objects[reconstructing].id;
        destroy_object(list, ctx, reconstructing).unwrap();

        // One frame for the death, one for the hole to notice, then the
        // three-frame respawn delay.
        run(list, ctx, 4);
        assert!(list.find(old_worker).is_none());
        assert!(list.find(old_reconstruction).is_none());
        run(list, ctx, 1);
        let new_worker = live_with_template(list, template(ctx, b"Worker")).expect("a worker");
        let hole = list
            .objects
            .iter()
            .position(|o| o.id != INVALID_ID && o.template == template(ctx, b"DepotHole"))
            .expect("the hole");
        let new_reconstruction = hole_state(list, hole).reconstructing_id;
        assert_ne!(new_reconstruction, old_reconstruction);
        assert_eq!(
            list.objects[new_worker].position,
            list.objects[hole].position
        );
        let new_reconstruction = list.find(new_reconstruction).expect("a reconstruction");
        assert_ne!(
            list.objects[new_reconstruction].status & status_bit("RECONSTRUCTING"),
            0
        );
    });
}

#[test]
fn deleting_a_hole_without_a_death_destroys_its_tracked_worker() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let hole_id = list.objects[hole].id;
        let worker_id = list.objects[worker].id;
        let reconstruction_id = list.objects[reconstructing].id;

        // A script or another system deletes the hole; no death event runs.
        destroy_object(list, ctx, hole).unwrap();
        // As in the original, the module destructor runs when the object
        // actually leaves the list at the end of the frame, not when it is
        // flagged, so the worker is still untouched here.
        assert_eq!(list.objects[worker].status & status_bit("DESTROYED"), 0);

        process_destroy_list(list, ctx).unwrap();
        assert!(list.find(hole_id).is_none(), "the hole should be gone");
        assert!(
            list.find(worker_id).is_none(),
            "the hole's tracked worker should be destroyed with it"
        );
        // Only the hole and its worker go; the replacement is not theirs.
        assert!(list.find(reconstruction_id).is_some());
    });
}

#[test]
fn build_ticks_complete_the_reconstruction_and_remove_hole_and_worker() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let hole_id = list.objects[hole].id;
        let worker_id = list.objects[worker].id;
        list.objects[hole].name = b"HoleName".to_vec();
        ctx.players.players[human].money = 1000;

        // Let the worker's real build ticks finish it; nothing clears the
        // construction flags by hand.
        let mut frames = 0;
        while list.find(hole_id).is_some() && frames < 200 {
            run(list, ctx, 1);
            frames += 1;
        }
        assert!(list.find(hole_id).is_none(), "the hole should be gone");
        assert!(list.find(worker_id).is_none(), "the worker should be gone");
        assert!(frames < 200);
        let built = &list.objects[reconstructing];
        assert_eq!(built.name, b"HoleName");
        assert_eq!(built.construction_percent, CONSTRUCTION_COMPLETE);
        assert_eq!(
            built.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | status_bit("RECONSTRUCTING")),
            0
        );
        // The original's build tick makes the worker the producer, and the
        // hole's completion does not put itself back.
        assert_eq!((built.producer, built.builder), (worker_id, worker_id));
        // Reconstruction stayed free.
        assert_eq!(ctx.players.players[human].money, 1000);
    });
}

#[test]
fn a_worker_without_ai_keeps_an_existing_reconstruction_for_same_frame_completion() {
    with_game(|list, ctx, human, _computer| {
        let (hole, worker, reconstructing) = spawned_hole(list, ctx, human);
        let hole_id = list.objects[hole].id;
        let worker_id = list.objects[worker].id;
        let reconstruction_id = list.objects[reconstructing].id;
        let depot = template(ctx, b"Depot");
        list.objects[hole].name = b"HoleName".to_vec();
        // The next spawn names a worker with no `AIUpdateInterface`.
        hole_state(list, hole).worker_template = Some(template(ctx, b"WorkerNoAI"));
        destroy_object(list, ctx, worker).unwrap();

        // One frame to process the worker's destruction, one to notice it
        // and start the timer, one to count the timer down to one.
        run(list, ctx, 3);
        assert!(list.find(worker_id).is_none());
        // It completes on the same frame the AI-less worker respawns.
        list.objects[reconstructing].status &=
            !(OBJECT_STATUS_UNDER_CONSTRUCTION | status_bit("RECONSTRUCTING"));
        run(list, ctx, 1);

        // The hole remembered its reconstruction and used it, rather than
        // making a second one and treating the complete one as gone.
        assert!(list.find(hole_id).is_none());
        assert!(list.find(reconstruction_id).is_some());
        assert_eq!(list.objects[reconstructing].name, b"HoleName");
        assert_eq!(list.objects[reconstructing].template, depot);
        assert_eq!(
            list.objects
                .iter()
                .filter(|o| o.id != INVALID_ID && o.template == depot)
                .count(),
            1
        );
        assert!(live_with_template(list, template(ctx, b"WorkerNoAI")).is_none());
    });
}
