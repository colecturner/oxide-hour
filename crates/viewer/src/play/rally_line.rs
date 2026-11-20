//! A selected building's rally line, as `W3DWaypointBuffer::drawWaypoints`
//! draws it outside waypoint mode: from the exit (the door) to the natural
//! rally point in front of it, around the footprint's corner nearest the
//! rally point (and the far corner too, when the rally point lies behind
//! the building), then out to the rally point. A node (`SCMNode`) marks
//! each corner and the natural rally point.

use crate::picking::Vec3;
use iron_dunes_data::module::ModuleData;
use iron_dunes_logic::module::ModuleKind;
use iron_dunes_logic::object::{NewObjectContext, ObjectList};

/// One rally line: its points and its nodes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RallyLine {
    pub points: Vec<Vec3>,
    pub nodes: Vec<Vec3>,
}

/// `Coord3D::length`.
fn length(v: Vec3) -> f32 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

/// `Coord3D::normalize`: unchanged when zero.
fn normalize(v: Vec3) -> Vec3 {
    let len = length(v);
    if len == 0.0 {
        v
    } else {
        [v[0] / len, v[1] / len, v[2] / len]
    }
}

/// `Matrix3D::Transform_Vector` of a model-space point by the object's
/// transform.
fn transform(rows: &crate::models::Rows, p: Vec3) -> Vec3 {
    [0, 1, 2].map(|i| rows[i][0] * p[0] + rows[i][1] * p[1] + rows[i][2] * p[2] + rows[i][3])
}

/// The exit interface's door and natural rally point (without the extra
/// offset), as `Object::getObjectExitInterface` finds it: the first
/// behavior with an update exit. `None` when the interface has no natural
/// rally point (a spawn point or flight deck exit), which draws no line.
///
/// With no update exit, the contain's exit is taken: `OpenContain` has no
/// door (the object's position) and, without exit paths, its position as
/// the natural rally point. Its `ExitEnd` bone for contains with exit paths
/// is not ported; the position stands in for it.
fn exit_points(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
) -> Option<(Vec3, Vec3)> {
    let o = &list.objects[object];
    let things = ctx.things;
    let rows = crate::effects::object_rows(list, object);
    for (module, m) in o.modules.iter().enumerate() {
        let ModuleKind::Behavior(i) = m.kind else {
            continue;
        };
        let nugget = &things.templates[o.template].behavior_modules[i];
        let (create, natural) = match &things.module_data[nugget.data].data {
            ModuleData::DefaultProductionExitUpdate(d) => {
                (d.unit_create_point, d.natural_rally_point)
            }
            ModuleData::QueueProductionExitUpdate(d) => {
                (d.unit_create_point, d.natural_rally_point)
            }
            ModuleData::SupplyCenterProductionExitUpdate(d) => {
                (d.unit_create_point, d.natural_rally_point)
            }
            ModuleData::ParkingPlaceBehavior(_) => {
                // The helipad: door and natural rally point are both its
                // `HeliPark01` bone, else the position.
                let p =
                    iron_dunes_logic::parking_place::get_exit_position(list, ctx, object, module)
                        .ok()
                        .flatten()
                        .unwrap_or(o.position);
                return Some((p, p));
            }
            ModuleData::SpawnPointProductionExitUpdate(_) | ModuleData::FlightDeckBehavior(_) => {
                return None;
            }
            _ => continue,
        };
        let exit = transform(&rows, [create.x, create.y, create.z]);
        let natural = transform(&rows, [natural.x, natural.y, natural.z]);
        return Some((exit, natural));
    }
    Some((o.position, o.position))
}

/// The rally line of `object` to `rally`.
pub fn rally_line(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    rally: Vec3,
) -> Option<RallyLine> {
    let (exit, natural) = exit_points(list, ctx, object)?;
    let o = &list.objects[object];
    let footprint = Footprint {
        center: o.position,
        angle: o.orientation,
        major: o.geometry.major_radius,
        minor: o.geometry.minor_radius,
    };
    Some(rally_path(exit, natural, &footprint, rally))
}

/// The building's footprint the line goes around.
#[derive(Debug, Clone, Copy)]
struct Footprint {
    center: Vec3,
    angle: f32,
    major: f32,
    minor: f32,
}

