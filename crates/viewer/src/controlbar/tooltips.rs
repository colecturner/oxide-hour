//! The build tooltip (`ControlBarPopupDescription.wnd`): its text, its wait
//! and hide (`showBuildTooltipLayout`), the help popup's layout, and the plain
//! text tips of the chrome's buttons.

use super::*;

/// `HotKeyManager::searchHotKey`: the character after the first `&` of a
/// button's CSF text, lower-cased (`addHotKey`, `executeHotKey`).
pub fn hotkey_of(text: &str) -> Option<char> {
    let at = text.find('&')?;
    text[at + 1..]
        .chars()
        .next()
        .map(|c| c.to_ascii_lowercase())
}

/// The build tooltip (`ControlBar::populateBuildTooltipLayout`): the
/// button's name (`TextLabel`, its hotkey drawn in `HotKeyTextColor`), the
/// cost (`TOOLTIP:Cost`) when the thing or upgrade costs anything, and the
/// description (`DescriptLabel`). Retail shows no build time.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tooltip {
    /// The CSF name, `&` and all.
    pub name: String,
    pub cost: Option<String>,
    pub description: String,
}

/// `ControlBarPopupDescription.wnd`'s width (224 at 800x600).
pub(super) const TOOLTIP_WIDTH: f32 = 280.0;

/// Breaks `text` at its line ends and then between words to fit `width`.
pub(crate) fn wrap(text: &str, scale: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split_whitespace() {
            let candidate = if line.is_empty() {
                word.to_owned()
            } else {
                format!("{line} {word}")
            };
            if !line.is_empty() && HudFrame::text_width(&candidate, scale) > width {
                lines.push(std::mem::take(&mut line));
                line = word.to_owned();
            } else {
                line = candidate;
            }
        }
        lines.push(line);
    }
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    lines
}

/// The tooltip for button `index`, above the bar and clear of the
/// screen's edges.
pub fn draw_tooltip(
    frame: &mut HudFrame,
    layout: &Layout,
    index: usize,
    tip: &Tooltip,
    width: f32,
) {
    let Some(&[bx, _, _, _]) = layout.buttons.get(index) else {
        return;
    };
    let scale = 1.5;
    let line = 13.0;
    let inner = TOOLTIP_WIDTH - 10.0;
    let lines = wrap(&tip.description, scale, inner);
    let extra = usize::from(tip.cost.is_some());
    let h = 8.0 + line * (1 + extra + lines.len()) as f32 + 4.0;
    let x = bx.min(width - TOOLTIP_WIDTH - 4.0).max(4.0);
    let y = (layout.panel[1] - h - 6.0).max(4.0);
    frame.rect(x, y, TOOLTIP_WIDTH, h, [0.02, 0.03, 0.05, 0.9]);
    frame.frame(x, y, TOOLTIP_WIDTH, h, 1.0, [0.55, 0.6, 0.7, 0.9]);
    // The name, centred (`WRAP_CENTERED`), its hotkey in colour.
    let shown: String = tip.name.replacen('&', "", 1);
    let tw = HudFrame::text_width(&shown, scale);
    let nx = x + (TOOLTIP_WIDTH - tw) / 2.0;
    let mut ty = y + 5.0;
    let white = [1.0, 1.0, 1.0, 1.0];
    frame.text(nx, ty, scale, &shown, white);
    if let Some(at) = tip.name.find('&') {
        let before = &tip.name[..at];
        if let Some(c) = tip.name[at + 1..].chars().next() {
            let hx = nx + HudFrame::text_width(before, scale);
            frame.text(hx, ty, scale, &c.to_string(), HOTKEY_TEXT_COLOUR);
        }
    }
    ty += line;
    if let Some(text) = &tip.cost {
        frame.text(x + 5.0, ty, scale, text, [1.0, 0.9, 0.35, 1.0]);
        ty += line;
    }
    for l in &lines {
        frame.text(x + 5.0, ty, scale, l, [0.9, 0.92, 0.95, 1.0]);
        ty += line;
    }
}

