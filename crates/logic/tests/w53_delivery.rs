// Regression tests for the delivery/hunt/combat-drop stops:
// - `Object::isMobile` rejects a disabled unit from `aiHunt`/`aiAttackArea`
//   (but not from `aiAttackTeam`).
// - `AIExitState` asks `getAiFreeToExit` first: a rider waits while its
//   Chinook is flying, and leaves once it is landed or combat-dropping with
//   a rappeller.
// - a combat drop with no `RopeName` template is accepted (with no art the
//   bones are absent, so the drop ends at once and the Chinook flies on).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::deliver::ai_exit;
use iron_dunes_logic::ai::hunt::{ai_attack_area, ai_attack_team, ai_hunt};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button_at_object;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

// Deliberately no `Object GenericRope`: the rope template is optional in the
// original's logic, and its absence must not stop the drop.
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
Locomotor Rotor
  Surfaces = AIR
  Appearance = HOVER
  Apply2DFrictionWhenAirborne = Yes
  ZAxisBehavior = SURFACE_RELATIVE_HEIGHT
  PreferredHeight = 10
  PreferredHeightDamping = 0.5
  Speed = 60
  TurnRate = 360
  Acceleration = 600
  Lift = 1800
  Braking = 600
  SpeedLimitZ = 60
End
Object DropLifter
  KindOf = VEHICLE
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Behavior = ChinookAIUpdate ModuleTag_AI
    MinDropHeight = 5
    NumRopes = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    ContainMax = 2
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Locomotor = SET_NORMAL Rotor
  Geometry = CYLINDER
  GeometryMajorRadius = 5.0
End
Object Rifleman
  KindOf = INFANTRY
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
Object DropBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 15.0
  GeometryHeight = 20.0
End
CommandButton Command_CombatDrop
  Command = COMBATDROP
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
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
    players.players[1]
        .relations
        .insert(0, Relationship::Enemies);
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
    iron_dunes_logic::pathfind::new_map(&mut list, &ctx);
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: Option<usize>,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

fn state(list: &ObjectList, object: usize) -> AiStateId {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.machine.as_ref().expect("a state machine").state.clone()
}

fn last_command_source(list: &ObjectList, object: usize) -> CommandSource {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.last_command_source
}

fn set_chinook_status(list: &mut ObjectList, object: usize, status: ChinookFlightStatus) {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &mut list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.chinook = Some(status);
}

fn contain_rider(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    let module = list.objects[container]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport container");
    let ModuleState::Transport(contain) = &mut list.objects[container].modules[module].state else {
        unreachable!("a transport container");
    };
    contain.contained.push(rider);
    list.objects[rider].contained_by = Some(container);
    list.objects[rider].contained_by_frame = ctx.frame;
}

fn area_to_guard(list: &ObjectList, object: usize) -> Option<usize> {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai.area_to_guard
}

#[test]
fn a_disabled_unit_ignores_hunt_but_attack_team_still_enters() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let unit = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 0.0]);
        let module = ai_module(list, unit);
        let before = last_command_source(list, unit);

        // `Object::isMobile` is false for any disabled bit, so `privateHunt`
        // returns before clearing the machine or recording the command.
        list.objects[unit].disabled_mask = 1;
        ai_hunt(list, ctx, unit, module, CommandSource::Script).unwrap();
        assert_eq!(state(list, unit), AiStateId::Idle);
        assert_eq!(last_command_source(list, unit), before);

        // Clearing the mask alone does not start the order; reissuing it does.
        list.objects[unit].disabled_mask = 0;
        assert_eq!(state(list, unit), AiStateId::Idle);
        ai_hunt(list, ctx, unit, module, CommandSource::Script).unwrap();
        assert!(matches!(state(list, unit), AiStateId::Hunt(_)));

        // `privateAttackTeam` has no `isMobile` gate, so a disabled unit
        // still enters the squad hunt.
        let other = spawn(list, ctx, b"Rifleman", team, [120.0, 100.0, 0.0]);
        let other_module = ai_module(list, other);
        list.objects[other].disabled_mask = 1;
        ai_attack_team(
            list,
            ctx,
            other,
            other_module,
            team.expect("a team"),
            999,
            CommandSource::Script,
        )
        .unwrap();
        assert!(matches!(state(list, other), AiStateId::Hunt(_)));

        // `privateAttackArea` has the same `isMobile` gate and stores no
        // area for a disabled unit; clearing the mask lets it in.
        let guard = spawn(list, ctx, b"Rifleman", team, [140.0, 100.0, 0.0]);
        let guard_module = ai_module(list, guard);
        list.objects[guard].disabled_mask = 1;
        ai_attack_area(list, ctx, guard, guard_module, 7, CommandSource::Script).unwrap();
        assert_eq!(state(list, guard), AiStateId::Idle);
        assert_eq!(area_to_guard(list, guard), None);
        list.objects[guard].disabled_mask = 0;
        ai_attack_area(list, ctx, guard, guard_module, 7, CommandSource::Script).unwrap();
        assert!(matches!(state(list, guard), AiStateId::Hunt(_)));
        assert_eq!(area_to_guard(list, guard), Some(7));
    });
}

