//! Treads and track marks: a tank's tread texture scrolling
//! (`W3DTankDraw`), a truck's sounds, and the tracks a moving unit lays
//! (`TerrainTracksRenderObj`).

use super::*;

/// `W3DTruckDraw`'s `m_powerslideSound`: started as a drawn truck starts
/// to powerslide, removed as it stops; or its `m_landingSound`, played
/// once as it lands.
#[derive(Debug, Clone, PartialEq)]
pub struct TruckSound {
    /// `m_landingSound` (played, not kept) rather than the powerslide.
    pub landing: bool,
    pub owner: ObjectId,
    /// The draw module.
    pub module: usize,
    /// The template's `TruckPowerslideSound`, when it has one.
    pub event: Option<Vec<u8>>,
    pub at: [f32; 3],
    pub start: bool,
}

/// A tank draw's tread offsets: `customUVOffset.X` of its left, right and
/// middle `TREADS` sub-objects (all three start at 0 on each new render
/// object, `updateTreadObjects`), and the direction it faced when last
/// drawn turning.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreadUv {
    /// The render object the offsets belong to.
    pub model: u32,
    /// Left, right, middle.
    pub offsets: [f32; 3],
    pub last_direction: [f32; 2],
}

/// The physics a tank draw's tread scrolling reads.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreadMotion {
    /// `getTurning`: 0, or -1 turning right, 1 left.
    pub turning: i8,
    /// `getVelocityMagnitude`.
    pub speed: f32,
    /// `getCurLocomotorSpeed`.
    pub max_speed: f32,
    /// `isMotive`.
    pub motive: bool,
    /// `getUnitDirectionVector2D`.
    pub direction: [f32; 2],
}

impl TreadUv {
    pub fn new(model: u32) -> Self {
        Self {
            model,
            offsets: [0.0; 3],
            // The constructor's `m_lastDirection` (1, 0, 0), kept across
            // render objects.
            last_direction: [1.0, 0.0],
        }
    }

    /// `W3DTankDraw::doDrawModule`'s tread scrolling; `W3DTankTruckDraw`'s
    /// has its drive branch alone (`pivot` false).
    pub fn draw(&mut self, tread: &TreadData, pivot: bool, m: TreadMotion) {
        let rate = tread.animation_rate;
        let wrap = |o: f32| o - o.floor();
        if pivot && m.turning != 0 && m.speed / m.max_speed < tread.pivot_speed_fraction {
            let d = m.direction;
            let angle = d[0] * self.last_direction[0] + d[1] * self.last_direction[1];
            if (1.0 - angle).abs() > 0.00001 {
                // `updateTreadPositions`: the left tread forwards and the
                // right backwards by the delta (negative turning right).
                // A middle tread takes the uninitialised `offset_u` there;
                // it is left as it was.
                let delta = if m.turning < 0 { -rate } else { rate };
                self.offsets[0] = wrap(self.offsets[0] + delta);
                self.offsets[1] = wrap(self.offsets[1] - delta);
            }
            self.last_direction = d;
        } else if m.motive && m.speed / m.max_speed >= tread.drive_speed_fraction {
            for o in &mut self.offsets {
                *o = wrap(*o - rate);
            }
        }
    }
}

/// `computeTrackSpacing` on the pristine model.
pub(super) fn track_width(
    bones: &mut Vec<Rows>,
    ctx: &NewObjectContext<'_>,
    library: &ModelLibrary,
    template: usize,
    model: u32,
) -> f32 {
    let s = asset_scale(ctx, template);
    let root: Rows = [[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]];
    let skeleton = library.skeleton(model);
    bones.clear();
    skeleton.pose(&root, None, &[], bones);
    let at = |name: &[u8]| {
        skeleton
            .bone(name)
            .filter(|&i| i != 0)
            .and_then(|i| bones.get(i))
            .map(|m| [m[0][3], m[1][3], m[2][3]])
    };
    crate::decals::track_spacing(at(b"TREADFX01"), at(b"TREADFX02"))
}

