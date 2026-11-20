//! `play`'s generals' powers. Three parts of the retail UI live here:
//! - The rank and promotion points (`Player::getRankLevel`,
//!   `getSciencePurchasePoints`, the skill points between the rank's
//!   bounds).
//! - The "General's Powers" purchase window (`GeneralsExpPoints.wnd`,
//!   `ControlBar::populatePurchaseScience`), whose buttons send
//!   `MSG_PURCHASE_SCIENCE`.
//! - The special-power shortcut bar (`ControlBar::
//!   populateSpecialPowerShortcut` and `updateSpecialPowerShortcut`). Its
//!   buttons fire `MSG_DO_SPECIAL_POWER` from the player's most ready
//!   source (`Player::findMostReadyShortcutSpecialPowerOfType`), or enter
//!   the context target mode for the `_AT_LOCATION` and `_AT_OBJECT`
//!   forms. Each button shows its source's recharge clock.
//!
//! All of it is read from the logic on the worker thread, as the bar is
//! (`controlbar.rs`). Retail starts an unstarted shared power timer
//! (`getOrStartSpecialPowerReadyFrame`) while it evaluates the bar. The
//! client never writes to the logic, so it reads such a timer as ready
//! now, which is the frame the logic would start it at.

use crate::controlbar::{short_name, ImageLoader, Tooltip};
use crate::hud::{HudFrame, ImageRef};
use iron_dunes_data::command::GUI_COMMAND_NAMES;
use iron_dunes_data::game_text::{csf_file_name, GameText, STR_FILE};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::science::{ScienceType, SCIENCE_INVALID};
use iron_dunes_data::special_power::SpecialPowerTemplate;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::client_action::{self as act, option_bit, Availability};
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::dispatch::economy::MSG_PURCHASE_SCIENCE;
use iron_dunes_logic::dispatch::selection::MSG_CREATE_SELECTED_GROUP;
use iron_dunes_logic::module::{ModuleKind, ModuleState};
use iron_dunes_logic::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_logic::player::Player;

/// `MAX_PURCHASE_SCIENCE_RANK_1`, `_3` and `_8` (`ControlBar.h:409-411`).
pub const RANK_SLOTS: [usize; 3] = [4, 15, 4];
/// `MAX_SPECIAL_POWER_SHORTCUTS`.
pub const MAX_SHORTCUTS: usize = 11;
/// `OBJECT_STATUS_SOLD`.
const OBJECT_STATUS_SOLD: u128 = 1 << 19;

/// `GameTextManager::init`: `data\Generals.str` when it exists (a mod's),
/// else the English `Generals.csf`; `None` with neither.
pub fn game_text(fs: &mut FileSystem) -> Option<GameText> {
    let mut str_file = Vec::new();
    if matches!(fs.copy(STR_FILE, &mut str_file), Ok(Some(_))) {
        return Some(GameText::load_str(&str_file));
    }
    let mut csf = Vec::new();
    matches!(fs.copy(&csf_file_name("English"), &mut csf), Ok(Some(_)))
        .then(|| GameText::load_csf(Some(&csf)))
}

/// The Steam release's `PatchData.big` string file. 1.04's
/// `GameTextManager` never reads it, but the same release's
/// `PatchWindow.big` labels new windows with its strings (`MainMenu.wnd`'s
/// `ButtonCustomMission` is `GUI:CustomMission`), which 1.04 would show as
/// "MISSING: ...".
pub const PATCH_STR_FILE: &[u8] = b"Data\\Patch.str";

/// The game's strings (`TheGameText`), for button labels and the title,
/// with [`PATCH_STR_FILE`]'s strings for the labels the game's own table
/// lacks (they never replace one it has).
#[derive(Clone)]
pub struct Text(GameText, Option<GameText>);

impl Text {
    pub fn load(fs: &mut FileSystem) -> Self {
        let mut patch = Vec::new();
        let patch = matches!(fs.copy(PATCH_STR_FILE, &mut patch), Ok(Some(_)))
            .then(|| GameText::load_str(&patch));
        Text(
            game_text(fs).unwrap_or_else(|| GameText::load_csf(None)),
            patch,
        )
    }

    /// The label's text, from the game's table or else the patch's, and
    /// whether either had it (`GameText::fetch`'s pair).
    fn lookup(&self, label: &[u8]) -> (Vec<u16>, bool) {
        let (text, found) = self.0.fetch(label);
        if !found {
            if let Some((patched, true)) = self.1.as_ref().map(|p| p.fetch(label)) {
                return (patched, true);
            }
        }
        (text, found)
    }

    /// The label's text without its hotkey marks, or `None` when the label
    /// is missing.
    pub fn fetch(&self, label: &[u8]) -> Option<String> {
        if label.is_empty() {
            return None;
        }
        let (text, found) = self.lookup(label);
        found.then(|| String::from_utf16_lossy(&text).replace('&', ""))
    }

    /// `GameText::fetch` as a window shows it: the text, or the missing
    /// label's stand-in.
    pub fn fetch_shown(&self, label: &[u8]) -> String {
        String::from_utf16_lossy(&self.lookup(label).0)
    }

    /// The label's text as it is, or `None` when the label is missing.
    pub fn fetch_raw(&self, label: &[u8]) -> Option<String> {
        if label.is_empty() {
            return None;
        }
        let (text, found) = self.lookup(label);
        found.then(|| String::from_utf16_lossy(&text))
    }
}

/// One button of the purchase window.
#[derive(Debug, Clone, PartialEq)]
pub struct ScienceButton {
    /// Into `ctx.commands.buttons`.
    pub button: usize,
    pub label: String,
    pub image: Option<ImageRef>,
    /// `winEnable`: not had, the prerequisites had, and affordable.
    pub enabled: bool,
    /// `WIN_STATUS_ALWAYS_COLOR`: the science is had.
    pub owned: bool,
    pub cost: i32,
    /// The command button's `ButtonBorderType`, the border
    /// `W3DGadgetPushButtonImageDraw` draws around it.
    pub border: i32,
    /// The science `processCommandUI` would buy, or `None` when the button
    /// has none (and only closes the window).
    pub purchase: Option<ScienceType>,
    /// Its build tooltip ([`science_tooltip`]), or `None` when
    /// `setControlCommand` gives it no tooltip function.
    pub tooltip: Option<Tooltip>,
}

/// The purchase window's contents.
#[derive(Debug, Clone, PartialEq)]
pub struct Purchase {
    /// The rank 1, 3 and 8 rows, a slot per window. A hidden window is
    /// `None`.
    pub ranks: [Vec<Option<ScienceButton>>; 3],
}

