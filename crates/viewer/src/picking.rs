//! Screen picking for `play`: the ray under a window pixel, where it meets
//! the terrain and which object's bounds it meets first, and the pixel a
//! world point projects to (for box selection). The camera model is
//! `render3d`'s: `look_at` towards the target with +Z up, and `perspective`
//! with a horizontal field of view.

use oxide_hour_map::height_map::{WorldHeightMap, MAP_HEIGHT_SCALE};
use oxide_hour_viewer::MAP_XY_FACTOR;

pub type Vec3 = [f32; 3];

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add_scaled(a: Vec3, b: Vec3, s: f32) -> Vec3 {
    [a[0] + b[0] * s, a[1] + b[1] * s, a[2] + b[2] * s]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Vec3) -> Vec3 {
    let l = dot(a, a).sqrt();
    if l > 0.0 {
        a.map(|c| c / l)
    } else {
        a
    }
}

/// A camera and the window it draws to, in pixels.
#[derive(Debug, Clone, Copy)]
pub struct View {
    pub eye: Vec3,
    pub target: Vec3,
    /// The horizontal field of view in radians.
    pub hfov: f32,
    pub width: f32,
    pub height: f32,
}

/// A half-line from `origin` along the unit `dir`.
#[derive(Debug, Clone, Copy)]
pub struct Ray {
    pub origin: Vec3,
    pub dir: Vec3,
}

impl Ray {
    pub fn at(&self, t: f32) -> Vec3 {
        add_scaled(self.origin, self.dir, t)
    }
}

impl View {
    /// Forward, right and up, as `look_at` builds them.
    fn basis(&self) -> (Vec3, Vec3, Vec3) {
        let f = unit(sub(self.target, self.eye));
        let s = unit(cross(f, [0.0, 0.0, 1.0]));
        let u = cross(s, f);
        (f, s, u)
    }

    /// The tangents of the half field of view across and up the window.
    fn tangents(&self) -> (f32, f32) {
        let tan_x = (self.hfov / 2.0).tan();
        (tan_x, tan_x * self.height / self.width.max(1.0))
    }

    /// The ray through pixel `(px, py)`, `(0, 0)` the top left corner.
    pub fn ray(&self, px: f32, py: f32) -> Ray {
        let (f, s, u) = self.basis();
        let (tan_x, tan_y) = self.tangents();
        let nx = 2.0 * px / self.width - 1.0;
        let ny = 1.0 - 2.0 * py / self.height;
        let dir = unit(add_scaled(add_scaled(f, s, nx * tan_x), u, ny * tan_y));
        Ray {
            origin: self.eye,
            dir,
        }
    }

    /// `W3DView::getAxisAlignedViewRegion` (low x, low y, high x, high
    /// y): `getScreenCornerWorldPointsAtZ` puts the view's four corners'
    /// pick rays on z = 0 (`Vector3::Find_X_At_Z`, along the line), and
    /// the box around them grows by `DRAWABLE_OVERSCAN`, with 60 more at
    /// low y. The guard band bias, which only a script sets, is not
    /// ported.
    pub fn axis_aligned_region(&self) -> [f32; 4] {
        const DRAWABLE_OVERSCAN: f32 = 75.0;
        let mut region = [f32::MAX, f32::MAX, f32::MIN, f32::MIN];
        for (px, py) in [
            (0.0, 0.0),
            (self.width, 0.0),
            (self.width, self.height),
            (0.0, self.height),
        ] {
            let ray = self.ray(px, py);
            let t = if ray.dir[2].abs() > 1e-6 {
                -ray.origin[2] / ray.dir[2]
            } else {
                0.0
            };
            let p = ray.at(t);
            region[0] = region[0].min(p[0]);
            region[1] = region[1].min(p[1]);
            region[2] = region[2].max(p[0]);
            region[3] = region[3].max(p[1]);
        }
        region[0] -= DRAWABLE_OVERSCAN;
        region[1] -= DRAWABLE_OVERSCAN + 60.0;
        region[2] += DRAWABLE_OVERSCAN;
        region[3] += DRAWABLE_OVERSCAN;
        region
    }

    /// The pixel `p` projects to, or `None` behind the camera.
    pub fn project(&self, p: Vec3) -> Option<[f32; 2]> {
        let (f, s, u) = self.basis();
        let (tan_x, tan_y) = self.tangents();
        let d = sub(p, self.eye);
        let z = dot(d, f);
        if z <= 1e-3 {
            return None;
        }
        let nx = dot(d, s) / (z * tan_x);
        let ny = dot(d, u) / (z * tan_y);
        Some([
            (nx + 1.0) / 2.0 * self.width,
            (1.0 - ny) / 2.0 * self.height,
        ])
    }
}

