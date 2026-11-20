//! `audio-render`: plays a replay headless and mixes its sounds to a WAV
//! file, printing each second's peak and RMS level.

use super::mixer::Listener;
use super::{camera_listener, output, AudioEngine};
use oxide_hour_tools::headless::InstallPaths;
use oxide_hour_tools::replay::{run_replay_observed, ReplayOptions};
use std::io;
use std::path::{Path, PathBuf};

pub struct AudioRenderArgs {
    pub replay: PathBuf,
    pub from: u32,
    pub until: u32,
    /// A fixed listener position on the ground. Without it the listener
    /// stays where retail's replay camera does, at the camera
    /// `startNewGame` sets up for the recorder's slot (no input moves it);
    /// without a start position for that, it follows the latest sound
    /// that is out of earshot.
    pub at: Option<[f32; 2]>,
    pub out: PathBuf,
    /// Also play live through the sound server.
    pub live: bool,
    /// Mix in the in-game music playlist.
    pub music: bool,
    /// Hear the game as retail's `-headless` oracle does: no view ever
    /// sets the listener, which stays at the world origin.
    pub headless: bool,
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
    let user_data_root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let fs = paths.open_file_system()?;
    let mut engine = AudioEngine::new(fs);
    eprintln!("audio: {} events defined", engine.event_count());
    engine.record(args.out.clone());
    // Hear the game as one player (`shouldPlayLocally`, the shroud, EVA).
    let local = oxide_hour_core::env::var("OXIDE_HOUR_AUDIO_PLAYER")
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
    // The recorder's slot, whose start the retail camera looks at.
    let local_slot =
        oxide_hour_formats::replay::parse_replay_header(&std::fs::read(&args.replay)?)?
            .local_player_index;
    let (camera, _) = crate::watch3d::camera_defaults(&mut paths.open_file_system()?);
    let mut home: Option<Option<Listener>> = None;
    let mut per_second = Vec::new();
    // The terrain's trees, whose toppling plays `ToppleFX` and `BounceFX`
    // (`W3DTreeBuffer`, client-side).
    let mut tree_fs = paths.open_file_system()?;
    if let Some(root) = &options.user_data_root {
        tree_fs.set_user_data_root(root.clone());
    }
    let mut library = crate::models::ModelLibrary::new();
    let mut trees = crate::trees::Trees::new();
    let mut debris = crate::debris::DebrisDraws::new();
    // The region the retail camera draws (`getAxisAlignedViewRegion` of
    // `tools/retail_screenshots.sh`'s 1024 by 768 window, the control bar
    // showing), once the start view is known.
    let mut drawn_region: Option<[f32; 4]> = None;
    // `W3DTruckDraw::doDrawModule`'s powerslide and landing sounds come
    // from the client's draws, windowed only: the drawables animate and
    // the effects run, from a second before the first frame heard, as the
    // watch window starts them.
    let mut draws = (!args.headless).then(|| TruckDraws::new(&mut tree_fs));
    run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, _| {
        let frame = ctx.frame.saturating_sub(1);
        if frame > args.until {
            return Ok(false);
        }
        let audible = frame >= args.from;
        trees.observe(list, ctx, &mut tree_fs, &mut library);
        // `W3DDebrisDraw`'s `FXFinal`s, played as a drawable is drawn:
        // retail's `-headless` draws nothing; windowed, the drawables in
        // the retail camera's region are drawn (every one before it is
        // known, or with `--at`).
        if !args.headless {
            debris.draw(
                list,
                ctx,
                &mut tree_fs,
                &mut library,
                drawn_region,
                &mut trees.fx,
            );
        }
        engine.queue_client_fx(&trees.fx);
        trees.fx.clear();
        // The breeze and the toppling trees, as a drawn frame steps them,
        // after the frame's sounds.
        let mut step_trees = |list, ctx: &_| {
            trees.step(list, ctx, &mut tree_fs, &mut library, local);
        };
        if home.is_none() && args.at.is_none() && !args.headless {
            // As the game starts: the start building may fall later.
            let view = crate::watch3d::retail_start_view(list, ctx, local_slot, camera, None);
            home = Some(view.map(|v| {
                let [x, y] = v.target;
                let pivot = [x, y, v.ground];
                let back = v.height / camera.pitch.to_radians().tan();
                let eye = [x, y - back, v.ground + v.height];
                eprintln!("audio: listener at the retail camera over {x:.1},{y:.1}");
                drawn_region = Some(
                    crate::picking::View {
                        eye,
                        target: pivot,
                        hfov: 50f32.to_radians(),
                        width: 1024.0,
                        height: (768.0f32 * 0.8).floor(),
                    }
                    .axis_aligned_region(),
                );
                camera_listener(pivot, eye, &engine.bank.events.settings)
            }));
        }
        if !audible {
            engine.observe(list, ctx, false);
            step_trees(list, ctx);
            if let Some(d) = draws.as_mut().filter(|_| frame + 30 >= args.from) {
                d.step(list, ctx, &mut tree_fs, &mut library, local, drawn_region);
                d.effects.truck_sounds.clear();
            }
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
            if args.headless {
                engine.set_listener(Listener::default());
            } else if let Some(xy) = args.at {
                let l = listener_over(xy, ground_at(xy), &engine);
                engine.set_listener(l);
            } else if let Some(Some(l)) = home {
                engine.set_listener(l);
            }
            placed = true;
        }
        let sounds = engine.observe_sounds(list, ctx, true);
        // The last draw's truck sounds, before this frame's (as the watch
        // window plays them).
        if let Some(d) = &mut draws {
            engine.truck_sounds(&std::mem::take(&mut d.effects.truck_sounds));
        }
        let triggers = &sounds.triggers;
        if args.at.is_none() && !args.headless && !matches!(home, Some(Some(_))) {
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
        step_trees(list, ctx);
        if let Some(d) = &mut draws {
            d.step(list, ctx, &mut tree_fs, &mut library, local, drawn_region);
        }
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
             {} construction cues",
            local.unwrap_or_default(),
            engine.not_local,
            engine.shrouded,
            engine.speeches,
            engine.built_cues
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

/// The client draws `audio-render` runs for the trucks' sounds: the
/// drawables' animation (which gives a truck its draw modules) and the
/// effects, whose truck draws keep the airborne and powerslide state.
struct TruckDraws {
    animator: crate::animate::Animator,
    effects: crate::effects::Effects,
    fog: crate::fog::Fog,
}

impl TruckDraws {
    fn new(fs: &mut oxide_hour_formats::vfs::FileSystem) -> Self {
        let (_, client) = crate::watch3d::camera_defaults(fs);
        let mut effects = crate::effects::Effects::new(fs);
        effects.particles.particle_scale = client.particle_scale;
        effects.body_auto = Some(client.body_auto.clone());
        // `MaxParticleCount` of the high `StaticGameLOD`.
        effects.particles.max_particles = 3000;
        Self {
            animator: crate::animate::Animator::new(),
            effects,
            fog: crate::fog::Fog::new(),
        }
    }

    /// One drawn frame, of the drawables in `region` (every one when
    /// `None`), shrouded for `local` when there is one.
    fn step(
        &mut self,
        list: &oxide_hour_logic::object::ObjectList,
        ctx: &oxide_hour_logic::object::NewObjectContext<'_>,
        fs: &mut oxide_hour_formats::vfs::FileSystem,
        library: &mut crate::models::ModelLibrary,
        local: Option<usize>,
        region: Option<[f32; 4]>,
    ) {
        self.effects.view_region = region;
        self.effects.local_player = local;
        if let Some(local) = local {
            self.fog.update(list, ctx, local, ctx.frame);
            self.effects
                .particles
                .obscured
                .clone_from(&self.fog.obscured);
        }
        crate::watch3d::animate_frame(list, ctx, fs, library, &mut self.animator);
        self.effects.update(list, ctx, fs, library, &self.animator);
    }
}
