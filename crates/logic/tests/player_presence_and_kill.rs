//! `Player::hasAny*` and `Player::killPlayer`: the queries walk the player's
//! team prototypes and instances, skip dead or destroyed members where the
//! original does, and killing a player empties containers before killing its
//! surviving team members, leaving tech buildings with the neutral player.

use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::ModuleState;
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, Player, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Locomotor Legs
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = TWO_LEGS
End
Object CommandCenter
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER MP_COUNT_FOR_VICTORY
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object SupplyCenter
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Factory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Product
  KindOf = STRUCTURE IMMOBILE
  Prerequisites
    Object = Factory
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 8
End
Object Bunker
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
Object Transport
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 2
    AllowInsideKindOf = INFANTRY
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 6
End
Object Dozer
  KindOf = DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 6
  GeometryHeight = 6
End
Object Infantry
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
    AutoAcquireEnemiesWhenIdle = No
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Mine
  KindOf = MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object Shell
  KindOf = PROJECTILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object Radiation
  KindOf = INERT
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 10
    InitialHealth = 10
  End
End
Object TechBuilding
  KindOf = STRUCTURE IMMOBILE TECH_BUILDING
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 300
    InitialHealth = 300
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
";

struct Game {
    data: GameData,
    keys: NameKeyGenerator,
    players: PlayerList,
    teams: TeamFactory,
    random: Random,
}

impl Game {
    fn new() -> Self {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [("", false), ("Player_1", true)] {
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
        for (name, owner) in [("team", ""), ("teamPlayer_1", "Player_1")] {
            let mut dict = Dict::default();
            let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            set(b"teamName", DictValue::AsciiString(name.into()));
            set(b"teamOwner", DictValue::AsciiString(owner.into()));
            set(b"teamIsSingleton", DictValue::Bool(true));
            sides.teams.push(dict);
        }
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
        assert_eq!(players.victory_conditions, 0);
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

fn make(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn mask(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|&kind| kind == name)
        .expect("a KindOf name")
}

fn containment_module(list: &ObjectList, object: usize, transport: bool) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| {
            matches!(
                (&m.state, transport),
                (ModuleState::Transport(_), true) | (ModuleState::Garrison(_), false)
            )
        })
        .expect("a contain module")
}

fn put_in_transport(list: &mut ObjectList, transport: usize, rider: usize) {
    let module = containment_module(list, transport, true);
    let ModuleState::Transport(contain) = &mut list.objects[transport].modules[module].state else {
        unreachable!("a transport");
    };
    contain.contained.push(rider);
    list.objects[rider].contained_by = Some(transport);
    list.objects[rider].contained_by_frame = 0;
}

fn put_in_garrison(list: &mut ObjectList, bunker: usize, rider: usize) {
    let module = containment_module(list, bunker, false);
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
fn dead_and_destroyed_structures_are_ignored() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let structure = make(list, ctx, b"SupplyCenter", team);
        let player = &ctx.players.players[1];
        assert!(player.has_any_buildings(list, ctx.teams, ctx.things));

        list.objects[structure].effectively_dead = true;
        assert!(!player.has_any_buildings(list, ctx.teams, ctx.things));

        list.objects[structure].effectively_dead = false;
        list.objects[structure].status |= OBJECT_STATUS_DESTROYED;
        assert!(!player.has_any_buildings(list, ctx.teams, ctx.things));
    });
}

#[test]
fn a_mine_and_projectile_are_not_units_and_an_inert_object_is_not_an_object() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        make(list, ctx, b"Mine", team);
        make(list, ctx, b"Shell", team);
        {
            let player = &ctx.players.players[1];
            assert!(!player.has_any_units(list, ctx.teams, ctx.things));
            assert!(!player.has_any_objects(list, ctx.teams, ctx.things));
        }

        // `Team::hasAnyUnits` excludes structures, projectiles and mines
        // only: an INERT object (radiations are the original's example)
        // is not an object but still counts as a unit.
        make(list, ctx, b"Radiation", team);
        {
            let player = &ctx.players.players[1];
            assert!(player.has_any_units(list, ctx.teams, ctx.things));
            assert!(!player.has_any_objects(list, ctx.teams, ctx.things));
        }

        // A structure is an object but not a unit.
        make(list, ctx, b"SupplyCenter", team);
        let player = &ctx.players.players[1];
        assert!(player.has_any_units(list, ctx.teams, ctx.things));
        assert!(player.has_any_objects(list, ctx.teams, ctx.things));
    });
}

