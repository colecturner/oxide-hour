//! `play`'s build placement, as `InGameUI::handleBuildPlacements` and
//! `PlaceEventTranslator` do it: the structure follows the mouse on the
//! terrain at its `PlacementViewAngle`, a press anchors it and dragging
//! turns it (the wheel turns it too), and it is tinted by
//! `BuildAssistant::isLocationLegalToBuild` with the cursor's options. A
//! release on a legal site sends `MSG_DOZER_CONSTRUCT(templateID, location,
//! angle)`.
//!
//! The window asks; the worker answers with the logic's own legality test
//! (read-only, through `iron_dunes_logic::client`) and the ghost's models.

use crate::models::{ModelInstance, ModelLibrary, Rows, Shown};
use iron_dunes_data::thing::GEOMETRY_NAMES;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::art::orientation_rotation;
use iron_dunes_logic::client;
use iron_dunes_logic::object::{NewObjectContext, ObjectId, ObjectList};

/// What the window is placing.
#[derive(Debug, Clone, PartialEq)]
pub struct Placement {
    pub plan: usize,
    pub template_id: u16,
    pub builder: ObjectId,
    pub angle: f32,
    /// Where a press anchored it.
    pub anchor: Option<[f32; 3]>,
    /// The site under the mouse (or the anchor).
    pub at: Option<[f32; 3]>,
}

impl Placement {
    pub fn new(plan: usize, template_id: u16, builder: ObjectId, view_angle: f32) -> Self {
        Self {
            plan,
            template_id,
            builder,
            angle: view_angle,
            anchor: None,
            at: None,
        }
    }

    pub fn query(&self) -> Option<Query> {
        Some(Query {
            plan: self.plan,
            builder: self.builder,
            pos: self.anchor.or(self.at)?,
            angle: self.angle,
        })
    }
}

/// The site the worker is asked about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Query {
    pub plan: usize,
    pub builder: ObjectId,
    pub pos: [f32; 3],
    pub angle: f32,
}

/// The worker's answer.
#[derive(Debug, Clone)]
pub struct Answer {
    pub query: Query,
    pub legal: bool,
    /// The footprint's corners on the ground.
    pub footprint: [[f32; 3]; 4],
    pub models: Vec<ModelInstance>,
    /// The models' bones, from `bone_base` 0.
    pub palette: Vec<Rows>,
}

/// The ghost's tint: `illegalBuildColor` red, else a green.
pub fn tint(legal: bool) -> [f32; 3] {
    if legal {
        [0.35, 1.0, 0.4]
    } else {
        [1.0, 0.2, 0.15]
    }
}

/// The footprint of a geometry: a box's half extents turned by `angle`, or
/// a circle's bounding square.
pub fn footprint(pos: [f32; 3], angle: f32, major: f32, minor: f32, is_box: bool) -> [[f32; 3]; 4] {
    let (hx, hy) = if is_box {
        (major, minor)
    } else {
        (major, major)
    };
    let (s, c) = angle.sin_cos();
    [[-hx, -hy], [hx, -hy], [hx, hy], [-hx, hy]]
        .map(|[x, y]| [pos[0] + x * c - y * s, pos[1] + x * s + y * c, pos[2] + 0.6])
}

pub fn answer(
    query: Query,
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    fs: &mut FileSystem,
    library: &mut ModelLibrary,
) -> Answer {
    let legal = list.find(query.builder).is_some_and(|builder| {
        client::is_placement_legal(list, ctx, query.pos, query.plan, query.angle, builder)
            .unwrap_or(false)
    });
    let template = &ctx.things.templates[query.plan];
    let g = &template.geometry;
    let is_box = GEOMETRY_NAMES.iter().position(|n| *n == "BOX") == Some(g.geometry_type);
    let footprint = footprint(
        query.pos,
        query.angle,
        g.major_radius,
        g.minor_radius,
        is_box,
    );
    let mut models = Vec::new();
    let mut palette = Vec::new();
    let r = orientation_rotation(query.angle);
    let s = if template.asset_scale == 0.0 {
        1.0
    } else {
        template.asset_scale
    };
    let p = query.pos;
    let rows: Rows = [0, 1, 2].map(|i| [r[i][0] * s, r[i][1] * s, r[i][2] * s, p[i]]);
    // The ghost drawable has no model conditions: each module's best state
    // with none set, in its base pose.
    for module in 0..library.module_count(ctx.things, query.plan) {
        let Some(state) = library.best_state(query.plan, module, 0) else {
            continue;
        };
        let Shown::Model(model) = library.state_model(fs, ctx.things, query.plan, module, state)
        else {
            continue;
        };
        let bone_base = palette.len() as u32;
        library.skeleton(model).pose(&rows, None, &[], &mut palette);
        models.push(ModelInstance {
            model,
            bone_base,
            house: tint(legal),
            opacity: 1.0,
            heat: 0.0,
            heat_only: false,
            tint: [0.0; 3],
            treads: None,
            infantry: false,
        });
    }
    Answer {
        query,
        legal,
        footprint,
        models,
        palette,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_footprint_turns_with_the_angle() {
        let f = footprint([100.0, 50.0, 10.0], 0.0, 20.0, 10.0, true);
        assert_eq!(f[0], [80.0, 40.0, 10.6]);
        assert_eq!(f[2], [120.0, 60.0, 10.6]);
        let t = footprint(
            [0.0, 0.0, 0.0],
            std::f32::consts::FRAC_PI_2,
            20.0,
            10.0,
            true,
        );
        // A quarter turn puts the long side along y.
        assert!(
            (t[0][0] - 10.0).abs() < 1e-4 && (t[0][1] + 20.0).abs() < 1e-4,
            "{t:?}"
        );
        let circle = footprint([0.0, 0.0, 0.0], 0.0, 15.0, 3.0, false);
        assert_eq!(circle[2], [15.0, 15.0, 0.6]);
    }

    #[test]
    fn the_query_takes_the_anchor_over_the_mouse() {
        let mut p = Placement::new(3, 7, 11, 0.5);
        assert!(p.query().is_none());
        p.at = Some([1.0, 2.0, 3.0]);
        assert_eq!(p.query().map(|q| q.pos), Some([1.0, 2.0, 3.0]));
        p.anchor = Some([4.0, 5.0, 6.0]);
        let q = p.query().expect("a query");
        assert_eq!(
            (q.pos, q.angle, q.plan, q.builder),
            ([4.0, 5.0, 6.0], 0.5, 3, 11)
        );
    }
}
