// Based on EA's W3DRoadBuffer.cpp/.h, BaseHeightMap.cpp and WWMath's
// lineseg.cpp; see reference/checkouts/ea/GeneralsMD.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `W3DRoadBuffer`: the roads a map's road points lay on the terrain.
//!
//! `loadRoads` pairs the map's `FLAG_ROAD_POINT1` and `FLAG_ROAD_POINT2`
//! objects into segments and chains them (`addMapObjects`), counts the
//! segments meeting at each end (`updateCountsAndFlags`), puts tees,
//! Y's, slanted H tees and 4-way crossings where three or four meet
//! (`insertTeeIntersections`), curves or mitres the corners of a chain
//! (`insertCurveSegments`) and alpha-blended caps on the ends flagged as
//! joins (`insertCrossTypeJoins`). Each piece is then a floating mesh
//! over the terrain cut from the road type's texture
//! (`loadFloat4PtSection`), lit by the terrain's static lighting
//! (`updateSegLighting`), and drawn after the terrain, road type by road
//! type in stacking order (`drawRoads`).
use crate::render3d::{Decal, DecalBlend, DecalVertex};
use iron_dunes_data::roads::TerrainRoads;
use iron_dunes_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use iron_dunes_map::map_object::{
    MapObject, FLAG_ROAD_CORNER_ANGLED, FLAG_ROAD_CORNER_TIGHT, FLAG_ROAD_JOIN, MAP_XY_FACTOR,
};
use std::f32::consts::PI;
use std::ops::{Add, AddAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// `TEE_WIDTH_ADJUSTMENT`: a tee is a little wider than its roads.
const TEE_WIDTH_ADJUSTMENT: f32 = 1.03;
/// `CORNER_RADIUS` and `TIGHT_CORNER_RADIUS`, in road widths.
const CORNER_RADIUS: f32 = 1.5;
const TIGHT_CORNER_RADIUS: f32 = 0.5;
/// `DEFAULT_ROAD_SCALE`: a road point no road type names.
const DEFAULT_ROAD_SCALE: f32 = 8.0;
const MIN_ROAD_SEGMENT: f32 = 0.25;
/// `MAX_SEG_VERTEX` and `MAX_SEG_INDEX`: one piece's limits.
const MAX_SEG_VERTEX: usize = 500;
const MAX_SEG_INDEX: usize = 2000;

/// `GameData.ini`'s `MaxRoadSegments`, `MaxRoadVertex`, `MaxRoadIndex`
/// and `MaxRoadTypes`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RoadLimits {
    pub segments: usize,
    pub vertices: usize,
    pub indices: usize,
    pub types: usize,
}

impl Default for RoadLimits {
    /// Retail's `GameData.ini`.
    fn default() -> Self {
        Self {
            segments: 4000,
            vertices: 3000,
            indices: 5000,
            types: 100,
        }
    }
}

/// `Vector2`, single precision as the original computes it.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct V2 {
    x: f32,
    y: f32,
}

impl V2 {
    const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    fn length(self) -> f32 {
        (self.x * self.x + self.y * self.y).sqrt()
    }

    /// `Normalize`: a zero vector stays zero.
    fn normalize(&mut self) {
        let len2 = self.x * self.x + self.y * self.y;
        if len2 != 0.0 {
            let oolen = 1.0 / len2.sqrt();
            self.x *= oolen;
            self.y *= oolen;
        }
    }

    fn normalized(mut self) -> Self {
        self.normalize();
        self
    }

    fn dot(a: Self, b: Self) -> f32 {
        a.x * b.x + a.y * b.y
    }

    /// `Vector3::Cross_Product_Z` of the vectors laid flat.
    fn cross_z(a: Self, b: Self) -> f32 {
        a.x * b.y - a.y * b.x
    }

    /// `Rotate(theta)`.
    fn rotate(&mut self, theta: f32) {
        let (s, c) = (theta.sin(), theta.cos());
        let x = self.x * c + self.y * -s;
        let y = self.x * s + self.y * c;
        self.x = x;
        self.y = y;
    }

    fn rotated(mut self, theta: f32) -> Self {
        self.rotate(theta);
        self
    }
}

impl Add for V2 {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y)
    }
}

impl Sub for V2 {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y)
    }
}

impl Mul<f32> for V2 {
    type Output = Self;
    fn mul(self, k: f32) -> Self {
        Self::new(self.x * k, self.y * k)
    }
}

impl std::ops::Div<f32> for V2 {
    type Output = Self;
    /// Times the reciprocal, as `Vector2`'s `operator /` does.
    fn div(self, k: f32) -> Self {
        let ook = 1.0 / k;
        Self::new(self.x * ook, self.y * ook)
    }
}

impl Neg for V2 {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}

impl AddAssign for V2 {
    fn add_assign(&mut self, b: Self) {
        *self = *self + b;
    }
}

impl SubAssign for V2 {
    fn sub_assign(&mut self, b: Self) {
        *self = *self - b;
    }
}

impl MulAssign<f32> for V2 {
    fn mul_assign(&mut self, k: f32) {
        *self = *self * k;
    }
}

/// `xpSign`: 1 when `b` is to the left of `a`, -1 to the right, 0 when
/// parallel.
fn xp_sign(a: V2, b: V2) -> i32 {
    let xpdct = a.x * b.y - a.y * b.x;
    if xpdct < 0.0 {
        -1
    } else if xpdct > 0.0 {
        1
    } else {
        0
    }
}

/// `LineSegClass` on the ground plane.
#[derive(Debug, Clone, Copy)]
struct LineSeg {
    p0: V2,
    p1: V2,
    dir: V2,
    length: f32,
}

impl LineSeg {
    fn new(p0: V2, p1: V2) -> Self {
        let dp = p1 - p0;
        Self {
            p0,
            p1,
            dir: dp.normalized(),
            length: dp.length(),
        }
    }

    /// `Find_Point_Closest_To`.
    fn closest_point(&self, pos: V2) -> V2 {
        let dotprod = V2::dot(self.dir, pos - self.p0);
        if dotprod <= 0.0 {
            self.p0
        } else if dotprod >= self.length {
            self.p1
        } else {
            self.p0 + self.dir * dotprod
        }
    }

    /// `Find_Intersection`'s point on this line closest to `other`; none
    /// when they are parallel.
    fn intersection(&self, other: &LineSeg) -> Option<V2> {
        let cross1 = V2::cross_z(self.dir, other.dir);
        let cross2 = V2::cross_z(other.p0 - self.p0, other.dir);
        let top1 = cross2 * cross1;
        let bottom1 = cross1 * cross1;
        let cross3 = V2::cross_z(other.dir, self.dir);
        let bottom2 = cross3 * cross3;
        if bottom1 != 0.0 && bottom2 != 0.0 {
            let length1 = top1 / bottom1;
            Some(self.p0 + self.dir * length1)
        } else {
            None
        }
    }
}

/// `TCorner`: what a piece of road is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Default)]
enum Corner {
    #[default]
    Segment,
    Curve,
    Tee,
    FourWay,
    ThreeWayY,
    ThreeWayH,
    ThreeWayHFlip,
    AlphaJoin,
}

const CORNERS: [Corner; 8] = [
    Corner::Segment,
    Corner::Curve,
    Corner::Tee,
    Corner::FourWay,
    Corner::ThreeWayY,
    Corner::ThreeWayH,
    Corner::ThreeWayHFlip,
    Corner::AlphaJoin,
];

/// `TRoadPt`: an end of a piece, its left (`top`) and right (`bottom`)
/// edge points and how many pieces of its road type meet there.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct RoadPt {
    loc: V2,
    top: V2,
    bottom: V2,
    count: i32,
    last: bool,
    multi: bool,
    is_angled: bool,
    is_join: bool,
}

/// One road corner as loaded: position, uv and the terrain's light.
#[derive(Debug, Clone, Copy, PartialEq)]
struct RoadVertex {
    pos: [f32; 3],
    uv: [f32; 2],
    colour: [f32; 3],
}

/// `RoadSegment`.
#[derive(Debug, Clone, PartialEq)]
struct RoadSegment {
    pt1: RoadPt,
    pt2: RoadPt,
    curve_radius: f32,
    kind: Corner,
    scale: f32,
    width_in_texture: f32,
    unique_id: i32,
    visible: bool,
    vertices: Vec<RoadVertex>,
    indices: Vec<u16>,
}

impl Default for RoadSegment {
    fn default() -> Self {
        Self {
            pt1: RoadPt::default(),
            pt2: RoadPt::default(),
            curve_radius: 0.0,
            kind: Corner::Segment,
            scale: 1.0,
            width_in_texture: 1.0,
            unique_id: 0,
            visible: false,
            vertices: Vec::new(),
            indices: Vec::new(),
        }
    }
}

/// An end of a piece: the piece's index and whether it is `m_pt2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct End(usize, bool);

/// `RoadType`: a road type's texture, id and stacking order.
#[derive(Debug, Clone, PartialEq)]
struct RoadType {
    texture: Vec<u8>,
    unique_id: i32,
    stacking: i32,
}

/// The heights the meshes float over (`getMaxCellHeight` reads the
/// logic height map, `getMinHeightValue` the client's).
struct Ground<'a> {
    map: &'a WorldHeightMap,
    min_height: f32,
}

impl Ground<'_> {
    /// `getMaxCellHeight`: the highest corner of the cell under a point.
    fn max_cell_height(&self, x: f32, y: f32) -> f32 {
        let map = self.map;
        let mut ix = (x / MAP_XY_FACTOR) as i32 + map.border_size;
        let mut iy = (y / MAP_XY_FACTOR) as i32 + map.border_size;
        ix = ix.max(0);
        iy = iy.max(0);
        if ix >= map.width - 1 {
            ix = map.width - 2;
        }
        if iy >= map.height - 1 {
            iy = map.height - 2;
        }
        let h = |x: i32, y: i32| f32::from(map.get_height(x, y)) * MAP_HEIGHT_SCALE;
        let p0 = h(ix, iy);
        let p1 = h(ix + 1, iy);
        let p2 = h(ix + 1, iy + 1);
        let p3 = h(ix, iy + 1);
        p0.max(p1).max(p2).max(p3)
    }
}

/// `W3DRoadBuffer`'s road list. `roads` keeps every slot the buffer has:
/// a piece appended reuses what its slot last held, as the original's
/// array does.
struct RoadBuffer {
    roads: Vec<RoadSegment>,
    num_roads: usize,
    road_types: Vec<RoadType>,
}

