// `DynamicShroudClearingRangeUpdate`'s constructor captures
// `Object::getShroudClearingRange`. A structure still under construction
// contributes only its bounding-circle radius, not its template's full
// clearing range; a template's `-1` clearing range is its vision range,
// and no controlling player keeps the constructor's 200 default.
//
// `module.rs` calls `ShroudRange::new_from_object` with the creation
// status, geometry and controller presence, so this is the production
// constructor's state.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{
    new_object, NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::shroud_range::{native_clearing_range, ShroudRange, ShroudRangeState};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Outpost
  KindOf = STRUCTURE IMMOBILE
  ShroudClearingRange = 100
  VisionRange = 77
  Geometry = BOX
  GeometryMajorRadius = 3
  GeometryMinorRadius = 4
  GeometryHeight = 10
  Behavior = DynamicShroudClearingRangeUpdate ModuleTag_Shroud
    GrowDelay = 0
    GrowTime = 300
    ShrinkDelay = 600
    ShrinkTime = 300
    FinalVision = 10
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn shroud_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::ShroudRange(_)))
        .expect("a DynamicShroudClearingRangeUpdate")
}

fn shroud_state(list: &ObjectList, object: usize) -> &ShroudRange {
    let module = shroud_module(list, object);
    let ModuleState::ShroudRange(state) = &list.objects[object].modules[module].state else {
        unreachable!("a DynamicShroudClearingRangeUpdate");
    };
    state
}

/// A BOX with major 3 and minor 4 has a bounding circle of 5 while under
/// construction, where the template's clearing range is 100; the production
/// constructor must capture the former.
#[test]
fn an_under_construction_object_captures_its_bounding_circle() {
    with_game(|list, ctx| {
        let outpost = template(ctx, b"Outpost");
        let made = new_object(list, ctx, outpost, None, OBJECT_STATUS_UNDER_CONSTRUCTION).unwrap();
        let template_range = ctx.things.templates[outpost].shroud_clearing_range;
        assert_eq!(template_range, 100.0);
        let captured = shroud_state(list, made);
        assert_eq!(captured.native_clearing_range, 5.0);
        assert_eq!(captured.state, ShroudRangeState::NotStartedYet);
        assert_eq!(captured.current_clearing_range, 0.0);

        // The object is registered on frame 1; the first update grows by
        // the captured native range over the grow time (300 ms, 9 frames).
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[made].shroud_clearing_range, 100.0);
        update_objects(list, ctx).unwrap();
        let state = shroud_state(list, made);
        assert_eq!(state.state, ShroudRangeState::Growing);
        assert!(
            (state.current_clearing_range - 5.0 / 9.0).abs() < 1e-4,
            "{}",
            state.current_clearing_range
        );
        assert!(
            (list.objects[made].shroud_clearing_range - 5.0 / 9.0).abs() < 1e-4,
            "{}",
            list.objects[made].shroud_clearing_range
        );
    });
}

#[test]
fn the_native_range_follows_the_objects_clearing_range() {
    with_game(|_list, ctx| {
        let geometry = &ctx.things.templates[template(ctx, b"Outpost")].geometry;
        // Object::getShroudClearingRange's ordinary case.
        assert_eq!(native_clearing_range(100.0, 77.0, geometry, 0, true), 100.0);
        // A template's -1 clearing range becomes the vision range.
        assert_eq!(native_clearing_range(-1.0, 77.0, geometry, 0, true), 77.0);
        // Under construction it is the bounding circle instead.
        assert_eq!(
            native_clearing_range(
                100.0,
                77.0,
                geometry,
                OBJECT_STATUS_UNDER_CONSTRUCTION,
                true
            ),
            5.0
        );
        // No controlling player: the constructor returns before capture,
        // keeping its 200 default.
        assert_eq!(
            native_clearing_range(100.0, 77.0, geometry, 0, false),
            200.0
        );
    });
}
