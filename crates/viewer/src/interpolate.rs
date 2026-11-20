//! Draw-rate interpolation of the posed models between logic frames.
//!
//! The logic runs at retail's 30 frames a second (times the game speed) on
//! its own thread, and the window redraws at the display's rate. Retail
//! draws each logic frame's poses until the next one; this client, an
//! improvement beyond retail, blends every bone's bone-to-world transform
//! between the last two snapshots it received, so motion and animation
//! are smooth at 60 or 144 Hz. It only reads the snapshots: the logic, its
//! CRC and its saves never see it, and the lockstep's timing is untouched.
//!
//! A draw shows the previous snapshot's pose moved towards the newest by
//! the time since the newest arrived over the measured interval between
//! snapshots, so the picture runs at most one logic frame behind the
//! newest snapshot (input still reaches the logic at once). When the next
//! snapshot is late (a LAN stall, a pause) the blend reaches the newest
//! pose and holds it. Objects that just appeared, models that change, and
//! bones that jump further than a fast unit moves (a teleport, a respawn,
//! a model swap) snap to the newest pose.

use std::collections::HashMap;
#[cfg(test)]
use std::time::Duration;
use std::time::Instant;

use crate::models::{ModelInstance, Rows};

/// A bone that moves further than this many world units in one logic frame
/// snaps instead of sliding (the fastest jets fly about 20 a frame).
const TELEPORT_PER_FRAME: f32 = 60.0;

/// Whether interpolation is on: `OXIDE_HOUR_INTERPOLATE=0` or the play
/// command's `--no-interpolate` turn it off; scripted and capture runs keep
/// the logic frame's exact pose unless `OXIDE_HOUR_INTERPOLATE=1` forces it.
pub(crate) fn wanted(scripted: bool, flag_off: bool) -> bool {
    match oxide_hour_core::env::var("OXIDE_HOUR_INTERPOLATE")
        .ok()
        .as_deref()
    {
        Some("0") => false,
        Some("1") => !flag_off,
        _ => !flag_off && !scripted,
    }
}

/// One snapshot's pose: each drawn model's bones by who draws them.
struct Pose {
    frame: u32,
    /// (object index, model, occurrence) to the first bone and the count.
    ranges: HashMap<(usize, u32, u32), (u32, u32)>,
    palette: Vec<Rows>,
}

impl Pose {
    fn new(frame: u32, models: &[ModelInstance], owners: &[usize], palette: &[Rows]) -> Self {
        // The models the logic's objects draw come first, one owner each;
        // several meshes of one object can share a pose (one bone base).
        let mut bases: Vec<u32> = models[..owners.len().min(models.len())]
            .iter()
            .map(|m| m.bone_base)
            .collect();
        bases.sort_unstable();
        bases.dedup();
        let end_of = |base: u32| {
            let next = bases.partition_point(|&b| b <= base);
            bases
                .get(next)
                .copied()
                .unwrap_or(palette.len() as u32)
                .min(palette.len() as u32)
        };
        let mut seen: HashMap<(usize, u32), u32> = HashMap::new();
        let mut done: HashMap<u32, ()> = HashMap::new();
        let mut ranges = HashMap::new();
        for (m, &owner) in models.iter().zip(owners) {
            if done.insert(m.bone_base, ()).is_some() {
                continue;
            }
            let k = seen.entry((owner, m.model)).or_insert(0);
            let count = end_of(m.bone_base).saturating_sub(m.bone_base);
            ranges.insert((owner, m.model, *k), (m.bone_base, count));
            *k += 1;
        }
        Self {
            frame,
            ranges,
            palette: palette.to_vec(),
        }
    }
}

/// The last two snapshots' poses and when the newest arrived.
pub(crate) struct Interpolator {
    pub(crate) enabled: bool,
    prev: Option<Pose>,
    cur: Option<Pose>,
    arrived: Instant,
    /// The measured time between snapshots (an average).
    period: f32,
    /// Draws that showed a blended pose, for the game report.
    pub(crate) blended_draws: u32,
}

