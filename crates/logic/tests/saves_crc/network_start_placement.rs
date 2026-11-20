// `GameLogic::placeNetworkBuildingsForPlayer`: the default start of a
// Zero Hour player template on real values (`Data\INI\PlayerTemplate.ini`:
// America starts with an `AmericaCommandCenter` and an
// `AmericaVehicleDozer`) at the retail waypoint names
// (`Player_<startPos+1>_Start` and `Player_<startPos+1>_Rally`).
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::network_start::{place_network_buildings_for_player, NetworkStartSlot};
use oxide_hour_logic::object::{NewObjectContext, ObjectList, INVALID_ID};
use oxide_hour_logic::pathfind::{self, PATHFIND_CELL_SIZE_F};
use oxide_hour_logic::player::{NewGameContext, PlayerList};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use oxide_hour_map::terrain_logic::Waypoint;
use std::path::Path;

/// The starting building and units the retail America player template
/// names, with the object definitions that let them be made.
fn ini(starting_building: &str) -> String {
    format!(
        "\
PlayerTemplate FactionAmerica
  Side = America
  BaseSide = USA
  PlayableSide = Yes
  StartMoney = 0
  PreferredColor = R:0 G:0 B:255
  DisplayName = INI:FactionAmerica
  StartingBuilding = {starting_building}
  StartingUnit0 = AmericaVehicleDozer
End
Object AmericaCommandCenter
  KindOf = STRUCTURE IMMOBILE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  PlacementViewAngle = 90
End
Object AmericaVehicleDozer
  KindOf = VEHICLE SELECTABLE DOZER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Geometry = BOX
  GeometryMajorRadius = 5
  GeometryMinorRadius = 3
  GeometryHeight = 4
  PlacementViewAngle = 270
End
"
    )
}

fn waypoint(id: u32, name: &str, location: [f32; 3]) -> Waypoint {
    Waypoint {
        id,
        name: name.into(),
        location,
        path_labels: Default::default(),
        bi_directional: false,
        links: Vec::new(),
    }
}

fn load_ini(ini: &str) -> GameData {
    let mut data = GameData::default();
    data.load_ini(ini.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

/// A 111x111 empty map, so the maximum pathfind extent is 1100 by 1100,
/// and one computer player (`player1`, start index 1) with a default team.
fn with_game<F>(mut data: GameData, waypoints: &[Waypoint], f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize, usize),
{
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    let mut dict = Dict::default();
    let mut set = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
    set(b"playerName", DictValue::AsciiString("player1".into()));
    set(b"playerIsHuman", DictValue::Bool(false));
    set(
        b"playerFaction",
        DictValue::AsciiString("FactionAmerica".into()),
    );
    set(b"multiplayerStartIndex", DictValue::Int(1));
    sides.sides.push(SidesInfo {
        dict,
        ..SidesInfo::default()
    });
    let mut team = Dict::default();
    team.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString("teamplayer1".into()),
    );
    team.set(
        keys.name_to_key(b"teamOwner"),
        DictValue::AsciiString("player1".into()),
    );
    team.set(keys.name_to_key(b"teamIsSingleton"), DictValue::Bool(true));
    sides.teams.push(team);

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
        waypoints,
    };
    players.new_game(&mut teams, &mut sides, &mut game).unwrap();
    let player = players
        .players
        .iter()
        .position(|p| p.name == b"player1")
        .expect("the occupied slot's player");
    let template = players.players[player]
        .template
        .expect("the America player template");

    let height_map = WorldHeightMap {
        width: 111,
        height: 111,
        data: vec![0; 111 * 111],
        boundaries: vec![(110, 110)],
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
    f(&mut list, &mut ctx, player, template);
}

fn live_of_template(list: &ObjectList, template: usize) -> Vec<usize> {
    (0..list.objects.len())
        .filter(|&o| list.objects[o].id != INVALID_ID && list.objects[o].template == template)
        .collect()
}

/// The command center's `GeometryInfo::calcBoundingStuff` radius.
fn geometry_radius(geometry: &GeometryInfo) -> f32 {
    let half = geometry.height * 0.5;
    match GEOMETRY_NAMES[geometry.geometry_type] {
        "SPHERE" => geometry.major_radius,
        "CYLINDER" => half.max(geometry.major_radius),
        _ => (geometry.major_radius * geometry.major_radius
            + geometry.minor_radius * geometry.minor_radius
            + half * half)
            .sqrt(),
    }
}

fn distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    ((a[0] - b[0]) * (a[0] - b[0]) + (a[1] - b[1]) * (a[1] - b[1])).sqrt()
}