/// What a shortcut button does.
#[derive(Debug, Clone, PartialEq)]
pub enum ShortcutAction {
    /// `SPECIAL_POWER_FROM_SHORTCUT` with no target: `MSG_DO_SPECIAL_POWER`
    /// from `source`.
    Power {
        power_id: u32,
        options: u32,
        source: ObjectId,
    },
    /// The same, needing a target: the button's target mode.
    Target { button: usize, source: ObjectId },
    /// `SELECT_ALL_UNITS_OF_TYPE`: the matching objects.
    SelectAll { ids: Vec<ObjectId> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Shortcut {
    pub button: usize,
    pub action: ShortcutAction,
    pub label: String,
    pub image: Option<ImageRef>,
    pub availability: Availability,
    /// `countReadyShortcutSpecialPowersOfType`, drawn when above one.
    pub ready: i32,
    /// The command's `ButtonBorderType` (`setControlCommand` sets it on
    /// the shortcut's button too).
    pub border: i32,
    /// Its build tooltip ([`shortcut_tooltip`]).
    pub tooltip: Option<Tooltip>,
}

impl Shortcut {
    pub fn enabled(&self) -> bool {
        matches!(
            self.availability,
            Availability::Available | Availability::Active
        )
    }
}

/// The local player's general.
#[derive(Debug, Clone, PartialEq)]
pub struct Generals {
    pub rank: i32,
    pub points: i32,
    /// `ProgressBarExperience`, in percent.
    pub progress: i32,
    /// `isPlayerActive`: neither dead nor an observer.
    pub active: bool,
    /// `SCIENCE:Rank%d`.
    pub title: String,
    /// `None` when the player template lacks one of the three purchase
    /// command sets.
    pub purchase: Option<Purchase>,
    pub shortcuts: Vec<Shortcut>,
}

fn kind_name(ctx: &NewObjectContext<'_>, button: usize) -> &'static str {
    GUI_COMMAND_NAMES[ctx.commands.buttons[button].command]
}

/// `Player::iterateObjects`: every member of every team of every team
/// prototype, in order.
fn player_objects(ctx: &NewObjectContext<'_>, player: usize) -> Vec<usize> {
    let mut objects = Vec::new();
    for &proto in &ctx.players.players[player].team_prototypes {
        for &team in &ctx.teams.prototypes[proto].instances {
            objects.extend_from_slice(&ctx.teams.teams[team].members);
        }
    }
    objects
}

/// Not under construction, not sold, not dead.
fn usable(list: &ObjectList, object: usize) -> bool {
    let o = &list.objects[object];
    o.status & (OBJECT_STATUS_UNDER_CONSTRUCTION | OBJECT_STATUS_SOLD) == 0 && !o.effectively_dead
}

/// The data of the object's behavior module `module`.
fn module_data<'a>(
    list: &ObjectList,
    ctx: &NewObjectContext<'a>,
    object: usize,
    module: usize,
) -> Option<&'a ModuleData> {
    let things = ctx.things;
    let ModuleKind::Behavior(i) = list.objects[object].modules[module].kind else {
        return None;
    };
    let nugget = &things.templates[list.objects[object].template].behavior_modules[i];
    Some(&things.module_data[nugget.data].data)
}

/// The object's special power modules in module order: the module index,
/// its template and whether it is `ScriptedSpecialPowerOnly`.
fn power_modules<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
) -> Vec<(usize, &'a SpecialPowerTemplate, bool)> {
    (0..list.objects[object].modules.len())
        .filter_map(|m| {
            let data = module_data(list, ctx, object, m)?.special_power_module()?;
            let power = ctx.special_powers.find(data.special_power.as_deref()?)?;
            Some((m, power, data.scripted_special_power_only))
        })
        .collect()
}

/// `SpecialPowerModule::getReadyFrame`.
fn ready_frame(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    power: &SpecialPowerTemplate,
) -> u32 {
    let now = ctx.frame;
    if power.shared_synced_timer {
        let player = iron_dunes_logic::client::controlling_player(list, ctx, object);
        return ctx.players.players[player]
            .special_power_ready_timers
            .iter()
            .find(|(name, _)| *name == power.name)
            .map_or(now, |(_, frame)| *frame);
    }
    let o = &list.objects[object];
    let ModuleState::SpecialPower(timer) = &o.modules[module].state else {
        return now;
    };
    if timer.paused_count > 0 || o.disabled_mask != 0 {
        timer
            .available_on_frame
            .wrapping_add(now.wrapping_sub(timer.paused_on_frame))
    } else {
        timer.available_on_frame
    }
}

/// The object's source module for power type `kind`: the first special
/// power module of that type (`findSpecialPowerModuleInterface`), or with
/// `None` the first shortcut power (`findAnyShortcutSpecialPowerModule
/// Interface`), unless the module is script only.
fn source_module<'a>(
    list: &ObjectList,
    ctx: &'a NewObjectContext<'_>,
    object: usize,
    kind: Option<usize>,
) -> Option<(usize, &'a SpecialPowerTemplate)> {
    let modules = power_modules(list, ctx, object);
    let found = match kind {
        Some(kind) => modules.into_iter().find(|(_, p, _)| p.power_type == kind),
        None => modules.into_iter().find(|(_, p, _)| p.shortcut_power),
    }?;
    (!found.2).then_some((found.0, found.1))
}

/// `Player::findMostReadyShortcutSpecialPowerOfType`: the first of the
/// player's objects whose power of `kind` is ready, else the one ready
/// soonest. A disabled source is a last resort. With `kind` `None`, the
/// first object with any shortcut power (`hasAnyShortcutSpecialPower`).
pub fn most_ready_source(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    kind: Option<usize>,
) -> Option<usize> {
    let now = ctx.frame;
    let mut best = None;
    let mut lowest = u32::MAX;
    for object in player_objects(ctx, player) {
        if !usable(list, object) {
            continue;
        }
        let Some((module, power)) = source_module(list, ctx, object, kind) else {
            continue;
        };
        if kind.is_none() {
            return Some(object);
        }
        let mut ready = ready_frame(list, ctx, object, module, power);
        if list.objects[object].disabled_mask != 0 {
            ready = u32::MAX - 10;
        }
        if ready < now {
            return Some(object);
        }
        if ready < lowest {
            best = Some(object);
            lowest = ready;
        }
    }
    best
}

/// `Player::countReadyShortcutSpecialPowersOfType`. A shared power counts
/// once.
pub fn count_ready(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    kind: usize,
) -> i32 {
    let now = ctx.frame;
    let mut ready_count = 0;
    for object in player_objects(ctx, player) {
        if !usable(list, object) {
            continue;
        }
        let Some((module, power)) = source_module(list, ctx, object, Some(kind)) else {
            continue;
        };
        if power.shared_synced_timer && ready_count == 1 {
            continue;
        }
        let mut ready = ready_frame(list, ctx, object, module, power);
        if list.objects[object].disabled_mask != 0 {
            ready = u32::MAX - 10;
        }
        if ready < now {
            ready_count += 1;
        }
    }
    ready_count
}

/// `ThingTemplate::isEquivalentTo`: the same template, one reskinned from
/// the other or both from the same, or one a build variation of the other.
fn is_equivalent_to(ctx: &NewObjectContext<'_>, a: usize, b: usize) -> bool {
    if a == b {
        return true;
    }
    let things = ctx.things;
    let (ta, tb) = (&things.templates[a], &things.templates[b]);
    let from = |t: &iron_dunes_data::thing::ThingTemplate| {
        t.reskinned_from
            .as_deref()
            .and_then(|n| things.find_index(n))
    };
    let (fa, fb) = (from(ta), from(tb));
    if fa == Some(b) || fb == Some(a) || (fa.is_some() && fa == fb) {
        return true;
    }
    ta.build_variations
        .iter()
        .any(|v| v.eq_ignore_ascii_case(&tb.name))
        || tb
            .build_variations
            .iter()
            .any(|v| v.eq_ignore_ascii_case(&ta.name))
}

/// `ScienceStore::playerHasPrereqsForScience`.
fn has_prereqs(ctx: &NewObjectContext<'_>, p: &Player, st: ScienceType) -> bool {
    ctx.sciences
        .find(st)
        .is_some_and(|si| si.prerequisite_sciences.iter().all(|&s| p.has_science(s)))
}

/// `ScienceStore::playerHasRootPrereqsForScience`.
fn has_root_prereqs(ctx: &NewObjectContext<'_>, p: &Player, st: ScienceType) -> bool {
    ctx.sciences
        .find(st)
        .is_some_and(|si| si.root_sciences.iter().all(|&s| p.has_science(s)))
}

/// `ScienceStore::getSciencePurchaseCost`.
fn purchase_cost(ctx: &NewObjectContext<'_>, st: ScienceType) -> i32 {
    ctx.sciences.find(st).map_or(0, |si| si.purchase_point_cost)
}

/// The condition `processCommandUI` and `populatePurchaseScience` share:
/// not had, the prerequisites had, and no dearer than the points.
fn can_purchase(ctx: &NewObjectContext<'_>, p: &Player, st: ScienceType) -> bool {
    !p.has_science(st)
        && has_prereqs(ctx, p, st)
        && purchase_cost(ctx, st) <= p.science_purchase_points
}

/// The player template's three purchase sets, when all are named and
/// found.
fn purchase_sets(ctx: &NewObjectContext<'_>, player: usize) -> Option<[usize; 3]> {
    let template = &ctx.player_templates.templates[ctx.players.players[player].template?];
    let names = [
        &template.purchase_science_command_set_rank1,
        &template.purchase_science_command_set_rank3,
        &template.purchase_science_command_set_rank8,
    ];
    if names.iter().any(|n| n.is_empty()) {
        return None;
    }
    let mut sets = [0; 3];
    for (set, name) in sets.iter_mut().zip(names) {
        *set = ctx.commands.find_set(name)?;
    }
    Some(sets)
}

