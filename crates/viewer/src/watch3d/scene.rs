//! [`PlayScene`]: the client side of a live game, as `play` runs it each
//! logic frame (animation state machines, particles, effects, fog) and
//! draws from it.

use super::*;

/// What a frame draws: boxes, posed models, particles and a player's shroud.
#[derive(Default)]
pub(crate) struct PlayDrawn {
    pub(crate) boxes: Vec<BoxInstance>,
    pub(crate) models: Vec<ModelInstance>,
    pub(crate) palette: Vec<Rows>,
    pub(crate) sprites: Vec<Sprite>,
    pub(crate) ribbons: Vec<crate::streak_line::Ribbon>,
    pub(crate) shroud: Shroud,
    /// Decal shadows, volume shadows' triangles, and tracers and streams.
    pub(crate) decals: Vec<Decal>,
    pub(crate) casters: Vec<[f32; 3]>,
    pub(crate) streaks: Vec<Streak>,
    /// The object that draws each streak (none for a tracer).
    pub(crate) streak_owners: Vec<Option<ObjectId>>,
    /// The shoreline waves' quads.
    pub(crate) water_tracks: Vec<Decal>,
    /// The object drawn by each of the first `owners.len()` models (the
    /// ghosts' models follow).
    pub(crate) owners: Vec<usize>,
}

/// The client side of a live game as watch3d's worker runs it: each logic
/// frame the drawn objects' animation state machines, then the particle
/// systems and FX that their states and the logic's events start.
pub(crate) struct PlayScene {
    pub(super) animator: Animator,
    pub(super) effects: Effects,
    pub(super) flare: Option<u32>,
    pub(super) client: ClientData,
    pub(super) textures: VisualTextures,
    /// What the local player sees.
    pub(super) fog: crate::fog::Fog,
    pub(super) looks: crate::stealth_look::StealthLooks,
    pub(super) trees: crate::trees::Trees,
    pub(super) debris: crate::debris::DebrisDraws,
    /// The tree buffer's lists played since the audio last took them.
    pub(super) tree_sounds: Vec<(u32, [f32; 3])>,
    /// The shoreline waves.
    pub(super) water_tracks: std::cell::RefCell<crate::water_tracks::WaterTracks>,
}

impl PlayScene {
    pub(crate) fn new(fs: &mut FileSystem, library: &mut ModelLibrary) -> Self {
        let (_, client) = camera_defaults(fs);
        let mut effects = Effects::new(fs);
        effects.particles.particle_scale = client.particle_scale;
        effects.body_auto = Some(client.body_auto.clone());
        // `MaxParticleCount` of the high `StaticGameLOD`.
        effects.particles.max_particles = 3000;
        effects.shakes = Some(Vec::new());
        Self {
            animator: Animator::new(),
            effects,
            flare: library.texture(fs, b"EXLnzFlar2.tga"),
            client,
            textures: VisualTextures::default(),
            fog: crate::fog::Fog::new(),
            looks: crate::stealth_look::StealthLooks::new(),
            trees: crate::trees::Trees::new(),
            debris: crate::debris::DebrisDraws::new(),
            tree_sounds: Vec::new(),
            water_tracks: Default::default(),
        }
    }

    /// The map's shoreline waves ([`load_water_tracks`]).
    pub(crate) fn load_water_tracks(
        &mut self,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        real_map: &[u8],
    ) {
        self.water_tracks = load_water_tracks(fs, library, Some(real_map)).into();
    }

    /// The FX lists the tree buffer played (`ToppleFX`, `BounceFX`)
    /// since last asked, for their sounds.
    pub(crate) fn take_tree_sounds(&mut self) -> Vec<(u32, [f32; 3])> {
        std::mem::take(&mut self.tree_sounds)
    }

    /// The truck draws' powerslide sounds since last asked.
    pub(crate) fn take_truck_sounds(&mut self) -> Vec<crate::effects::TruckSound> {
        std::mem::take(&mut self.effects.truck_sounds)
    }

    /// The tactical view's `getAxisAlignedViewRegion`: only the drawables
    /// in it are drawn, so only they make their draw states' particle
    /// systems. `None` (no view yet) makes them at once.
    pub(crate) fn set_view_region(&mut self, region: Option<[f32; 4]>) {
        self.effects.view_region = region;
    }

    /// Whether the local player sees the drawable of `id`.
    pub(crate) fn shown(&self, id: ObjectId) -> bool {
        self.fog.shown(id)
    }

    /// The `ViewShake`s played since last asked.
    pub(crate) fn take_shakes(&mut self) -> Vec<([f32; 3], usize)> {
        self.effects
            .shakes
            .as_mut()
            .map(std::mem::take)
            .unwrap_or_default()
    }

    /// The middle of the first laser drawn, on the ground's plane.
    pub(crate) fn laser_spot(&self) -> Option<[f32; 2]> {
        self.effects
            .lasers
            .first()
            .map(|l| [0, 1].map(|i| (l.start[i] + l.end[i]) * 0.5))
    }

