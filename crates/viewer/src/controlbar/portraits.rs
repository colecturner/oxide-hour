//! The right HUD's portrait and upgrade cameos (`setPortraitByObject`), as
//! an observer or a disguised enemy shows them.

use super::*;

/// `setPortraitByObject`'s upgrade cameos for `object`: the template's
/// `UpgradeCameo1` to `5` that name an upgrade, each enabled once the
/// object has it or its controlling player has completed it.
pub(super) fn upgrade_cameos(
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
pub(super) fn upgrade_cameos_as(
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
pub(super) fn portrait_by_object(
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
        << oxide_hour_data::thing::KIND_OF_NAMES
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
pub(super) fn disguised_enemy(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    viewer: usize,
) -> Option<(usize, Option<Option<usize>>)> {
    use oxide_hour_logic::module::{ModuleKind, ModuleState};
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
