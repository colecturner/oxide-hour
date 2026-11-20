//! Mouse and keyboard in a game (`CommandXlat`, `MetaEventTranslator`,
//! `HotKeyTranslator`): clicks on the world, the radar, the command bar and
//! the chrome; context commands; building placement; and the keys.
//! Orders go to the logic as `GameMessage`s through [`App::send`].

use super::*;

/// F1..F8 as a view slot, 0..8.
pub(super) fn function_key(code: KeyCode) -> Option<usize> {
    use KeyCode::*;
    [F1, F2, F3, F4, F5, F6, F7, F8]
        .iter()
        .position(|f| *f == code)
}

/// The team a top-row digit key names, 0..9.
pub(super) fn digit_key(code: KeyCode) -> Option<usize> {
    use KeyCode::*;
    // `KEY_0`..`KEY_9`; the keypad's are the camera's (`KEY_KP4`...).
    let digits = [
        Digit0, Digit1, Digit2, Digit3, Digit4, Digit5, Digit6, Digit7, Digit8, Digit9,
    ];
    digits.iter().position(|d| *d == code)
}

/// A push button of the HUD that can be held down.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum HudPush {
    /// `ButtonCommandNN`, which acts as it goes down (`ON_MOUSE_DOWN`).
    Command(usize),
    /// A small button of `ControlBar.wnd`'s by name.
    Chrome(&'static str),
    /// `ButtonGeneral`, a shortcut, or a button of the general's
    /// purchase window.
    Generals(generals::Hit),
    /// An observer's player button or its cancel (`ON_MOUSE_DOWN`).
    Observer(observer::Hit),
}

impl HudPush {
    /// Whether it acts as it comes up: `ControlBar.wnd` gives the command
    /// buttons, the idle worker's and the beacon's `ON_MOUSE_DOWN`.
    pub(super) fn clicks_on_release(self) -> bool {
        match self {
            HudPush::Command(_) => false,
            HudPush::Chrome(name) => !matches!(name, "ButtonIdleWorker" | "ButtonPlaceBeacon"),
            // The shortcuts are `ON_MOUSE_DOWN`; the general's button and
            // the purchase window's are not.
            HudPush::Generals(hit) => !matches!(hit, generals::Hit::Shortcut(_)),
            HudPush::Observer(_) => false,
        }
    }
}

impl App {
    pub(super) fn send(&self, message: GameMessage) {
        lock(&self.shared.orders).push(message);
    }

    pub(super) fn message(&self, kind: i32) -> Option<GameMessage> {
        let human = (*lock(&self.shared.human))?;
        Some(GameMessage::new(kind, human as i32))
    }

    pub(super) fn bar(&self) -> Option<&Bar> {
        self.latest.as_ref()?.bar.as_ref()
    }