#[test]
fn a_slot_starts_with_its_player_templates_building_and_dozer() {
    let waypoints = [
        waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0]),
        waypoint(2, "Player_2_Rally", [700.0, 500.0, 0.0]),
    ];
    with_game(
        load_ini(&ini("AmericaCommandCenter")),
        &waypoints,
        |list, ctx, player, template| {
            let team = ctx.players.players[player]
                .default_team
                .expect("the slot's default team");
            // `GameLogic::startNewGame` has not activated this game's teams yet.
            ctx.teams.teams[team].active = false;
            ctx.teams.teams[team].created = false;
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            let before = list.objects.len();
            let con_yard = place_network_buildings_for_player(list, ctx, &waypoints, slot)
                .unwrap()
                .expect("the starting command center");

            // The command center and the one starting unit.
            assert_eq!(list.objects.len(), before + 2);
            assert!(list.is_live(con_yard));
            assert!(ctx.teams.teams[team].active);

            let center_template = ctx.things.find_index(b"AmericaCommandCenter").unwrap();
            assert_eq!(list.objects[con_yard].template, center_template);
            assert_eq!(list.objects[con_yard].team, team);
            assert_eq!(list.objects[con_yard].position, [500.0, 500.0, 0.0]);
            // `setOrientation(getTemplate()->getPlacementViewAngle())`.
            assert_eq!(
                list.objects[con_yard].orientation,
                ctx.things.templates[center_template].placement_view_angle
            );
            let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            assert_eq!(owner, player);

            let dozer_template = ctx.things.find_index(b"AmericaVehicleDozer").unwrap();
            let dozers = live_of_template(list, dozer_template);
            assert_eq!(dozers.len(), 1, "the starting unit list's dozer");
            let dozer = dozers[0];
            assert_eq!(list.objects[dozer].team, team);
            assert_eq!(
                ctx.teams.prototypes[ctx.teams.teams[list.objects[dozer].team].prototype].owner,
                player
            );
            // `findPositionAround` between 0.7 and 1.3 bounding sphere radii
            // of the command center around the rally waypoint.
            let radius = geometry_radius(&list.objects[con_yard].geometry);
            let away = distance(list.objects[dozer].position, [700.0, 500.0, 0.0]);
            assert!(
                (radius * 0.7 - 0.01..=radius * 1.3 + 0.01).contains(&away),
                "the dozer is {away} from the rally point"
            );

            // The values came from the retail player template block.
            let made = &ctx.player_templates.templates[template];
            assert_eq!(made.starting_building, b"AmericaCommandCenter");
            assert_eq!(made.starting_units[0], b"AmericaVehicleDozer");
            assert!(made.starting_units[1..].iter().all(Vec::is_empty));
        },
    );
}

#[test]
fn a_missing_start_waypoint_places_nothing() {
    let waypoints = [waypoint(1, "Player_2_Rally", [700.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini("AmericaCommandCenter")),
        &waypoints,
        |list, ctx, player, template| {
            let before = list.objects.len();
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            assert_eq!(
                place_network_buildings_for_player(list, ctx, &waypoints, slot).unwrap(),
                None
            );
            assert_eq!(list.objects.len(), before);
        },
    );
}

#[test]
fn a_missing_starting_building_template_places_nothing() {
    let waypoints = [
        waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0]),
        waypoint(2, "Player_2_Rally", [700.0, 500.0, 0.0]),
    ];
    with_game(
        load_ini(&ini("MissingStartingBuilding")),
        &waypoints,
        |list, ctx, player, template| {
            let before = list.objects.len();
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            assert_eq!(
                place_network_buildings_for_player(list, ctx, &waypoints, slot).unwrap(),
                None
            );
            assert_eq!(list.objects.len(), before);
        },
    );
}

