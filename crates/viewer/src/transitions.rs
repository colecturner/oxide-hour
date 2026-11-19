// Based on EA's GameWindowTransitions.cpp, GameWindowTransitions.h and
// GameWindowTransitionsStyles.cpp (FlashTransition, ButtonFlashTransition,
// ReverseSoundTransition, PushButtonImageDrawThree).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TheTransitionHandler`: `WindowTransitions.ini`'s groups of window
//! transitions, stepped once a window manager update and drawn over the
//! windows. The flash styles the shell's menus open and close with
//! (`FLASH`, `BUTTONFLASH`), `REVERSESOUND`, the main menu's emblem and
//! logo styles (`WINFADE`, `WINSCALEUP`, `MAINMENUSCALEUP`,
//! `MAINMENUMEDIUMSCALEUP`, `MAINMENUSMALLSCALEDOWN`) are ported; the
//! other styles keep their frame lengths, so a group's timing holds, but
//! hide and draw nothing.
//!
//! The flashes' `winHide`s hold while their group runs, over the hiding
//! the menus' callbacks give (which set the same windows' end states).
//! The emblem and logo styles own windows no callback shows, so their
//! `winHide`s last, as retail's do, until the next one: the latest of
//! theirs (and of [`Handler::hide_window`]'s) since the last
//! [`Handler::reset_windows`] wins.

use iron_dunes_data::window_transition::TransitionGroup;

use crate::hud::{HudFrame, ImageRef};
use crate::wnd::Layout;

/// `TransitionStyleNames`' indices.
const FLASH: usize = 0;
const BUTTON_FLASH: usize = 1;
const WIN_FADE: usize = 2;
const WIN_SCALE_UP: usize = 3;
const MAIN_MENU_SCALE_UP: usize = 4;
const TYPE_TEXT: usize = 5;
const SCREEN_FADE: usize = 6;
const FULL_FADE: usize = 8;
const MAIN_MENU_MEDIUM_SCALE_UP: usize = 10;
const MAIN_MENU_SMALL_SCALE_DOWN: usize = 11;
const CONTROL_BAR_ARROW: usize = 12;
const REVERSE_SOUND: usize = 14;

/// The styles whose `winHide`s outlast their group.
fn lasting(style: usize) -> bool {
    matches!(
        style,
        WIN_FADE
            | WIN_SCALE_UP
            | MAIN_MENU_SCALE_UP
            | MAIN_MENU_MEDIUM_SCALE_UP
            | MAIN_MENU_SMALL_SCALE_DOWN
    )
}

/// The order of the lasting `winHide`s.
fn tick() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static CLOCK: AtomicU64 = AtomicU64::new(1);
    CLOCK.fetch_add(1, Ordering::Relaxed)
}

/// The second window a style hides and shows (its `m_growWin`): the
/// main menu's `WinGrowMarker`, or the window's own `Medium` or `Small`.
fn grow_name(style: usize, name: &str) -> Option<String> {
    match style {
        MAIN_MENU_SCALE_UP => Some("WinGrowMarker".to_owned()),
        MAIN_MENU_MEDIUM_SCALE_UP => Some(format!("{name}Medium")),
        MAIN_MENU_SMALL_SCALE_DOWN => Some(format!("{name}Small")),
        _ => None,
    }
}

/// `FLASHTRANSITION_*`.
mod flash {
    pub const START: i32 = 0;
    pub const FADE_IN_1: i32 = 1;
    pub const FADE_IN_3: i32 = 3;
    pub const FADE_TO_BACKGROUND_1: i32 = 4;
    pub const FADE_TO_BACKGROUND_4: i32 = 7;
    pub const END: i32 = 8;
}

/// `BUTTONFLASHTRANSITION_*`.
mod button {
    pub const START: i32 = 0;
    pub const FADE_IN_1: i32 = 1;
    pub const FADE_IN_2: i32 = 2;
    pub const FADE_IN_3: i32 = 3;
    pub const FADE_TO_BACKGROUND_1: i32 = 4;
    pub const FADE_TO_BACKGROUND_2: i32 = 5;
    pub const FADE_TO_BACKGROUND_3: i32 = 6;
    pub const FADE_TO_BACKGROUND_4: i32 = 7;
    pub const FADE_TO_GRADE_IN_1: i32 = 11;
    pub const FADE_TO_GRADE_IN_2: i32 = 12;
    pub const FADE_TO_GRADE_OUT_1: i32 = 13;
    pub const FADE_TO_GRADE_OUT_2: i32 = 14;
    pub const FADE_TO_GRADE_OUT_3: i32 = 15;
    pub const FADE_TO_GRADE_OUT_4: i32 = 16;
    pub const END: i32 = 17;
    pub const SHOW_BACKGROUND: i32 = 18;
}

/// Each style's `m_frameLength` (its `*_END`), by `TransitionStyleNames`.
const FRAME_LENGTHS: [i32; 15] = [
    flash::END,  // FLASH
    button::END, // BUTTONFLASH
    10,          // WINFADE
    6,           // WINSCALEUP
    5,           // MAINMENUSCALEUP
    30,          // TYPETEXT
    30,          // SCREENFADE
    30,          // COUNTUP
    10,          // FULLFADE
    1,           // TEXTONFRAME
    3,           // MAINMENUMEDIUMSCALEUP
    6,           // MAINMENUSMALLSCALEDOWN
    22,          // CONTROLBARARROW
    6,           // SCORESCALEUP
    2,           // REVERSESOUND
];

/// `TEXTTYPETRANSITION_END`, `SCREENFADETRANSITION_END`,
/// `FULLFADETRANSITION_END`.
const TYPE_TEXT_END: i32 = 30;
const SCREEN_FADE_END: i32 = 30;
const FULL_FADE_END: i32 = 10;

/// `CONTROLBARARROWTRANSITION_BEGIN_FADE` and `_END`.
const ARROW_BEGIN_FADE: i32 = 16;
const ARROW_END: i32 = 22;

