// The stock skirmish attack-wave flag on Winding River. The retail script
// engine evaluates a side's scripts, then its active non-subroutine groups,
// in file order (`reference/ea-ScriptEngine.cpp:5578-5595`); a group's
// scripts run in file order through `executeScripts`
// (`reference/ea-ScriptEngine.cpp:7677-7688`). The stock `USA Attack Waves1`
// group therefore runs before `USA Generic Attack1`, so the wave execute
// script's `_LAUNCH_ATTACK` flag is visible to the generic attack scripts in
// the same update. The execute script also starts its one-frame
// `_TIMER_AWFLAG_TURNOFF` timer, and `Reset Attack Flag` waits for the flag
// and that timer to expire (`reference/ea-ScriptEngine.cpp:6718-6733`), so
// the reset cannot clear the flag on the frame it was set. This opt-in test
// runs the real Winding River map and the stock
// `Data\Scripts\SkirmishScripts.scb` for 60,000 frames and asserts the flag
// was set at wave 4, `_ATTACK_WAVE1` reached 4, and an AI team entered an
// attack state.
use oxide_hour_core::dict::{Dict, DictValue};
use oxide_hour_core::random::Random;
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
    AiKind, NewGameContext, PlayerList, PlayerType, VICTORY_NOBUILDINGS,
};
use oxide_hour_logic::team::TeamFactory;
use oxide_hour_logic::terrain::Terrain;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_map::logical::LogicalMap;
use oxide_hour_map::script::{
    Condition, Parameter, Script, ScriptAction, ScriptGroup, ScriptList, ScriptTemplateKeys,
};
use oxide_hour_map::script_templates::{action, condition, parameter};
use oxide_hour_map::terrain_logic::TerrainLogic;
use std::io;
use std::path::Path;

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

/// `AIStateMachine::isInAttackState` for the port's states: a direct attack,
/// or a state whose attack sub-machine is in one. `FollowWaypointPath` counts
/// only as the attack-follow variant with a live attack sub-machine
/// (`reference/ea-AIStateMachine.h:693`); plain following has none. `Guard`
/// counts the same way (`reference/ea-AIStates.cpp:6671-6678`), as do `Hunt`
/// and `AttackMoveTo`.
fn object_in_attack_state(list: &ObjectList, object: usize) -> bool {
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
        Some(AiStateId::FollowWaypointPath(state)) => state.attack_follow && state.attack.is_some(),
        Some(AiStateId::Guard(state)) => state.attack.is_some(),
        _ => false,
    }
}

fn ai_in_attack_state(ctx: &NewObjectContext<'_>, list: &ObjectList, player: usize) -> bool {
    (0..list.objects.len()).any(|object| {
        list.is_live(object)
            && object_owned_by(ctx, list, object, player)
            && object_in_attack_state(list, object)
    })
}