impl RoadBuffer {
    fn pt(&self, end: End) -> &RoadPt {
        let road = &self.roads[end.0];
        if end.1 {
            &road.pt2
        } else {
            &road.pt1
        }
    }

    fn pt_mut(&mut self, end: End) -> &mut RoadPt {
        let road = &mut self.roads[end.0];
        if end.1 {
            &mut road.pt2
        } else {
            &mut road.pt1
        }
    }

    /// `CHECK_SEGMENTS`: whether the list is full.
    fn full(&self) -> bool {
        self.num_roads >= self.roads.len()
    }

    /// `flipTheRoad`.
    fn flip_the_road(&mut self, ndx: usize) {
        let road = &mut self.roads[ndx];
        std::mem::swap(&mut road.pt1, &mut road.pt2);
    }

    /// `moveRoadSegTo`.
    fn move_road_seg_to(&mut self, from: usize, to: usize) {
        if from >= self.num_roads || to >= self.num_roads || from == to {
            return;
        }
        let cur = self.roads[from].clone();
        if from < to {
            for i in from..to {
                self.roads[i] = self.roads[i + 1].clone();
            }
        } else {
            for i in (to + 1..=from).rev() {
                self.roads[i] = self.roads[i - 1].clone();
            }
        }
        self.roads[to] = cur;
    }

    /// `checkLinkBefore`: pulls the pieces that continue from this one's
    /// `pt2` in front of it.
    fn check_link_before(&mut self, ndx: usize) {
        if self.roads[ndx].pt2.count != 1 {
            return;
        }
        let mut loc2 = self.roads[ndx].pt2.loc;
        let mut end_of_cur_seg = ndx + 1;
        while end_of_cur_seg + 1 < self.num_roads {
            if self.roads[end_of_cur_seg].pt1.loc != self.roads[end_of_cur_seg + 1].pt2.loc {
                break;
            }
            end_of_cur_seg += 1;
        }
        let mut check_ndx = end_of_cur_seg + 1;
        while check_ndx < self.num_roads {
            if self.roads[check_ndx].pt1.loc == loc2 {
                self.move_road_seg_to(check_ndx, ndx);
                loc2 = self.roads[ndx].pt2.loc;
                if self.roads[ndx].pt2.count != 1 {
                    return;
                }
                end_of_cur_seg += 1;
            } else if self.roads[check_ndx].pt2.loc == loc2 {
                self.flip_the_road(check_ndx);
                self.move_road_seg_to(check_ndx, ndx);
                loc2 = self.roads[ndx].pt2.loc;
                if self.roads[ndx].pt2.count != 1 {
                    return;
                }
                end_of_cur_seg += 1;
            } else {
                check_ndx += 1;
            }
            if check_ndx <= end_of_cur_seg {
                check_ndx = end_of_cur_seg + 1;
            }
        }
    }

    /// `checkLinkAfter`: pulls the pieces that lead into this one's `pt1`
    /// after it.
    fn check_link_after(&mut self, mut ndx: usize) {
        if self.roads[ndx].pt1.count != 1 {
            return;
        }
        if ndx + 1 >= self.num_roads {
            return;
        }
        let mut loc1 = self.roads[ndx].pt1.loc;
        let mut check_ndx = ndx + 1;
        while check_ndx < self.num_roads && ndx + 1 < self.num_roads {
            if self.roads[check_ndx].pt2.loc == loc1 {
                ndx += 1;
                self.move_road_seg_to(check_ndx, ndx);
                loc1 = self.roads[ndx].pt1.loc;
                if self.roads[ndx].pt1.count != 1 {
                    return;
                }
            } else if self.roads[check_ndx].pt1.loc == loc1 {
                self.flip_the_road(check_ndx);
                ndx += 1;
                self.move_road_seg_to(check_ndx, ndx);
                loc1 = self.roads[ndx].pt1.loc;
                if self.roads[ndx].pt1.count != 1 {
                    return;
                }
            } else {
                check_ndx += 1;
            }
        }
    }

    /// `addMapObject`: sets the piece's edges and inserts it next to a
    /// piece it continues, or at the end; an identical piece is dropped.
    fn add_map_object(&mut self, road: &RoadSegment, update_the_counts: bool) {
        let mut cur = road.clone();
        let loc1 = cur.pt1.loc;
        let loc2 = cur.pt2.loc;
        let road_vector = loc2 - loc1;
        let mut road_normal = V2::new(-road_vector.y, road_vector.x);
        road_normal.normalize();
        road_normal *= cur.scale * cur.width_in_texture / 2.0;
        cur.pt1.top = loc1 + road_normal;
        cur.pt1.bottom = loc1 - road_normal;
        cur.pt2.top = loc2 + road_normal;
        cur.pt2.bottom = loc2 - road_normal;
        if update_the_counts {
            self.update_counts(&mut cur);
        }
        if self.full() {
            return;
        }
        let mut flip = false;
        let mut add_before = false;
        let mut add_after = false;
        let mut i = 0;
        while i < self.num_roads {
            let other = &self.roads[i];
            if (other.pt1.loc == loc1 && other.pt2.loc == loc2)
                || (other.pt1.loc == loc2 && other.pt2.loc == loc1)
            {
                // Identical segment, so discard.
                return;
            }
            if cur.pt1.count == 1 {
                if other.pt1.loc == loc1 {
                    flip = true;
                    add_after = true;
                }
                if other.pt2.loc == loc1 {
                    flip = false;
                    add_before = true;
                }
            }
            if cur.pt2.count == 1 {
                if other.pt1.loc == loc2 {
                    flip = false;
                    add_after = true;
                }
                if other.pt2.loc == loc2 {
                    flip = true;
                    add_before = true;
                }
            }
            if add_before || add_after {
                break;
            }
            i += 1;
        }
        let mut add_index = i;
        if add_after {
            add_index += 1;
        }
        if add_index < self.num_roads {
            for i in (add_index + 1..=self.num_roads).rev() {
                self.roads[i] = self.roads[i - 1].clone();
            }
        }
        self.roads[add_index] = cur;
        if flip {
            self.flip_the_road(add_index);
        }
        self.num_roads += 1;
        if add_before {
            self.check_link_before(add_index);
        } else if add_after {
            self.check_link_after(add_index);
        }
    }

    /// `addMapObjects`: a segment for each pair of road points, then
    /// every segment added again now the counts are known.
    fn add_map_objects(&mut self, points: &[(MapObject, MapObject)], types: &TerrainRoads) {
        for (first, second) in points {
            if self.full() {
                break;
            }
            let mut loc1 = V2::new(first.location[0], first.location[1]);
            let mut loc2 = V2::new(second.location[0], second.location[1]);
            if loc1.x == loc2.x && loc1.y == loc2.y {
                loc2.x += 0.25;
            }
            let mut cur = RoadSegment {
                scale: DEFAULT_ROAD_SCALE,
                width_in_texture: 1.0,
                unique_id: 1,
                ..RoadSegment::default()
            };
            if let Some(road) = types.find_road(&first.name) {
                cur.width_in_texture = road.road_width_in_texture;
                cur.scale = road.road_width;
                cur.unique_id = road.id as i32;
            }
            loc1 = V2::new(loc1.x, loc1.y);
            cur.pt1.loc = loc1;
            cur.pt1.is_angled = first.flags & FLAG_ROAD_CORNER_ANGLED != 0;
            cur.pt1.is_join = first.flags & FLAG_ROAD_JOIN != 0;
            cur.pt2.loc = loc2;
            cur.pt2.is_angled = second.flags & FLAG_ROAD_CORNER_ANGLED != 0;
            cur.pt2.is_join = second.flags & FLAG_ROAD_JOIN != 0;
            cur.kind = Corner::Segment;
            cur.curve_radius = if first.flags & FLAG_ROAD_CORNER_TIGHT != 0 {
                TIGHT_CORNER_RADIUS
            } else {
                CORNER_RADIUS
            };
            self.add_map_object(&cur, true);
        }
        let added: Vec<RoadSegment> = self.roads[..self.num_roads].to_vec();
        self.num_roads = 0;
        for road in &added {
            self.add_map_object(road, false);
        }
    }

    /// `updateCounts`: counts the pieces of the same road type meeting
    /// `road`'s ends, both ways.
    fn update_counts(&mut self, road: &mut RoadSegment) {
        road.pt1.last = true;
        road.pt2.last = true;
        road.pt1.multi = false;
        road.pt2.multi = false;
        road.pt1.count = 0;
        road.pt2.count = 0;
        let loc1 = road.pt1.loc;
        let loc2 = road.pt2.loc;
        for other in &mut self.roads[..self.num_roads] {
            // Only connect same type of road.
            if other.unique_id != road.unique_id {
                continue;
            }
            if other.pt1.loc == loc1 {
                other.pt1.count += 1;
                road.pt1.count += 1;
            }
            if other.pt1.loc == loc2 {
                other.pt1.count += 1;
                road.pt2.count += 1;
            }
            if other.pt2.loc == loc1 {
                other.pt2.count += 1;
                road.pt1.count += 1;
            }
            if other.pt2.loc == loc2 {
                other.pt2.count += 1;
                road.pt2.count += 1;
            }
            other.pt1.multi = other.pt1.count > 1;
            other.pt2.multi = other.pt2.count > 1;
        }
        road.pt1.multi = road.pt1.count > 1;
        road.pt2.multi = road.pt2.count > 1;
    }

    /// `updateCountsAndFlags`.
    fn update_counts_and_flags(&mut self) {
        for road in &mut self.roads[..self.num_roads] {
            road.pt1.last = true;
            road.pt2.last = true;
            road.pt1.count = 0;
            road.pt2.count = 0;
        }
        for j in (1..self.num_roads).rev() {
            let loc1 = self.roads[j].pt1.loc;
            let loc2 = self.roads[j].pt2.loc;
            let id = self.roads[j].unique_id;
            for i in 0..j {
                if self.roads[i].unique_id != id {
                    continue;
                }
                if self.roads[i].pt1.loc == loc1 {
                    self.roads[i].pt1.last = false;
                    self.roads[i].pt1.count += 1;
                    self.roads[j].pt1.count += 1;
                }
                if self.roads[i].pt1.loc == loc2 {
                    self.roads[i].pt1.last = false;
                    self.roads[i].pt1.count += 1;
                    self.roads[j].pt2.count += 1;
                }
                if self.roads[i].pt2.loc == loc1 {
                    self.roads[i].pt2.last = false;
                    self.roads[i].pt2.count += 1;
                    self.roads[j].pt1.count += 1;
                }
                if self.roads[i].pt2.loc == loc2 {
                    self.roads[i].pt2.last = false;
                    self.roads[i].pt2.count += 1;
                    self.roads[j].pt2.count += 1;
                }
            }
        }
    }

