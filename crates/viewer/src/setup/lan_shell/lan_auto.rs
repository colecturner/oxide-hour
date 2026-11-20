// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Debug automation of the LAN shell, for testing two real viewers against
//! each other without a person at either.
//!
//! `--lan-auto host|join` walks the shell from the main menu through the
//! lobby and the game options to the start. It does this by pressing the
//! same named windows a click would hit ([`Setup::press`]), by calling the
//! click and combo handlers with the row a click would pick
//! ([`Setup::lan_click`], [`Setup::lan_combo_selected`]) and by feeding the
//! chat entry keys ([`Setup::lan_key`]), so the shell's code runs exactly as
//! it would for a player:
//! - The host presses `ButtonHost`. With `--lan-auto-map` it then opens the
//!   map select (`ButtonSelectMap`), picks the first map whose file or name
//!   contains the text, and presses `ButtonOK`. With `--lan-auto-ai
//!   easy|medium|hard` it puts that computer in the first open slot once
//!   another human has joined. It presses `ButtonStart` once every other
//!   human slot has accepted.
//! - The joiner selects the first listed game, presses `ButtonJoin`, then
//!   presses `ButtonStart` (Accept) whenever its slot is not accepted.
//! - `--lan-auto-chat TEXT`: the joiner types `TEXT (join)` into the game
//!   options' chat and sends it before accepting; the host answers with
//!   `TEXT (host)` once that arrives and starts only after; the joiner
//!   accepts only once the answer arrives. In the game each side sends
//!   `TEXT (role) in game` to everyone at frame [`GAME_CHAT_FRAME`]. The
//!   report lists every chat line received from the other side
//!   (`lobby_chat`, `game_chat`).
//!
//! In the game, `--lan-auto-bot` plays the local player with
//! [`oxide_hour_tools::bot::Bot`] beside the window's own input,
//! `--lan-max-frames` caps the frames, and `--lan-report` writes the frames
//! run, the slots, every CRC, the desync, the chat and the outcome when the
//! game ends. Once the score screen is up (or the game ended without one),
//! the window quits ([`should_quit`]).
//!
//! `--lan-speed N` runs the game network's clock N times faster, the test
//! knob of `LanGameOptions::clock_scale`, with the network timeouts scaled
//! to stay in real time. It only changes pacing, never the simulation.
//!
//! Game settings: the host sets `--lan-auto-cash AMOUNT` through
//! `ComboBoxStartingCash` (the row whose item data is the amount) and, with
//! `--lan-auto-superweapons`, presses `CheckboxLimitSuperweapons`, both
//! right after the map; with `--lan-auto-humans N` it starts only once N
//! humans (itself included) are in. A joiner with `--lan-auto-observer`
//! picks "Observer" in its own `ComboBoxPlayerTemplate` before accepting,
//! tags its chat `(observer)` (and does not wait for the host's answer),
//! and in the game only watches: no bot, and
//! its outcome is `observed` on the frame the first human falls. The
//! report adds the game's cash and limit, the logic's superweapon
//! restriction, each slot's money on the first frame and the commands each
//! slot's player executed (the CRC messages aside).
//!
//! `--lan-surrender-at FRAME` surrenders (the quit menu's Surrender,
//! `lan_game::surrender`) on the first frame at or after FRAME, so a game
//! against an idle player ends on its own: the surrender defeats us, the
//! end-game timer runs out and the game ends. `--lan-auto-direct` goes
//! through the lobby's Direct Connect instead of the game list: the host
//! presses Host there, the joiner (`--lan-auto-direct A.B.C.D`) types the
//! host's address and presses Join.
//!
//! Rejoin (not in retail): `--lan-auto-hang-at FRAME` freezes the logic
//! thread before that frame and says so on stderr (`hanging at frame`),
//! for a script to kill the process there as a crash would.
//! `--lan-auto rejoin` then walks to the lobby and presses its "Rejoin last
//! game" button, which rejoins the game the dead process recorded. The
//! report adds the network profile and the disconnect and rejoin events.

use super::{Action, ChatScope, LanScreen, Screen, Setup};
use oxide_hour_formats::game_info::{SlotState, MAX_SLOTS, PLAYERTEMPLATE_OBSERVER};
use oxide_hour_net::frame_metrics::NetworkTiming;
use oxide_hour_net::lan::api::LanGameStart;
use oxide_hour_net::network::MSG_LOGIC_CRC;
use oxide_hour_tools::bot::{Bot, BotConfig};
use oxide_hour_tools::headless::LiveFrame;
use oxide_hour_tools::lan_game::{LanGameOptions, LanGameSummary};
use std::fmt::Write as _;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;
use winit::keyboard::{Key, NamedKey};

/// Which side of the lobby the automation plays.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Host,
    Join,
    /// Rejoin the recorded game from the lobby.
    Rejoin,
}

impl Role {
    /// The chat tag: a rejoiner is the joiner it replaces.
    fn tag(self) -> &'static str {
        match self {
            Role::Host => "host",
            Role::Join | Role::Rejoin => "join",
        }
    }
}

