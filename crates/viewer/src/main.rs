//! `iron-dunes-viewer`: play a retail replay headless and draw it from
//! above, piping the frames to `ffmpeg` (or writing PPM files).

use iron_dunes_data::thing::KIND_OF_NAMES;
use iron_dunes_logic::object::{NewObjectContext, ObjectList, OBJECT_STATUS_DESTROYED};
use iron_dunes_map::height_map::WorldHeightMap;
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::replay::{run_replay_observed, ReplayOptions};
use iron_dunes_viewer::{darken, player_rgb, render_terrain, Image, MapView, MAP_XY_FACTOR};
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
cell (default 3). The run goes on past CRC mismatches.";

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

fn parse_args() -> Result<Args, String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) != Some("replay") || args.len() < 2 {
        return Err(USAGE.into());
    }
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
        let number = |v: &str| v.parse::<f64>().map_err(|e| format!("{}: {e}", args[i]));
        match args[i].as_str() {
            "--out" => parsed.out = Some(PathBuf::from(value)),
            "--ppm-dir" => parsed.ppm_dir = Some(PathBuf::from(value)),
            "--from" => parsed.from = number(value)? as u32,
            "--until" => parsed.until = Some(number(value)? as u32),
            "--every" => parsed.every = (number(value)? as u32).max(1),
            "--speed" => parsed.speed = number(value)? as f32,
            "--scale" => parsed.scale = number(value)? as f32,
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

fn kind_bit(name: &str) -> u128 {
    1 << KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name")
}

/// The fixed state of the drawing: the view and the terrain under it.
struct Canvas {
    view: MapView,
    terrain: Image,
}

impl Canvas {
    fn new(height_map: &WorldHeightMap, ctx: &NewObjectContext<'_>, scale: f32) -> Self {
        let (cells_x, cells_y) = height_map.boundaries.first().copied().unwrap_or((
            height_map.width - 2 * height_map.border_size,
            height_map.height - 2 * height_map.border_size,
        ));
        let mut view = MapView {
            border: height_map.border_size,
            cells_x,
            cells_y,
            scale,
        };
        // yuv420p needs even sides; trim a cell's fraction if needed.
        while !view.width().is_multiple_of(2) {
            view.cells_x -= 1;
        }
        while !view.height().is_multiple_of(2) {
            view.cells_y -= 1;
        }
        let terrain = ctx.terrain;
        let terrain = render_terrain(
            &view,
            |x, y| terrain.map_or(0.0, |t| t.ground_height(x, y)),
            |x, y| terrain.is_some_and(|t| t.is_underwater(x, y).unwrap_or(false)),
        );
        Self { view, terrain }
    }

    fn draw(
        &self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        frame: u32,
        progress: f32,
    ) -> Image {
        let mut image = self.terrain.clone();
        let (structure, projectile, shrub) = (
            kind_bit("STRUCTURE"),
            kind_bit("PROJECTILE"),
            kind_bit("SHRUBBERY") | kind_bit("OPTIMIZED_TREE"),
        );
        let air = kind_bit("AIRCRAFT");
        let px_per_world = self.view.scale / MAP_XY_FACTOR;
        // Back to front: trees, structures, ground units, aircraft, shots.
        for pass in 0..5 {
            for &index in &list.registered {
                let object = &list.objects[index];
                if object.status & OBJECT_STATUS_DESTROYED != 0 || object.contained_by.is_some() {
                    continue;
                }
                let kind = ctx.things.templates[object.template].kind_of;
                let layer = if kind & shrub != 0 {
                    0
                } else if kind & structure != 0 {
                    1
                } else if kind & projectile != 0 {
                    4
                } else if kind & air != 0 {
                    3
                } else {
                    2
                };
                if layer != pass {
                    continue;
                }
                let team = &ctx.teams.teams[object.team];
                let owner = ctx.teams.prototypes[team.prototype].owner;
                let rgb = ctx
                    .players
                    .players
                    .get(owner)
                    .map_or([150, 150, 150], |p| player_rgb(p.color));
                let (x, y) = self.view.to_pixel(object.position[0], object.position[1]);
                let radius = object.geometry.major_radius * px_per_world;
                match layer {
                    0 => image.fill_circle(x, y, radius.min(1.5), [58, 82, 44]),
                    1 => image.fill_square(x, y, radius, rgb, Some(darken(rgb))),
                    4 => image.fill_circle(x, y, 0.8, [255, 236, 120]),
                    _ => {
                        image.fill_circle(x, y, radius.max(1.5) + 0.8, darken(rgb));
                        image.fill_circle(x, y, radius.max(1.5), rgb);
                    }
                }
            }
        }
        let text_size = (self.view.scale.round() as i32 - 1).max(2);
        let seconds = frame / 30;
        let label = format!("{frame} {}:{:02}", seconds / 60, seconds % 60);
        image.draw_text(4, 4, text_size, &label, [255, 255, 255]);
        let bar = (image.width as f32 * progress.clamp(0.0, 1.0)) as i32;
        for x in 0..bar {
            for dy in 1..=2 {
                image.set(x, image.height as i32 - dy, [255, 255, 255]);
            }
        }
        image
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
    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            eprintln!("{message}");
            return std::process::ExitCode::from(2);
        }
    };
    match run(&args) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error}");
            std::process::ExitCode::FAILURE
        }
    }
}
