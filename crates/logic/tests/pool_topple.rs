// `ToppleUpdate::applyTopplingForce`: a crusher above level 1 topples an
// upright object, unless `KillWhenStartToppling` kills it instead.
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{self, BodyGlobals};
use iron_dunes_logic::destroy::process_destroy_list;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::fx_events::{FxCause, FxEvent};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::topple::{Topple, ToppleState};
use iron_dunes_logic::update::UPDATE_SLEEP_FOREVER;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
FXList FX_Fall
  ViewShake
    Type = SUBTLE
  End
End
FXList FX_Bounce
  ViewShake
    Type = SUBTLE
  End
End
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object Crusher
  KindOf = VEHICLE
  CrusherLevel = 2
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    AllowBouncing = No
    AllowCollideForce = No
  End
End
Object TreeStartKilled
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ToppleUpdate ModuleTag_Topple
    KillWhenStartToppling = Yes
    KillWhenFinishedToppling = Yes
    StumpName = Stump
  End
  Behavior = DestroyDie ModuleTag_Die
  End
End
Object TreeStartTopples
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = ToppleUpdate ModuleTag_Topple
    KillWhenStartToppling = No
    KillWhenFinishedToppling = Yes
    StumpName = Stump
    ToppleFX = FX_Fall
    BounceFX = FX_Bounce
  End
End
Object Stump
  KindOf = IMMOBILE
  VisionRange = 0
  Geometry = SPHERE
  GeometryMajorRadius = 2
  GeometryMinorRadius = 2
  GeometryHeight = 2
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1
    InitialHealth = 1
  End
End
";

fn with_game<F>(f: F)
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
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = iron_dunes_logic::terrain::Terrain::new(&height_map, &[], false);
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn topple_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Topple(_)))
        .expect("a ToppleUpdate")
}

fn topple(list: &ObjectList, object: usize) -> &Topple {
    let module = topple_module(list, object);
    let ModuleState::Topple(t) = &list.objects[object].modules[module].state else {
        unreachable!("a ToppleUpdate");
    };
    t
}

fn set_crusher_velocity(list: &mut ObjectList, object: usize, vel: [f32; 3]) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a PhysicsBehavior");
    let ModuleState::Physics(physics) = &mut list.objects[object].modules[module].state else {
        unreachable!("a PhysicsBehavior");
    };
    physics.vel = vel;
}

/// A level-2 crusher overlapping an upright tree by five, moving east at
/// ten, so the tree's direction is east and its speed is ten.
fn crusher_and_tree(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    tree_name: &[u8],
) -> (usize, usize) {
    let crusher = new_object(list, ctx, template(ctx, b"Crusher"), None, 0).unwrap();
    let tree = new_object(list, ctx, template(ctx, tree_name), None, 0).unwrap();
    list.objects[crusher].position = [100.0, 100.0, 0.0];
    list.objects[tree].position = [105.0, 100.0, 0.0];
    set_crusher_velocity(list, crusher, [10.0, 0.0, 0.0]);
    (crusher, tree)
}

#[test]
fn kill_when_start_toppling_kills_without_starting_the_fall() {
    with_game(|list, ctx| {
        let (_, tree) = crusher_and_tree(list, ctx, b"TreeStartKilled");
        let (conditions, orientation) = (
            list.objects[tree].module_conditions,
            list.objects[tree].orientation,
        );
        let objects = list.objects.len();

        partition::update(list, ctx).unwrap();

        assert!(list.objects[tree].effectively_dead);
        assert_eq!(body::health(&list.objects[tree]), 0.0);
        assert_ne!(list.objects[tree].status & OBJECT_STATUS_DESTROYED, 0);
        // `applyTopplingForce` returns before the direction, fall, TOPPLED
        // condition and stump: the object is killed upright.
        assert_eq!(list.objects[tree].module_conditions, conditions);
        assert_eq!(list.objects[tree].orientation, orientation);
        assert_eq!(topple(list, tree).state, ToppleState::Upright);
        assert_eq!(topple(list, tree).topple_direction, [0.0; 3]);
        assert_eq!(list.objects.len(), objects, "no stump");

        // It was put back to sleep before `Object::kill`.
        let module = topple_module(list, tree);
        assert_eq!(
            list.objects[tree].modules[module]
                .update
                .expect("an update module")
                .next_call_frame(),
            UPDATE_SLEEP_FOREVER
        );

        // `DestroyDie` leaves it in the list until the end of the frame.
        let id = list.objects[tree].id;
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.objects[tree].id, INVALID_ID);
        assert!(list.objects.iter().all(|o| o.id != id));
    });
}

