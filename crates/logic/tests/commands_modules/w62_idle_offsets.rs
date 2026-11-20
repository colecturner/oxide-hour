// `AIStateMachine`'s construction order and the idle offsets it draws.
//
// `AIStateMachine` defines `AI_ATTACK_MOVE_TO` and the two
// `AI_ATTACKFOLLOW_WAYPOINT_PATH_*` states before its own default state is
// initialized. Each of those states constructs an `AIAttackMoveStateMachine`
// and calls `initDefaultState`, whose default `AI_IDLE` state draws its own
// `m_initialSleepOffset`; the main machine's `AI_IDLE` then draws a fourth.
// Retail keeps each sub-machine's value for that sub-machine's later idle
// updates (`reference/ea-AIStates.cpp:690-696`, `:3518-3519`, `:4373-4374`,
// `:1328`). The port stores all four because the attack-move sub-machine's
// idle updates are not modelled yet.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{ModuleState, IDLE_COUNTDOWN_DELAY};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  StructureSeconds = 10
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object TestTank
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryMinorRadius = 5
  GeometryHeight = 5
End
";

fn side(keys: &mut oxide_hour_core::name_key::NameKeyGenerator, name: &str) -> SidesInfo {
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString(name.into()));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    SidesInfo {
        dict,
        ..SidesInfo::default()
    }
}

#[test]
fn ai_machine_keeps_the_four_idle_offsets_in_construction_order() {
    let seed = 0x1234_5678;
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);

    let mut sides = SidesList::default();
    sides.sides.push(side(&mut keys, ""));
    sides.sides.push(side(&mut keys, "Human"));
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
    let team = players.players[1].default_team.expect("a default team");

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
    let mut random = Random::new(seed);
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

    let mut expected = Random::new(seed);
    expected.real_f32(-std::f32::consts::PI / 6.0, std::f32::consts::PI / 6.0);
    expected.real_f32(0.8, 1.2);
    expected.inclusive_i32(0, 1);
    let attack_move = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
    let follow_team = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
    let follow_individuals = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;
    let idle = expected.inclusive_i32(0, IDLE_COUNTDOWN_DELAY) as u16;

    let template = ctx.things.find_index(b"TestTank").expect("the template");
    let object = new_object(&mut list, &mut ctx, template, Some(team), 0).unwrap();
    let module = list.objects[object]
        .modules
        .iter()
        .position(|module| matches!(module.state, ModuleState::Ai(_)))
        .expect("the AI module");
    let ModuleState::Ai(state) = &list.objects[object].modules[module].state else {
        unreachable!("an AI module")
    };
    let machine = state.machine.as_ref().expect("the state machine");

    assert_eq!(machine.attack_move_idle_sleep_offset, attack_move);
    assert_eq!(machine.attack_follow_team_idle_sleep_offset, follow_team);
    assert_eq!(
        machine.attack_follow_individuals_idle_sleep_offset,
        follow_individuals
    );
    assert_eq!(machine.idle_initial_sleep_offset, idle);
    assert_eq!(ctx.random.state(), expected.state());
}
