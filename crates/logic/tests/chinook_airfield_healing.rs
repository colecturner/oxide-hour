// `ChinookAIUpdate`'s repair-depot healing: a Chinook ordered to a repair
// airfield registers with its parking place, flies there, lands, heals while
// the parking place lists it as a healee, and takes off at full health. Every
// command clears the registration. See reference/ea-ChinookAIUpdate.cpp:948-977,
// :1064-1085, :1201-1223 and :1257-1260.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::chinook::ai_get_repaired;
use iron_dunes_logic::ai::evacuate::ai_move_to_and_evacuate;
use iron_dunes_logic::body::{attempt_damage, health, max_health, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiCommand, AiStateId, ChinookFlightStatus, CommandSource, ModuleState,
};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectId, ObjectList, INVALID_ID,
};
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
Object Airlifter
  KindOf = VEHICLE AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MaxBoxes = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = InstantDeathBehavior ModuleTag_Die
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Airfield
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
    HealAmountPerSecond = 60
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Depot
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
    HealAmountPerSecond = 60
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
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
    for player in 0..ctx.players.players.len() {
        list.partition.reveal_map_for_player_permanently(player);
    }
    let team = ctx.players.players[1].default_team.unwrap();
    f(&mut list, &mut ctx, team);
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

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// The order through `AIUpdateInterface::aiGetRepaired`, as a player gives
/// it. The Chinook must be above the terrain: `canGetRepairedAt` requires it.
fn order_repair(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    chinook: usize,
    airfield: usize,
    source: CommandSource,
) {
    ai_get_repaired(
        list,
        ctx,
        chinook,
        ai_module(list, chinook),
        list.objects[airfield].id,
        source,
    )
    .unwrap();
}

fn hurt(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize, amount: f32) {
    attempt_damage(
        list,
        ctx,
        object,
        &DamageInfo {
            damage_type: 0,
            death_type: 0,
            source: None,
            amount,
            kill: false,
            status_type: 0,
        },
    )
    .unwrap();
}

fn frame(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    pathfind::process_pathfind_queue(list, ctx, ctx.frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

/// The parking place's `m_healing`, in registration order.
fn parking_healing(list: &ObjectList, airfield: usize) -> &[ObjectId] {
    for module in &list.objects[airfield].modules {
        if let ModuleState::ParkingPlace(state) = &module.state {
            return &state.healing;
        }
    }
    panic!("a parking place");
}

fn run_until(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    frames: usize,
    mut done: impl FnMut(&ObjectList) -> bool,
) {
    for _ in 0..frames {
        if done(list) {
            return;
        }
        frame(list, ctx);
    }
    assert!(done(list), "{frames} frames were not enough");
}

#[test]
fn a_hurt_chinook_gets_repaired_at_an_airfield_and_takes_off() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        let id = list.objects[chinook].id;
        hurt(list, ctx, chinook, 40.0);
        assert_eq!(health(&list.objects[chinook]), 60.0);

        order_repair(list, ctx, chinook, airfield, CommandSource::Player);
        assert_eq!(
            ai_of(list, chinook).airfield_for_healing,
            list.objects[airfield].id
        );
        assert!(ai_of(list, chinook).chinook_to_land);
        assert!(matches!(state_of(list, chinook), AiStateId::MoveTo(_)));

        // MOVE_TO_AND_LAND reaches the airfield, LANDING puts it down, and the
        // airfield's parking place registers it as a healee.
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
                && parking_healing(list, airfield).contains(&id)
        });
        assert!(parking_healing(list, airfield).contains(&id));
        let landed_health = health(&list.objects[chinook]);
        assert!(landed_health < max_health(&list.objects[chinook]));

        // HEAL_RATE_FRAMES is 6, the amount 6 * 60 / 30 = 12 per tick.
        run_until(list, ctx, 30, |list| {
            health(&list.objects[chinook]) > landed_health
        });
        assert!(health(&list.objects[chinook]) > landed_health);

        // At full health, with no command waiting, it de-registers and takes
        // off; the take-off finishes back in the flying status.
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::TakingOff)
                || status_of(list, chinook) == Some(ChinookFlightStatus::Flying)
                    && matches!(state_of(list, chinook), AiStateId::Idle)
        });
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Flying)
                && matches!(state_of(list, chinook), AiStateId::Idle)
        });
        assert!(parking_healing(list, airfield).is_empty());
        assert_eq!(
            health(&list.objects[chinook]),
            max_health(&list.objects[chinook])
        );
    });
}

