// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! The terrain's optimized trees (`W3DTreeBuffer`).
//!
//! A `KINDOF_OPTIMIZED_TREE` map object never becomes a logic object: its
//! `W3DTreeDraw` hands the tree to the terrain's tree buffer
//! (`W3DTreeDraw::reactToTransformChange` → `W3DTreeBuffer::addTree`) and
//! the drawable is destroyed. The buffer draws each tree's `ModelName`
//! with the module's `TextureName`, turned by the map object's angle and
//! scaled by its template's `Scale` (`loadTreesInVertexAndIndexBuffers`),
//! and `Trees.nvv` bends it in the breeze: each vertex moves by its
//! height above the tree's base times its sway type's wave entry.
//!
//! The buffer lights its vertices once with the terrain objects' lights
//! (`doLighting`); the model pass here lights them with the same lights.
//!
//! A tree type with `DoShadow` casts `shadow.tga` as a decal
//! (`drawTrees`' `queueDecal`), its size the sum of its model's
//! object-space box's extents in x and y (`addTreeType`), unscaled and
//! unturned.
//!
//! An infantry or vehicle that moves into a tree (the logic's
//! [`FxEvent::TerrainObjectMoved`], `W3DTreeBuffer::unitMoved`) topples it
//! when it crushes (`CrusherLevel` above 1) and the type has `DoTopple`,
//! else pushes it aside when the type moves outward
//! (`MoveOutwardTime`). A toppling tree falls, bounces and lies down
//! (`applyTopplingForce`, `updateTopplingTree`), playing its type's
//! `ToppleFX` and `BounceFX`, then sinks and is gone when its type has
//! `KillWhenFinishedToppling`. A structure's construction removes the
//! trees on its site ([`FxEvent::ClearedForConstruction`],
//! `removeTreesForConstruction`).

use crate::models::{ModelInstance, ModelLibrary, Rows, Shown, StateRef};
use crate::particles::Rng;
use crate::render3d::{Decal, DecalBlend};
use crate::visuals::{queue_decal, ProjectedDecal};
use oxide_hour_core::name_key::NameKey;
use oxide_hour_data::module::{ModuleData, W3DTreeDrawModuleData};
use oxide_hour_data::thing::GeometryInfo;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::collide::{geom_collides_with_geom, CollideInfo};
use oxide_hour_logic::fx_events::FxEvent;
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList};
use oxide_hour_logic::partition::CellShroudStatus;
use oxide_hour_map::height_map::WorldHeightMap;
use oxide_hour_tools::client_map::{client_trees, ClientTree};
use std::collections::HashMap;
use std::f32::consts::PI;

/// `W3DTreeBuffer::NUM_SWAY_ENTRIES`.
const NUM_SWAY_ENTRIES: usize = 100;
/// `W3DTreeBuffer::MAX_SWAY_TYPES`.
const MAX_SWAY_TYPES: usize = 10;
/// `TREE_RADIUS_APPROX`: the radius a tree is taken to have.
const TREE_RADIUS_APPROX: f32 = 7.0;
/// `ANGULAR_LIMIT`: a toppling tree's bounce angle, slightly less than 90
/// degrees.
const ANGULAR_LIMIT: f32 = PI / 2.0 - PI / 64.0;
/// `updateTopplingTree`: a bounce this slow or slower stops the tree.
const VELOCITY_BOUNCE_LIMIT: f32 = 0.01;
/// `updateTopplingTree`: a bounce slower than this plays no `BounceFX`.
const VELOCITY_BOUNCE_SOUND_LIMIT: f32 = 0.03;
/// `W3D_TOPPLE_OPTIONS_NO_BOUNCE`.
const TOPPLE_OPTIONS_NO_BOUNCE: u32 = 1;
/// `W3D_TOPPLE_OPTIONS_NO_FX`.
const TOPPLE_OPTIONS_NO_FX: u32 = 2;

/// `W3DToppleState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ToppleState {
    Upright,
    Falling,
    Fogged,
    Down,
}

/// `ScriptEngine`'s default `BreezeInfo` (`ScriptEngine::reset`); the
/// `SET_TREE_SWAY` script action that changes it is not ported.
#[derive(Debug, Clone, Copy)]
struct Breeze {
    direction: [f32; 2],
    intensity: f32,
    lean: f32,
    period: u32,
    randomness: f32,
}

