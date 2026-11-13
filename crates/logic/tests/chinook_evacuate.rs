// The Chinook's reinforcement run: `MOVE_TO_AND_EVAC` flies a team to a
// destination, `LAND_AND_EVAC` lands, `EVAC_AND_TAKEOFF` empties the container
// in one go (`removeAllContained(FALSE)`), sets the team active and takes off;
// `TransportsExit` adds `TAKEOFF_AND_EXIT` then `HEAD_OFF_MAP`. A transport
// without a Chinook keeps `AIMoveAndEvacuateState` and its per-rider exits.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::evacuate::ai_move_to_and_evacuate;
use iron_dunes_logic::ai::moving::ai_move_to_position;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::body::{attempt_damage, DamageInfo};
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::reinforce::do_create_reinforcements;
use iron_dunes_logic::team::{CreateUnitsInfo, TeamFactory};
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::terrain_logic::Waypoint;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Appearance = TWO_LEGS
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Locomotor Rotor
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
Object Trooper
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Airlifter
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
    SupplyWarehouseActionDelay = 3
    SupplyWarehouseScanDistance = 300
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  ; A Chinook dies slowly; an InstantDeathBehavior would destroy it at once.
  Behavior = SlowDeathBehavior ModuleTag_Die
    DestructionDelay = 100000
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Hauler
  KindOf = VEHICLE TRANSPORT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 5
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
    ExitDelay = 30
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 8
End
";

struct Reinforcement {
    transport: &'static [u8],
    transports_exit: bool,
    start: &'static [u8],
    units: i32,
}

fn waypoint(id: u32, name: &[u8], x: f32, y: f32) -> Waypoint {
    Waypoint {
        id,
        name: name.to_vec(),
        location: [x, y, 0.0],
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }
}

fn with_game<F>(waypoints: Vec<Waypoint>, spec: Option<Reinforcement>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Option<usize>),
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
    if let Some(spec) = &spec {
        let proto = teams.teams[team].prototype;
        let info = &mut teams.prototypes[proto].template;
        info.units_info = vec![CreateUnitsInfo {
            min_units: spec.units,
            max_units: spec.units,
            unit_thing_name: b"Trooper".to_vec(),
        }];
        info.transport_unit_type = spec.transport.to_vec();
        info.start_reinforce_waypoint = spec.start.to_vec();
        info.transports_exit = spec.transports_exit;
        teams.teams[team].active = false;
    }
    let height_map = WorldHeightMap {
        width: 61,
        height: 41,
        data: vec![0; 61 * 41],
        boundaries: vec![(60, 40)],
        ..WorldHeightMap::default()
    };
    let mut terrain = Terrain::new(&height_map, &[], false);
    terrain.waypoints = &waypoints;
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
    f(&mut list, &mut ctx, spec.as_ref().map(|_| team));
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .unwrap()
}

fn ai_of(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    match &list.objects[object].modules[module].state {
        ModuleState::Ai(ai) => ai,
        _ => unreachable!("an AI module"),
    }
}

fn state_of(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_of(list, object).machine.as_ref().unwrap().state
}

