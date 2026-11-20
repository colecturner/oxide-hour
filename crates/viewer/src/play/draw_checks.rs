//! Render-vs-logic checks: each frame, what the client draws, picks and
//! maps for the local player against what the logic lets that player see.
//!
//! - No enemy is drawn, picked or on the radar unless one of its cells is
//!   clear for the local player (or it is `ALWAYS_VISIBLE`, outside the
//!   partition, or the partition has not run yet), allowing the
//!   `m_shroudClearFrame` grace after it was last wholly clear
//!   (`Drawable::updateDrawable`), and none while its stealth hides it.
//!   The radar's blips are the picked objects' (`Radar::renderObjectList`
//!   skips what `getShroudedStatus` fogs, as `W3DScene` does).
//! - Every drawn object is registered and not destroyed: nothing is drawn
//!   after the logic deletes it; and every drawn object can be picked.
//! - Ghost objects are drawn only for immobile objects, and an enemy's
//!   only once the player saw it (`W3DGhostObject`; a neutral structure,
//!   such as a map's civilian building, shows its ghost unseen). A ghost
//!   shows the models its drawable last drew (`snapShot` on the frame it
//!   fogs) and does not change while it stands.
//! - An object in `AIDeadState` is drawn in a `DYING` state (or a
//!   transition into one) by each draw module that has a matching one.
//! - Every drawn object runs the draw modules of its drawable's template
//!   (a disguised one's is its disguise's, `changeVisualDisguise`), and a
//!   disguised one is drawn in the house colour its tooltip gives the
//!   local player (the disguise's player's to an active enemy).
//! - No model draw shows its `HEADLIGHT` sub-objects unless its condition
//!   has `NIGHT` (`W3DModelDraw::hideAllHeadlights`).
//!
//! `oxide-hour-viewer draw-check` runs them over a replay as one of its
//! players; the release tests run them over scripted skirmishes.

use super::{owner, snapshot, Loaders, Snapshot};
use crate::controlbar::ImageLoader;
use crate::fog::{invisible_by_stealth, kind_bit};
use crate::models::{ModelInstance, ModelLibrary, StateRef};
use crate::watch3d::PlayScene;
use crate::{anim2d, generals, icons};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::art::condition_bit;
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList, OBJECT_STATUS_DESTROYED};
use oxide_hour_logic::partition::CellShroudStatus;
use oxide_hour_logic::player::Relationship;
use oxide_hour_tools::headless::{InstallPaths, LiveFrame};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::Arc;

/// `LOGICFRAMES_PER_SECOND`.
pub(super) const SECOND: u32 = 30;

/// One broken check: the frame, the object, its template and the rule.
#[derive(Debug, Clone)]
pub(super) struct Violation {
    pub frame: u32,
    pub id: ObjectId,
    pub template: String,
    pub rule: &'static str,
    pub detail: String,
}

impl fmt::Display for Violation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "frame {} object {} {}: {}",
            self.frame, self.id, self.template, self.rule
        )?;
        if !self.detail.is_empty() {
            write!(f, " ({})", self.detail)?;
        }
        Ok(())
    }
}

/// What a run covered, to make sure each check had something to check.
#[derive(Debug, Default, Clone, Copy)]
pub(super) struct Coverage {
    pub enemy_drawn: u32,
    pub enemy_hidden: u32,
    pub enemy_picked: u32,
    pub enemy_on_radar: u32,
    pub ghosts: u32,
    pub enemy_ghosts: u32,
    /// Ghost snapshots compared with what their drawables last drew.
    pub ghost_snapshots: u32,
    pub dying: u32,
    pub deleted_after_drawn: u32,
    /// Disguised objects drawn as their disguise.
    pub disguised_drawn: u32,
    /// Models drawn with their headlights (only at night).
    pub headlights_drawn: u32,
    /// Riders drawn with the containers that show them.
    pub riders_drawn: u32,
    /// Particle uplink cannon client beams checked.
    pub uplink_beams: u64,
}

/// How far from its cannon an uplink beam's end may lie: the outer nodes
/// and the connector sit on the dish, well inside its footprint.
const UPLINK_BEAM_REACH: f32 = 250.0;