/// Where a track meets the ground under the object: on a bridge, the
/// layer's height raised by `BRIDGE_OFFSET_FACTOR`; else the ground and its
/// normal.
pub(super) fn track_ground(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> crate::decals::Ground {
    let o = &list.objects[index];
    let [x, y, z] = o.position;
    if o.layer != 0 {
        return (
            [x, y, z + crate::decals::BRIDGE_OFFSET_FACTOR],
            [0.0, 0.0, 1.0],
        );
    }
    let h = |x: f32, y: f32| ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    let e = MAP_XY_FACTOR / 2.0;
    let n = [
        h(x - e, y) - h(x + e, y),
        h(x, y - e) - h(x, y + e),
        2.0 * e,
    ];
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    ([x, y, h(x, y)], n.map(|c| c / l))
}

/// `Thing::isSignificantlyAboveTerrain` on the ground layer.
pub(super) fn significantly_above_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> bool {
    let o = &list.objects[index];
    if o.layer != 0 {
        return false;
    }
    let [x, y, z] = o.position;
    let ground = ctx.terrain.map_or(0.0, |t| t.ground_height(x, y));
    z - ground > -(3.0 * 3.0) * ctx.minefield.gravity
}

impl Effects {
    /// A drawable's draw module's tread offsets (left, right, middle), when
    /// it scrolls its treads (`W3DTankDraw`'s material override) and they
    /// belong to `model`, its render object now.
    pub fn tread_offsets(&self, id: ObjectId, module: usize, model: u32) -> Option<[f32; 3]> {
        let t = self.tracked.get(&id)?;
        t.tread_uv
            .iter()
            .find(|(m, u)| *m == module && u.model == model)
            .map(|(_, u)| u.offsets)
    }
}

#[cfg(test)]
mod tread_tests {
    use super::*;

    fn tank(rate: f32) -> TreadData {
        TreadData {
            animation_rate: rate,
            ..TreadData::default()
        }
    }

    fn motion(turning: i8, speed: f32, motive: bool, direction: [f32; 2]) -> TreadMotion {
        TreadMotion {
            turning,
            speed,
            max_speed: 10.0,
            motive,
            direction,
        }
    }

    #[test]
    fn treads_scroll_back_while_driving_fast_enough() {
        let t = tank(0.25);
        let mut u = TreadUv::new(7);
        // Below the drive fraction (0.3 of the locomotor's speed): still.
        u.draw(&t, true, motion(0, 2.9, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0; 3]);
        // Not motive: still.
        u.draw(&t, true, motion(0, 9.0, false, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0; 3]);
        // Every tread back by the rate, wrapped into [0, 1).
        u.draw(&t, true, motion(0, 3.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.75; 3]);
        u.draw(&t, false, motion(1, 9.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.5; 3]);
    }

    #[test]
    fn a_tank_pivoting_slowly_runs_its_treads_against_each_other() {
        let t = tank(0.25);
        let mut u = TreadUv::new(7);
        let turned = [0.0, 1.0];
        // Turning left (positive): the left tread forwards, the right
        // back; the middle keeps its offset.
        u.draw(&t, true, motion(1, 1.0, true, turned));
        assert_eq!(u.offsets, [0.25, 0.75, 0.0]);
        assert_eq!(u.last_direction, turned);
        // No change of direction since the last draw: still.
        u.draw(&t, true, motion(1, 1.0, true, turned));
        assert_eq!(u.offsets, [0.25, 0.75, 0.0]);
        // Turning right.
        u.draw(&t, true, motion(-1, 1.0, true, [1.0, 0.0]));
        assert_eq!(u.offsets, [0.0, 0.0, 0.0]);
        // At the pivot fraction (0.6) it drives instead.
        u.draw(&t, true, motion(1, 6.0, true, turned));
        assert_eq!(u.offsets, [0.75; 3]);
        // A tank truck draw has no pivot branch: turning slowly it drives
        // when fast enough.
        let mut v = TreadUv::new(7);
        v.draw(&t, false, motion(1, 4.0, true, turned));
        assert_eq!(v.offsets, [0.75; 3]);
        assert_eq!(v.last_direction, [1.0, 0.0]);
    }
}
