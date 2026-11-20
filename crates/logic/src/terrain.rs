// Based on EA's TerrainLogic.cpp, BaseHeightMap.cpp, W3DBridgeBuffer.cpp
// and vector3.h; see reference/logic.json and reference/w3d.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The terrain queries objects make while a new game is set up: the
//! ground height, water areas and cliff cells, and the bridges the
//! terrain makes from the map's bridge points and their models.
use crate::art::ArtLibrary;
use crate::body::{attempt_damage, DamageInfo};
use crate::object::{NewObjectContext, ObjectList};
use oxide_hour_core::fast_math::{fast_float2long_round, fast_float_floor, inv_sqrt};
use oxide_hour_data::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use oxide_hour_data::global_data::GlobalData;
use oxide_hour_data::roads::TerrainRoads;
use oxide_hour_data::thing::{GeometryInfo, GEOMETRY_NAMES};
use oxide_hour_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use oxide_hour_map::map_object::{
    MapObject, FLAG_BRIDGE_POINT1, FLAG_BRIDGE_POINT2, MAP_XY_FACTOR,
};
use oxide_hour_map::polygon_trigger::PolygonTrigger;
use oxide_hour_map::terrain_logic;
use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;

/// Whether a point on the map lies in a flattened object's shape.
type InShape = Box<dyn Fn(f32, f32) -> bool>;

/// `MAX_DYNAMIC_WATER`, the water tables that can change at once.
const MAX_DYNAMIC_WATER: usize = 64;
/// `WATER_GRID`, the name `getWaterHandleByName` gives the gridded water.
const WATER_GRID: &[u8] = b"Water Grid";
/// `LOGICFRAMES_PER_SECOND`.
const LOGICFRAMES_PER_SECOND: f32 = 30.0;
/// `1/MAP_XY_FACTOR`: retail multiplies by the rounded reciprocal `0.1f`
/// where the source divides by the constant (for example
/// `TerrainLogic::flattenTerrain` at 0x4ec51c).
const INV_MAP_XY_FACTOR: f32 = 1.0 / MAP_XY_FACTOR;
/// `1/MAP_HEIGHT_SCALE`: the rounded reciprocal `1.6f` that retail
/// multiplies by (`TerrainLogic::flattenTerrain` at 0x4ecd13).
const INV_MAP_HEIGHT_SCALE: f32 = 1.0 / MAP_HEIGHT_SCALE;

/// A `WaterHandle`: a water area's polygon trigger, or the grid water.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WaterHandle {
    /// An index into [`Terrain::polygon_triggers`].
    Area(usize),
    /// `TerrainLogic::m_gridWaterHandle`.
    Grid,
}

/// `TerrainLogic::DynamicWaterEntry`: a water table changing one step per
/// frame.
#[derive(Debug, Clone, Copy, PartialEq)]
struct DynamicWater {
    pub water: WaterHandle,
    /// How much the height changes each frame (negative lowers it).
    pub change_per_frame: f32,
    pub target_height: f32,
    pub damage_amount: f32,
    /// Kept here because a polygon's points hold whole heights only.
    pub current_height: f32,
}

/// The loaded map's terrain.
#[derive(Debug, Clone)]
pub struct Terrain<'a> {
    pub height_map: &'a WorldHeightMap,
    /// The map's polygon triggers, of which the water areas count.
    pub polygon_triggers: &'a [PolygonTrigger],
    /// `TerrainLogic::newMap`'s water grid, from the `WaveGuide1`
    /// waypoint.
    pub water_grid_enabled: bool,
    /// The water grid of the client's water object
    /// ([`Terrain::enable_water_grid`]).
    pub water_grid: Option<WaterGrid>,
    /// The bridges the client's bridge buffer loads, in map order (see
    /// [`Terrain::load_bridges`]).
    pub bridges: Vec<TerrainBridge>,
    /// `TheTerrainRoads`, kept as the bridges load.
    pub roads: Option<&'a TerrainRoads>,
    /// `TerrainLogic`'s waypoints, from the list's head (none unless set).
    pub waypoints: &'a [oxide_hour_map::terrain_logic::Waypoint],
    /// `TheTerrainTypes`, which say where construction is restricted.
    pub terrain_types: Option<&'a oxide_hour_data::terrain::TerrainTypes>,
    /// The raw heights `setRawMapHeight` has lowered, by the height map's
    /// own cell.
    pub lowered: RefCell<LoweredHeights>,
    /// `setWaterHeight`'s heights, by water-area trigger index. The
    /// trigger's points hold the height the map loaded with; this
    /// replacement leaves the map data untouched.
    water_levels: RefCell<BTreeMap<usize, f32>>,
    /// The grid water's `setWaterHeight` height, over
    /// [`WaterGrid::height`].
    water_grid_height: Cell<Option<f32>>,
    /// `WaterRenderObjClass`'s vertex heights and velocities.
    grid_water: RefCell<Option<GridWater>>,
    /// `GlobalData::m_gravity`, which the grid's spring step uses.
    pub water_gravity: f32,
    /// `TerrainLogic::m_waterToUpdate`, in update order.
    dynamic_water: RefCell<Vec<DynamicWater>>,
}

/// The client's `WaterRenderObjClass` water grid: where it lies and how
/// high its flat surface rests. A wave guide adds a velocity to the
/// vertices near its front; [`Terrain`] runs the same damping and gravity
/// step the client does, because `TerrainLogic::isUnderwater` reads the
/// deformed vertex height for grid water.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WaterGrid {
    pub origin: [f32; 2],
    pub direction_x: [f32; 2],
    pub direction_y: [f32; 2],
    pub cells: [f32; 2],
    pub cell_size: f32,
    pub height: f32,
    /// `VertexWaterAttenuationRange`: the world-space radius
    /// `addVelocity` affects; the original divides it by `cell_size`
    /// into `m_gridChangeMaxRange`.
    pub attenuation_range: f32,
}

impl WaterGrid {
    /// `WaterRenderObjClass::worldToGridSpace`: the grid-space point, if
    /// it lies on the surface.
    fn grid_space(&self, x: f32, y: f32) -> Option<[f32; 2]> {
        let oo_cell_size = 1.0 / self.cell_size;
        let (dx, dy) = (x - self.origin[0], y - self.origin[1]);
        let grid_x = oo_cell_size * (dx * self.direction_x[0] + dy * self.direction_x[1]);
        let grid_y = oo_cell_size * (dx * self.direction_y[0] + dy * self.direction_y[1]);
        (grid_x >= 0.0
            && grid_x <= self.cells[0] - 1.0
            && grid_y >= 0.0
            && grid_y <= self.cells[1] - 1.0)
            .then_some([grid_x, grid_y])
    }
}

/// `WaterRenderObjClass`'s `m_meshData`: one vertex of height, velocity
/// and preferred height relative to [`WaterGrid::height`], plus its
/// `IN_MOTION` flag. The original keeps a one-vertex border, so the
/// arrays are `(cells + 1 + 2)` on a side.
#[derive(Debug, Clone, PartialEq)]
struct GridWater {
    cells: [usize; 2],
    height: Vec<f32>,
    velocity: Vec<f32>,
    preferred: Vec<f32>,
    motion: Vec<bool>,
    /// `m_meshInMotion`.
    in_motion: bool,
}

impl GridWater {
    fn new(cells: [usize; 2]) -> Self {
        let count = (cells[0] + 3) * (cells[1] + 3);
        Self {
            cells,
            height: vec![0.0; count],
            velocity: vec![0.0; count],
            preferred: vec![0.0; count],
            motion: vec![false; count],
            in_motion: false,
        }
    }

    /// The original's `(y + 1) * (m_gridCellsX + 1 + 2) + x + 1`.
    fn at(&self, x: i32, y: i32) -> usize {
        (y + 1) as usize * (self.cells[0] + 3) + (x + 1) as usize
    }
}

fn xfer_len(xfer: &mut dyn oxide_hour_core::xfer::Xfer, len: usize) -> io::Result<usize> {
    let mut n = u32::try_from(len)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "too many terrain changes"))?;
    xfer.xfer_unsigned_int(&mut n)?;
    Ok(n as usize)
}

