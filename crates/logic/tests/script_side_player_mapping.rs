// The script engine's side-to-player mapping. Retail sets a side's current
// player from the player list by side index
// (`reference/ea-ScriptEngine.cpp:5578-5595`); this port deliberately
// resolves each side's `playerName` instead. Retail also begins the player
// list with the neutral player and skips the neutral side
// (`reference/ea-PlayerList.cpp:129-151`), but a skirmish start's live sides
// are [civilian, slot sides, observer, neutral], so the side index is not
// the player index. The name lookup is therefore a port-derived
// compatibility decision, not `getNthPlayer(i)`; `<This Player>` reaches
// the player the side names (`reference/ea-ScriptEngine.cpp:5834-5840`),
// which is what `PLAYER_GIVE_MONEY` and `AI_PLAYER_BUILD_SUPPLY_CENTER`
// (`reference/ea-ScriptActions.cpp:1106-1111`) act on.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::game_logic::prepare_skirmish_game_sides;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{AiKind, NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::script_engine;
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::script::{
    Condition, Parameter, Script, ScriptAction, ScriptList, ScriptTemplateKeys,
};
use iron_dunes_map::script_templates::{action, condition};
use iron_dunes_map::sides::{SidesInfo, SidesList};

const THIS_PLAYER: &[u8] = b"<This Player>";

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
AIData
  SideInfo America
    ResourceGatherersNormal = 3
  End
End
Object AmericaSupplyCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object Warehouse
  KindOf = STRUCTURE IMMOBILE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = SupplyWarehouseDockUpdate ModuleTag_Dock
    StartingBoxes = 5
    NumberApproachPositions = 2
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

/// The five players' indexes in the order `PlayerList::newGame` makes them:
/// neutral first, then the named sides in the side list's order. The sides
/// themselves are [Civilian, Human, AI, Observer, neutral].
#[derive(Clone, Copy)]
struct Players {
    civilian: usize,
    human: usize,
    ai: usize,
    observer: usize,
}