#[test]
fn changing_the_airfield_deregisters_the_old_one_and_repairs_at_the_new_one() {
    with_game(|list, ctx, team| {
        let first = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let second = spawn(list, ctx, b"Airfield", team, [500.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        let id = list.objects[chinook].id;
        hurt(list, ctx, chinook, 40.0);

        order_repair(list, ctx, chinook, first, CommandSource::Player);
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
                && parking_healing(list, first).contains(&id)
        });
        assert!(parking_healing(list, first).contains(&id));

        // A landed Chinook takes the new repair order as pending, de-registers
        // from the first airfield at once and takes off first.
        order_repair(list, ctx, chinook, second, CommandSource::Player);
        assert!(parking_healing(list, first).is_empty());
        assert_eq!(
            ai_of(list, chinook).chinook_pending_repair,
            Some((list.objects[second].id, CommandSource::Player))
        );
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );

        // After the take-off, the pending order runs and it lands and heals at
        // the second airfield.
        run_until(list, ctx, 900, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
                && parking_healing(list, second).contains(&id)
        });
        assert!(parking_healing(list, second).contains(&id));
    });
}

#[test]
fn a_command_clears_the_airfield_and_deregisters() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        let id = list.objects[chinook].id;
        hurt(list, ctx, chinook, 40.0);
        order_repair(list, ctx, chinook, airfield, CommandSource::Ai);
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
                && parking_healing(list, airfield).contains(&id)
        });
        assert!(parking_healing(list, airfield).contains(&id));

        // `aiDoCommand` resets the airfield before it acts; a ground command
        // waits for the take-off this causes.
        iron_dunes_logic::ai::moving::ai_move_to_position(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [900.0, 900.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(parking_healing(list, airfield).is_empty());
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );
        assert!(ai_of(list, chinook).chinook_pending.is_some());
    });
}

#[test]
fn a_landed_chinook_with_a_pending_command_does_not_take_off() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [300.0, 300.0, 0.0]);
        let airfield_id = list.objects[airfield].id;
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.airfield_for_healing = airfield_id;
            ai.chinook_pending = Some((AiCommand::Idle, CommandSource::Ai));
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        assert_eq!(
            health(&list.objects[chinook]),
            max_health(&list.objects[chinook])
        );

        run_until(list, ctx, 60, |list| {
            ai_of(list, chinook).airfield_for_healing == INVALID_ID
                && ai_of(list, chinook).chinook_pending.is_none()
        });
        // The healing branch must not take off while a command waits; the
        // pending idle command is the one `aiDoCommand` runs, and it resets
        // the airfield as every command does.
        assert_eq!(status_of(list, chinook), Some(ChinookFlightStatus::Landed));
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(parking_healing(list, airfield).is_empty());
        assert!(ai_of(list, chinook).chinook_pending.is_none());
    });
}

#[test]
fn a_full_health_chinook_at_the_airfield_takes_off_on_the_next_update() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [300.0, 300.0, 0.0]);
        let id = list.objects[chinook].id;
        let airfield_id = list.objects[airfield].id;
        {
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.airfield_for_healing = airfield_id;
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
        }
        // Register first, as the landed update would have.
        for module in &mut list.objects[airfield].modules {
            if let ModuleState::ParkingPlace(state) = &mut module.state {
                state.healing.push(id);
                state.next_heal_frame = ctx.frame;
            }
        }
        assert_eq!(
            health(&list.objects[chinook]),
            max_health(&list.objects[chinook])
        );

        run_until(list, ctx, 60, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::TakingOff)
        });
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::ChinookFlight { landing: false, .. }
        ));
        assert!(parking_healing(list, airfield).is_empty());
    });
}

#[test]
fn a_dead_airfield_clears_the_id_but_the_landing_move_finishes() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        let id = list.objects[chinook].id;
        hurt(list, ctx, chinook, 40.0);
        list.objects[airfield].effectively_dead = true;

        // `canGetRepairedAt` does not look at the depot's death; the order
        // starts, then the update's `getPP` clears it.
        order_repair(list, ctx, chinook, airfield, CommandSource::Ai);
        assert_eq!(
            ai_of(list, chinook).airfield_for_healing,
            list.objects[airfield].id
        );
        run_until(list, ctx, 60, |list| {
            ai_of(list, chinook).airfield_for_healing == INVALID_ID
        });
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);

        // `MOVE_TO_AND_LAND` is its own state, so the landing still happens.
        run_until(list, ctx, 600, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
        });
        assert!(!parking_healing(list, airfield).contains(&id));
    });
}