impl Interpolator {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            prev: None,
            cur: None,
            arrived: Instant::now(),
            period: 1.0 / 30.0,
            blended_draws: 0,
        }
    }

    /// A new snapshot reached the window.
    pub(crate) fn snapshot(
        &mut self,
        frame: u32,
        models: &[ModelInstance],
        owners: &[usize],
        palette: &[Rows],
        now: Instant,
    ) {
        if !self.enabled {
            return;
        }
        let pose = Pose::new(frame, models, owners, palette);
        match &self.cur {
            // A load or a restart went back in time: nothing to blend from.
            Some(cur) if frame <= cur.frame => self.prev = None,
            Some(_) => {
                let gap = now.duration_since(self.arrived).as_secs_f32();
                // A stall's gap would make the next blends crawl.
                if gap < 0.25 {
                    self.period = self.period * 0.8 + gap.max(1.0 / 480.0) * 0.2;
                }
                self.prev = self.cur.take();
            }
            None => self.prev = None,
        }
        self.cur = Some(pose);
        self.arrived = now;
    }

    /// How far a draw at `now` is from the previous pose to the newest.
    fn alpha(&self, now: Instant) -> f32 {
        let since = now.saturating_duration_since(self.arrived);
        (since.as_secs_f32() / self.period.max(1e-3)).clamp(0.0, 1.0)
    }

    /// The blended palette for a draw at `now`, or `None` when the newest
    /// pose is the one to draw.
    pub(crate) fn blend(&mut self, now: Instant) -> Option<Vec<Rows>> {
        let (Some(prev), Some(cur)) = (&self.prev, &self.cur) else {
            return None;
        };
        if !self.enabled {
            return None;
        }
        let alpha = self.alpha(now);
        if alpha >= 1.0 {
            return None;
        }
        let frames = cur.frame.saturating_sub(prev.frame).max(1) as f32;
        let limit = TELEPORT_PER_FRAME * frames;
        let mut out = cur.palette.clone();
        for (key, &(base, count)) in &cur.ranges {
            let Some(&(pbase, pcount)) = prev.ranges.get(key) else {
                continue;
            };
            if pcount != count {
                continue;
            }
            let (b, p) = (base as usize, pbase as usize);
            let n = count as usize;
            let (Some(now_bones), Some(old_bones)) =
                (cur.palette.get(b..b + n), prev.palette.get(p..p + n))
            else {
                continue;
            };
            let jumped = now_bones.iter().zip(old_bones).any(|(a, o)| {
                let d = [a[0][3] - o[0][3], a[1][3] - o[1][3], a[2][3] - o[2][3]];
                (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt() > limit
            });
            if jumped {
                continue;
            }
            for (i, (a, o)) in now_bones.iter().zip(old_bones).enumerate() {
                out[b + i] = blend_rows(o, a, alpha);
            }
        }
        self.blended_draws += 1;
        Some(out)
    }

    /// Time until the blend reaches the newest pose (for tests).
    #[cfg(test)]
    fn remaining(&self, now: Instant) -> Duration {
        let total = Duration::from_secs_f32(self.period);
        total.saturating_sub(now.saturating_duration_since(self.arrived))
    }
}

/// Blends two affine transforms: the translation linearly, the rotation by
/// a quaternion slerp and each axis's scale linearly. A mirrored or
/// degenerate transform blends element by element.
pub(crate) fn blend_rows(a: &Rows, b: &Rows, t: f32) -> Rows {
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    let mut out = *b;
    for r in 0..3 {
        out[r][3] = lerp(a[r][3], b[r][3]);
    }
    let split = |m: &Rows| -> Option<([f32; 3], [[f32; 3]; 3])> {
        let mut s = [0.0f32; 3];
        let mut r = [[0.0f32; 3]; 3];
        for c in 0..3 {
            s[c] = (m[0][c] * m[0][c] + m[1][c] * m[1][c] + m[2][c] * m[2][c]).sqrt();
            if s[c] < 1e-6 {
                return None;
            }
            for row in 0..3 {
                r[row][c] = m[row][c] / s[c];
            }
        }
        let det = r[0][0] * (r[1][1] * r[2][2] - r[1][2] * r[2][1])
            - r[0][1] * (r[1][0] * r[2][2] - r[1][2] * r[2][0])
            + r[0][2] * (r[1][0] * r[2][1] - r[1][1] * r[2][0]);
        (det > 0.5).then_some((s, r))
    };
    match (split(a), split(b)) {
        (Some((sa, ra)), Some((sb, rb))) => {
            let q = slerp(quat(&ra), quat(&rb), t);
            let r = matrix(q);
            for c in 0..3 {
                let s = lerp(sa[c], sb[c]);
                for row in 0..3 {
                    out[row][c] = r[row][c] * s;
                }
            }
        }
        _ => {
            for row in 0..3 {
                for c in 0..3 {
                    out[row][c] = lerp(a[row][c], b[row][c]);
                }
            }
        }
    }
    out
}

/// A rotation matrix's quaternion (x, y, z, w).
fn quat(m: &[[f32; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            0.25 * s,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).sqrt() * 2.0;
        [
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).sqrt() * 2.0;
        [
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        ]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).sqrt() * 2.0;
        [
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
            (m[1][0] - m[0][1]) / s,
        ]
    };
    normalize(q)
}

