// A gate for a real headless campaign mission: the stock-map load of
// `placement.rs`, the campaign side preparation of
// `GameLogic::startNewGame` (`reference/ea-GameLogic.cpp:1460-1498`) through
// `game_logic::start_campaign_game`, the terrain and art setup, the map's
// objects, the initial partition update and `PlayerList::newMap`, then the
// first frames of `GameLogic::update`.
//
// A General's Challenge map (`GC_`) uses retail's challenge path instead of
// the plain campaign branch: the challenge game info's only occupied slot is
// the human general (`reference/ea-GameLogic.cpp:1200-1206`,
// `ChallengeMenu.cpp:186-196`), so `isSkirmishOrSkirmishReplay` stays false
// and `prepareForMP_or_Skirmish` does not run. The map's authored opponent
// general sides stay as loaded; only `player0` is added before the observer.
// The script engine's challenge aliases (`ThePlayer`/`teamThePlayer`) and
// `apply_challenge_relationships` follow (`reference/ea-GameLogic.cpp:
// :1313-1498`, `:2097-2144`). `OXIDE_HOUR_CHALLENGE_GENERAL` chooses the
// player general (a campaign, bio name, player-template name or persona
// index); it defaults to the first challenge persona.
//
// `OXIDE_HOUR_CAMPAIGN_MAP` names the map (matched like `find_map`, default
// `MD_USA01`), `OXIDE_HOUR_FRAMES` the number of logic frames (default 900),
// and `OXIDE_HOUR_DIFFICULTY` the campaign difficulty (`easy`, `normal` or
// `hard`, default `normal`).
//
// The run prints one `campaign outcome` line, a local-defeat diagnostic when
// the local player dies, and then fails on the first stop, reporting its frame
// and error. Without `OXIDE_HOUR_INSTALL` it prints `skipped` and passes. The
// first stop is a porting target, not something this gate works around; a stop
// is never accepted as a passing run.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::name_key::NameKeyGenerator;
use oxide_hour_core::random::Random;
use oxide_hour_data::campaign::GameDifficulty;
use oxide_hour_data::challenge::{ChallengeGenerals, GeneralPersona};
use oxide_hour_data::multiplayer::MultiplayerColor;
use oxide_hour_data::GameData;
use oxide_hour_formats::big::Archive;
use oxide_hour_formats::compression::read_chunk_file;
use oxide_hour_formats::ini::{engine_ini_crc, LoadType};
use oxide_hour_formats::vfs::{find_archives, FileSystem};
use oxide_hour_logic::ai_player::new_map as ai_new_map;
use oxide_hour_logic::art::{time_and_weather, ArtLibrary};
use oxide_hour_logic::body::BodyGlobals;
use oxide_hour_logic::dict::{ascii, boolean, int};
use oxide_hour_logic::frame::update_objects;
use oxide_hour_logic::game_logic::{
    place_map_objects, start_campaign_game, start_challenge_game, PlacementOptions,
};
use oxide_hour_logic::minefield::MinefieldGlobals;
use oxide_hour_logic::network_start::{place_challenge_network_buildings, NetworkStartSlot};
use oxide_hour_logic::object::{NewObjectContext, ObjectList};
use oxide_hour_logic::partition;
use oxide_hour_logic::player::{NewGameContext, PlayerList, PlayerType};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::{Script, ScriptTemplateKeys};
use oxide_hour_map::script_templates::action;
use oxide_hour_map::terrain_logic::TerrainLogic;
use std::io;
use std::path::Path;

/// One AI general side in a challenge map.
struct ChallengeOpponent {
    name: Vec<u8>,
    template: Vec<u8>,
}

/// The challenge setup retail takes from the campaign and `ChallengeGenerals`.
struct ChallengeSetup {
    general: Vec<u8>,
    campaign: Vec<u8>,
    player_template: Vec<u8>,
    player_display_name: Vec<u8>,
    opponents: Vec<ChallengeOpponent>,
}

fn set_text(keys: &mut NameKeyGenerator, dict: &mut Dict, name: &[u8], value: &[u8]) {
    dict.set(
        keys.name_to_key(name),
        DictValue::AsciiString(value.to_vec()),
    );
}

