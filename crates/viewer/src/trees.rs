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

use crate::models::{ModelInstance, ModelLibrary, Rows, Shown, StateRef};
use crate::particles::Rng;
use iron_dunes_formats::vfs::FileSystem;
use iron_dunes_logic::object::NewObjectContext;
use iron_dunes_tools::client_map::{client_trees, ClientTree};
use std::collections::HashMap;
use std::f32::consts::PI;

/// `W3DTreeBuffer::NUM_SWAY_ENTRIES`.
const NUM_SWAY_ENTRIES: usize = 100;
/// `W3DTreeBuffer::MAX_SWAY_TYPES`.
const MAX_SWAY_TYPES: usize = 10;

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
struct Tree {
    model: u32,
    position: [f32; 3],
    angle: f32,
    scale: f32,
    /// `swayType`: 0 stands still, 1..=10 follow a wave.
    sway: usize,
}

/// `W3DTreeBuffer`: the trees and the breeze's state.
pub(crate) struct Trees {
    loaded: bool,
    trees: Vec<Tree>,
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
            // `addTree`'s first sway type, replaced by `updateSway`'s.
            let sway = self.rng.int(0, MAX_SWAY_TYPES as i32 - 1) as usize;
            self.trees.push(Tree {
                model,
                position,
                angle,
                scale: crate::effects::asset_scale(ctx, template),
                sway,
            });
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

    /// One drawn frame of the breeze (`drawTrees`' sway update), after the
    /// trees of a newly started game are taken.
    pub(crate) fn step(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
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
    }

    /// Each tree's model into `models`, its bones into `palette`.
    pub(crate) fn draw(
        &self,
        library: &ModelLibrary,
        models: &mut Vec<ModelInstance>,
        palette: &mut Vec<Rows>,
    ) {
        for tree in &self.trees {
            let (s, c) = tree.angle.sin_cos();
            let k = tree.scale;
            let p = tree.position;
            let root: Rows = [
                [c * k, -s * k, 0.0, p[0]],
                [s * k, c * k, 0.0, p[1]],
                [0.0, 0.0, k, p[2]],
            ];
            let bone_base = palette.len();
            library.skeleton(tree.model).pose(&root, None, &[], palette);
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
            });
        }
    }
}
