//! `NAMED_HAS_FREE_CONTAINER_SLOTS`: the named unit's container has fewer
//! riders than its maximum, per EA `evaluateNamedHasFreeContainerSlots`
//! (`ScriptConditions.cpp`). A missing unit, a unit without a container and a
//! container kind whose accessors this port has not written all answer false
//! without stopping.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::moving::ai_enter;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::new_map;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::script_templates::{action, condition};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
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
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = No
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Rifleman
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
Object Crate
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object MobNexusPost
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = MobNexusContain ModuleTag_Contain
    Slots = 2
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Turret
  KindOf = PORTABLE_STRUCTURE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 8
End
Object Overlord
  KindOf = VEHICLE
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = OverlordContain ModuleTag_Contain
    Slots = 1
    AllowInsideKindOf = PORTABLE_STRUCTURE
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
";

/// A game with the neutral player and `Player_1`, both America. The setup
/// runs before the script engine exists, so entering riders cannot evaluate
/// a half-filled container; the scripts then run once against the final
/// object names.
fn with_game<S, C>(scripts: ScriptList, setup: S, check: C)
where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
    C: FnOnce(&ObjectList),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Player_1", true)] {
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
    let team = players.players[1].default_team.expect("Player_1's team");

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut random = Random::new(1);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    {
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
        setup(&mut list, &mut ctx, team);
    }

    list.scripts = Some(new_map(
        &teams,
        &mut keys,
        &mut random,
        &[None, Some(&scripts)],
    ));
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
    match update_objects(&mut list, &mut ctx) {
        Ok(()) => check(&list),
        Err(error) => {
            assert_ne!(
                error.kind(),
                std::io::ErrorKind::Unsupported,
                "NAMED_HAS_FREE_CONTAINER_SLOTS must answer, not stop: {error}"
            );
            panic!("the scripts stopped: {error}");
        }
    }
}

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter()
    }
}

/// A script that sets `flag` when the free-slot condition on `unit` holds.
fn free_slots(flag: &[u8], unit: &[u8]) -> Script {
    Script {
        name: flag.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::NAMED_HAS_FREE_CONTAINER_SLOTS,
            parameters: vec![name_parameter(unit)],
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(flag), {
                Parameter {
                    int: 1,
                    ..parameter()
                }
            }],
        }],
        false_actions: Vec::new(),
    }
}

/// A script that sets `flag` when an adjacent evaluator arm still answers.
fn named_building_is_empty(flag: &[u8], unit: &[u8]) -> Script {
    Script {
        name: flag.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot: false,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions: vec![vec![Condition {
            condition_type: condition::NAMED_BUILDING_IS_EMPTY,
            parameters: vec![name_parameter(unit)],
        }]],
        actions: vec![ScriptAction {
            action_type: action::SET_FLAG,
            parameters: vec![name_parameter(flag), {
                Parameter {
                    int: 1,
                    ..parameter()
                }
            }],
        }],
        false_actions: Vec::new(),
    }
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    script_name: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    list.objects[object].name = script_name.to_vec();
    object
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module")
}

/// Orders the rider into the container through `AIEnterState`, as a player
/// or a script order does.
fn enter_container(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    rider: usize,
) {
    partition::update(list, ctx).unwrap();
    update_objects(list, ctx).unwrap();
    let module = ai_module(list, rider);
    ai_enter(list, ctx, rider, module, container, CommandSource::Script).unwrap();
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        if list.objects[rider].contained_by == Some(container) {
            return;
        }
    }
    panic!("the rider did not enter the container");
}

fn garrison_riders(list: &ObjectList, building: usize) -> usize {
    let ModuleState::Garrison(state) = &list.objects[building]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison")
        .state
    else {
        unreachable!("a garrison");
    };
    state.contain.contained.len()
}

