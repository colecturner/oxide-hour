//! AI group membership: an object belongs to at most one group, adding it
//! to any group takes it out of its previous one, destroying a group clears
//! its members' `Object::m_group`, and selling a structure runs the
//! `deselectObject(PLAYERMASK_ALL)` selection snapshots that move each
//! player's selected objects out of their persistent groups
//! (`reference/ea-AIGroup.cpp:91-115,170-231`, `reference/ea-Object.cpp:
//! 6306-6335`, `reference/ea-BuildAssistant.cpp:1548-1550`,
//! `reference/ea-GameLogic.cpp:2670-2726`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai::group::AiGroups;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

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
        frame: 0,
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

/// `AIGroup::add` -> `Object::enterGroup` -> `Object::leaveGroup`.
#[test]
fn adding_to_a_group_removes_the_object_from_its_previous_group() {
    let mut groups = AiGroups::default();
    let first = groups.create_group();
    let second = groups.create_group();
    assert!(groups.add_member(first, 7));
    assert_eq!(groups.group_of_object(7), Some(first));
    assert!(groups.add_member(second, 7));
    // The first group lost its only member, so `AIGroup::remove` emptied and
    // destroyed it.
    assert!(groups.group(first).is_none());
    assert_eq!(groups.group(second).unwrap().members(), &[7]);
    assert_eq!(groups.group_of_object(7), Some(second));
}

/// `AIGroup::add` twice for the same object: the pushed entry stays, and
/// `enterGroup`'s `leaveGroup` erases the older occurrence, not the new one.
#[test]
fn adding_the_same_object_twice_keeps_one_entry() {
    let mut groups = AiGroups::default();
    let group = groups.create_group();
    assert!(groups.add_member(group, 9));
    assert!(groups.add_member(group, 9));
    assert_eq!(groups.group(group).unwrap().members(), &[9]);
    assert_eq!(groups.group_of_object(9), Some(group));
}

/// `AIGroup::~AIGroup` tells every member to `leaveGroup`, so destroying a
/// temporary group leaves its members in no group.
#[test]
fn destroying_a_group_clears_its_members_membership() {
    let mut groups = AiGroups::default();
    let group = groups.create_group();
    assert!(groups.add_member(group, 11));
    assert!(groups.add_member(group, 12));
    assert!(groups.destroy_group(group));
    assert_eq!(groups.group_of_object(11), None);
    assert_eq!(groups.group_of_object(12), None);
}

/// Kana's frame 509: a temporary group takes the command center out of its
/// persistent group, then is destroyed, leaving the command center in no
/// group while its dozer teammate stays.
#[test]
fn a_destroyed_temporary_group_leaves_its_member_groupless() {
    let mut groups = AiGroups::default();
    let persistent = groups.create_group();
    assert!(groups.add_member(persistent, 324)); // command center
    assert!(groups.add_member(persistent, 323)); // dozer
    let temporary = groups.create_group();
    assert!(groups.add_member(temporary, 324));
    // `enterGroup` removed the command center from its persistent group.
    assert_eq!(groups.group(persistent).unwrap().members(), &[323]);
    assert!(groups.destroy_group(temporary));
    // The destroyed temporary group clears the command center's membership.
    assert_eq!(groups.group_of_object(324), None);
    assert_eq!(groups.group_of_object(323), Some(persistent));
}

/// `BuildAssistant::sellObject`'s `deselectObject(obj, PLAYERMASK_ALL)`:
/// every player's current selection is snapshotted into a temporary group,
/// which removes the selected objects from their persistent group; the
/// temporary group is destroyed after the sold object is removed from it.
#[test]
fn selling_deselects_selected_objects_out_of_their_persistent_groups() {
    with_game(|list, ctx, human| {
        let depot = spawn(list, ctx, b"Depot", team(ctx, human), [100.0, 100.0, 0.0]);
        let trooper = spawn(list, ctx, b"Trooper", team(ctx, human), [120.0, 100.0, 0.0]);
        let (depot_id, trooper_id) = (list.objects[depot].id, list.objects[trooper].id);
        let persistent = list.ai_groups.create_group();
        assert!(list.ai_groups.add_member(persistent, depot_id));
        assert!(list.ai_groups.add_member(persistent, trooper_id));
        assert_eq!(list.ai_groups.group_of_object(depot_id), Some(persistent));
        assert_eq!(list.ai_groups.group_of_object(trooper_id), Some(persistent));
        list.selections
            .current_mut(human)
            .unwrap()
            .add_object_id(depot_id);
        list.selections
            .current_mut(human)
            .unwrap()
            .add_object_id(trooper_id);

        oxide_hour_logic::sell::sell_object(list, ctx, depot).unwrap();

        // The sold structure was in the selection snapshot but is removed
        // from it, and the surviving trooper is copied back to the squad.
        let selection: Vec<_> = list.selections.current(human).unwrap().ids().to_vec();
        assert_eq!(selection, vec![trooper_id]);
        // The trooper was live and selectable, so filling the temporary
        // selection group took it out of the persistent group; destroying the
        // temporary group then left it in no group.
        assert_eq!(list.ai_groups.group_of_object(trooper_id), None);
        // The structure was already `UNSELECTABLE` when the snapshot was
        // filled, so it stayed in its persistent group until its destruction
        // (its `Object` destructor removes it then).
        assert_eq!(list.ai_groups.group_of_object(depot_id), Some(persistent));
        assert_eq!(
            list.ai_groups.group(persistent).unwrap().members(),
            &[depot_id]
        );
    });
}
