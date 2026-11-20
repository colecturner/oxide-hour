//! `play`'s command bar, as `ControlBar` shows it for the selected object:
//! its command set's buttons (with the game's button images), greyed where
//! `ControlBar::getCommandAvailability` would restrict them, and a
//! factory's production queue with each entry's progress. The worker
//! thread builds a [`Bar`] from the logic's state through the read-only
//! `iron_dunes_logic::client` queries; the window lays it out, draws it and
//! turns clicks into the `GameMessage`s a replay records.

use crate::chrome::{Chrome, Look};
use crate::hud::{HudFrame, HudTexture, ImageRef};
use iron_dunes_data::command::{GUI_COMMAND_NAMES, MAX_COMMANDS_PER_SET};
use iron_dunes_data::module::ModuleData;
use iron_dunes_data::science::SCIENCE_INVALID;
use iron_dunes_formats::ini::{ini_directory_files, LoadType};
use iron_dunes_formats::texture;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::client;
use iron_dunes_logic::client_action::{self, Availability};
use iron_dunes_logic::command_list::GameMessage;
use iron_dunes_logic::object::{
    NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use std::collections::HashMap;

/// `MAX_BUILD_QUEUE_BUTTONS`.
pub const MAX_BUILD_QUEUE: usize = 9;

/// The slot of `UnderConstructionWindow`'s `ButtonCancelConstruction`.
pub const CANCEL_SLOT: usize = usize::MAX;

/// The slot of `OCLTimerWindow`'s `OCLTimerSellButton`.
pub const OCL_SLOT: usize = usize::MAX - 1;

/// `LOGICFRAMES_PER_SECOND`.
const LOGIC_FRAMES_PER_SECOND: u32 = 30;

/// `CB_CONTEXT_OCL_TIMER`'s countdown (`updateContextOCLTimer`): the
/// whole seconds until the next creation and the share of the wait done.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct OclTimer {
    pub seconds: u32,
    pub percent: f32,
}

impl OclTimer {
    /// `updateOCLTimerTextDisplay`: minutes and seconds in
    /// `CONTROLBAR:OCLTimerDesc`, or `OCLTimerDescWithPadding` under ten
    /// seconds.
    pub fn text(&self, format: &str, padded_format: &str) -> String {
        let minutes = self.seconds / 60;
        let seconds = self.seconds - minutes * 60;
        let format = if seconds < 10 { padded_format } else { format };
        format
            .replacen("%d", &minutes.to_string(), 1)
            .replacen("%d", &seconds.to_string(), 1)
    }

    /// `GadgetProgressBarSetProgress(percent * 100)`: an `Int`.
    pub fn progress(&self) -> i32 {
        let p = self.percent * 100.0;
        if p.is_finite() {
            p as i32
        } else {
            0
        }
    }
}

