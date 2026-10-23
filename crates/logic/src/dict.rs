// Based on EA's Dict.cpp and .h; see reference/chunk.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Dict`'s typed getters: a value missing or of another type does not
//! exist (`None`).
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKey;

/// `getAsciiString`.
pub fn ascii(dict: &Dict, key: NameKey) -> Option<Vec<u8>> {
    match dict.get(key) {
        Some(DictValue::AsciiString(value)) => Some(value.clone()),
        _ => None,
    }
}

/// `getUnicodeString`.
pub fn unicode(dict: &Dict, key: NameKey) -> Option<Vec<u16>> {
    match dict.get(key) {
        Some(DictValue::UnicodeString(value)) => Some(value.clone()),
        _ => None,
    }
}

/// `getBool`.
pub fn boolean(dict: &Dict, key: NameKey) -> Option<bool> {
    match dict.get(key) {
        Some(DictValue::Bool(value)) => Some(*value),
        _ => None,
    }
}

/// `getInt`.
pub fn int(dict: &Dict, key: NameKey) -> Option<i32> {
    match dict.get(key) {
        Some(DictValue::Int(value)) => Some(*value),
        _ => None,
    }
}

/// `getReal`.
pub fn real(dict: &Dict, key: NameKey) -> Option<f32> {
    match dict.get(key) {
        Some(DictValue::Real(value)) => Some(*value),
        _ => None,
    }
}