/// An `AI_EXIT` rider in a Chinook: after one update, whether it still waits
/// or has left depends on `ChinookAIUpdate::getAiFreeToExit`.
fn order_exit_from(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    chinook: usize,
    rider: usize,
    status: ChinookFlightStatus,
) {
    contain_rider(list, ctx, chinook, rider);
    set_chinook_status(list, chinook, status);
    let module = ai_module(list, rider);
    ai_exit(list, ctx, rider, module).unwrap();
    assert!(matches!(state(list, rider), AiStateId::Exit { .. }));
    assert_eq!(last_command_source(list, rider), CommandSource::Ai);
    ctx.frame = ctx.frame.max(1);
    for _ in 0..5 {
        update_objects(list, ctx).unwrap();
        ctx.frame += 1;
    }
}

#[test]
fn an_airexiting_rider_waits_for_a_flying_chinook_but_leaves_a_landed_one() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        // Airborne, not landed: `getAiFreeToExit` is WAIT_TO_EXIT, which the
        // original checks before `isExitBusy`.
        let flying = spawn(list, ctx, b"DropLifter", team, [100.0, 100.0, 100.0]);
        let rider = spawn(list, ctx, b"Rifleman", team, [100.0, 100.0, 100.0]);
        order_exit_from(list, ctx, flying, rider, ChinookFlightStatus::Flying);
        assert!(matches!(state(list, rider), AiStateId::Exit { .. }));
        assert_eq!(list.objects[rider].contained_by, Some(flying));

        // Landed: `FREE_TO_EXIT`, so the door path runs and the rider leaves.
        let landed = spawn(list, ctx, b"DropLifter", team, [120.0, 100.0, 0.0]);
        let other = spawn(list, ctx, b"Rifleman", team, [120.0, 100.0, 0.0]);
        order_exit_from(list, ctx, landed, other, ChinookFlightStatus::Landed);
        assert!(!matches!(state(list, other), AiStateId::Exit { .. }));
        assert_eq!(list.objects[other].contained_by, None);
    });
}

#[test]
fn a_rappeller_leaves_a_chinook_that_is_combat_dropping() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", team, [100.0, 100.0, 100.0]);
        let rappeller = spawn(list, ctx, b"Rappeller", team, [100.0, 100.0, 100.0]);
        // Keep the Chinook out of its idle update, which would start a
        // landing when it sees the rider wanting out; a real combat drop
        // also keeps its flight status while a rappeller leaves.
        let chinook_ai = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &mut list.objects[chinook].modules[chinook_ai].state else {
            unreachable!("an AI module");
        };
        ai.machine.as_mut().expect("a machine").state = AiStateId::Busy;
        // Only `CAN_RAPPEL` riders are freed while `DOING_COMBAT_DROP`.
        order_exit_from(
            list,
            ctx,
            chinook,
            rappeller,
            ChinookFlightStatus::DoingCombatDrop,
        );
        assert!(!matches!(state(list, rappeller), AiStateId::Exit { .. }));
        assert_eq!(list.objects[rappeller].contained_by, None);
    });
}

#[test]
fn a_combat_drop_without_a_rope_template_is_accepted_and_ends_idle() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", team, [100.0, 200.0, 0.0]);
        let neutral = ctx.players.players[0].default_team;
        let bunker = spawn(list, ctx, b"DropBunker", neutral, [300.0, 200.0, 0.0]);
        let frame = |list: &mut ObjectList, ctx: &mut NewObjectContext<'_>| {
            iron_dunes_logic::pathfind::process_pathfind_queue(list, ctx, 0).unwrap();
            iron_dunes_logic::partition::update(list, ctx).unwrap();
            update_objects(list, ctx).unwrap();
        };
        frame(list, ctx);
        let button = ctx
            .commands
            .find_button(b"Command_CombatDrop")
            .expect("a combat drop button");
        do_command_button_at_object(list, ctx, chinook, button, bunker, CommandSource::Script)
            .unwrap();
        assert!(matches!(
            state(list, chinook),
            AiStateId::ChinookMoveToBuilding(_)
        ));

        // Arriving over the bunker, `ChinookCombatDropState::onEnter` must
        // accept the missing rope template instead of stopping by name. With
        // no art the rope bones are absent, so no rope is made and the drop
        // ends idle at once; this does not exercise a rope with a drawable.
        let mut frames = 0;
        while matches!(state(list, chinook), AiStateId::ChinookMoveToBuilding(_)) && frames < 900 {
            frame(list, ctx);
            frames += 1;
        }
        assert!(
            !matches!(state(list, chinook), AiStateId::ChinookMoveToBuilding(_)),
            "still moving after {frames} frames"
        );
        assert_eq!(state(list, chinook), AiStateId::Idle);
        let module = ai_module(list, chinook);
        let ModuleState::Ai(ai) = &list.objects[chinook].modules[module].state else {
            unreachable!("an AI module");
        };
        assert_eq!(ai.chinook, Some(ChinookFlightStatus::Flying));
        assert_eq!(list.objects[chinook].disabled_mask, 0);
    });
}