/// The archive entry of the stock campaign map named by `requested` (the
/// caller passes `OXIDE_HOUR_CAMPAIGN_MAP`), or the first `.map` whose
/// archive name contains `MD_USA01`.
fn find_map(
    game: &Path,
    base: Option<&Path>,
    requested: Option<&str>,
) -> io::Result<(String, Vec<u8>)> {
    let wanted = requested.unwrap_or("MD_USA01");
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
        message.push_str(&format!(" (OXIDE_HOUR_CAMPAIGN_MAP={wanted})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

/// `OXIDE_HOUR_DIFFICULTY`, defaulting to normal as
/// `CampaignManager::init` does (`reference/ea-CampaignManager.cpp:228`).
fn campaign_difficulty() -> GameDifficulty {
    match oxide_hour_core::env::var("OXIDE_HOUR_DIFFICULTY")
        .unwrap_or_else(|_| "normal".to_string())
        .to_ascii_lowercase()
        .as_str()
    {
        "easy" | "0" => GameDifficulty::Easy,
        "hard" | "2" => GameDifficulty::Hard,
        "normal" | "1" => GameDifficulty::Normal,
        other => panic!("OXIDE_HOUR_DIFFICULTY={other:?} is not easy, normal or hard"),
    }
}

/// Map names in campaign INIs and archives differ only by case and slash
/// direction in the stock data.
fn normalized_map_name(name: &[u8]) -> Vec<u8> {
    name.iter()
        .map(|&byte| match byte {
            b'/' => b'\\',
            byte => byte.to_ascii_lowercase(),
        })
        .collect()
}

fn is_challenge_map(data: &GameData, map_name: &str) -> bool {
    let base = map_name.rsplit(['\\', '/']).next().unwrap_or(map_name);
    if base.to_ascii_lowercase().starts_with("gc_") {
        return true;
    }
    let wanted = normalized_map_name(map_name.as_bytes());
    data.campaigns.campaigns.iter().any(|campaign| {
        campaign.is_challenge_campaign
            && campaign
                .missions
                .iter()
                .any(|mission| normalized_map_name(&mission.map_name) == wanted)
    })
}

/// `OXIDE_HOUR_CHALLENGE_GENERAL` or the first challenge persona. The stock
/// file enables the first nine (the player-selectable generals) and leaves
/// the last three as `unimplemented` placeholders
/// (`docs/COMPATIBILITY.md` item 45).
fn select_challenge_general<'a>(
    generals: &'a ChallengeGenerals,
    requested: Option<&str>,
) -> io::Result<&'a GeneralPersona> {
    if let Some(requested) = requested {
        if let Ok(index) = requested.parse::<usize>() {
            return generals
                .position
                .get(index)
                .filter(|persona| !persona.player_template_name.is_empty())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "OXIDE_HOUR_CHALLENGE_GENERAL={requested:?} is not a challenge persona"
                        ),
                    )
                });
        }
        return generals
            .by_campaign_name(requested.as_bytes())
            .or_else(|| generals.by_general_name(requested.as_bytes()))
            .or_else(|| generals.by_template_name(requested.as_bytes()))
            .ok_or_else(|| {
                let available: Vec<_> = generals
                    .position
                    .iter()
                    .filter(|persona| !persona.player_template_name.is_empty())
                    .map(|persona| {
                        format!(
                            "{}={}",
                            String::from_utf8_lossy(&persona.bio_name),
                            String::from_utf8_lossy(&persona.player_template_name)
                        )
                    })
                    .collect();
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!(
                        "OXIDE_HOUR_CHALLENGE_GENERAL={requested:?} is not a campaign, bio name, player template or index; available: {}",
                        available.join(", ")
                    ),
                )
            });
    }
    generals
        .position
        .iter()
        .find(|persona| {
            !persona.player_template_name.is_empty()
                && persona
                    .campaign
                    .to_ascii_lowercase()
                    .starts_with(b"challenge")
                && persona.starts_enabled
        })
        .or_else(|| {
            generals
                .position
                .iter()
                .find(|persona| !persona.player_template_name.is_empty())
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the installation's ChallengeMode.ini has no challenge persona",
            )
        })
}

fn player_template_index(
    data: &mut GameData,
    keys: &mut NameKeyGenerator,
    name: &[u8],
) -> Option<usize> {
    let key = keys.name_to_key(name);
    data.player_templates.find_index(key, keys)
}

/// The dictionary `startNewGame` builds for the challenge game info's
/// single occupied slot (`reference/ea-GameLogic.cpp:1346-1441`). The slot is
/// `player0`, the local human general; retail's `setGeneralCampaign` copies
/// the player template's display name into it (`ChallengeMenu.cpp:186-196`).
/// There is no `playerIsSkirmish` mark, because `isSkirmishOrSkirmishReplay`
/// stays false for a challenge; the map's authored opponent sides are the
/// computer players. `color` and `start_pos` are already the random choices
/// `populateRandomSideAndColor` and `populateRandomStartPosition` made.
fn challenge_slot(
    keys: &mut NameKeyGenerator,
    data: &GameData,
    faction: &[u8],
    display_name: &[u8],
    color: usize,
    start_pos: i32,
) -> io::Result<Dict> {
    let color = data.multiplayer.colors.get(color).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the multiplayer settings have no color {color}"),
        )
    })?;
    let mut dict = Dict::default();
    set_text(keys, &mut dict, b"playerName", b"player0");
    set_text(keys, &mut dict, b"playerFaction", faction);
    dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(true));
    dict.set(
        keys.name_to_key(b"playerDisplayName"),
        DictValue::UnicodeString(display_name.iter().map(|&c| u16::from(c)).collect()),
    );
    set_text(keys, &mut dict, b"playerAllies", b"");
    set_text(keys, &mut dict, b"playerEnemies", b"");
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
        DictValue::Bool(true),
    );
    Ok(dict)
}

