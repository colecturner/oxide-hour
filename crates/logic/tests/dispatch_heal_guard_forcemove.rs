//! `MSG_GET_HEALED`, `MSG_DO_GUARD_OBJECT` and `MSG_DO_FORCEMOVETO` in
//! `GameLogic::logicMessageDispatcher`
//! (`reference/checkouts/ea/GeneralsMD/Code/GameEngine/Source/GameLogic/System/GameLogicDispatch.cpp:788-800,
//! 847-860, 1122-1136`) and the `AIGroup` and `AIUpdateInterface` commands
//! they reach: `groupGetHealed` to `privateGetHealed`
//! (`AIUpdate.cpp:3735-3745`, behind `ActionManager::canGetHealedAt`,
//! `ActionManager.cpp:331-379`), `groupGuardObject` to `privateGuardObject`
//! (`AIUpdate.cpp:4092-4111`), and the group move a forced move shares
//! with `MSG_DO_MOVETO`.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai::guard::ai_guard;
use iron_dunes_logic::ai::moving::ai_get_healed_at;
use iron_dunes_logic::body::{health, BodyGlobals};
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::orders;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{
    AiState, AiStateId, CommandSource, GuardMode, GuardTarget, ModuleState,
};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_logic::weapon::WeaponLock;
use iron_dunes_logic::{partition, pathfind};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const MSG_GET_HEALED: i32 = 1063;
const MSG_DO_MOVETO: i32 = 1068;
const MSG_DO_FORCEMOVETO: i32 = 1070;
const MSG_DO_GUARD_POSITION: i32 = 1072;
const MSG_DO_GUARD_OBJECT: i32 = 1073;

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
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  VisionRange = 150
  ShroudClearingRange = 150
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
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
Object HurtRifleman
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  VisionRange = 150
  ShroudClearingRange = 150
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 40.0
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 1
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
Object BlindHurtRifleman
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 40.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HurtDrone
  KindOf = INFANTRY SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 40.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    ForbidPlayerCommands = Yes
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object HurtTruck
  KindOf = VEHICLE SELECTABLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 40.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Ferry
  KindOf = VEHICLE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = RailedTransportAIUpdate ModuleTag_AI
    PathPrefixName = Ferry
  End
  Locomotor = SET_NORMAL Legs
  Geometry = SPHERE
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object HealPad
  KindOf = STRUCTURE IMMOBILE HEAL_PAD
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY VEHICLE
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = HealContain ModuleTag_Heal
    ContainMax = 10
    TimeForFullHeal = 1000
    AllowInsideKindOf = INFANTRY
    AllowAlliesInside = Yes
    AllowNeutralInside = No
    AllowEnemiesInside = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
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

fn state(list: &ObjectList, object: usize) -> &AiStateId {
    &ai_state(list, object).machine.as_ref().unwrap().state
}

fn step(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    let frame = ctx.frame;
    pathfind::process_pathfind_queue(list, ctx, frame).unwrap();
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
}

fn message(kind: i32, target: u32) -> GameMessage {
    let mut m = GameMessage::new(kind, 1);
    m.append_object_id_argument(target);
    m
}

/// The goal of the unit's `AI_ENTER`, if that is its state.
fn entering(list: &ObjectList, object: usize) -> Option<u32> {
    match state(list, object) {
        AiStateId::Enter(enter) => Some(enter.goal),
        _ => None,
    }
}

// `groupGetHealed` asks every member; `canGetHealedAt` lets only hurt
// infantry go, which then `aiEnter` the pad and are healed inside it.
#[test]
fn get_healed_sends_only_hurt_infantry_into_the_pad() {
    with_game(|list, ctx, human, _enemy| {
        let pad = spawn(list, ctx, b"HealPad", human, [100.0, 100.0, 0.0]);
        let hurt = spawn(list, ctx, b"HurtRifleman", human, [100.0, 130.0, 0.0]);
        let whole = spawn(list, ctx, b"Rifleman", human, [130.0, 100.0, 0.0]);
        let truck = spawn(list, ctx, b"HurtTruck", human, [70.0, 100.0, 0.0]);
        let drone = spawn(list, ctx, b"HurtDrone", human, [100.0, 70.0, 0.0]);
        let pad_id = list.objects[pad].id;
        let before: Vec<AiStateId> = [whole, truck, drone]
            .iter()
            .map(|&o| state(list, o).clone())
            .collect();
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);
        let m = message(MSG_GET_HEALED, pad_id);
        assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
        assert_eq!(transient, Some(id));

        assert_eq!(entering(list, hurt), Some(pad_id));
        assert_eq!(
            ai_state(list, hurt).last_command_source,
            CommandSource::Player
        );
        // Full health, a vehicle (which gets repaired, not healed), and a
        // unit that forbids player commands keep their state.
        for (object, was) in [whole, truck, drone].into_iter().zip(before) {
            assert_eq!(state(list, object), &was);
        }

        let start = health(&list.objects[hurt]);
        assert_eq!(start, 40.0);
        for _ in 0..300 {
            step(list, ctx);
            if list.objects[hurt].contained_by == Some(pad) {
                break;
            }
        }
        assert_eq!(list.objects[hurt].contained_by, Some(pad));
        step(list, ctx);
        assert!(health(&list.objects[hurt]) > start);
        for object in [whole, truck, drone] {
            assert_eq!(list.objects[object].contained_by, None);
        }
    });
}

