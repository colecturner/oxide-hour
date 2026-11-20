//! [`play`]: opens the window, starts the logic thread and runs the event
//! loop until the player quits.

use super::*;

/// Tells the window when the logic thread panics, so it does not wait on
/// a game that will never move again.
pub(super) struct PanicGuard {
    pub(super) shared: Arc<Shared>,
    pub(super) proxy: EventLoopProxy<()>,
}

impl Drop for PanicGuard {
    fn drop(&mut self) {
        if std::thread::panicking() {
            let report = crate::crash::last_report()
                .map(|p| format!("; crash report: {}", p.display()))
                .unwrap_or_default();
            lock(&self.shared.status).finished =
                Some(format!("error: the logic thread panicked{report}"));
            let _ = self.proxy.send_event(());
        }
    }
}

pub fn play(args: PlayArgs) -> io::Result<()> {
    let event_loop = EventLoop::<()>::with_user_event()
        .build()
        .map_err(|e| io::Error::other(format!("opening the display: {e}")))?;
    let proxy = event_loop.create_proxy();
    let shared = Arc::new(Shared {
        control: Mutex::new(Control {
            paused: false,
            quit: false,
            leave: false,
            exit: false,
            restart: false,
            speed: args.speed,
        }),
        status: Mutex::new(Status::default()),
        orders: Mutex::new(Vec::new()),
        kaiju_armed: Mutex::new(false),
        academy_client: Mutex::new(AcademyClient::default()),
        human: Mutex::new(None),
        observed: Mutex::new(None),
        placement: Mutex::new(None),
        voices: VoiceQueue::default(),
        clicks: Mutex::new(Vec::new()),
        hover: Mutex::new(None),
        mouseover: Mutex::new(None),
        radius_aim: Mutex::new(None),
        setup: Mutex::new(None),
        restart_game: Mutex::new(None),
        campaign: Mutex::new(None),
        next_campaign: Mutex::new(None),
        view_pose: Mutex::new(None),
        view_region: Mutex::new(None),
        shell_sounds: Mutex::new(Vec::new()),
        save_description: Mutex::new(None),
        no_save_quit: Mutex::new(false),
        replay_playback: Mutex::new(false),
        save_request: Mutex::new(None),
        load_request: Mutex::new(None),
        debug_crcs: Mutex::new(Vec::new()),
        replay_request: Mutex::new(None),
    });
    let autotest = args.autotest.map(|frames| Autotest {
        frames,
        phase: Phase::Select,
        computer_start: None,
        moved: String::new(),
        money_start: None,
        built: String::new(),
        result: None,
    });
    let game = args
        .game_test
        .map(|limit| game::GameTest::new(limit, args.speed));
    // The client's own data: strings and cursors.
    let (text, cursor_art, tip_style) =
        match InstallPaths::from_env().and_then(|p| p.open_file_system()) {
            Ok(mut fs) => {
                let text = crate::generals::game_text(&mut fs);
                let style = mouse_tip::Style::load(&mut fs);
                (text, cursor::load(&mut fs), style)
            }
            Err(_) => (
                None,
                HashMap::new(),
                mouse_tip::Style::of(&oxide_hour_data::mouse::Mouse::new(true)),
            ),
        };
    eprintln!("cursors: {} from Mouse.ini", cursor_art.len());
    let setup = args.setup.then(|| {
        let fs = InstallPaths::from_env()
            .and_then(|p| p.open_file_system())
            .ok();
        let setup = crate::setup::Setup::new(
            fs,
            text.as_ref(),
            args.map.as_deref(),
            &args.faction,
            &args.ai_faction,
            args.difficulty,
            args.seed,
        )
        .with_opponents(args.opponents)
        .with_transitions_per_draw(!args.shell_script.is_empty());
        if args.setup_flags {
            setup
        } else {
            setup.with_retail_defaults().with_skirmish_preferences()
        }
    });
    // The menus and the saved options, whose volumes the game's audio
    // starts at.
    let menus = {
        let mut fs = InstallPaths::from_env()
            .and_then(|p| p.open_file_system())
            .ok();
        crate::menus::Menus::new(fs.as_mut())
    };
    crate::audio::set_volumes(menus.settings.volumes);
    let campaigns = InstallPaths::from_env()
        .and_then(|p| p.open_file_system())
        .map(|mut fs| crate::campaign::Campaigns::load(&mut fs))
        .unwrap_or_default();
    // A challenge campaign without --general plays as the general whose
    // campaign it is.
    let mut args = args;
    if let Some(game) = &mut args.campaign {
        let challenge = campaigns
            .manager
            .find(&game.campaign)
            .is_some_and(|c| c.is_challenge_campaign);
        if challenge && game.general.is_none() {
            game.general = campaigns
                .generals
                .position
                .iter()
                .position(|p| p.campaign.eq_ignore_ascii_case(&game.campaign));
        }
    }
    let screenshot = args.screenshot.clone();
    let (record, record_frames) = (args.record.clone(), args.record_frames.clone());
    let end_check = args.debug_kill_enemy.is_some();
    let campaign_walk = oxide_hour_core::env::var("OXIDE_HOUR_DEBUG_CAMPAIGN")
        .ok()
        .filter(|_| end_check && args.setup)
        .map(|walk| {
            let (campaign, general) = walk.split_once(':').unwrap_or((&walk, "0"));
            (
                campaign.to_owned(),
                args.difficulty,
                general.parse().unwrap_or(0),
            )
        });
    let generals_shot = args.generals_shot;
    let shell_script = args.shell_script.clone();
    let game_script = args.game_script.clone();
    let (shot_after, size) = (args.shot_after, args.size);
    let capture_run = args.replay.is_some() && shot_after.is_some();
    // Draw-rate interpolation: off for scripted, captured and recorded
    // runs, whose pictures are of exact logic frames.
    let interpolate = crate::interpolate::wanted(
        args.autotest.is_some()
            || args.game_test.is_some()
            || !args.shell_script.is_empty()
            || !args.game_script.is_empty()
            || capture_run
            || args.screenshot.is_some()
            || args.record.is_some(),
        args.no_interpolate,
    );
    let args_autotest = args.autotest.is_some();
    let args_audio = args.audio || args.audio_wav.is_some();
    let args_observe_player = args.observe_player;
    let worker = {
        let shared = shared.clone();
        std::thread::Builder::new()
            .name("logic".into())
            .stack_size(256 << 20)
            .spawn(move || {
                let _guard = PanicGuard {
                    shared: shared.clone(),
                    proxy: proxy.clone(),
                };
                // The starts on this thread tell the load screen how far
                // they are.
                {
                    let shared = shared.clone();
                    let proxy = proxy.clone();
                    oxide_hour_tools::load_progress::set_listener(Some(Box::new(move |event| {
                        use oxide_hour_tools::load_progress::LoadEvent;
                        let mut status = lock(&shared.status);
                        match event {
                            LoadEvent::Progress(_) | LoadEvent::Resolved(_) => {
                                status.load.push(event)
                            }
                        }
                        drop(status);
                        let _ = proxy.send_event(());
                    })));
                }
                let mut args = args;
                if !args.setup {
                    // The quit menu's restart plays the command line's game
                    // again.
                    let result = loop {
                        let result = run_chain(&mut args, &shared, &proxy);
                        if result.is_err() || !take_restart(&shared) {
                            break result;
                        }
                    };
                    let message = match &result {
                        Ok(summary) => summary.clone(),
                        Err(error) => format!("error: {error}"),
                    };
                    lock(&shared.status).finished = Some(message);
                    let _ = proxy.send_event(());
                    return result;
                }
                // The shell: each start runs a game, and leaving its score
                // screen comes back for the next.
                let mut played = Vec::new();
                let result = loop {
                    // `restartMissionMenu`: the same game again, as its
                    // start resolved it.
                    if take_restart(&shared) {
                        let game = lock(&shared.restart_game).take();
                        if let Some(game) = game {
                            args.campaign = None;
                            args.lan = None;
                            args.skirmish = Some(Box::new(game));
                            match run_chain(&mut args, &shared, &proxy) {
                                Ok(summary) => played.push(summary),
                                Err(error) => break Err(error),
                            }
                            if lock(&shared.control).quit {
                                break Ok(played.join("\n"));
                            }
                            continue;
                        }
                    }
                    // The shell's sounds play while it waits.
                    let mut shell_audio = InstallPaths::from_env()
                        .ok()
                        .and_then(|paths| ShellAudio::start(&paths, args.audio));
                    let mut loaded = None;
                    let mut replay = None;
                    let choice = loop {
                        if lock(&shared.control).quit {
                            break None;
                        }
                        if let Some(load) = lock(&shared.load_request).take() {
                            loaded = Some(load);
                            break None;
                        }
                        if let Some(file) = lock(&shared.replay_request).take() {
                            replay = Some(file);
                            break None;
                        }
                        let sounds = std::mem::take(&mut *lock(&shared.shell_sounds));
                        if let Some(audio) = &mut shell_audio {
                            audio.play(sounds);
                        }
                        if let Some(choice) = lock(&shared.setup).take() {
                            break Some(choice);
                        }
                        std::thread::sleep(Duration::from_millis(20));
                    };
                    if let Some(audio) = shell_audio {
                        audio.finish();
                    }
                    lock(&shared.shell_sounds).clear();
                    if let Some(file) = replay {
                        // `playbackFile` from the shell: the recording's
                        // game, seen as retail plays one back
                        // (`ReplayObserver`).
                        let observer = args.replay_observer;
                        args.campaign = None;
                        args.lan = None;
                        args.skirmish = None;
                        args.replay = Some(file);
                        args.replay_observer = true;
                        let result = run_chain(&mut args, &shared, &proxy);
                        args.replay = None;
                        args.replay_observer = observer;
                        match result {
                            Ok(summary) => played.push(summary),
                            Err(error) => break Err(error),
                        }
                        let mut control = lock(&shared.control);
                        if control.quit {
                            drop(control);
                            break Ok(played.join("\n"));
                        }
                        control.leave = false;
                        control.paused = false;
                        control.exit = false;
                        continue;
                    }
                    if let Some((start, save)) = loaded {
                        // `loadGame` from the shell: the saved game's
                        // start, resumed.
                        start_game(&mut args, start);
                        args.resume = Some(save);
                        match run_chain(&mut args, &shared, &proxy) {
                            Ok(summary) => played.push(summary),
                            Err(error) => break Err(error),
                        }
                        let mut control = lock(&shared.control);
                        if control.quit {
                            drop(control);
                            break Ok(played.join("\n"));
                        }
                        control.leave = false;
                        control.paused = false;
                        control.exit = false;
                        continue;
                    }
                    let Some(choice) = choice else {
                        break Ok(if played.is_empty() {
                            "left the setup screen".to_owned()
                        } else {
                            played.join("\n")
                        });
                    };
                    args.map =
                        Some(String::from_utf8_lossy(&choice.game.game_info.map).into_owned());
                    args.fps = choice.fps;
                    args.campaign = choice.campaign;
                    args.lan = choice.lan;
                    args.skirmish = Some(Box::new(choice.game));
                    match run_chain(&mut args, &shared, &proxy) {
                        Ok(summary) => played.push(summary),
                        Err(error) => break Err(error),
                    }
                    let mut control = lock(&shared.control);
                    if control.quit {
                        drop(control);
                        break Ok(played.join("\n"));
                    }
                    // `TheShell->showShell`: the window has gone back to
                    // the menu (or a restart follows).
                    control.leave = false;
                    control.paused = false;
                    control.exit = false;
                };
                let message = match &result {
                    Ok(summary) => summary.clone(),
                    Err(error) => format!("error: {error}"),
                };
                lock(&shared.status).finished = Some(message);
                let _ = proxy.send_event(());
                result
            })?
    };
    let mut app = App {
        menus,
        exited: false,
        menu_script: (end_check
            && oxide_hour_core::env::var_os("OXIDE_HOUR_DEBUG_MENUS").is_some())
        .then_some((0, 0)),
        campaign_walk,
        shared: shared.clone(),
        window: None,
        renderer: None,
        hud: None,
        camera: None,
        snow: None,
        snow_sprites: Vec::new(),
        defaults: [37.5, 0.0, 120.0, 310.0, 232.0],
        grid: HeightGrid::default(),
        latest: None,
        cursor: [0.0, 0.0],
        drag: None,
        shift: false,
        attack_armed: false,
        placement: None,
        layout: Layout::default(),
        production_ids: HashMap::new(),
        held: HashSet::new(),
        last_redraw: Instant::now(),
        title: None,
        error: None,
        autotest,
        stopped: None,
        stop_report: None,
        messages: Vec::new(),
        text,
        defeat_told: HashSet::new(),
        cursor_art,
        tip_style,
        tip_timer: mouse_tip::Timer::default(),
        icons: anim2d::Icons::default(),
        mouse_moved_since_draw: false,
        hud_pushed: None,
        cursors: HashMap::new(),
        cursor_shown: None,
        gui_cursors: None,
        scrolling: None,
        game,
        screenshot,
        capture: None,
        ctrl: false,
        cursor_inside: false,
        capture_run,
        double_click: DoubleClick::default(),
        summon_clicks: crate::input::SummonClicks::default(),
        started: Instant::now(),
        extent: [1.0, 1.0],
        radar_panel: None,
        bar_low: None,
        radar_shroud: None,
        // The audio engine (`audio/*`) plugs in here; the autotest logs
        // the calls.
        voices: if args_audio {
            Some(Box::new(shared.voices.clone()))
        } else if args_autotest {
            Some(Box::new(VoiceEcho::default()))
        } else {
            None
        },
        end_check,
        autotest_camera: None,
        ended: None,
        end_captured: false,
        gui_command: None,
        alt: false,
        context_log: Vec::new(),
        generals: generals::Ui::default(),
        tooltip_wait: controlbar::TooltipWait::default(),
        tooltip_clock: Instant::now(),
        tooltip_ui: 0,
        ui_marks: 0,
        transitions: None,
        transition_clock: None,
        diplomacy: diplomacy::Ui::default(),
        observer: observer::Ui::new(args_observe_player),
        radar_events: Vec::new(),
        generals_shot: generals_shot.map(|at| (at, false, false)),
        frame_shot: shot_after.map(|at| (at, false)),
        size,
        setup,
        parked_setup: None,
        setup_shot: 0,
        shell_script,
        shell_pass: 0,
        load_start_pass: None,
        load_take: false,
        game_script,
        game_redraws: 0,
        shell_capture: None,
        score_reveal: None,
        replayed: false,
        views: [None; 8],
        recorder: record.map(crate::watch3d::Recorder::new),
        record_frames,
        campaigns,
        script_ui: script_ui::ScriptUi::default(),
        script_tick: 0,
        pose_serial: 0,
        shake: crate::view_fx::ViewShake::new(Default::default()),
        screen_filter: Default::default(),
        pan_blur: PanBlur::default(),
        interp: crate::interpolate::Interpolator::new(interpolate),
        ghost_bones: Vec::new(),
        blended_last: false,
    };
    event_loop
        .run_app(&mut app)
        .map_err(|e| io::Error::other(e.to_string()))?;
    lock(&shared.control).quit = true;
    if let Some(recorder) = &mut app.recorder {
        recorder.finish()?;
    }
    let logic = worker
        .join()
        .map_err(|_| io::Error::other("the logic thread panicked"))?;
    if let Some(error) = app.error {
        return Err(error);
    }
    eprintln!("{}", logic?);
    if end_check {
        return match app.ended {
            Some(Outcome::Victory) => {
                eprintln!("debug: the game ended in VICTORY");
                Ok(())
            }
            other => Err(io::Error::other(format!(
                "debug: expected VICTORY, the game ended with {other:?}"
            ))),
        };
    }
    if let Some(game) = app.game {
        return match game.done {
            Some(report) => {
                eprintln!("game-test finished: {report}");
                Ok(())
            }
            None => Err(io::Error::other("game-test: quit before the game ended")),
        };
    }
    match app.autotest.map(|t| t.result) {
        None => Ok(()),
        Some(Some(Ok(report))) => {
            eprintln!("autotest passed: {report}");
            Ok(())
        }
        Some(Some(Err(report))) => Err(io::Error::other(format!("autotest failed: {report}"))),
        Some(None) => Err(io::Error::other("autotest failed: quit before it finished")),
    }
}
