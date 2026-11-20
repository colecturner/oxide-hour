//! Where the bar's parts sit on the screen ([`Layout`]), which part a point
//! hits ([`Hit`]), and the message a clicked button sends
//! (`ControlBar::processCommandUI`).

use super::*;

/// `ControlBar::processCommandUI` for a button that sends its message at
/// once: the message, from `player`, for the bar of `object`. Placement,
/// unit builds (whose production id the client counts), target modes and
/// the attack move are the caller's.
pub fn button_message(action: &Action, object: ObjectId, player: usize) -> Option<GameMessage> {
    use crate::context::*;
    use oxide_hour_logic::dispatch::economy::{
        MSG_DOZER_CANCEL_CONSTRUCT, MSG_QUEUE_UPGRADE, MSG_SELL,
    };
    let m = |kind| GameMessage::new(kind, player as i32);
    Some(match *action {
        Action::Upgrade { key } => {
            let mut msg = m(MSG_QUEUE_UPGRADE);
            msg.append_object_id_argument(object);
            msg.append_integer_argument(key as i32);
            msg
        }
        Action::Sell => m(MSG_SELL),
        Action::Stop => m(MSG_DO_STOP),
        Action::CancelConstruct => m(MSG_DOZER_CANCEL_CONSTRUCT),
        Action::SpecialPower { power_id, options } => {
            let mut msg = m(MSG_DO_SPECIAL_POWER);
            msg.append_integer_argument(power_id as i32);
            msg.append_integer_argument(options as i32);
            msg.append_object_id_argument(oxide_hour_logic::object::INVALID_ID);
            msg
        }
        Action::Evacuate => m(MSG_EVACUATE),
        Action::Exit { rider } => {
            let mut msg = m(MSG_EXIT);
            msg.append_object_id_argument(rider);
            msg
        }
        Action::HackInternet => m(MSG_INTERNET_HACK),
        Action::ToggleOvercharge => m(MSG_TOGGLE_OVERCHARGE),
        Action::SwitchWeapon { slot } => {
            let mut msg = m(MSG_SWITCH_WEAPONS);
            msg.append_integer_argument(slot);
            msg
        }
        Action::FireWeapon { slot, max_shots } => {
            let mut msg = m(MSG_DO_WEAPON);
            msg.append_integer_argument(slot);
            msg.append_integer_argument(max_shots);
            msg
        }
        Action::Construct { .. }
        | Action::Build { .. }
        | Action::Target { .. }
        | Action::AttackMove
        | Action::Other => return None,
    })
}

/// Where the bar's parts are on the screen, in pixels.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    pub panel: [f32; 4],
    pub buttons: Vec<[f32; 4]>,
    pub queue: Vec<[f32; 4]>,
}

pub const SLOT: f32 = 60.0;

pub(super) const GAP: f32 = 4.0;

pub(super) const COLUMNS: usize = 7;

pub(super) const HEADER: f32 = 18.0;

pub(super) const QUEUE_SLOT: f32 = 44.0;

/// A panel along the bottom middle: seven buttons a row, then the queue in
/// a column of rows to their right.
pub fn layout(bar: &Bar, width: f32, height: f32) -> Layout {
    let rows = bar.buttons.len().div_ceil(COLUMNS).max(2);
    let queue_columns = if bar.factory { 3 } else { 0 };
    let buttons_w = COLUMNS as f32 * (SLOT + GAP) + GAP;
    let queue_w = queue_columns as f32 * (QUEUE_SLOT + GAP);
    let panel_w = buttons_w + queue_w;
    let panel_h = HEADER + rows as f32 * (SLOT + GAP) + GAP;
    let x0 = ((width - panel_w) / 2.0).max(0.0);
    let y0 = height - panel_h;
    let buttons = (0..bar.buttons.len())
        .map(|i| {
            let (c, r) = (i % COLUMNS, i / COLUMNS);
            [
                x0 + GAP + c as f32 * (SLOT + GAP),
                y0 + HEADER + r as f32 * (SLOT + GAP),
                SLOT,
                SLOT,
            ]
        })
        .collect();
    let queue = (0..bar.queue.len().min(MAX_BUILD_QUEUE))
        .map(|i| {
            let (c, r) = (i % 3, i / 3);
            [
                x0 + buttons_w + c as f32 * (QUEUE_SLOT + GAP),
                y0 + HEADER + r as f32 * (QUEUE_SLOT + GAP),
                QUEUE_SLOT,
                QUEUE_SLOT,
            ]
        })
        .collect();
    Layout {
        panel: [x0, y0, panel_w, panel_h],
        buttons,
        queue,
    }
}

/// The bar in `ControlBar.wnd`'s windows: each button in its slot's
/// `ButtonCommandNN` (a slot without a window is not shown), the cancel in
/// `ButtonCancelConstruction`, the queue in `ButtonQueueNN`, and the
/// whole `ControlBarParent` taking the clicks that miss them.
pub fn layout_in(bar: &Bar, chrome: &Chrome, width: f32, height: f32) -> Layout {
    let none = [0.0; 4];
    let buttons = bar
        .buttons
        .iter()
        .map(|b| {
            let rect = if b.slot == CANCEL_SLOT {
                chrome.rect("ButtonCancelConstruction", width, height)
            } else if b.slot == OCL_SLOT {
                chrome.rect("OCLTimerSellButton", width, height)
            } else {
                chrome.command_rect(b.slot, width, height)
            };
            rect.unwrap_or(none)
        })
        .collect();
    let queue = (0..bar.queue.len().min(MAX_BUILD_QUEUE))
        .map(|i| chrome.queue_rect(i, width, height).unwrap_or(none))
        .collect();
    Layout {
        panel: chrome
            .rect("ControlBarParent", width, height)
            .unwrap_or(none),
        buttons,
        queue,
    }
}

/// What a pixel of the bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(usize),
    Queue(usize),
    Panel,
}

pub(super) fn inside(r: &[f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

pub fn hit(layout: &Layout, p: [f32; 2]) -> Option<Hit> {
    if let Some(i) = layout.buttons.iter().position(|r| inside(r, p)) {
        return Some(Hit::Button(i));
    }
    if let Some(i) = layout.queue.iter().position(|r| inside(r, p)) {
        return Some(Hit::Queue(i));
    }
    inside(&layout.panel, p).then_some(Hit::Panel)
}
