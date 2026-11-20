// Based on EA's PolygonTrigger.cpp and .h and MapReaderWriterInfo.h; see
// reference/map.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `PolygonTrigger`: the named areas, water areas and rivers of the
//! `PolygonTriggers` chunk.
use crate::map_object::MAP_XY_FACTOR;
use oxide_hour_formats::chunk::ChunkInput;
use std::io;

/// `K_TRIGGERS_VERSION_1`: no water areas yet; a default one is added.
pub const K_TRIGGERS_VERSION_1: u16 = 1;
/// Adds the water area flag.
pub const K_TRIGGERS_VERSION_2: u16 = 2;
/// Adds the river flag and start.
pub const K_TRIGGERS_VERSION_3: u16 = 3;
/// Adds the layer name.
pub const K_TRIGGERS_VERSION_4: u16 = 4;

/// `PolygonTrigger`, as read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PolygonTrigger {
    pub trigger_name: Vec<u8>,
    pub layer_name: Vec<u8>,
    pub trigger_id: i32,
    pub is_water_area: bool,
    pub is_river: bool,
    pub river_start: i32,
    /// `ICoord3D` points.
    pub points: Vec<[i32; 3]>,
}

impl PolygonTrigger {
    /// `updateBounds`' `m_bounds`: low then high.
    fn bounds(&self) -> ([i32; 2], [i32; 2]) {
        let (mut lo, mut hi) = ([0x7f_fff0; 2], [-0x7f_fff0; 2]);
        for p in &self.points {
            for axis in 0..2 {
                lo[axis] = lo[axis].min(p[axis]);
                hi[axis] = hi[axis].max(p[axis]);
            }
        }
        (lo, hi)
    }

    /// `getCenterPoint`, without the height.
    pub fn center(&self) -> [f32; 2] {
        let (lo, hi) = self.bounds();
        [(lo[0] + hi[0]) as f32 / 2.0, (lo[1] + hi[1]) as f32 / 2.0]
    }

    /// `getRadius`: as the game has it, half the width with half the sum of
    /// the low and high `y`.
    pub fn radius(&self) -> f32 {
        let (lo, hi) = self.bounds();
        let half_width = (hi[0] - lo[0]) as f32 / 2.0;
        let half_height = (hi[1] + lo[1]) as f32 / 2.0;
        (half_height * half_height + half_width * half_width).sqrt()
    }

    /// `pointInTrigger`: within the points' bounds, and inside by the
    /// crossings of a ray towards +x, horizontal edges ignored.
    pub fn point_in_trigger(&self, point: [i32; 2]) -> bool {
        let [x, y] = point;
        let lo_x = self.points.iter().map(|p| p[0]).min().unwrap_or(0x7f_fff0);
        let lo_y = self.points.iter().map(|p| p[1]).min().unwrap_or(0x7f_fff0);
        let hi_x = self.points.iter().map(|p| p[0]).max().unwrap_or(-0x7f_fff0);
        let hi_y = self.points.iter().map(|p| p[1]).max().unwrap_or(-0x7f_fff0);
        if x < lo_x || y < lo_y || x > hi_x || y > hi_y {
            return false;
        }
        let mut inside = false;
        for (i, pt1) in self.points.iter().enumerate() {
            let pt2 = self.points[(i + 1) % self.points.len()];
            if pt1[1] == pt2[1] {
                continue;
            }
            if (pt1[1] < y && pt2[1] < y) || (pt1[1] >= y && pt2[1] >= y) {
                continue;
            }
            if pt1[0] < x && pt2[0] < x {
                continue;
            }
            let (dy, dx) = (pt2[1] - pt1[1], pt2[0] - pt1[0]);
            let intersection_x = pt1[0] as f32 + dx.wrapping_mul(y - pt1[1]) as f32 / dy as f32;
            if intersection_x >= x as f32 {
                inside = !inside;
            }
        }
        inside
    }
}

/// What `ParsePolygonTriggersDataChunk` leaves: the triggers in file order
/// and `s_currentID`, the next id new triggers take.
#[derive(Debug, Clone, PartialEq)]
pub struct PolygonTriggers {
    pub triggers: Vec<PolygonTrigger>,
    pub next_id: i32,
}

impl Default for PolygonTriggers {
    /// After `deleteTriggers`.
    fn default() -> Self {
        Self {
            triggers: Vec::new(),
            next_id: 1,
        }
    }
}

/// `ParsePolygonTriggersDataChunk`: replaces the triggers. A trigger with
/// fewer than two points is read and dropped. Version 1 maps get a water
/// area around the map, sized by `GlobalData`'s water extent (whose
/// default is 0), with the largest id read; it is unnamed in release
/// builds.
pub fn parse_polygon_triggers<U>(
    file: &mut ChunkInput<'_, U>,
    version: u16,
    water_extent: (f32, f32),
) -> io::Result<PolygonTriggers> {
    let mut triggers = Vec::new();
    let mut max_trigger_id = 0;
    let count = file.read_int()?;
    for _ in 0..count.max(0) {
        let trigger_name = file.read_ascii_string()?;
        let layer_name = if version >= K_TRIGGERS_VERSION_4 {
            file.read_ascii_string()?
        } else {
            Vec::new()
        };
        let trigger_id = file.read_int()?;
        let is_water_area = version >= K_TRIGGERS_VERSION_2 && file.read_byte()? != 0;
        let (mut is_river, mut river_start) = (false, 0);
        if version >= K_TRIGGERS_VERSION_3 {
            is_river = file.read_byte()? != 0;
            river_start = file.read_int()?;
        }
        max_trigger_id = max_trigger_id.max(trigger_id);
        let num_points = file.read_int()?;
        let mut points = Vec::new();
        for _ in 0..num_points.max(0) {
            points.push([file.read_int()?, file.read_int()?, file.read_int()?]);
        }
        if num_points < 2 {
            continue;
        }
        triggers.push(PolygonTrigger {
            trigger_name,
            layer_name,
            trigger_id,
            is_water_area,
            is_river,
            river_start,
            points,
        });
    }
    if version == K_TRIGGERS_VERSION_1 {
        let low = (-30.0 * MAP_XY_FACTOR) as i32;
        let high_x = (30.0 * MAP_XY_FACTOR + water_extent.0) as i32;
        let high_y = (30.0 * MAP_XY_FACTOR + water_extent.1) as i32;
        triggers.push(PolygonTrigger {
            trigger_id: max_trigger_id,
            is_water_area: true,
            points: vec![
                [low, low, 7],
                [high_x, low, 7],
                [high_x, high_y, 7],
                [low, high_y, 7],
            ],
            ..PolygonTrigger::default()
        });
        max_trigger_id += 1;
    }
    Ok(PolygonTriggers {
        triggers,
        next_id: max_trigger_id + 1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn points_in_a_trigger_follow_the_crossings() {
        let trigger = PolygonTrigger {
            points: vec![[0, 0, 5], [10, 0, 5], [10, 10, 5], [5, 4, 5], [0, 10, 5]],
            ..PolygonTrigger::default()
        };
        // Inside, in the notch, outside the bounds, and on the edges: the
        // ray counts an edge the point is on, so the right edge is inside
        // and the left one outside; the bottom is outside.
        assert!(trigger.point_in_trigger([2, 2]));
        assert!(!trigger.point_in_trigger([5, 8]));
        assert!(!trigger.point_in_trigger([11, 2]));
        assert!(!trigger.point_in_trigger([0, 2]));
        assert!(trigger.point_in_trigger([10, 2]));
        assert!(!trigger.point_in_trigger([2, 0]));
    }
}
