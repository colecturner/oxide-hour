//! The unit-order message handlers of `GameLogic::logicMessageDispatcher`
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/System/GameLogicDispatch.cpp:500-1400`)
//! through the transient `AIGroup` of the current selection
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/AI/AIGroup.cpp`).

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::fields::LOGICFRAMES_PER_SECOND;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::group::group_is_idle;
use iron_dunes_logic::ai::moving::{ai_follow_path, ai_follow_path_append};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::orders;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiState, AiStateId, CommandSource, GuardMode, ModuleState};
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
PlayerTemplate FactionChina
  Side = China
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 1
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Weapon Gun
  AttackRange = 100.0
  PrimaryDamage = 10.0
  DelayBetweenShots = 30
End
Object Rifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = OpenContain ModuleTag_Contain
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
SpecialPower TestPower
  Enum = SPECIAL_SPY_SATELLITE
End
ObjectCreationList AngleMarkerOCL
  CreateObject
    ObjectNames = AngleMarker
    Disposition = LIKE_EXISTING
  End
End
Object AngleMarker
  Geometry = SPHERE
  GeometryMajorRadius = 1
End
Object OCLSource
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Behavior = OCLSpecialPower ModuleTag_Power
    SpecialPowerTemplate = TestPower
    OCL = AngleMarkerOCL
    CreateLocation = CREATE_AT_LOCATION
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object StealthRifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = YES
    MoodAttackCheckRate = 300
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 45
    InnateStealth = Yes
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object GpsStealthRifleman
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = YES
    MoodAttackCheckRate = 300
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    StealthDelay = 45
    InnateStealth = Yes
    GrantedBySpecialPower = Yes
  End
  Locomotor = SET_NORMAL Legs
  WeaponSet
    Conditions = None
    Weapon = PRIMARY Gun
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game; the closure is handed player 1's team (the human's)
/// and player 2's team (its enemy), on level ground.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human, faction) in [
        ("", false, "FactionAmerica"),
        ("Human", true, "FactionAmerica"),
        ("Computer", false, "FactionChina"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(b"playerIsHuman", DictValue::Bool(human));
        set(b"playerFaction", DictValue::AsciiString(faction.into()));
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
    // Different factions are enemies; the port's default without an
    // explicit relation is neutral.
    players.players[1]
        .relations
        .insert(2, Relationship::Enemies);
    players.players[2]
        .relations
        .insert(1, Relationship::Enemies);
    let human = players.players[1].default_team.expect("the human's team");
    let enemy = players.players[2].default_team.expect("the enemy's team");
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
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
    iron_dunes_logic::ai_player::new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, enemy)
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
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

fn ai_state(list: &ObjectList, object: usize) -> &AiState {
    let module = ai_module(list, object);
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    state
}

// `newObject` prepends to the team, so the newest member is first in a
// team group's `m_memberList`.

#[test]
fn moveto_orders_each_member_and_releases_temporary_weapon_locks() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        // `newObject` prepends to the team, so the newest is first.
        assert_eq!(list.ai_group_members(id), [second, first]);
        for member in [first, second] {
            list.objects[member].weapon_set.lock = WeaponLock::Temporarily;
        }
        let mut message = GameMessage::new(1068, 1);
        message.append_location_argument([60.0, 60.0, 0.0]);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        assert_eq!(
            transient,
            Some(id),
            "the handler never leaks or destroys it"
        );
        assert!(list.ai_groups.group(id).is_some());
        // `AIGroup::groupMoveToPosition` reaches every member; neither lock
        // survives the `releaseWeaponLockForGroup(LOCKED_TEMPORARILY)`.
        for member in [first, second] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::MoveTo(_)
            ));
            assert_eq!(list.objects[member].weapon_set.lock, WeaponLock::NotLocked);
        }
    });
}

#[test]
fn attack_object_orders_the_group_at_the_victim() {
    with_game(|list, ctx, human, enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 60.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        let mut message = GameMessage::new(1059, 1);
        message.append_object_id_argument(list.objects[victim].id);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        for member in [first, second] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::Attack(_)
            ));
        }
    });
}

