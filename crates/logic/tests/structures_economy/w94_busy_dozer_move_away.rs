// `DozerAIUpdate::aiDoCommand`'s `AICMD_MOVE_AWAY_FROM_UNIT`: a dozer with
// a current task ignores a move-away from a non-dozer; a dozer as the other
// unit still makes it move, and an idle dozer always moves
// (`reference/ea-DozerAIUpdate.cpp:2358-2375`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_away_from_unit;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{DozerAction, DozerBuildTask, DozerPrimary, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, LAYER_GROUND,
};
use oxide_hour_logic::pathfind::path::Path;
use oxide_hour_logic::pathfind::{self, ai_module};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  MinSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Walker
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 17.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 15.0
End
Object Builder
  Behavior = DozerAIUpdate ModuleTag_AI
  End
  KindOf = DOZER
  Locomotor = SET_NORMAL Legs
  Geometry = BOX
  GeometryMajorRadius = 17.0
  GeometryMinorRadius = 10.0
  GeometryHeight = 15.0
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
    for name in ["", "Player_1"] {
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
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![16; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).unwrap();
    let team = ctx.players.players[1].default_team.unwrap();
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

/// The mover's path runs northeast from the dozer's cell, as an exit path
/// does; move-away needs that path.
fn set_mover_path(list: &mut ObjectList, mover: usize) {
    let module = ai_module(list, mover).unwrap();
    let mut path = Path::default();
    path.prepend_node([305.0, 305.0, 0.0], LAYER_GROUND);
    path.prepend_node([205.0, 205.0, 0.0], LAYER_GROUND);
    let first = path.first().unwrap();
    let last = path.last().unwrap();
    path.set_next_optimized(first, Some(last));
    path.is_optimized = true;
    match &mut list.objects[mover].modules[module].state {
        ModuleState::Ai(ai) => ai.path = Some(path),
        _ => unreachable!("an AI module"),
    }
}

fn busy(list: &mut ObjectList, dozer: usize, target: oxide_hour_logic::object::ObjectId) {
    let module = ai_module(list, dozer).unwrap();
    let ModuleState::Ai(ai) = &mut list.objects[dozer].modules[module].state else {
        unreachable!("an AI module")
    };
    let d = ai.dozer.as_mut().expect("a dozer's primary machine");
    d.build_task = Some(DozerBuildTask {
        target,
        order_frame: 0,
        dock_start: [205.0, 205.0, 0.0],
        dock_action: [205.0, 205.0, 0.0],
        dock_end: [205.0, 205.0, 0.0],
    });
    d.primary = DozerPrimary::Build(DozerAction::BuildAtDock);
}

fn is_moving_away(list: &ObjectList, object: usize) -> bool {
    let module = ai_module(list, object).unwrap();
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    ai.machine.as_ref().is_some_and(|m| m.temporary.is_some()) && ai.path.is_some()
}

#[test]
fn a_busy_dozer_ignores_move_away_from_a_non_dozer() {
    with_game(|list, ctx| {
        let dozer = spawn(list, ctx, b"Builder", [205.0, 205.0, 0.0]);
        let mover = spawn(list, ctx, b"Walker", [305.0, 305.0, 0.0]);
        update_objects(list, ctx).unwrap();
        set_mover_path(list, mover);
        busy(list, dozer, list.objects[mover].id);
        let module = ai_module(list, dozer).unwrap();
        ai_move_away_from_unit(list, ctx, dozer, module, mover).unwrap();
        let ModuleState::Ai(ai) = &list.objects[dozer].modules[module].state else {
            unreachable!("an AI module")
        };
        assert!(ai.path.is_none());
        assert!(ai.machine.as_ref().is_none_or(|m| m.temporary.is_none()));
    });
}

#[test]
fn a_busy_dozer_still_moves_away_from_another_dozer() {
    with_game(|list, ctx| {
        let dozer = spawn(list, ctx, b"Builder", [205.0, 205.0, 0.0]);
        let other = spawn(list, ctx, b"Builder", [305.0, 305.0, 0.0]);
        update_objects(list, ctx).unwrap();
        set_mover_path(list, other);
        busy(list, dozer, INVALID_ID);
        let module = ai_module(list, dozer).unwrap();
        ai_move_away_from_unit(list, ctx, dozer, module, other).unwrap();
        assert!(is_moving_away(list, dozer));
    });
}

#[test]
fn an_idle_dozer_moves_away_from_a_non_dozer() {
    with_game(|list, ctx| {
        let dozer = spawn(list, ctx, b"Builder", [205.0, 205.0, 0.0]);
        let mover = spawn(list, ctx, b"Walker", [305.0, 305.0, 0.0]);
        update_objects(list, ctx).unwrap();
        set_mover_path(list, mover);
        let module = ai_module(list, dozer).unwrap();
        ai_move_away_from_unit(list, ctx, dozer, module, mover).unwrap();
        assert!(is_moving_away(list, dozer));
    });
}

/// `AIMoveOutOfTheWayState::computePath`: a stuck unit moving out of the
/// way paths through units from then on, and `setCanPathThroughUnits(true)`
/// clears the stuck flag (`AIUpdate.h`), so a state entered next (an
/// attack's pursuit, say) does not see it stuck.
#[test]
fn a_stuck_unit_moving_out_of_the_way_is_no_longer_stuck_once_it_paths_through_units() {
    with_game(|list, ctx| {
        let walker = spawn(list, ctx, b"Walker", [205.0, 205.0, 0.0]);
        let mover = spawn(list, ctx, b"Walker", [305.0, 305.0, 0.0]);
        update_objects(list, ctx).unwrap();
        set_mover_path(list, mover);
        let module = ai_module(list, walker).unwrap();
        ai_move_away_from_unit(list, ctx, walker, module, mover).unwrap();
        assert!(is_moving_away(list, walker));
        let state = |list: &mut ObjectList| match &mut list.objects[walker].modules[module].state {
            ModuleState::Ai(ai) => (ai.can_path_through_units, ai.is_blocked_and_stuck),
            _ => unreachable!("an AI module"),
        };
        for _ in 0..3 {
            if let ModuleState::Ai(ai) = &mut list.objects[walker].modules[module].state {
                ai.is_blocked_and_stuck = true;
            }
            ctx.frame += 1;
            update_objects(list, ctx).unwrap();
            if state(list).0 {
                break;
            }
        }
        assert_eq!(state(list), (true, false));
    });
}