impl Terrain<'_> {
    /// What the game changed of the map's terrain, for the logic's
    /// snapshot: the raw heights `setRawMapHeight` lowered (which retail's
    /// `W3DTerrainVisual::xfer` saves with the height map), the water
    /// heights scripts set and the grid water's motion.
    pub(crate) fn xfer_changes(
        &self,
        xfer: &mut dyn oxide_hour_core::xfer::Xfer,
    ) -> io::Result<()> {
        use oxide_hour_core::xfer::XferMode;
        let loading = xfer.mode() == XferMode::Load;
        let mut lowered: Vec<((i32, i32), u8)> = self
            .lowered
            .borrow()
            .iter()
            .map(|(&k, &v)| (k, v))
            .collect();
        let n = xfer_len(xfer, lowered.len())?;
        lowered.resize(n, ((0, 0), 0));
        for ((x, y), h) in &mut lowered {
            xfer.xfer_int(x)?;
            xfer.xfer_int(y)?;
            xfer.xfer_unsigned_byte(h)?;
        }
        let mut levels: Vec<(u32, f32)> = self
            .water_levels
            .borrow()
            .iter()
            .map(|(&k, &v)| (k as u32, v))
            .collect();
        let n = xfer_len(xfer, levels.len())?;
        levels.resize(n, (0, 0.0));
        for (index, height) in &mut levels {
            xfer.xfer_unsigned_int(index)?;
            xfer.xfer_real(height)?;
        }
        let mut grid_height = self.water_grid_height.get();
        let mut has = grid_height.is_some();
        xfer.xfer_bool(&mut has)?;
        if has {
            xfer.xfer_real(grid_height.get_or_insert(0.0))?;
        } else {
            grid_height = None;
        }
        let mut grid = self.grid_water.borrow().clone();
        let mut has = grid.is_some();
        xfer.xfer_bool(&mut has)?;
        if has {
            let g = grid.get_or_insert_with(|| GridWater::new([0, 0]));
            for c in &mut g.cells {
                let mut v = *c as u32;
                xfer.xfer_unsigned_int(&mut v)?;
                *c = v as usize;
            }
            for values in [&mut g.height, &mut g.velocity, &mut g.preferred] {
                let n = xfer_len(xfer, values.len())?;
                values.resize(n, 0.0);
                for v in values.iter_mut() {
                    xfer.xfer_real(v)?;
                }
            }
            let n = xfer_len(xfer, g.motion.len())?;
            g.motion.resize(n, false);
            for v in &mut g.motion {
                xfer.xfer_bool(v)?;
            }
            xfer.xfer_bool(&mut g.in_motion)?;
        } else {
            grid = None;
        }
        if loading {
            self.lowered.borrow_mut().replace_all(lowered);
            *self.water_levels.borrow_mut() =
                levels.into_iter().map(|(k, v)| (k as usize, v)).collect();
            self.water_grid_height.set(grid_height);
            *self.grid_water.borrow_mut() = grid;
        }
        Ok(())
    }
}

/// `BridgeInfo`: where a bridge lies, its ends and its corners.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BridgeInfo {
    pub from: [f32; 3],
    pub to: [f32; 3],
    pub bridge_width: f32,
    pub from_left: [f32; 3],
    pub from_right: [f32; 3],
    pub to_left: [f32; 3],
    pub to_right: [f32; 3],
}

/// A bridge the terrain makes from a pair of the map's bridge points.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainBridge {
    /// The first point's map object, whose name is the bridge's template
    /// and whose properties its object takes.
    pub map_object: usize,
    pub info: BridgeInfo,
}

/// A bridge of the terrain logic (`Bridge`), made for each bridge the
/// terrain loads.
#[derive(Debug, Clone, PartialEq)]
pub struct Bridge {
    /// The bridge template's name (`m_templateName`).
    pub template: Vec<u8>,
    pub info: BridgeInfo,
    /// `m_bounds`: the corners' lowest and highest x and y.
    pub bounds: [[f32; 2]; 2],
    /// `bridgeObjectID`: the object standing for the bridge in the damage
    /// system, if made.
    pub object: Option<crate::object::ObjectId>,
    /// `curDamageState`.
    pub cur_damage_state: u8,
    /// `damageStateChanged`: the last look at it saw it become, or stop
    /// being, rubble.
    pub damage_state_changed: bool,
    /// The pathfinding layer `Pathfinder::addBridge` gave it.
    pub layer: u8,
}

impl Bridge {
    /// The constructor's bounds of a bridge's corners.
    pub fn new(template: Vec<u8>, info: BridgeInfo) -> Self {
        let mut bounds = [[info.from_left[0], info.from_left[1]]; 2];
        for corner in [info.from_right, info.to_left, info.to_right] {
            for i in 0..2 {
                if bounds[0][i] > corner[i] {
                    bounds[0][i] = corner[i];
                }
                if bounds[1][i] < corner[i] {
                    bounds[1][i] = corner[i];
                }
            }
        }
        Self {
            template,
            info,
            bounds,
            object: None,
            cur_damage_state: crate::body::BODY_PRISTINE,
            damage_state_changed: false,
            layer: crate::object::LAYER_GROUND,
        }
    }
}

impl Bridge {
    /// `isPointOnBridge`: within the bounds, and in either triangle of
    /// the corners (from left, from right, to left; from right, to left,
    /// to right) in the 2D.
    pub fn is_point_on_bridge(&self, x: f32, y: f32) -> bool {
        let [lo, hi] = self.bounds;
        if x < lo[0] || x > hi[0] || y < lo[1] || y > hi[1] {
            return false;
        }
        let i = &self.info;
        let p = [x, y];
        point_in_triangle_2d(i.from_left, i.from_right, i.to_left, p)
            || point_in_triangle_2d(i.from_right, i.to_left, i.to_right, p)
    }

    /// The from end's direction, from left to right, normalized
    /// (`Coord3D::normalize`) and scaled, in the 2D.
    fn end_vector(&self, scale: f32) -> [f32; 2] {
        let i = &self.info;
        let v = normalize([
            i.from_right[0] - i.from_left[0],
            i.from_right[1] - i.from_left[1],
            i.from_right[2] - i.from_left[2],
        ]);
        [v[0] * scale, v[1] * scale]
    }

    /// `isCellOnEnd`: the cell crosses a bridge end's line, the corners
    /// pulled in by a cell along it.
    pub fn is_cell_on_end(&self, cell: [[f32; 2]; 2]) -> bool {
        let e = self.end_vector(10.0);
        let i = &self.info;
        let from_left = [i.from_left[0] + e[0], i.from_left[1] + e[1]];
        let from_right = [i.from_right[0] - e[0], i.from_right[1] - e[1]];
        let to_left = [i.to_left[0] + e[0], i.to_left[1] + e[1]];
        let to_right = [i.to_right[0] - e[0], i.to_right[1] - e[1]];
        line_in_region(from_left, from_right, cell) || line_in_region(to_left, to_right, cell)
    }

    /// `isCellOnSide`: the cell crosses a side's line, the corners pushed
    /// out by 0.51 of a cell across the bridge, or by twice that.
    pub fn is_cell_on_side(&self, cell: [[f32; 2]; 2]) -> bool {
        let e = self.end_vector(10.0 * 0.51);
        let i = &self.info;
        let mut from_left = [i.from_left[0] - e[0], i.from_left[1] - e[1]];
        let mut from_right = [i.from_right[0] + e[0], i.from_right[1] + e[1]];
        let mut to_left = [i.to_left[0] - e[0], i.to_left[1] - e[1]];
        let mut to_right = [i.to_right[0] + e[0], i.to_right[1] + e[1]];
        if line_in_region(from_left, to_left, cell) || line_in_region(from_right, to_right, cell) {
            return true;
        }
        for k in 0..2 {
            from_left[k] -= e[k];
            from_right[k] += e[k];
            to_left[k] -= e[k];
            to_right[k] += e[k];
        }
        line_in_region(from_left, to_left, cell) || line_in_region(from_right, to_right, cell)
    }

