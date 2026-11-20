//! `VictoryConditions::update`'s `VICTORY_NOUNITS` and combined rules, and
//! its single-alliance scan. The players' default teams carry the alliance
//! relationship, as `areAllies` asks each player about the other's default
//! team. Mines and projectiles are not units; inert objects still count as
//! units. With both conditions, an object counted by `hasAnyObjects` keeps a
//! player alive.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{
    GameMode, NewGameContext, PlayerList, Relationship, MAX_PLAYER_COUNT, VICTORY_NOBUILDINGS,
    VICTORY_NOUNITS,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const GAME: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
PlayerTemplate FactionObserver
  Side = Observer
  IsObserver = Yes
End
PlayerTemplate FactionCivilian
  Side = Civilian
End
Object AmericaCommandCenter
  KindOf = STRUCTURE IMMOBILE MP_COUNT_FOR_VICTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 20
  GeometryHeight = 20
End
Object AmericaDozer
  KindOf = VEHICLE DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 8
  GeometryMinorRadius = 6
  GeometryHeight = 6
End
Object TestMine
  KindOf = MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object TestProjectile
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object TestInert
  KindOf = INERT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
";

struct Fixture {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
    sides: SidesList,
}

impl Fixture {
    fn new() -> Self {
        let mut data = GameData::default();
        data.load_ini(GAME.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human, faction, allies) in [
            ("", false, "", ""),
            ("Player_1", true, "FactionAmerica", "Player_2"),
            ("Player_2", true, "FactionAmerica", "Player_1"),
            ("Player_3", true, "FactionAmerica", ""),
            ("ReplayObserver", true, "FactionObserver", ""),
            ("Civilian", true, "FactionCivilian", ""),
        ] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            if !faction.is_empty() {
                set(b"playerFaction", DictValue::AsciiString(faction.into()));
            }
            if !allies.is_empty() {
                set(b"playerAllies", DictValue::AsciiString(allies.into()));
            }
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        for (name, owner) in [
            ("team", ""),
            ("teamPlayer_1", "Player_1"),
            ("teamPlayer_2", "Player_2"),
            ("teamPlayer_3", "Player_3"),
            ("teamReplayObserver", "ReplayObserver"),
            ("teamCivilian", "Civilian"),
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
        let mut ctx = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut ctx).unwrap();
        mark_multiplayer(&mut players);
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
            sides,
        }
    }

    fn new_game_again(&mut self) {
        let mut ctx = NewGameContext {
            name_keys: &mut self.keys,
            player_templates: &mut self.data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &self.data.ranks,
            network: false,
            waypoints: &[],
        };
        self.players
            .new_game(&mut self.teams, &mut self.sides, &mut ctx)
            .unwrap();
        mark_multiplayer(&mut self.players);
    }

    fn run<F>(&mut self, f: F)
    where
        F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>),
    {
        let mut list = ObjectList::default();
        let mut ctx = NewObjectContext {
            things: &self.data.things,
            locomotors: &self.data.locomotors,
            players: &mut self.players,
            teams: &mut self.teams,
            name_keys: &mut self.keys,
            random: &mut self.random,
            enable_repulsors: false,
            frame: 2,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 1000,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &self.data.upgrades,
            commands: &self.data.commands,
            ai_data: &self.data.ai_data,
            weapons: &self.data.weapons,
            ocls: &self.data.ocls,
            fx_lists: &self.data.fx_lists,
            crates: &self.data.crates,
            ranks: &self.data.ranks,
            special_powers: &self.data.special_powers,
            sciences: &self.data.sciences,
            armors: &self.data.armor,
            player_templates: &self.data.player_templates,
            body: BodyGlobals::new(&self.data.global_data),
            minefield: MinefieldGlobals::new(&self.data.global_data),
            terrain: None,
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        f(&mut list, &mut ctx);
    }
}

/// These sides stand for a LAN game: `GameLogic::startNewGame` runs with
/// the client's game mode and TheNetwork present, so
/// `VictoryConditions::update` tracks it.
fn mark_multiplayer(players: &mut PlayerList) {
    players.game_mode = GameMode::Lan;
    players.network = true;
    assert!(players.victory_is_tracked());
}

fn player_index(ctx: &mut NewObjectContext<'_>, name: &str) -> usize {
    let key = ctx.name_keys.name_to_key(name.as_bytes());
    ctx.players.find_player_with_name_key(key).unwrap()
}

fn make(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    player: usize,
) -> usize {
    let team = ctx.players.players[player].default_team.unwrap();
    let template = ctx.things.find_index(name).unwrap();
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn destroyed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & OBJECT_STATUS_DESTROYED != 0
}

