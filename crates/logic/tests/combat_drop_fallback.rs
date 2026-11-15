// `AIRappelState`'s landing fallback: a rappeller that cannot enter a full
// (or non-enterable) building is set on the ground beside it and follows a
// path clear, as EA's `AIStates.cpp` does.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::combat_drop::{ai_rappel_into, Rope};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ChinookFlightStatus, CommandSource, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_orientation, set_position, NewObjectContext, ObjectList,
};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::f32::consts::PI;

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
Object GenericRope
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
Object Enemy
  KindOf = INFANTRY
  TransportSlotCount = 1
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
Object GarrisonBunker
  KindOf = STRUCTURE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
  End
  Geometry = BOX
  GeometryMajorRadius = 15.0
  GeometryMinorRadius = 15.0
  GeometryHeight = 20.0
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

fn rappelling() -> u128 {
    let index = iron_dunes_data::module::MODEL_CONDITION_NAMES
        .iter()
        .position(|name| *name == "RAPPELLING")
        .expect("a model condition");
    1 << index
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

fn ai(list: &ObjectList, object: usize) -> &iron_dunes_logic::module::AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module");
    };
    ai
}

/// Put a rappeller in `AIRappelState` on the `bunker` roof, let its next AI
/// update land it, and return it with the random state before the landing.
fn drop_onto(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    bunker: usize,
    rapport: [f32; 3],
) -> (usize, [u32; 6]) {
    let team = ctx.players.players[1].default_team;
    let rappeller = spawn(list, ctx, b"Rappeller", team, rapport);
    iron_dunes_logic::partition::update(list, ctx).unwrap();
    let module = ai_module(list, rappeller);
    ai_rappel_into(
        list,
        ctx,
        rappeller,
        module,
        Some(bunker),
        list.objects[bunker].position,
        CommandSource::Ai,
    )
    .unwrap();
    // The rappel is already at the roof height; the next AI update lands
    // it on the building.
    let random = ctx.random.state();
    ctx.frame = ctx.frame.max(1);
    update_objects(list, ctx).unwrap();
    (rappeller, random)
}

#[test]
fn a_rappeller_that_cannot_enter_lands_beside_and_follows_a_path() {
    with_game(|list, ctx| {
        let neutral = ctx.players.players[0].default_team;
        let bunker = spawn(list, ctx, b"DropBunker", neutral, [300.0, 200.0, 0.0]);
        set_orientation(list, ctx, bunker, 0.7).unwrap();
        let bunker_id = list.objects[bunker].id;
        let (rappeller, random_before) = drop_onto(list, ctx, bunker, [100.0, 100.0, 20.0]);

        // The fallback replaces the rappel state from inside its update, so
        // `updateStateMachine` discards STATE_SUCCESS and idle is never
        // entered: the angle is the only draw, and the fixed-angle search
        // draws none.
        let mut replay = Random::from_state(random_before);
        let angle = replay.real_f32(PI, 2.0 * PI);
        assert_eq!(ctx.random.state(), replay.state());
        let start = list.objects[rappeller].position;
        assert_eq!(start[2], 0.0);
        // The rappeller's two units of radius are smaller than the
        // bunker's, so the scatter offset is two.
        let offset = 2.0;
        let (dx, dy) = (start[0] - 300.0, start[1] - 200.0);
        let distance = (dx * dx + dy * dy).sqrt();
        assert!(distance >= offset - 1e-4, "{distance} {offset}");
        assert!((distance - offset).abs() < 1e-4, "{distance} {offset}");
        assert!((dx - offset * angle.cos()).abs() < 1e-4, "{dx} {angle}");
        assert!((dy - offset * angle.sin()).abs() < 1e-4, "{dy} {angle}");
        assert!((list.objects[rappeller].orientation - 0.7).abs() < 1e-5);
        assert_eq!(list.objects[rappeller].module_conditions & rappelling(), 0);
        assert_eq!(list.objects[rappeller].contained_by, None);
        let state = ai(list, rappeller);
        let machine = state.machine.as_ref().unwrap();
        assert!(matches!(machine.state, AiStateId::FollowPath(_)));
        assert_eq!(machine.goal_path.len(), 1);
        assert_eq!(machine.goal_position, machine.goal_path[0]);
        // The fixed-angle search found a clear spot away from the
        // building, rather than keeping the scatter point inside it.
        let end = machine.goal_path[0];
        assert!(
            (end[0] - start[0]).abs() + (end[1] - start[1]).abs() > 1.0,
            "{end:?} {start:?}"
        );
        assert_eq!(state.ignore_obstacle, bunker_id);
    });
}

#[test]
fn a_grounded_rappeller_clears_its_rope_and_releases_the_chinook() {
    with_game(|list, ctx| {
        let neutral = ctx.players.players[0].default_team;
        let bunker = spawn(list, ctx, b"DropBunker", neutral, [300.0, 200.0, 0.0]);
        let (rappeller, _) = drop_onto(list, ctx, bunker, [100.0, 100.0, 20.0]);
        let rappeller_id = list.objects[rappeller].id;

        let team = ctx.players.players[1].default_team;
        let chinook = spawn(list, ctx, b"DropLifter", team, [300.0, 200.0, 40.0]);
        let module = ai_module(list, chinook);
        let ModuleState::Ai(chinook_ai) = &mut list.objects[chinook].modules[module].state else {
            unreachable!();
        };
        chinook_ai.chinook = Some(ChinookFlightStatus::DoingCombatDrop);
        let machine = chinook_ai.machine.as_mut().unwrap();
        machine.sleep_till = 0;
        machine.state = AiStateId::ChinookCombatDrop(vec![Rope {
            drop_start: iron_dunes_logic::art::Matrix3D::IDENTITY,
            rope_speed: 0.0,
            rope_len: 10.0,
            rope_len_max: 10.0,
            next_drop_time: ctx.frame + 1000,
            rappellers: vec![rappeller_id],
        }]);
        // `ChinookCombatDropState::onEnter` holds the Chinook.
        list.objects[chinook].disabled_mask |= 1 << 3;
        list.objects[chinook].disabled_till_frame[3] = u32::MAX;

        ctx.frame = list.objects[chinook].modules[module]
            .update
            .unwrap()
            .next_call_frame();
        update_objects(list, ctx).unwrap();

        let machine = ai(list, chinook).machine.as_ref().unwrap();
        assert_eq!(machine.state, AiStateId::Idle);
        assert_eq!(ai(list, chinook).chinook, Some(ChinookFlightStatus::Flying));
        assert_eq!(list.objects[chinook].disabled_mask & (1 << 3), 0);
        assert_eq!(list.objects[chinook].disabled_till_frame[3], 0);
    });
}