    /// `isCellEntryPoint`: the cell crosses an end's line, pushed half a
    /// cell off the bridge and pulled in by a cell along the end.
    pub fn is_cell_entry_point(&self, cell: [[f32; 2]; 2]) -> bool {
        let e = self.end_vector(10.0);
        let i = &self.info;
        let b = normalize([
            i.to[0] - i.from[0],
            i.to[1] - i.from[1],
            i.to[2] - i.from[2],
        ]);
        let b = [b[0] * 5.0, b[1] * 5.0];
        let from_left = [i.from_left[0] - b[0] + e[0], i.from_left[1] - b[1] + e[1]];
        let from_right = [i.from_right[0] - b[0] - e[0], i.from_right[1] - b[1] - e[1]];
        let to_left = [i.to_left[0] + b[0] + e[0], i.to_left[1] + b[1] + e[1]];
        let to_right = [i.to_right[0] + b[0] - e[0], i.to_right[1] + b[1] - e[1]];
        line_in_region(from_left, from_right, cell) || line_in_region(to_left, to_right, cell)
    }

    /// `getBridgeHeight`: where a vertical line from 0 to 1000 meets the
    /// plane of the from left, from right and to left corners
    /// (`PlaneClass`, its normal normalized with `WWMath::Inv_Sqrt`). A
    /// vertical bridge, whose plane the line never meets, leaves the
    /// original's intersection fraction uninitialized; that is an explicit
    /// stop here rather than an invented height.
    pub fn bridge_height(&self, x: f32, y: f32) -> io::Result<f32> {
        Ok(self.bridge_height_and_normal(x, y)?.0)
    }

    /// [`Self::bridge_height`], with the normal of the bridge's plane.
    pub fn bridge_height_and_normal(&self, x: f32, y: f32) -> io::Result<(f32, [f32; 3])> {
        let i = &self.info;
        let (p1, p2, p3) = (i.from_left, i.from_right, i.to_left);
        let a = [p2[0] - p1[0], p2[1] - p1[1], p2[2] - p1[2]];
        let b = [p3[0] - p1[0], p3[1] - p1[1], p3[2] - p1[2]];
        let mut n = [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ];
        let d;
        if n != [0.0; 3] {
            let len2 = n[0] * n[0] + n[1] * n[1] + n[2] * n[2];
            if len2 != 0.0 {
                let oolen = inv_sqrt(len2);
                n = n.map(|c| c * oolen);
            }
            // The retail build's inlined `Vector3::Dot_Product` keeps
            // `Y*b.Y + Z*b.Z` together on the x87 stack and adds `X*b.X`
            // last; under `_PC_24` that association is visible in the
            // height. The left-associated form is two ulps high at Kana
            // frame 2900, object 332.
            d = n[0] * p1[0] + (n[1] * p1[1] + n[2] * p1[2]);
        } else {
            n = [0.0, 0.0, 1.0];
            d = 0.0;
        }
        const FACTOR: f32 = 1000.0;
        let den = n[0] * 0.0 + n[1] * 0.0 + n[2] * FACTOR;
        // `PlaneClass::Compute_Intersection` returns false before setting `t`
        // when the line is parallel to the plane, and `getBridgeHeight` reads
        // the uninitialized fraction anyway. Retail's value is undefined, so
        // the port stops instead of inventing one. Real bridge corners, which
        // offset the ends along a horizontal normal, never make the plane
        // vertical, so stock maps do not take this branch.
        if den == 0.0 {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "a vertical bridge plane leaves the retail intersection fraction uninitialized",
            ));
        }
        let num = -((n[0] * x + n[1] * y + n[2] * 0.0) - d);
        Ok((num / den * FACTOR, n))
    }
}

/// `TerrainLogic::getBridgeAttackPoints`: the two points a bridge is
/// attacked at, a half width in from its ends along its axis. A bridge
/// object the terrain does not know is attacked at its own position. The
/// original walks its bridge list's front, which is this list's end.
pub fn get_bridge_attack_points(
    bridges: &[Bridge],
    object_id: crate::object::ObjectId,
    position: [f32; 3],
) -> [[f32; 3]; 2] {
    for bridge in bridges.iter().rev() {
        if bridge.object != Some(object_id) {
            continue;
        }
        let info = &bridge.info;
        let delta = normalize([
            info.to[0] - info.from[0],
            info.to[1] - info.from[1],
            info.to[2] - info.from[2],
        ]);
        let width = [
            info.from_right[0] - info.from_left[0],
            info.from_right[1] - info.from_left[1],
            info.from_right[2] - info.from_left[2],
        ];
        let len = (width[0] * width[0] + width[1] * width[1] + width[2] * width[2]).sqrt() / 2.0;
        return [
            [
                info.from[0] + delta[0] * len,
                info.from[1] + delta[1] * len,
                info.from[2] + delta[2] * len,
            ],
            [
                info.to[0] - delta[0] * len,
                info.to[1] - delta[1] * len,
                info.to[2] - delta[2] * len,
            ],
        ];
    }
    [position, position]
}

/// `Coord3D::normalize`: each part over the length, unless it is 0.
pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    if len != 0.0 {
        v.map(|c| c / len)
    } else {
        v
    }
}

/// `Vector2::Perp_Dot_Product`.
fn perp_dot(a: [f32; 2], b: [f32; 2]) -> f32 {
    a[0] * -b[1] + a[1] * b[0]
}

/// `Point_In_Triangle_2D` on the x and y axes: the point is on the same
/// side of each edge as the third corner (or on it). A degenerate
/// triangle is its longest side (as the original measures them, the
/// third side taking the second's length), or its single point.
fn point_in_triangle_2d(p0: [f32; 3], p1: [f32; 3], p2: [f32; 3], t: [f32; 2]) -> bool {
    let p0p1 = [p1[0] - p0[0], p1[1] - p0[1]];
    let p1p2 = [p2[0] - p1[0], p2[1] - p1[1]];
    let p2p0 = [p0[0] - p2[0], p0[1] - p2[1]];
    let p0p2 = [p2[0] - p0[0], p2[1] - p0[1]];
    let p0p1p2 = perp_dot(p0p1, p0p2);
    if p0p1p2 != 0.0 {
        let side = if p0p1p2 > 0.0 { 1.0 } else { -1.0 };
        let sides = [(p0p1, p0), (p1p2, p1), (p2p0, p2)];
        return sides.iter().all(|&(edge, from)| {
            let factor = perp_dot(edge, [t[0] - from[0], t[1] - from[1]]);
            #[allow(clippy::neg_cmp_op_on_partial_ord)]
            let inside = !(factor * side < 0.0);
            inside
        });
    }
    let len2 = |v: [f32; 2]| v[0] * v[0] + v[1] * v[1];
    let (d01, d12) = (len2(p0p1), len2(p1p2));
    let d20 = d12;
    let (end, start, max) = if d01 > d12 {
        if d01 > d20 {
            (p0p1, p0, d01)
        } else {
            (p2p0, p2, d20)
        }
    } else if d12 > d20 {
        (p1p2, p1, d12)
    } else {
        (p2p0, p2, d20)
    };
    let st = [t[0] - start[0], t[1] - start[1]];
    if max != 0.0 {
        if perp_dot(end, st) != 0.0 {
            return false;
        }
        let et = [st[0] - end[0], st[1] - end[1]];
        len2(st) <= max && len2(et) <= max
    } else {
        len2(st) == 0.0
    }
}

/// `LineInRegion`: whether the segment, clipped (Cohen-Sutherland, as
/// the original steps it) to the region, lies within it.
pub(crate) fn line_in_region(p1: [f32; 2], p2: [f32; 2], region: [[f32; 2]; 2]) -> bool {
    const LEFT: u8 = 1;
    const RIGHT: u8 = 2;
    const BOTTOM: u8 = 4;
    const TOP: u8 = 8;
    let [[left, top], [right, bottom]] = region;
    let [mut x1, mut y1] = p1;
    let [mut x2, mut y2] = p2;
    let code = |x: f32, y: f32| {
        let mut c = if x < left {
            LEFT
        } else if x > right {
            RIGHT
        } else {
            0
        };
        if y < top {
            c |= TOP;
        } else if y > bottom {
            c |= BOTTOM;
        }
        c
    };
    let (code1, code2) = (code(x1, y1), code(x2, y2));
    if code1 | code2 == 0 {
        return true;
    }
    if code1 & code2 != 0 {
        return false;
    }
    if code1 != 0 {
        if code1 & (TOP | BOTTOM) != 0 {
            let edge = if code1 & TOP != 0 { top } else { bottom };
            let diff = y2 - y1;
            if diff == 0.0 {
                return false;
            }
            x1 += (x2 - x1) * (edge - y1) / diff;
            y1 = edge;
        }
        if x1 > right || x1 < left {
            let edge = if x1 > right { right } else { left };
            let diff = x2 - x1;
            if diff == 0.0 {
                return false;
            }
            y1 += (y2 - y1) * (edge - x1) / diff;
            x1 = edge;
        }
    }
    if code2 != 0 {
        if code2 & (TOP | BOTTOM) != 0 {
            let edge = if code2 & TOP != 0 { top } else { bottom };
            let diff = y2 - y1;
            if diff == 0.0 {
                return false;
            }
            x2 += (x2 - x1) * (edge - y2) / diff;
            y2 = edge;
        }
        if x2 > right || x2 < left {
            let edge = if x2 > right { right } else { left };
            let diff = x2 - x1;
            if diff == 0.0 {
                return false;
            }
            y2 += (y2 - y1) * (edge - x2) / diff;
            x2 = edge;
        }
    }
    x1 >= left
        && x1 <= right
        && y1 >= top
        && y1 <= bottom
        && x2 >= left
        && x2 <= right
        && y2 >= top
        && y2 <= bottom
}

