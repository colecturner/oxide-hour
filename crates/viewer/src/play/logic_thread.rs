//! The logic thread: [`run_logic`] waits for the setup screen's choice (or a
//! save, a replay or a campaign mission), runs the game at 30 frames a
//! second through `headless`, applies the window's orders and clicks at
//! each frame's start and publishes a [`Snapshot`] after it. A game that
//! ends goes back to the shell, restarts or chains to the next mission.
//!
//! Replays play back through [`run_replay_seat`]. [`LoadQueue`] carries the
//! load screen's progress calls to the window in retail's order.

use super::*;

/// One of the load screen's updates.
#[derive(Debug, Clone)]
pub(super) enum LoadUpdate {
    /// `LoadScreen::init` with the resolved game.
    Resolved(Box<oxide_hour_formats::game_info::GameInfo>),
    /// `LoadScreen::update(percent)`.
    Progress(i32),
}

/// The load screen's updates in retail's order. The port's start reports
/// the particle and map loads before it resolves the random sides, which
/// retail's `startNewGame` resolves first (`ea-GameLogic.cpp:1252-1299`),
/// and it has no `LOAD_PROGRESS_START`: those come after the resolve,
/// as retail's `init` and `updateLoadProgress(LOAD_PROGRESS_START)` go.
#[derive(Debug, Default)]
pub(super) struct LoadQueue {
    pub(super) events: std::collections::VecDeque<LoadUpdate>,
    pub(super) resolved: bool,
    pub(super) early: Vec<i32>,
}

impl LoadQueue {
    pub(super) fn push(&mut self, event: oxide_hour_tools::load_progress::LoadEvent<'_>) {
        use oxide_hour_tools::load_progress::{stage, LoadEvent};
        match event {
            LoadEvent::Progress(p) if p == stage::POST_PARTICLE_INI_LOAD => {
                // A new start.
                self.resolved = false;
                self.early.clear();
                self.early.push(p);
            }
            LoadEvent::Progress(p) if !self.resolved => self.early.push(p),
            LoadEvent::Progress(p) => self.events.push_back(LoadUpdate::Progress(p)),
            LoadEvent::Resolved(game) => {
                self.resolved = true;
                self.events
                    .push_back(LoadUpdate::Resolved(Box::new(game.clone())));
                self.events.push_back(LoadUpdate::Progress(stage::START));
                for p in self.early.drain(..) {
                    self.events.push_back(LoadUpdate::Progress(p));
                }
            }
        }
    }

    /// The next update a load screen draw shows: `init` comes with its
    /// first `update`.
    pub(super) fn pop(&mut self) -> Vec<LoadUpdate> {
        let mut out = Vec::new();
        while let Some(e) = self.events.pop_front() {
            let resolved = matches!(e, LoadUpdate::Resolved(_));
            out.push(e);
            if !resolved {
                break;
            }
        }
        out
    }
}

/// Whether the quit menu asked for a restart, clearing the request and the
/// ended game's state (`clearGameData(FALSE)`: no score screen).
pub(super) fn take_restart(shared: &Shared) -> bool {
    let mut control = lock(&shared.control);
    if !control.restart || control.quit {
        return false;
    }
    control.restart = false;
    control.paused = false;
    control.exit = false;
    control.leave = false;
    drop(control);
    *lock(&shared.status) = Status::default();
    lock(&shared.orders).clear();
    lock(&shared.clicks).clear();
    *lock(&shared.human) = None;
    true
}

/// The score screen's `ButtonContinue` asked for the next (or the same)
/// mission: the ended game's state goes as a restart's does.
pub(super) fn take_next_campaign(shared: &Shared) -> Option<CampaignGame> {
    if lock(&shared.control).quit {
        return None;
    }
    let next = lock(&shared.next_campaign).take()?;
    lock(&shared.control).restart = true;
    take_restart(shared).then_some(next)
}

/// [`run_logic`], then for a single player game each mission the score
/// screen continues to, and the quit menu's restarts of it; the
/// summaries joined.
pub(super) fn run_chain(
    args: &mut PlayArgs,
    shared: &Shared,
    proxy: &EventLoopProxy<()>,
) -> io::Result<String> {
    let mut played = Vec::new();
    loop {
        let result = run_logic(args, shared, proxy);
        args.resume = None;
        *lock(&shared.save_description) = None;
        played.push(result?);
        // `loadGame`: the saved game's start, resumed.
        let load = lock(&shared.load_request).take();
        if let Some((start, save)) = load {
            take_restart(shared);
            start_game(args, start);
            args.resume = Some(save);
            continue;
        }
        if let Some(next) = take_next_campaign(shared) {
            args.campaign = Some(next);
            continue;
        }
        if args.campaign.is_some() && take_restart(shared) {
            continue;
        }
        return Ok(played.join("\n"));
    }
}

/// The frames `OXIDE_HOUR_DEBUG_SAVELOAD` compares after its save.
pub(super) const DEBUG_SAVE_LOAD_FRAMES: u32 = 300;

