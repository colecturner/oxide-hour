//! Building a [`Bar`] from the logic's state on the worker thread
//! (`ControlBar::populateCommand` and `getCommandAvailability`): each command
//! button's action, image, availability and veterancy, the prerequisites, the
//! structure inventory, weapon switches, the OCL timer and the multiple
//! selection's bar (`populateMultiSelect`).

use super::*;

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

/// `ThingTemplate::isEquivalentTo`: the same template, one reskinned from
/// the other or both from the same, or one a build variation of the other.
pub(super) fn equivalent(ctx: &NewObjectContext<'_>, a: usize, b: usize) -> bool {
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
pub(super) const MAX_PREREQ: usize = 32;

/// `ProductionPrerequisite::getRequiresList` for each of the thing's
/// prerequisites. `calcNumPrereqUnitsOwned` counts the player's live,
/// finished objects (`countObjectsByThingTemplate`'s default
/// `ignoreUnderConstruction`); an `Object` line's later names are
/// `UNIT_OR_WITH_PREV`, lumped into the last one's count, which keeps
/// retail's text: only the last two names of an unmet line show, "A or B".
pub(super) fn requires(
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

pub(super) fn is_kind(ctx: &NewObjectContext<'_>, template: usize, name: &str) -> bool {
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
pub(super) fn switch_weapon(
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
pub(super) const STRUCTURE_INVENTORY_BUTTONS: usize = 10;

/// Passed to [`make_button`] as an `EXIT_CONTAINER` rider for an empty
/// structure inventory slot: no object, the command's own image.
pub(super) const EMPTY_INVENTORY_SLOT: usize = usize::MAX;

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
pub(super) fn structure_inventory(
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
pub(super) fn make_button(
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
pub(super) fn thing_veterancy(ctx: &NewObjectContext<'_>, player: usize, thing: usize) -> usize {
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
pub(super) fn veterancy_overlay(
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
pub(super) fn lacks_science(ctx: &NewObjectContext<'_>, player: usize, b: usize) -> bool {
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
pub(super) fn command_slots(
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
