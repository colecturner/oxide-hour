// A gate for a real headless campaign mission: the stock-map load of
// `placement.rs`, the campaign side preparation of
// `GameLogic::startNewGame` (`reference/ea-GameLogic.cpp:1460-1498`) through
// `game_logic::start_campaign_game`, the terrain and art setup, the map's
// objects, the initial partition update and `PlayerList::newMap`, then the
// first frames of `GameLogic::update`.
//
// A General's Challenge map (`GC_`) uses retail's challenge path instead of
// the plain campaign branch: `prepareForMP_or_Skirmish`, a player slot for
// the chosen general, one slot per map opponent, the script engine's
// challenge aliases (`ThePlayer`/`teamThePlayer`) and
// `apply_challenge_relationships` (`reference/ea-GameLogic.cpp:1200-1210`,
// `:1313-1498`, `:2097-2144`). `IRON_DUNES_CHALLENGE_GENERAL` chooses the
// player general (a campaign, bio name, player-template name or persona
// index); it defaults to the first challenge persona. The opponents come
// from the map's non-player general sides.
//
// `IRON_DUNES_CAMPAIGN_MAP` names the map (matched like `find_map`, default
// `MD_USA01`), `IRON_DUNES_FRAMES` the number of logic frames (default 900),
// and `IRON_DUNES_DIFFICULTY` the campaign difficulty (`easy`, `normal` or
// `hard`, default `normal`).
//
// The run prints one `campaign outcome` line, a local-defeat diagnostic when
// the local player dies, and then fails on the first stop, reporting its frame
// and error. Without `IRON_DUNES_INSTALL` it prints `skipped` and passes. The
// first stop is a porting target, not something this gate works around; a stop
// is never accepted as a passing run.
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::campaign::GameDifficulty;
use iron_dunes_data::challenge::{ChallengeGenerals, GeneralPersona};
use iron_dunes_data::GameData;
use iron_dunes_formats::big::Archive;
use iron_dunes_formats::compression::read_chunk_file;
use iron_dunes_formats::ini::{engine_ini_crc, LoadType};
use iron_dunes_formats::vfs::{find_archives, FileSystem};
use iron_dunes_logic::ai_player::new_map as ai_new_map;
use iron_dunes_logic::art::{time_and_weather, ArtLibrary};
use iron_dunes_logic::body::BodyGlobals;
use iron_dunes_logic::dict::{ascii, boolean};
use iron_dunes_logic::frame::update_objects;
use iron_dunes_logic::game_logic::{
    add_skirmish_player_side, place_map_objects, start_campaign_game, PlacementOptions,
};
use iron_dunes_logic::minefield::MinefieldGlobals;
use iron_dunes_logic::network_start::{place_challenge_network_buildings, NetworkStartSlot};
use iron_dunes_logic::object::{NewObjectContext, ObjectList};
use iron_dunes_logic::partition;
use iron_dunes_logic::player::{NewGameContext, PlayerList, PlayerType};
use iron_dunes_logic::team::TeamFactory;
use iron_dunes_logic::terrain::Terrain;
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_map::logical::LogicalMap;
use iron_dunes_map::script::{Script, ScriptTemplateKeys};
use iron_dunes_map::script_templates::action;
use iron_dunes_map::sides::{SidesInfo, SidesList};
use iron_dunes_map::skirmish_scripts::{merge_skirmish_scripts, parse_skirmish_scripts};
use iron_dunes_map::terrain_logic::TerrainLogic;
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
    opponents: Vec<ChallengeOpponent>,
}

/// Add an occupied slot's live side and default `team<slot>` singleton, as
/// `startNewGame`'s slot loop does (`reference/ea-GameLogic.cpp:1432-1446`).
fn append_slot_side(sides: &mut SidesList, slot: &Dict, keys: &mut NameKeyGenerator) {
    let name = ascii(slot, keys.name_to_key(b"playerName")).unwrap_or_default();
    sides.sides.push(SidesInfo {
        dict: slot.clone(),
        ..SidesInfo::default()
    });
    let mut team = Dict::default();
    team.set(
        keys.name_to_key(b"teamName"),
        DictValue::AsciiString([b"team".as_slice(), name.as_slice()].concat()),
    );
    team.set(keys.name_to_key(b"teamOwner"), DictValue::AsciiString(name));
    team.set(keys.name_to_key(b"teamIsSingleton"), DictValue::Bool(true));
    sides.teams.push(team);
}

fn set_text(keys: &mut NameKeyGenerator, dict: &mut Dict, name: &[u8], value: &[u8]) {
    dict.set(
        keys.name_to_key(name),
        DictValue::AsciiString(value.to_vec()),
    );
}

/// The archive entry of the stock campaign map named by `requested` (the
/// caller passes `IRON_DUNES_CAMPAIGN_MAP`), or the first `.map` whose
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
        message.push_str(&format!(" (IRON_DUNES_CAMPAIGN_MAP={wanted})"));
    }
    Err(io::Error::new(io::ErrorKind::NotFound, message))
}