// `canGetHealedAt`'s target rules: a heal pad (a contain that would take
// the unit through `MSG_ENTER` is not enough), an ally's, alive and not
// sold; and an id that finds no object ends the case.
#[test]
fn get_healed_needs_a_live_allied_heal_pad() {
    with_game(|list, ctx, human, enemy| {
        let hurt = spawn(list, ctx, b"HurtRifleman", human, [100.0, 130.0, 0.0]);
        let bunker = spawn(list, ctx, b"Bunker", human, [100.0, 100.0, 0.0]);
        let theirs = spawn(list, ctx, b"HealPad", enemy, [160.0, 100.0, 0.0]);
        let sold = spawn(list, ctx, b"HealPad", human, [40.0, 100.0, 0.0]);
        let dead = spawn(list, ctx, b"HealPad", human, [40.0, 160.0, 0.0]);
        // `OBJECT_STATUS_SOLD`.
        list.objects[sold].status |= 1 << 19;
        list.objects[dead].effectively_dead = true;
        let was = state(list, hurt).clone();
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);
        for target in [bunker, theirs, sold, dead] {
            let m = message(MSG_GET_HEALED, list.objects[target].id);
            assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
            assert_eq!(state(list, hurt), &was, "target {target}");
        }
        let m = message(MSG_GET_HEALED, 0x00ff_ffff);
        assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
        assert_eq!(state(list, hurt), &was);
        // With no group (nothing selected) the message is still consumed.
        let good = spawn(list, ctx, b"HealPad", human, [160.0, 160.0, 0.0]);
        let m = message(MSG_GET_HEALED, list.objects[good].id);
        assert!(orders::handle(list, ctx, &m, &mut None).unwrap());
        assert_eq!(state(list, hurt), &was);
        // The same pad with the group: now it goes.
        assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
        assert_eq!(entering(list, hurt), Some(list.objects[good].id));
    });
}

// `isObjectShroudedForAction`: a human's unit may not use a pad it cannot
// see, unless a script gives the order.
#[test]
fn get_healed_refuses_a_fogged_pad_for_a_player_but_not_a_script() {
    with_game(|list, ctx, human, _enemy| {
        // Neither object clears any shroud, so after a partition update the
        // pad is fogged for its own player.
        let pad = spawn(list, ctx, b"HealPad", human, [300.0, 100.0, 0.0]);
        let hurt = spawn(list, ctx, b"BlindHurtRifleman", human, [60.0, 100.0, 0.0]);
        partition::update(list, ctx).unwrap();
        let pad_id = list.objects[pad].id;
        let was = state(list, hurt).clone();
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);
        let m = message(MSG_GET_HEALED, pad_id);
        assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
        assert_eq!(state(list, hurt), &was);

        let module = ai_module(list, hurt);
        ai_get_healed_at(list, ctx, hurt, module, pad_id, CommandSource::Script).unwrap();
        assert_eq!(entering(list, hurt), Some(pad_id));
    });
}

