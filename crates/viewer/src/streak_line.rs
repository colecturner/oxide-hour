//! A `STREAK` particle system's ribbon. `W3DParticleSystemManager::doParticles`
//! hands each streak system with at least two particles to a
//! `StreakLineClass` (W3DParticleSys.cpp:257-298), whose
//! `StreakRendererClass::RenderStreak` (streakRender.cpp:307) draws one
//! camera-facing strip through the particles: each segment is a cylinder of
//! the later point's size as radius, seen from the eye, and adjacent
//! segments' silhouette edges meet in a mitre at each particle.

use crate::render3d::{DecalBlend, DecalVertex};

/// `STREAK_CHUNK_SIZE` (128) plus one: the points one chunk draws, with
/// no subdivision (`SubdivisionLevel` is always 0).
const CHUNK_POINTS: usize = 128 + 1;

/// `parallel_factor`: edge planes this close to parallel are averaged
/// rather than intersected.
const PARALLEL_FACTOR: f32 = 0.9;

/// One streak system's particles in list order (oldest first), as
/// `doParticles` fills its buffers.
#[derive(Debug, Clone, PartialEq)]
pub struct Ribbon {
    pub points: Vec<[f32; 3]>,
    /// Each particle's size, the radius of the segment ending at it.
    pub widths: Vec<f32>,
    /// Each particle's colour and alpha.
    pub colours: Vec<[f32; 4]>,
    /// `Particle::m_personality`: its system's count of particles made
    /// before it. Its parity is the texture's v at that point.
    pub personalities: Vec<u32>,
    pub texture: Option<u32>,
    pub blend: DecalBlend,
}