/// The command line's `--lan-auto*` settings.
#[derive(Debug, Clone, PartialEq)]
pub struct AutoArgs {
    pub role: Option<Role>,
    /// `--lan-auto-bot [level]`: the bot plays the local player.
    pub bot: Option<i32>,
    pub report: Option<PathBuf>,
    pub max_frames: Option<u32>,
    /// `--lan-auto-map`: part of the host's map name.
    pub map: Option<String>,
    /// `--lan-auto-ai`: the computer the host adds.
    pub ai: Option<SlotState>,
    /// `--lan-auto-chat`: the chat line each side sends.
    pub chat: Option<String>,
    /// `--lan-speed`: the network clock's speed-up.
    pub clock_scale: u32,
    /// `--lan-window WxH`: the window's size.
    pub window: Option<(u32, u32)>,
    /// `--lan-auto-hang-at`: freeze the game before this frame.
    pub hang_at: Option<u32>,
    /// `--lan-auto-cash`: the host's starting cash.
    pub cash: Option<u32>,
    /// `--lan-auto-superweapons`: the host limits superweapons.
    pub superweapons: bool,
    /// `--lan-auto-observer`: the joiner watches as an observer.
    pub observer: bool,
    /// `--lan-auto-humans`: the humans the host waits for before Start.
    pub humans: Option<u32>,
    /// `--lan-surrender-at`: surrender on the first frame at or after it.
    pub surrender_at: Option<u32>,
    /// `--lan-auto-direct [A.B.C.D]`: go through direct connect; the
    /// joiner's value is the host's address.
    pub direct: Option<Option<std::net::Ipv4Addr>>,
}

/// No automation.
const NO_AUTO: AutoArgs = AutoArgs {
    role: None,
    bot: None,
    report: None,
    max_frames: None,
    map: None,
    ai: None,
    chat: None,
    clock_scale: 1,
    window: None,
    hang_at: None,
    cash: None,
    superweapons: false,
    observer: false,
    humans: None,
    surrender_at: None,
    direct: None,
};

static AUTO: Mutex<AutoArgs> = Mutex::new(NO_AUTO);

/// Set once the game's report is written (or the game ended without
/// automation to report): the window may quit.
static DONE: AtomicBool = AtomicBool::new(false);

/// The lobby chat lines received from other players, for the report.
static LOBBY_CHAT: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// The logic frame at which each side sends its in-game chat line.
pub const GAME_CHAT_FRAME: u32 = 90;

fn auto_args() -> AutoArgs {
    AUTO.lock().map(|a| a.clone()).unwrap_or(NO_AUTO)
}

/// Any automation flag was given.
pub fn active() -> bool {
    let a = auto_args();
    a.role.is_some() || a.bot.is_some() || a.report.is_some() || a.max_frames.is_some()
}

/// The window size `--lan-window` asks for.
pub fn window_size() -> Option<(u32, u32)> {
    auto_args().window
}

/// The automated game has ended and waits on its score screen (`ended`):
/// the logic thread should leave it, so the game finishes and its report
/// is written ([`GameDriver::finish`]). The window must not quit before
/// then: under `cage` the process dies with its window.
pub fn should_leave(ended: bool) -> bool {
    active() && ended
}

/// The window should quit: the automated game's report is written.
pub fn should_quit() -> bool {
    active() && DONE.load(Ordering::SeqCst)
}

/// A lobby chat line from another player arrived.
pub(super) fn lobby_chat_received(line: &str) {
    if let Ok(mut lines) = LOBBY_CHAT.lock() {
        lines.push(line.to_owned());
    }
}

fn lobby_chat() -> Vec<String> {
    LOBBY_CHAT.lock().map(|l| l.clone()).unwrap_or_default()
}

/// The chat line `role` sends.
fn chat_text(chat: &str, role: Role) -> String {
    format!("{chat} ({})", role.tag())
}

/// Our chat line: an observer tags its own.
fn own_chat_text(chat: &str, role: Role, observer: bool) -> String {
    if observer {
        format!("{chat} (observer)")
    } else {
        chat_text(chat, role)
    }
}

/// A `--lan-auto*`, `--lan-report`, `--lan-max-frames`, `--lan-speed` or
/// `--lan-window` flag at `args[i]`: how many arguments it took.
pub fn parse_arg(args: &[String], i: usize) -> Result<Option<usize>, String> {
    let mut auto = AUTO
        .lock()
        .map_err(|_| "LAN automation arguments poisoned")?;
    let value = |what: &str| {
        args.get(i + 1)
            .cloned()
            .ok_or_else(|| format!("{} takes {what}", args[i]))
    };
    let number = |what: &str| -> Result<u32, String> {
        value(what)?
            .parse::<u32>()
            .map_err(|e| format!("{}: {e}", args[i]))
    };
    match args[i].as_str() {
        "--lan-auto" => {
            auto.role = Some(match value("host, join or rejoin")?.as_str() {
                "host" => Role::Host,
                "join" => Role::Join,
                "rejoin" => Role::Rejoin,
                _ => return Err("--lan-auto takes host, join or rejoin".into()),
            });
            Ok(Some(2))
        }
        "--lan-auto-bot" => {
            // An optional level (0 easy, 1 normal, 2 hard).
            match args.get(i + 1).and_then(|v| v.parse::<i32>().ok()) {
                Some(level) => {
                    auto.bot = Some(level.clamp(0, 2));
                    Ok(Some(2))
                }
                None => {
                    auto.bot = Some(0);
                    Ok(Some(1))
                }
            }
        }
        "--lan-auto-ai" => {
            auto.ai = Some(match value("easy, medium or hard")?.as_str() {
                "easy" => SlotState::EasyAi,
                "medium" => SlotState::MedAi,
                "hard" => SlotState::BrutalAi,
                _ => return Err("--lan-auto-ai takes easy, medium or hard".into()),
            });
            Ok(Some(2))
        }
        "--lan-auto-chat" => {
            auto.chat = Some(value("a chat line")?);
            Ok(Some(2))
        }
        "--lan-report" => {
            auto.report = Some(PathBuf::from(value("a path")?));
            Ok(Some(2))
        }
        "--lan-max-frames" => {
            auto.max_frames = Some(number("a frame count")?);
            Ok(Some(2))
        }
        "--lan-auto-hang-at" => {
            auto.hang_at = Some(number("a frame")?);
            Ok(Some(2))
        }
        "--lan-auto-cash" => {
            auto.cash = Some(number("an amount")?);
            Ok(Some(2))
        }
        "--lan-auto-superweapons" => {
            auto.superweapons = true;
            Ok(Some(1))
        }
        "--lan-auto-observer" => {
            auto.observer = true;
            Ok(Some(1))
        }
        "--lan-auto-humans" => {
            auto.humans = Some(number("a player count")?);
            Ok(Some(2))
        }
        "--lan-surrender-at" => {
            auto.surrender_at = Some(number("a frame")?);
            Ok(Some(2))
        }
        "--lan-auto-direct" => {
            // An optional address: the host to join.
            match args.get(i + 1).and_then(|v| v.parse().ok()) {
                Some(ip) => {
                    auto.direct = Some(Some(ip));
                    Ok(Some(2))
                }
                None => {
                    auto.direct = Some(None);
                    Ok(Some(1))
                }
            }
        }
        "--lan-auto-map" => {
            auto.map = Some(value("part of a map name")?);
            Ok(Some(2))
        }
        "--lan-speed" => {
            auto.clock_scale = number("a speed-up")?.clamp(1, 16);
            Ok(Some(2))
        }
        "--lan-window" => {
            let text = value("WxH")?;
            let size = text
                .split_once('x')
                .and_then(|(w, h)| Some((w.parse().ok()?, h.parse().ok()?)))
                .filter(|&(w, h): &(u32, u32)| w >= 320 && h >= 200)
                .ok_or("--lan-window takes WxH, at least 320x200")?;
            auto.window = Some(size);
            Ok(Some(2))
        }
        _ => Ok(None),
    }
}

