//! `play`'s radar panel, bottom left: the map's terrain (`W3DRadar`'s
//! height-shaded tile colours, water in `RadarWaterColor`),
//! the objects as dots in their players' colours and the camera's view on
//! the ground. A left click moves the camera there; a right click orders
//! the selection there. Without `Player::hasRadar` it shows only the
//! terrain and the player's own objects.

use crate::hud::{HudFrame, HudTexture, ImageRef};
use crate::picking::View;
use crate::terrain3d::Tiles;
use iron_dunes_logic::object::ObjectList;
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use iron_dunes_viewer::MAP_XY_FACTOR;

/// The radar's HUD texture id (the command bar's images start at 2).
pub const TEXTURE: u32 = 1;

/// `RADAR_CELL_WIDTH` and `RADAR_CELL_HEIGHT`: the terrain picture's size.
pub const CELLS: usize = 128;

/// `TileData::doMip`: one mip level down, each texel the rounded mean of
/// four.
fn do_mip(hi: &[u8], hi_row: usize) -> Vec<u8> {
    let lo_row = hi_row / 2;
    let mut lo = vec![0u8; lo_row * lo_row * 4];
    for j in (0..hi_row).step_by(2) {
        for i in (0..hi_row).step_by(2) {
            let ndx = (j * hi_row + i) * 4;
            let lo_ndx = ((j / 2) * lo_row + i / 2) * 4;
            for p in 0..4 {
                let sum = u32::from(hi[ndx + p])
                    + u32::from(hi[ndx + 4 + p])
                    + u32::from(hi[ndx + 4 * hi_row + p])
                    + u32::from(hi[ndx + 4 * hi_row + 4 + p])
                    + 2;
                lo[lo_ndx + p] = (sum / 4) as u8;
            }
        }
    }
    lo
}

/// `getRGBDataForWidth(1)`: a tile mipped down to one texel, 0 to 1.
fn tile_colour(rgba: &[u8]) -> Option<[f32; 3]> {
    let mut row = crate::terrain3d::TILE;
    if rgba.len() != row * row * 4 {
        return None;
    }
    let mut data = rgba.to_vec();
    while row > 1 {
        data = do_mip(&data, row);
        row /= 2;
    }
    Some([data[0], data[1], data[2]].map(|c| f32::from(c) / 255.0))
}

/// `W3DRadar::interpolateColorForHeight`: lighten a colour toward white
/// for a height above `mid`, darken it toward black below.
fn interpolate_color_for_height(color: &mut [f32; 3], height: f32, hi: f32, mid: f32, lo: f32) {
    const HOW_BRIGHT: f32 = 0.95;
    const HOW_DARK: f32 = 0.60;
    let (mut hi, mut lo) = (hi, lo);
    if hi == mid {
        hi = mid + 0.1;
    }
    if mid == lo {
        lo = mid - 0.1;
    }
    if hi == lo {
        hi = lo + 0.2;
    }
    let (t, target) = if height >= mid {
        (
            (height - mid) / (hi - mid),
            color.map(|c| c + (1.0 - c) * HOW_BRIGHT),
        )
    } else {
        (
            (mid - height) / (mid - lo),
            color.map(|c| c + (0.0 - c) * HOW_DARK),
        )
    };
    for (c, target) in color.iter_mut().zip(target) {
        *c = (*c + (target - *c) * t).clamp(0.0, 1.0);
    }
}

/// What the radar's terrain picture reads from the map.
pub struct RadarTerrain<'a> {
    pub map: &'a WorldHeightMap,
    pub tiles: &'a Tiles,
    /// The playable area's size in world units (`m_mapExtent`).
    pub extent: [f32; 2],
    /// `WaterTransparency`'s `RadarWaterColor`.
    pub water_colour: [f32; 3],
    /// `getGroundHeight`.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// `isUnderwater`: the water's height where the point is underwater.
    pub water: &'a dyn Fn(f32, f32) -> Option<f32>,
    /// `findBridgeAt`, when the bridge's object is not rubble: its
    /// template's `RadarColor` (white without one) and the mean height of
    /// its four corners.
    pub bridge: &'a dyn Fn(f32, f32) -> Option<([f32; 3], f32)>,
}

