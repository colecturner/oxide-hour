//! `play`'s radar panel, bottom left: the map's terrain (each cell the
//! mean colour of its base tile under the terrain's light, water blue),
//! the objects as dots in their players' colours and the camera's view on
//! the ground. A left click moves the camera there; a right click orders
//! the selection there. Without `Player::hasRadar` it shows only the
//! terrain and the player's own objects.

use crate::hud::{HudFrame, HudTexture, ImageRef};
use crate::picking::View;
use crate::terrain3d::{Mesh, Tiles};
use iron_dunes_logic::object::ObjectList;
use iron_dunes_logic::partition::CellShroudStatus;
use iron_dunes_viewer::MAP_XY_FACTOR;

/// The radar's HUD texture id (the command bar's images start at 2).
pub const TEXTURE: u32 = 1;

/// The terrain picture, one pixel a cell, row 0 the map's high-y edge
/// (the top of the screen at the camera's starting yaw).
pub fn texture(mesh: &Mesh, tiles: &Tiles, water: &[[f32; 3]], cells: [usize; 2]) -> HudTexture {
    let [w, h] = cells.map(|c| c.max(1));
    let means: Vec<[f32; 3]> = tiles
        .tiles
        .iter()
        .map(|t| match t {
            Some(rgba) if !rgba.is_empty() => {
                let n = (rgba.len() / 4) as f32;
                let mut sum = [0.0f32; 3];
                for p in rgba.as_chunks::<4>().0 {
                    for c in 0..3 {
                        sum[c] += f32::from(p[c]);
                    }
                }
                sum.map(|s| s / n / 255.0)
            }
            _ => [0.55, 0.45, 0.3],
        })
        .collect();
    let mut rgba = vec![0u8; w * h * 4];
    for px in rgba.as_chunks_mut::<4>().0 {
        *px = [90, 80, 60, 255];
    }
    let cell = |x: f32, y: f32| -> Option<usize> {
        let (cx, cy) = ((x / MAP_XY_FACTOR).floor(), (y / MAP_XY_FACTOR).floor());
        if cx < 0.0 || cy < 0.0 || cx >= w as f32 || cy >= h as f32 {
            return None;
        }
        let row = h - 1 - cy as usize;
        Some((row * w + cx as usize) * 4)
    };
    for v in &mesh.vertices {
        let Some(i) = cell(v.position[0], v.position[1]) else {
            continue;
        };
        let base = means
            .get(v.base_tile as usize)
            .copied()
            .unwrap_or([0.55, 0.45, 0.3]);
        for c in 0..3 {
            rgba[i + c] = ((base[c] * v.light[c].min(1.2)).min(1.0) * 255.0) as u8;
        }
    }
    // The water sheet's cells (six corners each, the first its low corner).
    for quad in water.as_chunks::<6>().0 {
        let p = quad[0];
        if let Some(i) = cell(p[0] + 1.0, p[1] + 1.0) {
            for (c, water) in [40.0, 80.0, 150.0].iter().enumerate() {
                rgba[i + c] = ((f32::from(rgba[i + c]) * 0.3) + water * 0.7) as u8;
            }
        }
    }
    HudTexture {
        width: w as u32,
        height: h as u32,
        rgba,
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
            for i in 0..4 {
                frame.line(c[i], c[(i + 1) % 4], 1.5, [1.0, 1.0, 1.0, 0.9]);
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
    fn the_texture_takes_tile_colours_and_marks_water() {
        use crate::terrain3d::Vertex;
        let vertex = |x: f32, y: f32| Vertex {
            position: [x, y, 0.0],
            light: [1.0; 3],
            base_uv: [0.0; 2],
            blend_uv: [0.0; 2],
            alpha: 0.0,
            base_tile: 0,
            blend_tile: 0,
        };
        let mesh = Mesh {
            vertices: vec![vertex(5.0, 5.0), vertex(15.0, 5.0)],
            indices: Vec::new(),
            extra_blend: Vec::new(),
        };
        let tiles = Tiles {
            tiles: vec![Some([200u8, 100, 0, 255].repeat(4))],
            ..Tiles::default()
        };
        let water = vec![[10.0, 0.0, 1.0]; 6];
        let t = texture(&mesh, &tiles, &water, [2, 2]);
        assert_eq!((t.width, t.height), (2, 2));
        // Cell (0, 0) is the bottom row's first pixel: the tile's colour.
        let at = |x: usize, y: usize| &t.rgba[(y * 2 + x) * 4..(y * 2 + x) * 4 + 3];
        assert_eq!(at(0, 1), &[200, 100, 0]);
        // Cell (1, 0) is under water: mostly blue.
        assert!(at(1, 1)[2] > at(1, 1)[0], "{:?}", at(1, 1));
        // An untouched cell keeps the ground colour.
        assert_eq!(at(0, 0), &[90, 80, 60]);
    }
}