/// What `ControlBarArrowTransition::init` reads: the scheme's `GenArrow`
/// (`ControlBar::getArrowImage`) with its size, and
/// `ControlBar.wnd:ButtonGeneral`'s screen rectangle.
#[derive(Debug, Clone)]
pub struct ArrowSource {
    pub image: ImageRef,
    pub image_size: [f32; 2],
    pub button: [f32; 4],
}

/// `ControlBarArrowTransition`'s `m_pos`, `m_incrementPos.y` and
/// `m_size`, whole pixels as retail's `ICoord2D`s.
#[derive(Debug, Clone)]
struct ArrowPlace {
    image: ImageRef,
    pos: [i32; 2],
    increment_y: i32,
    size: [i32; 2],
}

impl ArrowPlace {
    /// `init`: the arrow starts with all but 20 pixels above the screen,
    /// centred over the button, and moves a sixteenth of the button's
    /// height from the screen's top each frame.
    fn new(a: &ArrowSource) -> ArrowPlace {
        let percent = 1.0f32 / ARROW_BEGIN_FADE as f32;
        let [x, y, w, _] = a.button.map(|v| v as i32);
        let size = a.image_size.map(|v| v as i32);
        ArrowPlace {
            image: a.image,
            pos: [(x + w / 2) - size[0] / 2, -size[1] + 20],
            increment_y: (y as f32 * percent) as i32,
            size,
        }
    }

    /// `ControlBarArrowTransition::draw`: down the screen to frame 15,
    /// then held there fading out.
    fn draw(&self, frame: &mut HudFrame, state: i32) {
        if state < 0 {
            return;
        }
        let [x, y] = self.pos;
        let [w, h] = self.size.map(|v| v as f32);
        if state < ARROW_BEGIN_FADE {
            let at = y + self.increment_y * state;
            frame.image(&self.image, x as f32, at as f32, w, h, [1.0; 4]);
        } else {
            let fade = 1.0f32 / (ARROW_END - ARROW_BEGIN_FADE) as f32;
            let alpha =
                (((1.0 - fade * (state - ARROW_BEGIN_FADE) as f32) * 255.0) as i32).min(255);
            let at = y + self.increment_y * (ARROW_BEGIN_FADE - 1);
            let mut white = black(alpha);
            white[..3].copy_from_slice(&[1.0; 3]);
            frame.image(&self.image, x as f32, at as f32, w, h, white);
        }
    }
}

/// A `Transition`'s state.
#[derive(Debug, Clone, Default)]
struct Transition {
    style: usize,
    /// `TextTypeTransition::init`'s `m_frameLength`, the text's length up
    /// to `TEXTTYPETRANSITION_END`, once its window is known
    /// ([`Handler::prime`]).
    frame_length: Option<i32>,
    forward: bool,
    finished: bool,
    draw_state: i32,
    /// `ControlBarArrowTransition`'s placing, from its `init`.
    arrow: Option<ArrowPlace>,
    /// The last `winHide` it gave its window, and when.
    hidden: Option<bool>,
    hidden_at: u64,
    /// The last `winHide` it gave its grow window, and when.
    grow_hidden: Option<bool>,
    grow_hidden_at: u64,
}

impl Transition {
    fn length(&self) -> i32 {
        self.frame_length
            .unwrap_or_else(|| FRAME_LENGTHS.get(self.style).copied().unwrap_or(0))
    }

    /// `init`: the window hides (`update(START)` backwards), unless the
    /// style keeps its hands off.
    fn init(&mut self, sounds: &mut Vec<&'static str>, arrow: Option<&ArrowSource>) {
        self.draw_state = -1;
        self.hidden = None;
        self.grow_hidden = None;
        match self.style {
            FLASH
            | BUTTON_FLASH
            | WIN_FADE
            | WIN_SCALE_UP
            | MAIN_MENU_SCALE_UP
            | MAIN_MENU_MEDIUM_SCALE_UP
            | MAIN_MENU_SMALL_SCALE_DOWN
            | TYPE_TEXT
            | SCREEN_FADE
            | FULL_FADE => {
                self.forward = false;
                self.update(0, sounds);
                self.finished = false;
                self.forward = true;
            }
            CONTROL_BAR_ARROW => {
                self.forward = false;
                self.update(0, sounds);
                self.finished = false;
                self.forward = true;
                // Without the arrow image or the general's button it
                // ends as it starts.
                self.arrow = arrow.map(ArrowPlace::new);
                if self.arrow.is_none() {
                    self.finished = true;
                }
            }
            _ => {
                // `ReverseSoundTransition::init`; the unported styles end
                // as they start.
                self.finished = true;
                self.forward = true;
            }
        }
    }

    fn reverse(&mut self) {
        self.finished = false;
        self.forward = false;
        if self.style == MAIN_MENU_MEDIUM_SCALE_UP {
            self.hide(true);
            self.hide_grow(true);
        }
        if !matches!(
            self.style,
            FLASH
                | BUTTON_FLASH
                | REVERSE_SOUND
                | TYPE_TEXT
                | SCREEN_FADE
                | FULL_FADE
                | CONTROL_BAR_ARROW
        ) && !lasting(self.style)
        {
            self.finished = true;
        }
    }

    fn skip(&mut self, sounds: &mut Vec<&'static str>) {
        match self.style {
            FLASH | BUTTON_FLASH => self.update(self.length(), sounds),
            s if lasting(s) => self.update(self.length(), sounds),
            // `update(END)`.
            TYPE_TEXT => self.update(TYPE_TEXT_END, sounds),
            SCREEN_FADE => self.update(SCREEN_FADE_END, sounds),
            FULL_FADE => self.update(FULL_FADE_END, sounds),
            CONTROL_BAR_ARROW => self.update(ARROW_END, sounds),
            REVERSE_SOUND if !self.finished => self.update(self.length(), sounds),
            _ => {}
        }
    }

    fn hide(&mut self, hidden: bool) {
        self.hidden = Some(hidden);
        self.hidden_at = tick();
    }

    fn hide_grow(&mut self, hidden: bool) {
        self.grow_hidden = Some(hidden);
        self.grow_hidden_at = tick();
    }

