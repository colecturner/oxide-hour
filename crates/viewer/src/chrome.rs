// Based on EA's ControlBarScheme.cpp, ControlBar.cpp (setPortraitByObject,
// setCommandBarBorder), W3DControlBar.cpp (W3DCommandBarBackgroundDraw,
// W3DCommandBarForegroundDraw, W3DLeftHUDDraw, W3DRightHUDDraw,
// W3DCommandBarGridDraw), W3DGameWindow.cpp (W3DGameWinDefaultDraw) and
// Radar.cpp (findDrawPositions).
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The control bar's frame: `ControlBar.wnd`'s windows laid out on the
//! display, and the `ControlBarScheme` that `setControlBarSchemeByPlayer`
//! picks for the local player's side: its image parts (the bar's art,
//! drawn under the windows for layers 3 to 5 and over them for 0 to 2),
//! the corners it moves the small buttons, the money and the power window
//! to, their images and the command buttons' border colours.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};

use oxide_hour_formats::vfs::FileSystem;

use crate::controlbar::ImageLoader;
use crate::generals::Text;
use crate::hud::{HudFrame, ImageRef};
use crate::wnd;

/// `MAX_CONTROL_BAR_SCHEME_IMAGE_LAYERS` and
/// `CONTROL_BAR_SCHEME_FOREGROUND_IMAGE_LAYERS`.
const LAYERS: usize = 6;
const FOREGROUND_LAYERS: usize = 3;

/// One `ImagePart`.
#[derive(Debug, Clone)]
struct Part {
    layer: usize,
    position: [i32; 2],
    size: [i32; 2],
    image: Option<ImageRef>,
}

/// A window `ControlBarScheme::init` moves: its corners in the scheme's
/// creation resolution and the images it gives the window: enabled,
/// hilite (`GadgetButtonSetHiliteImage`), hilite selected (the pushed
/// one) and disabled.
#[derive(Debug, Clone)]
struct Placed {
    ul: [i32; 2],
    lr: [i32; 2],
    image: Option<ImageRef>,
    hilite: Option<ImageRef>,
    pushed: Option<ImageRef>,
    disabled: Option<ImageRef>,
}

/// A push button's state as its draw reads it: `WIN_STATUS_ENABLED`,
/// `WIN_STATE_HILITED` (the mouse is on it) and `WIN_STATE_SELECTED`
/// (held down).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub enabled: bool,
    pub hilited: bool,
    pub selected: bool,
}

impl Look {
    /// An enabled button, hilited and selected as given.
    pub fn enabled(hilited: bool, selected: bool) -> Look {
        Look {
            enabled: true,
            hilited,
            selected,
        }
    }

    /// `W3DGadgetPushButtonImageDrawOne`'s pick from the enabled, hilite,
    /// pushed (hilite selected) and disabled images: disabled, the
    /// disabled one; selected, the pushed one; hilited, the hilite one;
    /// else the enabled one, which `lit` swaps for the hilite one
    /// (`getStarImage`). A state without an image draws the enabled one.
    pub fn image<T: Copy>(
        self,
        [enabled, hilite, pushed, disabled]: [Option<T>; 4],
        lit: bool,
    ) -> Option<T> {
        let enabled = if lit { hilite.or(enabled) } else { enabled };
        let image = if !self.enabled {
            disabled
        } else if self.selected {
            pushed
        } else if self.hilited {
            hilite
        } else {
            enabled
        };
        image.or(enabled)
    }

    /// The cameo overlay (`WIN_STATUS_USE_OVERLAY_STATES`): `Some(true)`
    /// for `Cameo_push` (selected, hilited or not), `Some(false)` for
    /// `Cameo_hilited`, none for a disabled or idle button.
    pub fn overlay(self) -> Option<bool> {
        match (self.enabled, self.hilited, self.selected) {
            (false, _, _) | (true, false, false) => None,
            (true, _, true) => Some(true),
            (true, true, false) => Some(false),
        }
    }
}

/// The scheme's fields, as `ControlBarSchemeManager`'s parse table keeps
/// them.
#[derive(Debug, Clone, Default)]
struct Fields {
    name: String,
    side: String,
    resolution: [i32; 2],
    values: HashMap<String, String>,
    parts: Vec<(usize, [i32; 2], [i32; 2], String)>,
}

fn xy(text: &str) -> [i32; 2] {
    let mut v = [0; 2];
    for w in text.split_whitespace() {
        if let Some(n) = w.strip_prefix("X:") {
            v[0] = n.parse().unwrap_or(0);
        } else if let Some(n) = w.strip_prefix("Y:") {
            v[1] = n.parse().unwrap_or(0);
        }
    }
    v
}

