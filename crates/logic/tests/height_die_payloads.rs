// `HeightDieUpdate::update`: after its initial delay and outside a
// container, an object dies once it is below the target height above the
// ground, the layer under it or the tallest structure in its bounding
// sphere. The stock CarpetBomb, EMPPulseBomb and NeutronMissile values come
// from their HeightDieUpdate blocks; the module data parser is
// `crates/game-data/src/module/update.rs`.
//
// Most tests drive the ported update directly through its module state; the
// last two spawn real objects and run `GameLogic`'s frame loop, so the
// `ModuleState` constructor and `frame::update_module` dispatch are
// exercised too.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::module::{HeightDieUpdateModuleData, ModuleData};
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::projectile::{height_die_update, HeightDieState};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::update::UPDATE_SLEEP_NONE;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object CarpetBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 1.0
    InitialDelay = 0
    SnapToGroundOnDeath = No
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object CarpetBombSnap
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 1.0
    InitialDelay = 0
    SnapToGroundOnDeath = Yes
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object DiveBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 1.0
    OnlyWhenMovingDown = Yes
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object RisingBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 20.0
    OnlyWhenMovingDown = No
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object StructureBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 1.0
    TargetHeightIncludesStructures = Yes
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object DelayedBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 1.0
    InitialDelay = 1000
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object TallStructure
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Geometry = BOX
  GeometryMajorRadius = 10.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 50.0
End
Object EMPPulseBomb
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 15.0
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
Object NeutronMissile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HeightDieUpdate ModuleTag_HeightDie
    TargetHeight = 100.0
    OnlyWhenMovingDown = Yes
    SnapToGroundOnDeath = Yes
    InitialDelay = 1000
  End
  Geometry = SPHERE
  GeometryMajorRadius = 1.0
  GeometryHeight = 1.0
End
";

/// A one-player game on flat terrain at z = 0.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Human"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn height_data(ctx: &NewObjectContext<'_>, template: &[u8]) -> HeightDieUpdateModuleData {
    let thing = &ctx.things.templates[ctx.things.find_index(template).expect("a template")];
    thing
        .behavior_modules
        .iter()
        .find_map(|nugget| match &ctx.things.module_data[nugget.data].data {
            ModuleData::HeightDieUpdate(data) => Some(data.clone()),
            _ => None,
        })
        .expect("a HeightDieUpdate")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    data: &HeightDieUpdateModuleData,
    state: &mut HeightDieState,
) {
    // `GameLogic::update` runs `PartitionManager::update` after the module
    // updates, so a teleported object is in its cells by the next update.
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    let sleep = height_die_update(list, ctx, object, data, state).unwrap();
    assert_eq!(sleep, UPDATE_SLEEP_NONE);
}

#[test]
fn carpet_bomb_dies_below_its_target_height_and_stays_put_without_snapping() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"CarpetBomb");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"CarpetBomb", [100.0, 100.0, 2.0]);

        update(list, ctx, bomb, &data, &mut state);
        assert!(
            !list.objects[bomb].effectively_dead,
            "z = 2.0 is above TargetHeight 1.0"
        );
        assert_eq!(state.last_position, [100.0, 100.0, 2.0]);

        set_position(list, ctx, bomb, [100.0, 100.0, 0.5]).unwrap();
        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.5]);
        assert!(state.has_died);
        assert_eq!(state.last_position, [100.0, 100.0, 0.5]);
    });
}

#[test]
fn snap_to_ground_on_death_moves_the_corpse_to_the_terrain_before_the_kill() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"CarpetBombSnap");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"CarpetBombSnap", [100.0, 100.0, 0.5]);

        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.0]);
        assert!(state.has_died);
        assert_eq!(state.last_position, [100.0, 100.0, 0.0]);
    });
}

#[test]
fn an_underground_bomb_snaps_to_the_ground_even_without_snap_to_ground() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"CarpetBomb");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"CarpetBomb", [100.0, 100.0, -5.0]);

        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.0]);
    });
}

#[test]
fn a_contained_bomb_waits_and_remembers_its_position() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"CarpetBomb");
        let container = spawn(list, ctx, b"TallStructure", [100.0, 100.0, 0.0]);
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"CarpetBomb", [100.0, 100.0, 0.5]);
        list.objects[bomb].contained_by = Some(container);

        update(list, ctx, bomb, &data, &mut state);
        assert!(!list.objects[bomb].effectively_dead);
        assert_eq!(state.last_position, [100.0, 100.0, 0.5]);

        list.objects[bomb].contained_by = None;
        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
    });
}

#[test]
fn only_when_moving_down_compares_with_the_previous_frame() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"DiveBomb");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"DiveBomb", [100.0, 100.0, 11.0]);
        state.last_position = [100.0, 100.0, 10.0];

        update(list, ctx, bomb, &data, &mut state);
        assert!(
            !list.objects[bomb].effectively_dead,
            "z = 11.0 is not below the previous z = 10.0"
        );
        assert_eq!(state.last_position, [100.0, 100.0, 11.0]);

        set_position(list, ctx, bomb, [100.0, 100.0, 0.5]).unwrap();
        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
        assert!(state.has_died);
    });
}

#[test]
fn without_only_when_moving_down_an_object_dies_while_rising() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"RisingBomb");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"RisingBomb", [100.0, 100.0, 19.0]);
        state.last_position = [100.0, 100.0, 10.0];

        update(list, ctx, bomb, &data, &mut state);
        assert!(
            list.objects[bomb].effectively_dead,
            "z = 19.0 is rising but still below TargetHeight 20.0"
        );
    });
}

