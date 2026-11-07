//! `VictoryConditions::update`'s `VICTORY_NOBUILDINGS` elimination pass.
//! The stock command center and supply center carry `MP_COUNT_FOR_VICTORY`;
//! a supply warehouse does not, and a dozer is not a building at all.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{
    GameMode, NewGameContext, PlayerList, VICTORY_NOBUILDINGS, VICTORY_NOUNITS,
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
Object AmericaSupplyCenter
  KindOf = STRUCTURE IMMOBILE CASH_GENERATOR MP_COUNT_FOR_VICTORY FS_SUPPLY_CENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
End
Object SupplyWarehouse
  KindOf = STRUCTURE IMMOBILE SELECTABLE SUPPLY_SOURCE_ON_PREVIEW NO_COLLIDE SUPPLY_SOURCE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 1000
    InitialHealth = 1000
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 10
  GeometryHeight = 10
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
Object AmericaRanger
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object AmericaBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
";

const PLAYER_NAMES: [&str; 5] = [
    "Player_1",
    "Player_2",
    "Player_3",
    "ReplayObserver",
    "Civilian",
];

struct Fixture {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Fixture {
    fn new() -> Self {
        let mut data = GameData::default();
        data.load_ini(GAME.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human, faction) in [
            ("", false, ""),
            ("Player_1", true, "FactionAmerica"),
            ("Player_2", true, "FactionAmerica"),
            ("Player_3", true, "FactionAmerica"),
            ("ReplayObserver", true, "FactionObserver"),
            ("Civilian", true, "FactionCivilian"),
        ] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"playerName", DictValue::AsciiString(name.into()));
            set(b"playerIsHuman", DictValue::Bool(human));
            if !faction.is_empty() {
                set(b"playerFaction", DictValue::AsciiString(faction.into()));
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
        // These sides stand for a LAN game: `GameLogic::startNewGame` runs
        // with the client's game mode and TheNetwork present, so
        // `VictoryConditions::update` tracks it.
        players.game_mode = GameMode::Lan;
        players.network = true;
        assert!(players.victory_is_tracked());
        Self {
            data,
            keys,
            players,
            teams,
            random: Random::new(1),
        }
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

fn put_in_garrison(list: &mut ObjectList, bunker: usize, rider: usize) {
    let module = list.objects[bunker]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison module");
    let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state else {
        unreachable!("a garrison");
    };
    state.contain.contained.push(rider);
    list.objects[rider].contained_by = Some(bunker);
    list.objects[rider].contained_by_frame = 0;
}

fn destroyed(list: &ObjectList, object: usize) -> bool {
    list.objects[object].status & OBJECT_STATUS_DESTROYED != 0
}

#[test]
fn a_command_center_defers_defeat_until_it_is_destroyed() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let player = player_index(ctx, "Player_1");
        let command_center = make(list, ctx, b"AmericaCommandCenter", player);
        let dozer = make(list, ctx, b"AmericaDozer", player);
        let infantry = make(list, ctx, b"AmericaRanger", player);
        let bunker = make(list, ctx, b"AmericaBunker", player);
        let rider = make(list, ctx, b"AmericaRanger", player);
        put_in_garrison(list, bunker, rider);

        // The command center has MP_COUNT_FOR_VICTORY, so the player is
        // alive even though the other buildings do not count.
        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[player].is_player_dead);
        assert!(!destroyed(list, command_center));
        assert!(!destroyed(list, dozer));
        assert!(!destroyed(list, infantry));
        assert!(!destroyed(list, bunker));
        assert!(!destroyed(list, rider));

        // End of frame destroys it; the next frame's victory pass defeats
        // the player, emptying the garrison before killing its members.
        iron_dunes_logic::destroy::destroy_object(list, ctx, command_center).unwrap();
        update_objects(list, ctx).unwrap();
        assert!(ctx.players.players[player].is_player_dead);
        assert!(destroyed(list, command_center));
        assert!(destroyed(list, dozer));
        assert!(destroyed(list, infantry));
        assert!(destroyed(list, bunker));
        assert!(destroyed(list, rider));
        assert_eq!(list.objects[rider].contained_by, None);
    });
}