fn status_of(list: &ObjectList, object: usize) -> Option<ChinookFlightStatus> {
    ai_of(list, object).chinook
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn team_members(ctx: &NewObjectContext<'_>, team: usize) -> Vec<usize> {
    ctx.teams.teams[team].members.clone()
}

#[test]
fn a_chinook_reinforcement_lands_empties_and_takes_off() {
    let waypoints = vec![
        waypoint(1, b"Start", 100.0, 100.0),
        waypoint(2, b"Rally", 400.0, 100.0),
    ];
    with_game(
        waypoints,
        Some(Reinforcement {
            transport: b"Airlifter",
            transports_exit: false,
            start: b"Start",
            units: 2,
        }),
        |list, ctx, team| {
            let team = team.unwrap();
            let name = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
                .name
                .clone();
            do_create_reinforcements(list, ctx, &name, b"Rally").unwrap();
            let members = team_members(ctx, team);
            let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
            let chinook = *members
                .iter()
                .find(|&&m| list.objects[m].template == airlifter)
                .unwrap();
            let riders: Vec<usize> = members
                .iter()
                .copied()
                .filter(|&m| m != chinook && list.objects[m].template != airlifter)
                .collect();
            assert_eq!(riders.len(), 2);
            for &rider in &riders {
                assert_eq!(list.objects[rider].contained_by, Some(chinook));
            }
            assert!(!ctx.teams.teams[team].active);
            assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Flying));
            assert!(matches!(
                state_of(list, chinook),
                AiStateId::MoveAndEvacuate(_)
            ));

            let mut statuses = vec![ChinookFlightStatus::Flying];
            let mut status_at_evac = None;
            let mut became_active = false;
            let mut saw_landing_state = false;
            for _ in 0..3000 {
                frame(list, ctx);
                let status = status_of(list, chinook);
                if matches!(
                    state_of(list, chinook),
                    AiStateId::ChinookFlight { landing: true, .. }
                ) {
                    saw_landing_state = true;
                }
                if statuses.last().copied() != status {
                    statuses.push(status.unwrap());
                }
                if !became_active && ctx.teams.teams[team].active {
                    became_active = true;
                    status_at_evac = status;
                    // `removeAllContained(FALSE)` is one go: both are out on
                    // the frame the team becomes active.
                    for &rider in &riders {
                        assert_eq!(list.objects[rider].contained_by, None);
                    }
                }
                if became_active
                    && status == Some(ChinookFlightStatus::Flying)
                    && matches!(state_of(list, chinook), AiStateId::Idle)
                {
                    break;
                }
            }
            assert!(became_active);
            assert!(ctx.teams.teams[team].active);
            assert_eq!(statuses.last().copied(), Some(ChinookFlightStatus::Flying));
            assert!(matches!(state_of(list, chinook), AiStateId::Idle));
            assert!(saw_landing_state);
            assert!(statuses.contains(&ChinookFlightStatus::Landing));
            assert!(statuses.contains(&ChinookFlightStatus::TakingOff));
            // `LAND_AND_EVAC`'s exit sets Landed, then `EVAC_AND_TAKEOFF` and
            // `TAKING_OFF` enter in the same state-machine update, as in the
            // original, so the evacuation frame is Landed or TakingOff.
            assert!(matches!(
                status_at_evac,
                Some(ChinookFlightStatus::Landed | ChinookFlightStatus::TakingOff)
            ));
            for &rider in &riders {
                assert_eq!(list.objects[rider].contained_by, None);
            }
            // It stays: `TransportsExit = No` has no head-off-map run.
            assert!(list.is_live(chinook));
            let pos = list.objects[chinook].position;
            assert!((pos[0] - 400.0).abs() < 80.0 && (pos[1] - 100.0).abs() < 80.0);
        },
    );
}