/// The logic CRC, as the replay check computes it.
pub(super) fn logic_crc_of(frame: &LiveFrame<'_, '_>) -> u32 {
    let list = &*frame.list;
    oxide_hour_logic::logic_crc::logic_crc(
        list,
        frame.ctx.weapons,
        frame.ctx.random,
        frame.ctx.players,
        frame.ctx.ai_data,
        &[],
        &mut |crc| oxide_hour_logic::ai_crc::crc_ai_groups(&list.ai_groups, crc),
    )
}

/// `OXIDE_HOUR_DEBUG_SAVELOAD=<frame>`: the game saves itself before that
/// frame, runs on [`DEBUG_SAVE_LOAD_FRAMES`] frames, then loads the save
/// and checks that the resumed game has the same logic CRC each of those
/// frames; then the program ends. True when the game is to stop here.
pub(super) fn debug_save_load_step(
    at: u32,
    frame: &mut LiveFrame<'_, '_>,
    shared: &Shared,
    start: &crate::save_play::GameStart,
    view: Option<oxide_hour_tools::save_game::TacticalView>,
    resumed: bool,
) -> io::Result<bool> {
    let f = frame.ctx.frame;
    if f < at {
        return Ok(false);
    }
    let file = std::env::temp_dir().join("oxide-hour-debug.sav");
    let end = at + DEBUG_SAVE_LOAD_FRAMES;
    if !resumed {
        if f == at {
            let context = crate::save_play::SaveContext {
                start,
                map_name: frame.map_name,
                map_bytes: frame.map_file,
                campaign: None,
            };
            let save = crate::save_play::make_save(frame, &context, view, "debug")?;
            std::fs::write(&file, save.write()?)?;
            eprintln!("saveload: saved {} before frame {f}", file.display());
        }
        if f < end {
            let crc = logic_crc_of(frame);
            lock(&shared.debug_crcs).push((f, crc));
            return Ok(false);
        }
        let (start, save) = crate::save_play::load(&file)?;
        *lock(&shared.load_request) = Some((start, Box::new(save)));
        lock(&shared.control).restart = true;
        return Ok(true);
    }
    if f < end {
        let crc = logic_crc_of(frame);
        let expected = lock(&shared.debug_crcs)
            .iter()
            .find(|(g, _)| *g == f)
            .map(|&(_, c)| c);
        if expected != Some(crc) {
            eprintln!("saveload: frame {f}: CRC {crc:08X}, the saved game's {expected:08X?}");
            lock(&shared.control).quit = true;
            return Ok(true);
        }
        return Ok(false);
    }
    eprintln!("saveload: the resumed game matched {DEBUG_SAVE_LOAD_FRAMES} frames from frame {at}");
    let _ = std::fs::remove_file(&file);
    lock(&shared.control).quit = true;
    Ok(true)
}

/// `View::xfer`'s camera: its angle and the point it looks at, on the
/// ground.
pub(super) fn tactical_view(
    view: &script_ui::LogicView,
) -> oxide_hour_tools::save_game::TacticalView {
    let c = &view.camera;
    oxide_hour_tools::save_game::TacticalView {
        angle: c.angle,
        position: [c.pos[0], c.pos[1], c.ground],
    }
}

/// What `args` starts, for a save's start block.
pub(super) fn game_start(args: &PlayArgs) -> crate::save_play::GameStart {
    use crate::save_play::{CommandGame, GameStart};
    match (&args.campaign, &args.skirmish) {
        (Some(c), _) => GameStart::Campaign(c.clone()),
        (None, Some(s)) => GameStart::Skirmish(s.clone()),
        (None, None) => GameStart::Command(CommandGame {
            map: args.map.clone(),
            faction: args.faction.clone(),
            ai_faction: args.ai_faction.clone(),
            difficulty: args.difficulty,
            seed: args.seed,
            opponents: args.opponents,
            setup: args.game_setup.clone(),
        }),
    }
}

/// `args` set to start a loaded save's game.
pub(super) fn start_game(args: &mut PlayArgs, start: crate::save_play::GameStart) {
    use crate::save_play::GameStart;
    match start {
        GameStart::Campaign(c) => {
            args.campaign = Some(c);
            args.skirmish = None;
        }
        GameStart::Skirmish(s) => {
            args.campaign = None;
            args.skirmish = Some(s);
        }
        GameStart::Command(c) => {
            args.campaign = None;
            args.skirmish = None;
            args.map = c.map;
            args.faction = c.faction;
            args.ai_faction = c.ai_faction;
            args.difficulty = c.difficulty;
            args.seed = c.seed;
            args.opponents = c.opponents;
            args.game_setup = c.setup;
        }
    }
}

/// `setEditDescription`: a campaign's name and mission number, else the
/// map's file name without its extension.
pub(super) fn save_description(
    args: &PlayArgs,
    fs: &mut FileSystem,
    text: &generals::Text,
    map: &[u8],
) -> String {
    if let Some(game) = &args.campaign {
        let campaigns = crate::campaign::Campaigns::load(fs);
        if let Some(c) = campaigns.campaign(game) {
            return format!(
                "{} {}",
                text.fetch_shown(&c.campaign_name_label),
                game.mission + 1
            );
        }
    }
    let leaf = map.rsplit(|&b| b == b'\\').next().unwrap_or(map);
    let leaf = String::from_utf8_lossy(leaf).into_owned();
    match leaf.len().checked_sub(4) {
        Some(n) if leaf.as_bytes()[n] == b'.' => leaf[..n].to_owned(),
        _ => leaf,
    }
}

