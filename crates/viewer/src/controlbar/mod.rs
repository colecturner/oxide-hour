//! `play`'s command bar, as `ControlBar` shows it for the selected object:
//! its command set's buttons (with the game's button images), greyed where
//! `ControlBar::getCommandAvailability` would restrict them, and a
//! factory's production queue with each entry's progress. The worker
//! thread builds a [`Bar`] from the logic's state through the read-only
//! `oxide_hour_logic::client` queries; the window lays it out, draws it and
//! turns clicks into the `GameMessage`s a replay records.
//!
//! # Layout
//!
//! This file keeps the bar's data ([`Bar`], [`Button`], [`Action`] and
//! the rest). The children: `build` (the worker thread's [`Bar`] from the
//! logic), `portraits` (the right HUD's portrait and upgrade cameos),
//! `images` ([`ImageLoader`]), `layout` (positions, hit tests and the
//! clicked button's message), `draw` and `tooltips`.

use crate::chrome::{Chrome, Look};
use crate::hud::{HudFrame, HudTexture, ImageRef};
use oxide_hour_data::command::{GUI_COMMAND_NAMES, MAX_COMMANDS_PER_SET};
use oxide_hour_data::module::ModuleData;
use oxide_hour_data::science::SCIENCE_INVALID;
use oxide_hour_formats::ini::{ini_directory_files, LoadType};
use oxide_hour_formats::texture;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::client;
use oxide_hour_logic::client_action::{self, Availability};
use oxide_hour_logic::command_list::GameMessage;
use oxide_hour_logic::object::{
    NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use std::collections::HashMap;

mod build;
mod draw;
mod images;
mod layout;
mod portraits;
mod tooltips;

use build::*;
pub use build::{build_bar, build_multi_bar, OclTimer};
pub use draw::{draw, draw_in, draw_progress_bar, draw_queue_in, draw_resources, overlay_states};
pub use images::ImageLoader;
pub use layout::{button_message, hit, layout, layout_in, Hit, Layout};
use portraits::*;
pub use portraits::{draw_upgrade_cameos, observer_portrait, uncontrolled_portrait, Portrait};
pub(crate) use tooltips::wrap;
#[cfg(test)]
use tooltips::*;
pub use tooltips::{
    draw_text_tip, draw_tooltip, is_push_button, HelpPopup, TipWindow, TooltipWait, CHROME_TOOLTIPS,
};
pub use tooltips::{hotkey_of, Tooltip};

/// `MAX_BUILD_QUEUE_BUTTONS`.
pub const MAX_BUILD_QUEUE: usize = 9;

/// The slot of `UnderConstructionWindow`'s `ButtonCancelConstruction`.
pub const CANCEL_SLOT: usize = usize::MAX;

/// The slot of `OCLTimerWindow`'s `OCLTimerSellButton`.
pub const OCL_SLOT: usize = usize::MAX - 1;

/// `LOGICFRAMES_PER_SECOND`.
const LOGIC_FRAMES_PER_SECOND: u32 = 30;

/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// What a button does.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// `DOZER_CONSTRUCT`: enter placement for the template.
    Construct { plan: usize, template_id: u16 },
    /// `UNIT_BUILD`: `MSG_QUEUE_UNIT_CREATE`.
    Build { unit: usize, template_id: u16 },
    /// `PLAYER_UPGRADE` or `OBJECT_UPGRADE`: `MSG_QUEUE_UPGRADE`.
    Upgrade { key: u32 },
    /// `DOZER_CONSTRUCT_CANCEL`: `MSG_DOZER_CANCEL_CONSTRUCT`.
    CancelConstruct,
    /// `SELL`: `MSG_SELL`.
    Sell,
    /// `STOP`: `MSG_DO_STOP`.
    Stop,
    /// `COMMAND_OPTION_NEED_TARGET`: the button waits for a target click
    /// (`InGameUI::setGUICommand`); the index is into
    /// `ctx.commands.buttons`.
    Target { button: usize },
    /// `SPECIAL_POWER` with no target: `MSG_DO_SPECIAL_POWER`.
    SpecialPower { power_id: u32, options: u32 },
    /// `EVACUATE`: `MSG_EVACUATE`.
    Evacuate,
    /// `EXIT_CONTAINER` for one rider: `MSG_EXIT`.
    Exit { rider: ObjectId },
    /// `HACK_INTERNET`: `MSG_INTERNET_HACK`.
    HackInternet,
    /// `TOGGLE_OVERCHARGE`: `MSG_TOGGLE_OVERCHARGE`.
    ToggleOvercharge,
    /// `SWITCH_WEAPON`: `MSG_SWITCH_WEAPONS`.
    SwitchWeapon { slot: i32 },
    /// `FIRE_WEAPON` with no target: `MSG_DO_WEAPON`.
    FireWeapon { slot: i32, max_shots: i32 },
    /// `ATTACK_MOVE`: arms the attack move.
    AttackMove,
    /// A command this client does not issue yet.
    Other,
}