/// An active instance of one of the player's teams with a live member in an
/// attack state. The script wave logic (`USA Attack Sequence Center`) starts
/// a team sequential script that moves the team along the approach path and
/// hunts; either an `Attack`/`Hunt`/`AttackMoveTo` member or an attack-follow
/// `FollowWaypointPath`/`Guard` member is the scripted attack under way.
fn ai_team_in_attack_state(ctx: &NewObjectContext<'_>, list: &ObjectList, player: usize) -> bool {
    ctx.players.players[player]
        .team_prototypes
        .iter()
        .flat_map(|&prototype| ctx.teams.prototypes[prototype].instances.iter().copied())
        .any(|team| {
            let team = &ctx.teams.teams[team];
            team.active
                && team
                    .members
                    .iter()
                    .any(|&member| list.is_live(member) && object_in_attack_state(list, member))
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

fn slot(
    keys: &mut oxide_hour_core::name_key::NameKeyGenerator,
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

/// The archive entry of the stock Winding River map.
fn find_map(game: &Path, base: Option<&Path>) -> io::Result<(String, Vec<u8>)> {
    let wanted = "winding river";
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
                || !name.to_ascii_lowercase().contains(wanted)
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
    Err(io::Error::new(
        io::ErrorKind::NotFound,
        format!("no stock map matching {wanted:?} in {}", game.display()),
    ))
}

#[test]
fn attack_wave_flag_is_set_and_the_ai_attacks_on_winding_river() -> io::Result<()> {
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
    // The occupied computer slot is start index 1. The map's own civilian
    // side is also a computer, so find the slot by its start index rather
    // than taking the first skirmish AI in the list.
    let computer = (0..players.player_count)
        .find(|&p| players.players[p].mp_start_index == 1)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no computer slot"))?;
    assert_eq!(players.players[computer].player_type, PlayerType::Computer);
    // Retail gives an `AISkirmishPlayer` only to the occupied computer slot:
    // both occupied slots are skirmish-marked, but the human gets no AI, the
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
    // The map's civilian side carries no skirmish mark, so retail leaves it
    // a campaign computer (`reference/ea-Player.cpp:768-787`,
    // `reference/ea-AI.cpp:927`). Naming it here keeps the exact-one check
    // from accepting a civilian that lost its type or AI.
    let civilians: Vec<_> = (0..players.player_count)
        .filter(|&p| players.players[p].side == b"Civilian")
        .collect();
    assert_eq!(
        civilians.len(),
        1,
        "the map must have exactly one civilian player, found {civilians:?}"
    );
    let civilian = civilians[0];
    assert_eq!(
        players.players[civilian].player_type,
        PlayerType::Computer,
        "the map's civilian must stay a computer"
    );
    assert_eq!(
        players.players[civilian].ai.as_ref().map(|ai| ai.kind),
        Some(AiKind::Campaign),
        "the map's civilian computer must stay campaign"
    );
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

    // `GameLogic::startNewGame` places every occupied slot's starting
    // network building and units after the map's objects and before the
    // initial partition update and `PlayerList::newMap`
    // (`reference/ea-GameLogic.cpp:1935-2002`, `:2084`, `:2095`). The slot
    // values are the ones `Player::initFromDict` staged: the multiplayer
    // start index and the player template.
    let start_slots = [
        NetworkStartSlot::from_player(&ctx, 0, player0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "player0 has no template"))?,
        NetworkStartSlot::from_player(&ctx, 1, computer).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                "the computer slot has no template",
            )
        })?,
    ];
    let mut start_buildings = Vec::new();
    for &slot in &start_slots {
        start_buildings.push(place_network_buildings_for_player(
            &mut list,
            &mut ctx,
            &logic.waypoints,
            slot,
        )?);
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
            // (`reference/ea-AISkirmishPlayer.cpp:1075-1106`). The America
            // side list holds one command-center entry; `adjustBuildList`
            // marks it initially built after using the placed starting
            // command center as the base anchor.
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

    // The stock wave scripts first set `_ATTACK_WAVE1` from the escalation
    // counter and execute wave 1 within a few minutes of game time; the
    // 60,000-frame acceptance gives the later waves and their approach paths
    // room to start. The frame count is a port observation, not a retail
    // trace.
    let requested_frames: u32 = 60_000;
    // `update_objects` keeps the frame when a script freezes time, so count
    // the calls and assert that every iteration advanced the frame. The
    // stock skirmish scripts do not freeze; otherwise a freeze could let a
    // short run satisfy the iteration count of a much longer request.
    let mut updates = 0;
    // Every frame the wave execute script sets `_LAUNCH_ATTACK1`, with the
    // wave and escalation counters it was set at and whether the generic
    // attack group queued its `USA Attack Enemy Base` sequence that frame.
    // Recording only the first launch would let a broken wave-4 execute
    // script pass on the earlier wave-1 launch.
    let mut launches: Vec<(u32, i32, i32, bool)> = Vec::new();
    let mut first_attack_frame: Option<u32> = None;
    let mut attack_team_frame: Option<u32> = None;
    let mut max_attack_wave = 0;
    let mut max_escalation = 0;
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
            // recorded at the frame the update advanced to.
            if let Some(engine) = list.scripts.as_ref() {
                let attack_wave = engine.counter(b"_ATTACK_WAVE1").unwrap_or(0);
                let escalation = engine.counter(b"_ESCALATION1").unwrap_or(0);
                max_attack_wave = max_attack_wave.max(attack_wave);
                max_escalation = max_escalation.max(escalation);
                if engine.flag(b"_LAUNCH_ATTACK1") == Some(true) {
                    let sequence_queued = engine
                        .sequential_scripts
                        .iter()
                        .any(|seq| seq.script.name.starts_with(b"USA Attack Enemy Base"));
                    launches.push((ctx.frame, attack_wave, escalation, sequence_queued));
                }
            }
            if first_attack_frame.is_none() && ai_in_attack_state(&ctx, &list, computer) {
                first_attack_frame = Some(ctx.frame);
            }
            if attack_team_frame.is_none() && ai_team_in_attack_state(&ctx, &list, computer) {
                attack_team_frame = Some(ctx.frame);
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
    // The 60,000-frame run of the retail start order builds well past the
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
    // The attack-wave contract on Winding River: the stock scripts must reach
    // wave 4, set `_LAUNCH_ATTACK1` in the wave-4 execute script, and the AI
    // must have an active team with live members in an attack state. The flag
    // is observable only on the frame the wave execute script sets it;
    // `Reset Attack Flag` clears it on the next update because its one-frame
    // timer has then expired.
    assert!(
        max_attack_wave >= 4,
        "the stock skirmish scripts reached only _ATTACK_WAVE1 {max_attack_wave} in {requested_frames} frames"
    );
    assert!(
        max_escalation >= 100,
        "the stock skirmish scripts reached only _ESCALATION1 {max_escalation} in {requested_frames} frames"
    );
    let first_launch = launches
        .first()
        .copied()
        .unwrap_or_else(|| panic!("_LAUNCH_ATTACK1 was never set in {requested_frames} frames"));
    assert!(
        first_launch.3,
        "no AI team queued a USA Attack Enemy Base sequence on the first _LAUNCH_ATTACK1 frame: {first_launch:?}; launches: {launches:?}"
    );
    let wave_four_launch = launches
        .iter()
        .copied()
        .find(|&(_, wave, _, _)| wave >= 4)
        .unwrap_or_else(|| {
            panic!(
                "_LAUNCH_ATTACK1 was never set while _ATTACK_WAVE1 was at least 4 in {requested_frames} frames; launches: {launches:?}"
            )
        });
    assert!(
        wave_four_launch.3,
        "no AI team queued a USA Attack Enemy Base sequence on the wave-4 _LAUNCH_ATTACK1 frame: {wave_four_launch:?}; launches: {launches:?}"
    );
    let first_attack_frame = first_attack_frame.unwrap_or_else(|| {
        panic!("the skirmish AI never entered an Attack/Hunt/AttackMoveTo/FollowWaypointPath/Guard attack state in {requested_frames} frames")
    });
    let attack_team_frame = attack_team_frame.unwrap_or_else(|| {
        panic!("no active AI team with a live member entered an Attack/Hunt/AttackMoveTo/FollowWaypointPath/Guard attack state in {requested_frames} frames")
    });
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
    let launch_summary: Vec<_> = launches
        .iter()
        .map(|&(frame, wave, escalation, sequence)| {
            format!("{frame}:wave {wave}/escalation {escalation}/sequence {sequence}")
        })
        .collect();
    eprintln!(
        "attack waves: launches [{}], first launch {first_launch:?}, wave-4 launch {wave_four_launch:?}, _ATTACK_WAVE1 reached {max_attack_wave}, _ESCALATION1 reached {max_escalation}, first AI attack state {first_attack_frame}, first active AI team attack state {attack_team_frame}; {} active AI teams with live members",
        launch_summary.join(", "),
        active_ai_teams.len()
    );
    // The real skirmish assembles and places the map. The exact-one
    // assertion is the retail requirement documented at the top: both
    // occupied slots are marked, only the computer gets the skirmish AI,
    // and the map's civilian stays a campaign computer.
    assert_eq!(
        skirmish_ais.as_slice(),
        &[computer],
        "only the occupied computer slot may use AISkirmishPlayer; the map's civilian computer must stay campaign"
    );
    Ok(())
}

fn test_parameter(parameter_type: i32, int: i32, string: &[u8]) -> Parameter {
    Parameter {
        parameter_type,
        initialized: true,
        int,
        real: 0.0,
        string: string.to_vec(),
        coord: [0.0; 3],
        object_status: 0,
    }
}

fn test_condition(condition_type: i32, parameters: Vec<Parameter>) -> Condition {
    Condition {
        condition_type,
        parameters,
    }
}

fn test_action(action_type: i32, parameters: Vec<Parameter>) -> ScriptAction {
    ScriptAction {
        action_type,
        parameters,
    }
}

fn test_script(
    name: &[u8],
    is_one_shot: bool,
    or_conditions: Vec<Vec<Condition>>,
    actions: Vec<ScriptAction>,
) -> Script {
    Script {
        name: name.to_vec(),
        comment: Vec::new(),
        condition_comment: Vec::new(),
        action_comment: Vec::new(),
        is_active: true,
        is_one_shot,
        easy: true,
        normal: true,
        hard: true,
        is_subroutine: false,
        delay_evaluation_seconds: 0,
        or_conditions,
        actions,
        false_actions: Vec::new(),
    }
}

/// `ScriptEngine::update` runs a side's scripts, then its active
/// non-subroutine groups in file order (`reference/ea-ScriptEngine.cpp:
/// 5584-5593`), and a group's scripts in file order
/// (`reference/ea-ScriptEngine.cpp:7677-7688`). The stock
/// `USA Attack Waves1` group therefore runs before `USA Generic Attack1`.
/// Its execute script sets the flag and starts the one-frame
/// `_TIMER_AWFLAG_TURNOFF` timer; the reset needs the flag and the expired
/// timer (`reference/ea-ScriptEngine.cpp:6718-6733`), so the later group's
/// reader sees the flag on the set frame and the reset clears it on the next
/// update.
#[test]
fn group_scripts_in_file_order_read_the_flag_before_the_reset() {
    let flag = b"_LAUNCH_ATTACK";
    let turnoff = b"_TIMER_AWFLAG_TURNOFF";
    let flag_is = |value: i32| {
        test_condition(
            condition::FLAG,
            vec![
                test_parameter(parameter::FLAG, 0, flag),
                test_parameter(parameter::BOOLEAN, value, b""),
            ],
        )
    };
    let scripts = ScriptList {
        scripts: Vec::new(),
        groups: vec![
            ScriptGroup {
                name: b"USA Attack Waves1".to_vec(),
                is_active: true,
                is_subroutine: false,
                scripts: vec![
                    test_script(
                        b"Execute",
                        true,
                        vec![vec![test_condition(condition::CONDITION_TRUE, Vec::new())]],
                        vec![
                            test_action(
                                action::SET_FLAG,
                                vec![
                                    test_parameter(parameter::FLAG, 0, flag),
                                    test_parameter(parameter::BOOLEAN, 1, b""),
                                ],
                            ),
                            test_action(
                                action::SET_TIMER,
                                vec![
                                    test_parameter(parameter::COUNTER, 0, turnoff),
                                    test_parameter(parameter::INT, 1, b""),
                                ],
                            ),
                        ],
                    ),
                    test_script(
                        b"Reset",
                        false,
                        vec![vec![
                            flag_is(1),
                            test_condition(
                                condition::TIMER_EXPIRED,
                                vec![test_parameter(parameter::COUNTER, 0, turnoff)],
                            ),
                        ]],
                        vec![test_action(
                            action::SET_FLAG,
                            vec![
                                test_parameter(parameter::FLAG, 0, flag),
                                test_parameter(parameter::BOOLEAN, 0, b""),
                            ],
                        )],
                    ),
                ],
            },
            ScriptGroup {
                name: b"USA Generic Attack1".to_vec(),
                is_active: true,
                is_subroutine: false,
                scripts: vec![test_script(
                    b"Read",
                    false,
                    vec![vec![flag_is(1)]],
                    vec![test_action(
                        action::SET_COUNTER,
                        vec![
                            test_parameter(parameter::COUNTER, 0, b"read_flag"),
                            test_parameter(parameter::INT, 1, b""),
                        ],
                    )],
                )],
            },
        ],
    };

    let mut data = GameData::default();
    let mut keys = std::mem::take(&mut data.name_keys);
    let mut players = PlayerList::new(&mut keys);
    let mut teams = TeamFactory::default();
    let mut random = Random::new(0);
    let mut list = ObjectList::default();
    list.scripts = Some(oxide_hour_logic::script_engine::new_map(
        &teams,
        &mut keys,
        &mut random,
        &[Some(&scripts)],
    ));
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
        force_idle_frames: 0,
        base_value_per_supply_box: 0,
        max_tunnel_capacity: 0,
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
    oxide_hour_logic::script_engine::update(&mut list, &mut ctx).unwrap();

    let engine = list.scripts.as_ref().expect("the script engine");
    assert_eq!(
        engine.counter(b"read_flag"),
        Some(1),
        "the later generic group must observe the flag the attack-wave group set"
    );
    assert_eq!(
        engine.flag(flag),
        Some(true),
        "the reset must wait for its one-frame turnoff timer to expire"
    );

    oxide_hour_logic::script_engine::update(&mut list, &mut ctx).unwrap();
    let engine = list.scripts.as_ref().expect("the script engine");
    assert_eq!(
        engine.flag(flag),
        Some(false),
        "the reset clears the flag once the turnoff timer has expired"
    );
    assert_eq!(
        engine.counter(b"read_flag"),
        Some(1),
        "the reader in the later group must not run after the flag was cleared"
    );
}
