// A gate for a real headless skirmish: the stock-map load of
// `placement.rs`, the multiplayer/skirmish side preparation of
// `GameLogic::startNewGame` (`reference/ea-GameLogic.cpp:1300-1500`), the
// script engine's `newMap`, object placement, each occupied slot's starting
// network building and units, the initial partition update and
// `PlayerList::newMap`, then the first frames of `GameLogic::update`.
//
// `OXIDE_HOUR_HUMAN_FACTION` chooses the human slot's `playerFaction`;
// `OXIDE_HOUR_AI_FACTION` chooses the one computer slot's faction when
// `OXIDE_HOUR_AI_FACTIONS` is unset. Both default to `FactionAmerica`.
// `OXIDE_HOUR_AI_FACTIONS` is a comma-separated list: one computer slot per
// entry, after the human slot, each in its own free-for-all team. A map that
// does not save a skirmish side for a requested AI faction makes that slot
// human in retail (`Player::initFromDict`'s `forceHuman`), so the gate stops
// with that reason instead of asserting the slot is a computer. The first
// two slots keep their fixed start positions 0 and 1 (the existing gate);
// the extra slots have no fixed position and take the farthest free one,
// as `populateRandomStartPosition` does for a slot whose team has not been
// placed (`reference/ea-GameLogic.cpp:944-1039`,
// `:1319-1455`). `OXIDE_HOUR_MAP` and `OXIDE_HOUR_FRAMES` keep their
// meanings.
//
// The default run must advance all its frames without an `Unsupported` stop.
// If a later regression stops it, the first error and frame are reported
// before the remaining assertions. A map with no starting waypoint is a
// setup-only skip (`RunMode::SetupOnly`, for `skirmish_gate_maps.rs`); the
// full gate fails rather than passing without advancing a frame. A longer
// run exercises the ported
// `ParticleUplinkCannonUpdate` (`crates/logic/src/particle_uplink.rs`), so
// the 60,000-frame acceptance keeps the no-stop assertion and fails on a
// stop rather than accepting it.
//
// Every occupied computer slot is skirmish-marked and gets an
// `AISkirmishPlayer`; the human slot gets none, `AIData`'s
// `ForceSkirmishAI` stays false (`reference/ea-AI.cpp:927`), and the map's
// civilians keep their own types (`reference/ea-Player.cpp:768-787`). The
// exact list of skirmish AIs is asserted; it is deliberately not weakened.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
use oxide_hour_data::map_cache::MapMetaData;
use oxide_hour_data::GameData;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::{find_archives, FileSystem};
use oxide_hour_logic::ai_player::new_map as ai_new_map;
use oxide_hour_logic::art::{time_and_weather, ArtLibrary};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::game_logic::{
    add_replay_observer, place_map_objects, prepare_skirmish_game_sides, PlacementOptions,
};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::module::{AiStateId, ModuleState};
use oxide_hour_logic::network_start::{place_network_buildings_for_player, NetworkStartSlot};
use oxide_hour_logic::object::{NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use oxide_hour_logic::partition;
use oxide_hour_logic::pathfind;
use oxide_hour_logic::player::{
    has_any_buildings, has_any_units, AiKind, NewGameContext, PlayerList, PlayerType, Relationship,
    VICTORY_NOBUILDINGS,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::ScriptTemplateKeys;
use oxide_hour_map::terrain_logic::TerrainLogic;
use std::io;
use std::path::Path;

/// Run the whole gate, or stop after the map, sides and starting network are
/// set up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RunMode {
    Full,
    SetupOnly,
}

/// One player as the setup left it, for the map-generic checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlayerSummary {
    pub name: Vec<u8>,
    pub side: Vec<u8>,
    pub player_type: PlayerType,
    pub ai: Option<AiKind>,
    pub mp_start_index: i32,
    pub observer: bool,
}

/// The setup results a test can inspect without running frames.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SetupReport {
    pub map_name: String,
    pub human_faction: String,
    /// The first computer slot's faction, the only one for the default run.
    pub ai_faction: String,
    /// Every computer slot's faction, in slot order.
    pub ai_factions: Vec<String>,
    pub players: Vec<PlayerSummary>,
    pub observer: usize,
    pub player0: usize,
    /// The first computer slot (the occupied slot after the human).
    pub computer: usize,
    /// Every occupied computer slot, in slot order.
    pub computers: Vec<usize>,
    pub civilians: Vec<usize>,
    pub skirmish_ais: Vec<usize>,
    pub start_slots: Vec<NetworkStartSlot>,
    pub start_buildings: Vec<Option<usize>>,
    /// The index into `start_slots` whose occupied slot placed no starting
    /// building, if any.
    pub missing_start_slot: Option<usize>,
}

fn set_text(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
    dict: &mut Dict,
    name: &[u8],
    value: &[u8],
) {
    dict.set(
        keys.name_to_key(name),
        DictValue::AsciiString(value.to_vec()),
    );
}

/// `ThingTemplate::isKindOf`: a template's bit for a `KindOf` name.
fn template_is_kind_of(ctx: &NewObjectContext<'_>, template: usize, name: &str) -> bool {
    oxide_hour_data::thing::KIND_OF_NAMES
        .iter()
        .position(|&kind| kind == name)
        .is_some_and(|bit| ctx.things.templates[template].kind_of & (1 << bit) != 0)
}