    /// The ends of `index1` and the later pieces at `loc`: the far ends
    /// (`pr`) and the ends at `loc` (`pc`), up to `want` of each. The later
    /// pieces' ends at `loc` get a count of -2.
    fn ends_at(&mut self, loc: V2, index1: usize, want: usize) -> (Vec<End>, Vec<End>) {
        let mut pr = Vec::new();
        let mut pc = Vec::new();
        if self.roads[index1].pt1.loc == loc {
            pr.push(End(index1, true));
            pc.push(End(index1, false));
        } else {
            pr.push(End(index1, false));
            pc.push(End(index1, true));
        }
        for i in index1 + 1..self.num_roads {
            for second in [false, true] {
                let end = End(i, second);
                if self.pt(end).loc == loc {
                    self.pt_mut(end).count = -2;
                    let far = End(i, !second);
                    if pr.len() < want {
                        pr.push(far);
                        pc.push(end);
                    } else {
                        // A later end replaces the last one found.
                        *pr.last_mut().unwrap() = far;
                        *pc.last_mut().unwrap() = end;
                    }
                }
            }
        }
        (pr, pc)
    }

    /// Appends a junction piece (the fields the original sets; the rest
    /// keep what the slot held).
    fn append_junction(
        &mut self,
        loc: V2,
        to: V2,
        from: usize,
        kind: Corner,
        width: f32,
        count: i32,
    ) {
        let n = self.num_roads;
        let scale = self.roads[from].scale;
        let unique_id = self.roads[from].unique_id;
        let road = &mut self.roads[n];
        road.pt1.loc = loc;
        road.pt2.loc = to;
        road.pt1.last = true;
        road.pt2.last = true;
        road.scale = scale;
        road.width_in_texture = width;
        road.pt1.count = count;
        road.kind = kind;
        road.unique_id = unique_id;
        self.num_roads += 1;
    }

    fn mark_joined(&mut self, ends: &[End]) {
        for &end in ends {
            let pt = self.pt_mut(end);
            pt.last = true;
            pt.count = 0;
        }
    }

    /// `insertTee`: a Y if the roads make one, else a tee, slanted (an H)
    /// if its arm comes in at more than 30 degrees off square.
    fn insert_tee(&mut self, loc: V2, index1: usize, scale: f32) {
        if self.insert_y(loc, index1, scale) {
            return;
        }
        let (pr, pc) = self.ends_at(loc, index1, 3);
        if pr.len() < 3 {
            return;
        }
        let width = self.roads[index1].width_in_texture;
        let v1 = (self.pt(pr[0]).loc - loc).normalized();
        let v2 = (self.pt(pr[1]).loc - loc).normalized();
        let v3 = (self.pt(pr[2]).loc - loc).normalized();
        let dot12 = V2::dot(v1, v2);
        let dot13 = V2::dot(v1, v3);
        let dot32 = V2::dot(v3, v2);
        // The most negative dot product is the pair heading most opposite.
        let (mut do12, mut do13, mut do32) = (false, false, false);
        if dot12 < dot13 {
            if dot12 < dot32 {
                do12 = true;
            } else {
                do32 = true;
            }
        } else if dot13 < dot32 {
            do13 = true;
        } else {
            do32 = true;
        }
        let mut up_vector = V2::default();
        let mut decider = V2::default();
        if do12 {
            up_vector = v2 - v1;
            decider = v3;
        }
        if do13 {
            up_vector = v3 - v1;
            decider = v2;
        }
        if do32 {
            up_vector = v2 - v3;
            decider = v1;
        }
        up_vector.normalize();
        let (pc1, pc2, pc3) = (pc[0], pc[1], pc[2]);
        const COS60: f32 = 0.5;
        let dot = V2::dot(up_vector, decider).abs();
        let mut angle = PI / 2.0;
        let xpdct = V2::cross_z(up_vector, decider);
        if dot > COS60 {
            // The arm of the tee is slanted, so do a slant tee.
            let mut mirror = false;
            if xpdct < 0.0 {
                angle = -angle;
                mirror = true;
            }
            up_vector.normalize();
            up_vector *= 0.5 * scale;
            let tee_vector = up_vector.rotated(angle);
            let mut flip = false;
            if do12 {
                flip = xp_sign(tee_vector, v3) == 1;
                self.offset_h(
                    [pc1, pc2, pc3],
                    loc,
                    up_vector,
                    tee_vector,
                    flip,
                    mirror,
                    width,
                );
            }
            if do13 {
                flip = xp_sign(tee_vector, v2) == 1;
                self.offset_h(
                    [pc1, pc3, pc2],
                    loc,
                    up_vector,
                    tee_vector,
                    flip,
                    mirror,
                    width,
                );
            }
            if do32 {
                flip = xp_sign(tee_vector, v1) == 1;
                self.offset_h(
                    [pc3, pc2, pc1],
                    loc,
                    up_vector,
                    tee_vector,
                    flip,
                    mirror,
                    width,
                );
            }
            self.mark_joined(&[pc1, pc2, pc3]);
            if self.full() {
                return;
            }
            let kind = if flip {
                Corner::ThreeWayHFlip
            } else {
                Corner::ThreeWayH
            };
            self.append_junction(loc, loc + tee_vector, index1, kind, width, -3);
        } else {
            // Do a not slanted tee.
            if xpdct < 0.0 {
                angle = -angle;
            }
            up_vector.normalize();
            up_vector *= 0.5 * scale;
            let tee_vector = up_vector.rotated(angle);
            if do12 {
                self.offset_3way([pc1, pc2, pc3], loc, up_vector, tee_vector, width);
            }
            if do13 {
                self.offset_3way([pc1, pc3, pc2], loc, up_vector, tee_vector, width);
            }
            if do32 {
                self.offset_3way([pc3, pc2, pc1], loc, up_vector, tee_vector, width);
            }
            self.mark_joined(&[pc1, pc2, pc3]);
            if self.full() {
                return;
            }
            self.append_junction(loc, loc + tee_vector, index1, Corner::Tee, width, -3);
        }
    }

    /// `insertY`: a Y where no two of the three roads run nearly
    /// straight through and two of them fork either side of the third.
    fn insert_y(&mut self, loc: V2, index1: usize, scale: f32) -> bool {
        let (pr, pc) = self.ends_at(loc, index1, 3);
        if pr.len() < 3 {
            return false;
        }
        let width = self.roads[index1].width_in_texture;
        let v1 = (self.pt(pr[0]).loc - loc).normalized();
        let v2 = (self.pt(pr[1]).loc - loc).normalized();
        let v3 = (self.pt(pr[2]).loc - loc).normalized();
        let (mut do12, mut do13, mut do32) = (false, false, false);
        let dot12 = V2::dot(v1, v2);
        let dot13 = V2::dot(v1, v3);
        let dot32 = V2::dot(v3, v2);
        let (mut score12, mut score13, mut score32) = (2.0f32, 2.0f32, 2.0f32);
        const COS30: f32 = 0.866;
        const COS45: f32 = 0.707;
        if dot12 < -COS30 || dot13 < -COS30 || dot32 < -COS30 {
            // Too close to a straight line: a straight sided tee.
            return false;
        }
        let s2 = xp_sign(v1, v2);
        let s3 = xp_sign(v1, v3);
        if s2 != s3 && s2 + s3 == 0 {
            let v1_90 = V2::new(-v1.y, v1.x);
            if xp_sign(v1_90, v2) == 1 && xp_sign(v1_90, v3) == 1 {
                do32 = true;
                score32 = (dot12 + COS45).abs() + (dot13 + COS45).abs();
            }
        }
        let s1 = xp_sign(v3, v1);
        let s2 = xp_sign(v3, v2);
        if s2 != s1 && s2 + s1 == 0 {
            let v3_90 = V2::new(-v3.y, v3.x);
            if xp_sign(v3_90, v2) == 1 && xp_sign(v3_90, v1) == 1 {
                do12 = true;
                score12 = (dot13 + COS45).abs() + (dot32 + COS45).abs();
            }
        }
        let s1 = xp_sign(v2, v1);
        let s3 = xp_sign(v2, v3);
        if s3 != s1 && s3 + s1 == 0 {
            let v2_90 = V2::new(-v2.y, v2.x);
            if xp_sign(v2_90, v3) == 1 && xp_sign(v2_90, v1) == 1 {
                do13 = true;
                score13 = (dot12 + COS45).abs() + (dot32 + COS45).abs();
            }
        }
        if score12 < score13 {
            do13 = false;
            if score12 < score32 {
                do32 = false;
            } else {
                do12 = false;
            }
        } else {
            do12 = false;
            if score13 < score32 {
                do32 = false;
            } else {
                do13 = false;
            }
        }
        let mut up_vector = if do12 {
            v3
        } else if do13 {
            v2
        } else if do32 {
            v1
        } else {
            return false;
        };
        up_vector.normalize();
        up_vector *= 0.5 * scale;
        let tee_vector = up_vector.rotated(-(PI / 2.0));
        let (pc1, pc2, pc3) = (pc[0], pc[1], pc[2]);
        // Offset the ends of the road to meet the stumps of the Y.
        if do12 {
            if xp_sign(v3, v1) == -1 {
                self.offset_y([pc1, pc2, pc3], loc, up_vector, width);
            } else {
                self.offset_y([pc2, pc1, pc3], loc, up_vector, width);
            }
        }
        if do13 {
            if xp_sign(v2, v1) == -1 {
                self.offset_y([pc1, pc3, pc2], loc, up_vector, width);
            } else {
                self.offset_y([pc3, pc1, pc2], loc, up_vector, width);
            }
        }
        if do32 {
            if xp_sign(v1, v3) == -1 {
                self.offset_y([pc3, pc2, pc1], loc, up_vector, width);
            } else {
                self.offset_y([pc2, pc3, pc1], loc, up_vector, width);
            }
        }
        self.mark_joined(&[pc1, pc2, pc3]);
        if self.full() {
            return false;
        }
        self.append_junction(loc, loc + tee_vector, index1, Corner::ThreeWayY, width, -3);
        true
    }

    /// Sets an end's edges `half` either side of it, `top` on the side
    /// `left` says.
    fn set_edges(&mut self, end: End, half: V2, left: bool) {
        let pt = self.pt_mut(end);
        if left {
            pt.bottom = pt.loc - half;
            pt.top = pt.loc + half;
        } else {
            pt.bottom = pt.loc + half;
            pt.top = pt.loc - half;
        }
    }