#[derive(Debug, Clone)]
pub struct Button {
    pub action: Action,
    pub label: String,
    pub image: Option<ImageRef>,
    pub enabled: bool,
    /// `getCommandAvailability`.
    pub availability: Availability,
    pub cost: i32,
    /// A construct button's structure makes power (`EnergyProduction`,
    /// `FS_POWER`) or takes supplies in (`FS_SUPPLY_CENTER`).
    pub economy: bool,
    /// The template's `PlacementViewAngle`, for a construct button.
    pub view_angle: f32,
    /// The command set slot (`ButtonCommand01` is 0), or [`CANCEL_SLOT`]
    /// for the under-construction context's cancel.
    pub slot: usize,
    /// `ButtonBorderType`, into `BORDER_NAMES`.
    pub border: i32,
    /// `CursorName` and `InvalidCursorName`, for a target mode.
    pub cursors: (String, String),
    /// `TextLabel`: the CSF label of the tooltip's name, whose `&` marks
    /// the hotkey (`HotKeyManager::searchHotKey`).
    pub text_label: Vec<u8>,
    /// `DescriptLabel`: the tooltip's description.
    pub description_label: Vec<u8>,
    /// `GadgetButtonDrawOverlayImage`: the veterancy chevron
    /// (`calculateVeterancyOverlayForObject` for a rider,
    /// `calculateVeterancyOverlayForThing` for anything built), drawn over
    /// the whole button after its image.
    pub overlay: Option<ImageRef>,
    /// A thing button's unmet prerequisites, one list per
    /// `ProductionPrerequisite` (`getRequiresList`), empty lists left out.
    pub requires: Vec<Vec<Require>>,
    /// An exit slot with no rider: `updateSlotExitImage` gave
    /// `Command_StructureExit` and `Command_TransportExit` the scheme's
    /// `CommandMarkerImage`, which [`draw_in`] draws in place of `image`.
    pub empty_exit: bool,
}

/// A piece of `ProductionPrerequisite::getRequiresList`'s text.
#[derive(Debug, Clone, PartialEq)]
pub enum Require {
    /// A template's `DisplayName` label.
    Name(Vec<u8>),
    /// `" " + CONTROLBAR:OrRequirement + " "`, after the previous name.
    Or,
    /// The `"\n"` retail puts after every name but the first.
    Break,
    /// `CONTROLBAR:GeneralsPromotion`: a science is missing.
    Promotion,
}

#[derive(Debug, Clone)]
pub struct QueueItem {
    pub label: String,
    pub image: Option<ImageRef>,
    pub percent: f32,
    pub production_id: u32,
    /// The upgrade's name key, for an upgrade entry.
    pub upgrade_key: Option<u32>,
    /// A unit's veterancy chevron (`calculateVeterancyOverlayForThing`).
    pub overlay: Option<ImageRef>,
}

/// The selected object's bar.
#[derive(Debug, Clone)]
pub struct Bar {
    pub object: ObjectId,
    pub name: String,
    pub buttons: Vec<Button>,
    pub queue: Vec<QueueItem>,
    /// Whether the object has a production queue.
    pub factory: bool,
    /// The next production id this client should use: past the queue's
    /// counter and every id queued (a client's `requestUniqueUnitID` is not
    /// replayed into the logic, so the client keeps its own count).
    pub next_production_id: u32,
    /// A multiple selection's kinds, with how many of each.
    pub group: Vec<GroupEntry>,
    /// `setPortraitByObject`: the template's `SelectPortrait`.
    pub portrait: Option<ImageRef>,
    /// `setPortraitByObject`'s `GadgetButtonDrawOverlayImage`: the
    /// object's veterancy chevron (`calculateVeterancyOverlayForObject`)
    /// over the portrait.
    pub portrait_overlay: Option<ImageRef>,
    /// `setPortraitByObject`'s `UnitUpgrade1` to `5`: each upgrade cameo's
    /// `ButtonImage`, and whether the object or its player has it.
    pub upgrade_cameos: [Option<(ImageRef, bool)>; 5],
    /// `CB_CONTEXT_OCL_TIMER`: the object's countdown, shown in place of
    /// its command set.
    pub ocl_timer: Option<OclTimer>,
}

/// One kind of object in a multiple selection.
#[derive(Debug, Clone)]
pub struct GroupEntry {
    pub label: String,
    pub count: usize,
}

/// A thing or upgrade name without its faction prefix, for a label.
pub fn short_name(name: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(name).into_owned();
    for prefix in ["Upgrade_", "Command_"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_owned();
        }
    }
    for prefix in [
        "AirF_", "Lazr_", "SupW_", "Tank_", "Infa_", "Nuke_", "Demo_", "Slth_", "Chem_", "Boss_",
        "America", "China", "GLA",
    ] {
        if let Some(rest) = s.strip_prefix(prefix) {
            s = rest.to_owned();
        }
    }
    for prefix in ["Vehicle", "Infantry"] {
        if let Some(rest) = s.strip_prefix(prefix) {
            if !rest.is_empty() {
                s = rest.to_owned();
            }
        }
    }
    s
}

use crate::wnd::HOTKEY_TEXT_COLOUR;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod disguise_tests;