/// `MAX_BRIDGES`, the bridge buffer's size.
const MAX_BRIDGES: usize = 200;

/// `BRIDGE_FLOAT_AMT`, how far a bridge's ends float above the ground.
const BRIDGE_FLOAT_AMT: f32 = 0.25;

/// The raw heights `setRawMapHeight` has lowered, by the height map's own
/// cell: the ordered map the snapshot writes, and a derived per-cell copy of
/// the in-map entries (`-1` where nothing is lowered) so a height lookup
/// needs no tree search. Cells off the map stay in the map alone, so a
/// lookup there reads exactly what it read before.
#[derive(Debug, Clone, Default)]
pub struct LoweredHeights {
    map: BTreeMap<(i32, i32), u8>,
    width: i32,
    height: i32,
    len: usize,
    dense: Vec<i16>,
}

impl LoweredHeights {
    fn new(height_map: &WorldHeightMap) -> Self {
        Self {
            map: BTreeMap::new(),
            width: height_map.width,
            height: height_map.height,
            len: height_map.data.len(),
            dense: Vec::new(),
        }
    }

    /// The `dense` slot of an in-map cell.
    fn slot(&self, x: i32, y: i32) -> Option<usize> {
        if x < 0 || y < 0 || x >= self.width || y >= self.height {
            return None;
        }
        let ndx = (y * self.width + x) as usize;
        (ndx < self.len).then_some(ndx)
    }

    pub fn get(&self, cell: &(i32, i32)) -> Option<&u8> {
        self.map.get(cell)
    }

    pub fn insert(&mut self, cell: (i32, i32), height: u8) -> Option<u8> {
        if let Some(ndx) = self.slot(cell.0, cell.1) {
            if self.dense.is_empty() {
                self.dense = vec![-1; self.len];
            }
            self.dense[ndx] = i16::from(height);
        }
        self.map.insert(cell, height)
    }

    pub fn is_empty(&self) -> bool {
        self.map.is_empty()
    }

    pub fn len(&self) -> usize {
        self.map.len()
    }

    pub fn iter(&self) -> std::collections::btree_map::Iter<'_, (i32, i32), u8> {
        self.map.iter()
    }

    /// Replaces every entry, as a snapshot load does.
    fn replace_all(&mut self, entries: impl IntoIterator<Item = ((i32, i32), u8)>) {
        self.map.clear();
        self.dense.clear();
        for (cell, height) in entries {
            self.insert(cell, height);
        }
    }

    /// The cell's lowered height, else the height map's.
    pub fn height(&self, height_map: &WorldHeightMap, x: i32, y: i32) -> u8 {
        if self.map.is_empty() {
            return height_map.get_height(x, y);
        }
        match self.slot(x, y) {
            Some(ndx) => match self.dense[ndx] {
                -1 => height_map.get_height(x, y),
                lowered => lowered as u8,
            },
            None => self
                .map
                .get(&(x, y))
                .copied()
                .unwrap_or_else(|| height_map.get_height(x, y)),
        }
    }
}

impl<'a> Terrain<'a> {
    pub fn new(
        height_map: &'a WorldHeightMap,
        polygon_triggers: &'a [PolygonTrigger],
        water_grid_enabled: bool,
    ) -> Self {
        Self {
            height_map,
            polygon_triggers,
            water_grid_enabled,
            water_grid: None,
            roads: None,
            bridges: Vec::new(),
            waypoints: &[],
            terrain_types: None,
            lowered: RefCell::new(LoweredHeights::new(height_map)),
            water_levels: RefCell::new(BTreeMap::new()),
            water_grid_height: Cell::new(None),
            grid_water: RefCell::new(None),
            water_gravity: -1.0,
            dynamic_water: RefCell::new(Vec::new()),
        }
    }