    /// `offset3Way`: moves the three ends to the tee's mouths.
    fn offset_3way(
        &mut self,
        pc: [End; 3],
        loc: V2,
        mut up_vector: V2,
        tee_vector: V2,
        width: f32,
    ) {
        let [pc1, pc2, pc3] = pc;
        self.pt_mut(pc1).loc = loc - up_vector;
        self.pt_mut(pc2).loc = loc + up_vector;
        self.pt_mut(pc3).loc = loc + tee_vector;
        // Make sure the tee vector goes right with respect to the up vector.
        let mut right_tee = tee_vector;
        if V2::cross_z(up_vector, tee_vector) < 0.0 {
            right_tee = -tee_vector;
        }
        right_tee *= width;
        for end in [pc1, pc2] {
            let pt = self.pt(end);
            let left = V2::cross_z(up_vector, pt.top - pt.loc) > 0.0;
            self.set_edges(end, right_tee, left);
        }
        up_vector *= width;
        let pt = self.pt(pc3);
        let left = V2::cross_z(right_tee, pt.top - pt.loc) < 0.0;
        self.set_edges(pc3, up_vector, left);
    }

    /// `offsetH`: moves the ends to a slanted tee's mouths.
    #[allow(clippy::too_many_arguments)]
    fn offset_h(
        &mut self,
        pc: [End; 3],
        loc: V2,
        up_vector: V2,
        tee_vector: V2,
        flip: bool,
        mirror: bool,
        width: f32,
    ) {
        let [pc1, pc2, pc3] = pc;
        if flip != mirror {
            self.pt_mut(pc1).loc = loc - up_vector * 2.05;
            self.pt_mut(pc2).loc = loc + up_vector * 0.46;
        } else {
            self.pt_mut(pc1).loc = loc - up_vector * 0.46;
            self.pt_mut(pc2).loc = loc + up_vector * 2.05;
        }
        let mut right_tee = tee_vector;
        if V2::cross_z(up_vector, tee_vector) < 0.0 {
            right_tee = -tee_vector;
        }
        right_tee *= width;
        for end in [pc1, pc2] {
            let pt = self.pt(end);
            let left = V2::cross_z(up_vector, pt.top - pt.loc) > 0.0;
            self.set_edges(end, right_tee, left);
        }
        let arm = tee_vector.rotated(if flip { PI / 4.0 } else { -PI / 4.0 });
        let arm_normal = V2::new(-arm.y, arm.x) * width;
        let pt = self.pt_mut(pc3);
        pt.loc += arm * 2.10;
        if xp_sign(arm, pt.top - loc) == 1 {
            pt.top = pt.loc + arm_normal;
            pt.bottom = pt.loc - arm_normal;
        } else {
            pt.top = pt.loc - arm_normal;
            pt.bottom = pt.loc + arm_normal;
        }
    }

    /// `offsetY`: moves the ends to a Y's mouths.
    fn offset_y(&mut self, pc: [End; 3], loc: V2, up_vector: V2, width: f32) {
        let [pc1, pc2, pc3] = pc;
        {
            let pt = self.pt_mut(pc3);
            pt.loc += up_vector * 0.55;
            pt.top += up_vector * 0.55;
            pt.bottom += up_vector * 0.55;
        }
        for (end, angle) in [(pc2, 3.0 * PI / 4.0), (pc1, -3.0 * PI / 4.0)] {
            let arm = up_vector.rotated(angle);
            let arm_normal = V2::new(-arm.y, arm.x) * width;
            let pt = self.pt_mut(end);
            pt.loc += arm * 1.1;
            if xp_sign(arm, pt.top - loc) == 1 {
                pt.top = pt.loc + arm_normal;
                pt.bottom = pt.loc - arm_normal;
            } else {
                pt.top = pt.loc - arm_normal;
                pt.bottom = pt.loc + arm_normal;
            }
        }
    }

    /// `offset4Way`: moves the four ends to a crossing's mouths.
    fn offset_4way(&mut self, pc: [End; 4], pr3: End, loc: V2, mut align_vector: V2, width: f32) {
        let [pc1, pc2, pc3, pc4] = pc;
        self.pt_mut(pc1).loc = loc - align_vector;
        self.pt_mut(pc2).loc = loc + align_vector;
        let v3 = self.pt(pr3).loc - loc;
        let mut angle = PI / 2.0;
        if V2::cross_z(align_vector, v3) < 0.0 {
            angle = -angle;
        }
        let tee_vector = align_vector.rotated(angle);
        self.pt_mut(pc3).loc = loc + tee_vector;
        self.pt_mut(pc4).loc = loc - tee_vector;
        let real_tee = align_vector.rotated(PI / 2.0) * width;
        for end in [pc1, pc2] {
            let pt = self.pt(end);
            let left = V2::cross_z(align_vector, pt.top - pt.loc) > 0.0;
            self.set_edges(end, real_tee, left);
        }
        align_vector *= width;
        for end in [pc3, pc4] {
            let pt = self.pt(end);
            let left = V2::cross_z(real_tee, pt.top - pt.loc) < 0.0;
            self.set_edges(end, align_vector, left);
        }
        self.mark_joined(&[pc1, pc2, pc3, pc4]);
    }

    /// `insert4Way`: a crossing aligned with the two roads heading most
    /// opposite each other.
    fn insert_4way(&mut self, loc: V2, index1: usize, scale: f32) {
        let (pr, pc) = self.ends_at(loc, index1, 4);
        if pr.len() < 4 {
            return;
        }
        let width = self.roads[index1].width_in_texture;
        let v: Vec<V2> = pr
            .iter()
            .map(|&end| (self.pt(end).loc - loc).normalized())
            .collect();
        let pairs = [(0, 1), (0, 2), (0, 3), (1, 2), (1, 3), (2, 3)];
        let mut cur_pair = 0;
        let mut cur_dot = V2::dot(v[0], v[1]);
        for (n, &(a, b)) in pairs.iter().enumerate().skip(1) {
            let dot = V2::dot(v[a], v[b]);
            if dot < cur_dot {
                cur_pair = n;
                cur_dot = dot;
            }
        }
        let (a, b) = pairs[cur_pair];
        let mut align_vector = v[b] - v[a];
        align_vector.normalize();
        align_vector *= 0.5 * scale;
        let [c1, c2, c3, c4] = [pc[0], pc[1], pc[2], pc[3]];
        let [r1, r2, r3] = [pr[0], pr[1], pr[2]];
        let (order, far) = match cur_pair {
            0 => ([c1, c2, c3, c4], r3),
            1 => ([c1, c3, c2, c4], r2),
            2 => ([c1, c4, c3, c2], r3),
            3 => ([c2, c3, c1, c4], r1),
            4 => ([c2, c4, c1, c3], r1),
            _ => ([c3, c4, c1, c2], r1),
        };
        self.offset_4way(order, far, loc, align_vector, width);
        if align_vector.x < 0.0 {
            // Symmetrical, so make it go right (positive x).
            align_vector = -align_vector;
        }
        if self.full() {
            return;
        }
        self.append_junction(
            loc,
            loc + align_vector,
            index1,
            Corner::FourWay,
            TEE_WIDTH_ADJUSTMENT,
            -4,
        );
    }

    /// `insertTeeIntersections`.
    fn insert_tee_intersections(&mut self) {
        let num_road_segments = self.num_roads;
        for i in 0..num_road_segments {
            if self.roads[i].kind != Corner::Segment {
                continue;
            }
            let scale = self.roads[i].scale;
            if self.roads[i].pt1.count == 2 {
                self.insert_tee(self.roads[i].pt1.loc, i, scale);
            }
            if self.roads[i].pt2.count == 2 {
                self.insert_tee(self.roads[i].pt2.loc, i, scale);
            }
            if self.roads[i].pt1.count == 3 {
                self.insert_4way(self.roads[i].pt1.loc, i, scale);
            }
            if self.roads[i].pt2.count == 3 {
                self.insert_4way(self.roads[i].pt2.loc, i, scale);
            }
        }
    }

    /// `insertCurveSegments`: a curve at each corner of a chain, and where
    /// a chain closes on itself.
    fn insert_curve_segments(&mut self) {
        let num_road_segments = self.num_roads;
        let mut segment_start: Option<usize> = None;
        for i in 0..num_road_segments {
            if i + 1 < num_road_segments && self.roads[i].pt1.loc == self.roads[i + 1].pt2.loc {
                if self.roads[i + 1].pt2.count == 1 && self.roads[i].pt1.count == 1 {
                    self.insert_curve_segment_at(i, i + 1);
                    if segment_start.is_none() {
                        segment_start = Some(i);
                    }
                }
            } else if let Some(start) = segment_start {
                if self.roads[i].pt1.loc == self.roads[start].pt2.loc
                    && self.roads[start].pt2.count == 1
                    && self.roads[i].pt1.count == 1
                {
                    self.insert_curve_segment_at(i, start);
                }
                segment_start = None;
            }
        }
    }

    /// Appends a curve piece of `like`'s road from `pt1` to `pt2`.
    fn append_curve(&mut self, pt1: V2, pt2: V2, like: usize) -> bool {
        if self.full() {
            return false;
        }
        let n = self.num_roads;
        let (scale, width, radius, id) = {
            let r = &self.roads[like];
            (r.scale, r.width_in_texture, r.curve_radius, r.unique_id)
        };
        let road = &mut self.roads[n];
        road.pt1.loc = pt1;
        road.pt2.loc = pt2;
        road.pt1.last = true;
        road.pt2.last = true;
        road.scale = scale;
        road.width_in_texture = width;
        road.kind = Corner::Curve;
        road.curve_radius = radius;
        road.unique_id = id;
        self.num_roads += 1;
        true
    }

    /// `miter`: meets two pieces' edges where they cross.
    fn miter(&mut self, ndx1: usize, ndx2: usize) {
        for top in [true, false] {
            let edge = |p: &RoadPt| if top { p.top } else { p.bottom };
            let (a, b) = (&self.roads[ndx1], &self.roads[ndx2]);
            let line1 = LineSeg::new(edge(&a.pt1), edge(&a.pt2));
            let line2 = LineSeg::new(edge(&b.pt1), edge(&b.pt2));
            if let Some(p) = line1.intersection(&line2) {
                if top {
                    self.roads[ndx2].pt2.top = p;
                    self.roads[ndx1].pt1.top = p;
                } else {
                    self.roads[ndx2].pt2.bottom = p;
                    self.roads[ndx1].pt1.bottom = p;
                }
            }
        }
    }