/// The shell's progress through the lobby.
#[derive(Debug, Default)]
pub struct AutoState {
    /// Shell ticks seen.
    ticks: u32,
    /// The tick of the last press, to space presses out.
    last_press: u32,
    /// The lobby has been opened (once only: after the game the shell
    /// stays put).
    opened: bool,
    /// The game has been created or joined.
    asked: bool,
    /// The host has pressed Start at least once.
    started: bool,
    /// The host has been through the map select.
    map_done: bool,
    /// The host has put its computer in.
    ai_done: bool,
    /// Our chat line has gone out.
    chat_sent: bool,
    /// The host's answers so far, one to each joiner's line.
    chat_answers: usize,
    /// The rejoin's lobby has said there is nothing to rejoin.
    no_record_told: bool,
    /// The host has set the cash and the superweapon limit.
    settings_done: bool,
    /// The joiner has picked the observer.
    observer_done: bool,
}

impl AutoState {
    /// A rejoin failed: the lobby comes back and the button is pressed
    /// again after a while.
    pub(super) fn rejoin_failed(&mut self) {
        self.asked = false;
        self.opened = true;
        self.last_press = self.ticks + START_RETRY;
    }
}

/// Shell ticks between automated presses: the lobby's messages need a few
/// ticks to cross.
const PRESS_GAP: u32 = 20;
/// Shell ticks before the first press, so the main menu is up.
const SETTLE: u32 = 30;
/// Shell ticks between the host's repeated Start presses.
const START_RETRY: u32 = 300;

