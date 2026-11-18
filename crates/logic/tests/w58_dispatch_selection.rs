//! Wave 058: the dispatcher prologue/epilogue and per-player selection,
//! hotkey squads and their messages (`reference/checkouts/ea/GeneralsMD/
//! Code/GameEngine/Source/GameLogic/System/GameLogicDispatch.cpp:362-402,
//! 1533-1596, 1854-1926, 2008-2014`, `.../GameLogic.cpp:2619-2710`,
//! `.../Common/RTS/Player.cpp:3661-3823`, `.../GameLogic/AI/Squad.cpp:58-195`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::death::status_bit;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::dispatch::{dispatch, selection};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{GameMode, NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

// Two sides plus the neutral player, a locomotive and the templates the
// selection rules distinguish: a selectable AI unit, a selectable structure
// (not mass selectable), a selectable object with no AI, and an
// always-selectable object with no AI.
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
Object Rifleman
  KindOf = INFANTRY SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Bunker
  KindOf = STRUCTURE SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200.0
    InitialHealth = 200.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Rock
  KindOf = SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 3
  GeometryHeight = 2
End
Object Marker
  KindOf = ALWAYS_SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 50.0
    InitialHealth = 50.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 1
  GeometryHeight = 1
End
";

fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for name in ["", "Player_1", "Player_2"] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"playerName", DictValue::AsciiString(name.into()));
        set(
            b"playerFaction",
            DictValue::AsciiString("FactionAmerica".into()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    }
    for (name, owner) in [
        ("team", ""),
        ("teamPlayer_1", "Player_1"),
        ("teamPlayer_2", "Player_2"),
    ] {
        let mut dict = Dict::default();
        let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
        set(b"teamName", DictValue::AsciiString(name.into()));
        set(b"teamOwner", DictValue::AsciiString(owner.into()));
        set(b"teamIsSingleton", DictValue::Bool(true));
        sides.teams.push(dict);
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
    // `GameLogic::isInGame`: the dispatcher prologue only runs in a game.
    players.game_mode = GameMode::Skirmish;
    let team1 = players.players[1].default_team.expect("player 1's team");
    let team2 = players.players[2].default_team.expect("player 2's team");
    let height_map = WorldHeightMap {
        width: 21,
        height: 21,
        data: vec![0; 21 * 21],
        boundaries: vec![(20, 20)],
        ..WorldHeightMap::default()
    };
    let terrain = Terrain::new(&height_map, &[], false);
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
        terrain: Some(&terrain),
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    f(&mut list, &mut ctx, team1, team2);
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

fn object_ids(list: &ObjectList, objects: &[usize]) -> Vec<ObjectId> {
    objects
        .iter()
        .map(|&object| list.objects[object].id)
        .collect()
}

fn current_ids(list: &ObjectList, player: usize) -> Vec<ObjectId> {
    list.selections
        .current(player)
        .expect("a player's selection")
        .ids()
        .to_vec()
}

fn hotkey_ids(list: &ObjectList, player: usize, hotkey: usize) -> Vec<ObjectId> {
    list.selections
        .hotkey(player, hotkey)
        .expect("a hotkey squad")
        .ids()
        .to_vec()
}

fn create_group_message(
    list: &ObjectList,
    player: usize,
    create_new_group: bool,
    objects: &[usize],
) -> GameMessage {
    let mut msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, player as i32);
    msg.append_boolean_argument(create_new_group);
    for &object in objects {
        msg.append_object_id_argument(list.objects[object].id);
    }
    msg
}

fn run(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, msg: &GameMessage) {
    dispatch(list, ctx, msg).expect("the message dispatches");
}

fn select(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    create_new_group: bool,
    objects: &[usize],
) {
    let msg = create_group_message(list, player, create_new_group, objects);
    run(list, ctx, &msg);
}

#[test]
fn create_selected_group_replaces_then_appends_and_consumes_group_ids() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let ids = object_ids(list, &[first, second]);

        select(list, ctx, 1, true, &[first, second]);
        // The first found object starts a new selection; every later one
        // appends its single-member temporary group.
        assert_eq!(current_ids(list, 1), ids);
        // One prologue group plus one `selectObject` group per found object.
        assert_eq!(list.ai_groups.next_group_id(), 3);
        // Every temporary group is destroyed before the epilogue.
        assert!(list.ai_groups.is_empty());

        select(list, ctx, 1, false, &[second]);
        // `addAIGroupToCurrentSelection` appends without de-duplicating.
        assert_eq!(
            current_ids(list, 1),
            [ids[0], ids[1], ids[1]],
            "a repeated object is appended again"
        );
        assert_eq!(list.ai_groups.next_group_id(), 5);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn create_selected_group_no_sound_uses_the_same_logic() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let mut msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP_NO_SOUND, 1);
        msg.append_boolean_argument(true);
        msg.append_object_id_argument(list.objects[rifle].id);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), object_ids(list, &[rifle]));
        assert_eq!(list.ai_groups.next_group_id(), 2);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn a_not_found_first_argument_does_not_end_the_new_selection() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let mut msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 1);
        msg.append_boolean_argument(true);
        // `firstObject` only clears after a *found* object.
        msg.append_object_id_argument(999);
        msg.append_object_id_argument(list.objects[first].id);
        msg.append_object_id_argument(list.objects[second].id);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), object_ids(list, &[first, second]));
        assert_eq!(list.ai_groups.next_group_id(), 3);
    });
}