#[test]
fn without_a_rally_waypoint_the_units_use_the_command_center() {
    let waypoints = [waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0])];
    with_game(
        load_ini(&ini("AmericaCommandCenter")),
        &waypoints,
        |list, ctx, player, template| {
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            let before = list.objects.len();
            let con_yard = place_network_buildings_for_player(list, ctx, &waypoints, slot)
                .unwrap()
                .expect("a starting command center without a rally point");
            assert_eq!(list.objects.len(), before + 2);
            assert_eq!(list.objects[con_yard].position, [500.0, 500.0, 0.0]);
            // `pos.y -= boundingSphereRadius / 2` from the command center.
            let radius = geometry_radius(&list.objects[con_yard].geometry);
            let center = [500.0, 500.0 - radius / 2.0, 0.0];
            let dozer_template = ctx.things.find_index(b"AmericaVehicleDozer").unwrap();
            let dozers = live_of_template(list, dozer_template);
            assert_eq!(dozers.len(), 1);
            let away = distance(list.objects[dozers[0]].position, center);
            assert!(
                (radius * 0.7 - 0.01..=radius * 1.3 + 0.01).contains(&away),
                "the dozer is {away} from the command center's offset"
            );
        },
    );
}

/// A starting building that is not `IMMOBILE` has an AI update, so
/// `placeObjectAtPosition`'s `adjustDestination` moves it and mutates the
/// caller's `pos`; the no-rally unit search must start from that adjusted
/// position (`reference/ea-GameLogic.cpp:499,537,583-590`).
#[test]
fn a_mobile_starting_building_moves_the_unit_search_center() {
    let mobile_ini = format!(
        "{}\
Locomotor Wheels
  MinSpeed = 0
  Surfaces = GROUND
  Speed = 30
  MinTurnSpeed = 0
  TurnRate = 360
  Acceleration = 100
  Braking = 100
  Appearance = FOUR_WHEELS
End
Object MobileCommandCenter
  KindOf = STRUCTURE COMMANDCENTER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 200
    InitialHealth = 200
  End
  Behavior = AIUpdateInterface ModuleTag_AI
  End
  Locomotor = SET_NORMAL Wheels
  Geometry = BOX
  GeometryMajorRadius = 10
  GeometryMinorRadius = 10
  GeometryHeight = 10
  PlacementViewAngle = 90
End
",
        ini("MobileCommandCenter")
    );
    // `adjustDestination` clips this off-map start to cell 0 and moves the
    // object (and, in the original, the caller's reference) to the cell's
    // middle. The unadjusted position would put the no-rally search center
    // off the map, which `findPositionAround` would return unchanged.
    let waypoints = [waypoint(1, "Player_2_Start", [-100.0, 550.0, 0.0])];
    with_game(
        load_ini(&mobile_ini),
        &waypoints,
        |list, ctx, player, template| {
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            let before = list.objects.len();
            let con_yard = place_network_buildings_for_player(list, ctx, &waypoints, slot)
                .unwrap()
                .expect("a mobile starting command center");
            assert_eq!(list.objects.len(), before + 2);
            // The object itself moved to the clipped cell's middle.
            assert!(
                list.objects[con_yard].position[0] > 0.0,
                "the command center should have been adjusted on map, at {:?}",
                list.objects[con_yard].position
            );
            let radius = geometry_radius(&list.objects[con_yard].geometry);
            let adjusted = list.objects[con_yard].position;
            let center = [adjusted[0], adjusted[1] - radius / 2.0, adjusted[2]];
            let dozer_template = ctx.things.find_index(b"AmericaVehicleDozer").unwrap();
            let dozers = live_of_template(list, dozer_template);
            assert_eq!(dozers.len(), 1);
            let dozer = list.objects[dozers[0]].position;
            assert!(
                dozer[0] >= 0.0 && dozer[1] >= 0.0,
                "a starting unit must not use the unadjusted off-map position, got {dozer:?}"
            );
            let away = distance(dozer, center);
            assert!(
                (radius * 0.7 - 0.01..=radius * 1.3 + 0.01).contains(&away),
                "the dozer is {away} from the adjusted command center's offset"
            );
        },
    );
}

