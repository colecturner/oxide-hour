// `AISkirmishPlayer::buildAIBaseDefenseStructure`: base defenses ring the
// base center on the circle of its radius plus the side's extra distance.
// The front starts at `Center<n>` and alternates its two accumulated angles;
// the flanks alternate `Backdoor<n>`/`Flank<n>` on the first two calls. A
// blocked site still advances the counter, while an angle past 60 degrees
// stops the attempt without advancing it. The priority entry keeps the
// template's placement angle and leaves the AI's build delay alone.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::fields::RADS_PER_DEGREE;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::base_defense::{build_ai_base_defense, build_ai_base_defense_structure};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SkirmishBaseDefenseExtraDistance = 40.0
  SideInfo America
    BaseDefenseStructure1 = AmericaPatriotBattery
  End
End
Object AmericaPatriotBattery
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 5
  GeometryHeight = 20
  PlacementViewAngle = 30
End
Object LargeDefense
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 30
  GeometryHeight = 20
End
Object EnemyStructure
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
";

const BASE_RADIUS: f32 = 100.0;
const EXTRA_DISTANCE: f32 = 40.0;
const DEFENSE_DISTANCE: f32 = BASE_RADIUS + EXTRA_DISTANCE;
const PI: f32 = std::f32::consts::PI;

fn patriot_radius() -> f32 {
    (10.0f32 * 10.0 + 5.0 * 5.0).sqrt()
}

fn large_radius() -> f32 {
    (30.0f32 * 30.0 + 30.0 * 30.0).sqrt()
}

fn defense_angle_offset(radius: f32) -> f32 {
    2.0 * PI * (radius * 4.0 / (2.0 * PI * DEFENSE_DISTANCE))
}