fn label(ctx: &NewObjectContext<'_>, text: &Text, button: usize) -> String {
    let b = &ctx.commands.buttons[button];
    text.fetch(&b.text_label)
        .unwrap_or_else(|| short_name(&b.name).replace('_', " "))
}

/// `TOOLTIP:ScienceCost` (or `TOOLTIP:Cost`) formatted with `cost`, shown
/// only when there is a cost to pay.
fn cost_text(text: &Text, label: &[u8], cost: i32) -> Option<String> {
    (cost > 0).then(|| text.fetch_shown(label).replacen("%d", &cost.to_string(), 1))
}

/// `ControlBar::populateBuildTooltipLayout` for a `PURCHASE_SCIENCE`
/// button of the purchase window: the science shown is the button's only
/// one, or of several the first the player lacks (else the last), and its
/// `ScienceStore::getNameAndDescription` (the `DisplayName` and
/// `Description` labels, translated as `parseAndTranslateLabel` does) take
/// the place of the button's own labels, with `TOOLTIP:ScienceCost`. A
/// button with neither a `TextLabel` nor a science gets no tooltip
/// (`setControlCommand`).
pub fn science_tooltip(
    b: &iron_dunes_data::command::CommandButton,
    sciences: &iron_dunes_data::science::ScienceStore,
    has_science: impl Fn(ScienceType) -> bool,
    text: &Text,
) -> Option<Tooltip> {
    if b.text_label.is_empty() && b.science.is_empty() {
        return None;
    }
    let mut st = SCIENCE_INVALID;
    for &s in &b.science {
        st = s;
        if !has_science(s) {
            break;
        }
    }
    let mut description = if b.description_label.is_empty() {
        String::new()
    } else {
        text.fetch_shown(&b.description_label)
    };
    let mut name = if b.text_label.is_empty() {
        String::new()
    } else {
        text.fetch_shown(&b.text_label)
    };
    let mut cost = None;
    if st != SCIENCE_INVALID {
        if let Some(si) = sciences.find(st) {
            let translate = |label: &Option<Vec<u8>>| {
                label
                    .as_deref()
                    .map_or_else(String::new, |l| text.fetch_shown(l))
            };
            name = translate(&si.name);
            description = translate(&si.description);
        }
        cost = cost_text(
            text,
            b"TOOLTIP:ScienceCost",
            sciences.find(st).map_or(0, |si| si.purchase_point_cost),
        );
    }
    Some(Tooltip {
        name,
        cost,
        description,
    })
}

/// `populateBuildTooltipLayout` for a special-power shortcut button: it
/// fires its science rather than buying it, so it shows its `TextLabel`
/// and `DescriptLabel`. A science power's button takes them from its
/// purchase button `from` first (`CommandButton::copyButtonTextFrom` with
/// `shortcutButton`: that button's `ConflictingLabel` as the name, its
/// `DescriptLabel` as the description, each only when it has one).
pub fn shortcut_tooltip(
    b: &iron_dunes_data::command::CommandButton,
    from: Option<&iron_dunes_data::command::CommandButton>,
    text: &Text,
) -> Option<Tooltip> {
    let mut name_label = &b.text_label;
    let mut description_label = &b.description_label;
    if let Some(from) = from {
        if !from.conflicting_label.is_empty() {
            name_label = &from.conflicting_label;
        }
        if !from.description_label.is_empty() {
            description_label = &from.description_label;
        }
    }
    if name_label.is_empty() && b.science.is_empty() {
        return None;
    }
    Some(Tooltip {
        name: text.fetch_shown(name_label),
        cost: None,
        description: if description_label.is_empty() {
            String::new()
        } else {
            text.fetch_shown(description_label)
        },
    })
}

/// `populatePurchaseScience`'s buttons.
fn purchase(
    ctx: &NewObjectContext<'_>,
    player: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
    text: &Text,
) -> Option<Purchase> {
    let sets = purchase_sets(ctx, player)?;
    let p = &ctx.players.players[player];
    let script_only = option_bit("SCRIPT_ONLY");
    let mut ranks: [Vec<Option<ScienceButton>>; 3] = Default::default();
    for (rank, (&set, &slots)) in sets.iter().zip(&RANK_SLOTS).enumerate() {
        for slot in 0..slots {
            let Some(button) = ctx.commands.sets[set].buttons.get(slot).copied().flatten() else {
                ranks[rank].push(None);
                continue;
            };
            let b = &ctx.commands.buttons[button];
            if b.options & script_only != 0 {
                ranks[rank].push(None);
                continue;
            }
            // The first science on the button decides its state; a button
            // with none is shown, disabled (`SCIENCE_INVALID` has no
            // root prerequisites, so ranks 3 and 8 hide it).
            let st = b.science.first().copied();
            let mut enabled = false;
            let mut owned = false;
            let mut hidden = false;
            match st {
                Some(st) if p.sciences_disabled.contains(&st) => {}
                Some(st) if p.sciences_hidden.contains(&st) => hidden = true,
                Some(st) => {
                    enabled = can_purchase(ctx, p, st);
                    owned = p.has_science(st);
                    hidden = !has_root_prereqs(ctx, p, st);
                }
                None => hidden = rank > 0,
            }
            if hidden {
                ranks[rank].push(None);
                continue;
            }
            // `processCommandUI`: the first science of the button that may
            // be bought, else the last one tried.
            let purchase = b
                .science
                .iter()
                .copied()
                .find(|&s| can_purchase(ctx, p, s))
                .or_else(|| b.science.last().copied())
                .filter(|&s| s != SCIENCE_INVALID);
            let image = images.find(fs, &b.button_image_name);
            // The button's own label, else its science's `DisplayName`
            // (the window's tooltip, `ScienceStore::getNameAndDescription`).
            let science_name = st
                .and_then(|s| ctx.sciences.find(s))
                .and_then(|si| si.name.as_deref())
                .and_then(|n| text.fetch(n));
            let label = text
                .fetch(&b.text_label)
                .or(science_name)
                .unwrap_or_else(|| label(ctx, text, button));
            ranks[rank].push(Some(ScienceButton {
                button,
                label,
                image,
                enabled,
                owned,
                cost: st.map_or(0, |s| purchase_cost(ctx, s)),
                border: b.border,
                purchase,
                tooltip: science_tooltip(b, ctx.sciences, |s| p.has_science(s), text),
            }));
        }
    }
    Some(Purchase { ranks })
}