fn transport_riders(list: &ObjectList, container: usize) -> usize {
    let ModuleState::Transport(state) = &list.objects[container]
        .modules
        .iter()
        .find(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport")
        .state
    else {
        unreachable!("a transport");
    };
    state.contained.len()
}

/// A rider that has just entered can still be in `AIEnterState` until its
/// next update; the port's collision pass would then ask the overlord to
/// enter itself again and stop on its redirected contain. End the state as
/// `AIEnterState` ends it once the containing is done.
fn settle_enter(list: &mut ObjectList, rider: usize) {
    let module = ai_module(list, rider);
    if let ModuleState::Ai(state) = &mut list.objects[rider].modules[module].state {
        if let Some(machine) = state.machine.as_mut() {
            machine.state = AiStateId::Idle;
        }
    }
}

fn overlord_redirects(list: &ObjectList, overlord: usize) -> bool {
    list.objects[overlord].modules.iter().any(
        |m| matches!(&m.state, ModuleState::Overlord(contain) if contain.redirection_activated),
    )
}

#[test]
fn free_container_slots_read_the_garrison_riders_and_keep_unsupported_out() {
    let scripts = vec![
        free_slots(b"OneHasRoom", b"BunkerOne"),
        free_slots(b"TwoHasNoRoom", b"BunkerTwo"),
        free_slots(b"EmptyHasRoom", b"BunkerZero"),
        free_slots(b"MissingHasRoom", b"Missing"),
        free_slots(b"NoContainHasRoom", b"Crate"),
        free_slots(b"NexusUnported", b"Nexus"),
        named_building_is_empty(b"EmptyBuilding", b"BunkerZero"),
        named_building_is_empty(b"OccupiedBuilding", b"BunkerOne"),
    ];
    with_game(
        ScriptList {
            scripts,
            groups: Vec::new(),
        },
        |list, ctx, team| {
            let one = spawn(
                list,
                ctx,
                b"Bunker",
                b"BunkerOne",
                team,
                [100.0, 100.0, 0.0],
            );
            let rider = spawn(
                list,
                ctx,
                b"Rifleman",
                b"RiderOne",
                team,
                [100.0, 100.0, 0.0],
            );
            enter_container(list, ctx, one, rider);
            assert_eq!(garrison_riders(list, one), 1);

            let two = spawn(
                list,
                ctx,
                b"Bunker",
                b"BunkerTwo",
                team,
                [300.0, 300.0, 0.0],
            );
            for name in [b"RiderTwoA".as_slice(), b"RiderTwoB".as_slice()] {
                let rider = spawn(list, ctx, b"Rifleman", name, team, [300.0, 300.0, 0.0]);
                enter_container(list, ctx, two, rider);
            }
            assert_eq!(garrison_riders(list, two), 2);

            let zero = spawn(
                list,
                ctx,
                b"Bunker",
                b"BunkerZero",
                team,
                [500.0, 500.0, 0.0],
            );
            assert_eq!(garrison_riders(list, zero), 0);

            spawn(list, ctx, b"Crate", b"Crate", team, [700.0, 700.0, 0.0]);
            // `MobNexusContain::getContainMax` (its `Slots`) is not one of
            // the accessors this port has written, so the condition answers
            // false rather than stopping; the accessor belongs to
            // the `contain` module, not to the condition.
            spawn(
                list,
                ctx,
                b"MobNexusPost",
                b"Nexus",
                team,
                [800.0, 800.0, 0.0],
            );
        },
        |list| {
            let engine = list.scripts.as_ref().expect("the script engine");
            assert_eq!(engine.flag(b"OneHasRoom"), Some(true));
            assert_eq!(engine.flag(b"TwoHasNoRoom"), None);
            assert_eq!(engine.flag(b"EmptyHasRoom"), Some(true));
            assert_eq!(engine.flag(b"MissingHasRoom"), None);
            assert_eq!(engine.flag(b"NoContainHasRoom"), None);
            assert_eq!(engine.flag(b"NexusUnported"), None);
            assert_eq!(engine.flag(b"EmptyBuilding"), Some(true));
            assert_eq!(engine.flag(b"OccupiedBuilding"), None);
        },
    );
}

/// `OverlordContain::getContainCount` and `getContainMax` both forward to
/// the contain of the rider it redirects to (`reference/ea-OverlordContain.cpp`
/// 446-455 and 474-481), so the condition reads the turret's slots, not the
/// overlord's own one-slot list that already holds the turret.
#[test]
fn an_activated_overlord_forwards_free_slots_to_its_riders_container() {
    let scripts = vec![
        free_slots(b"RidingHasRoom", b"OverlordRiding"),
        free_slots(b"FullHasNoRoom", b"OverlordFull"),
        free_slots(b"LoneHasRoom", b"OverlordLone"),
    ];
    with_game(
        ScriptList {
            scripts,
            groups: Vec::new(),
        },
        |list, ctx, team| {
            let riding = spawn(
                list,
                ctx,
                b"Overlord",
                b"OverlordRiding",
                team,
                [100.0, 100.0, 0.0],
            );
            let turret = spawn(
                list,
                ctx,
                b"Turret",
                b"TurretRiding",
                team,
                [100.0, 100.0, 0.0],
            );
            enter_container(list, ctx, riding, turret);
            settle_enter(list, turret);
            assert_eq!(list.objects[turret].contained_by, Some(riding));
            assert!(overlord_redirects(list, riding));
            assert_eq!(transport_riders(list, turret), 0);

            let full = spawn(
                list,
                ctx,
                b"Overlord",
                b"OverlordFull",
                team,
                [300.0, 300.0, 0.0],
            );
            let turret = spawn(
                list,
                ctx,
                b"Turret",
                b"TurretFull",
                team,
                [300.0, 300.0, 0.0],
            );
            enter_container(list, ctx, full, turret);
            settle_enter(list, turret);
            for name in [b"TurretRiderA".as_slice(), b"TurretRiderB".as_slice()] {
                let rider = spawn(list, ctx, b"Rifleman", name, team, [300.0, 300.0, 0.0]);
                enter_container(list, ctx, turret, rider);
            }
            assert!(overlord_redirects(list, full));
            assert_eq!(transport_riders(list, turret), 2);

            spawn(
                list,
                ctx,
                b"Overlord",
                b"OverlordLone",
                team,
                [500.0, 500.0, 0.0],
            );
        },
        |list| {
            let engine = list.scripts.as_ref().expect("the script engine");
            // The overlord's own list is full in both ridden cases; the
            // redirected turret has two slots, empty then full.
            assert_eq!(engine.flag(b"RidingHasRoom"), Some(true));
            assert_eq!(engine.flag(b"FullHasNoRoom"), None);
            assert_eq!(engine.flag(b"LoneHasRoom"), Some(true));
        },
    );
}