    /// `insertCurveSegmentAt`: rounds the corner where `ndx2` runs into
    /// `ndx1` with 30 degree curve pieces, or mitres it.
    fn insert_curve_segment_at(&mut self, ndx1: usize, ndx2: usize) {
        const DOT_LIMIT: f32 = 0.5;
        let radius = self.roads[ndx1].curve_radius * self.roads[ndx1].scale;
        let original_pt = self.roads[ndx1].pt1.loc;
        let mut line1 = LineSeg::new(self.roads[ndx1].pt1.loc, self.roads[ndx1].pt2.loc);
        let mut line2 = LineSeg::new(self.roads[ndx2].pt1.loc, self.roads[ndx2].pt2.loc);
        if self.roads[ndx1].unique_id != self.roads[ndx2].unique_id {
            return;
        }
        let cur_sin = V2::dot(line1.dir, line2.dir);
        let xpdct = V2::cross_z(line1.dir, line2.dir);
        let (pr1, pr2, pr3, pr4) = if xpdct > 0.0 {
            (
                End(ndx1, false),
                End(ndx1, true),
                End(ndx2, false),
                End(ndx2, true),
            )
        } else {
            let p = (
                End(ndx2, true),
                End(ndx2, false),
                End(ndx1, true),
                End(ndx1, false),
            );
            line1 = LineSeg::new(self.pt(p.0).loc, self.pt(p.1).loc);
            line2 = LineSeg::new(self.pt(p.2).loc, self.pt(p.3).loc);
            p
        };
        let angle = (cur_sin as f64).acos() as f32;
        // The number of 30 degree steps.
        let count = angle / (PI / 6.0);
        if count < 0.9 || self.roads[ndx1].pt1.is_angled {
            self.miter(ndx1, ndx2);
            return;
        }
        let rot = |v: V2| {
            let (s, c) = ((-PI / 2.0).sin(), (-PI / 2.0).cos());
            V2::new(c * v.x - s * v.y, s * v.x + c * v.y)
        };
        let offset1 = rot(line1.dir * radius);
        let offset2 = rot(line2.dir * radius);
        let loc = |b: &Self, e: End| b.pt(e).loc;
        let offset_line1 = LineSeg::new(loc(self, pr1) + offset1, loc(self, pr2) + offset1);
        let offset_line2 = LineSeg::new(loc(self, pr3) + offset2, loc(self, pr4) + offset2);
        let Some(centre) = offset_line1.intersection(&offset_line2) else {
            return;
        };
        self.roads[ndx2].pt2.last = true;
        let cross1 = LineSeg::new(centre, centre - offset2);
        let cross2 = LineSeg::new(centre, centre - offset1);
        let p_int1 = cross1.intersection(&line2).unwrap_or(centre);
        let p_int3 = cross2.intersection(&line1).unwrap_or_default();
        // Make sure the lines didn't clip out of existence.
        let the_dot = V2::dot(line2.dir, p_int1 - loc(self, pr3));
        let the_dot2 = V2::dot(line1.dir, loc(self, pr2) - p_int3);
        if the_dot < DOT_LIMIT || the_dot2 < DOT_LIMIT {
            self.pt_mut(pr1).loc = original_pt;
            self.pt_mut(pr4).loc = original_pt;
            self.miter(ndx1, ndx2);
            return;
        }
        self.pt_mut(pr4).loc = p_int1;
        let step = -PI / 6.0;
        let mut pt2 = p_int1;
        let mut pt1 = loc(self, pr3);
        let mut direction = pt1 - pt2;
        let mut centre_of_curve = V2::new(-direction.y, direction.x);
        centre_of_curve.normalize();
        centre_of_curve *= self.roads[ndx1].curve_radius * self.roads[ndx1].scale;
        centre_of_curve += pt2;
        rotate_about(&mut pt2, centre_of_curve, step);
        direction.rotate(step);
        pt1 = pt2 + direction;
        if !self.append_curve(pt2, pt1, ndx1) {
            return;
        }
        if count > 2.0 {
            let mut i = 2;
            while (i as f32) < count {
                direction.rotate(step);
                rotate_about(&mut pt2, centre_of_curve, step);
                pt1 = pt2 + direction;
                if !self.append_curve(pt2, pt1, ndx1) {
                    return;
                }
                i += 1;
            }
        }
        self.pt_mut(pr1).loc = p_int3;
        self.roads[ndx1].pt1.last = true;
        if count > 1.0 {
            let r1 = loc(self, pr1);
            let pt2 = r1;
            let mut pt1 = r1 + r1 - loc(self, pr2);
            let direction = pt1 - pt2;
            pt1 = pt2 + direction;
            if !self.append_curve(pt2, pt1, ndx1) {
                return;
            }
        }
        // Recalculate top & bottom.
        let edges = |r: &RoadSegment| {
            let road_vector = r.pt2.loc - r.pt1.loc;
            let mut n = V2::new(-road_vector.y, road_vector.x);
            n.normalize();
            n * (r.scale * r.width_in_texture / 2.0)
        };
        let n = edges(&self.roads[ndx1]);
        let r = &mut self.roads[ndx1];
        r.pt1.top = r.pt1.loc + n;
        r.pt1.bottom = r.pt1.loc - n;
        let n = edges(&self.roads[ndx2]);
        let r = &mut self.roads[ndx2];
        r.pt2.top = r.pt2.loc + n;
        r.pt2.bottom = r.pt2.loc - n;
    }

    /// `findCrossTypeJoinVector`: a straight piece of another road type
    /// whose middle `loc` is on turns the join square to it; its id.
    fn find_cross_type_join_vector(&self, loc: V2, join_vector: &mut V2, unique_id: i32) -> i32 {
        for road in &self.roads[..self.num_roads] {
            if road.unique_id == unique_id || road.kind != Corner::Segment {
                continue;
            }
            let loc1 = road.pt1.loc;
            let loc2 = road.pt2.loc;
            let half = road.scale / 2.0;
            let lo = V2::new(loc1.x.min(loc2.x) - half, loc1.y.min(loc2.y) - half);
            let hi = V2::new(loc1.x.max(loc2.x) + half, loc1.y.max(loc2.y) + half);
            if loc.x >= lo.x && loc.y >= lo.y && loc.x <= hi.x && loc.y <= hi.y {
                let road_line = LineSeg::new(loc1, loc2);
                let on_line = road_line.closest_point(loc);
                let dist = (on_line - loc).length();
                if dist < road.scale * 0.55 {
                    let mut road_vec = loc2 - loc1;
                    if xp_sign(road_vec, *join_vector) == 1 {
                        road_vec.rotate(PI / 2.0);
                    } else {
                        road_vec.rotate(-PI / 2.0);
                    }
                    *join_vector = road_vec;
                    return road.unique_id;
                }
            }
        }
        0
    }

    /// `adjustStacking`: draws `top`'s road type over `bottom`'s.
    fn adjust_stacking(&mut self, top: i32, bottom: i32) {
        let Some(i) = self.road_types.iter().position(|t| t.unique_id == top) else {
            return;
        };
        let Some(j) = self.road_types.iter().position(|t| t.unique_id == bottom) else {
            return;
        };
        if self.road_types[i].stacking > self.road_types[j].stacking {
            return;
        }
        let new_stacking = self.road_types[j].stacking;
        for t in &mut self.road_types {
            if t.stacking > new_stacking {
                t.stacking += 1;
            }
        }
        self.road_types[i].stacking = new_stacking + 1;
    }

    /// `insertCrossTypeJoins`: an alpha-blended cap on each open end
    /// flagged as a join, squared to the other road it meets.
    fn insert_cross_type_joins(&mut self) {
        let num_road_segments = self.num_roads;
        for i in 0..num_road_segments {
            let r = &self.roads[i];
            let (loc1, loc2, is_pt1) = if r.pt2.count == 0 && r.pt2.is_join {
                (r.pt2.loc, r.pt1.loc, false)
            } else if r.pt1.count == 0 && r.pt1.is_join {
                (r.pt1.loc, r.pt2.loc, true)
            } else {
                continue;
            };
            let (scale, width, id) = (r.scale, r.width_in_texture, r.unique_id);
            let road_vector = (loc2 - loc1).normalized();
            let mut join_vector = road_vector;
            let other_id = self.find_cross_type_join_vector(loc1, &mut join_vector, id);
            if other_id == 0 {
                join_vector *= 100.0;
            }
            let road_normal = V2::new(-road_vector.y, road_vector.x);
            let join_normal = V2::new(-join_vector.y, join_vector.x);
            let half = road_normal * scale * width / 2.0;
            let join_line = LineSeg::new(loc1, join_normal + loc1);
            let mut top = self.roads[i].pt1.top;
            if let Some(p) = join_line.intersection(&LineSeg::new(loc1 + half, loc2 + half)) {
                let r = &mut self.roads[i];
                if is_pt1 {
                    r.pt1.top = p;
                    top = r.pt1.top;
                } else {
                    r.pt2.bottom = p;
                    top = r.pt2.bottom;
                }
            }
            let mut bottom = self.roads[i].pt1.bottom;
            if let Some(p) = join_line.intersection(&LineSeg::new(loc1 - half, loc2 - half)) {
                let r = &mut self.roads[i];
                if is_pt1 {
                    r.pt1.bottom = p;
                    bottom = r.pt1.bottom;
                } else {
                    r.pt2.top = p;
                    bottom = r.pt2.top;
                }
            }
            bottom -= top;
            let scale_adjustment = bottom.length() / (scale * width);
            if other_id != 0 {
                self.adjust_stacking(id, other_id);
            }
            if self.full() {
                return;
            }
            let n = self.num_roads;
            let road = &mut self.roads[n];
            road.pt1.loc = loc1;
            road.pt2.loc = loc1 + join_vector;
            road.pt1.last = true;
            road.pt2.last = true;
            road.scale = scale;
            road.width_in_texture = scale * scale_adjustment;
            road.pt1.count = 0;
            road.kind = Corner::AlphaJoin;
            road.unique_id = id;
            self.num_roads += 1;
        }
    }
}

/// `rotateAbout`: turns a point about a centre.
fn rotate_about(point: &mut V2, centre: V2, angle: f32) {
    let mut offset = *point - centre;
    let org_offset = offset;
    offset.rotate(angle);
    offset.y -= org_offset.y;
    offset.x -= org_offset.x;
    *point += offset;
}

/// A quad's corners: bottom left, bottom right, top left, top right.
type Quad = [V2; 4];
const BOTTOM_LEFT: usize = 0;
const BOTTOM_RIGHT: usize = 1;
const TOP_LEFT: usize = 2;
const TOP_RIGHT: usize = 3;