    /// `TerrainLogic::enableWaterGrid`, on: the first group of vertex
    /// water settings naming the map, with its path or only what follows
    /// its last backslash, sets the client's grid (`setWaterTransform`,
    /// `setWaterGridResolution`). With none, there is no grid.
    pub fn enable_water_grid(&mut self, global: &GlobalData, map_name: &[u8]) {
        if !self.water_grid_enabled {
            return;
        }
        let stripped = |name: &'_ [u8]| -> Vec<u8> {
            let at = name.iter().rposition(|&c| c == b'\\').unwrap_or(0);
            name[at..].to_ascii_lowercase()
        };
        let Some(water) = global.vertex_water.iter().find(|water| {
            map_name.eq_ignore_ascii_case(&water.available_maps)
                || stripped(map_name) == stripped(&water.available_maps)
        }) else {
            return;
        };
        let (s, c) = oxide_hour_core::fast_math::x87_sin_cos(water.angle);
        self.water_grid = Some(WaterGrid {
            origin: [water.x_position, water.y_position],
            direction_x: [c, s],
            direction_y: [-s, c],
            cells: [water.x_grid_cells as f32, water.y_grid_cells as f32],
            cell_size: water.grid_size,
            height: water.z_position,
            attenuation_range: water.attenuation_range,
        });
        self.grid_water = RefCell::new(None);
        self.water_gravity = global.gravity;
    }

    /// `W3DBridgeBuffer::loadBridges` for a new game: each map object
    /// with the first bridge point flag and the next, if it has the
    /// second (a first point that is last ends the search), floated
    /// above the ground, make a bridge (`addBridge`) if the bridge's
    /// template and its model load (`W3DBridge::load`), up to
    /// `MAX_BRIDGES`. The corners lie off the ends along the left
    /// normal, by the model's lowest and highest y at the template's
    /// scale (`getBridgeInfo`).
    pub fn load_bridges(
        &mut self,
        map_objects: &[MapObject],
        roads: &'a TerrainRoads,
        art: &mut ArtLibrary,
    ) -> io::Result<()> {
        self.roads = Some(roads);
        self.bridges.clear();
        let mut i = 0;
        while i < map_objects.len() {
            let first = &map_objects[i];
            if first.flags & FLAG_BRIDGE_POINT1 == 0 {
                i += 1;
                continue;
            }
            let Some(second) = map_objects.get(i + 1) else {
                break;
            };
            if second.flags & FLAG_BRIDGE_POINT2 == 0 {
                i += 1;
                continue;
            }
            let end = |o: &MapObject| {
                let [x, y, _] = o.location;
                [x, y, self.ground_height(x, y) + BRIDGE_FLOAT_AMT]
            };
            let (from, to) = (end(first), end(second));
            if self.bridges.len() < MAX_BRIDGES {
                if let Some(info) = bridge_info(&first.name, from, to, roads, art)? {
                    self.bridges.push(TerrainBridge {
                        map_object: i,
                        info,
                    });
                }
            }
            i += 2;
        }
        Ok(())
    }

    /// `getGroundHeight`.
    pub fn ground_height(&self, x: f32, y: f32) -> f32 {
        let lowered = self.lowered.borrow();
        if lowered.is_empty() {
            return terrain_logic::ground_height(Some(self.height_map), x, y);
        }
        terrain_logic::ground_height_sampled(self.height_map, x, y, |x, y| {
            lowered.height(self.height_map, x, y)
        })
    }

    /// `getGroundNormal`: the sampled map, including the lowered overlay
    /// that `flattenTerrain` and craters write.
    pub(crate) fn ground_normal(&self, x: f32, y: f32) -> [f32; 3] {
        let lowered = self.lowered.borrow();
        if lowered.is_empty() {
            return terrain_logic::ground_normal(Some(self.height_map), x, y);
        }
        terrain_logic::ground_normal_sampled(self.height_map, x, y, |x, y| {
            lowered.height(self.height_map, x, y)
        })
    }

    /// `BaseHeightMapRenderObjClass::isClearLineOfSight`, by a Bresenham
    /// walk over the height map's cells: the line must stay above the
    /// highest corner of each, give or take a little slop. Off the map,
    /// or above the highest height there can be and still rising, it is
    /// clear.
    pub fn is_clear_line_of_sight(&self, pos: [f32; 3], other: [f32; 3]) -> bool {
        const LOS_FUDGE: f32 = 0.5;
        let map = self.height_map;
        let cell = |v: f32| {
            fast_float2long_round(fast_float_floor(v * INV_MAP_XY_FACTOR)) + map.border_size
        };
        let (start_x, start_y, end_x, end_y) =
            (cell(pos[0]), cell(pos[1]), cell(other[0]), cell(other[1]));
        let (delta_x, delta_y) = ((end_x - start_x).abs(), (end_y - start_y).abs());
        let step = |end: i32, start: i32| if end >= start { 1 } else { -1 };
        let (mut xinc1, mut xinc2) = (step(end_x, start_x), step(end_x, start_x));
        let (mut yinc1, mut yinc2) = (step(end_y, start_y), step(end_y, start_y));
        let (den, mut num, numadd, numpixels);
        if delta_x >= delta_y {
            xinc1 = 0;
            yinc2 = 0;
            den = delta_x;
            num = delta_x / 2;
            numadd = delta_y;
            numpixels = delta_x;
        } else {
            xinc2 = 0;
            yinc1 = 0;
            den = delta_y;
            num = delta_y / 2;
            numadd = delta_x;
            numpixels = delta_y;
        }
        let ns_inv = 1.0 / numpixels as f32;
        let mut z = pos[2];
        let zinc = (other[2] - z) * ns_inv;
        let max_height = 255.0 * MAP_HEIGHT_SCALE;
        let lowered = self.lowered.borrow();
        let height = |x: i32, y: i32| lowered.height(map, x, y);
        let (mut x, mut y) = (start_x, start_y);
        for _ in 0..numpixels {
            if x < 0 || y < 0 || x >= map.width - 1 || y >= map.height - 1 {
                break;
            }
            let high = height(x, y)
                .max(height(x + 1, y))
                .max(height(x, y + 1))
                .max(height(x + 1, y + 1));
            if f32::from(high) * MAP_HEIGHT_SCALE > z + LOS_FUDGE {
                return false;
            }
            if z >= max_height && zinc > 0.0 {
                break;
            }
            z += zinc;
            num += numadd;
            if num >= den {
                num -= den;
                x += xinc1;
                y += yinc1;
            }
            x += xinc2;
            y += yinc2;
        }
        true
    }

    /// `W3DTerrainVisual::getRawMapHeight`: the logic height map's cell,
    /// with the map's border offset, including a height an earlier
    /// `setRawMapHeight` lowered.
    fn raw_map_height(&self, x: i32, y: i32) -> i32 {
        let cell = (
            x + self.height_map.border_size,
            y + self.height_map.border_size,
        );
        i32::from(
            self.lowered
                .borrow()
                .height(self.height_map, cell.0, cell.1),
        )
    }

    /// `W3DTerrainVisual::setRawMapHeight`: a cell of the map's own grid
    /// only ever lowers.
    fn set_raw_map_height(&self, x: i32, y: i32, height: i32) {
        let cell = (
            x + self.height_map.border_size,
            y + self.height_map.border_size,
        );
        let mut lowered = self.lowered.borrow_mut();
        let current = lowered.height(self.height_map, cell.0, cell.1);
        if i32::from(current) > height {
            lowered.insert(cell, height as u8);
        }
    }

    /// `TerrainLogic::createCraterInTerrain`: dig a circular gorge under
    /// an object. A small or non-positive one is left alone. As in the
    /// original, the rows are searched from 0 rather than the low bound it
    /// computes, the target height truncates the real difference, and
    /// `set_raw_map_height` only lowers the ground.
    pub(crate) fn create_crater_in_terrain(&self, geometry: &GeometryInfo, pos: [f32; 3]) {
        if geometry.is_small {
            return;
        }
        let radius = geometry.major_radius;
        if radius <= 0.0 {
            return;
        }
        let floor = |v: f32| fast_float2long_round(fast_float_floor(v));
        let min_x = floor((pos[0] - radius) * INV_MAP_XY_FACTOR);
        let max_x = floor((pos[0] + radius) * INV_MAP_XY_FACTOR);
        let max_y = floor((pos[1] + radius) * INV_MAP_XY_FACTOR);
        for i in min_x..=max_x {
            for j in 0..=max_y {
                let delta_x = i as f32 * MAP_XY_FACTOR - pos[0];
                let delta_y = j as f32 * MAP_XY_FACTOR - pos[1];
                let distance = (delta_x * delta_x + delta_y * delta_y).sqrt();
                if distance >= radius {
                    continue;
                }
                let displacement = radius * (1.0 - distance / radius);
                // C++ converts the real difference to an Int toward zero,
                // then MAX keeps at least the map's lowest height.
                let target = ((self.raw_map_height(i, j) as f32 - displacement) as i32).max(1);
                self.set_raw_map_height(i, j, target);
            }
        }
    }

    /// `WorldHeightMap::getTerrainNameAt`: the texture class of the tile
    /// under the point, clamped to the map.
    fn terrain_name_at(&self, x: f32, y: f32) -> Option<&[u8]> {
        let map = self.height_map;
        let index = |v: f32, size: i32| {
            (fast_float2long_round(fast_float_floor(v * INV_MAP_XY_FACTOR)) + map.border_size)
                .max(0)
                .min(size - 1)
        };
        let ndx = index(y, map.height) * map.width + index(x, map.width);
        // We pack 4 grids into a tile.
        let tile = i32::from(*map.tile_ndxes.get(ndx as usize)?) >> 2;
        map.texture_classes
            .iter()
            .find(|class| tile >= class.first_tile && tile < class.first_tile + class.num_tiles)
            .map(|class| class.name.as_slice())
    }

    /// `getTerrainTile` and `getRestrictConstruction`.
    pub(crate) fn restricts_construction(&self, x: f32, y: f32) -> bool {
        self.terrain_types
            .zip(self.terrain_name_at(x, y))
            .and_then(|(types, name)| types.find(name))
            .is_some_and(|tile| tile.restrict_construction)
    }

    /// `TerrainLogic::flattenTerrain`: the map cells under a large object
    /// level down to their average height (for a box, no higher than at
    /// its origin), with their neighbors. As in the original, the search
    /// runs from row 0, and the averaged cells are only those in the
    /// shape. The cells' pathfinding is not changed.
    pub(crate) fn flatten_terrain(
        &self,
        geometry: &GeometryInfo,
        pos: [f32; 3],
        angle: f32,
    ) -> io::Result<()> {
        if geometry.is_small {
            return Ok(());
        }
        let floor = |v: f32| fast_float2long_round(fast_float_floor(v));
        let is_box = GEOMETRY_NAMES[geometry.geometry_type] == "BOX";
        let (min, max, inside): ([f32; 2], [f32; 2], InShape) = if is_box {
            let (hx, hy) = (geometry.major_radius, geometry.minor_radius);
            // `flattenTerrain` stores the cosine but multiplies the sine on
            // the x87 stack, and sums two corners in its own order
            // (`0x4ec36e`-`0x4ec40f`).
            let c = oxide_hour_core::fast_math::x87_cos(angle);
            let (s, _) = oxide_hour_core::fast_math::x87_sin_cos_ext(angle);
            let (hx_c, hy_c) = (hx * c, hy * c);
            let hy_s = oxide_hour_core::fast_math::x87_mul_ext(hy, s);
            let hx_s = oxide_hour_core::fast_math::x87_mul_ext(hx, s);
            let corners = [
                [pos[0] - hx_c - hy_s, pos[1] + hy_c - hx_s, 0.0],
                [pos[0] + hx_c - hy_s, (hx_s + hy_c) + pos[1], 0.0],
                [(hy_s + pos[0]) + hx_c, pos[1] - hy_c + hx_s, 0.0],
                [pos[0] - hx_c + hy_s, pos[1] - hy_c - hx_s, 0.0],
            ];
            let [top_left, top_right, bottom_right, bottom_left] = corners;
            let bound = |pick: fn(f32, f32) -> f32, axis: usize| {
                pick(
                    pick(pick(top_left[axis], top_right[axis]), bottom_right[axis]),
                    bottom_left[axis],
                )
            };
            (
                [bound(f32::min, 0), bound(f32::min, 1)],
                [bound(f32::max, 0), bound(f32::max, 1)],
                Box::new(move |x, y| {
                    point_in_triangle_2d(top_left, top_right, bottom_left, [x, y])
                        || point_in_triangle_2d(top_right, bottom_right, bottom_left, [x, y])
                }),
            )
        } else {
            let radius = geometry.major_radius;
            let (px, py) = (pos[0], pos[1]);
            (
                [px - radius, py - radius],
                [px + radius, py + radius],
                Box::new(move |x, y| {
                    let (dx, dy) = (x - px, y - py);
                    dx * dx + dy * dy < radius * radius
                }),
            )
        };
        let (i_min, i_max) = (
            [
                floor(min[0] * INV_MAP_XY_FACTOR),
                floor(min[1] * INV_MAP_XY_FACTOR),
            ],
            [
                floor(max[0] * INV_MAP_XY_FACTOR),
                floor(max[1] * INV_MAP_XY_FACTOR),
            ],
        );
        let cells = || {
            (i_min[0]..=i_max[0])
                .flat_map(|i| (0..=i_max[1]).map(move |j| (i, j)))
                .filter(|&(i, j)| inside(i as f32 * MAP_XY_FACTOR, j as f32 * MAP_XY_FACTOR))
        };
        let mut total = 0.0f32;
        let mut samples = 0;
        for (i, j) in cells() {
            total += self.ground_height(i as f32 * MAP_XY_FACTOR, j as f32 * MAP_XY_FACTOR);
            samples += 1;
        }
        if samples == 0 {
            return Ok(());
        }
        let average = total / samples as f32;
        let mut raw = floor(0.5 + average * INV_MAP_HEIGHT_SCALE);
        if is_box {
            // Compare to the height at the building's origin, because
            // setRawMapHeight will only lower, not raise.
            raw = raw.min(floor(
                self.ground_height(pos[0], pos[1]) * INV_MAP_HEIGHT_SCALE,
            ));
        }
        let cells: Vec<_> = cells().collect();
        for (i, j) in cells {
            for (dx, dy) in [
                (0, 0),
                (-1, 0),
                (1, 0),
                (0, -1),
                (0, 1),
                (-1, -1),
                (1, 1),
                (1, -1),
                (-1, 1),
            ] {
                self.set_raw_map_height(i + dx, j + dy, raw);
            }
        }
        Ok(())
    }

    /// `isUnderwater`: the highest water area holding the point (rounded
    /// to whole units), whose first point's z is the water's, is above the
    /// ground there. A water area below 0 never counts, and the water grid
    /// counts as one.
    pub fn is_underwater(&self, x: f32, y: f32) -> io::Result<bool> {
        Ok(self
            .water_height(x, y)?
            .is_some_and(|z| self.ground_height(x, y) < z))
    }

    /// `Locomotor::getSurfaceHtAtPt`: the water's height where the point
    /// is underwater, the ground's elsewhere.
    pub fn surface_height(&self, x: f32, y: f32) -> io::Result<f32> {
        let ground = self.ground_height(x, y);
        Ok(match self.water_height(x, y)? {
            Some(z) if ground < z => z,
            _ => ground,
        })
    }

    /// The height of the water area `getWaterHandle` finds for the point,
    /// if any (`isUnderwater`'s `waterZ`).
    pub fn water_height(&self, x: f32, y: f32) -> io::Result<Option<f32>> {
        let point = [x + 0.5, y + 0.5].map(|v| fast_float2long_round(fast_float_floor(v)));
        let mut water_z = None;
        for (index, trigger) in self.polygon_triggers.iter().enumerate() {
            if !trigger.is_water_area || !trigger.point_in_trigger(point) {
                continue;
            }
            let z = self.water_area_height(index);
            if z >= water_z.unwrap_or(0.0) {
                water_z = Some(z);
            }
        }
        if let Some(mesh_z) = self.grid_water_height(x, y) {
            if mesh_z >= water_z.unwrap_or(0.0) {
                water_z = Some(mesh_z);
            }
        }
        Ok(water_z)
    }

    /// The height of a water area's polygon trigger: the height
    /// `setWaterHeight` gave it, else its first point's z.
    fn water_area_height(&self, index: usize) -> f32 {
        self.water_levels
            .borrow()
            .get(&index)
            .copied()
            .unwrap_or_else(|| self.polygon_triggers[index].points[0][2] as f32)
    }

    /// The grid water's height, `getWaterTransform`'s z translation.
    fn grid_height(&self) -> f32 {
        self.water_grid_height
            .get()
            .unwrap_or_else(|| self.water_grid.map_or(0.0, |grid| grid.height))
    }

    /// `W3DTerrainVisual::getWaterGridHeight`: the deformed vertex at the
    /// point (`REAL_TO_INT` truncates its grid coordinates), if it lies
    /// on the grid's surface.
    fn grid_water_height(&self, x: f32, y: f32) -> Option<f32> {
        let grid = self.water_grid?;
        let [grid_x, grid_y] = grid.grid_space(x, y)?;
        let base = self.grid_height();
        let water = self.grid_water.borrow();
        match water.as_ref() {
            Some(water) => Some(base + water.height[water.at(grid_x as i32, grid_y as i32)]),
            None => Some(base),
        }
    }

    /// `WaterRenderObjClass::addVelocity`: each vertex within
    /// `m_gridChangeMaxRange` of the point takes the preferred height and
    /// gains the velocity; the grid is then in motion.
    pub(crate) fn add_water_velocity(
        &self,
        x: f32,
        y: f32,
        z_velocity: f32,
        preferred_height: f32,
    ) {
        let Some(grid) = self.water_grid else {
            return;
        };
        let Some([grid_x, grid_y]) = grid.grid_space(x, y) else {
            return;
        };
        let cells = [grid.cells[0] as usize, grid.cells[1] as usize];
        let range = grid.attenuation_range / grid.cell_size;
        let mut water = self.grid_water.borrow_mut();
        if water.as_ref().is_none_or(|water| water.cells != cells) {
            *water = Some(GridWater::new(cells));
        }
        let water = water.as_mut().expect("the grid water was just set");
        let min_x = (grid_x - range).floor().max(0.0) as i32;
        let max_x = (grid_x + range).ceil().min(grid.cells[0]) as i32;
        let min_y = (grid_y - range).floor().max(0.0) as i32;
        let max_y = (grid_y + range).ceil().min(grid.cells[1]) as i32;
        for y in min_y..=max_y {
            for x in min_x..=max_x {
                let at = water.at(x, y);
                water.preferred[at] = preferred_height;
                water.velocity[at] += z_velocity;
                water.motion[at] = true;
            }
        }
        water.in_motion = true;
    }

    /// `WaterRenderObjClass::update`'s vertex animation, one logic frame:
    /// damp the velocity, push it toward the preferred height by three
    /// times gravity, move the height, and rest the vertex once both are
    /// within one.
    fn update_grid_water(&self) {
        let mut water = self.grid_water.borrow_mut();
        let Some(water) = water.as_mut() else {
            return;
        };
        if !water.in_motion {
            return;
        }
        const WATER_DAMPENING: f32 = 0.93;
        const PREFERRED_HEIGHT_FUDGE: f32 = 1.0;
        const AT_REST_VELOCITY_FUDGE: f32 = 1.0;
        water.in_motion = false;
        for i in 0..water.height.len() {
            if !water.motion[i] {
                continue;
            }
            water.velocity[i] *= WATER_DAMPENING;
            if water.height[i] < water.preferred[i] {
                water.velocity[i] -= self.water_gravity * 3.0;
            } else {
                water.velocity[i] += self.water_gravity * 3.0;
            }
            water.height[i] += water.velocity[i];
            if (water.height[i] - water.preferred[i]).abs() < PREFERRED_HEIGHT_FUDGE
                && water.velocity[i].abs() < AT_REST_VELOCITY_FUDGE
            {
                water.motion[i] = false;
                water.height[i] = water.preferred[i];
                water.velocity[i] = 0.0;
            } else {
                water.in_motion = true;
            }
        }
    }

    /// `getWaterHandleByName`: the grid by its name, else the named water
    /// area's trigger.
    pub(crate) fn water_handle_by_name(&self, name: &[u8]) -> Option<WaterHandle> {
        if name == WATER_GRID {
            return Some(WaterHandle::Grid);
        }
        self.polygon_triggers
            .iter()
            .position(|trigger| trigger.trigger_name == name && trigger.is_water_area)
            .map(WaterHandle::Area)
    }

    /// `getWaterHeight`: the water's height. The grid's height varies over
    /// its surface, so the query answers 0.0 for the grid handle (after a
    /// debug-only crash), as retail does.
    fn water_height_of(&self, water: WaterHandle) -> f32 {
        match water {
            WaterHandle::Area(index) => self.water_area_height(index),
            WaterHandle::Grid => 0.0,
        }
    }

    /// The setter part of `setWaterHeight`, without the pathfinder update
    /// or the damage. A polygon's points hold whole heights, so its new
    /// height truncates towards zero as the original's `ICoord3D` z does;
    /// the grid's transform keeps the real height. Returns the previous and
    /// the effective new height.
    fn set_water_height_state(&self, water: WaterHandle, height: f32) -> (f32, f32) {
        match water {
            WaterHandle::Area(index) => {
                let previous = self.water_area_height(index);
                let height = height as i32 as f32;
                self.water_levels.borrow_mut().insert(index, height);
                (previous, height)
            }
            WaterHandle::Grid => {
                // The grid's transform's z translation.
                let previous = self.grid_height();
                self.water_grid_height.set(Some(height));
                (previous, height)
            }
        }
    }

    /// `findAxisAlignedBoundingRect` of a water table, in the 2D.
    fn water_bounds(&self, water: WaterHandle) -> Option<[[f32; 2]; 2]> {
        match water {
            WaterHandle::Area(index) => {
                let points = &self.polygon_triggers[index].points;
                let mut bounds = [[points[0][0] as f32, points[0][1] as f32]; 2];
                for point in points {
                    for axis in 0..2 {
                        bounds[0][axis] = bounds[0][axis].min(point[axis] as f32);
                        bounds[1][axis] = bounds[1][axis].max(point[axis] as f32);
                    }
                }
                Some(bounds)
            }
            WaterHandle::Grid => {
                let grid = self.water_grid?;
                let mut bounds: Option<[[f32; 2]; 2]> = None;
                for (x, y) in [
                    (0.0, 0.0),
                    (grid.cells[0] * grid.cell_size, 0.0),
                    (
                        grid.cells[0] * grid.cell_size,
                        grid.cells[1] * grid.cell_size,
                    ),
                    (0.0, grid.cells[1] * grid.cell_size),
                ] {
                    let corner = [
                        grid.origin[0] + x * grid.direction_x[0] + y * grid.direction_y[0],
                        grid.origin[1] + x * grid.direction_x[1] + y * grid.direction_y[1],
                    ];
                    bounds = Some(match bounds {
                        None => [corner, corner],
                        Some(mut b) => {
                            for axis in 0..2 {
                                b[0][axis] = b[0][axis].min(corner[axis]);
                                b[1][axis] = b[1][axis].max(corner[axis]);
                            }
                            b
                        }
                    });
                }
                bounds
            }
        }
    }

    /// `changeWaterHeightOverTime`: queue a water table's change, replacing
    /// an earlier entry for the same table.
    pub(crate) fn change_water_height_over_time(
        &self,
        water: WaterHandle,
        final_height: f32,
        transition_time_in_seconds: f32,
        damage_amount: f32,
    ) {
        if self.dynamic_water.borrow().len() >= MAX_DYNAMIC_WATER {
            return;
        }
        let mut entries = self.dynamic_water.borrow_mut();
        let mut i = 0;
        while i < entries.len() {
            if entries[i].water == water {
                let last = entries.len() - 1;
                entries[i] = entries[last];
                entries.pop();
            } else {
                i += 1;
            }
        }
        let current_height = self.water_height_of(water);
        entries.push(DynamicWater {
            water,
            change_per_frame: (final_height - current_height)
                / (LOGICFRAMES_PER_SECOND * transition_time_in_seconds),
            target_height: final_height,
            damage_amount,
            current_height,
        });
    }
}