fn parameter() -> Parameter {
    Parameter {
        parameter_type: 0,
        initialized: false,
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

fn int_parameter(int: i32) -> Parameter {
    Parameter { int, ..parameter() }
}

fn action(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn script(name: &[u8], actions: Vec<ScriptAction>) -> Script {
    Script {
        name: name.to_vec(),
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
    }
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
    position: [f32; 3],
) -> usize {
    let template = ctx
        .things
        .find_index(name)
        .unwrap_or_else(|| panic!("missing {}", String::from_utf8_lossy(name)));
    let team = ctx.players.players[player].default_team;
    let object = new_object(list, ctx, template, team, 0).unwrap();
    set_position(list, ctx, object, position).unwrap();
    object
}

/// A real INI and `SidesList`: the map's civilian side first, then the
/// player slots, the observer, and the neutral side last. Only the AI side
/// carries the scripts under test.
fn with_game<S, R>(scripts: Vec<Script>, setup: S, run: R)
where
    S: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Players),
    R: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, Players),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;

    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (index, (name, human, skirmish)) in [
        ("Civilian", false, false),
        ("Human", true, true),
        ("AI", false, true),
        ("Observer", false, false),
        ("", false, false),
    ]
    .into_iter()
    .enumerate()
    {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(
            b"playerName",
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        set(b"playerIsHuman", DictValue::Bool(human));
        set(b"playerIsSkirmish", DictValue::Bool(skirmish));
        set(
            b"playerFaction",
            DictValue::AsciiString(b"FactionAmerica".to_vec()),
        );
        set(b"multiplayerIsLocal", DictValue::Bool(human));
        set(b"multiplayerStartIndex", DictValue::Int(index as i32));
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    assert_eq!(sides.sides.len(), 5);
    sides.sides[2].scripts = Some(ScriptList {
        scripts,
        groups: Vec::new(),
    });
    sides.validate_sides(&mut keys).unwrap();

    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut game = NewGameContext {
        name_keys: &mut keys,
        player_templates: &mut data.player_templates,
        default_starting_cash: 1000,
        game_info_starting_cash: None,
        force_skirmish_ai: false,
        ranks: &data.ranks,
        network: false,
        waypoints: &[],
    };
    // `Player::initFromDict` gives a skirmish-marked side an AI only when
    // `prepareForMP_or_Skirmish` saved a skirmish side of its faction
    // (`reference/ea-Player.cpp:824-844`); a direct `newGame` with no saved
    // skirmish side makes the marked side human. Stage the AI side's saved
    // skirmish side and occupied slot so `newGame` applies that branch after
    // the caller's `validateSides`, as `startNewGame` does
    // (`reference/ea-GameLogic.cpp:1460-1492`). The synthetic live side list
    // below stays the mapping fixture.
    {
        let mut saved = SidesList {
            sides: vec![sides.sides[2].clone()],
            ..SidesList::default()
        };
        let slot = sides.sides[2].dict.clone();
        prepare_skirmish_game_sides(&mut saved, &[slot], None, &templates, &mut game).unwrap();
    }
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();

    // `newGame` makes one player for each named side after the neutral one,
    // in side order, so the side indexes [0, 1, 2, 3] are players [1, 2, 3,
    // 4] and the last, empty side is neutral player 0. Retail's
    // `getNthPlayer(i)` would keep those side indexes; the port's deliberate
    // `playerName` lookup maps each side back to its own player. The AI
    // side's `m_playerName` is qualified with its slot's start index, but
    // its lookup key stays the side's unqualified `AI`.
    assert_eq!(players.player_count, 5);
    let indexes = Players {
        civilian: 1,
        human: 2,
        ai: 3,
        observer: 4,
    };
    assert_eq!(players.players[0].name, b"");
    assert_eq!(players.players[indexes.civilian].name, b"Civilian");
    assert_eq!(players.players[indexes.human].name, b"Human");
    assert_eq!(players.players[indexes.ai].name, b"AI2");
    assert_eq!(players.players[indexes.observer].name, b"Observer");
    assert_eq!(
        players.players[indexes.human].player_type,
        PlayerType::Human
    );
    assert_eq!(
        players.players[indexes.ai].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );

    let height_map = WorldHeightMap {
        width: 61,
        height: 61,
        data: vec![0; 61 * 61],
        boundaries: vec![(60, 60)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let scripts =
        script_engine::new_map_for_players(&teams, &mut keys, &mut random, &sides, &players);
    // The port-derived mapping, not retail's side-index [0, 1, 2, 3, 4]: the
    // civilian, human, AI and observer sides resolve to players 1-4 and the
    // empty neutral side to neutral player 0.
    assert_eq!(
        scripts.side_players,
        [
            Some(indexes.civilian),
            Some(indexes.human),
            Some(indexes.ai),
            Some(indexes.observer),
            Some(0)
        ]
    );
    list.scripts = Some(scripts);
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
    setup(&mut list, &mut ctx, indexes);
    run(&mut list, &mut ctx, indexes);
}

#[test]
fn this_player_money_from_the_ai_side_credits_only_the_ai() {
    let scripts = vec![script(
        b"GiveAIMoney",
        vec![action(
            action::PLAYER_GIVE_MONEY,
            vec![name_parameter(THIS_PLAYER), int_parameter(2200)],
        )],
    )];
    with_game(
        scripts,
        |_, _, _| {},
        |list, ctx, players| {
            let before: Vec<u32> = (0..ctx.players.player_count)
                .map(|p| ctx.players.players[p].money)
                .collect();
            script_engine::update(list, ctx).unwrap();
            let after: Vec<u32> = (0..ctx.players.player_count)
                .map(|p| ctx.players.players[p].money)
                .collect();
            assert_eq!(after[players.ai], before[players.ai] + 2200);
            assert_eq!(after[players.human], before[players.human]);
            assert_eq!(after[players.civilian], before[players.civilian]);
            assert_eq!(after[players.observer], before[players.observer]);
        },
    );
}

#[test]
fn this_player_supply_center_from_the_ai_side_builds_for_the_ai_only() {
    let scripts = vec![script(
        b"BuildAISupplyCenter",
        vec![action(
            action::AI_PLAYER_BUILD_SUPPLY_CENTER,
            vec![
                name_parameter(THIS_PLAYER),
                name_parameter(b"AmericaSupplyCenter"),
                int_parameter(300),
            ],
        )],
    )];
    with_game(
        scripts,
        |list, ctx, players| {
            ctx.players.players[players.ai].can_build_base = false;
            let ai = ctx.players.players[players.ai]
                .ai
                .as_mut()
                .expect("the skirmish AI");
            ai.base_center = [100.0, 100.0];
            ai.base_center_set = true;
            ai.base_radius = 50.0;
            ai.frame_to_check_enemy = u32::MAX;
            let warehouse = spawn(list, ctx, b"Warehouse", players.ai, [200.0, 100.0, 0.0]);
            partition::update(list, ctx).unwrap();
            assert!(list.find(list.objects[warehouse].id).is_some());
        },
        |list, ctx, players| {
            assert!(ctx.players.players[players.ai].build_list.is_empty());
            assert!(ctx.players.players[players.human].build_list.is_empty());
            script_engine::update(list, ctx).unwrap();
            let ai_build_list = &ctx.players.players[players.ai].build_list;
            assert_eq!(ai_build_list.len(), 1);
            assert_eq!(ai_build_list[0].template_name, b"AmericaSupplyCenter");
            assert!(ai_build_list[0].priority_build);
            assert_eq!(ai_build_list[0].num_rebuilds, 1);
            assert!(ctx.players.players[players.human].build_list.is_empty());
        },
    );
}
