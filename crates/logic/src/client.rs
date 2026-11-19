// Based on EA's ControlBarCommand.cpp, InGameUI.cpp, PlaceEventTranslator.cpp
// and BuildAssistant.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The questions a game client asks the logic while drawing the control
//! bar and the placement cursor. Every function here only reads the logic's
//! state (a name key the logic already holds is looked up, not added), so
//! a client calling them leaves a replay's frames unchanged.

use std::io;

use crate::build_assistant::{
    is_location_legal_to_build, CLEAR_PATH, NO_OBJECT_OVERLAP, TERRAIN_RESTRICTIONS,
};
use crate::object::{NewObjectContext, ObjectList};
use crate::production::ProductionEntry;

/// The command buttons an object's control bar shows, as indices into
/// `ctx.commands.buttons`: a script's overrides, else its set's
/// (`CommandSet::getCommandButton`).
pub fn command_buttons(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> Vec<usize> {
    crate::command_button::command_buttons_of(list, ctx, object)
}

/// The player that controls an object.
pub fn controlling_player(list: &ObjectList, ctx: &NewObjectContext<'_>, object: usize) -> usize {
    crate::upgrade::controlling_player(list, ctx, object)
}

/// `ContainModuleInterface::getApparentControllingPlayer(observing)`: a
/// garrison's apparent controller (its pre-rider team's player while all
/// its riders are undetected stealth garrisoners and `observing` is not an
/// ally), `None` for an object that is no garrison.
pub fn apparent_controlling_player(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    observing: usize,
) -> Option<usize> {
    crate::command_button::apparent_controlling_player(list, ctx, object, observing)
}

/// `BuildAssistant::isPossibleToMakeUnit`: a button of the builder's set
/// makes the thing and the player can build it (prerequisites, limits).
pub fn is_possible_to_make_unit(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    builder: usize,
    thing: usize,
) -> bool {
    crate::ai_player::is_possible_to_make_unit(list, ctx, builder, thing)
}

/// `ThingTemplate::calcCostToBuild` for the player.
pub fn cost_to_build(ctx: &mut NewObjectContext<'_>, player: usize, thing: usize) -> i32 {
    crate::ai_player::calc_cost_to_build(ctx, player, thing)
}

/// `Object::canProduceUpgrade`: a button of the object's set makes it.
pub fn can_produce_upgrade(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    upgrade: usize,
) -> bool {
    crate::command_button::can_produce_upgrade(list, ctx, object, upgrade)
}

/// `ProductionUpdate::getPercentComplete` for a queue entry, 0 to 100,
/// with the total `ProductionUpdate::update` compares against.
pub fn percent_complete(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    factory: usize,
    entry: &ProductionEntry,
) -> f32 {
    let total = match entry.upgrade {
        Some(upgrade) => (ctx.upgrades.templates[upgrade].build_time * 30.0) as i32,
        None => {
            let player = controlling_player(list, ctx, factory);
            crate::production::calc_time_to_build(list, ctx, player, entry.unit)
        }
    };
    percent(entry.frames_under_construction, total)
}

fn percent(frames: i32, total: i32) -> f32 {
    if total <= 0 {
        return 100.0;
    }
    (frames as f32 / total as f32 * 100.0).clamp(0.0, 100.0)
}

/// The legality options `InGameUI::handleBuildPlacements` and
/// `PlaceEventTranslator` pass (`USE_QUICK_PATHFIND`, `SHROUD_REVEALED`
/// and the stealth flags have no effect in the ported test).
pub const PLACEMENT_OPTIONS: u32 = TERRAIN_RESTRICTIONS | CLEAR_PATH | NO_OBJECT_OVERLAP;

/// `BuildAssistant::isLocationLegalToBuild` with the placement cursor's
/// options: whether `builder` may put `plan` at `pos` turned by `angle`.
pub fn is_placement_legal(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
    plan: usize,
    angle: f32,
    builder: usize,
) -> io::Result<bool> {
    let player = controlling_player(list, ctx, builder);
    is_location_legal_to_build(
        list,
        ctx,
        pos,
        plan,
        angle,
        PLACEMENT_OPTIONS,
        builder,
        player,
    )
}

/// `ContainModuleInterface::getContainerPipsToShow` with its Helix,
/// Overlord and bike overrides, and how many riders are infantry: the
/// slots, the slots in use and the infantry count, or None when the
/// container shows no pips.
pub fn container_pips(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    container: usize,
) -> Option<(i32, i32, usize)> {
    crate::contain::container_pips(list, ctx, container)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_is_the_frame_share_of_the_total() {
        assert_eq!(percent(0, 300), 0.0);
        assert_eq!(percent(150, 300), 50.0);
        assert_eq!(percent(400, 300), 100.0);
        assert_eq!(percent(5, 0), 100.0);
    }

    #[test]
    fn placement_uses_the_cursors_options() {
        assert_eq!(PLACEMENT_OPTIONS, 0x01 | 0x02 | 0x04);
    }
}
