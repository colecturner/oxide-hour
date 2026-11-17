//! `AIUpdateInterface::aiFollowPathAppend` sends `AICMD_FOLLOW_PATH_APPEND`
//! through `aiDoCommand`, so `JetAIUpdate::aiDoCommand` keeps that command,
//! and not a path, as `m_mostRecentCommand` while the jet may not fly. Its
//! waypoint is joined to the jet's movement by `privateFollowPathAppend`
//! only when the pending command runs. In Golden, a stealth fighter was given
//! a waypoint while it taxied. Once airborne and idle, retail flew to the
//! waypoint alone; the port had already built the path from the taxi goal to
//! the waypoint and flew it, accelerating where retail braked.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::moving::ai_follow_path_append;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiCommand, AiState, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Wings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  Speed = 60
  MinSpeed = 20
  TurnRate = 180
  Acceleration = 60
  Lift = 120
  Braking = 10
  AllowAirborneMotiveForce = Yes
End
Locomotor Taxi
  Surfaces = GROUND
  Appearance = TREADS
  Speed = 30
  MinSpeed = 0
  Acceleration = 300
  Braking = 300
  TurnRate = 360
End
Object Jet
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Wings
  Locomotor = SET_TAXIING Taxi
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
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
    let team = players.players[1].default_team.unwrap();
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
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
    f(&mut list, &mut ctx, team);
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    match &list.objects[object].modules[ai_module(list, object)].state {
        ModuleState::Ai(state) => state,
        _ => unreachable!("an AI module"),
    }
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

#[test]
fn a_jet_that_may_not_fly_keeps_a_waypoint_as_the_append_command() {
    with_game(|list, ctx, team| {
        let template = ctx.things.find_index(b"Jet").unwrap();
        let jet = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
        frame(list, ctx);
        frame(list, ctx);
        let module = ai_module(list, jet);
        // Parked or taxiing: `m_allowAirLoco` is false until takeoff.
        match &mut list.objects[jet].modules[module].state {
            ModuleState::Ai(state) => state.jet.as_mut().unwrap().allow_air_loco = false,
            _ => unreachable!("an AI module"),
        }
        let waypoint = [300.0, 200.0, 0.0];
        ai_follow_path_append(list, ctx, jet, module, waypoint, CommandSource::Player).unwrap();
        let jet_state = ai_state(list, jet).jet.as_ref().unwrap();
        assert!(jet_state.has_pending_command);
        assert_eq!(
            jet_state.most_recent_command,
            Some((AiCommand::FollowPathAppend(waypoint), CommandSource::Player)),
            "the pending command is the append, resolved only when it runs"
        );
    });
}

/// `JetAIUpdate::update` shows `MODELCONDITION_JETEXHAUST` while the jet
/// moves on its air locomotor and clears it otherwise
/// (`JetAIUpdate.cpp:2133-2137`).
#[test]
fn a_jet_shows_its_exhaust_only_while_moving_on_its_air_locomotor() {
    with_game(|list, ctx, team| {
        let template = ctx.things.find_index(b"Jet").unwrap();
        let jet = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, jet, [100.0, 100.0, 0.0]).unwrap();
        frame(list, ctx);
        frame(list, ctx);
        let exhaust = iron_dunes_logic::art::condition_bit("JETEXHAUST");
        let module = ai_module(list, jet);
        let physics = list.objects[jet]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .expect("a physics module");
        let set = |list: &mut ObjectList, vel: [f32; 3], air: bool| {
            if let ModuleState::Physics(p) = &mut list.objects[jet].modules[physics].state {
                p.vel = vel;
                p.vel_mag = -1.0; // `INVALID_VEL_MAG`
            }
            if let ModuleState::Ai(state) = &mut list.objects[jet].modules[module].state {
                state.jet.as_mut().unwrap().allow_air_loco = air;
            }
        };
        set(list, [3.0, 0.0, 0.0], true);
        update_objects(list, ctx).unwrap();
        assert_ne!(list.objects[jet].module_conditions & exhaust, 0);
        set(list, [3.0, 0.0, 0.0], false);
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[jet].module_conditions & exhaust, 0);
        set(list, [3.0, 0.0, 0.0], true);
        update_objects(list, ctx).unwrap();
        assert_ne!(list.objects[jet].module_conditions & exhaust, 0);
        set(list, [0.0, 0.0, 0.0], true);
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[jet].module_conditions & exhaust, 0);
    });
}
