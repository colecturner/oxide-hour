// `GarrisonContain::onObjectCreated`'s `InitialRoster`: each rider is made
// on the controlling player's default team before the container tests it,
// and a rider the container refuses stays in the world. The stock
// `CabooseFullOfTerrorists` names ten GLA terrorists in its roster.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::ai_player::new_map;
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::ModuleState;
use oxide_hour_logic::object::{new_object, NewObjectContext, ObjectList};
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::sides::{SidesInfo, SidesList};
use std::io;
use std::path::Path;

const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object TwoRiderBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
    InitialRoster = TestInfantry 2
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object OverflowingBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
    InitialRoster = TestInfantry 3
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object EmptyBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
    InitialRoster = TestInfantry 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object MissingTemplateBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
    InitialRoster = NoSuchInfantry 1
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object EmptyMissingTemplateBunker
  KindOf = STRUCTURE IMMOBILE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100
    InitialHealth = 100
  End
  Behavior = GarrisonContain ModuleTag_Contain
    ContainMax = 2
    AllowInsideKindOf = INFANTRY
    IsEnclosingContainer = Yes
    InitialRoster = NoSuchInfantry 0
  End
  Behavior = DestroyDie ModuleTag_Die
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 20
  GeometryHeight = 20
End
Object TestInfantry
  KindOf = INFANTRY SELECTABLE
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
";

fn localized_objects() -> GameData {
    let mut data = GameData::default();
    data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
        .unwrap();
    data
}

/// A flat map and the neutral plus one human player, whose validated side
/// has a singleton default team.
fn with_game<F>(mut data: GameData, f: F)
where
    F: for<'a> FnOnce(&mut ObjectList, &mut NewObjectContext<'a>, usize),
{
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut sides = SidesList::default();
    for (name, human) in [("", false), ("Human", true)] {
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
        .position(|p| p.player_type == PlayerType::Human)
        .expect("a human player");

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
    oxide_hour_logic::pathfind::new_map(&mut list, &ctx);
    new_map(&mut list, &mut ctx).unwrap();
    f(&mut list, &mut ctx, human);
}

fn template(ctx: &NewObjectContext<'_>, name: &[u8]) -> usize {
    ctx.things.find_index(name).expect("a template")
}

fn spawn(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    name: &[u8],
    team: usize,
) -> io::Result<usize> {
    new_object(list, ctx, template(ctx, name), Some(team), 0)
}

/// The objects a `GarrisonContain` holds, in `addToContain` order.
fn contained_riders(list: &ObjectList, building: usize) -> Vec<usize> {
    let module = list.objects[building]
        .modules
        .iter()
        .position(|m| matches!(m.state, ModuleState::Garrison(_)))
        .expect("a garrison module");
    let ModuleState::Garrison(state) = &list.objects[building].modules[module].state else {
        unreachable!("a garrison");
    };
    state.contain.contained.clone()
}

fn owner_of_team(ctx: &NewObjectContext<'_>, team: usize) -> usize {
    ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner
}

#[test]
fn a_full_initial_roster_is_made_and_contained_on_the_controlling_players_team() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");
        let infantry = template(ctx, b"TestInfantry");

        let building = spawn(list, ctx, b"TwoRiderBunker", team).unwrap();

        let riders = contained_riders(list, building);
        assert_eq!(riders.len(), 2);
        assert_eq!(list.objects.len(), 3);
        for &rider in &riders {
            assert_eq!(list.objects[rider].template, infantry);
            assert_eq!(list.objects[rider].contained_by, Some(building));
            assert_eq!(list.objects[rider].team, team);
            assert_eq!(owner_of_team(ctx, list.objects[rider].team), human);
            assert!(list.is_live(rider));
        }
        assert_eq!(list.objects[building].team, team);
        assert_eq!(owner_of_team(ctx, list.objects[building].team), human);
    });
}