/// `populateSpecialPowerShortcut` then `updateSpecialPowerShortcut`.
fn shortcuts(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
    text: &Text,
) -> Vec<Shortcut> {
    let mut out = Vec::new();
    let p = &ctx.players.players[player];
    if p.is_player_dead || p.observer {
        return out;
    }
    let Some(template) = p.template.map(|t| &ctx.player_templates.templates[t]) else {
        return out;
    };
    let count = usize::try_from(template.special_power_shortcut_button_count)
        .unwrap_or(0)
        .min(MAX_SHORTCUTS);
    if count == 0
        || template.special_power_shortcut_win_name.is_empty()
        || template.special_power_shortcut_command_set.is_empty()
    {
        return out;
    }
    let Some(set) = ctx
        .commands
        .find_set(&template.special_power_shortcut_command_set)
    else {
        return out;
    };
    let need_upgrade = option_bit("NEED_UPGRADE");
    let need_science = option_bit("NEED_SPECIAL_POWER_SCIENCE");
    let need_target = act::need_target();
    // `populateSpecialPowerShortcut`: the buttons shown, in order.
    let mut shown = Vec::new();
    for slot in 0..count {
        let Some(button) = ctx.commands.sets[set].buttons.get(slot).copied().flatten() else {
            continue;
        };
        let b = &ctx.commands.buttons[button];
        let p = &ctx.players.players[player];
        if b.options & need_upgrade != 0 {
            let upgrade = b.upgrade_template.and_then(|key| {
                ctx.upgrades
                    .templates
                    .iter()
                    .rposition(|u| u.name_key == key)
            });
            if let Some(u) = upgrade {
                let mask = 1u128 << ctx.upgrades.templates[u].mask_bit;
                if p.upgrades_completed & mask == 0 {
                    continue;
                }
            }
        }
        let mut image_from = button;
        if b.options & need_science != 0 {
            let Some(power) = b
                .special_power
                .as_deref()
                .and_then(|n| ctx.special_powers.find(n))
            else {
                continue;
            };
            if most_ready_source(list, ctx, player, Some(power.power_type)).is_none() {
                continue;
            }
            if power.required_science != SCIENCE_INVALID {
                if !p.has_science(power.required_science) {
                    continue;
                }
                // The images and text of the purchase button of the best
                // science the player has along the button's list.
                let best = b.science.iter().take_while(|&&s| p.has_science(s)).last();
                if let Some(&science) = best {
                    let Some(sets) = purchase_sets(ctx, player) else {
                        continue;
                    };
                    let found = sets.iter().zip(&RANK_SLOTS).find_map(|(&set, &slots)| {
                        ctx.commands.sets[set].buttons[..slots]
                            .iter()
                            .flatten()
                            .copied()
                            .find(|&c| {
                                kind_name(ctx, c) == "PURCHASE_SCIENCE"
                                    && ctx.commands.buttons[c].science.first() == Some(&science)
                            })
                    });
                    if let Some(c) = found {
                        image_from = c;
                    }
                }
            }
        } else if kind_name(ctx, button) == "SELECT_ALL_UNITS_OF_TYPE" {
            let Some(thing) = b.thing_template else {
                continue;
            };
            let any = player_objects(ctx, player)
                .into_iter()
                .any(|o| is_equivalent_to(ctx, thing, list.objects[o].template) && usable(list, o));
            if !any {
                continue;
            }
        }
        shown.push((button, image_from));
    }
    // `updateSpecialPowerShortcut`: no bar without a shortcut power or a
    // selection button.
    let selection_button = shown
        .iter()
        .any(|&(b, _)| kind_name(ctx, b) == "SELECT_ALL_UNITS_OF_TYPE");
    if !selection_button && most_ready_source(list, ctx, player, None).is_none() {
        return out;
    }
    for (button, image_from) in shown {
        let b = ctx.commands.buttons[button].clone();
        let power = b
            .special_power
            .as_deref()
            .and_then(|n| ctx.special_powers.find(n))
            .cloned();
        let (availability, action, ready) = match &power {
            Some(power) => {
                let source = most_ready_source(list, ctx, player, Some(power.power_type));
                let availability = match source {
                    None => Availability::Hidden,
                    Some(source) => shortcut_availability(list, ctx, source, button, power),
                };
                let source_id = source.map_or(INVALID_ID, |s| list.objects[s].id);
                let action = if b.options & need_target != 0 {
                    ShortcutAction::Target {
                        button,
                        source: source_id,
                    }
                } else {
                    ShortcutAction::Power {
                        power_id: power.id,
                        options: b.options,
                        source: source_id,
                    }
                };
                (
                    availability,
                    action,
                    count_ready(list, ctx, player, power.power_type),
                )
            }
            None if kind_name(ctx, button) == "SELECT_ALL_UNITS_OF_TYPE" => {
                let thing = b.thing_template.expect("checked when shown");
                let ids: Vec<ObjectId> = player_objects(ctx, player)
                    .into_iter()
                    .filter(|&o| is_equivalent_to(ctx, list.objects[o].template, thing))
                    .map(|o| list.objects[o].id)
                    .collect();
                // The thing's special power clock on the button is not
                // drawn (`findMostReadyShortcutSpecialPowerForThing`).
                let availability = if ids.is_empty() {
                    Availability::Hidden
                } else {
                    Availability::Available
                };
                (availability, ShortcutAction::SelectAll { ids }, 0)
            }
            None => continue,
        };
        if availability == Availability::Hidden {
            continue;
        }
        let image_name = ctx.commands.buttons[image_from].button_image_name.clone();
        let from = (image_from != button).then(|| &ctx.commands.buttons[image_from]);
        let tooltip = shortcut_tooltip(&b, from, text);
        out.push(Shortcut {
            button,
            action,
            label: label(ctx, text, image_from),
            image: images.find(fs, &image_name),
            availability,
            ready,
            border: b.border,
            tooltip,
        });
    }
    out
}

/// `getCommandAvailability` for a shortcut button against its source: the
/// object's general states, then the power's charge.
fn shortcut_availability(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    source: usize,
    button: usize,
    power: &SpecialPowerTemplate,
) -> Availability {
    let general = act::command_availability(list, ctx, source, button);
    if general != Availability::Available {
        return general;
    }
    match act::percent_ready(list, ctx, source, &power.name) {
        Some(p) if p < 1.0 => Availability::NotReady(p.clamp(0.0, 1.0)),
        _ => Availability::Available,
    }
}

/// The local player's general, as the logic stands.
pub fn build(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
    text: &Text,
) -> Option<Generals> {
    let p = ctx.players.players.get(player)?;
    let (rank, points) = (p.rank_level, p.science_purchase_points);
    let active = !p.is_player_dead && !p.observer;
    let span = p.level_up.wrapping_sub(p.level_down);
    let progress = p
        .skill_points
        .wrapping_sub(p.level_down)
        .wrapping_mul(100)
        .checked_div(span)
        .unwrap_or(0);
    let title = text
        .fetch(format!("SCIENCE:Rank{rank}").as_bytes())
        .unwrap_or_else(|| format!("RANK {rank}"));
    let purchase = purchase(ctx, player, images, fs, text);
    let shortcuts = shortcuts(list, ctx, player, images, fs, text);
    Some(Generals {
        rank,
        points,
        progress,
        active,
        title,
        purchase,
        shortcuts,
    })
}

/// `MSG_PURCHASE_SCIENCE` for a purchase button.
pub fn purchase_message(button: &ScienceButton, player: usize) -> Option<GameMessage> {
    let st = button.purchase?;
    let mut m = GameMessage::new(MSG_PURCHASE_SCIENCE, player as i32);
    m.append_integer_argument(st as i32);
    Some(m)
}

/// The message of a shortcut that needs no target.
pub fn shortcut_message(shortcut: &Shortcut, player: usize) -> Option<GameMessage> {
    match &shortcut.action {
        ShortcutAction::Power {
            power_id,
            options,
            source,
        } => {
            let mut m = GameMessage::new(crate::context::MSG_DO_SPECIAL_POWER, player as i32);
            m.append_integer_argument(*power_id as i32);
            m.append_integer_argument(*options as i32);
            m.append_object_id_argument(*source);
            Some(m)
        }
        ShortcutAction::SelectAll { ids } => {
            let mut m = GameMessage::new(MSG_CREATE_SELECTED_GROUP, player as i32);
            m.append_boolean_argument(true);
            for &id in ids {
                m.append_object_id_argument(id);
            }
            Some(m)
        }
        ShortcutAction::Target { .. } => None,
    }
}

/// Whether the object has a special power update whose destination the
/// player steers afterwards (`findSpecialPowerWithOverridableDestination`):
/// the particle uplink cannon and the spectre gunship.
pub fn has_overridable_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> bool {
    (0..list.objects[object].modules.len()).any(|m| {
        matches!(
            module_data(list, ctx, object, m),
            Some(ModuleData::ParticleUplinkCannonUpdate(_) | ModuleData::SpectreGunshipUpdate(_))
        )
    })
}

/// Where the general's parts are on the screen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Layout {
    /// The button that opens and closes the purchase window.
    pub toggle: Option<[f32; 4]>,
    pub shortcuts: Vec<[f32; 4]>,
    /// The window, its exit button and its science slots by rank.
    pub window: Option<[f32; 4]>,
    pub exit: Option<[f32; 4]>,
    pub sciences: [Vec<[f32; 4]>; 3],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Toggle,
    Shortcut(usize),
    Exit,
    Science(usize, usize),
    Window,
}

const SHORTCUT: f32 = 48.0;
const SLOT: f32 = 52.0;
const GAP: f32 = 6.0;
const ROW_COLUMNS: [usize; 3] = [4, 5, 4];

