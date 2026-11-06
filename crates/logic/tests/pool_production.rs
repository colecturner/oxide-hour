// Production's multiple-factory bonus: `ThingTemplate::calcTimeToBuild`
// counts the player's objects of the unit's existing build-facility
// template, not every production module the player owns.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::ai_team::build_specific_ai_team;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, FlightDeckSpace, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, INVALID_ID};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::production::{cancel_and_refund_all_production, production};
use iron_dunes_logic::team::{CreateUnitsInfo, TeamFactory};
use iron_dunes_map::sides::{BuildListInfo, SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object Barracks
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:10 Y:0 Z:0
    NaturalRallyPoint = X:30 Y:0 Z:0
  End
  CommandSet = BarracksSet
End
Object WarFactory
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = DefaultProductionExitUpdate ModuleTag_Exit
    UnitCreatePoint = X:0 Y:10 Z:0
    NaturalRallyPoint = X:0 Y:30 Z:0
  End
  CommandSet = FactorySet
End
Object Airfield
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = ParkingPlaceBehavior ModuleTag_Parking
    NumRows = 1
    NumCols = 1
    HasRunways = No
  End
  CommandSet = AirfieldSet
End
Object Carrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
  End
  Behavior = ProductionUpdate ModuleTag_Production
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = R1S1
    ParkingCleanupPeriod = 1000
    HumanFollowPeriod = 3000
  End
  CommandSet = CarrierSet
  Geometry = CYLINDER
  GeometryMajorRadius = 10.0
End
Object Fighter
  KindOf = AIRCRAFT
  BuildCost = 100
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
Object Soldier
  KindOf = INFANTRY
  BuildCost = 100
  BuildTime = 2
  Prerequisites
    Object = Barracks
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
Object Tank
  KindOf = VEHICLE
  BuildCost = 200
  BuildTime = 1
  Prerequisites
    Object = WarFactory
  End
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
  End
End
CommandButton Command_Soldier
  Command = UNIT_BUILD
  Object = Soldier
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandButton Command_Fighter
  Command = UNIT_BUILD
  Object = Fighter
End
CommandSet BarracksSet
  1 = Command_Soldier
End
CommandSet FactorySet
  1 = Command_Tank
End
CommandSet AirfieldSet
  1 = Command_Fighter
End
CommandSet CarrierSet
  1 = Command_Fighter
End
";

/// A three-player game with a computer whose default team builds one
/// Soldier, its factory list in the order the callback makes them.
fn with_game<F>(factories: &[&[u8]], f: F)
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
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
    let team = players.players[computer]
        .default_team
        .expect("a computer default team");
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
    let mut object_ids = Vec::new();
    for &name in factories {
        let template = data.things.find_index(name).unwrap();
        let made = new_object(&mut list, &mut ctx, template, Some(team), 0).unwrap();
        object_ids.push(list.objects[made].id);
    }
    ctx.players.players[computer].build_list = factories
        .iter()
        .zip(&object_ids)
        .map(|(&template_name, &object_id)| BuildListInfo {
            template_name: template_name.to_vec(),
            object_id,
            is_initially_built: true,
            ..BuildListInfo::default()
        })
        .collect();
    let proto = ctx.teams.teams[team].prototype;
    ctx.teams.prototypes[proto].template.units_info = vec![CreateUnitsInfo {
        min_units: 1,
        max_units: 1,
        unit_thing_name: b"Soldier".to_vec(),
    }];
    ctx.players.players[computer].can_build_units = true;
    ctx.players.players[computer].energy_production = 1;
    ctx.players.players[computer].money = 100_000;
    // A further factory shortens the build to half its frames.
    ctx.minefield.multiple_factory = 0.5;
    f(&mut list, &mut ctx, computer, proto);
}

/// The updates from the one that finds the Soldier queued until one
/// exists. The AI queues after its production update, so the first
/// counted update is the first to add a construction frame.
fn updates_until_soldier(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    barracks: usize,
    soldier: usize,
) -> u32 {
    let before = list
        .objects
        .iter()
        .filter(|o| o.id != INVALID_ID && o.template == soldier)
        .count();
    let mut queued = false;
    let mut updates = 0;
    for _ in 0..600 {
        update_objects(list, ctx).unwrap();
        let waiting = production(list, ctx, barracks).is_some_and(|p| !p.queue.is_empty());
        if !queued {
            queued = waiting;
        } else {
            updates += 1;
            let after = list
                .objects
                .iter()
                .filter(|o| o.id != INVALID_ID && o.template == soldier)
                .count();
            if after > before {
                return updates;
            }
        }
    }
    panic!("the Soldier was never produced");
}

#[test]
fn an_unrelated_factory_does_not_shorten_a_units_build() {
    with_game(
        &[b"Barracks", b"WarFactory"],
        |list, ctx, computer, proto| {
            let barracks = ctx.players.players[computer]
                .build_list
                .iter()
                .find(|b| b.template_name == b"Barracks")
                .and_then(|b| list.find(b.object_id))
                .unwrap();
            let soldier = ctx.things.find_index(b"Soldier").unwrap();
            build_specific_ai_team(list, ctx, computer, proto, false).unwrap();
            // Soldier's first prerequisite names the Barracks; only one is
            // owned, so its two seconds are not halved by the WarFactory.
            assert_eq!(updates_until_soldier(list, ctx, barracks, soldier), 60);
        },
    );
}

