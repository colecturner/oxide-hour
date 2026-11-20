//! The mouseover tooltip of a world object (`InGameUI::createMouseoverHint`)
//! and the small per-object facts it and the health bars read: disguise,
//! ammo pips, damage state.

use super::*;

/// `OBJECT_STATUS_SOLD`.
pub(super) const OBJECT_STATUS_SOLD: u128 = 1 << 19;
/// `DISABLED_HELD`'s bit in `m_disabledMask`.
pub(super) const DISABLED_HELD: u32 = 1 << 3;

/// `InGameUI::createMouseoverHint`'s tooltip for object `id`: its
/// `DisplayName` (else `ThingTemplate:<name>`), a supply warehouse's
/// remaining money (`TOOLTIP:SupplyWarehouse`) and, the skirmish being a
/// multiplayer game (`RecorderClass::isMultiplayer`), a playable side's
/// player name; shown only where the human's shroud is clear at the
/// object's cell, and never for an `OBJECT:Prop`. The player is a
/// garrison's apparent controller for the human, else the controller. A
/// disguised `DISGUISER` whose player is not allied with the human shows
/// an active human (not an observer, so not a replay's observer) its
/// disguise's name, player and colour.
pub(super) fn object_tip(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    human: usize,
    id: ObjectId,
    text: &generals::Text,
    names: &[String],
) -> Option<mouse_tip::ObjectTip> {
    let index = list.find(id)?;
    let o = &list.objects[index];
    let own = &ctx.things.templates[o.template];
    let (thing, who, colour_of) = tip_identity(list, ctx, index, human);
    let thing = &ctx.things.templates[thing];
    let display = text.fetch_raw(&thing.display_name);
    let mut str = display.clone().unwrap_or_else(|| {
        let mut label = b"ThingTemplate:".to_vec();
        label.extend_from_slice(&own.name);
        text.fetch_raw(&label).unwrap_or_default()
    });
    let boxes = o.modules.iter().find_map(|m| match &m.state {
        ModuleState::Dock(dock) if dock.is_warehouse => Some(dock.boxes_stored),
        _ => None,
    });
    if let Some(boxes) = boxes {
        let value = boxes * ctx.base_value_per_supply_box;
        if let Some(format) = text.fetch_raw(b"TOOLTIP:SupplyWarehouse") {
            str.push_str(&format.replacen("%d", &value.to_string(), 1));
        }
    }
    let who = who?;
    let player = ctx.players.players.get(who)?;
    let playable = player
        .template
        .and_then(|t| ctx.player_templates.templates.get(t))
        .is_some_and(|t| t.playable_side);
    let tooltip = if playable {
        format!("{str}\n{}", player_name(names, who))
    } else {
        str
    };
    let pm = &list.partition;
    let (x, y) = pm.world_to_cell(o.position[0], o.position[1]);
    let clear = pm
        .cell_at(x, y)
        .and_then(|c| pm.cells.get(c))
        .is_some_and(|cell| {
            human < cell.shroud.len() && cell.shroud_status(human) == CellShroudStatus::Clear
        });
    let prop = text.fetch_raw(b"OBJECT:Prop");
    if !clear || (display.is_some() && display == prop) {
        return None;
    }
    let c = colour_of
        .and_then(|p| ctx.players.players.get(p))
        .map_or(0, |p| p.color);
    Some(mouse_tip::ObjectTip {
        id,
        text: tooltip,
        colour: [(c >> 16) as u8, (c >> 8) as u8, c as u8],
    })
}

/// [`object_tip`]'s template, player and colour's player for `human`:
/// the player is a garrison's apparent controller for the human, else the
/// controller, and the colour the controller's indicator colour, a
/// garrison taking its apparent controller's. A disguised `DISGUISER`
/// whose player is not allied with the human's default team shows an
/// active human (not an observer, so not a replay's observer) its
/// disguise's template, player (`getNthPlayer`, none for an index of no
/// player) and that player's colour.
pub(crate) fn tip_identity(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    human: usize,
) -> (usize, Option<usize>, Option<usize>) {
    let o = &list.objects[index];
    let apparent = iron_dunes_logic::client::apparent_controlling_player(list, ctx, index, human);
    let player = apparent.unwrap_or_else(|| owner(ctx, o));
    if ctx.things.templates[o.template].kind_of & kind_bit("DISGUISER") != 0 {
        if let Some((template, disguise_player)) = disguise(o) {
            let client = ctx.players.players.get(human);
            let relation = client
                .and_then(|c| c.default_team)
                .map_or(Relationship::Neutral, |t| {
                    ctx.players.players[player].get_relationship(ctx.teams, t)
                });
            let active = client.is_some_and(|c| !c.observer && !c.is_player_dead);
            if relation != Relationship::Allies && active {
                let disguise_player = usize::try_from(disguise_player)
                    .ok()
                    .filter(|&p| p < ctx.players.players.len());
                return (template, disguise_player, disguise_player);
            }
        }
    }
    (o.template, Some(player), Some(player))
}

/// `StealthUpdate::isDisguised`'s template to look like and
/// `getDisguisedPlayerIndex`, for an object with a disguise.
pub(super) fn disguise(o: &Object) -> Option<(usize, i32)> {
    o.modules.iter().find_map(|m| match m.state {
        ModuleState::Stealth {
            disguise_as_template: Some(template),
            disguise_as_player_index,
            ..
        } => Some((template, disguise_as_player_index)),
        _ => None,
    })
}

/// `Object::getAmmoPipShowingInfo`: the first weapon whose template
/// `ShowsAmmoPips` (`findAmmoPipShowingWeapon`), its `ClipSize` and
/// `getRemainingAmmo` (none while `RELOADING_CLIP`, with `getStatus`'s
/// refresh: past the next fire frame it is ready or out of ammo).
pub(super) fn ammo_pips(o: &Object, ctx: &NewObjectContext<'_>) -> Option<(i32, i32)> {
    let now = ctx.frame;
    o.weapon_set.weapons.iter().flatten().find_map(|w| {
        let template = ctx.weapons.get(w.template)?;
        if !template.shows_ammo_pips {
            return None;
        }
        let reloading = now >= w.pre_attack_finished_frame
            && now < w.when_we_can_fire_again
            && w.status == WeaponStatus::ReloadingClip;
        Some((
            template.clip_size,
            if reloading { 0 } else { w.ammo_in_clip },
        ))
    })
}

/// The body's damage state (`BODY_PRISTINE` without an active body).
pub(super) fn damage_state(o: &Object) -> u8 {
    o.body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some(body.damage_state),
            _ => None,
        })
        .unwrap_or(0)
}