/// `INI::parseColorInt`: `R:r G:g B:b [A:a]`.
fn colour(text: &str) -> [u8; 4] {
    let mut c = [0, 0, 0, 255];
    for w in text.split_whitespace() {
        let (key, value) = w.split_at(w.find(':').map_or(0, |i| i + 1));
        let v: u8 = value.parse().unwrap_or(0);
        match key {
            "R:" => c[0] = v,
            "G:" => c[1] = v,
            "B:" => c[2] = v,
            "A:" => c[3] = v,
            _ => {}
        }
    }
    c
}

/// Every scheme of the files, in order; a later scheme of the same name
/// replaces an earlier one (`INI_LOAD_OVERWRITE`).
fn parse(text: &str) -> Vec<Fields> {
    let mut schemes: Vec<Fields> = Vec::new();
    let mut part: Option<(usize, [i32; 2], [i32; 2], String)> = None;
    for line in text.lines() {
        let line = line.split(';').next().unwrap_or("").trim();
        let (key, rest) = match line.split_once(char::is_whitespace) {
            Some((k, r)) => (k, r.trim()),
            None => (line, ""),
        };
        if key.is_empty() {
            continue;
        }
        if key.eq_ignore_ascii_case("ControlBarScheme") {
            schemes.retain(|s| !s.name.eq_ignore_ascii_case(rest));
            schemes.push(Fields {
                name: rest.to_string(),
                ..Fields::default()
            });
            continue;
        }
        let Some(s) = schemes.last_mut() else {
            continue;
        };
        if let Some(p) = part.as_mut() {
            match key {
                "Position" => p.1 = xy(rest),
                "Size" => p.2 = xy(rest),
                "ImageName" => p.3 = rest.to_string(),
                "Layer" => p.0 = rest.parse().unwrap_or(0),
                "End" => s.parts.extend(part.take()),
                _ => {}
            }
            continue;
        }
        match key {
            "ImagePart" => part = Some((0, [0; 2], [0; 2], String::new())),
            "ScreenCreationRes" => s.resolution = xy(rest),
            "Side" => s.side = rest.to_string(),
            "End" => {}
            _ => {
                s.values.insert(key.to_string(), rest.to_string());
            }
        }
    }
    schemes
}

/// `setControlBarSchemeByPlayer`: the first scheme of the side (no case)
/// with the widest creation resolution, else `Default`. A player with no
/// side is an `Observer`.
fn pick<'s>(schemes: &'s [Fields], side: &str) -> Option<&'s Fields> {
    let side = if side.is_empty() { "Observer" } else { side };
    let mut best: Option<&Fields> = None;
    for s in schemes {
        if s.side.eq_ignore_ascii_case(side)
            && best.is_none_or(|b| b.resolution[0] < s.resolution[0])
        {
            best = Some(s);
        }
    }
    best.or_else(|| schemes.iter().find(|s| s.name == "Default"))
}

/// What the bar draws around its live contents.
#[derive(Debug, Clone)]
pub struct Chrome {
    layout: wnd::Layout,
    resolution: [i32; 2],
    parts: Vec<Part>,
    /// `RightHUDImage`: the right panel with nothing selected.
    right_hud: Option<ImageRef>,
    /// `CommandBarBorderColor`, the unit panel's grid.
    border: [u8; 4],
    /// `ButtonBorderBuildColor`, `UpgradeColor`, `ActionColor` and
    /// `SystemColor`, by `CommandButtonMappedBorderType` from 1.
    button_borders: [[u8; 4]; 4],
    /// The windows the scheme moves, by window name.
    placed: HashMap<&'static str, Placed>,
    /// `ExpBarForegroundImage`.
    exp_bar: Option<ImageRef>,
    /// `W3DCommandBarGenExpDraw`'s `GenExpBarBottom1`, `GenExpBar1` and
    /// `GenExpBarTop1`, with their sizes.
    gen_exp: [Option<(ImageRef, [f32; 2])>; 3],
    /// The scheme's `GenArrow` (`ControlBar::getArrowImage`) and its size.
    gen_arrow: Option<(ImageRef, [f32; 2])>,
    /// `TheTransitionHandler` as loaded, for the game's own copy.
    pub transitions: crate::transitions::Handler,
    /// The player template's `SpecialPowerShortcutWinName` layout.
    shortcuts: Option<wnd::Layout>,
    /// `Cameo_push`: `W3DGadgetPushButtonImageDraw`'s overlay on a
    /// pushed cameo (held down, or a `CHECK_LIKE` button that is on).
    pub cameo_push: Option<ImageRef>,
    /// `Cameo_hilited`: its overlay on a cameo the mouse is on.
    pub cameo_hilited: Option<ImageRef>,
    /// `CommandMarkerImage`: `ControlBarScheme::init`'s
    /// `updateSlotExitImage` makes it `Command_StructureExit`'s and
    /// `Command_TransportExit`'s button image, shown by an exit slot with
    /// no rider.
    pub slot_exit: Option<ImageRef>,
    /// `GeneralsExpPoints.wnd`, the general's powers window
    /// (`ControlBar::showPurchaseScience`).
    pub exp_points: Option<wnd::Layout>,
    /// `PowerPurchaseImage` and its size: `ControlBarScheme::init` sets it
    /// as `GenExpParent`'s image, the window sized to it.
    pub power_purchase: Option<(ImageRef, [f32; 2])>,
    /// `Diplomacy.wnd`, the player list `ToggleDiplomacy` shows.
    pub diplomacy: Option<wnd::Layout>,
    /// `ToggleButtonUpOn`, `UpIn` and `UpPushed`: `setUpDownImages`'
    /// `ButtonLarge` images while the bar is down.
    toggle_up: [Option<ImageRef>; 3],
    /// `ControlBarPopupDescription.wnd`, the build tooltip layout
    /// (`m_buildToolTipLayout`), with its draw's images.
    pub help_popup: Option<crate::controlbar::HelpPopup>,
    /// How far `ControlBarParent` (`m_contextParent[CP_MASTER]`, the one
    /// top window of `ControlBar.wnd`) is below its default position,
    /// in pixels: `setLowControlBarConfig` moves it, and every window of
    /// the bar and the scheme's parts move with it.
    master_dy: MasterOffset,
}