#[test]
fn a_structure_is_mass_selectable_only_as_the_first_object() {
    with_game(|list, ctx, team, _| {
        let bunker = spawn(list, ctx, b"Bunker", team, [0.0; 3]);
        let rifle = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);

        // The first object may be a structure even though it is not mass
        // selectable, because `createNewSelection` is true for it.
        select(list, ctx, 1, true, &[bunker, rifle]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[bunker, rifle]));
        assert_eq!(list.ai_groups.next_group_id(), 3);

        // Later structures are silently dropped: `selectObject` returns
        // before creating its temporary group.
        select(list, ctx, 1, true, &[rifle, bunker]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[rifle]));
        assert_eq!(list.ai_groups.next_group_id(), 5);

        // Appending a structure also drops it and creates no temp group.
        select(list, ctx, 1, false, &[bunker]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[rifle]));
        assert_eq!(list.ai_groups.next_group_id(), 6);
    });
}

#[test]
fn a_first_object_the_ai_group_refuses_clears_the_new_selection() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let rock = spawn(list, ctx, b"Rock", team, [10.0, 0.0, 0.0]);
        assert!(list.objects[rock].is_selectable);

        select(list, ctx, 1, true, &[rifle]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[rifle]));

        // `Rock` is mass selectable, so a temporary group is made, but
        // `AIGroup::add` refuses it (no AI, no structure, not always
        // selectable). The empty group still replaces the selection.
        select(list, ctx, 1, true, &[rock]);
        assert!(current_ids(list, 1).is_empty());
        assert_eq!(list.ai_groups.next_group_id(), 4);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn appending_an_ai_refused_object_keeps_the_selection() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let rock = spawn(list, ctx, b"Rock", team, [10.0, 0.0, 0.0]);
        select(list, ctx, 1, true, &[rifle]);
        select(list, ctx, 1, false, &[rock]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[rifle]));
        // Prologue and the appended object's temporary group.
        assert_eq!(list.ai_groups.next_group_id(), 4);
    });
}

