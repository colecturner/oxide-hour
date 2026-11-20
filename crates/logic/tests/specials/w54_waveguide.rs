//! `WaveGuideUpdate` regression tests: the stock front shape, the waypoint
//! path start (and its refusal), the splash sound's logic random cadence,
//! the damage/wet/end ordering (including the retail dot-product bug), and
//! the bridge replacement.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo, BODY_RUBBLE};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::{Bridge, BridgeInfo, Terrain, WaterGrid};
use oxide_hour_logic::wave_guide::WaveGuide;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

/// `DISABLED_DEFAULT`.
const DISABLED_DEFAULT: usize = 0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Surfaces = GROUND
End
Bridge Bridge
End
Object StockWave
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WaveGuideUpdate ModuleTag_Wave
    WaveDelay = 0
    YSize = 650
    LinearWaveSpacing = 15
    WaveBendMagnitude = 500
    WaterVelocity = 2.7
    PreferredHeight = 37.3
    ShorelineEffectDistance = 5
    DamageRadius = 25
    DamageAmount = 99999
    ToppleForce = 0.25
    RandomSplashSoundFrequency = 50
    BridgeParticleAngleFudge = -95
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object MovingWave
  KindOf = WAVEGUIDE
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 50
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WaveGuideUpdate ModuleTag_Wave
    WaveDelay = 0
    YSize = 10
    LinearWaveSpacing = 15
    WaveBendMagnitude = 500
    PreferredHeight = 37.3
    DamageRadius = 25
    DamageAmount = 10
    ToppleForce = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object TinyWave
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WaveGuideUpdate ModuleTag_Wave
    WaveDelay = 0
    YSize = 2
    LinearWaveSpacing = 15
    WaveBendMagnitude = 500
    WaterVelocity = 2.7
    PreferredHeight = 37.3
    DamageRadius = 50
    DamageAmount = 10
    ToppleForce = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object DelayedWave
  KindOf = WAVEGUIDE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = WaveGuideUpdate ModuleTag_Wave
    WaveDelay = 750
    YSize = 2
    LinearWaveSpacing = 15
    WaveBendMagnitude = 500
    PreferredHeight = 37.3
    DamageRadius = 50
    DamageAmount = 10
    ToppleForce = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object FloodTarget
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object BridgeTarget
  KindOf = BRIDGE STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = BridgeBehavior ModuleTag_Bridge
  End
  Geometry = BOX
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 1
End
Object WaterWaveBridge
  KindOf = IMMOBILE
  Geometry = BOX
  GeometryMajorRadius = 1
  GeometryMinorRadius = 1
  GeometryHeight = 1
End
";

fn with_game<F>(waypoints: &[Waypoint], grid: Option<WaterGrid>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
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
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = waypoints;
    terrain.roads = Some(&data.roads);
    if let Some(grid) = grid {
        terrain.water_grid = Some(grid);
        // `GlobalData::m_gravity` in the stock INI.
        terrain.water_gravity = -64.0;
    }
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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn wave_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::WaveGuide(_)))
        .expect("a WaveGuideUpdate module")
}

fn wave(list: &ObjectList, object: usize) -> &WaveGuide {
    match &list.objects[object].modules[wave_module(list, object)].state {
        ModuleState::WaveGuide(wave) => wave,
        _ => unreachable!(),
    }
}

/// Run a freshly spawned wave through its first (`needDisable`) update and
/// the script's enabling, then return at the frame the wave may start.
fn enable_wave(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    // A module that sets no wake frame starts at frame 1, so the first
    // frame has nothing and the second runs the wave's first update.
    update_objects(list, ctx).expect("the creation frame has nothing to do");
    update_objects(list, ctx).expect("the wave's first update disables it");
    assert_ne!(list.objects[object].disabled_mask, 0);
    oxide_hour_logic::properties::clear_disabled(list, object, DISABLED_DEFAULT, ctx);
}

fn health(list: &ObjectList, object: usize) -> f32 {
    let body = list.objects[object].body.expect("a body");
    match &list.objects[object].modules[body].state {
        ModuleState::ActiveBody(body) => body.current_health,
        _ => unreachable!(),
    }
}