impl Coverage {
    #[cfg(test)]
    pub(super) fn add(&mut self, o: &Coverage) {
        self.enemy_drawn += o.enemy_drawn;
        self.enemy_hidden += o.enemy_hidden;
        self.enemy_picked += o.enemy_picked;
        self.enemy_on_radar += o.enemy_on_radar;
        self.ghosts += o.ghosts;
        self.enemy_ghosts += o.enemy_ghosts;
        self.ghost_snapshots += o.ghost_snapshots;
        self.dying += o.dying;
        self.deleted_after_drawn += o.deleted_after_drawn;
        self.riders_drawn += o.riders_drawn;
        self.disguised_drawn += o.disguised_drawn;
        self.headlights_drawn += o.headlights_drawn;
        self.uplink_beams += o.uplink_beams;
    }
}

/// The logic's view of each object for the human, kept across frames.
#[derive(Default)]
pub(super) struct Sight {
    /// Some cell clear while it lived.
    seen: HashSet<ObjectId>,
    immobile: HashSet<ObjectId>,
    /// The last frame all its cells were clear.
    clear: HashMap<ObjectId, u32>,
    /// Visible this frame.
    pub visible: HashSet<ObjectId>,
}

impl Sight {
    fn update(&mut self, frame: &LiveFrame<'_, '_>) {
        let (list, ctx, human) = (&*frame.list, &*frame.ctx, frame.human);
        let now = ctx.frame;
        let always = kind_bit("ALWAYS_VISIBLE");
        let immobile = kind_bit("IMMOBILE");
        let pm = &list.partition;
        self.visible.clear();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            let kind = ctx.things.templates[o.template].kind_of;
            if kind & immobile != 0 {
                self.immobile.insert(o.id);
            }
            let data = pm.data.get(index).and_then(Option::as_ref);
            let (visible, all_clear) = match data {
                _ if kind & always != 0 => (true, false),
                // `Object::getShroudedStatus` is CLEAR for an object out
                // of the partition, which starts the drawable's 2-second
                // grace (`setShroudClearFrame`) as a clear one does.
                None => (true, true),
                _ if !pm.updated_since_last_reset => (true, false),
                Some(d) => {
                    let clear = d
                        .cells
                        .iter()
                        .filter(|&&c| pm.cells[c].shroud_status(human) == CellShroudStatus::Clear)
                        .count();
                    (clear > 0, clear > 0 && clear == d.cells.len())
                }
            };
            if all_clear {
                self.clear.insert(o.id, now);
            }
            let grace = self
                .clear
                .get(&o.id)
                .filter(|&&f| f != 0)
                .is_some_and(|&f| {
                    let limit = if o.effectively_dead { 5 } else { 2 } * SECOND;
                    now < f + limit
                });
            if visible && data.is_some() {
                self.seen.insert(o.id);
            }
            if visible || grace {
                self.visible.insert(o.id);
            }
        }
    }
}

/// What a ghost or a drawable shows: each model and its house colour.
type ModelKeys = Vec<(u32, [u32; 3])>;

fn model_keys<'a>(models: impl Iterator<Item = &'a ModelInstance>) -> ModelKeys {
    let mut keys: ModelKeys = models
        .map(|m| (m.model, m.house.map(f32::to_bits)))
        .collect();
    keys.sort_unstable();
    keys
}

/// A ghost's snapshot as the checks saw it taken.
struct GhostSeen {
    keys: ModelKeys,
    /// Its object was the local player's enemy when it was taken.
    was_enemy: bool,
    /// Its drawable has been drawn since, so a new snapshot may replace it.
    redrawn: bool,
    /// Its template's name.
    template: String,
}

/// The template name of the object `id`, if it is still listed.
fn template_of(list: &ObjectList, ctx: &NewObjectContext<'_>, id: ObjectId) -> Option<String> {
    list.find(id).map(|i| {
        String::from_utf8_lossy(&ctx.things.templates[list.objects[i].template].name).into_owned()
    })
}

