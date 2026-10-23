// Based on EA's WorldHeightMap.cpp, MapObject.h, MapReaderWriterInfo.h and
// GameCommon.cpp; see reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MapObject`: the objects, waypoints, lights and scorch marks a map
//! places, read from `Object` chunks inside `ObjectsList`.
use crate::height_map::MAP_HEIGHT_SCALE;
use iron_dunes_core::dict::{Dict, DictValue};
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_formats::chunk::{ChunkInfo, ChunkInput};
use std::f32::consts::PI;
use std::io;

/// `K_OBJECTS_VERSION_2`: objects carry a property dictionary. Up to this
/// version their height is discarded.
pub const K_OBJECTS_VERSION_2: u16 = 2;
/// `MAP_XY_FACTOR`: world units per height map cell.
pub const MAP_XY_FACTOR: f32 = 10.0;

/// `FLAG_ROAD_POINT1` and the other `m_flags` bits.
pub const FLAG_DRAWS_IN_MIRROR: i32 = 0x01;
pub const FLAG_ROAD_POINT1: i32 = 0x02;
pub const FLAG_ROAD_POINT2: i32 = 0x04;
pub const FLAG_ROAD_CORNER_ANGLED: i32 = 0x08;
pub const FLAG_BRIDGE_POINT1: i32 = 0x10;
pub const FLAG_BRIDGE_POINT2: i32 = 0x20;
pub const FLAG_ROAD_CORNER_TIGHT: i32 = 0x40;
pub const FLAG_ROAD_JOIN: i32 = 0x80;
pub const FLAG_DONT_RENDER: i32 = 0x100;

/// `MO_LIGHT` and the other runtime flags set as objects are read.
pub const MO_LIGHT: i32 = 0x02;
pub const MO_WAYPOINT: i32 = 0x04;
pub const MO_SCORCH: i32 = 0x08;

/// `MapObject`, as read. The original also looks up the thing template by
/// name (`findTemplate(name, FALSE)`); that is left to the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct MapObject {
    pub location: [f32; 3],
    /// A thing template name (or a waypoint, light or scorch name).
    pub name: Vec<u8>,
    /// Radians, normalized to (-PI, PI].
    pub angle: f32,
    pub flags: i32,
    pub properties: Dict,
    /// `MO_WAYPOINT`, `MO_LIGHT` and `MO_SCORCH`.
    pub runtime_flags: i32,
}

impl MapObject {
    pub fn is_waypoint(&self) -> bool {
        self.runtime_flags & MO_WAYPOINT != 0
    }

    pub fn is_light(&self) -> bool {
        self.runtime_flags & MO_LIGHT != 0
    }

    pub fn is_scorch(&self) -> bool {
        self.runtime_flags & MO_SCORCH != 0
    }
}

/// `normalizeAngle`: into (-PI, PI] by steps of 2 PI in single precision;
/// NaN is 0. An infinite or huge angle, which the original never finishes
/// stepping, is an error.
pub fn normalize_angle(mut angle: f32) -> io::Result<f32> {
    if angle.is_nan() {
        return Ok(0.0);
    }
    let step = |angle: f32, next: f32| {
        if next == angle {
            Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("angle {angle} never normalizes"),
            ))
        } else {
            Ok(next)
        }
    };
    while angle > PI {
        angle = step(angle, angle - 2.0 * PI)?;
    }
    while angle <= -PI {
        angle = step(angle, angle + 2.0 * PI)?;
    }
    Ok(angle)
}

/// `ParseObjectData`: position, angle, flags, name and, from version 2, a
/// dictionary. An object below -1000 or above 1593.75 is dropped once
/// read. Otherwise its type tests key `waypointID`, `lightHeightAboveTerrain`
/// and `scorchType` (static keys, keyed on first use) in that order.
pub fn parse_object<U>(
    file: &mut ChunkInput<'_, U>,
    info: &ChunkInfo,
    name_keys: &mut NameKeyGenerator,
) -> io::Result<Option<MapObject>> {
    let mut location = [0.0; 3];
    for value in &mut location {
        *value = file.read_real()?;
    }
    let (min_z, max_z) = (-100.0 * MAP_XY_FACTOR, 255.0 * 10.0 * MAP_HEIGHT_SCALE);
    if info.version <= K_OBJECTS_VERSION_2 {
        location[2] = 0.0;
    }
    let angle = file.read_real()?;
    let flags = file.read_int()?;
    let name = file.read_ascii_string()?;
    let properties = if info.version >= K_OBJECTS_VERSION_2 {
        file.read_dict(name_keys)?
    } else {
        Dict::default()
    };
    if location[2] < min_z || location[2] > max_z {
        return Ok(None);
    }
    let mut object = MapObject {
        location,
        name,
        angle: normalize_angle(angle)?,
        flags,
        properties,
        runtime_flags: 0,
    };
    let mut test = |name: &[u8], real: bool, flag: i32| {
        let key = name_keys.name_to_key(name);
        let typed = match object.properties.get(key) {
            Some(DictValue::Int(_)) => !real,
            Some(DictValue::Real(_)) => real,
            _ => false,
        };
        if typed {
            object.runtime_flags |= flag;
        }
    };
    test(b"waypointID", false, MO_WAYPOINT);
    test(b"lightHeightAboveTerrain", true, MO_LIGHT);
    test(b"scorchType", false, MO_SCORCH);
    Ok(Some(object))
}