impl RadarTerrain<'_> {
    /// `WorldHeightMap::getTerrainColorAt`: the cell's source tile mipped
    /// to one texel; black without one.
    fn terrain_color_at(&self, colours: &[Option<[f32; 3]>], x: f32, y: f32) -> [f32; 3] {
        let map = self.map;
        let xi = ((x / MAP_XY_FACTOR).floor() as i32 + map.border_size).clamp(0, map.width - 1);
        let yi = ((y / MAP_XY_FACTOR).floor() as i32 + map.border_size).clamp(0, map.height - 1);
        let Some(&tile_ndx) = map.tile_ndxes.get((yi * map.width + xi) as usize) else {
            return [0.0; 3];
        };
        colours
            .get((tile_ndx >> 2) as usize)
            .copied()
            .flatten()
            .unwrap_or([0.0; 3])
    }

    /// `W3DRadar::buildTerrainTexture`, with `Radar::newMap`'s average
    /// terrain height; row 0 is the map's high-y edge.
    pub fn texture(&self) -> HudTexture {
        let colours: Vec<Option<[f32; 3]>> = self
            .tiles
            .tiles
            .iter()
            .map(|t| t.as_deref().and_then(tile_colour))
            .collect();
        let sample = [self.extent[0] / CELLS as f32, self.extent[1] / CELLS as f32];
        // `W3DTerrainLogic::loadMap`'s m_mapMinZ and m_mapMaxZ.
        let (mut min_ht, mut max_ht) = (255u8, 0u8);
        for &h in &self.map.data {
            min_ht = min_ht.min(h);
            max_ht = max_ht.max(h);
        }
        let lo_z = f32::from(min_ht) * MAP_HEIGHT_SCALE;
        let hi_z = f32::from(max_ht) * MAP_HEIGHT_SCALE;
        // `Radar::newMap`: the mean ground height of every second sample
        // that is not underwater.
        let (mut sum, mut count) = (0.0f32, 0);
        let mut wy = 0.0f32;
        for _ in (0..CELLS).step_by(2) {
            let mut wx = 0.0f32;
            for _ in (0..CELLS).step_by(2) {
                if (self.water)(wx, wy).is_none() {
                    sum += (self.ground)(wx, wy);
                    count += 1;
                }
                wx += 2.0 * sample[0];
            }
            wy += 2.0 * sample[1];
        }
        let average_z = sum / count.max(1) as f32;
        let world = |i: usize, j: usize| (i as f32 * sample[0], j as f32 * sample[1]);
        let mut rgba = vec![0u8; CELLS * CELLS * 4];
        for y in 0..CELLS {
            for x in 0..CELLS {
                let (wx, wy) = world(x, y);
                let neighbours = (y.saturating_sub(1)..=(y + 1).min(CELLS - 1)).flat_map(|j| {
                    (x.saturating_sub(1)..=(x + 1).min(CELLS - 1)).map(move |i| (i, j))
                });
                let mut total = [0.0f32; 3];
                let mut samples = 0;
                let mut add = |c: [f32; 3]| {
                    for k in 0..3 {
                        total[k] += c[k];
                    }
                    samples += 1;
                };
                // A working bridge here colours every sample, at the
                // bridge's height, and is never water.
                let bridge = (self.bridge)(wx, wy);
                if let (None, Some(water_z)) = (bridge, (self.water)(wx, wy)) {
                    for (i, j) in neighbours {
                        let (sx, sy) = world(i, j);
                        if (self.water)(sx, sy).is_some() {
                            let mut c = self.water_colour;
                            let z = (self.ground)(sx, sy);
                            interpolate_color_for_height(&mut c, z, water_z, water_z, lo_z);
                            add(c);
                        }
                    }
                } else {
                    // Retail passes the average as the high height and the
                    // map's highest as the middle, so almost all ground
                    // darkens with its depth below the highest point.
                    for (i, j) in neighbours {
                        let (sx, sy) = world(i, j);
                        let (mut c, z) = match bridge {
                            Some(b) => b,
                            None => (
                                self.terrain_color_at(&colours, sx, sy),
                                (self.ground)(sx, sy),
                            ),
                        };
                        interpolate_color_for_height(&mut c, z, average_z, hi_z, lo_z);
                        add(c);
                    }
                }
                let n = samples.max(1) as f32;
                let px = ((CELLS - 1 - y) * CELLS + x) * 4;
                for k in 0..3 {
                    rgba[px + k] = (total[k] / n * 255.0) as u8;
                }
                rgba[px + 3] = 255;
            }
        }
        HudTexture {
            width: CELLS as u32,
            height: CELLS as u32,
            rgba,
        }
    }
}