/// The line from the door `exit` past the natural rally point to `rally`.
fn rally_path(exit: Vec3, natural: Vec3, footprint: &Footprint, rally: Vec3) -> RallyLine {
    let mut line = RallyLine {
        points: vec![exit],
        nodes: Vec::new(),
    };
    // A helipad's natural rally point is its door: no box wrap.
    let box_wrap = natural != exit;
    if box_wrap {
        line.points.push(natural);
    }
    if box_wrap {
        let ctr = footprint.center;
        let nrp_delta = [natural[0] - exit[0], natural[1] - exit[1], 0.0];
        // The quick test: far enough from a point way out the door.
        let mut way_out = normalize(nrp_delta).map(|c| c * 99999.9);
        let way_out_length = length(way_out);
        way_out = [
            way_out[0] + natural[0],
            way_out[1] + natural[1],
            way_out[2] + natural[2],
        ];
        let rally_to_way_out = [
            way_out[0] - rally[0],
            way_out[1] - rally[1],
            way_out[2] - rally[2],
        ];
        if 100.0 + length(rally_to_way_out) > way_out_length {
            let way_out = normalize(way_out);
            let nrp_to_rp = normalize([
                natural[0] - rally[0],
                natural[1] - rally[1],
                natural[2] - rally[2],
            ]);
            let dot = nrp_to_rp[0] * way_out[0] + nrp_to_rp[1] * way_out[1];
            if dot > 0.0 {
                let (c, s) = (footprint.angle.cos(), footprint.angle.sin());
                let (exc, eyc) = (footprint.major * c, footprint.minor * c);
                let (exs, eys) = (footprint.major * s, footprint.minor * s);
                let corners = [
                    [ctr[0] - exc - eys, ctr[1] + eyc - exs],
                    [ctr[0] + exc - eys, ctr[1] + eyc + exs],
                    [ctr[0] + exc + eys, ctr[1] - eyc + exs],
                    [ctr[0] - exc + eys, ctr[1] - eyc - exs],
                ];
                let (mut near, mut far) = (None, None);
                let (mut near_distance, mut far_distance) = (99999.9f32, 99999.9f32);
                for corner in &corners {
                    let to_exit = normalize([exit[0] - corner[0], exit[1] - corner[1], 0.0]);
                    let dot = to_exit[0] * way_out[0] + to_exit[1] * way_out[1];
                    let to_rp = length([rally[0] - corner[0], rally[1] - corner[1], 0.0]);
                    if dot < 0.0 {
                        if to_rp < near_distance {
                            near_distance = to_rp;
                            near = Some(*corner);
                        }
                    } else if to_rp < far_distance {
                        far_distance = to_rp;
                        far = Some(*corner);
                    }
                }
                if let Some(n) = near {
                    let p = [n[0], n[1], ctr[2]];
                    line.nodes.push(p);
                    line.points.push(p);
                    if let Some(f) = far {
                        let first_elbow = normalize([natural[0] - n[0], natural[1] - n[1], 0.0]);
                        let first_to_rp = normalize([n[0] - rally[0], n[1] - rally[1], 0.0]);
                        let dot = first_to_rp[0] * first_elbow[0] + first_to_rp[1] * first_elbow[1];
                        if dot < 0.0 {
                            let p = [f[0], f[1], ctr[2]];
                            line.nodes.push(p);
                            line.points.push(p);
                        }
                    }
                }
            }
        }
    }
    line.points.push(rally);
    line.nodes.push(natural);
    line
}

#[cfg(test)]
mod tests {
    use super::{rally_path, Footprint};

    // A 100 x 60 building at the origin, its door on the +x side.
    const BOX: Footprint = Footprint {
        center: [0.0, 0.0, 0.0],
        angle: 0.0,
        major: 50.0,
        minor: 30.0,
    };
    const EXIT: [f32; 3] = [40.0, 0.0, 0.0];
    const NATURAL: [f32; 3] = [70.0, 0.0, 0.0];

    #[test]
    fn a_rally_point_out_front_is_straight_through_the_natural_point() {
        let line = rally_path(EXIT, NATURAL, &BOX, [300.0, 20.0, 0.0]);
        assert_eq!(line.points, vec![EXIT, NATURAL, [300.0, 20.0, 0.0]]);
        assert_eq!(line.nodes, vec![NATURAL]);
    }

    #[test]
    fn a_rally_point_to_the_side_turns_at_the_door_side_corner_nearest_it() {
        let line = rally_path(EXIT, NATURAL, &BOX, [-20.0, 200.0, 0.0]);
        assert_eq!(
            line.points,
            vec![EXIT, NATURAL, [50.0, 30.0, 0.0], [-20.0, 200.0, 0.0]]
        );
        assert_eq!(line.nodes, vec![[50.0, 30.0, 0.0], NATURAL]);
    }

    #[test]
    fn a_helipad_has_no_box_wrap() {
        let pad = [10.0, 10.0, 0.0];
        let line = rally_path(pad, pad, &BOX, [-300.0, 0.0, 0.0]);
        assert_eq!(line.points, vec![pad, [-300.0, 0.0, 0.0]]);
        assert_eq!(line.nodes, vec![pad]);
    }
}
