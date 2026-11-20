// `UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE` and
// `TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE`: the closest template or
// `ObjectTypes` list entry inside the named trigger, from the unit or the
// team's estimate (its first member).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiMachine, AiStateId, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, Object, ObjectList, INVALID_ID,
};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::script_engine::new_map;
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::polygon_trigger::PolygonTrigger;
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
Object MoverThing
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TargetThing
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TargetA
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object TargetC
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object EmptyTarget
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A game with the neutral player and `Player_1`, both America, and a
/// two-member `TeamA` of its own. `Zone` is x 120..300 and y 0..200.
fn with_game<F>(scripts: ScriptList, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys: NameKeyGenerator = std::mem::take(&mut data.name_keys);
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
    let mut team_dict = Dict::default();
    team_dict.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString(b"TeamA".to_vec()),
    );
    team_dict.set(
        keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString(b"Player_1".to_vec()),
    );
    sides.teams.push(team_dict);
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
    let team = teams
        .create_team(b"TeamA", &mut keys)
        .expect("the TeamA instance");

    let height_map = WorldHeightMap {
        width: 100,
        height: 100,
        data: vec![16; 100 * 100],
        boundaries: vec![(99, 99)],
        ..WorldHeightMap::default()
    };
    let triggers = [PolygonTrigger {
        trigger_name: b"Zone".to_vec(),
        points: vec![[120, 0, 0], [300, 0, 0], [300, 200, 0], [120, 200, 0]],
        ..PolygonTrigger::default()
    }];
    let terrain = Terrain::new(&height_map, &triggers, false);

    let mut random = Random::new(1);
    let mut list = ObjectList::default();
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
    list.partition.init(&data.global_data, Some(&terrain));
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team);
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

