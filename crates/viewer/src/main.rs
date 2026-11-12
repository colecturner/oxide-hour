//! `iron-dunes-viewer`: play a retail replay headless and draw it from
//! above, piping the frames to `ffmpeg` (or writing PPM files), or watch it
//! live in a window.

mod models;
mod render3d;
mod scene;
mod terrain3d;
mod watch;
mod watch3d;

use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::replay::{run_replay_observed, ReplayOptions};
use iron_dunes_viewer::Image;
use scene::Canvas;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

const USAGE: &str = "\
Usage:
  iron-dunes-viewer replay <replay.rep> [--out <video.mp4>] [--ppm-dir <dir>]
      [--from <frame>] [--until <frame>] [--every <n>] [--speed <x>] [--scale <px per cell>]

Plays the replay headless (IRON_DUNES_INSTALL names the game,
IRON_DUNES_REPLAY_CORPUS the user-map root) and draws every <n>th logic
frame (default 2) from above: the shaded terrain, water in blue, and each
live object in its player's colour (structures as outlined squares, units
as discs, projectiles as dots). --out pipes the frames to ffmpeg as an
H.264 video playing at --speed times real time (default 1); --ppm-dir
writes one PPM per drawn frame instead. --scale is image pixels per map
cell (default 3). The run goes on past CRC mismatches.

  iron-dunes-viewer watch <replay.rep> [--from <frame>] [--scale <px per cell>]
      [--speed <x>] [--screenshot-after <frame> --screenshot <file.png|.ppm>]

Plays the replay in a window at 30 logic frames a second (frames before
--from run unpaced and undrawn; --scale defaults to 4). Space pauses, `.`
steps one frame while paused, + and - change the speed (0.25x to 16x),
the arrows or WASD pan, the mouse wheel zooms, Home resets the view and Esc
quits. --screenshot writes the window's picture once a frame at or after
--screenshot-after is shown, then quits.

  iron-dunes-viewer watch3d <replay.rep> [--from <frame>] [--speed <x>]
      [--height <camera height>] [--screenshot-after <frame> --screenshot <file.png|.ppm>]

Plays the replay in 3D (wgpu): the map's textured terrain under the game's
camera pitch, water, and every live object as a box in its player's
colour. WASD or the arrows pan, Q and E turn, the mouse wheel zooms, Home
resets the camera; Space, `.`, + and - and Esc as for watch.";

struct Args {
    replay: PathBuf,
    out: Option<PathBuf>,
    ppm_dir: Option<PathBuf>,
    from: u32,
    until: Option<u32>,
    every: u32,
    speed: f32,
    scale: f32,
}

/// The command line.
enum Mode {
    Replay(Args),
    Watch(watch::WatchArgs),
    Watch3d(watch3d::Watch3dArgs),
}

fn parse_args() -> Result<Mode, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("replay") if args.len() >= 2 => parse_replay(&args).map(Mode::Replay),
        Some("watch") if args.len() >= 2 => parse_watch(&args).map(Mode::Watch),
        Some("watch3d") if args.len() >= 2 => parse_watch3d(&args).map(Mode::Watch3d),
        _ => Err(USAGE.into()),
    }
}

fn number(args: &[String], i: usize) -> Result<f64, String> {
    let value = args.get(i + 1).ok_or(USAGE)?;
    value
        .parse::<f64>()
        .map_err(|e| format!("{}: {e}", args[i]))
}

fn parse_watch(args: &[String]) -> Result<watch::WatchArgs, String> {
    let mut parsed = watch::WatchArgs {
        replay: PathBuf::from(&args[1]),
        from: 0,
        scale: 4.0,
        speed: 1.0,
        screenshot_after: None,
        screenshot: None,
    };
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--from" => parsed.from = number(args, i)? as u32,
            "--scale" => parsed.scale = number(args, i)? as f32,
            "--speed" => parsed.speed = number(args, i)? as f32,
            "--screenshot-after" => parsed.screenshot_after = Some(number(args, i)? as u32),
            "--screenshot" => {
                parsed.screenshot = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?));
            }
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if parsed.speed <= 0.0 || parsed.scale <= 0.0 {
        return Err("--speed and --scale must be positive".into());
    }
    if parsed.screenshot.is_some() != parsed.screenshot_after.is_some() {
        return Err("--screenshot and --screenshot-after go together".into());
    }
    parsed.speed = watch::clamp_speed(parsed.speed);
    Ok(parsed)
}

fn parse_watch3d(args: &[String]) -> Result<watch3d::Watch3dArgs, String> {
    // `--height` is the camera's starting height; the rest is watch's.
    let mut rest = Vec::with_capacity(args.len());
    let mut height = None;
    let mut i = 0;
    while i < args.len() {
        if args[i] == "--height" {
            height = Some(number(args, i)? as f32);
            i += 2;
        } else {
            rest.push(args[i].clone());
            i += 1;
        }
    }
    let w = parse_watch(&rest)?;
    Ok(watch3d::Watch3dArgs {
        replay: w.replay,
        from: w.from,
        speed: w.speed,
        height: height.filter(|h| *h > 0.0),
        screenshot_after: w.screenshot_after,
        screenshot: w.screenshot,
    })
}

