//! Lasers (`LaserUpdate`, `W3DLaserDraw`): each laser object the logic
//! makes, from its parent's bone to its end, widening and decaying on the
//! client, with its muzzle and target particle systems.

use super::*;

impl Effects {
    /// `LaserUpdate`: each laser object the record notes (`createLaser`,
    /// `makeFeedbackLaser`) runs from its parent's bone (`updateStartPos`)
    /// to its fixed end, with its muzzle and target flares when the parent
    /// is at least partly clear to the viewer (`initLaser`); a laser gone
    /// takes its flares.
    pub(super) fn update_lasers(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        animator: &Animator,
    ) {
        let alive = |id: ObjectId| {
            list.find(id)
                .filter(|&i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0)
        };
        let mut kept = Vec::with_capacity(self.lasers.len());
        for laser in std::mem::take(&mut self.lasers) {
            if alive(laser.object).is_some() {
                kept.push(laser);
            } else {
                for s in laser.systems {
                    self.particles.destroy(s);
                }
            }
        }
        self.lasers = kept;
        for event in list.fx_events.iter() {
            let FxEvent::Laser {
                laser,
                parent,
                start,
                end,
                bone,
            } = event
            else {
                continue;
            };
            let Some(index) = alive(*laser) else {
                continue;
            };
            let template = list.objects[index].template;
            let Some((update, draw)) = laser_data(ctx, template) else {
                continue;
            };
            let texture = library.texture(fs, &draw.texture_name);
            let aspect = texture
                .and_then(|t| library.texture_aspect(t))
                .unwrap_or(1.0);
            let mut l = Laser {
                object: *laser,
                template,
                parent: Some(*parent),
                bone: bone.clone(),
                start: *start,
                end: *end,
                systems: Vec::new(),
                texture,
                aspect,
                width_scale: 1.0,
                widen: None,
                decay: None,
            };
            self.laser_start(list, ctx, library, animator, &mut l);
            let seen = match (list.find(*parent), self.local_player) {
                (Some(p), Some(player)) => !fogged_for(list, ctx, p, player),
                _ => true,
            };
            if seen {
                l.systems = self.laser_systems(update, l.start, l.end);
            }
            self.lasers.push(l);
        }
        let mut lasers = std::mem::take(&mut self.lasers);
        for laser in &mut lasers {
            self.laser_start(list, ctx, library, animator, laser);
        }
        self.lasers = lasers;
        self.update_uplink_beams(list, ctx, fs, library);
    }

    /// `initLaser`'s muzzle (`MuzzleParticleSystem`) and target
    /// (`TargetParticleSystem`) particle systems at the beam's ends.
    pub(super) fn laser_systems(
        &mut self,
        update: &LaserUpdateModuleData,
        start: [f32; 3],
        end: [f32; 3],
    ) -> Vec<u32> {
        let mut systems = Vec::new();
        for (name, at) in [
            (&update.particle_system_name, start),
            (&update.target_particle_system_name, end),
        ] {
            if name.is_empty() {
                continue;
            }
            if let Some(template) = self.particles.find(name) {
                let sys = self.particles.create(template);
                self.particles.set_position(sys, at);
                systems.push(sys);
            }
        }
        systems
    }

    /// `LaserUpdate::updateStartPos`: the firer's bone in the world, else
    /// its position; kept while the firer is gone.
    pub(super) fn laser_start(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        library: &ModelLibrary,
        animator: &Animator,
        laser: &mut Laser,
    ) {
        let Some(index) = laser.parent.and_then(|p| list.find(p)) else {
            return;
        };
        let o = &list.objects[index];
        laser.start = o.position;
        if laser.bone.is_empty() {
            return;
        }
        let Some(anim) = animator.object(o.id) else {
            return;
        };
        for (module, m) in anim.modules.iter().enumerate() {
            let (Shown::Model(model), Some(state)) = (m.shown, m.state) else {
                continue;
            };
            let Some(bone) = library.skeleton(model).bone(&laser.bone) else {
                continue;
            };
            let root = model_root(list, ctx, library, index, module, state);
            let mut bones = std::mem::take(&mut self.bones);
            pose_module(
                list, ctx, library, animator, index, module, &root, &mut bones,
            );
            if let Some(m) = bones.get(bone) {
                laser.start = [m[0][3], m[1][3], m[2][3]];
            }
            self.bones = bones;
            return;
        }
    }
}