/// The checks, frame by frame, with what they carry across frames.
#[derive(Default)]
pub(super) struct Checker {
    pub sight: Sight,
    pub cover: Coverage,
    drawn_before: HashSet<ObjectId>,
    /// The models each object drew on the last frame it was drawn.
    last_drawn: HashMap<ObjectId, ModelKeys>,
    /// Each standing ghost as its snapshot showed it.
    ghost_models: HashMap<ObjectId, GhostSeen>,
    /// The first violation of each object and rule.
    pub failures: Vec<Violation>,
    /// Every violation, repeats included.
    pub violations: u64,
    reported: HashSet<(ObjectId, &'static str)>,
    /// Each terrain track's edges laid so far.
    track_edges: HashMap<(ObjectId, usize), u32>,
}

impl Checker {
    /// Notes a violation; only an object's first of each rule is kept.
    fn fail(
        &mut self,
        frame: u32,
        id: ObjectId,
        template: String,
        rule: &'static str,
        detail: String,
    ) {
        self.violations += 1;
        if self.reported.insert((id, rule)) {
            self.failures.push(Violation {
                frame,
                id,
                template,
                rule,
                detail,
            });
        }
    }

    /// Checks one frame's draw (`snap`, after the client stepped) against
    /// the logic.
    pub(super) fn frame(&mut self, frame: &LiveFrame<'_, '_>, snap: &Snapshot, loaders: &Loaders) {
        let now = frame.ctx.frame;
        let dying = condition_bit("DYING");
        self.sight.update(frame);
        let (list, ctx) = (&*frame.list, &*frame.ctx);
        let human = ctx.players.players.get(frame.human);
        let enemy = |team: usize| {
            human.is_some_and(|p| p.get_relationship(ctx.teams, team) == Relationship::Enemies)
        };
        let name = |template: usize| {
            String::from_utf8_lossy(&ctx.things.templates[template].name).into_owned()
        };
        let registered: HashSet<usize> = list.registered.iter().copied().collect();
        // What the 3D view draws.
        let mut drawn = HashSet::new();
        let mut riders = Vec::new();
        let mut by_owner: HashMap<ObjectId, Vec<&ModelInstance>> = HashMap::new();
        for (i, &index) in snap.drawn.owners.iter().enumerate() {
            let o = &list.objects[index];
            by_owner
                .entry(o.id)
                .or_default()
                .push(&snap.drawn.models[i]);
            // A rider its container shows (an Overlord's turret, a
            // Sentinel's upper cannon) is drawn with the container, and
            // judged by it.
            if registered.contains(&index)
                && o.status & OBJECT_STATUS_DESTROYED == 0
                && crate::watch3d::drawn_rider(list, ctx, index)
            {
                if let Some(container) = o.contained_by {
                    riders.push((o.id, o.template, list.objects[container].id));
                }
                continue;
            }
            if !drawn.insert(o.id) {
                continue;
            }
            if !registered.contains(&index)
                || o.status & OBJECT_STATUS_DESTROYED != 0
                || o.contained_by.is_some()
            {
                let rule = if o.contained_by.is_some() {
                    "contained object drawn"
                } else {
                    "deleted object drawn"
                };
                self.fail(now, o.id, name(o.template), rule, String::new());
                continue;
            }
            if enemy(o.team) {
                self.cover.enemy_drawn += 1;
                if !self.sight.visible.contains(&o.id) {
                    self.fail(
                        now,
                        o.id,
                        name(o.template),
                        "enemy drawn in the fog",
                        String::new(),
                    );
                }
                if invisible_by_stealth(list, ctx, index, frame.human) {
                    self.fail(
                        now,
                        o.id,
                        name(o.template),
                        "stealthed enemy drawn",
                        String::new(),
                    );
                }
            }
        }
        for &(id, template, container) in &riders {
            self.cover.riders_drawn += 1;
            if !drawn.contains(&container) {
                self.fail(
                    now,
                    id,
                    name(template),
                    "rider drawn without its container",
                    String::new(),
                );
            }
        }
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED == 0
                && o.contained_by.is_none()
                && enemy(o.team)
                && !drawn.contains(&o.id)
            {
                self.cover.enemy_hidden += 1;
            }
        }
        // Objects drawn on an earlier frame and since deleted.
        let mut deleted = 0;
        self.drawn_before.retain(|&id| {
            let alive = list
                .find(id)
                .is_some_and(|i| list.objects[i].status & OBJECT_STATUS_DESTROYED == 0);
            deleted += u32::from(!alive);
            alive
        });
        self.cover.deleted_after_drawn += deleted;
        self.drawn_before.extend(drawn.iter().copied());
        // A disguised drawable: its disguise's draw modules, in the colour
        // the tooltip names (`createMouseoverHint`, an independent
        // reading of the same swap).
        let mut owners: Vec<_> = by_owner.keys().copied().collect();
        owners.sort_unstable();
        for id in owners {
            let Some(index) = list.find(id) else { continue };
            let o = &list.objects[index];
            let want = crate::animate::drawn_template(list, index);
            if let Some(anim) = loaders.scene.animator().object(id) {
                if anim.template() != want {
                    self.fail(
                        now,
                        id,
                        name(o.template),
                        "drawn with another template's draw modules",
                        format!("drawn {}, drawable {}", name(anim.template()), name(want)),
                    );
                }
            }
            if want == o.template {
                continue;
            }
            self.cover.disguised_drawn += 1;
            let (_, _, colour_player) = crate::play::tip_identity(list, ctx, index, frame.human);
            let expected = colour_player
                .and_then(|p| ctx.players.players.get(p))
                .map(|p| oxide_hour_viewer::player_rgb(p.color).map(|c| f32::from(c) / 255.0));
            if let Some(expected) = expected {
                if let Some(m) = by_owner[&id].iter().find(|m| m.house != expected) {
                    self.fail(
                        now,
                        id,
                        name(o.template),
                        "disguise drawn in another house colour",
                        format!("drawn {:?}, tooltip {:?}", m.house, expected),
                    );
                }
            }
        }
        // `hideAllHeadlights`: a model draw shows its `HEADLIGHT`
        // sub-objects only while its condition has `NIGHT`.
        let night = condition_bit("NIGHT");
        for (i, &index) in snap.drawn.owners.iter().enumerate() {
            let model = snap.drawn.models[i].model;
            if !loaders.library.draws_headlights(model) {
                continue;
            }
            self.cover.headlights_drawn += 1;
            let o = &list.objects[index];
            let condition = loaders
                .scene
                .animator()
                .object(o.id)
                .and_then(|a| a.condition())
                .unwrap_or(0);
            if condition & night == 0 {
                self.fail(
                    now,
                    o.id,
                    name(o.template),
                    "headlights drawn by day",
                    format!("condition {condition:#x}"),
                );
            }
        }
        // What a click picks and the radar shows: the same objects drawn.
        let picked: HashSet<ObjectId> = snap.objects.iter().map(|p| p.id).collect();
        for &id in &drawn {
            if !picked.contains(&id) && list.find(id).is_some_and(|i| registered.contains(&i)) {
                let template = template_of(list, ctx, id).unwrap_or_default();
                self.fail(now, id, template, "drawn but not pickable", String::new());
            }
        }
        for p in &snap.objects {
            if !p.enemy {
                continue;
            }
            self.cover.enemy_picked += 1;
            self.cover.enemy_on_radar += u32::from(p.on_radar);
            if !self.sight.visible.contains(&p.id) {
                let rule = if p.on_radar {
                    "fogged enemy pickable and on the radar"
                } else {
                    "fogged enemy pickable"
                };
                // The object's cells as the player sees them.
                let cells = list.find(p.id).and_then(|i| {
                    let pm = &list.partition;
                    pm.data.get(i).and_then(Option::as_ref).map(|d| {
                        d.cells
                            .iter()
                            .map(|&c| format!("{:?}", pm.cells[c].shroud_status(frame.human)))
                            .collect::<Vec<_>>()
                            .join(" ")
                    })
                });
                let detail = format!("cells {}", cells.as_deref().unwrap_or("none"));
                self.fail(now, p.id, name(p.template), rule, detail);
            }
        }
        // Each ghost's snapshot: what its drawable drew on the frame it
        // fogged (or last drew, if the fog hid it at once). It changes
        // only by a new snapshot, which needs the drawable to have been
        // drawn since the last (`snapShot` frees the old one; a ghost the
        // fog kept while the object was shrouded or clear can be replaced
        // that way). Whether its object was an enemy then is kept: a
        // neutral structure's ghost stands unseen, and stays when an enemy
        // captures the structure out of sight.
        let fog = loaders.scene.fog();
        self.ghost_models
            .retain(|id, _| fog.ghosts.contains_key(id));
        let mut ghosts: Vec<_> = fog.ghosts.iter().collect();
        ghosts.sort_unstable_by_key(|(&id, _)| id);
        for (&id, ghost) in ghosts {
            let keys = model_keys(ghost.models.iter());
            let template = template_of(list, ctx, id)
                .or_else(|| self.ghost_models.get(&id).map(|g| g.template.clone()))
                .unwrap_or_default();
            if let Some(g) = self.ghost_models.get(&id) {
                if g.keys == keys {
                    continue;
                }
                if !g.redrawn {
                    self.fail(
                        now,
                        id,
                        template,
                        "ghost changed while it stood",
                        String::new(),
                    );
                    continue;
                }
            }
            let last = by_owner
                .get(&id)
                .map(|m| model_keys(m.iter().copied()))
                .or_else(|| self.last_drawn.get(&id).cloned());
            if let Some(last) = last {
                self.cover.ghost_snapshots += 1;
                if last != keys {
                    self.fail(
                        now,
                        id,
                        template.clone(),
                        "ghost differs from its drawable's last draw",
                        format!("ghost {keys:?}, drawable {last:?}"),
                    );
                }
            }
            let was_enemy = list.find(id).is_some_and(|i| enemy(list.objects[i].team));
            self.ghost_models.insert(
                id,
                GhostSeen {
                    keys,
                    was_enemy,
                    redrawn: false,
                    template,
                },
            );
        }
        for id in by_owner.keys() {
            if let Some(g) = self.ghost_models.get_mut(id) {
                g.redrawn = true;
            }
        }
        // The ghosts drawn.
        let mut drawn_ghosts: Vec<_> = fog.drawn_ghost_ids().collect();
        drawn_ghosts.sort_unstable();
        for id in drawn_ghosts {
            self.cover.ghosts += 1;
            let template = self
                .ghost_models
                .get(&id)
                .map(|g| g.template.clone())
                .unwrap_or_default();
            if !self.sight.immobile.contains(&id) {
                self.fail(
                    now,
                    id,
                    template.clone(),
                    "ghost of a mobile object",
                    String::new(),
                );
            }
            if self.ghost_models.get(&id).is_some_and(|g| g.was_enemy) {
                self.cover.enemy_ghosts += 1;
                if !self.sight.seen.contains(&id) {
                    let who = list
                        .find(id)
                        .map(|i| format!("owned by player {}", owner(ctx, &list.objects[i])))
                        .unwrap_or_default();
                    self.fail(now, id, template, "ghost of an unseen enemy", who);
                }
            }
        }
        for (&id, models) in &by_owner {
            self.last_drawn
                .insert(id, model_keys(models.iter().copied()));
        }
        self.last_drawn
            .retain(|&id, _| list.find(id).is_some() || fog.ghosts.contains_key(&id));
        // The dying.
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
                continue;
            }
            if crate::animate::death_conditions(list, index) & dying == 0 {
                continue;
            }
            let Some(anim) = loaders.scene.animator().object(o.id) else {
                self.fail(
                    now,
                    o.id,
                    name(o.template),
                    "dying object not animated",
                    String::new(),
                );
                continue;
            };
            let condition = anim.condition().unwrap_or(0);
            if condition & dying == 0 {
                self.fail(
                    now,
                    o.id,
                    name(o.template),
                    "dying object drawn alive",
                    format!("condition {condition:#x}"),
                );
                continue;
            }
            for (module, m) in anim.modules.iter().enumerate() {
                let Some(d) = loaders
                    .library
                    .module_data(crate::animate::drawn_template(list, index), module)
                else {
                    continue;
                };
                let bits = condition & !d.ignore_condition_states;
                let has_dying = d.condition_states.iter().any(|s| {
                    s.conditions_yes
                        .iter()
                        .any(|&c| c & dying != 0 && c & !bits == 0)
                });
                if !has_dying {
                    continue;
                }
                self.cover.dying += 1;
                // A DYING state, or one that matches the condition as well
                // (`findBestInfo` keeps the first of equal matches, so a
                // `RUBBLE` state can beat a `DYING` one on `RUBBLE DYING`),
                // or the best state waiting for the current one to finish
                // (`WaitForStateToFinishIfPossible`, which a ConditionState
                // copies from the default state: an angry mob member that
                // dies mid-throw finishes the throw first).
                let best = crate::models::find_best_info(d, condition);
                let is_best =
                    |i: usize| best.is_some_and(|b| std::ptr::eq(b, &d.condition_states[i]));
                let ok = match m.state {
                    Some(StateRef::Transition(_)) => true,
                    Some(StateRef::State(i)) => {
                        d.condition_states[i]
                            .conditions_yes
                            .iter()
                            .any(|&c| c & dying != 0)
                            || is_best(i)
                            || matches!(m.next, Some(StateRef::State(n)) if is_best(n))
                    }
                    _ => false,
                };
                if !ok {
                    self.fail(
                        now,
                        o.id,
                        name(o.template),
                        "dying object's draw module not in a DYING state",
                        format!("module {module} in {:?}, condition {condition:#x}", m.state),
                    );
                }
                // A death state with animations plays one
                // (`W3DModelDraw::setModelState`), or the body stands in
                // its bind pose.
                if let Some(StateRef::State(i)) = m.state {
                    let state = &d.condition_states[i];
                    if ok && !state.animations.is_empty() && m.play.is_none() {
                        self.fail(
                            now,
                            o.id,
                            name(o.template),
                            "dying object's death animation not playing",
                            format!(
                                "module {module} state {i} showing {:?}: {}",
                                m.shown,
                                state
                                    .animations
                                    .iter()
                                    .map(|a| String::from_utf8_lossy(&a.name).into_owned())
                                    .collect::<Vec<_>>()
                                    .join(" ")
                            ),
                        );
                    }
                }
            }
        }
        // Projectile streams and laser beams are their objects' draw
        // modules (`W3DProjectileStreamDraw`, `W3DLaserDraw`): drawn only
        // while the player sees the object (`Drawable::draw`).
        let mut streaming: Vec<ObjectId> =
            snap.drawn.streak_owners.iter().flatten().copied().collect();
        streaming.sort_unstable();
        streaming.dedup();
        for id in streaming {
            if list.find(id).is_some() && !self.sight.visible.contains(&id) {
                let template = template_of(list, ctx, id).unwrap_or_default();
                self.fail(
                    now,
                    id,
                    template,
                    "stream or laser drawn in the fog",
                    String::new(),
                );
            }
        }
        // A particle uplink cannon's client beams run between its own
        // bones (outer nodes, connector, fire bone) and straight up from
        // the fire bone (`createConnectorLasers`, `createGroundToOrbitLaser`):
        // every end lies within the dish's footprint.
        for (id, beams) in loaders.scene.uplink_lasers() {
            let Some(index) = list.find(id) else {
                continue;
            };
            let at = list.objects[index].position;
            let far = |p: [f32; 3]| (p[0] - at[0]).hypot(p[1] - at[1]) > UPLINK_BEAM_REACH;
            self.cover.uplink_beams += beams.len() as u64;
            if let Some((start, end)) = beams.iter().find(|(s, e)| far(*s) || far(*e)) {
                let template = template_of(list, ctx, id).unwrap_or_default();
                self.fail(
                    now,
                    id,
                    template,
                    "uplink beam end far from its cannon",
                    format!("beam {start:?} -> {end:?}, cannon at {at:?}"),
                );
            }
        }
        // Terrain tracks: a drawable fully obscured by the shroud lays only
        // transparent cap edges (`W3DModelDraw::reactToTransformChange`).
        let tracks = loaders.scene.tracks();
        self.track_edges.retain(|key, _| tracks.contains_key(key));
        let mut keys: Vec<_> = tracks.keys().copied().collect();
        keys.sort_unstable();
        for key in keys {
            let (total, alpha) = tracks[&key].newest();
            let before = self.track_edges.insert(key, total).unwrap_or(0);
            let id = key.0;
            if total > before && alpha > 0.0 && !self.sight.visible.contains(&id) {
                let template = template_of(list, ctx, id).unwrap_or_default();
                self.fail(now, id, template, "track laid in the fog", String::new());
            }
        }
    }
}