fn sub(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn add(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn scale(a: [f32; 3], s: f32) -> [f32; 3] {
    a.map(|c| c * s)
}

fn neg(a: [f32; 3]) -> [f32; 3] {
    a.map(|c| -c)
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// `Vector3::Normalize`: a zero vector stays zero.
fn normalize(v: [f32; 3]) -> [f32; 3] {
    let len2 = dot(v, v);
    if len2 != 0.0 {
        scale(v, 1.0 / len2.sqrt())
    } else {
        v
    }
}

/// `Equal_Within_Epsilon`.
fn equal_within(a: [f32; 3], b: [f32; 3], epsilon: f32) -> bool {
    (0..3).all(|i| (a[i] - b[i]).abs() < epsilon)
}

/// `DX8Wrapper::Convert_Color_Clamp`'s clamp.
fn clamp_colour(c: [f32; 4]) -> [f32; 4] {
    c.map(|v| v.clamp(0.0, 1.0))
}

/// The edge line where two segments' edge planes meet at `midpoint`
/// (`RenderStreak`'s intersection calculation).
fn edge_direction(prev: [f32; 3], next: [f32; 3], midpoint: [f32; 3]) -> [f32; 3] {
    let vdp = dot(prev, next);
    if vdp.abs() < PARALLEL_FACTOR {
        let d = normalize(cross(prev, next));
        if dot(d, midpoint) < 0.0 {
            neg(d)
        } else {
            d
        }
    } else {
        let pl = normalize(if vdp > 0.0 {
            add(prev, next)
        } else {
            sub(prev, next)
        });
        normalize(sub(midpoint, scale(pl, dot(pl, midpoint))))
    }
}

/// The ribbon's triangles in world space, three corners each, seen from
/// `eye`. Each chunk of up to 129 points is drawn on its own, the last
/// point of one being the first of the next. As in retail, the widths,
/// colours and personalities are read from the start of the arrays in
/// every chunk, not from the chunk's own points.
///
/// Not ported: the intersection merging (`MERGE_INTERSECTIONS`), which
/// folds the vertices of a segment shorter than its own width. The mitres
/// are kept as they are.
pub fn triangles(r: &Ribbon, eye: [f32; 3]) -> Vec<DecalVertex> {
    let num_points = r.points.len();
    let mut out = Vec::new();
    if num_points < 2
        || r.widths.len() < num_points
        || r.colours.len() < num_points
        || r.personalities.len() < num_points
    {
        return out;
    }
    let mut chunk = 0;
    while chunk < num_points - 1 {
        let count = (num_points - chunk).min(CHUNK_POINTS);
        // Eye space up to a rotation, which no step below depends on.
        let mut pts: Vec<[f32; 3]> = r.points[chunk..chunk + count]
            .iter()
            .map(|&p| sub(p, eye))
            .collect();
        // Each segment's top and bottom edge planes through the eye.
        let mut edges = vec![[[0.0f32; 3]; 2]; count];
        let mut switch_edges = false;
        for s in 1..count {
            let radius = r.widths[s];
            let curr = pts[s - 1];
            if equal_within(curr, pts[s], 0.0001) {
                pts[s][0] += 0.001;
            }
            let next = pts[s];
            let segdir = normalize(sub(next, curr));
            let nearest = add(curr, scale(segdir, -dot(segdir, curr)));
            let offset = normalize(cross(segdir, nearest));
            let top = add(curr, scale(offset, radius));
            let bottom = add(curr, scale(offset, -radius));
            let top_normal = normalize(cross(top, segdir));
            let bottom_normal = normalize(cross(segdir, bottom));
            if s > 1 {
                let prev_plane = normalize(cross(pts[s - 2], curr));
                let curr_plane = normalize(cross(curr, next));
                if dot(prev_plane, curr_plane) < 0.0 {
                    switch_edges = !switch_edges;
                }
            }
            edges[s] = if switch_edges {
                [neg(bottom_normal), neg(top_normal)]
            } else {
                [top_normal, bottom_normal]
            };
        }
        // Each point's top and bottom edge lines and texture v: the end
        // points take their segment's own edges and v 0.
        let mut lines = Vec::with_capacity(count);
        for k in 0..count {
            let point = pts[k];
            let (dirs, v) = if k == 0 || k == count - 1 {
                let plane = edges[if k == 0 { 1 } else { count - 1 }];
                let dirs = plane.map(|e| normalize(sub(point, scale(e, dot(e, point)))));
                (dirs, 0.0)
            } else {
                let dirs = [0, 1].map(|e| edge_direction(edges[k][e], edges[k + 1][e], point));
                (dirs, (r.personalities[k + 1] & 1) as f32)
            };
            lines.push((dirs, v));
        }
        let vertex = |k: usize, edge: usize| {
            let d = lines[k].0[edge];
            DecalVertex {
                pos: add(scale(d, dot(pts[k], d)), eye),
                uv: [edge as f32, lines[k].1],
                colour: clamp_colour(r.colours[k]),
            }
        };
        for k in 0..count - 1 {
            let (t0, b0) = (vertex(k, 0), vertex(k, 1));
            let (t1, b1) = (vertex(k + 1, 0), vertex(k + 1, 1));
            out.extend([t0, b0, t1, b0, b1, t1]);
        }
        chunk += CHUNK_POINTS - 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ribbon(points: Vec<[f32; 3]>, width: f32) -> Ribbon {
        let n = points.len();
        Ribbon {
            points,
            widths: vec![width; n],
            colours: vec![[1.0, 0.5, 0.25, 0.75]; n],
            personalities: (0..n as u32).collect(),
            texture: None,
            blend: DecalBlend::Additive,
        }
    }

    /// A straight streak across the view is a band twice each particle's
    /// size wide, centred on the particles, two triangles a segment.
    #[test]
    fn a_straight_streak_is_a_band_of_twice_the_size() {
        let r = ribbon(
            vec![[-10.0, 0.0, 0.0], [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            2.0,
        );
        let tris = triangles(&r, [0.0, -100.0, 0.0]);
        assert_eq!(tris.len(), 12);
        // Each corner is the point of its edge line through the eye
        // nearest the particle, so perspective moves it slightly.
        for v in &tris {
            assert!(v.pos[1].abs() < 0.05, "{v:?}");
            assert!((v.pos[2].abs() - 2.0).abs() < 0.01, "{v:?}");
            assert_eq!(v.colour, [1.0, 0.5, 0.25, 0.75]);
        }
        // The ends' v is 0; the middle point's is its personality's
        // successor's parity (personality 2: v 0).
        assert!(tris.iter().all(|v| v.uv[1] == 0.0));
        // u runs across the band: 0 on the top edge, 1 on the bottom.
        let tops: Vec<f32> = tris
            .iter()
            .filter(|v| v.uv[0] == 0.0)
            .map(|v| v.pos[2])
            .collect();
        let bottoms: Vec<f32> = tris
            .iter()
            .filter(|v| v.uv[0] == 1.0)
            .map(|v| v.pos[2])
            .collect();
        assert!(tops.iter().all(|&z| z.signum() == tops[0].signum()));
        assert!(bottoms.iter().all(|&z| z.signum() == -tops[0].signum()));
    }

    /// A middle point's v is the parity of the next point's personality
    /// (`personalities[intersectionIndex]`, one past the point).
    #[test]
    fn a_middle_points_v_is_the_next_personalitys_parity() {
        let mut r = ribbon(
            vec![[-10.0, 0.0, 0.0], [0.0, 0.0, 0.0], [10.0, 0.0, 0.0]],
            1.0,
        );
        r.personalities = vec![4, 6, 7];
        let tris = triangles(&r, [0.0, -100.0, 0.0]);
        let middle: Vec<f32> = tris
            .iter()
            .filter(|v| v.pos[0].abs() < 1e-3)
            .map(|v| v.uv[1])
            .collect();
        assert!(!middle.is_empty());
        assert!(middle.iter().all(|&v| v == 1.0), "{middle:?}");
    }

    /// One particle draws no streak (retail draws it as a point instead).
    #[test]
    fn one_point_draws_no_streak() {
        assert!(triangles(&ribbon(vec![[0.0; 3]], 1.0), [0.0, -10.0, 0.0]).is_empty());
    }

    /// Past 129 points the line is drawn in chunks sharing their end point.
    #[test]
    fn long_streaks_chunk_at_129_points() {
        let points: Vec<[f32; 3]> = (0..200).map(|i| [i as f32, 0.0, 0.0]).collect();
        let tris = triangles(&ribbon(points, 1.0), [100.0, -500.0, 0.0]);
        // 128 segments in the first chunk, 71 in the second.
        assert_eq!(tris.len(), (128 + 71) * 6);
    }
}