/// The terrain's heights at the map's grid points, in world units; grid
/// point `(x, y)` is at world `((x - border) * 10, (y - border) * 10)`.
#[derive(Debug, Clone, Default)]
pub struct HeightGrid {
    pub width: usize,
    pub height: usize,
    pub border: i32,
    pub heights: Vec<f32>,
}

impl HeightGrid {
    pub fn from_map(map: &WorldHeightMap) -> Self {
        let (width, height) = (map.width.max(0) as usize, map.height.max(0) as usize);
        let mut heights = Vec::with_capacity(width * height);
        for y in 0..height as i32 {
            for x in 0..width as i32 {
                heights.push(f32::from(map.get_height(x, y)) * MAP_HEIGHT_SCALE);
            }
        }
        Self {
            width,
            height,
            border: map.border_size,
            heights,
        }
    }

    fn point(&self, x: usize, y: usize) -> f32 {
        let x = x.min(self.width.saturating_sub(1));
        let y = y.min(self.height.saturating_sub(1));
        self.heights.get(y * self.width + x).copied().unwrap_or(0.0)
    }

    /// The bilinear height at world `(x, y)`, clamped to the grid.
    pub fn at(&self, x: f32, y: f32) -> f32 {
        if self.width == 0 || self.height == 0 {
            return 0.0;
        }
        let gx = (x / MAP_XY_FACTOR + self.border as f32).clamp(0.0, (self.width - 1) as f32);
        let gy = (y / MAP_XY_FACTOR + self.border as f32).clamp(0.0, (self.height - 1) as f32);
        let (x0, y0) = (gx.floor() as usize, gy.floor() as usize);
        let (fx, fy) = (gx - x0 as f32, gy - y0 as f32);
        let h00 = self.point(x0, y0);
        let h10 = self.point(x0 + 1, y0);
        let h01 = self.point(x0, y0 + 1);
        let h11 = self.point(x0 + 1, y0 + 1);
        let bottom = h00 + (h10 - h00) * fx;
        let top = h01 + (h11 - h01) * fx;
        bottom + (top - bottom) * fy
    }

    /// Where `ray` first meets the terrain within `max_t`: marched in
    /// steps of `step`, then the crossing bisected.
    pub fn intersect(&self, ray: &Ray, max_t: f32, step: f32) -> Option<Vec3> {
        let above = |t: f32| {
            let p = ray.at(t);
            p[2] - self.at(p[0], p[1])
        };
        if above(0.0) < 0.0 {
            return None;
        }
        let mut t0 = 0.0;
        let mut t = step;
        while t <= max_t + step {
            if above(t) <= 0.0 {
                let (mut lo, mut hi) = (t0, t);
                for _ in 0..24 {
                    let mid = (lo + hi) / 2.0;
                    if above(mid) > 0.0 {
                        lo = mid;
                    } else {
                        hi = mid;
                    }
                }
                let p = ray.at(hi);
                return Some([p[0], p[1], self.at(p[0], p[1])]);
            }
            t0 = t;
            t += step;
        }
        None
    }
}

/// The nearer distance at which `ray` meets the sphere, if it does.
pub fn ray_sphere(ray: &Ray, center: Vec3, radius: f32) -> Option<f32> {
    let oc = sub(ray.origin, center);
    let b = dot(oc, ray.dir);
    let c = dot(oc, oc) - radius * radius;
    let disc = b * b - c;
    if disc < 0.0 {
        return None;
    }
    let root = disc.sqrt();
    let t = -b - root;
    if t >= 0.0 {
        Some(t)
    } else if -b + root >= 0.0 {
        Some(0.0)
    } else {
        None
    }
}

