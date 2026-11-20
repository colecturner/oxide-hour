// `AIWanderState`/`AIPanicState` use EA's compiled `ALLOW_BACKTRACK`: any
// link, including the one just used, and the machine goal is the waypoint
// just reached (`reference/ea-AIStates.cpp:3780-3791`, `:3821-3824`).
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wheels
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object Walker
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A map of one open field, with the given waypoint graph.
fn with_game<F>(seed: u32, waypoints: &[Waypoint], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = waypoints;
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(seed);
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
    f(&mut list, &mut ctx);
}

fn ai_module(list: &ObjectList, unit: usize) -> usize {
    pathfind::ai_module(list, unit).expect("an AI module")
}

fn wander_state(list: &ObjectList, unit: usize) -> Option<(usize, [f32; 3])> {
    let module = ai_module(list, unit);
    let ModuleState::Ai(state) = &list.objects[unit].modules[module].state else {
        panic!("not an AI module");
    };
    let machine = state.machine.as_ref().expect("a machine");
    match &machine.state {
        AiStateId::Wander(wander) => Some((wander.current_waypoint, machine.goal_position)),
        _ => None,
    }
}

/// `ai_wander` and one AI-bearing unit whose module starts at `waypoint`.
fn wandering_unit(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    position: [f32; 3],
    waypoint: usize,
) -> usize {
    let team = ctx.players.players[0].default_team;
    let thing = ctx.things.find_index(b"Walker").expect("a Walker");
    let unit = new_object(list, ctx, thing, team, 0).unwrap();
    set_position(list, ctx, unit, position).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, unit);
    iron_dunes_logic::ai::wander::ai_wander(
        list,
        ctx,
        unit,
        module,
        waypoint,
        false,
        CommandSource::Ai,
    )
    .unwrap();
    unit
}

fn waypoint(id: u32, location: [f32; 3], links: Vec<usize>) -> Waypoint {
    Waypoint {
        id,
        name: Vec::new(),
        location,
        path_labels: Default::default(),
        bi_directional: false,
        links,
    }
}

#[test]
fn wandering_follows_a_reciprocal_path_back_and_forth_without_ending() {
    let waypoints = [
        waypoint(1, [160.0, 200.0, 0.0], vec![1]),
        waypoint(2, [220.0, 200.0, 0.0], vec![0]),
    ];
    with_game(7, &waypoints, |list, ctx| {
        let unit = wandering_unit(list, ctx, [100.0, 200.0, 0.0], 0);
        let mut current = 0;
        let mut transitions = Vec::new();
        let mut goals = Vec::new();
        for _ in 0..2400 {
            update_objects(list, ctx).unwrap();
            // A sole back-link is enough to turn around: the state never
            // goes idle on this cycle.
            let (at, goal) = wander_state(list, unit).expect("a wander state, not idle");
            if at != current {
                transitions.push(at);
                goals.push((at, goal));
                current = at;
                if transitions.len() == 3 {
                    break;
                }
            }
        }
        assert_eq!(transitions, vec![1, 0, 1], "the path keeps toggling");
        // On each turn the machine goal is the waypoint just reached, not
        // the next one: wp0 at 0 -> 1, wp1 at 1 -> 0, and wp0 again.
        assert_eq!(goals[0], (1, waypoints[0].location));
        assert_eq!(goals[1], (0, waypoints[1].location));
        assert_eq!(goals[2], (1, waypoints[0].location));
    });
}

#[test]
fn a_junction_can_choose_the_link_back_to_the_waypoint_just_left() {
    // From wp1, whose links are the back-link to wp0 and the way to wp2,
    // the compiled game chooses either, uniformly. Start the wander at the
    // junction itself: the constructor draws its locomotor's three values
    // and its AI machine's four idle offsets (`reference/ea-AIStates.cpp:
    // 690-696`, `:1328`, `:3518-3519`, `:4373-4374`), so even seeds take
    // the back-link and odd seeds the forward one.
    let waypoints = [
        waypoint(1, [160.0, 200.0, 0.0], vec![1, 2]),
        waypoint(2, [220.0, 200.0, 0.0], vec![0, 2]),
        waypoint(3, [160.0, 260.0, 0.0], Vec::new()),
    ];
    let mut from_wp1 = Vec::new();
    for seed in 0..16 {
        with_game(seed, &waypoints, |list, ctx| {
            let unit = wandering_unit(list, ctx, [100.0, 200.0, 0.0], 1);
            for _ in 0..1200 {
                update_objects(list, ctx).unwrap();
                let Some((at, _)) = wander_state(list, unit) else {
                    break;
                };
                if at != 1 {
                    from_wp1.push((at, seed));
                    break;
                }
            }
        });
    }
    let choices: Vec<usize> = from_wp1.iter().map(|&(at, _)| at).collect();
    assert!(
        choices.contains(&0),
        "the back-link to wp0 is chosen over some seeds: {choices:?}"
    );
    assert!(
        choices.contains(&2),
        "the forward link to wp2 is chosen over some seeds: {choices:?}"
    );
}

#[test]
fn a_wander_that_moves_on_after_a_temporary_move_keeps_moving() {
    // A temporary `AI_MOVE_TO` that ends calls `friend_endingMove`, and the
    // wander's next leg calls `computePath`, whose `friend_startingMove`
    // clears the completed move again: the unit keeps following its old
    // path that frame while the new one is queued, rather than
    // `AIUpdateInterface::update` destroying it (`ea-AIStates.cpp:1606-1615`,
    // `ea-AIUpdate.cpp:1042-1066`; retail MD_USA04's panicking terrorists at
    // frame 20212).
    let waypoints = [
        waypoint(1, [160.0, 200.0, 0.0], vec![1]),
        waypoint(2, [220.0, 200.0, 0.0], vec![0]),
    ];
    with_game(7, &waypoints, |list, ctx| {
        let unit = wandering_unit(list, ctx, [100.0, 200.0, 0.0], 0);
        update_objects(list, ctx).unwrap();
        let module = ai_module(list, unit);
        // Not idle, so an AI move to the waypoint is a temporary state.
        iron_dunes_logic::ai::moving::ai_move_to_position(
            list,
            ctx,
            unit,
            module,
            [150.0, 200.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        let mut moved_on = false;
        for _ in 0..600 {
            let before = list.objects[unit].position;
            update_objects(list, ctx).unwrap();
            let (at, _) = wander_state(list, unit).expect("a wander state");
            if at != 0 {
                moved_on = true;
                let after = list.objects[unit].position;
                assert_ne!(before, after, "the unit moves on its old path");
                break;
            }
        }
        assert!(moved_on, "the wander moves on to the next waypoint");
    });
}