impl Setup {
    /// One shell tick of `--lan-auto`: the press its screen and the lobby's
    /// state call for, if any is due.
    pub(super) fn lan_auto_step(&mut self) -> Option<Action> {
        let args = auto_args();
        let role = args.role?;
        if self.starting {
            return None;
        }
        let auto = &mut self.lan.auto;
        auto.ticks += 1;
        if auto.ticks < SETTLE || auto.ticks < auto.last_press + PRESS_GAP {
            return None;
        }
        let ticks = auto.ticks;
        match self.screen {
            Screen::Main { .. } if !self.lan.auto.opened => {
                self.lan.auto.last_press = ticks;
                self.message = None;
                eprintln!("lan-auto: main menu -> multiplayer");
                let action = self.press("ButtonMultiplayer");
                if self.screen != Screen::Lan(LanScreen::Multi) {
                    // The drop-down's button may be hidden: the click's
                    // handler then.
                    self.screen = Screen::Lan(LanScreen::Multi);
                    self.sync();
                }
                action
            }
            Screen::Lan(LanScreen::Multi) if !self.lan.auto.opened => {
                self.lan.auto.last_press = ticks;
                eprintln!("lan-auto: multiplayer -> network");
                let action = match self.press("ButtonNetwork") {
                    None if !self.in_lan_lobby() => {
                        self.lan_click(LanScreen::Multi, "ButtonNetwork", None)
                    }
                    other => other,
                };
                self.lan.auto.opened = self.in_lan_lobby();
                action
            }
            // `--lan-auto-direct`: the lobby's Direct Connect, then the
            // direct connect screen's Host, or the address and Join.
            Screen::Lan(LanScreen::Lobby)
                if !self.lan.auto.asked && args.direct.is_some() && role != Role::Rejoin =>
            {
                self.lan.auto.last_press = ticks;
                eprintln!("lan-auto: lobby -> direct connect");
                let action = self.press(super::REJOIN_BUTTON);
                if self.screen != Screen::Lan(LanScreen::DirectConnect) {
                    self.lan_click(LanScreen::Lobby, super::REJOIN_BUTTON, None);
                }
                action
            }
            Screen::Lan(LanScreen::DirectConnect) => {
                if self.lan.auto.asked && ticks <= self.lan.auto.last_press + START_RETRY {
                    return None;
                }
                self.lan.auto.last_press = ticks;
                self.lan.auto.asked = true;
                // A failed join's message box would take the press.
                self.message = None;
                match (role, args.direct.flatten()) {
                    (Role::Host, _) => {
                        eprintln!("lan-auto: hosting a direct connect game");
                        self.press("ButtonHost")
                    }
                    (_, Some(ip)) => {
                        eprintln!("lan-auto: joining {ip} directly");
                        self.lan.ip_entry.set_text(&ip.to_string());
                        self.press("ButtonJoin")
                    }
                    (_, None) => {
                        eprintln!("lan-auto: --lan-auto-direct needs the host's address to join");
                        None
                    }
                }
            }
            Screen::Lan(LanScreen::Lobby) if !self.lan.auto.asked => match role {
                Role::Host => {
                    self.lan.auto.last_press = ticks;
                    self.lan.auto.asked = true;
                    eprintln!("lan-auto: hosting");
                    self.press("ButtonHost")
                }
                Role::Join => {
                    let listed = self.lan.api.as_ref().map_or(0, |api| api.games().count());
                    if listed == 0 {
                        return None;
                    }
                    self.lan.auto.last_press = ticks;
                    self.lan.auto.asked = true;
                    eprintln!("lan-auto: joining the first of {listed} games");
                    self.lan_click(LanScreen::Lobby, "ListboxGames", Some(0));
                    self.press("ButtonJoin")
                }
                Role::Rejoin => {
                    if self.lan.rejoin.is_none() {
                        if !self.lan.auto.no_record_told {
                            self.lan.auto.no_record_told = true;
                            eprintln!("lan-auto: no recent game to rejoin; waiting");
                        }
                        self.lan_offer_rejoin();
                        self.lan.auto.last_press = ticks;
                        return None;
                    }
                    self.lan.auto.last_press = ticks;
                    self.lan.auto.asked = true;
                    eprintln!("lan-auto: pressing Rejoin last game");
                    match self.press(super::REJOIN_BUTTON) {
                        None if !self.starting => {
                            self.lan_click(LanScreen::Lobby, super::REJOIN_BUTTON, None)
                        }
                        other => other,
                    }
                }
            },
            // A failed join (or the host leaving) is back in the lobby:
            // try again.
            Screen::Lan(LanScreen::Lobby) => {
                if ticks > self.lan.auto.last_press + START_RETRY {
                    self.lan.auto.asked = false;
                }
                None
            }
            Screen::Lan(LanScreen::GameOptions) => match role {
                Role::Host => self.lan_auto_host(&args, ticks),
                Role::Join | Role::Rejoin => self.lan_auto_join(&args, ticks),
            },
            // The map select is left by its OK in the same step.
            Screen::Lan(LanScreen::MapSelect) => {
                self.lan_accept_map();
                None
            }
            _ => None,
        }
    }

    /// The host's game options: the map, the computer, the chat answer,
    /// then Start.
    fn lan_auto_host(&mut self, args: &AutoArgs, ticks: u32) -> Option<Action> {
        let api = self.lan.api.as_ref()?;
        let game = api.my_game()?;
        let local = usize::try_from(game.local_slot_num()).ok()?;
        let others: Vec<_> = (0..MAX_SLOTS)
            .filter(|&i| i != local && game.slot(i).is_human())
            .collect();
        if let (Some(wanted), false) = (&args.map, self.lan.auto.map_done) {
            self.lan.auto.map_done = true;
            self.lan.auto.last_press = ticks;
            self.lan_auto_select_map(wanted);
            return None;
        }
        if !self.lan.auto.settings_done && (args.cash.is_some() || args.superweapons) {
            self.lan.auto.settings_done = true;
            self.lan.auto.last_press = ticks;
            self.lan_auto_settings(args);
            return None;
        }
        if let (Some(state), false, false) = (args.ai, self.lan.auto.ai_done, others.is_empty()) {
            self.lan.auto.ai_done = true;
            self.lan.auto.last_press = ticks;
            let open =
                (0..MAX_SLOTS).find(|&i| i != local && game.slot(i).state == SlotState::Open);
            match open {
                Some(slot) => {
                    eprintln!("lan-auto: a {state:?} computer in slot {slot}");
                    // The combo box's row for the state: its item data.
                    self.lan_combo_selected(
                        &format!("ComboBoxPlayer{slot}"),
                        state as usize,
                        Some(state as i32),
                    );
                }
                None => eprintln!("lan-auto: no open slot for a computer"),
            }
            return None;
        }
        if let Some(chat) = &args.chat {
            // Each joiner waits for an answer after its own line, so a
            // later joiner, which missed the first, gets one of its own.
            let joins = lobby_chat()
                .iter()
                .filter(|l| l.contains(&chat_text(chat, Role::Join)))
                .count();
            if joins == 0 && self.lan.auto.chat_answers == 0 {
                return None;
            }
            if joins > self.lan.auto.chat_answers {
                self.lan.auto.last_press = ticks;
                self.lan.auto.chat_sent = true;
                self.lan.auto.chat_answers += 1;
                self.lan_auto_type_chat(&chat_text(chat, Role::Host));
                return None;
            }
        }
        let api = self.lan.api.as_ref()?;
        let game = api.my_game()?;
        let humans_wanted = args.humans.unwrap_or(2).max(2) as usize;
        let ready =
            others.len() + 1 >= humans_wanted && others.iter().all(|&i| game.slot(i).is_accepted);
        let due = !self.lan.auto.started || ticks > self.lan.auto.last_press + START_RETRY;
        if !ready || !due {
            return None;
        }
        self.lan.auto.last_press = ticks;
        self.lan.auto.started = true;
        eprintln!("lan-auto: every player accepted; pressing Start");
        self.press("ButtonStart")
    }