    fn update(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        match self.style {
            FLASH => self.update_flash(frame, sounds),
            BUTTON_FLASH => self.update_button_flash(frame, sounds),
            WIN_FADE | WIN_SCALE_UP => self.update_fade_or_scale_up(frame, sounds),
            MAIN_MENU_SCALE_UP => self.update_main_menu_scale_up(frame, sounds),
            MAIN_MENU_MEDIUM_SCALE_UP | MAIN_MENU_SMALL_SCALE_DOWN => {
                self.update_medium_or_small(frame, sounds)
            }
            TYPE_TEXT => self.update_type_text(frame, sounds),
            SCREEN_FADE => {
                // `ScreenFadeTransition::update`: finished at either end,
                // the frame always drawn.
                if frame == 0 || frame == SCREEN_FADE_END {
                    self.finished = true;
                }
                self.draw_state = frame;
            }
            FULL_FADE => self.update_full_fade(frame),
            CONTROL_BAR_ARROW => {
                // `ControlBarArrowTransition::update`: finished at either
                // end, the frame always drawn.
                if frame == 0 || frame == ARROW_END {
                    self.finished = true;
                }
                self.draw_state = frame;
            }
            REVERSE_SOUND => {
                // `REVERSESOUNDTRANSITION_FIRESOUND` falls into `_END`.
                if frame == 0 && !self.forward {
                    self.finished = true;
                }
                if frame == 1 {
                    sounds.push("GUITransitionFade");
                }
                if (frame == 1 || frame == 2) && self.forward {
                    self.finished = true;
                }
            }
            _ => {}
        }
    }

    /// `TextTypeTransition::update`: hidden while its text types out a
    /// letter a frame (forwards; backwards it loses one), shown from its
    /// length on. With a text shorter than `TEXTTYPETRANSITION_END` the
    /// window's span ends before `END`, so forwards it never finishes,
    /// as retail's does not.
    fn update_type_text(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        let length = self.length();
        if frame == 0 && !self.forward {
            self.hide(true);
            self.finished = true;
        }
        if frame == TYPE_TEXT_END && self.forward {
            self.hide(false);
            self.finished = true;
        }
        if frame >= length {
            self.hide(false);
        }
        if frame > 0 && frame < length {
            self.hide(true);
            self.draw_state = frame;
            sounds.push("GUITypeText");
        }
    }

    /// `FullFadeTransition::update`: the window shows (forwards) or hides
    /// (backwards) halfway.
    fn update_full_fade(&mut self, frame: i32) {
        if frame == 0 && !self.forward {
            self.hide(true);
            self.finished = true;
        }
        if frame == FULL_FADE_END && self.forward {
            self.hide(false);
            self.finished = true;
        }
        if frame == FULL_FADE_END / 2 {
            self.hide(!self.forward);
        }
        self.draw_state = frame;
    }

    /// `FadeTransition::update` and `ScaleUpTransition::update`: hidden
    /// under the drawing between the ends, shown at the end forwards and
    /// hidden at the start backwards.
    fn update_fade_or_scale_up(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        let end = self.length();
        if frame == 0 {
            if !self.forward {
                self.hide(true);
                self.finished = true;
            }
        } else if frame < end {
            if self.style == WIN_SCALE_UP && frame == 1 && self.forward {
                sounds.push("GUILogoMouseOver");
            }
            self.hide(true);
            self.draw_state = frame;
        } else if frame == end && self.forward {
            self.hide(false);
            self.finished = true;
        }
    }

    /// `MainMenuScaleUpTransition::update`: the emblem grows into
    /// `WinGrowMarker`, which shows at the end.
    fn update_main_menu_scale_up(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        let end = self.length();
        if frame == 0 && !self.forward {
            self.hide_grow(true);
            self.finished = true;
        } else if frame == end && self.forward {
            self.hide(true);
            self.hide_grow(false);
            self.finished = true;
        }
        if frame == 1 {
            sounds.push("GUILogoSelect");
        }
        if frame > 0 && frame < end {
            self.hide(true);
            self.hide_grow(true);
            self.draw_state = frame;
        }
    }

    /// `MainMenuMediumScaleUpTransition::update` and
    /// `MainMenuSmallScaleDownTransition::update`: the window turns into
    /// its `Medium` or `Small` one, which shows at the end; backwards the
    /// window comes back.
    fn update_medium_or_small(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        let end = self.length();
        if frame == 0 {
            if !self.forward {
                self.hide(false);
                self.hide_grow(true);
                self.finished = true;
            }
        } else if frame < end {
            if self.style == MAIN_MENU_MEDIUM_SCALE_UP && frame == 1 && self.forward {
                sounds.push("GUILogoMouseOver");
            }
            self.hide(true);
            self.hide_grow(true);
            self.draw_state = frame;
        } else if frame == end && self.forward {
            self.hide(true);
            self.hide_grow(false);
            self.finished = true;
        }
    }

    /// `FlashTransition::update`.
    fn update_flash(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        match frame {
            flash::START => {
                if !self.forward {
                    self.hide(true);
                    self.finished = true;
                }
            }
            flash::FADE_IN_1..=flash::FADE_IN_3 => {
                if frame == flash::FADE_IN_1 && self.forward {
                    sounds.push("GUIBoarderFadeIn");
                }
                self.hide(true);
                self.draw_state = frame;
            }
            flash::FADE_TO_BACKGROUND_1..=flash::FADE_TO_BACKGROUND_4 => {
                self.hide(false);
                self.draw_state = frame;
            }
            flash::END if self.forward => {
                self.hide(false);
                self.finished = true;
            }
            _ => {}
        }
    }