fn waypoint(id: u32, name: &[u8], location: [f32; 3], links: Vec<usize>) -> Waypoint {
    Waypoint {
        id,
        name: name.to_vec(),
        location,
        path_labels: Default::default(),
        bi_directional: false,
        links,
    }
}

fn approx(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 1.0e-4
}

#[test]
fn stock_wave_shape_has_forty_four_points() {
    with_game(&[], None, |list, ctx| {
        let object = spawn(list, ctx, b"StockWave", [250.0, 250.0, 0.0]);
        enable_wave(list, ctx, object);
        update_objects(list, ctx).expect("the moving wave is ported");
        let wave = wave(list, object);
        assert_eq!(wave.shape_point_count, 44);
        let points = wave.shape_points;
        assert!(approx(points[0][0], -211.25) && approx(points[0][1], -325.0));
        assert!(approx(points[1][0], -192.2) && approx(points[1][1], -310.0));
        assert!(approx(points[2][0], -174.05) && approx(points[2][1], -295.0));
        assert!(approx(points[43][0], -204.8) && approx(points[43][1], 320.0));
        for point in &points[..44] {
            assert_eq!(point[2], 0.0);
        }
    });
}

#[test]
fn a_wave_follows_its_waypoint_path() {
    let waypoints = [
        waypoint(1, b"WaveGuide1", [100.0, 100.0, 0.0], vec![1]),
        waypoint(2, b"B", [100.0, 400.0, 0.0], vec![2]),
        waypoint(3, b"C", [400.0, 300.0, 0.0], vec![]),
    ];
    with_game(&waypoints, None, |list, ctx| {
        let object = spawn(list, ctx, b"MovingWave", [150.0, 150.0, 0.0]);
        enable_wave(list, ctx, object);
        update_objects(list, ctx).expect("a waypoint path starts the wave");
        assert!(approx(list.objects[object].position[0], 100.0));
        assert!(approx(list.objects[object].position[1], 100.0));
        assert!(approx(list.objects[object].position[2], 0.0));
        assert!(approx(
            list.objects[object].orientation,
            std::f32::consts::FRAC_PI_2
        ));
        assert_eq!(wave(list, object).final_destination, [400.0, 300.0, 0.0]);
        let ai = list.objects[object]
            .modules
            .iter()
            .find_map(|m| match &m.state {
                ModuleState::Ai(ai) => Some(ai),
                _ => None,
            })
            .expect("an AI module");
        assert!(approx(ai.path_extra_distance, 100.0));
        // The AI enters and advances the follow-waypoint state.
        let start_y = list.objects[object].position[1];
        for _ in 0..50 {
            update_objects(list, ctx).expect("the AI follows the waypoint path");
        }
        assert!(
            list.objects[object].position[1] > start_y + 0.5,
            "the wave must move along its path"
        );
    });
}

#[test]
fn a_branching_waypoint_path_destroys_the_wave() {
    let waypoints = [
        waypoint(1, b"WaveGuide1", [0.0, 0.0, 0.0], vec![1, 2]),
        waypoint(2, b"B", [0.0, 100.0, 0.0], vec![]),
        waypoint(3, b"C", [200.0, 100.0, 0.0], vec![]),
    ];
    with_game(&waypoints, None, |list, ctx| {
        let object = spawn(list, ctx, b"MovingWave", [50.0, 50.0, 0.0]);
        enable_wave(list, ctx, object);
        update_objects(list, ctx).expect("a branch is refused, not Unsupported");
        assert!(!list.is_live(object));
    });
}

#[test]
fn the_stock_wave_delay_waits_twenty_three_frames_after_enabling() {
    with_game(&[], None, |list, ctx| {
        let object = spawn(list, ctx, b"DelayedWave", [250.0, 250.0, 0.0]);
        enable_wave(list, ctx, object);
        // Enabled at frame 2; the stock 750 ms delay is 22.5 frames, so the
        // front is computed at frame 25, not 24.
        let mut first_initialized = None;
        for _ in 0..30 {
            let frame = ctx.frame;
            update_objects(list, ctx).expect("the delayed wave waits");
            if wave(list, object).initialized && first_initialized.is_none() {
                first_initialized = Some(frame);
            }
        }
        assert_eq!(first_initialized, Some(25));
    });
}