/// `populateRandomSideAndColor` for the one occupied challenge slot: a random
/// index into the multiplayer colors (`reference/ea-GameLogic.cpp:781-792`).
/// The slot starts with color -1, no other slot is occupied, so the first
/// draw is accepted; it still consumes one `GameLogicRandomValue`.
fn random_challenge_color(data: &GameData, random: &mut Random) -> io::Result<usize> {
    let count = i32::try_from(data.multiplayer.colors.len()).unwrap_or(i32::MAX);
    if count == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the multiplayer settings have no colors",
        ));
    }
    Ok(random.inclusive_i32(0, count - 1) as usize)
}

/// `populateRandomStartPosition` for the one occupied challenge slot: the
/// map cache's `numPlayers`, or `MAX_SLOTS` when the map is not cached
/// (`reference/ea-GameLogic.cpp:809-820`, `:1022-1035`). The slot has start
/// position -1, so its first random choice is accepted and consumes one
/// `GameLogicRandomValue`; no authored map side is in the game info's taken
/// set, exactly as in retail.
fn random_challenge_start_position(data: &GameData, map_name: &str, random: &mut Random) -> i32 {
    const MAX_SLOTS: i32 = 8;
    // `TheMapCache->findMap` looks up the campaign's canonical map name, so
    // normalize archive slash direction and case. A cached entry is used even
    // when `numPlayers` is zero: retail passes `0, -1` to
    // `GameLogicRandomValue`, whose zero-width delta returns -1 without
    // consuming a draw (`reference/ea-RandomValue.cpp:217-220`). Only a
    // missing entry falls back to `MAX_SLOTS`.
    let key = normalized_map_name(map_name.as_bytes());
    let num_players = data
        .map_cache
        .get(&key)
        .map_or(MAX_SLOTS, |meta| meta.num_players);
    random.inclusive_i32(0, num_players - 1)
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

/// The live victory buildings and units the local player has, and the
/// victory buildings' template names.
fn player_force_counts(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
) -> (usize, usize, Vec<Vec<u8>>) {
    let mut buildings = 0;
    let mut units = 0;
    let mut building_names = Vec::new();
    for object in 0..list.objects.len() {
        if !list.is_live(object) || !object_owned_by(ctx, list, object, player) {
            continue;
        }
        let template = list.objects[object].template;
        if template_is_kind_of(ctx, template, "STRUCTURE")
            || template_is_kind_of(ctx, template, "MP_COUNT_FOR_VICTORY")
        {
            buildings += 1;
            building_names.push(ctx.things.templates[template].name.clone());
        } else if !template_is_kind_of(ctx, template, "PROJECTILE")
            && !template_is_kind_of(ctx, template, "MINE")
        {
            units += 1;
        }
    }
    (buildings, units, building_names)
}

/// One active script with a `DEFEAT` action, for naming the script that ran
/// it when the script engine flips `victorious` to `Some(false)`.
struct DefeatScript {
    side: usize,
    group: Option<usize>,
    script: usize,
    name: Vec<u8>,
}

fn script_has_defeat(script: &Script) -> bool {
    script
        .actions
        .iter()
        .chain(&script.false_actions)
        .any(|a| a.action_type == action::DEFEAT)
}

fn active_defeat_scripts(list: &ObjectList) -> Vec<DefeatScript> {
    let mut result = Vec::new();
    let Some(engine) = &list.scripts else {
        return result;
    };
    for (side, scripts) in engine.sides.iter().enumerate() {
        for (index, running) in scripts.scripts.iter().enumerate() {
            if running.active && script_has_defeat(&running.script) {
                result.push(DefeatScript {
                    side,
                    group: None,
                    script: index,
                    name: running.script.name.clone(),
                });
            }
        }
        for (group, scripts) in scripts.groups.iter().enumerate() {
            for (index, running) in scripts.scripts.iter().enumerate() {
                if running.active && script_has_defeat(&running.script) {
                    result.push(DefeatScript {
                        side,
                        group: Some(group),
                        script: index,
                        name: running.script.name.clone(),
                    });
                }
            }
        }
    }
    result
}

fn script_is_active(list: &ObjectList, script: &DefeatScript) -> bool {
    let Some(engine) = &list.scripts else {
        return false;
    };
    let side = &engine.sides[script.side];
    match script.group {
        Some(group) => side.groups[group].scripts[script.script].active,
        None => side.scripts[script.script].active,
    }
}

/// The count of scripts, actions and conditions in the engine, for the
/// outcome line. Execution counters are not exposed by the port.
fn script_totals(list: &ObjectList) -> (usize, usize, usize) {
    let mut scripts = 0;
    let mut actions = 0;
    let mut conditions = 0;
    let Some(engine) = &list.scripts else {
        return (0, 0, 0);
    };
    let mut note = |script: &Script| {
        scripts += 1;
        actions += script.actions.len() + script.false_actions.len();
        conditions += script.or_conditions.iter().flatten().count();
    };
    for side in &engine.sides {
        for running in &side.scripts {
            note(&running.script);
        }
        for group in &side.groups {
            for running in &group.scripts {
                note(&running.script);
            }
        }
    }
    (scripts, actions, conditions)
}

/// Run the stock campaign setup for `requested_map` (or
/// `OXIDE_HOUR_CAMPAIGN_MAP`). `None` means the installation is absent, so
/// the caller should skip.
pub fn run_campaign(requested_map: Option<&str>) -> io::Result<()> {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return Ok(());
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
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
    // `CampaignManager::init` and `ChallengeGenerals::init` load these by
    // themselves; only load them here if the startup CRC did not.
    if data.campaigns.campaigns.is_empty() {
        let mut bytes = Vec::new();
        if fs.copy(b"Data\\INI\\Campaign.ini", &mut bytes)?.is_some() {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("Data\\INI\\Campaign.ini: {e:?}"));
        }
    }
    if data
        .challenge_generals
        .position
        .iter()
        .all(|persona| persona.player_template_name.is_empty())
    {
        let mut bytes = Vec::new();
        if fs
            .copy(b"Data\\INI\\ChallengeMode.ini", &mut bytes)?
            .is_some()
        {
            data.load_ini(&bytes, LoadType::Overwrite, None)
                .unwrap_or_else(|e| panic!("Data\\INI\\ChallengeMode.ini: {e:?}"));
        }
    }

    // `TheMapCache` is what `populateRandomStartPosition` reads for the
    // challenge slot's `numPlayers` (`reference/ea-GameLogic.cpp:812-816`).
    // The startup INI list does not include it.
    let mut map_cache = Vec::new();
    if fs.copy(b"Maps\\MapCache.ini", &mut map_cache)?.is_some() {
        data.load_ini(&map_cache, LoadType::Overwrite, None)
            .unwrap_or_else(|e| panic!("Maps\\MapCache.ini: {e:?}"));
    }

    // `CampaignManager`'s difficulty. The logic does not consult it yet, so
    // it is recorded and printed rather than silently ignored.
    data.campaigns.current_difficulty = campaign_difficulty();

    let requested_map = match requested_map {
        Some(map) => Some(map.to_string()),
        None => oxide_hour_core::env::var("OXIDE_HOUR_CAMPAIGN_MAP").ok(),
    };
    let (archive_name, bytes) = find_map(Path::new(&game), base, requested_map.as_deref())?;
    let map_name = archive_name.replace("\\\\", "\\");

    let mut keys = std::mem::take(&mut data.name_keys);
    let templates = ScriptTemplateKeys::new(&mut keys);
    let mut map = LogicalMap::new(keys, templates);
    map.load(&bytes)
        .unwrap_or_else(|e| panic!("{map_name}: {e}"));
    let mut logic = TerrainLogic::load_map(&mut map, &bytes, None)?;

    let human_key = map.name_keys.name_to_key(b"playerIsHuman");
    let name_key = map.name_keys.name_to_key(b"playerName");
    let first_human = map
        .sides
        .sides
        .iter()
        .find(|side| boolean(&side.dict, human_key).unwrap_or(false))
        .and_then(|side| ascii(&side.dict, name_key))
        .unwrap_or_default();

    // A `GC_` map (or a mission of a challenge campaign) takes retail's
    // challenge path. Choose the player general, then the map's opponent
    // general; the campaign is the persona's campaign, so the script
    // engine's challenge aliases are meaningful.
    let challenge = if is_challenge_map(&data, &map_name) {
        let requested = oxide_hour_core::env::var("OXIDE_HOUR_CHALLENGE_GENERAL").ok();
        let persona = select_challenge_general(&data.challenge_generals, requested.as_deref())?;
        let general = persona.bio_name.clone();
        let campaign_name = persona.campaign.clone();
        let player_template = persona.player_template_name.clone();
        let player_template_position =
            player_template_index(&mut data, &mut map.name_keys, &player_template).ok_or_else(
                || {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "the challenge general's player template {:?} is missing",
                            String::from_utf8_lossy(&player_template)
                        ),
                    )
                },
            )?;
        // `setGeneralCampaign` copies the template's `DisplayName` into the
        // slot (`ChallengeMenu.cpp:186-196`).
        let player_display_name = data.player_templates.templates[player_template_position]
            .display_name
            .clone()
            .unwrap_or_default();
        data.campaigns.set_campaign(&campaign_name);
        if !data
            .campaigns
            .current_campaign()
            .is_some_and(|campaign| campaign.is_challenge_campaign)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "challenge persona campaign {:?} is not a loaded challenge campaign",
                    String::from_utf8_lossy(&campaign_name)
                ),
            ));
        }
        let wanted_map = normalized_map_name(map_name.as_bytes());
        let mission = data.campaigns.current_campaign().and_then(|campaign| {
            campaign
                .missions
                .iter()
                .position(|mission| normalized_map_name(&mission.map_name) == wanted_map)
        });
        if let Some(mission) = mission {
            data.campaigns.current_mission = Some(mission);
        }

        let name_key = map.name_keys.name_to_key(b"playerName");
        let faction_key = map.name_keys.name_to_key(b"playerFaction");
        let mut opponents = Vec::new();
        for side in &map.sides.sides {
            let name = ascii(&side.dict, name_key).unwrap_or_default();
            let faction = ascii(&side.dict, faction_key).unwrap_or_default();
            if name.is_empty()
                || faction.is_empty()
                || faction.eq_ignore_ascii_case(b"FactionCivilian")
                || name.eq_ignore_ascii_case(b"ThePlayer")
            {
                continue;
            }
            if player_template_index(&mut data, &mut map.name_keys, &faction).is_some() {
                opponents.push(ChallengeOpponent {
                    name,
                    template: faction,
                });
            }
        }
        if opponents.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{map_name}: no opponent general side in the challenge map"),
            ));
        }
        Some(ChallengeSetup {
            general,
            campaign: campaign_name,
            player_template,
            player_display_name,
            opponents,
        })
    } else {
        None
    };

    // Retail's challenge game info has one occupied slot: the local human
    // general. `populateRandomSideAndColor` and `populateRandomStartPosition`
    // fill its color and start position from `GameLogicRandomValue` before
    // `startNewGame` builds the side dictionary. No other slot exists, so
    // every map opponent stays an authored side and the map's teams and
    // scripts are not replaced by `prepareForMP_or_Skirmish`
    // (`reference/ea-GameLogic.cpp:1226-1253`, `:1313-1316`).
    let mut random = Random::new(0);
    let challenge_slot = if let Some(setup) = &challenge {
        let color = random_challenge_color(&data, &mut random)?;
        let start_pos = random_challenge_start_position(&data, &map_name, &mut random);
        let slot = challenge_slot(
            &mut map.name_keys,
            &data,
            &setup.player_template,
            &setup.player_display_name,
            color,
            start_pos,
        )?;
        let opponents: Vec<_> = setup
            .opponents
            .iter()
            .map(|opponent| {
                format!(
                    "{} ({})",
                    String::from_utf8_lossy(&opponent.name),
                    String::from_utf8_lossy(&opponent.template)
                )
            })
            .collect();
        eprintln!(
            "challenge: campaign {:?}, player general {:?} ({:?}), player0 color {color} start {start_pos}, opponents {:?}",
            String::from_utf8_lossy(&setup.campaign),
            String::from_utf8_lossy(&setup.general),
            String::from_utf8_lossy(&setup.player_template),
            opponents,
        );
        Some(slot)
    } else {
        None
    };

    let mut players = PlayerList::new(&mut map.name_keys);
    let mut teams = TeamFactory::default();
    let scripts = {
        let mut ctx = NewGameContext {
            name_keys: &mut map.name_keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: data.global_data.default_starting_cash,
            game_info_starting_cash: None,
            force_skirmish_ai: data.ai_data.force_skirmish_ai,
            ranks: &data.ranks,
            network: false,
            waypoints: &logic.waypoints,
        };
        let mut scripts = if let Some(slot) = &challenge_slot {
            start_challenge_game(
                &mut players,
                &mut teams,
                &mut map.sides,
                &mut ctx,
                &data.multiplayer,
                &mut random,
                slot,
            )?
        } else {
            start_campaign_game(
                &mut players,
                &mut teams,
                &mut map.sides,
                &mut ctx,
                &data.multiplayer,
                &mut random,
            )?
        };
        scripts.challenge = challenge.is_some();
        scripts
    };

    let local = if challenge.is_some() {
        let key = map.name_keys.name_to_key(b"player0");
        players.find_player_with_name_key(key).ok_or_else(|| {
            io::Error::new(io::ErrorKind::InvalidData, "no challenge player0 slot")
        })?
    } else {
        players.local
    };
    if challenge.is_some() {
        assert_eq!(
            players.local, local,
            "the challenge human slot must be the local player"
        );
        assert_eq!(
            players.players[local].player_type,
            PlayerType::Human,
            "the challenge player0 slot must stay human"
        );
    } else if !first_human.is_empty() {
        // `PlayerList::newGame` sets the local player to the first human side
        // without a multiplayer-local override (`reference/ea-PlayerList.cpp:152-165`).
        assert_eq!(
            players.players[local].name, first_human,
            "the local player must be the map's first human-playable side"
        );
    }
    // The opponents are the map's authored general sides, not game-info
    // slots. Without a `playerIsSkirmish` mark each is an ordinary campaign
    // computer (`Player::initFromDict`, `reference/ea-Player.cpp:824-889`).
    let opponents: Vec<usize> = if let Some(setup) = &challenge {
        setup
            .opponents
            .iter()
            .map(|opponent| {
                let key = map.name_keys.name_to_key(&opponent.name);
                players.find_player_with_name_key(key).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "no challenge opponent side {:?}",
                            String::from_utf8_lossy(&opponent.name)
                        ),
                    )
                })
            })
            .collect::<io::Result<_>>()?
    } else {
        Vec::new()
    };
    let local_player = &players.players[local];
    let opponent_summary: Vec<_> = opponents
        .iter()
        .map(|&player| {
            (
                player,
                String::from_utf8_lossy(&players.players[player].name).into_owned(),
                players.players[player].player_type,
            )
        })
        .collect();
    eprintln!(
        "assembly: map {map_name}, {} players, local {local} {} (side {}, type {:?}, human-side {:?}), opponents {opponent_summary:?}, difficulty {:?}",
        players.player_count,
        String::from_utf8_lossy(&local_player.name),
        String::from_utf8_lossy(&local_player.side),
        local_player.player_type,
        String::from_utf8_lossy(&first_human),
        data.campaigns.current_difficulty,
    );

    // The client's height map, as `placement.rs` loads it, then the terrain
    // logic's and terrain's new-map setup.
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

    // `startNewGame`: the partition manager is made for the map, the local
    // player sees all of it, and the script engine is installed before the
    // map's objects are placed (`reference/ea-GameLogic.cpp:1643-1644`,
    // `:2084`, `:2095`).
    let challenge_generals = data.challenge_generals.clone();
    let mut list = ObjectList::default();
    list.partition.init(&data.global_data, Some(&terrain));
    list.partition.reveal_map_for_player_permanently(local);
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

    // Retail's initial network buildings loop only the game info's occupied
    // slots (`reference/ea-GameLogic.cpp:1935-2002`): the challenge game info
    // has just `player0`, so the authored opponent sides get no starting
    // network buildings. The loop skips a locked general
    // (`reference/ea-ChallengeGenerals.cpp:156-169`).
    if challenge.is_some() {
        let start_slots = [
            NetworkStartSlot::from_player(&ctx, 0, local).ok_or_else(|| {
                io::Error::new(io::ErrorKind::InvalidData, "player0 has no template")
            })?,
        ];
        place_challenge_network_buildings(
            &mut list,
            &mut ctx,
            &logic.waypoints,
            &start_slots,
            &challenge_generals,
        )?;
    }

    // The initial partition update and `PlayerList::newMap` end the setup
    // (`reference/ea-GameLogic.cpp:2084`, `:2095`). `PlayerList::newMap`
    // runs each computer player's `newMap`; the AI needs the pathfinder
    // cells `place_map_objects` made.
    let mut stop = partition::update(&mut list, &mut ctx)
        .and_then(|()| ai_new_map(&mut list, &mut ctx))
        .err()
        .map(|e| (ctx.frame, e));

    // The challenge relationship block runs after `newMap`
    // (`reference/ea-GameLogic.cpp:2097-2144`). The map's `ThePlayer`
    // placeholder side is still a live player here, so its authored enemy
    // relationships are copied to the local general; a map without it uses
    // the original's all-but-neutral fallback.
    if challenge.is_some() && stop.is_none() {
        let the_player_key = ctx.name_keys.name_to_key(b"ThePlayer");
        let civilian_key = ctx.name_keys.name_to_key(b"PlyrCivilian");
        let the_player = ctx.players.find_player_with_name_key(the_player_key);
        ctx.players
            .apply_challenge_relationships(ctx.teams, local, the_player, civilian_key);
    }

    let requested_frames: u32 = oxide_hour_core::env::var("OXIDE_HOUR_FRAMES")
        .ok()
        .and_then(|f| f.parse().ok())
        .unwrap_or(900);
    let mut updates = 0;
    let mut local_defeat_frame = None;
    let mut local_defeat_before = (0, 0, Vec::new());
    let mut local_defeat_after = (0, 0, Vec::new());
    let mut local_defeat_script = None;
    let mut script_defeat_frame = None;
    let mut script_defeat_name = None;
    // A script's `FREEZE_TIME` keeps the frame while the script engine still
    // updates (`GameLogic::update` returns before `m_frame++`), so a frozen
    // cinematic takes update calls without frames. Run until the requested
    // frame, allowing ten minutes of frozen updates before calling it stuck.
    let max_updates = requested_frames + 10 * 60 * 30;
    if stop.is_none() {
        while ctx.frame < requested_frames && updates < max_updates {
            let before_forces = player_force_counts(&list, &ctx, local);
            let before_local_defeated =
                ctx.players.players[local].is_player_dead || ctx.players.is_defeated[local];
            let before_victory = list.scripts.as_ref().and_then(|engine| engine.victorious);
            let before_defeat_scripts = if script_defeat_frame.is_none() {
                active_defeat_scripts(&list)
            } else {
                Vec::new()
            };
            updates += 1;
            if let Err(e) = update_objects(&mut list, &mut ctx) {
                stop = Some((ctx.frame, e));
                break;
            }
            let after_victory = list.scripts.as_ref().and_then(|engine| engine.victorious);
            if script_defeat_frame.is_none()
                && before_victory != Some(false)
                && after_victory == Some(false)
            {
                script_defeat_frame = Some(ctx.frame);
                script_defeat_name = before_defeat_scripts
                    .into_iter()
                    .find(|script| !script_is_active(&list, script))
                    .map(|script| script.name);
            }
            let after_local_defeated =
                ctx.players.players[local].is_player_dead || ctx.players.is_defeated[local];
            if local_defeat_frame.is_none() && !before_local_defeated && after_local_defeated {
                local_defeat_frame = Some(ctx.frame);
                local_defeat_before = before_forces;
                local_defeat_after = player_force_counts(&list, &ctx, local);
            }
        }
    }
    if local_defeat_script.is_none()
        && script_defeat_frame.is_some()
        && local_defeat_frame.is_some()
        && script_defeat_frame <= local_defeat_frame
    {
        local_defeat_script = script_defeat_name.clone();
    }

    let local_player = &ctx.players.players[local];
    let local_defeated = local_player.is_player_dead || ctx.players.is_defeated[local];
    let script_victory = list.scripts.as_ref().and_then(|engine| engine.victorious);
    let victory = ctx.players.single_alliance_remaining;
    let (scripts, actions, conditions) = script_totals(&list);
    if let Some(frame) = local_defeat_frame {
        let cause = match &local_defeat_script {
            Some(name) => format!(
                "script {:?} ran a DEFEAT action",
                String::from_utf8_lossy(name)
            ),
            None => {
                let names: Vec<_> = local_defeat_before
                    .2
                    .iter()
                    .map(|name| String::from_utf8_lossy(name).into_owned())
                    .collect();
                format!(
                    "VICTORY_NOBUILDINGS: local had {} victory buildings {names:?} and {} units entering frame {frame} ({} buildings and {} units after it)",
                    local_defeat_before.0,
                    local_defeat_before.1,
                    local_defeat_after.0,
                    local_defeat_after.1
                )
            }
        };
        eprintln!("local defeat diagnostic: frame {frame}, {cause}");
    }
    if let Some(frame) = script_defeat_frame {
        eprintln!(
            "script DEFEAT diagnostic: frame {frame}, script {:?}",
            script_defeat_name
                .as_ref()
                .map(|name| String::from_utf8_lossy(name).into_owned())
        );
    }
    match &stop {
        Some((frame, error)) => eprintln!(
            "campaign outcome: map {map_name}, stop frame {frame}: {error}, frames run {}, local player defeated {local_defeated}, victory {victory}, script victory {script_victory:?}; script inventory {scripts} scripts, {actions} actions, {conditions} conditions (execution counts not exposed)",
            ctx.frame
        ),
        None => eprintln!(
            "campaign outcome: map {map_name}, stop None, frames run {}, local player defeated {local_defeated}, victory {victory}, script victory {script_victory:?}; script inventory {scripts} scripts, {actions} actions, {conditions} conditions (execution counts not exposed)",
            ctx.frame
        ),
    }
    if let Some((frame, error)) = &stop {
        assert_eq!(*frame, ctx.frame, "a stop must name the current frame");
        assert!(!error.to_string().is_empty(), "a stop must carry a message");
        panic!("the campaign stopped at frame {frame}: {error}");
    }
    assert_eq!(
        ctx.frame, requested_frames,
        "the frame loop did not reach the requested frame in {updates} updates (time frozen)"
    );
    Ok(())
}