/// The object's `OCLUpdate` (`findUpdateModule(key_OCLUpdate)`):
/// `getRemainingFrames` in whole seconds and `getCountdownPercent`.
pub fn ocl_timer(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Option<OclTimer> {
    let state = list.objects[object]
        .modules
        .iter()
        .find_map(|m| match &m.state {
            iron_dunes_logic::module::ModuleState::Ocl(s) => Some(s),
            _ => None,
        })?;
    let now = ctx.frame;
    let remaining = state.next_creation_frame.wrapping_sub(now);
    let span = state
        .next_creation_frame
        .wrapping_sub(state.timer_started_frame);
    Some(OclTimer {
        seconds: remaining / LOGIC_FRAMES_PER_SECOND,
        percent: 1.0 - remaining as f32 / span as f32,
    })
}

/// `W3DGadgetProgressBarDraw` with `OCLTimerProgressBar`'s colours: the
/// back's border and fill, then, past nothing, the bar's border and fill
/// `progress` percent across, lit along its top and left edges.
pub fn draw_progress_bar(frame: &mut HudFrame, rect: [f32; 4], progress: i32) {
    let rgb = |r: u8, g: u8, b: u8| [r as f32 / 255.0, g as f32 / 255.0, b as f32 / 255.0, 1.0];
    let [x, y, w, h] = rect.map(|v| v.trunc());
    frame.frame(x, y, w, h, 1.0, rgb(63, 61, 59));
    frame.rect(x + 1.0, y + 1.0, w - 2.0, h - 2.0, rgb(2, 2, 2));
    if progress == 0 {
        return;
    }
    // `(size.x * progress) / 100` in integers.
    let across = ((w as i32 * progress) / 100) as f32;
    if across > 1.0 {
        frame.frame(x, y, across, h, 1.0, rgb(61, 59, 57));
    }
    let fill = across - 2.0;
    if fill > 1.0 {
        frame.rect(x + 1.0, y + 1.0, fill, h - 2.0, rgb(138, 140, 140));
        frame.line(
            [x + 1.0, y + 1.0],
            [x + 1.0 + fill, y + 1.0],
            1.0,
            rgb(255, 255, 255),
        );
        frame.line(
            [x + 1.0, y + 1.0],
            [x + 1.0, y + h - 1.0],
            1.0,
            rgb(200, 200, 200),
        );
    }
}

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

/// `ThingTemplate::isEquivalentTo`: the same template, one reskinned from
/// the other or both from the same, or one a build variation of the other.
fn equivalent(ctx: &NewObjectContext<'_>, a: usize, b: usize) -> bool {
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

/// `MAX_PREREQ`.
const MAX_PREREQ: usize = 32;

/// `ProductionPrerequisite::getRequiresList` for each of the thing's
/// prerequisites. `calcNumPrereqUnitsOwned` counts the player's live,
/// finished objects (`countObjectsByThingTemplate`'s default
/// `ignoreUnderConstruction`); an `Object` line's later names are
/// `UNIT_OR_WITH_PREV`, lumped into the last one's count, which keeps
/// retail's text: only the last two names of an unmet line show, "A or B".
fn requires(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    thing: usize,
) -> Vec<Vec<Require>> {
    let Some(p) = ctx.players.players.get(player) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for pre in &ctx.things.templates[thing].prerequisites {
        let units: Vec<usize> = pre
            .units
            .iter()
            .filter_map(|name| ctx.things.find_index(name))
            .take(MAX_PREREQ)
            .collect();
        let mut own: Vec<i32> = units
            .iter()
            .map(|&unit| {
                list.slots()
                    .filter(|&i| {
                        list.is_live(i)
                            && list.objects[i].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0
                            && client::controlling_player(list, ctx, i) == player
                            && equivalent(ctx, list.objects[i].template, unit)
                    })
                    .count() as i32
            })
            .collect();
        let mut or = vec![false; units.len()];
        for i in 1..units.len() {
            or[i] = true;
            own[i] += own[i - 1];
            own[i - 1] = -1;
        }
        let mut parts = Vec::new();
        let mut first = true;
        for i in 0..units.len() {
            if own[i] == 0 {
                if or[i] {
                    let before = &ctx.things.templates[units[i - 1]];
                    parts.push(Require::Name(before.display_name.clone()));
                    parts.push(Require::Or);
                }
                parts.push(Require::Name(
                    ctx.things.templates[units[i]].display_name.clone(),
                ));
                if first {
                    first = false;
                } else {
                    parts.push(Require::Break);
                }
            }
        }
        if !pre.sciences.iter().all(|&science| p.has_science(science)) {
            parts.push(Require::Promotion);
        }
        if !parts.is_empty() {
            out.push(parts);
        }
    }
    out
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

/// `setPortraitByObject`'s upgrade cameos for `object`: the template's
/// `UpgradeCameo1` to `5` that name an upgrade, each enabled once the
/// object has it or its controlling player has completed it.
fn upgrade_cameos(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> [Option<(ImageRef, bool)>; 5] {
    let template = list.objects[object].template;
    let player = Some(client::controlling_player(list, ctx, object));
    upgrade_cameos_as(list, ctx, object, template, player, images, fs)
}

/// [`upgrade_cameos`] with `setPortraitByObject`'s `thing` and `player`,
/// which a disguised enemy swaps for its disguise's (`player` is `None`
/// for a disguise as no player).
fn upgrade_cameos_as(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    template: usize,
    player: Option<usize>,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> [Option<(ImageRef, bool)>; 5] {
    let o = &list.objects[object];
    let names = &ctx.things.templates[template].upgrade_cameos;
    std::array::from_fn(|i| {
        let name = &names[i];
        if name.is_empty() {
            return None;
        }
        let u = ctx
            .upgrades
            .templates
            .iter()
            .rev()
            .find(|u| u.name == *name)?;
        let image = images.find(fs, &u.button_image_name)?;
        let mask = 1 << u.mask_bit;
        let has = o.upgrades_completed & mask != 0
            || player
                .and_then(|p| ctx.players.players.get(p))
                .is_some_and(|p| p.upgrades_completed & mask != 0);
        Some((image, has))
    })
}

/// The observer's right HUD: `setPortraitByObject`'s portrait and
/// upgrade cameos.
#[derive(Debug, Clone)]
pub struct Portrait {
    pub image: Option<ImageRef>,
    /// The object's veterancy chevron over the portrait.
    pub overlay: Option<ImageRef>,
    pub upgrade_cameos: [Option<(ImageRef, bool)>; 5],
}

/// `ControlBar::update`'s observer branch: `setPortraitByObject` for the
/// one selected object, none for a selection of several (the solo nexus
/// of an angry mob aside) or none. An object with
/// `SHOW_PORTRAIT_WHEN_CONTROLLED` shows none, as no observer controls it
/// (`isLocallyControlled`).
pub fn observer_portrait(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selected: &[ObjectId],
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<Portrait> {
    portrait_by_object(list, ctx, selected, None, images, fs)
}

/// `setPortraitByObject` for the one selected object as `viewer` sees it
/// (`None` for an observer, to whom no stealthed object is an enemy).
fn portrait_by_object(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    selected: &[ObjectId],
    viewer: Option<usize>,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<Portrait> {
    let [id] = selected else {
        return None;
    };
    let object = list.find(*id)?;
    let show_when_controlled = 1
        << iron_dunes_data::thing::KIND_OF_NAMES
            .iter()
            .position(|k| *k == "SHOW_PORTRAIT_WHEN_CONTROLLED")
            .expect("a KindOf name");
    let mut template = list.objects[object].template;
    if ctx.things.templates[template].kind_of & show_when_controlled != 0 {
        return None;
    }
    let mut player = Some(client::controlling_player(list, ctx, object));
    // An enemy disguised unit swaps portraits.
    if let Some((drawn, disguised_player)) =
        viewer.and_then(|v| disguised_enemy(list, ctx, object, v))
    {
        template = drawn;
        if ctx.things.templates[template].kind_of & show_when_controlled != 0 {
            // A bomb truck disguised as a civilian vehicle would show its
            // terrorist.
            return None;
        }
        if let Some(p) = disguised_player {
            // The disguise's player's upgrades too.
            player = p;
        }
    }
    Some(Portrait {
        image: images.find(fs, &ctx.things.templates[template].select_portrait),
        overlay: veterancy_overlay(list.objects[object].veterancy_level, images, fs),
        upgrade_cameos: upgrade_cameos_as(list, ctx, object, template, player, images, fs),
    })
}

/// `getStealthLook() == STEALTHLOOK_DISGUISED_ENEMY` for `viewer`: the
/// drawable's template (`draw->getTemplate()`), and, when the stealth is
/// disguised, the disguise's player (`getNthPlayer(m_disguiseAsPlayerIndex)`,
/// `None` inside for an index of no player).
fn disguised_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    viewer: usize,
) -> Option<(usize, Option<Option<usize>>)> {
    use iron_dunes_logic::module::{ModuleKind, ModuleState};
    let o = &list.objects[object];
    let template = &ctx.things.templates[o.template];
    o.modules.iter().find_map(|m| {
        let ModuleState::Stealth {
            enabled: true,
            disguise_as_template,
            disguise_as_player_index,
            drawable_template,
            ..
        } = &m.state
        else {
            return None;
        };
        let ModuleKind::Behavior(i) = m.kind else {
            return None;
        };
        let ModuleData::StealthUpdate(data) =
            &ctx.things.module_data[template.behavior_modules[i].data].data
        else {
            return None;
        };
        // `isDisguised`: it has a template to look like.
        let disguised = disguise_as_template.is_some();
        let look = crate::stealth_look::look(list, ctx, object, data, disguised, Some(viewer));
        (look == crate::stealth_look::Look::DisguisedEnemy).then(|| {
            let player = disguised.then(|| {
                usize::try_from(*disguise_as_player_index)
                    .ok()
                    .filter(|&p| p < ctx.players.players.len())
            });
            (drawable_template.unwrap_or(o.template), player)
        })
    })
}

/// The bar of a selection the local player does not control (an enemy's,
/// an ally's, a civilian's): `evaluateContextUI` finds
/// `areSelectedObjectsControllable` false for its front drawable and
/// switches to `CB_CONTEXT_NONE` with it, which shows only its portrait
/// (`ControlBar.cpp:1740-1800`, `2150-2190`). `None` for the player's own.
pub fn uncontrolled_portrait(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    player: usize,
    selected: &[ObjectId],
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<Portrait> {
    let front = list.find(*selected.first()?)?;
    if client_action::is_controlled_by(list, ctx, front, player) {
        return None;
    }
    portrait_by_object(list, ctx, &selected[..1], Some(player), images, fs)
}

/// `UnitUpgrade1` to `5` over the right HUD (`W3DGadgetPushButtonImageDraw`
/// with overlay states): each cameo's image, in grey while the upgrade is
/// not had.
pub fn draw_upgrade_cameos(
    frame: &mut HudFrame,
    cameos: &[Option<(ImageRef, bool)>; 5],
    chrome: &Chrome,
    w: f32,
    h: f32,
) {
    for (i, cameo) in cameos.iter().enumerate() {
        let (Some((image, has)), Some([x, y, cw, ch])) =
            (cameo, chrome.rect(&format!("UnitUpgrade{}", i + 1), w, h))
        else {
            continue;
        };
        if *has {
            frame.image(image, x, y, cw, ch, [1.0; 4]);
        } else {
            frame.image_grayscale(image, x, y, cw, ch);
        }
    }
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

/// The built-in mapped images of the secret unit's cameos.
pub const KAIJU_IMAGES: &[u8] = b"Data\\INI\\IDTectImages.ini";

/// The game's mapped images (`ImageCollection::load(512)`) and the UI
/// textures they cut from, loaded as the bar needs them.
pub struct ImageLoader {
    data: iron_dunes_data::GameData,
    textures: HashMap<Vec<u8>, Option<u32>>,
    next: u32,
    /// Textures loaded since the window last took them.
    pub new_textures: Vec<(u32, HudTexture)>,
}

impl ImageLoader {
    pub fn new(fs: &mut FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for dir in [
            &b"Data\\INI\\MappedImages\\TextureSize_512"[..],
            b"Data\\INI\\MappedImages\\HandCreated",
        ] {
            for name in ini_directory_files(fs, dir).unwrap_or_default() {
                let mut bytes = Vec::new();
                if matches!(fs.copy(&name, &mut bytes), Ok(Some(_))) {
                    let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
                }
            }
        }
        // Not in retail: the secret unit's cameos, built into the program
        // (`iron_dunes_formats::vfs::BUILTIN`). Their names are the port's
        // own, so they replace no game image.
        let mut bytes = Vec::new();
        if matches!(fs.copy(KAIJU_IMAGES, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, LoadType::Overwrite, None);
        }
        Self {
            data,
            textures: HashMap::new(),
            // Texture 1 is the radar's.
            next: 2,
            new_textures: Vec::new(),
        }
    }

    /// Its texture ids from `first` on, for a loader beside a game's (the
    /// shell's), whose textures the HUD keeps beside the game's.
    pub fn numbered_from(mut self, first: u32) -> Self {
        self.next = first;
        self
    }

    pub fn find(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<ImageRef> {
        if name.is_empty() {
            return None;
        }
        let image = self
            .data
            .images
            .find(&mut self.data.name_keys, name)?
            .clone();
        let texture = self.texture(fs, &image.filename)?;
        Some(ImageRef {
            texture,
            lo: image.uv_coords.0,
            hi: image.uv_coords.1,
        })
    }

    /// `Anim2DCollection::init`: the `Animation` templates of
    /// `Data\INI\Animation2D` (the file, then its directory), each frame
    /// as its image and size.
    pub fn animations(&mut self, fs: &mut FileSystem) -> Vec<crate::anim2d::Template> {
        let mut names = vec![b"Data\\INI\\Animation2D.ini".to_vec()];
        names.extend(ini_directory_files(fs, b"Data\\INI\\Animation2D").unwrap_or_default());
        for name in names {
            let mut bytes = Vec::new();
            if matches!(fs.copy(&name, &mut bytes), Ok(Some(_))) {
                let _ = self.data.load_ini(&bytes, LoadType::Overwrite, None);
            }
        }
        let templates = self.data.animations.clone();
        templates
            .into_iter()
            .map(|t| crate::anim2d::Template {
                name: String::from_utf8_lossy(&t.name).into_owned(),
                frames: t
                    .images
                    .iter()
                    .map(|key| {
                        let image = self.data.images.images.get(key.as_ref()?)?.clone();
                        let texture = self.texture(fs, &image.filename)?;
                        Some(crate::icons::Icon {
                            image: ImageRef {
                                texture,
                                lo: image.uv_coords.0,
                                hi: image.uv_coords.1,
                            },
                            size: [image.image_size.x as f32, image.image_size.y as f32],
                        })
                    })
                    .collect(),
                delay: u32::from(t.frames_between_updates),
                mode: t.anim_mode,
                random_start: t.randomize_start_frame,
            })
            .collect()
    }

    /// An image and its size in pixels (`getImageWidth`, `getImageHeight`).
    pub fn find_sized(&mut self, fs: &mut FileSystem, name: &[u8]) -> Option<(ImageRef, [f32; 2])> {
        let size = self
            .data
            .images
            .find(&mut self.data.name_keys, name)?
            .image_size;
        let image = self.find(fs, name)?;
        Some((image, [size.x as f32, size.y as f32]))
    }

    /// A UI texture from the English `Data\English\Art\Textures\` (where the
    /// localised UI textures are), else `Art\Textures\`, its `.dds` tried
    /// before its `.tga`.
    fn texture(&mut self, fs: &mut FileSystem, file: &[u8]) -> Option<u32> {
        let key = file.to_ascii_lowercase();
        if let Some(id) = self.textures.get(&key) {
            return *id;
        }
        let stem = match file.iter().rposition(|&b| b == b'.') {
            Some(dot) => &file[..dot],
            None => file,
        };
        let mut decoded = None;
        'found: for dir in [&b"Data\\English\\Art\\Textures\\"[..], b"Art\\Textures\\"] {
            for ext in [&b".dds"[..], b".tga"] {
                let mut path = dir.to_vec();
                path.extend_from_slice(stem);
                path.extend_from_slice(ext);
                let mut bytes = Vec::new();
                if matches!(fs.copy(&path, &mut bytes), Ok(Some(_))) {
                    if let Ok(image) = texture::decode(&bytes) {
                        decoded = Some(image.into_top_down());
                        break 'found;
                    }
                }
            }
        }
        let id = decoded.map(|image| {
            let id = self.next;
            self.next += 1;
            self.new_textures.push((
                id,
                HudTexture {
                    width: image.width as u32,
                    height: image.height as u32,
                    rgba: image.pixels,
                },
            ));
            id
        });
        self.textures.insert(key, id);
        id
    }
}

fn is_kind(ctx: &NewObjectContext<'_>, template: usize, name: &str) -> bool {
    let bit = iron_dunes_data::thing::KIND_OF_NAMES
        .iter()
        .position(|kind| *kind == name)
        .expect("a KindOf name");
    ctx.things.templates[template].kind_of & (1 << bit) != 0
}

/// The bar for `object`, as the logic stands.
pub fn build_bar(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Bar {
    let o = &list.objects[object];
    let template = o.template;
    let player = client::controlling_player(list, ctx, object);
    let production = iron_dunes_logic::production::production(list, ctx, object).cloned();
    let mut buttons = Vec::new();
    // `evaluateContextUI`: under construction wins, then a garrisonable
    // structure without a command set (`CB_CONTEXT_STRUCTURE_INVENTORY`),
    // then an `OCLUpdate`'s timer, then the command set.
    let building = o.status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0;
    let command_set_empty = if o.command_set_override.is_empty() {
        ctx.things.templates[template].command_set.is_empty()
    } else {
        false
    };
    let inventory = (building && command_set_empty)
        .then(|| iron_dunes_logic::contain::garrison_contain_max(list, ctx, object))
        .flatten();
    let ocl = (building && inventory.is_none())
        .then(|| ocl_timer(list, ctx, object))
        .flatten();
    if let Some(max) = inventory {
        structure_inventory(list, ctx, player, object, max, images, fs, &mut buttons);
    }
    let slots: Vec<(usize, usize)> = if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        // `ControlBar`'s under-construction context: only the cancel.
        Vec::new()
    } else if inventory.is_some() {
        // `populateStructureInventory`'s buttons, above.
        Vec::new()
    } else if ocl.is_some() {
        // `populateOCLTimer`'s one button, below.
        Vec::new()
    } else {
        command_slots(list, ctx, object)
            .unwrap_or_default()
            .into_iter()
            .enumerate()
            .filter_map(|(slot, b)| Some((slot, b?)))
            .collect()
    };
    let button_ids: Vec<usize> = slots.iter().map(|&(_, b)| b).collect();
    if o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        buttons.push(Button {
            action: Action::CancelConstruct,
            label: "CANCEL".into(),
            image: images.find(fs, b"SSCancelConstruction"),
            enabled: true,
            availability: Availability::Available,
            cost: 0,
            economy: false,
            view_angle: 0.0,
            slot: CANCEL_SLOT,
            border: 0,
            cursors: Default::default(),
            text_label: Vec::new(),
            description_label: Vec::new(),
            requires: Vec::new(),
            overlay: None,
            empty_exit: false,
        });
    }
    // `doTransportInventoryUI`: the exit buttons take the riders in turn;
    // those left over are hidden.
    let mut riders = client_action::contained(list, object).into_iter();
    if ocl.is_some() {
        // `populateOCLTimer`: the sell button, a tech building's rally
        // point button if it rallies by itself, else none; set without an
        // availability check.
        let name: Option<&[u8]> = if !is_kind(ctx, template, "TECH_BUILDING") {
            Some(b"Command_Sell")
        } else if is_kind(ctx, template, "AUTO_RALLYPOINT") {
            Some(b"Command_SetRallyPoint")
        } else {
            None
        };
        if let Some(b) = name.and_then(|n| ctx.commands.find_button(n)) {
            if let Some(mut button) = make_button(
                list,
                ctx,
                player,
                b,
                Availability::Available,
                &mut riders,
                images,
                fs,
            ) {
                button.slot = OCL_SLOT;
                buttons.push(button);
            }
        }
    }
    let script_only = client_action::option_bit("SCRIPT_ONLY");
    // `doTransportInventoryUI`: the exit commands past `getContainMax` are
    // hidden; the others take the riders in turn, and those left over stay
    // disabled with the scheme's marker image.
    let transport_max = iron_dunes_logic::contain::client_contain_max(list, ctx, object);
    let mut exits = 0;
    let mut riders = riders.peekable();
    for &(slot, b) in &slots {
        if ctx.commands.buttons[b].options & script_only != 0 {
            continue;
        }
        let availability = client_action::command_availability(list, ctx, object, b);
        let availability = switch_weapon(list, ctx, object, &[object], player, b, availability);
        if availability == Availability::Hidden || lacks_science(ctx, player, b) {
            continue;
        }
        let made = if GUI_COMMAND_NAMES[ctx.commands.buttons[b].command] == "EXIT_CONTAINER" {
            exits += 1;
            if transport_max.is_some_and(|max| exits > max) {
                continue;
            }
            match riders.peek() {
                // A contain whose capacity is not known yet shows only its
                // riders.
                Some(_) | None if transport_max.is_none() => {
                    make_button(list, ctx, player, b, availability, &mut riders, images, fs)
                }
                Some(_) => make_button(list, ctx, player, b, availability, &mut riders, images, fs),
                None => make_button(
                    list,
                    ctx,
                    player,
                    b,
                    availability,
                    &mut std::iter::once(EMPTY_INVENTORY_SLOT),
                    images,
                    fs,
                )
                .map(|mut button| {
                    button.enabled = false;
                    button
                }),
            }
        } else {
            make_button(list, ctx, player, b, availability, &mut riders, images, fs)
        };
        if let Some(mut button) = made {
            button.slot = slot;
            buttons.push(button);
        }
    }
    let mut queue = Vec::new();
    let mut next_production_id = 1;
    if let Some(production) = &production {
        next_production_id = production.unique_id;
        for entry in &production.queue {
            next_production_id = next_production_id.max(entry.production_id.wrapping_add(1));
            let percent = client::percent_complete(list, ctx, object, entry);
            let (label, upgrade_key, image) = match entry.upgrade {
                Some(u) => {
                    let u = &ctx.upgrades.templates[u];
                    let key = u.name_key;
                    let image = button_ids
                        .iter()
                        .map(|&b| &ctx.commands.buttons[b])
                        .find(|b| b.upgrade_template == Some(key))
                        .map(|b| b.button_image_name.clone());
                    (short_name(&u.name), Some(key), image)
                }
                None => {
                    let image = button_ids
                        .iter()
                        .map(|&b| &ctx.commands.buttons[b])
                        .find(|b| b.thing_template == Some(entry.unit))
                        .map(|b| b.button_image_name.clone());
                    (
                        short_name(&ctx.things.templates[entry.unit].name),
                        None,
                        image,
                    )
                }
            };
            let level = match entry.upgrade {
                Some(_) => 0,
                None => thing_veterancy(ctx, player, entry.unit),
            };
            queue.push(QueueItem {
                label,
                image: image.and_then(|name| images.find(fs, &name)),
                percent,
                production_id: entry.production_id,
                upgrade_key,
                overlay: veterancy_overlay(level, images, fs),
            });
        }
    }
    let portrait = images.find(fs, &ctx.things.templates[template].select_portrait);
    let portrait_overlay = veterancy_overlay(o.veterancy_level, images, fs);
    let upgrade_cameos = upgrade_cameos(list, ctx, object, images, fs);
    Bar {
        portrait,
        portrait_overlay,
        upgrade_cameos,
        ocl_timer: ocl,
        object: o.id,
        name: short_name(&ctx.things.templates[template].name),
        buttons,
        queue,
        factory: production.is_some(),
        next_production_id,
        group: Vec::new(),
    }
}

/// `getCommandAvailability`'s `GUI_COMMAND_SWITCH_WEAPON` case, for a
/// button the earlier checks left available: restricted without a weapon
/// in the slot, else available while some selected object `player`
/// controls has another slot's weapon current, else on.
fn switch_weapon(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    selection: &[usize],
    player: usize,
    b: usize,
    availability: Availability,
) -> Availability {
    let button = &ctx.commands.buttons[b];
    if availability != Availability::Available
        || GUI_COMMAND_NAMES[button.command] != "SWITCH_WEAPON"
    {
        return availability;
    }
    let Ok(slot) = usize::try_from(button.weapon_slot) else {
        return Availability::Restricted;
    };
    if list.objects[object]
        .weapon_set
        .weapons
        .get(slot)
        .is_none_or(Option::is_none)
    {
        return Availability::Restricted;
    }
    let other = selection.iter().any(|&o| {
        let set = &list.objects[o].weapon_set;
        client::controlling_player(list, ctx, o) == player
            && set.weapons.get(set.current).is_some_and(Option::is_some)
            && set.current != slot
    });
    if other {
        Availability::Available
    } else {
        Availability::Active
    }
}

/// `MAX_STRUCTURE_INVENTORY_BUTTONS`.
const STRUCTURE_INVENTORY_BUTTONS: usize = 10;

/// Passed to [`make_button`] as an `EXIT_CONTAINER` rider for an empty
/// structure inventory slot: no object, the command's own image.
const EMPTY_INVENTORY_SLOT: usize = usize::MAX;

/// `ControlBar::populateStructureInventory`: `Command_StructureExit` in
/// the first ten slots, those past the garrison's `ContainMax` hidden;
/// each rider, in the contain list's order, enables its slot with its
/// template's `ButtonImage` and its veterancy chevron
/// (`populateButtonProc`). The others stay disabled with the command's
/// `SSEvacButton` and `WIN_STATUS_ALWAYS_COLOR`, which
/// `W3DGadgetPushButtonImageDraw` draws in colour at 144/255.
/// `Command_Stop` (slot 10) and `Command_Evacuate` (slot 11) are enabled
/// once anyone is inside.
#[allow(clippy::too_many_arguments)]
fn structure_inventory(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
    contain_max: i32,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
    buttons: &mut Vec<Button>,
) {
    let riders = iron_dunes_logic::contain::garrison_riders(list, object)
        .unwrap_or_else(|| client_action::contained(list, object));
    if let Some(exit) = ctx.commands.find_button(b"Command_StructureExit") {
        let shown = usize::try_from(contain_max)
            .unwrap_or(0)
            .min(STRUCTURE_INVENTORY_BUTTONS);
        for slot in 0..shown {
            let (rider, availability) = match riders.get(slot) {
                Some(&rider) => (rider, Availability::Available),
                // Disabled with `WIN_STATUS_ALWAYS_COLOR`: drawn as a
                // can't-afford button is.
                None => (EMPTY_INVENTORY_SLOT, Availability::CantAfford),
            };
            if let Some(mut button) = make_button(
                list,
                ctx,
                player,
                exit,
                availability,
                &mut std::iter::once(rider),
                images,
                fs,
            ) {
                button.slot = slot;
                button.enabled = rider != EMPTY_INVENTORY_SLOT;
                buttons.push(button);
            }
        }
    }
    let availability = if riders.is_empty() {
        Availability::Restricted
    } else {
        Availability::Available
    };
    for (slot, name) in [(10, &b"Command_Stop"[..]), (11, b"Command_Evacuate")] {
        let Some(b) = ctx.commands.find_button(name) else {
            continue;
        };
        if let Some(mut button) = make_button(
            list,
            ctx,
            player,
            b,
            availability,
            &mut std::iter::empty(),
            images,
            fs,
        ) {
            button.slot = slot;
            buttons.push(button);
        }
    }
}

/// One button of a bar: what `object`'s command button `b` does and shows,
/// at the availability `getCommandAvailability` gave. `None` for a button
/// the bar leaves out (a build of nothing, an exit with no rider left).
#[allow(clippy::too_many_arguments)]
fn make_button(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    b: usize,
    availability: Availability,
    riders: &mut impl Iterator<Item = usize>,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<Button> {
    let need_target = client_action::need_target();
    let button = ctx.commands.buttons[b].clone();
    let mut image = images.find(fs, &button.button_image_name);
    let kind = GUI_COMMAND_NAMES[button.command];
    let mut cost = 0;
    let mut economy = false;
    let mut view_angle = 0.0;
    let mut needs = Vec::new();
    let mut empty_exit = false;
    let label_of =
        |b: &iron_dunes_data::command::CommandButton| short_name(&b.name).replace('_', " ");
    let (action, label) = if button.options & need_target != 0 {
        // `processCommandUI`: a button needing a target puts the bar
        // in its mode whatever its kind.
        (Action::Target { button: b }, label_of(&button))
    } else {
        match kind {
            "DOZER_CONSTRUCT" | "UNIT_BUILD" => {
                let thing = button.thing_template?;
                cost = client::cost_to_build(ctx, player, thing);
                let t = &ctx.things.templates[thing];
                economy = t.energy_production > 0
                    || is_kind(ctx, thing, "FS_POWER")
                    || is_kind(ctx, thing, "FS_SUPPLY_CENTER");
                view_angle = t.placement_view_angle;
                let label = short_name(&t.name);
                needs = requires(list, ctx, player, thing);
                let template_id = t.template_id;
                if kind == "DOZER_CONSTRUCT" {
                    (
                        Action::Construct {
                            plan: thing,
                            template_id,
                        },
                        label,
                    )
                } else {
                    (
                        Action::Build {
                            unit: thing,
                            template_id,
                        },
                        label,
                    )
                }
            }
            "PLAYER_UPGRADE" | "OBJECT_UPGRADE" => {
                let key = button.upgrade_template?;
                let upgrade = ctx
                    .upgrades
                    .templates
                    .iter()
                    .rposition(|u| u.name_key == key)?;
                let u = &ctx.upgrades.templates[upgrade];
                cost = u.cost;
                (Action::Upgrade { key }, short_name(&u.name))
            }
            "SELL" => (Action::Sell, "SELL".into()),
            "STOP" => (Action::Stop, "STOP".into()),
            "DOZER_CONSTRUCT_CANCEL" => (Action::CancelConstruct, "CANCEL".into()),
            "SPECIAL_POWER" => {
                let id = button
                    .special_power
                    .as_deref()
                    .and_then(|p| client_action::special_power_id(ctx, p));
                match id {
                    Some(power_id) => (
                        Action::SpecialPower {
                            power_id,
                            options: button.options,
                        },
                        label_of(&button),
                    ),
                    None => (Action::Other, label_of(&button)),
                }
            }
            "EVACUATE" => (Action::Evacuate, "EVACUATE".into()),
            "EXIT_CONTAINER" => match riders.next()? {
                // An exit slot with no rider keeps the command's image
                // (`setControlCommand`): the scheme's marker.
                EMPTY_INVENTORY_SLOT => {
                    empty_exit = true;
                    (Action::Other, String::new())
                }
                rider => {
                    let r = &list.objects[rider];
                    let thing = &ctx.things.templates[r.template];
                    let (name, portrait) = (thing.name.clone(), thing.button_image.clone());
                    if let Some(i) = images.find(fs, &portrait) {
                        image = Some(i);
                    }
                    (Action::Exit { rider: r.id }, short_name(&name))
                }
            },
            "HACK_INTERNET" => (Action::HackInternet, "HACK".into()),
            "TOGGLE_OVERCHARGE" => (Action::ToggleOvercharge, "OVERCHARGE".into()),
            "SWITCH_WEAPON" => (
                Action::SwitchWeapon {
                    slot: button.weapon_slot,
                },
                label_of(&button),
            ),
            "FIRE_WEAPON" => (
                Action::FireWeapon {
                    slot: button.weapon_slot,
                    max_shots: button.max_shots_to_fire,
                },
                label_of(&button),
            ),
            "ATTACK_MOVE" => (Action::AttackMove, "ATTACK MOVE".into()),
            other => (Action::Other, other.replace('_', " ")),
        }
    };
    let enabled = action != Action::Other
        && matches!(availability, Availability::Available | Availability::Active);
    let level = match action {
        // `populateButtonProc` and the transport's exit buttons:
        // `calculateVeterancyOverlayForObject`.
        Action::Exit { rider } => list
            .find(rider)
            .map_or(0, |r| list.objects[r].veterancy_level),
        // `updateContextCommand`: `calculateVeterancyOverlayForThing`.
        _ => button
            .thing_template
            .map_or(0, |thing| thing_veterancy(ctx, player, thing)),
    };
    let overlay = veterancy_overlay(level, images, fs);
    Some(Button {
        action,
        label,
        image,
        enabled,
        availability,
        cost,
        economy,
        view_angle,
        slot: 0,
        border: button.border,
        cursors: (
            String::from_utf8_lossy(&button.cursor_name).into_owned(),
            String::from_utf8_lossy(&button.invalid_cursor_name).into_owned(),
        ),
        text_label: button.text_label.clone(),
        description_label: button.description_label.clone(),
        requires: needs,
        overlay,
        empty_exit,
    })
}

/// `calculateVeterancyOverlayForThing`'s level: the highest
/// `VeterancyGainCreate` starting level of the template whose science
/// (if any) the player has.
fn thing_veterancy(ctx: &NewObjectContext<'_>, player: usize, thing: usize) -> usize {
    let Some(p) = ctx.players.players.get(player) else {
        return 0;
    };
    ctx.things.templates[thing]
        .behavior_modules
        .iter()
        .filter_map(|nugget| match &ctx.things.module_data[nugget.data].data {
            ModuleData::VeterancyGainCreate(d)
                if d.science_required == SCIENCE_INVALID || p.has_science(d.science_required) =>
            {
                Some(d.starting_level)
            }
            _ => None,
        })
        .max()
        .unwrap_or(0)
}

/// `ControlBar`'s rank icons (`SSChevron1L` to `SSChevron3L`) for a
/// veteran, elite or heroic level; none for a regular one.
fn veterancy_overlay(
    level: usize,
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<ImageRef> {
    let name: &[u8] = match level {
        1 => b"SSChevron1L",
        2 => b"SSChevron2L",
        3 => b"SSChevron3L",
        _ => return None,
    };
    images.find(fs, name)
}

/// `populateCommand`: a `NEED_SPECIAL_POWER_SCIENCE` button (other than a
/// science purchase or an upgrade) whose power needs a science the player
/// lacks is hidden, as it can never be had.
fn lacks_science(ctx: &NewObjectContext<'_>, player: usize, b: usize) -> bool {
    let button = &ctx.commands.buttons[b];
    if button.options & client_action::option_bit("NEED_SPECIAL_POWER_SCIENCE") == 0 {
        return false;
    }
    if matches!(
        GUI_COMMAND_NAMES[button.command],
        "PURCHASE_SCIENCE" | "PLAYER_UPGRADE" | "OBJECT_UPGRADE"
    ) {
        return false;
    }
    let Some(power) = button
        .special_power
        .as_deref()
        .and_then(|n| ctx.special_powers.find(n))
    else {
        return false;
    };
    power.required_science != iron_dunes_data::science::SCIENCE_INVALID
        && !ctx.players.players[player].has_science(power.required_science)
}

/// The command set's buttons of `object` by slot (`CommandSet`'s
/// `getCommandButton(i)`, with the control bar's overrides).
fn command_slots(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<Vec<Option<usize>>> {
    let o = &list.objects[object];
    let name = if o.command_set_override.is_empty() {
        &ctx.things.templates[o.template].command_set
    } else {
        &o.command_set_override
    };
    let set = ctx.commands.find_set(name)?;
    Some(
        ctx.commands.sets[set]
            .buttons
            .iter()
            .enumerate()
            .map(
                |(slot, &b)| match list.control_bar_overrides.get(&(name.clone(), slot)) {
                    Some(&over) => over,
                    None => b,
                },
            )
            .collect(),
    )
}

/// `ControlBar::populateMultiSelect` and `updateContextMultiSelect`: the
/// bar of several selected objects. A slot keeps its button only if every
/// object (not `IGNORED_IN_GUI`, not being sold) has that button there and
/// it is `OK_FOR_MULTI_SELECT` (taken from the first); an attack move in a
/// slot of any of them is kept. A button any object hides is hidden; it is
/// enabled if one object can do it. The bar acts for the first object
/// (`setPortraitByObject`). Retail shows no list of the selection; the
/// header here names how many of each kind are selected.
pub fn build_multi_bar(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    objects: &[usize],
    images: &mut ImageLoader,
    fs: &mut FileSystem,
) -> Option<Bar> {
    let ignored = |o: usize| is_kind(ctx, list.objects[o].template, "IGNORED_IN_GUI");
    let objects: Vec<usize> = objects
        .iter()
        .copied()
        .filter(|&o| !ignored(o) && list.objects[o].status & OBJECT_STATUS_SOLD == 0)
        .collect();
    let &first = objects.first()?;
    let multi = client_action::option_bit("OK_FOR_MULTI_SELECT");
    let is_attack_move = |b: Option<usize>| {
        b.is_some_and(|b| GUI_COMMAND_NAMES[ctx.commands.buttons[b].command] == "ATTACK_MOVE")
    };
    let mut common: Vec<Option<usize>> = Vec::new();
    for (n, &o) in objects.iter().enumerate() {
        let Some(slots) = command_slots(list, ctx, o) else {
            // No command set: nothing can be common.
            common.clear();
            common.resize(MAX_COMMANDS_PER_SET, None);
            continue;
        };
        if common.len() < slots.len() {
            common.resize(slots.len(), None);
        }
        for (i, slot) in common.iter_mut().enumerate() {
            let command = slots.get(i).copied().flatten();
            if n == 0 {
                *slot = command.filter(|&b| ctx.commands.buttons[b].options & multi != 0);
                continue;
            }
            let attack_move = is_attack_move(command) || is_attack_move(*slot);
            if attack_move && slot.is_none() {
                *slot = command;
            } else if command != *slot && !attack_move {
                *slot = None;
            }
        }
    }
    let player = client::controlling_player(list, ctx, first);
    let script_only = client_action::option_bit("SCRIPT_ONLY");
    let mut buttons = Vec::new();
    let mut riders = std::iter::empty();
    for (slot, b) in common
        .into_iter()
        .enumerate()
        .filter_map(|(slot, b)| Some((slot, b?)))
    {
        if ctx.commands.buttons[b].options & script_only != 0 || lacks_science(ctx, player, b) {
            continue;
        }
        let mut hidden = false;
        let mut able = 0;
        let mut shown = Availability::Restricted;
        for &o in &objects {
            let a = client_action::command_availability(list, ctx, o, b);
            let a = switch_weapon(list, ctx, o, &objects, player, b, a);
            hidden |= a == Availability::Hidden;
            if matches!(a, Availability::Available | Availability::Active) {
                able += 1;
                shown = a;
            } else if able == 0 {
                shown = a;
            }
        }
        if hidden {
            continue;
        }
        if let Some(mut button) = make_button(list, ctx, player, b, shown, &mut riders, images, fs)
        {
            button.slot = slot;
            button.enabled = button.action != Action::Other && able > 0;
            buttons.push(button);
        }
    }
    // How many of each kind, most first: the selection's summary.
    let mut kinds: Vec<(usize, usize)> = Vec::new();
    for &o in &objects {
        let t = list.objects[o].template;
        match kinds.iter_mut().find(|(k, _)| *k == t) {
            Some((_, n)) => *n += 1,
            None => kinds.push((t, 1)),
        }
    }
    kinds.sort_by_key(|&(_, n)| std::cmp::Reverse(n));
    let group = kinds
        .iter()
        .map(|&(t, n)| {
            let thing = &ctx.things.templates[t];
            GroupEntry {
                label: short_name(&thing.name),
                count: n,
            }
        })
        .collect();
    let portrait = images.find(
        fs,
        &ctx.things.templates[list.objects[first].template].select_portrait,
    );
    let portrait_overlay = veterancy_overlay(list.objects[first].veterancy_level, images, fs);
    let upgrade_cameos = upgrade_cameos(list, ctx, first, images, fs);
    Some(Bar {
        portrait,
        portrait_overlay,
        upgrade_cameos,
        ocl_timer: None,
        object: list.objects[first].id,
        name: format!("{} SELECTED", objects.len()),
        buttons,
        queue: Vec::new(),
        factory: false,
        next_production_id: 1,
        group,
    })
}

/// `ControlBar::processCommandUI` for a button that sends its message at
/// once: the message, from `player`, for the bar of `object`. Placement,
/// unit builds (whose production id the client counts), target modes and
/// the attack move are the caller's.
pub fn button_message(action: &Action, object: ObjectId, player: usize) -> Option<GameMessage> {
    use crate::context::*;
    use iron_dunes_logic::dispatch::economy::{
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
            msg.append_object_id_argument(iron_dunes_logic::object::INVALID_ID);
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
const GAP: f32 = 4.0;
const COLUMNS: usize = 7;
const HEADER: f32 = 18.0;
const QUEUE_SLOT: f32 = 44.0;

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

/// The bar's buttons and queue as the windows draw them
/// (`W3DGadgetPushButtonImageDraw`): the image over the window, greyed
/// while disabled, the build-up clock over what is left to charge, and
/// the border of the button's `ButtonBorderType` a pixel outside it, then
/// the overlay states (`WIN_STATUS_USE_OVERLAY_STATES`) of the button
/// `hover` is on and the one held down (`pressed`).
pub fn draw_in(
    frame: &mut HudFrame,
    bar: &Bar,
    layout: &Layout,
    chrome: &Chrome,
    hover: Option<Hit>,
    pressed: Option<usize>,
) {
    for (i, (button, r)) in bar.buttons.iter().zip(&layout.buttons).enumerate() {
        let [bx, by, bw, bh] = *r;
        if bw <= 0.0 {
            continue;
        }
        // `W3DGadgetPushButtonImageDrawOne` with overlay states: a
        // disabled button in grey, but in colour while not ready (under its
        // clock) and at 144/255 when it can't be afforded
        // (`WIN_STATUS_ALWAYS_COLOR`).
        let grey = !button.enabled
            && !matches!(
                button.availability,
                Availability::NotReady(_) | Availability::CantAfford
            );
        let tint = if !button.enabled && button.availability == Availability::CantAfford {
            [144.0 / 255.0, 144.0 / 255.0, 144.0 / 255.0, 1.0]
        } else {
            [1.0; 4]
        };
        let image = if button.empty_exit {
            chrome.slot_exit.as_ref().or(button.image.as_ref())
        } else {
            button.image.as_ref()
        };
        match image {
            Some(image) if grey => frame.image_grayscale(image, bx, by, bw, bh),
            Some(image) => frame.image(image, bx, by, bw, bh, tint),
            // `setControlCommand` sets no text on a command button (its
            // label becomes the tooltip) and an image only from
            // `ButtonImage`: one without shows only its border.
            None => {}
        }
        // `W3DGadgetPushButtonImageDraw`: the overlay over the button,
        // then the clock.
        if let Some(overlay) = &button.overlay {
            frame.image(overlay, bx, by, bw, bh, [1.0; 4]);
        }
        if let Availability::NotReady(done) = button.availability {
            // `drawRemainingRectClock` in `BuildUpClockColor`.
            let percent = (done * 100.0) as i32;
            frame.remaining_rect_clock(*r, percent, [0.0, 0.0, 0.0, 160.0 / 255.0]);
        }
        if let Some(c) = chrome.button_border(button.border) {
            frame.frame(bx - 1.0, by - 1.0, bw + 2.0, bh + 2.0, 1.0, c);
        }
        // The overlay states of an enabled button: hilited and selected
        // (held down), `Cameo_push`; hilited, `Cameo_hilited`; selected
        // only, `Cameo_push` (a `CHECK_LIKE` button that is on:
        // `COMMAND_ACTIVE` sets its visual check).
        let hilited = hover == Some(Hit::Button(i));
        let selected = pressed == Some(i) || button.availability == Availability::Active;
        overlay_states(frame, chrome, *r, button.enabled, hilited, selected);
    }
}

/// `W3DGadgetPushButtonImageDrawOne`'s overlay states over a cameo at
/// `r`: nothing while disabled or without both images.
pub fn overlay_states(
    frame: &mut HudFrame,
    chrome: &Chrome,
    r: [f32; 4],
    enabled: bool,
    hilited: bool,
    selected: bool,
) {
    let (Some(push), Some(hilite)) = (&chrome.cameo_push, &chrome.cameo_hilited) else {
        return;
    };
    let look = Look {
        enabled,
        hilited,
        selected,
    };
    let overlay = match look.overlay() {
        None => return,
        Some(true) => push,
        Some(false) => hilite,
    };
    let [x, y, w, h] = r;
    frame.image(overlay, x, y, w, h, [1.0; 4]);
}

/// The production queue in `ButtonQueueNN`, over the right HUD.
pub fn draw_queue_in(
    frame: &mut HudFrame,
    bar: &Bar,
    layout: &Layout,
    chrome: Option<&Chrome>,
    hover: Option<Hit>,
) {
    for (i, (item, r)) in bar.queue.iter().zip(&layout.queue).enumerate() {
        let [qx, qy, qw, qh] = *r;
        if qw <= 0.0 {
            continue;
        }
        match &item.image {
            Some(image) => frame.image(image, qx, qy, qw, qh, [1.0; 4]),
            None => frame.text(qx + 2.0, qy + 3.0, 1.0, &fit(&item.label, 7), [0.9; 4]),
        }
        if let Some(overlay) = &item.overlay {
            frame.image(overlay, qx, qy, qw, qh, [1.0; 4]);
        }
        if i == 0 {
            // `updateContextCommand`: `GadgetButtonDrawInverseClock` over
            // `ButtonQueue01` with the percent complete (an `Int`, the
            // `Real` truncated), `drawRemainingRectClock` in
            // `BuildUpClockColor`.
            let percent = item.percent as i32;
            frame.remaining_rect_clock(*r, percent, [0.0, 0.0, 0.0, 160.0 / 255.0]);
        }
        // A queue button with an item uses the overlay states
        // (`populateBuildQueue`).
        if let Some(chrome) = chrome {
            overlay_states(frame, chrome, *r, true, hover == Some(Hit::Queue(i)), false);
        }
    }
}

/// What a pixel of the bar is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hit {
    Button(usize),
    Queue(usize),
    Panel,
}

fn inside(r: &[f32; 4], p: [f32; 2]) -> bool {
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

/// The label fitted to `chars` characters.
fn fit(label: &str, chars: usize) -> String {
    label.chars().take(chars).collect()
}

pub fn draw(frame: &mut HudFrame, bar: &Bar, layout: &Layout, hover: Option<Hit>) {
    let [x, y, w, h] = layout.panel;
    frame.rect(x, y, w, h, [0.06, 0.07, 0.09, 0.82]);
    frame.frame(x, y, w, h, 1.0, [0.55, 0.6, 0.7, 0.9]);
    let name = if bar.group.is_empty() {
        bar.name.clone()
    } else {
        let kinds: Vec<String> = bar
            .group
            .iter()
            .map(|g| format!("{} {}", g.count, g.label.to_uppercase()))
            .collect();
        format!("{}: {}", bar.name, kinds.join(", "))
    };
    let chars = ((w - 12.0) / HudFrame::text_width("M", 1.5)).max(8.0) as usize;
    frame.text(
        x + 6.0,
        y + 4.0,
        1.5,
        &fit(&name, chars),
        [0.9, 0.92, 1.0, 1.0],
    );
    for (i, (button, r)) in bar.buttons.iter().zip(&layout.buttons).enumerate() {
        let [bx, by, bw, bh] = *r;
        frame.rect(bx, by, bw, bh, [0.16, 0.18, 0.22, 1.0]);
        let tint = if button.enabled {
            [1.0; 4]
        } else {
            [0.35, 0.35, 0.35, 1.0]
        };
        match &button.image {
            Some(image) => frame.image(image, bx, by, bw, bh, tint),
            None => {
                let c = if button.enabled { 0.9 } else { 0.45 };
                frame.text(
                    bx + 3.0,
                    by + 4.0,
                    1.0,
                    &fit(&button.label, 9),
                    [c, c, c, 1.0],
                );
                if button.label.chars().count() > 9 {
                    let rest: String = button.label.chars().skip(9).take(9).collect();
                    frame.text(bx + 3.0, by + 14.0, 1.0, &rest, [c, c, c, 1.0]);
                }
            }
        }
        if button.cost > 0 {
            let text = format!("${}", button.cost);
            let tw = HudFrame::text_width(&text, 1.0);
            frame.rect(
                bx + bw - tw - 4.0,
                by + bh - 11.0,
                tw + 4.0,
                11.0,
                [0.0, 0.0, 0.0, 0.7],
            );
            let c = if button.enabled {
                [1.0, 0.9, 0.35, 1.0]
            } else {
                [0.6, 0.55, 0.4, 1.0]
            };
            frame.text(bx + bw - tw - 2.0, by + bh - 9.0, 1.0, &text, c);
        }
        if let Availability::NotReady(done) = button.availability {
            // `GadgetButtonDrawInverseClock`: what is left to charge stays
            // dark, shrinking from the top.
            let left = (1.0 - done).clamp(0.0, 1.0);
            frame.rect(bx, by, bw, bh * left, [0.0, 0.0, 0.0, 0.6]);
            let text = format!("{:.0}%", done * 100.0);
            frame.text(bx + 3.0, by + bh - 20.0, 1.0, &text, [0.8, 0.9, 1.0, 1.0]);
        }
        let outline = if hover == Some(Hit::Button(i)) && button.enabled {
            [1.0, 1.0, 0.6, 1.0]
        } else if button.availability == Availability::Active {
            [0.4, 1.0, 0.45, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(bx, by, bw, bh, 1.0, outline);
    }
    for (i, (item, r)) in bar.queue.iter().zip(&layout.queue).enumerate() {
        let [qx, qy, qw, qh] = *r;
        frame.rect(qx, qy, qw, qh, [0.16, 0.18, 0.22, 1.0]);
        match &item.image {
            Some(image) => frame.image(image, qx, qy, qw, qh, [1.0; 4]),
            None => frame.text(qx + 2.0, qy + 3.0, 1.0, &fit(&item.label, 7), [0.9; 4]),
        }
        if let Some(overlay) = &item.overlay {
            frame.image(overlay, qx, qy, qw, qh, [1.0; 4]);
        }
        // `getPercentComplete` as a bar along the bottom, and on top for
        // the head of the queue.
        frame.rect(qx, qy + qh - 6.0, qw, 6.0, [0.0, 0.0, 0.0, 0.75]);
        frame.rect(
            qx,
            qy + qh - 6.0,
            qw * item.percent / 100.0,
            6.0,
            [0.3, 0.9, 0.35, 1.0],
        );
        if i == 0 {
            // Above the progress bar, clear of the label.
            let text = format!("{:.0}%", item.percent);
            let tw = HudFrame::text_width(&text, 1.0);
            frame.rect(
                qx + qw - tw - 3.0,
                qy + qh - 16.0,
                tw + 3.0,
                10.0,
                [0.0, 0.0, 0.0, 0.7],
            );
            frame.text(qx + qw - tw - 1.0, qy + qh - 15.0, 1.0, &text, [1.0; 4]);
        }
        let outline = if hover == Some(Hit::Queue(i)) {
            [1.0, 0.5, 0.4, 1.0]
        } else {
            [0.35, 0.4, 0.5, 1.0]
        };
        frame.frame(qx, qy, qw, qh, 1.0, outline);
    }
}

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
const TOOLTIP_WIDTH: f32 = 280.0;
use crate::wnd::HOTKEY_TEXT_COLOUR;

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
    prev: Option<TipWindow>,
    begin: u32,
    initialized: bool,
    shown: bool,
    show_flag: bool,
    /// Whether `prev` is a `GWS_PUSH_BUTTON`.
    prev_push: bool,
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

    fn show(&mut self, window: TipWindow, delay: i32, refused: bool, now: u32) {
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
const HELP_POPUP_MIN_HEIGHT: f32 = 102.0;

/// `populateBuildTooltipLayout`'s `diffSize`: the description's wrapped
/// text height less its window's, raised so the parent (`parent` high) is
/// at least [`HELP_POPUP_MIN_HEIGHT`].
fn help_popup_growth(parent: f32, description: f32, text: f32) -> f32 {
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
    fn draw_parent(&self, frame: &mut HudFrame, [x, y, w, h]: [f32; 4]) {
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

/// The height of the money strip along the top.
pub const RESOURCE_HEIGHT: f32 = 24.0;

/// The money along the top (the power meter is `power::draw`).
pub fn draw_resources(frame: &mut HudFrame, width: f32, money: u32) {
    let text = format!("${money}");
    let scale = 2.0;
    let tw = HudFrame::text_width(&text, scale);
    let x = (width - tw) / 2.0;
    frame.rect(
        x - 10.0,
        0.0,
        tw + 20.0,
        RESOURCE_HEIGHT,
        [0.05, 0.06, 0.08, 0.8],
    );
    frame.text(x, 5.0, scale, &text, [1.0, 0.88, 0.3, 1.0]);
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

#[cfg(test)]
mod tests {
    #[test]
    fn the_help_popup_grows_to_its_text_and_keeps_its_least_height() {
        // 1024x768: the parent 77 pixels high, the description 25. One
        // line of 15 pixels leaves it at 102; six lines take 90.
        assert_eq!(help_popup_growth(77.0, 25.0, 15.0), 25.0);
        assert_eq!(help_popup_growth(77.0, 25.0, 90.0), 65.0);
        assert_eq!(help_popup_growth(77.0, 25.0, 0.0), 25.0);
    }

    use super::*;

    fn bar(buttons: usize, queue: usize, factory: bool) -> Bar {
        let button = Button {
            action: Action::Sell,
            label: "SELL".into(),
            image: None,
            enabled: true,
            availability: Availability::Available,
            cost: 0,
            economy: false,
            view_angle: 0.0,
            slot: 0,
            border: 0,
            cursors: Default::default(),
            text_label: Vec::new(),
            description_label: Vec::new(),
            requires: Vec::new(),
            overlay: None,
            empty_exit: false,
        };
        let item = QueueItem {
            label: "DOZER".into(),
            image: None,
            percent: 50.0,
            production_id: 1,
            upgrade_key: None,
            overlay: None,
        };
        Bar {
            object: 1,
            name: "X".into(),
            buttons: vec![button; buttons],
            queue: vec![item; queue],
            factory,
            next_production_id: 2,
            group: Vec::new(),
            portrait: None,
            portrait_overlay: None,
            upgrade_cameos: Default::default(),
            ocl_timer: None,
        }
    }

    #[test]
    fn the_ocl_timer_reads_minutes_and_padded_seconds() {
        let format = "Time Until Next Drop: %d:%d";
        let padded = "Time Until Next Drop: %d:0%d";
        let t = |seconds, percent| OclTimer { seconds, percent };
        assert_eq!(
            t(125, 0.5).text(format, padded),
            "Time Until Next Drop: 2:05"
        );
        assert_eq!(
            t(70, 0.5).text(format, padded),
            "Time Until Next Drop: 1:10"
        );
        assert_eq!(t(9, 0.5).text(format, padded), "Time Until Next Drop: 0:09");
        // `(Int)(percent * 100)` truncates.
        assert_eq!(t(0, 0.999).progress(), 99);
        assert_eq!(t(0, f32::NAN).progress(), 0);
    }

    #[test]
    fn hotkeys_are_the_letter_after_the_ampersand() {
        assert_eq!(hotkey_of("Cold Fusion &Reactor"), Some('r'));
        assert_eq!(hotkey_of("Ran&ger"), Some('g'));
        assert_eq!(hotkey_of("&Attack Move"), Some('a'));
        assert_eq!(hotkey_of("Sell"), None);
        assert_eq!(hotkey_of("End&"), None);
    }

    #[test]
    fn the_tooltip_shows_the_frame_after_its_wait_and_hides_on_leaving() {
        let a = Some((TipWindow::Button(0), 1, true));
        let b = Some((TipWindow::Chrome("MoneyDisplay"), 100, false));
        let mut w = TooltipWait::default();
        let mut f = |under, now| w.frame(under, false, false, now);
        // The first frame over a button only starts its wait.
        assert!(!f(a, 1000));
        // 1000 + 1 < 1001 fails; a millisecond later it passes.
        assert!(!f(a, 1001));
        assert!(f(a, 1002));
        assert!(f(a, 5000));
        // Another window hides it, then waits its own 100 ms.
        assert!(!f(b, 5001));
        assert!(!f(b, 5002));
        assert!(!f(b, 5102));
        assert!(f(b, 5103));
        // Off every tooltip window, the update hides it.
        assert!(!f(None, 5104));
        assert!(!f(b, 5105));
    }

    #[test]
    fn a_replay_shows_a_push_buttons_tooltip_only_when_the_ui_is_dirty() {
        let a = Some((TipWindow::Button(2), 1, true));
        let money = Some((TipWindow::Chrome("MoneyDisplay"), -1, false));
        let mut w = TooltipWait::default();
        assert!(!w.frame(a, true, false, 0));
        assert!(!w.frame(a, true, false, 10));
        assert!(!w.frame(a, true, false, 20));
        // `repopulateBuildTooltipLayout` shows it, and hovering keeps it.
        assert!(w.frame(a, true, true, 30));
        assert!(w.frame(a, true, false, 40));
        assert!(!w.frame(None, true, false, 50));
        // A static text is no push button: shown as in a game.
        assert!(!w.frame(money, true, false, 60));
        assert!(w.frame(money, true, false, 61));
        let mut w = TooltipWait::default();
        assert!(!w.frame(money, true, false, 0));
        assert!(!w.frame(None, true, true, 1));
    }

    #[test]
    fn a_default_delay_of_minus_one_passes_on_the_next_frame() {
        let c = Some((TipWindow::Chrome("PopupCommunicator"), -1, true));
        let mut w = TooltipWait::default();
        assert!(!w.frame(c, false, false, 7));
        assert!(w.frame(c, false, false, 7));
    }

    #[test]
    fn tooltip_text_wraps_at_line_ends_and_words() {
        let lines = wrap("Provides power \n \n Power Supplied: 5", 1.0, 1000.0);
        assert_eq!(lines, ["Provides power", "", "Power Supplied: 5"]);
        let narrow = wrap("one two three", 1.0, HudFrame::text_width("one two", 1.0));
        assert_eq!(narrow, ["one two", "three"]);
    }

    #[test]
    fn faction_prefixes_come_off_labels() {
        assert_eq!(short_name(b"AmericaPowerPlant"), "PowerPlant");
        assert_eq!(short_name(b"AmericaVehicleDozer"), "Dozer");
        assert_eq!(short_name(b"Upgrade_AmericaRadar"), "Radar");
        assert_eq!(short_name(b"AirF_AmericaInfantryRanger"), "Ranger");
        assert_eq!(short_name(b"GLAInfantryWorker"), "Worker");
    }

    #[test]
    fn buttons_and_queue_hit_where_they_are_laid_out() {
        let b = bar(9, 4, true);
        let l = layout(&b, 1280.0, 800.0);
        assert_eq!(l.buttons.len(), 9);
        assert_eq!(l.queue.len(), 4);
        // The panel sits on the bottom edge, centred.
        assert_eq!(l.panel[1] + l.panel[3], 800.0);
        assert!((l.panel[0] * 2.0 + l.panel[2] - 1280.0).abs() < 1e-3);
        // The eighth button starts the second row.
        assert_eq!(l.buttons[7][0], l.buttons[0][0]);
        assert!(l.buttons[7][1] > l.buttons[0][1]);
        let centre = |r: [f32; 4]| [r[0] + r[2] / 2.0, r[1] + r[3] / 2.0];
        assert_eq!(hit(&l, centre(l.buttons[8])), Some(Hit::Button(8)));
        assert_eq!(hit(&l, centre(l.queue[3])), Some(Hit::Queue(3)));
        assert_eq!(
            hit(&l, [l.panel[0] + 1.0, l.panel[1] + 1.0]),
            Some(Hit::Panel)
        );
        assert_eq!(hit(&l, [5.0, 5.0]), None);
    }

    #[test]
    fn the_icon_animations_load_with_every_frame() {
        // Needs the game's install; skipped without it.
        let Ok(mut fs) =
            iron_dunes_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut images = ImageLoader::new(&mut fs);
        let library = crate::anim2d::Library::new(images.animations(&mut fs));
        for kind in crate::anim2d::Kind::ALL {
            let t = library
                .templates
                .get(&kind)
                .unwrap_or_else(|| panic!("{kind:?}"));
            assert!(t.frames.iter().all(Option::is_some), "{kind:?}");
        }
        let heal = &library.templates[&crate::anim2d::Kind::DefaultHeal];
        // `LOOP`, 30 ms (one frame), random start, 16 frames.
        assert_eq!((heal.mode, heal.delay, heal.random_start), (3, 1, true));
        assert_eq!(heal.frames.len(), 16);
        let timed = &library.templates[&crate::anim2d::Kind::BombTimed];
        assert_eq!((timed.mode, timed.delay, timed.frames.len()), (1, 30, 21));
    }

    #[test]
    fn veterancy_images_load_at_their_mapped_size() {
        // Needs the game's install; skipped without it.
        let Ok(mut fs) =
            iron_dunes_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut images = ImageLoader::new(&mut fs);
        let sizes: Vec<_> = [&b"SCVeter1"[..], b"SCVeter2", b"SCVeter3"]
            .iter()
            .map(|n| images.find_sized(&mut fs, n).map(|(_, size)| size))
            .collect();
        assert_eq!(
            sizes,
            [Some([5.0, 5.0]), Some([5.0, 8.0]), Some([5.0, 11.0])]
        );
    }

    #[test]
    fn the_secret_units_cameos_are_built_in() {
        // Needs the game's install (the stock images load first); skipped
        // without it.
        let Ok(mut fs) =
            iron_dunes_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut images = ImageLoader::new(&mut fs);
        let sizes: Vec<_> = [
            &b"IDTectPortrait_L"[..],
            b"IDTectButton",
            b"IDTectBreath",
            b"IDTectStomp",
            b"IDTectRoar",
            b"IDTectBurrow",
        ]
        .iter()
        .map(|n| images.find_sized(&mut fs, n).map(|(_, size)| size))
        .collect();
        let button = Some([60.0, 48.0]);
        assert_eq!(
            sizes,
            [Some([120.0, 96.0]), button, button, button, button, button]
        );
    }

    #[test]
    fn a_non_factory_has_no_queue_column() {
        let a = layout(&bar(3, 0, false), 1280.0, 800.0);
        let b = layout(&bar(3, 0, true), 1280.0, 800.0);
        assert!(a.panel[2] < b.panel[2]);
    }
}

#[cfg(test)]
mod disguise_tests {
    //! `setPortraitByObject`'s disguised-enemy swap: an enemy of a
    //! disguised bomb truck sees its disguise's template and player; its
    //! owner and its allies see the truck itself.
    use super::disguised_enemy;
    use iron_dunes_core::dict::{Dict, DictValue};
    use iron_dunes_core::random::Random;
    use iron_dunes_data::GameData;
    use iron_dunes_formats::ini::LoadType;
    use iron_dunes_logic::body::BodyGlobals;
    use iron_dunes_logic::frame::update_objects;
    use iron_dunes_logic::minefield::MinefieldGlobals;
    use iron_dunes_logic::object::{new_object, set_position, NewObjectContext, ObjectList};
    use iron_dunes_logic::pathfind;
    use iron_dunes_logic::player::{NewGameContext, PlayerList, Relationship};
    use iron_dunes_logic::stealth;
    use iron_dunes_logic::team::TeamFactory;
    use iron_dunes_logic::terrain::Terrain;
    use iron_dunes_map::height_map::WorldHeightMap;
    use iron_dunes_map::sides::{SidesInfo, SidesList};

    const OBJECTS: &str = "\
PlayerTemplate FactionAmerica
  Side = America
  PlayableSide = Yes
End
Object BombTruck
  KindOf = VEHICLE DISGUISER
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Behavior = StealthUpdate ModuleTag_Stealth
    InnateStealth = Yes
    StealthDelay = 0
    DisguisesAsTeam = Yes
    DisguiseTransitionTime = 100
    DisguiseRevealTransitionTime = 1000
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
Object LookModel
  KindOf = VEHICLE
  Body = ActiveBody ModuleTag_Body
    MaxHealth = 100.0
    InitialHealth = 100.0
  End
  Geometry = CYLINDER
  GeometryMajorRadius = 8.0
End
";

    fn relate(ctx: &mut NewObjectContext<'_>, a: usize, b: usize, r: Relationship) {
        ctx.players.players[a].relations.insert(b, r);
        ctx.players.players[b].relations.insert(a, r);
    }

    fn spawn(
        list: &mut ObjectList,
        ctx: &mut NewObjectContext<'_>,
        name: &[u8],
        player: usize,
        pos: [f32; 3],
    ) -> usize {
        let template = ctx.things.find_index(name).unwrap();
        let team = ctx.players.players[player].default_team.unwrap();
        let object = new_object(list, ctx, template, Some(team), 0).unwrap();
        set_position(list, ctx, object, pos).unwrap();
        object
    }

    #[test]
    fn an_enemys_disguised_truck_shows_its_disguise_and_the_disguises_player() {
        let mut data = GameData::default();
        data.init_upgrade_center();
        data.load_ini(OBJECTS.as_bytes(), LoadType::Overwrite, None)
            .unwrap();
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut sides = SidesList::default();
        for (name, human) in [
            ("", false),
            ("Truck", false),
            ("Seen", true),
            ("Model", false),
        ] {
            let mut dict = Dict::default();
            let mut put = |key: &[u8], value| dict.set(keys.name_to_key(key), value);
            put(b"playerName", DictValue::AsciiString(name.into()));
            put(b"playerIsHuman", DictValue::Bool(human));
            put(
                b"playerFaction",
                DictValue::AsciiString("FactionAmerica".into()),
            );
            sides.sides.push(SidesInfo {
                dict,
                ..SidesInfo::default()
            });
        }
        sides.validate_sides(&mut keys).unwrap();
        let mut players = PlayerList::new(&mut keys);
        let mut teams = TeamFactory::default();
        let mut game = NewGameContext {
            name_keys: &mut keys,
            player_templates: &mut data.player_templates,
            default_starting_cash: 0,
            game_info_starting_cash: None,
            force_skirmish_ai: false,
            ranks: &data.ranks,
            network: false,
            waypoints: &[],
        };
        players.new_game(&mut teams, &mut sides, &mut game).unwrap();
        let index = |name: &[u8]| players.players.iter().position(|p| p.name == name).unwrap();
        let (owner, seen, model_player) = (index(b"Truck"), index(b"Seen"), index(b"Model"));
        let height_map = WorldHeightMap {
            width: 41,
            height: 41,
            data: vec![0; 41 * 41],
            boundaries: vec![(40, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let mut list = ObjectList::default();
        list.partition.init(&data.global_data, Some(&terrain));
        let mut random = Random::new(1);
        let mut keys = std::mem::take(&mut data.name_keys);
        let mut ctx = NewObjectContext {
            things: &data.things,
            locomotors: &data.locomotors,
            players: &mut players,
            teams: &mut teams,
            name_keys: &mut keys,
            random: &mut random,
            enable_repulsors: false,
            frame: 0,
            base_regen_health_percent_per_second: 0.0,
            force_idle_frames: 0,
            base_value_per_supply_box: 100,
            max_tunnel_capacity: 10,
            upgrades: &data.upgrades,
            commands: &data.commands,
            ai_data: &data.ai_data,
            weapons: &data.weapons,
            ocls: &data.ocls,
            fx_lists: &data.fx_lists,
            crates: &data.crates,
            ranks: &data.ranks,
            special_powers: &data.special_powers,
            sciences: &data.sciences,
            armors: &data.armor,
            player_templates: &data.player_templates,
            body: BodyGlobals::new(&data.global_data),
            minefield: MinefieldGlobals::new(&data.global_data),
            terrain: Some(&terrain),
            art: None,
        };
        pathfind::new_map(&mut list, &ctx);
        relate(&mut ctx, owner, seen, Relationship::Enemies);
        relate(&mut ctx, owner, model_player, Relationship::Allies);
        let truck = spawn(
            &mut list,
            &mut ctx,
            b"BombTruck",
            owner,
            [100.0, 100.0, 0.0],
        );
        let model = spawn(
            &mut list,
            &mut ctx,
            b"LookModel",
            model_player,
            [300.0, 300.0, 0.0],
        );
        let model_template = list.objects[model].template;

        assert_eq!(
            disguised_enemy(&list, &ctx, truck, seen),
            None,
            "an undisguised truck is the truck"
        );
        stealth::disguise_as_object(&mut list, &ctx, truck, Some(model)).unwrap();
        for _ in 0..4 {
            update_objects(&mut list, &mut ctx).unwrap();
        }

        assert_eq!(
            disguised_enemy(&list, &ctx, truck, seen),
            Some((model_template, Some(Some(model_player)))),
            "the enemy sees the disguise and its player's upgrades"
        );
        assert_eq!(
            disguised_enemy(&list, &ctx, truck, model_player),
            None,
            "an ally of the truck sees the truck"
        );
        assert_eq!(
            disguised_enemy(&list, &ctx, truck, owner),
            None,
            "the owner sees the truck"
        );

        // `createMouseoverHint`: the same swap names and colours the
        // tooltip, unless the human is an observer.
        let tip = |viewer| crate::play::tip_identity(&list, &ctx, truck, viewer);
        let truck_template = list.objects[truck].template;
        assert_eq!(
            tip(seen),
            (model_template, Some(model_player), Some(model_player)),
            "an enemy's tooltip is the disguise's, in its player's colour"
        );
        assert_eq!(
            tip(model_player),
            (truck_template, Some(owner), Some(owner)),
            "an ally's tooltip is the truck's"
        );
        assert_eq!(tip(owner), (truck_template, Some(owner), Some(owner)));

        // `changeVisualDisguise`: everyone's drawable is the disguise's,
        // and an enemy's is in the disguise's player's colour.
        assert_eq!(crate::animate::drawn_template(&list, truck), model_template);
        ctx.players.players[owner].color = 0xff00_00ff;
        ctx.players.players[model_player].color = 0xff00_ff00;
        let colour = |viewer| crate::watch3d::drawn_house_colour(&list, &ctx, truck, viewer);
        let (blue, green) = ([0.0, 0.0, 1.0], [0.0, 1.0, 0.0]);
        assert_eq!(
            colour(Some(seen)),
            green,
            "an enemy sees the disguise's colour"
        );
        assert_eq!(colour(Some(model_player)), blue, "an ally sees the truck's");
        assert_eq!(colour(Some(owner)), blue);
        assert_eq!(colour(None), blue);
        ctx.players.players[seen].observer = true;
        assert_eq!(
            crate::watch3d::drawn_house_colour(&list, &ctx, truck, Some(seen)),
            blue,
            "an observer sees the truck's colour"
        );
        assert_eq!(
            crate::play::tip_identity(&list, &ctx, truck, seen),
            (truck_template, Some(owner), Some(owner)),
            "an observer, as in a replay, sees the truck"
        );
    }
}