#[test]
fn without_kill_when_start_toppling_the_crusher_starts_the_fall() {
    with_game(|list, ctx| {
        let (_, tree) = crusher_and_tree(list, ctx, b"TreeStartTopples");
        let conditions = list.objects[tree].module_conditions;
        let objects = list.objects.len();

        partition::update(list, ctx).unwrap();

        assert!(!list.objects[tree].effectively_dead);
        assert_eq!(body::health(&list.objects[tree]), 100.0);
        assert_eq!(topple(list, tree).state, ToppleState::Falling);
        assert_ne!(list.objects[tree].module_conditions, conditions);
        assert_eq!(topple(list, tree).topple_direction, [1.0, 0.0, 0.0]);
        assert!((topple(list, tree).angular_velocity - 2.0).abs() < 1e-6);
        assert!((topple(list, tree).angular_acceleration - 0.1).abs() < 1e-6);
        // The tree leaves a stump where it stood.
        assert_eq!(list.objects.len(), objects + 1);
    });
}

/// The topple FX the frame recorded for the client, by name.
fn topple_fx(list: &ObjectList, ctx: &NewObjectContext<'_>) -> Vec<Vec<u8>> {
    list.fx_events
        .iter()
        .filter_map(|e| match e {
            FxEvent::Fx {
                fx,
                cause: FxCause::Topple,
                ..
            } => Some(ctx.name_keys.key_to_name(*fx).expect("a name").to_vec()),
            _ => None,
        })
        .collect()
}

#[test]
fn a_fall_records_its_topple_fx_and_a_fast_bounce_its_bounce_fx() {
    with_game(|list, ctx| {
        let (_, tree) = crusher_and_tree(list, ctx, b"TreeStartTopples");

        // `applyTopplingForce`: `doFXObj(m_toppleFX)` once, at the start.
        partition::update(list, ctx).unwrap();
        assert_eq!(topple_fx(list, ctx), vec![b"FX_Fall".to_vec()]);

        // `update`: a bounce at the limit fast enough (at least 0.03 after
        // it) plays `m_bounceFX`; a slower one bounces silently, and no
        // other frame plays any.
        let (mut loud, mut quiet) = (0, 0);
        for _ in 0..200 {
            let before = topple(list, tree).angular_velocity;
            update_objects(list, ctx).unwrap();
            let after = topple(list, tree).angular_velocity;
            let fx = topple_fx(list, ctx);
            if before > 0.0 && after.abs() >= 0.03 && after < 0.0 {
                assert_eq!(fx, vec![b"FX_Bounce".to_vec()]);
                loud += 1;
            } else {
                assert!(fx.is_empty(), "no FX: {fx:?} at {before} -> {after}");
                quiet += usize::from(before > 0.0 && after < 0.0);
            }
            if topple(list, tree).state == ToppleState::Down {
                break;
            }
        }
        assert!(loud > 0, "loud {loud}, quiet {quiet}");
    });
}

/// `GameClient::notifyTerrainObjectMoved` for the client's tree buffer.
fn terrain_moves(list: &ObjectList) -> Vec<(u32, [f32; 3], f32, u8)> {
    list.fx_events
        .iter()
        .filter_map(|e| match *e {
            FxEvent::TerrainObjectMoved {
                object,
                position,
                radius,
                crusher_level,
                ..
            } => Some((object, position, radius, crusher_level)),
            _ => None,
        })
        .collect()
}

#[test]
fn a_vehicle_changing_its_integer_position_tells_the_terrain_and_an_immobile_one_does_not() {
    with_game(|list, ctx| {
        let crusher = new_object(list, ctx, template(ctx, b"Crusher"), None, 0).unwrap();
        let tree = new_object(list, ctx, template(ctx, b"TreeStartTopples"), None, 0).unwrap();
        iron_dunes_logic::object::set_position(list, ctx, crusher, [100.0, 100.0, 0.0]).unwrap();
        iron_dunes_logic::object::set_position(list, ctx, tree, [200.0, 100.0, 0.0]).unwrap();
        let id = list.objects[crusher].id;
        assert_eq!(terrain_moves(list), vec![(id, [100.0, 100.0, 0.0], 5.0, 2)]);
        list.fx_events.clear();
        // Within the same integer position: no call.
        iron_dunes_logic::object::set_position(list, ctx, crusher, [100.25, 100.0, 0.0]).unwrap();
        assert!(terrain_moves(list).is_empty());
        iron_dunes_logic::object::set_position(list, ctx, crusher, [101.0, 100.0, 0.0]).unwrap();
        assert_eq!(terrain_moves(list).len(), 1);
    });
}