/// The original's circle placement: normalize the goal-base offset, scale
/// it by the defense distance, and rotate it about the base center.
fn expected_position(goal: [f32; 2], angle: f32) -> [f32; 3] {
    let mut offset = [goal[0] - 0.0, goal[1] - 0.0];
    let length = (offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
    if length != 0.0 {
        offset[0] /= length;
        offset[1] /= length;
    }
    offset[0] *= DEFENSE_DISTANCE;
    offset[1] *= DEFENSE_DISTANCE;
    let s = angle.sin();
    let c = angle.cos();
    [
        offset[0] * c - offset[1] * s,
        offset[1] * c + offset[0] * s,
        0.0,
    ]
}

fn close(a: [f32; 3], b: [f32; 3]) {
    for (a, b) in a.into_iter().zip(b) {
        assert!(
            (a - b).abs() < 1e-3,
            "position {a} is not the expected {b} (offset {})",
            a - b
        );
    }
}

fn waypoint(name: &[u8], label: &[u8], x: f32, y: f32) -> Waypoint {
    let mut labels: [Vec<u8>; 3] = Default::default();
    labels[0] = label.to_vec();
    Waypoint {
        id: 0,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: labels,
        bi_directional: false,
        links: Vec::new(),
    }
}

/// A three-player game with flat ground (ground 10) and the computer as a
/// skirmish America AI with its base center at the origin, radius 100. An
/// optional enemy structure is made on the human player's team.
fn with_base_defense_game<F>(waypoints: Vec<Waypoint>, enemy_at: Option<[f32; 3]>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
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
        force_skirmish_ai: true,
        ranks: &data.ranks,
        network: false,
        waypoints: &waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    assert_eq!(
        players.players[computer]
            .ai
            .as_ref()
            .expect("the computer's AI")
            .kind,
        iron_dunes_logic::player::AiKind::Skirmish
    );

    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    {
        let ai = ctx.players.players[computer]
            .ai
            .as_mut()
            .expect("a skirmish computer player");
        ai.base_center = [0.0, 0.0];
        ai.base_radius = BASE_RADIUS;
        ai.base_center_set = true;
    }
    if let Some(pos) = enemy_at {
        let template = ctx
            .things
            .find_index(b"EnemyStructure")
            .expect("the enemy structure template");
        let team = ctx.players.players[1].default_team;
        let enemy = new_object(&mut list, &mut ctx, template, team, 0).unwrap();
        set_position(&mut list, &ctx, enemy, pos).unwrap();
        partition::update(&mut list, &mut ctx).unwrap();
    }
    f(&mut list, &mut ctx, computer);
}

fn front_waypoints() -> Vec<Waypoint> {
    vec![
        waypoint(b"Center1", b"Center1", 150.0, 150.0),
        waypoint(b"Flank1", b"Flank1", 200.0, 50.0),
        waypoint(b"Backdoor1", b"Backdoor1", 50.0, 200.0),
    ]
}

#[test]
fn front_defenses_use_the_base_circle_and_alternate_front_angles() {
    with_base_defense_game(front_waypoints(), None, |list, ctx, computer| {
        ctx.players.players[computer]
            .ai
            .as_mut()
            .expect("a skirmish computer player")
            .build_delay = 7;
        build_ai_base_defense(list, ctx, computer, false).unwrap();
        let placement_angle = 30.0 * RADS_PER_DEGREE;
        let angle_offset = defense_angle_offset(patriot_radius());
        {
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            let entry = &build_list[0];
            assert_eq!(entry.template_name, b"AmericaPatriotBattery");
            assert_eq!(entry.num_rebuilds, 1);
            assert!(entry.priority_build);
            assert!(entry.automatically_build);
            assert_eq!(entry.object_id, INVALID_ID);
            assert_eq!(entry.angle, placement_angle);
            close(entry.location, expected_position([150.0, 150.0], 0.0));
        }
        {
            let ai = ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player");
            assert_eq!(ai.cur_front_base_defense, 1);
            assert_eq!(ai.cur_front_left_defense_angle, angle_offset);
            assert_eq!(ai.cur_front_right_defense_angle, 0.0);
            assert_eq!(ai.build_delay, 7);
        }

        build_ai_base_defense(list, ctx, computer, false).unwrap();
        let build_list = &ctx.players.players[computer].build_list;
        assert_eq!(build_list.len(), 2);
        // The new entry is at the head, and the first entry keeps its site.
        assert_eq!(build_list[1].template_name, b"AmericaPatriotBattery");
        let entry = &build_list[0];
        let negative_offset = -angle_offset;
        assert_eq!(entry.angle, placement_angle);
        close(
            entry.location,
            expected_position([150.0, 150.0], negative_offset),
        );
        let ai = ctx.players.players[computer]
            .ai
            .as_ref()
            .expect("a skirmish computer player");
        assert_eq!(ai.cur_front_base_defense, 2);
        assert_eq!(ai.cur_front_left_defense_angle, angle_offset);
        assert_eq!(ai.cur_front_right_defense_angle, negative_offset);
        assert_eq!(ai.build_delay, 7);
    });
}

#[test]
fn flank_defenses_alternate_backdoor_and_flank_and_missing_path_returns() {
    with_base_defense_game(front_waypoints(), None, |list, ctx, computer| {
        build_ai_base_defense_structure(list, ctx, computer, b"AmericaPatriotBattery", true)
            .unwrap();
        {
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            // The first flank call takes the backdoor path.
            close(
                build_list[0].location,
                expected_position([50.0, 200.0], 0.0),
            );
            assert_eq!(build_list[0].angle, 30.0 * RADS_PER_DEGREE);
        }
        build_ai_base_defense_structure(list, ctx, computer, b"AmericaPatriotBattery", true)
            .unwrap();
        {
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 2);
            // The second call takes the flank path.
            close(
                build_list[0].location,
                expected_position([200.0, 50.0], 0.0),
            );
        }
        let ai = ctx.players.players[computer]
            .ai
            .as_ref()
            .expect("a skirmish computer player");
        assert_eq!(ai.cur_flank_base_defense, 2);

        // No waypoint has the labels for start index 5, so the flank call
        // returns before touching the counters.
        ctx.players.players[computer].mp_start_index = 5;
        build_ai_base_defense_structure(list, ctx, computer, b"AmericaPatriotBattery", true)
            .unwrap();
        assert_eq!(ctx.players.players[computer].build_list.len(), 2);
        let ai = ctx.players.players[computer]
            .ai
            .as_ref()
            .expect("a skirmish computer player");
        assert_eq!(ai.cur_flank_base_defense, 2);
        // The two even/odd branches start from their own left angles.
        assert_eq!(
            ai.cur_left_flank_left_defense_angle,
            defense_angle_offset(patriot_radius())
        );
        assert_eq!(
            ai.cur_right_flank_left_defense_angle,
            defense_angle_offset(patriot_radius())
        );
    });
}

#[test]
fn a_missing_front_path_falls_back_to_the_enemy_structure_center() {
    let waypoints = vec![
        waypoint(b"Flank1", b"Flank1", 200.0, 50.0),
        waypoint(b"Backdoor1", b"Backdoor1", 50.0, 200.0),
    ];
    with_base_defense_game(
        waypoints,
        Some([250.0, 350.0, 0.0]),
        |list, ctx, computer| {
            assert_eq!(ctx.players.players[computer].current_enemy, None);
            build_ai_base_defense(list, ctx, computer, false).unwrap();
            let build_list = &ctx.players.players[computer].build_list;
            assert_eq!(build_list.len(), 1);
            close(
                build_list[0].location,
                expected_position([250.0, 350.0], 0.0),
            );
            assert_eq!(
                ctx.players.players[computer]
                    .ai
                    .as_ref()
                    .expect("a skirmish computer player")
                    .cur_front_base_defense,
                1
            );
        },
    );
}