    /// `ButtonFlashTransition::update`: backwards, each frame draws its
    /// mirror's state.
    fn update_button_flash(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        use button::*;
        self.draw_state = -1;
        let mirror = |f: i32| match f {
            FADE_IN_1 => FADE_TO_BACKGROUND_4,
            FADE_IN_2 => FADE_TO_BACKGROUND_3,
            FADE_IN_3 => FADE_TO_BACKGROUND_2,
            FADE_TO_BACKGROUND_1 => FADE_TO_BACKGROUND_1,
            FADE_TO_BACKGROUND_2 => FADE_IN_3,
            FADE_TO_BACKGROUND_3 => FADE_IN_2,
            FADE_TO_BACKGROUND_4 => FADE_IN_1,
            FADE_TO_GRADE_IN_1 => FADE_TO_GRADE_OUT_4,
            FADE_TO_GRADE_IN_2 => FADE_TO_GRADE_OUT_3,
            FADE_TO_GRADE_OUT_1 => FADE_TO_GRADE_OUT_2,
            FADE_TO_GRADE_OUT_2 => FADE_TO_GRADE_OUT_1,
            FADE_TO_GRADE_OUT_3 => FADE_TO_GRADE_IN_2,
            _ => FADE_TO_GRADE_IN_1,
        };
        match frame {
            START => {
                if !self.forward {
                    self.hide(true);
                    self.finished = true;
                }
            }
            FADE_IN_1..=FADE_TO_BACKGROUND_4 => {
                self.hide(true);
                if frame == FADE_IN_1 && self.forward {
                    sounds.push("GUIButtonsFadeIn");
                }
                self.draw_state = if self.forward { frame } else { mirror(frame) };
            }
            FADE_TO_GRADE_IN_1..=FADE_TO_GRADE_OUT_4 => {
                // Backwards, the grade's first four frames hide it and its
                // last two show it.
                let shown = self.forward || frame >= FADE_TO_GRADE_OUT_3;
                self.hide(!shown);
                self.draw_state = if self.forward { frame } else { mirror(frame) };
            }
            END if self.forward => {
                self.hide(false);
                self.finished = true;
            }
            _ => {}
        }
        if frame > FADE_TO_BACKGROUND_4 && frame < FADE_TO_GRADE_IN_1 {
            self.draw_state = SHOW_BACKGROUND;
        }
    }
}

/// A `TransitionWindow`: its window's name in its layout and delay.
#[derive(Debug, Clone)]
struct Window {
    layout: String,
    name: String,
    /// The style's second window ([`grow_name`]).
    grow: Option<String>,
    delay: i32,
    transition: Transition,
}

impl Window {
    fn total_frames(&self) -> i32 {
        self.delay + self.transition.length()
    }
}

/// A `TransitionGroup`.
#[derive(Debug, Clone)]
struct Group {
    name: String,
    fire_once: bool,
    windows: Vec<Window>,
    frame: i32,
    direction: i32,
}

impl Group {
    fn init(&mut self, sounds: &mut Vec<&'static str>, arrow: Option<&ArrowSource>) {
        self.frame = 0;
        self.direction = 1;
        for w in &mut self.windows {
            w.transition.init(sounds, arrow);
        }
    }

    /// `TransitionGroup::update`: the frame moves, and each window whose
    /// span holds it updates.
    fn update(&mut self, sounds: &mut Vec<&'static str>) {
        self.frame += self.direction;
        for w in &mut self.windows {
            let f = self.frame;
            if f < w.delay || f > w.delay + w.transition.length() {
                continue;
            }
            w.transition.update(f - w.delay, sounds);
        }
    }

    fn finished(&self) -> bool {
        self.windows.iter().all(|w| w.transition.finished)
    }

    fn reverse(&mut self) {
        self.direction = -1;
        let total = self
            .windows
            .iter()
            .map(Window::total_frames)
            .max()
            .unwrap_or(0)
            .max(0);
        for w in &mut self.windows {
            w.transition.reverse();
        }
        self.frame = total;
    }

    fn reversed(&self) -> bool {
        self.direction < 0
    }

    fn skip(&mut self, sounds: &mut Vec<&'static str>) {
        for w in &mut self.windows {
            w.transition.skip(sounds);
        }
    }
}

/// `GameWindowTransitionsHandler`.
#[derive(Debug, Clone, Default)]
pub struct Handler {
    groups: Vec<Group>,
    current: Option<usize>,
    pending: Option<usize>,
    draw_group: Option<usize>,
    secondary_draw_group: Option<usize>,
    /// `Gradient`, the button flash's grade.
    pub gradient: Option<ImageRef>,
    /// The sounds the transitions started since the last take.
    sounds: Vec<&'static str>,
    /// The lasting `winHide`s before this are forgotten.
    since: u64,
    /// The callbacks' own `winHide`s of the lasting styles' windows:
    /// layout, window, hidden, when.
    direct: Vec<(String, String, bool, u64)>,
    /// `winSetEnabledImage`s the styles' `init`s gave their grow windows:
    /// layout, grow window, source window and its draw state (`DISABLED`
    /// for `MAINMENUSCALEUP`, `ENABLED` for `MAINMENUSMALLSCALEDOWN`).
    grow_images: Vec<(String, String, String, usize)>,
    /// What `ControlBarArrowTransition::init` reads, when there is a
    /// control bar.
    pub arrow: Option<ArrowSource>,
}

impl Handler {
    pub fn new(groups: &[TransitionGroup]) -> Handler {
        let groups = groups
            .iter()
            .map(|g| Group {
                name: String::from_utf8_lossy(&g.name).into_owned(),
                fire_once: g.fire_once,
                windows: g
                    .windows
                    .iter()
                    .map(|w| {
                        let full = String::from_utf8_lossy(&w.win_name).into_owned();
                        let (layout, name) = match full.split_once(':') {
                            Some((l, n)) => (l.to_string(), n.to_string()),
                            None => (String::new(), full),
                        };
                        Window {
                            grow: grow_name(w.style, &name),
                            layout,
                            name,
                            delay: w.frame_delay,
                            transition: Transition {
                                style: w.style,
                                draw_state: -1,
                                ..Transition::default()
                            },
                        }
                    })
                    .collect(),
                frame: 0,
                direction: 1,
            })
            .collect();
        Handler {
            groups,
            ..Handler::default()
        }
    }