/// `Object::getControllingPlayer`, through its team's prototype owner.
fn object_owned_by(
    ctx: &NewObjectContext<'_>,
    list: &ObjectList,
    object: usize,
    player: usize,
) -> bool {
    let team = &ctx.teams.teams[list.objects[object].team];
    ctx.teams.prototypes[team.prototype].owner == player
}

/// `AIStateMachine::isInAttackState` for the port's `Attack`, `Hunt` and
/// `AttackMoveTo` states: the current state, or the attack its machine is in,
/// is an attack.
fn ai_in_attack_state(ctx: &NewObjectContext<'_>, list: &ObjectList, player: usize) -> bool {
    (0..list.objects.len()).any(|object| {
        if !list.is_live(object) || !object_owned_by(ctx, list, object, player) {
            return false;
        }
        let Some(module) = pathfind::ai_module(list, object) else {
            return false;
        };
        let ModuleState::Ai(ai) = &list.objects[object].modules[module].state else {
            return false;
        };
        match ai.machine.as_ref().map(|machine| &machine.state) {
            Some(AiStateId::Attack(_)) => true,
            Some(AiStateId::Hunt(state)) => state.attack.is_some(),
            Some(AiStateId::AttackMoveTo(state)) => state.attack.is_some(),
            _ => false,
        }
    })
}

/// Whether a build-list entry names a template of the given `KindOf`.
fn entry_is_kind_of(
    ctx: &NewObjectContext<'_>,
    entry: &oxide_hour_map::sides::BuildListInfo,
    name: &str,
) -> bool {
    ctx.things
        .find_index(&entry.template_name)
        .is_some_and(|template| template_is_kind_of(ctx, template, name))
}

/// The non-faction fields of one occupied slot's side dictionary.
struct SlotSpec<'a> {
    index: usize,
    start_pos: i32,
    name: &'a [u8],
    human: bool,
    enemy: &'a [u8],
    color: usize,
}

fn slot(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
    data: &GameData,
    faction: &[u8],
    spec: SlotSpec<'_>,
) -> io::Result<Dict> {
    let SlotSpec {
        index,
        start_pos,
        name,
        human,
        enemy,
        color,
    } = spec;
    let mut dict = Dict::default();
    set_text(keys, &mut dict, b"playerName", name);
    set_text(keys, &mut dict, b"playerFaction", faction);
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
        DictValue::Int(start_pos),
    );
    dict.set(
        keys.name_to_key(b"multiplayerIsLocal"),
        DictValue::Bool(human),
    );
    Ok(dict)
}

/// `populateRandomStartPosition`'s free-for-all placement
/// (`reference/ea-GameLogic.cpp:944-1039`): each slot without a fixed
/// position belongs to its own team, so its team has not been placed and it
/// takes the free start spot whose summed distance to the already taken
/// spots is greatest. The first candidate wins a tie, as the original's
/// strict `>` does. The first two occupied slots keep the harness's fixed
/// positions 0 and 1; only the extra slots reach the farthest-spot rule.
/// `meta` is the map cache entry the original reads for `numPlayers` and
/// `Player_<n>_Start` (`reference/ea-GameLogic.cpp:809-851`); a map with
/// fewer start positions than occupied slots is an error, not a panic.
fn assign_start_positions(
    map_name: &str,
    meta: &MapMetaData,
    fixed: &[Option<i32>],
) -> io::Result<Vec<i32>> {
    const MAX_SLOTS: usize = 8;
    const MISSING_WAYPOINT_DISTANCE: f32 = 1_000_000.0;
    let num_players = usize::try_from(meta.num_players).unwrap_or(0);
    if num_players == 0 || num_players > MAX_SLOTS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{map_name}: the map cache says {} start positions; the skirmish setup needs 1..={MAX_SLOTS}",
                meta.num_players
            ),
        ));
    }

    // `startSpotDistance`: missing waypoints count as far away.
    let mut distance = [[0.0f32; MAX_SLOTS]; MAX_SLOTS];
    for (i, row) in distance.iter_mut().enumerate() {
        for (j, distance) in row.iter_mut().enumerate() {
            if i == j || i >= num_players || j >= num_players {
                continue;
            }
            let first = format!("Player_{}_Start", i + 1);
            let second = format!("Player_{}_Start", j + 1);
            let first = meta.waypoints.get(first.as_bytes());
            let second = meta.waypoints.get(second.as_bytes());
            *distance = match (first, second) {
                (Some(first), Some(second)) => {
                    let dx = first.x - second.x;
                    let dy = first.y - second.y;
                    (dx * dx + dy * dy).sqrt()
                }
                _ => MISSING_WAYPOINT_DISTANCE,
            };
        }
    }

    let mut taken = [false; MAX_SLOTS];
    for (position, taken) in taken.iter_mut().enumerate() {
        *taken = position >= num_players;
    }
    let mut picked = false;
    for &fixed_position in fixed {
        let Some(position) = fixed_position.filter(|&position| {
            position >= 0 && usize::try_from(position).is_ok_and(|position| position < MAX_SLOTS)
        }) else {
            continue;
        };
        picked = true;
        taken[position as usize] = true;
    }

    let mut positions = Vec::with_capacity(fixed.len());
    for (slot, fixed_position) in fixed.iter().enumerate() {
        if let Some(position) = fixed_position {
            positions.push(*position);
            continue;
        }
        if !picked {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{map_name}: slot {slot} has no fixed start position and no earlier slot fixed one; the harness does not model the original's first random choice"
                ),
            ));
        }
        // Each extra slot is its own team, so this is the
        // "team None or team not yet placed" branch: pick the free
        // position farthest from every taken one.
        let mut farthest_distance = 0.0f32;
        let mut farthest_index = None;
        for position in 0..num_players {
            if taken[position] {
                continue;
            }
            let mut total = 0.0f32;
            for (other, taken) in taken.iter().enumerate().take(num_players) {
                if *taken && other != position {
                    total += distance[position][other];
                }
            }
            match farthest_index {
                None => {
                    farthest_distance = total;
                    farthest_index = Some(position);
                }
                Some(_) if total > farthest_distance => {
                    farthest_distance = total;
                    farthest_index = Some(position);
                }
                Some(_) => {}
            }
        }
        let Some(position) = farthest_index else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{map_name}: {} occupied slots but the map has only {num_players} start positions; slot {slot} has no free start position",
                    fixed.len()
                ),
            ));
        };
        taken[position] = true;
        positions.push(position as i32);
    }
    Ok(positions)
}