    /// The joiner's game options: the chat line, the host's answer, then
    /// Accept.
    fn lan_auto_join(&mut self, args: &AutoArgs, ticks: u32) -> Option<Action> {
        if let Some(chat) = &args.chat {
            if !self.lan.auto.chat_sent {
                self.lan.auto.last_press = ticks;
                self.lan.auto.chat_sent = true;
                self.lan_auto_type_chat(&own_chat_text(chat, Role::Join, args.observer));
                return None;
            }
            // The host answers the joiner only, maybe before the observer
            // came in: an observer does not wait for it.
            if !args.observer
                && !lobby_chat()
                    .iter()
                    .any(|l| l.contains(&chat_text(chat, Role::Host)))
            {
                return None;
            }
        }
        let api = self.lan.api.as_ref()?;
        let game = api.my_game()?;
        let local = usize::try_from(game.local_slot_num()).ok()?;
        if args.observer && !self.lan.auto.observer_done {
            self.lan.auto.observer_done = true;
            self.lan.auto.last_press = ticks;
            let name = format!("ComboBoxPlayerTemplate{local}");
            let row = self
                .lan
                .options
                .as_ref()
                .and_then(|o| o.find(&name).map(|i| &o.state[i]))
                .and_then(|s| {
                    s.item_data
                        .iter()
                        .position(|&d| d == PLAYERTEMPLATE_OBSERVER)
                });
            match row {
                Some(row) => {
                    eprintln!("lan-auto: observing (slot {local})");
                    self.lan_combo_selected(&name, row, Some(PLAYERTEMPLATE_OBSERVER));
                }
                None => eprintln!("lan-auto: {name} offers no observer"),
            }
            return None;
        }
        if game.slot(local).is_accepted {
            return None;
        }
        self.lan.auto.last_press = ticks;
        eprintln!("lan-auto: accepting");
        self.press("ButtonStart")
    }

    /// The host's game settings: the cash row whose item data is the
    /// amount, and a press of the superweapon box.
    fn lan_auto_settings(&mut self, args: &AutoArgs) {
        if let Some(cash) = args.cash {
            let row = self
                .lan
                .options
                .as_ref()
                .and_then(|o| o.find("ComboBoxStartingCash").map(|i| &o.state[i]))
                .and_then(|s| s.item_data.iter().position(|&d| d == cash as i32));
            match row {
                Some(row) => {
                    eprintln!("lan-auto: starting cash {cash}");
                    self.lan_combo_selected("ComboBoxStartingCash", row, Some(cash as i32));
                }
                None => eprintln!("lan-auto: {cash} is not a starting cash choice"),
            }
        }
        if args.superweapons {
            let limited = |setup: &Self| {
                setup
                    .lan
                    .api
                    .as_ref()
                    .and_then(|api| api.my_game())
                    .is_some_and(|g| g.info.superweapon_restriction != 0)
            };
            if !limited(self) {
                eprintln!("lan-auto: limiting superweapons");
                self.press("CheckboxLimitSuperweapons");
                if !limited(self) {
                    eprintln!("lan-auto: CheckboxLimitSuperweapons missed; clicking it");
                    self.lan_click(LanScreen::GameOptions, "CheckboxLimitSuperweapons", None);
                }
            }
        }
    }

    /// The line typed into `TextEntryChat` and sent with Enter.
    fn lan_auto_type_chat(&mut self, line: &str) {
        eprintln!("lan-auto: chat {line:?}");
        for c in line.chars() {
            let text = c.to_string();
            let key = if c == ' ' {
                Key::Named(NamedKey::Space)
            } else {
                Key::Character(text.as_str().into())
            };
            self.lan_key(&key, Some(&text));
        }
        if !self.lan_key(&Key::Named(NamedKey::Enter), None) {
            eprintln!("lan-auto: the chat entry did not send");
        }
    }

    /// The host's map select: `ButtonSelectMap`, the first map whose file
    /// or label contains `wanted` (ignoring case), and `ButtonOK`.
    fn lan_auto_select_map(&mut self, wanted: &str) {
        let wanted = wanted.to_ascii_lowercase();
        let found = self.maps.iter().position(|m| {
            m.file.to_ascii_lowercase().contains(&wanted)
                || m.label.to_ascii_lowercase().contains(&wanted)
        });
        let Some(k) = found else {
            eprintln!("lan-auto: no map matches {wanted:?}; keeping the game's");
            return;
        };
        self.press("ButtonSelectMap");
        if self.screen != Screen::Lan(LanScreen::MapSelect) {
            eprintln!("lan-auto: ButtonSelectMap missed; opening the map select");
            self.lan_click(LanScreen::GameOptions, "ButtonSelectMap", None);
        }
        // The map's directory's list, then its row.
        if self.maps[k].official == self.user_maps {
            let radio = if self.maps[k].official {
                "RadioButtonSystemMaps"
            } else {
                "RadioButtonUserMaps"
            };
            self.lan_click(LanScreen::MapSelect, radio, None);
        }
        let row = self.map_rows().iter().position(|&m| m == k);
        self.lan_click(LanScreen::MapSelect, "ListboxMap", row);
        eprintln!("lan-auto: map select -> {}", self.maps[k].file);
        self.press("ButtonOK");
        if self.screen == Screen::Lan(LanScreen::MapSelect) {
            eprintln!("lan-auto: ButtonOK missed; accepting the map");
            self.lan_accept_map();
        }
    }