fn then(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script_list(actions: Vec<ScriptAction>) -> ScriptList {
    ScriptList {
        scripts: vec![Script {
            name: b"MoveNearest".to_vec(),
            comment: Vec::new(),
            condition_comment: Vec::new(),
            action_comment: Vec::new(),
            is_active: true,
            is_one_shot: true,
            easy: true,
            normal: true,
            hard: true,
            is_subroutine: false,
            delay_evaluation_seconds: 0,
            or_conditions: vec![vec![Condition {
                condition_type: condition::CONDITION_TRUE,
                parameters: Vec::new(),
            }]],
            actions,
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    }
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let template = ctx.things.find_index(template).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, at).unwrap();
    object
}

fn spawn_named(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: &[u8],
    name: &[u8],
    team: usize,
    at: [f32; 3],
) -> usize {
    let object = spawn(list, ctx, template, team, at);
    list.objects[object].name = name.to_vec();
    object
}

fn machine(object: &Object) -> &AiMachine {
    let module = object
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AI module");
    match &object.modules[module].state {
        ModuleState::Ai(ai) => ai.machine.as_ref().expect("the AI state machine"),
        _ => unreachable!(),
    }
}

#[test]
fn team_moves_each_member_to_the_closest_target_inside_the_trigger() {
    let scripts = script_list(vec![then(
        action::TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
        vec![
            name_parameter(b"TeamA"),
            name_parameter(b"TargetThing"),
            name_parameter(b"Zone"),
        ],
    )]);
    with_game(scripts, |list, ctx, team| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        // Closer to the estimate than both targets, but outside the zone.
        let target_b = spawn(list, ctx, b"TargetThing", neutral, [110.0, 100.0, 0.0]);
        let target_a = spawn(list, ctx, b"TargetThing", neutral, [150.0, 100.0, 0.0]);
        spawn(list, ctx, b"TargetThing", neutral, [180.0, 100.0, 0.0]);
        // Made second then first: the members are newest first.
        let second = spawn(list, ctx, b"MoverThing", team, [400.0, 400.0, 0.0]);
        let first = spawn(list, ctx, b"MoverThing", team, [100.0, 100.0, 0.0]);
        assert_eq!(ctx.teams.teams[team].members, [first, second]);

        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("the team move is ported");
        let target_a_id = list.objects[target_a].id;
        assert_ne!(target_a_id, list.objects[target_b].id);
        for member in [first, second] {
            let m = machine(&list.objects[member]);
            assert!(matches!(m.state, AiStateId::MoveTo(_)));
            assert_eq!(m.goal_object, target_a_id);
            assert_eq!(m.goal_position, [150.0, 100.0, 0.0]);
        }
    });
}

#[test]
fn unit_variant_and_object_type_list_pick_the_nearest() {
    let scripts = script_list(vec![
        then(
            action::OBJECTLIST_ADDOBJECTTYPE,
            vec![name_parameter(b"MyTargets"), name_parameter(b"TargetA")],
        ),
        then(
            action::OBJECTLIST_ADDOBJECTTYPE,
            vec![name_parameter(b"MyTargets"), name_parameter(b"TargetC")],
        ),
        then(
            action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
            vec![
                name_parameter(b"Mover"),
                name_parameter(b"MyTargets"),
                name_parameter(b"Zone"),
            ],
        ),
    ]);
    with_game(scripts, |list, ctx, team| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        // TargetB is the same template as TargetA and closer, but outside.
        let target_b = spawn(list, ctx, b"TargetA", neutral, [110.0, 100.0, 0.0]);
        let target_a = spawn(list, ctx, b"TargetA", neutral, [150.0, 100.0, 0.0]);
        spawn(list, ctx, b"TargetC", neutral, [180.0, 100.0, 0.0]);
        let bystander = spawn_named(
            list,
            ctx,
            b"MoverThing",
            b"Bystander",
            team,
            [250.0, 200.0, 0.0],
        );
        let mover = spawn_named(
            list,
            ctx,
            b"MoverThing",
            b"Mover",
            team,
            [100.0, 100.0, 0.0],
        );

        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("the unit move is ported");
        let target_a_id = list.objects[target_a].id;
        assert_ne!(target_a_id, list.objects[target_b].id);
        let m = machine(&list.objects[mover]);
        assert!(matches!(m.state, AiStateId::MoveTo(_)));
        assert_eq!(m.goal_object, target_a_id);
        assert_eq!(m.goal_position, [150.0, 100.0, 0.0]);

        let bystander = machine(&list.objects[bystander]);
        assert_eq!(bystander.state, AiStateId::Idle);
        assert_eq!(bystander.goal_object, INVALID_ID);
    });
}

#[test]
fn missing_template_trigger_or_team_is_a_no_op() {
    let scripts = script_list(vec![
        then(
            action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
            vec![
                name_parameter(b"Mover"),
                name_parameter(b"TargetA"),
                name_parameter(b"NoSuchTrigger"),
            ],
        ),
        then(
            action::TEAM_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
            vec![
                name_parameter(b"NoSuchTeam"),
                name_parameter(b"TargetA"),
                name_parameter(b"Zone"),
            ],
        ),
        // The template exists but has no instance: the template branch
        // returns before moving.
        then(
            action::UNIT_MOVE_TOWARDS_NEAREST_OBJECT_TYPE,
            vec![
                name_parameter(b"Mover"),
                name_parameter(b"EmptyTarget"),
                name_parameter(b"Zone"),
            ],
        ),
    ]);
    with_game(scripts, |list, ctx, team| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        spawn(list, ctx, b"TargetA", neutral, [150.0, 100.0, 0.0]);
        let mover = spawn_named(
            list,
            ctx,
            b"MoverThing",
            b"Mover",
            team,
            [100.0, 100.0, 0.0],
        );

        partition::update(list, ctx).unwrap();
        update_objects(list, ctx).expect("the missing cases are no-ops");
        let m = machine(&list.objects[mover]);
        assert_eq!(m.state, AiStateId::Idle);
        assert_eq!(m.goal_object, INVALID_ID);
        assert_eq!(m.goal_position, [0.0, 0.0, 0.0]);
    });
}