    /// A group's `init`: each transition's, and the grow windows' images
    /// its styles set.
    fn init_group(
        groups: &mut [Group],
        grow_images: &mut Vec<(String, String, String, usize)>,
        g: usize,
        sounds: &mut Vec<&'static str>,
        arrow: Option<&ArrowSource>,
    ) {
        groups[g].init(sounds, arrow);
        for w in &groups[g].windows {
            let which = match w.transition.style {
                MAIN_MENU_SCALE_UP => crate::wnd::DISABLED,
                MAIN_MENU_SMALL_SCALE_DOWN => crate::wnd::ENABLED,
                _ => continue,
            };
            let Some(grow) = &w.grow else { continue };
            grow_images.retain(|(l, n, _, _)| !(l == &w.layout && n == grow));
            grow_images.push((w.layout.clone(), grow.clone(), w.name.clone(), which));
        }
    }

    /// A callback's `winHide` of a window the lasting styles own (the
    /// main menu's `win->winHide(TRUE)` of the emblem a campaign button
    /// grows).
    pub fn hide_window(&mut self, layout: &str, name: &str, hidden: bool) {
        self.direct
            .push((layout.to_owned(), name.to_owned(), hidden, tick()));
    }

    /// The lasting styles' windows back to their script's hiding and
    /// images, as a layout's init leaves them (`MainMenuInit` hides every
    /// emblem and `WinGrowMarker`).
    pub fn reset_windows(&mut self) {
        self.since = tick();
        self.direct.clear();
        self.grow_images.clear();
    }

