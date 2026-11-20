// Wave 064: `PhysicsBehavior`'s constructor wakes its update module for the
// next frame (`reference/ea-PhysicsUpdate.cpp:72,234-236`), in the physics
// phase, as `RailroadBehavior` inherits it
// (`reference/ea-RailroadGuideAIUpdate.cpp:105-106`).
//
// The wake frame puts the new module behind a same-frame factory's
// production module in GameLogic's sleepy heap. Before this, a produced
// worker's physics module carried the creation frame's priority, pushed
// itself ahead of the factory's production module during that module's own
// update, and the heap's `rebalanceSleepyUpdate(0)` then rebalanced the
// wrong entry: the second of two workers due in the same frame slipped to
// the next one. The Golden replay's frame-240 pair of GLA workers and its
// frame-300 CRC exposed it.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_logic::update::Phase;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Walker
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

fn with_game<F>(frame: u32, f: F)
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
    let height_map = WorldHeightMap {
        width: 40,
        height: 40,
        data: vec![0; 40 * 40],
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
        frame,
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

fn physics_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Physics(_)))
        .expect("a physics module")
}

fn set_velocity(list: &mut ObjectList, object: usize, vel: [f32; 3]) {
    let module = physics_module(list, object);
    let ModuleState::Physics(p) = &mut list.objects[object].modules[module].state else {
        unreachable!("a physics module")
    };
    p.vel = vel;
}

#[test]
fn a_new_physics_module_wakes_next_frame_in_the_physics_phase() {
    with_game(7, |list, ctx| {
        let template = ctx.things.find_index(b"Walker").expect("a Walker");
        let object = new_object(list, ctx, template, None, 0).unwrap();
        set_position(list, ctx, object, [100.0, 100.0, 0.0]).unwrap();
        set_velocity(list, object, [1.0, 0.0, 0.0]);
        let module = physics_module(list, object);
        let update = list.objects[object].modules[module]
            .update
            .expect("a scheduled update");
        assert_eq!(update.next_call_frame(), 8, "made at frame 7");
        assert_eq!(update.phase(), Phase::Physics as u32);
        assert!(
            list.sleepy_updates
                .heap
                .iter()
                .any(|at| at.object == object && at.module == module),
            "the physics module is in the sleepy heap"
        );

        // The creation frame does not integrate it.
        let before = list.objects[object].position;
        update_objects(list, ctx).unwrap();
        assert_eq!(ctx.frame, 8);
        assert_eq!(list.objects[object].position, before);

        // The next frame does.
        update_objects(list, ctx).unwrap();
        assert_ne!(list.objects[object].position, before);
    });
}

#[test]
fn a_physics_module_made_at_frame_zero_wakes_on_frame_one() {
    // The startup path: `registerObject` treats frame 0 as frame 1, and the
    // constructor's next-frame wake is frame 1 as well.
    with_game(0, |list, ctx| {
        let template = ctx.things.find_index(b"Walker").expect("a Walker");
        let object = new_object(list, ctx, template, None, 0).unwrap();
        let module = physics_module(list, object);
        let update = list.objects[object].modules[module]
            .update
            .expect("a scheduled update");
        assert_eq!(update.next_call_frame(), 1);
        assert_eq!(update.phase(), Phase::Physics as u32);
    });
}