/// The nearer distance at which `ray` meets an upright box: its base's
/// centre at `base`, half extents `half` along and across `angle` (about
/// z), and `height` tall.
pub fn ray_box(ray: &Ray, base: Vec3, half: [f32; 2], height: f32, angle: f32) -> Option<f32> {
    let (s, c) = angle.sin_cos();
    let local = |v: Vec3| [v[0] * c + v[1] * s, -v[0] * s + v[1] * c, v[2]];
    let origin = local(sub(ray.origin, base));
    let dir = local(ray.dir);
    let low = [-half[0], -half[1], 0.0];
    let high = [half[0], half[1], height];
    let (mut near, mut far) = (0.0f32, f32::MAX);
    for i in 0..3 {
        if dir[i].abs() < 1e-9 {
            if origin[i] < low[i] || origin[i] > high[i] {
                return None;
            }
            continue;
        }
        let (a, b) = (
            (low[i] - origin[i]) / dir[i],
            (high[i] - origin[i]) / dir[i],
        );
        near = near.max(a.min(b));
        far = far.min(a.max(b));
        if near > far {
            return None;
        }
    }
    Some(near)
}

/// The index of the sphere `ray` meets first, among `(center, radius)`
/// spheres, with its distance.
#[cfg(test)]
pub fn pick_sphere(
    ray: &Ray,
    spheres: impl IntoIterator<Item = (Vec3, f32)>,
) -> Option<(usize, f32)> {
    spheres
        .into_iter()
        .enumerate()
        .filter_map(|(i, (c, r))| ray_sphere(ray, c, r).map(|t| (i, t)))
        .min_by(|a, b| a.1.total_cmp(&b.1))
}