#[test]
fn a_second_factory_of_the_units_kind_shortens_its_build() {
    with_game(&[b"Barracks", b"Barracks"], |list, ctx, computer, proto| {
        let barracks = ctx.players.players[computer]
            .build_list
            .first()
            .and_then(|b| list.find(b.object_id))
            .unwrap();
        let soldier = ctx.things.find_index(b"Soldier").unwrap();
        build_specific_ai_team(list, ctx, computer, proto, false).unwrap();
        assert_eq!(updates_until_soldier(list, ctx, barracks, soldier), 30);
    });
}

/// `ProductionUpdate::queueCreateUnit` reserves an airfield's parking space
/// when it accepts the unit: two aircraft queued through the real build
/// button cannot both hold the one space, and cancelling the first releases
/// it for another.
#[test]
fn a_build_button_reserves_the_only_parking_space_until_cancelled() {
    with_game(&[b"Airfield"], |list, ctx, computer, _proto| {
        let airfield = ctx.players.players[computer]
            .build_list
            .iter()
            .find(|b| b.template_name == b"Airfield")
            .and_then(|b| list.find(b.object_id))
            .unwrap();
        let parking = list.objects[airfield]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::ParkingPlace(_)))
            .unwrap();
        // The parking place builds its spaces from the airfield's
        // transform on its scheduled update; the AI has no Barracks, so it
        // queues nothing.
        for _ in 0..10 {
            update_objects(list, ctx).unwrap();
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
        let queue = list.objects[airfield]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Production(_)))
            .unwrap();
        let button = ctx.commands.find_button(b"Command_Fighter").unwrap();
        ctx.players.players[computer].money = 1000;

        // The first press is accepted and charged, and reserves the one
        // space.
        do_command_button(list, ctx, airfield, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[computer].money, 900);
        assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert!(state.spaces[0].reserved_for_exit);

        // The second press is refused before the money is withdrawn.
        do_command_button(list, ctx, airfield, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[computer].money, 900);
        assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);

        // Cancelling refunds and frees the space, so a third press succeeds.
        cancel_and_refund_all_production(list, ctx, airfield, queue);
        assert_eq!(ctx.players.players[computer].money, 1000);
        assert!(production(list, ctx, airfield).unwrap().queue.is_empty());
        let ModuleState::ParkingPlace(state) = &list.objects[airfield].modules[parking].state
        else {
            unreachable!("a parking place");
        };
        assert!(!state.spaces[0].reserved_for_exit);
        do_command_button(list, ctx, airfield, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[computer].money, 900);
        assert_eq!(production(list, ctx, airfield).unwrap().queue.len(), 1);
    });
}

/// `ProductionUpdate::canQueueCreateUnit` scans every behavior with a
/// parking interface, so a carrier whose flight deck has no free space is
/// refused before money or a queue entry; a dead occupant is free to the
/// const query. `FlightDeckBehavior::reserveDoorForExit` then takes the
/// deck's one door for all production without holding a space.
#[test]
fn a_carrier_with_every_deck_space_occupied_refuses_the_queue() {
    with_game(&[b"Carrier"], |list, ctx, computer, _proto| {
        let carrier = ctx.players.players[computer]
            .build_list
            .iter()
            .find(|b| b.template_name == b"Carrier")
            .and_then(|b| list.find(b.object_id))
            .unwrap();
        let team = ctx.players.players[computer].default_team.expect("a team");
        let fighter = ctx.things.find_index(b"Fighter").unwrap();
        let occupant = new_object(list, ctx, fighter, Some(team), 0).unwrap();
        let occupant_id = list.objects[occupant].id;
        let deck = list.objects[carrier]
            .modules
            .iter_mut()
            .find_map(|m| match &mut m.state {
                ModuleState::Ai(state) => state.flight_deck.as_mut(),
                _ => None,
            })
            .expect("a flight deck");
        deck.got_info = true;
        deck.spaces = vec![FlightDeckSpace {
            prep: [0.0; 3],
            orientation: 0.0,
            runway: 0,
            object_in_space: occupant_id,
        }];
        let button = ctx.commands.find_button(b"Command_Fighter").unwrap();
        ctx.players.players[computer].money = 1000;

        // Every space is occupied, so the press is refused uncharged.
        do_command_button(list, ctx, carrier, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[computer].money, 1000);
        assert!(production(list, ctx, carrier).unwrap().queue.is_empty());

        // A dead occupant is free to the const query; the queue then takes
        // the flight deck's one door.
        list.objects[occupant].effectively_dead = true;
        do_command_button(list, ctx, carrier, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[computer].money, 900);
        let queued = production(list, ctx, carrier).unwrap();
        assert_eq!(queued.queue.len(), 1);
        assert_eq!(queued.queue[0].exit_door, Some(0));
        assert!(!queued.queue[0].parking_space_reserved);
    });
}