#[test]
fn remove_from_selected_group_prunes_and_replaces_the_selection() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let rock = spawn(list, ctx, b"Rock", team, [20.0, 0.0, 0.0]);
        select(list, ctx, 1, true, &[first, second]);

        // Retail's deselect rebuilds from the *AI-groupable* selection, so
        // removing a non-member still replaces the selection with the pruned
        // snapshot. `Rock` was never in the temporary group.
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(list.objects[rock].id);
        let mut msg = GameMessage::new(selection::MSG_REMOVE_FROM_SELECTED_GROUP, 1);
        msg.append_object_id_argument(list.objects[rock].id);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), object_ids(list, &[first, second]));
        // Prologue plus one `deselectObject` group.
        assert_eq!(list.ai_groups.next_group_id(), 5);
        assert!(list.ai_groups.is_empty());

        // An unselectable member is filtered out by `getLiveObjects`.
        list.objects[second].status |= status_bit("UNSELECTABLE");
        let mut msg = GameMessage::new(selection::MSG_REMOVE_FROM_SELECTED_GROUP, 1);
        msg.append_object_id_argument(list.objects[second].id);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), object_ids(list, &[first]));

        // Removing the last member destroys the temporary group, which
        // clears the selection (`setCurrentlySelectedAIGroup(NULL)`).
        let mut msg = GameMessage::new(selection::MSG_REMOVE_FROM_SELECTED_GROUP, 1);
        msg.append_object_id_argument(list.objects[first].id);
        run(list, ctx, &msg);
        assert!(current_ids(list, 1).is_empty());
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn remove_from_selected_group_consumes_one_group_per_found_object() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(list.objects[first].id);
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(list.objects[second].id);

        let mut msg = GameMessage::new(selection::MSG_REMOVE_FROM_SELECTED_GROUP, 1);
        msg.append_object_id_argument(list.objects[first].id);
        msg.append_object_id_argument(list.objects[second].id);
        msg.append_object_id_argument(999);
        run(list, ctx, &msg);

        assert!(current_ids(list, 1).is_empty());
        // Prologue + two `deselectObject` groups; the missing ID makes none.
        assert_eq!(list.ai_groups.next_group_id(), 3);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn destroy_selected_group_clears_the_selection_and_ignores_its_argument() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        select(list, ctx, 1, true, &[rifle]);
        let mut msg = GameMessage::new(selection::MSG_DESTROY_SELECTED_GROUP, 1);
        msg.append_boolean_argument(false);
        run(list, ctx, &msg);
        assert!(current_ids(list, 1).is_empty());
        // Prologue of the create message, its select group, and the
        // destroy message's prologue.
        assert_eq!(list.ai_groups.next_group_id(), 3);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn hotkey_create_select_and_add_follow_retail_squad_arithmetic() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let third = spawn(list, ctx, b"Rifleman", team, [20.0, 0.0, 0.0]);
        let ids = object_ids(list, &[first, second, third]);

        select(list, ctx, 1, true, &[first, second, third]);

        // MSG_CREATE_TEAM0 = 1006: clear squad 0, then append each found ID.
        let mut create = GameMessage::new(selection::MSG_CREATE_TEAM0, 1);
        create.append_object_id_argument(list.objects[first].id);
        create.append_object_id_argument(list.objects[second].id);
        run(list, ctx, &create);
        assert_eq!(hotkey_ids(list, 1, 0), [ids[0], ids[1]]);

        // MSG_CREATE_TEAM1 = 1007: creating a team removes its objects from
        // every other hotkey squad; a duplicate in the message stays once.
        let mut create = GameMessage::new(selection::MSG_CREATE_TEAM0 + 1, 1);
        create.append_object_id_argument(list.objects[second].id);
        create.append_object_id_argument(list.objects[second].id);
        run(list, ctx, &create);
        assert_eq!(hotkey_ids(list, 1, 0), [ids[0]]);
        assert_eq!(hotkey_ids(list, 1, 1), [ids[1]]);

        // MSG_DESTROY_SELECTED_GROUP, then MSG_SELECT_TEAM0 = 1016.
        let mut clear = GameMessage::new(selection::MSG_DESTROY_SELECTED_GROUP, 1);
        clear.append_boolean_argument(false);
        run(list, ctx, &clear);
        let select_team = GameMessage::new(selection::MSG_SELECT_TEAM0, 1);
        run(list, ctx, &select_team);
        assert_eq!(current_ids(list, 1), [ids[0]]);

        // MSG_ADD_TEAM1 = 1027 appends the live squad, duplicates allowed.
        let add_team = GameMessage::new(selection::MSG_ADD_TEAM0 + 1, 1);
        run(list, ctx, &add_team);
        assert_eq!(current_ids(list, 1), [ids[0], ids[1]]);
        let add_team = GameMessage::new(selection::MSG_ADD_TEAM0 + 1, 1);
        run(list, ctx, &add_team);
        assert_eq!(current_ids(list, 1), [ids[0], ids[1], ids[1]]);

        // MSG_ADD_TEAM9 = 1035 is the last hotkey.
        let add_team = GameMessage::new(selection::MSG_ADD_TEAM0 + 9, 1);
        run(list, ctx, &add_team);
        assert_eq!(current_ids(list, 1), [ids[0], ids[1], ids[1]]);
    });
}

