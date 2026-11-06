// `SpecialPowerCompletionDie` on a `DeliverPayload` transport: the
// first formation member's death notes the power as completed for the
// controlling player through the real script condition, from the primary;
// later members' creator is `INVALID_ID` and they note nothing. A payload
// or container's die, a missing power, a die whose creator was never set
// and a die mux that does not apply are the remaining cases.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::armor::DEATH_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use iron_dunes_map::script_templates::{action, condition, parameter};
use iron_dunes_map::sides::{SidesInfo, SidesList};
use std::io::ErrorKind;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
SpecialPower SuperweaponTest
  ReloadTime = 3000
End
Locomotor PlaneWings
  Surfaces = AIR
  Appearance = WINGS
  ZAxisBehavior = ABSOLUTE_HEIGHT
  PreferredHeight = 100
  Lift = 3600
  Speed = 30
  MinSpeed = 30
  Acceleration = 30
  Braking = 30
  TurnRate = 90
End
ObjectCreationList OCL_Delivery
  DeliverPayload
    Transport = DeliveryTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    Payload = DeliveryPayload 1
  End
End
ObjectCreationList OCL_PayloadDieDelivery
  DeliverPayload
    Transport = PlainTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    Payload = PayloadWithDie 1
  End
End
ObjectCreationList OCL_FormationDelivery
  DeliverPayload
    Transport = DeliveryTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    FormationSize = 2
    FormationSpacing = 10
    Payload = DeliveryPayload 1
  End
End
ObjectCreationList OCL_ChuteDieDelivery
  DeliverPayload
    Transport = PlainTransport
    MaxAttempts = 1
    DeliveryDistance = 10
    DropDelay = 0
    PutInContainer = ChuteWithDie
    Payload = DeliveryPayload 1
  End
End
Object DeliverySite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_Delivery
    MinDelay = 100
    MaxDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object PayloadDieSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_PayloadDieDelivery
    MinDelay = 100
    MaxDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object FormationSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_FormationDelivery
    MinDelay = 100
    MaxDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object ChuteDieSite
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = OCLUpdate ModuleTag_OCL
    OCL = OCL_ChuteDieDelivery
    MinDelay = 100
    MaxDelay = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object DeliveryTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object PlainTransport
  KindOf = AIRCRAFT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DeliverPayloadAIUpdate ModuleTag_AI
  End
  Locomotor = SET_NORMAL PlaneWings
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 2
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
    NumberOfExitPaths = 0
    DoorOpenTime = 0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DeliveryPayload
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object ChuteWithDie
  KindOf = PARACHUTE UNATTACKABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Behavior = ParachuteContain ModuleTag_Contain
    ParachuteOpenDist = 12.5
    AllowInsideKindOf = INFANTRY
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 4
End
Object PayloadWithDie
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DieWithPower
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DieWithoutPower
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
Object DieWrongMux
  KindOf = INFANTRY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SpecialPowerCompletionDie ModuleTag_Die
    SpecialPowerTemplate = SuperweaponTest
    DeathTypes = NONE
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
End
";

/// The neutral player and `Player_1`, whose scripts run, on a 200 by 200
/// map. A script list, when given, is `Player_1`'s.
fn with_game<F>(scripts: Option<ScriptList>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 1000.0;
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
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, None);
    let mut random = Random::new(1);
    if let Some(scripts) = &scripts {
        list.scripts = Some(script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &[None, Some(scripts)],
        ));
    }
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx);
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    pos: [f32; 3],
    team: usize,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn found(list: &ObjectList, ctx: &NewObjectContext<'_>, name: &[u8]) -> Option<usize> {
    let template = ctx.things.find_index(name).expect("a template");
    list.objects
        .iter()
        .position(|o| o.template == template && o.id != INVALID_ID)
}

fn lethal(death: &str) -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: DEATH_NAMES
            .iter()
            .position(|name| *name == death)
            .expect("a death type"),
        source: None,
        amount: 1000.0,
        kill: false,
    }
}

fn notes(list: &ObjectList) -> &[(usize, Vec<u8>, u32)] {
    &list
        .scripts
        .as_ref()
        .expect("the script engine")
        .finished_special_powers
}

fn parameter(parameter_type: i32) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int: 0,
        real: 0.0,
        string: Vec::new(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn name_parameter(parameter_type: i32, name: &[u8]) -> Parameter {
    Parameter {
        string: name.to_vec(),
        ..parameter(parameter_type)
    }
}

fn int_parameter(value: i32) -> Parameter {
    Parameter {
        int: value,
        ..parameter(parameter::INT)
    }
}

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

/// A `Player_1` script that sets `Flag` once it is told SuperweaponTest
/// completed.
fn completed_power_script() -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"CompletedPower".to_vec(),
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
                condition_type: condition::PLAYER_COMPLETED_SPECIAL_POWER,
                parameters: vec![
                    name_parameter(parameter::SIDE, b"Player_1"),
                    name_parameter(parameter::SPECIAL_POWER, b"SuperweaponTest"),
                ],
            }]],
            actions: vec![then(
                action::SET_FLAG,
                vec![
                    name_parameter(parameter::FLAG, b"Completed"),
                    int_parameter(1),
                ],
            )],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    }
}

