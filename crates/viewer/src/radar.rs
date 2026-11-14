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
    /// terrain height; row 0 is the map's high-y edge. Bridges keep the
    /// ground's colour for now.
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
                if let Some(water_z) = (self.water)(wx, wy) {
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
                        let mut c = self.terrain_color_at(&colours, sx, sy);
                        let z = (self.ground)(sx, sy);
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

/// The radar's shroud (`W3DRadar::setShroudLevel`): one byte a partition
/// cell, row-major from the low corner, the black overlay's alpha: 255
/// shrouded, 127 fogged, 0 clear.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RadarShroud {
    pub width: usize,
    pub height: usize,
    pub cell_size: f32,
    pub alphas: Vec<u8>,
}

impl RadarShroud {
    pub fn of(list: &ObjectList, player: usize) -> Self {
        let p = &list.partition;
        Self {
            width: p.cell_count[0].max(0) as usize,
            height: p.cell_count[1].max(0) as usize,
            cell_size: p.cell_size,
            alphas: p
                .cells
                .iter()
                .map(|c| {
                    if player >= c.shroud.len() {
                        return 0;
                    }
                    match c.shroud_status(player) {
                        CellShroudStatus::Shrouded => 255,
                        CellShroudStatus::Fogged => 127,
                        CellShroudStatus::Clear => 0,
                    }
                })
                .collect(),
        }
    }

    /// The overlay, row 0 the high-y edge as the terrain picture's.
    pub fn texture(&self) -> HudTexture {
        let (w, h) = (self.width.max(1), self.height.max(1));
        let mut rgba = vec![0u8; w * h * 4];
        for y in 0..self.height {
            for x in 0..self.width {
                let a = self.alphas.get(y * self.width + x).copied().unwrap_or(0);
                rgba[((h - 1 - y) * w + x) * 4 + 3] = a;
            }
        }
        HudTexture {
            width: w as u32,
            height: h as u32,
            rgba,
        }
    }

    /// The overlay's texture corners covering the playable `extent`.
    fn image(&self, extent: [f32; 2]) -> ImageRef {
        let size = [
            (self.width.max(1) as f32 * self.cell_size).max(1.0),
            (self.height.max(1) as f32 * self.cell_size).max(1.0),
        ];
        ImageRef {
            texture: SHROUD_TEXTURE,
            lo: [0.0, 1.0 - (extent[1] / size[1]).min(1.0)],
            hi: [(extent[0] / size[0]).min(1.0), 1.0],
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

/// A dot on the radar.
#[derive(Debug, Clone, Copy)]
pub struct Blip {
    pub position: [f32; 2],
    pub colour: [f32; 3],
    pub structure: bool,
}

#[allow(clippy::too_many_arguments)]
pub fn draw(
    frame: &mut HudFrame,
    panel: &[f32; 4],
    extent: [f32; 2],
    blips: &[Blip],
    view: Option<[[f32; 2]; 4]>,
    has_radar: bool,
    shroud: Option<&RadarShroud>,
    framed: bool,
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
        // The shroud goes over the terrain, under the blips and the view box.
        if let Some(s) = shroud.filter(|s| s.width > 0 && s.height > 0) {
            frame.image(&s.image(extent), x, y, w, h, [1.0; 4]);
        }
        for blip in blips {
            let p = to_panel(panel, extent, blip.position);
            let s = if blip.structure { 4.0 } else { 2.5 };
            let [r, g, b] = blip.colour;
            frame.rect(p[0] - s / 2.0, p[1] - s / 2.0, s, s, [r, g, b, 1.0]);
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