impl Default for Breeze {
    fn default() -> Self {
        let direction = PI / 3.0;
        Self {
            direction: [direction.sin(), direction.cos()],
            intensity: 0.07 * PI / 4.0,
            lean: 0.07 * PI / 4.0,
            period: 30 * 5,
            randomness: 0.2,
        }
    }
}

/// A tree in the buffer.
#[derive(Clone)]
struct Tree {
    model: u32,
    /// `location`: where it stands, lowered as it sinks.
    position: [f32; 3],
    angle: f32,
    scale: f32,
    /// `swayType`: 0 stands still, 1..=10 follow a wave.
    sway: usize,
    /// Its type's `m_shadowSize` when the type has `DoShadow`.
    shadow: Option<f32>,
    /// Its type's `W3DTreeDrawModuleData`, an index into `Trees::types`.
    kind: usize,
    /// `treeType == DELETED_TREE_TYPE`: removed for construction, or sunk.
    deleted: bool,
    /// In the area partition (`addTree`): the type topples or moves
    /// outward over more than two frames, so units can reach it.
    collidable: bool,
    push_aside: f32,
    push_aside_delta: f32,
    push_aside_sin: f32,
    push_aside_cos: f32,
    push_aside_source: Option<ObjectId>,
    /// `lastFrameUpdated`: the logic frame of the last push.
    last_frame_updated: u32,
    angular_velocity: f32,
    angular_acceleration: f32,
    topple_direction: [f32; 3],
    topple_state: ToppleState,
    angular_accumulation: f32,
    options: u32,
    /// `m_mtx`: a toppled tree's transform (rotation and location).
    mtx: Rows,
    sink_frames_left: u32,
}

/// `Matrix3D::In_Place_Pre_Rotate_X`: the rotation part pre-multiplied.
fn pre_rotate_x(m: &mut Rows, theta: f32) {
    let (s, c) = (theta.sin(), theta.cos());
    let [_, r1, r2] = m;
    for (a, b) in r1.iter_mut().zip(r2.iter_mut()).take(3) {
        let (t1, t2) = (*a, *b);
        *a = c * t1 - s * t2;
        *b = s * t1 + c * t2;
    }
}

/// `Matrix3D::In_Place_Pre_Rotate_Y`.
fn pre_rotate_y(m: &mut Rows, theta: f32) {
    let (s, c) = (theta.sin(), theta.cos());
    let [r0, _, r2] = m;
    for (a, b) in r0.iter_mut().zip(r2.iter_mut()).take(3) {
        let (t1, t2) = (*a, *b);
        *a = c * t1 + s * t2;
        *b = -s * t1 + c * t2;
    }
}

/// `Matrix3D::Transform_Vector`.
fn transform(m: &Rows, v: [f32; 3]) -> [f32; 3] {
    [0, 1, 2].map(|i| m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2] + m[i][3])
}

/// `PartitionManager::getPropShroudStatusForPlayer(player, pos) ==
/// OBJECTSHROUD_FOGGED`: the four cells around the point (from half a cell
/// down and left) agree, and are fogged. Off the partition is shrouded.
fn prop_fogged(list: &ObjectList, player: usize, pos: [f32; 3]) -> bool {
    let pm = &list.partition;
    let half = pm.cell_size * 0.5;
    let (x, y) = pm.world_to_cell(pos[0] - half, pos[1] - half);
    let status = |x: i32, y: i32| match pm.cell_at(x, y) {
        Some(cell) => pm.cells[cell].shroud_status(player),
        None => CellShroudStatus::Shrouded,
    };
    let cell = status(x, y);
    if cell != status(x + 1, y) || cell != status(x + 1, y + 1) || cell != status(x, y + 1) {
        return false;
    }
    cell == CellShroudStatus::Fogged
}

/// `W3DTreeBuffer`: the trees and the breeze's state.
pub(crate) struct Trees {
    loaded: bool,
    trees: Vec<Tree>,
    /// Each tree type's module data (`m_treeTypes[].m_data`).
    types: Vec<W3DTreeDrawModuleData>,
    /// The `ToppleFX` and `BounceFX` lists played (`FXList::doFXPos`),
    /// for the effects to take.
    pub(crate) fx: Vec<(NameKey, [f32; 3])>,
    /// `createDecalShadow`'s `shadow.tga`.
    shadow_texture: Option<u32>,
    offsets: [[f32; 3]; NUM_SWAY_ENTRIES],
    step: [f32; MAX_SWAY_TYPES],
    offset: [f32; MAX_SWAY_TYPES],
    factor: [f32; MAX_SWAY_TYPES],
    /// This frame's wave for each sway type.
    waves: [[f32; 3]; MAX_SWAY_TYPES],
    /// `m_curSwayVersion` against the breeze's version: the sway is set
    /// up on the first draw.
    swayed: bool,
    rng: Rng,
}

