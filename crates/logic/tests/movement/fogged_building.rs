//! `PartitionData::m_everSeenByPlayer` through `Object::getShroudedStatus`:
//! a fogged enemy building is shrouded only until the player has seen it
//! clear, a neutral immobile thing stays fogged, and enemy mines stay
//! shrouded.

use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::partition::{self, CellShroudStatus};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType, Relationship};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::script::{Condition, Parameter, Script, ScriptAction, ScriptList};
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object EnemyBuilding
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 20
End
Object EnemyMine
  KindOf = IMMOBILE MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
Object AlwaysVisible
  KindOf = IMMOBILE ALWAYS_VISIBLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 5
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

/// The neutral player, a human, a computer and `startNewGame`'s human
/// `ReplayObserver`, all America.
fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [
        ("", false),
        ("Human", true),
        ("Computer", false),
        ("ReplayObserver", true),
    ] {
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
    // The players' name keys come from this generator; the game keeps it.
    data.name_keys = keys;
    Game {
        data,
        players,
        teams,
    }
}

/// A game on a flat 41x41 map, with the pathfinder and partition ready.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    with_game_scripts(None, f);
}

/// [`with_game`], with `scripts` running for the human player. The map has a
/// second boundary of the same extent for `MAP_SWITCH_BORDER` to select.
fn with_game_scripts<F>(scripts: Option<ScriptList>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    with_game_boundaries(scripts, vec![(40, 40), (40, 40)], f);
}