#[test]
fn an_angle_past_sixty_degrees_stops_without_incrementing_the_front_counter() {
    with_base_defense_game(front_waypoints(), None, |list, ctx, computer| {
        // The large radius makes each arc step more than 60 degrees.
        let angle_offset = defense_angle_offset(large_radius());
        assert!(angle_offset > PI / 3.0);

        build_ai_base_defense_structure(list, ctx, computer, b"LargeDefense", false).unwrap();
        {
            let ai = ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player");
            assert_eq!(ai.cur_front_base_defense, 1);
            assert_eq!(ai.cur_front_left_defense_angle, angle_offset);
            assert_eq!(ctx.players.players[computer].build_list.len(), 1);
        }

        // The second front angle is the negative stored right angle, so it
        // is tried; the third is the stored left angle, past 60 degrees.
        build_ai_base_defense_structure(list, ctx, computer, b"LargeDefense", false).unwrap();
        let entries = ctx.players.players[computer].build_list.len();
        assert_eq!(
            ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player")
                .cur_front_base_defense,
            2
        );

        build_ai_base_defense_structure(list, ctx, computer, b"LargeDefense", false).unwrap();
        assert_eq!(ctx.players.players[computer].build_list.len(), entries);
        assert_eq!(
            ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player")
                .cur_front_base_defense,
            2
        );
    });
}

#[test]
fn missing_side_info_or_an_empty_or_unknown_template_is_a_no_op() {
    with_base_defense_game(front_waypoints(), None, |list, ctx, computer| {
        ctx.players.players[computer].side = b"China".to_vec();
        build_ai_base_defense(list, ctx, computer, false).unwrap();
        assert_eq!(ctx.players.players[computer].build_list.len(), 0);
        assert_eq!(
            ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player")
                .cur_front_base_defense,
            0
        );

        ctx.players.players[computer].side = b"America".to_vec();
        build_ai_base_defense_structure(list, ctx, computer, b"", false).unwrap();
        build_ai_base_defense_structure(list, ctx, computer, b"NoSuchTemplate", false).unwrap();
        assert_eq!(ctx.players.players[computer].build_list.len(), 0);
        assert_eq!(
            ctx.players.players[computer]
                .ai
                .as_ref()
                .expect("a skirmish computer player")
                .cur_front_base_defense,
            0
        );
    });
}

#[test]
fn a_blocked_site_advances_the_counter_without_adding_an_entry() {
    let waypoints = vec![waypoint(b"Center1", b"Center1", 300.0, 200.0)];
    with_base_defense_game(waypoints, None, |list, ctx, computer| {
        let angle_offset = defense_angle_offset(patriot_radius());
        let angles = [
            0.0,
            -angle_offset,
            angle_offset,
            -2.0 * angle_offset,
            2.0 * angle_offset,
            -3.0 * angle_offset,
            3.0 * angle_offset,
            -4.0 * angle_offset,
        ];
        let template = ctx
            .things
            .find_index(b"EnemyStructure")
            .expect("the enemy structure template");
        let team = ctx.players.players[1].default_team;
        for angle in angles {
            let site = expected_position([300.0, 200.0], angle);
            // Only the sites inside the map need an object: the others are
            // already illegal there.
            if 0.0 < site[0] && site[0] < 410.0 && 0.0 < site[1] && site[1] < 410.0 {
                let blocker = new_object(list, ctx, template, team, 0).unwrap();
                set_position(list, ctx, blocker, site).unwrap();
            }
        }
        partition::update(list, ctx).unwrap();

        let site = expected_position([300.0, 200.0], 0.0);
        let plan = ctx
            .things
            .find_index(b"AmericaPatriotBattery")
            .expect("the defense template");
        assert!(
            !iron_dunes_logic::build_assistant::is_location_legal_to_build(
                list,
                ctx,
                site,
                plan,
                30.0 * RADS_PER_DEGREE,
                iron_dunes_logic::build_assistant::TERRAIN_RESTRICTIONS
                    | iron_dunes_logic::build_assistant::NO_OBJECT_OVERLAP,
                None,
                computer,
            )
            .unwrap()
        );

        build_ai_base_defense_structure(list, ctx, computer, b"AmericaPatriotBattery", false)
            .unwrap();
        assert_eq!(ctx.players.players[computer].build_list.len(), 0);
        let ai = ctx.players.players[computer]
            .ai
            .as_ref()
            .expect("a skirmish computer player");
        // Every angle through three arc steps was blocked; the fourth
        // stored left angle is past 60 degrees and stopped the loop. The
        // angle accumulator itself was bumped before that check, as in the
        // original, but the counter was not.
        assert_eq!(ai.cur_front_base_defense, 8);
        assert_eq!(ai.cur_front_left_defense_angle, 5.0 * angle_offset);
        assert_eq!(ai.cur_front_right_defense_angle, -4.0 * angle_offset);
    });
}
