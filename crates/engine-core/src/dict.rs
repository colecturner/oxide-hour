// Based on EA's Dict.cpp and .h; see reference/chunk.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Dict`: typed values by name key, as maps store object and player
//! properties.
use crate::name_key::NameKey;
use std::collections::BTreeMap;

/// `Dict::MAX_LEN`: the most pairs a dictionary holds.
pub const DICT_MAX_LEN: usize = 32767;

/// A `Dict` value; the variant is its `DataType`.
#[derive(Debug, Clone, PartialEq)]
pub enum DictValue {
    Bool(bool),
    Int(i32),
    Real(f32),
    AsciiString(Vec<u8>),
    /// UTF-16 code units (`WideChar` is 16 bits on Windows).
    UnicodeString(Vec<u16>),
}

/// `Dict`. The original keeps its pairs sorted by key and replaces the
/// value and type of a key set again; iteration is in key order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Dict {
    pairs: BTreeMap<NameKey, DictValue>,
}

impl Dict {
    /// `setBool` and the other setters.
    pub fn set(&mut self, key: NameKey, value: DictValue) {
        self.pairs.insert(key, value);
    }

    pub fn get(&self, key: NameKey) -> Option<&DictValue> {
        self.pairs.get(&key)
    }

    /// `getPairCount`.
    pub fn len(&self) -> usize {
        self.pairs.len()
    }

    pub fn is_empty(&self) -> bool {
        self.pairs.is_empty()
    }

    /// The pairs in key order, as `getNthKey` and `getNthType` index them.
    pub fn iter(&self) -> impl Iterator<Item = (NameKey, &DictValue)> {
        self.pairs.iter().map(|(&key, value)| (key, value))
    }
}