fn parse_replay(args: &[String]) -> Result<Args, String> {
    let mut parsed = Args {
        replay: PathBuf::from(&args[1]),
        out: None,
        ppm_dir: None,
        from: 0,
        until: None,
        every: 2,
        speed: 1.0,
        scale: 3.0,
    };
    let mut i = 2;
    while i < args.len() {
        let value = args.get(i + 1).ok_or(USAGE)?;
        match args[i].as_str() {
            "--out" => parsed.out = Some(PathBuf::from(value)),
            "--ppm-dir" => parsed.ppm_dir = Some(PathBuf::from(value)),
            "--from" => parsed.from = number(args, i)? as u32,
            "--until" => parsed.until = Some(number(args, i)? as u32),
            "--every" => parsed.every = (number(args, i)? as u32).max(1),
            "--speed" => parsed.speed = number(args, i)? as f32,
            "--scale" => parsed.scale = number(args, i)? as f32,
            _ => return Err(USAGE.into()),
        }
        i += 2;
    }
    if parsed.out.is_none() && parsed.ppm_dir.is_none() {
        return Err("give --out <video.mp4> or --ppm-dir <dir>".into());
    }
    if parsed.speed <= 0.0 || parsed.scale <= 0.0 {
        return Err("--speed and --scale must be positive".into());
    }
    Ok(parsed)
}

/// Where the drawn frames go.
enum Sink {
    Ffmpeg(Child),
    Ppm(PathBuf, u32),
}

impl Sink {
    fn open(args: &Args, width: usize, height: usize) -> io::Result<Self> {
        if let Some(dir) = &args.ppm_dir {
            std::fs::create_dir_all(dir)?;
            return Ok(Sink::Ppm(dir.clone(), 0));
        }
        let out = args.out.as_ref().expect("an output");
        if let Some(parent) = out.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let fps = 30.0 / args.every as f32 * args.speed;
        let child = Command::new("ffmpeg")
            .args([
                "-loglevel",
                "error",
                "-y",
                "-f",
                "rawvideo",
                "-pix_fmt",
                "rgb24",
            ])
            .args(["-s", &format!("{width}x{height}")])
            .args(["-r", &format!("{fps}")])
            .args([
                "-i", "-", "-c:v", "libx264", "-pix_fmt", "yuv420p", "-crf", "20",
            ])
            .arg(out)
            .stdin(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("starting ffmpeg: {e}")))?;
        Ok(Sink::Ffmpeg(child))
    }

    fn write(&mut self, image: &Image, frame: u32) -> io::Result<()> {
        match self {
            Sink::Ffmpeg(child) => child
                .stdin
                .as_mut()
                .expect("ffmpeg's stdin")
                .write_all(&image.pixels),
            Sink::Ppm(dir, count) => {
                *count += 1;
                std::fs::write(dir.join(format!("frame_{frame:06}.ppm")), image.to_ppm())
            }
        }
    }

    fn finish(self) -> io::Result<()> {
        if let Sink::Ffmpeg(mut child) = self {
            drop(child.stdin.take());
            let status = child.wait()?;
            if !status.success() {
                return Err(io::Error::other(format!("ffmpeg failed: {status}")));
            }
        }
        Ok(())
    }
}

fn run(args: &Args) -> io::Result<()> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let options = ReplayOptions {
        frames: args.until.map(|until| until.saturating_add(1)),
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut canvas: Option<Canvas> = None;
    let mut sink: Option<Sink> = None;
    let mut drawn = 0u32;
    let total = args.until.unwrap_or(0);
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        // The state after logic frame `frame` (the counter has moved on).
        let frame = ctx.frame.saturating_sub(1);
        if frame < args.from || !(frame - args.from).is_multiple_of(args.every) {
            return Ok(true);
        }
        let canvas = canvas.get_or_insert_with(|| Canvas::new(map, ctx, args.scale));
        if sink.is_none() {
            sink = Some(Sink::open(args, canvas.view.width(), canvas.view.height())?);
        }
        let progress = if total > 0 {
            frame as f32 / total as f32
        } else {
            0.0
        };
        let image = canvas.draw(list, ctx, frame, progress);
        sink.as_mut().expect("a sink").write(&image, frame)?;
        drawn += 1;
        Ok(true)
    })?;
    if let Some(sink) = sink {
        sink.finish()?;
    }
    eprintln!(
        "map {}; {} frames run, {} drawn{}",
        summary.map_name,
        summary.frames_run,
        drawn,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(frame, e)| format!(
                "; stopped at {frame}: {e}"
            ))
    );
    Ok(())
}

fn main() -> std::process::ExitCode {
    let result = match parse_args() {
        Ok(Mode::Replay(args)) => run(&args),
        Ok(Mode::Watch(args)) => watch::watch(args),
        Ok(Mode::Watch3d(args)) => watch3d::watch3d(args),
        Err(message) => {
            eprintln!("{message}");
            return std::process::ExitCode::from(2);
        }
    };
    match result {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
