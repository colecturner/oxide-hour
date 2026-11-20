// `ProductionUpdate::update` cancels a queued unit the player is no longer
// allowed to build and `cancelUnitCreate` refunds it, while a dozer and an
// upgrade stay queued. See reference/ea-ProductionUpdate.cpp:467-496,
// 691-708 and reference/ea-Player.cpp:2327-2338.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::LoadType;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::command_button::do_command_button;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{CommandSource, ModuleState};
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::production::{allowed_to_build, cancel_unit_create, production};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Factory
  KindOf = STRUCTURE IMMOBILE
  CommandSet = FactorySet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:0 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Airfield
  KindOf = STRUCTURE IMMOBILE
  CommandSet = AirfieldSet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
    MaxQueueEntries = 5
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object Tank
  KindOf = VEHICLE
  BuildCost = 300
  BuildTime = 2
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Dozer
  KindOf = DOZER
  BuildCost = 300
  BuildTime = 2
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Object Bunker
  KindOf = STRUCTURE
  BuildCost = 300
  BuildTime = 2
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 5
End
Object Fighter
  KindOf = AIRCRAFT
  BuildCost = 300
  BuildTime = 2
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
Upgrade Upgrade_Better
  Type = PLAYER
  BuildTime = 2
  BuildCost = 100
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandButton Command_Dozer
  Command = UNIT_BUILD
  Object = Dozer
End
CommandButton Command_Bunker
  Command = UNIT_BUILD
  Object = Bunker
End
CommandButton Command_Fighter
  Command = UNIT_BUILD
  Object = Fighter
End
CommandButton Command_Better
  Command = PLAYER_UPGRADE
  Upgrade = Upgrade_Better
End
CommandSet FactorySet
  1 = Command_Tank
  2 = Command_Dozer
  3 = Command_Bunker
  4 = Command_Better
End
CommandSet AirfieldSet
  1 = Command_Fighter
End
";

/// A three-player game with a computer player that controls the spawned
/// factories.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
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
    let human = players
        .players
        .iter()
        .position(|p| p.player_type == oxide_hour_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
        terrain: None,
        art: None,
    };
    pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    let team = ctx.players.players[computer]
        .default_team
        .expect("a computer default team");
    // A skirmish AI starts with both switches off; these tests queue
    // through buttons before clearing one of them.
    ctx.players.players[computer].can_build_units = true;
    ctx.players.players[computer].can_build_base = true;
    f(&mut list, &mut ctx, human, team);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn press(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, factory: usize, name: &[u8]) {
    let button = ctx.commands.find_button(name).expect("a command button");
    do_command_button(list, ctx, factory, button, CommandSource::Player).unwrap();
}

fn module(list: &ObjectList, ctx: &NewObjectContext<'_>, factory: usize) -> usize {
    oxide_hour_logic::production::production_module(list, ctx, factory)
        .expect("a production module")
}

fn run_update(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>) {
    update_objects(list, ctx).unwrap();
}

#[test]
fn a_disallowed_unit_returns_its_whole_cost_to_its_player() {
    with_game(|list, ctx, _human, team| {
        let factory = spawn(list, ctx, b"Factory", team);
        let player = controlling_player(list, ctx, factory);
        run_update(list, ctx);
        ctx.players.players[player].money = 1000;
        press(list, ctx, factory, b"Command_Tank");
        assert_eq!(ctx.players.players[player].money, 700);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].frames_under_construction, 0);

        ctx.players.players[player].can_build_units = false;
        run_update(list, ctx);
        assert_eq!(ctx.players.players[player].money, 1000);
        assert!(production(list, ctx, factory).unwrap().queue.is_empty());
    });
}

#[test]
fn cancelling_a_later_entry_leaves_the_head_alone() {
    with_game(|list, ctx, _human, team| {
        let factory = spawn(list, ctx, b"Factory", team);
        let player = controlling_player(list, ctx, factory);
        run_update(list, ctx);
        ctx.players.players[player].money = 1000;
        press(list, ctx, factory, b"Command_Tank");
        press(list, ctx, factory, b"Command_Dozer");
        let queued = production(list, ctx, factory).unwrap();
        let tank = queued.queue[0];
        let dozer = queued.queue[1];
        let next_id = queued.unique_id;

        let production_module = module(list, ctx, factory);
        cancel_unit_create(list, ctx, factory, production_module, dozer.production_id);
        assert_eq!(ctx.players.players[player].money, 700);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].production_id, tank.production_id);
        assert_eq!(queued.queue[0].frames_under_construction, 0);
        assert_eq!(queued.unique_id, next_id);
    });
}