/// The play client's loaders, as a game without a window starts them.
pub(super) fn loaders(fs: &mut FileSystem) -> Loaders {
    let mut library = ModelLibrary::new();
    let scene = PlayScene::new(fs, &mut library);
    let mut images = ImageLoader::new(fs);
    let anims = Arc::new(anim2d::Library::new(images.animations(fs)));
    Loaders {
        library,
        images,
        anims,
        difficulty: 2,
        names: None,
        score_screen: None,
        advice: None,
        scene,
        text: generals::Text::load(fs),
        end_screens: HashMap::new(),
        ammo_place: icons::AmmoPipPlace::load(fs),
        power_bar: None,
        chrome: None,
        replay_selection: None,
        client_selects: None,
        defeat_untold: None,
        idle_workers: Vec::new(),
        superweapons: crate::superweapons::Superweapons::new(),
        superweapon_eva: Vec::new(),
        radius_cursors: crate::radius_cursor::load(fs),
        radius_textures: Default::default(),
        floating: None,
        floating_frame: None,
        selection_flash: (0.5, false),
        flashes: HashMap::new(),
        was_selected: HashSet::new(),
        campaign: false,
        radar_shroud: Default::default(),
        radar_overlay: None,
        slots: Vec::new(),
        building: Default::default(),
        ui_watch: Default::default(),
        local_player: None,
        observer: crate::observer::Builder::new(),
        chrome_observer: false,
    }
}