impl Trees {
    pub(crate) fn new() -> Self {
        Self {
            loaded: false,
            trees: Vec::new(),
            types: Vec::new(),
            fx: Vec::new(),
            shadow_texture: None,
            offsets: [[0.0; 3]; NUM_SWAY_ENTRIES],
            step: [0.0; MAX_SWAY_TYPES],
            offset: [0.0; MAX_SWAY_TYPES],
            factor: [0.0; MAX_SWAY_TYPES],
            waves: [[0.0; 3]; MAX_SWAY_TYPES],
            swayed: false,
            rng: Rng::new(0x7265_6573),
        }
    }

    /// Takes the trees of the game started on this thread, once, loading
    /// their models.
    fn load(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
    ) {
        if self.loaded {
            return;
        }
        self.loaded = true;
        let mut models: HashMap<usize, Option<u32>> = HashMap::new();
        let mut kinds: HashMap<usize, usize> = HashMap::new();
        let mut any_shadow = false;
        for ClientTree {
            template,
            position,
            angle,
        } in client_trees()
        {
            let model = *models.entry(template).or_insert_with(|| {
                (0..library.module_count(ctx.things, template)).find_map(|module| {
                    match library.state_model(fs, ctx.things, template, module, StateRef::Fixed) {
                        Shown::Model(id) => Some(id),
                        _ => None,
                    }
                })
            });
            let Some(model) = model else { continue };
            let kind = *kinds.entry(template).or_insert_with(|| {
                let data = ctx.things.templates[template]
                    .draw_modules
                    .iter()
                    .find_map(|n| match &ctx.things.module_data[n.data].data {
                        ModuleData::W3DTreeDraw(d) => Some(d.clone()),
                        _ => None,
                    })
                    .unwrap_or_default();
                self.types.push(data);
                self.types.len() - 1
            });
            let data = &self.types[kind];
            let do_shadow = data.do_shadow;
            let collidable = data.frames_to_move_outward > 2 || data.do_topple;
            let shadow = do_shadow.then(|| {
                let (_, extent) = library.bounds(model);
                extent[0] + extent[1]
            });
            any_shadow |= shadow.is_some();
            // `addTree`'s first sway type, replaced by `updateSway`'s.
            let sway = self.rng.int(0, MAX_SWAY_TYPES as i32 - 1) as usize;
            self.trees.push(Tree {
                model,
                position,
                angle,
                scale: crate::effects::asset_scale(ctx, template),
                sway,
                shadow,
                kind,
                deleted: false,
                collidable,
                push_aside: 0.0,
                push_aside_delta: 0.0,
                push_aside_sin: 1.0,
                push_aside_cos: 1.0,
                push_aside_source: None,
                last_frame_updated: 0,
                angular_velocity: 0.0,
                angular_acceleration: 0.0,
                topple_direction: [0.0; 3],
                topple_state: ToppleState::Upright,
                angular_accumulation: 0.0,
                options: 0,
                mtx: [[0.0; 4]; 3],
                sink_frames_left: 0,
            });
        }
        if any_shadow {
            self.shadow_texture = library.texture(fs, b"shadow.tga");
        }
    }

    /// `W3DTreeBuffer::updateSway`.
    fn update_sway(&mut self, breeze: &Breeze) {
        for (i, entry) in self.offsets.iter_mut().enumerate() {
            let factor = (i as f32 * 2.0 * PI / (NUM_SWAY_ENTRIES as f32 + 1.0)).cos();
            let angle = breeze.lean + breeze.intensity * factor;
            let (s, c) = angle.sin_cos();
            *entry = [breeze.direction[0] * s, breeze.direction[1] * s, c - 1.0];
        }
        let delta = breeze.randomness * 0.5;
        for tree in &mut self.trees {
            tree.sway = 1 + self.rng.int(0, MAX_SWAY_TYPES as i32 - 1) as usize;
        }
        for i in 0..MAX_SWAY_TYPES {
            let step = NUM_SWAY_ENTRIES as f32 / breeze.period as f32
                * self.rng.real(1.0 - delta, 1.0 + delta);
            self.step[i] = step.max(0.0);
            self.offset[i] = 0.0;
            self.factor[i] = self.rng.real(1.0 - delta, 1.0 + delta);
        }
        self.swayed = true;
    }