pub fn layout(g: &Generals, open: bool, width: f32, _height: f32) -> Layout {
    let mut l = Layout {
        toggle: g
            .purchase
            .as_ref()
            .map(|_| [width - 150.0, 4.0, 142.0, 22.0]),
        ..Layout::default()
    };
    l.shortcuts = (0..g.shortcuts.len())
        .map(|i| {
            [
                width - SHORTCUT - 8.0,
                34.0 + i as f32 * (SHORTCUT + 4.0),
                SHORTCUT,
                SHORTCUT,
            ]
        })
        .collect();
    if let (true, Some(purchase)) = (open, &g.purchase) {
        let w = 5.0 * (SLOT + GAP) + GAP + 70.0;
        let x0 = ((width - w) / 2.0).max(0.0);
        let y0 = 40.0;
        let mut y = y0 + 54.0;
        for (rank, row) in purchase.ranks.iter().enumerate() {
            let columns = ROW_COLUMNS[rank];
            let rows = row.len().div_ceil(columns);
            let indent = (5 - columns) as f32 * (SLOT + GAP) / 2.0;
            l.sciences[rank] = (0..row.len())
                .map(|i| {
                    let (c, r) = (i % columns, i / columns);
                    [
                        x0 + 70.0 + GAP + indent + c as f32 * (SLOT + GAP),
                        y + r as f32 * (SLOT + GAP),
                        SLOT,
                        SLOT,
                    ]
                })
                .collect();
            y += rows as f32 * (SLOT + GAP) + 8.0;
        }
        let h = y - y0 + 26.0;
        l.exit = Some([x0 + w - 70.0, y0 + h - 26.0, 62.0, 20.0]);
        l.window = Some([x0, y0, w, h]);
    }
    l
}

fn inside(r: &[f32; 4], p: [f32; 2]) -> bool {
    p[0] >= r[0] && p[0] < r[0] + r[2] && p[1] >= r[1] && p[1] < r[1] + r[3]
}

pub fn hit(l: &Layout, p: [f32; 2]) -> Option<Hit> {
    if l.toggle.as_ref().is_some_and(|r| inside(r, p)) {
        return Some(Hit::Toggle);
    }
    if let Some(i) = l.shortcuts.iter().position(|r| inside(r, p)) {
        return Some(Hit::Shortcut(i));
    }
    if l.exit.as_ref().is_some_and(|r| inside(r, p)) {
        return Some(Hit::Exit);
    }
    for (rank, slots) in l.sciences.iter().enumerate() {
        if let Some(i) = slots.iter().position(|r| inside(r, p)) {
            return Some(Hit::Science(rank, i));
        }
    }
    l.window
        .as_ref()
        .is_some_and(|r| inside(r, p))
        .then_some(Hit::Window)
}

fn fit(label: &str, chars: usize) -> String {
    label.to_uppercase().chars().take(chars).collect()
}

/// A shortcut that is not ready: `getCommandAvailability`'s
/// `GadgetButtonDrawInverseClock` in `BuildUpClockColor` over what is left
/// to charge, as the command bar draws it; retail writes no percentage.
fn clock(frame: &mut HudFrame, r: [f32; 4], done: f32) {
    // `Int percent = getPercentReady() * 100`.
    let percent = (done * 100.0) as i32;
    frame.remaining_rect_clock(r, percent, [0.0, 0.0, 0.0, 160.0 / 255.0]);
}

fn button_face(
    frame: &mut HudFrame,
    r: [f32; 4],
    image: Option<&ImageRef>,
    label: &str,
    lit: bool,
) {
    let [x, y, w, h] = r;
    frame.rect(x, y, w, h, [0.16, 0.18, 0.22, 1.0]);
    let tint = if lit {
        [1.0; 4]
    } else {
        [0.35, 0.35, 0.35, 1.0]
    };
    match image {
        Some(image) => frame.image(image, x, y, w, h, tint),
        None => {
            let c = if lit { 0.9 } else { 0.45 };
            let chars = ((w - 4.0) / 6.0) as usize;
            frame.text(x + 3.0, y + 4.0, 1.0, &fit(label, chars), [c, c, c, 1.0]);
            let rest: String = label
                .to_uppercase()
                .chars()
                .skip(chars)
                .take(chars)
                .collect();
            frame.text(x + 3.0, y + 14.0, 1.0, &rest, [c, c, c, 1.0]);
        }
    }
}

