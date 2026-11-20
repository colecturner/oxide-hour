//! Wave 060: `GameLogic::startNewGame`'s multiplayer command-centre
//! selection (`reference/ea-GameLogic.cpp:2289-2305`) and
//! `findAndSelectCommandCenter` (`:2373-2381`). Each active player's first
//! `KINDOF_COMMANDCENTER` object, in `Player::iterateObjects` order, is
//! selected through `GameLogic::selectObject` (`:2619-2666`), which creates
//! and destroys one temporary `AIGroup` per player. The Kana retail trace's
//! frame 0 has four such groups, ids 1-4
//! (`target/retail-traces/kana/frames/DebugFrame_000000.txt:22-25`); later
//! frame-100 groups start at 5.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::dispatch::selection;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::object::{new_object, set_position, NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{GameMode, NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object CommandCenter
  KindOf = STRUCTURE COMMANDCENTER SELECTABLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 500.0
    InitialHealth = 500.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 10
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
";

/// A neutral side and `player_count` faction sides, each with a singleton
/// `teamPlayer_<n>` owned by it. Player 1 optionally gets a second team,
/// `teamPlayer_1B`, to exercise `Player::iterateObjects`'s prototype order.
fn with_game<F>(player_count: usize, second_team_for_player1: bool, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
{
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();

    let mut push_side = |keys: &mut NameKeyGenerator, name: &str| {
        let mut dict = Dict::default();
        dict.set(
            keys.name_to_key(b"playerName"),
            DictValue::AsciiString(name.as_bytes().to_vec()),
        );
        dict.set(
            keys.name_to_key(b"playerFaction"),
            DictValue::AsciiString(b"FactionAmerica".to_vec()),
        );
        sides.sides.push(SidesInfo {
            dict,
            ..SidesInfo::default()
        });
    };
    push_side(&mut keys, "");
    for player in 1..=player_count {
        push_side(&mut keys, &format!("Player_{player}"));
    }

    {
        let mut push_team = |keys: &mut NameKeyGenerator, name: &str, owner: &str| {
            let mut dict = Dict::default();
            dict.set(
                keys.name_to_key(b"teamName"),
                DictValue::AsciiString(name.as_bytes().to_vec()),
            );
            dict.set(
                keys.name_to_key(b"teamOwner"),
                DictValue::AsciiString(owner.as_bytes().to_vec()),
            );
            dict.set(keys.name_to_key(b"teamIsSingleton"), DictValue::Bool(true));
            sides.teams.push(dict);
        };
        push_team(&mut keys, "team", "");
        for player in 1..=player_count {
            push_team(
                &mut keys,
                &format!("teamPlayer_{player}"),
                &format!("Player_{player}"),
            );
            if player == 1 && second_team_for_player1 {
                push_team(&mut keys, "teamPlayer_1B", "Player_1");
            }
        }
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
    players.game_mode = GameMode::Skirmish;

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
    f(&mut list, &mut ctx);
}

/// One of a player's teams by the order of the player's
/// `m_playerTeamPrototypes` list, as `Player::iterateObjects` walks it.
fn player_team(ctx: &NewObjectContext<'_>, player: usize, prototype: usize) -> usize {
    let prototype = ctx.players.players[player].team_prototypes[prototype];
    ctx.teams.prototypes[prototype].instances[0]
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    x: f32,
) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    let object = new_object(list, ctx, template, Some(team), 0).unwrap();
    set_position(list, ctx, object, [x, 0.0, 0.0]).unwrap();
    object
}

fn current_ids(list: &ObjectList, player: usize) -> Vec<ObjectId> {
    list.selections
        .current(player)
        .expect("a player's selection")
        .ids()
        .to_vec()
}

#[test]
fn selects_the_first_command_center_for_each_active_player_in_index_order() {
    with_game(4, false, |list, ctx| {
        let team1 = player_team(ctx, 1, 0);
        // `AIGroup`/`Team` members are newest first, so `newer_cc` is the
        // first of player 1's objects that `findAndSelectCommandCenter`
        // visits.
        let _older_cc = spawn(list, ctx, b"CommandCenter", team1, 0.0);
        let newer_cc = spawn(list, ctx, b"CommandCenter", team1, 10.0);

        let team2 = player_team(ctx, 2, 0);
        let cc2 = spawn(list, ctx, b"CommandCenter", team2, 20.0);
        // A newer structure that is not a command centre must be skipped
        // without ending the walk.
        let _bunker = spawn(list, ctx, b"Bunker", team2, 30.0);

        let team3 = player_team(ctx, 3, 0);
        let cc3 = spawn(list, ctx, b"CommandCenter", team3, 40.0);

        let team4 = player_team(ctx, 4, 0);
        let cc4 = spawn(list, ctx, b"CommandCenter", team4, 50.0);

        let ids = [
            list.objects[newer_cc].id,
            list.objects[cc2].id,
            list.objects[cc3].id,
            list.objects[cc4].id,
        ];
        selection::select_command_centers_at_start(list, ctx).unwrap();

        assert_eq!(current_ids(list, 1), [ids[0]]);
        assert_eq!(current_ids(list, 2), [ids[1]]);
        assert_eq!(current_ids(list, 3), [ids[2]]);
        assert_eq!(current_ids(list, 4), [ids[3]]);

        // One temporary AIGroup per player with a command centre, allocated
        // in player order. These are retail's frame-0 group ids 1-4.
        assert_eq!(list.ai_groups.next_group_id(), 4);
        assert!(list.ai_groups.is_empty());
        for id in ids {
            assert_eq!(list.ai_groups.group_of_object(id), None);
        }
    });
}

#[test]
fn the_first_command_center_follows_prototype_then_newest_member_order() {
    with_game(1, true, |list, ctx| {
        let first_prototype = player_team(ctx, 1, 0);
        let second_prototype = player_team(ctx, 1, 1);

        let _older_on_first = spawn(list, ctx, b"CommandCenter", first_prototype, 0.0);
        let newest_on_first = spawn(list, ctx, b"CommandCenter", first_prototype, 10.0);
        // Newest member of the player overall, but on the player's second
        // prototype, which `Player::iterateObjects` reaches only after every
        // member of the first one.
        let _newest_on_second = spawn(list, ctx, b"CommandCenter", second_prototype, 20.0);

        let expected = list.objects[newest_on_first].id;
        selection::select_command_centers_at_start(list, ctx).unwrap();

        assert_eq!(current_ids(list, 1), [expected]);
        assert_eq!(list.ai_groups.next_group_id(), 1);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn observer_and_dead_players_are_skipped() {
    with_game(3, false, |list, ctx| {
        let team1 = player_team(ctx, 1, 0);
        let cc1 = spawn(list, ctx, b"CommandCenter", team1, 0.0);

        let team2 = player_team(ctx, 2, 0);
        let _cc2 = spawn(list, ctx, b"CommandCenter", team2, 10.0);
        ctx.players.players[2].observer = true;

        let team3 = player_team(ctx, 3, 0);
        let _cc3 = spawn(list, ctx, b"CommandCenter", team3, 20.0);
        ctx.players.players[3].is_player_dead = true;

        let expected = list.objects[cc1].id;
        selection::select_command_centers_at_start(list, ctx).unwrap();

        assert_eq!(current_ids(list, 1), [expected]);
        assert!(current_ids(list, 2).is_empty());
        assert!(current_ids(list, 3).is_empty());
        assert_eq!(list.ai_groups.next_group_id(), 1);
        assert!(list.ai_groups.is_empty());
    });
}

#[test]
fn a_player_without_a_command_center_gets_no_group_or_selection() {
    with_game(2, false, |list, ctx| {
        let team1 = player_team(ctx, 1, 0);
        let cc1 = spawn(list, ctx, b"CommandCenter", team1, 0.0);

        let team2 = player_team(ctx, 2, 0);
        let _bunker = spawn(list, ctx, b"Bunker", team2, 10.0);
        let _rock = spawn(list, ctx, b"Rock", team2, 20.0);

        let expected = list.objects[cc1].id;
        selection::select_command_centers_at_start(list, ctx).unwrap();

        assert_eq!(current_ids(list, 1), [expected]);
        assert!(current_ids(list, 2).is_empty());
        // Only player 1's command centre created a temporary group.
        assert_eq!(list.ai_groups.next_group_id(), 1);
        assert!(list.ai_groups.is_empty());
    });
}