/// `OXIDE_HOUR_SCENE_FIND=STEP` (a debug aid for picking screenshot
/// scenes): every STEP frames, prints on stderr the busiest 400-unit
/// squares of the map, counting dying, firing, stealthed, garrisoned,
/// damaged and airborne objects, as `S frame x y score dying firing
/// stealth garrison damaged air templates...`.
fn scene_find(frame: &LiveFrame<'_, '_>) {
    use oxide_hour_logic::death::status_bit;
    let (list, ctx) = (&*frame.list, &*frame.ctx);
    let firing = status_bit("IS_FIRING_WEAPON");
    let stealthed = status_bit("STEALTHED");
    let air = kind_bit("AIRCRAFT");
    let dying = condition_bit("DYING");
    let (garrisoned, damaged, really) = (
        condition_bit("GARRISONED"),
        condition_bit("DAMAGED"),
        condition_bit("REALLYDAMAGED"),
    );
    const CELL: f32 = 400.0;
    let mut cells: HashMap<(i32, i32), ([u32; 6], Vec<usize>)> = HashMap::new();
    for &index in &list.registered {
        let o = &list.objects[index];
        if o.status & OBJECT_STATUS_DESTROYED != 0 || o.contained_by.is_some() {
            continue;
        }
        let thing = &ctx.things.templates[o.template];
        let c = oxide_hour_logic::art::model_condition(list, ctx, index).unwrap_or(0);
        let flags = [
            crate::animate::death_conditions(list, index) & dying != 0,
            o.status & firing != 0,
            o.status & stealthed != 0,
            c & garrisoned != 0,
            c & (damaged | really) != 0,
            thing.kind_of & air != 0,
        ];
        if !flags.iter().any(|&f| f) {
            continue;
        }
        let key = (
            (o.position[0] / CELL).floor() as i32,
            (o.position[1] / CELL).floor() as i32,
        );
        let e = cells.entry(key).or_default();
        for (n, f) in e.0.iter_mut().zip(flags) {
            *n += u32::from(f);
        }
        e.1.push(o.template);
    }
    let score = |c: &[u32; 6]| 3 * c[0] + c[1] + 2 * c[2] + 2 * c[3] + c[4] + c[5];
    let mut ranked: Vec<_> = cells.into_iter().collect();
    ranked.sort_by_key(|(k, (c, _))| (std::cmp::Reverse(score(c)), *k));
    for ((x, y), (c, templates)) in ranked.into_iter().take(3) {
        let mut names: Vec<String> = templates
            .iter()
            .map(|&t| String::from_utf8_lossy(&ctx.things.templates[t].name).into_owned())
            .collect();
        names.sort();
        names.dedup();
        names.truncate(8);
        eprintln!(
            "S {} {} {} {} {:?} {}",
            ctx.frame,
            (x as f32 + 0.5) * CELL,
            (y as f32 + 0.5) * CELL,
            score(&c),
            c,
            names.join(",")
        );
    }
}