#[test]
fn stop_orders_idle_and_delays_a_stealth_unit_mood_check_by_one_draw() {
    with_game(|list, ctx, human, _enemy| {
        let stealth = spawn(list, ctx, b"StealthRifleman", human, [40.0, 40.0, 0.0]);
        assert_eq!(
            list.objects[stealth].status & iron_dunes_logic::death::status_bit("CAN_STEALTH"),
            iron_dunes_logic::death::status_bit("CAN_STEALTH")
        );
        let id = list.create_team_ai_group(ctx, human);
        // A unit that is not idle stops; `groupIdle` then draws
        // `GameLogicRandomValue(0, LOGICFRAMES_PER_SECOND)` because its AI
        // auto-acquires while idle but not while stealthed
        // (`AIGroup.cpp:2064-2087`).
        list.objects[stealth].weapon_set.lock = WeaponLock::NotLocked;
        let mut expected_random = ctx.random.clone();
        // `aiIdle`'s `IDLE_COUNTDOWN_DELAY` draw (two seconds), then the
        // stealth delay's own draw.
        let _idle_offset = expected_random.inclusive_i32(0, 60);
        let expected = expected_random.inclusive_i32(0, LOGICFRAMES_PER_SECOND as i32) as u32;
        // `StealthDelay = 45` is milliseconds: two logic frames.
        let stealth_delay = 2;
        let message = GameMessage::new(1074, 1);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        assert!(matches!(
            ai_state(list, stealth).machine.as_ref().unwrap().state,
            AiStateId::Idle
        ));
        let state = ai_state(list, stealth);
        assert_eq!(
            state.next_mood_check_time,
            ctx.frame.wrapping_add(stealth_delay).wrapping_add(expected)
        );
        assert!(!state.randomly_offset_mood_check);
    });
}

/// Replay Golden's inferno cannons 17970 and 17686 at frame 55196: their
/// default GPS Scrambler stealth (`GrantedBySpecialPower = Yes`, from
/// `DefaultThingTemplate`) has given them `CAN_STEALTH`, but
/// `canAutoAcquireWhileStealthed` is true for a special-power grant
/// (`AIUpdate.cpp:4483-4488`), so a player's order draws no stealth delay.
#[test]
fn a_special_power_stealth_grant_does_not_delay_the_mood_check() {
    with_game(|list, ctx, human, _enemy| {
        let stealth = spawn(list, ctx, b"GpsStealthRifleman", human, [40.0, 40.0, 0.0]);
        let can_stealth = iron_dunes_logic::death::status_bit("CAN_STEALTH");
        list.objects[stealth].status |= can_stealth;
        let id = list.create_team_ai_group(ctx, human);
        list.objects[stealth].weapon_set.lock = WeaponLock::NotLocked;
        let mut expected_random = ctx.random.clone();
        // Only `aiIdle`'s `IDLE_COUNTDOWN_DELAY` draw.
        let _idle_offset = expected_random.inclusive_i32(0, 60);
        let message = GameMessage::new(1074, 1);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        assert_eq!(
            ctx.random.inclusive_i32(0, 1_000_000),
            expected_random.inclusive_i32(0, 1_000_000),
            "no stealth-delay draw"
        );
        assert!(ai_state(list, stealth).randomly_offset_mood_check);
    });
}

#[test]
fn attack_move_guard_scatter_and_mine_clearing_reach_the_group() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);

        let mut attack_move = GameMessage::new(1069, 1);
        attack_move.append_location_argument([80.0, 80.0, 0.0]);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &attack_move, &mut transient).unwrap());
        for member in [first, second] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::AttackMoveTo(_)
            ));
        }

        let mut guard = GameMessage::new(1072, 1);
        guard.append_location_argument([70.0, 70.0, 0.0]);
        guard.append_integer_argument(1);
        assert!(orders::handle(list, ctx, &guard, &mut transient).unwrap());
        for member in [first, second] {
            let AiStateId::Guard(state) = &ai_state(list, member).machine.as_ref().unwrap().state
            else {
                panic!("a guard");
            };
            assert_eq!(state.mode, GuardMode::WithoutPursuit);
        }

        // Scatter needs the members idle enough to move; the order still
        // clears each goal and enters `MOVE_TO` (`AIGroup.cpp:1762-1812`).
        let scatter = GameMessage::new(1075, 1);
        assert!(orders::handle(list, ctx, &scatter, &mut transient).unwrap());
        for member in [first, second] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::MoveTo(_)
            ));
        }

        let mine_clearing = GameMessage::new(1096, 1);
        assert!(orders::handle(list, ctx, &mine_clearing, &mut transient).unwrap());
        // `WEAPONSET_MINE_CLEARING_DETAIL` (`module.rs`).
        let flag = 1 << 8;
        for member in [first, second] {
            assert_eq!(list.objects[member].weapon_set_flags & flag, flag);
        }
    });
}

