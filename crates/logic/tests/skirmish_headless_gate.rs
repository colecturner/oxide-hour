// A diagnostic gate for a real headless skirmish: the stock-map load of
// `placement.rs`, the multiplayer/skirmish side preparation of
// `GameLogic::startNewGame` (`reference/ea-GameLogic.cpp:1300-1500`), the
// script engine's `newMap`, object placement and the first frames of
// `GameLogic::update` (`crates/logic/src/frame.rs:842-861`).
//
// This is not a parity assertion. It names the first part of a skirmish the
// port does not support yet, with the frame it stops at, so the next gap can
// be chosen from evidence instead of guessing.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::random::Random;
use iron_dunes_data::GameData;
use iron_dunes_formats::big::Archive;
use iron_dunes_formats::compression::read_chunk_file;
use iron_dunes_formats::ini::{engine_ini_crc, LoadType};
use iron_dunes_formats::vfs::{find_archives, FileSystem};
use iron_dunes_logic::ai_player::new_map as ai_new_map;
use iron_dunes_logic::art::{time_and_weather, ArtLibrary};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::game_logic::{
    add_replay_observer, place_map_objects, prepare_skirmish_game_sides, PlacementOptions,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::player::{
    AiKind, NewGameContext, PlayerList, PlayerType, VICTORY_NOBUILDINGS,
};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::logical::LogicalMap;
use iron_dunes_map::script::ScriptTemplateKeys;
use iron_dunes_map::terrain_logic::TerrainLogic;
use std::io;
use std::path::Path;

fn set_text(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    dict: &mut Dict,
    name: &[u8],
    value: &[u8],
) {
    dict.set(
        keys.name_to_key(name),
        DictValue::AsciiString(value.to_vec()),
    );
}

fn slot(
    keys: &mut iron_dunes_core::name_key::NameKeyGenerator,
    data: &GameData,
    index: usize,
    name: &[u8],
    human: bool,
    enemy: &[u8],
    color: usize,
) -> io::Result<Dict> {
    let mut dict = Dict::default();
    set_text(keys, &mut dict, b"playerName", name);
    set_text(keys, &mut dict, b"playerFaction", b"FactionAmerica");
    dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(human));
    // `startNewGame` marks every occupied slot of a skirmish game, not
    // only the computer's (`reference/ea-GameLogic.cpp:1418-1430`).
    dict.set(keys.name_to_key(b"playerIsSkirmish"), DictValue::Bool(true));
    dict.set(
        keys.name_to_key(b"playerDisplayName"),
        DictValue::UnicodeString(format!("Player {index}").encode_utf16().collect()),
    );
    set_text(keys, &mut dict, b"playerAllies", b"");
    set_text(keys, &mut dict, b"playerEnemies", enemy);
    let color = data.multiplayer.colors.get(color).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the multiplayer settings have no color {color}"),
        )
    })?;
    dict.set(
        keys.name_to_key(b"playerColor"),
        DictValue::Int(color.color as i32),
    );
    dict.set(
        keys.name_to_key(b"playerNightColor"),
        DictValue::Int(color.color_night as i32),
    );
    dict.set(
        keys.name_to_key(b"multiplayerStartIndex"),
        DictValue::Int(index as i32),
    );
    dict.set(
        keys.name_to_key(b"multiplayerIsLocal"),
        DictValue::Bool(human),
    );
    Ok(dict)
}