const MAX_SIZE: f32 = 200.0;
const MARGIN: f32 = 8.0;

/// The panel's rectangle for a map of `extent` world units.
pub fn panel(extent: [f32; 2], height: f32) -> [f32; 4] {
    let longest = extent[0].max(extent[1]).max(1.0);
    let (w, h) = (
        MAX_SIZE * extent[0] / longest,
        MAX_SIZE * extent[1] / longest,
    );
    [MARGIN, height - h - MARGIN, w, h]
}

pub fn inside(panel: &[f32; 4], p: [f32; 2]) -> bool {
    p[0] >= panel[0] && p[0] < panel[0] + panel[2] && p[1] >= panel[1] && p[1] < panel[1] + panel[3]
}

/// A world point's pixel on the panel.
pub fn to_panel(panel: &[f32; 4], extent: [f32; 2], world: [f32; 2]) -> [f32; 2] {
    [
        panel[0] + world[0] / extent[0] * panel[2],
        panel[1] + (1.0 - world[1] / extent[1]) * panel[3],
    ]
}

/// The world point under a panel pixel.
pub fn to_world(panel: &[f32; 4], extent: [f32; 2], p: [f32; 2]) -> [f32; 2] {
    [
        (p[0] - panel[0]) / panel[2] * extent[0],
        (1.0 - (p[1] - panel[1]) / panel[3]) * extent[1],
    ]
}

/// Where the screen's corners meet the plane `z = ground`, clockwise from
/// the top left; a corner looking above the horizon ends `far` away.
pub fn view_corners(view: &View, ground: f32, far: f32) -> [[f32; 2]; 4] {
    let corners = [
        [0.0, 0.0],
        [view.width, 0.0],
        [view.width, view.height],
        [0.0, view.height],
    ];
    corners.map(|[x, y]| {
        let ray = view.ray(x, y);
        let (o, d) = (ray.origin, ray.dir);
        let t = if d[2] < -1e-4 {
            ((ground - o[2]) / d[2]).min(far)
        } else {
            far
        };
        [o[0] + d[0] * t, o[1] + d[1] * t]
    })
}

/// The radar's shroud texture id, after every image id the command bar
/// can take.
pub const SHROUD_TEXTURE: u32 = u32::MAX;

/// The radar's object overlay texture id.
pub const OVERLAY_TEXTURE: u32 = u32::MAX - 1;

/// `worldToRadar`: the radar cell of a world point, clamped to the grid.
fn world_to_radar(extent: [f32; 2], x: f32, y: f32) -> (i32, i32) {
    let sample = [extent[0] / CELLS as f32, extent[1] / CELLS as f32];
    let clamp = |v: f32| (v as i32).clamp(0, CELLS as i32 - 1);
    (clamp(x / sample[0]), clamp(y / sample[1]))
}

/// `legalRadarPoint`.
fn legal(x: i32, y: i32) -> bool {
    (0..CELLS as i32).contains(&x) && (0..CELLS as i32).contains(&y)
}

/// The radar's shroud picture (`W3DRadar::m_shroudTexture`): a black
/// texel a radar cell, its alpha 255 shrouded, 127 fogged and 0 clear,
/// row-major from the map's low corner.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RadarShroud {
    pub alphas: Vec<u8>,
}

impl RadarShroud {
    /// The texture, row 0 the map's high-y edge as the terrain picture's.
    pub fn texture(&self) -> HudTexture {
        let mut rgba = vec![0u8; CELLS * CELLS * 4];
        for (i, &a) in self.alphas.iter().enumerate().take(CELLS * CELLS) {
            let (x, y) = (i % CELLS, i / CELLS);
            rgba[((CELLS - 1 - y) * CELLS + x) * 4 + 3] = a;
        }
        HudTexture {
            width: CELLS as u32,
            height: CELLS as u32,
            rgba,
        }
    }
}

/// The client's copy of the local player's shroud, kept across frames:
/// `W3DRadar::setShroudLevel` paints each partition cell that changes over
/// the radar cells from its low corner's to its high corner's, both
/// included, so neighbouring cells share an edge of texels and the last
/// painted wins.
#[derive(Debug, Clone, Default)]
pub struct RadarShroudState {
    /// The status each cell was last painted with.
    statuses: Vec<Option<CellShroudStatus>>,
    /// Row-major from the low corner.
    alphas: Vec<u8>,
}