    /// What the bar has under `px`.
    /// The control bar's small button under `px` (`ControlBar.wnd`'s
    /// `ButtonOptions`, `PopupCommunicator`, `ButtonPlaceBeacon` and
    /// `ButtonIdleWorker`), while the bar shows.
    pub(super) fn chrome_button(&self, px: [f32; 2]) -> Option<&'static str> {
        let latest = self.latest.as_ref()?;
        if self.script_ui.control_bar_hidden() {
            return None;
        }
        let chrome = latest.chrome.as_ref()?;
        let (w, h) = self.renderer.as_ref()?.size();
        [
            "ButtonOptions",
            "PopupCommunicator",
            "ButtonPlaceBeacon",
            "ButtonIdleWorker",
            "ButtonLarge",
        ]
        .into_iter()
        .find(|name| {
            chrome.rect(name, w as f32, h as f32).is_some_and(|r| {
                px[0] >= r[0] && px[0] < r[0] + r[2] && px[1] >= r[1] && px[1] < r[1] + r[3]
            })
        })
    }

    pub(super) fn hud_hit(&self, px: [f32; 2]) -> Option<Hit> {
        self.bar()?;
        controlbar::hit(&self.layout, px)
    }

    pub(super) fn left_click(&mut self, px: [f32; 2]) {
        if self.gui_command.is_some() || self.attack_armed {
            self.summon_clicks.reset();
        }
        if self.gui_command.is_some() {
            // The target of the button's mode; the logic's answer ends the
            // mode when the command went.
            if let Some(click) = self.world_click(px) {
                lock(&self.shared.clicks).push(click);
            }
            return;
        }
        if self.attack_armed {
            self.attack_armed = false;
            if let (Some(p), Some(mut m)) = (self.ground(px), self.message(MSG_DO_ATTACKMOVETO)) {
                m.append_location_argument(p);
                self.send(m);
                self.order_voice(Voice::Move);
            }
            return;
        }
        // `MSG_MOUSE_LEFT_DOUBLE_CLICK`: a mass-selectable unit of the
        // human's picks every one like it on screen.
        let picked = self.pick_selectable(px).map(|o| {
            let mass = o.own && o.is_selectable && !o.structure;
            let candidate = select_rules::Candidate {
                id: o.id,
                relation: o.relation,
                structure: o.structure,
            };
            (
                mass.then_some((o.id, o.template)),
                o.is_selectable.then_some(candidate),
            )
        });
        let double_pick = picked.and_then(|p| p.0);
        let t = self.started.elapsed().as_secs_f64();
        // Not in retail: thirty quick clicks on one spot of bare ground
        // summon the secret unit there, in a game that offers it; the
        // last click does nothing else.
        if picked.is_some() || !*lock(&self.shared.kaiju_armed) {
            self.summon_clicks.reset();
        } else if let Some(at) = self.ground(px) {
            if let Some(spot) = self.summon_clicks.ground_click(t, at) {
                if let Some(human) = *lock(&self.shared.human) {
                    self.send(iron_dunes_tools::kaiju::summon_message(human, spot));
                    return;
                }
            }
        }
        let double = self
            .double_click
            .click(t, px, double_pick.map(|(id, _)| id));
        if let (Some((_, template)), true) = (double_pick, double) {
            let ids = self.on_screen(|o| o.template == template);
            self.select(&ids, !self.shift);
            self.voice(&ids, Voice::Select);
            return;
        }
        // `MSG_MOUSE_LEFT_CLICK` on a point: `addDrawableToList` takes
        // the picked drawable when it is selectable.
        let candidates: Vec<select_rules::Candidate> =
            picked.and_then(|p| p.1).into_iter().collect();
        self.apply_selection(&candidates, true);
    }

    /// The world point under a radar pixel, on the ground.
    /// `InGameUI::handleRadiusCursor`'s position for the pending command:
    /// the radar's world point when the radar is on and the mouse over it,
    /// else the terrain under the mouse.
    pub(super) fn radius_aim(&self) -> Option<(Pending, [f32; 2])> {
        let (pending, _) = self.gui_command.as_ref()?;
        let latest = self.latest.as_ref()?;
        let radar_on = self.script_ui.radar_shown(latest.has_radar) || latest.radar_forced;
        let p = radar_on
            .then(|| self.radar_point(self.cursor))
            .flatten()
            .or_else(|| self.ground(self.cursor))?;
        Some((*pending, [p[0], p[1]]))
    }

    pub(super) fn radar_point(&self, px: [f32; 2]) -> Option<Vec3> {
        let panel = self.radar_panel?;
        radar::inside(&panel, px).then(|| {
            let [x, y] = radar::to_world(&panel, self.extent, px);
            [x, y, self.grid.at(x, y)]
        })
    }

    /// A left click on the radar. Play orders with the right button, which
    /// is retail's alternate mouse (`m_useAlternateMouse`): `LeftHUDInput`
    /// then always looks at the point on a left click.
    pub(super) fn radar_left(&mut self, p: Vec3) {
        self.radar_look_at(p);
    }

    /// A right click on the radar (`LeftHUDInput`, alternate mouse): with
    /// nothing selected the view looks there; otherwise the logic thread
    /// evaluates the command (a targeted special power, an attack move or
    /// a plain move).
    pub(super) fn radar_right(&mut self, p: Vec3) {
        if self.gui_command.is_none() && self.latest.as_ref().is_none_or(|l| l.selected.is_empty())
        {
            self.radar_look_at(p);
            return;
        }
        let attack_move = std::mem::take(&mut self.attack_armed);
        lock(&self.shared.clicks).push(Click {
            target: None,
            pos: p,
            waypoint: false,
            force_attack: false,
            force_move: false,
            attack_move,
            command: self.gui_command.as_ref().map(|(p, _)| *p),
            radar: true,
        });
    }

    /// A world click at `px` as `CommandTranslator` sees it: the picked
    /// object, the ground under the mouse, the modifiers and the target
    /// mode. The logic thread evaluates it (`evaluateContextCommand`).
    pub(super) fn world_click(&self, px: [f32; 2]) -> Option<Click> {
        let pos = self.ground(px)?;
        Some(Click {
            target: self.pick_target(px).map(|o| o.id),
            pos,
            waypoint: self.alt,
            force_attack: self.ctrl,
            attack_move: false,
            force_move: false,
            command: self.gui_command.as_ref().map(|(p, _)| *p),
            radar: false,
        })
    }

    /// A right click in the world: the context command (a right click in a
    /// target mode leaves it instead).
    pub(super) fn right_click(&mut self, px: [f32; 2]) {
        self.attack_armed = false;
        if self.gui_command.take().is_some() {
            return;
        }
        if self.latest.as_ref().is_none_or(|l| l.selected.is_empty()) {
            return;
        }
        if let Some(click) = self.world_click(px) {
            lock(&self.shared.clicks).push(click);
        }
    }

    /// The events of the clicks the logic evaluated: the unit response,
    /// and the end of a target mode.
    pub(super) fn context_events(&mut self, events: Vec<context::Event>) {
        for event in events {
            if !event.kinds.is_empty() {
                if let Some(voice) = event.hint.voice() {
                    self.order_voice(voice);
                }
            }
            if event.command_done
                && self.gui_command.as_ref().map(|(p, _)| *p) == event.click.command
            {
                self.gui_command = None;
                self.gui_cursors = None;
            }
            self.context_log.push(event);
        }
    }

    /// `HotKeyManager::executeHotKey`: the first bar button whose name
    /// marks the key, when it is enabled.
    pub(super) fn hotkey(&mut self, key: &str) {
        let mut chars = key.chars();
        let (Some(key), None) = (chars.next(), chars.next()) else {
            return;
        };
        let key = key.to_ascii_lowercase();
        let Some(bar) = self.bar() else {
            return;
        };
        let index = bar.buttons.iter().position(|b| {
            self.csf(&b.text_label)
                .as_deref()
                .and_then(controlbar::hotkey_of)
                == Some(key)
        });
        if let Some(index) = index {
            // Its click, or the disabled one.
            let enabled = bar.buttons[index].enabled;
            self.ui_sound(if enabled {
                "GUIClick"
            } else {
                "GUIClickDisabled"
            });
            self.press_button(index);
        }
    }

    pub(super) fn stop(&self) {
        if let Some(m) = self.message(MSG_DO_STOP) {
            self.send(m);
        }
    }

    /// A command bar button pressed, as `ControlBar::processCommandUI`
    /// turns it into a message (or the placement mode).
    pub(super) fn press_button(&mut self, index: usize) {
        let Some(bar) = self.bar().cloned() else {
            return;
        };
        let Some(button) = bar.buttons.get(index) else {
            return;
        };
        if !button.enabled {
            return;
        }
        // `BuildAssistant::canMakeUnit`, as far as the window sees: the
        // queue's room, then the money.
        let money = self.latest.as_ref().map_or(0, |l| l.money);
        let short = button.cost > 0 && button.cost as u32 > money;
        match button.action {
            Action::Build { .. } if bar.queue.len() >= controlbar::MAX_BUILD_QUEUE => {
                self.say("GUI:ProductionQueueFull", &[]);
                return;
            }
            Action::Construct { .. } | Action::Build { .. } if short => {
                self.say("GUI:NotEnoughMoneyToBuild", &[]);
                return;
            }
            Action::Upgrade { .. } if short => {
                self.say("GUI:NotEnoughMoneyToUpgrade", &[]);
                return;
            }
            _ => {}
        }
        match button.action {
            Action::Construct { plan, template_id } => {
                self.placement = Some(Placement::new(
                    plan,
                    template_id,
                    bar.object,
                    button.view_angle,
                ));
                self.mouse_moved();
            }
            Action::Build { template_id, .. } => {
                // `pu->requestUniqueUnitID()`: the client's next id.
                let next = self.production_ids.entry(bar.object).or_insert(0);
                let id = (*next).max(bar.next_production_id);
                *next = id.wrapping_add(1);
                if let Some(mut m) = self.message(MSG_QUEUE_UNIT_CREATE) {
                    m.append_integer_argument(i32::from(template_id));
                    m.append_integer_argument(id as i32);
                    self.send(m);
                }
            }
            Action::Upgrade { key } => {
                if let Some(mut m) = self.message(MSG_QUEUE_UPGRADE) {
                    m.append_object_id_argument(bar.object);
                    m.append_integer_argument(key as i32);
                    self.send(m);
                }
            }
            Action::Sell => {
                if let Some(m) = self.message(MSG_SELL) {
                    self.send(m);
                }
            }
            Action::CancelConstruct => {
                if let Some(m) = self.message(MSG_DOZER_CANCEL_CONSTRUCT) {
                    self.send(m);
                }
            }
            Action::Stop => self.stop(),
            Action::Target { button: b } => {
                // `setGUICommand`: the next left click is the target.
                self.attack_armed = false;
                self.gui_cursors = Some(button.cursors.clone());
                self.gui_command = Some((
                    Pending {
                        button: b,
                        source: bar.object,
                    },
                    button.label.clone(),
                ));
            }
            Action::AttackMove => self.attack_armed = true,
            Action::Other => {}
            Action::SpecialPower { .. }
            | Action::Evacuate
            | Action::Exit { .. }
            | Action::HackInternet
            | Action::ToggleOvercharge
            | Action::SwitchWeapon { .. }
            | Action::FireWeapon { .. } => {
                let Some(human) = *lock(&self.shared.human) else {
                    return;
                };
                if let Some(m) = controlbar::button_message(&button.action, bar.object, human) {
                    self.send(m);
                }
            }
        }
    }

    /// A right click on a queued item: `MSG_CANCEL_UNIT_CREATE` or
    /// `MSG_CANCEL_UPGRADE`.
    pub(super) fn cancel_queued(&mut self, index: usize) {
        let Some(item) = self.bar().and_then(|b| b.queue.get(index)).cloned() else {
            return;
        };
        let message = match item.upgrade_key {
            Some(key) => self.message(MSG_CANCEL_UPGRADE).map(|mut m| {
                m.append_integer_argument(key as i32);
                m
            }),
            None => self.message(MSG_CANCEL_UNIT_CREATE).map(|mut m| {
                m.append_integer_argument(item.production_id as i32);
                m
            }),
        };
        if let Some(m) = message {
            self.send(m);
        }
    }

    /// The placement follows the mouse; anchored, the mouse turns it.
    pub(super) fn mouse_moved(&mut self) {
        let cursor = self.cursor;
        // `GWM_MOUSE_LEAVING`: a held button the mouse left comes up.
        if self.hud_pushed.is_some() && self.hud_push_at(cursor) != self.hud_pushed {
            self.hud_pushed = None;
        }
        // The cursor's hint, evaluated by the logic thread.
        let hover = (self.placement.is_none()
            && self.hud_hit(cursor).is_none()
            && self.generals.hit(cursor).is_none()
            && self.radar_point(cursor).is_none())
        .then(|| self.world_click(cursor))
        .flatten();
        *lock(&self.shared.hover) = hover;
        let ground = self.ground(cursor);
        let Some(placement) = &mut self.placement else {
            return;
        };
        match placement.anchor {
            None => placement.at = ground,
            Some(anchor) => {
                if let Some(g) = ground {
                    if flat(g, anchor) > 8.0 {
                        placement.angle = (g[1] - anchor[1]).atan2(g[0] - anchor[0]);
                    }
                }
            }
        }
    }

    /// The placement's latest answer, if it is for the current site.
    pub(super) fn placement_answer(&self) -> Option<&Answer> {
        let query = self.placement.as_ref()?.query()?;
        self.latest
            .as_ref()?
            .placement
            .as_ref()
            .filter(|a| a.query == query)
    }

    /// `PlaceEventTranslator`'s release: a legal site sends
    /// `MSG_DOZER_CONSTRUCT(templateID, location, angle)` and leaves
    /// placement; an illegal one unhooks the anchor to try again.
    pub(super) fn place(&mut self) {
        let Some(placement) = self.placement.clone() else {
            return;
        };
        let Some(query) = placement.query() else {
            return;
        };
        let legal = self.placement_answer().is_some_and(|a| a.legal);
        // `canMakeUnit` again: the money may have gone meanwhile.
        let affordable = self.bar().is_some_and(|b| {
            b.object == placement.builder
                && b.buttons.iter().any(|button| {
                    button.enabled
                        && button.action
                            == Action::Construct {
                                plan: placement.plan,
                                template_id: placement.template_id,
                            }
                })
        });
        if !(legal && affordable) {
            if !legal {
                // `displayCantBuildMessage`; the port's legality check
                // gives no reason, so the generic one.
                self.say("GUI:CantBuildThere", &[]);
            }
            if let Some(p) = &mut self.placement {
                p.anchor = None;
            }
            self.mouse_moved();
            return;
        }
        if let Some(mut m) = self.message(MSG_DOZER_CONSTRUCT) {
            m.append_integer_argument(i32::from(placement.template_id));
            m.append_location_argument(query.pos);
            m.append_real_argument(query.angle);
            self.send(m);
        }
        self.placement = None;
    }

    /// A press on the general's window or shortcut bar.
    pub(super) fn press_generals(&mut self, hit: generals::Hit) {
        let Some(human) = *lock(&self.shared.human) else {
            return;
        };
        let g = self.latest.as_ref().and_then(|l| l.generals.as_ref());
        match self.generals.press(g, hit, human) {
            generals::Press::Nothing => {}
            generals::Press::Send(m) => self.send(m),
            generals::Press::Target(pending, label) => {
                self.attack_armed = false;
                self.placement = None;
                self.gui_command = Some((pending, label));
            }
        }
    }

    pub(super) fn left_down(&mut self) {
        let px = self.cursor;
        if self.ended.is_some() {
            return;
        }
        if let Some(hit) = self.generals.hit(px) {
            // The shortcut buttons' alt sound (`GUIGenShortcutClick`);
            // the general's window's are plain buttons.
            match hit {
                generals::Hit::Shortcut(_) => self.ui_sound("GUIGenShortcutClick"),
                generals::Hit::Window => {}
                _ => self.ui_sound("GUIClick"),
            }
            // A button goes down; `ButtonGeneral` and the purchase
            // window's act as they come up.
            if hit != generals::Hit::Window {
                let push = HudPush::Generals(hit);
                self.hud_pushed = Some(push);
                if push.clicks_on_release() {
                    return;
                }
            }
            self.press_generals(hit);
            return;
        }
        if let Some(view) = self.latest.as_ref().and_then(|l| l.observer.as_ref()) {
            if let Some(hit) = self.observer.hit(px) {
                // `ControlBarObserverSystem`'s `GBM_SELECTED`, as the
                // button goes down.
                self.hud_pushed = Some(HudPush::Observer(hit));
                self.observer.press(hit, view);
                *lock(&self.shared.observed) = self.observer.observed();
                self.ui_sound("GUIClick");
                return;
            }
        }
        if let Some(hit) = self.diplomacy.hit(px) {
            // `DiplomacySystem`'s `ButtonHide`: `HideDiplomacy`.
            if hit == diplomacy::Hit::Hide {
                self.ui_sound("GUIClick");
                self.diplomacy.hide();
            }
            return;
        }
        if let Some(name) = self.chrome_button(px) {
            // `GWM_LEFT_DOWN`: the button goes down with its click; the
            // `ON_MOUSE_DOWN` ones act now, the others as they come up.
            self.ui_sound("GUIClick");
            let push = HudPush::Chrome(name);
            self.hud_pushed = Some(push);
            if !push.clicks_on_release() {
                self.chrome_action(name);
            }
            return;
        }
        if self.placement.is_none() {
            if let Some(p) = self.radar_point(px) {
                // Without a radar the window eats the click (`LeftHUDInput`).
                if self.has_radar() {
                    self.radar_left(p);
                }
                return;
            }
        }
        if let Some(hit) = self.hud_hit(px) {
            if let Hit::Button(i) = hit {
                // `GWM_LEFT_DOWN`'s click, the bar's alt sound
                // (`GUICommandBarClick`), or `winPointInChild`'s disabled
                // click.
                let enabled = self.bar().and_then(|b| b.buttons.get(i)).map(|b| b.enabled);
                match enabled {
                    Some(true) => self.ui_sound("GUICommandBarClick"),
                    Some(false) => self.ui_sound("GUIClickDisabled"),
                    None => {}
                }
                // Held down (shown pushed) until the mouse comes up or
                // leaves it; a disabled window takes no input.
                if enabled == Some(true) {
                    self.hud_pushed = Some(HudPush::Command(i));
                }
                self.press_button(i);
            }
            return;
        }
        if let Some(p) = &mut self.placement {
            p.anchor = p.at;
            return;
        }
        self.drag = Some(px);
    }

    /// `ControlBarSystem`'s `GBM_SELECTED` for the bar's small buttons:
    /// the options one `ToggleQuitMenu`s.
    pub(super) fn chrome_action(&mut self, name: &str) {
        if name == "ButtonOptions" && self.in_game() {
            let event = self.menus.toggle_quit_menu();
            self.handle_menu_event(event);
        }
        // `ToggleDiplomacy`; `ShowDiplomacy` waits out the quit menu.
        if name == "PopupCommunicator" && self.in_game() && !self.menus.is_open() {
            self.diplomacy.toggle();
        }
        // `ControlBarSystem`'s `buttonLargeID`.
        if name == "ButtonLarge" {
            self.toggle_bar_stage();
        }
        if name == "ButtonIdleWorker" && self.in_game() {
            let event = self.menus.hide_quit_menu();
            self.handle_menu_event(event);
            self.select_next_idle_worker();
        }
    }

    /// The HUD push button under `px`.
    pub(super) fn hud_push_at(&self, px: [f32; 2]) -> Option<HudPush> {
        if let Some(hit) = self.generals.hit(px) {
            return (hit != generals::Hit::Window).then_some(HudPush::Generals(hit));
        }
        if self.latest.as_ref().is_some_and(|l| l.observer.is_some()) {
            if let Some(hit) = self.observer.hit(px) {
                return Some(HudPush::Observer(hit));
            }
        }
        if let Some(name) = self.chrome_button(px) {
            return Some(HudPush::Chrome(name));
        }
        match self.hud_hit(px) {
            Some(Hit::Button(i)) => Some(HudPush::Command(i)),
            _ => None,
        }
    }

    pub(super) fn left_up(&mut self) {
        // `GWM_LEFT_UP`: the held button comes up, and one that acts as it
        // comes up does when the mouse is still on it.
        if let Some(push) = self.hud_pushed.take() {
            self.summon_clicks.reset();
            if push.clicks_on_release() && self.hud_push_at(self.cursor) == Some(push) {
                match push {
                    HudPush::Chrome(name) => self.chrome_action(name),
                    HudPush::Generals(hit) => self.press_generals(hit),
                    HudPush::Command(_) | HudPush::Observer(_) => {}
                }
            }
            return;
        }
        if self.placement.as_ref().is_some_and(|p| p.anchor.is_some()) {
            self.summon_clicks.reset();
            self.place();
            return;
        }
        if let Some(start) = self.drag.take() {
            let end = self.cursor;
            if (start[0] - end[0]).abs() + (start[1] - end[1]).abs() <= 6.0 {
                self.left_click(end);
            } else {
                self.summon_clicks.reset();
                self.box_select(start, end);
            }
        }
    }

    pub(super) fn right_down(&mut self) {
        self.summon_clicks.reset();
        if self.placement.take().is_some() || self.ended.is_some() {
            return;
        }
        let px = self.cursor;
        if self.generals.hit(px).is_some() {
            return;
        }
        if let Some(p) = self.radar_point(px) {
            if self.has_radar() {
                self.radar_right(p);
            }
            return;
        }
        match self.hud_hit(px) {
            Some(Hit::Queue(i)) => {
                // The queue's buttons have no alt sound: `GUIClick`.
                self.ui_sound("GUIClick");
                self.cancel_queued(i);
            }
            Some(_) => {}
            None => self.right_click(px),
        }
    }

    pub(super) fn key_name(key: &Key) -> Option<String> {
        Some(match key {
            Key::Named(NamedKey::ArrowLeft) => "left".into(),
            Key::Named(NamedKey::ArrowRight) => "right".into(),
            Key::Named(NamedKey::ArrowUp) => "up".into(),
            Key::Named(NamedKey::ArrowDown) => "down".into(),
            Key::Character(c) => c.to_lowercase(),
            _ => return None,
        })
    }

    pub(super) fn key_pressed(
        &mut self,
        key: &Key,
        code: Option<KeyCode>,
        event_loop: &ActiveEventLoop,
    ) {
        let (ctrl, plain) = (
            self.ctrl && !self.shift && !self.alt,
            !(self.ctrl || self.shift || self.alt),
        );
        // Not in retail: a LAN game's network panel (F11, which
        // `CommandMap.ini` leaves unbound).
        if code == Some(crate::setup::lan_shell::lan_overlay::TOGGLE_KEY) && plain {
            crate::setup::lan_shell::lan_overlay::toggle();
            return;
        }
        if self.ended.is_none() {
            // `CommandMap.ini`'s keys (`MetaEventTranslator`), on the way
            // down.
            if let Some(slot) = code.and_then(function_key) {
                if ctrl {
                    self.save_view(slot);
                } else if plain {
                    self.view_view(slot);
                }
                return;
            }
            if code == Some(KeyCode::Numpad5) && plain {
                self.reset_camera();
                return;
            }
            let named = match key {
                Key::Named(NamedKey::ArrowRight) if ctrl => Some(input::Cycle::NextUnit),
                Key::Named(NamedKey::ArrowLeft) if ctrl => Some(input::Cycle::PrevUnit),
                Key::Named(NamedKey::ArrowUp) if ctrl => Some(input::Cycle::NextWorker),
                Key::Named(NamedKey::ArrowDown) if ctrl => Some(input::Cycle::PrevWorker),
                _ => None,
            };
            if let Some(kind) = named {
                self.cycle_selection(kind);
                return;
            }
            // `VIEW_LAST_RADAR_EVENT`: `TheRadar->getLastEventLoc`, radar
            // or not.
            if matches!(key, Key::Named(NamedKey::Space)) && plain {
                if let Some([x, y]) = self.latest.as_ref().and_then(|l| l.last_radar_event) {
                    self.radar_look_at([x, y, 0.0]);
                }
                return;
            }
            if let Key::Character(c) = key {
                match (c.to_lowercase().as_str(), ctrl, plain) {
                    ("e", _, true) => return self.select_matching(),
                    ("x", _, true) => return self.select_all_units(),
                    ("s", _, true) => return self.stop(),
                    ("h", _, true) => return self.view_command_center(),
                    ("h", true, _) => return self.select_hero(),
                    _ => {}
                }
            }
        }
        match key {
            Key::Named(NamedKey::Escape) => {
                if self.placement.is_some() {
                    self.placement = None;
                } else if self.gui_command.is_some() {
                    self.gui_command = None;
                    self.gui_cursors = None;
                } else if self.attack_armed {
                    self.attack_armed = false;
                } else if self.parked_setup.is_some() && self.score_shown() {
                    self.leave_score_screen(event_loop);
                } else if self.stopped.is_some() {
                    // The logic is gone: its quit menu could not end the
                    // game, so Escape closes the program, as the banner says.
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                } else if self.in_game() {
                    // `TOGGLE_QUIT_MENU`.
                    let event = self.menus.toggle_quit_menu();
                    self.menu_event(event, event_loop);
                } else if self.score_shown() || self.stopped.is_some() {
                    lock(&self.shared.control).quit = true;
                    event_loop.exit();
                }
            }
            // The port's pause (retail's skirmish has none): Pause or P.
            Key::Named(NamedKey::Pause) => self.toggle_pause(),
            Key::Character(c) if c.eq_ignore_ascii_case("p") => self.toggle_pause(),
            Key::Named(NamedKey::Home) => self.reset_camera(),
            _ => {}
        }
    }
}