#[test]
fn the_random_splash_sound_draws_at_frames_sixteen_and_thirty_two() {
    with_game(&[], None, |list, ctx| {
        let object = spawn(list, ctx, b"StockWave", [250.0, 250.0, 0.0]);
        enable_wave(list, ctx, object);
        // The first update of the enabled wave is frame 2.
        let captured = ctx.random.state();
        let mut draws = Vec::new();
        let mut last = wave(list, object).splash_sound_frame;
        for _ in 1..=40 {
            update_objects(list, ctx).expect("the moving wave is ported");
            let now = wave(list, object).splash_sound_frame;
            if now != last {
                draws.push(now);
                last = now;
            }
        }
        assert_eq!(draws, [16, 32]);
        let mut expected = Random::from_state(captured);
        expected.inclusive_i32(1, 100);
        expected.inclusive_i32(1, 100);
        assert_eq!(ctx.random.state(), expected.state());
        assert!(list.is_live(object));
    });
}

#[test]
fn damage_wets_a_target_behind_the_wave_and_the_end_check_precedes_damage() {
    // The 135-degree path keeps every target in a partition cell while the
    // retail dot (against the absolute front point) still differs from a
    // correct forward-vector dot.
    let waypoints = [
        waypoint(1, b"WaveGuide1", [400.0, 100.0, 0.0], vec![1]),
        waypoint(2, b"B", [100.0, 400.0, 0.0], vec![]),
    ];
    with_game(&waypoints, None, |list, ctx| {
        let object = spawn(list, ctx, b"TinyWave", [400.0, 100.0, 0.0]);
        let behind = spawn(list, ctx, b"FloodTarget", [400.0, 100.5, 0.0]);
        let ahead = spawn(list, ctx, b"FloodTarget", [401.0, 100.0, 0.0]);
        // It sits at the path's end, far from the first frame's front, and
        // is registered before the second update.
        let at_end = spawn(list, ctx, b"FloodTarget", [100.0, 400.0, 0.0]);
        enable_wave(list, ctx, object);
        // `ahead` is really on the partition grid and registered in its
        // cell; the negative-coordinate version of this test was vacuous.
        let (cell_x, cell_y) = list.partition.world_to_cell(401.0, 100.0);
        let cell = list
            .partition
            .cell_at(cell_x, cell_y)
            .expect("the ahead target is on the partition grid");
        assert!(list.partition.cells[cell].cois.contains(&ahead));
        let (end_x, end_y) = list.partition.world_to_cell(100.0, 400.0);
        let end_cell = list
            .partition
            .cell_at(end_x, end_y)
            .expect("the end target is on the partition grid");
        assert!(list.partition.cells[end_cell].cois.contains(&at_end));
        update_objects(list, ctx).expect("the wave damages what it passes");
        // The one stock-derived shape point is (-0.002, -1); at 135
        // degrees it lands at about (400.709, 100.706). `behind` gets a
        // negative retail dot. `ahead` gets +59.9 by the retail absolute
        // point but -0.92 by the correct forward vector, so it proves the
        // retail bug is what skipped it.
        assert!(approx(health(list, behind), 90.0));
        assert_ne!(
            list.objects[behind].status & oxide_hour_logic::death::status_bit("WET"),
            0
        );
        assert!(approx(health(list, ahead), 100.0));
        assert_eq!(
            list.objects[ahead].status & oxide_hour_logic::death::status_bit("WET"),
            0
        );

        // At the final destination the front lands at about
        // (100.709, 400.706), so `at_end` gets a negative dot and would be
        // damaged if `doDamage` ran; the end check runs first.
        let destination = wave(list, object).final_destination;
        set_position(list, ctx, object, destination).unwrap();
        update_objects(list, ctx).expect("the wave ends");
        assert!(!list.is_live(object));
        assert!(approx(health(list, behind), 90.0));
        assert_ne!(
            list.objects[behind].status & oxide_hour_logic::death::status_bit("WET"),
            0
        );
        assert!(approx(health(list, at_end), 100.0));
        assert_eq!(
            list.objects[at_end].status & oxide_hour_logic::death::status_bit("WET"),
            0
        );
    });
}