#[test]
fn override_destination_falls_through_into_attack_object() {
    with_game(|list, ctx, human, enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
        let victim = spawn(list, ctx, b"Rifleman", enemy, [60.0, 60.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        // Retail reads argument 0 as a `Coord3D` for the override and then
        // again as an `ObjectID` in the `MSG_DO_ATTACK_OBJECT` fallthrough
        // (`GameLogicDispatch.cpp:1183-1227`): the first four bytes are the
        // object id. No active overridable power means the override is a
        // no-op; the attack still runs.
        let victim_id = list.objects[victim].id;
        let mut message = GameMessage::new(1086, 1);
        message.append_location_argument([f32::from_bits(victim_id), 0.0, 0.0]);
        message.append_integer_argument(0);
        message.append_object_id_argument(INVALID_ID);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        for member in [first, second] {
            assert!(matches!(
                ai_state(list, member).machine.as_ref().unwrap().state,
                AiStateId::Attack(_)
            ));
        }
    });
}

#[test]
fn create_formation_sets_the_group_and_an_unported_type_is_not_consumed() {
    with_game(|list, ctx, human, _enemy| {
        let unit = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);

        // `AI::reset` consumed `NO_FORMATION_ID`, so the first formation id
        // is 1. A single member is not an existing formation, so it takes
        // the new id; its offset from the one-member center is zero.
        let formation = GameMessage::new(1094, 1);
        assert!(orders::handle(list, ctx, &formation, &mut transient).unwrap());
        assert_eq!(list.objects[unit].formation_id, 1);
        assert_eq!(list.objects[unit].formation_offset, [0.0, 0.0]);
        assert_eq!(list.ai_groups.next_formation_id(), 2);

        // An unported type is not consumed.
        let other = GameMessage::new(1044, 1);
        assert!(!orders::handle(list, ctx, &other, &mut transient).unwrap());
    });
}

#[test]
fn add_waypoint_appends_and_keeps_the_path() {
    with_game(|list, ctx, human, _enemy| {
        let unit = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);
        let mut move_message = GameMessage::new(1068, 1);
        move_message.append_location_argument([80.0, 80.0, 0.0]);
        assert!(orders::handle(list, ctx, &move_message, &mut transient).unwrap());
        assert!(matches!(
            ai_state(list, unit).machine.as_ref().unwrap().state,
            AiStateId::MoveTo(_)
        ));

        let old_goal = ai_state(list, unit).machine.as_ref().unwrap().goal_position;
        // `privateFollowPathAppend`, effectively-moving branch: the current
        // goal becomes the first point of a two-point path
        // (`reference/ea-AIUpdate.cpp:3351-3380`).
        let mut waypoint = GameMessage::new(1071, 1);
        waypoint.append_location_argument([70.0, 90.0, 0.0]);
        assert!(orders::handle(list, ctx, &waypoint, &mut transient).unwrap());
        let machine = ai_state(list, unit).machine.as_ref().unwrap();
        assert!(matches!(machine.state, AiStateId::FollowPath(_)));
        assert_eq!(machine.goal_path.len(), 2);
        assert_eq!(machine.goal_path[0], old_goal);
    });
}