#[test]
fn select_team_prunes_dead_ids_and_filters_unselectable_objects() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let third = spawn(list, ctx, b"Rifleman", team, [20.0, 0.0, 0.0]);
        let ids = object_ids(list, &[first, second, third]);

        let mut create = GameMessage::new(selection::MSG_CREATE_TEAM0, 1);
        for &object in &[first, second, third] {
            create.append_object_id_argument(list.objects[object].id);
        }
        run(list, ctx, &create);

        // The second object dies and leaves the lookup.
        destroy_object(list, ctx, second).unwrap();
        process_destroy_list(list, ctx).unwrap();
        // The third is merely unselectable.
        list.objects[third].status |= status_bit("UNSELECTABLE");

        let select_team = GameMessage::new(selection::MSG_SELECT_TEAM0, 1);
        run(list, ctx, &select_team);
        assert_eq!(current_ids(list, 1), [ids[0]]);
        // Both pruned IDs left the hotkey squad as well, as `getAllObjects`
        // erases missing IDs from `m_objectIDs`.
        assert_eq!(hotkey_ids(list, 1, 0), [ids[0], ids[2]]);
    });
}

#[test]
fn squad_get_all_objects_prunes_and_get_live_objects_filters() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let rock = spawn(list, ctx, b"Rock", team, [10.0, 0.0, 0.0]);
        let marker = spawn(list, ctx, b"Marker", team, [20.0, 0.0, 0.0]);
        let dead = spawn(list, ctx, b"Rifleman", team, [30.0, 0.0, 0.0]);

        // `Marker` is ALWAYS_SELECTABLE despite its `is_selectable` field
        // being false; `Rock` is SELECTABLE; the unselectable rifle is not.
        assert!(!list.objects[marker].is_selectable);
        list.objects[rock].status |= status_bit("UNSELECTABLE");
        assert!(!selection::is_selectable(list, ctx, rock));
        assert!(selection::is_selectable(list, ctx, marker));
        // Keep the rock selectable for the live filter below.
        list.objects[rock].status &= !status_bit("UNSELECTABLE");

        let mut squad = selection::Squad::new();
        squad.add_object_id(list.objects[rifle].id);
        squad.add_object_id(999);
        squad.add_object_id(list.objects[rock].id);
        squad.add_object_id(list.objects[dead].id);

        // `getAllObjects` drops the unknown ID only.
        assert_eq!(squad.get_all_objects(list), [rifle, rock, dead]);
        assert_eq!(
            squad.ids(),
            [
                list.objects[rifle].id,
                list.objects[rock].id,
                list.objects[dead].id
            ]
        );

        // A dead object leaves the lookup after the destroy list runs.
        destroy_object(list, ctx, dead).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(squad.get_all_objects(list), [rifle, rock]);
        assert_eq!(squad.ids().len(), 2);

        // `getLiveObjects` then drops the unselectable rifle.
        list.objects[rifle].status |= status_bit("UNSELECTABLE");
        assert_eq!(squad.get_live_objects(list, ctx), [rock]);
        assert_eq!(squad.ids().len(), 2, "unselectable IDs stay in the squad");
    });
}

#[test]
fn prologue_destroys_an_empty_selection_group() {
    with_game(|list, ctx, _team, _other_team| {
        let msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 1);
        assert_eq!(selection::prologue(list, ctx, &msg).unwrap(), None);
        assert!(list.ai_groups.is_empty());
        // `createGroup` then `destroyGroup`: the ID is consumed either way.
        assert_eq!(list.ai_groups.next_group_id(), 1);
    });
}

