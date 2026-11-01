// Based on EA's ScriptConditions.cpp; see reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ScriptConditions`: what scripts ask of the game.

use crate::object::{NewObjectContext, ObjectList};
use iron_dunes_map::script::Condition;
use iron_dunes_map::script_templates::CONDITION_TEMPLATES;
use std::io;

/// `ScriptConditions::evaluateCondition`.
pub(crate) fn evaluate_condition(
    _list: &mut ObjectList,
    _ctx: &mut NewObjectContext<'_>,
    c: &Condition,
) -> io::Result<bool> {
    let name = CONDITION_TEMPLATES
        .get(c.condition_type as usize)
        .map_or("?", |template| template.0);
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        format!("the script condition {name} is not ported"),
    ))
}
