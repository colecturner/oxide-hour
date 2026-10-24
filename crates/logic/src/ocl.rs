// Based on EA's OCLUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `OCLUpdate`: an object creation list run at random intervals, while
//! the object is built and (if faction triggered) a playable side
//! controls it.
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::update::UPDATE_SLEEP_NONE;
use crate::upgrade::controlling_player;
use iron_dunes_data::module::OclUpdateModuleData;
use std::io;

/// `OCLUpdate`'s state.
#[derive(Debug, Clone, PartialEq)]
pub struct OclUpdate {
    /// `m_nextCreationFrame`, 0 until the timer first starts.
    pub next_creation_frame: u32,
    pub timer_started_frame: u32,
    pub is_faction_neutral: bool,
    pub current_player_color: u32,
}

impl Default for OclUpdate {
    fn default() -> Self {
        Self {
            next_creation_frame: 0,
            timer_started_frame: 0,
            is_faction_neutral: true,
            current_player_color: 0,
        }
    }
}

/// `setNextCreationFrame`: a logic random delay from now.
fn set_next_creation_frame(
    state: &mut OclUpdate,
    data: &OclUpdateModuleData,
    ctx: &mut NewObjectContext<'_>,
) {
    let delay = ctx
        .random
        .inclusive_i32(data.min_delay as i32, data.max_delay as i32) as u32;
    state.timer_started_frame = ctx.frame;
    state.next_creation_frame = ctx.frame.wrapping_add(delay);
}

/// `OCLUpdate::update`, every frame. A disabled object pushes the next
/// creation back a frame. A faction triggered one waits while no
/// playable side controls the object, starting the timer again on
/// capture or when the controlling player's color changes. Once the
/// creation frame has come and the object is built, the first time only
/// starts the timer; later, the timer starts again and the list is run
/// (not ported).
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &OclUpdateModuleData,
) -> io::Result<u32> {
    let disabled = list.objects[object].disabled_mask != 0;
    let building = list.objects[object].status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
    let player = controlling_player(list, ctx, object);
    let ModuleState::Ocl(state) = &mut list.objects[object].modules[module].state else {
        unreachable!("an OCLUpdate module");
    };
    if disabled {
        state.next_creation_frame = state.next_creation_frame.wrapping_add(1);
        return Ok(UPDATE_SLEEP_NONE);
    }
    if data.is_faction_triggered {
        let player = &ctx.players.players[player];
        let playable = player
            .template
            .is_some_and(|t| ctx.player_templates.templates[t].playable_side);
        let color = player.color;
        if state.is_faction_neutral {
            if playable {
                state.current_player_color = color;
                state.is_faction_neutral = false;
                set_next_creation_frame(state, data, ctx);
            }
        } else if !playable {
            state.is_faction_neutral = true;
        } else if color != state.current_player_color {
            state.current_player_color = color;
            set_next_creation_frame(state, data, ctx);
        }
        if state.is_faction_neutral {
            return Ok(UPDATE_SLEEP_NONE);
        }
    }
    // shouldCreate.
    if ctx.frame < state.next_creation_frame || building {
        return Ok(UPDATE_SLEEP_NONE);
    }
    if state.next_creation_frame == 0 {
        set_next_creation_frame(state, data, ctx);
        return Ok(UPDATE_SLEEP_NONE);
    }
    set_next_creation_frame(state, data, ctx);
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "running an OCLUpdate's object creation list is not ported",
    ))
}
