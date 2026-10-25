//! `AutoFindHealingUpdate`: a computer player's idle, hurt unit looks for
//! a heal pad every so often.

use crate::game_logic::is_kind_of;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList};
use crate::player::PlayerType;
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::AutoFindHealingUpdateModuleData;
use std::io;

/// `AutoFindHealingUpdate::update`, every frame: nothing for a human
/// player's unit; otherwise it waits its scan frames between scans. A
/// scan needs an AI and is over unless the body (an inactive one has no
/// health) is at most the never heal fraction of its maximum; then the
/// unit, idle (the only AI state ported), looks for the closest heal pad
/// in its scan range. Finding one and being told to get healed is not
/// ported, so any heal pad on the map is an error: without one, the
/// search finds nothing whatever order the partition visits objects in.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &AutoFindHealingUpdateModuleData,
) -> io::Result<u32> {
    let player = controlling_player(list, ctx, object);
    if ctx.players.players[player].player_type == PlayerType::Human {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let o = &mut list.objects[object];
    let ModuleState::AutoFindHealing { next_scan_frames } = &mut o.modules[module].state else {
        unreachable!("an AutoFindHealingUpdate");
    };
    if *next_scan_frames > 0 {
        *next_scan_frames -= 1;
        return Ok(UPDATE_SLEEP_NONE);
    }
    *next_scan_frames = data.scan_frames as i32;
    let has_ai = o
        .modules
        .iter()
        .any(|m| matches!(m.state, ModuleState::Ai(_)));
    if !has_ai {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let (health, max_health) = o
        .body
        .and_then(|b| match &o.modules[b].state {
            ModuleState::ActiveBody(body) => Some((body.current_health, body.max_health)),
            _ => None,
        })
        .unwrap_or((0.0, 0.0));
    if health > max_health * data.never_heal {
        return Ok(UPDATE_SLEEP_NONE);
    }
    let heal_pad = list
        .objects
        .iter()
        .any(|other| is_kind_of(&ctx.things.templates[other.template], "HEAL_PAD"));
    if heal_pad {
        return Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "a hurt unit's search for a heal pad is not ported",
        ));
    }
    Ok(UPDATE_SLEEP_NONE)
}
