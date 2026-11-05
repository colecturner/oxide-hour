// Captured containers: a transport's passengers are ordered out through
// their AI updates (instantly if it was sniped), a bike changes rider data
// and scuttles, and a tunnel changes tracker registration.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::WEAPON_SET_NAMES;
use iron_dunes_data::GameData;
use iron_dunes_formats::ini::LoadType;
use iron_dunes_logic::ai_player::new_map;
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::module::{AiStateId, ModuleState};
use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
use iron_dunes_logic::pathfind;
use iron_dunes_logic::player::{NewGameContext, PlayerList};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::sides::{SidesInfo, SidesList};

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
  ProductionVeterancyLevel = Rifleman VETERAN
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
Object Transport
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = TransportContain ModuleTag_Contain
    Slots = 5
    InitialPayload = Rifleman 1
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 10
  GeometryHeight = 5
End
Object Bike
  IsTrainable = Yes
  ExperienceRequired = 0 100 200 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = RiderChangeContain ModuleTag_Contain
    Rider1 = Rifleman RIDER1 WEAPON_RIDER1 STATUS_RIDER1 BikeCommandSet SET_TAXIING
    Slots = 1
    InitialPayload = Rifleman 1
    ScuttleDelay = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Locomotor = SET_TAXIING Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 8
  GeometryHeight = 4
End
Object Rifleman
  KindOf = INFANTRY
  TransportSlotCount = 1
  IsTrainable = Yes
  ExperienceRequired = 0 100 200 400
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Legs
  Geometry = CYLINDER
  GeometryMajorRadius = 4
  GeometryHeight = 8
End
Object Tunnel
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
        .position(|p| p.player_type == iron_dunes_logic::player::PlayerType::Human)
        .expect("a human player");
    let computer = players
        .players
        .iter()
        .position(|p| p.ai.is_some())
        .expect("a computer player");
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
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human, computer);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
    pos: [f32; 3],
) -> usize {
    let object = new_object(list, ctx, template(ctx, name), Some(team), 0).unwrap();
    set_position(list, ctx, object, pos).unwrap();
    object
}

fn transport_module(list: &ObjectList, object: usize) -> usize {
    list.objects[object]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Transport(_)))
        .expect("a transport module")
}

fn contained(list: &ObjectList, object: usize, module: usize) -> Vec<usize> {
    match &list.objects[object].modules[module].state {
        ModuleState::Transport(contain) => contain.contained.clone(),
        _ => panic!("a transport module"),
    }
}

fn ai_state_is_exit(list: &ObjectList, object: usize) -> bool {
    let Some(module) = pathfind::ai_module(list, object) else {
        return false;
    };
    matches!(
        &list.objects[object].modules[module].state,
        ModuleState::Ai(ai)
            if ai
                .machine
                .as_ref()
                .is_some_and(|m| matches!(m.state, AiStateId::Exit { .. }))
    )
}

fn settle(list: &mut ObjectList, ctx: &mut NewObjectContext<'_>, object: usize) {
    for _ in 0..30 {
        update_objects(list, ctx).unwrap();
        if contained(list, object, transport_module(list, object)).is_empty() {
            return;
        }
    }
    panic!("the passengers left");
}

#[test]
fn a_captured_transport_orders_its_passengers_out_over_updates() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let transport = spawn(list, ctx, b"Transport", computer_team, [100.0, 100.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let module = transport_module(list, transport);
        let riders = contained(list, transport, module);
        assert_eq!(riders.len(), 1);
        let rider = riders[0];
        assert_eq!(list.objects[rider].contained_by, Some(transport));

        // Through the real capture path, not the module callback alone.
        iron_dunes_logic::capture::set_team(list, ctx, transport, human_team).unwrap();
        assert_eq!(list.objects[transport].team, human_team);
        // Not removed at once: each passenger now has an AI exit to run.
        assert_eq!(contained(list, transport, module), [rider]);
        assert!(ai_state_is_exit(list, rider));

        settle(list, ctx, transport);
        assert!(contained(list, transport, module).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(list.objects[rider].position[2].abs() < f32::EPSILON);
        assert_eq!(human_team, ctx.players.players[human].default_team.unwrap());
    });
}

#[test]
fn a_sniped_transport_ejects_everyone_at_once_without_an_exit_order() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let transport = spawn(list, ctx, b"Transport", computer_team, [100.0, 100.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let module = transport_module(list, transport);
        let riders = contained(list, transport, module);
        let rider = riders[0];
        // `DISABLED_UNMANNED` (bit 5).
        list.objects[transport].disabled_mask |= 1 << 5;

        iron_dunes_logic::capture::set_team(list, ctx, transport, human_team).unwrap();
        assert_eq!(list.objects[transport].team, human_team);
        assert!(contained(list, transport, module).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        assert!(!ai_state_is_exit(list, rider));
    });
}