/// [`Chrome::master_dy`], set by the client as it draws.
#[derive(Debug, Default)]
struct MasterOffset(AtomicI32);

impl Clone for MasterOffset {
    fn clone(&self) -> Self {
        MasterOffset(AtomicI32::new(self.0.load(Ordering::Relaxed)))
    }
}

/// Screen pixels of a window rectangle, as `x, y, width, height`.
pub type Rect = [f32; 4];

impl Chrome {
    pub fn load(
        fs: &mut FileSystem,
        images: &mut ImageLoader,
        text: &Text,
        side: &str,
        shortcut_window: &[u8],
    ) -> Option<Chrome> {
        let mut ini = String::new();
        for name in [
            &b"Data\\INI\\Default\\ControlBarScheme.ini"[..],
            b"Data\\INI\\ControlBarScheme.ini",
        ] {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                ini.push_str(&String::from_utf8_lossy(&bytes));
                ini.push('\n');
            }
        }
        let schemes = parse(&ini);
        let scheme = pick(&schemes, side)?;
        let layout = wnd::Layout::load(fs, images, text, b"Window\\ControlBar.wnd")?;
        let exp_points = wnd::Layout::load(fs, images, text, b"Window\\GeneralsExpPoints.wnd");
        let diplomacy = wnd::Layout::load(fs, images, text, b"Window\\Diplomacy.wnd");
        let help_popup =
            wnd::Layout::load(fs, images, text, b"Window\\ControlBarPopupDescription.wnd").map(
                |layout| crate::controlbar::HelpPopup {
                    layout,
                    images: [&b"Helpbox-top"[..], b"Helpbox-middle", b"Helpbox-bottom"]
                        .map(|name| images.find_sized(fs, name)),
                    labels: Vec::new(),
                },
            );
        let shortcuts = (!shortcut_window.is_empty())
            .then(|| {
                let mut name = b"Window\\".to_vec();
                name.extend_from_slice(shortcut_window);
                wnd::Layout::load(fs, images, text, &name)
            })
            .flatten();
        let mut image = |name: &str| images.find(fs, name.as_bytes());
        let value = |key: &str| scheme.values.get(key).map_or("", String::as_str);
        let parts = scheme
            .parts
            .iter()
            .map(|(layer, position, size, name)| Part {
                layer: (*layer).min(LAYERS - 1),
                position: *position,
                size: *size,
                image: image(name),
            })
            .collect();
        let mut placed = HashMap::new();
        // `ControlBarScheme::init`'s windows: the corners and the images
        // it sets: enabled, hilite, hilite selected and disabled.
        for (window, corners, [enable, hilite, pushed, disabled]) in [
            (
                "PopupCommunicator",
                "Chat",
                [
                    "BuddyButtonEnable",
                    "BuddyButtonHightlited",
                    "BuddyButtonPushed",
                    "BuddyButtonDisabled",
                ],
            ),
            (
                "ButtonIdleWorker",
                "Worker",
                [
                    "IdleWorkerButtonEnable",
                    "IdleWorkerButtonHightlited",
                    "IdleWorkerButtonPushed",
                    "IdleWorkerButtonDisabled",
                ],
            ),
            (
                "ButtonOptions",
                "Options",
                [
                    "OptionsButtonEnable",
                    "OptionsButtonHightlited",
                    "OptionsButtonPushed",
                    "OptionsButtonDisabled",
                ],
            ),
            (
                "ButtonPlaceBeacon",
                "Beacon",
                [
                    "BeaconButtonEnable",
                    "BeaconButtonHightlited",
                    "BeaconButtonPushed",
                    "BeaconButtonDisabled",
                ],
            ),
            ("MoneyDisplay", "Money", ["", "", "", ""]),
            ("PowerWindow", "PowerBar", ["", "", "", ""]),
            (
                "ButtonGeneral",
                "General",
                [
                    "GeneralButtonEnable",
                    "GeneralButtonHightlited",
                    "GeneralButtonPushed",
                    "GeneralButtonDisabled",
                ],
            ),
            // `setUpDownImages`: the bar is up, its button points down.
            (
                "ButtonLarge",
                "MinMax",
                [
                    "ToggleButtonDownOn",
                    "ToggleButtonDownIn",
                    "ToggleButtonDownPushed",
                    "",
                ],
            ),
            ("WinUAttack", "UAttack", ["UAttackButtonEnable", "", "", ""]),
        ] {
            let ul = scheme.values.get(&format!("{corners}UL"));
            let lr = scheme.values.get(&format!("{corners}LR"));
            if let (Some(ul), Some(lr)) = (ul, lr) {
                placed.insert(
                    window,
                    Placed {
                        ul: xy(ul),
                        lr: xy(lr),
                        image: image(value(enable)),
                        hilite: image(value(hilite)),
                        pushed: image(value(pushed)),
                        disabled: image(value(disabled)),
                    },
                );
            }
        }
        let toggle_up = [
            "ToggleButtonUpOn",
            "ToggleButtonUpIn",
            "ToggleButtonUpPushed",
        ]
        .map(|key| image(value(key)));
        let power_purchase = images.find_sized(fs, value("PowerPurchaseImage").as_bytes());
        let gen_arrow = images.find_sized(fs, value("GenArrow").as_bytes());
        let gen_exp = [&b"GenExpBarBottom1"[..], b"GenExpBar1", b"GenExpBarTop1"]
            .map(|name| images.find_sized(fs, name));
        let mut image = |name: &str| images.find(fs, name.as_bytes());
        let right_hud = image(value("RightHUDImage"));
        let exp_bar = image(value("ExpBarForegroundImage"));
        let cameo_push = image("Cameo_push");
        let cameo_hilited = image("Cameo_hilited");
        let slot_exit = image(value("CommandMarkerImage"));
        Some(Chrome {
            slot_exit,
            layout,
            resolution: scheme.resolution,
            parts,
            right_hud,
            border: colour(value("CommandBarBorderColor")),
            button_borders: [
                colour(value("ButtonBorderBuildColor")),
                colour(value("ButtonBorderUpgradeColor")),
                colour(value("ButtonBorderActionColor")),
                colour(value("ButtonBorderSystemColor")),
            ],
            placed,
            exp_bar,
            gen_exp,
            shortcuts,
            cameo_push,
            cameo_hilited,
            exp_points,
            power_purchase,
            gen_arrow,
            transitions: crate::setup::transitions_from(fs, images),
            diplomacy,
            toggle_up,
            help_popup,
            master_dy: MasterOffset::default(),
        })
    }

    /// `ControlBar.wnd` itself, for a context drawn from its windows (the
    /// observer's).
    pub fn layout(&self) -> &wnd::Layout {
        &self.layout
    }

    /// `m_multiplyer`: the display over the scheme's creation resolution.
    fn multiplier(&self, w: f32, h: f32) -> [f32; 2] {
        [
            w / self.resolution[0].max(1) as f32,
            h / self.resolution[1].max(1) as f32,
        ]
    }

    /// The named window's `TOOLTIPDELAY` (`getTooltipDelay`), in
    /// milliseconds.
    pub fn tooltip_delay(&self, name: &str) -> Option<i32> {
        let i = self.layout.find(name)?;
        Some(self.layout.windows[i].tooltip_delay)
    }

    /// The `TOOLTIPDELAY` of a science button of `GeneralsExpPoints.wnd`
    /// (`ButtonRank{1,3,8}Number{slot}`) or of a shortcut window's
    /// `ButtonCommand{i + 1}`.
    pub fn generals_tooltip_delay(&self, window: crate::controlbar::TipWindow) -> Option<i32> {
        let (l, name) = match window {
            crate::controlbar::TipWindow::Science(rank, slot) => (
                self.exp_points.as_ref()?,
                format!("ButtonRank{}Number{slot}", [1, 3, 8].get(rank)?),
            ),
            crate::controlbar::TipWindow::Shortcut(i) => {
                (self.shortcuts.as_ref()?, format!("ButtonCommand{}", i + 1))
            }
            _ => return None,
        };
        let i = l.find(&name)?;
        Some(l.windows[i].tooltip_delay)
    }

    /// The named window's screen rectangle: where the scheme put it, else
    /// the script's (scaled from its creation resolution).
    pub fn rect(&self, name: &str, w: f32, h: f32) -> Option<Rect> {
        if let Some(p) = self.placed.get(name) {
            let m = self.multiplier(w, h);
            // `winSetPosition` and `winSetSize` take integers.
            let x = (p.ul[0] as f32 * m[0]) as i32;
            let y = (p.ul[1] as f32 * m[1]) as i32 + self.master_dy();
            let sw = ((p.lr[0] - p.ul[0]) as f32 * m[0]) as i32;
            let sh = ((p.lr[1] - p.ul[1]) as f32 * m[1]) as i32;
            return Some([x as f32, y as f32, sw as f32, sh as f32]);
        }
        let i = self.layout.find(name)?;
        let [x, y, rw, rh] = self.layout.rect(i, w, h);
        Some([x, y + self.master_dy() as f32, rw, rh])
    }

    /// [`Chrome::master_dy`]: `ControlBarParent`'s screen offset from its
    /// default position.
    pub fn master_dy(&self) -> i32 {
        self.master_dy.0.load(Ordering::Relaxed)
    }

    /// Moves `ControlBarParent` `dy` pixels below its default position
    /// (`winSetPosition`).
    pub fn set_master_dy(&self, dy: i32) {
        self.master_dy.0.store(dy, Ordering::Relaxed);
    }

    /// `m_defaultControlBarPosition.y`: `ControlBarParent`'s screen top
    /// as the scheme left it, before any move.
    pub fn default_master_y(&self, w: f32, h: f32) -> Option<i32> {
        let [_, y, _, _] = self.rect("ControlBarParent", w, h)?;
        Some(y as i32 - self.master_dy())
    }

    /// `ButtonCommandNN` of command set slot `slot` (from 0).
    pub fn command_rect(&self, slot: usize, w: f32, h: f32) -> Option<Rect> {
        self.rect(&format!("ButtonCommand{:02}", slot + 1), w, h)
    }

    /// `ButtonQueueNN` of queue entry `i` (from 0).
    pub fn queue_rect(&self, i: usize, w: f32, h: f32) -> Option<Rect> {
        self.rect(&format!("ButtonQueue{:02}", i + 1), w, h)
    }

    /// The colour of a command button's `ButtonBorderType` (`NONE` is
    /// none).
    pub fn button_border(&self, border: i32) -> Option<[f32; 4]> {
        let c = *self
            .button_borders
            .get(usize::try_from(border).ok()?.checked_sub(1)?)?;
        Some(rgba(c))
    }

    /// `drawBackground` (layers 5 to 3) or `drawForeground` (2 to 0): each
    /// part at its position times the multiplier, truncated to pixels.
    fn draw_parts(&self, frame: &mut HudFrame, w: f32, h: f32, layers: std::ops::Range<usize>) {
        let m = self.multiplier(w, h);
        for layer in layers.rev() {
            for p in self.parts.iter().filter(|p| p.layer == layer) {
                let Some(image) = &p.image else {
                    continue;
                };
                // `W3DCommandBarBackgroundDraw`'s offset: the marker's
                // move since `initControlBarSchemes`.
                let dy = self.master_dy();
                let x0 = (p.position[0] as f32 * m[0]) as i32;
                let y0 = (p.position[1] as f32 * m[1]) as i32 + dy;
                let x1 = ((p.position[0] + p.size[0]) as f32 * m[0]) as i32;
                let y1 = ((p.position[1] + p.size[1]) as f32 * m[1]) as i32 + dy;
                frame.image(
                    image,
                    x0 as f32,
                    y0 as f32,
                    (x1 - x0) as f32,
                    (y1 - y0) as f32,
                    [1.0; 4],
                );
            }
        }
    }

    /// `BackgroundMarker`'s `W3DCommandBarBackgroundDraw`.
    pub fn draw_background(&self, frame: &mut HudFrame, w: f32, h: f32) {
        self.draw_parts(frame, w, h, FOREGROUND_LAYERS..LAYERS);
    }

    /// `ForegroundMarker`'s `W3DCommandBarForegroundDraw`.
    pub fn draw_foreground(&self, frame: &mut HudFrame, w: f32, h: f32) {
        self.draw_parts(frame, w, h, 0..FOREGROUND_LAYERS);
    }

    /// `W3DGadgetPushButtonImageDrawOne` without overlay states for a
    /// placed window: disabled, its disabled image; hilited, its hilite
    /// image, or its pushed (hilite selected) one while selected; else its
    /// enabled image, or the pushed one while selected. `lit` puts the
    /// hilite image in the enabled one's place (`getStarImage`). A state
    /// the scheme gave no image draws the enabled one.
    fn draw_placed(&self, frame: &mut HudFrame, name: &str, w: f32, h: f32, look: Look, lit: bool) {
        let (Some(p), Some([x, y, rw, rh])) = (self.placed.get(name), self.rect(name, w, h)) else {
            return;
        };
        if let Some(image) = look.image([p.image, p.hilite, p.pushed, p.disabled], lit) {
            frame.image(&image, x, y, rw, rh, [1.0; 4]);
        }
    }

    /// The small buttons left of the command buttons, drawn after the
    /// right HUD and before the foreground parts. `setControlBarScheme
    /// ByPlayer` hides the beacon's outside a LAN or online game.
    /// The idle worker button is enabled while a worker idles
    /// (`showIdleWorkerLayout`); the observer's bar hides it. `look` gives
    /// each button's hilite and selection.
    pub fn draw_side_buttons(
        &self,
        frame: &mut HudFrame,
        w: f32,
        h: f32,
        idle_workers: bool,
        observer: bool,
        look: &dyn Fn(&str) -> Look,
    ) {
        if !observer {
            let mut worker = look("ButtonIdleWorker");
            worker.enabled = idle_workers;
            self.draw_placed(frame, "ButtonIdleWorker", w, h, worker, false);
        }
        for name in ["PopupCommunicator", "ButtonOptions"] {
            self.draw_placed(frame, name, w, h, look(name), false);
        }
    }

    /// The windows after the foreground parts: the general's button, the
    /// bar's toggle and the radar's attack glow (the money and the power
    /// window are drawn by their owners in between). The general's
    /// button shows its highlight while it flashes (`getStarImage`). The
    /// toggle points up while the bar is `low` (`setUpDownImages`).
    pub fn draw_top_buttons(
        &self,
        frame: &mut HudFrame,
        w: f32,
        h: f32,
        general_lit: bool,
        low: bool,
        look: &dyn Fn(&str) -> Look,
    ) {
        self.draw_placed(
            frame,
            "ButtonGeneral",
            w,
            h,
            look("ButtonGeneral"),
            general_lit,
        );
        if low {
            let [on, hilite, pushed] = self.toggle_up;
            if let (Some(p), Some([x, y, rw, rh])) = (
                self.placed.get("ButtonLarge"),
                self.rect("ButtonLarge", w, h),
            ) {
                let images = [on, hilite, pushed, p.disabled];
                if let Some(image) = look("ButtonLarge").image(images, false) {
                    frame.image(&image, x, y, rw, rh, [1.0; 4]);
                }
            }
        } else {
            self.draw_placed(frame, "ButtonLarge", w, h, look("ButtonLarge"), false);
        }
        self.draw_placed(
            frame,
            "WinUAttack",
            w,
            h,
            Look::enabled(false, false),
            false,
        );
    }

    /// `GeneralsExp` (`W3DCommandBarGenExpDraw`): the rank's progress,
    /// `progress` percent of the window's height from its bottom, as the
    /// bottom end, whole centre pieces from the top down, the last piece
    /// clipped at the bottom end, then the top end drawn from the bar's
    /// top upwards. That rectangle is upside down, and `Render2DClass`'s
    /// default shader culls the reversed quad, so the top end shows only
    /// when the bar is too short for a centre piece.
    /// What `ControlBarArrowTransition::init` reads: the arrow image and
    /// `ButtonGeneral`'s screen rectangle.
    pub fn arrow_source(&self, w: f32, h: f32) -> Option<crate::transitions::ArrowSource> {
        let (image, image_size) = self.gen_arrow?;
        Some(crate::transitions::ArrowSource {
            image,
            image_size,
            button: self.rect("ButtonGeneral", w, h)?,
        })
    }

    pub fn draw_gen_exp(&self, frame: &mut HudFrame, w: f32, h: f32, progress: i32) {
        if progress <= 0 {
            return;
        }
        let progress = progress.min(100);
        let [Some(begin), Some(centre), Some(top)] = &self.gen_exp else {
            return;
        };
        let Some([x, y, sw, sh]) = self.rect("GeneralsExp", w, h) else {
            return;
        };
        let (x, y, sw, sh) = (x as i32, y as i32, sw as i32, sh as i32);
        let range = sh * progress / 100;
        let size = |s: [f32; 2]| [s[0] as i32, s[1] as i32];
        let (bottom, top_size, piece) = (size(begin.1), size(top.1), size(centre.1)[1]);
        let bottom_end_y = y + sh - bottom[1];
        let top_start_y = y + sh - range - top_size[1];
        // `winDrawImage` from a start to an end corner; a quad turned over
        // (an end above or left of its start) is culled.
        let mut draw = |image: &ImageRef, x0: i32, y0: i32, x1: i32, y1: i32| {
            if x1 < x0 || y1 < y0 {
                return;
            }
            let r = [x0 as f32, y0 as f32, (x1 - x0) as f32, (y1 - y0) as f32];
            frame.image(image, r[0], r[1], r[2], r[3], [1.0; 4]);
        };
        if bottom_end_y - top_start_y <= 0 {
            draw(&begin.0, x, y + sh - bottom[1], x + sw, y + sh);
            let sy = y + sh - bottom[1] - top_size[1];
            draw(&top.0, x, sy, x + sw, sy + top_size[1]);
            return;
        }
        let mut sy = top_start_y;
        if piece > 0 {
            for _ in 0..(bottom_end_y - top_start_y) / piece {
                draw(&centre.0, x, sy, x + sw, sy + piece);
                sy += piece;
            }
            // The last piece through `setClipRegion` down to the bottom
            // end: its top part, the texture cut to match.
            let left = bottom_end_y - sy;
            if left > 0 {
                let image = &centre.0;
                let t = left.min(piece) as f32 / piece as f32;
                let cut = ImageRef {
                    hi: [image.hi[0], image.lo[1] + (image.hi[1] - image.lo[1]) * t],
                    ..*image
                };
                draw(&cut, x, sy, x + sw, sy + left.min(piece));
            }
        }
        draw(&begin.0, x, bottom_end_y, x + sw, y + sh);
        let sy = y + sh - range;
        draw(&top.0, x, sy, x + sw, sy - top_size[1]);
    }

    /// `ExpBarForeground`'s default draw: its image over the window.
    pub fn draw_exp_bar(&self, frame: &mut HudFrame, w: f32, h: f32) {
        if let (Some(image), Some([x, y, rw, rh])) =
            (&self.exp_bar, self.rect("ExpBarForeground", w, h))
        {
            frame.image(image, x, y, rw, rh, [1.0; 4]);
        }
    }

    /// The right HUD: `RightHUDImage` with nothing selected
    /// (`setPortraitByObject(NULL)` sets `WIN_STATUS_IMAGE`), else
    /// `WinUnitSelected`'s grid (`W3DCommandBarGridDraw`: the default draw
    /// in the scheme's border colour, then the lines at a third and two
    /// thirds) with the portrait in `CameoWindow`.
    pub fn draw_right_hud(
        &self,
        frame: &mut HudFrame,
        w: f32,
        h: f32,
        selected: bool,
        portrait: Option<&ImageRef>,
        overlay: Option<&ImageRef>,
    ) {
        if !selected {
            if let (Some(image), Some([x, y, rw, rh])) =
                (&self.right_hud, self.rect("RightHUD", w, h))
            {
                frame.image(image, x, y, rw, rh, [1.0; 4]);
            }
            return;
        }
        if let Some([x, y, rw, rh]) = self.rect("WinUnitSelected", w, h) {
            let c = rgba(self.border);
            draw_default(
                frame,
                [x, y, rw, rh],
                Some([0.0, 0.0, 0.0, 128.0 / 255.0]),
                Some(c),
            );
            // `W3DCommandBarGridDraw`: `drawLine` takes whole pixels (the
            // double sums truncated), and the 2D renderer's half-pixel
            // screen bias puts a line at pixel n on the pixel before.
            let at = |o: f32, size: f32, t: f64| {
                (f64::from(o) + f64::from(size) * t) as i32 as f32 - 0.5
            };
            for t in [0.33, 0.66] {
                let (ly, lx) = (at(y, rh, t), at(x, rw, t));
                frame.line([x, ly], [x + rw, ly], 1.0, c);
                frame.line([lx, y], [lx, y + rh], 1.0, c);
            }
        }
        if let Some([x, y, rw, rh]) = self.rect("CameoWindow", w, h) {
            if let Some(image) = portrait {
                frame.image(image, x, y, rw, rh, [1.0; 4]);
            }
            // `W3DGadgetPushButtonImageDrawOne`: the overlay image over
            // the whole window, after its image.
            if let Some(image) = overlay {
                frame.image(image, x, y, rw, rh, [1.0; 4]);
            }
        }
    }

    /// `populateSpecialPowerShortcut`'s windows for shortcut `i` (from 0):
    /// `ButtonParentN`, the tray behind it, with its image, and
    /// `ButtonCommandN`.
    pub fn shortcut(&self, i: usize, w: f32, h: f32) -> Option<(Rect, Option<ImageRef>, Rect)> {
        let l = self.shortcuts.as_ref()?;
        let parent = l.find(&format!("ButtonParent{}", i + 1))?;
        let button = l.find(&format!("ButtonCommand{}", i + 1))?;
        Some((
            l.rect(parent, w, h),
            l.image_of(parent),
            l.rect(button, w, h),
        ))
    }

    /// `W3DLeftHUDDraw`'s radar area: the window less a pixel each side.
    pub fn radar_area(&self, w: f32, h: f32) -> Option<Rect> {
        let [x, y, rw, rh] = self.rect("LeftHUD", w, h)?;
        Some([x + 1.0, y + 1.0, rw - 2.0, rh - 2.0])
    }
}

