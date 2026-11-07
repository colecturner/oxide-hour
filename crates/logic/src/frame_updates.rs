// Based on EA's EMPUpdate.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Update modules dispatched from [`crate::frame`] whose logic lives
//! here rather than in the module's own port.
use crate::object::{NewObjectContext, ObjectList};
use crate::properties;
use iron_dunes_data::module::EmpUpdateModuleData;
use std::io;

/// `EMPUpdate::update`, without the drawable's scale, tint and color
/// flash: the disable attack at the start-fade frame, and death once the
/// life has run out. Every frame.
pub(crate) fn update_emp(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    module: usize,
    data: &EmpUpdateModuleData,
) -> io::Result<u32> {
    properties::update_emp(list, ctx, object, module, data)
}