impl RadarShroudState {
    /// Paints the cells whose status changed since the last call (on the
    /// first, `refreshShroudForLocalPlayer`'s every cell in cell order):
    /// first those losing sight, then those gaining it, as a frame's
    /// looker updates take sight away before they give it.
    pub fn update(&mut self, list: &ObjectList, player: usize, extent: [f32; 2]) -> RadarShroud {
        let p = &list.partition;
        if self.statuses.len() != p.cells.len() {
            // `clearShroud`.
            self.statuses = vec![None; p.cells.len()];
            self.alphas = vec![0; CELLS * CELLS];
        }
        let width = p.cell_count[0].max(1) as usize;
        let status = |i: usize| {
            let c = &p.cells[i];
            if player >= c.shroud.len() {
                CellShroudStatus::Clear
            } else {
                c.shroud_status(player)
            }
        };
        let rank = |s: CellShroudStatus| match s {
            CellShroudStatus::Clear => 0,
            CellShroudStatus::Fogged => 1,
            CellShroudStatus::Shrouded => 2,
        };
        let mut darker = Vec::new();
        let mut lighter = Vec::new();
        for (i, old) in self.statuses.iter().enumerate() {
            let new = status(i);
            match old {
                None => lighter.push(i),
                Some(old) if *old == new => {}
                Some(old) if rank(new) > rank(*old) => darker.push(i),
                Some(_) => lighter.push(i),
            }
        }
        for i in darker.into_iter().chain(lighter) {
            let new = status(i);
            self.statuses[i] = Some(new);
            let alpha = match new {
                CellShroudStatus::Shrouded => 255,
                CellShroudStatus::Fogged => 127,
                CellShroudStatus::Clear => 0,
            };
            let (cx, cy) = ((i % width) as f32, (i / width) as f32);
            // `Int mapMinX = shroudX * getCellWidth()` and so on.
            let lo = [(cx * p.cell_size) as i32, (cy * p.cell_size) as i32];
            let hi = [
                ((cx + 1.0) * p.cell_size) as i32,
                ((cy + 1.0) * p.cell_size) as i32,
            ];
            let (x0, y0) = world_to_radar(extent, lo[0] as f32, lo[1] as f32);
            let (x1, y1) = world_to_radar(extent, hi[0] as f32, hi[1] as f32);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    if legal(x, y) {
                        self.alphas[y as usize * CELLS + x as usize] = alpha;
                    }
                }
            }
        }
        RadarShroud {
            alphas: self.alphas.clone(),
        }
    }
}

/// Whether the radar draws an object for `player` (`W3DRadar` skips what
/// `getShroudedStatus` finds worse than `OBJECTSHROUD_PARTIAL_CLEAR`): it
/// is always visible, out of the partition, before the partition's first
/// update, or on at least one clear cell. A read-only test: unlike the
/// logic's status queries it leaves `m_everSeenByPlayer` alone.
pub fn object_visible(list: &ObjectList, object: usize, player: usize, always: bool) -> bool {
    let pm = &list.partition;
    let Some(data) = pm.data.get(object).and_then(Option::as_ref) else {
        return true;
    };
    always
        || !pm.updated_since_last_reset
        || data.cells.iter().any(|&c| {
            pm.cells.get(c).is_some_and(|cell| {
                player < cell.shroud.len() && cell.shroud_status(player) == CellShroudStatus::Clear
            })
        })
}

/// An object on the radar (`RadarObject`), in the order drawn.
#[derive(Debug, Clone, Copy)]
pub struct Blip {
    pub position: [f32; 2],
    /// Its colour and alpha, 0 to 255.
    pub colour: [u8; 4],
}

/// `W3DRadar::renderObjectList` over both lists into the overlay
/// texture: each object two radar cells square from its cell up and right,
/// later ones over earlier, unblended; row 0 the map's high-y edge.
pub fn overlay(blips: &[Blip], extent: [f32; 2]) -> HudTexture {
    let mut rgba = vec![0u8; CELLS * CELLS * 4];
    let sample = [extent[0] / CELLS as f32, extent[1] / CELLS as f32];
    for b in blips {
        let (x, y) = (
            (b.position[0] / sample[0]) as i32,
            (b.position[1] / sample[1]) as i32,
        );
        for (dx, dy) in [(0, 0), (0, 1), (1, 1), (1, 0)] {
            let (px, py) = (x + dx, y + dy);
            if legal(px, py) {
                let at = ((CELLS - 1 - py as usize) * CELLS + px as usize) * 4;
                rgba[at..at + 4].copy_from_slice(&b.colour);
            }
        }
    }
    HudTexture {
        width: CELLS as u32,
        height: CELLS as u32,
        rgba,
    }
}