#[cfg(test)]
mod hud_push_tests {
    use super::{parse_game_script, parse_shell_script, HudPush, ShellStep};
    use crate::{generals, observer};

    #[test]
    fn only_the_on_mouse_down_hud_buttons_act_as_they_go_down() {
        assert!(!HudPush::Command(0).clicks_on_release());
        assert!(!HudPush::Chrome("ButtonIdleWorker").clicks_on_release());
        assert!(!HudPush::Chrome("ButtonPlaceBeacon").clicks_on_release());
        assert!(HudPush::Chrome("ButtonOptions").clicks_on_release());
        assert!(HudPush::Chrome("PopupCommunicator").clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Toggle).clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Science(0, 1)).clicks_on_release());
        assert!(HudPush::Generals(generals::Hit::Exit).clicks_on_release());
        assert!(!HudPush::Generals(generals::Hit::Shortcut(2)).clicks_on_release());
        assert!(!HudPush::Observer(observer::Hit::Player(0)).clicks_on_release());
    }

    #[test]
    fn scripts_hold_and_let_go_of_the_button() {
        let steps = parse_shell_script("5 down 10 20\n6 up 11 21").unwrap();
        assert_eq!(steps[0], (5, ShellStep::Down(10.0, 20.0)));
        assert_eq!(steps[1], (6, ShellStep::Up(11.0, 21.0)));
        let steps = parse_game_script("90+2 down 1 2").unwrap();
        assert_eq!(steps[0].step, ShellStep::Down(1.0, 2.0));
        assert_eq!(steps[0].redraws, 2);
        let steps = parse_game_script("13620 look 258 1230.5").unwrap();
        assert_eq!(steps[0].step, ShellStep::Look(258.0, 1230.5));
    }
}