#[test]
fn a_delivery_transport_notes_its_completed_power_from_the_primary() {
    with_game(Some(completed_power_script()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"DeliverySite", [0.0, 0.0, 0.0], team);
        let primary_id = list.objects[primary].id;
        let mut transport = None;
        while ctx.frame < 20 {
            update_objects(list, ctx).unwrap();
            if let Some(index) = found(list, ctx, b"DeliveryTransport") {
                transport = Some(index);
                break;
            }
        }
        let transport = transport.expect("the delivery transport");
        assert_eq!(
            list.objects[transport].producer, primary_id,
            "the transport was created from the primary object"
        );
        assert_eq!(
            list.objects[transport].status & OBJECT_STATUS_DESTROYED,
            0,
            "the transport was destroyed before it could be killed"
        );
        attempt_damage(list, ctx, transport, &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list),
            [(1, b"SuperweaponTest".to_vec(), primary_id)],
            "the transport's death notes its power once, from the primary"
        );
        // The real condition consumes the note and sets its flag.
        script_engine::update(list, ctx).unwrap();
        assert!(notes(list).is_empty(), "the condition consumed the note");
        assert_eq!(
            list.scripts.as_ref().unwrap().flag(b"Completed"),
            Some(true)
        );
    });
}

#[test]
fn only_the_first_formation_transport_notes_the_power() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"FormationSite", [0.0, 0.0, 0.0], team);
        let primary_id = list.objects[primary].id;
        let template = ctx
            .things
            .find_index(b"DeliveryTransport")
            .expect("a template");
        let mut transports = Vec::new();
        while ctx.frame < 20 && transports.len() < 2 {
            update_objects(list, ctx).unwrap();
            transports = list
                .objects
                .iter()
                .enumerate()
                .filter(|(_, o)| o.template == template && o.id != INVALID_ID)
                .map(|(index, _)| index)
                .collect();
        }
        assert_eq!(transports.len(), 2, "the whole formation was made");
        for &transport in &transports {
            assert_eq!(
                list.objects[transport].producer, primary_id,
                "every transport's producer is still the primary"
            );
        }
        let second = list.objects[transports[1]].id;
        attempt_damage(list, ctx, transports[0], &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list),
            [(1, b"SuperweaponTest".to_vec(), primary_id)],
            "the first transport's die creator is the primary"
        );
        let second = list.find(second).expect("the second transport is alive");
        attempt_damage(list, ctx, second, &lethal("NORMAL")).unwrap();
        assert_eq!(
            notes(list).len(),
            1,
            "the wingman's creator is INVALID_ID, so its death notes nothing"
        );
    });
}

#[test]
fn a_payload_with_the_die_keeps_the_explicit_unsupported_stop() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"PayloadDieSite", [0.0, 0.0, 0.0], team);
        let mut error = None;
        while ctx.frame < 20 {
            if let Err(e) = update_objects(list, ctx) {
                error = Some(e);
                break;
            }
        }
        let error = error.expect("the payload die was not stopped");
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(
            error
                .to_string()
                .contains("a delivery's special power tracking is not ported"),
            "{error}"
        );
        assert!(notes(list).is_empty());
    });
}

#[test]
fn a_container_with_the_die_keeps_the_explicit_unsupported_stop() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        spawn(list, ctx, b"ChuteDieSite", [0.0, 0.0, 0.0], team);
        let mut error = None;
        while ctx.frame < 20 {
            if let Err(e) = update_objects(list, ctx) {
                error = Some(e);
                break;
            }
        }
        let error = error.expect("the container die was not stopped");
        assert_eq!(error.kind(), ErrorKind::Unsupported);
        assert!(
            error
                .to_string()
                .contains("a delivery container's special power tracking is not ported"),
            "{error}"
        );
        assert!(notes(list).is_empty());
    });
}

#[test]
fn a_die_without_a_power_notes_nothing() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"DeliverySite", [0.0, 0.0, 0.0], team);
        let die = spawn(list, ctx, b"DieWithoutPower", [20.0, 0.0, 0.0], team);
        list.objects[die].producer = list.objects[primary].id;
        attempt_damage(list, ctx, die, &lethal("NORMAL")).unwrap();
        assert!(notes(list).is_empty());
    });
}

#[test]
fn a_die_with_no_creator_notes_nothing() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let die = spawn(list, ctx, b"DieWithPower", [20.0, 0.0, 0.0], team);
        assert_eq!(list.objects[die].producer, INVALID_ID);
        attempt_damage(list, ctx, die, &lethal("NORMAL")).unwrap();
        assert!(notes(list).is_empty());
    });
}

#[test]
fn a_generic_die_does_not_take_its_producer_as_creator() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"DeliverySite", [0.0, 0.0, 0.0], team);
        let die = spawn(list, ctx, b"DieWithPower", [20.0, 0.0, 0.0], team);
        list.objects[die].producer = list.objects[primary].id;
        attempt_damage(list, ctx, die, &lethal("NORMAL")).unwrap();
        assert!(
            notes(list).is_empty(),
            "only setCreator names the die's creator; a producer is not one"
        );
    });
}

#[test]
fn a_die_mux_that_does_not_apply_notes_nothing() {
    with_game(Some(ScriptList::default()), |list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let primary = spawn(list, ctx, b"DeliverySite", [0.0, 0.0, 0.0], team);
        let die = spawn(list, ctx, b"DieWrongMux", [20.0, 0.0, 0.0], team);
        list.objects[die].producer = list.objects[primary].id;
        attempt_damage(list, ctx, die, &lethal("NORMAL")).unwrap();
        assert!(notes(list).is_empty());
    });
}