    fn in_lan_lobby(&self) -> bool {
        matches!(
            self.screen,
            Screen::Lan(LanScreen::Lobby | LanScreen::GameOptions)
        )
    }
}

/// The game side of the automation: the bot, the cap, the chat and the
/// outcome.
pub struct GameDriver {
    args: AutoArgs,
    bot: Option<Bot>,
    started: Instant,
    /// The frame the game was decided on, and how.
    decided: Option<(u32, &'static str)>,
    capped: bool,
    last_frame: u32,
    local_slot: i32,
    /// Each occupied slot and its state.
    slots: Vec<(usize, SlotState)>,
    /// The human, non-observer slots.
    human_slots: Vec<usize>,
    /// Their players, once looked up.
    human_players: Option<Vec<(usize, usize)>>,
    chat_sent: bool,
    /// In-game chat lines received from the other players.
    game_chat: Vec<String>,
    /// The network profile the game plays.
    profile: oxide_hour_net::profile::NetProfile,
    /// The disconnect and rejoin events, as report lines.
    net_events: Vec<String>,
    /// We watch as an observer.
    observer: bool,
    /// The game's starting cash and superweapon restriction.
    cash: u32,
    superweapon_restriction: u16,
    /// On the first frame: the logic's restriction, and each occupied
    /// slot's player and money.
    logic_restriction: Option<u16>,
    slot_money: Option<Vec<(usize, usize, u32)>>,
    /// The frame `--lan-surrender-at` surrendered on.
    surrendered: Option<u32>,
}

impl GameDriver {
    /// The driver when any automation flag was given. A `rejoin`ing
    /// process does not send the chat line its dead predecessor sent.
    pub fn new(start: &LanGameStart, rejoin: bool) -> Option<Self> {
        if !active() {
            return None;
        }
        DONE.store(false, Ordering::SeqCst);
        let args = auto_args();
        let observer = usize::try_from(start.local_slot).is_ok_and(|l| {
            start
                .game
                .slots
                .get(l)
                .is_some_and(|s| s.player_template == PLAYERTEMPLATE_OBSERVER)
        });
        // An observer has nothing to play.
        let bot = args
            .bot
            .filter(|_| !observer)
            .map(|level| Bot::new(BotConfig::for_difficulty(level)));
        let slots = start.game.slots.iter().enumerate();
        Some(Self {
            args,
            bot,
            started: Instant::now(),
            decided: None,
            capped: false,
            last_frame: 0,
            local_slot: start.local_slot,
            slots: slots
                .clone()
                .filter(|(_, s)| s.is_occupied())
                .map(|(i, s)| (i, s.state))
                .collect(),
            human_slots: slots
                .filter(|(_, s)| s.is_human() && s.player_template != PLAYERTEMPLATE_OBSERVER)
                .map(|(i, _)| i)
                .collect(),
            human_players: None,
            chat_sent: rejoin,
            game_chat: Vec::new(),
            profile: start.net_profile,
            net_events: Vec::new(),
            observer,
            cash: start.game.starting_cash,
            superweapon_restriction: start.game.superweapon_restriction,
            logic_restriction: None,
            slot_money: None,
            surrendered: None,
        })
    }

    /// The network options: the clock's speed-up with the timeouts kept in
    /// real time, as the two-peer self test does.
    pub fn options(&self) -> LanGameOptions {
        let scale = self.args.clock_scale.max(1);
        let s = scale as i32;
        let retail = NetworkTiming::RETAIL;
        LanGameOptions {
            timing: NetworkTiming {
                disconnect_time: retail.disconnect_time * s,
                player_timeout_time: retail.player_timeout_time * s,
                disconnect_screen_notify_time: retail.disconnect_screen_notify_time * s,
                ..retail
            },
            clock_scale: scale,
            ..LanGameOptions::default()
        }
    }

    /// A network event, kept for the report when it is a disconnect or a
    /// rejoin.
    pub fn net_event(&mut self, event: &oxide_hour_net::connection_manager::NetEvent) {
        use oxide_hour_net::connection_manager::NetEvent;
        if matches!(
            event,
            NetEvent::DisconnectScreenOn
                | NetEvent::DisconnectScreenOff
                | NetEvent::RejoinStarted { .. }
                | NetEvent::PlayerRejoined { .. }
                | NetEvent::RejoinFailed { .. }
                | NetEvent::RejoinedGame { .. }
                | NetEvent::PlayerLeftGame { .. }
        ) {
            self.net_events
                .push(format!("{} {event:?}", self.last_frame));
        }
    }

    /// An in-game chat line shown to us.
    pub fn game_chat(&mut self, from_slot: u32, line: &str) {
        if from_slot as i32 != self.local_slot {
            self.game_chat.push(line.to_owned());
        }
    }