/// A window whose tooltip is the build tooltip layout: a command button
/// by index, one of [`CHROME_TOOLTIPS`] by name, a science button of the
/// general's purchase window by rank row and slot, or a special-power
/// shortcut by index (`setControlCommand` gives each `commandButtonTooltip`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipWindow {
    Button(usize),
    Chrome(&'static str),
    Science(usize, usize),
    Shortcut(usize),
}

/// `showBuildTooltipLayout`'s wait and `ControlBar::update`'s hide.
///
/// Each frame the window under the cursor (if any) is shown its tooltip
/// (`commandButtonTooltip`), then the bar updates. A new window only
/// starts the wait (`prevWindow`, `beginWaitTime`); a later frame over it
/// shows the layout once `beginWaitTime + TOOLTIPDELAY < timeGetTime()`,
/// the sum unsigned, so the default delay of -1 passes at once. Moving to
/// another window while the layout shows only hides it, and its own wait
/// starts the frame after. A frame with no tooltip window under the
/// cursor leaves `m_showBuildToolTipLayout` false, so the update hides the
/// layout (`deleteBuildTooltipLayout`, `prevWindow` cleared). The slide-in
/// (`useAnimation`) is off in retail, so the layout appears whole.
///
/// A push button in a replay passes its wait but returns before the
/// layout shows (`isInReplayGame`). Its `prevWindow` stays, though, and
/// the update's `repopulateBuildTooltipLayout` (when the UI is dirty)
/// fills and shows the layout for a push button `prevWindow` with no such
/// test, so a replay shows a hovered button's tooltip once the bar
/// re-evaluates (retail's Communicator popup over its diplomacy screen).
#[derive(Debug, Clone, Default)]
pub struct TooltipWait {
    pub(super) prev: Option<TipWindow>,
    pub(super) begin: u32,
    pub(super) initialized: bool,
    pub(super) shown: bool,
    pub(super) show_flag: bool,
    /// Whether `prev` is a `GWS_PUSH_BUTTON`.
    pub(super) prev_push: bool,
}

/// Whether a bar window of [`CHROME_TOOLTIPS`] is a `PUSHBUTTON` in
/// ControlBar.wnd (the money's a static text, the power bar and rank a
/// user window).
pub fn is_push_button(window: TipWindow) -> bool {
    match window {
        TipWindow::Button(_) | TipWindow::Science(..) | TipWindow::Shortcut(_) => true,
        TipWindow::Chrome(name) => !matches!(name, "MoneyDisplay" | "PowerWindow" | "GeneralsExp"),
    }
}

impl TooltipWait {
    /// One frame with `under` (the window, its `TOOLTIPDELAY` and whether
    /// it is a push button) under the cursor at `now` milliseconds, in a
    /// replay or not, with the UI dirty or not; whether the layout shows
    /// after it.
    pub fn frame(
        &mut self,
        under: Option<(TipWindow, i32, bool)>,
        replay: bool,
        dirty: bool,
        now: u32,
    ) -> bool {
        if let Some((window, delay, push)) = under {
            self.show(window, delay, push && replay, now);
        }
        if self.shown {
            if !self.show_flag {
                self.shown = false;
                self.prev = None;
            }
            self.show_flag = false;
        }
        // `repopulateBuildTooltipLayout`: only a push button's.
        if dirty && self.prev_push {
            self.shown = true;
        }
        self.shown
    }

    pub(super) fn show(&mut self, window: TipWindow, delay: i32, refused: bool, now: u32) {
        let mut passed = false;
        if self.prev == Some(window) {
            self.show_flag = true;
            // `beginWaitTime + getTooltipDelay() < timeGetTime()`, unsigned.
            if !self.initialized && self.begin.wrapping_add(delay as u32) < now {
                passed = true;
            }
            if !passed {
                return;
            }
        } else if self.shown {
            self.shown = false;
            self.prev = None;
            return;
        }
        if !passed {
            self.prev = Some(window);
            self.prev_push = is_push_button(window);
            self.begin = now;
            self.initialized = false;
            return;
        }
        self.initialized = true;
        if !refused {
            self.shown = true;
        }
    }
}