    /// The logic frame's calls toward the tree buffer, in order: units
    /// that moved into trees (`unitMoved`) and construction sites
    /// (`removeTreesForConstruction`).
    pub(crate) fn observe(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
    ) {
        self.load(ctx, fs, library);
        for event in list.fx_events.iter() {
            match *event {
                FxEvent::TerrainObjectMoved {
                    object,
                    position,
                    orientation,
                    radius,
                    crusher_level,
                } => self.unit_moved(
                    object,
                    position,
                    orientation,
                    radius,
                    crusher_level,
                    ctx.frame,
                ),
                FxEvent::ClearedForConstruction {
                    position,
                    geometry,
                    angle,
                } => self.remove_for_construction(position, geometry, angle),
                _ => {}
            }
        }
    }

    /// `W3DTreeBuffer::unitMoved`: every partitioned tree within the
    /// unit's radius plus a tree's (in three dimensions) topples away from
    /// the unit when the unit crushes and the type topples, else is pushed
    /// aside when its type moves outward over more than a frame. The area
    /// partition's buckets only narrow the search.
    fn unit_moved(
        &mut self,
        unit: ObjectId,
        pos: [f32; 3],
        orientation: f32,
        radius: f32,
        crusher_level: u8,
        frame: u32,
    ) {
        let radius = radius + TREE_RADIUS_APPROX;
        // `getUnitDirectionVector2D`.
        let direction = [orientation.cos(), orientation.sin()];
        for i in 0..self.trees.len() {
            let tree = &self.trees[i];
            if tree.deleted || !tree.collidable {
                continue;
            }
            let delta = [0, 1, 2].map(|k| tree.position[k] - pos[k]);
            if radius * radius <= delta[0] * delta[0] + delta[1] * delta[1] + delta[2] * delta[2] {
                continue;
            }
            let data = &self.types[tree.kind];
            if crusher_level > 1 && data.do_topple {
                let direction = [tree.position[0] - pos[0], tree.position[1] - pos[1], 0.0];
                self.apply_toppling_force(i, direction, 0.0, 0);
            } else if data.frames_to_move_outward > 1 {
                self.push_aside(i, pos, direction, unit, frame);
            }
        }
    }

    /// `W3DTreeBuffer::pushAsideTree`: a tree already pushed, or pushed by
    /// the same unit within three frames, is left; else it leans away from
    /// the unit's side of its path over its type's outward time.
    fn push_aside(
        &mut self,
        i: usize,
        pusher: [f32; 3],
        direction: [f32; 2],
        source: ObjectId,
        frame: u32,
    ) {
        let frames = self.types[self.trees[i].kind].frames_to_move_outward;
        let tree = &mut self.trees[i];
        let last = tree.last_frame_updated;
        tree.last_frame_updated = frame;
        if tree.push_aside_source == Some(source) && tree.last_frame_updated.wrapping_sub(last) < 3
        {
            return;
        }
        if tree.push_aside != 0.0 {
            return;
        }
        tree.push_aside_source = Some(source);
        let delta = [tree.position[0] - pusher[0], tree.position[1] - pusher[1]];
        if direction[0] * delta[1] - direction[1] * delta[0] > 0.0 {
            tree.push_aside_cos = -direction[1];
            tree.push_aside_sin = direction[0];
        } else {
            tree.push_aside_cos = direction[1];
            tree.push_aside_sin = -direction[0];
        }
        tree.push_aside_delta = 1.0 / frames as f32;
    }

    /// `W3DTreeBuffer::removeTreesForConstruction`: every tree, partitioned
    /// or not, whose cylinder (height five tree radii, radius two) the
    /// structure's geometry touches.
    fn remove_for_construction(&mut self, position: [f32; 3], geom: GeometryInfo, angle: f32) {
        let site = CollideInfo {
            position,
            geom,
            angle,
        };
        let tree_geom = GeometryInfo {
            geometry_type: 1,
            is_small: false,
            height: 5.0 * TREE_RADIUS_APPROX,
            major_radius: 2.0 * TREE_RADIUS_APPROX,
            minor_radius: 2.0 * TREE_RADIUS_APPROX,
        };
        for tree in &mut self.trees {
            if tree.deleted {
                continue;
            }
            let at = CollideInfo {
                position: tree.position,
                geom: tree_geom,
                angle: 0.0,
            };
            if geom_collides_with_geom(&site, &at) {
                tree.deleted = true;
            }
        }
    }