/// `TerrainLogic::setWaterHeight`, with the pathfinding remap and the
/// water damage. A rising table damages the objects that the new height
/// leaves underwater.
pub(crate) fn set_water_height(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    water: WaterHandle,
    height: f32,
    damage_amount: f32,
    force_pathfind_update: bool,
) -> io::Result<()> {
    let underwater = {
        let Some(terrain) = ctx.terrain else {
            return Ok(());
        };
        let (previous_height, height) = terrain.set_water_height_state(water, height);
        if force_pathfind_update || previous_height != height {
            crate::pathfind::force_map_recalculation(list, ctx);
        }
        if damage_amount > 0.0 && height > previous_height {
            let mut underwater = Vec::new();
            if let Some([lo, hi]) = terrain.water_bounds(water) {
                let center = [
                    lo[0] + (hi[0] - lo[0]) / 2.0,
                    lo[1] + (hi[1] - lo[1]) / 2.0,
                    0.0,
                ];
                let width = hi[0] - lo[0];
                let height = hi[1] - lo[1];
                let max_dist = (width * width + height * height).sqrt();
                for object in
                    crate::partition::objects_in_range_of_position(list, center, max_dist, |_| {
                        Ok(true)
                    })?
                {
                    let position = list.objects[object].position;
                    if terrain.is_underwater(position[0], position[1])? {
                        underwater.push(object);
                    }
                }
            }
            underwater
        } else {
            Vec::new()
        }
    };
    if underwater.is_empty() {
        return Ok(());
    }
    let damage = DamageInfo {
        damage_type: DAMAGE_TYPE_NAMES
            .iter()
            .position(|&name| name == "WATER")
            .expect("the water damage type"),
        death_type: DEATH_NAMES
            .iter()
            .position(|&name| name == "NORMAL")
            .expect("the normal death"),
        source: None,
        amount: damage_amount,
        kill: false,
        status_type: 0,
    };
    for object in underwater {
        attempt_damage(list, ctx, object, &damage)?;
    }
    Ok(())
}

