//! `SlowDeathBehavior::onDie` deselects the dying object for every player
//! (`reference/ea-SlowDeathBehavior.cpp:497`). Each player's temporary
//! selection group takes that player's selected objects out of their
//! persistent AI groups before the group is destroyed, so a unit can lose
//! its group membership even when the object being deselected is not the
//! unit itself (`reference/ea-GameLogic.cpp:2670-2726`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::{attempt_damage, BodyGlobals, DamageInfo};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

/// `SLOW_DEATH_ACTIVATED` in `reference/ea-SlowDeathBehavior.h`.
const SLOW_DEATH_ACTIVATED: u32 = 1 << 0;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  Surfaces = GROUND
  Speed = 30
  TurnRate = 360
  Acceleration = 100
  Braking = 100
End
Object Trooper
  KindOf = INFANTRY SELECTABLE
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
Object Depot
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = SlowDeathBehavior ModuleTag_Death
    SinkDelay = 100
    SinkDelayVariance = 0
    DestructionDelay = 1000
    DestructionDelayVariance = 0
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
";

struct Game {
    data: GameData,
    players: PlayerList,
    teams: TeamFactory,
}

fn new_game() -> Game {
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
    Game {
        data,
        players,
        teams,
    }
}

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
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
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut keys,
        random: &mut random,
        enable_repulsors: false,
        frame: 1,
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
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, human);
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

fn lethal() -> DamageInfo {
    DamageInfo {
        damage_type: 0,
        death_type: 0,
        source: None,
        amount: 1000.0,
        kill: false,
        status_type: 0,
    }
}

fn assert_slow_death_started(list: &ObjectList, object: usize) {
    let module = list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::SlowDeath(_)))
        .expect("a slow death module");
    let ModuleState::SlowDeath(state) = &list.objects[object].modules[module].state else {
        unreachable!("a slow death module")
    };
    assert_ne!(state.flags & SLOW_DEATH_ACTIVATED, 0);
}

/// The snapshot branch that matters at Kana's frame 2069: the dying object
/// is not itself selected, so removing it from the temporary group leaves
/// the group in place. The selected object is still copied back to the
/// squad, but its persistent group is destroyed after the temporary group
/// is, leaving it groupless.
#[test]
fn a_selected_unit_leaves_its_group_when_another_objects_slow_death_begins() {
    with_game(|list, ctx, human| {
        let trooper = spawn(list, ctx, b"Trooper", team(ctx, human), [120.0, 100.0, 0.0]);
        let depot = spawn(list, ctx, b"Depot", team(ctx, human), [100.0, 100.0, 0.0]);
        let (trooper_id, depot_id) = (list.objects[trooper].id, list.objects[depot].id);
        let persistent = list.ai_groups.create_group();
        assert!(list.ai_groups.add_member(persistent, trooper_id));
        list.selections
            .current_mut(human)
            .unwrap()
            .add_object_id(trooper_id);

        attempt_damage(list, ctx, depot, &lethal()).unwrap();

        assert_slow_death_started(list, depot);
        assert_eq!(list.ai_groups.group_of_object(depot_id), None);
        assert_eq!(list.ai_groups.group_of_object(trooper_id), None);
        assert!(list.ai_groups.group(persistent).is_none());
        assert_eq!(list.selections.current(human).unwrap().ids(), &[trooper_id]);
    });
}

/// `deselectObject(..., PLAYERMASK_ALL, TRUE)` also takes the drawable out
/// of `TheInGameUI`'s selection: a client mirroring the selections (its
/// `client_log` on) gets one deselect for the dying object.
#[test]
fn a_slow_death_tells_the_client_to_deselect_once() {
    with_game(|list, ctx, human| {
        let depot = spawn(list, ctx, b"Depot", team(ctx, human), [100.0, 100.0, 0.0]);
        let depot_id = list.objects[depot].id;
        list.selections.client_log = Some(Vec::new());

        attempt_damage(list, ctx, depot, &lethal()).unwrap();

        let log = list.selections.client_log.as_deref().unwrap();
        let deselects: Vec<_> = log.iter().filter(|s| s.deselect).collect();
        assert_eq!(deselects.len(), 1, "{log:?}");
        assert_eq!(deselects[0].id, depot_id);
    });
}
