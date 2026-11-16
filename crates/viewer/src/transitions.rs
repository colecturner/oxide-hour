// Based on EA's GameWindowTransitions.cpp, GameWindowTransitions.h and
// GameWindowTransitionsStyles.cpp (FlashTransition, ButtonFlashTransition,
// ReverseSoundTransition, PushButtonImageDrawThree).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TheTransitionHandler`: `WindowTransitions.ini`'s groups of window
//! transitions, stepped once a window manager update and drawn over the
//! windows. The flash styles the shell's menus open and close with
//! (`FLASH`, `BUTTONFLASH`) and `REVERSESOUND` are ported; the other
//! styles keep their frame lengths, so a group's timing holds, but hide
//! and draw nothing.

use iron_dunes_data::window_transition::TransitionGroup;

use crate::hud::{HudFrame, ImageRef};
use crate::wnd::Layout;

/// `TransitionStyleNames`' indices.
const FLASH: usize = 0;
const BUTTON_FLASH: usize = 1;
const REVERSE_SOUND: usize = 14;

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

/// A `Transition`'s state.
#[derive(Debug, Clone, Default)]
struct Transition {
    style: usize,
    forward: bool,
    finished: bool,
    draw_state: i32,
    /// The last `winHide` it gave its window.
    hidden: Option<bool>,
}

impl Transition {
    fn length(&self) -> i32 {
        FRAME_LENGTHS.get(self.style).copied().unwrap_or(0)
    }

    /// `init`: the window hides (`update(START)` backwards), unless the
    /// style keeps its hands off.
    fn init(&mut self, sounds: &mut Vec<&'static str>) {
        self.draw_state = -1;
        self.hidden = None;
        match self.style {
            FLASH | BUTTON_FLASH => {
                self.forward = false;
                self.update(0, sounds);
                self.finished = false;
                self.forward = true;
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
        if !matches!(self.style, FLASH | BUTTON_FLASH | REVERSE_SOUND) {
            self.finished = true;
        }
    }

    fn skip(&mut self, sounds: &mut Vec<&'static str>) {
        match self.style {
            FLASH | BUTTON_FLASH => self.update(self.length(), sounds),
            REVERSE_SOUND if !self.finished => self.update(self.length(), sounds),
            _ => {}
        }
    }

    fn hide(&mut self, hidden: bool) {
        self.hidden = Some(hidden);
    }

    fn update(&mut self, frame: i32, sounds: &mut Vec<&'static str>) {
        match self.style {
            FLASH => self.update_flash(frame, sounds),
            BUTTON_FLASH => self.update_button_flash(frame, sounds),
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
    fn init(&mut self, sounds: &mut Vec<&'static str>) {
        self.frame = 0;
        self.direction = 1;
        for w in &mut self.windows {
            w.transition.init(sounds);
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
                    self.groups[g].init(sounds);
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
                self.groups[g].init(sounds);
            }
            return;
        }
        self.current = found;
        if let Some(g) = found {
            self.groups[g].init(sounds);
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
            let group = &mut self.groups[g];
            group.init(sounds);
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
    #[cfg(test)]
    pub fn is_finished(&self) -> bool {
        self.current.is_none_or(|c| self.groups[c].finished())
    }

    /// The sounds the transitions started.
    pub fn take_sounds(&mut self) -> Vec<&'static str> {
        std::mem::take(&mut self.sounds)
    }

    /// The `winHide`s of the running groups on `layout_name`'s windows,
    /// pending first and current over it: what the windows show while
    /// the transitions own them.
    pub fn apply_hides(&self, layout_name: &str, layout: &mut Layout) {
        for g in [self.pending, self.current].into_iter().flatten() {
            for w in &self.groups[g].windows {
                if !w.layout.eq_ignore_ascii_case(layout_name) {
                    continue;
                }
                if let Some(hidden) = w.transition.hidden {
                    layout.hide(&w.name, hidden);
                }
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
                if !w.layout.eq_ignore_ascii_case(layout_name) {
                    continue;
                }
                let Some(i) = layout.find(&w.name) else {
                    continue;
                };
                let r = layout.rect(i, sw, sh);
                match w.transition.style {
                    FLASH => draw_flash(frame, w.transition.draw_state, r),
                    BUTTON_FLASH => {
                        self.draw_button_flash(frame, &w.transition, layout, i, r, sw, sh)
                    }
                    _ => {}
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
}