/// `TerrainLogic::update`'s water tables, which the frame loop runs after
/// the script engine and before the object updates, as the original does.
/// The grid's vertex step runs once per `update_objects`; the client's
/// `WaterRenderObjClass::update` gates it on a changed logic frame, so the
/// two agree as long as `update_objects` runs once per frame.
pub(crate) fn update_water(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let count = {
        let Some(terrain) = ctx.terrain else {
            return Ok(());
        };
        terrain.update_grid_water();
        terrain.dynamic_water.borrow().len()
    };
    for i in (0..count).rev() {
        let (entry, final_transition) = {
            let terrain = ctx.terrain.expect("checked terrain");
            let mut entries = terrain.dynamic_water.borrow_mut();
            let Some(entry) = entries.get(i).copied() else {
                continue;
            };
            let final_transition = if entry.change_per_frame > 0.0 {
                entry.current_height + entry.change_per_frame >= entry.target_height
            } else {
                entry.current_height + entry.change_per_frame <= entry.target_height
            };
            if final_transition {
                entries.swap_remove(i);
                (entry, true)
            } else {
                let mut stepped = entry;
                stepped.current_height += entry.change_per_frame;
                entries[i] = stepped;
                (stepped, false)
            }
        };
        if final_transition {
            set_water_height(
                list,
                ctx,
                entry.water,
                entry.target_height,
                entry.damage_amount,
                true,
            )?;
        } else {
            // Damage is expensive, so the original only does it once a
            // second, never on every frame's step.
            let damage = if ctx.frame.is_multiple_of(LOGICFRAMES_PER_SECOND as u32) {
                entry.damage_amount
            } else {
                0.0
            };
            set_water_height(list, ctx, entry.water, entry.current_height, damage, false)?;
        }
    }
    Ok(())
}