#[test]
fn prologue_filters_foreign_objects_and_skips_crc_and_camera() {
    with_game(|list, ctx, team, other_team| {
        let own = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let foreign = spawn(list, ctx, b"Rifleman", other_team, [10.0, 0.0, 0.0]);
        let own_id = list.objects[own].id;
        let foreign_id = list.objects[foreign].id;
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(own_id);
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(foreign_id);

        // A network message creates one transient group from the player's
        // live, selectable selection, then drops any object it does not own.
        let msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 1);
        let group = selection::prologue(list, ctx, &msg)
            .unwrap()
            .expect("the surviving group");
        assert_eq!(list.ai_group_members(group), [own]);
        assert_eq!(list.ai_groups.next_group_id(), 1);
        selection::epilogue(list, &msg, Some(group));
        assert!(list.ai_groups.is_empty());

        // 1095 and 1092 are in the network range but never get a group.
        let crc = GameMessage::new(1095, 1);
        assert_eq!(selection::prologue(list, ctx, &crc).unwrap(), None);
        let camera = GameMessage::new(1092, 1);
        assert_eq!(selection::prologue(list, ctx, &camera).unwrap(), None);
        assert_eq!(list.ai_groups.next_group_id(), 1);

        // Outside the network range there is no prologue either.
        for kind in [999, 2000] {
            let msg = GameMessage::new(kind, 1);
            assert_eq!(selection::prologue(list, ctx, &msg).unwrap(), None);
        }
        assert_eq!(list.ai_groups.next_group_id(), 1);

        // A selection of foreign objects only is removed, destroying the
        // group. Its ID is still consumed.
        list.selections.current_mut(1).unwrap().clear();
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(foreign_id);
        let msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 1);
        assert_eq!(selection::prologue(list, ctx, &msg).unwrap(), None);
        assert_eq!(list.ai_groups.next_group_id(), 2);
        assert!(list.ai_groups.is_empty());

        // `isInGame` false skips everything, including the ID.
        ctx.players.game_mode = GameMode::None;
        list.selections
            .current_mut(1)
            .unwrap()
            .add_object_id(own_id);
        assert_eq!(selection::prologue(list, ctx, &msg).unwrap(), None);
        assert_eq!(list.ai_groups.next_group_id(), 2);

        // An out-of-range player is the original's null dereference.
        ctx.players.game_mode = GameMode::Skirmish;
        let bad = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 16);
        let error = selection::prologue(list, ctx, &bad).unwrap_err();
        assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput);
    });
}

#[test]
fn area_selection_is_consumed_without_changing_selection() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        select(list, ctx, 1, true, &[rifle]);
        let before = current_ids(list, 1);

        let msg = GameMessage::new(selection::MSG_AREA_SELECTION, 1);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), before);
        assert!(list.ai_groups.is_empty());
        // A declared empty case (1005) likewise just cycles the prologue
        // group.
        let msg = GameMessage::new(selection::MSG_SELECTED_GROUP_COMMAND, 1);
        run(list, ctx, &msg);
        assert_eq!(current_ids(list, 1), before);
        assert!(list.ai_groups.is_empty());
        // One prologue group for the create message, one each for 1058 and
        // 1005.
        assert_eq!(list.ai_groups.next_group_id(), 4);
    });
}

#[test]
fn create_selected_group_reads_boolean_arguments_as_raw_object_ids() {
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);

        let mut msg = GameMessage::new(selection::MSG_CREATE_SELECTED_GROUP, 1);
        msg.append_boolean_argument(true);
        msg.append_object_id_argument(list.objects[first].id);
        // About 150 corpus messages interleave booleans here; a
        // `Boolean(false)` overlays `ObjectID 0`, which is not found.
        msg.append_boolean_argument(false);
        msg.append_object_id_argument(list.objects[second].id);
        run(list, ctx, &msg);

        assert_eq!(current_ids(list, 1), object_ids(list, &[first, second]));
        // The two false/true booleans find no object, so only the two real
        // IDs get temporary groups: prologue + 2.
        assert_eq!(list.ai_groups.next_group_id(), 3);
    });
}

#[test]
fn selection_is_per_player() {
    with_game(|list, ctx, team, other_team| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", other_team, [10.0, 0.0, 0.0]);

        select(list, ctx, 1, true, &[first]);
        select(list, ctx, 2, true, &[second]);
        assert_eq!(current_ids(list, 1), object_ids(list, &[first]));
        assert_eq!(current_ids(list, 2), object_ids(list, &[second]));
        assert_ne!(current_ids(list, 1), current_ids(list, 2));
    });
}

#[test]
fn a_new_game_or_reset_starts_with_empty_selection_and_squads() {
    with_game(|list, ctx, team, _| {
        let rifle = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        select(list, ctx, 1, true, &[rifle]);
        list.selections
            .hotkey_mut(1, 4)
            .unwrap()
            .add_object_id(list.objects[rifle].id);
        assert!(!current_ids(list, 1).is_empty());
        assert!(!hotkey_ids(list, 1, 4).is_empty());

        list.reset_selections();
        for player in 0..16 {
            assert!(current_ids(list, player).is_empty());
            for hotkey in 0..selection::NUM_HOTKEY_SQUADS {
                assert!(hotkey_ids(list, player, hotkey).is_empty());
            }
        }

        // `ObjectList::default` is the fresh list `Player::init`'s reset
        // leaves behind at the start of a game.
        let fresh = ObjectList::default();
        assert!(fresh.selections.current(1).unwrap().is_empty());
    });
}