#[test]
fn a_headless_campaign_reports_its_first_stop() -> io::Result<()> {
    run_campaign(None)
}

/// The challenge slot takes its color from the multiplayer color list by a
/// random draw, not from the slot index. Before this, a map with more
/// non-player general sides than colors stopped with "the multiplayer
/// settings have no color 8" although retail draws from the list
/// (`reference/ea-GameLogic.cpp:781-792`). The expected draw is the first
/// `RandomValue` of seed 0, `0x559a51ed`, modulo three; it also consumes the
/// draw so the following start position advances the same generator.
#[test]
fn the_challenge_slot_uses_a_drawn_multiplayer_color() {
    let mut data = GameData::default();
    for index in 0..3u32 {
        data.multiplayer.colors.push(MultiplayerColor {
            color: 0xff00_0000 | index,
            color_night: 0xff10_0000 | index,
            ..MultiplayerColor::default()
        });
    }
    let mut keys = NameKeyGenerator::new();
    let mut random = Random::new(0);
    let color = random_challenge_color(&data, &mut random).expect("a color");
    assert_eq!(color, 2, "0x559a51ed % 3");
    let slot = challenge_slot(&mut keys, &data, b"FactionAmerica", b"General", color, 0)
        .expect("the challenge slot");
    assert_eq!(
        int(&slot, keys.name_to_key(b"playerColor")),
        Some(0xff00_0002u32 as i32),
        "the slot takes the drawn color's day value"
    );
    assert_eq!(
        int(&slot, keys.name_to_key(b"playerNightColor")),
        Some(0xff10_0002u32 as i32)
    );
    assert_eq!(
        boolean(&slot, keys.name_to_key(b"playerIsHuman")),
        Some(true)
    );
    assert_eq!(
        boolean(&slot, keys.name_to_key(b"playerIsSkirmish")),
        None,
        "retail only marks playerIsSkirmish for a skirmish game"
    );
    assert_eq!(
        boolean(&slot, keys.name_to_key(b"multiplayerIsLocal")),
        Some(true)
    );
    assert_eq!(
        ascii(&slot, keys.name_to_key(b"playerEnemies")),
        Some(Vec::new()),
        "the only occupied slot has no player enemies"
    );
    // The next draw is the start position. With no map cache entry retail
    // falls back to MAX_SLOTS (8), and 0x274ea7f5 % 8 is 5.
    let start = random_challenge_start_position(
        &data,
        "Maps\\GC_LaserGeneral\\GC_LaserGeneral.map",
        &mut random,
    );
    assert_eq!(start, 5, "0x274ea7f5 % 8");
}