// `groupGuardObject` to `privateGuardObject`: each member's machine enters
// `AI_GUARD` on the object with the message's mode; a unit that forbids
// player commands does not listen, and an id that finds no object ends the
// case.
#[test]
fn guard_object_orders_each_member_to_guard_it() {
    with_game(|list, ctx, human, _enemy| {
        let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
        let drone = spawn(list, ctx, b"HurtDrone", human, [70.0, 40.0, 0.0]);
        let guarded = spawn(list, ctx, b"HurtTruck", human, [160.0, 160.0, 0.0]);
        let guarded_id = list.objects[guarded].id;
        // The guarded truck is on the same team, so it is told to guard
        // itself too, as retail's group would be.
        let id = list.create_team_ai_group(ctx, human);
        let mut transient = Some(id);
        let drone_was = state(list, drone).clone();

        let mut gone = message(MSG_DO_GUARD_OBJECT, 0x00ff_ffff);
        gone.append_integer_argument(1);
        let was = state(list, first).clone();
        assert!(orders::handle(list, ctx, &gone, &mut transient).unwrap());
        assert_eq!(state(list, first), &was);

        let mut m = message(MSG_DO_GUARD_OBJECT, guarded_id);
        m.append_integer_argument(1);
        assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
        for member in [first, second] {
            let AiStateId::Guard(guard) = state(list, member) else {
                panic!("a guard");
            };
            assert_eq!(guard.target_to_guard, guarded_id);
            assert_eq!(guard.mode, GuardMode::WithoutPursuit);
            assert_eq!(guard.area, None);
            assert_eq!(
                ai_state(list, member).last_command_source,
                CommandSource::Player
            );
        }
        assert_eq!(state(list, drone), &drone_was);

        // The guards go to the object they guard.
        let distance = |list: &ObjectList, o: usize| {
            let (a, b) = (list.objects[o].position, list.objects[guarded].position);
            ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
        };
        let far = distance(list, first);
        for _ in 0..90 {
            step(list, ctx);
        }
        assert!(
            distance(list, first) < far - 30.0,
            "{} from {far}",
            distance(list, first)
        );
        assert!(matches!(state(list, first), AiStateId::Guard(_)));
    });
}

// `MSG_DO_FORCEMOVETO` is `MSG_DO_MOVETO`'s body: temporary weapon locks
// are released and the group moves, leaving the same machines.
#[test]
fn force_moveto_is_the_group_move() {
    let run = |kind: i32| {
        let mut out = String::new();
        with_game(|list, ctx, human, _enemy| {
            let first = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
            let second = spawn(list, ctx, b"Rifleman", human, [100.0, 40.0, 0.0]);
            for member in [first, second] {
                list.objects[member].weapon_set.lock = WeaponLock::Temporarily;
            }
            let id = list.create_team_ai_group(ctx, human);
            let mut m = GameMessage::new(kind, 1);
            m.append_location_argument([160.0, 200.0, 0.0]);
            let mut transient = Some(id);
            assert!(orders::handle(list, ctx, &m, &mut transient).unwrap());
            for member in [first, second] {
                assert!(matches!(state(list, member), AiStateId::MoveTo(_)));
                assert_eq!(list.objects[member].weapon_set.lock, WeaponLock::NotLocked);
                out += &format!("{:?}\n", ai_state(list, member).machine);
            }
            for _ in 0..60 {
                step(list, ctx);
            }
            for member in [first, second] {
                out += &format!("{:?}\n", list.objects[member].position);
            }
        });
        out
    };
    let forced = run(MSG_DO_FORCEMOVETO);
    assert!(!forced.is_empty());
    assert_eq!(forced, run(MSG_DO_MOVETO));
}

// `MSG_DO_GUARD_POSITION` goes through `aiDoCommand` like every command:
// a unit whose AI has `ForbidPlayerCommands` ignores a player's order
// (`isAllowedToRespondToAiCommands`, `AIUpdate.cpp:2610-2615`), and so
// does a railed transport (`RailedTransportAIUpdate.cpp:263-267`); a
// script's order still reaches both.
#[test]
fn guard_position_is_refused_by_units_that_take_no_player_commands() {
    with_game(|list, ctx, human, _enemy| {
        let rifleman = spawn(list, ctx, b"Rifleman", human, [40.0, 40.0, 0.0]);
        let drone = spawn(list, ctx, b"HurtDrone", human, [70.0, 40.0, 0.0]);
        let ferry = spawn(list, ctx, b"Ferry", human, [100.0, 40.0, 0.0]);
        let was: Vec<AiStateId> = [drone, ferry]
            .iter()
            .map(|&o| state(list, o).clone())
            .collect();
        let id = list.create_team_ai_group(ctx, human);
        let mut guard = GameMessage::new(MSG_DO_GUARD_POSITION, 1);
        guard.append_location_argument([120.0, 120.0, 0.0]);
        guard.append_integer_argument(0);
        let mut transient = Some(id);
        assert!(orders::handle(list, ctx, &guard, &mut transient).unwrap());
        assert!(matches!(state(list, rifleman), AiStateId::Guard(_)));
        for (object, was) in [drone, ferry].into_iter().zip(was) {
            assert_eq!(state(list, object), &was);
        }
        for object in [drone, ferry] {
            let module = ai_module(list, object);
            ai_guard(
                list,
                ctx,
                object,
                module,
                GuardTarget::Position([120.0, 120.0, 0.0]),
                GuardMode::Normal,
                CommandSource::Script,
            )
            .unwrap();
            assert!(matches!(state(list, object), AiStateId::Guard(_)));
        }
    });
}
