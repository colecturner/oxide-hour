//! Wave 082: the retail build defines INFANTRY_MOVES_THROUGH_INFANTRY, so
//! two infantry units crossing never block each other, whatever the dot of
//! their facing vectors.  The collision oracle for 18-13-02 844,
//! 05-01-50 931 and 00-31-22 1351 logs the infantry pair and returns
//! blocked 0 without reaching the crossing dot test.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, LocomotorGoalType, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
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
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 8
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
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

#[test]
fn crossing_infantry_do_not_block_each_other() {
    with_game(|list, ctx, human| {
        let team = team(ctx, human);
        // 05-01-50 frame 931: 433 and 423 are 19.8317 apart, within their
        // 10 + 10 bounding circles, facing 20 degrees apart (dot 0.9375).
        let a = spawn(list, ctx, b"Rifleman", team, [400.0, 400.0, 0.0]);
        let b = spawn(list, ctx, b"Rifleman", team, [395.25, 398.43, 0.0]);
        set_orientation(list, ctx, a, f32::from_bits(0x4015_AC23)).unwrap();
        set_orientation(list, ctx, b, f32::from_bits(0x3FFD_D82E)).unwrap();
        for object in [a, b] {
            let module = pathfind::ai_module(list, object).expect("an AI module");
            let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
                unreachable!("an AI module");
            };
            ai.is_moving = true;
            ai.locomotor_goal = LocomotorGoalType::PositionOnPath;
            ai.machine.as_mut().expect("a machine").state = AiStateId::Busy;
            ai.is_blocked = false;
            ai.blocked_frames = 0;
            ai.can_path_through_units = false;
            ai.ignore_collisions_until = 0;
        }
        // Let the transform changes dirty the partition, then run the
        // contact pass at the end of the frame.
        partition::update(list, ctx).unwrap();
        for object in [a, b] {
            let module = pathfind::ai_module(list, object).expect("an AI module");
            let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
                unreachable!("an AI module");
            };
            assert!(
                !ai.is_blocked,
                "object {object} was blocked by crossing infantry"
            );
        }
        // The old crossing test would have blocked: the facing dot is
        // well above 0.25.
        let (sa, ca) = iron_dunes_core::fast_math::x87_sin_cos(f32::from_bits(0x4015_AC23));
        let (sb, cb) = iron_dunes_core::fast_math::x87_sin_cos(f32::from_bits(0x3FFD_D82E));
        let dot = ca * cb + sa * sb;
        assert!(dot > 0.25, "facing dot {dot} is not the crossing case");
    });
}