#[test]
fn two_enemies_in_the_building_still_kill_the_rappeller() {
    with_game(|list, ctx| {
        let neutral = ctx.players.players[0].default_team;
        let garrison = spawn(list, ctx, b"GarrisonBunker", neutral, [300.0, 200.0, 0.0]);
        let enemy_a = spawn(list, ctx, b"Enemy", neutral, [300.0, 200.0, 0.0]);
        let enemy_b = spawn(list, ctx, b"Enemy", neutral, [300.0, 200.0, 0.0]);
        let module = list.objects[garrison]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .unwrap();
        let ModuleState::Garrison(state) = &mut list.objects[garrison].modules[module].state else {
            unreachable!("a garrison");
        };
        state.contain.contained.push(enemy_a);
        state.contain.contained.push(enemy_b);
        for enemy in [enemy_a, enemy_b] {
            list.objects[enemy].contained_by = Some(garrison);
            list.objects[enemy].contained_by_frame = ctx.frame;
        }

        let (rappeller, _) = drop_onto(list, ctx, garrison, [100.0, 100.0, 20.0]);

        assert!(list.objects[rappeller].effectively_dead);
        // The two kills did not leave the rappeller following a path.
        assert!(!matches!(
            ai(list, rappeller).machine.as_ref().unwrap().state,
            AiStateId::FollowPath(_)
        ));
    });
}

#[test]
fn a_valid_garrison_still_takes_the_rappeller_in() {
    with_game(|list, ctx| {
        let mine = ctx.players.players[1].default_team;
        let garrison = spawn(list, ctx, b"GarrisonBunker", mine, [300.0, 200.0, 0.0]);
        let (rappeller, random_before) = drop_onto(list, ctx, garrison, [100.0, 100.0, 20.0]);

        // Entering is no state change during the rappel: STATE_SUCCESS takes
        // it to idle, whose onEnter draws the initial sleep offset.
        let mut replay = Random::from_state(random_before);
        replay.next_u32();
        assert_eq!(ctx.random.state(), replay.state());

        assert_eq!(list.objects[rappeller].contained_by, Some(garrison));
        assert_eq!(list.objects[rappeller].module_conditions & rappelling(), 0);
        let module = list.objects[garrison]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .unwrap();
        let ModuleState::Garrison(state) = &list.objects[garrison].modules[module].state else {
            unreachable!("a garrison");
        };
        assert!(state.contain.contained.contains(&rappeller));
    });
}

#[test]
fn a_ground_rappel_still_ends_idle() {
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let rappeller = spawn(list, ctx, b"Rappeller", team, [100.0, 100.0, 60.0]);
        let module = ai_module(list, rappeller);
        ai_rappel_into(
            list,
            ctx,
            rappeller,
            module,
            None,
            [100.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        list.objects[rappeller].position[2] = 0.0;
        ctx.frame = 1;
        update_objects(list, ctx).unwrap();
        assert_eq!(list.objects[rappeller].position[2], 0.0);
        assert_eq!(
            ai(list, rappeller).machine.as_ref().unwrap().state,
            AiStateId::Idle
        );
    });
}

#[test]
fn a_rappeller_asleep_at_rest_wakes_to_fall() {
    // A ranger that stood still before it boarded has its physics asleep
    // (`calcSleepTime` at rest on the ground). Roped out of a Chinook, the
    // rappel's `resetDynamicPhysics` sets the wake frame from
    // `calcSleepTime` again, above the ground now, so gravity pulls it down
    // the rope (retail Golden #1: Ranger 57943 falls from frame 132268).
    with_game(|list, ctx| {
        let team = ctx.players.players[1].default_team;
        let rappeller = spawn(list, ctx, b"Rappeller", team, [100.0, 100.0, 0.0]);
        let physics = list.objects[rappeller]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Physics(_)))
            .expect("a physics module");
        for frame in 1..=3 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
        }
        let wake_frame = |list: &ObjectList| {
            list.objects[rappeller].modules[physics]
                .update
                .unwrap()
                .next_call_frame()
        };
        let sleeping_till = wake_frame(list);
        assert!(sleeping_till > 1_000_000, "{sleeping_till}");

        set_position(list, ctx, rappeller, [100.0, 100.0, 60.0]).unwrap();
        let module = ai_module(list, rappeller);
        ai_rappel_into(
            list,
            ctx,
            rappeller,
            module,
            None,
            [100.0, 100.0, 0.0],
            CommandSource::Ai,
        )
        .unwrap();
        assert!(wake_frame(list) <= ctx.frame + 1, "{}", wake_frame(list));
        for frame in 4..=6 {
            ctx.frame = frame;
            update_objects(list, ctx).unwrap();
        }
        let z = list.objects[rappeller].position[2];
        assert!(z < 60.0, "{z}");
    });
}