#[test]
fn structures_replace_the_target_height_when_they_are_taller() {
    with_game(|list, ctx| {
        let structure = spawn(list, ctx, b"TallStructure", [100.0, 100.0, 0.0]);
        assert_eq!(
            list.objects[structure].geometry.height, 50.0,
            "the structure is 50 high"
        );
        let data = height_data(ctx, b"StructureBomb");

        let mut below = HeightDieState::default();
        let low = spawn(list, ctx, b"StructureBomb", [100.0, 100.0, 49.0]);
        update(list, ctx, low, &data, &mut below);
        assert!(
            list.objects[low].effectively_dead,
            "z = 49.0 is below the structure's height of 50.0"
        );

        let mut above = HeightDieState::default();
        let high = spawn(list, ctx, b"StructureBomb", [100.0, 100.0, 51.0]);
        update(list, ctx, high, &data, &mut above);
        assert!(
            !list.objects[high].effectively_dead,
            "z = 51.0 is above the structure's height of 50.0"
        );
    });
}

#[test]
fn initial_delay_blocks_the_kill_until_its_thirtieth_frame() {
    with_game(|list, ctx| {
        let data = height_data(ctx, b"DelayedBomb");
        assert_eq!(data.initial_delay, 30, "1000 ms is 30 logic frames");
        let mut state = HeightDieState::default();
        let bomb = spawn(list, ctx, b"DelayedBomb", [100.0, 100.0, 0.5]);

        ctx.frame = 0;
        update(list, ctx, bomb, &data, &mut state);
        assert_eq!(state.earliest_death_frame, 30);
        assert!(!list.objects[bomb].effectively_dead);

        for frame in 1..30 {
            ctx.frame = frame;
            update(list, ctx, bomb, &data, &mut state);
            assert!(
                !list.objects[bomb].effectively_dead,
                "frame {frame} is before the earliest death frame 30"
            );
        }

        ctx.frame = 30;
        update(list, ctx, bomb, &data, &mut state);
        assert!(list.objects[bomb].effectively_dead);
    });
}

#[test]
fn stock_height_die_values_are_read_from_ini() {
    with_game(|list, ctx| {
        let emp = height_data(ctx, b"EMPPulseBomb");
        assert_eq!(emp.target_height_above_terrain, 15.0);
        assert!(!emp.target_height_includes_structures);
        assert!(!emp.only_when_moving_down);
        assert!(!emp.snap_to_ground_on_death);
        assert_eq!(emp.initial_delay, 0);

        let neutron = height_data(ctx, b"NeutronMissile");
        assert_eq!(neutron.target_height_above_terrain, 100.0);
        assert!(!neutron.target_height_includes_structures);
        assert!(neutron.only_when_moving_down);
        assert!(neutron.snap_to_ground_on_death);
        assert_eq!(neutron.initial_delay, 30);

        // A stock-height bomb dies when the same update runs on a real
        // object, not merely when its data parses.
        let bomb = spawn(list, ctx, b"EMPPulseBomb", [100.0, 100.0, 14.0]);
        let mut state = HeightDieState::default();
        update(list, ctx, bomb, &emp, &mut state);
        assert!(list.objects[bomb].effectively_dead);
    });
}

#[test]
fn a_carpet_bomb_dies_through_its_module_in_the_frame_loop() {
    with_game(|list, ctx| {
        let bomb = spawn(list, ctx, b"CarpetBomb", [100.0, 100.0, 0.5]);
        // `registerObject` wakes a module that set no wake frame on the
        // next frame, frame 1 at the start; the module updates there.
        ctx.frame = 1;
        frame::update_objects(list, ctx).unwrap();
        assert!(
            list.objects[bomb].effectively_dead,
            "the constructed HeightDieUpdate module runs by the first frame"
        );
        assert_eq!(list.objects[bomb].position, [100.0, 100.0, 0.5]);
    });
}

#[test]
fn the_stock_neutron_missile_height_die_waits_out_its_initial_delay_in_the_frame_loop() {
    with_game(|list, ctx| {
        let bomb = spawn(list, ctx, b"NeutronMissile", [100.0, 100.0, 50.0]);
        ctx.frame = 1;
        frame::update_objects(list, ctx).unwrap();
        assert_eq!(
            ctx.frame, 2,
            "the first update starts the 30-frame delay at frame 1"
        );
        assert!(!list.objects[bomb].effectively_dead);

        while ctx.frame < 31 {
            frame::update_objects(list, ctx).unwrap();
        }
        assert!(
            !list.objects[bomb].effectively_dead,
            "frame 30 is still before the earliest death frame 31"
        );
        // The delay's early returns skip the last-position update, exactly
        // as the original's do; frame 31 is the first that records it.
        frame::update_objects(list, ctx).unwrap();
        assert!(
            !list.objects[bomb].effectively_dead,
            "the missile has not moved down yet"
        );
        // `OnlyWhenMovingDown` compares this frame with the last one.
        set_position(list, ctx, bomb, [100.0, 100.0, 0.5]).unwrap();
        frame::update_objects(list, ctx).unwrap();
        assert!(
            list.objects[bomb].effectively_dead,
            "the stock 1000 ms InitialDelay has passed and the missile is falling"
        );
        assert_eq!(
            list.objects[bomb].position,
            [100.0, 100.0, 0.0],
            "SnapToGroundOnDeath applies before the kill"
        );
    });
}
