//! `AIInternalMoveToState::getAdjustsDestination` is false for a
//! parachuting unit, whatever the state's own flag says. Every check goes
//! through it: when the path arrives, a parachute drifting to its landing
//! spot calls `removeGoal`, not `updateGoal`, so a hover chute claims no
//! aircraft goal cells, and with no goal cell the end of the move does not
//! pop it to one either. The same hover unit, not parachuting, claims the
//! cells at its path's end.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_move_to_position;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiState, AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `OBJECT_STATUS_PARACHUTING`.
const OBJECT_STATUS_PARACHUTING: u128 = 1 << 8;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Canopy
  Surfaces = AIR
  Appearance = HOVER
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
  AllowAirborneMotiveForce = Yes
End
Object Chute
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Locomotor = SET_NORMAL Canopy
  Geometry = CYLINDER
  GeometryMajorRadius = 5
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
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    pathfind::ai_module(list, object).expect("an AI module")
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn is_moving(list: &ObjectList, object: usize) -> bool {
    ai_state(list, object)
        .machine
        .as_ref()
        .is_some_and(|m| matches!(m.state, AiStateId::MoveTo(_)))
}

fn claimed_by(list: &ObjectList, object: usize) -> Vec<[i32; 2]> {
    let id = list.objects[object].id;
    let mut cells = Vec::new();
    for i in 0..60 {
        for j in 0..60 {
            let cell = list.pathfinder.cell(i, j).expect("a mapped cell");
            if cell.info.is_some_and(|info| info.goal_aircraft == id) {
                cells.push([i, j]);
            }
        }
    }
    cells
}

/// A chute at (200, 200) sent a unit east; `parachuting` sets its
/// status first, as `ParachuteContain` does. Returns the cells it claimed
/// as an aircraft goal on the frame its path arrived and once its move
/// has ended, and its goal cell by then.
fn drift(parachuting: bool) -> (Vec<[i32; 2]>, Vec<[i32; 2]>, [i32; 2]) {
    let mut result = None;
    with_game(|list, ctx| {
        let template = ctx.things.find_index(b"Chute").expect("a Chute");
        let chute = new_object(list, ctx, template, None, 0).unwrap();
        set_position(list, ctx, chute, [200.0, 200.0, 10.0]).unwrap();
        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(ai_state(list, chute).current_locomotor.is_some());
        if parachuting {
            list.objects[chute].status |= OBJECT_STATUS_PARACHUTING;
        }
        let module = ai_module(list, chute);
        ai_move_to_position(
            list,
            ctx,
            chute,
            module,
            [201.0, 200.0, 10.0],
            CommandSource::Ai,
        )
        .unwrap();
        let mut at_path = None;
        for _ in 0..200 {
            update_objects(list, ctx).unwrap();
            if at_path.is_none() && ai_state(list, chute).path.is_some() {
                at_path = Some(claimed_by(list, chute));
            }
            if !is_moving(list, chute) {
                break;
            }
        }
        assert!(!is_moving(list, chute), "the move ends");
        let at_path = at_path.expect("the path arrives");
        result = Some((
            at_path,
            claimed_by(list, chute),
            ai_state(list, chute).pathfind_goal_cell,
        ));
    });
    result.unwrap()
}

#[test]
fn a_parachuting_hover_unit_claims_no_aircraft_goal() {
    let (at_path, at_end, goal) = drift(true);
    assert_eq!(
        at_path,
        Vec::<[i32; 2]>::new(),
        "claimed when the path arrived"
    );
    assert_eq!(
        at_end,
        Vec::<[i32; 2]>::new(),
        "claimed when the move ended"
    );
    assert_eq!(goal, [-1, -1]);
}

#[test]
fn the_same_hover_unit_not_parachuting_claims_its_goal() {
    let (at_path, at_end, goal) = drift(false);
    assert!(!at_path.is_empty(), "claims cells when its path arrives");
    assert!(!at_end.is_empty(), "keeps a claim at the end of its move");
    assert_ne!(goal, [-1, -1]);
}