/// The ended game waits for its score screen to be left (or a quit).
pub(super) fn wait_to_leave(shared: &Shared) {
    loop {
        let control = lock(&shared.control);
        if control.quit || control.leave || control.restart {
            break;
        }
        drop(control);
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// `TheSkirmishGameInfo` once the game has started: `startNewGame`'s
/// `populateRandomSideAndColor` and `populateRandomStartPosition` replaced
/// each random side, colour and start spot in its slots, which is what
/// `restartMissionMenu` starts again from. They are read back from the
/// players the slots became. The restart reseeds with `InitRandom(0)`.
pub(super) fn resolved_game(
    game: &SkirmishGame,
    frame: &mut LiveFrame<'_, '_>,
    colours: &[u32],
) -> SkirmishGame {
    let mut resolved = game.clone();
    for (index, slot) in resolved.game_info.slots.iter_mut().enumerate() {
        if !slot.is_occupied() {
            continue;
        }
        let key = frame
            .ctx
            .name_keys
            .name_to_key(format!("player{index}").as_bytes());
        let Some(p) = frame.ctx.players.find_player_with_name_key(key) else {
            continue;
        };
        let player = &frame.ctx.players.players[p];
        if let Some(template) = player.template {
            slot.player_template = template as i32;
        }
        slot.start_pos = player.mp_start_index;
        if let Some(c) = colours
            .iter()
            .position(|&c| c | 0xff00_0000 == player.color)
        {
            slot.color = c as i32;
        }
    }
    resolved.game_info.seed = 0;
    resolved
}

pub(super) fn run_logic(
    args: &PlayArgs,
    shared: &Shared,
    proxy: &EventLoopProxy<()>,
) -> io::Result<String> {
    let paths = InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    // A user map's own files (`map.ini`, textures) resolve from the user
    // data's `Maps`.
    if let Some(root) = oxide_hour_tools::lan_replay::user_data_dir() {
        fs.set_user_data_root(root);
    }
    let camera = play_camera_defaults(&mut fs);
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
    let mut library = ModelLibrary::new();
    let scene = PlayScene::new(&mut fs, &mut library);
    let mut images = ImageLoader::new(&mut fs);
    let anims = Arc::new(anim2d::Library::new(images.animations(&mut fs)));
    let mut loaders = Loaders {
        library,
        images,
        anims,
        difficulty: args.difficulty,
        names: None,
        score_screen: None,
        advice: None,
        scene,
        text: generals::Text::load(&mut fs),
        end_screens: HashMap::new(),
        ammo_place: icons::AmmoPipPlace::load(&mut fs),
        power_bar: None,
        chrome: None,
        replay_selection: args
            .replay
            .as_ref()
            .filter(|_| !args.replay_selects)
            .map(|_| None),
        client_selects: args
            .replay
            .as_ref()
            .filter(|_| args.replay_selects)
            .map(|_| (0, None)),
        defeat_untold: None,
        idle_workers: Vec::new(),
        superweapons: crate::superweapons::Superweapons::new(),
        superweapon_eva: Vec::new(),
        radius_cursors: crate::radius_cursor::load(&mut fs),
        radius_textures: HashMap::new(),
        floating: None,
        floating_frame: None,
        selection_flash: crate::watch3d::play_selection_flash(&mut fs),
        flashes: HashMap::new(),
        was_selected: HashSet::new(),
        campaign: args.campaign.is_some(),
        radar_shroud: radar::RadarShroudState::default(),
        radar_overlay: None,
        slots: Vec::new(),
        building: HashSet::new(),
        ui_watch: Default::default(),
        local_player: None,
        observer: crate::observer::Builder::new(),
        chrome_observer: false,
    };
    *lock(&shared.campaign) = args.campaign.clone();
    if args.campaign.is_some() {
        // The quit menu restarts a mission from its own game.
        *lock(&shared.restart_game) = None;
    }
    let mut audio = PlayAudio::start(
        &paths,
        args.audio,
        args.audio_wav.clone(),
        args.music,
        shared.voices.clone(),
    );
    let mut have_map = false;
    // `OXIDE_HOUR_UI_DUMP`: the interface state, for comparing clients.
    let mut ui_dump = ui_dump::UiDump::from_env()?;
    let mut radar_watch = (
        crate::audio::eva::Watch::default(),
        crate::audio::eva::Eva::new(Default::default()),
        oxide_hour_data::audio::MiscAudio::default(),
    );
    // A loaded save's logic, loaded at the first frame; or an older save's
    // journal, run to its frame with the client's answers given again.
    let start = game_start(args);
    let saved = args.resume.clone();
    let mut resume = saved
        .as_ref()
        .and_then(|s| s.journal.clone())
        .map(oxide_hour_tools::save_game::Resume::new);
    let journal = resume
        .as_ref()
        .map(oxide_hour_tools::save_game::JournalState::resumed);
    let mut pending_load = saved.as_ref().filter(|s| s.journal.is_none());
    if let Some(r) = &resume {
        eprintln!("load: running the save's journal to frame {}", r.frame());
    }
    let debug_save_load = oxide_hour_core::env::var("OXIDE_HOUR_DEBUG_SAVELOAD")
        .ok()
        .and_then(|f| f.parse::<u32>().ok());
    // The scripts' `TheTacticalView`, and the client updates so far.
    let mut view: Option<Rc<RefCell<script_ui::LogicView>>> = None;
    let mut tick: u64 = 0;
    let mut decided: Option<u32> = None;
    let mut due = Instant::now();
    // The game script's world steps, for this thread to apply.
    let mut world_script: Vec<(u32, world_steps::WorldStep)> = args
        .game_script
        .iter()
        .filter_map(|s| match &s.step {
            ShellStep::World(w) => Some((s.frame, w.clone())),
            _ => None,
        })
        .collect();
    world_script.sort_by_key(|(f, _)| *f);
    // World steps change the logic outside the command stream: a replay or
    // LAN game would desync, so they are local test fixtures only.
    if !world_script.is_empty() && (args.lan.is_some() || args.replay.is_some()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "game-script world steps (place, fire, move, kill, bases) only run in a local game, not a replay or LAN game",
        ));
    }
    let mut world = world_steps::World::default();
    // The shell's game names its computers by their slots; the command
    // line's one computer is named by its difficulty.
    if args.skirmish.is_some() {
        loaders.difficulty = -1;
    }
    // The multiplayer colours, to name each player's resolved colour.
    let colours = if args.skirmish.is_some() {
        multiplayer_colours(&mut fs)
    } else {
        Vec::new()
    };
    // `RecorderClass::stopPlayback`: once the recording's last command is
    // played, `MSG_CLEAR_GAME_DATA` ends the game on its score screen.
    let replay = args.replay.as_ref().and_then(|path| {
        let bytes = std::fs::read(path).ok()?;
        oxide_hour_formats::replay::parse_replay(&bytes).ok()
    });
    let replay_end = replay
        .as_ref()
        .and_then(|r| r.commands.iter().map(|c| c.frame).max());
    // `TheGameInfo`: the recording's, or the shell's skirmish.
    if let Some(info) = replay.as_ref().and_then(|r| r.header.game_info.as_ref()) {
        loaders.slots = info.slots.to_vec();
    } else if let Some(game) = &args.skirmish {
        loaders.slots = game.game_info.slots.to_vec();
    }
    drop(replay);
    let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
        // `--replay-observer`: playback's local player is `ReplayObserver`.
        if args.replay_observer {
            if let Some(observer) = replay_observer(frame.ctx) {
                frame.human = observer;
            }
        }
        // A LAN desync recovery replaced the logic: rebuild the client's
        // state derived from the old one, as retail's load rebuilds the
        // client from the logic (the drawables come from the logic anew
        // every frame).
        if crate::setup::lan_shell::take_resynced() {
            loaders.scene = PlayScene::new(&mut fs, &mut loaders.library);
            loaders
                .scene
                .load_water_tracks(&mut fs, &mut loaders.library, frame.map_name);
            loaders.flashes.clear();
            loaders.was_selected.clear();
        }
        if !have_map {
            have_map = true;
            if let Some(game) = &args.skirmish {
                *lock(&shared.restart_game) = Some(resolved_game(game, frame, &colours));
            }
            let started = Instant::now();
            let map = build_map(frame, &mut fs, &mut loaders.library, camera);
            loaders
                .scene
                .load_water_tracks(&mut fs, &mut loaders.library, frame.map_name);
            {
                use oxide_hour_tools::load_progress::{stage, update};
                // The terrain and the models it needs are the preload; the
                // start camera comes with them.
                update(stage::POST_PRELOAD_ASSETS);
                update(stage::POST_STARTING_CAMERA);
                update(stage::POST_STARTING_CAMERA_2);
                update(stage::END);
            }
            // The camera the window starts the map with.
            let start = script_ui::ViewPose {
                target: map.start,
                yaw: map.camera[1].to_radians(),
                ground: map.ground,
                height: map.camera[3],
                fx_pitch: 1.0,
            };
            let logic_view = Rc::new(RefCell::new(script_ui::LogicView::new(
                map.grid.clone(),
                camera[4],
                camera[3],
                start,
            )));
            logic_view.borrow_mut().partition_cell = frame.list.partition.cell_size;
            view = Some(logic_view.clone());
            eprintln!(
                "terrain: {} cells ({:.1}s); you are player {}, the computer {}",
                map.mesh.indices.len() / 6,
                started.elapsed().as_secs_f32(),
                frame.human,
                frame.computer
            );
            *lock(&shared.human) = Some(frame.human);
            // The window takes the scripts' client actions, and the view
            // their camera; while an older save's journal runs, its
            // answers are the journal's.
            if args.replay_selects {
                frame.list.selections.client_log = Some(Vec::new());
            }
            if let Some(scripts) = frame.list.scripts.as_mut() {
                scripts.client_actions = Some(Vec::new());
                scripts.view = Some(match &journal {
                    Some(journal) => {
                        let journaled = oxide_hour_tools::save_game::JournalView {
                            inner: ViewHook(logic_view),
                            state: journal.clone(),
                        };
                        ViewHook(Rc::new(RefCell::new(journaled)))
                    }
                    None => ViewHook(logic_view),
                });
            }
            *lock(&shared.no_save_quit) = args.replay.is_some() || args.lan.is_some();
            *lock(&shared.replay_playback) = args.replay.is_some();
            *lock(&shared.save_description) = Some(save_description(
                args,
                &mut fs,
                &loaders.text,
                frame.map_name,
            ));
            if args.audio_wav.is_some() {
                eprintln!("audio: the recording starts at frame {}", frame.ctx.frame);
            }
            // The sounds the human hears: their shroud, their players'
            // filters and their EVA.
            if let Some(audio) = &mut audio {
                audio.set_local_player(Some(frame.human));
            }
            {
                // The roads' textures go up before the roads.
                let mut status = lock(&shared.status);
                status
                    .new_textures
                    .append(&mut loaders.library.new_textures);
                status.map = Some(map);
            }
            let _ = proxy.send_event(());
            due = Instant::now();
        }
        // `GameState::loadGame`: the save's logic loaded into the game just
        // started, which then runs the saved frame next; the window draws
        // the loaded objects from the next frame, and the camera stands
        // where the save's `CHUNK_TacticalView` has it.
        if let Some(save) = pending_load.take() {
            let started_at = frame.ctx.frame;
            oxide_hour_tools::save_game::load_logic(frame, save)?;
            if let (Some(v), Some(tactical)) = (&view, save.view) {
                let [x, y, _] = tactical.position;
                v.borrow_mut().place([x, y], tactical.angle);
            }
            eprintln!(
                "load: loaded at frame {} into the game started at frame {started_at}",
                frame.ctx.frame
            );
            lock(&shared.orders).clear();
            lock(&shared.clicks).clear();
            due = Instant::now();
        }
        if let Some(journal) = &journal {
            journal.frame.set(frame.ctx.frame);
        }
        // An older save runs its journal unpaced and undrawn to its frame.
        if let (Some(r), Some(journal)) = (&mut resume, &journal) {
            if r.replaying(frame.ctx.frame) {
                lock(&shared.orders).clear();
                lock(&shared.clicks).clear();
                r.append(frame.ctx.frame, frame.commands)?;
                journal
                    .journal
                    .borrow_mut()
                    .record(frame.ctx.frame, frame.commands);
                // The window's share of the scripts' actions is not shown.
                let _ = frame
                    .list
                    .scripts
                    .as_mut()
                    .and_then(|s| s.client_actions.as_mut())
                    .map(std::mem::take);
                if let Some(v) = &view {
                    let (list, ctx) = (&*frame.list, &*frame.ctx);
                    let object_at = |id| {
                        list.find(id).map(|i| script_ui::Tracked {
                            pos: list.objects[i].position,
                            orientation: list.objects[i].orientation,
                            flying: oxide_hour_logic::script_engine::is_flying(list, ctx, i)
                                .unwrap_or(false),
                        })
                    };
                    v.borrow_mut().update(None, &object_at);
                }
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                return Ok(true);
            }
            if let Some(diverged) = journal.diverged.get() {
                eprintln!("load: the client's answers diverged at frame {diverged}");
            }
            if let Some(save) = &saved {
                save.verify(frame.list)?;
            }
            eprintln!("load: resumed at frame {}", frame.ctx.frame);
            resume = None;
            due = Instant::now();
        }
        if let Some(at) = debug_save_load {
            let tactical = view.as_ref().map(|v| tactical_view(&v.borrow()));
            if debug_save_load_step(at, frame, shared, &start, tactical, saved.is_some())? {
                return Ok(false);
            }
        }
        let speed = loop {
            // `GameState::saveGame`, from the frame the game is paused on.
            let request = lock(&shared.save_request).take();
            if let Some((file, description)) = request {
                let context = crate::save_play::SaveContext {
                    start: &start,
                    map_name: frame.map_name,
                    map_bytes: frame.map_file,
                    campaign: None,
                };
                let tactical = view.as_ref().map(|v| tactical_view(&v.borrow()));
                let written = crate::save_play::make_save(frame, &context, tactical, &description)
                    .and_then(|save| save.write())
                    .and_then(|bytes| {
                        if let Some(dir) = file.parent() {
                            std::fs::create_dir_all(dir)?;
                        }
                        std::fs::write(&file, bytes)
                    });
                match written {
                    Ok(()) => eprintln!("save: {} at frame {}", file.display(), frame.ctx.frame),
                    Err(error) => eprintln!("save: {}: {error}", file.display()),
                }
            }
            let control = lock(&shared.control);
            if control.quit || control.restart {
                return Ok(false);
            }
            if control.exit {
                break None;
            }
            if !control.paused {
                break Some(control.speed);
            }
            drop(control);
            if let Some(audio) = &mut audio {
                audio.idle();
            }
            std::thread::sleep(Duration::from_millis(5));
            due = Instant::now();
        };
        let replay_over = replay_end.is_some_and(|end| frame.ctx.frame > end);
        let speed = speed.filter(|_| !replay_over);
        let Some(speed) = speed else {
            // `exitQuitMenu`'s `MSG_CLEAR_GAME_DATA` (or a replay's end):
            // `clearGameData` shows the score screen, and the game waits
            // to be left.
            take_academy_client(shared, frame);
            let shot = snapshot(frame, &mut fs, &mut loaders, None, None, true);
            publish(shared, &mut loaders, shot);
            lock(&shared.status).grace_done = true;
            let _ = proxy.send_event(());
            wait_to_leave(shared);
            return Ok(false);
        };
        // Under a time multiplier the logic runs that many frames a drawn
        // one, the limit (`minTime`) on the drawn ones.
        let multiplier = view.as_ref().map_or(1, |v| v.borrow().time_multiplier());
        due += Duration::from_secs_f64(
            1.0 / (f64::from(args.fps.max(1)) * f64::from(speed) * f64::from(multiplier)),
        );
        let now = Instant::now();
        if args.lan.is_some() {
            // The LAN game network paces the frames.
            due = now;
        } else if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(250) {
            due = now - Duration::from_millis(250);
        }
        // The game script's world steps due by this frame.
        while world_script.first().is_some_and(|s| s.0 <= frame.ctx.frame) {
            let (_, step) = world_script.remove(0);
            world.run(frame, &step)?;
        }
        // The window's orders join this frame's command list.
        for message in std::mem::take(&mut *lock(&shared.orders)) {
            frame.commands.append(message);
        }
        // Then the world clicks, evaluated against the state this frame
        // starts from.
        let clicks = std::mem::take(&mut *lock(&shared.clicks));
        let hover = *lock(&shared.hover);
        let (messages, events, hint) =
            context::run_clicks(frame.list, frame.ctx, frame.human, clicks, hover);
        for message in messages {
            frame.commands.append(message);
        }
        if args.debug_kill_enemy == Some(frame.ctx.frame) && args.campaign.is_some() {
            // A mission ends only by its scripts: `DEMO_WIN`'s
            // `debugVictory` runs their `VICTORY`.
            eprintln!("debug: instant win at frame {}", frame.ctx.frame);
            oxide_hour_logic::script_engine::debug_victory(frame.list, frame.ctx)?;
        } else if args.debug_kill_enemy == Some(frame.ctx.frame) {
            // The computers resign as quitting players do: each one's own
            // `MSG_SELF_DESTRUCT(transferAssets = false)`.
            let mut quitting = vec![frame.computer];
            if let Some(game) = &args.skirmish {
                quitting = (0..game.game_info.slots.len())
                    .filter(|&s| s != game.local_slot && game.game_info.slots[s].is_occupied())
                    .filter_map(|s| {
                        let key = frame
                            .ctx
                            .name_keys
                            .name_to_key(format!("player{s}").as_bytes());
                        frame.ctx.players.find_player_with_name_key(key)
                    })
                    .collect();
            }
            for player in quitting {
                let mut m = GameMessage::new(MSG_SELF_DESTRUCT, player as i32);
                m.append_boolean_argument(false);
                eprintln!(
                    "debug: player {player} resigns at frame {}",
                    frame.ctx.frame
                );
                frame.commands.append(m);
            }
        }
        if let Some(journal) = &journal {
            journal
                .journal
                .borrow_mut()
                .record(frame.ctx.frame, frame.commands);
        }
        let actions = frame
            .list
            .scripts
            .as_mut()
            .and_then(|s| s.client_actions.as_mut())
            .map(std::mem::take)
            .unwrap_or_default();
        let (script, sounds) = script_ui::resolve(&actions, frame.list, frame.ctx);
        // The client's update before the logic's: the scripted camera moves.
        tick += 1;
        let pose = view.as_ref().and_then(|v| {
            let (list, ctx) = (&*frame.list, &*frame.ctx);
            let object_at = |id| {
                list.find(id).map(|i| script_ui::Tracked {
                    pos: list.objects[i].position,
                    orientation: list.objects[i].orientation,
                    flying: oxide_hour_logic::script_engine::is_flying(list, ctx, i)
                        .unwrap_or(false),
                })
            };
            v.borrow_mut().update(*lock(&shared.view_pose), &object_at)
        });
        if let Some(audio) = &mut audio {
            audio.script_sounds(&sounds, frame.human);
            for name in loaders.superweapon_eva.drain(..) {
                audio.eva_should_play(name);
            }
            audio.queue_client_fx(&loaders.scene.take_tree_sounds());
            audio.truck_sounds(&loaders.scene.take_truck_sounds());
            audio.frame(frame.list, frame.ctx, frame.human);
            if let Some(v) = &view {
                v.borrow_mut().music = audio.music_status();
            }
        }
        let query = *lock(&shared.placement);
        let aim = *lock(&shared.radius_aim);
        // The player observer shows the looked-at player's view: the
        // snapshot is taken as that player, the bar still the observer's.
        let local = frame.human;
        let observed = *lock(&shared.observed);
        loaders.local_player = observed.map(|_| local);
        if let Some(p) = observed {
            frame.human = p;
        }
        loaders.scene.set_view_region(*lock(&shared.view_region));
        take_academy_client(shared, frame);
        let mut shot = snapshot(frame, &mut fs, &mut loaders, query, aim, false);
        frame.human = local;
        loaders.local_player = None;
        let shakes = std::mem::take(&mut shot.script);
        shot.script = script
            .into_iter()
            .chain(shakes.into_iter().map(|(_, e)| e))
            .map(|e| (tick, e))
            .collect();
        let filter = view
            .as_ref()
            .map_or(Default::default(), |v| v.borrow().filter_draw);
        shot.script_ticks = vec![(tick, frame.ctx.frame, filter)];
        shot.camera = pose;
        // The radar's events come from the logic's state whether or not
        // audio plays (`Object::attemptDamage`, `ProductionUpdate`,
        // `DozerAIUpdate`, `Object::onDie`).
        radar_watch.0.observe(
            frame.list,
            frame.ctx,
            frame.human,
            &mut radar_watch.1,
            &radar_watch.2,
        );
        shot.radar = radar_watch.0.take_radar_events();
        shot.messages = radar_watch.0.take_messages();
        shot.last_radar_event = radar_watch.0.last_radar_event();
        if let Some(dump) = &mut ui_dump {
            dump.frame(frame, &shot, &loaders)?;
        }
        shot.events = events;
        shot.hint = hint;
        shot.tip = lock(&shared.mouseover).and_then(|id| {
            let names = loaders.names.as_deref().unwrap_or_default();
            object_tip(frame.list, frame.ctx, frame.human, id, &loaders.text, names)
        });
        let ended = shot.outcome;
        publish(shared, &mut loaders, shot);
        let _ = proxy.send_event(());
        if args.shot_after == Some(frame.ctx.frame) {
            // `--screenshot-after`: the window draws this frame before the
            // logic goes on.
            while lock(&shared.status).recorded < Some(frame.ctx.frame) {
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            due = Instant::now();
        }
        if args.records(frame.ctx.frame) {
            // The window records every frame of the range.
            while lock(&shared.status).recorded < Some(frame.ctx.frame) {
                if lock(&shared.control).quit {
                    return Ok(false);
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            due = Instant::now();
        }
        if let Some(outcome) = ended {
            // The game is decided. Retail's logic runs on behind the
            // victory message until the score screen; this one runs
            // `END_GRACE` frames more (slow deaths and their sounds), then
            // stops until the window closes.
            let at = *decided.get_or_insert_with(|| {
                eprintln!(
                    "game over at frame {}: {} (alliance decided at frame {})",
                    frame.ctx.frame,
                    outcome.label(),
                    frame.ctx.players.end_frame
                );
                frame.ctx.frame
            });
            // A replay plays on to its recording's end: a multiplayer
            // victory starts no end-game timer (only the scripts' and a CRC
            // mismatch's `startEndGameTimer` do), and `stopPlayback`'s
            // `MSG_CLEAR_GAME_DATA` ends it (`replay_over` above). Retail's
            // score screen after 11-25-57 counts a unit Hulk loses at frame
            // 7873, 147 frames after the game is decided.
            if replay_end.is_some() || frame.ctx.frame < at + END_GRACE {
                return Ok(true);
            }
            lock(&shared.status).grace_done = true;
            let _ = proxy.send_event(());
            wait_to_leave(shared);
            return Ok(false);
        }
        Ok(true)
    };
    {
        use oxide_hour_tools::kaiju::{kaiju_armed, KaijuGame};
        let game = match (
            &args.replay,
            &args.campaign,
            &args.skirmish,
            args.lan.as_deref(),
        ) {
            (Some(_), _, _, _) => KaijuGame::Replay,
            (None, None, Some(_), Some(start)) => KaijuGame::Lan(start.capabilities),
            (None, Some(_), _, _) => KaijuGame::Campaign,
            _ => KaijuGame::Skirmish,
        };
        *lock(&shared.kaiju_armed) = kaiju_armed(game);
    }
    let summary = match (&args.replay, &args.campaign, &args.skirmish) {
        (Some(path), _, _) => run_replay_seat(&paths, path, &mut on_frame),
        (None, None, Some(_)) if args.lan.is_some() => {
            let start = args.lan.as_deref().expect("LAN start");
            crate::setup::lan_shell::run_lan(&paths, start, on_frame)
        }
        (None, Some(game), _) => run_campaign_game(&paths, game, on_frame),
        (None, None, Some(game)) => run_skirmish_game(&paths, game, on_frame),
        (None, None, None) => run_skirmish_with(&paths, &options, &args.game_setup, on_frame),
    };
    if let Some(audio) = audio {
        audio.finish();
    }
    let summary = summary?;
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

/// `findPlayerWithNameKey("ReplayObserver")`, the key read back rather
/// than made.
pub(super) fn replay_observer(ctx: &NewObjectContext<'_>) -> Option<usize> {
    ctx.players
        .players
        .iter()
        .take(ctx.players.player_count)
        .position(|p| ctx.name_keys.key_to_name(p.name_key) == Some(&b"ReplayObserver"[..]))
}

/// `--replay`: the recording played as a replay is (`run_replay_file`),
/// its local slot the live seat whose frames `on_frame` sees, the first
/// other occupied slot its computer.
pub(super) fn run_replay_seat(
    paths: &InstallPaths,
    path: &Path,
    on_frame: &mut dyn FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
) -> io::Result<oxide_hour_tools::headless::ScenarioSummary> {
    run_replay_seat_as(paths, path, None, on_frame)
}

/// [`run_replay_seat`] seen from `slot`'s player when given.
pub(super) fn run_replay_seat_as(
    paths: &InstallPaths,
    path: &Path,
    slot: Option<usize>,
    on_frame: &mut dyn FnMut(&mut LiveFrame<'_, '_>) -> io::Result<bool>,
) -> io::Result<oxide_hour_tools::headless::ScenarioSummary> {
    use oxide_hour_tools::replay::{run_replay_file, LiveSeat, ReplayOptions};
    // `run_replay_file` checks the game options against the loaded
    // stores (`readReplayHeader`), so a mod's extra player templates
    // pass; the header's own parse has the stock sizes.
    let replay = oxide_hour_formats::replay::parse_replay(&std::fs::read(path)?)?;
    let human_slot = match slot {
        Some(slot) => slot,
        None => usize::try_from(replay.header.local_player_index)
            .map_err(|_| io::Error::other("the replay has no local player"))?,
    };
    let computer_slot = replay
        .header
        .game_info
        .as_ref()
        .and_then(|info| {
            (0..info.slots.len()).find(|&s| s != human_slot && info.slots[s].is_occupied())
        })
        .unwrap_or(usize::from(human_slot == 0));
    let mut seat = LiveSeat {
        human_slot,
        computer_slot,
        hook: on_frame,
        recorded: Vec::new(),
    };
    // Through the last record's frame and one more, so `on_frame` sees the
    // frame after it: `readNextFrame` fails once that record is appended,
    // and `stopPlayback`'s `MSG_CLEAR_GAME_DATA` ends the game there.
    let last = replay.commands.iter().map(|c| c.frame).max().unwrap_or(0);
    let options = ReplayOptions {
        frames: Some(last.saturating_add(2)),
        user_data_root: oxide_hour_core::env::var_os("OXIDE_HOUR_REPLAY_CORPUS")
            .map(PathBuf::from)
            .filter(|root| root.join("Maps").is_dir()),
        crc_dump: None,
        rng_log: None,
        continue_on_mismatch: true,
    };
    let summary = run_replay_file(
        paths,
        &replay,
        &options,
        &mut |_, _, _| Ok(true),
        Some(&mut seat),
    )?;
    Ok(oxide_hour_tools::headless::ScenarioSummary {
        map_name: summary.map_name,
        object_count: 0,
        player_count: 0,
        frames_run: summary.frames_run,
        stop: summary.stop,
    })
}

#[cfg(test)]
mod load_queue_tests {
    use super::{LoadQueue, LoadUpdate};
    use oxide_hour_formats::game_info::GameInfo;
    use oxide_hour_tools::load_progress::{stage, LoadEvent};

    fn shown(q: &mut LoadQueue) -> Vec<String> {
        let mut out = Vec::new();
        loop {
            let draw = q.pop();
            if draw.is_empty() {
                return out;
            }
            out.push(
                draw.iter()
                    .map(|u| match u {
                        LoadUpdate::Resolved(_) => "init".to_owned(),
                        LoadUpdate::Progress(p) => p.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("+"),
            );
        }
    }

    #[test]
    fn the_load_screen_inits_and_starts_before_the_map_loads_it_reports() {
        let game = GameInfo::default();
        let mut q = LoadQueue::default();
        q.push(LoadEvent::Progress(stage::POST_PARTICLE_INI_LOAD));
        q.push(LoadEvent::Progress(stage::POST_LOAD_MAP));
        assert!(q.events.is_empty(), "nothing shows before the resolve");
        q.push(LoadEvent::Resolved(&game));
        q.push(LoadEvent::Progress(stage::SIDE_POPULATION));
        // `init` comes with `update(LOAD_PROGRESS_START)`, then each update
        // is a draw of its own.
        assert_eq!(shown(&mut q), ["init+0", "1", "2", "3"]);
        // The next start begins afresh.
        q.push(LoadEvent::Progress(stage::POST_PARTICLE_INI_LOAD));
        q.push(LoadEvent::Resolved(&game));
        assert_eq!(shown(&mut q), ["init+0", "1"]);
    }
}