/// `draw-check`: plays `replay` headless as the player of `slot` (the
/// recording's local one by default) through frame `until` (its end by
/// default), printing each object's first violation of each rule. Returns
/// the number of violations and a summary line.
pub(crate) fn run(
    replay: &Path,
    slot: Option<usize>,
    until: Option<u32>,
) -> io::Result<(u64, String)> {
    let paths = InstallPaths::from_env()?;
    let mut fs = paths.open_file_system()?;
    let mut loaders = loaders(&mut fs);
    // A replay's players keep the recorded slots' names.
    loaders.replay_selection = Some(None);
    if let Some(info) = oxide_hour_formats::replay::parse_replay(&std::fs::read(replay)?)?
        .header
        .game_info
    {
        loaders.slots = info.slots.to_vec();
    }
    let mut check = Checker::default();
    let mut printed = 0;
    let mut last = 0;
    let scene_step = oxide_hour_core::env::var("OXIDE_HOUR_SCENE_FIND")
        .ok()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&s| s > 0);
    let profile = crate::client_profile::enabled();
    let mut summary_times = crate::client_profile::Summary::default();
    let mut client_done = std::time::Instant::now();
    let mut on_frame = |frame: &mut LiveFrame<'_, '_>| {
        last = frame.ctx.frame;
        let logic = client_done.elapsed().as_micros();
        if let Some(step) = scene_step {
            if frame.ctx.frame.is_multiple_of(step) {
                scene_find(frame);
            }
        }
        let started = std::time::Instant::now();
        let snap = snapshot(frame, &mut fs, &mut loaders, None, None, false);
        if profile {
            let client = started.elapsed().as_micros();
            let phases = crate::client_profile::take();
            let mut line = format!("cp {} logic={logic} snapshot={client}", frame.ctx.frame);
            for (name, us) in &phases {
                line.push_str(&format!(" {name}={us}"));
            }
            eprintln!("{line}");
            summary_times.add(logic, client, &phases);
        }
        check.frame(frame, &snap, &loaders);
        for v in &check.failures[printed..] {
            println!("{v}");
        }
        printed = check.failures.len();
        client_done = std::time::Instant::now();
        Ok(until.is_none_or(|u| frame.ctx.frame < u))
    };
    let summary = super::run_replay_seat_as(&paths, replay, slot, &mut on_frame)?;
    if profile {
        eprint!("{}", summary_times.report());
    }
    let c = &check.cover;
    let line = format!(
        "draw-check {}: frames to {last}, {} violations ({} distinct); \
         enemies drawn {} hidden {} picked {} on radar {}, ghosts {} (enemy {}), \
         dying {}, deleted after drawn {}, riders drawn {}{}",
        summary.map_name,
        check.violations,
        check.failures.len(),
        c.enemy_drawn,
        c.enemy_hidden,
        c.enemy_picked,
        c.enemy_on_radar,
        c.ghosts,
        c.enemy_ghosts,
        c.dying,
        c.deleted_after_drawn,
        c.riders_drawn,
        summary
            .stop
            .as_ref()
            .map_or(String::new(), |(f, e)| format!("; stopped at {f}: {e}"))
    );
    Ok((check.violations, line))
}