#[test]
fn no_units_defeats_a_building_only_player_and_ignores_mines_and_projectiles() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOUNITS);
        let building_player = player_index(ctx, "Player_1");
        let unit_player = player_index(ctx, "Player_2");
        let weapon_player = player_index(ctx, "Player_3");
        let center = make(list, ctx, b"AmericaCommandCenter", building_player);
        let dozer = make(list, ctx, b"AmericaDozer", unit_player);
        let mine = make(list, ctx, b"TestMine", weapon_player);
        let projectile = make(list, ctx, b"TestProjectile", weapon_player);

        update_objects(list, ctx).unwrap();

        assert!(ctx.players.players[building_player].is_player_dead);
        assert!(ctx.players.is_defeated[building_player]);
        assert!(!ctx.players.players[unit_player].is_player_dead);
        assert!(!ctx.players.is_defeated[unit_player]);
        assert!(ctx.players.players[weapon_player].is_player_dead);
        assert!(ctx.players.is_defeated[weapon_player]);
        assert!(destroyed(list, center));
        assert!(!destroyed(list, dozer));
        assert!(list.objects[mine].effectively_dead);
        assert!(list.objects[projectile].effectively_dead);
    });
}

#[test]
fn combined_conditions_need_any_object() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players
            .set_victory_conditions(VICTORY_NOUNITS | VICTORY_NOBUILDINGS);
        let building_player = player_index(ctx, "Player_1");
        let unit_player = player_index(ctx, "Player_2");
        let weapon_player = player_index(ctx, "Player_3");
        let center = make(list, ctx, b"AmericaCommandCenter", building_player);
        let dozer = make(list, ctx, b"AmericaDozer", unit_player);
        let mine = make(list, ctx, b"TestMine", weapon_player);
        let projectile = make(list, ctx, b"TestProjectile", weapon_player);

        update_objects(list, ctx).unwrap();

        assert!(!ctx.players.players[building_player].is_player_dead);
        assert!(!ctx.players.is_defeated[building_player]);
        assert!(!ctx.players.players[unit_player].is_player_dead);
        assert!(!ctx.players.is_defeated[unit_player]);
        assert!(ctx.players.players[weapon_player].is_player_dead);
        assert!(ctx.players.is_defeated[weapon_player]);
        assert!(!destroyed(list, center));
        assert!(!destroyed(list, dozer));
        assert!(list.objects[mine].effectively_dead);
        assert!(list.objects[projectile].effectively_dead);
    });
}

#[test]
fn inert_objects_count_as_units_but_not_as_objects() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        let player = player_index(ctx, "Player_1");
        let inert = make(list, ctx, b"TestInert", player);

        ctx.players.set_victory_conditions(VICTORY_NOUNITS);
        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[player].is_player_dead);
        assert!(!ctx.players.is_defeated[player]);
        assert!(!destroyed(list, inert));

        ctx.players
            .set_victory_conditions(VICTORY_NOUNITS | VICTORY_NOBUILDINGS);
        update_objects(list, ctx).unwrap();
        assert!(ctx.players.players[player].is_player_dead);
        assert!(ctx.players.is_defeated[player]);
        assert!(list.objects[inert].effectively_dead);
    });
}

#[test]
fn the_single_alliance_and_end_frame_are_set_before_eliminating_the_last_enemy() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let first = player_index(ctx, "Player_1");
        let second = player_index(ctx, "Player_2");
        let enemy = player_index(ctx, "Player_3");
        let first_center = make(list, ctx, b"AmericaCommandCenter", first);
        let second_center = make(list, ctx, b"AmericaCommandCenter", second);
        let enemy_center = make(list, ctx, b"AmericaCommandCenter", enemy);

        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.single_alliance_remaining);
        assert_eq!(ctx.players.end_frame, 0);
        assert!(!ctx.players.is_defeated[enemy]);
        assert!(!ctx.players.players[enemy].is_player_dead);

        let end_frame = ctx.frame;
        iron_dunes_logic::destroy::destroy_object(list, ctx, enemy_center).unwrap();
        update_objects(list, ctx).unwrap();

        assert!(ctx.players.single_alliance_remaining);
        assert_eq!(ctx.players.end_frame, end_frame);
        assert!(ctx.players.is_defeated[enemy]);
        assert!(ctx.players.players[enemy].is_player_dead);
        assert!(!ctx.players.is_defeated[first]);
        assert!(!ctx.players.is_defeated[second]);
        assert!(!destroyed(list, first_center));
        assert!(!destroyed(list, second_center));
        assert!(destroyed(list, enemy_center));
    });
}