#[test]
fn a_non_victory_structure_or_a_dozer_alone_is_not_a_victory_building() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let warehouse_player = player_index(ctx, "Player_2");
        let dozer_player = player_index(ctx, "Player_3");
        let warehouse = make(list, ctx, b"SupplyWarehouse", warehouse_player);
        let dozer = make(list, ctx, b"AmericaDozer", dozer_player);

        update_objects(list, ctx).unwrap();
        assert!(ctx.players.players[warehouse_player].is_player_dead);
        assert!(ctx.players.players[dozer_player].is_player_dead);
        assert!(destroyed(list, warehouse));
        assert!(destroyed(list, dozer));
    });
}

#[test]
fn a_stock_supply_center_is_a_victory_building() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let player = player_index(ctx, "Player_1");
        let supply_center = make(list, ctx, b"AmericaSupplyCenter", player);

        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[player].is_player_dead);
        assert!(!destroyed(list, supply_center));
    });
}

#[test]
fn an_observer_neutral_or_civilian_player_is_not_eliminated() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let observer = player_index(ctx, "ReplayObserver");
        let civilian = player_index(ctx, "Civilian");
        let neutral_dozer = make(list, ctx, b"AmericaDozer", 0);
        let observer_dozer = make(list, ctx, b"AmericaDozer", observer);
        let civilian_center = make(list, ctx, b"SupplyWarehouse", civilian);
        // Isolate the cached-list observer exclusion from the constructor's
        // usual observer-is-dead flag.
        ctx.players.players[observer].is_player_dead = false;

        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[0].is_player_dead);
        assert!(!ctx.players.players[observer].is_player_dead);
        assert!(!ctx.players.players[civilian].is_player_dead);
        assert!(!destroyed(list, neutral_dozer));
        assert!(!destroyed(list, observer_dozer));
        assert!(!destroyed(list, civilian_center));
    });
}

#[test]
fn zero_victory_conditions_leave_every_player_alone() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        assert_eq!(ctx.players.victory_conditions, 0);
        let player = player_index(ctx, "Player_1");
        let supply_center = make(list, ctx, b"AmericaSupplyCenter", player);
        let dozer = make(list, ctx, b"AmericaDozer", player);

        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[player].is_player_dead);
        assert!(!destroyed(list, supply_center));
        assert!(!destroyed(list, dozer));
    });
}

#[test]
fn an_already_dead_player_is_not_processed_again() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players.set_victory_conditions(VICTORY_NOBUILDINGS);
        let player = player_index(ctx, "Player_1");
        ctx.players.players[player].is_player_dead = true;
        let dozer = make(list, ctx, b"AmericaDozer", player);

        update_objects(list, ctx).unwrap();
        assert!(ctx.players.players[player].is_player_dead);
        assert!(!destroyed(list, dozer));
    });
}

#[test]
fn combined_victory_conditions_keep_a_player_with_a_unit_alive() {
    let mut game = Fixture::new();
    game.run(|list, ctx| {
        ctx.players
            .set_victory_conditions(VICTORY_NOBUILDINGS | VICTORY_NOUNITS);
        let player = player_index(ctx, "Player_1");
        let dozer = make(list, ctx, b"AmericaDozer", player);

        update_objects(list, ctx).unwrap();
        assert!(!ctx.players.players[player].is_player_dead);
        assert!(!destroyed(list, dozer));
    });
}

// Keep the list of sides and teams in the same order the fixture uses.
#[test]
fn fixture_player_order_is_the_side_order() {
    let mut game = Fixture::new();
    game.run(|_list, ctx| {
        for (i, name) in PLAYER_NAMES.iter().enumerate() {
            assert_eq!(player_index(ctx, name), i + 1);
        }
        assert_eq!(ctx.players.players[0].name, b"");
    });
}