#[test]
fn a_wave_replaces_a_struck_bridge_with_the_wreck() {
    let waypoints = [
        waypoint(1, b"WaveGuide1", [0.0, 0.0, 0.0], vec![1]),
        waypoint(2, b"B", [500.0, 500.0, 0.0], vec![]),
    ];
    with_game(&waypoints, None, |list, ctx| {
        let object = spawn(list, ctx, b"TinyWave", [0.0, 0.0, 0.0]);
        let bridge_object = spawn(list, ctx, b"BridgeTarget", [0.0, 0.5, 0.0]);
        let info = BridgeInfo {
            from: [0.0, 0.0, 0.0],
            to: [0.0, 100.0, 0.0],
            bridge_width: 40.0,
            from_left: [-20.0, 0.0, 0.0],
            from_right: [20.0, 0.0, 0.0],
            to_left: [-20.0, 100.0, 0.0],
            to_right: [20.0, 100.0, 0.0],
        };
        let mut bridge = Bridge::new(b"Bridge".to_vec(), info);
        bridge.object = Some(list.objects[bridge_object].id);
        list.bridges.push(bridge);
        let layer = list.pathfinder.add_bridge(0);
        list.bridges[0].layer = layer;

        // A second bridge keeps its own pathfinder layer. Deleting the
        // first must renumber the survivor's layer, or its later damage
        // state change would classify the wrong bridge.
        let survivor_object = spawn(list, ctx, b"BridgeTarget", [0.0, 200.5, 0.0]);
        let survivor_info = BridgeInfo {
            from: [0.0, 200.0, 0.0],
            to: [0.0, 300.0, 0.0],
            bridge_width: 40.0,
            from_left: [-20.0, 200.0, 0.0],
            from_right: [20.0, 200.0, 0.0],
            to_left: [-20.0, 300.0, 0.0],
            to_right: [20.0, 300.0, 0.0],
        };
        let mut survivor = Bridge::new(b"Bridge".to_vec(), survivor_info);
        survivor.object = Some(list.objects[survivor_object].id);
        list.bridges.push(survivor);
        let survivor_layer = list.pathfinder.add_bridge(1);
        list.bridges[1].layer = survivor_layer;

        enable_wave(list, ctx, object);
        update_objects(list, ctx).expect("the wave strikes the bridge");

        assert_eq!(list.bridges.len(), 1);
        assert_eq!(
            list.bridges[0].object,
            Some(list.objects[survivor_object].id)
        );
        assert_eq!(
            list.pathfinder.layers[survivor_layer as usize].bridge,
            Some(0),
            "the survivor's layer follows the Vec removal"
        );
        assert!(!list.is_live(bridge_object));
        let wrecks: Vec<usize> = (0..list.objects.len())
            .filter(|&i| {
                list.is_live(i)
                    && ctx.things.templates[list.objects[i].template]
                        .name
                        .as_slice()
                        == b"WaterWaveBridge"
            })
            .collect();
        assert_eq!(wrecks.len(), 1, "one WaterWaveBridge wreck");
        let wreck = wrecks[0];
        assert!(approx(list.objects[wreck].position[0], 0.0));
        assert!(approx(list.objects[wreck].position[1], 0.5));
        assert!(approx(
            list.objects[wreck].orientation,
            std::f32::consts::FRAC_PI_2
        ));

        // Damaging the survivor to rubble runs the bridge damage-state
        // pass over the renumbered list; a stale layer index would index
        // past the Vec.
        let lethal = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 2000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, survivor_object, &lethal).unwrap();
        assert_eq!(list.bridges[0].cur_damage_state, BODY_RUBBLE);
        assert!(list.pathfinder.layers[survivor_layer as usize].destroyed);
    });
}