#[test]
fn a_garrisoned_infantry_is_a_unit_and_its_garrison_a_building() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        let bunker = make(list, ctx, b"Bunker", team);
        let infantry = make(list, ctx, b"Infantry", team);
        put_in_garrison(list, bunker, infantry);
        let player = &ctx.players.players[1];
        assert!(player.has_any_units(list, ctx.teams, ctx.things));
        assert!(player.has_any_buildings(list, ctx.teams, ctx.things));
    });
}

#[test]
fn a_custom_building_mask_requires_every_kind() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        make(list, ctx, b"SupplyCenter", team);
        let victory_buildings = mask("STRUCTURE") | mask("MP_COUNT_FOR_VICTORY");
        {
            let player = &ctx.players.players[1];
            assert!(player.has_any_buildings(list, ctx.teams, ctx.things));
            assert!(!player.has_any_buildings_with(list, ctx.teams, ctx.things, victory_buildings));
        }

        make(list, ctx, b"CommandCenter", team);
        let player = &ctx.players.players[1];
        assert!(player.has_any_buildings_with(list, ctx.teams, ctx.things, victory_buildings));
    });
}

#[test]
fn a_command_center_is_a_build_facility() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        make(list, ctx, b"SupplyCenter", team);
        assert!(!ctx.players.players[1].has_any_build_facility(list, ctx.teams, ctx.things));
        make(list, ctx, b"CommandCenter", team);
        assert!(ctx.players.players[1].has_any_build_facility(list, ctx.teams, ctx.things));
    });
}

#[test]
fn a_prerequisite_factory_is_a_build_facility() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let team = ctx.players.players[1].default_team.unwrap();
        make(list, ctx, b"SupplyCenter", team);
        assert!(!ctx.players.players[1].has_any_build_facility(list, ctx.teams, ctx.things));
        // Product names Factory as a prerequisite; Factory itself is not a
        // command center.
        make(list, ctx, b"Factory", team);
        assert!(ctx.players.players[1].has_any_build_facility(list, ctx.teams, ctx.things));
    });
}

#[test]
fn kill_player_empties_containers_kills_units_and_spares_tech_buildings() {
    let mut game = Game::new();
    game.run(|list, ctx| {
        let neutral = ctx.players.players[0].default_team.unwrap();
        let team = ctx.players.players[1].default_team.unwrap();
        ctx.players.players[1].money = 500;
        let transport = make(list, ctx, b"Transport", team);
        let bunker = make(list, ctx, b"Bunker", team);
        let dozer = make(list, ctx, b"Dozer", team);
        let infantry = make(list, ctx, b"Infantry", team);
        let tech = make(list, ctx, b"TechBuilding", team);
        let transport_rider = make(list, ctx, b"Infantry", neutral);
        let garrison_rider = make(list, ctx, b"Infantry", neutral);
        put_in_transport(list, transport, transport_rider);
        put_in_garrison(list, bunker, garrison_rider);

        Player::kill_player(list, ctx, 1).unwrap();

        assert!(ctx.players.players[1].is_player_dead);
        assert_eq!(ctx.players.players[1].money, 0);
        assert_eq!(list.objects[transport_rider].contained_by, None);
        assert_eq!(list.objects[garrison_rider].contained_by, None);
        assert!(!destroyed(list, transport_rider));
        assert!(!destroyed(list, garrison_rider));
        assert!(destroyed(list, transport));
        assert!(destroyed(list, bunker));
        assert!(destroyed(list, dozer));
        assert!(destroyed(list, infantry));
        assert!(!destroyed(list, tech));
        assert_eq!(list.objects[tech].team, neutral);
        assert!(ctx.teams.teams[neutral].members.contains(&tech));

        // Every surviving member was already killed or sent away, so a
        // second call changes nothing.
        let doomed = list.objects_to_destroy.len();
        Player::kill_player(list, ctx, 1).unwrap();
        assert_eq!(list.objects_to_destroy.len(), doomed);
        assert_eq!(list.objects[tech].team, neutral);
        assert_eq!(list.objects[transport_rider].contained_by, None);
        assert_eq!(list.objects[garrison_rider].contained_by, None);
    });
}

#[test]
fn the_victory_conditions_default_to_zero_and_can_be_set() {
    let mut keys = NameKeyGenerator::new();
    let mut players = PlayerList::new(&mut keys);
    assert_eq!(players.victory_conditions, 0);
    players.set_victory_conditions(iron_dunes_logic::player::VICTORY_NOBUILDINGS);
    assert_eq!(players.victory_conditions, 1);
}