    fn find(&self, name: &str) -> Option<usize> {
        self.groups
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(name))
    }

    /// `update`, once a window manager update.
    pub fn update(&mut self) {
        self.secondary_draw_group = (self.draw_group != self.current)
            .then_some(self.draw_group)
            .flatten();
        self.draw_group = self.current;
        let sounds = &mut self.sounds;
        if let Some(c) = self.current {
            if !self.groups[c].finished() {
                self.groups[c].update(sounds);
            }
            if self.groups[c].finished() && self.groups[c].fire_once {
                self.current = None;
            }
        }
        if let (Some(c), Some(_)) = (self.current, self.pending) {
            if self.groups[c].finished() {
                self.current = self.pending.take();
            }
        }
        if self.current.is_none() && self.pending.is_some() {
            self.current = self.pending.take();
        }
        if let Some(c) = self.current {
            if self.groups[c].finished() && self.groups[c].reversed() {
                self.current = None;
            }
        }
    }

    /// `setGroup`.
    pub fn set_group(&mut self, name: &str, immediate: bool) {
        let sounds = &mut self.sounds;
        if name.is_empty() && immediate {
            self.current = None;
        }
        let found = self
            .groups
            .iter()
            .position(|g| g.name.eq_ignore_ascii_case(name));
        if immediate {
            if let Some(c) = self.current {
                self.groups[c].skip(sounds);
                self.current = found;
                if let Some(g) = found {
                    Self::init_group(
                        &mut self.groups,
                        &mut self.grow_images,
                        g,
                        sounds,
                        self.arrow.as_ref(),
                    );
                }
                return;
            }
        }
        if let Some(c) = self.current {
            if !self.groups[c].fire_once && !self.groups[c].reversed() {
                self.groups[c].reverse();
            }
            self.pending = found;
            if let Some(g) = found {
                Self::init_group(
                    &mut self.groups,
                    &mut self.grow_images,
                    g,
                    sounds,
                    self.arrow.as_ref(),
                );
            }
            return;
        }
        self.current = found;
        if let Some(g) = found {
            Self::init_group(
                &mut self.groups,
                &mut self.grow_images,
                g,
                sounds,
                self.arrow.as_ref(),
            );
        }
    }

    /// `reverse`: the group plays backwards from its end.
    pub fn reverse(&mut self, name: &str) {
        let g = self.find(name);
        let sounds = &mut self.sounds;
        if self.current.is_some() && self.current == g {
            if let Some(c) = self.current {
                self.groups[c].reverse();
            }
            return;
        }
        if self.pending.is_some() && self.pending == g {
            self.pending = None;
            return;
        }
        if let Some(c) = self.current {
            self.groups[c].skip(sounds);
        }
        if let Some(p) = self.pending {
            self.groups[p].skip(sounds);
        }
        self.current = g;
        if let Some(g) = g {
            Self::init_group(
                &mut self.groups,
                &mut self.grow_images,
                g,
                sounds,
                self.arrow.as_ref(),
            );
            let group = &mut self.groups[g];
            group.skip(sounds);
            group.reverse();
        }
        self.pending = None;
    }

    /// `remove`.
    pub fn remove(&mut self, name: &str, skip_pending: bool) {
        let g = self.find(name);
        let sounds = &mut self.sounds;
        if g.is_some() && self.pending == g {
            if skip_pending {
                if let Some(p) = self.pending {
                    self.groups[p].skip(sounds);
                }
            }
            self.pending = None;
        }
        if g.is_some() && self.current == g {
            if let Some(c) = self.current {
                self.groups[c].skip(sounds);
            }
            self.current = self.pending;
        }
    }

    /// `isFinished`.
    pub fn is_finished(&self) -> bool {
        self.current.is_none_or(|c| self.groups[c].finished())
    }

    /// The sounds the transitions started.
    pub fn take_sounds(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.sounds)
    }

    /// `TextTypeTransition::init`'s frame length, from its window's text
    /// in `layout`, for the type-text windows not yet measured.
    pub fn prime(&mut self, layout_name: &str, layout: &Layout) {
        for g in &mut self.groups {
            for w in &mut g.windows {
                if w.transition.style != TYPE_TEXT
                    || w.transition.frame_length.is_some()
                    || !w.layout.eq_ignore_ascii_case(layout_name)
                {
                    continue;
                }
                if let Some(i) = layout.find(&w.name) {
                    let length = layout.label(i).chars().count() as i32;
                    w.transition.frame_length = Some(length.min(TYPE_TEXT_END));
                }
            }
        }
    }

    /// The `winHide`s of the running groups on `layout_name`'s windows,
    /// pending first and current over it: what the windows show while
    /// the transitions own them.
    pub fn apply_hides<'a>(&'a self, layout_name: &str, layout: &mut Layout) {
        for g in [self.pending, self.current].into_iter().flatten() {
            for w in &self.groups[g].windows {
                if !w.layout.eq_ignore_ascii_case(layout_name) || lasting(w.transition.style) {
                    continue;
                }
                if let Some(hidden) = w.transition.hidden {
                    layout.hide(&w.name, hidden);
                }
            }
        }
        // The lasting styles' latest `winHide` of each window.
        let mut latest: Vec<(&'a str, bool, u64)> = Vec::new();
        let since = self.since;
        let put = |latest: &mut Vec<(&'a str, bool, u64)>,
                   name: &'a str,
                   hidden: Option<bool>,
                   at: u64| {
            let Some(hidden) = hidden.filter(|_| at > since) else {
                return;
            };
            match latest
                .iter_mut()
                .find(|(n, _, _)| n.eq_ignore_ascii_case(name))
            {
                Some(e) if e.2 < at => *e = (name, hidden, at),
                Some(_) => {}
                None => latest.push((name, hidden, at)),
            }
        };
        for g in &self.groups {
            for w in &g.windows {
                if !w.layout.eq_ignore_ascii_case(layout_name) || !lasting(w.transition.style) {
                    continue;
                }
                let t = &w.transition;
                put(&mut latest, w.name.as_str(), t.hidden, t.hidden_at);
                if let Some(grow) = &w.grow {
                    put(&mut latest, grow.as_str(), t.grow_hidden, t.grow_hidden_at);
                }
            }
        }
        for (l, name, hidden, at) in &self.direct {
            if l.eq_ignore_ascii_case(layout_name) {
                put(&mut latest, name.as_str(), Some(*hidden), *at);
            }
        }
        for (name, hidden, _) in latest {
            layout.hide(name, hidden);
        }
        for (l, grow, source, which) in &self.grow_images {
            if !l.eq_ignore_ascii_case(layout_name) {
                continue;
            }
            let image = layout
                .find(source)
                .and_then(|i| layout.window_image(i, *which));
            if let (Some(image), Some(s)) = (image, layout.state_of(grow)) {
                s.enabled_image = Some(image);
            }
        }
    }

    /// `draw`: the draw group's transitions, then the one it replaced.
    pub fn draw(&self, layout_name: &str, layout: &Layout, frame: &mut HudFrame, sw: f32, sh: f32) {
        for g in [self.draw_group, self.secondary_draw_group]
            .into_iter()
            .flatten()
        {
            for w in &self.groups[g].windows {
                let t = &w.transition;
                if t.style == CONTROL_BAR_ARROW {
                    // Drawn on the screen, not its window.
                    if let Some(a) = &t.arrow {
                        a.draw(frame, t.draw_state);
                    }
                    continue;
                }
                if t.style == SCREEN_FADE {
                    // `ScreenFadeTransition::draw`: the whole display,
                    // whichever window it names (`FadeWholeScreen` none);
                    // `m_percent * 255 * m_drawState`, at most 255.
                    let percent = 1.0f32 / (SCREEN_FADE_END - 1) as f32;
                    let alpha = ((percent * 255.0 * t.draw_state as f32) as i32).min(255);
                    frame.rect(0.0, 0.0, sw, sh, black(alpha));
                    continue;
                }
                if !w.layout.eq_ignore_ascii_case(layout_name) {
                    continue;
                }
                let Some(i) = layout.find(&w.name) else {
                    continue;
                };
                let r = layout.rect(i, sw, sh);
                match t.style {
                    TYPE_TEXT if t.draw_state > 0 && t.draw_state < t.length() => {
                        layout.draw_typed(frame, i, sw, sh, t.draw_state as usize)
                    }
                    FULL_FADE => draw_full_fade(frame, t.draw_state, r),
                    FLASH => draw_flash(frame, w.transition.draw_state, r),
                    BUTTON_FLASH => {
                        self.draw_button_flash(frame, &w.transition, layout, i, r, sw, sh)
                    }
                    _ => {}
                }
            }
        }
    }

    /// `draw` in a game, where the only transition is the control bar's
    /// arrow, drawn on the screen and not in a window.
    pub fn draw_arrows(&self, frame: &mut HudFrame) {
        for g in [self.draw_group, self.secondary_draw_group]
            .into_iter()
            .flatten()
        {
            for w in &self.groups[g].windows {
                if let Some(a) = &w.transition.arrow {
                    a.draw(frame, w.transition.draw_state);
                }
            }
        }
    }

    /// `ButtonFlashTransition::draw`.
    #[allow(clippy::too_many_arguments)]
    fn draw_button_flash(
        &self,
        frame: &mut HudFrame,
        t: &Transition,
        layout: &Layout,
        i: usize,
        r: [f32; 4],
        sw: f32,
        sh: f32,
    ) {
        use button::*;
        let [x, y, w, h] = r;
        let white = |a: u8| [1.0, 1.0, 1.0, a as f32 / 255.0];
        let three = |frame: &mut HudFrame| layout.draw_three_enabled(frame, i, sw, sh);
        let flash = |frame: &mut HudFrame, outline: u8, fill: u8| {
            frame.frame(x, y, w, h, 1.0, white(outline));
            frame.rect(x, y, w, h, white(fill));
        };
        let grade = |frame: &mut HudFrame, a: u8| {
            if let Some(g) = &self.gradient {
                frame.image(g, x, y, w, h, white(a));
            }
        };
        match t.draw_state {
            FADE_IN_1 => flash(frame, 100, 75),
            FADE_IN_2 => flash(frame, 150, 150),
            FADE_IN_3 => flash(frame, 200, 200),
            FADE_TO_BACKGROUND_1..=FADE_TO_BACKGROUND_4 => {
                three(frame);
                let fill = match t.draw_state {
                    FADE_TO_BACKGROUND_1 => 150,
                    FADE_TO_BACKGROUND_2 => 100,
                    FADE_TO_BACKGROUND_3 => 50,
                    _ => 15,
                };
                flash(frame, 250, fill);
            }
            FADE_TO_GRADE_IN_1 => {
                if t.forward {
                    three(frame);
                }
                grade(frame, 100);
            }
            FADE_TO_GRADE_IN_2 => grade(frame, 200),
            FADE_TO_GRADE_OUT_1..=FADE_TO_GRADE_OUT_4 => {
                if !t.forward {
                    three(frame);
                }
                let a = match t.draw_state {
                    FADE_TO_GRADE_OUT_1 => 150,
                    FADE_TO_GRADE_OUT_2 => 100,
                    FADE_TO_GRADE_OUT_3 => 50,
                    _ => 17,
                };
                grade(frame, a);
            }
            SHOW_BACKGROUND => three(frame),
            _ => {}
        }
    }
}

/// `GameMakeColor(0, 0, 0, alpha)`: the alpha is the colour's top byte.
fn black(alpha: i32) -> [f32; 4] {
    [0.0, 0.0, 0.0, (alpha & 0xff) as f32 / 255.0]
}

/// `FullFadeTransition::draw`: black over the window, darkest halfway,
/// and a blue outline at the same alpha.
fn draw_full_fade(frame: &mut HudFrame, state: i32, [x, y, w, h]: [f32; 4]) {
    let percent = 1.0f32 / (FULL_FADE_END / 2) as f32;
    let steps = if state > FULL_FADE_END / 2 {
        FULL_FADE_END - state
    } else {
        state
    };
    let alpha = ((percent * 255.0 * steps as f32) as i32).min(255);
    frame.rect(x, y, w, h, black(alpha));
    let mut blue = black(alpha);
    blue[0] = 60.0 / 255.0;
    blue[1] = 60.0 / 255.0;
    blue[2] = 180.0 / 255.0;
    frame.frame(x, y, w, h, 1.0, blue);
}

/// `FlashTransition::draw`: an outline and a fill a pixel in from the
/// sides and the top, the full height down.
fn draw_flash(frame: &mut HudFrame, state: i32, [x, y, w, h]: [f32; 4]) {
    let (outline, fill) = match state {
        1 => (100, 33),
        2 => (150, 66),
        3 => (200, 99),
        4 => (250, 75),
        5 => (250, 50),
        6 => (250, 25),
        7 => (250, 10),
        _ => return,
    };
    let white = |a: u8| [1.0, 1.0, 1.0, a as f32 / 255.0];
    frame.frame(x + 1.0, y + 1.0, w - 2.0, h, 1.0, white(outline));
    frame.rect(x + 1.0, y + 1.0, w - 2.0, h, white(fill));
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_data::window_transition::TransitionWindow;

    fn groups() -> Vec<TransitionGroup> {
        let window = |name: &str, style, delay| TransitionWindow {
            win_name: format!("MainMenu.wnd:{name}").into_bytes(),
            style,
            frame_delay: delay,
        };
        vec![
            TransitionGroup {
                name: b"Open".to_vec(),
                fire_once: true,
                windows: vec![
                    window("MapBorder2", FLASH, 0),
                    window("ButtonExit", BUTTON_FLASH, 10),
                ],
            },
            TransitionGroup {
                name: b"Back".to_vec(),
                fire_once: false,
                windows: vec![
                    window("MapBorder2", FLASH, 0),
                    window("MapBorder2", REVERSE_SOUND, 0),
                    window("ButtonExit", FLASH, 0),
                ],
            },
            TransitionGroup {
                name: b"Next".to_vec(),
                fire_once: true,
                windows: vec![window("ButtonUSA", BUTTON_FLASH, 5)],
            },
        ]
    }

    fn hidden(h: &Handler, g: usize, w: usize) -> Option<bool> {
        h.groups[g].windows[w].transition.hidden
    }

    #[test]
    fn a_typed_text_and_a_full_fade_run_as_retail_s() {
        let window = |name: &str, style| TransitionWindow {
            win_name: format!("MainMenu.wnd:{name}").into_bytes(),
            style,
            frame_delay: 0,
        };
        let groups = vec![
            TransitionGroup {
                name: b"Type".to_vec(),
                fire_once: false,
                windows: vec![window("StaticTextSelectDifficulty", TYPE_TEXT)],
            },
            TransitionGroup {
                name: b"Fade".to_vec(),
                fire_once: true,
                windows: vec![window("GadgetParent", FULL_FADE)],
            },
        ];
        let mut h = Handler::new(&groups);
        // A five-letter text: four frames typing, hidden, then shown; its
        // span ends before `END`, so it never finishes forwards.
        h.groups[0].windows[0].transition.frame_length = Some(5);
        h.set_group("Type", false);
        assert_eq!(hidden(&h, 0, 0), Some(true));
        for frame in 1..5 {
            h.update();
            assert_eq!(hidden(&h, 0, 0), Some(true));
            assert_eq!(h.groups[0].windows[0].transition.draw_state, frame);
        }
        h.update();
        assert_eq!(hidden(&h, 0, 0), Some(false));
        for _ in 0..40 {
            h.update();
        }
        assert!(!h.is_finished());
        // The full fade shows its window halfway and ends at ten.
        h.set_group("Fade", true);
        for _ in 0..4 {
            h.update();
        }
        assert_eq!(hidden(&h, 1, 0), Some(true));
        h.update();
        assert_eq!(hidden(&h, 1, 0), Some(false));
        for _ in 0..5 {
            h.update();
        }
        assert!(h.is_finished());
    }

    #[test]
    fn a_menu_opens_hidden_and_its_buttons_flash_in_after_their_delay() {
        let mut h = Handler::new(&groups());
        h.set_group("Open", false);
        assert_eq!(hidden(&h, 0, 0), Some(true));
        assert_eq!(hidden(&h, 0, 1), Some(true));
        h.update();
        assert_eq!(h.take_sounds(), ["GUIBoarderFadeIn"]);
        assert_eq!(h.groups[0].windows[0].transition.draw_state, 1);
        for _ in 1..4 {
            h.update();
        }
        // The border shows from its fourth frame; the button waits.
        assert_eq!(hidden(&h, 0, 0), Some(false));
        assert_eq!(hidden(&h, 0, 1), Some(true));
        for _ in 4..11 {
            h.update();
        }
        assert_eq!(h.take_sounds(), ["GUIButtonsFadeIn"]);
        // The background without its text on frames 8 to 10, then the
        // grade over the shown button.
        for _ in 11..18 {
            h.update();
        }
        let t = &h.groups[0].windows[1].transition;
        assert_eq!(t.draw_state, button::SHOW_BACKGROUND);
        for _ in 18..21 {
            h.update();
        }
        assert_eq!(hidden(&h, 0, 1), Some(false));
        assert_eq!(
            h.groups[0].windows[1].transition.draw_state,
            button::FADE_TO_GRADE_IN_1
        );
        assert!(!h.is_finished());
        for _ in 21..27 {
            h.update();
        }
        // Finished and fire once: the handler lets it go.
        assert!(h.is_finished());
        assert_eq!(h.current, None);
    }

    #[test]
    fn a_press_flashes_the_menu_out_then_the_next_in() {
        let mut h = Handler::new(&groups());
        h.remove("Open", false);
        h.reverse("Back");
        h.set_group("Next", false);
        // The back group starts shown, the next one hidden and pending.
        assert_eq!(hidden(&h, 1, 0), Some(false));
        assert_eq!(hidden(&h, 2, 0), Some(true));
        assert_eq!(h.pending, Some(2));
        h.update();
        // Frame 7 backwards: shown, its last fade.
        assert_eq!(h.groups[1].windows[0].transition.draw_state, 7);
        for _ in 1..4 {
            h.update();
        }
        // Frame 4 is the last shown; frame 3 hides it under the flash.
        assert_eq!(hidden(&h, 1, 0), Some(false));
        h.update();
        assert_eq!(hidden(&h, 1, 0), Some(true));
        let mut steps = 5;
        while h.current == Some(1) {
            h.update();
            steps += 1;
        }
        assert_eq!(steps, 8);
        assert!(h.take_sounds().contains(&"GUITransitionFade"));
        assert_eq!(h.current, Some(2));
        assert!(!h.is_finished());
    }

    /// A layout of `MainMenu.wnd` holding one hidden window, `WinFactionUS`.
    fn emblem_layout() -> Layout {
        let mut l = Layout::default();
        l.windows = crate::wnd::parse(
            "WINDOW
  WINDOWTYPE = USER;
  SCREENRECT = UPPERLEFT: 0 0, BOTTOMRIGHT: 60 60, CREATIONRESOLUTION: 800 600;
  NAME = \"MainMenu.wnd:WinFactionUS\";
  STATUS = ENABLED+HIDDEN;
END
",
        );
        l.state = vec![crate::wnd::State::default(); l.windows.len()];
        l
    }

    #[test]
    fn a_fades_hide_outlasts_its_group_until_the_layout_is_reset() {
        let window = |name: &str, style| TransitionWindow {
            win_name: format!("MainMenu.wnd:{name}").into_bytes(),
            style,
            frame_delay: 0,
        };
        let groups = vec![
            TransitionGroup {
                name: b"MainMenuFactionUS".to_vec(),
                fire_once: false,
                windows: vec![window("WinFactionUS", WIN_FADE)],
            },
            TransitionGroup {
                name: b"Other".to_vec(),
                fire_once: true,
                windows: vec![window("ButtonUSA", FLASH)],
            },
        ];
        let mut h = Handler::new(&groups);
        h.set_group("MainMenuFactionUS", false);
        while !h.is_finished() {
            h.update();
        }
        // The fade has shown the emblem; another group does not hide it.
        h.set_group("Other", false);
        let mut l = emblem_layout();
        let i = l.find("WinFactionUS").unwrap();
        h.apply_hides("MainMenu.wnd", &mut l);
        assert_eq!(l.state[i].hidden, Some(false));
        // A direct `winHide` is the latest word.
        h.hide_window("MainMenu.wnd", "WinFactionUS", true);
        h.apply_hides("MainMenu.wnd", &mut l);
        assert_eq!(l.state[i].hidden, Some(true));
        // `MainMenuInit` again: the script's hiding.
        h.reset_windows();
        let mut l = emblem_layout();
        h.apply_hides("MainMenu.wnd", &mut l);
        assert_eq!(l.state[i].hidden, None);
    }

    #[test]
    fn the_control_bar_arrow_drops_to_the_general_button_and_fades() {
        let groups = vec![TransitionGroup {
            name: b"ControlBarArrow".to_vec(),
            fire_once: true,
            windows: vec![TransitionWindow {
                win_name: b"ControlBar.wnd:ButtonGeneral".to_vec(),
                style: CONTROL_BAR_ARROW,
                frame_delay: 0,
            }],
        }];
        let mut h = Handler::new(&groups);
        // No arrow image: the transition ends as it starts.
        h.set_group("ControlBarArrow", false);
        assert!(h.is_finished());
        h.update();
        assert!(h.current.is_none());
        let image = ImageRef {
            texture: 1,
            lo: [0.0; 2],
            hi: [1.0; 2],
        };
        h.arrow = Some(ArrowSource {
            image,
            image_size: [48.0, 61.0],
            button: [913.0, 552.0, 75.0, 37.0],
        });
        h.set_group("ControlBarArrow", false);
        let t = &h.groups[0].windows[0].transition;
        let a = t.arrow.as_ref().unwrap();
        // Centred on the button (913 + 37 - 24), 41 pixels above the
        // screen, 552 / 16 = 34.5 truncated a frame.
        assert_eq!(a.pos, [926, -41]);
        assert_eq!(a.increment_y, 34);
        assert_eq!(t.draw_state, 0);
        assert!(!h.is_finished());
        for frame in 1..=22 {
            h.update();
            assert_eq!(h.groups[0].windows[0].transition.draw_state, frame);
        }
        // Fire once: finished at 22, dropped, drawn one more update as the
        // secondary group.
        assert!(h.current.is_none());
        assert_eq!(h.draw_group, Some(0));
        h.update();
        assert_eq!(h.secondary_draw_group, Some(0));
        h.update();
        assert_eq!((h.draw_group, h.secondary_draw_group), (None, None));
        let mut frame = HudFrame::new(1024.0, 768.0, false);
        h.draw_arrows(&mut frame);
    }
}