/// `RadarPriorityType`'s values the radar compares.
pub const RADAR_PRIORITY_INVALID: u8 = 0;
pub const RADAR_PRIORITY_NOT_ON_RADAR: u8 = 1;
pub const RADAR_PRIORITY_STRUCTURE: u8 = 2;
pub const RADAR_PRIORITY_UNIT: u8 = 3;
pub const RADAR_PRIORITY_LOCAL_UNIT_ONLY: u8 = 4;

/// The stealth twinkle's alpha on `frame` (`renderObjectList`): a second's
/// cycle up from 32.
pub fn stealth_alpha(frame: u32) -> u8 {
    const FRAMES: u32 = 30;
    const MIN_ALPHA: f32 = 32.0;
    let scale = (frame % FRAMES) as f32 / (FRAMES as f32 / 2.0);
    let a = if scale > 0.0 {
        (scale - 1.0) * (255.0 - MIN_ALPHA) + MIN_ALPHA
    } else {
        scale * (255.0 - MIN_ALPHA) + MIN_ALPHA
    };
    a.trunc() as i32 as u8
}

/// `radarColorLookupTable`'s `RADAR_EVENT_CONSTRUCTION` colours.
pub const CONSTRUCTION_COLOURS: [[u8; 4]; 2] = [[128, 128, 255, 255], [128, 255, 255, 255]];

/// `LOGICFRAMES_PER_SECOND`.
const FRAMES_PER_SECOND: f32 = 30.0;

/// One of `Radar`'s events (`RadarEvent`), as `internalCreateEvent` makes
/// it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Event {
    /// `radarLoc`: `worldToRadar`'s cell, kept on the radar.
    pub cell: [i32; 2],
    pub create: u32,
    pub fade: u32,
    pub die: u32,
    pub colours: [[u8; 4]; 2],
}

impl Event {
    /// `Radar::createEvent` at `world` on a map of `extent`, living
    /// `seconds` (the default 4) and fading the last half second.
    pub fn new(
        world: [f32; 2],
        extent: [f32; 2],
        frame: u32,
        seconds: f32,
        colours: [[u8; 4]; 2],
    ) -> Self {
        let cells = CELLS as f32;
        let cell = |v: f32, size: f32| ((v / (size / cells)) as i32).clamp(0, CELLS as i32 - 1);
        // `UnsignedInt + Real`, truncated back to a frame.
        let die = (frame as f32 + FRAMES_PER_SECOND * seconds) as u32;
        let fade = (die as f32 - FRAMES_PER_SECOND * 0.5) as u32;
        Self {
            cell: [cell(world[0], extent[0]), cell(world[1], extent[1])],
            create: frame,
            fade,
            die,
            colours,
        }
    }

    /// `Radar::update`: an event past its die frame is no longer active.
    pub fn active(&self, now: u32) -> bool {
        now <= self.die
    }
}

/// `W3DRadar::radarToPixel`, in whole pixels.
fn radar_to_pixel(cell: [i32; 2], panel: [i32; 4]) -> [i32; 2] {
    let cells = CELLS as i32;
    [
        cell[0] * panel[2] / cells + panel[0],
        (cells - 1 - cell[1]) * panel[3] / cells + panel[1],
    ]
}

/// `ClipLine2D`: the part of the line inside `[lo, hi]`, if any
/// (Liang-Barsky).
fn clip_line(a: [f32; 2], b: [f32; 2], lo: [f32; 2], hi: [f32; 2]) -> Option<([f32; 2], [f32; 2])> {
    let d = [b[0] - a[0], b[1] - a[1]];
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for (p, q) in [
        (-d[0], a[0] - lo[0]),
        (d[0], hi[0] - a[0]),
        (-d[1], a[1] - lo[1]),
        (d[1], hi[1] - a[1]),
    ] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else {
            let r = q / p;
            if p < 0.0 {
                t0 = t0.max(r);
            } else {
                t1 = t1.min(r);
            }
        }
    }
    (t0 <= t1).then(|| {
        (
            [a[0] + d[0] * t0, a[1] + d[1] * t0],
            [a[0] + d[0] * t1, a[1] + d[1] * t1],
        )
    })
}