/// Whether pixel `p` lies in the rectangle with corners `a` and `b`.
pub fn in_rect(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> bool {
    let (x0, x1) = (a[0].min(b[0]), a[0].max(b[0]));
    let (y0, y1) = (a[1].min(b[1]), a[1].max(b[1]));
    (x0..=x1).contains(&p[0]) && (y0..=y1).contains(&p[1])
}

/// The points of `points` that project into the rectangle `a`-`b`.
pub fn box_select(view: &View, a: [f32; 2], b: [f32; 2], points: &[Vec3]) -> Vec<usize> {
    points
        .iter()
        .enumerate()
        .filter(|(_, p)| view.project(**p).is_some_and(|px| in_rect(a, b, px)))
        .map(|(i, _)| i)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ray_meets_a_turned_box_only_over_its_footprint() {
        let down = |x: f32, y: f32| Ray {
            origin: [x, y, 100.0],
            dir: [0.0, 0.0, -1.0],
        };
        // 40 long and 10 wide, turned a quarter: long along y.
        let quarter = std::f32::consts::FRAC_PI_2;
        let hit = |x, y| ray_box(&down(x, y), [0.0, 0.0, 0.0], [20.0, 5.0], 30.0, quarter);
        assert_eq!(hit(0.0, 15.0), Some(70.0));
        assert_eq!(hit(15.0, 0.0), None);
        // A sphere of the same reach would have taken both.
        assert!(ray_sphere(&down(15.0, 0.0), [0.0, 0.0, 15.0], 20.0).is_some());
    }

    #[test]
    fn the_axis_aligned_region_puts_the_corners_on_the_ground_plane_with_retails_overscan() {
        // Looking north and down at 45 degrees with a 60 degree field of
        // view: the far corners meet z = 0 at x = +-193.185, y = 273.205,
        // the near ones at x = +-51.764, y = -73.205; then 75 overscan
        // round, and 60 more at low y.
        let view = View {
            eye: [0.0, -100.0, 100.0],
            target: [0.0, 0.0, 0.0],
            hfov: 60f32.to_radians(),
            width: 100.0,
            height: 100.0,
        };
        let r = view.axis_aligned_region();
        let want = [-268.185, -208.205, 268.185, 348.205];
        for (got, want) in r.iter().zip(want) {
            assert!((got - want).abs() < 0.01, "{r:?}");
        }
    }
    use crate::render3d::{look_at, mul, perspective};

    fn view() -> View {
        View {
            eye: [100.0, -200.0, 300.0],
            target: [100.0, 100.0, 10.0],
            hfov: 50f32.to_radians(),
            width: 1280.0,
            height: 800.0,
        }
    }

    fn flat(h: f32) -> HeightGrid {
        HeightGrid {
            width: 64,
            height: 64,
            border: 2,
            heights: vec![h; 64 * 64],
        }
    }

    /// A slope rising 2 units per grid step along x.
    fn slope() -> HeightGrid {
        let mut heights = Vec::new();
        for _y in 0..64 {
            for x in 0..64 {
                heights.push(x as f32 * 2.0);
            }
        }
        HeightGrid {
            width: 64,
            height: 64,
            border: 2,
            heights,
        }
    }

    #[test]
    fn centre_ray_hits_the_target_on_flat_ground() {
        let v = view();
        let ray = v.ray(v.width / 2.0, v.height / 2.0);
        let hit = flat(10.0).intersect(&ray, 5000.0, 2.0).expect("a hit");
        for (h, t) in hit.iter().zip(v.target) {
            assert!((h - t).abs() < 0.05, "{hit:?}");
        }
    }

    #[test]
    fn ray_meets_sloped_terrain_on_its_surface() {
        let v = view();
        let grid = slope();
        let ray = v.ray(300.0, 500.0);
        let hit = grid.intersect(&ray, 5000.0, 2.0).expect("a hit");
        assert!((hit[2] - grid.at(hit[0], hit[1])).abs() < 1e-3);
        // The hit is on the ray.
        let d = sub(hit, ray.origin);
        let along = dot(d, ray.dir);
        let off = sub(d, ray.dir.map(|c| c * along));
        assert!(dot(off, off).sqrt() < 0.05, "{hit:?}");
        // At (x = 0) the grid height is the border's: 2 steps of 2.
        assert!((grid.at(0.0, 0.0) - 4.0).abs() < 1e-5);
        assert!((grid.at(5.0, 0.0) - 5.0).abs() < 1e-5);
    }

    #[test]
    fn ray_from_below_the_terrain_misses() {
        let v = View {
            eye: [0.0, 0.0, 5.0],
            ..view()
        };
        assert!(flat(10.0)
            .intersect(&v.ray(640.0, 400.0), 5000.0, 2.0)
            .is_none());
    }

    #[test]
    fn projection_matches_the_renderers_matrix() {
        let v = view();
        let vp = mul(
            &perspective(v.hfov, v.width / v.height, 2.0, 5000.0),
            &look_at(v.eye, v.target, [0.0, 0.0, 1.0]),
        );
        for p in [
            [100.0, 100.0, 10.0],
            [40.0, 160.0, 0.0],
            [180.0, 20.0, 50.0],
        ] {
            let clip: Vec<f32> = (0..4)
                .map(|r| (0..3).map(|c| vp[c * 4 + r] * p[c]).sum::<f32>() + vp[12 + r])
                .collect();
            let ndc = [clip[0] / clip[3], clip[1] / clip[3]];
            let expected = [
                (ndc[0] + 1.0) / 2.0 * v.width,
                (1.0 - ndc[1]) / 2.0 * v.height,
            ];
            let got = v.project(p).expect("in front");
            assert!((got[0] - expected[0]).abs() < 0.05, "{got:?} {expected:?}");
            assert!((got[1] - expected[1]).abs() < 0.05, "{got:?} {expected:?}");
        }
    }

    #[test]
    fn the_ray_through_a_projected_point_passes_through_it() {
        let v = view();
        let p = [60.0, 140.0, 25.0];
        let px = v.project(p).expect("in front");
        let ray = v.ray(px[0], px[1]);
        let t = ray_sphere(&ray, p, 0.1).expect("through the point");
        assert!(t > 0.0);
    }

    #[test]
    fn box_select_takes_the_points_inside_the_rectangle() {
        let v = view();
        let points = [
            [100.0, 100.0, 10.0],  // the screen centre
            [90.0, 105.0, 10.0],   // just beside it
            [400.0, 100.0, 10.0],  // far right, off the box
            [100.0, -300.0, 10.0], // behind the camera
        ];
        let centre = [v.width / 2.0, v.height / 2.0];
        let a = [centre[0] - 100.0, centre[1] - 100.0];
        let b = [centre[0] + 100.0, centre[1] + 100.0];
        assert_eq!(box_select(&v, a, b, &points), vec![0, 1]);
        // The corners may come in either order.
        assert_eq!(box_select(&v, b, a, &points), vec![0, 1]);
    }

    #[test]
    fn the_nearest_sphere_is_picked() {
        let ray = Ray {
            origin: [0.0, 0.0, 0.0],
            dir: [1.0, 0.0, 0.0],
        };
        let spheres = [
            ([50.0, 0.0, 0.0], 5.0),
            ([20.0, 1.0, 0.0], 3.0),
            ([10.0, 20.0, 0.0], 3.0),
        ];
        assert_eq!(pick_sphere(&ray, spheres).map(|(i, _)| i), Some(1));
        assert!(ray_sphere(&ray, [-20.0, 0.0, 0.0], 3.0).is_none());
    }
}
