// `Player::sellEverythingUnderTheSun` and `BuildAssistant`'s sell list.
// A structure sold loses its construction over 45 + 135 frames, refunds
// its `RefundValue` or `calcCostToBuild * SellPercentage`, and is
// destroyed without its money being scored. See
// reference/ea-Player.cpp:2311-2323, reference/ea-BuildAssistant.cpp:176-291
// and :1499-1603.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::command_button::do_command_button;
use iron_dunes_logic::destroy::{destroy_object, process_destroy_list};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{CommandSource, ModuleState};
use iron_dunes_logic::object::{new_object, NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::production::production;
use iron_dunes_logic::sell::{sell_everything_under_the_sun, sell_object};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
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
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  BuildCost = 1001
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object PowerPlant
  KindOf = STRUCTURE IMMOBILE FS_POWER
  BuildCost = 800
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object Factory
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  BuildCost = 1000
  RefundValue = 250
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
Object NoRefundFactory
  KindOf = STRUCTURE IMMOBILE FS_FACTORY
  BuildCost = 1001
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 30
  GeometryMinorRadius = 20
  GeometryHeight = 10
End
Object PlainStructure
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 1000
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 20
  GeometryMinorRadius = 15
  GeometryHeight = 10
End
Object Bunker
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 500
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object Tunnel
  KindOf = STRUCTURE IMMOBILE
  BuildCost = 500
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TunnelContain ModuleTag_Contain
    TimeForFullHeal = 5000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 12
  GeometryHeight = 5
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Carrier
  KindOf = FS_AIRFIELD STRUCTURE IMMOBILE
  BuildCost = 1000
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = FlightDeckBehavior ModuleTag_Deck
    NumRunways = 1
    NumSpacesPerRunway = 1
    Runway1Spaces = R1S1
    ParkingCleanupPeriod = 1000000
    HumanFollowPeriod = 1000000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
End
Object Jet
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = JetAIUpdate ModuleTag_AI
    ReturnToBaseIdleTime = 1000000
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 5
End
Object Dozer
  KindOf = DOZER VEHICLE
  BuildCost = 300
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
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
Object Mine
  KindOf = MINE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 5
  GeometryHeight = 4
End
CommandButton Command_Tank
  Command = UNIT_BUILD
  Object = Tank
End
CommandSet FactorySet
  1 = Command_Tank
End
";

const OBJECT_STATUS_UNSELECTABLE: u128 = 1 << 4;
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// A three-player game with two human players, so no AI changes the
/// structures while the sale runs.
fn with_game<F>(f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut data = GameData::default();
    data.init_upgrade_center();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data.global_data.partition_cell_size = 40.0;
    data.global_data.allowed_height_variation_for_building = 100.0;
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true), ("Enemy", true)] {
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
        default_starting_cash: 10_000,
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
        .position(|p| p.name == b"Human")
        .expect("the human player");
    let enemy = players
        .players
        .iter()
        .position(|p| p.name == b"Enemy")
        .expect("the enemy player");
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
    f(&mut list, &mut ctx, human, enemy);
}

fn spawn(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, name: &[u8], team: usize) -> usize {
    let template = ctx.things.find_index(name).expect("a template");
    new_object(list, ctx, template, Some(team), 0).unwrap()
}

fn team(ctx: &NewObjectContext<'_>, player: usize) -> usize {
    ctx.players.players[player]
        .default_team
        .expect("a default team")
}