    /// Before the window's frame: the chat, the outcome so far, and the
    /// cap (`false` ends the game). The game is decided on the first frame
    /// a human player is defeated: a defeat for that player, a victory for
    /// the others still in, a draw when every human falls together.
    pub fn before(&mut self, live: &mut LiveFrame<'_, '_>) -> bool {
        let frame = live.ctx.frame;
        self.last_frame = frame;
        if self.args.hang_at.is_some_and(|at| frame >= at) {
            // A crash stand-in: the script kills us here.
            eprintln!("lan-auto: hanging at frame {frame}");
            loop {
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        }
        if frame > 0 && frame.is_multiple_of(3000) {
            eprintln!(
                "lan-auto: frame {frame} after {:.0}s",
                self.started.elapsed().as_secs_f64()
            );
        }
        if let (Some(at), None) = (self.args.surrender_at, self.surrendered) {
            if frame >= at {
                // The quit menu's Surrender, once.
                let ordered = oxide_hour_tools::lan_game::surrender(live);
                eprintln!("lan-auto: surrender at frame {frame} (ordered {ordered})");
                self.surrendered = Some(frame);
            }
        }
        if let (Some(chat), false) = (&self.args.chat, self.chat_sent) {
            if frame >= GAME_CHAT_FRAME {
                self.chat_sent = true;
                let role = self.args.role.unwrap_or(Role::Join);
                let line = format!("{} in game", own_chat_text(chat, role, self.observer));
                eprintln!("lan-auto: in-game chat {line:?}");
                super::queue_game_chat(&line, ChatScope::Everyone);
            }
        }
        if self.slot_money.is_none() {
            self.logic_restriction = Some(live.list.superweapon_restriction);
            let occupied: Vec<usize> = self.slots.iter().map(|&(i, _)| i).collect();
            self.slot_money = Some(
                occupied
                    .into_iter()
                    .filter_map(|slot| {
                        let key = live
                            .ctx
                            .name_keys
                            .name_to_key(format!("player{slot}").as_bytes());
                        let p = live.ctx.players.find_player_with_name_key(key)?;
                        Some((slot, p, live.ctx.players.players[p].money))
                    })
                    .collect(),
            );
        }
        let humans = self.human_players.get_or_insert_with(|| {
            let slots = self.human_slots.clone();
            slots
                .into_iter()
                .filter_map(|slot| {
                    let key = live
                        .ctx
                        .name_keys
                        .name_to_key(format!("player{slot}").as_bytes());
                    live.ctx
                        .players
                        .find_player_with_name_key(key)
                        .map(|p| (slot, p))
                })
                .collect()
        });
        if self.decided.is_none() {
            let defeated = |p: usize| live.ctx.players.is_defeated.get(p) == Some(&true);
            let local = defeated(live.human);
            let other = humans
                .iter()
                .any(|&(slot, p)| slot as i32 != self.local_slot && defeated(p));
            let outcome = match (local, other) {
                // An observer is in no alliance: it sees the first fall.
                _ if self.observer => {
                    let any = humans.iter().any(|&(_, p)| defeated(p));
                    any.then_some("observed")
                }
                (true, true) => Some("draw"),
                (true, false) => Some("defeat"),
                (false, true) => Some("victory"),
                (false, false) => None,
            };
            if let Some(outcome) = outcome {
                eprintln!("lan-auto: {outcome} at frame {frame}");
                self.decided = Some((frame, outcome));
            }
        }
        if self.args.max_frames.is_some_and(|cap| frame >= cap) {
            if !self.capped {
                eprintln!("lan-auto: frame cap {frame} reached");
            }
            self.capped = true;
            return false;
        }
        true
    }

    /// After the window's frame: the bot's orders join the frame's.
    pub fn after(&mut self, live: &mut LiveFrame<'_, '_>) -> io::Result<()> {
        if self.decided.is_some() {
            return Ok(());
        }
        if let Some(bot) = &mut self.bot {
            bot.think(live)?;
        }
        Ok(())
    }

    /// The report, once the game is over; then the window may quit.
    pub fn finish(&self, summary: &LanGameSummary, local_slot: i32) -> io::Result<()> {
        let outcome = match (self.decided, self.capped) {
            (Some((_, outcome)), _) => outcome,
            (None, true) => "frame-cap",
            (None, false) if summary.stop.is_some() => "stopped",
            (None, false) => "quit",
        };
        let mut out = String::new();
        let _ = writeln!(out, "slot {local_slot}");
        let _ = writeln!(out, "map {}", summary.map_name);
        let slots: Vec<String> = self
            .slots
            .iter()
            .map(|(i, state)| format!("{i}:{state:?}"))
            .collect();
        let _ = writeln!(out, "slots {}", slots.join(" "));
        let _ = writeln!(out, "frames_run {}", summary.frames_run);
        let _ = writeln!(out, "last_frame {}", self.last_frame);
        let _ = writeln!(out, "wall_secs {:.1}", self.started.elapsed().as_secs_f64());
        let _ = writeln!(out, "outcome {outcome}");
        let _ = writeln!(out, "net_profile {:?}", self.profile);
        if let Some(frame) = self.surrendered {
            let _ = writeln!(out, "surrendered {frame}");
        }
        for line in &self.net_events {
            let _ = writeln!(out, "net_event {line}");
        }
        match self.decided {
            Some((frame, _)) => {
                let _ = writeln!(out, "decided_frame {frame}");
            }
            None => {
                let _ = writeln!(out, "decided_frame none");
            }
        }
        match &summary.desync {
            Some(d) => {
                let _ = writeln!(out, "desync {} {:?}", d.frame, d.crcs);
            }
            None => {
                let _ = writeln!(out, "desync none");
            }
        }
        // Each desync recovery: the barrier every peer resumed at from the
        // host's state (CRCs before it may differ), or the failure.
        for event in &summary.recovery_events {
            use oxide_hour_net::recovery::RecoveryEvent;
            match event {
                RecoveryEvent::Done { frame, .. } => {
                    let _ = writeln!(out, "resynced_at {frame}");
                }
                RecoveryEvent::Failed { frame, failure } => {
                    let _ = writeln!(out, "resync_failed {frame} {failure:?}");
                }
                _ => {}
            }
        }
        let mismatches = summary.crc_checks.iter().filter(|c| c.mismatch).count();
        let _ = writeln!(
            out,
            "crc_checks {} mismatches {mismatches}",
            summary.crc_checks.len()
        );
        let _ = writeln!(out, "commands {}", summary.executed.len());
        let _ = writeln!(out, "observer {}", self.observer);
        let _ = writeln!(out, "starting_cash {}", self.cash);
        let _ = writeln!(
            out,
            "superweapon_restriction {}",
            self.superweapon_restriction
        );
        if let Some(r) = self.logic_restriction {
            let _ = writeln!(out, "logic_superweapon_restriction {r}");
        }
        if let Some(money) = &self.slot_money {
            let line: Vec<String> = money.iter().map(|(s, _, m)| format!("{s}:{m}")).collect();
            let _ = writeln!(out, "start_money {}", line.join(" "));
            // Each slot's executed commands, the CRC messages aside: an
            // observer's must be none.
            let line: Vec<String> = money
                .iter()
                .map(|&(slot, player, _)| {
                    let count = summary
                        .executed
                        .iter()
                        .filter(|(_, m)| {
                            m.player_index == player as i32 && m.message_type != MSG_LOGIC_CRC
                        })
                        .count();
                    format!("{slot}:{count}")
                })
                .collect();
            let _ = writeln!(out, "slot_commands {}", line.join(" "));
        }
        if let Some((frame, e)) = &summary.stop {
            let _ = writeln!(out, "stop {frame} {e}");
        }
        let _ = writeln!(out, "local_status {:?}", summary.local_status);
        for line in lobby_chat() {
            let _ = writeln!(out, "lobby_chat {line}");
        }
        for line in &self.game_chat {
            let _ = writeln!(out, "game_chat {line}");
        }
        for (frame, crc) in &summary.crc_history {
            let _ = writeln!(out, "crc {frame} {crc:08X}");
        }
        eprintln!(
            "lan-auto: {outcome}; {} frames in {:.1}s; {} CRCs; desync {}",
            summary.frames_run,
            self.started.elapsed().as_secs_f64(),
            summary.crc_history.len(),
            summary
                .desync
                .as_ref()
                .map_or("none".to_owned(), |d| d.frame.to_string())
        );
        let result = match &self.args.report {
            Some(path) => {
                if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
                    std::fs::create_dir_all(parent)?;
                }
                std::fs::write(path, out)
            }
            None => Ok(()),
        };
        DONE.store(true, Ordering::SeqCst);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_flags_parse() {
        let args: Vec<String> = [
            "--lan-auto",
            "join",
            "--lan-auto-bot",
            "--lan-max-frames",
            "900",
            "--lan-window",
            "640x400",
            "--lan-auto-bot",
            "2",
            "--lan-auto-ai",
            "hard",
            "--lan-auto-chat",
            "gl hf",
            "--lan-auto-hang-at",
            "1200",
            "--lan-auto-cash",
            "50000",
            "--lan-auto-superweapons",
            "--lan-auto-observer",
            "--lan-auto-humans",
            "3",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(parse_arg(&args, 0), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 2), Ok(Some(1)));
        assert_eq!(parse_arg(&args, 3), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 5), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 7), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 9), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 11), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 13), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 15), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 17), Ok(Some(1)));
        assert_eq!(parse_arg(&args, 18), Ok(Some(1)));
        assert_eq!(parse_arg(&args, 19), Ok(Some(2)));
        assert_eq!(parse_arg(&args, 1), Ok(None));
        let a = auto_args();
        assert_eq!(a.role, Some(Role::Join));
        assert_eq!(a.max_frames, Some(900));
        assert_eq!(a.window, Some((640, 400)));
        assert_eq!(a.bot, Some(2));
        assert_eq!(a.ai, Some(SlotState::BrutalAi));
        assert_eq!(a.chat.as_deref(), Some("gl hf"));
        assert_eq!(a.hang_at, Some(1200));
        assert_eq!(a.cash, Some(50000));
        assert!(a.superweapons && a.observer);
        assert_eq!(a.humans, Some(3));
        let rejoin = ["--lan-auto".to_owned(), "rejoin".to_owned()];
        assert_eq!(parse_arg(&rejoin, 0), Ok(Some(2)));
        assert_eq!(auto_args().role, Some(Role::Rejoin));
        let bad = ["--lan-auto".to_owned(), "both".to_owned()];
        assert!(parse_arg(&bad, 0).is_err());
        let bad = ["--lan-auto-ai".to_owned(), "brutal".to_owned()];
        assert!(parse_arg(&bad, 0).is_err());
        let more: Vec<String> = [
            "--lan-surrender-at",
            "4000",
            "--lan-auto-direct",
            "10.0.0.2",
            "--lan-auto-direct",
            "--lan-max-frames",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(parse_arg(&more, 0), Ok(Some(2)));
        assert_eq!(parse_arg(&more, 2), Ok(Some(2)));
        assert_eq!(
            auto_args().direct,
            Some(Some(std::net::Ipv4Addr::new(10, 0, 0, 2)))
        );
        // Without an address (the host's) the flag stands alone.
        assert_eq!(parse_arg(&more, 4), Ok(Some(1)));
        let a = auto_args();
        assert_eq!(a.direct, Some(None));
        assert_eq!(a.surrender_at, Some(4000));
        // The flags are process-wide; other tests run without them.
        *AUTO.lock().unwrap() = NO_AUTO;
    }

    #[test]
    fn each_side_tags_its_chat() {
        assert_eq!(chat_text("gl hf", Role::Host), "gl hf (host)");
        assert_eq!(chat_text("gl hf", Role::Join), "gl hf (join)");
        assert_eq!(chat_text("gl hf", Role::Rejoin), "gl hf (join)");
        assert_eq!(own_chat_text("gl hf", Role::Join, true), "gl hf (observer)");
        assert_eq!(own_chat_text("gl hf", Role::Join, false), "gl hf (join)");
    }
}