#[test]
fn a_landed_chinook_takes_off_first_only_when_the_destination_is_farther_than_three() {
    let waypoints = vec![waypoint(1, b"Start", 100.0, 100.0)];
    // Farther than 3: take off first, then resume the evacuation move.
    with_game(waypoints.clone(), None, |list, ctx, _| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!()
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [500.0, 200.0, 0.0],
            false,
        )
        .unwrap();
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::ChinookFlight { landing: false, .. }
        ));
        assert!(ai_of(list, chinook).chinook_pending.is_some());
        let mut moved = false;
        for _ in 0..3000 {
            frame(list, ctx);
            if matches!(state_of(list, chinook), AiStateId::MoveAndEvacuate(_)) {
                assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Flying));
                let [x, y, _] = list.objects[chinook].position;
                assert!((x - 200.0).abs() < 5.0 && (y - 200.0).abs() < 5.0);
                moved = true;
                break;
            }
        }
        assert!(moved);
        for _ in 0..3000 {
            frame(list, ctx);
            if status_of(list, chinook) == Some(ChinookFlightStatus::Flying)
                && matches!(state_of(list, chinook), AiStateId::Idle)
            {
                break;
            }
        }
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Flying));
        assert!(matches!(state_of(list, chinook), AiStateId::Idle));
    });
    // Within 3: no take-off, straight to `MOVE_TO_AND_EVAC`.
    with_game(waypoints.clone(), None, |list, ctx, _| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!()
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [201.0, 200.0, 0.0],
            false,
        )
        .unwrap();
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landed));
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));
        assert!(ai_of(list, chinook).chinook_pending.is_none());
        let mut took_off = false;
        for _ in 0..3000 {
            frame(list, ctx);
            if status_of(list, chinook) == Some(ChinookFlightStatus::Flying)
                && matches!(state_of(list, chinook), AiStateId::Idle)
            {
                took_off = true;
                break;
            }
        }
        assert!(took_off);
        assert!(ctx.teams.teams[team].active);
    });
    // Exactly 3.0 is not farther: `calcDistSqr(...) > THRESH_SQR` is false.
    with_game(waypoints, None, |list, ctx, _| {
        let team = ctx.players.players[1].default_team.unwrap();
        let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
        let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
        set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!()
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [203.0, 200.0, 0.0],
            false,
        )
        .unwrap();
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landed));
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));
    });
}

/// A Chinook on the ground that has not landed, as one that has just
/// begun a take-off.
fn grounded_chinook(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    status: ChinookFlightStatus,
) -> usize {
    let team = ctx.players.players[1].default_team.unwrap();
    let airlifter = ctx.things.find_index(b"Airlifter").unwrap();
    let chinook = new_object(list, ctx, airlifter, Some(team), 0).unwrap();
    set_position(list, ctx, chinook, [200.0, 200.0, 0.0]).unwrap();
    let module = ai_module(list, chinook);
    let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
        unreachable!()
    };
    ai.chinook = Some(status);
    ai.machine.as_mut().unwrap().state = AiStateId::Idle;
    chinook
}

/// `ChinookAIUpdate::aiDoCommand`'s `AICMD_EVACUATE` arm: a Chinook not
/// landed (and not airborne, which `groupEvacuate` would send to
/// `aiMoveToAndEvacuate`) lands first and keeps the command; the riders
/// leave once it has landed (`ChinookAIUpdate.cpp:1313-1325`). In a crafted
/// Flooded Plains replay a player's evacuate emptied such a Chinook at once.
#[test]
fn a_chinook_not_landed_lands_before_it_evacuates() {
    with_game(Vec::new(), None, |list, ctx, _| {
        let chinook = grounded_chinook(list, ctx, ChinookFlightStatus::Flying);
        let team = ctx.players.players[1].default_team.unwrap();
        let trooper = ctx.things.find_index(b"Trooper").unwrap();
        let rider = new_object(list, ctx, trooper, Some(team), 0).unwrap();
        set_position(list, ctx, rider, [200.0, 200.0, 0.0]).unwrap();
        iron_dunes_logic::contain::add_to_transport(list, ctx, chinook, rider).unwrap();
        assert_eq!(list.objects[rider].contained_by, Some(chinook));

        iron_dunes_logic::ai::evacuate::group_evacuate(
            list,
            ctx,
            &[chinook],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landing));
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::ChinookFlight { landing: true, .. }
        ));
        assert_eq!(
            ai_of(list, chinook).chinook_pending,
            Some((
                iron_dunes_logic::module::AiCommand::Evacuate,
                CommandSource::Player
            ))
        );
        assert_eq!(
            list.objects[rider].contained_by,
            Some(chinook),
            "nobody leaves before the landing"
        );
        let mut out = false;
        for _ in 0..600 {
            frame(list, ctx);
            if list.objects[rider].contained_by.is_none() {
                out = true;
                break;
            }
        }
        assert!(out, "the kept evacuate empties the Chinook once landed");
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landed));
        assert!(ai_of(list, chinook).chinook_pending.is_none());
    });
}
