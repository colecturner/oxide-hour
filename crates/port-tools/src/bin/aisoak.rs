//! `aisoak`: a skirmish of computer players only, watched from an observer
//! seat, headless, until one alliance remains or `--frames` pass. Prints one
//! `aisoak` line: the outcome, frames, logic milliseconds per frame, the
//! stop (an unported path or error) and, per player, its faction, whether it
//! was defeated and how many distinct object templates it fielded. With
//! `--templates`, each player's templates follow, one line each.
//!
//!   aisoak --map <portable map path> --factions <F,F,...>
//!          [--teams <t,t,...>] [--difficulty easy|normal|hard]
//!          [--frames <n>] [--seed <n>] [--templates]
//!          [--every <n>] [--frame-times <file>]
//!
//! Factions are PlayerTemplate names (FactionAmericaArmorGeneral...);
//! `--teams` gives each its team number (default: every player alone).
//! Every `--every` frames (default 10000) it reports the time per frame
//! since the last report and what each player has fielded so far;
//! `--frame-times` writes each frame's logic milliseconds, one
//! `frame ms` line per frame. `--frame-marker` keeps the number of the
//! frame about to run in a file (eight ASCII digits), so a stack sampler
//! can tell which frame each sample caught.

use iron_dunes_formats::game_info::{GameInfo, GameSlot, SlotState};
use iron_dunes_formats::ini::XferCrc;
use iron_dunes_logic::art::object_crc::crc_object_list;
use iron_dunes_tools::headless::{run_skirmish_game, InstallPaths, SkirmishGame};
use std::collections::{BTreeMap, BTreeSet};
use std::time::{Duration, Instant};

struct Args {
    map: String,
    factions: Vec<String>,
    teams: Vec<i32>,
    state: SlotState,
    frames: u32,
    seed: i32,
    templates: bool,
    every: u32,
    frame_times: Option<String>,
    frame_marker: Option<String>,
}

fn parse() -> Result<Args, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        map: String::new(),
        factions: Vec::new(),
        teams: Vec::new(),
        state: SlotState::BrutalAi,
        frames: 40_000,
        seed: 1,
        templates: false,
        every: 10_000,
        frame_times: None,
        frame_marker: None,
    };
    let mut i = 0;
    while i < argv.len() {
        if argv[i] == "--templates" {
            a.templates = true;
            i += 1;
            continue;
        }
        let v = argv.get(i + 1).ok_or("a flag needs a value")?.clone();
        match argv[i].as_str() {
            "--map" => a.map = v,
            "--factions" => a.factions = v.split(',').map(str::to_owned).collect(),
            "--teams" => {
                a.teams = v
                    .split(',')
                    .map(|t| t.parse().map_err(|e| format!("--teams: {e}")))
                    .collect::<Result<_, _>>()?
            }
            "--difficulty" => {
                a.state = match v.as_str() {
                    "easy" => SlotState::EasyAi,
                    "normal" => SlotState::MedAi,
                    "hard" => SlotState::BrutalAi,
                    _ => return Err("--difficulty is easy, normal or hard".into()),
                }
            }
            "--frames" => a.frames = v.parse().map_err(|e| format!("--frames: {e}"))?,
            "--seed" => a.seed = v.parse().map_err(|e| format!("--seed: {e}"))?,
            "--frame-times" => a.frame_times = Some(v),
            "--frame-marker" => a.frame_marker = Some(v),
            "--every" => {
                a.every = v.parse().map_err(|e| format!("--every: {e}"))?;
                if a.every == 0 {
                    return Err("--every must be positive".into());
                }
            }
            other => return Err(format!("unknown flag {other}")),
        }
        i += 2;
    }
    if a.map.is_empty() || a.factions.len() < 2 || a.factions.len() > 7 {
        return Err("--map and 2 to 7 --factions are required".into());
    }
    Ok(a)
}

