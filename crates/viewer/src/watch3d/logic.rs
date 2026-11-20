//! `watch3d`'s worker thread: it runs the replay's logic at the chosen
//! speed, builds the terrain on the first frame and hands the window each
//! drawn frame.

use super::*;

/// Where the worker's time goes, for `watch3d`'s closing line.
#[derive(Default)]
pub(super) struct WorkerTimes {
    pub(super) frames: u32,
    pub(super) animate: Duration,
    pub(super) effects: Duration,
    pub(super) particles: usize,
    pub(super) draws: usize,
    pub(super) draw: Duration,
    pub(super) instances: usize,
    pub(super) bones: usize,
}

pub(super) fn run_logic(
    args: &Watch3dArgs,
    shared: &Shared,
    proxy: &EventLoopProxy<()>,
) -> io::Result<String> {
    let paths = InstallPaths::from_env()?;
    let user_data_root = oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
        .map(PathBuf::from)
        .filter(|root| Path::new(root).join("Maps").is_dir());
    let mut fs = paths.open_file_system()?;
    if let Some(root) = &user_data_root {
        fs.set_user_data_root(root.clone());
    }
    let (camera, client) = camera_defaults(&mut fs);
    // The replay's map, for its map.ini's weather.
    let real_map = std::fs::read(&args.replay)
        .ok()
        .and_then(|bytes| oxide_hour_formats::replay::parse_replay_header(&bytes).ok())
        .and_then(|header| header.game_info)
        .and_then(|info| {
            oxide_hour_formats::vfs::portable_map_path_to_real_map_path(
                &info.map,
                oxide_hour_formats::vfs::USER_MAP_DIR,
            )
        });
    let mut audio = crate::audio::start_for_watch(&paths, args.audio, args.audio_wav.clone());
    eprintln!(
        "camera: pitch {} yaw {} height {}..{}",
        camera.pitch, camera.yaw, camera.min_height, camera.max_height
    );
    let mut effects = Effects::new(&mut fs);
    effects.particles.particle_scale = client.particle_scale;
    effects.body_auto = Some(client.body_auto.clone());
    // `MaxParticleCount` of the high `StaticGameLOD`.
    effects.particles.max_particles = 3000;
    eprintln!(
        "particles: {} particle system templates",
        effects.particles.template_count()
    );
    let mut player = args.player;
    // The recorder's slot, whose start position a retail replay looks at.
    let local_slot = oxide_hour_formats::replay::parse_replay(&std::fs::read(&args.replay)?)?
        .header
        .local_player_index;
    let options = ReplayOptions {
        frames: None,
        user_data_root,
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let mut have_map = false;
    let mut library = ModelLibrary::new();
    let mut animator = if args.oracle_clock {
        Animator::new().oracle_clock()
    } else {
        Animator::new()
    };
    let mut looks = crate::stealth_look::StealthLooks::new();
    let mut trees = crate::trees::Trees::new();
    let mut water_tracks = crate::water_tracks::WaterTracks::default();
    // The debris draws' `FXFinal`s, played with the trees' lists.
    let mut debris = crate::debris::DebrisDraws::new();
    let mut textures = VisualTextures::default();
    let mut spare = DrawnFrame::default();
    let flare = library.texture(&mut fs, b"EXLnzFlar2.tga");
    let mut times = WorkerTimes::default();
    let mut due = Instant::now();
    let mut last_draw: Option<Instant> = None;
    // The strings the world's text takes (`GUI:AddCash`,
    // `CONTROLBAR:UnderConstructionDesc`).
    let text = crate::generals::game_text(&mut fs);
    let fetch = |label: &[u8]| {
        text.as_ref().and_then(|t| {
            let (s, found) = t.fetch(label);
            found.then(|| String::from_utf16_lossy(&s))
        })
    };
    let mut floating = FloatingTexts::new(fetch(b"GUI:AddCash"));
    let construct_format =
        fetch(b"CONTROLBAR:UnderConstructionDesc").unwrap_or_else(|| "Building: %.0f%%".into());
    // `Drawable::initStaticImages`' icon templates and veterancy images.
    let mut images = crate::controlbar::ImageLoader::new(&mut fs);
    let anims = Arc::new(crate::anim2d::Library::new(images.animations(&mut fs)));
    let veterancy = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"].map(|name| {
        images
            .find_sized(&mut fs, name)
            .map(|(image, size)| crate::icons::Icon { image, size })
    });
    let mut hud_textures = std::mem::take(&mut images.new_textures);
    // `OXIDE_HOUR_FRAME_STATS`: each shown frame's logic and client times.
    let frame_stats = oxide_hour_core::env::var_os("OXIDE_HOUR_FRAME_STATS").is_some();
    let mut per_frame: Vec<[f32; 2]> = Vec::new();
    let mut callback_end: Option<Instant> = None;
    let summary = run_replay_observed(&paths, &args.replay, &options, &mut |list, ctx, map| {
        let entered = Instant::now();
        let logic_ms = callback_end.map_or(0.0, |end| (entered - end).as_secs_f32() * 1000.0);
        if !have_map {
            have_map = true;
            let started = Instant::now();
            let tiles = Tiles::load(map, ctx.terrain.and_then(|t| t.terrain_types), &mut fs);
            let loaded = tiles.tiles.iter().filter(|t| t.is_some()).count();
            let mesh = build_mesh(map, &tiles);
            let atlas = tiles.atlas();
            let water = water_triangles(map, ctx);
            water_tracks = load_water_tracks(&mut fs, &mut library, real_map.as_deref());
            let road_points = ctx
                .art
                .map(|art| art.borrow().road_points.clone())
                .unwrap_or_default();
            let roads = crate::roads::road_decals(
                &road_points,
                ctx.terrain.and_then(|t| t.roads),
                map,
                &mesh,
                &mut fs,
                &mut library,
            );
            eprintln!(
                "roads: {} road points, {} road types drawn",
                road_points.len(),
                roads.len()
            );
            let (cells_x, cells_y) = map.boundaries.first().copied().unwrap_or((
                map.width - 2 * map.border_size,
                map.height - 2 * map.border_size,
            ));
            eprintln!(
                "terrain: {loaded} of {} tiles, {} cells, {} water triangles ({:.1}s)",
                tiles.tiles.len(),
                mesh.indices.len() / 6,
                water.len() / 3,
                started.elapsed().as_secs_f32()
            );
            let command_center = kind_bit("COMMANDCENTER");
            let start = list
                .registered
                .iter()
                .map(|&i| &list.objects[i])
                .find(|o| ctx.things.templates[o.template].kind_of & command_center != 0)
                .map(|o| [o.position[0], o.position[1]]);
            for (i, p) in ctx.players.players.iter().enumerate() {
                eprintln!(
                    "player {i}: {:?} colour {:?}",
                    p.player_type,
                    player_rgb(p.color)
                );
            }
            if args.retail_view {
                // A replay's local player is the observer: no shroud.
                eprintln!("shroud: none (the replay observer's view)");
            } else {
                let shown = *player.get_or_insert_with(|| default_player(ctx));
                eprintln!("shroud: player {shown}'s");
                effects.local_player = Some(shown);
            }
            for o in list.registered.iter().map(|&i| &list.objects[i]) {
                if ctx.things.templates[o.template].kind_of & command_center != 0 {
                    let team = &ctx.teams.teams[o.team];
                    let owner = ctx.teams.prototypes[team.prototype].owner;
                    let rgb = ctx.players.players.get(owner).map(|p| player_rgb(p.color));
                    eprintln!(
                        "command centre: player {owner} colour {rgb:?} at {:.0},{:.0}",
                        o.position[0], o.position[1]
                    );
                }
            }
            let extent = [
                cells_x as f32 * MAP_XY_FACTOR,
                cells_y as f32 * MAP_XY_FACTOR,
            ];
            eprintln!("map extent: {:.1} x {:.1}", extent[0], extent[1]);
            let mut start_xy = args
                .at
                .unwrap_or_else(|| start.unwrap_or([extent[0] / 2.0, extent[1] / 2.0]));
            let mut ground = ctx
                .terrain
                .and_then(|t| t.surface_height(start_xy[0], start_xy[1]).ok())
                .unwrap_or(0.0);
            let mut height = None;
            if args.retail_view {
                let view = retail_start_view(list, ctx, local_slot, camera, args.at)
                    .ok_or_else(|| other("--retail-view: no start position for the recorder"))?;
                eprintln!(
                    "retail view: looking at {:.1},{:.1}, ground level {:.2}, {:.2} above it",
                    view.target[0], view.target[1], view.ground, view.height
                );
                start_xy = view.target;
                ground = args.pivot.unwrap_or(view.ground);
                height = Some(oracle_view_height(args.pivot, &view, camera));
            }
            let standing_water = play_standing_water(map, ctx, &water, &mut fs, &mut library);
            let map_data = MapData {
                mesh,
                atlas,
                water,
                standing_water,
                camera,
                start: start_xy,
                ground,
                height,
                // `ShowControlBar`: the tactical view stops at 80% of the
                // screen's height while the control bar shows.
                view_height: if args.retail_view { 0.8 } else { 1.0 },
                lights: object_lights(map, &client.infantry_light_scale),
                snow: {
                    let (base, map) = crate::snow::load_settings(&mut fs, real_map.as_deref());
                    crate::snow::Snow::new(&base, &map).map(|mut snow| {
                        snow.texture = library.texture(&mut fs, snow.texture_name());
                        snow
                    })
                },
                roads,
                anims: anims.clone(),
                veterancy: veterancy.clone(),
                hud_textures: std::mem::take(&mut hud_textures),
            };
            // The view the window opens on, until it draws its own.
            let [w, h] = args.size.unwrap_or([1280, 800]);
            effects.view_region = Some(Camera::new(&map_data, args.height).view_region(w, h));
            let mut status = lock(&shared.status);
            // The roads' textures go up before the roads.
            status.new_textures.append(&mut library.new_textures);
            status.map = Some(map_data);
            drop(status);
            let _ = proxy.send_event(());
            due = Instant::now();
        }
        if let Some(region) = *lock(&shared.view) {
            effects.view_region = Some(region);
        }
        let frame = ctx.frame.saturating_sub(1);
        // The logic's calls toward the tree buffer (`unitMoved`), and the
        // lists the buffer played: their sounds are this frame's.
        trees.observe(list, ctx, &mut fs, &mut library);
        debris.draw(
            list,
            ctx,
            &mut fs,
            &mut library,
            effects.view_region,
            &mut trees.fx,
        );
        // The trucks' powerslide sounds from the last draw.
        let truck_sounds = std::mem::take(&mut effects.truck_sounds);
        if let Some(audio) = &mut audio {
            audio.queue_client_fx(&trees.fx);
            audio.truck_sounds(&truck_sounds);
            audio.observe(list, ctx, frame >= args.from);
            if frame >= args.from {
                audio.end_frame();
            }
        }
        // Effects start a second before the first frame shown; for a
        // retail comparison the client runs every frame, as retail's
        // does, so that animations (a crane's, a flag's) and long-lived
        // particles are in the same phase.
        if frame + 30 < args.from && !args.retail_view {
            if lock(&shared.control).quit {
                return Ok(false);
            }
            // Trees knocked down before the first frame shown stay down.
            trees.fx.clear();
            trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
            water_tracks.step();
            due = Instant::now();
            return Ok(true);
        }
        floating.step(list, player, ctx.frame);
        if frame < args.from {
            let started = Instant::now();
            animate_frame(list, ctx, &mut fs, &mut library, &mut animator);
            looks.update(list, ctx, None);
            effects.client_fx.append(&mut trees.fx);
            effects.update(list, ctx, &mut fs, &mut library, &animator);
            trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
            water_tracks.step();
            times.animate += started.elapsed();
            due = Instant::now();
            return Ok(true);
        }
        let mut stepped = false;
        let speed = loop {
            let mut control = lock(&shared.control);
            if control.quit {
                return Ok(false);
            }
            if !control.paused {
                break control.speed;
            }
            if control.steps > 0 {
                control.steps -= 1;
                stepped = true;
                break control.speed;
            }
            drop(control);
            std::thread::sleep(Duration::from_millis(5));
            due = Instant::now();
        };
        let now = Instant::now();
        // A recording draws every frame, as fast as the window takes them.
        let recording = args.record.is_some();
        if !stepped && !recording {
            due += Duration::from_secs_f64(1.0 / (30.0 * f64::from(speed)));
            if due > now {
                std::thread::sleep(due - now);
            } else if now - due > Duration::from_millis(250) {
                due = now - Duration::from_millis(250);
            }
        }
        let now = Instant::now();
        let behind = now > due + Duration::from_millis(34);
        let since = last_draw.map(|t| now - t);
        let draw = stepped
            || recording
            || since.is_none()
            || args
                .screenshot_after
                .is_some_and(|f| frame == f.max(args.from))
            || since.is_some_and(|s| {
                s >= if behind {
                    Duration::from_millis(100)
                } else {
                    Duration::from_millis(16)
                }
            });
        let client_started = Instant::now();
        let started = Instant::now();
        animate_frame(list, ctx, &mut fs, &mut library, &mut animator);
        looks.update(list, ctx, None);
        times.animate += started.elapsed();
        let started = Instant::now();
        effects.client_fx.append(&mut trees.fx);
        effects.update(list, ctx, &mut fs, &mut library, &animator);
        trees.step(list, ctx, &mut fs, &mut library, effects.local_player);
        textures.load(list, ctx, &mut fs, &mut library);
        water_tracks.step();
        times.effects += started.elapsed();
        times.frames += 1;
        times.particles += effects.particles.particle_count();
        if draw {
            let started = Instant::now();
            if let Some(old) = lock(&shared.status).spare.take() {
                spare = old;
            }
            let mut drawn = std::mem::take(&mut spare);
            drawables(
                list, ctx, &library, &animator, &effects, flare, None, &looks, &mut drawn,
            );
            (drawn.decals, drawn.casters, drawn.streaks, _) = frame_extras(
                list,
                ctx,
                &library,
                &effects,
                &textures,
                &drawn.models,
                &drawn.owners,
                &drawn.palette,
            );
            trees.draw(&library, &mut drawn.models, &mut drawn.palette);
            if let Some(terrain) = ctx.terrain {
                trees.shadows(terrain.height_map, &mut drawn.decals);
            }
            drawn.water_tracks = water_track_quads(&mut water_tracks, ctx);
            drawn.labels.clear();
            construct_labels(list, &construct_format, |_| true, &mut drawn.labels);
            floating.labels(&mut drawn.labels);
            drawn.marks.clear();
            let local = slot_player(ctx, local_slot);
            icon_marks(list, ctx, player, local, &mut drawn.marks);
            drawn.frame = frame;
            if let Some(p) = player {
                player_shroud(list, p, client.shroud_levels, &mut drawn.shroud);
            }
            times.draw += started.elapsed();
            times.draws += 1;
            times.instances += drawn.models.len();
            times.bones += drawn.palette.len();
            let mut status = lock(&shared.status);
            status.new_textures.append(&mut library.new_textures);
            status.new_models.append(&mut library.new_models);
            if let Some(old) = status.latest.replace(drawn) {
                spare = old;
            }
            drop(status);
            last_draw = Some(now);
            let _ = proxy.send_event(());
            if recording {
                // Wait for the window to record this frame.
                loop {
                    if lock(&shared.control).quit {
                        return Ok(false);
                    }
                    if lock(&shared.status).recorded >= Some(frame) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        if frame_stats {
            per_frame.push([logic_ms, client_started.elapsed().as_secs_f32() * 1000.0]);
            callback_end = Some(Instant::now());
        }
        if args.until.is_some_and(|u| frame >= u) {
            if !recording {
                // Let the window show the last frame.
                std::thread::sleep(Duration::from_millis(200));
            }
            lock(&shared.control).quit = true;
            let _ = proxy.send_event(());
            return Ok(false);
        }
        Ok(true)
    })?;
    if let Some(audio) = audio {
        crate::audio::finish_for_watch(audio);
    }
    if per_frame.len() > 1 {
        // The first shown frame loads what the view first sees.
        let column = |i: usize| {
            let mut v: Vec<f32> = per_frame[1..].iter().map(|f| f[i]).collect();
            v.sort_by(f32::total_cmp);
            let n = v.len();
            let mean = v.iter().sum::<f32>() / n as f32;
            format!(
                "mean {mean:.2} p50 {:.2} p95 {:.2} p99 {:.2} max {:.2}",
                v[n / 2],
                v[(n * 95 / 100).min(n - 1)],
                v[(n * 99 / 100).min(n - 1)],
                v[n - 1]
            )
        };
        eprintln!(
            "worker frame stats over {} frames: logic ms {}; client ms {}",
            per_frame.len() - 1,
            column(0),
            column(1)
        );
    }
    if times.frames > 0 {
        eprintln!(
            "worker: {} frames, animation {:.3} ms/frame; {} draws, posing {:.3} ms/draw, {} instances and {} bones a draw",
            times.frames,
            times.animate.as_secs_f64() * 1000.0 / times.frames as f64,
            times.draws,
            times.draw.as_secs_f64() * 1000.0 / times.draws.max(1) as f64,
            times.instances / times.draws.max(1),
            times.bones / times.draws.max(1),
        );
        eprintln!(
            "effects: {} particle systems played, {:.3} ms/frame, {} particles a frame, {} systems at the end",
            effects.played,
            times.effects.as_secs_f64() * 1000.0 / times.frames as f64,
            times.particles / times.frames as usize,
            effects.particles.system_count(),
        );
    }
    Ok(format!(
        "map {}; {} frames run{}",
        summary.map_name,
        summary.frames_run,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(frame, e)| format!(
                "; stopped at {frame}: {e}"
            ))
    ))
}