/// `loadFloat4PtSection`: a mesh over the quad that floats a little above
/// the terrain. Each column across the road is two corners at the highest
/// cell height under it; columns the heights either side would carry
/// within `MAX_ERROR` are dropped. `loc` is where the texture's
/// `(u_offset, v_offset)` lies, and the texture runs along `road_vector`.
#[allow(clippy::too_many_arguments)]
fn load_float_4pt_section(
    ground: &Ground<'_>,
    road: &mut RoadSegment,
    loc: V2,
    mut road_normal: V2,
    mut road_vector: V2,
    corners: &Quad,
    u_offset: f32,
    v_offset: f32,
    u_scale: f32,
    v_scale: f32,
) {
    const FLOAT_AMOUNT: f32 = MAP_HEIGHT_SCALE / 8.0;
    const MAX_ERROR: f32 = MAP_HEIGHT_SCALE * 1.1;
    const MAX_ROWS: i32 = 100;
    #[derive(Clone, Copy, Default)]
    struct Column {
        deleted: bool,
        /// The column's two corners after it is collapsed.
        vtx: [[f32; 3]; 2],
        vertex_index: [u16; 2],
        u_index: f32,
    }
    let road_len = road_vector.length();
    let half_height = road_normal.length();
    road_normal.normalize();
    road_vector.normalize();
    let u_count = ((road_len / MAP_XY_FACTOR + 1.0) as i32).max(2);
    let v_count = ((2.0 * half_height / MAP_XY_FACTOR + 1.0) as i32).clamp(2, MAX_ROWS);
    let mut prev = Column {
        deleted: true,
        ..Column::default()
    };
    let mut cur = prev;
    let mut next = Column::default();
    let origin = corners[BOTTOM_LEFT];
    let u_vector1 = corners[BOTTOM_RIGHT] - corners[BOTTOM_LEFT];
    let mut u_vector2 = corners[TOP_RIGHT] - corners[TOP_LEFT];
    let v_vector1 = corners[TOP_LEFT] - corners[BOTTOM_LEFT];
    let v_vector2 = corners[TOP_RIGHT] - corners[BOTTOM_RIGHT];
    u_vector2 += v_vector1 - v_vector2;
    let mut vertices = Vec::new();
    let mut indices: Vec<u16> = Vec::new();
    for i in 0..=u_count {
        let i_factor = i as f32 / (u_count - 1) as f32;
        let i_bar_factor = 1.0 - i_factor;
        if i < u_count {
            next = Column {
                u_index: i as f32,
                ..Column::default()
            };
            let mut max_height = ground.min_height;
            let mut first = [0.0; 3];
            let mut last = [0.0; 3];
            for j in 0..v_count {
                let j_factor = j as f32 / (v_count - 1) as f32;
                let j_bar_factor = 1.0 - j_factor;
                let p = origin
                    + u_vector1 * j_bar_factor * i_factor
                    + u_vector2 * j_factor * i_factor
                    + v_vector1 * i_bar_factor * j_factor
                    + v_vector2 * i_factor * j_factor;
                let z = ground.max_cell_height(p.x, p.y);
                if z > max_height {
                    max_height = z;
                }
                if j == 0 {
                    first = [p.x, p.y, z];
                }
                last = [p.x, p.y, z];
            }
            // Every column is collapsed to its two edges.
            next.vtx = [
                [first[0], first[1], max_height],
                [last[0], last[1], max_height],
            ];
            if i < 2 {
                cur = next;
            } else {
                let span = next.u_index - prev.u_index;
                let interpolated = |k: usize| {
                    (prev.vtx[k][2] * (cur.u_index - prev.u_index)
                        + next.vtx[k][2] * (next.u_index - cur.u_index))
                        / span
                };
                let within = |k: usize| {
                    let z = interpolated(k);
                    z >= cur.vtx[k][2] && z < cur.vtx[k][2] + MAX_ERROR
                };
                if within(0) && within(1) {
                    cur.deleted = true;
                }
            }
        }
        if !cur.deleted && i != 1 {
            if vertices.len() + 2 > MAX_SEG_INDEX {
                break;
            }
            for k in 0..2 {
                let p = cur.vtx[k];
                let cur_vector = V2::new(p[0] - loc.x, p[1] - loc.y);
                let v = V2::dot(road_normal, cur_vector);
                let u = V2::dot(road_vector, cur_vector);
                cur.vertex_index[k] = vertices.len() as u16;
                vertices.push(RoadVertex {
                    pos: [p[0], p[1], p[2] + FLOAT_AMOUNT],
                    uv: [
                        u_offset + u / (u_scale * 4.0),
                        v_offset - v / (v_scale * 4.0),
                    ],
                    colour: [0.0; 3],
                });
            }
            if i > 1 {
                if indices.len() >= MAX_SEG_INDEX {
                    break;
                }
                indices.extend_from_slice(&[
                    prev.vertex_index[1],
                    prev.vertex_index[0],
                    cur.vertex_index[0],
                    prev.vertex_index[1],
                    cur.vertex_index[0],
                    cur.vertex_index[1],
                ]);
                prev = cur;
            } else if i == 0 {
                prev = cur;
            }
            if indices.len() >= MAX_SEG_INDEX {
                break;
            }
        }
        cur = next;
    }
    // `SetVertexBuffer` and `SetIndexBuffer` keep nothing past their
    // limits.
    if vertices.len() > MAX_SEG_VERTEX {
        vertices.clear();
    }
    if indices.len() > MAX_SEG_INDEX {
        indices.clear();
    }
    road.vertices = vertices;
    road.indices = indices;
}

/// `loadFloatSection`: a quad `half_height` either side of the road,
/// `left` back and `right` forward of `loc`.
#[allow(clippy::too_many_arguments)]
fn load_float_section(
    ground: &Ground<'_>,
    road: &mut RoadSegment,
    loc: V2,
    mut road_vector: V2,
    mut half_height: f32,
    left: f32,
    right: f32,
    u_offset: f32,
    v_offset: f32,
    scale: f32,
) {
    let mut road_normal = V2::new(-road_vector.y, road_vector.x);
    road_vector.normalize();
    road_vector *= right;
    road_normal.normalize();
    if half_height < 0.0 {
        half_height = -half_height;
    }
    road_normal *= half_height;
    let mut road_left = road_vector;
    road_left.normalize();
    road_left *= left;
    road_vector += road_left;
    let mut left_centre = loc;
    left_centre -= road_left;
    let mut corners = [V2::default(); 4];
    corners[BOTTOM_LEFT] = left_centre - road_normal;
    corners[BOTTOM_RIGHT] = corners[BOTTOM_LEFT] + road_vector;
    corners[TOP_RIGHT] = corners[BOTTOM_RIGHT] + road_normal * 2.0;
    corners[TOP_LEFT] = corners[BOTTOM_LEFT] + road_normal * 2.0;
    load_float_4pt_section(
        ground,
        road,
        loc,
        road_normal,
        road_vector,
        &corners,
        u_offset,
        v_offset,
        scale,
        scale,
    );
}

/// The unit direction from `loc1` to `loc2` and its normal; along x for
/// pieces shorter than `MIN_ROAD_SEGMENT`.
fn short_safe_axes(loc1: V2, loc2: V2) -> (V2, V2) {
    let road_vector = loc2 - loc1;
    let road_normal = V2::new(-road_vector.y, road_vector.x);
    if road_vector.x.abs() < MIN_ROAD_SEGMENT && road_vector.y.abs() < MIN_ROAD_SEGMENT {
        (V2::new(1.0, 0.0), V2::new(0.0, 1.0))
    } else {
        (road_vector.normalized(), road_normal.normalized())
    }
}

/// `loadTee`: the tee or 4-way crossing from the texture.
fn load_tee(
    ground: &Ground<'_>,
    road: &mut RoadSegment,
    loc1: V2,
    loc2: V2,
    is_4way: bool,
    scale: f32,
) {
    let u_offset = 425.0 / 512.0;
    let v_offset = if is_4way {
        425.0 / 512.0
    } else {
        255.0 / 512.0
    };
    let tee_factor = scale * TEE_WIDTH_ADJUSTMENT / 2.0;
    let left = road.width_in_texture * scale / 2.0;
    load_float_section(
        ground,
        road,
        loc1,
        loc2 - loc1,
        tee_factor,
        left,
        tee_factor,
        u_offset,
        v_offset,
        scale,
    );
}

/// `loadAlphaJoin`: the alpha-blended cap.
fn load_alpha_join(ground: &Ground<'_>, road: &mut RoadSegment, loc1: V2, loc2: V2, scale: f32) {
    let (mut road_vector, mut road_normal) = short_safe_axes(loc1, loc2);
    let u_offset = 106.0 / 512.0;
    let v_offset = 425.0 / 512.0;
    let road_width = scale;
    let u_scale = road.width_in_texture;
    // We just want 48 pixels, and 8 extra either side.
    road_vector *= road_width * 48.0 / 128.0;
    road_normal *= u_scale * (1.0 + 8.0 / 128.0);
    let mut corners = [V2::default(); 4];
    corners[TOP_LEFT] = loc1 + road_normal * 0.5 - road_vector * 0.65;
    corners[BOTTOM_LEFT] = corners[TOP_LEFT] - road_normal;
    corners[BOTTOM_RIGHT] = corners[BOTTOM_LEFT] + road_vector;
    corners[TOP_RIGHT] = corners[TOP_LEFT] + road_vector;
    load_float_4pt_section(
        ground,
        road,
        loc1,
        road_normal,
        road_vector,
        &corners,
        u_offset,
        v_offset,
        scale,
        u_scale,
    );
}

/// `loadY`: the Y from the texture.
fn load_y(ground: &Ground<'_>, road: &mut RoadSegment, loc1: V2, loc2: V2, scale: f32) {
    let (mut road_vector, mut road_normal) = short_safe_axes(loc1, loc2);
    let u_offset = 255.0 / 512.0;
    let v_offset = 226.0 / 512.0;
    road_vector *= scale;
    road_normal *= scale;
    road_vector *= 1.59;
    let mut corners = [V2::default(); 4];
    corners[TOP_LEFT] = loc1 + road_normal * 0.29 - road_vector * 0.5;
    corners[BOTTOM_LEFT] = corners[TOP_LEFT] - road_normal * 1.08;
    corners[BOTTOM_RIGHT] = corners[BOTTOM_LEFT] + road_vector;
    corners[TOP_RIGHT] = corners[TOP_LEFT] + road_vector;
    load_float_4pt_section(
        ground,
        road,
        loc1,
        road_normal,
        road_vector,
        &corners,
        u_offset,
        v_offset,
        scale,
        scale,
    );
}