#[test]
fn a_captured_bike_transfers_veterancy_clears_its_rider_data_and_scuttles() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let bike = spawn(list, ctx, b"Bike", computer_team, [100.0, 100.0, 0.0]);
        for _ in 0..3 {
            update_objects(list, ctx).unwrap();
        }
        let module = transport_module(list, bike);
        let rider = contained(list, bike, module)[0];
        let weapon_bit = 1
            << WEAPON_SET_NAMES
                .iter()
                .position(|&name| name == "WEAPON_RIDER1")
                .unwrap();
        let status_bit = iron_dunes_logic::death::status_bit("STATUS_RIDER1");
        // The rider arrived a veteran; the bike took that level and the
        // rider went back to zero while contained.
        assert_eq!(list.objects[bike].veterancy_level, 1);
        assert_eq!(list.objects[rider].veterancy_level, 0);
        assert_ne!(list.objects[bike].weapon_set_flags & weapon_bit, 0);
        assert_ne!(list.objects[bike].status & status_bit, 0);

        iron_dunes_logic::capture::set_team(list, ctx, bike, human_team).unwrap();
        assert_eq!(list.objects[bike].team, human_team);
        assert_eq!(contained(list, bike, module), [rider]);
        settle(list, ctx, bike);
        assert!(contained(list, bike, module).is_empty());
        assert_eq!(list.objects[rider].contained_by, None);
        // RiderChangeContain::onRemoving clears the entry's data and hands
        // the bike's level back to the rider.
        assert_eq!(list.objects[bike].weapon_set_flags & weapon_bit, 0);
        assert_eq!(list.objects[bike].status & status_bit, 0);
        assert_eq!(list.objects[rider].veterancy_level, 1);
        assert_eq!(list.objects[bike].veterancy_level, 0);
        // The riderless bike is scuttled: unselectable, immobile and then
        // killed with DEATH_TOPPLED after ScuttleDelay.
        assert_ne!(
            list.objects[bike].status & iron_dunes_logic::death::status_bit("UNSELECTABLE"),
            0
        );
        assert_ne!(
            list.objects[bike].status & iron_dunes_logic::death::status_bit("IMMOBILE"),
            0
        );
        for _ in 0..8 {
            update_objects(list, ctx).unwrap();
        }
        assert!(list.objects[bike].effectively_dead);
    });
}

#[test]
fn capturing_a_tunnel_moves_it_between_tracker_registrations() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let first = spawn(list, ctx, b"Tunnel", computer_team, [100.0, 100.0, 0.0]);
        let second = spawn(list, ctx, b"Tunnel", computer_team, [200.0, 100.0, 0.0]);
        let (first_id, second_id) = (list.objects[first].id, list.objects[second].id);
        assert_eq!(
            ctx.players.players[computer]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [first_id, second_id]
        );
        // A rider that came in by the captured tunnel is retargeted to the
        // first one left in the old system.
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [100.0, 100.0, 0.0]);
        list.objects[rider].contained_by = Some(first);
        ctx.players.players[computer]
            .tunnel_system
            .as_mut()
            .unwrap()
            .contained
            .push(rider);

        iron_dunes_logic::capture::set_team(list, ctx, first, human_team).unwrap();
        assert_eq!(list.objects[first].team, human_team);
        assert_eq!(
            ctx.players.players[computer]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [second_id]
        );
        // The tunnel registered with its new owner's tracker.
        assert_eq!(
            ctx.players.players[human]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [first_id]
        );
        assert_eq!(list.objects[rider].contained_by, Some(second));
    });
}

#[test]
fn a_captured_last_tunnel_caves_in_its_riders() {
    with_game(|list, ctx, human, computer| {
        let human_team = ctx.players.players[human].default_team.unwrap();
        let computer_team = ctx.players.players[computer].default_team.unwrap();
        let tunnel = spawn(list, ctx, b"Tunnel", computer_team, [100.0, 100.0, 0.0]);
        let tunnel_id = list.objects[tunnel].id;
        let rider = spawn(list, ctx, b"Rifleman", computer_team, [100.0, 100.0, 0.0]);
        list.objects[rider].contained_by = Some(tunnel);
        ctx.players.players[computer]
            .tunnel_system
            .as_mut()
            .unwrap()
            .contained
            .push(rider);
        iron_dunes_logic::capture::set_team(list, ctx, tunnel, human_team).unwrap();
        assert_eq!(list.objects[tunnel].team, human_team);
        assert!(ctx.players.players[computer]
            .tunnel_system
            .as_ref()
            .unwrap()
            .contained
            .is_empty());
        assert_ne!(
            list.objects[rider].status & iron_dunes_logic::object::OBJECT_STATUS_DESTROYED,
            0
        );
        // The cave-in does not stop the captured tunnel from being
        // registered with its new owner.
        assert_eq!(
            ctx.players.players[human]
                .tunnel_system
                .as_ref()
                .unwrap()
                .tunnel_ids,
            [tunnel_id]
        );
    });
}