impl<'a> Terrain<'a> {
    /// `isCliffCell`: the cliff flag of the cell holding the point, the
    /// cell clamped to the map's.
    pub fn is_cliff_cell(&self, x: f32, y: f32) -> bool {
        let map = self.height_map;
        let cell = |v: f32, extent: i32| {
            let i = ((v * INV_MAP_XY_FACTOR) as i32).wrapping_add(map.border_size);
            let i = i.max(0);
            if i >= extent - 1 {
                extent - 2
            } else {
                i
            }
        };
        map.get_cliff_state(cell(x, map.width), cell(y, map.height))
    }

    /// Whether a point is within `distance` (in the 2D) of the line
    /// between a bridge's ends.
    pub fn near_bridge(&self, x: f32, y: f32, distance: f32) -> bool {
        self.bridges.iter().any(|b| {
            let ([ax, ay, _], [bx, by, _]) = (b.info.from, b.info.to);
            let (dx, dy) = (bx - ax, by - ay);
            let len_sqr = dx * dx + dy * dy;
            let t = if len_sqr > 0.0 {
                (((x - ax) * dx + (y - ay) * dy) / len_sqr).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let (px, py) = (ax + t * dx - x, ay + t * dy - y);
            px * px + py * py < distance * distance
        })
    }
}

/// `W3DBridge::load` of a pristine bridge and `getBridgeInfo`: `None`
/// without the template or the model.
fn bridge_info(
    template: &[u8],
    from: [f32; 3],
    to: [f32; 3],
    roads: &TerrainRoads,
    art: &mut ArtLibrary,
) -> io::Result<Option<BridgeInfo>> {
    let Some(bridge) = roads.find_bridge(template) else {
        return Ok(None);
    };
    let Some([min_y, max_y]) = art.bridge_width(&bridge.bridge_model_name)? else {
        return Ok(None);
    };
    let scale = bridge.bridge_scale;
    // The left normal of the bridge's direction, normalized.
    let v = [to[0] - from[0], to[1] - from[1]];
    let mut normal = [-v[1], v[0], 0.0f32];
    let len2 = normal[0] * normal[0] + normal[1] * normal[1] + normal[2] * normal[2];
    if len2 != 0.0 {
        let oolen = inv_sqrt(len2);
        normal = normal.map(|n| n * oolen);
    }
    let off = |p: [f32; 3], y: f32| [0, 1, 2].map(|i| p[i] + normal[i] * y * scale);
    Ok(Some(BridgeInfo {
        from,
        to,
        bridge_width: (max_y - min_y) * scale,
        from_left: off(from, max_y),
        from_right: off(from, min_y),
        to_left: off(to, max_y),
        to_right: off(to, min_y),
    }))
}

/// `Coord2D::toAngle`: Zero Hour does not define `RTS_GENERALS`, so it
/// takes the plain path of `reference/checkouts/community/Core/Libraries/
/// Source/Lib/Include/Lib/Coord2D.h:180-190`: divide by the length, clamp
/// and take the arc cosine, with the sign from the perpendicular. The
/// length's square root is the double one rounded once to `Real`, and
/// `ACos` is `acosf`, which the trace build's C runtime evaluates as
/// `atan2(sqrt(1 - c*c), c)` in single precision (the Kana trace's third
/// bridge needs the one lower result that gives).
pub fn to_angle(v: [f32; 2]) -> f32 {
    let len = (f64::from(v[0] * v[0] + v[1] * v[1])).sqrt() as f32;
    if len == 0.0 {
        return 0.0;
    }
    let c = (v[0] / len).clamp(-1.0, 1.0);
    let value = acosf(c);
    if v[1] < 0.0 {
        -value
    } else {
        value
    }
}

/// The C runtime's single-precision arc cosine: `atan2(sqrt((1 + c) * (1 - c)), c)`
/// with every intermediate rounded to `Real`. The product's form matters:
/// at `0x3F5CBD0F` the `1 - c*c` form rounds one ULP away from the retail
/// result, while the CRT's `(1 + c) * (1 - c)` matches it.
fn acosf(c: f32) -> f32 {
    oxide_hour_core::fast_math::x87_atan2(((1.0 + c) * (1.0 - c)).sqrt(), c)
}

/// The normal `getGroundHeight` reports, up without terrain.
pub(crate) fn ground_normal(terrain: Option<&Terrain<'_>>, x: f32, y: f32) -> [f32; 3] {
    terrain.map_or([0.0, 0.0, 1.0], |t| t.ground_normal(x, y))
}

/// `getGroundHeight`, 0 without terrain.
pub(crate) fn ground_height(terrain: Option<&Terrain<'_>>, x: f32, y: f32) -> f32 {
    terrain.map_or(0.0, |t| t.ground_height(x, y))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_water_grid_is_a_turned_rectangle() {
        // Turned a quarter turn: the grid's x runs along the world's y.
        let grid = WaterGrid {
            origin: [100.0, 100.0],
            direction_x: [0.0, 1.0],
            direction_y: [-1.0, 0.0],
            cells: [11.0, 6.0],
            cell_size: 10.0,
            height: 7.0,
            attenuation_range: 20.0,
        };
        assert_eq!(grid.grid_space(100.0, 100.0), Some([0.0, 0.0]));
        assert_eq!(grid.grid_space(50.0, 200.0), Some([10.0, 5.0]));
        assert_eq!(grid.grid_space(100.0, 201.0), None);
        assert_eq!(grid.grid_space(49.0, 100.0), None);
        assert_eq!(grid.grid_space(101.0, 100.0), None);
        assert_eq!(grid.grid_space(100.0, 99.0), None);
    }

    /// Kana frame 2900 object 332 sits on this bridge. Retail's
    /// `PlaneClass` dot product adds `Y*b.Y + Z*b.Z` before `X*b.X`;
    /// the left-associated form puts the height two ulps high
    /// (`reference/ea-TerrainLogic.cpp:941-957`,
    /// `reference/ea-vector3.h:293-298`).
    #[test]
    fn a_bridge_height_uses_the_retail_dot_product_order() {
        let bridge = Bridge::new(
            b"TestBridge".to_vec(),
            BridgeInfo {
                from: [0.0; 3],
                to: [0.0; 3],
                bridge_width: 0.0,
                from_left: [707.05066, 2911.3015, 14.728397],
                from_right: [608.2975, 2808.996, 14.728397],
                to_left: [839.3884, 2783.5588, 14.476561],
                to_right: [0.0; 3],
            },
        );
        let x = f32::from_bits(0x4435_6F1C);
        let y = f32::from_bits(0x4532_A3C0);
        let height = bridge.bridge_height(x, y).unwrap();
        assert_eq!(height.to_bits(), 0x416A_8D6D);
    }

    #[test]
    fn a_flattened_overlay_changes_the_ground_normal() {
        // A slope rising along x. Flattening lowers the cells under a box
        // around the sample, so the normal must follow `self.lowered` just
        // as `ground_height` does; retail's `getGroundNormal` reads the
        // modified height map.
        let mut data = vec![0u8; 41 * 41];
        for y in 0..41 {
            for x in 0..41 {
                data[y * 41 + x] = (x as u8).wrapping_mul(4);
            }
        }
        let height_map = WorldHeightMap {
            width: 41,
            height: 41,
            data,
            boundaries: vec![(40, 40)],
            ..WorldHeightMap::default()
        };
        let terrain = Terrain::new(&height_map, &[], false);
        let pos = [200.0, 200.0, 0.0];
        let before = terrain.ground_normal(pos[0], pos[1]);
        let geometry = GeometryInfo {
            geometry_type: 2, // BOX
            is_small: false,
            height: 10.0,
            major_radius: 10.0,
            minor_radius: 10.0,
        };
        terrain.flatten_terrain(&geometry, pos, 0.0).unwrap();
        let after = terrain.ground_normal(pos[0], pos[1]);
        assert_ne!(
            before.map(f32::to_bits),
            after.map(f32::to_bits),
            "the flattened cells must change the normal"
        );
        assert_eq!(
            after.map(f32::to_bits),
            terrain_logic::ground_normal_sampled(&height_map, pos[0], pos[1], |x, y| {
                terrain
                    .lowered
                    .borrow()
                    .get(&(x, y))
                    .copied()
                    .unwrap_or_else(|| height_map.get_height(x, y))
            })
            .map(f32::to_bits)
        );
    }
}