#[test]
fn a_disallowed_unit_is_cancelled_and_refunded_without_advancing_the_queue() {
    with_game(|list, ctx, _human, team| {
        let factory = spawn(list, ctx, b"Factory", team);
        let player = controlling_player(list, ctx, factory);
        // Objects register their updates for frame 1; one update brings the
        // production module due.
        run_update(list, ctx);
        ctx.players.players[player].money = 1000;
        press(list, ctx, factory, b"Command_Tank");
        press(list, ctx, factory, b"Command_Dozer");
        assert_eq!(ctx.players.players[player].money, 400);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 2);
        let tank = queued.queue[0];
        let dozer = queued.queue[1];
        assert_eq!(tank.unit, ctx.things.find_index(b"Tank").unwrap());
        assert_eq!(dozer.unit, ctx.things.find_index(b"Dozer").unwrap());
        assert_eq!(tank.frames_under_construction, 0);
        assert_eq!(dozer.frames_under_construction, 0);
        let next_id = queued.unique_id;
        assert_eq!(tank.production_id + 1, dozer.production_id);

        // An absent id changes nothing.
        let production_module = module(list, ctx, factory);
        cancel_unit_create(list, ctx, factory, production_module, 9999);
        assert_eq!(ctx.players.players[player].money, 400);
        assert_eq!(production(list, ctx, factory).unwrap().queue.len(), 2);
        assert_eq!(production(list, ctx, factory).unwrap().unique_id, next_id);

        // The player may no longer build units. The tank at the head is
        // refunded and removed, and the update returns before the dozer
        // behind it gets a construction frame.
        ctx.players.players[player].can_build_units = false;
        assert!(!allowed_to_build(
            &ctx.players.players[player],
            &ctx.things.templates[tank.unit]
        ));
        run_update(list, ctx);
        assert_eq!(ctx.players.players[player].money, 700);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].production_id, dozer.production_id);
        assert_eq!(queued.queue[0].unit, dozer.unit);
        assert_eq!(queued.queue[0].frames_under_construction, 0);
        // Cancelling consumed no production id.
        assert_eq!(queued.unique_id, next_id);

        // A dozer is never cancelled for this check, and now that it is the
        // head it starts counting frames.
        assert!(!allowed_to_build(
            &ctx.players.players[player],
            &ctx.things.templates[dozer.unit]
        ));
        run_update(list, ctx);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].production_id, dozer.production_id);
        assert_eq!(queued.queue[0].frames_under_construction, 1);
        assert_eq!(ctx.players.players[player].money, 700);
    });
}

#[test]
fn clearing_can_build_base_cancels_a_structure_but_leaves_a_unit() {
    with_game(|list, ctx, _human, team| {
        let factory = spawn(list, ctx, b"Factory", team);
        let player = controlling_player(list, ctx, factory);
        run_update(list, ctx);
        ctx.players.players[player].money = 1000;
        press(list, ctx, factory, b"Command_Bunker");
        press(list, ctx, factory, b"Command_Tank");
        assert_eq!(ctx.players.players[player].money, 400);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 2);
        let bunker = queued.queue[0];
        let tank = queued.queue[1];
        assert_eq!(bunker.unit, ctx.things.find_index(b"Bunker").unwrap());
        assert_eq!(tank.unit, ctx.things.find_index(b"Tank").unwrap());

        ctx.players.players[player].can_build_base = false;
        assert!(!allowed_to_build(
            &ctx.players.players[player],
            &ctx.things.templates[bunker.unit]
        ));
        run_update(list, ctx);
        assert_eq!(ctx.players.players[player].money, 700);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].production_id, tank.production_id);
        assert_eq!(queued.queue[0].unit, tank.unit);
        // The cancelled structure's update returned, so the unit behind it
        // has not advanced yet.
        assert_eq!(queued.queue[0].frames_under_construction, 0);

        // The next update advances the allowed unit.
        run_update(list, ctx);
        assert_eq!(
            production(list, ctx, factory).unwrap().queue[0].frames_under_construction,
            1
        );
        assert_eq!(ctx.players.players[player].money, 700);
    });
}

#[test]
fn an_upgrade_entry_is_not_a_unit_and_is_left_queued() {
    with_game(|list, ctx, _human, team| {
        let factory = spawn(list, ctx, b"Factory", team);
        let player = controlling_player(list, ctx, factory);
        run_update(list, ctx);
        ctx.players.players[player].money = 1000;
        press(list, ctx, factory, b"Command_Better");
        assert_eq!(ctx.players.players[player].money, 900);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert!(queued.queue[0].upgrade.is_some());
        let upgrade = queued.queue[0];

        ctx.players.players[player].can_build_units = false;
        ctx.players.players[player].can_build_base = false;
        run_update(list, ctx);
        assert_eq!(ctx.players.players[player].money, 900);
        let queued = production(list, ctx, factory).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].upgrade, upgrade.upgrade);
        assert_eq!(queued.queue[0].frames_under_construction, 1);
    });
}

#[test]
fn cancelling_a_queued_aircraft_releases_its_parking_space() {
    with_game(|list, ctx, _human, team| {
        let airfield = spawn(list, ctx, b"Airfield", team);
        let player = controlling_player(list, ctx, airfield);
        ctx.players.players[player].money = 1000;
        let parking = list.objects[airfield]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
            .expect("a parking place");
        for _ in 0..10 {
            run_update(list, ctx);
            let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
            else {
                unreachable!("a parking place");
            };
            if state.got_info {
                break;
            }
        }
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert!(state.got_info);

        press(list, ctx, airfield, b"Command_Fighter");
        assert_eq!(ctx.players.players[player].money, 700);
        let queued = production(list, ctx, airfield).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].exit_door, Some(0));
        assert!(queued.queue[0].parking_space_reserved);
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert!(state.spaces[0].reserved_for_exit);

        ctx.players.players[player].can_build_units = false;
        run_update(list, ctx);
        assert_eq!(ctx.players.players[player].money, 1000);
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert_eq!(state.spaces[0].object_in_space, INVALID_ID);
        assert!(!state.spaces[0].reserved_for_exit);
    });
}

/// The computer player that controls the object, as the tests spawn on its
/// team.
fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner
}