#[test]
fn a_repair_order_ends_an_evacuation_run() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        let id = list.objects[chinook].id;
        hurt(list, ctx, chinook, 40.0);

        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [400.0, 200.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));

        // `setMyState` clears the unlocked evacuation leg; it must not leave
        // `exit_state_to_clear` to reject the locked transport state.
        order_repair(list, ctx, chinook, airfield, CommandSource::Player);
        assert_eq!(
            ai_of(list, chinook).airfield_for_healing,
            list.objects[airfield].id
        );
        assert!(ai_of(list, chinook).chinook_to_land);
        assert!(matches!(state_of(list, chinook), AiStateId::MoveTo(_)));

        run_until(list, ctx, 900, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Landed)
                && parking_healing(list, airfield).contains(&id)
        });
        assert!(parking_healing(list, airfield).contains(&id));
    });
}

#[test]
fn an_evacuation_command_clears_a_repair_approach() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        hurt(list, ctx, chinook, 40.0);
        order_repair(list, ctx, chinook, airfield, CommandSource::Player);
        assert!(ai_of(list, chinook).chinook_to_land);
        assert_eq!(
            ai_of(list, chinook).airfield_for_healing,
            list.objects[airfield].id
        );

        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [400.0, 200.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));

        // The evacuation command replaces the repair approach; its stale
        // LANDING marker and registration go on the next Chinook update.
        run_until(list, ctx, 60, |list| !ai_of(list, chinook).chinook_to_land);
        assert!(!ai_of(list, chinook).chinook_to_land);
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(ai_of(list, chinook).chinook_pending_repair.is_none());
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));
    });
}

#[test]
fn an_evacuation_command_replaces_a_pending_repair() {
    with_game(|list, ctx, team| {
        let airfield = spawn(list, ctx, b"Airfield", team, [500.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [300.0, 300.0, 0.0]);
        hurt(list, ctx, chinook, 40.0);
        {
            let airfield_id = list.objects[airfield].id;
            let module = ai_module(list, chinook);
            let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[module].state else {
                unreachable!("an AI module")
            };
            ai.chinook = Some(ChinookFlightStatus::Landed);
            ai.machine.as_mut().unwrap().state = AiStateId::Idle;
            ai.airfield_for_healing = airfield_id;
        }

        // A landed repair order takes off first and keeps the repair pending.
        order_repair(list, ctx, chinook, airfield, CommandSource::Player);
        assert_eq!(
            status_of(list, chinook),
            Some(ChinookFlightStatus::TakingOff)
        );
        assert!(ai_of(list, chinook).chinook_pending_repair.is_some());

        // The later evacuation order replaces that one pending command.
        ai_move_to_and_evacuate(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            [400.0, 200.0, 0.0],
            false,
            CommandSource::Script,
        )
        .unwrap();
        assert!(ai_of(list, chinook).chinook_pending.is_some());

        run_until(list, ctx, 300, |list| {
            status_of(list, chinook) == Some(ChinookFlightStatus::Flying)
                && matches!(state_of(list, chinook), AiStateId::MoveAndEvacuate(_))
        });
        assert!(ai_of(list, chinook).chinook_pending_repair.is_none());
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(matches!(
            state_of(list, chinook),
            AiStateId::MoveAndEvacuate(_)
        ));
    });
}

#[test]
fn a_missing_or_non_airfield_target_no_ops() {
    with_game(|list, ctx, team| {
        let depot = spawn(list, ctx, b"Depot", team, [300.0, 300.0, 0.0]);
        let chinook = spawn(list, ctx, b"Airlifter", team, [100.0, 100.0, 40.0]);
        hurt(list, ctx, chinook, 40.0);

        ai_get_repaired(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            INVALID_ID,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(matches!(state_of(list, chinook), AiStateId::Idle));

        // A parking place that is not an `FS_AIRFIELD` cannot repair aircraft.
        ai_get_repaired(
            list,
            ctx,
            chinook,
            ai_module(list, chinook),
            list.objects[depot].id,
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(ai_of(list, chinook).airfield_for_healing, INVALID_ID);
        assert!(matches!(state_of(list, chinook), AiStateId::Idle));
    });
}