#[test]
fn observer_neutral_and_civilian_players_stay_unprocessed() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOUNITS);
        let active = player_index(ctx, "Player_1");
        let observer = player_index(ctx, "ReplayObserver");
        let civilian = player_index(ctx, "Civilian");
        let neutral_center = make(list, ctx, b"AmericaCommandCenter", 0);
        let observer_center = make(list, ctx, b"AmericaCommandCenter", observer);
        let civilian_center = make(list, ctx, b"AmericaCommandCenter", civilian);
        // Isolate the cached-list observer exclusion from the constructor's
        // usual observer-is-dead flag.
        ctx.players.players[observer].is_player_dead = false;

        update_objects(list, ctx).unwrap();

        assert!(!ctx.players.players[0].is_player_dead);
        assert!(!ctx.players.players[observer].is_player_dead);
        assert!(!ctx.players.players[civilian].is_player_dead);
        assert!(!ctx.players.is_defeated[0]);
        assert!(!ctx.players.is_defeated[observer]);
        assert!(!ctx.players.is_defeated[civilian]);
        assert!(!destroyed(list, neutral_center));
        assert!(!destroyed(list, observer_center));
        assert!(!destroyed(list, civilian_center));
        // The pass is live: the active player has no unit at all.
        assert!(ctx.players.players[active].is_player_dead);
        assert!(ctx.players.is_defeated[active]);
    });
}

#[test]
fn a_second_new_game_resets_the_victory_state() {
    let mut game = Fixture::new();
    assert!(!game.players.single_alliance_remaining);
    assert_eq!(game.players.end_frame, 0);
    assert_eq!(game.players.is_defeated, [false; MAX_PLAYER_COUNT]);

    game.players.single_alliance_remaining = true;
    game.players.end_frame = 77;
    game.players.is_defeated[3] = true;
    game.new_game_again();

    assert!(!game.players.single_alliance_remaining);
    assert_eq!(game.players.end_frame, 0);
    assert_eq!(game.players.is_defeated, [false; MAX_PLAYER_COUNT]);
}

#[test]
fn a_second_new_game_clears_stale_team_relationship_overrides() {
    let mut game = Fixture::new();
    // A scripted override from game 1 toward Player_2's default team.
    let first = 1;
    let second = 2;
    let second_team = game.players.players[second].default_team.unwrap();
    game.players.players[first]
        .team_relations
        .insert(second_team, Relationship::Enemies);

    game.new_game_again();
    assert!(game.players.players[first].team_relations.is_empty());

    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOUNITS);
        let first = player_index(ctx, "Player_1");
        let second = player_index(ctx, "Player_2");
        let enemy = player_index(ctx, "Player_3");
        let first_dozer = make(list, ctx, b"AmericaDozer", first);
        let second_dozer = make(list, ctx, b"AmericaDozer", second);

        update_objects(list, ctx).unwrap();

        assert!(ctx.players.single_alliance_remaining);
        assert!(!ctx.players.is_defeated[first]);
        assert!(!ctx.players.is_defeated[second]);
        assert!(ctx.players.is_defeated[enemy]);
        assert!(!destroyed(list, first_dozer));
        assert!(!destroyed(list, second_dozer));
    });
}

/// `isLocalAlliedVictory`, `isLocalAlliedDefeat` and `isLocalDefeat`, which
/// back the `MULTIPLAYER_ALLIED_VICTORY`/`_DEFEAT`/`PLAYER_DEFEAT` script
/// conditions: nothing holds until a single alliance is left, then the
/// local slot's alliance wins, the rest lose, the eliminated local player
/// is marked defeated, and an observer sees only the allied defeat.
#[test]
fn the_local_victory_queries_follow_the_single_alliance() {
    use iron_dunes_logic::frame::{
        is_local_allied_defeat, is_local_allied_victory, is_local_defeat,
    };
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let first = player_index(ctx, "Player_1");
        let second = player_index(ctx, "Player_2");
        let enemy = player_index(ctx, "Player_3");
        make(list, ctx, b"AmericaCommandCenter", first);
        make(list, ctx, b"AmericaCommandCenter", second);
        let enemy_center = make(list, ctx, b"AmericaCommandCenter", enemy);

        ctx.players.local_slot_num = enemy as i32;
        update_objects(list, ctx).unwrap();
        assert!(!is_local_allied_victory(list, ctx));
        assert!(!is_local_allied_defeat(list, ctx));
        assert!(!is_local_defeat(ctx));
        assert!(!ctx.players.local_player_defeated);

        iron_dunes_logic::destroy::destroy_object(list, ctx, enemy_center).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(ctx.players.single_alliance_remaining);
        // The eliminated local player's alliance lost.
        assert!(ctx.players.local_player_defeated);
        assert!(!is_local_allied_victory(list, ctx));
        assert!(is_local_allied_defeat(list, ctx));
        assert!(is_local_defeat(ctx));

        // The ally of a player still standing shares the victory.
        ctx.players.local_slot_num = second as i32;
        assert!(is_local_allied_victory(list, ctx));
        assert!(!is_local_allied_defeat(list, ctx));
        ctx.players.local_slot_num = first as i32;
        assert!(is_local_allied_victory(list, ctx));

        // An observer never wins or is eliminated but sees the defeat.
        ctx.players.local_slot_num = player_index(ctx, "ReplayObserver") as i32;
        assert!(!is_local_allied_victory(list, ctx));
        assert!(is_local_allied_defeat(list, ctx));
        assert!(!is_local_defeat(ctx));
    });
}