    /// `W3DTreeBuffer::applyTopplingForce`: an upright tree starts to fall
    /// along `direction` at no less than its type's minimum speed, and
    /// plays its `ToppleFX`.
    fn apply_toppling_force(&mut self, i: usize, direction: [f32; 3], speed: f32, options: u32) {
        let tree = &mut self.trees[i];
        if tree.topple_state != ToppleState::Upright {
            return;
        }
        let d = &self.types[tree.kind];
        let speed = if speed < d.minimum_topple_speed {
            d.minimum_topple_speed
        } else {
            speed
        };
        // `Coord3D::normalize`.
        let length = (direction[0] * direction[0]
            + direction[1] * direction[1]
            + direction[2] * direction[2])
            .sqrt();
        tree.topple_direction = if length != 0.0 {
            direction.map(|v| v / length)
        } else {
            direction
        };
        tree.angular_accumulation = 0.0;
        tree.angular_velocity = speed * d.initial_velocity_percent;
        tree.angular_acceleration = speed * d.initial_accel_percent;
        tree.topple_state = ToppleState::Falling;
        tree.options = options;
        if let Some(fx) = d.topple_fx {
            self.fx.push((fx, tree.position));
        }
        let p = tree.position;
        tree.mtx = [
            [1.0, 0.0, 0.0, p[0]],
            [0.0, 1.0, 0.0, p[1]],
            [0.0, 0.0, 1.0, p[2]],
        ];
    }

    /// `W3DTreeBuffer::updateTopplingTree`: a fogged tree waits, and lies
    /// down at once (or is gone, if it sinks) when it clears; else it turns
    /// by its velocity up to the bounce angle, where it bounces back at its
    /// type's bounce share (with its `BounceFX`, from a point toward its
    /// top) or stops when that is too slow.
    fn update_toppling(&mut self, i: usize, fogged: bool) {
        let tree = &mut self.trees[i];
        if matches!(tree.topple_state, ToppleState::Upright | ToppleState::Down) {
            return;
        }
        let d = &self.types[tree.kind];
        if fogged {
            tree.topple_state = ToppleState::Fogged;
            return;
        } else if tree.topple_state == ToppleState::Fogged {
            tree.angular_velocity = 0.0;
            tree.topple_state = ToppleState::Down;
            pre_rotate_x(&mut tree.mtx, -ANGULAR_LIMIT * tree.topple_direction[1]);
            pre_rotate_y(&mut tree.mtx, ANGULAR_LIMIT * tree.topple_direction[0]);
            if d.kill_when_toppled {
                tree.sink_frames_left = 0;
            }
            return;
        }
        let mut velocity = tree.angular_velocity;
        if tree.angular_accumulation + velocity > ANGULAR_LIMIT {
            velocity = ANGULAR_LIMIT - tree.angular_accumulation;
        }
        pre_rotate_x(&mut tree.mtx, -velocity * tree.topple_direction[1]);
        pre_rotate_y(&mut tree.mtx, velocity * tree.topple_direction[0]);
        tree.angular_accumulation += velocity;
        if tree.angular_accumulation >= ANGULAR_LIMIT && tree.angular_velocity > 0.0 {
            tree.angular_velocity *= -d.bounce_velocity_percent;
            if tree.options & TOPPLE_OPTIONS_NO_BOUNCE != 0
                || tree.angular_velocity.abs() < VELOCITY_BOUNCE_LIMIT
            {
                tree.angular_velocity = 0.0;
                tree.topple_state = ToppleState::Down;
                if d.kill_when_toppled {
                    tree.sink_frames_left = d.sink_frames;
                }
            } else if tree.angular_velocity.abs() >= VELOCITY_BOUNCE_SOUND_LIMIT
                && tree.options & TOPPLE_OPTIONS_NO_FX == 0
            {
                if let Some(fx) = d.bounce_fx {
                    // `m_mtx.Transform_Vector(m_mtx, loc, &xloc)`.
                    let at = transform(&tree.mtx, [0.0, 0.0, 3.0 * TREE_RADIUS_APPROX]);
                    self.fx.push((fx, at));
                }
            }
        } else {
            tree.angular_velocity += tree.angular_acceleration;
        }
    }

