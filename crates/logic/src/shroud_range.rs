// Based on EA's DynamicShroudClearingRangeUpdate.cpp and .h and
// Object.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `DynamicShroudClearingRangeUpdate`: an object whose shroud clearing
//! range grows from nothing, holds, then shrinks to a final vision, set on
//! the object every so often. Its grid decals are the client's.

use crate::minefield::bounding_circle_radius;
use crate::module::ModuleState;
use crate::object::{NewObjectContext, ObjectList, OBJECT_STATUS_UNDER_CONSTRUCTION};
use crate::partition::handle_partition_cell_maintenance;
use crate::update::UPDATE_SLEEP_NONE;
use iron_dunes_data::module::DynamicShroudClearingRangeUpdateModuleData;
use iron_dunes_data::thing::GeometryInfo;

/// `DSCRU_STATE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShroudRangeState {
    NotStartedYet,
    Growing,
    Sustaining,
    Shrinking,
    DoneForever,
    Sleeping,
}

/// The module's state; the deadlines count down with the state count.
#[derive(Debug, Clone, PartialEq)]
pub struct ShroudRange {
    pub state: ShroudRangeState,
    pub state_count_down: i32,
    pub grow_start_deadline: u32,
    pub sustain_deadline: u32,
    pub shrink_start_deadline: u32,
    pub done_forever_frame: u32,
    pub change_interval_countdown: u32,
    pub native_clearing_range: f32,
    pub current_clearing_range: f32,
}

impl ShroudRange {
    /// The constructor's state, with the native range the module captured.
    /// `native` is `Object::getShroudClearingRange`, so a caller that
    /// starts from a template must use [`native_clearing_range`]
    /// (or [`ShroudRange::new_from_object`]) to get the under-construction
    /// and no-controller cases right.
    pub fn new(data: &DynamicShroudClearingRangeUpdateModuleData, now: u32, native: f32) -> Self {
        let count = data.shrink_delay.wrapping_add(data.shrink_time);
        let grow_start_deadline = count.wrapping_sub(data.grow_delay);
        Self {
            state: ShroudRangeState::NotStartedYet,
            state_count_down: count as i32,
            grow_start_deadline,
            sustain_deadline: grow_start_deadline.wrapping_sub(data.grow_time),
            shrink_start_deadline: count.wrapping_sub(data.shrink_delay),
            done_forever_frame: now.wrapping_add(count as i32 as u32),
            change_interval_countdown: 0,
            native_clearing_range: native,
            current_clearing_range: 0.0,
        }
    }

    /// `DynamicShroudClearingRangeUpdate`'s constructor through
    /// `Object::getShroudClearingRange`: a template's `-1` clearing range
    /// means its vision range, an object still under construction sees
    /// only its bounding circle, and an object with no controlling player
    /// keeps the constructor's default of 200.
    pub fn new_from_object(
        data: &DynamicShroudClearingRangeUpdateModuleData,
        now: u32,
        template_clearing_range: f32,
        vision_range: f32,
        geometry: &GeometryInfo,
        status: u128,
        has_controller: bool,
    ) -> Self {
        let native = native_clearing_range(
            template_clearing_range,
            vision_range,
            geometry,
            status,
            has_controller,
        );
        Self::new(data, now, native)
    }
}

/// The constructor's `m_nativeClearingRange`: `Object::getShroudClearingRange`
/// reads the object's clearing range (a template's `-1` having become its
/// vision range) unless the object is still under construction, when it
/// reads the bounding circle instead. With no controlling player the
/// original returns before capturing and keeps its 200 default.
pub fn native_clearing_range(
    template_clearing_range: f32,
    vision_range: f32,
    geometry: &GeometryInfo,
    status: u128,
    has_controller: bool,
) -> f32 {
    if !has_controller {
        return 200.0;
    }
    if status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 {
        return bounding_circle_radius(geometry);
    }
    if template_clearing_range == -1.0 {
        vision_range
    } else {
        template_clearing_range
    }
}

/// `DynamicShroudClearingRangeUpdate::update`, every frame: the state
/// follows the count down (or the failsafe frame), the range moves with
/// it, and each change interval (the grow interval while growing) it is
/// set on the object; after the final setting it sleeps, still updating.
pub(crate) fn update(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &DynamicShroudClearingRangeUpdateModuleData,
) -> u32 {
    let ModuleState::ShroudRange(s) = &mut list.objects[object].modules[module].state else {
        unreachable!("a DynamicShroudClearingRangeUpdate");
    };
    if s.state == ShroudRangeState::Sleeping {
        return UPDATE_SLEEP_NONE;
    }
    let count = s.state_count_down;
    if count <= 0 || ctx.frame > s.done_forever_frame {
        s.state = ShroudRangeState::DoneForever;
    } else if count as u32 <= s.shrink_start_deadline {
        s.state = ShroudRangeState::Shrinking;
    } else if count as u32 <= s.sustain_deadline {
        s.state = ShroudRangeState::Sustaining;
    } else if count as u32 <= s.grow_start_deadline {
        s.state = ShroudRangeState::Growing;
    }
    match s.state {
        ShroudRangeState::Growing => {
            s.current_clearing_range += s.native_clearing_range / (data.grow_time as f32).max(1.0);
            if s.current_clearing_range >= s.native_clearing_range {
                s.state = ShroudRangeState::Sustaining;
            }
        }
        ShroudRangeState::Sustaining => s.current_clearing_range = s.native_clearing_range,
        ShroudRangeState::Shrinking => {
            s.current_clearing_range -=
                (s.native_clearing_range - data.final_vision) / (data.shrink_time as f32).max(1.0);
        }
        ShroudRangeState::DoneForever => s.current_clearing_range = data.final_vision,
        ShroudRangeState::NotStartedYet | ShroudRangeState::Sleeping => {}
    }
    if s.state_count_down > 0 {
        s.state_count_down -= 1;
    }
    if s.change_interval_countdown > 0 {
        s.change_interval_countdown -= 1;
    } else {
        s.change_interval_countdown = if s.state == ShroudRangeState::Growing {
            data.grow_interval
        } else {
            data.change_interval
        };
        let range = s.current_clearing_range;
        if s.state == ShroudRangeState::DoneForever {
            s.state = ShroudRangeState::Sleeping;
        }
        set_shroud_clearing_range(list, ctx, object, range);
    }
    UPDATE_SLEEP_NONE
}

/// `Object::setShroudClearingRange`: a new range relooks, unless the
/// object is still at the origin.
pub(crate) fn set_shroud_clearing_range(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    range: f32,
) {
    let o = &mut list.objects[object];
    if range != o.shroud_clearing_range {
        o.shroud_clearing_range = range;
        if o.position != [0.0; 3] {
            handle_partition_cell_maintenance(list, ctx, object);
        }
    }
}