#[test]
fn an_overflowing_initial_roster_leaves_the_refused_rider_in_the_world() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");
        let infantry = template(ctx, b"TestInfantry");

        // Three riders for a container of two: the original makes every
        // rider first and only crashes when the full container refuses one.
        let building = spawn(list, ctx, b"OverflowingBunker", team).unwrap();

        let riders = contained_riders(list, building);
        assert_eq!(riders.len(), 2);
        assert_eq!(list.objects.len(), 4);
        assert_eq!(riders, [building + 1, building + 2]);
        let refused = building + 3;
        assert_eq!(list.objects[refused].template, infantry);
        assert_eq!(list.objects[refused].contained_by, None);
        assert_eq!(list.objects[refused].team, team);
        assert!(list.is_live(refused));
    });
}

#[test]
fn a_zero_count_initial_roster_makes_nothing() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");

        let building = spawn(list, ctx, b"EmptyBunker", team).unwrap();

        assert_eq!(list.objects.len(), 1);
        assert_eq!(list.objects[building].team, team);
        assert!(contained_riders(list, building).is_empty());
    });
}

#[test]
fn a_nonempty_initial_roster_naming_no_template_is_bad_data() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");
        let infantry = template(ctx, b"TestInfantry");
        let before = list.objects.len();

        // The original resolves the roster template and hands it to
        // `newObject`, which throws rather than making an object for a
        // null template.
        let error = spawn(list, ctx, b"MissingTemplateBunker", team).unwrap_err();

        assert_eq!(error.kind(), io::ErrorKind::InvalidData);
        // No rider was made: only the failed garrison itself is left.
        assert_eq!(list.objects.len(), before + 1);
        assert!(!list
            .objects
            .iter()
            .skip(before)
            .any(|o| o.template == infantry));
    });
}

#[test]
fn a_zero_count_initial_roster_naming_no_template_makes_nothing() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");

        // The original still looks the template up, but never asks
        // `newObject` for a rider, so the missing name cannot throw.
        let building = spawn(list, ctx, b"EmptyMissingTemplateBunker", team).unwrap();

        assert_eq!(list.objects.len(), 1);
        assert_eq!(list.objects[building].team, team);
        assert!(contained_riders(list, building).is_empty());
    });
}

#[test]
fn a_controlling_player_without_a_default_team_makes_nothing() {
    with_game(localized_objects(), |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");
        // The original dereferences the default team; the port does not make
        // the roster when there is none, and must not panic.
        ctx.players.players[human].default_team = None;

        let building = spawn(list, ctx, b"TwoRiderBunker", team).unwrap();

        assert_eq!(list.objects.len(), 1);
        assert_eq!(list.objects[building].team, team);
        assert!(contained_riders(list, building).is_empty());
    });
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// `Data\INI\Object\civilianunit.ini`'s `CabooseFullOfTerrorists` carries
/// `ContainMax = 10` and `InitialRoster = GLAInfantryTerrorist 10`.
#[test]
fn a_stock_caboose_starts_with_its_ten_terrorists() -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new))?;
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

    let caboose = data
        .things
        .find_index(b"CabooseFullOfTerrorists")
        .expect("the stock caboose");
    let terrorist = data
        .things
        .find_index(b"GLAInfantryTerrorist")
        .expect("the stock GLA terrorist");

    with_game(data, |list, ctx, human| {
        let team = ctx.players.players[human]
            .default_team
            .expect("the controlling player's default team");
        let building = new_object(list, ctx, caboose, Some(team), 0)
            .expect("a stock caboose with its initial roster");

        let riders = contained_riders(list, building);
        assert_eq!(riders.len(), 10);
        assert_eq!(list.objects.len(), 11);
        for rider in riders {
            assert_eq!(list.objects[rider].template, terrorist);
            assert_eq!(list.objects[rider].contained_by, Some(building));
            assert_eq!(list.objects[rider].team, team);
            assert_eq!(owner_of_team(ctx, list.objects[rider].team), human);
        }
    });
    Ok(())
}