/// `W3DRadar::drawSingleGenericEvent`: a triangle around the event that
/// spins once and shrinks from half the radar's width to 6 cells over a
/// second and a half, its lines shading from the first colour to the
/// second, fading out after the fade frame.
pub fn draw_event(frame: &mut HudFrame, panel: &[f32; 4], event: &Event, now: u32) {
    let rect = panel.map(|v| v as i32);
    let width = rect[2];
    let max_size = width as f32 / 2.0;
    const MIN_SIZE: i32 = 6;
    const FULL_TO_SMALL: f32 = FRAMES_PER_SECOND * 1.5;
    let diff = now.wrapping_sub(event.create) as f32;
    let size = ((max_size * (1.0 - diff / FULL_TO_SMALL)) as i32).max(MIN_SIZE) as f32;
    let add = 2.0 * std::f32::consts::PI * (diff / FULL_TO_SMALL);
    let corner = |angle: f32| {
        let c = [
            (angle.cos() * size + event.cell[0] as f32) as i32,
            (angle.sin() * size + event.cell[1] as f32) as i32,
        ];
        radar_to_pixel(c, rect).map(|v| v as f32)
    };
    let third = 2.0 * std::f32::consts::PI / 3.0;
    let tri = [corner(-add), corner(third - add), corner(-third - add)];
    let colour = |c: [u8; 4]| {
        let mut a = c[3];
        if now > event.fade {
            let t = (now - event.fade) as f32 / (event.die - event.fade) as f32;
            a = (f32::from(a) * (1.0 - t)) as u8;
        }
        [c[0], c[1], c[2], a].map(|v| f32::from(v) / 255.0)
    };
    let (start, end) = (colour(event.colours[0]), colour(event.colours[1]));
    let lo = [rect[0] as f32, rect[1] as f32];
    let hi = [(rect[0] + rect[2]) as f32, (rect[1] + rect[3]) as f32];
    for (a, b) in [(tri[0], tri[1]), (tri[1], tri[2]), (tri[2], tri[0])] {
        let Some((a, b)) = clip_line(a, b, lo, hi) else {
            continue;
        };
        // `drawLine`'s two colours, shaded along the line.
        const STEPS: usize = 8;
        for s in 0..STEPS {
            let (t0, t1) = (s as f32 / STEPS as f32, (s + 1) as f32 / STEPS as f32);
            let at = |t: f32| [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
            let m = (t0 + t1) / 2.0;
            let c = [0, 1, 2, 3].map(|k| start[k] + (end[k] - start[k]) * m);
            frame.line(at(t0), at(t1), 1.0, c);
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    frame: &mut HudFrame,
    panel: &[f32; 4],
    extent: [f32; 2],
    view: Option<[[f32; 2]; 4]>,
    has_radar: bool,
    shroud: Option<&RadarShroud>,
    framed: bool,
    events: &[Event],
    now: u32,
) {
    let [x, y, w, h] = *panel;
    // Without the control bar's art, a dark frame stands in for it.
    if framed {
        frame.rect(x - 3.0, y - 3.0, w + 6.0, h + 6.0, [0.05, 0.06, 0.08, 0.9]);
    }
    // `W3DLeftHUDDraw` draws the radar only while the player `hasRadar`
    // (a brownout or a lost radar building takes it away); otherwise the
    // window draws nothing over the control bar's art: no terrain, blips
    // or view box.
    if has_radar {
        let image = ImageRef {
            texture: TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        };
        frame.image(&image, x, y, w, h, [1.0; 4]);
        // The objects, then the shroud over them, then the view box.
        let overlay = ImageRef {
            texture: OVERLAY_TEXTURE,
            lo: [0.0, 0.0],
            hi: [1.0, 1.0],
        };
        frame.image(&overlay, x, y, w, h, [1.0; 4]);
        if shroud.is_some_and(|s| !s.alphas.is_empty()) {
            let image = ImageRef {
                texture: SHROUD_TEXTURE,
                lo: [0.0, 0.0],
                hi: [1.0, 1.0],
            };
            frame.image(&image, x, y, w, h, [1.0; 4]);
        }
        // `drawEvents`, then the view box.
        for e in events.iter().filter(|e| e.active(now)) {
            draw_event(frame, panel, e, now);
        }
        if let Some(corners) = view {
            let c = corners.map(|world| {
                let p = to_panel(panel, extent, world);
                [p[0].clamp(x, x + w), p[1].clamp(y, y + h)]
            });
            // `W3DRadar::drawViewBox`: one pixel wide, the top edge
            // (225, 225, 0), the bottom (158, 158, 0) and the sides shading
            // from one to the other.
            let top = [225.0 / 255.0, 225.0 / 255.0, 0.0, 1.0];
            let bottom = [158.0 / 255.0, 158.0 / 255.0, 0.0, 1.0];
            frame.line(c[0], c[1], 1.0, top);
            frame.line(c[2], c[3], 1.0, bottom);
            const STEPS: usize = 8;
            for (from, to) in [(c[1], c[2]), (c[0], c[3])] {
                for s in 0..STEPS {
                    let (a, b) = (s as f32 / STEPS as f32, (s + 1) as f32 / STEPS as f32);
                    let at = |t: f32| {
                        [
                            from[0] + (to[0] - from[0]) * t,
                            from[1] + (to[1] - from[1]) * t,
                        ]
                    };
                    let m = (a + b) / 2.0;
                    let colour = [0, 1, 2, 3].map(|k| top[k] + (bottom[k] - top[k]) * m);
                    frame.line(at(a), at(b), 1.0, colour);
                }
            }
        }
    }
    if framed {
        frame.frame(
            x - 1.0,
            y - 1.0,
            w + 2.0,
            h + 2.0,
            1.0,
            [0.55, 0.6, 0.7, 0.9],
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn panel_points_and_world_points_round_trip() {
        let extent = [2000.0, 1000.0];
        let p = panel(extent, 800.0);
        assert_eq!(p, [8.0, 800.0 - 100.0 - 8.0, 200.0, 100.0]);
        // The map's high-y edge is the panel's top.
        assert_eq!(to_panel(&p, extent, [0.0, 1000.0]), [8.0, p[1]]);
        assert_eq!(to_panel(&p, extent, [2000.0, 0.0]), [208.0, p[1] + 100.0]);
        let w = to_world(&p, extent, to_panel(&p, extent, [500.0, 250.0]));
        assert!(
            (w[0] - 500.0).abs() < 1e-3 && (w[1] - 250.0).abs() < 1e-3,
            "{w:?}"
        );
        assert!(inside(&p, [100.0, p[1] + 50.0]));
        assert!(!inside(&p, [300.0, p[1] + 50.0]));
    }

    #[test]
    fn the_view_corners_lie_around_the_target() {
        let view = View {
            eye: [100.0, -100.0, 200.0],
            target: [100.0, 100.0, 0.0],
            hfov: 50f32.to_radians(),
            width: 800.0,
            height: 600.0,
        };
        let c = view_corners(&view, 0.0, 5000.0);
        // The far edge is wider than the near one and both straddle x=100.
        assert!(c[0][0] < 100.0 && c[1][0] > 100.0, "{c:?}");
        assert!(c[1][0] - c[0][0] > c[2][0] - c[3][0], "{c:?}");
        assert!(c[0][1] > 100.0 && c[3][1] < 100.0, "{c:?}");
    }

    #[test]
    fn the_height_shading_follows_retail() {
        // Below the middle height the colour darkens toward 40%.
        let mut c = [0.5, 0.5, 0.5];
        interpolate_color_for_height(&mut c, 0.0, 20.0, 10.0, 0.0);
        assert!((c[0] - 0.2).abs() < 1e-6, "{c:?}");
        // Above it, it lightens toward white.
        let mut c = [0.0, 0.5, 1.0];
        interpolate_color_for_height(&mut c, 20.0, 20.0, 10.0, 0.0);
        assert!((c[0] - 0.95).abs() < 1e-6 && c[2] == 1.0, "{c:?}");
    }

    #[test]
    fn a_tile_mips_to_its_rounded_mean() {
        let mut rgba = [10u8, 20, 30, 255].repeat(crate::terrain3d::TILE * crate::terrain3d::TILE);
        rgba[0] = 14;
        let c = tile_colour(&rgba).unwrap();
        // 14,10,10,10 rounds to 11 and the 11 then vanishes in the means.
        assert_eq!(c.map(|v| (v * 255.0).round() as u8), [10, 20, 30]);
    }
}
