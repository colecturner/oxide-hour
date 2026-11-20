// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `craft-replay`: write a Zero Hour 1.04 `.rep` that retail can play,
//! with the human seat played by [`oxide_hour_tools::bot::Bot`] against one
//! computer player.
//!
//! The header is a retail recording's (`--template`): its version strings,
//! EXE and INI CRCs, original game mode, map (`M=`, `MC=`, `MS=`), money and
//! superweapon options are kept. The seed (`SD=`) and the slot list (`S=`)
//! are replaced by a human in slot 0 and a computer player in slot 1, and
//! the local player is slot 0. The template's commands are dropped.
//!
//! The game is then run by the port's replay playback (the same setup as
//! `oxide-hour-tools replay`), and before each frame the bot sees the game
//! and its messages are queued for that frame as recorded commands are.
//! Every message it sent is written with its frame, followed by
//! `MSG_CLEAR_GAME_DATA` on the last frame, which ends retail's playback.
//! The file has no `MSG_LOGIC_CRC` records: compare the oracle's per-frame
//! CRC log with the port's instead.
//!
//!   craft-replay --template <retail.rep> --out <new.rep>
//!       [--faction <F>] [--ai-faction <F>] [--ai easy|normal|hard]
//!       [--bot easy|normal|hard] [--seed <n>] [--frames <n>]
//!       [--start-frame <n>] [--human-pos <n>] [--ai-pos <n>]
//!       [--human-color <n>] [--ai-color <n>] [--name <text>]
//!       [--map <maps/name>] [--self-destruct <frame>:kill|transfer]
//!       [--kaiju <frame>]
//!
//! `--map` replaces the template's map with an installed one: `M=` gets
//! contents mask 03 (map and preview; the mask only drives file transfer),
//! `MC=` the file's `CRC::computeCRC` and `MS=` its size, as
//! `GameInfoToAsciiString` writes them (`GameInfo.cpp:914`).
//!
//! Faction names are `PlayerTemplate` names (`FactionAmerica`,
//! `FactionGLAToxinGeneral`, ...). `--faction observer` seats the human as
//! an observer (`PLAYERTEMPLATE_OBSERVER`) who sends nothing, for a game of
//! computers alone. `--frames` is the last frame; the run
//! stops a second after the game is decided.
//!
//! `--self-destruct` has the bot's player send `MSG_SELF_DESTRUCT` on that
//! frame and stop playing: `kill` (FALSE) destroys its units, as a surrender
//! does, and `transfer` (TRUE) hands them to a living ally, as leaving a
//! game does (`GameLogicDispatch.cpp`'s MSG_SELF_DESTRUCT). The computers
//! play on until one alliance is left.
//!
//! Not in retail: `--kaiju` has the bot's player summon the port's secret
//! unit on that frame (`oxide_hour_tools::bot::summon_kaiju`). Such a
//! replay plays only in this port.

use oxide_hour_formats::game_info::{
    parse_ascii_string_to_game_info_with, GameInfoLimits, GameInfoPaths,
};
use oxide_hour_formats::replay::{
    parse_replay_strict, parse_replay_strict_with, write_replay, ReplayCommand, ReplayFile,
};
use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::{load_game_data, InstallPaths};
use oxide_hour_tools::replay::game_info_limits;
use oxide_hour_tools::replay::{replay_command, run_replay_file, LiveSeat, ReplayOptions};
use std::path::PathBuf;

/// `MSG_CLEAR_GAME_DATA`.
const MSG_CLEAR_GAME_DATA: i32 = 27;
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::dispatch::economy::MSG_SELF_DESTRUCT;

struct Args {
    template: PathBuf,
    out: PathBuf,
    faction: String,
    ai_faction: String,
    ai: char,
    bot: i32,
    seed: u32,
    frames: u32,
    start_frame: u32,
    human_pos: i32,
    ai_pos: i32,
    human_color: i32,
    ai_color: i32,
    human_team: i32,
    ai_team: i32,
    /// More computer players: difficulty, faction, start position, team.
    extra: Vec<(char, String, i32, i32)>,
    name: String,
    /// A portable map path (`maps/seaside mutiny`) replacing the template's.
    map: Option<String>,
    /// The bot's player sends `MSG_SELF_DESTRUCT(transfer)` on this frame.
    self_destruct: Option<(u32, bool)>,
    /// Not in retail: `--kaiju FRAME`, the bot summons the secret unit.
    kaiju: Option<u32>,
}