/// `MSG_DO_CHEER` (the multiplayer cheer hotkey): `AIGroup::groupCheer`
/// gives every selected unit `SPECIAL_CHEERING` for three seconds through
/// `Object::setSpecialModelConditionState`, and the object's
/// `ObjectSMCHelper` clears it when it wakes (`AIGroup.cpp:2775-2786`,
/// `Object.cpp:1358-1378`, `ObjectSMCHelper.cpp:44-52`).
#[test]
fn cheer_sets_the_special_condition_until_the_helper_clears_it() {
    use iron_dunes_logic::art::condition_bit;
    use iron_dunes_logic::frame::update_frame;
    with_game(|list, ctx, team, _| {
        let first = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        let second = spawn(list, ctx, b"Rifleman", team, [10.0, 0.0, 0.0]);
        let other = spawn(list, ctx, b"Rifleman", team, [20.0, 0.0, 0.0]);
        update_frame(list, ctx, None).unwrap();
        select(list, ctx, 1, true, &[first, second]);
        let cheering = condition_bit("SPECIAL_CHEERING");
        let start = ctx.frame;
        run(list, ctx, &GameMessage::new(1077, 1));
        for object in [first, second] {
            assert_ne!(list.objects[object].module_conditions & cheering, 0);
        }
        assert_eq!(list.objects[other].module_conditions & cheering, 0);
        loop {
            let frame = ctx.frame;
            update_frame(list, ctx, None).unwrap();
            let set = list.objects[first].module_conditions & cheering != 0;
            assert_eq!(set, frame < start + 90, "frame {frame}");
            assert_eq!(list.objects[second].module_conditions & cheering != 0, set);
            if !set {
                break;
            }
        }
    });
}

/// The dispatcher's switch has no default case: a message type it does
/// not handle (a hack type only the client converts, a debug type the
/// release build leaves out) passes and does nothing, as do the
/// client-only popup and replay camera types. Only `MSG_NEW_GAME` and
/// `MSG_EXECUTE_RAILED_TRANSPORT`, cases the port lacks, still stop.
#[test]
fn types_without_a_logic_case_pass_and_unported_cases_stop() {
    with_game(|list, ctx, team, _| {
        let unit = spawn(list, ctx, b"Rifleman", team, [0.0; 3]);
        select(list, ctx, 1, true, &[unit]);
        for kind in [1080, 1081, 1085, 1088, 1092, 1901, 1903] {
            run(list, ctx, &GameMessage::new(kind, 1));
        }
        // `MSG_NEW_GAME` and `MSG_EXECUTE_RAILED_TRANSPORT`.
        for kind in [28, 1055] {
            let error = dispatch(list, ctx, &GameMessage::new(kind, 1)).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::Unsupported);
        }
    });
}

/// `MSG_ENABLE_RETALIATION_MODE` is a network message, so the prologue
/// makes the sender's selection group even though its case never uses
/// it: an empty selection's group is destroyed at once, but its id is
/// spent (`GameLogicDispatch.cpp:364-381`, `:627-639`). A `-file` start
/// dispatches one from the pre-game player 0 on frame 0, and the spent id
/// shifts every later script group's.
#[test]
fn a_retaliation_message_spends_a_group_id_on_an_empty_selection() {
    with_game(|list, ctx, _, _| {
        assert!(!ctx.players.players[0].is_retaliation_mode_enabled());
        let mut msg = GameMessage::new(
            iron_dunes_logic::command_list::MSG_ENABLE_RETALIATION_MODE,
            0,
        );
        msg.append_integer_argument(0).append_boolean_argument(true);
        run(list, ctx, &msg);
        assert_eq!(list.ai_groups.next_group_id(), 1);
        assert!(list.ai_groups.is_empty());
        assert!(ctx.players.players[0].is_retaliation_mode_enabled());
        assert!(!ctx.players.players[1].is_retaliation_mode_enabled());
    });
}
