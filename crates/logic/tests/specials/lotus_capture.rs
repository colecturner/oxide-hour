// `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING`: approach, preparation, capture and
// interruption through the real `SpecialAbilityUpdate` lifecycle.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::capture::is_undetected_defector;
use oxide_hour_logic::death::status_bit;
use oxide_hour_logic::destroy::destroy_object;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{
    new_object, set_position, NewObjectContext, ObjectList, INVALID_ID,
};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::special_ability::{PackingState, SpecialAbility};
use oxide_hour_logic::special_power::do_special_power_at_object;
use oxide_hour_logic::team::TeamFactory;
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
SpecialPower CaptureBuilding
  Enum = SPECIAL_BLACKLOTUS_CAPTURE_BUILDING
  ReloadTime = 1000
End
Object EnemyBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 20
End
Object DataStream
  KindOf = IMMOBILE
End
Object Lotus
  KindOf = INFANTRY
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Behavior = PhysicsBehavior ModuleTag_Physics
    Mass = 10
  End
  Locomotor = SET_NORMAL Legs
  Behavior = SpecialAbility ModuleTag_Power
    SpecialPowerTemplate = CaptureBuilding
    UpdateModuleStartsAttack = Yes
  End
  Behavior = SpecialAbilityUpdate ModuleTag_Ability
    SpecialPowerTemplate = CaptureBuilding
    StartAbilityRange = 150
    PreparationTime = 150
    NeedToFaceTarget = No
    ApproachRequiresLOS = No
    SpecialObject = DataStream
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
";

/// A three-player game with no build lists or map objects.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Computer", false)] {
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let mut list = ObjectList::default();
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn module_of(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SpecialAbility(_)))
        .expect("a SpecialAbilityUpdate")
}

fn ai_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Ai(_)))
        .expect("an AIUpdateInterface")
}

fn ability(list: &ObjectList, object: usize) -> &SpecialAbility {
    let ModuleState::SpecialAbility(state) =
        &list.objects[object].modules[module_of(list, object)].state
    else {
        unreachable!("a SpecialAbilityUpdate")
    };
    state
}

fn timer_ready_frame(list: &ObjectList, object: usize) -> Option<u32> {
    list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            ModuleState::SpecialPower(timer) => Some(timer.available_on_frame),
            _ => None,
        })
}

/// A model condition as a bit, from the same name table the engine uses.
fn condition_bit(name: &str) -> u128 {
    let index = oxide_hour_data::module::MODEL_CONDITION_NAMES
        .iter()
        .position(|&n| n == name)
        .expect("a model condition");
    1 << index
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

#[test]
fn lotus_takes_an_enemy_building_after_its_preparation_and_recharges_at_trigger() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", building).unwrap();
        assert!(ability(list, lotus).active);
        // No unpacking to do: preparation starts at once, in range and without
        // facing, and the countdown is the data's five frames.
        // The module wakes for the frame after the one that initiated it.
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(ability(list, lotus).prep_frames, 5);
        assert_eq!(ability(list, lotus).packing, PackingState::Unpacked);
        assert_ne!(list.objects[lotus].status & status_bit("USING_ABILITY"), 0);
        // `SPECIAL_BLACKLOTUS_CAPTURE_BUILDING` shares the hackers' case of
        // `startPreparation`: it makes the special object (the data stream)
        // and, having made it, clears UNPACKING and sets FIRING_A, not the
        // infantry capture's RAISING_FLAG.
        let streams = ability(list, lotus).special_object_ids.clone();
        assert_eq!(streams.len(), 1);
        let stream = list.find(streams[0]).expect("the data stream");
        assert_eq!(list.objects[stream].template, template(ctx, b"DataStream"));
        assert_ne!(
            list.objects[lotus].module_conditions & condition_bit("FIRING_A"),
            0
        );
        assert_eq!(
            list.objects[lotus].module_conditions & condition_bit("RAISING_FLAG"),
            0
        );
        assert_eq!(
            list.objects[lotus].module_conditions & condition_bit("UNPACKING"),
            0
        );
        update_objects(list, ctx).unwrap();
        assert_eq!(ability(list, lotus).prep_frames, 4);

        let mut captured_at = None;
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
            if list.objects[building].team == human_team {
                captured_at = Some(ctx.frame - 1);
                break;
            }
        }
        let captured_at = captured_at.expect("the building was captured");
        assert_eq!(list.objects[building].team, human_team);
        assert!(!ctx.teams.teams[computer_team].members.contains(&building));
        assert!(ctx.teams.teams[human_team].members.contains(&building));
        assert!(!ability(list, lotus).active);
        assert_eq!(list.objects[lotus].status & status_bit("USING_ABILITY"), 0);
        // The stream is not persistent, so finishing the ability kills it.
        assert!(ability(list, lotus).special_object_ids.is_empty());
        // `Object::defect` was called with `detectionTime = 1`: the private
        // undetected-defector status is set on the capture frame and its
        // helper clears it on the next frame.
        assert!(is_undetected_defector(list, building));
        update_objects(list, ctx).unwrap();
        assert!(!is_undetected_defector(list, building));
        // `startPowerRecharge` restarts from the trigger, not the preparation
        // start, so the reload is measured from `captured_at`.
        let reload = ctx
            .special_powers
            .find(b"CaptureBuilding")
            .unwrap()
            .reload_time;
        assert_eq!(timer_ready_frame(list, lotus), Some(captured_at + reload));
    });
}

#[test]
fn an_allied_or_gone_building_stops_the_capture() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let ours = spawn(list, ctx, b"EnemyBuilding", human_team, [250.0, 200.0, 0.0]);
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", ours).unwrap();
        assert!(ability(list, lotus).active);
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(!ability(list, lotus).active);
        assert_eq!(list.objects[ours].team, human_team);
        assert_eq!(ability(list, lotus).prep_frames, 0);

        // A target that dies during preparation ends the ability too, never
        // handing over a dead building.
        let theirs = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", theirs).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(ability(list, lotus).prep_frames, 5);
        assert!(list.objects[theirs].id != INVALID_ID);
        destroy_object(list, ctx, theirs).unwrap();
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        assert!(!ability(list, lotus).active);
        assert!(!ctx.teams.teams[human_team].members.contains(&theirs));
    });
}

#[test]
fn moving_breaks_the_capture_before_the_building_changes_hands() {
    use oxide_hour_logic::ai::moving::ai_move_to_position;

    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let lotus = spawn(list, ctx, b"Lotus", human_team, [200.0, 200.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [250.0, 200.0, 0.0],
        );
        do_special_power_at_object(list, ctx, lotus, b"CaptureBuilding", building).unwrap();
        update_objects(list, ctx).unwrap();
        update_objects(list, ctx).unwrap();
        assert_eq!(ability(list, lotus).prep_frames, 5);
        let ai = ai_module(list, lotus);
        ai_move_to_position(list, ctx, lotus, ai, [400.0, 200.0, 0.0], CommandSource::Ai).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(!ability(list, lotus).active);
        assert_eq!(ability(list, lotus).packing, PackingState::None);
        assert_eq!(list.objects[building].team, computer_team);
        assert!(!ctx.teams.teams[human_team].members.contains(&building));
    });
}