/// The windows `ControlBar::init` gives `commandButtonTooltip`, each with
/// the `CommandButton` `setControlCommand` gives it, or `None` for a
/// generic window `populateBuildTooltipLayout` names by hand.
pub const CHROME_TOOLTIPS: [(&str, Option<&str>); 9] = [
    ("PopupCommunicator", Some("NonCommand_Communicator")),
    ("ButtonOptions", Some("NonCommand_Options")),
    ("ButtonIdleWorker", Some("NonCommand_IdleWorker")),
    ("ButtonPlaceBeacon", Some("NonCommand_Beacon")),
    ("ButtonGeneral", Some("NonCommand_GeneralsExperience")),
    ("ButtonLarge", Some("NonCommand_UpDown")),
    ("PowerWindow", None),
    ("MoneyDisplay", None),
    ("GeneralsExp", None),
];

/// The build tooltip layout, `ControlBarPopupDescription.wnd`, drawn as
/// `populateBuildTooltipLayout` fills it and `W3DCommandBarHelpPopupDraw`
/// draws its parent.
#[derive(Debug, Clone)]
pub struct HelpPopup {
    pub layout: crate::wnd::Layout,
    /// `Helpbox-top`, `Helpbox-middle` and `Helpbox-bottom`, with their
    /// sizes.
    pub images: [Option<(ImageRef, [f32; 2])>; 3],
    /// Each [`CHROME_TOOLTIPS`] window's `TextLabel` and `DescriptLabel`:
    /// its command button's, else the fixed `CONTROLBAR:` ones.
    pub labels: Vec<(&'static str, Vec<u8>, Vec<u8>)>,
}

/// The parent's least height, in screen pixels.
pub(super) const HELP_POPUP_MIN_HEIGHT: f32 = 102.0;

/// `populateBuildTooltipLayout`'s `diffSize`: the description's wrapped
/// text height less its window's, raised so the parent (`parent` high) is
/// at least [`HELP_POPUP_MIN_HEIGHT`].
pub(super) fn help_popup_growth(parent: f32, description: f32, text: f32) -> f32 {
    let diff = text - description;
    if parent + diff < HELP_POPUP_MIN_HEIGHT {
        HELP_POPUP_MIN_HEIGHT - parent
    } else {
        diff
    }
}

impl HelpPopup {
    /// Fills [`HelpPopup::labels`] from the command buttons.
    pub fn resolve(&mut self, commands: &iron_dunes_data::command::CommandButtons) {
        self.labels = CHROME_TOOLTIPS
            .iter()
            .filter_map(|&(window, button)| {
                let (name, description) = match button {
                    Some(b) => {
                        let b = &commands.buttons[commands.find_button(b.as_bytes())?];
                        (b.text_label.clone(), b.description_label.clone())
                    }
                    None => {
                        let key = match window {
                            "PowerWindow" => "Power",
                            "MoneyDisplay" => "Money",
                            _ => "GeneralsExp",
                        };
                        (
                            format!("CONTROLBAR:{key}").into_bytes(),
                            format!("CONTROLBAR:{key}Description").into_bytes(),
                        )
                    }
                };
                Some((window, name, description))
            })
            .collect();
    }

    /// The labels of chrome window `window`, if it has a tooltip.
    pub fn labels_of(&self, window: &str) -> Option<(&[u8], &[u8])> {
        self.labels
            .iter()
            .find(|(w, _, _)| *w == window)
            .map(|(_, n, d)| (n.as_slice(), d.as_slice()))
    }

