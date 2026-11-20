// `AISkirmishPlayer::buildAIBaseDefenseStructure` writes
// `buildPos = m_baseCenter; buildPos.x += offset.x*c - offset.y*s`
// (`reference/ea-AISkirmishPlayer.cpp:690-692`). The compound statement
// rounds the offset difference before adding it to the base center; the
// visually similar left-to-right port expression
// `base_center + offset.x*c - offset.y*s` rounds the addition first and
// differs by one ULP at some sites. This test reaches the public placement
// entry with the 15-07-24 site's inputs and asserts the retail bits.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::base_defense::build_ai_base_defense_structure;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SkirmishBaseDefenseExtraDistance = 0.0
End
Object RoundDefense
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 36
  GeometryHeight = 20
  PlacementViewAngle = 0
End
";

/// The 15-07-24 site: base center and defense distance from the replay, and
/// the waypoint direction whose normalized offset is `0x3D8D5282,
/// 0xBF7F63C8`.
const BASE_CENTER: [u32; 2] = [0x453F_AF2F, 0x450D_1322];
const GOAL: [u32; 2] = [0x4545_828A, 0x4463_6982];
const DEFENSE_DISTANCE: u32 = 0x4400_3EEA;
const STRUCTURE_RADIUS: f32 = 36.0;
const PI: f32 = std::f32::consts::PI;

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

fn with_game(f: impl for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize)) {
    let goal = [f32::from_bits(GOAL[0]), f32::from_bits(GOAL[1])];
    let waypoints = vec![waypoint(b"Center1", b"Center1", goal[0], goal[1])];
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

    let height_map = WorldHeightMap {
        width: 485,
        height: 485,
        data: vec![16; 485 * 485],
        boundaries: vec![(484, 484)],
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
    let ai = ctx.players.players[computer]
        .ai
        .as_mut()
        .expect("a skirmish computer player");
    assert_eq!(ai.kind, oxide_hour_logic::player::AiKind::Skirmish);
    ai.base_center = [
        f32::from_bits(BASE_CENTER[0]),
        f32::from_bits(BASE_CENTER[1]),
    ];
    ai.base_radius = f32::from_bits(DEFENSE_DISTANCE);
    ai.base_center_set = true;
    f(&mut list, &mut ctx, computer);
}

/// The original's circle placement, with the retail compound-assignment
/// order: `base_center + (offset.x*c - offset.y*s)`.
fn retail_position(offset: [f32; 2], angle: f32) -> [f32; 2] {
    let base = [
        f32::from_bits(BASE_CENTER[0]),
        f32::from_bits(BASE_CENTER[1]),
    ];
    let (s, c) = (
        oxide_hour_core::fast_math::x87_sin(angle),
        oxide_hour_core::fast_math::x87_cos(angle),
    );
    [
        base[0] + (offset[0] * c - offset[1] * s),
        base[1] + (offset[1] * c + offset[0] * s),
    ]
}

/// The port's old left-to-right expression, for the discriminating check.
fn left_to_right_position(offset: [f32; 2], angle: f32) -> [f32; 2] {
    let base = [
        f32::from_bits(BASE_CENTER[0]),
        f32::from_bits(BASE_CENTER[1]),
    ];
    let (s, c) = (
        oxide_hour_core::fast_math::x87_sin(angle),
        oxide_hour_core::fast_math::x87_cos(angle),
    );
    [
        base[0] + offset[0] * c - offset[1] * s,
        base[1] + offset[1] * c + offset[0] * s,
    ]
}

#[test]
fn base_defense_placement_adds_the_rounded_offset_to_the_center() {
    with_game(|list, ctx, computer| {
        // Five front placements reach the third left angle, `2 * angleOffset`
        // (0x3F0FB95C for the 15-07-24 site).
        for _ in 0..5 {
            build_ai_base_defense_structure(list, ctx, computer, b"RoundDefense", false).unwrap();
        }
        let goal = [f32::from_bits(GOAL[0]), f32::from_bits(GOAL[1])];
        let base = [
            f32::from_bits(BASE_CENTER[0]),
            f32::from_bits(BASE_CENTER[1]),
        ];
        let mut offset = [goal[0] - base[0], goal[1] - base[1]];
        let length = (offset[0] * offset[0] + offset[1] * offset[1]).sqrt();
        if length != 0.0 {
            offset[0] /= length;
            offset[1] /= length;
        }
        offset[0] *= f32::from_bits(DEFENSE_DISTANCE);
        offset[1] *= f32::from_bits(DEFENSE_DISTANCE);
        let angle_offset =
            2.0 * PI * (STRUCTURE_RADIUS * 4.0 / (2.0 * PI * f32::from_bits(DEFENSE_DISTANCE)));
        let angle = 2.0 * angle_offset;

        let retail = retail_position(offset, angle);
        let left_to_right = left_to_right_position(offset, angle);
        assert_ne!(
            retail[0].to_bits(),
            left_to_right[0].to_bits(),
            "the site must distinguish the two rounding orders"
        );
        assert_eq!(retail[0].to_bits(), 0x4552_95EC);
        assert_eq!(retail[1].to_bits(), 0x44E6_5ACA);

        let entry = &ctx.players.players[computer].build_list[0];
        assert_eq!(entry.template_name, b"RoundDefense");
        assert_eq!(entry.angle, 0.0);
        assert_eq!(entry.location[0].to_bits(), retail[0].to_bits());
        assert_eq!(entry.location[1].to_bits(), retail[1].to_bits());
        assert_ne!(entry.location[0].to_bits(), left_to_right[0].to_bits());
    });
}
