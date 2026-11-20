//! `Thing::getHeightAboveTerrain` caches the height until the object's
//! position is set again (`m_cachedAltitudeAboveTerrain`, Thing.cpp), so
//! `isAboveTerrain` and `isSignificantlyAboveTerrain` in
//! `PhysicsBehavior::update` still see a unit as on the ground in the frame
//! the terrain under it is flattened (PhysicsUpdate.cpp).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Slider
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
    AerodynamicFriction = 0.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
  GeometryHeight = 8.0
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
    for name in ["", "Player_1"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        set(b"playerIsHuman", DictValue::Bool(name == "Player_1"));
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

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![16; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let own = players.players[1].default_team.unwrap();
    let theirs = players.players[0].default_team.unwrap();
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, own, theirs);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn velocity(list: &ObjectList, object: usize) -> [f32; 3] {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::Physics(p) => Some(p.vel),
            _ => None,
        })
        .expect("a physics module")
}

fn set_velocity(list: &mut ObjectList, object: usize, vel: [f32; 3]) {
    for m in &mut list.objects[object].modules {
        if let ModuleState::Physics(p) = &mut m.state {
            p.vel = vel;
        }
    }
}

#[test]
fn physics_keeps_the_cached_height_when_the_ground_is_lowered_under_a_unit() {
    with_game(|list, ctx, own, _theirs| {
        // The ground is at 16 * 0.625 = 10. The unit faces +x and slides
        // sideways, so only the lateral friction of an object on the
        // ground slows it.
        let slider = spawn(list, ctx, b"Slider", own, [100.0, 100.0, 10.0]);
        iron_dunes_logic::partition::update(list, ctx).unwrap();
        set_velocity(list, slider, [0.0, 0.5, 0.0]);
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        let first = velocity(list, slider)[1];
        assert!(
            first > 0.0 && first < 0.5,
            "on the ground, lateral friction slows the slide: {first}"
        );
        // The ground drops to 0 under and around the unit, as
        // `flattenTerrain` lowers it for a new building. 10 is more than
        // the nine frames of gravity (1 a frame here) of
        // `isSignificantlyAboveTerrain`, but the unit has not moved since
        // the height was last asked, so this update still applies ground
        // friction, in the same proportion as before.
        {
            let terrain = ctx.terrain.expect("a terrain");
            let mut lowered = terrain.lowered.borrow_mut();
            for x in 6..=14 {
                for y in 6..=14 {
                    lowered.insert((x, y), 0);
                }
            }
        }
        ctx.frame = 2;
        update_objects(list, ctx).unwrap();
        let second = velocity(list, slider)[1];
        let expected = first * (first / 0.5);
        assert!(
            (second - expected).abs() < 1e-6,
            "the cached height keeps ground friction: {second} against {expected}"
        );
        // Aloft it would not have slowed at all: the air friction is zero.
        assert!(second < first);
    });
}