fn normalize(q: [f32; 4]) -> [f32; 4] {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if n < 1e-12 {
        [0.0, 0.0, 0.0, 1.0]
    } else {
        [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
    }
}

fn slerp(a: [f32; 4], mut b: [f32; 4], t: f32) -> [f32; 4] {
    let mut dot = a[0] * b[0] + a[1] * b[1] + a[2] * b[2] + a[3] * b[3];
    if dot < 0.0 {
        b = [-b[0], -b[1], -b[2], -b[3]];
        dot = -dot;
    }
    if dot > 0.9995 {
        return normalize([
            a[0] + (b[0] - a[0]) * t,
            a[1] + (b[1] - a[1]) * t,
            a[2] + (b[2] - a[2]) * t,
            a[3] + (b[3] - a[3]) * t,
        ]);
    }
    let theta = dot.clamp(-1.0, 1.0).acos();
    let sin = theta.sin();
    let (wa, wb) = (((1.0 - t) * theta).sin() / sin, (t * theta).sin() / sin);
    [
        a[0] * wa + b[0] * wb,
        a[1] * wa + b[1] * wb,
        a[2] * wa + b[2] * wb,
        a[3] * wa + b[3] * wb,
    ]
}

fn matrix(q: [f32; 4]) -> [[f32; 3]; 3] {
    let [x, y, z, w] = q;
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - z * w),
            2.0 * (x * z + y * w),
        ],
        [
            2.0 * (x * y + z * w),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - x * w),
        ],
        [
            2.0 * (x * z - y * w),
            2.0 * (y * z + x * w),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn yaw(angle: f32, at: [f32; 3], scale: f32) -> Rows {
        let (s, c) = angle.sin_cos();
        [
            [c * scale, -s * scale, 0.0, at[0]],
            [s * scale, c * scale, 0.0, at[1]],
            [0.0, 0.0, scale, at[2]],
        ]
    }

    fn close(a: &Rows, b: &Rows) -> bool {
        a.iter()
            .flatten()
            .zip(b.iter().flatten())
            .all(|(x, y)| (x - y).abs() < 1e-4)
    }

    fn instance(model: u32, bone_base: u32) -> ModelInstance {
        ModelInstance {
            model,
            bone_base,
            house: [0.0; 3],
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            treads: None,
            infantry: false,
        }
    }

    #[test]
    fn a_blend_turns_and_moves_halfway() {
        let a = yaw(0.0, [0.0, 0.0, 0.0], 1.0);
        let b = yaw(1.0, [10.0, 20.0, 2.0], 1.0);
        let half = blend_rows(&a, &b, 0.5);
        assert!(close(&half, &yaw(0.5, [5.0, 10.0, 1.0], 1.0)));
        assert!(close(&blend_rows(&a, &b, 0.0), &a));
        assert!(close(&blend_rows(&a, &b, 1.0), &b));
    }

    #[test]
    fn a_blend_keeps_a_scaled_bones_scale() {
        let a = yaw(0.2, [0.0; 3], 2.0);
        let b = yaw(0.4, [0.0; 3], 3.0);
        assert!(close(&blend_rows(&a, &b, 0.5), &yaw(0.3, [0.0; 3], 2.5)));
    }

    #[test]
    fn a_draw_blends_from_the_previous_snapshot_and_holds_the_newest() {
        let start = Instant::now();
        let mut i = Interpolator::new(true);
        let models = [instance(7, 0)];
        i.snapshot(10, &models, &[3], &[yaw(0.0, [0.0; 3], 1.0)], start);
        let next = start + Duration::from_millis(33);
        i.snapshot(11, &models, &[3], &[yaw(0.0, [6.0, 0.0, 0.0], 1.0)], next);
        // Right after the newest arrived, the previous pose is drawn.
        let at = i.blend(next).unwrap();
        assert!((at[0][0][3] - 0.0).abs() < 1e-4);
        // Part way, part of the move.
        let mid = i.blend(next + i.remaining(next) / 2).unwrap();
        assert!(mid[0][0][3] > 2.0 && mid[0][0][3] < 4.0);
        // A late next snapshot holds the newest pose.
        assert!(i.blend(next + Duration::from_secs(1)).is_none());
    }

    #[test]
    fn a_teleport_or_a_new_object_snaps() {
        let start = Instant::now();
        let mut i = Interpolator::new(true);
        i.snapshot(
            1,
            &[instance(7, 0)],
            &[3],
            &[yaw(0.0, [0.0; 3], 1.0)],
            start,
        );
        let models = [instance(7, 0), instance(8, 1)];
        let palette = [
            yaw(0.0, [500.0, 0.0, 0.0], 1.0),
            yaw(0.0, [9.0, 9.0, 0.0], 1.0),
        ];
        let next = start + Duration::from_millis(33);
        i.snapshot(2, &models, &[3, 4], &palette, next);
        let drawn = i.blend(next).unwrap();
        assert!(close(&drawn[0], &palette[0]));
        assert!(close(&drawn[1], &palette[1]));
    }

    #[test]
    fn going_back_in_time_or_switching_off_draws_the_newest() {
        let start = Instant::now();
        let mut i = Interpolator::new(true);
        let models = [instance(7, 0)];
        i.snapshot(5, &models, &[3], &[yaw(0.0, [0.0; 3], 1.0)], start);
        i.snapshot(2, &models, &[3], &[yaw(0.0, [5.0, 0.0, 0.0], 1.0)], start);
        assert!(i.blend(start).is_none());
        let mut off = Interpolator::new(false);
        off.snapshot(1, &models, &[3], &[yaw(0.0, [0.0; 3], 1.0)], start);
        off.snapshot(2, &models, &[3], &[yaw(0.0, [5.0, 0.0, 0.0], 1.0)], start);
        assert!(off.blend(start).is_none());
    }
}