fn rgba(c: [u8; 4]) -> [f32; 4] {
    c.map(|v| f32::from(v) / 255.0)
}

/// `W3DGameWinDefaultDraw` without an image: the border along the edges,
/// then the fill inside it.
fn draw_default(frame: &mut HudFrame, r: Rect, fill: Option<[f32; 4]>, border: Option<[f32; 4]>) {
    let [x, y, w, h] = r;
    if let Some(c) = border {
        frame.frame(x, y, w, h, 1.0, c);
    }
    if let Some(c) = fill {
        frame.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, c);
    }
}

/// `Radar::findDrawPositions`: the map's part of the radar area, as big
/// as fits with the map's proportions, centred along the other axis.
pub fn radar_fit(area: Rect, extent: [f32; 2]) -> Rect {
    let [x, y, w, h] = area;
    let (iw, ih) = (w as i32, h as i32);
    let ratio_w = extent[0] / iw as f32;
    let ratio_h = extent[1] / ih as f32;
    // The corners are integers (`ICoord2D`).
    let (ul, lr) = if ratio_w >= ratio_h {
        let ry = extent[1] / ratio_w;
        let uy = ((ih as f32 - ry) / 2.0) as i32;
        ([0, uy], [(extent[0] / ratio_w) as i32, ih - uy])
    } else {
        let rx = extent[0] / ratio_h;
        let ux = ((iw as f32 - rx) / 2.0) as i32;
        ([ux, 0], [iw - ux, (extent[1] / ratio_h) as i32])
    };
    [
        x + ul[0] as f32,
        y + ul[1] as f32,
        (lr[0] - ul[0]) as f32,
        (lr[1] - ul[1]) as f32,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGES: [Option<char>; 4] = [Some('e'), Some('h'), Some('p'), Some('d')];

    fn look(enabled: bool, hilited: bool, selected: bool) -> Look {
        Look {
            enabled,
            hilited,
            selected,
        }
    }

    #[test]
    fn a_placed_button_draws_the_image_of_its_state() {
        assert_eq!(look(true, false, false).image(IMAGES, false), Some('e'));
        assert_eq!(look(true, true, false).image(IMAGES, false), Some('h'));
        assert_eq!(look(true, true, true).image(IMAGES, false), Some('p'));
        assert_eq!(look(true, false, true).image(IMAGES, false), Some('p'));
        assert_eq!(look(false, true, true).image(IMAGES, false), Some('d'));
        // The general's flash lights the enabled image only.
        assert_eq!(look(true, false, false).image(IMAGES, true), Some('h'));
        assert_eq!(look(true, true, true).image(IMAGES, true), Some('p'));
        // A state the scheme gave no image falls back to the enabled one.
        let bare = [Some('e'), None, None, None];
        assert_eq!(look(true, true, true).image(bare, false), Some('e'));
        assert_eq!(look(false, false, false).image(bare, false), Some('e'));
    }

    #[test]
    fn a_cameo_shows_hilited_on_hover_and_pushed_while_held() {
        assert_eq!(look(true, false, false).overlay(), None);
        assert_eq!(look(true, true, false).overlay(), Some(false));
        assert_eq!(look(true, true, true).overlay(), Some(true));
        assert_eq!(look(true, false, true).overlay(), Some(true));
        assert_eq!(look(false, true, true).overlay(), None);
    }

    #[test]
    fn the_widest_scheme_of_the_side_wins_and_parts_keep_their_layers() {
        let text = "\
ControlBarScheme America8x6
  ScreenCreationRes X:800 Y:600
  Side America
  MoneyUL X:360 Y:438
  CommandBarBorderColor R:0 G:21 B:126 A:255   ;blue
  ImagePart
    Position X:0 Y:408
    Size X:800 Y:191
    ImageName InGameUIAmericaBase
    Layer 4 ;; deep
  End
End
ControlBarScheme America6x4
  ScreenCreationRes X:640 Y:480
  Side america
End
";
        let schemes = parse(text);
        let s = pick(&schemes, "America").unwrap();
        assert_eq!(s.name, "America8x6");
        assert_eq!(
            s.parts,
            vec![(4, [0, 408], [800, 191], "InGameUIAmericaBase".into())]
        );
        assert_eq!(xy(&s.values["MoneyUL"]), [360, 438]);
        assert_eq!(
            colour(&s.values["CommandBarBorderColor"]),
            [0, 21, 126, 255]
        );
        assert!(pick(&schemes, "GLA").is_none());
    }

    #[test]
    fn the_radar_keeps_the_maps_proportions() {
        // A wide map in a square area: bars above and below.
        assert_eq!(
            radar_fit([10.0, 20.0, 200.0, 200.0], [2000.0, 1000.0]),
            [10.0, 70.0, 200.0, 100.0]
        );
        // A tall one: bars at the sides.
        assert_eq!(
            radar_fit([0.0, 0.0, 200.0, 100.0], [1000.0, 1000.0]),
            [50.0, 0.0, 100.0, 100.0]
        );
    }
}