fn difficulty(value: &str) -> Result<i32, String> {
    match value {
        "easy" => Ok(0),
        "normal" => Ok(1),
        "hard" => Ok(2),
        _ => Err("a difficulty is easy, normal or hard".into()),
    }
}

fn parse() -> Result<Args, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        template: PathBuf::new(),
        out: PathBuf::new(),
        faction: "FactionAmerica".into(),
        ai_faction: "FactionChina".into(),
        ai: 'H',
        bot: 2,
        seed: 1,
        frames: 20_000,
        start_frame: 30,
        human_pos: 0,
        ai_pos: 1,
        human_color: 0,
        ai_color: 1,
        human_team: -1,
        ai_team: -1,
        extra: Vec::new(),
        name: "Bot".into(),
        map: None,
        self_destruct: None,
        kaiju: None,
    };
    let int = |flag: &str, v: &str| v.parse::<i32>().map_err(|e| format!("{flag}: {e}"));
    let mut i = 0;
    while i < argv.len() {
        let v = argv.get(i + 1).ok_or("a flag needs a value")?.clone();
        match argv[i].as_str() {
            "--template" => a.template = v.into(),
            "--out" => a.out = v.into(),
            "--faction" => a.faction = v,
            "--ai-faction" => a.ai_faction = v,
            "--ai" => a.ai = ['E', 'M', 'H'][difficulty(&v)? as usize],
            "--bot" => a.bot = difficulty(&v)?,
            "--seed" => a.seed = v.parse().map_err(|e| format!("--seed: {e}"))?,
            "--frames" => a.frames = v.parse().map_err(|e| format!("--frames: {e}"))?,
            "--start-frame" => {
                a.start_frame = v.parse().map_err(|e| format!("--start-frame: {e}"))?
            }
            "--human-pos" => a.human_pos = int("--human-pos", &v)?,
            "--ai-pos" => a.ai_pos = int("--ai-pos", &v)?,
            "--human-color" => a.human_color = int("--human-color", &v)?,
            "--ai-color" => a.ai_color = int("--ai-color", &v)?,
            "--name" => a.name = v,
            "--map" => a.map = Some(v),
            "--self-destruct" => {
                let (frame, how) = v
                    .split_once(':')
                    .ok_or("--self-destruct takes <frame>:kill|transfer")?;
                let frame = frame.parse().map_err(|e| format!("--self-destruct: {e}"))?;
                let transfer = match how {
                    "kill" => false,
                    "transfer" => true,
                    _ => return Err("--self-destruct takes <frame>:kill|transfer".into()),
                };
                a.self_destruct = Some((frame, transfer));
            }
            "--kaiju" => a.kaiju = Some(v.parse().map_err(|e| format!("--kaiju: {e}"))?),
            "--human-team" => a.human_team = int("--human-team", &v)?,
            "--ai-team" => a.ai_team = int("--ai-team", &v)?,
            "--extra" => {
                let f: Vec<&str> = v.split(',').collect();
                if f.len() != 4 {
                    return Err("--extra takes easy|normal|hard,<faction>,<pos>,<team>".into());
                }
                a.extra.push((
                    ['E', 'M', 'H'][difficulty(f[0])? as usize],
                    f[1].to_string(),
                    int("--extra", f[2])?,
                    int("--extra", f[3])?,
                ));
            }
            other => return Err(format!("unknown flag {other}")),
        }
        i += 2;
    }
    if a.template.as_os_str().is_empty() || a.out.as_os_str().is_empty() {
        return Err("craft-replay needs --template <retail.rep> and --out <new.rep>".into());
    }
    Ok(a)
}

/// The `PlayerTemplate` index of each name, in the store's order, and the
/// store sizes the crafted `GameInfo` is checked against.
fn template_indices(
    paths: &InstallPaths,
    names: &[&str],
) -> Result<(Vec<i32>, GameInfoLimits), String> {
    let mut fs = paths.open_file_system().map_err(|e| e.to_string())?;
    let data = load_game_data(&mut fs).map_err(|e| e.to_string())?;
    let all: Vec<String> = data
        .player_templates
        .templates
        .iter()
        .map(|t| {
            String::from_utf8_lossy(data.name_keys.key_to_name(t.name_key).unwrap_or_default())
                .into_owned()
        })
        .collect();
    let indices = names
        .iter()
        .map(|name| {
            all.iter()
                .position(|t| t.eq_ignore_ascii_case(name))
                .map(|i| i as i32)
                .ok_or_else(|| format!("no PlayerTemplate {name}; the store has {all:?}"))
        })
        .collect::<Result<_, _>>()?;
    Ok((indices, game_info_limits(&data)))
}