/// `loadH`: the slanted tee from the texture.
fn load_h(ground: &Ground<'_>, road: &mut RoadSegment, loc1: V2, loc2: V2, flip: bool, scale: f32) {
    let (mut road_vector, mut road_normal) = short_safe_axes(loc1, loc2);
    let u_offset = 202.0 / 512.0;
    let v_offset = 364.0 / 512.0;
    road_vector *= scale;
    road_normal *= scale;
    road_normal *= 1.35;
    let width = road.width_in_texture;
    let mut corners = [V2::default(); 4];
    corners[BOTTOM_LEFT] = if flip {
        loc1 - road_normal * 0.20 - road_vector * width / 2.0
    } else {
        loc1 - road_normal * 0.8 - road_vector * width / 2.0
    };
    let mut half = road_vector * width / 2.0;
    half += road_vector * 1.2;
    corners[BOTTOM_RIGHT] = corners[BOTTOM_LEFT] + half;
    corners[TOP_RIGHT] = corners[BOTTOM_RIGHT] + road_normal;
    corners[TOP_LEFT] = corners[BOTTOM_LEFT] + road_normal;
    if flip {
        road_normal = -road_normal;
    }
    load_float_4pt_section(
        ground,
        road,
        loc1,
        road_normal,
        road_vector,
        &corners,
        u_offset,
        v_offset,
        scale,
        scale,
    );
}

/// `loadCurve`: a 30 degree curve piece from the texture.
fn load_curve(ground: &Ground<'_>, road: &mut RoadSegment, loc1: V2, loc2: V2, scale: f32) {
    let tight = road.curve_radius == TIGHT_CORNER_RADIUS;
    let u_offset = 4.0 / 512.0;
    let v_offset = if tight { 425.0 / 512.0 } else { 255.0 / 512.0 };
    let mut road_vector = loc2 - loc1;
    let mut road_normal = V2::new(-road_vector.y, road_vector.x);
    let road_len = scale;
    let curve_height = road.width_in_texture * scale / 2.0;
    road_vector.normalize();
    road_vector *= road_len;
    road_normal.normalize();
    road_normal *= curve_height.abs();
    let mut corners = [V2::default(); 4];
    let (along, out) = if tight { (0.5, 0.2) } else { (1.0, 0.4) };
    corners[BOTTOM_LEFT] = loc1 - road_normal;
    corners[BOTTOM_RIGHT] = corners[BOTTOM_LEFT] + road_vector * along;
    corners[TOP_RIGHT] = corners[BOTTOM_RIGHT] + road_normal * 2.0;
    corners[TOP_LEFT] = corners[BOTTOM_LEFT] + road_normal * 2.0;
    // Tweak a little.
    corners[BOTTOM_RIGHT] += road_vector * 0.1;
    corners[BOTTOM_RIGHT] += road_normal * out;
    corners[BOTTOM_LEFT] -= road_normal * (out / 2.0);
    corners[BOTTOM_LEFT] -= road_vector * 0.02;
    corners[TOP_LEFT] -= road_vector * 0.02;
    corners[TOP_RIGHT] -= road_vector * 0.4;
    corners[TOP_RIGHT] += road_normal * out;
    load_float_4pt_section(
        ground,
        road,
        loc1,
        road_normal,
        road_vector,
        &corners,
        u_offset,
        v_offset,
        scale,
        scale,
    );
}

/// `preloadRoadSegment`: a straight piece between its ends' edges.
fn preload_road_segment(ground: &Ground<'_>, road: &mut RoadSegment) {
    let road_vector = road.pt2.loc - road.pt1.loc;
    let mut road_normal = V2::new(-road_vector.y, road_vector.x);
    let road_height = road.width_in_texture * road.scale / 2.0;
    road_normal.normalize();
    road_normal *= road_height;
    let mut corners = [V2::default(); 4];
    corners[BOTTOM_LEFT] = road.pt1.bottom;
    corners[TOP_LEFT] = road.pt1.top;
    corners[BOTTOM_RIGHT] = road.pt2.bottom;
    corners[TOP_RIGHT] = road.pt2.top;
    let (loc, scale) = (road.pt1.loc, road.scale);
    load_float_4pt_section(
        ground,
        road,
        loc,
        road_normal,
        road_vector,
        &corners,
        0.0,
        85.0 / 512.0,
        scale,
        scale,
    );
}

/// One road type's triangles, in drawing order, with its texture's name.
#[derive(Debug, Clone, PartialEq)]
pub struct RoadDraw {
    pub texture: Vec<u8>,
    pub vertices: Vec<DecalVertex>,
}

/// `loadRoads` and `drawRoads` for a whole map in view: the road types'
/// triangles in the order they draw. `light` is the terrain's static
/// lighting at a height-map sample (`getStaticDiffuse`, with the border).
pub fn build_roads(
    points: &[(MapObject, MapObject)],
    types: &TerrainRoads,
    map: &WorldHeightMap,
    light: &dyn Fn(i32, i32) -> [f32; 3],
    limits: RoadLimits,
) -> Vec<RoadDraw> {
    if points.is_empty() || map.width < 2 || map.height < 2 {
        return Vec::new();
    }
    // `allocateRoadBuffers`: the road types in `TheTerrainRoads`' list
    // order, newest first.
    let road_types = types
        .roads
        .iter()
        .rev()
        .take(limits.types)
        .map(|road| RoadType {
            texture: road.texture.clone(),
            unique_id: road.id as i32,
            stacking: 0,
        })
        .collect();
    let mut buffer = RoadBuffer {
        roads: vec![RoadSegment::default(); limits.segments],
        num_roads: 0,
        road_types,
    };
    buffer.add_map_objects(points, types);
    buffer.update_counts_and_flags();
    buffer.insert_tee_intersections();
    buffer.insert_curve_segments();
    buffer.insert_cross_type_joins();
    let ground = Ground {
        map,
        min_height: f32::from(map.data.iter().copied().min().unwrap_or(0)) * MAP_HEIGHT_SCALE,
    };
    // `preloadRoadsInVertexAndIndexBuffers`.
    let roads = &mut buffer.roads[..buffer.num_roads];
    for road in roads.iter_mut().filter(|r| r.kind == Corner::Segment) {
        preload_road_segment(&ground, road);
    }
    for road in roads.iter_mut() {
        let (loc1, loc2, scale) = (road.pt1.loc, road.pt2.loc, road.scale);
        if road.kind == Corner::Curve {
            load_curve(&ground, road, loc1, loc2, scale);
        }
    }
    for road in roads.iter_mut() {
        let (loc1, loc2, scale) = (road.pt1.loc, road.pt2.loc, road.scale);
        if road.kind == Corner::ThreeWayY {
            load_y(&ground, road, loc1, loc2, scale);
        }
    }
    for road in roads.iter_mut() {
        let (loc1, loc2, scale) = (road.pt1.loc, road.pt2.loc, road.scale);
        if matches!(road.kind, Corner::ThreeWayH | Corner::ThreeWayHFlip) {
            let flip = road.kind == Corner::ThreeWayHFlip;
            load_h(&ground, road, loc1, loc2, flip, scale);
        }
    }
    for road in roads.iter_mut() {
        let (loc1, loc2, scale) = (road.pt1.loc, road.pt2.loc, road.scale);
        if matches!(road.kind, Corner::Tee | Corner::FourWay) {
            let is_4way = road.kind == Corner::FourWay;
            load_tee(&ground, road, loc1, loc2, is_4way, scale);
        }
    }
    for road in roads.iter_mut() {
        let (loc1, loc2, scale) = (road.pt1.loc, road.pt2.loc, road.scale);
        if road.kind == Corner::AlphaJoin {
            load_alpha_join(&ground, road, loc1, loc2, scale);
        }
    }
    // `updateLighting`: each corner takes the static light of the
    // height-map sample nearest it.
    for road in roads.iter_mut() {
        road.visible = true;
        for v in &mut road.vertices {
            let x = (v.pos[0] / MAP_XY_FACTOR + 0.5) as i32 + map.border_size;
            let y = (v.pos[1] / MAP_XY_FACTOR + 0.5) as i32 + map.border_size;
            v.colour = light(x, y);
        }
    }
    // `drawRoads`: by stacking order, then road type; each type's pieces
    // by kind, within its vertex and index limits.
    let max_stacking = buffer
        .road_types
        .iter()
        .map(|t| t.stacking)
        .max()
        .unwrap_or(0)
        .max(0);
    let mut draws = Vec::new();
    for stacking in 0..=max_stacking {
        for road_type in buffer.road_types.iter().filter(|t| t.stacking == stacking) {
            let mut vertex_count = 0;
            let mut index_count = 0;
            let mut vertices = Vec::new();
            for corner in CORNERS {
                for road in roads.iter() {
                    if road.kind != corner || road.unique_id != road_type.unique_id || !road.visible
                    {
                        continue;
                    }
                    if vertex_count + road.vertices.len() >= limits.vertices
                        || index_count + road.indices.len() >= limits.indices
                    {
                        continue;
                    }
                    vertex_count += road.vertices.len();
                    index_count += road.indices.len();
                    vertices.extend(road.indices.iter().map(|&i| {
                        let v = road.vertices[i as usize];
                        DecalVertex {
                            pos: v.pos,
                            uv: v.uv,
                            colour: [v.colour[0], v.colour[1], v.colour[2], 1.0],
                        }
                    }));
                }
            }
            if !vertices.is_empty() {
                draws.push(RoadDraw {
                    texture: road_type.texture.clone(),
                    vertices,
                });
            }
        }
    }
    draws
}

/// The terrain's static light at a height-map sample, from the terrain
/// mesh's corners (cell `(x, y)`'s first corner is sample `(x, y)`).
pub fn mesh_light(mesh: &crate::terrain3d::Mesh, map: &WorldHeightMap, x: i32, y: i32) -> [f32; 3] {
    let (w, h) = (map.width, map.height);
    if w < 2 || h < 2 {
        return [1.0; 3];
    }
    let x = x.clamp(0, w - 1);
    let y = y.clamp(0, h - 1);
    let (cx, cy) = (x.min(w - 2), y.min(h - 2));
    let corner = match (x - cx, y - cy) {
        (0, 0) => 0,
        (1, 0) => 1,
        (1, 1) => 2,
        _ => 3,
    };
    let ndx = ((cy * (w - 1) + cx) * 4 + corner) as usize;
    mesh.vertices.get(ndx).map_or([1.0; 3], |v| v.light)
}