#[test]
fn deleting_a_bridge_renumbers_the_walls_layer() {
    let waypoints = [
        waypoint(1, b"WaveGuide1", [0.0, 0.0, 0.0], vec![1]),
        waypoint(2, b"B", [500.0, 500.0, 0.0], vec![]),
    ];
    with_game(&waypoints, None, |list, ctx| {
        let object = spawn(list, ctx, b"TinyWave", [0.0, 0.0, 0.0]);
        // Fill every bridge layer 2..=15 (the walls' slot is 15), then
        // one on the ground: the 14th bridge is on `LAYER_LAST`.
        let mut objects = Vec::new();
        for i in 0..15 {
            let x = if i == 0 {
                0.0
            } else {
                200.0 + 20.0 * (i as f32 - 1.0)
            };
            let target = spawn(list, ctx, b"BridgeTarget", [x, 0.5, 0.0]);
            let info = BridgeInfo {
                from: [x, 0.0, 0.0],
                to: [x, 100.0, 0.0],
                bridge_width: 40.0,
                from_left: [x - 20.0, 0.0, 0.0],
                from_right: [x + 20.0, 0.0, 0.0],
                to_left: [x - 20.0, 100.0, 0.0],
                to_right: [x + 20.0, 100.0, 0.0],
            };
            let mut bridge = Bridge::new(b"Bridge".to_vec(), info);
            bridge.object = Some(list.objects[target].id);
            list.bridges.push(bridge);
            let layer = list.pathfinder.add_bridge(i);
            list.bridges[i].layer = layer;
            objects.push((target, layer));
        }
        assert_eq!(objects[13].1, 15, "the 14th bridge takes the walls' slot");

        enable_wave(list, ctx, object);
        update_objects(list, ctx).expect("the wave strikes bridge zero");

        assert_eq!(list.bridges.len(), 14);
        // The bridge that was index 13 (and is on layer 15) is now 12.
        assert_eq!(
            list.pathfinder.layers[15].bridge,
            Some(12),
            "layer 15 must be renumbered with the Vec"
        );
        let (target, layer) = objects[13];
        assert_eq!(layer, 15);
        assert_eq!(list.bridges[12].object, Some(list.objects[target].id));

        // Damage it to rubble so `change_bridge_state` classifies layer
        // 15 from the renumbered survivor.
        let lethal = DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount: 2000.0,
            kill: false,
            status_type: 0,
        };
        attempt_damage(list, ctx, target, &lethal).unwrap();
        assert_eq!(list.bridges[12].cur_damage_state, BODY_RUBBLE);
        assert!(list.pathfinder.layers[15].destroyed);
        assert_eq!(list.pathfinder.layers[15].bridge, Some(12));
    });
}

#[test]
fn a_wave_raises_the_logic_visible_grid_water() {
    let waypoints = [
        waypoint(1, b"WaveGuide1", [0.0, 0.0, 0.0], vec![1]),
        waypoint(2, b"B", [500.0, 500.0, 0.0], vec![]),
    ];
    let grid = WaterGrid {
        origin: [-100.0, -100.0],
        direction_x: [1.0, 0.0],
        direction_y: [0.0, 1.0],
        cells: [20.0, 20.0],
        cell_size: 10.0,
        height: 0.0,
        attenuation_range: 20.0,
    };
    with_game(&waypoints, Some(grid), |list, ctx| {
        let terrain = ctx.terrain.expect("terrain");
        // Flat grid water at ground level is not underwater.
        assert!(!terrain.is_underwater(0.0, 0.0).unwrap());
        let object = spawn(list, ctx, b"TinyWave", [0.0, 0.0, 0.0]);
        enable_wave(list, ctx, object);
        // The wave's first enabled update adds its velocity; the next
        // frame's water update raises the vertex, which `isUnderwater`
        // reads for grid water.
        update_objects(list, ctx).expect("the wave pushes the grid water");
        assert!(!terrain.is_underwater(0.0, 0.0).unwrap());
        update_objects(list, ctx).expect("the grid water moves");
        assert!(terrain.is_underwater(0.0, 0.0).unwrap());
        assert!(terrain.surface_height(0.0, 0.0).unwrap() > 1.0);
    });
}