/// `MapUtil.cpp` `calcCRC`: `CRC::computeCRC` over the whole map file.
fn map_crc(bytes: &[u8]) -> u32 {
    let mut crc = 0u32;
    for &b in bytes {
        let hi = crc >> 31;
        crc = (crc << 1).wrapping_add(u32::from(b)).wrapping_add(hi);
    }
    crc
}

/// The `M=` value, CRC and size of an installed map.
fn map_fields(paths: &InstallPaths, portable: &str) -> Result<(String, u32, usize), String> {
    let mut fs = paths.open_file_system().map_err(|e| e.to_string())?;
    let value = format!("03{}", portable.to_ascii_lowercase());
    let mut bytes = Vec::new();
    fs.copy_replay_map(value.as_bytes(), &mut bytes)
        .map_err(|e| e.to_string())?
        .ok_or_else(|| format!("no map {portable}"))?;
    Ok((value, map_crc(&bytes), bytes.len()))
}

/// The template's `GameInfo` string with `SD=` and `S=` replaced, every
/// other key kept in order (`GameInfoToAsciiString`'s layout).
fn game_options(
    template: &[u8],
    seed: u32,
    slots: &str,
    map: Option<&(String, u32, usize)>,
) -> Vec<u8> {
    let text = String::from_utf8_lossy(template);
    let mut out = String::new();
    for field in text.split(';').filter(|f| !f.is_empty()) {
        let key = field.split('=').next().unwrap_or_default();
        if let (Some((m, crc, size)), "M" | "MC" | "MS") = (map, key) {
            match key {
                "M" => out.push_str(&format!("M={m};")),
                "MC" => out.push_str(&format!("MC={crc:X};")),
                _ => out.push_str(&format!("MS={size};")),
            }
        } else if field.starts_with("SD=") {
            out.push_str(&format!("SD={seed};"));
        } else if field.starts_with("S=") {
            out.push_str(&format!("S={slots};"));
        } else {
            out.push_str(field);
            out.push(';');
        }
    }
    out.into_bytes()
}