fn run(args: &Args) -> Result<String, String> {
    let paths = InstallPaths::from_env().map_err(|e| e.to_string())?;
    // PlayerTemplate indices, as a shell slot names its faction.
    let mut fs = paths.open_file_system().map_err(|e| e.to_string())?;
    let mut ini = Vec::new();
    fs.copy(b"Data\\INI\\PlayerTemplate.ini", &mut ini)
        .map_err(|e| e.to_string())?;
    let names: Vec<String> = String::from_utf8_lossy(&ini)
        .lines()
        .filter_map(|line| {
            let line = line.split(';').next()?.trim();
            line.strip_prefix("PlayerTemplate")
                .filter(|rest| rest.starts_with(char::is_whitespace))
                .map(|rest| rest.trim().to_owned())
        })
        .collect();
    let mut game_info = GameInfo {
        map: args.map.to_ascii_lowercase().into_bytes(),
        seed: args.seed,
        starting_cash: 10000,
        ..GameInfo::default()
    };
    // Slot 0 watches; the computers take the next slots.
    game_info.slots[0] = GameSlot {
        state: SlotState::Player,
        name: "Observer".encode_utf16().collect(),
        player_template: -2,
        ..GameSlot::default()
    };
    for (i, faction) in args.factions.iter().enumerate() {
        let template = names
            .iter()
            .position(|n| n == faction)
            .ok_or_else(|| format!("no PlayerTemplate {faction}"))?;
        game_info.slots[i + 1] = GameSlot {
            state: args.state,
            player_template: template as i32,
            team_number: args.teams.get(i).copied().unwrap_or(-1),
            ..GameSlot::default()
        };
    }
    let game = SkirmishGame {
        game_info,
        local_slot: 0,
    };
    let mut fielded: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
    let mut slot_players: Vec<usize> = Vec::new();
    let mut defeated: Vec<bool> = Vec::new();
    let mut outcome = "undecided";
    let mut frames = 0;
    // The objects' and the random seed's CRCs every 30 frames, folded: two
    // runs that print the same value played the same game.
    let mut digest = XferCrc::new();
    let mut logic = Vec::new();
    let mut last: Option<Instant> = None;
    let mut logic_frames = Vec::new();
    let mut marker = match &args.frame_marker {
        Some(path) => Some(std::fs::File::create(path).map_err(|e| format!("{path}: {e}"))?),
        None => None,
    };
    let mut reported = 0;
    let started = Instant::now();
    let summary = run_skirmish_game(&paths, &game, |frame| {
        // From the end of the last callback: the frame's logic alone.
        let now = Instant::now();
        if let Some(t) = last {
            logic.push(now - t);
            logic_frames.push(frame.ctx.frame);
        }
        frames = frame.ctx.frame;
        let players = &frame.ctx.players;
        if slot_players.is_empty() {
            for slot in 1..=args.factions.len() {
                let key = frame
                    .ctx
                    .name_keys
                    .name_to_key(format!("player{slot}").as_bytes());
                slot_players.push(players.find_player_with_name_key(key).unwrap_or(0));
            }
        }
        defeated = slot_players
            .iter()
            .map(|&p| players.is_defeated[p])
            .collect();
        if frame.ctx.frame % 30 == 0 {
            let mut objects = XferCrc::new();
            crc_object_list(frame.list, frame.ctx.weapons, &mut objects);
            digest.xfer_u32(objects.crc());
            digest.xfer_u32(frame.ctx.random.seed_crc());
            for &i in &frame.list.registered {
                let o = &frame.list.objects[i];
                let team = &frame.ctx.teams.teams[o.team];
                let owner = frame.ctx.teams.prototypes[team.prototype].owner;
                if slot_players.contains(&owner) {
                    let name = &frame.ctx.things.templates[o.template].name;
                    fielded
                        .entry(owner)
                        .or_default()
                        .insert(String::from_utf8_lossy(name).into_owned());
                }
            }
        }
        if players.single_alliance_remaining {
            outcome = "decided";
            return Ok(false);
        }
        if frame.ctx.frame % args.every == 0 {
            // Each frame's time since the last report: `GameLogic::update`
            // and this callback, one entry per frame.
            let recent = &logic[reported.min(logic.len())..];
            let recent_ms: Vec<f64> = recent.iter().map(|d| d.as_secs_f64() * 1000.0).collect();
            reported = logic.len();
            eprintln!(
                "aisoak: frame {} ({:.0} s) ms/frame mean {:.2} max {:.1} since the last report",
                frame.ctx.frame,
                started.elapsed().as_secs_f32(),
                recent_ms.iter().sum::<f64>() / recent_ms.len().max(1) as f64,
                recent_ms.iter().copied().fold(0.0, f64::max)
            );
            // What has been fielded so far, for runs cut short by a timeout.
            let mut line = format!("aisoak-partial\tframe {}", frame.ctx.frame);
            for (i, faction) in args.factions.iter().enumerate() {
                let player = slot_players.get(i).copied().unwrap_or(0);
                let names = fielded.get(&player);
                line.push_str(&format!(
                    "\t{faction}{} templates {}",
                    if defeated.get(i).copied().unwrap_or(false) {
                        " (defeated)"
                    } else {
                        ""
                    },
                    names.map_or(0, BTreeSet::len)
                ));
                if args.templates {
                    for name in names.into_iter().flatten() {
                        line.push_str(&format!("\npartial-template\t{faction}\t{name}"));
                    }
                }
            }
            eprintln!("{line}");
        }
        let more = frame.ctx.frame < args.frames;
        if let Some(file) = marker.as_mut() {
            use std::io::{Seek, Write};
            file.seek(std::io::SeekFrom::Start(0))?;
            write!(file, "{:08}", frame.ctx.frame + 1)?;
        }
        last = Some(Instant::now());
        Ok(more)
    })
    .map_err(|e| e.to_string())?;
    if let Some(path) = &args.frame_times {
        let mut text = String::new();
        for (frame, time) in logic_frames.iter().zip(&logic) {
            text.push_str(&format!("{frame} {:.3}\n", time.as_secs_f64() * 1000.0));
        }
        std::fs::write(path, text).map_err(|e| format!("{path}: {e}"))?;
    }
    let mut times = logic;
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mean = if times.is_empty() {
        0.0
    } else {
        times.iter().map(|&d| ms(d)).sum::<f64>() / times.len() as f64
    };
    let max = times.last().map_or(0.0, |&d| ms(d));
    let stop = summary
        .stop
        .as_ref()
        .map_or(String::from("none"), |(f, e)| format!("frame {f}: {e}"));
    let mut line = format!(
        "aisoak\tmap {}\toutcome {outcome}\tframes {frames}\tms/frame mean {mean:.2} max {max:.1}\tstop {stop}\tcrc {:08X}\twall {:.0}s",
        summary.map_name,
        digest.crc(),
        started.elapsed().as_secs_f32()
    );
    for (i, faction) in args.factions.iter().enumerate() {
        let player = slot_players.get(i).copied().unwrap_or(0);
        line.push_str(&format!(
            "\t{faction}{} templates {}",
            if defeated.get(i).copied().unwrap_or(false) {
                " (defeated)"
            } else {
                ""
            },
            fielded.get(&player).map_or(0, BTreeSet::len)
        ));
    }
    if args.templates {
        for (i, faction) in args.factions.iter().enumerate() {
            let player = slot_players.get(i).copied().unwrap_or(0);
            for name in fielded.get(&player).into_iter().flatten() {
                line.push_str(&format!("\ntemplate\t{faction}\t{name}"));
            }
        }
    }
    Ok(line)
}

fn main() -> std::process::ExitCode {
    let args = match parse() {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{e}");
            return std::process::ExitCode::from(2);
        }
    };
    let handle = std::thread::Builder::new()
        .name("aisoak".into())
        .stack_size(256 << 20)
        .spawn(move || run(&args));
    let joined = match handle {
        Ok(h) => h.join(),
        Err(e) => {
            eprintln!("aisoak: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match joined {
        Ok(Ok(line)) => {
            println!("{line}");
            std::process::ExitCode::SUCCESS
        }
        Ok(Err(e)) => {
            println!("aisoak\terror {e}");
            std::process::ExitCode::FAILURE
        }
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            println!("aisoak\tpanic {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