/// `populateRandomStartPosition` reads `numPlayers` from `TheMapCache` by the
/// campaign's canonical map name (`reference/ea-GameLogic.cpp:812-820`). The
/// archive entry uses `\\`, so a `/` path must still find it; a cached
/// `numPlayers = 0` reaches `GameLogicRandomValue(0, -1)`, which returns -1
/// without consuming a draw (`reference/ea-RandomValue.cpp:217-220`).
#[test]
fn the_challenge_start_position_reads_the_map_cache() {
    let mut data = GameData::default();
    data.load_ini(
        b"MapCache maps_5Cgc_5Flasergeneral_5Cgc_5Flasergeneral_2Emap\n\
          numPlayers = 1\n\
          END\n\
          MapCache maps_5Cgc_5Czero_5Czero_2Emap\n\
          numPlayers = 0\n\
          END\n",
        LoadType::Overwrite,
        None,
    )
    .expect("the synthetic MapCache");

    // The first draw of seed 0 is 0x559a51ed; with one start position it
    // still consumes the draw and returns 0.
    let mut random = Random::new(0);
    let start = random_challenge_start_position(
        &data,
        "Maps/GC_LaserGeneral/GC_LaserGeneral.map",
        &mut random,
    );
    assert_eq!(start, 0, "MapCache numPlayers=1");
    assert_ne!(
        random.state(),
        Random::new(0).state(),
        "a one-wide random range still consumes a draw"
    );

    // A cached zero must not be mistaken for a missing entry: it selects the
    // -1 that `RandomValue` returns without consuming.
    let mut random = Random::new(0);
    let before = random.state();
    let start = random_challenge_start_position(&data, "Maps\\GC\\Zero\\Zero.map", &mut random);
    assert_eq!(start, -1, "MapCache numPlayers=0");
    assert_eq!(
        random.state(),
        before,
        "the zero-width draw consumes nothing"
    );
}