    /// `drawTrees`' update of pushed-aside and toppling trees: falling
    /// and fogged trees topple on, sinking trees go down by their type's
    /// sink distance over its sink time and are then deleted, and a
    /// pushed-aside tree leans out to full, then back over its inward time.
    /// `fogged` answers a toppling tree's fogging for the local player.
    fn update_trees(&mut self, fogged: &dyn Fn([f32; 3]) -> bool) {
        for i in 0..self.trees.len() {
            if self.trees[i].deleted {
                continue;
            }
            match self.trees[i].topple_state {
                ToppleState::Falling | ToppleState::Fogged => {
                    let at = self.trees[i].position;
                    self.update_toppling(i, fogged(at));
                }
                ToppleState::Down => {
                    let d = &self.types[self.trees[i].kind];
                    let tree = &mut self.trees[i];
                    if d.kill_when_toppled {
                        if tree.sink_frames_left == 0 {
                            tree.deleted = true;
                        }
                        tree.sink_frames_left = tree.sink_frames_left.wrapping_sub(1);
                        tree.position[2] -= d.sink_distance / d.sink_frames as f32;
                        for k in 0..3 {
                            tree.mtx[k][3] = tree.position[k];
                        }
                    }
                }
                ToppleState::Upright => {
                    let d = &self.types[self.trees[i].kind];
                    let tree = &mut self.trees[i];
                    if tree.push_aside_delta != 0.0 {
                        tree.push_aside += tree.push_aside_delta;
                        if tree.push_aside >= 1.0 {
                            tree.push_aside_delta = -1.0 / d.frames_to_move_inward as f32;
                        } else if tree.push_aside <= 0.0 {
                            tree.push_aside_delta = 0.0;
                            tree.push_aside = 0.0;
                        }
                    }
                }
            }
        }
    }

    /// One drawn frame of the breeze (`drawTrees`' sway update), after the
    /// trees of a newly started game are taken, then of the toppling and
    /// pushed-aside trees, as `local_player` sees the fog (none: never
    /// fogged).
    pub(crate) fn step(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        local_player: Option<usize>,
    ) {
        self.load(ctx, fs, library);
        if !self.swayed {
            self.update_sway(&Breeze::default());
        }
        let last = (NUM_SWAY_ENTRIES - 1) as f32;
        for i in 0..MAX_SWAY_TYPES {
            self.offset[i] += self.step[i];
            if self.offset[i] > last {
                self.offset[i] -= last;
            }
            let min = self.offset[i].floor();
            let lo = min as isize;
            if lo >= 0 && (lo as usize) + 1 < NUM_SWAY_ENTRIES {
                let f2 = self.offset[i] - min;
                let f1 = 1.0 - f2;
                let (a, b) = (self.offsets[lo as usize], self.offsets[lo as usize + 1]);
                self.waves[i] = [0, 1, 2].map(|k| (f1 * a[k] + f2 * b[k]) * self.factor[i]);
            }
        }
        self.update_trees(&|at| local_player.is_some_and(|p| prop_fogged(list, p, at)));
    }

    /// `drawTrees`' shadows: each tree whose type has `DoShadow`,
    /// `setSize(m_shadowSize, -m_shadowSize)` at the tree, multiplied in.
    pub(crate) fn shadows(&self, map: &WorldHeightMap, out: &mut Vec<Decal>) {
        if self.shadow_texture.is_none() {
            return;
        }
        let oow = |s: f32| if s == 0.0 { 0.0 } else { 1.0 / s };
        for tree in &self.trees {
            if tree.deleted || matches!(tree.topple_state, ToppleState::Falling | ToppleState::Down)
            {
                continue;
            }
            let Some(size) = tree.shadow else { continue };
            out.extend(queue_decal(
                map,
                &ProjectedDecal {
                    position: [tree.position[0], tree.position[1]],
                    axes: None,
                    size: [size, -size],
                    oow_size: [oow(size), oow(-size)],
                    offset: [0.0, 0.0],
                    layer_height: 0.0,
                },
                self.shadow_texture,
                DecalBlend::Multiply,
            ));
        }
    }

