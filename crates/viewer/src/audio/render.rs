//! `audio-render`: plays a replay headless and mixes its sounds to a WAV
//! file, printing each second's peak and RMS level.

use super::mixer::Listener;
use super::{camera_listener, output, AudioEngine};
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_tools::headless::InstallPaths;
use iron_dunes_tools::replay::{run_replay_observed, ReplayOptions};
use std::io;
use std::path::{Path, PathBuf};

pub struct AudioRenderArgs {
    pub replay: PathBuf,
    pub from: u32,
    pub until: u32,
    /// A fixed listener position on the ground; without it the listener
    /// follows the latest sound that is out of earshot.
    pub at: Option<[f32; 2]>,
    pub out: PathBuf,
    /// Also play live through the sound server.
    pub live: bool,
    /// Mix in the in-game music playlist.
    pub music: bool,
}

/// A microphone over `xy` as the default camera would place it (pitch
/// 37.5 degrees, height 310, looking along +y).
fn listener_over(xy: [f32; 2], ground: f32, engine: &AudioEngine) -> Listener {
    let (pitch, height) = (37.5f32.to_radians(), 310.0);
    let pivot = [xy[0], xy[1], ground];
    let eye = [xy[0], xy[1] - height / pitch.tan(), ground + height];
    camera_listener(pivot, eye, &engine.bank.events.settings)
}

pub fn audio_render(args: AudioRenderArgs) -> io::Result<()> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = std::env::var_os("IRON_DUNES_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let fs = FileSystem::open(&paths.game, paths.base.as_deref())?;
    let mut engine = AudioEngine::new(fs);
    eprintln!("audio: {} events defined", engine.event_count());
    engine.record(args.out.clone());
    // Hear the game as one player (`shouldPlayLocally`, the shroud, EVA).
    let local = std::env::var("IRON_DUNES_AUDIO_PLAYER")
        .ok()
        .and_then(|v| v.parse::<usize>().ok());
    engine.set_local_player(local);
    if args.music {
        eprintln!("audio: {} in-game music tracks", engine.enable_music());
    }
    if args.live {
        let program = engine.open_device()?;
        eprintln!("audio: live through {program}");
    }
    let options = ReplayOptions {
        frames: Some(args.until + 1),
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut placed = false;
    let mut per_second = Vec::new();
    run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, _| {
        let frame = ctx.frame.saturating_sub(1);
        if frame > args.until {
            return Ok(false);
        }
        let audible = frame >= args.from;
        if !audible {
            engine.observe(list, ctx, false);
            return Ok(true);
        }
        let ground_at = |xy: [f32; 2]| {
            ctx.terrain
                .and_then(|t| t.surface_height(xy[0], xy[1]).ok())
                .unwrap_or(0.0)
        };
        if !placed && local.is_some() {
            for (i, p) in ctx
                .players
                .players
                .iter()
                .enumerate()
                .take(ctx.players.player_count)
            {
                eprintln!("audio: player {i}: {}", String::from_utf8_lossy(&p.side));
            }
        }
        if !placed {
            if let Some(xy) = args.at {
                let l = listener_over(xy, ground_at(xy), &engine);
                engine.set_listener(l);
            }
            placed = true;
        }
        let sounds = engine.observe_sounds(list, ctx, true);
        let triggers = &sounds.triggers;
        if args.at.is_none() {
            // Follow the action: jump to the latest sound when none of this
            // frame's sounds is within earshot.
            let here = engine.listener.position;
            let near = triggers.iter().any(|t| {
                let (dx, dy) = (t.at[0] - here[0], t.at[1] - here[1]);
                dx * dx + dy * dy < 400.0 * 400.0
            });
            if let Some(t) = triggers.last().filter(|_| !near) {
                let xy = [t.at[0], t.at[1]];
                let l = listener_over(xy, ground_at(xy), &engine);
                engine.set_listener(l);
            }
        }
        let second = ((frame - args.from) / 30) as usize;
        if per_second.len() <= second {
            per_second.resize(second + 1, (0usize, 0usize));
        }
        per_second[second].0 += triggers.len();
        // Every sound started, weapon loops and ambients included.
        let before = engine.started;
        engine.apply(list, &sounds);
        engine.end_frame();
        per_second[second].1 += engine.started - before;
        if args.live {
            // Keep the live stream at game speed.
            std::thread::sleep(std::time::Duration::from_millis(33));
        }
        Ok(true)
    })?;
    let (started, refused) = (engine.started, engine.refused);
    if local.is_some() {
        println!(
            "as player {}: {} not for the local player, {} shrouded, {} EVA speeches, \
             {} construction and {} unit cues",
            local.unwrap_or_default(),
            engine.not_local,
            engine.shrouded,
            engine.speeches,
            engine.built_cues,
            engine.created_cues
        );
    }
    let Some((path, samples)) = engine.finish()? else {
        return Ok(());
    };
    println!("second  frames       triggers started  peak dBFS  RMS dBFS");
    for (i, (peak, rms)) in output::level_table(&samples).iter().enumerate() {
        let (t, s) = per_second.get(i).copied().unwrap_or_default();
        let first = args.from + i as u32 * 30;
        println!(
            "{i:>6}  {first:>5}-{:<5}  {t:>8} {s:>7}  {peak:>9.1}  {rms:>8.1}",
            first + 29
        );
    }
    println!(
        "{} sounds started, {} refused (range, limit or channels); wrote {} ({:.1} s)",
        started,
        refused,
        path.display(),
        samples.len() as f32 / 2.0 / super::mixer::OUTPUT_RATE as f32
    );
    Ok(())
}