    /// One logic frame of the client: animation, then effects.
    pub(crate) fn step(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        local_player: usize,
    ) {
        self.effects.local_player = Some(local_player);
        crate::client_profile::mark();
        // `GameClient::update`: each drawable's shroud status, then its
        // update. The ghosts' snapshots are posed after the update (a
        // drawable's models are only known once it has animated; the
        // structures they show do not move).
        let snaps = self.fog.update(list, ctx, local_player, ctx.frame);
        crate::client_profile::phase("step.fog");
        animate_frame(list, ctx, fs, library, &mut self.animator);
        crate::client_profile::phase("step.animate");
        self.looks.update(list, ctx, Some(local_player));
        let (mut models, mut palette, mut captures) = (Vec::new(), Vec::new(), Vec::new());
        for index in snaps {
            models.clear();
            palette.clear();
            let colour = drawn_house_colour(list, ctx, index, Some(local_player));
            object_models(
                list,
                ctx,
                library,
                &self.animator,
                &self.effects,
                index,
                colour,
                &mut models,
                &mut palette,
                &mut captures,
                None,
            );
            self.fog.snapshot(list, index, &models, &palette);
        }
        self.effects
            .particles
            .obscured
            .clone_from(&self.fog.obscured);
        crate::client_profile::phase("step.looks_ghosts");
        self.trees.observe(list, ctx, fs, library);
        self.debris.draw(
            list,
            ctx,
            fs,
            library,
            self.effects.view_region,
            &mut self.trees.fx,
        );
        self.tree_sounds.extend_from_slice(&self.trees.fx);
        self.effects.client_fx.append(&mut self.trees.fx);
        crate::client_profile::phase("step.trees_debris");
        self.effects.update(list, ctx, fs, library, &self.animator);
        crate::client_profile::phase("step.effects_particles");
        self.trees
            .step(list, ctx, fs, library, self.effects.local_player);
        self.textures.load(list, ctx, fs, library);
        self.water_tracks.get_mut().step();
        crate::client_profile::phase("step.rest");
    }

    /// The frame as `player` sees it.
    pub(crate) fn draw(
        &self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        player: usize,
    ) -> PlayDrawn {
        let mut drawn = DrawnFrame::default();
        crate::client_profile::mark();
        drawables(
            list,
            ctx,
            library,
            &self.animator,
            &self.effects,
            self.flare,
            Some(&self.fog),
            &self.looks,
            &mut drawn,
        );
        crate::client_profile::phase("draw.drawables");
        player_shroud(list, player, self.client.shroud_levels, &mut drawn.shroud);
        self.trees
            .draw(library, &mut drawn.models, &mut drawn.palette);
        crate::client_profile::phase("draw.shroud_trees");
        let (mut decals, casters, mut streaks, mut streak_owners) = frame_extras(
            list,
            ctx,
            library,
            &self.effects,
            &self.textures,
            &drawn.models,
            &drawn.owners,
            &drawn.palette,
        );
        // Projectile streams and laser beams are their objects' draw
        // modules, and `Drawable::draw` returns before any of them runs
        // while the drawable is hidden or fully obscured by the shroud.
        crate::client_profile::phase("draw.extras");
        hide_streaks(&mut streaks, &mut streak_owners, |id| self.fog.shown(id));
        if let Some(terrain) = ctx.terrain {
            self.trees.shadows(terrain.height_map, &mut decals);
        }
        // The ghost objects, as their drawables were when they fogged.
        for ghost in self.fog.drawn_ghosts() {
            let base = drawn.palette.len() as u32;
            drawn.palette.extend_from_slice(&ghost.palette);
            drawn
                .models
                .extend(ghost.models.iter().map(|m| ModelInstance {
                    bone_base: m.bone_base + base,
                    ..*m
                }));
        }
        PlayDrawn {
            boxes: drawn.boxes,
            models: drawn.models,
            palette: drawn.palette,
            sprites: drawn.sprites,
            ribbons: drawn.ribbons,
            shroud: drawn.shroud,
            decals,
            casters,
            streaks,
            streak_owners,
            water_tracks: water_track_quads(&mut self.water_tracks.borrow_mut(), ctx),
            owners: drawn.owners,
        }
    }

    /// The local player's view of the objects.
    pub(crate) fn fog(&self) -> &crate::fog::Fog {
        &self.fog
    }

    /// The drawables' animation states.
    pub(crate) fn animator(&self) -> &Animator {
        &self.animator
    }

    /// The client's effects, for the tests.
    #[cfg(test)]
    pub(crate) fn effects(&self) -> &Effects {
        &self.effects
    }

    /// Each particle uplink cannon's client beams, for the draw checks.
    pub(crate) fn uplink_lasers(&self) -> Vec<crate::effects::UplinkBeams> {
        self.effects.uplink_lasers()
    }

    /// Each drawable's terrain tracks, by object and draw module.
    pub(crate) fn tracks(
        &self,
    ) -> &std::collections::HashMap<(ObjectId, usize), crate::decals::Track> {
        &self.effects.tracks
    }
}