    /// Each tree's model into `models`, its bones into `palette`.
    pub(crate) fn draw(
        &self,
        library: &ModelLibrary,
        models: &mut Vec<ModelInstance>,
        palette: &mut Vec<Rows>,
    ) {
        for tree in &self.trees {
            if tree.deleted {
                continue;
            }
            let (s, c) = tree.angle.sin_cos();
            let k = tree.scale;
            let p = tree.position;
            let upright = tree.topple_state == ToppleState::Upright;
            let local: Rows = [
                [c * k, -s * k, 0.0, 0.0],
                [s * k, c * k, 0.0, 0.0],
                [0.0, 0.0, k, 0.0],
            ];
            // `loadTreesInVertexAndIndexBuffers`: a toppled tree's vertices
            // go through its `m_mtx`, an upright one's are moved to its
            // location.
            let root: Rows = if upright {
                [0, 1, 2].map(|i| {
                    let mut row = local[i];
                    row[3] = p[i];
                    row
                })
            } else {
                let m = &tree.mtx;
                [0, 1, 2].map(|i| {
                    let mut row = [0.0; 4];
                    for (j, out) in row.iter_mut().take(3).enumerate() {
                        *out = (0..3).map(|n| m[i][n] * local[n][j]).sum();
                    }
                    row[3] = m[i][3];
                    row
                })
            };
            let bone_base = palette.len();
            library.skeleton(tree.model).pose(&root, None, &[], palette);
            // A pushed-aside tree's vertex moves by its model height (before
            // scaling) times the push and its type's outward distance.
            if upright && tree.push_aside > 0.0 {
                let out = tree.push_aside * self.types[tree.kind].max_outward_movement / k;
                let shear = [out * tree.push_aside_cos, out * tree.push_aside_sin];
                for rows in &mut palette[bone_base..] {
                    let height = rows[2];
                    for (row, w) in rows.iter_mut().zip(shear) {
                        for j in 0..3 {
                            row[j] += w * height[j];
                        }
                        row[3] += w * (height[3] - p[2]);
                    }
                }
            }
            // `Trees.nvv`: v += (v.z - base.z) * wave, for every bone's
            // transform alike.
            let wave = match tree.sway {
                0 => [0.0; 3],
                n => self.waves[n - 1],
            };
            if wave != [0.0; 3] {
                for rows in &mut palette[bone_base..] {
                    let height = rows[2];
                    for (row, w) in rows.iter_mut().zip(wave) {
                        for j in 0..3 {
                            row[j] += w * height[j];
                        }
                        row[3] += w * (height[3] - p[2]);
                    }
                }
            }
            models.push(ModelInstance {
                model: tree.model,
                bone_base: bone_base as u32,
                house: [1.0; 3],
                opacity: 1.0,
                heat: 0.0,
                heat_only: false,
                tint: [0.0; 3],
                treads: None,
                infantry: false,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A buffer of one tree at `at` whose type is `data`, its models
    /// taken as loaded.
    fn buffer(data: W3DTreeDrawModuleData, at: [f32; 3]) -> Trees {
        let mut trees = Trees::new();
        trees.loaded = true;
        let collidable = data.frames_to_move_outward > 2 || data.do_topple;
        trees.types.push(data);
        trees.trees.push(Tree {
            model: 0,
            position: at,
            angle: 0.0,
            scale: 1.0,
            sway: 0,
            shadow: None,
            kind: 0,
            deleted: false,
            collidable,
            push_aside: 0.0,
            push_aside_delta: 0.0,
            push_aside_sin: 1.0,
            push_aside_cos: 1.0,
            push_aside_source: None,
            last_frame_updated: 0,
            angular_velocity: 0.0,
            angular_acceleration: 0.0,
            topple_direction: [0.0; 3],
            topple_state: ToppleState::Upright,
            angular_accumulation: 0.0,
            options: 0,
            mtx: [[0.0; 4]; 3],
            sink_frames_left: 0,
        });
        trees
    }

    fn toppling() -> W3DTreeDrawModuleData {
        W3DTreeDrawModuleData {
            do_topple: true,
            topple_fx: Some(11),
            bounce_fx: Some(12),
            ..Default::default()
        }
    }

    #[test]
    fn a_crusher_topples_a_tree_away_from_it_which_bounces_lies_down_and_sinks() {
        let mut trees = buffer(toppling(), [100.0, 100.0, 10.0]);
        // Within the unit's radius (5) plus a tree's (7) of the tree.
        trees.unit_moved(1, [90.0, 100.0, 10.0], 0.0, 5.0, 2, 30);
        assert_eq!(trees.trees[0].topple_state, ToppleState::Falling);
        assert_eq!(trees.fx, vec![(11, [100.0, 100.0, 10.0])]);
        assert_eq!(trees.trees[0].topple_direction, [1.0, 0.0, 0.0]);
        trees.fx.clear();
        // Minimum speed 0.5: 0.1 a frame, 0.005 faster each frame; the
        // twelfth turn reaches the bounce angle at 0.155, which bounces
        // back at 0.3 of it, fast enough for the bounce list.
        let mut updates = 0;
        while trees.fx.is_empty() {
            trees.update_trees(&|_| false);
            updates += 1;
            assert!(updates < 100);
        }
        assert_eq!(updates, 12);
        assert_eq!(trees.fx[0].0, 12);
        // The bounce list plays three tree radii toward the top, which
        // now points along +x, nearly flat.
        let at = trees.fx[0].1;
        assert!(at[0] > 100.0 + 20.0 && (at[2] - 10.0).abs() < 2.0, "{at:?}");
        while trees.trees[0].topple_state != ToppleState::Down {
            trees.update_trees(&|_| false);
            updates += 1;
            assert!(updates < 200);
        }
        // A second, slow bounce plays nothing.
        assert_eq!(trees.fx.len(), 1);
        let down = trees.trees[0].position[2];
        let sink = trees.types[0].sink_frames;
        for _ in 0..sink {
            trees.update_trees(&|_| false);
            assert!(!trees.trees[0].deleted);
        }
        trees.update_trees(&|_| false);
        assert!(trees.trees[0].deleted);
        let sunk = down - trees.trees[0].position[2];
        assert!(
            (sunk - 20.0 * (sink + 1) as f32 / sink as f32).abs() < 1e-3,
            "{sunk}"
        );
    }

    #[test]
    fn only_a_crusher_near_enough_topples_a_tree() {
        let mut trees = buffer(toppling(), [100.0, 100.0, 10.0]);
        trees.unit_moved(1, [90.0, 100.0, 10.0], 0.0, 5.0, 1, 30);
        trees.unit_moved(2, [80.0, 100.0, 10.0], 0.0, 5.0, 2, 30);
        assert_eq!(trees.trees[0].topple_state, ToppleState::Upright);
        assert!(trees.fx.is_empty());
    }

    #[test]
    fn a_tree_toppling_in_the_fog_is_down_when_seen_and_then_gone() {
        let mut trees = buffer(toppling(), [100.0, 100.0, 10.0]);
        trees.unit_moved(1, [90.0, 100.0, 10.0], 0.0, 5.0, 2, 30);
        trees.update_trees(&|_| true);
        assert_eq!(trees.trees[0].topple_state, ToppleState::Fogged);
        trees.update_trees(&|_| false);
        assert_eq!(trees.trees[0].topple_state, ToppleState::Down);
        // Toppled flat at once along +x: the model's up axis lies along x.
        assert!(trees.trees[0].mtx[0][2] > 0.99);
        trees.update_trees(&|_| false);
        assert!(trees.trees[0].deleted);
    }

    #[test]
    fn a_unit_pushes_aside_a_tree_that_moves_outward_and_it_swings_back() {
        let data = W3DTreeDrawModuleData {
            frames_to_move_outward: 4,
            frames_to_move_inward: 2,
            ..Default::default()
        };
        let mut trees = buffer(data, [100.0, 100.0, 10.0]);
        // Moving along +x with the tree to its left (+y side).
        trees.unit_moved(1, [95.0, 98.0, 10.0], 0.0, 5.0, 2, 30);
        let t = &trees.trees[0];
        assert_eq!(t.topple_state, ToppleState::Upright);
        assert_eq!((t.push_aside_cos, t.push_aside_sin), (-0.0, 1.0));
        assert_eq!(t.push_aside_delta, 0.25);
        let mut seen = Vec::new();
        for _ in 0..7 {
            trees.update_trees(&|_| false);
            seen.push(trees.trees[0].push_aside);
        }
        assert_eq!(seen, vec![0.25, 0.5, 0.75, 1.0, 0.5, 0.0, 0.0]);
        // The same unit again within three frames is still pushing.
        trees.trees[0].push_aside = 0.0;
        trees.unit_moved(1, [95.0, 98.0, 10.0], 0.0, 5.0, 2, 32);
        assert_eq!(trees.trees[0].push_aside_delta, 0.0);
    }

    #[test]
    fn construction_removes_the_trees_on_its_site() {
        let mut trees = buffer(W3DTreeDrawModuleData::default(), [100.0, 100.0, 10.0]);
        let far = Tree {
            position: [200.0, 100.0, 10.0],
            ..trees.trees[0].clone()
        };
        trees.trees.push(far);
        let site = GeometryInfo {
            geometry_type: 2,
            is_small: false,
            height: 20.0,
            major_radius: 20.0,
            minor_radius: 20.0,
        };
        trees.remove_for_construction([120.0, 100.0, 10.0], site, 0.0);
        assert!(trees.trees[0].deleted);
        assert!(!trees.trees[1].deleted);
    }
}
