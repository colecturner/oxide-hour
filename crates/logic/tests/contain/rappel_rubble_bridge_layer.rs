//! `AIRappelState::onEnter` and `ChinookCombatDropState::onEnter` ask for
//! the highest healthy layer: a bridge whose `curDamageState` is
//! `BODY_RUBBLE` is skipped, so a rappeller falls through it to the ground
//! (or to the next healthy bridge below).
//!
//! Sources: `reference/ea-AIStates.cpp:526-528`,
//! `reference/ea-ChinookAIUpdate.cpp:533-534` and
//! `reference/ea-TerrainLogic.cpp:1742-1755`.

use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::combat_drop::{ai_rappel_into, RappelState};
use iron_dunes_logic::body::{BodyGlobals, BODY_RUBBLE};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, LAYER_GROUND,
};
use iron_dunes_logic::pathfind::layer::highest_healthy_layer_for_destination;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::{Bridge, BridgeInfo, Terrain};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::SidesList;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Stride
  Surfaces = GROUND
  Speed = 60
  MinSpeed = 0
  Acceleration = 200
  Braking = 200
  TurnRate = 360
  Appearance = TWO_LEGS
End
Object Rappeller
  KindOf = INFANTRY CAN_RAPPEL
  TransportSlotCount = 1
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
  End
  Locomotor = SET_NORMAL Stride
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 2.0
End
";

/// A level deck across the rappeller's position, at `z`.
fn bridge_info(z: f32) -> BridgeInfo {
    BridgeInfo {
        from: [100.0, 100.0, z],
        to: [300.0, 100.0, z],
        bridge_width: 40.0,
        from_left: [100.0, 80.0, z],
        from_right: [100.0, 120.0, z],
        to_left: [300.0, 80.0, z],
        to_right: [300.0, 120.0, z],
    }
}

fn with_game<F>(bridges: &[(f32, bool)], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Vec<u8>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut layers = Vec::with_capacity(bridges.len());
    for &(z, rubble) in bridges {
        let mut bridge = Bridge::new(b"Bridge".to_vec(), bridge_info(z));
        bridge.layer = list.pathfinder.add_bridge(list.bridges.len());
        if rubble {
            bridge.cur_damage_state = BODY_RUBBLE;
        }
        layers.push(bridge.layer);
        list.bridges.push(bridge);
    }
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, layers);
}

fn spawn_rappeller(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, pos: [f32; 3]) -> usize {
    let template = ctx.things.find_index(b"Rappeller").expect("a template");
    let object = new_object(list, ctx, template, None, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn rappel_state(list: &ObjectList, object: usize) -> RappelState {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    let machine = ai.machine.as_ref().expect("an AI state machine");
    match &machine.state {
        AiStateId::Rappel(state) => *state,
        other => panic!("not rappelling: {other:?}"),
    }
}

#[test]
fn a_rappeller_ignores_a_rubble_bridge_and_falls_to_the_ground() {
    with_game(&[(100.0, true)], |list, ctx, _layers| {
        let rappeller = spawn_rappeller(list, ctx, [200.0, 100.0, 150.0]);
        let module = ai_module(list, rappeller);
        ai_rappel_into(
            list,
            ctx,
            rappeller,
            module,
            None,
            [200.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        assert_eq!(rappel_state(list, rappeller).dest_z, 0.0);
        assert_eq!(list.objects[rappeller].layer, LAYER_GROUND);

        // A combat drop's rope position over the same deck.
        assert_eq!(
            highest_healthy_layer_for_destination(list, ctx, [200.0, 100.0, 150.0]).unwrap(),
            LAYER_GROUND
        );
    });
}

#[test]
fn a_rappeller_lands_on_a_healthy_bridge() {
    with_game(&[(100.0, false)], |list, ctx, layers| {
        assert_ne!(layers[0], LAYER_GROUND);
        let rappeller = spawn_rappeller(list, ctx, [200.0, 100.0, 150.0]);
        let module = ai_module(list, rappeller);
        ai_rappel_into(
            list,
            ctx,
            rappeller,
            module,
            None,
            [200.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();

        assert_eq!(rappel_state(list, rappeller).dest_z, 100.0);
        assert_eq!(list.objects[rappeller].layer, layers[0]);
        assert_eq!(
            highest_healthy_layer_for_destination(list, ctx, [200.0, 100.0, 150.0]).unwrap(),
            layers[0]
        );
    });
}

#[test]
fn a_healthy_bridge_below_a_rubble_one_is_still_used() {
    // The rubble deck at 100 is skipped; the healthy deck at 50 is the
    // highest layer still below the rappeller.
    with_game(&[(100.0, true), (50.0, false)], |list, ctx, layers| {
        let rope = [200.0, 100.0, 150.0];
        assert_eq!(
            highest_healthy_layer_for_destination(list, ctx, rope).unwrap(),
            layers[1]
        );

        let rappeller = spawn_rappeller(list, ctx, rope);
        let module = ai_module(list, rappeller);
        ai_rappel_into(
            list,
            ctx,
            rappeller,
            module,
            None,
            [200.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert_eq!(rappel_state(list, rappeller).dest_z, 50.0);
        assert_eq!(list.objects[rappeller].layer, layers[1]);
    });
}