/// The map's roads as decals for the renderer, their textures loaded
/// through `library`; `GameData.ini` gives the limits.
pub fn road_decals(
    points: &[(MapObject, MapObject)],
    types: Option<&TerrainRoads>,
    map: &WorldHeightMap,
    mesh: &crate::terrain3d::Mesh,
    fs: &mut iron_dunes_formats::vfs::FileSystem,
    library: &mut crate::models::ModelLibrary,
) -> Vec<Decal> {
    let Some(types) = types else {
        return Vec::new();
    };
    let limits = load_limits(fs);
    let light = |x: i32, y: i32| mesh_light(mesh, map, x, y);
    build_roads(points, types, map, &light, limits)
        .into_iter()
        .map(|draw| Decal {
            texture: library.texture(fs, &draw.texture),
            blend: DecalBlend::Alpha,
            top_mip: false,
            vertices: draw.vertices,
        })
        .collect()
}

/// `GameData.ini`'s road limits, retail's if it cannot be read.
fn load_limits(fs: &mut iron_dunes_formats::vfs::FileSystem) -> RoadLimits {
    let mut data = iron_dunes_data::GameData::default();
    for name in [
        &b"Data\\INI\\Default\\GameData.ini"[..],
        b"Data\\INI\\GameData.ini",
    ] {
        let mut bytes = Vec::new();
        if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
            let _ = data.load_ini(&bytes, iron_dunes_formats::ini::LoadType::Overwrite, None);
        }
    }
    let g = &data.global_data;
    let positive = |v: i32, default: usize| {
        usize::try_from(v)
            .ok()
            .filter(|&v| v > 0)
            .unwrap_or(default)
    };
    let d = RoadLimits::default();
    RoadLimits {
        segments: positive(g.max_road_segments, d.segments),
        vertices: positive(g.max_road_vertex, d.vertices),
        indices: positive(g.max_road_index, d.indices),
        types: positive(g.max_road_types, d.types),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use iron_dunes_map::map_object::{FLAG_ROAD_POINT1, FLAG_ROAD_POINT2};

    fn point(x: f32, y: f32, flags: i32) -> MapObject {
        MapObject {
            location: [x, y, 0.0],
            name: b"TwoLane".to_vec(),
            angle: 0.0,
            flags,
            properties: Default::default(),
            runtime_flags: 0,
        }
    }

    fn segment(a: (f32, f32), b: (f32, f32)) -> (MapObject, MapObject) {
        (
            point(a.0, a.1, FLAG_ROAD_POINT1),
            point(b.0, b.1, FLAG_ROAD_POINT2),
        )
    }

    fn flat_map() -> WorldHeightMap {
        WorldHeightMap {
            width: 40,
            height: 40,
            border_size: 0,
            data: vec![16; 1600],
            ..WorldHeightMap::default()
        }
    }

    fn two_lane() -> TerrainRoads {
        let mut types = TerrainRoads::default();
        types.roads.push(iron_dunes_data::roads::TerrainRoadType {
            name: b"TwoLane".to_vec(),
            id: 1,
            texture: b"TRTwoLane.tga".to_vec(),
            road_width: 35.0,
            road_width_in_texture: 0.9,
            ..iron_dunes_data::roads::TerrainRoadType::default()
        });
        types
    }

    fn buffer_for(points: &[(MapObject, MapObject)]) -> RoadBuffer {
        let types = two_lane();
        let mut buffer = RoadBuffer {
            roads: vec![RoadSegment::default(); 100],
            num_roads: 0,
            road_types: Vec::new(),
        };
        buffer.add_map_objects(points, &types);
        buffer.update_counts_and_flags();
        buffer.insert_tee_intersections();
        buffer.insert_curve_segments();
        buffer.insert_cross_type_joins();
        buffer
    }

    #[test]
    fn a_straight_segment_floats_over_the_terrain_with_the_segment_strip() {
        let types = two_lane();
        let map = flat_map();
        let points = [segment((50.0, 100.0), (150.0, 100.0))];
        let draws = build_roads(
            &points,
            &types,
            &map,
            &|_, _| [0.5; 3],
            RoadLimits::default(),
        );
        assert_eq!(draws.len(), 1);
        let v = &draws[0].vertices;
        // 11 columns, none dropped on flat ground... all but the ends are,
        // as the heights either side carry them: two columns, one quad.
        assert_eq!(v.len(), 6);
        let z = 16.0 * MAP_HEIGHT_SCALE + MAP_HEIGHT_SCALE / 8.0;
        assert!(v.iter().all(|c| (c.pos[2] - z).abs() < 1e-5));
        // Half of 35 * 0.9 either side; the strip's v centre is 85/512.
        let half = 35.0 * 0.9 / 2.0;
        assert!(v.iter().all(|c| (c.pos[1] - 100.0).abs() - half < 1e-4));
        for c in v {
            let u = (c.pos[0] - 50.0) / (35.0 * 4.0);
            assert!((c.uv[0] - u).abs() < 1e-5, "{c:?}");
            let dv = -(c.pos[1] - 100.0) / (35.0 * 4.0);
            assert!((c.uv[1] - (85.0 / 512.0 + dv)).abs() < 1e-5, "{c:?}");
            assert_eq!(c.colour, [0.5, 0.5, 0.5, 1.0]);
        }
    }

    #[test]
    fn a_chain_is_ordered_head_to_tail_and_its_corner_curved() {
        // Two pieces meeting at a right angle, given out of order.
        let points = [
            segment((200.0, 100.0), (200.0, 200.0)),
            segment((100.0, 100.0), (200.0, 100.0)),
        ];
        let buffer = buffer_for(&points);
        let roads = &buffer.roads[..buffer.num_roads];
        let segments: Vec<&RoadSegment> =
            roads.iter().filter(|r| r.kind == Corner::Segment).collect();
        assert_eq!(segments.len(), 2);
        // Chained at the corner, where the curve trims both pieces back
        // to its tangent points, a 1.5 road width radius away.
        let corner = V2::new(200.0, 100.0);
        for end in [roads[0].pt1.loc, roads[1].pt2.loc] {
            assert!(
                ((end - corner).length() - 1.5 * 35.0).abs() < 1e-3,
                "{end:?}"
            );
        }
        // 90 degrees is three 30 degree curve pieces.
        let curves = roads.iter().filter(|r| r.kind == Corner::Curve).count();
        assert_eq!(curves, 3);
        assert!(roads.iter().all(|r| r.unique_id == 1));
    }

    #[test]
    fn an_angled_corner_is_mitred() {
        let mut points = [
            segment((100.0, 100.0), (200.0, 100.0)),
            segment((200.0, 100.0), (200.0, 200.0)),
        ];
        points[0].0.flags |= FLAG_ROAD_CORNER_ANGLED;
        points[0].1.flags |= FLAG_ROAD_CORNER_ANGLED;
        points[1].0.flags |= FLAG_ROAD_CORNER_ANGLED;
        points[1].1.flags |= FLAG_ROAD_CORNER_ANGLED;
        let buffer = buffer_for(&points);
        let roads = &buffer.roads[..buffer.num_roads];
        assert!(roads.iter().all(|r| r.kind == Corner::Segment));
        // The outer and inner edges meet at the corner's diagonal.
        let half = 35.0 * 0.9 / 2.0;
        let corner = roads
            .iter()
            .find(|r| r.pt1.loc == V2::new(200.0, 100.0))
            .unwrap();
        let d = corner.pt1.top - V2::new(200.0, 100.0);
        assert!(
            (d.x.abs() - half).abs() < 1e-3 && (d.y.abs() - half).abs() < 1e-3,
            "{d:?}"
        );
    }

    #[test]
    fn three_roads_meeting_square_make_a_tee_and_four_a_crossing() {
        let tee = buffer_for(&[
            segment((100.0, 200.0), (200.0, 200.0)),
            segment((200.0, 200.0), (300.0, 200.0)),
            segment((200.0, 200.0), (200.0, 300.0)),
        ]);
        let kinds: Vec<Corner> = tee.roads[..tee.num_roads].iter().map(|r| r.kind).collect();
        assert_eq!(
            kinds.iter().filter(|k| **k == Corner::Tee).count(),
            1,
            "{kinds:?}"
        );
        let cross = buffer_for(&[
            segment((100.0, 200.0), (200.0, 200.0)),
            segment((200.0, 200.0), (300.0, 200.0)),
            segment((200.0, 200.0), (200.0, 300.0)),
            segment((200.0, 100.0), (200.0, 200.0)),
        ]);
        let four: Vec<&RoadSegment> = cross.roads[..cross.num_roads]
            .iter()
            .filter(|r| r.kind == Corner::FourWay)
            .collect();
        assert_eq!(four.len(), 1);
        assert_eq!(four[0].width_in_texture, TEE_WIDTH_ADJUSTMENT);
        // The arms stop half a road width from the middle.
        let ends: usize = cross.roads[..cross.num_roads]
            .iter()
            .filter(|r| r.kind == Corner::Segment)
            .filter(|r| {
                [r.pt1.loc, r.pt2.loc]
                    .iter()
                    .any(|p| ((*p - V2::new(200.0, 200.0)).length() - 17.5).abs() < 1e-3)
            })
            .count();
        assert_eq!(ends, 4);
    }

    #[test]
    fn a_join_end_gets_an_alpha_cap() {
        let mut points = [segment((100.0, 100.0), (200.0, 100.0))];
        points[0].0.flags |= FLAG_ROAD_JOIN;
        let buffer = buffer_for(&points);
        let joins: Vec<&RoadSegment> = buffer.roads[..buffer.num_roads]
            .iter()
            .filter(|r| r.kind == Corner::AlphaJoin)
            .collect();
        assert_eq!(joins.len(), 1);
        assert_eq!(joins[0].pt1.loc, V2::new(100.0, 100.0));
        // No other road there: the join points down the road, 100 long.
        assert_eq!(joins[0].pt2.loc, V2::new(200.0, 100.0));
    }

    #[test]
    fn the_road_points_pair_as_the_map_lists_them() {
        let objects = vec![
            point(0.0, 0.0, FLAG_ROAD_POINT1),
            point(1.0, 0.0, 0),
            point(2.0, 0.0, FLAG_ROAD_POINT1),
            point(3.0, 0.0, FLAG_ROAD_POINT2),
            point(4.0, 0.0, FLAG_ROAD_POINT1),
        ];
        let pairs = iron_dunes_logic::art::road_point_pairs(&objects);
        assert_eq!(pairs.len(), 1);
        assert_eq!(pairs[0].0.location[0], 2.0);
    }
}