pub fn draw(frame: &mut HudFrame, g: &Generals, l: &Layout, hover: Option<Hit>) {
    if let Some([x, y, w, h]) = l.toggle {
        // The general's button, lit while points wait (`m_genStarOn`).
        let lit = g.points > 0;
        frame.rect(x, y, w, h, [0.05, 0.06, 0.08, 0.85]);
        let outline = if hover == Some(Hit::Toggle) {
            [1.0, 1.0, 0.6, 1.0]
        } else if lit {
            [1.0, 0.85, 0.3, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(x, y, w, h, 1.0, outline);
        let text = format!("GENERAL R{} +{}", g.rank, g.points);
        let c = if lit {
            [1.0, 0.85, 0.3, 1.0]
        } else {
            [0.8, 0.85, 0.9, 1.0]
        };
        frame.text(x + 6.0, y + 7.0, 1.0, &text, c);
    }
    for (i, (s, &r)) in g.shortcuts.iter().zip(&l.shortcuts).enumerate() {
        button_face(frame, r, s.image.as_ref(), &s.label, s.enabled());
        if let Availability::NotReady(done) = s.availability {
            clock(frame, r, done);
        }
        if s.ready > 1 {
            // `drawSpecialPowerShortcutMultiplierText`, top left.
            let text = s.ready.to_string();
            frame.rect(
                r[0],
                r[1],
                HudFrame::text_width(&text, 1.0) + 4.0,
                11.0,
                [0.0, 0.0, 0.0, 0.7],
            );
            frame.text(r[0] + 2.0, r[1] + 2.0, 1.0, &text, [1.0; 4]);
        }
        let outline = if hover == Some(Hit::Shortcut(i)) && s.enabled() {
            [1.0, 1.0, 0.6, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(r[0], r[1], r[2], r[3], 1.0, outline);
    }
    let (Some(purchase), Some([x, y, w, h])) = (&g.purchase, l.window) else {
        return;
    };
    frame.rect(x, y, w, h, [0.05, 0.06, 0.09, 0.92]);
    frame.frame(x, y, w, h, 1.0, [0.55, 0.6, 0.7, 0.9]);
    frame.text(
        x + 8.0,
        y + 6.0,
        1.5,
        &fit(&g.title, 40),
        [0.9, 0.92, 1.0, 1.0],
    );
    // `StaticTextRankPointsAvailable`.
    let points = format!("POINTS {}", g.points);
    let pw = HudFrame::text_width(&points, 1.5);
    frame.text(
        x + w - pw - 8.0,
        y + 6.0,
        1.5,
        &points,
        [1.0, 0.85, 0.3, 1.0],
    );
    // `ProgressBarExperience`.
    let (bx, by, bw) = (x + 8.0, y + 26.0, w - 16.0);
    frame.rect(bx, by, bw, 8.0, [0.0, 0.0, 0.0, 0.8]);
    frame.rect(
        bx,
        by,
        bw * (g.progress.clamp(0, 100) as f32 / 100.0),
        8.0,
        [0.3, 0.7, 1.0, 1.0],
    );
    for (rank, (row, rects)) in purchase.ranks.iter().zip(&l.sciences).enumerate() {
        if let Some(first) = rects.first() {
            let name = ["RANK 1", "RANK 3", "RANK 5"][rank];
            frame.text(x + 8.0, first[1] + 4.0, 1.0, name, [0.7, 0.75, 0.85, 1.0]);
        }
        for (slot, (button, &r)) in row.iter().zip(rects).enumerate() {
            let Some(b) = button else {
                continue;
            };
            button_face(frame, r, b.image.as_ref(), &b.label, b.enabled || b.owned);
            let outline = if b.owned {
                [0.4, 1.0, 0.45, 1.0]
            } else if hover == Some(Hit::Science(rank, slot)) && b.enabled {
                [1.0, 1.0, 0.6, 1.0]
            } else if b.enabled {
                [1.0, 0.85, 0.3, 1.0]
            } else {
                [0.35, 0.4, 0.5, 1.0]
            };
            frame.frame(r[0], r[1], r[2], r[3], 1.0, outline);
            if !b.owned && b.cost > 0 {
                let text = b.cost.to_string();
                let tw = HudFrame::text_width(&text, 1.0);
                frame.rect(
                    r[0] + r[2] - tw - 4.0,
                    r[1] + r[3] - 11.0,
                    tw + 4.0,
                    11.0,
                    [0.0, 0.0, 0.0, 0.7],
                );
                frame.text(
                    r[0] + r[2] - tw - 2.0,
                    r[1] + r[3] - 9.0,
                    1.0,
                    &text,
                    [1.0, 0.85, 0.3, 1.0],
                );
            }
        }
    }
    if let Some([ex, ey, ew, eh]) = l.exit {
        frame.rect(ex, ey, ew, eh, [0.16, 0.18, 0.22, 1.0]);
        let c = if hover == Some(Hit::Exit) {
            [1.0, 1.0, 0.6, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(ex, ey, ew, eh, 1.0, c);
        frame.text(ex + 14.0, ey + 6.0, 1.0, "CLOSE", [0.9; 4]);
    }
}

/// What a press on the general's UI does.
#[derive(Debug, Clone, PartialEq)]
pub enum Press {
    Nothing,
    Send(GameMessage),
    /// A shortcut needing a target: its target mode, and its label.
    Target(crate::context::Pending, String),
}

/// The window's open state and the layout last drawn.
#[derive(Debug, Clone, Default)]
pub struct Ui {
    /// `showPurchaseScience` / `hidePurchaseScience`.
    pub open: bool,
    pub layout: Layout,
    pub star: StarFlash,
    /// The button held down.
    pub pressed: Option<Hit>,
}

/// The general's button flash: `ControlBar`'s `m_genStarFlash` and
/// `m_lastFlashedAtPointValue`, both set by `ControlBar::reset`.
#[derive(Debug, Clone)]
pub struct StarFlash {
    pub flash: bool,
    last_flashed_at: i32,
    /// The rank and points last seen, to raise the change events.
    seen: Option<(i32, i32)>,
    /// The change events' `setGroup("ControlBarArrow")`, owed: raised
    /// when the points are not below the value last flashed at.
    pub arrow: bool,
}

impl Default for StarFlash {
    fn default() -> Self {
        Self {
            flash: true,
            last_flashed_at: -1,
            seen: None,
            arrow: false,
        }
    }
}

impl StarFlash {
    /// `onPlayerRankChanged` and `onPlayerSciencePurchasePointsChanged`
    /// set the flash; `getStarImage` (each `ControlBar::update`) clears it
    /// once the points run out or fall below the value it last flashed at,
    /// and while it flashes the button shows `GeneralButtonHightlited`
    /// for the frames past half a second in each second. Whether it shows
    /// that image now.
    pub fn update(&mut self, rank: i32, points: i32, frame: u32) -> bool {
        if self.seen.is_some_and(|seen| seen != (rank, points)) {
            // `!(m_lastFlashedAtPointValue > points)`.
            if self.last_flashed_at <= points {
                self.arrow = true;
            }
            self.flash = true;
        }
        self.seen = Some((rank, points));
        if self.last_flashed_at > points || points <= 0 {
            self.flash = false;
        } else {
            self.last_flashed_at = points;
        }
        self.flash && frame % LOGICFRAMES_PER_SECOND > LOGICFRAMES_PER_SECOND / 2
    }
}

const LOGICFRAMES_PER_SECOND: u32 = 30;

impl Ui {
    pub fn hit(&self, p: [f32; 2]) -> Option<Hit> {
        hit(&self.layout, p)
    }

    /// `processCommandUI` for a purchase or shortcut button, which a
    /// disabled window ignores; the toggle and `ButtonExit` show and hide
    /// the window.
    pub fn press(&mut self, g: Option<&Generals>, hit: Hit, player: usize) -> Press {
        let Some(g) = g else {
            return Press::Nothing;
        };
        match hit {
            Hit::Toggle => {
                self.open = !self.open;
                if self.open {
                    // `showPurchaseScience`.
                    self.star.flash = false;
                }
                Press::Nothing
            }
            Hit::Exit => {
                self.open = false;
                Press::Nothing
            }
            Hit::Science(rank, slot) => {
                let button = g
                    .purchase
                    .as_ref()
                    .and_then(|p| p.ranks[rank].get(slot))
                    .and_then(Option::as_ref)
                    .filter(|b| b.enabled);
                match button.and_then(|b| purchase_message(b, player)) {
                    Some(m) => Press::Send(m),
                    None => Press::Nothing,
                }
            }
            Hit::Shortcut(i) => {
                let Some(s) = g.shortcuts.get(i).filter(|s| s.enabled()) else {
                    return Press::Nothing;
                };
                match &s.action {
                    ShortcutAction::Target { button, source } => Press::Target(
                        crate::context::Pending {
                            button: *button,
                            source: *source,
                        },
                        s.label.to_uppercase(),
                    ),
                    _ => shortcut_message(s, player).map_or(Press::Nothing, Press::Send),
                }
            }
            Hit::Window => Press::Nothing,
        }
    }

    /// `GeneralsExpPoints.wnd` as `populatePurchaseScience` fills it: the
    /// title (`SCIENCE:Rank%d`), the points, the experience bar, and each
    /// rank's buttons in their windows, hidden where the command set has
    /// none. A button is drawn as `W3DGadgetPushButtonImageDraw` draws a
    /// command button: its image, in grey while disabled unless the
    /// science is had (`WIN_STATUS_ALWAYS_COLOR`), its border a pixel
    /// outside it.
    #[allow(clippy::too_many_arguments)]
    fn draw_window(
        &mut self,
        frame: &mut HudFrame,
        g: &Generals,
        purchase: &Purchase,
        window: &crate::wnd::Layout,
        chrome: &crate::chrome::Chrome,
        width: f32,
        height: f32,
        cursor: [f32; 2],
    ) {
        let mut w = window.clone();
        if let (Some((image, size)), Some(s)) = (chrome.power_purchase, w.state_of("GenExpParent"))
        {
            s.enabled_image = Some(image);
            s.size = Some([size[0] as i32, size[1] as i32]);
        }
        if let Some(s) = w.state_of("StaticTextTitle") {
            s.text = Some(g.title.clone());
        }
        if let Some(s) = w.state_of("StaticTextRankPointsAvailable") {
            s.text = Some(g.points.to_string());
        }
        if let Some(s) = w.state_of("ProgressBarExperience") {
            s.value = g.progress.clamp(0, 100);
        }
        let mut buttons = Vec::new();
        for (rank, row) in purchase.ranks.iter().enumerate() {
            let number = [1, 3, 8][rank];
            self.layout.sciences[rank] = vec![[0.0; 4]; row.len()];
            for (slot, button) in row.iter().enumerate() {
                let name = format!("ButtonRank{number}Number{slot}");
                let Some(i) = w.find(&name) else { continue };
                // The buttons are drawn below, over the window.
                w.state[i].hidden = Some(true);
                if let Some(b) = button {
                    let r = w.rect(i, width, height);
                    self.layout.sciences[rank][slot] = r;
                    buttons.push((r, b, Hit::Science(rank, slot)));
                }
            }
        }
        let parent = w.find("GenExpParent").map(|i| w.rect(i, width, height));
        self.layout.window = parent;
        self.layout.exit = w.find("ButtonExit").map(|i| w.rect(i, width, height));
        // The exit shows its pushed image while held.
        if self.pressed == Some(Hit::Exit) {
            w.pressed = w.find("ButtonExit");
        }
        w.draw(frame, width, height, cursor);
        for (r, b, hit) in buttons {
            let [bx, by, bw, bh] = r;
            match &b.image {
                Some(image) if !b.enabled && !b.owned => {
                    frame.image_grayscale(image, bx, by, bw, bh)
                }
                // `W3DGadgetPushButtonImageDraw`: a disabled button
                // `WIN_STATUS_ALWAYS_COLOR` keeps its colour at 0x90 of
                // each channel (`colorMultiplier = 0xff909090`).
                Some(image) if !b.enabled => {
                    let c = 144.0 / 255.0;
                    frame.image(image, bx, by, bw, bh, [c, c, c, 1.0])
                }
                Some(image) => frame.image(image, bx, by, bw, bh, [1.0; 4]),
                None => frame.text(bx + 2.0, by + 2.0, 1.0, &fit(&b.label, 9), [0.9; 4]),
            }
            if let Some(c) = chrome.button_border(b.border) {
                frame.frame(bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0, 1.0, c);
            }
            // `WIN_STATUS_USE_OVERLAY_STATES` (`ControlBar::init`).
            let on = inside(&r, cursor);
            let held = self.pressed == Some(hit);
            crate::controlbar::overlay_states(frame, chrome, r, b.enabled, on, held);
        }
    }

    /// Lays the UI out for this frame and draws it.
    pub fn draw(
        &mut self,
        frame: &mut HudFrame,
        g: Option<&Generals>,
        width: f32,
        height: f32,
        cursor: [f32; 2],
        chrome: Option<&crate::chrome::Chrome>,
    ) {
        let Some(g) = g else {
            self.layout = Layout::default();
            return;
        };
        if g.purchase.is_none() {
            self.open = false;
        }
        self.layout = layout(g, self.open, width, height);
        let Some(chrome) = chrome else {
            let hover = hit(&self.layout, cursor);
            draw(frame, g, &self.layout, hover);
            return;
        };
        // In the control bar's frame: the general's button is the bar's
        // `ButtonGeneral` (drawn with the bar), and each shortcut sits in
        // its `ButtonCommandN` over its tray, as the player template's
        // shortcut window places them.
        self.layout.toggle = g
            .purchase
            .as_ref()
            .and_then(|_| chrome.rect("ButtonGeneral", width, height));
        let mut trays = Vec::new();
        self.layout.shortcuts = (0..g.shortcuts.len())
            .map(|i| match chrome.shortcut(i, width, height) {
                Some((tray, image, button)) => {
                    trays.push((tray, image));
                    button
                }
                None => [0.0; 4],
            })
            .collect();
        for (r, image) in &trays {
            if let Some(image) = image {
                frame.image(image, r[0], r[1], r[2], r[3], [1.0; 4]);
            }
        }
        for (s, &r) in g.shortcuts.iter().zip(&self.layout.shortcuts) {
            if r[2] <= 0.0 {
                continue;
            }
            let tint = if s.enabled() || matches!(s.availability, Availability::NotReady(_)) {
                [1.0; 4]
            } else {
                [0.45, 0.45, 0.45, 1.0]
            };
            if let Some(image) = &s.image {
                frame.image(image, r[0], r[1], r[2], r[3], tint);
            }
            if let Availability::NotReady(done) = s.availability {
                clock(frame, r, done);
            }
            // `W3DGadgetPushButtonImageDraw`: the border after the clock,
            // enabled or not.
            if let Some(c) = chrome.button_border(s.border) {
                frame.frame(r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0, 1.0, c);
            }
        }
        // The shortcuts' overlay states (`WIN_STATUS_USE_OVERLAY_STATES`).
        for (i, (s, &r)) in g.shortcuts.iter().zip(&self.layout.shortcuts).enumerate() {
            if r[2] > 0.0 {
                let held = self.pressed == Some(Hit::Shortcut(i));
                crate::controlbar::overlay_states(
                    frame,
                    chrome,
                    r,
                    s.enabled(),
                    inside(&r, cursor),
                    held,
                );
            }
        }
        if let (true, Some(purchase), Some(window)) =
            (self.open, &g.purchase, chrome.exp_points.as_ref())
        {
            self.draw_window(frame, g, purchase, window, chrome, width, height, cursor);
            return;
        }
        let hover = hit(&self.layout, cursor);
        let purchase_only = Layout {
            toggle: None,
            shortcuts: Vec::new(),
            ..self.layout.clone()
        };
        let none = Generals {
            shortcuts: Vec::new(),
            ..g.clone()
        };
        draw(frame, &none, &purchase_only, hover);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_patch_strings_fill_only_labels_the_game_lacks() {
        let game = GameText::load_str(b"GUI:Back\n\"BACK\"\nEND\n");
        let patch = GameText::load_str(
            b"GUI:CustomMission\n\"CUSTOM MISSION\"\nEND\n\nGUI:Back\n\"PATCHED\"\nEND\n",
        );
        let text = Text(game.clone(), Some(patch));
        assert_eq!(
            text.fetch(b"GUI:CustomMission").as_deref(),
            Some("CUSTOM MISSION")
        );
        assert_eq!(text.fetch_shown(b"GUI:CustomMission"), "CUSTOM MISSION");
        // The game's own string wins over the patch's.
        assert_eq!(text.fetch(b"GUI:Back").as_deref(), Some("BACK"));
        // Without the patch 1.04's stand-in shows.
        let plain = Text(game, None);
        assert_eq!(plain.fetch(b"GUI:CustomMission"), None);
        assert!(plain
            .fetch_shown(b"GUI:CustomMission")
            .starts_with("MISSING"));
        // Neither has it: the stand-in.
        assert!(text.fetch_shown(b"GUI:Nowhere").starts_with("MISSING"));
    }

    fn command_button(science: Vec<ScienceType>) -> iron_dunes_data::command::CommandButton {
        iron_dunes_data::command::CommandButton {
            name: b"Command_Test".to_vec(),
            command: 0,
            options: 0,
            thing_template: None,
            upgrade_template: None,
            weapon_slot: 0,
            max_shots_to_fire: 0x7fff_ffff,
            science,
            special_power: None,
            text_label: Vec::new(),
            description_label: Vec::new(),
            purchased_label: Vec::new(),
            conflicting_label: Vec::new(),
            button_image_name: Vec::new(),
            cursor_name: Vec::new(),
            invalid_cursor_name: Vec::new(),
            border: 0,
            radius_cursor: 0,
            unit_specific_sound: Vec::new(),
        }
    }

    /// A science with several levels shows the first the player lacks,
    /// else the last, by `ScienceStore`'s name and description; a button
    /// without a science or a label has no tooltip; the cost shows only
    /// when there is one.
    #[test]
    fn a_science_tooltip_shows_the_first_level_not_had() {
        use iron_dunes_data::science::{ScienceInfo, ScienceStore};
        let text = Text(
            GameText::load_str(
                b"SCIENCE:A\n\"A1\"\nEND\n\nSCIENCE:B\n\"B2\"\nEND\n\n\
                  SCIENCE:DA\n\"desc a\"\nEND\n\nSCIENCE:DB\n\"desc b\"\nEND\n\n\
                  TOOLTIP:ScienceCost\n\"Cost: %d\"\nEND\n",
            ),
            None,
        );
        let info = |science, name: &[u8], description: &[u8], cost| ScienceInfo {
            science,
            name: Some(name.to_vec()),
            description: Some(description.to_vec()),
            purchase_point_cost: cost,
            ..ScienceInfo::default()
        };
        let store = ScienceStore {
            sciences: vec![
                info(1, b"SCIENCE:A", b"SCIENCE:DA", 1),
                info(2, b"SCIENCE:B", b"SCIENCE:DB", 0),
            ],
        };
        assert_eq!(
            science_tooltip(&command_button(Vec::new()), &store, |_| false, &text),
            None
        );
        let b = command_button(vec![1, 2]);
        let tip = science_tooltip(&b, &store, |_| false, &text).unwrap();
        assert_eq!(
            (
                tip.name.as_str(),
                tip.description.as_str(),
                tip.cost.as_deref()
            ),
            ("A1", "desc a", Some("Cost: 1"))
        );
        let tip = science_tooltip(&b, &store, |s| s == 1, &text).unwrap();
        assert_eq!((tip.name.as_str(), tip.cost), ("B2", None));
        let tip = science_tooltip(&b, &store, |_| true, &text).unwrap();
        assert_eq!(tip.description, "desc b");
    }

    /// A science power's shortcut takes the purchase button's
    /// `ConflictingLabel` and `DescriptLabel` when it has them
    /// (`copyButtonTextFrom`), else keeps its own.
    #[test]
    fn a_shortcut_tooltip_takes_its_purchase_buttons_text() {
        let text = Text(
            GameText::load_str(
                b"CONTROLBAR:Own\n\"OWN\"\nEND\n\nCONTROLBAR:OwnDesc\n\"own desc\"\nEND\n\n\
                  CONTROLBAR:Short\n\"SHORT\"\nEND\n\nCONTROLBAR:BuyDesc\n\"buy desc\"\nEND\n",
            ),
            None,
        );
        let mut own = command_button(vec![1]);
        own.text_label = b"CONTROLBAR:Own".to_vec();
        own.description_label = b"CONTROLBAR:OwnDesc".to_vec();
        let tip = shortcut_tooltip(&own, None, &text).unwrap();
        assert_eq!(
            (tip.name.as_str(), tip.description.as_str()),
            ("OWN", "own desc")
        );
        let mut buy = command_button(vec![1]);
        buy.description_label = b"CONTROLBAR:BuyDesc".to_vec();
        let tip = shortcut_tooltip(&own, Some(&buy), &text).unwrap();
        assert_eq!(
            (tip.name.as_str(), tip.description.as_str()),
            ("OWN", "buy desc")
        );
        buy.conflicting_label = b"CONTROLBAR:Short".to_vec();
        let tip = shortcut_tooltip(&own, Some(&buy), &text).unwrap();
        assert_eq!(tip.name, "SHORT");
    }

    /// Every purchase-science button of every general's three command
    /// sets shows its science's name and description in its tooltip, as
    /// `populateBuildTooltipLayout` takes them from `ScienceStore`, had or
    /// not. Run with `IRON_DUNES_MOD_DIR` set for ShockWave's.
    #[test]
    fn each_promotion_button_names_and_describes_its_science() {
        use iron_dunes_tools::headless::{load_game_data, InstallPaths};
        let Ok(paths) = InstallPaths::from_env() else {
            eprintln!("skipped: set IRON_DUNES_INSTALL to a Zero Hour 1.04 directory");
            return;
        };
        let mut fs = paths.open_file_system().expect("file system");
        let data = load_game_data(&mut fs).expect("game data");
        let text = Text::load(&mut fs);
        let mut checked = 0;
        for t in &data.player_templates.templates {
            for set in [
                &t.purchase_science_command_set_rank1,
                &t.purchase_science_command_set_rank3,
                &t.purchase_science_command_set_rank8,
            ] {
                let Some(set) = data.commands.find_set(set) else {
                    continue;
                };
                for &b in data.commands.sets[set].buttons.iter().flatten() {
                    let button = &data.commands.buttons[b];
                    // A science without a `DisplayName` (the fake MOAB
                    // command, there for its images) shows an empty name
                    // in retail too.
                    let named = |s: &ScienceType| {
                        data.sciences.find(*s).is_some_and(|si| si.name.is_some())
                    };
                    if button.science.is_empty() || !button.science.iter().all(named) {
                        continue;
                    }
                    let name = String::from_utf8_lossy(&button.name);
                    for had in [false, true] {
                        let tip = science_tooltip(button, &data.sciences, |_| had, &text)
                            .expect("a science button has a tooltip");
                        assert!(
                            !tip.name.is_empty() && !tip.name.starts_with("MISSING"),
                            "{name}: name {:?}",
                            tip.name
                        );
                        assert!(
                            !tip.description.is_empty() && !tip.description.starts_with("MISSING"),
                            "{name}: description {:?}",
                            tip.description
                        );
                    }
                    checked += 1;
                }
            }
        }
        assert!(checked > 20, "only {checked} science buttons");
    }

    fn generals(shortcuts: usize, purchase: bool) -> Generals {
        let science = ScienceButton {
            button: 0,
            label: "PALADIN".into(),
            image: None,
            enabled: true,
            owned: false,
            cost: 1,
            border: 0,
            purchase: Some(7),
            tooltip: None,
        };
        let shortcut = Shortcut {
            button: 1,
            action: ShortcutAction::Power {
                power_id: 3,
                options: 0,
                source: 9,
            },
            label: "DRONE".into(),
            image: None,
            availability: Availability::NotReady(0.25),
            ready: 0,
            border: 0,
            tooltip: None,
        };
        Generals {
            rank: 1,
            points: 1,
            progress: 40,
            active: true,
            title: "Brigadier General".into(),
            purchase: purchase.then(|| Purchase {
                ranks: [
                    vec![Some(science.clone()), None, Some(science.clone()), None],
                    vec![Some(science.clone()); 15],
                    vec![None, None, None, Some(science)],
                ],
            }),
            shortcuts: vec![shortcut; shortcuts],
        }
    }

    #[test]
    fn the_window_lays_out_every_slot_and_hits_them() {
        let g = generals(3, true);
        let l = layout(&g, true, 1280.0, 800.0);
        assert_eq!(l.sciences[0].len(), 4);
        assert_eq!(l.sciences[1].len(), 15);
        assert_eq!(l.sciences[2].len(), 4);
        let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(
            hit(&l, centre(l.sciences[1][14])),
            Some(Hit::Science(1, 14))
        );
        assert_eq!(hit(&l, centre(l.sciences[2][3])), Some(Hit::Science(2, 3)));
        assert_eq!(hit(&l, centre(l.exit.unwrap())), Some(Hit::Exit));
        assert_eq!(hit(&l, centre(l.shortcuts[2])), Some(Hit::Shortcut(2)));
        assert_eq!(hit(&l, centre(l.toggle.unwrap())), Some(Hit::Toggle));
        // Rank 3's three rows sit below rank 1 and above rank 8.
        assert!(l.sciences[1][10][1] > l.sciences[1][0][1]);
        assert!(l.sciences[2][0][1] > l.sciences[1][14][1]);
        // Closed, only the toggle and the shortcuts take clicks.
        let closed = layout(&g, false, 1280.0, 800.0);
        assert!(closed.window.is_none());
        assert_eq!(hit(&closed, centre(l.sciences[1][0])), None);
    }

    #[test]
    fn without_purchase_sets_there_is_no_toggle() {
        let l = layout(&generals(0, false), true, 1280.0, 800.0);
        assert!(l.toggle.is_none() && l.window.is_none());
    }

    #[test]
    fn messages_carry_retail_arguments() {
        let g = generals(1, true);
        let b = g.purchase.as_ref().unwrap().ranks[0][0].clone().unwrap();
        let m = purchase_message(&b, 2).unwrap();
        assert_eq!(m.kind, MSG_PURCHASE_SCIENCE);
        let m = shortcut_message(&g.shortcuts[0], 2).unwrap();
        assert_eq!(m.kind, crate::context::MSG_DO_SPECIAL_POWER);
        assert!(!g.shortcuts[0].enabled());
    }

    #[test]
    fn the_general_button_flashes_while_points_wait() {
        let mut star = StarFlash::default();
        // No points: no flash.
        assert!(!star.update(1, 0, 20));
        assert!(!star.flash);
        // A point arrives: the second half of each second is lit.
        assert!(star.update(1, 1, 20));
        assert!(!star.update(1, 1, 10));
        // Opening the window stops it until the points change again.
        star.flash = false;
        assert!(!star.update(1, 1, 20));
        assert!(star.update(2, 2, 50));
    }

    #[test]
    fn presses_open_buy_and_ignore_what_is_not_ready() {
        let mut g = generals(2, true);
        let mut ui = Ui::default();
        assert_eq!(ui.press(Some(&g), Hit::Toggle, 1), Press::Nothing);
        assert!(ui.open);
        match ui.press(Some(&g), Hit::Science(0, 0), 1) {
            Press::Send(m) => assert_eq!(m.kind, MSG_PURCHASE_SCIENCE),
            other => panic!("{other:?}"),
        }
        // A hidden slot and a charging shortcut do nothing.
        assert_eq!(ui.press(Some(&g), Hit::Science(0, 1), 1), Press::Nothing);
        assert_eq!(ui.press(Some(&g), Hit::Shortcut(0), 1), Press::Nothing);
        g.shortcuts[1].availability = Availability::Available;
        g.shortcuts[1].action = ShortcutAction::Target {
            button: 5,
            source: 9,
        };
        match ui.press(Some(&g), Hit::Shortcut(1), 1) {
            Press::Target(p, _) => assert_eq!((p.button, p.source), (5, 9)),
            other => panic!("{other:?}"),
        }
        ui.press(Some(&g), Hit::Exit, 1);
        assert!(!ui.open);
    }
}