/// A rally point within one ring of the map edge makes the first
/// `findPositionAround` candidates fall off the map. Retail's `tryPosition`
/// rejects them through the missing pathfinder cell
/// (`reference/ea-PartitionManager.cpp:3752-3757`); only the search center
/// itself gets `findPositionAround`'s off-map shortcut
/// (`reference/ea-PartitionManager.cpp:3898-3902`).
#[test]
fn an_edge_rally_rejects_off_map_starting_unit_candidates() {
    let waypoints = [
        waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0]),
        waypoint(2, "Player_2_Rally", [1.0, 550.0, 0.0]),
    ];
    with_game(
        load_ini(&ini("AmericaCommandCenter")),
        &waypoints,
        |list, ctx, player, template| {
            let slot = NetworkStartSlot {
                slot: 1,
                start_pos: 1,
                player,
                template,
            };
            let before = list.objects.len();
            let con_yard = place_network_buildings_for_player(list, ctx, &waypoints, slot)
                .unwrap()
                .expect("the starting command center");
            assert_eq!(list.objects.len(), before + 2);
            let radius = geometry_radius(&list.objects[con_yard].geometry);
            let dozer_template = ctx.things.find_index(b"AmericaVehicleDozer").unwrap();
            let dozers = live_of_template(list, dozer_template);
            assert_eq!(dozers.len(), 1);
            let dozer = list.objects[dozers[0]].position;
            assert!(
                dozer[0] >= 0.0 && dozer[1] >= 0.0,
                "an off-map ring candidate must be skipped, got {dozer:?}"
            );
            let away = distance(dozer, [1.0, 550.0, 0.0]);
            assert!(
                (radius * 0.7 - 0.01..=radius * 1.3 + 0.01).contains(&away),
                "the dozer is {away} from the edge rally point"
            );
        },
    );
}

#[test]
fn a_real_installation_starts_the_america_slot() -> std::io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let base = base.as_deref().map(Path::new);
    let mut fs = FileSystem::open(Path::new(&game), base)?;

    // The engine's startup INIs, exactly as the headless gate loads them.
    let mut data = GameData::default();
    for name in engine_ini_crc(&mut fs)?.files {
        if name.eq_ignore_ascii_case(b"Data\\INI\\Default\\Upgrade.ini") {
            data.init_upgrade_center();
        }
        let mut bytes = Vec::new();
        fs.copy(&name, &mut bytes)?;
        data.load_ini(&bytes, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(&name)));
    }
    for name in [
        &b"Data\\INI\\Default\\CommandButton.ini"[..],
        b"Data\\INI\\CommandButton.ini",
        b"Data\\INI\\CommandSet.ini",
    ] {
        let mut bytes = Vec::new();
        if fs.copy(name, &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("{}: {e:?}", String::from_utf8_lossy(name)));
        }
    }

    let waypoints = [
        waypoint(1, "Player_2_Start", [500.0, 500.0, 0.0]),
        waypoint(2, "Player_2_Rally", [700.0, 500.0, 0.0]),
    ];
    with_game(data, &waypoints, |list, ctx, player, template| {
        let team = ctx.players.players[player]
            .default_team
            .expect("the slot's default team");
        let slot = NetworkStartSlot {
            slot: 1,
            start_pos: 1,
            player,
            template,
        };
        let before = list.objects.len();
        let con_yard = place_network_buildings_for_player(list, ctx, &waypoints, slot)
            .unwrap()
            .expect("the retail America starting command center");
        assert_eq!(list.objects.len(), before + 2);
        assert!(list.is_live(con_yard));

        // The retail player template's own starting names.
        let made = &ctx.player_templates.templates[template];
        assert_eq!(made.starting_building, b"AmericaCommandCenter");
        assert_eq!(made.starting_units[0], b"AmericaVehicleDozer");
        let center_template = ctx.things.find_index(b"AmericaCommandCenter").unwrap();
        let dozer_template = ctx.things.find_index(b"AmericaVehicleDozer").unwrap();
        assert_eq!(list.objects[con_yard].template, center_template);
        let dozers = live_of_template(list, dozer_template);
        assert_eq!(dozers.len(), 1, "the template's dozer is live");
        for object in [con_yard, dozers[0]] {
            assert_eq!(list.objects[object].team, team);
            let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
            assert_eq!(owner, player);
        }
        let radius = geometry_radius(&list.objects[con_yard].geometry);
        let away = distance(list.objects[dozers[0]].position, [700.0, 500.0, 0.0]);
        // `placeObjectAtPosition` adjusts a unit's destination, which can
        // move it a cell from the spot `findPositionAround` found.
        let slack = PATHFIND_CELL_SIZE_F;
        assert!(
            (radius * 0.7 - slack..=radius * 1.3 + slack).contains(&away),
            "the dozer is {away} from the rally point, radius {radius}"
        );
    });
    Ok(())
}