#[test]
fn follow_path_append_adds_dedupes_and_converts_a_move() {
    with_game(|list, ctx, human, _enemy| {
        let unit = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let module = ai_module(list, unit);
        // An idle unit gets a one-point path.
        ai_follow_path(
            list,
            ctx,
            unit,
            module,
            vec![[60.0, 40.0, 0.0]],
            INVALID_ID,
            CommandSource::Player,
            false,
        )
        .unwrap();
        assert!(matches!(
            ai_state(list, unit).machine.as_ref().unwrap().state,
            AiStateId::FollowPath(_)
        ));
        assert_eq!(
            ai_state(list, unit).machine.as_ref().unwrap().goal_path,
            [[60.0, 40.0, 0.0]]
        );

        // Following a non-empty path while moving: the point is appended.
        ai_follow_path_append(
            list,
            ctx,
            unit,
            module,
            [60.0, 60.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            ai_state(list, unit).machine.as_ref().unwrap().goal_path,
            [[60.0, 40.0, 0.0], [60.0, 60.0, 0.0]]
        );
        // `AIStateMachine::addToGoalPath` does not repeat the last point.
        ai_follow_path_append(
            list,
            ctx,
            unit,
            module,
            [60.0, 60.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            ai_state(list, unit)
                .machine
                .as_ref()
                .unwrap()
                .goal_path
                .len(),
            2
        );
        ai_follow_path_append(
            list,
            ctx,
            unit,
            module,
            [60.0, 80.0, 0.0],
            CommandSource::Player,
        )
        .unwrap();
        assert_eq!(
            ai_state(list, unit).machine.as_ref().unwrap().goal_path,
            [[60.0, 40.0, 0.0], [60.0, 60.0, 0.0], [60.0, 80.0, 0.0]]
        );
    });
}

#[test]
fn force_attack_keeps_a_same_owner_target() {
    with_game(|list, ctx, human, _enemy| {
        let attacker = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        // Not part of the selection, and same owner: a normal player attack
        // would reject it through the relationship/script-targetable gate;
        // `ATTACK_NEW_TARGET_FORCED` does not.
        let ally = spawn(list, ctx, b"Rifleman", human, [60.0, 60.0, 0.0]);
        let mut transient = Some(id);
        let mut force = GameMessage::new(1060, 1);
        force.append_object_id_argument(list.objects[ally].id);
        assert!(orders::handle(list, ctx, &force, &mut transient).unwrap());
        assert!(matches!(
            ai_state(list, attacker).machine.as_ref().unwrap().state,
            AiStateId::Attack(_)
        ));

        // The forced mark persists across updates: `cannot_possibly_attack`
        // checks `ATTACK_CONTINUED_TARGET_FORCED` every frame.
        iron_dunes_logic::frame::update_objects(list, ctx).unwrap();
        assert!(matches!(
            ai_state(list, attacker).machine.as_ref().unwrap().state,
            AiStateId::Attack(_)
        ));
    });
}

#[test]
fn special_power_at_location_passes_the_angle_to_the_ocl() {
    // The power needs a kind that `canDoSpecialPowerAtLocation` allows at a
    // location (a spy satellite: anywhere on the map); a power without an
    // `Enum` is refused, as `groupDoSpecialPowerAtLocation` asks it first.
    with_game(|list, ctx, human, _enemy| {
        let source = spawn(list, ctx, b"OCLSource", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        let power = ctx.special_powers.find(b"TestPower").expect("a power").id;
        assert_eq!(
            ctx.special_powers
                .find_by_id(power)
                .expect("the same power")
                .name,
            b"TestPower"
        );
        let marker_template = ctx.things.find_index(b"AngleMarker").expect("a marker");
        let mut transient = Some(id);
        let mut message = GameMessage::new(1041, 1);
        message.append_integer_argument(power as i32);
        message.append_location_argument([70.0, 70.0, 0.0]);
        message.append_real_argument(1.25);
        message.append_object_id_argument(INVALID_ID);
        message.append_integer_argument(0);
        message.append_object_id_argument(INVALID_ID);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        let marker = list
            .objects
            .iter()
            .position(|o| o.template == marker_template && o.id != INVALID_ID)
            .expect("the created marker");
        assert_eq!(list.objects[marker].orientation, 1.25);
        let _ = source;
    });
}

#[test]
fn evacuate_orders_a_structures_riders_out_from_the_player() {
    with_game(|list, ctx, human, _enemy| {
        let bunker = spawn(list, ctx, b"Bunker", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        let rider = spawn(list, ctx, b"Rifleman", human, [45.0, 40.0, 0.0]);
        list.objects[rider].contained_by = Some(bunker);
        list.objects[rider].contained_by_frame = 1;
        let mut transient = Some(id);
        let message = GameMessage::new(1054, 1);
        assert!(orders::handle(list, ctx, &message, &mut transient).unwrap());
        assert!(matches!(
            ai_state(list, rider).machine.as_ref().unwrap().state,
            AiStateId::Exit { .. }
        ));
        // `AIGroup::groupEvacuate` passes `CMD_FROM_PLAYER` to the contain.
        assert_eq!(
            ai_state(list, rider).last_command_source,
            iron_dunes_logic::module::CommandSource::Player
        );
    });
}

#[test]
fn group_is_idle_tracks_moving_members() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let id = list.create_team_ai_group(ctx, human);
        assert!(group_is_idle(list, &list.ai_group_members(id)));
        let mut move_message = GameMessage::new(1068, 1);
        move_message.append_location_argument([80.0, 80.0, 0.0]);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &move_message, &mut transient).unwrap());
        assert!(!group_is_idle(list, &list.ai_group_members(id)));
        let _ = first;
    });
}
