//! `soak`: a whole skirmish, headless, the human seat played by
//! [`oxide_hour_tools::bot::Bot`] against a computer player, until the
//! game is decided or `--frames` pass. Prints one `soak` line: the outcome,
//! frames, logic milliseconds per frame (mean, p99, max), stalls (frames
//! over a second), the bot's counts and the final object totals. A panic
//! in the logic is caught and reported as `panic` with its message.
//!
//!   soak [--map <name>] [--faction <F>] [--ai-faction <F>]
//!        [--difficulty easy|normal|hard] [--frames <n>] [--seed <n>]

use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::{
    run_skirmish, InstallPaths, ScenarioOptions, Seat, SkirmishOptions,
};
use std::time::{Duration, Instant};

struct Args {
    map: Option<String>,
    faction: String,
    ai_faction: String,
    difficulty: i32,
    frames: u32,
    seed: u32,
}

fn parse() -> Result<Args, String> {
    let argv: Vec<String> = std::env::args().skip(1).collect();
    let mut a = Args {
        map: None,
        faction: "FactionAmerica".into(),
        ai_faction: "FactionAmerica".into(),
        difficulty: 2,
        frames: 40_000,
        seed: 0,
    };
    let mut i = 0;
    while i < argv.len() {
        let v = argv.get(i + 1).ok_or("a flag needs a value")?.clone();
        match argv[i].as_str() {
            "--map" => a.map = Some(v),
            "--faction" => a.faction = v,
            "--ai-faction" => a.ai_faction = v,
            "--difficulty" => {
                a.difficulty = match v.as_str() {
                    "easy" => 0,
                    "normal" => 1,
                    "hard" => 2,
                    _ => return Err("--difficulty is easy, normal or hard".into()),
                }
            }
            "--frames" => a.frames = v.parse().map_err(|e| format!("--frames: {e}"))?,
            "--seed" => a.seed = v.parse().map_err(|e| format!("--seed: {e}"))?,
            other => return Err(format!("unknown flag {other}")),
        }
        i += 2;
    }
    Ok(a)
}

#[derive(Default)]
struct Report {
    frames: u32,
    outcome: &'static str,
    logic: Vec<Duration>,
    human_objects: usize,
    computer_objects: usize,
    money: (u32, u32),
}

fn soak(args: &Args) -> Result<String, String> {
    let paths = InstallPaths::from_env().map_err(|e| e.to_string())?;
    let options = SkirmishOptions {
        scenario: ScenarioOptions {
            map: args.map.clone(),
            seed: args.seed,
            ..ScenarioOptions::default()
        },
        human: Seat {
            faction: args.faction.clone(),
            difficulty: None,
        },
        computer: Seat {
            faction: args.ai_faction.clone(),
            difficulty: Some(args.difficulty),
        },
    };
    let mut bot = Bot::new(BotConfig::for_difficulty(args.difficulty));
    let mut report = Report {
        outcome: "undecided",
        ..Report::default()
    };
    // The time between two calls, less the bot's own, is one logic frame.
    let mut last: Option<Instant> = None;
    let mut bot_time = Duration::ZERO;
    let started = Instant::now();
    let summary = run_skirmish(&paths, &options, |frame| {
        let entered = Instant::now();
        if let Some(t) = last {
            report.logic.push((entered - t).saturating_sub(bot_time));
        }
        let players = &frame.ctx.players;
        if players.is_defeated[frame.human] {
            report.outcome = "defeat";
        } else if players.single_alliance_remaining {
            report.outcome = "victory";
        }
        let count = |player: usize| {
            frame
                .list
                .registered
                .iter()
                .filter(|&&i| {
                    let o = &frame.list.objects[i];
                    let team = &frame.ctx.teams.teams[o.team];
                    frame.ctx.teams.prototypes[team.prototype].owner == player
                        && !o.effectively_dead
                })
                .count()
        };
        report.human_objects = count(frame.human);
        report.computer_objects = count(frame.computer);
        report.money = (
            frame.ctx.players.players[frame.human].money,
            frame.ctx.players.players[frame.computer].money,
        );
        report.frames = frame.ctx.frame;
        if report.outcome != "undecided" || frame.ctx.frame >= args.frames {
            return Ok(false);
        }
        bot.think(frame)?;
        if frame.ctx.frame % 5000 == 0 {
            eprintln!(
                "soak: frame {} ({:.0} s), objects {} vs {}, money {} vs {}, bot {:?}",
                frame.ctx.frame,
                started.elapsed().as_secs_f32(),
                report.human_objects,
                report.computer_objects,
                report.money.0,
                report.money.1,
                bot.stats
            );
        }
        let now = Instant::now();
        bot_time = now - entered;
        last = Some(now);
        Ok(true)
    })
    .map_err(|e| e.to_string())?;
    let mut times = report.logic.clone();
    times.sort();
    let ms = |d: Duration| d.as_secs_f64() * 1000.0;
    let mean = if times.is_empty() {
        0.0
    } else {
        times.iter().map(|&d| ms(d)).sum::<f64>() / times.len() as f64
    };
    let p99 = times
        .get(times.len().saturating_sub(1) * 99 / 100)
        .map_or(0.0, |&d| ms(d));
    let max = times.last().map_or(0.0, |&d| ms(d));
    let stalls = times.iter().filter(|d| d.as_secs_f64() > 1.0).count();
    let stop = summary
        .stop
        .as_ref()
        .map_or(String::from("none"), |(f, e)| format!("frame {f}: {e}"));
    Ok(format!(
        "soak\tmap {}\t{} vs {}\toutcome {}\tframes {}\tms/frame mean {mean:.2} p99 {p99:.2} max {max:.1}\tstalls {stalls}\tbot {:?}\tobjects {} vs {}\tmoney {} vs {}\tstop {stop}\twall {:.0}s",
        summary.map_name,
        args.faction,
        args.ai_faction,
        report.outcome,
        report.frames,
        bot.stats,
        report.human_objects,
        report.computer_objects,
        report.money.0,
        report.money.1,
        started.elapsed().as_secs_f32(),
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
    let handle = std::thread::Builder::new()
        .name("soak".into())
        .stack_size(256 << 20)
        .spawn(move || soak(&args));
    let joined = match handle {
        Ok(h) => h.join(),
        Err(e) => {
            eprintln!("soak: {e}");
            return std::process::ExitCode::FAILURE;
        }
    };
    match joined {
        Ok(Ok(line)) => {
            println!("{line}");
            std::process::ExitCode::SUCCESS
        }
        Ok(Err(e)) => {
            println!("soak\terror {e}");
            std::process::ExitCode::FAILURE
        }
        Err(panic) => {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default();
            println!("soak\tpanic {message}");
            std::process::ExitCode::FAILURE
        }
    }
}