/// A laser (`LaserUpdate` and `W3DLaserDraw`) as the client follows it.
#[derive(Debug, Clone)]
pub struct Laser {
    pub object: ObjectId,
    pub template: usize,
    /// The firer whose bone the start follows, if any.
    pub(super) parent: Option<ObjectId>,
    pub(super) bone: Vec<u8>,
    pub start: [f32; 3],
    pub end: [f32; 3],
    /// The muzzle and target particle systems.
    pub(super) systems: Vec<u32>,
    pub texture: Option<u32>,
    /// The texture's width over its height.
    pub aspect: f32,
    /// `LaserUpdate::getWidthScale`.
    pub width_scale: f32,
    /// A client laser's widening and decaying: start and finish frames.
    pub(super) widen: Option<(u32, u32)>,
    pub(super) decay: Option<(u32, u32)>,
}

impl Laser {
    /// `LaserUpdate::clientUpdate`'s width: decaying from one to nothing,
    /// else widening from nothing to one.
    pub(super) fn client_update(&mut self, now: u32) {
        let ratio = |(start, finish): (u32, u32)| {
            now.saturating_sub(start) as f32 / finish.saturating_sub(start).max(1) as f32
        };
        if let Some(decay) = self.decay {
            self.width_scale = (1.0 - ratio(decay)).max(0.0);
        } else if let Some(widen) = self.widen {
            self.width_scale = ratio(widen);
            if self.width_scale >= 1.0 {
                self.width_scale = 1.0;
                self.widen = None;
            }
        }
    }
}

/// A particle uplink cannon's client beams, as start and end points.
pub(crate) type UplinkBeams = (ObjectId, Vec<([f32; 3], [f32; 3])>);

/// A client-only laser's object id (it has no logic object).
pub(super) const INVALID_OBJECT_ID: ObjectId = 0;

/// A laser template's `LaserUpdate` and `W3DLaserDraw` data.
pub fn laser_data<'a>(
    ctx: &NewObjectContext<'a>,
    template: usize,
) -> Option<(&'a LaserUpdateModuleData, &'a W3DLaserDrawModuleData)> {
    let t = &ctx.things.templates[template];
    let update = t.client_update_modules.iter().find_map(|n| {
        match &ctx.things.module_data[n.data].data {
            ModuleData::LaserUpdate(d) => Some(d),
            _ => None,
        }
    })?;
    let draw = t
        .draw_modules
        .iter()
        .find_map(|n| match &ctx.things.module_data[n.data].data {
            ModuleData::W3DLaserDraw(d) => Some(d),
            _ => None,
        })?;
    Some((update, draw))
}

impl Effects {
    /// Every laser drawn: the weapons' and feedback lasers, the uplink
    /// cannons' orbital beams, and their connector and ground beams.
    pub fn all_lasers(&self) -> impl Iterator<Item = &Laser> {
        self.lasers
            .iter()
            .chain(self.uplink_beams.values())
            .chain(self.uplinks.values().flat_map(|u| u.lasers.iter()))
    }

    /// A client laser drawable of the named template with no parent
    /// (`initLaser(NULL, NULL, start, end)`): its flares always start.
    pub(super) fn free_laser(
        &mut self,
        ctx: &NewObjectContext<'_>,
        fs: &mut FileSystem,
        library: &mut ModelLibrary,
        name: &[u8],
        start: [f32; 3],
        end: [f32; 3],
    ) -> Option<Laser> {
        let template = ctx.things.find_index(name)?;
        let (update, draw) = laser_data(ctx, template)?;
        let texture = library.texture(fs, &draw.texture_name);
        let aspect = texture
            .and_then(|t| library.texture_aspect(t))
            .unwrap_or(1.0);
        let systems = self.laser_systems(update, start, end);
        Some(Laser {
            object: INVALID_OBJECT_ID,
            template,
            parent: None,
            bone: Vec::new(),
            start,
            end,
            systems,
            texture,
            aspect,
            width_scale: 1.0,
            widen: None,
            decay: None,
        })
    }
}