/// `IRON_DUNES_DIFFICULTY`, defaulting to normal as
/// `CampaignManager::init` does (`reference/ea-CampaignManager.cpp:228`).
fn campaign_difficulty() -> GameDifficulty {
    match std::env::var("IRON_DUNES_DIFFICULTY")
        .unwrap_or_else(|_| "normal".to_string())
        .to_ascii_lowercase()
        .as_str()
    {
        "easy" | "0" => GameDifficulty::Easy,
        "hard" | "2" => GameDifficulty::Hard,
        "normal" | "1" => GameDifficulty::Normal,
        other => panic!("IRON_DUNES_DIFFICULTY={other:?} is not easy, normal or hard"),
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

/// `IRON_DUNES_CHALLENGE_GENERAL` or the first challenge persona. The stock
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
                            "IRON_DUNES_CHALLENGE_GENERAL={requested:?} is not a challenge persona"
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
                        "IRON_DUNES_CHALLENGE_GENERAL={requested:?} is not a campaign, bio name, player template or index; available: {}",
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

/// The dictionary `startNewGame` builds for an occupied challenge slot
/// (`reference/ea-GameLogic.cpp:1313-1441`).
fn challenge_slot(
    keys: &mut NameKeyGenerator,
    data: &GameData,
    index: usize,
    human: bool,
    faction: &[u8],
    enemy: &[u8],
) -> io::Result<Dict> {
    let mut dict = Dict::default();
    let name = format!("player{index}");
    set_text(keys, &mut dict, b"playerName", name.as_bytes());
    set_text(keys, &mut dict, b"playerFaction", faction);
    dict.set(keys.name_to_key(b"playerIsHuman"), DictValue::Bool(human));
    dict.set(keys.name_to_key(b"playerIsSkirmish"), DictValue::Bool(true));
    dict.set(
        keys.name_to_key(b"playerDisplayName"),
        DictValue::UnicodeString(format!("Player {index}").encode_utf16().collect()),
    );
    set_text(keys, &mut dict, b"playerAllies", b"");
    set_text(keys, &mut dict, b"playerEnemies", enemy);
    let color = data.multiplayer.colors.get(index).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the multiplayer settings have no color {index}"),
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

/// `ThingTemplate::isKindOf`: a template's bit for a `KindOf` name.
fn template_is_kind_of(ctx: &NewObjectContext<'_>, template: usize, name: &str) -> bool {
    iron_dunes_data::thing::KIND_OF_NAMES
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
/// `IRON_DUNES_CAMPAIGN_MAP`). `None` means the installation is absent, so
/// the caller should skip.
pub fn run_campaign(requested_map: Option<&str>) -> io::Result<()> {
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

    // `CampaignManager`'s difficulty. The logic does not consult it yet, so
    // it is recorded and printed rather than silently ignored.
    data.campaigns.current_difficulty = campaign_difficulty();

    let requested_map = match requested_map {
        Some(map) => Some(map.to_string()),
        None => std::env::var("IRON_DUNES_CAMPAIGN_MAP").ok(),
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
        let requested = std::env::var("IRON_DUNES_CHALLENGE_GENERAL").ok();
        let persona = select_challenge_general(&data.challenge_generals, requested.as_deref())?;
        let general = persona.bio_name.clone();
        let campaign_name = persona.campaign.clone();
        let player_template = persona.player_template_name.clone();
        if player_template_index(&mut data, &mut map.name_keys, &player_template).is_none() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!(
                    "the challenge general's player template {:?} is missing",
                    String::from_utf8_lossy(&player_template)
                ),
            ));
        }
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
            opponents,
        })
    } else {
        None
    };

    let mut challenge_slots = Vec::new();
    if let Some(setup) = &challenge {
        challenge_slots.push(challenge_slot(
            &mut map.name_keys,
            &data,
            0,
            true,
            &setup.player_template,
            b"player1",
        )?);
        for (index, opponent) in setup.opponents.iter().enumerate() {
            challenge_slots.push(challenge_slot(
                &mut map.name_keys,
                &data,
                index + 1,
                false,
                &opponent.template,
                b"player0",
            )?);
        }
    }
    let standard_scripts = if challenge.is_some() {
        let mut bytes = Vec::new();
        assert!(
            fs.copy(b"Data\\Scripts\\SkirmishScripts.scb", &mut bytes)?
                .is_some(),
            "the installation has no Data\\Scripts\\SkirmishScripts.scb"
        );
        Some(bytes)
    } else {
        None
    };

    // `SidesList::prepareForMP_or_Skirmish`, then the slot sides and teams.
    // The saved sides are reused through the public
    // `add_skirmish_player_side`; each opponent is put in slot order at the
    // front of the saved list so a duplicate template side (`GC_Stealth`
    // has two `AIOpponent`s) still finds its own map side and teams.
    let mut saved_sides = Vec::new();
    let mut saved_teams = Vec::new();
    if let Some(setup) = &challenge {
        let mut saved = map.sides.prepare_for_mp_or_skirmish(&mut map.name_keys);
        if saved.needs_standard_scripts {
            saved.teams.clear();
            if let Some(bytes) = standard_scripts.as_deref() {
                let known_players: Vec<_> = saved
                    .sides
                    .iter()
                    .map(|side| {
                        ascii(&side.dict, map.name_keys.name_to_key(b"playerName"))
                            .unwrap_or_default()
                    })
                    .collect();
                if let Ok(parsed) = parse_skirmish_scripts(
                    bytes,
                    &known_players,
                    &mut map.name_keys,
                    &map.script_templates,
                ) {
                    merge_skirmish_scripts(&mut saved.sides, &mut saved.teams, &parsed);
                }
            }
        }
        let player_name_key = map.name_keys.name_to_key(b"playerName");
        let mut ordered = Vec::new();
        for opponent in &setup.opponents {
            let index = saved
                .sides
                .iter()
                .position(|side| {
                    ascii(&side.dict, player_name_key).as_deref() == Some(opponent.name.as_slice())
                })
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!(
                            "the challenge opponent side {:?} is not among the saved sides",
                            String::from_utf8_lossy(&opponent.name)
                        ),
                    )
                })?;
            ordered.push(saved.sides.remove(index));
        }
        ordered.extend(saved.sides);
        saved.sides = ordered;
        for slot in &challenge_slots {
            append_slot_side(&mut map.sides, slot, &mut map.name_keys);
        }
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
            "challenge: campaign {:?}, player general {:?} ({:?}), opponents {:?}",
            String::from_utf8_lossy(&setup.campaign),
            String::from_utf8_lossy(&setup.general),
            String::from_utf8_lossy(&setup.player_template),
            opponents,
        );
        saved_sides = saved.sides;
        saved_teams = saved.teams;
    }

    let mut players = PlayerList::new(&mut map.name_keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(0);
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
        if challenge.is_some() {
            let human_slot = &challenge_slots[0];
            add_skirmish_player_side(
                &mut map.sides,
                &mut saved_sides,
                &saved_teams,
                human_slot,
                0,
                &mut ctx,
            )?;
            for index in 0..challenge_slots.len() - 1 {
                add_skirmish_player_side(
                    &mut map.sides,
                    &mut saved_sides,
                    &saved_teams,
                    &challenge_slots[index + 1],
                    (index + 1) as u32,
                    &mut ctx,
                )?;
                saved_sides.remove(0);
            }
        }
        let mut scripts = start_campaign_game(
            &mut players,
            &mut teams,
            &mut map.sides,
            &mut ctx,
            &data.multiplayer,
            &mut random,
        )?;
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
    let mut opponents = Vec::new();
    if let Some(setup) = &challenge {
        for index in 0..setup.opponents.len() {
            let key = map
                .name_keys
                .name_to_key(format!("player{}", index + 1).as_bytes());
            let player = players.find_player_with_name_key(key).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("no challenge player{} slot", index + 1),
                )
            })?;
            // The slot sides are not staged skirmish sides (the saved map
            // sides are copied explicitly above), so give each AI slot the
            // skirmish AI retail's challenge slots get.
            players.players[player].set_player_type(PlayerType::Computer, true, false);
            opponents.push(player);
        }
    }
    let local_player = &players.players[local];
    eprintln!(
        "assembly: map {map_name}, {} players, local {local} {} (side {}, type {:?}, human-side {:?}), difficulty {:?}",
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

    // Retail's initial network buildings: the challenge loop skips a locked
    // general (`reference/ea-GameLogic.cpp:1935-2002`,
    // `reference/ea-ChallengeGenerals.cpp:156-169`).
    if challenge.is_some() {
        let mut start_slots =
            vec![
                NetworkStartSlot::from_player(&ctx, 0, local).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "player0 has no template")
                })?,
            ];
        for (index, &opponent) in opponents.iter().enumerate() {
            start_slots.push(
                NetworkStartSlot::from_player(&ctx, index + 1, opponent).ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("player{} has no template", index + 1),
                    )
                })?,
            );
        }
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
    // (`reference/ea-GameLogic.cpp:2097-2144`). With the campaign's `GC_`
    // sides replaced by slots, the placeholder `ThePlayer` usually stays in
    // the saved skirmish sides, so the original's fallback applies.
    if challenge.is_some() && stop.is_none() {
        let the_player_key = ctx.name_keys.name_to_key(b"ThePlayer");
        let civilian_key = ctx.name_keys.name_to_key(b"PlyrCivilian");
        let the_player = ctx.players.find_player_with_name_key(the_player_key);
        ctx.players
            .apply_challenge_relationships(ctx.teams, local, the_player, civilian_key);
    }

    let requested_frames: u32 = std::env::var("IRON_DUNES_FRAMES")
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