/// The archive entry of the stock map named by `IRON_DUNES_MAP`, or the
/// first `.map` whose archive name contains `Tournament Desert`.
fn find_map(game: &Path, base: Option<&Path>) -> io::Result<(String, Vec<u8>)> {
    let requested = std::env::var("IRON_DUNES_MAP").ok();
    let wanted = requested.as_deref().unwrap_or("Tournament Desert");
    let wanted = wanted.to_ascii_lowercase();
    let mut paths = find_archives(game)?;
    if let Some(base) = base {
        paths.extend(find_archives(base)?);
    }
    paths.sort();
    paths.dedup();
    for path in paths {
        let mut archive = Archive::open(std::fs::File::open(&path)?)?;
        for index in 0..archive.entries().len() {
            let name = archive.entries()[index].escaped_name();
            if !name.to_ascii_lowercase().ends_with(".map")
                || !name.to_ascii_lowercase().contains(&wanted)
            {
                continue;
            }
            let mut stored = Vec::new();
            archive.copy_stored(index, &mut stored)?;
            let Ok(bytes) = read_chunk_file(stored) else {
                continue;
            };
            return Ok((name, bytes));
        }
    }
    let mut message = format!("no stock map matching {wanted:?} in {}", game.display());
    if let Some(wanted) = requested {
        message.push_str(&format!(" (IRON_DUNES_MAP={wanted})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

#[test]
fn a_headless_skirmish_reports_its_first_stop() -> io::Result<()> {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL") else {
        eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL");
    let base = base.as_deref().map(Path::new);
    let mut fs = FileSystem::open(Path::new(&game), base)?;

    // The engine's startup INIs, exactly as `placement.rs` loads them.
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

    // `SidesList::prepareForMP_or_Skirmish` opens the standard skirmish
    // scripts before the slot loop; a missing file leaves the skirmish
    // teams cleared and no side for the computer to take.
    let mut standard_scripts = Vec::new();
    assert!(
        fs.copy(b"Data\\Scripts\\SkirmishScripts.scb", &mut standard_scripts)?
            .is_some(),
        "the installation has no Data\\Scripts\\SkirmishScripts.scb"
    );

    let (archive_name, bytes) = find_map(Path::new(&game), base)?;
    let map_name = archive_name.replace("\\\\", "\\");

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes)
        .unwrap_or_else(|e| panic!("{map_name}: {e}"));
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    // The occupied slots of a two-player skirmish: `player0` is the human,
    // `player1` the computer, both America (`reference/ea-GameLogic.cpp:
    // 1400-1480`). Their order is the slot order.
    let player0 = slot(
        &mut map.name_keys,
        &data,
        0,
        b"player0",
        true,
        b"player1",
        0,
    )?;
    let player1 = slot(
        &mut map.name_keys,
        &data,
        1,
        b"player1",
        false,
        b"player0",
        1,
    )?;
    let slots = [player0, player1];

    let mut force_skirmish_ai = data.ai_data.force_skirmish_ai;
    {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: None,
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        prepare_skirmish_game_sides(
            &mut map.sides,
            &slots,
            Some(&standard_scripts),
            &map.script_templates,
            &mut ctx,
        )?;
        force_skirmish_ai = ctx.force_skirmish_ai;
    }

    // Retail adds the observer after the occupied slots and before
    // `validateSides` (`reference/ea-GameLogic.cpp:1460-1485`).
    add_replay_observer(
        &mut map.sides,
        &mut map.name_keys,
        &mut data.player_templates,
        &data.multiplayer,
    )?;
    map.sides.validate_sides(&mut map.name_keys)?;

    let mut players = PlayerList::new(&mut map.name_keys);
    let mut teams = TeamFactory::default();
    {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: None,
            force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        players.new_game(&mut teams, &mut map.sides, &mut ctx)?;
    }
    // `startNewGame` caches the players and sets the multiplayer victory
    // conditions before terrain's `newMap`, object placement, the initial
    // partition update and `PlayerList::newMap`
    // (`reference/ea-GameLogic.cpp:1629-1630`, `:2084`, `:2095`).
    players.set_victory_conditions(VICTORY_NOBUILDINGS);

    // The client's height map, as `placement.rs` loads it, then the
    // terrain logic's and terrain's new-map setup.
    let height_map = WorldHeightMap::load(&bytes, 1)?;
    let mut weather = data.global_data.weather;
    if let Some(w) = map.world_info.as_ref().and_then(|w| w.weather) {
        weather = w as usize;
    }
    let mut time_of_day = data.global_data.time_of_day;
    if let Some(lighting) = &height_map.lighting {
        time_of_day = lighting.time_of_day as usize;
    }
    logic.new_map(&height_map);
    let art = std::cell::RefCell::new(ArtLibrary::new(move |name| {
        let mut out = Vec::new();
        Ok(fs.copy(name, &mut out)?.map(|_| out))
    }));
    art.borrow_mut().standard_public_bones = data.global_data.standard_public_bones.clone();
    art.borrow_mut().time_and_weather = time_and_weather(
        time_of_day,
        weather,
        data.global_data.force_models_to_follow_time_of_day,
        data.global_data.force_models_to_follow_weather,
    );
    let mut terrain = Terrain::new(
        &height_map,
        &map.polygon_triggers.triggers,
        logic.water_grid_enabled,
    );
    terrain.enable_water_grid(&data.global_data, map_name.as_bytes());
    terrain.load_bridges(&map.objects, &data.roads, &mut art.borrow_mut())?;
    terrain.terrain_types = Some(&data.terrain);
    terrain.waypoints = &logic.waypoints;

    // `ScriptEngine::newMap`, from the sides the skirmish preparation left.
    let mut random = Random::new(0);
    let side_scripts: Vec<_> = map
        .sides
        .sides
        .iter()
        .map(|side| side.scripts.as_ref())
        .collect();
    let scripts = iron_dunes_logic::script_engine::new_map(
        &teams,
        &mut map.name_keys,
        &mut random,
        &side_scripts,
    );

    let observer_key = map.name_keys.name_to_key(b"ReplayObserver");
    let observer = players
        .find_player_with_name_key(observer_key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no replay observer"))?;
    let player0_key = map.name_keys.name_to_key(b"player0");
    let player0 = players
        .find_player_with_name_key(player0_key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no player0"))?;
    assert!(
        players.players[observer].observer,
        "the ReplayObserver is not an observer"
    );
    assert_eq!(players.players[player0].player_type, PlayerType::Human);
    // The occupied computer slot is start index 1. The map's own civilian
    // side is also a computer, so find the slot by its start index rather
    // than taking the first skirmish AI in the list.
    let computer = (0..players.player_count)
        .find(|&p| players.players[p].mp_start_index == 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no computer slot"))?;
    assert_eq!(players.players[computer].player_type, PlayerType::Computer);
    // Retail makes only the occupied slot an `AISkirmishPlayer`: the map's
    // own civilian side is a computer but is not skirmish-marked, and
    // `AIData`'s `ForceSkirmishAI` stays false (`reference/ea-AI.cpp:927`,
    // `reference/ea-Player.cpp:889`, slot marking at
    // `reference/ea-GameLogic.cpp:1427`).
    let skirmish_ais: Vec<_> = (0..players.player_count)
        .filter(|&p| {
            players.players[p]
                .ai
                .as_ref()
                .is_some_and(|ai| ai.kind == AiKind::Skirmish)
        })
        .collect();
    assert_eq!(
        players.players[computer].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );
    assert_eq!(players.players[computer].side, b"America");
    eprintln!(
        "assembly: {} players, observer {observer}, human {player0}, skirmish AI {computer} ({}); skirmish AIs {skirmish_ais:?}",
        players.player_count,
        String::from_utf8_lossy(&players.players[computer].name)
    );

    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.partition.reveal_map_for_player_permanently(observer);
    list.scripts = Some(scripts);
    let options = PlacementOptions {
        use_trees: data.global_data.use_trees,
        force_fluff_to_prop: false,
    };
    let mut ctx = NewObjectContext {
        things: &data.things,
        locomotors: &data.locomotors,
        players: &mut players,
        teams: &mut teams,
        name_keys: &mut map.name_keys,
        random: &mut random,
        enable_repulsors: data.ai_data.enable_repulsors,
        frame: 0,
        base_regen_health_percent_per_second: data.global_data.base_regen_health_percent_per_second,
        force_idle_frames: data.ai_data.force_idle_frames_count,
        base_value_per_supply_box: data.global_data.base_value_per_supply_box,
        max_tunnel_capacity: data.global_data.max_tunnel_capacity,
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
        art: Some(&art),
    };

    let placements = place_map_objects(&mut map.objects, &mut list, &mut ctx, options)
        .unwrap_or_else(|e| panic!("{map_name}: placing the map's objects failed: {e}"));
    assert!(!placements.is_empty(), "the map placed no objects");
    assert!(!list.objects.is_empty(), "the object list is empty");
    eprintln!(
        "map {map_name}: {} placements, {} objects before the frames",
        placements.len(),
        list.objects.len()
    );

    let mut stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_new_map(&mut list, &mut ctx))
        .err()
        .map(|e| (ctx.frame, e));
    {
        let build_list = &ctx.players.players[computer].build_list;
        // A partition or `newMap` error can leave the AI build list
        // unadopted; report that stop instead of panicking on the list
        // before the diagnostic is printed.
        if stop.is_none() {
            assert!(
                !build_list.is_empty(),
                "the skirmish AI has an empty build list"
            );
        }
        eprintln!(
            "skirmish AI build list: {} entries (first {:?})",
            build_list.len(),
            build_list
                .first()
                .map(|entry| String::from_utf8_lossy(&entry.template_name))
        );
    }

    let requested_frames: u32 = std::env::var("IRON_DUNES_FRAMES")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(900);
    // `update_objects` keeps the frame when a script freezes time, so count
    // the calls rather than comparing the frame to the requested count.
    let mut updates = 0;
    if stop.is_none() {
        for _ in 0..requested_frames {
            updates += 1;
            if let Err(e) = update_objects(&mut list, &mut ctx) {
                stop = Some((ctx.frame, e));
                break;
            }
        }
    }
    let money: Vec<_> = (0..ctx.players.player_count)
        .map(|p| ctx.players.players[p].money)
        .collect();
    match &stop {
        Some((frame, error)) => eprintln!("first stop at frame {frame}: {error}"),
        None => {
            eprintln!("no stop");
            eprintln!("{} frames advanced", ctx.frame);
        }
    }
    eprintln!("player money after the run: {money:?}");

    // A diagnostic gate asserts the parts that genuinely work: the real
    // skirmish assembles and places the map. The first error is reported
    // before the exact skirmish-AI assertion so a helper divergence cannot
    // hide the frame it stops on.
    assert_eq!(
        skirmish_ais.as_slice(),
        &[computer],
        "only the occupied slot may use AISkirmishPlayer; the map's civilian computer must stay campaign"
    );
    if stop.is_none() {
        assert_eq!(updates, requested_frames, "the frame loop ended early");
    }
    if let Some((frame, error)) = &stop {
        assert_eq!(*frame, ctx.frame, "a stop must name the current frame");
        assert!(!error.to_string().is_empty(), "a stop must carry a message");
    }
    Ok(())
}