fn craft(args: &Args) -> Result<String, String> {
    let paths = InstallPaths::from_env().map_err(|e| e.to_string())?;
    let bytes = std::fs::read(&args.template).map_err(|e| e.to_string())?;
    let template = parse_replay_strict(&bytes).map_err(|e| e.to_string())?;
    let observer = args.faction.eq_ignore_ascii_case("observer");
    let mut names: Vec<&str> = vec![if observer {
        "FactionAmerica"
    } else {
        &args.faction
    }];
    names.push(&args.ai_faction);
    names.extend(args.extra.iter().map(|e| e.1.as_str()));
    let (mut indices, limits) = template_indices(&paths, &names)?;
    if observer {
        indices[0] = oxide_hour_formats::game_info::PLAYERTEMPLATE_OBSERVER;
    }
    // Human: name, IP, port, accepted and has-map, color, template, start
    // position, team, NAT behaviour; computer: difficulty, color, template,
    // start position, team (`GameInfo.cpp:940-985`).
    let mut slots = format!(
        "H{},1A000001,8088,TT,{},{},{},{},1:C{},{},{},{},{}:",
        args.name,
        args.human_color,
        indices[0],
        args.human_pos,
        args.human_team,
        args.ai,
        args.ai_color,
        indices[1],
        args.ai_pos,
        args.ai_team
    );
    for (i, (d, _, pos, team)) in args.extra.iter().enumerate() {
        let color = 2 + i as i32;
        slots.push_str(&format!("C{d},{color},{},{pos},{team}:", indices[2 + i]));
    }
    for _ in 2 + args.extra.len()..8 {
        slots.push_str("X:");
    }
    let mut header = template.header.clone();
    let map = match &args.map {
        Some(m) => Some(map_fields(&paths, m)?),
        None => None,
    };
    header.game_options = game_options(&header.game_options, args.seed, &slots, map.as_ref());
    header.game_info = parse_ascii_string_to_game_info_with(
        &header.game_options,
        limits,
        &GameInfoPaths::default(),
    );
    if header.game_info.is_none() {
        return Err(format!(
            "the crafted GameInfo does not parse: {}",
            String::from_utf8_lossy(&header.game_options)
        ));
    }
    header.local_player_index = 0;
    header.desync_game = false;
    header.quit_early = false;
    header.player_disconnections = Default::default();
    let base = ReplayFile {
        header: header.clone(),
        commands: Vec::new(),
    };

    let mut bot = Bot::new(BotConfig::for_difficulty(args.bot));
    let mut human_player = 0i32;
    let mut outcome = "undecided";
    let mut end = args.frames;
    let mut hook = |frame: &mut oxide_hour_tools::headless::LiveFrame<'_, '_>| {
        let now = frame.ctx.frame;
        human_player = frame.human as i32;
        // A defeated bot stops playing, but the computers play on (to the
        // frame limit) until one alliance is left.
        let players = &frame.ctx.players;
        if !observer && outcome == "undecided" && players.is_defeated[frame.human] {
            outcome = "defeat";
        }
        if end == args.frames && players.single_alliance_remaining {
            if outcome == "undecided" {
                outcome = "victory";
            }
            end = end.min(now + 30);
        }
        if now >= end {
            return Ok(false);
        }
        if let Some((at, transfer)) = args.self_destruct {
            if !observer && now == at && outcome == "undecided" {
                let mut m = GameMessage::new(MSG_SELF_DESTRUCT, human_player);
                m.append_boolean_argument(transfer);
                frame.commands.append(m);
                outcome = if transfer { "quit" } else { "surrender" };
            }
        }
        if !observer && args.kaiju == Some(now) && outcome == "undecided" {
            let game = oxide_hour_tools::kaiju::KaijuGame::Skirmish;
            if !oxide_hour_tools::bot::summon_kaiju(frame, game) {
                eprintln!("craft: frame {now}, no command center to summon by");
            }
        }
        if !observer && now >= args.start_frame && outcome == "undecided" {
            bot.think(frame)?;
        }
        if now.is_multiple_of(5000) {
            eprintln!("craft: frame {now}, bot {:?}", bot.stats);
        }
        Ok(true)
    };
    let mut seat = LiveSeat {
        human_slot: 0,
        computer_slot: 1,
        hook: &mut hook,
        recorded: Vec::new(),
    };
    let options = ReplayOptions {
        frames: Some(args.frames + 1),
        user_data_root: oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
            .map(PathBuf::from)
            .filter(|root| root.join("Maps").is_dir()),
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let summary = run_replay_file(
        &paths,
        &base,
        &options,
        &mut |_, _, _| Ok(true),
        Some(&mut seat),
    )
    .map_err(|e| e.to_string())?;
    if let Some((frame, error)) = &summary.stop {
        return Err(format!("the port stopped at frame {frame}: {error}"));
    }
    let recorded = std::mem::take(&mut seat.recorded);
    drop(seat);
    let mut commands: Vec<ReplayCommand> = recorded.iter().map(replay_command).collect();
    commands.push(ReplayCommand::new(
        end,
        MSG_CLEAR_GAME_DATA,
        human_player,
        Vec::new(),
    ));
    header.frame_duration = end;
    let file = ReplayFile { header, commands };
    let written = write_replay(&file);
    // The file must read back as playback reads it.
    let reread = parse_replay_strict_with(&written, limits).map_err(|e| e.to_string())?;
    if reread != file {
        return Err("the written replay does not read back unchanged".into());
    }
    std::fs::write(&args.out, &written).map_err(|e| e.to_string())?;
    Ok(format!(
        "craft\t{}\tmap {}\t{} vs {} ({})\tseed {}\toutcome {outcome}\tend frame {end}\tcommands {}\tbot {:?}\tGameInfo {}",
        args.out.display(),
        summary.map_name,
        args.faction,
        args.ai_faction,
        args.ai,
        args.seed,
        file.commands.len(),
        bot.stats,
        String::from_utf8_lossy(&file.header.game_options)
    ))
}

fn main() -> std::process::ExitCode {
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    // The logic recurses deeply; give it the viewer's stack.
    let joined = std::thread::Builder::new()
        .name("craft".into())
        .stack_size(256 << 20)
        .spawn(move || craft(&args))
        .map(|h| h.join());
    match joined {
        Ok(Ok(Ok(line))) => {
            println!("{line}");
            std::process::ExitCode::SUCCESS
        }
        Ok(Ok(Err(e))) => {
            eprintln!("craft-replay: {e}");
            std::process::ExitCode::FAILURE
        }
        Ok(Err(_)) => {
            eprintln!("craft-replay: the logic panicked");
            std::process::ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("craft-replay: {e}");
            std::process::ExitCode::FAILURE
        }
    }
}