    /// `populateBuildTooltipLayout` and the draw: the name in
    /// `StaticTextName`, the cost in `StaticTextCost` (hidden without one),
    /// the description in `StaticTextDescription`; the description window
    /// grows by its wrapped text's height less its own, the parent by the
    /// same but to at least 102 pixels, and the parent moves up by it, so
    /// the popup's bottom stays put; `dy` is the bar's offset from its
    /// default place (`BackgroundMarker`'s).
    pub fn draw(&self, frame: &mut HudFrame, tip: &Tooltip, width: f32, height: f32, dy: f32) {
        let mut layout = self.layout.clone();
        let find = |n: &str| layout.find(n);
        let (Some(parent), Some(name), Some(cost), Some(desc)) = (
            find("Parent"),
            find("StaticTextName"),
            find("StaticTextCost"),
            find("StaticTextDescription"),
        ) else {
            return;
        };
        // `StaticTextName` is `HOTKEY_TEXT`: the layout draws the `&`'s
        // character in the hotkey colour.
        let cost_text = tip.cost.clone();
        layout.state[name].text = Some(tip.name.clone());
        layout.state[cost].hidden = Some(cost_text.is_none());
        layout.state[cost].text = cost_text;
        layout.state[desc].text = Some(tip.description.clone());
        let d = layout.rect(desc, width, height);
        let p = layout.rect(parent, width, height);
        let lines = if tip.description.is_empty() {
            0
        } else {
            wrap(
                &tip.description,
                layout.text_scale(desc, width),
                d[2] - 14.0,
            )
            .len()
        };
        let text_height = (layout.font_height(desc, width) as usize * lines) as f32;
        let diff = help_popup_growth(p[3], d[3], text_height);
        layout.state[desc].screen_size = Some([d[2] as i32, (d[3] + diff) as i32]);
        layout.windows[parent].see_thru = true;
        let mark = frame.mark();
        self.draw_parent(frame, [p[0], p[1], p[2], p[3] + diff]);
        layout.draw(frame, width, height, [-1.0, -1.0]);
        frame.shift_since(mark, dy - diff);
    }

    /// `W3DCommandBarHelpPopupDraw`: `Helpbox-middle` repeated down from
    /// under `Helpbox-top`, the last piece cut at `Helpbox-bottom`, then
    /// the bottom and the top; with no room between them, the bottom at
    /// the foot and the top on it.
    pub(super) fn draw_parent(&self, frame: &mut HudFrame, [x, y, w, h]: [f32; 4]) {
        let [Some((top, ts)), Some((middle, ms)), Some((bottom, bs))] = &self.images else {
            return;
        };
        let white = [1.0; 4];
        let centre = h - ts[1] - bs[1];
        if centre <= 0.0 {
            frame.image(bottom, x, y + h - bs[1], w, bs[1], white);
            frame.image(top, x, y + h - bs[1] - ts[1], w, ts[1], white);
            return;
        }
        let pieces = (centre / ms[1]).floor() as i32;
        let mut at = y + ts[1];
        for _ in 0..pieces {
            frame.image(middle, x, at, w, ms[1], white);
            at += ms[1];
        }
        let rest = y + h - bs[1] - at;
        if rest > 0.0 {
            let mut cut = *middle;
            cut.hi[1] = cut.lo[1] + (cut.hi[1] - cut.lo[1]) * rest / ms[1];
            frame.image(&cut, x, at, w, rest, white);
        }
        frame.image(bottom, x, y + h - bs[1], w, bs[1], white);
        frame.image(top, x, y, w, ts[1], white);
    }
}

/// A plain popup at `at` (kept on screen): the name centred, then the
/// description's lines.
pub fn draw_text_tip(
    frame: &mut HudFrame,
    at: [f32; 2],
    name: &str,
    description: &str,
    width: f32,
) {
    let scale = 1.5;
    let line = 13.0;
    let inner = TOOLTIP_WIDTH - 10.0;
    let lines: Vec<String> = description
        .lines()
        .flat_map(|l| wrap(l.trim(), scale, inner))
        .collect();
    let h = 8.0 + line * (1 + lines.len()) as f32 + 4.0;
    let x = at[0].min(width - TOOLTIP_WIDTH - 4.0).max(4.0);
    let y = at[1];
    frame.rect(x, y, TOOLTIP_WIDTH, h, [0.02, 0.03, 0.05, 0.9]);
    frame.frame(x, y, TOOLTIP_WIDTH, h, 1.0, [0.55, 0.6, 0.7, 0.9]);
    let tw = HudFrame::text_width(name, scale);
    let mut ty = y + 5.0;
    frame.text(x + (TOOLTIP_WIDTH - tw) / 2.0, ty, scale, name, [1.0; 4]);
    ty += line;
    for l in &lines {
        frame.text(x + 5.0, ty, scale, l, [0.9, 0.92, 0.95, 1.0]);
        ty += line;
    }
}