#[test]
fn only_the_players_faction_structures_start_selling() {
    with_game(|list, ctx, human, enemy| {
        let own_team = team(ctx, human);
        let enemy_team = team(ctx, enemy);
        let command_center = spawn(list, ctx, b"CommandCenter", own_team);
        let power_plant = spawn(list, ctx, b"PowerPlant", own_team);
        let factory = spawn(list, ctx, b"Factory", own_team);
        let dozer = spawn(list, ctx, b"Dozer", own_team);
        let plain = spawn(list, ctx, b"PlainStructure", own_team);
        let mine = spawn(list, ctx, b"Mine", own_team);
        let enemy_factory = spawn(list, ctx, b"NoRefundFactory", enemy_team);
        list.objects[mine].producer = list.objects[factory].id;

        // Queue a Tank so the sale has production to cancel and refund.
        let button = ctx.commands.find_button(b"Command_Tank").expect("a button");
        do_command_button(list, ctx, factory, button, CommandSource::Player).unwrap();
        assert_eq!(ctx.players.players[human].money, 9_700);

        sell_everything_under_the_sun(list, ctx, human).unwrap();

        // `m_sellList.push_front`, in `Player::iterateObjects` order: the
        // human team's members are newest first, so the command center is
        // the last sold and the head of the list.
        let sell_ids: Vec<_> = list.sell_list.iter().map(|sell| sell.id).collect();
        assert_eq!(
            sell_ids,
            [
                list.objects[command_center].id,
                list.objects[power_plant].id,
                list.objects[factory].id,
            ]
        );
        for object in [command_center, power_plant, factory] {
            assert_eq!(list.objects[object].construction_percent, 99.9);
            assert_eq!(
                list.objects[object].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
                OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE
            );
            assert_eq!(
                list.sell_list
                    .iter()
                    .filter(|s| s.id == list.objects[object].id)
                    .count(),
                1
            );
        }
        for object in [dozer, plain, enemy_factory] {
            assert_eq!(list.objects[object].construction_percent, -1.0);
            assert_eq!(
                list.objects[object].status & (OBJECT_STATUS_SOLD | OBJECT_STATUS_UNSELECTABLE),
                0
            );
            assert!(!list
                .sell_list
                .iter()
                .any(|sell| sell.id == list.objects[object].id));
        }

        // Production was cancelled and its cost refunded.
        assert!(production(list, ctx, factory).unwrap().queue.is_empty());
        assert_eq!(ctx.players.players[human].money, 10_000);
        // `cancelAndRefundAllProduction` does not score the refund.
        assert_eq!(ctx.players.players[human].money_earned, 0);

        // The factory's mine is destroyed when the sale starts.
        assert_ne!(list.objects[mine].status & OBJECT_STATUS_DESTROYED, 0);

        // Selling again does not duplicate an entry.
        sell_everything_under_the_sun(list, ctx, human).unwrap();
        assert_eq!(list.sell_list.len(), 3);
        assert_eq!(ctx.players.players[human].money, 10_000);
    });
}

#[test]
fn a_sale_counts_down_after_the_scaffold_and_refunds_at_minus_fifty() {
    with_game(|list, ctx, human, _enemy| {
        let own_team = team(ctx, human);
        let refund_structure = spawn(list, ctx, b"Factory", own_team);
        let cost_structure = spawn(list, ctx, b"CommandCenter", own_team);
        let refund_id = list.objects[refund_structure].id;
        let cost_id = list.objects[cost_structure].id;
        list.sell_percentage = 0.65;
        ctx.players.players[human].money = 5_000;
        ctx.players.players[human].money_earned = 77;

        sell_everything_under_the_sun(list, ctx, human).unwrap();
        assert_eq!(list.sell_list.len(), 2);
        assert_eq!(ctx.players.players[human].money, 5_000);
        assert_eq!(ctx.players.players[human].money_earned, 77);

        // 45 frames are spent on the scaffold before the first decrement.
        for _ in 0..45 {
            update_objects(list, ctx).unwrap();
        }
        assert_eq!(list.objects[refund_structure].construction_percent, 99.9);
        assert_eq!(list.objects[cost_structure].construction_percent, 99.9);
        assert_eq!(list.sell_list.len(), 2);
        assert_eq!(ctx.players.players[human].money, 5_000);

        update_objects(list, ctx).unwrap();
        let after_one = 99.9f32 - 100.0f32 / 90.0f32;
        assert_eq!(
            list.objects[refund_structure].construction_percent,
            after_one
        );
        assert_eq!(list.objects[cost_structure].construction_percent, after_one);

        // 134 decrements from 99.9 leave both alive just above -50.
        for _ in 0..133 {
            update_objects(list, ctx).unwrap();
        }
        assert!(list.objects[refund_structure].construction_percent > -50.0);
        assert!(list.objects[cost_structure].construction_percent > -50.0);
        assert_eq!(list.sell_list.len(), 2);
        assert_eq!(ctx.players.players[human].money, 5_000);

        // The 135th decrement crosses -50 and completes both sales.
        update_objects(list, ctx).unwrap();
        assert_eq!(list.find(refund_id), None);
        assert_eq!(list.find(cost_id), None);
        assert!(list.sell_list.is_empty());
        // `RefundValue = 250`, and `1001 * 0.65` truncated to 650.
        assert_eq!(ctx.players.players[human].money, 5_000 + 250 + 650);
        assert_eq!(ctx.players.players[human].money_earned, 77);
    });
}

