// `PhysicsBehavior::update` on an object that sticks to the terrain's
// slope: `Thing::setPosition` and `setOrientation` align its transform on
// the terrain (`Thing.cpp:136-244`), and the update integrates that
// transform and writes it back (`PhysicsUpdate.cpp:652, 762-825`). The
// original has no `STICK_TO_TERRAIN_SLOPE` branch in the update, so a
// moving object keeps the tilt it was given and is not aligned again on
// the ground under its new position.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::physics::Physics;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::UPDATE_SLEEP_FOREVER;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object SlopeObject
  KindOf = STICK_TO_TERRAIN_SLOPE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
";

/// The ground rises 0.625 world units a world unit along x (with a step
/// every other cell): the height map is 16 + cell x, and `MAP_HEIGHT_SCALE`
/// is 10 / 16. At (100, 100) the object is on height-map cell 10, so the
/// ground is 26 * 0.625 = 16.25.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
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
    let mut heights = vec![0u8; 40 * 40];
    for y in 0..40 {
        for x in 0..40 {
            // A step every other cell: the normal, and so the aligned tilt,
            // changes inside the cell the object starts in.
            heights[y * 40 + x] = (16 + x + if x % 2 == 1 { 2 } else { 0 }) as u8;
        }
    }
    let height_map = WorldHeightMap {
        width: 40,
        height: 40,
        data: heights,
        boundaries: vec![(39, 39)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        frame: 1,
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
    f(&mut list, &mut ctx);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, pos: [f32; 3]) -> usize {
    let template = ctx.things.find_index(b"SlopeObject").expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn physics_state(list: &ObjectList, object: usize) -> &Physics {
    let module = physics_module(list, object);
    let ModuleState::Physics(p) = &list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p
}

fn set_velocity(list: &mut ObjectList, object: usize, vel: [f32; 3]) {
    let module = physics_module(list, object);
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p.vel = vel;
}

#[test]
fn a_tilted_object_moves_and_keeps_its_aligned_transform() {
    with_game(|list, ctx| {
        let angle = 0.0;
        let object = spawn(list, ctx, [100.0, 100.0, 0.0]);
        set_orientation(list, ctx, object, angle).unwrap();
        // `setPosition` and `setOrientation` left it on the ground at cell
        // 10: (16 + 10) * 10 / 16.
        assert_eq!(list.objects[object].position, [100.0, 100.0, 16.25]);
        assert_eq!(list.objects[object].orientation, angle);
        let rotation = list.objects[object].rotation.expect("an aligned rotation");
        assert_ne!(rotation[0][2], 0.0, "it is tilted to the slope");
        set_velocity(list, object, [1.0, 0.0, 0.0]);
        // `PhysicsBehavior`'s constructor wakes next frame, as retail's
        // `setWakeFrame(getObject(), UPDATE_SLEEP_NONE)` does; the frame the
        // object is made in does not integrate it.
        update_objects(list, ctx).unwrap();

        update_objects(list, ctx).unwrap();

        // The direction is the aligned x axis' 2D part, which points along
        // +x, so the velocity is forward and loses its 0.15 share before
        // the position moves.
        let x = 100.0 + (1.0f32 - 0.15);
        let expected_z = ctx.terrain.unwrap().ground_height(x, 100.0);
        assert_eq!(list.objects[object].position, [x, 100.0, expected_z]);
        assert_eq!(in_physics(list, object, |p| p.vel), [1.0 - 0.15, 0.0, 0.0]);
        // The update moves the transform it was given; it does not align
        // it on the terrain again, so the tilt is exactly the one from
        // `setOrientation` even though the ground rose under it.
        assert_eq!(list.objects[object].rotation, Some(rotation));
        assert_eq!(list.objects[object].orientation, angle);
    });
}

fn in_physics<T>(list: &ObjectList, object: usize, f: impl FnOnce(&Physics) -> T) -> T {
    f(physics_state(list, object))
}

#[test]
fn an_object_at_rest_tilted_on_a_slope_sleeps_on_the_ground() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 0.0]);
        set_orientation(list, ctx, object, 0.0).unwrap();
        let rotation = list.objects[object].rotation.expect("an aligned rotation");
        // The physics update the constructor woke for the next frame.
        update_objects(list, ctx).unwrap();

        update_objects(list, ctx).unwrap();

        // Gravity's pull is taken back by the ground under it; with no
        // velocity left it sleeps forever.
        assert_eq!(list.objects[object].position, [100.0, 100.0, 16.25]);
        assert_eq!(list.objects[object].rotation, Some(rotation));
        assert_eq!(in_physics(list, object, |p| p.vel), [0.0; 3]);
        let module = physics_module(list, object);
        assert_eq!(
            list.objects[object].modules[module]
                .update
                .expect("a scheduled update")
                .next_call_frame(),
            UPDATE_SLEEP_FOREVER
        );
    });
}

#[test]
fn turning_a_tilted_object_keeps_its_ground_alignment_for_the_next_update() {
    with_game(|list, ctx| {
        let object = spawn(list, ctx, [100.0, 100.0, 0.0]);
        // `Thing::setOrientation` keeps the cached position but rebuilds
        // the transform at the new angle, still aligned on the slope.
        set_orientation(list, ctx, object, 1.1).unwrap();
        let rotation = list.objects[object].rotation.expect("an aligned rotation");
        assert_eq!(list.objects[object].position, [100.0, 100.0, 16.25]);
        set_velocity(list, object, [1.0, 0.0, 0.0]);
        // The physics update the constructor woke for the next frame.
        update_objects(list, ctx).unwrap();

        update_objects(list, ctx).unwrap();

        // It moves along the turned x axis and takes the ground under the
        // new position; the update does not rebuild the tilt at that new
        // place (the transform is only kept).
        let position = list.objects[object].position;
        assert_ne!(position[0], 100.0);
        assert_eq!(
            position[2],
            ctx.terrain.unwrap().ground_height(position[0], position[1])
        );
        assert_eq!(list.objects[object].rotation, Some(rotation));
        assert_eq!(list.objects[object].orientation, 1.1);
    });
}
