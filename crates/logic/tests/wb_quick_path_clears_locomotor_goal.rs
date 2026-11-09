// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//!
//! Regression for the 15-07-24 path-request freeze: `AIUpdateInterface::
//! computePath` begins with `destroyPath()` (`reference/ea-AIUpdate.cpp:
//! 1675-1679`), `computeQuickPath` destroys the old path again before making
//! the new one (`reference/ea-AIUpdate.cpp:1645`), and `destroyPath` clears
//! `m_locomotorGoalType` (`reference/ea-AIUpdate.cpp:2025-2040`). A quick path
//! built afterwards does not set a locomotor goal; only the move state's
//! update does, when it stops waiting (`reference/ea-AIStates.cpp:1876-1877`).
//! A queued request processed while that state still waits therefore leaves
//! the unit with a quick path but no locomotor goal, which is exactly retail's
//! frozen MiniGunner after frame 1740. Clearing the path without destroying
//! the goal keeps the old goal alive and the unit locomotes along the new quick
//! path instead.
//!
//! `Pathfinder::processPathfindQueue` calls `AIUpdateInterface::doPathfind`,
//! which calls `computePath`; this test queues the object directly and runs
//! the queue, as the frame does before the AI update
//! (`reference/ea-AI.cpp:356-366`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::module::{LocomotorGoalType, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind::path::Path;
use iron_dunes_logic::pathfind::{self, search::PATHFIND_CELLS_PER_FRAME};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
Locomotor WBTestLocomotor
  Surfaces = GROUND
  Speed = 25
  TurnRate = 500
  Acceleration = 100
  Braking = 150
  Appearance = TWO_LEGS
End
Object WBTestInfantry
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 120.0
    InitialHealth = 120.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5.0
  End
  Locomotor = SET_NORMAL WBTestLocomotor
  Geometry = CYLINDER
  GeometryMajorRadius = 7.0
  GeometryMinorRadius = 7.0
  GeometryHeight = 12.0
  GeometryIsSmall = Yes
End
";

fn with_world<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionChina".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    data.load_ini(
        b"PlayerTemplate FactionChina\n  Side = China\n  PlayableSide = Yes\nEnd\n",
        LoadType::Overwrite,
        None,
    )
    .unwrap();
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
    let team = players.players[1].default_team.expect("the human's team");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries: vec![(40, 40)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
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
        max_tunnel_capacity: 0,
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
        body: iron_dunes_logic::body::BodyGlobals::new(&data.global_data),
        minefield: iron_dunes_logic::minefield::MinefieldGlobals::new(&data.global_data),
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// A queued path request processed while the move state is still waiting
/// destroys the old path and its locomotor goal, then installs a quick path
/// with no goal. The state update sets the goal again once it stops waiting.
#[test]
fn a_quick_path_clears_the_old_locomotor_goal() {
    with_world(|list, ctx, team| {
        let template = ctx
            .things
            .find_index(b"WBTestInfantry")
            .expect("the test infantry");
        let unit = new_object(list, ctx, template, Some(team), 0).expect("the unit is created");
        set_position(list, ctx, unit, [100.0, 100.0, 0.0]).expect("the unit is placed");
        ctx.frame = 0;

        let module = ai_module(list, unit);
        let ModuleState::Ai(ai) = &mut list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        // The path the unit was following before this request. Its end is
        // far from the destination, so `computeQuickPath` does not take it
        // as already reaching the goal.
        let mut old_path = Path::default();
        old_path.prepend_node([100.0, 100.0, 0.0], LAYER_GROUND);
        ai.path = Some(old_path);
        ai.locomotor_goal = LocomotorGoalType::PositionOnPath;
        ai.waiting_for_path = true;
        ai.requested_destination = [300.0, 100.0, 0.0];
        ai.is_final_goal = false;
        ai.is_attack_path = false;
        ai.is_safe_path = false;
        ai.path_timestamp = 0;
        ai.queue_for_path_frame = 0;

        // `queueForPath`; the frame processes the queue before the AI update.
        list.pathfinder.queue.push(list.objects[unit].id);
        // The first pass may only calculate the zones.
        let mut frame = 0;
        while !list.pathfinder.queue.is_empty() {
            pathfind::process_pathfind_queue(list, ctx, frame).expect("the queue is processed");
            frame += 1;
            assert!(
                frame < 4,
                "the queued request was not processed; {} cells allocated",
                list.pathfinder.cumulative_cells_allocated
            );
        }
        assert!(
            list.pathfinder.cumulative_cells_allocated < PATHFIND_CELLS_PER_FRAME,
            "a quick path finds no cells"
        );

        let ModuleState::Ai(ai) = &list.objects[unit].modules[module].state else {
            unreachable!("an AI module")
        };
        assert!(
            ai.path.is_some(),
            "the clear line to the destination makes a quick path"
        );
        assert_eq!(
            ai.locomotor_goal,
            LocomotorGoalType::None,
            "computePath's destroyPath clears the locomotor goal; computeQuickPath \
             does not set it again"
        );
    });
}