#[test]
fn an_object_destroyed_during_the_sale_leaves_the_list_without_a_refund() {
    with_game(|list, ctx, human, _enemy| {
        let own_team = team(ctx, human);
        let doomed = spawn(list, ctx, b"CommandCenter", own_team);
        let id = list.objects[doomed].id;
        ctx.players.players[human].money = 5_000;
        sell_object(list, ctx, doomed).unwrap();
        assert_eq!(list.sell_list.len(), 1);

        // Destroyed by other means before the sale completes.
        destroy_object(list, ctx, doomed).unwrap();
        process_destroy_list(list, ctx).unwrap();
        assert_eq!(list.find(id), None);

        update_objects(list, ctx).unwrap();
        assert!(list.sell_list.is_empty());
        assert_eq!(ctx.players.players[human].money, 5_000);
        assert_eq!(ctx.players.players[human].money_earned, 0);
    });
}

#[test]
fn selling_a_garrison_removes_its_riders_at_once_even_without_ai() {
    with_game(|list, ctx, human, _enemy| {
        let own_team = team(ctx, human);
        let bunker = spawn(list, ctx, b"Bunker", own_team);
        let rider = spawn(list, ctx, b"Rifleman", own_team);
        // A garrisoned rider with no AI never receives an exit order, so
        // `GarrisonContain::onSelling` must empty the list itself.
        let module = list.objects[bunker]
            .modules
            .iter()
            .position(|m| matches!(m.state, ModuleState::Garrison(_)))
            .expect("a garrison module");
        let ModuleState::Garrison(state) = &mut list.objects[bunker].modules[module].state else {
            unreachable!("a garrison module");
        };
        state.contain.contained.push(rider);
        list.objects[rider].contained_by = Some(bunker);

        sell_object(list, ctx, bunker).unwrap();

        assert!(matches!(
            &list.objects[bunker].modules[module].state,
            ModuleState::Garrison(state) if state.contain.contained.is_empty()
        ));
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn selling_tunnels_unregisters_them_and_only_the_last_ejects_its_riders() {
    with_game(|list, ctx, human, _enemy| {
        let own_team = team(ctx, human);
        let first = spawn(list, ctx, b"Tunnel", own_team);
        let second = spawn(list, ctx, b"Tunnel", own_team);
        let (first_id, second_id) = (list.objects[first].id, list.objects[second].id);
        assert_eq!(
            ctx.players.players[human]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [first_id, second_id]
        );
        let rider = spawn(list, ctx, b"Rifleman", own_team);
        list.objects[rider].contained_by = Some(first);
        ctx.players.players[human]
            .tunnel_system
            .as_mut()
            .unwrap()
            .contained
            .push(rider);

        // One of two tunnels goes: nobody is kicked out, and the rider
        // follows the tunnel left in the tracker.
        sell_object(list, ctx, first).unwrap();
        assert_eq!(
            ctx.players.players[human]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [second_id]
        );
        assert_eq!(list.objects[rider].contained_by, Some(second));
        assert!(!list.objects[rider].effectively_dead);

        // The last tunnel goes: it ejects its riders instead of caving in.
        sell_object(list, ctx, second).unwrap();
        assert!(ctx.players.players[human]
            .tunnel_system
            .as_ref()
            .unwrap()
            .tunnel_ids
            .is_empty());
        assert!(ctx.players.players[human]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(!list.objects[rider].effectively_dead);
    });
}

#[test]
fn selling_a_flight_deck_kills_its_parked_jet() {
    with_game(|list, ctx, human, _enemy| {
        let own_team = team(ctx, human);
        let carrier = spawn(list, ctx, b"Carrier", own_team);
        // The deck builds its spaces on its first updates.
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let jet = spawn(list, ctx, b"Jet", own_team);
        list.objects[jet].producer = list.objects[carrier].id;
        let jet_id = list.objects[jet].id;
        let module = list.objects[carrier]
            .modules
            .iter()
            .position(|m| matches!(&m.state, ModuleState::Ai(ai) if ai.flight_deck.is_some()))
            .expect("a flight deck module");
        let ModuleState::Ai(ai) = &mut list.objects[carrier].modules[module].state else {
            unreachable!("a flight deck module");
        };
        let deck = ai.flight_deck.as_mut().expect("a flight deck");
        assert_eq!(deck.spaces.len(), 1);
        deck.spaces[0].object_in_space = jet_id;

        sell_object(list, ctx, carrier).unwrap();

        assert!(list.objects[jet].effectively_dead);
    });
}