/// The archive entry of the stock map named by `requested` (the caller
/// passes `OXIDE_HOUR_MAP`), or the first `.map` whose archive name contains
/// `Tournament Desert`.
fn find_map(
    game: &Path,
    base: Option<&Path>,
    requested: Option<&str>,
) -> io::Result<(String, Vec<u8>)> {
    let wanted = requested.unwrap_or("Tournament Desert");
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
        message.push_str(&format!(" (OXIDE_HOUR_MAP={wanted})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

/// Run the stock skirmish setup for `requested_map` (or `OXIDE_HOUR_MAP`).
/// `None` means the installation is absent, so the caller should skip.
pub fn run_skirmish(requested_map: Option<&str>, mode: RunMode) -> io::Result<Option<SetupReport>> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(None);
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let base = base.as_deref().map(Path::new);
    let mut fs = FileSystem::open(Path::new(&game), base)?;

    let human_faction = oxide_hour_core::env::var("OXIDE_HOUR_HUMAN_FACTION")
        .unwrap_or_else(|_| "FactionAmerica".to_string());
    // `OXIDE_HOUR_AI_FACTIONS` is the multi-slot override. Without it the
    // gate keeps its one `OXIDE_HOUR_AI_FACTION` computer slot, so the
    // default run's slots, teams and output stay exactly as before.
    let ai_factions: Vec<String> = match oxide_hour_core::env::var("OXIDE_HOUR_AI_FACTIONS") {
        Ok(list) => {
            let mut factions = Vec::new();
            for faction in list.split(',') {
                let faction = faction.trim();
                if faction.is_empty() {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "OXIDE_HOUR_AI_FACTIONS has an empty faction; expected a comma list such as FactionChina,FactionGLA",
                    ));
                }
                factions.push(faction.to_string());
            }
            if factions.len() + 1 > 8 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!(
                        "OXIDE_HOUR_AI_FACTIONS names {} computer slots; a skirmish has at most 8 slots, so at most 7 after the human",
                        factions.len()
                    ),
                ));
            }
            factions
        }
        Err(_) => {
            vec![oxide_hour_core::env::var("OXIDE_HOUR_AI_FACTION")
                .unwrap_or_else(|_| "FactionAmerica".to_string())]
        }
    };
    let ai_faction = ai_factions[0].clone();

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
    // The original's `TheMapCache` is what `populateRandomStartPosition`
    // reads for `numPlayers` and `Player_<n>_Start`
    // (`reference/ea-GameLogic.cpp:809-851`). Only the multi-slot path needs
    // it; the default two slots keep their fixed positions and never parse
    // this file.
    if ai_factions.len() > 1 {
        let mut map_cache = Vec::new();
        if fs.copy(b"Maps\\MapCache.ini", &mut map_cache)?.is_some() {
            data.load_ini(&map_cache, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("Maps\\MapCache.ini: {e:?}"));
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

    let requested_map = match requested_map {
        Some(map) => Some(map.to_string()),
        None => oxide_hour_core::env::var("OXIDE_HOUR_MAP").ok(),
    };
    let (archive_name, bytes) = find_map(Path::new(&game), base, requested_map.as_deref())?;
    let map_name = archive_name.replace("\\\\", "\\");

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes)
        .unwrap_or_else(|e| panic!("{map_name}: {e}"));
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    // `startNewGame` builds one side for each occupied slot before the map
    // load: `player0` is the human and each `OXIDE_HOUR_AI_FACTIONS` entry
    // is another computer. Every slot is its own team and enemy of every
    // other occupied slot, so the enemies string names all the others in
    // slot order (`reference/ea-GameLogic.cpp:1319-1455`). The first two
    // slots keep the gate's fixed start positions 0 and 1; the extra slots
    // have no fixed position and `populateRandomStartPosition` gives them
    // the farthest free spot. A map with too few start positions is an
    // error, not a panic.
    let occupied_slots = 1 + ai_factions.len();
    let fixed_start_positions: Vec<Option<i32>> = (0..occupied_slots)
        .map(|index| (index < 2).then_some(index as i32))
        .collect();
    let start_positions = if occupied_slots == 2 {
        vec![0, 1]
    } else {
        let key = map_name.to_ascii_lowercase();
        let meta = data.map_cache.get(key.as_bytes()).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{map_name}: the map cache has no entry, so the extra skirmish slots have no start positions"
                ),
            )
        })?;
        assign_start_positions(&map_name, meta, &fixed_start_positions)?
    };
    let slot_names: Vec<Vec<u8>> = (0..occupied_slots)
        .map(|index| format!("player{index}").into_bytes())
        .collect();
    let slot_enemies: Vec<Vec<u8>> = (0..occupied_slots)
        .map(|index| {
            let mut enemies = Vec::new();
            for (other, name) in slot_names.iter().enumerate() {
                if other == index {
                    continue;
                }
                if !enemies.is_empty() {
                    enemies.push(b' ');
                }
                enemies.extend_from_slice(name);
            }
            enemies
        })
        .collect();
    let slots: Vec<Dict> = (0..occupied_slots)
        .map(|index| {
            let faction = if index == 0 {
                human_faction.as_bytes()
            } else {
                ai_factions[index - 1].as_bytes()
            };
            slot(
                &mut map.name_keys,
                &data,
                faction,
                SlotSpec {
                    index,
                    start_pos: start_positions[index],
                    name: &slot_names[index],
                    human: index == 0,
                    enemy: &slot_enemies[index],
                    color: index,
                },
            )
        })
        .collect::<io::Result<_>>()?;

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
    // Retail sets each side's current player from the player list
    // (`reference/ea-ScriptEngine.cpp:5578-5595`); the port's player list
    // starts with neutral and skips the neutral side, so the side's
    // `playerName` is resolved instead of using the side index.
    let mut random = Random::new(0);
    let scripts = oxide_hour_logic::script_engine::new_map_for_players(
        &teams,
        &mut map.name_keys,
        &mut random,
        &map.sides,
        &players,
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
    // `startNewGame` names each occupied slot `player%d` by its slot index
    // (`reference/ea-GameLogic.cpp:1335-1348`). Resolve the first computer
    // slot by that name, not by `multiplayerStartIndex`: the map's own
    // saved sides keep whatever start index they were authored with, and
    // retail's `initFromDict` fallback can make the requested AI slot
    // human when the map has no
    // saved skirmish side with its player template's side
    // (`reference/ea-Player.cpp:822-844`). Such a slot has no skirmish AI,
    // so a gate run that asks for it cannot continue as a computer slot.
    let computer_key = map.name_keys.name_to_key(b"player1");
    let computer = players
        .find_player_with_name_key(computer_key)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no player1"))?;
    assert_eq!(
        players.players[player0].mp_start_index, 0,
        "player0 must keep the human start position"
    );
    if players.players[computer].player_type != PlayerType::Computer {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{map_name}: player1's requested AI faction {} has no saved skirmish side on this map, so retail's Player::initFromDict makes the slot human (reference/ea-Player.cpp:822-844); choose a faction the map defines",
                ai_faction
            ),
        ));
    }
    // Resolve every occupied slot by the `player<n>` name key
    // `startNewGame` gave it, not by the map's saved civilian sides. A
    // skirmish computer keeps its unqualified key even when its
    // `m_playerName` becomes qualified (`reference/ea-Player.cpp:892-998`).
    let mut occupied_players = Vec::with_capacity(occupied_slots);
    occupied_players.push(player0);
    for (index, &start_pos) in start_positions.iter().enumerate().skip(1) {
        let key = map
            .name_keys
            .name_to_key(format!("player{index}").as_bytes());
        let player = players.find_player_with_name_key(key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, format!("no player{index}"))
        })?;
        assert_eq!(
            players.players[player].mp_start_index, start_pos,
            "player{index} must keep the start position the skirmish setup assigned"
        );
        if players.players[player].player_type != PlayerType::Computer {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{map_name}: player{index}'s requested AI faction {} has no saved skirmish side on this map, so retail's Player::initFromDict makes the slot human (reference/ea-Player.cpp:822-844); choose a faction the map defines",
                    ai_factions[index - 1]
                ),
            ));
        }
        assert_eq!(
            players.players[player].ai.as_ref().map(|ai| ai.kind),
            Some(AiKind::Skirmish),
            "player{index} must use AISkirmishPlayer"
        );
        occupied_players.push(player);
    }
    assert_eq!(
        occupied_players[1], computer,
        "the first computer slot must be the start-index-1 player"
    );
    let computers = occupied_players[1..].to_vec();
    // Every occupied slot is its own team, so each one lists every other
    // occupied slot as an enemy: the free-for-all relationships
    // `startNewGame` builds from the slots' team numbers
    // (`reference/ea-GameLogic.cpp:1356-1392`).
    for &left in &occupied_players {
        for &right in &occupied_players {
            if left == right {
                continue;
            }
            assert_eq!(
                players.players[left].relations.get(&right),
                Some(&Relationship::Enemies),
                "occupied players {left} and {right} must be mutual enemies in a free-for-all"
            );
        }
    }
    // Retail gives an `AISkirmishPlayer` only to occupied computer slots:
    // every occupied slot is skirmish-marked, but the human gets no AI, the
    // map's own civilian side is a computer without the mark, and `AIData`'s
    // `ForceSkirmishAI` stays false (`reference/ea-AI.cpp:927`,
    // `reference/ea-Player.cpp:889-895`, slot marking at
    // `reference/ea-GameLogic.cpp:1427`).
    let skirmish_ais: Vec<_> = (0..players.player_count)
        .filter(|&p| {
            players.players[p]
                .ai
                .as_ref()
                .is_some_and(|ai| ai.kind == AiKind::Skirmish)
        })
        .collect();
    // The map's civilian sides carry no skirmish mark, so retail leaves
    // them campaign computers, or human when the map makes a civilian side
    // human (`reference/ea-Player.cpp:768-787`, `reference/ea-AI.cpp:927`).
    // A map may have more than one civilian side.
    let civilians: Vec<_> = (0..players.player_count)
        .filter(|&p| players.players[p].side == b"Civilian")
        .collect();
    for &civilian in &civilians {
        let player = &players.players[civilian];
        assert_ne!(
            player.ai.as_ref().map(|ai| ai.kind),
            Some(AiKind::Skirmish),
            "the map's civilian {} must not use AISkirmishPlayer",
            String::from_utf8_lossy(&player.name)
        );
        match player.player_type {
            PlayerType::Human => assert!(
                player.ai.is_none(),
                "the map's human civilian {} must have no AI",
                String::from_utf8_lossy(&player.name)
            ),
            PlayerType::Computer => assert_eq!(
                player.ai.as_ref().map(|ai| ai.kind),
                Some(AiKind::Campaign),
                "the map's civilian computer {} must stay campaign",
                String::from_utf8_lossy(&player.name)
            ),
        }
    }
    assert_eq!(
        players.players[computer].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Skirmish)
    );
    let computer_template = players.players[computer].template.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "the computer slot has no player template",
        )
    })?;
    let computer_side = data.player_templates.templates[computer_template]
        .side
        .clone();
    assert_eq!(
        players.players[computer].side, computer_side,
        "the computer's side must come from its player template"
    );
    let mut report = SetupReport {
        map_name: map_name.clone(),
        human_faction: human_faction.clone(),
        ai_faction: ai_faction.clone(),
        ai_factions: ai_factions.clone(),
        players: (0..players.player_count)
            .map(|p| PlayerSummary {
                name: players.players[p].name.clone(),
                side: players.players[p].side.clone(),
                player_type: players.players[p].player_type,
                ai: players.players[p].ai.as_ref().map(|ai| ai.kind),
                mp_start_index: players.players[p].mp_start_index,
                observer: players.players[p].observer,
            })
            .collect(),
        observer,
        player0,
        computer,
        computers: computers.clone(),
        civilians: civilians.clone(),
        skirmish_ais: skirmish_ais.clone(),
        start_slots: Vec::new(),
        start_buildings: Vec::new(),
        missing_start_slot: None,
    };
    eprintln!(
        "assembly: {} players, observer {observer}, human {player0}, skirmish AI {computer} ({}); factions human {}, AI {}; skirmish AIs {skirmish_ais:?}; civilians {civilians:?}",
        players.player_count,
        String::from_utf8_lossy(&players.players[computer].name),
        String::from_utf8_lossy(human_faction.as_bytes()),
        String::from_utf8_lossy(ai_faction.as_bytes()),
    );
    if ai_factions.len() > 1 {
        eprintln!(
            "free-for-all computer slots: {computers:?} factions {ai_factions:?} start positions {:?}",
            &start_positions[1..]
        );
    }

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

    // `GameLogic::startNewGame` places every occupied slot's starting
    // network building and units after the map's objects and before the
    // initial partition update and `PlayerList::newMap`
    // (`reference/ea-GameLogic.cpp:1935-2002`, `:2084`, `:2095`). The slot
    // values are the ones `Player::initFromDict` staged: the multiplayer
    // start index and the player template.
    let start_slots: Vec<NetworkStartSlot> = occupied_players
        .iter()
        .enumerate()
        .map(|(slot, &player)| {
            NetworkStartSlot::from_player(&ctx, slot, player).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("slot {slot} (player {player}) has no player template"),
                )
            })
        })
        .collect::<io::Result<_>>()?;
    let mut start_buildings = Vec::new();
    for &slot in &start_slots {
        start_buildings.push(place_network_buildings_for_player(
            &mut list,
            &mut ctx,
            &logic.waypoints,
            slot,
        )?);
    }
    report.start_slots = start_slots.clone();
    report.start_buildings = start_buildings.clone();
    // A stock map may lack the waypoint an occupied slot's template names
    // (Hovercraft has no `Player_1_Start`). Retail returns without placing
    // that slot's building and continues, so the setup-only runs report the
    // skip. The full gate cannot: it exists to advance frames, and returning
    // early here would let a regression in the default map's own start pass
    // without running one (`reference/ea-GameLogic.cpp:548-566`,
    // `:1935-2002`).
    if let Some(index) = start_buildings.iter().position(Option::is_none) {
        report.missing_start_slot = Some(index);
        eprintln!(
            "map {}: slot {} (player {}) placed no starting building",
            map_name, start_slots[index].slot, start_slots[index].player
        );
        if mode == RunMode::Full {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "{map_name}: slot {} (player {}) placed no starting building; the full gate needs every occupied slot to start",
                    start_slots[index].slot, start_slots[index].player
                ),
            ));
        }
        return Ok(Some(report));
    }
    if mode == RunMode::SetupOnly {
        return Ok(Some(report));
    }
    for (index, building) in start_buildings.iter().enumerate() {
        let building = building.unwrap_or_else(|| {
            panic!(
                "slot {} (player {}) placed no starting building",
                start_slots[index].slot, start_slots[index].player
            )
        });
        assert!(
            list.is_live(building),
            "slot {index}'s starting building is not live"
        );
        assert!(
            template_is_kind_of(&ctx, list.objects[building].template, "COMMANDCENTER"),
            "slot {index}'s starting building is not a command center"
        );
        assert!(
            object_owned_by(&ctx, &list, building, start_slots[index].player),
            "slot {index}'s starting building belongs to another player"
        );
    }
    let computer_dozer = (0..list.objects.len()).find(|&object| {
        list.is_live(object)
            && object_owned_by(&ctx, &list, object, computer)
            && template_is_kind_of(&ctx, list.objects[object].template, "DOZER")
    });
    assert!(
        computer_dozer.is_some(),
        "the computer got no starting dozer from its player template"
    );
    eprintln!(
        "starting network: {} occupied slots, computer building {:?}, dozer {computer_dozer:?}",
        start_buildings.len(),
        start_buildings[1]
    );

    let human_start_building = start_buildings[0].expect("the human placed a starting building");
    let mut stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_new_map(&mut list, &mut ctx))
        .err()
        .map(|e| (ctx.frame, e));
    let mut live_after_new_map: Vec<(u32, u32)> = Vec::new();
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
            // `AISkirmishPlayer::newMap` builds every initially-built entry
            // (`reference/ea-AISkirmishPlayer.cpp:1075-1106`). The occupied
            // computer's side list holds one command-center entry;
            // `adjustBuildList` marks it initially built after using the
            // placed starting command center as the base anchor.
            let initially_built_command_centers: Vec<_> = build_list
                .iter()
                .filter(|entry| {
                    entry.is_initially_built && entry_is_kind_of(&ctx, entry, "COMMANDCENTER")
                })
                .collect();
            assert_eq!(
                initially_built_command_centers.len(),
                1,
                "the skirmish AI must start with exactly one initially-built command center entry"
            );
            let command_center = initially_built_command_centers[0];
            let object = list.find(command_center.object_id).unwrap_or_else(|| {
                panic!(
                    "the initially-built command center entry has no object (id {})",
                    command_center.object_id
                )
            });
            assert!(
                list.is_live(object),
                "the initially-built command center's object is not live"
            );
            assert!(
                template_is_kind_of(&ctx, list.objects[object].template, "COMMANDCENTER"),
                "the initially-built entry did not build a command center"
            );
            assert!(
                object_owned_by(&ctx, &list, object, computer),
                "the initially-built command center belongs to another player"
            );
            let dozer = (0..list.objects.len()).find(|&object| {
                list.is_live(object)
                    && object_owned_by(&ctx, &list, object, computer)
                    && template_is_kind_of(&ctx, list.objects[object].template, "DOZER")
            });
            assert!(
                dozer.is_some(),
                "the computer has no live dozer after `newMap`"
            );
            // `adjustBuildList` destroys the AI's placed start command
            // center before `newMap` builds the list's initially-built one,
            // and it only searches objects owned by its own player
            // (`reference/ea-AISkirmishPlayer.cpp:965-990`). The human's
            // start building must survive that search. `destroyObject` only
            // marks the status and queues removal, which the next frame's
            // destroy pass does (`reference/ea-GameLogic.cpp:3975-3988`),
            // so `is_live` alone cannot distinguish the two here.
            let computer_start =
                start_buildings[1].expect("the computer placed a starting building");
            assert!(
                list.objects[computer_start].status & OBJECT_STATUS_DESTROYED != 0,
                "the AI's network-start command center was not marked destroyed by adjustBuildList"
            );
            let human_start = start_buildings[0].expect("the human placed a starting building");
            assert!(
                list.is_live(human_start)
                    && list.objects[human_start].status & OBJECT_STATUS_DESTROYED == 0,
                "adjustBuildList destroyed the human's start command center"
            );
            let live_computer_command_centers: Vec<_> = (0..list.objects.len())
                .filter(|&other| {
                    list.is_live(other)
                        && list.objects[other].status & OBJECT_STATUS_DESTROYED == 0
                        && object_owned_by(&ctx, &list, other, computer)
                        && template_is_kind_of(&ctx, list.objects[other].template, "COMMANDCENTER")
                })
                .collect();
            assert_eq!(
                live_computer_command_centers,
                vec![object],
                "the computer must have only the initially-built command center live after newMap"
            );
            live_after_new_map = build_list
                .iter()
                .filter(|entry| {
                    list.find(entry.object_id).is_some_and(|object| {
                        list.is_live(object)
                            && list.objects[object].status & OBJECT_STATUS_DESTROYED == 0
                    })
                })
                .map(|entry| (entry.object_id, entry.object_timestamp))
                .collect();
            eprintln!(
                "after newMap: command center entry object {} is live as object {object}, dozer {dozer:?}",
                command_center.object_id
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

    let requested_frames: u32 = oxide_hour_core::env::var("OXIDE_HOUR_FRAMES")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(900);
    // `update_objects` keeps the frame when a script freezes time, so count
    // the calls and assert that every iteration advanced the frame. The
    // stock skirmish scripts do not freeze; otherwise a freeze could let a
    // short run satisfy the iteration count of a much longer request.
    let mut updates = 0;
    let mut launch_attack_frame: Option<u32> = None;
    let mut first_attack_frame: Option<u32> = None;
    let mut human_start_destroyed_frame: Option<u32> = None;
    if stop.is_none() {
        for _ in 0..requested_frames {
            updates += 1;
            if let Err(e) = update_objects(&mut list, &mut ctx) {
                stop = Some((ctx.frame, e));
                break;
            }
            // The scripted waves start from `_LAUNCH_ATTACK1`; the unit's own
            // `AI_ATTACK_OBJECT`, hunt or attack-move machine is the other
            // observable sign that the AI's attack is under way. Both are
            // recorded at the frame the update advanced to, the same frame
            // the start building's destruction and the victory end frame are
            // reported against.
            if launch_attack_frame.is_none()
                && list
                    .scripts
                    .as_ref()
                    .and_then(|engine| engine.flag(b"_LAUNCH_ATTACK1"))
                    == Some(true)
            {
                launch_attack_frame = Some(ctx.frame);
            }
            if first_attack_frame.is_none() && ai_in_attack_state(&ctx, &list, computer) {
                first_attack_frame = Some(ctx.frame);
            }
            if human_start_destroyed_frame.is_none()
                && list.objects[human_start_building].status & OBJECT_STATUS_DESTROYED != 0
            {
                human_start_destroyed_frame = Some(ctx.frame);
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
    let build_list = &ctx.players.players[computer].build_list;
    let live_entries = build_list
        .iter()
        .filter(|entry| {
            list.find(entry.object_id)
                .is_some_and(|object| list.is_live(object))
        })
        .count();
    let non_command_center_live = build_list
        .iter()
        .filter(|entry| {
            !entry_is_kind_of(&ctx, entry, "COMMANDCENTER")
                && list
                    .find(entry.object_id)
                    .is_some_and(|object| list.is_live(object))
        })
        .count();
    // Build-list entries made after `newMap`: an entry that was not live
    // there and is a non-command-center now. Live units do not count for
    // this, so it records a finished build-list object.
    let newly_live_non_command_center = build_list
        .iter()
        .filter(|entry| {
            !entry_is_kind_of(&ctx, entry, "COMMANDCENTER")
                && !live_after_new_map.contains(&(entry.object_id, entry.object_timestamp))
                && list
                    .find(entry.object_id)
                    .is_some_and(|object| list.is_live(object))
        })
        .count();
    eprintln!(
        "skirmish AI build list after the run: {live_entries}/{} entries have live objects, {non_command_center_live} of them non-command-center, {newly_live_non_command_center} built after newMap",
        build_list.len()
    );

    // The stock skirmish scripts now dispatch every action they use, so the
    // default run must advance all its frames. The first error was printed
    // above so a regression reports its frame and action before failing.
    if let Some((frame, error)) = &stop {
        assert_eq!(*frame, ctx.frame, "a stop must name the current frame");
        assert!(!error.to_string().is_empty(), "a stop must carry a message");
        panic!("the stock skirmish stopped at frame {frame}: {error}");
    }
    assert_eq!(updates, requested_frames, "the frame loop ended early");
    // The replaced AI start command center is removed by the first destroy
    // pass, so it cannot remain as a second command center in play.
    let computer_start = start_buildings[1].expect("the computer placed a starting building");
    if requested_frames > 0 {
        assert!(
            !list.is_live(computer_start),
            "the AI's replaced network-start command center was never removed"
        );
    }
    assert_eq!(
        ctx.frame, requested_frames,
        "the frame loop did not advance every requested frame"
    );
    // The 9,000-frame run of the retail start order builds well past the
    // initially-built command center. At that point the command center
    // alone is not enough: the skirmish scripts must have added and the
    // dozers must have finished at least one more build-list object.
    if requested_frames >= 9000 {
        assert!(
            live_entries > live_after_new_map.len(),
            "the skirmish AI made no build-list progress after newMap: {live_entries}/{} live entries, {} after newMap, after {requested_frames} frames",
            build_list.len(),
            live_after_new_map.len()
        );
        assert!(
            live_entries > 1,
            "the skirmish AI has only {live_entries}/{} live build-list entries after {requested_frames} frames",
            build_list.len()
        );
        assert!(
            non_command_center_live > 0,
            "the skirmish AI built no non-command-center build-list object after {requested_frames} frames"
        );
        assert!(
            newly_live_non_command_center > 0,
            "the skirmish AI finished no new non-command-center build-list object after newMap in {requested_frames} frames"
        );
    }
    // A run at least as long as the 30,000-frame gate must finish the
    // skirmish, not only build: the AI has live units and an active team, has
    // launched its scripted attack or entered an attack state, the human's
    // start command center is destroyed, and `VICTORY_NOBUILDINGS` has killed
    // the human player while the AI remains alive with a building. The frames
    // are printed rather than asserted: the pinned reference lacks
    // `VictoryConditions.cpp`, so there is no reference trace to pin them to.
    if requested_frames >= 30000 {
        let ai_units: Vec<_> = (0..list.objects.len())
            .filter(|&object| {
                list.is_live(object)
                    && object_owned_by(&ctx, &list, object, computer)
                    && !template_is_kind_of(&ctx, list.objects[object].template, "STRUCTURE")
                    && !template_is_kind_of(&ctx, list.objects[object].template, "PROJECTILE")
                    && !template_is_kind_of(&ctx, list.objects[object].template, "MINE")
            })
            .collect();
        assert!(
            has_any_units(&list, &ctx, computer) && !ai_units.is_empty(),
            "the skirmish AI has no live non-structure unit after {requested_frames} frames"
        );
        let ai_buildings: Vec<_> = (0..list.objects.len())
            .filter(|&object| {
                list.is_live(object)
                    && object_owned_by(&ctx, &list, object, computer)
                    && template_is_kind_of(&ctx, list.objects[object].template, "STRUCTURE")
            })
            .collect();
        assert!(
            has_any_buildings(&list, &ctx, computer) && !ai_buildings.is_empty(),
            "the skirmish AI owns no live building after {requested_frames} frames"
        );
        let active_ai_teams: Vec<_> = ctx.players.players[computer]
            .team_prototypes
            .iter()
            .flat_map(|&prototype| ctx.teams.prototypes[prototype].instances.iter().copied())
            .filter(|&team| {
                let team = &ctx.teams.teams[team];
                team.active && team.members.iter().any(|&member| list.is_live(member))
            })
            .collect();
        assert!(
            !active_ai_teams.is_empty(),
            "the skirmish AI has no active team instance with live members after {requested_frames} frames"
        );
        assert!(
            launch_attack_frame.is_some() || first_attack_frame.is_some(),
            "the skirmish AI neither launched _LAUNCH_ATTACK1 nor entered an Attack/Hunt/AttackMoveTo state in {requested_frames} frames"
        );
        assert!(
            list.objects[human_start_building].status & OBJECT_STATUS_DESTROYED != 0,
            "the human start command center was not destroyed in {requested_frames} frames"
        );
        assert!(
            ctx.players.players[player0].is_player_dead,
            "player0 did not die after losing its buildings"
        );
        assert!(
            ctx.players.is_defeated[player0],
            "player0 is not marked defeated after losing its buildings"
        );
        assert_eq!(
            ctx.players.players[player0].money, 0,
            "player0 kept money after being killed"
        );
        assert!(
            ctx.players.single_alliance_remaining,
            "victory never found a single alliance remaining"
        );
        assert!(
            (1..=requested_frames).contains(&ctx.players.end_frame),
            "victory end_frame {} is outside 1..={requested_frames}",
            ctx.players.end_frame
        );
        assert!(
            !ctx.players.players[computer].is_player_dead,
            "the skirmish AI died"
        );
        assert!(
            !ctx.players.is_defeated[computer],
            "the skirmish AI is marked defeated"
        );
        eprintln!(
            "skirmish outcome: AI {} units, {} buildings, {} active teams with live members ({} team prototypes); human dead {}, defeated {}, money {}; AI dead {}, defeated {}",
            ai_units.len(),
            ai_buildings.len(),
            active_ai_teams.len(),
            ctx.players.players[computer].team_prototypes.len(),
            ctx.players.players[player0].is_player_dead,
            ctx.players.is_defeated[player0],
            ctx.players.players[player0].money,
            ctx.players.players[computer].is_player_dead,
            ctx.players.is_defeated[computer],
        );
    }
    // Print what this run observed even below the 30,000-frame assertion
    // threshold, so the 12,000-frame check reports the same deterministic
    // attack, destruction and victory frames.
    if launch_attack_frame.is_some()
        || first_attack_frame.is_some()
        || human_start_destroyed_frame.is_some()
        || ctx.players.end_frame != 0
    {
        eprintln!(
            "skirmish outcome: _LAUNCH_ATTACK1 {launch_attack_frame:?}, first AI attack state {first_attack_frame:?}, human start command center destroyed {human_start_destroyed_frame:?}, end_frame {} (requested {requested_frames}, single alliance {})",
            ctx.players.end_frame, ctx.players.single_alliance_remaining
        );
    }
    // The real skirmish assembles and places the map. Every occupied
    // computer slot is marked and gets the skirmish AI; the human slot gets
    // none and the map's civilians keep their own types, as documented at
    // the top.
    assert_eq!(
        skirmish_ais.as_slice(),
        computers.as_slice(),
        "every occupied computer slot must use AISkirmishPlayer, in slot order; the human and the map's civilians must not"
    );
    Ok(Some(report))
}

#[test]
fn a_headless_skirmish_reports_its_first_stop() -> io::Result<()> {
    // `skirmish_gate_maps.rs` includes this file as a module to share the
    // setup; only the standalone target runs the full gate.
    if env!("CARGO_CRATE_NAME") != "skirmish_headless_gate" {
        return Ok(());
    }
    let Some(report) = run_skirmish(None, RunMode::Full)? else {
        return Ok(());
    };
    // The full gate must have run its setup, not taken the setup-only
    // missing-waypoint return.
    assert!(
        report.missing_start_slot.is_none(),
        "the full gate placed no starting building for slot {:?}",
        report.missing_start_slot
    );
    Ok(())
}