/// [`with_game_scripts`] with the map's boundaries.
fn with_game_boundaries<F>(scripts: Option<ScriptList>, boundaries: Vec<(i32, i32)>, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let Game {
        mut data,
        mut players,
        mut teams,
    } = new_game();
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");
    // Every unused player defaults to `PlayerType::Computer`, so the
    // neutral player would match a type search; pick the named side.
    let computer = players
        .players
        .iter()
        .position(|p| p.name.as_slice() == b"Computer")
        .expect("the named computer player");
    assert_ne!(computer, 0);
    let height_map = WorldHeightMap {
        width: 41,
        height: 41,
        data: vec![0; 41 * 41],
        boundaries,
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    let mut random = Random::new(1);
    let mut keys = std::mem::take(&mut data.name_keys);
    if let Some(scripts) = &scripts {
        let mut sides: Vec<Option<&ScriptList>> = vec![None; players.players.len()];
        sides[human] = Some(scripts);
        list.scripts = Some(oxide_hour_logic::script_engine::new_map(
            &teams,
            &mut keys,
            &mut random,
            &sides,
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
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

fn set_enemies(ctx: &mut NewObjectContext<'_>, a: usize, b: usize) {
    ctx.players.players[a]
        .relations
        .insert(b, Relationship::Enemies);
    ctx.players.players[b]
        .relations
        .insert(a, Relationship::Enemies);
}

fn cells(list: &ObjectList, object: usize) -> Vec<usize> {
    list.partition.data[object]
        .as_ref()
        .expect("a partitioned object")
        .cells
        .clone()
}

/// Set every cell the object touches to one shroud status for the player.
fn set_shroud(list: &mut ObjectList, object: usize, player: usize, status: CellShroudStatus) {
    let cells = cells(list, object);
    assert!(!cells.is_empty(), "the object is on the map");
    for cell in cells {
        list.partition.cells[cell].shroud[player].current = match status {
            CellShroudStatus::Clear => -1,
            CellShroudStatus::Fogged => 0,
            CellShroudStatus::Shrouded => 1,
        };
    }
}

fn ever_seen(list: &ObjectList, object: usize, player: usize) -> bool {
    list.partition.data[object]
        .as_ref()
        .expect("a partitioned object")
        .ever_seen_by_player[player]
        .get()
}

fn shrouded(list: &ObjectList, ctx: &NewObjectContext<'_>, viewer: usize, object: usize) -> bool {
    partition::is_shrouded_for(list, ctx, viewer, object).unwrap()
}

/// `MAP_SWITCH_BORDER` to the second boundary, as a one-shot script for the
/// human player.
fn switch_border_script() -> ScriptList {
    use oxide_hour_map::script_templates::{action, condition};
    ScriptList {
        scripts: vec![Script {
            name: b"SwitchBorder".to_vec(),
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
            actions: vec![ScriptAction {
                action_type: action::MAP_SWITCH_BORDER,
                parameters: vec![Parameter::new(0, 1)],
            }],
            false_actions: Vec::new(),
        }],
        groups: Vec::new(),
    }
}

/// A clear frame records that the player saw an enemy building, so its later
/// fogged state keeps it fogged rather than shrouded.
#[test]
fn a_cleared_enemy_building_is_remembered_when_it_returns_to_fog() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let observer = spawn(list, ctx, b"EnemyBuilding", human_team, [40.0, 40.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [200.0, 200.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert!(!cells(list, building).is_empty());

        set_shroud(list, building, human, CellShroudStatus::Clear);
        assert!(!shrouded(list, ctx, observer, building));
        assert!(ever_seen(list, building, human));

        set_shroud(list, building, human, CellShroudStatus::Fogged);
        assert!(!shrouded(list, ctx, observer, building));
        assert!(ever_seen(list, building, human));
    });
}

/// A fogged building the player has never seen is shrouded. Seeing it once
/// makes a later fogged frame keep it fogged.
#[test]
fn a_never_seen_fogged_building_is_shrouded_until_it_is_clear() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let observer = spawn(list, ctx, b"EnemyBuilding", human_team, [40.0, 40.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [200.0, 200.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert!(!cells(list, building).is_empty());

        set_shroud(list, building, human, CellShroudStatus::Fogged);
        assert!(shrouded(list, ctx, observer, building));
        assert!(!ever_seen(list, building, human));

        set_shroud(list, building, human, CellShroudStatus::Clear);
        assert!(!shrouded(list, ctx, observer, building));
        assert!(ever_seen(list, building, human));

        set_shroud(list, building, human, CellShroudStatus::Fogged);
        assert!(!shrouded(list, ctx, observer, building));
    });
}

/// The fogged branch's relationship exceptions: a neutral immobile thing is
/// fogged, an enemy mine is always shrouded even after it was seen, a
/// neutral mine is answered by the neutral rule first, an always-visible
/// object is clear, and an object with no cells is shrouded and never
/// recorded as seen.
#[test]
fn neutral_mine_always_visible_and_off_map_fog_answers() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let neutral_team = team(ctx, 0);
        assert_ne!(neutral_team, computer_team);
        let observer = spawn(list, ctx, b"EnemyBuilding", human_team, [40.0, 40.0, 0.0]);
        let neutral = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            neutral_team,
            [120.0, 120.0, 0.0],
        );
        let mine = spawn(list, ctx, b"EnemyMine", computer_team, [200.0, 120.0, 0.0]);
        let neutral_mine = spawn(list, ctx, b"EnemyMine", neutral_team, [120.0, 200.0, 0.0]);
        let always = spawn(
            list,
            ctx,
            b"AlwaysVisible",
            computer_team,
            [280.0, 120.0, 0.0],
        );
        let off_map = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [-50.0, -50.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert!(!cells(list, neutral).is_empty());
        assert!(!cells(list, mine).is_empty());
        assert!(!cells(list, neutral_mine).is_empty());

        set_shroud(list, neutral, human, CellShroudStatus::Fogged);
        assert!(!shrouded(list, ctx, observer, neutral));

        // The neutral test comes first, so it answers a neutral mine as
        // fogged even though an enemy mine in fog is always shrouded.
        set_shroud(list, neutral_mine, human, CellShroudStatus::Fogged);
        assert!(!shrouded(list, ctx, observer, neutral_mine));

        // A mine is shrouded in fog even once its clear frame has recorded
        // the player as having seen it.
        set_shroud(list, mine, human, CellShroudStatus::Clear);
        assert!(!shrouded(list, ctx, observer, mine));
        assert!(ever_seen(list, mine, human));
        set_shroud(list, mine, human, CellShroudStatus::Fogged);
        assert!(shrouded(list, ctx, observer, mine));

        set_shroud(list, always, human, CellShroudStatus::Shrouded);
        assert!(!shrouded(list, ctx, observer, always));

        assert!(cells(list, off_map).is_empty());
        assert!(shrouded(list, ctx, observer, off_map));
        assert!(!ever_seen(list, off_map, human));
    });
}

/// `TerrainLogic::setActiveBoundary` unregisters and re-registers every
/// object, and the new `PartitionData` starts every seen flag false. The
/// original restores a seen-fogged building's memory from its ghost object
/// (`friend_setShroudednessPrevious`), so a border switch keeps it there.
#[test]
fn a_map_border_switch_keeps_a_seen_building_remembered() {
    with_game_scripts(
        Some(switch_border_script()),
        |list, ctx, human, computer| {
            set_enemies(ctx, human, computer);
            let human_team = team(ctx, human);
            let computer_team = team(ctx, computer);
            let observer = spawn(list, ctx, b"EnemyBuilding", human_team, [40.0, 40.0, 0.0]);
            let building = spawn(
                list,
                ctx,
                b"EnemyBuilding",
                computer_team,
                [200.0, 200.0, 0.0],
            );
            partition::update(list, ctx).unwrap();

            set_shroud(list, building, human, CellShroudStatus::Clear);
            assert!(!shrouded(list, ctx, observer, building));
            assert!(ever_seen(list, building, human));
            set_shroud(list, building, human, CellShroudStatus::Fogged);
            assert!(!shrouded(list, ctx, observer, building));
            assert!(ever_seen(list, building, human));

            oxide_hour_logic::script_engine::update(list, ctx).unwrap();
            assert_eq!(list.partition.active_boundary, 1);
            // The switch resets the manager; let its update put the objects and
            // cells back before asking again.
            partition::update(list, ctx).unwrap();
            set_shroud(list, building, human, CellShroudStatus::Fogged);
            assert!(ever_seen(list, building, human));
            assert!(!shrouded(list, ctx, observer, building));
        },
    );
}

/// Every cell shrouded forces the ever-seen flag back off, as in
/// `PartitionData::getShroudedStatus`.
#[test]
fn a_fully_shrouded_building_forgets_that_it_was_seen() {
    with_game(|list, ctx, human, computer| {
        set_enemies(ctx, human, computer);
        let human_team = team(ctx, human);
        let computer_team = team(ctx, computer);
        let observer = spawn(list, ctx, b"EnemyBuilding", human_team, [40.0, 40.0, 0.0]);
        let building = spawn(
            list,
            ctx,
            b"EnemyBuilding",
            computer_team,
            [200.0, 200.0, 0.0],
        );
        partition::update(list, ctx).unwrap();
        assert!(!cells(list, building).is_empty());

        set_shroud(list, building, human, CellShroudStatus::Clear);
        assert!(!shrouded(list, ctx, observer, building));
        assert!(ever_seen(list, building, human));

        set_shroud(list, building, human, CellShroudStatus::Shrouded);
        assert!(shrouded(list, ctx, observer, building));
        assert!(!ever_seen(list, building, human));
    });
}

/// `doBorderSwitch` undoes `ReplayObserver`'s permanent reveal before the
/// switch and makes it again after, so the observer sees every cell of the
/// new boundary with one looker. The restore alone stops at the shorter
/// map's last row after the first player
/// (`reference/ea-ScriptActions.cpp:4929-4960`).
#[test]
fn a_map_border_switch_reveals_the_new_map_for_the_observer() {
    with_game_boundaries(
        Some(switch_border_script()),
        vec![(40, 40), (40, 20)],
        |list, ctx, human, _computer| {
            let observer = ctx
                .players
                .players
                .iter()
                .position(|p| p.name.as_slice() == b"ReplayObserver")
                .expect("the observer");
            list.partition.reveal_map_for_player_permanently(observer);
            oxide_hour_logic::script_engine::update(list, ctx).unwrap();
            assert_eq!(list.partition.active_boundary, 1);
            for cell in &list.partition.cells {
                let level = cell.shroud[observer];
                assert_eq!((level.current, level.active), (-1, 0));
                assert_eq!(cell.shroud[human].current, 1);
            }
        },
    );
}
