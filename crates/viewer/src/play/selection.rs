//! Picking and selecting (`SelectionXlat`): which object is under the
//! cursor, click and box selection, select-matching, teams, the hero and
//! idle-worker keys, and the unit responses a selection plays.

use super::*;

impl PickObject {
    /// Where `ray` meets the object: a structure's box, a unit's sphere.
    pub(super) fn hit(&self, ray: &Ray) -> Option<f32> {
        match self.footprint {
            Some((half, angle)) => ray_box(ray, self.position, half, self.height.max(4.0), angle),
            None => ray_sphere(ray, self.center, self.radius),
        }
    }
}

/// The object `ray` meets first: a unit before any structure. Retail
/// casts the ray at the drawn meshes, so a unit in a building's yard or
/// doorway is picked there; the structure's box would hide it.
pub(super) fn pick_nearest<'a>(ray: &Ray, candidates: &[&'a PickObject]) -> Option<&'a PickObject> {
    let nearest = |structures: bool| {
        candidates
            .iter()
            .filter(|o| o.footprint.is_some() == structures)
            .filter_map(|o| o.hit(ray).map(|t| (*o, t)))
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(o, _)| o)
    };
    nearest(false).or_else(|| nearest(true))
}

pub(super) fn flat(a: Vec3, b: Vec3) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

impl App {
    /// The ground under pixel `px`.
    pub(super) fn ground(&self, px: [f32; 2]) -> Option<Vec3> {
        let view = self.view()?;
        let far = self.camera?.far();
        self.grid.intersect(&view.ray(px[0], px[1]), far, 2.0)
    }

    /// The object whose bounds the ray under `px` meets first.
    pub(super) fn pick(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> =
            objects.iter().filter(|o| o.selectable || o.enemy).collect();
        pick_nearest(&ray, &candidates)
    }

    /// `MSG_CREATE_SELECTED_GROUP(createNewGroup, ids...)`, or
    /// `MSG_DESTROY_SELECTED_GROUP` for a new empty selection.
    pub(super) fn select(&self, ids: &[ObjectId], new_group: bool) {
        if ids.is_empty() {
            if new_group {
                if let Some(mut m) = self.message(MSG_DESTROY_SELECTED_GROUP) {
                    m.append_boolean_argument(true);
                    self.send(m);
                }
            }
            return;
        }
        if let Some(mut m) = self.message(MSG_CREATE_SELECTED_GROUP) {
            m.append_boolean_argument(new_group);
            for &id in ids {
                m.append_object_id_argument(id);
            }
            self.send(m);
        }
    }

    /// The selectable object under `px` (`pickDrawable` with
    /// `getPickTypesForContext`: `PICK_TYPE_SELECTABLE`, and
    /// `PICK_TYPE_FORCEATTACKABLE` in force attack mode).
    pub(super) fn pick_selectable(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> = objects
            .iter()
            .filter(|o| o.pick_selectable || (self.ctrl && o.force_attackable))
            .collect();
        pick_nearest(&ray, &candidates)
    }

    /// The rest of `MSG_MOUSE_LEFT_CLICK` for the drawables under a click
    /// or in a box: the selection messages, and the unit response of the
    /// human's own (`CommandTranslator` weeds out the others').
    pub(super) fn apply_selection(&mut self, candidates: &[select_rules::Candidate], point: bool) {
        let (current, all_selected) = {
            let Some(latest) = self.latest.as_ref() else {
                return;
            };
            let current: Vec<(Relation, bool)> = latest
                .selected
                .iter()
                .filter_map(|id| latest.objects.iter().find(|o| o.id == *id))
                .map(|o| (o.relation, o.structure))
                .collect();
            let all = candidates.iter().all(|c| latest.selected.contains(&c.id));
            (current, all)
        };
        let click = select_rules::Click {
            point,
            prefer: self.shift,
        };
        match select_rules::left_click(&current, candidates, click, all_selected) {
            select_rules::Outcome::Pass => {
                if !self.shift {
                    self.select(&[], true);
                }
            }
            select_rules::Outcome::Deselect(ids) => {
                if let Some(mut m) = self.message(MSG_REMOVE_FROM_SELECTED_GROUP) {
                    for id in ids {
                        m.append_object_id_argument(id);
                    }
                    self.send(m);
                }
            }
            select_rules::Outcome::Select { ids, new_group } => {
                // `SelectionTranslator`'s drag: more than one drawable
                // selected is `recordDragSelection`.
                if !point && ids.len() > 1 {
                    lock(&self.shared.academy_client).drag_selections += 1;
                }
                self.select(&ids, new_group);
                let own: Vec<ObjectId> = candidates
                    .iter()
                    .filter(|c| c.relation == Relation::Mine && ids.contains(&c.id))
                    .map(|c| c.id)
                    .collect();
                self.voice(&own, Voice::Select);
            }
        }
    }

    /// The human's selectable objects on screen that `pred` accepts.
    pub(super) fn on_screen(&self, pred: impl Fn(&PickObject) -> bool) -> Vec<ObjectId> {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return Vec::new();
        };
        latest
            .objects
            .iter()
            .filter(|o| o.own && o.selectable && pred(o))
            .filter(|o| {
                view.project(o.center).is_some_and(|p| {
                    (0.0..view.width).contains(&p[0]) && (0.0..view.height).contains(&p[1])
                })
            })
            .map(|o| o.id)
            .collect()
    }

    /// The unit response for the first of `ids`, through the audio
    /// engine's hook.
    pub(super) fn voice(&mut self, ids: &[ObjectId], kind: Voice) {
        let Some(voices) = self.voices.as_mut() else {
            return;
        };
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        if let Some(o) = ids
            .iter()
            .find_map(|id| latest.objects.iter().find(|o| o.id == *id))
        {
            voices.play_voice(o.id, o.template, kind);
        }
    }

    /// The selection's response to an order.
    pub(super) fn order_voice(&mut self, kind: Voice) {
        let selected = self
            .latest
            .as_ref()
            .map(|l| l.selected.clone())
            .unwrap_or_default();
        self.voice(&selected, kind);
    }

    /// A team key: ctrl makes team `n` of the selection, shift adds it to
    /// the selection, the bare digit selects it.
    pub(super) fn team_key(&mut self, team: usize) {
        let kind = input::team_message(team, self.ctrl, self.shift);
        let Some(mut m) = self.message(kind) else {
            return;
        };
        if self.ctrl {
            for &id in self.latest.as_ref().map_or(&[][..], |l| &l.selected[..]) {
                m.append_object_id_argument(id);
            }
        }
        self.send(m);
    }

    /// ctrl+A: every unit of the human's (not structures).
    pub(super) fn select_all(&mut self) {
        let ids: Vec<ObjectId> = self.latest.as_ref().map_or_else(Vec::new, |l| {
            l.objects
                .iter()
                .filter(|o| o.own && o.selectable && !o.structure)
                .map(|o| o.id)
                .collect()
        });
        self.select(&ids, true);
        self.voice(&ids, Voice::Select);
    }

    /// A drag box: `MSG_MOUSE_LEFT_CLICK` with a region, whose drawables
    /// `iterateDrawablesInRegion` hands `addDrawableToList` (selectable
    /// ones of the pick kinds).
    pub(super) fn box_select(&mut self, a: [f32; 2], b: [f32; 2]) {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return;
        };
        let inside: Vec<&PickObject> = latest
            .objects
            .iter()
            .filter(|o| o.pick_selectable && o.is_selectable)
            .collect();
        let centers: Vec<Vec3> = inside.iter().map(|o| o.center).collect();
        let candidates: Vec<select_rules::Candidate> = box_select(&view, a, b, &centers)
            .into_iter()
            .map(|i| select_rules::Candidate {
                id: inside[i].id,
                relation: inside[i].relation,
                structure: inside[i].structure,
            })
            .collect();
        self.apply_selection(&candidates, false);
    }

    /// The object under `px` a context command may take: anything
    /// selectable, an enemy's or a structure (a dock, a garrison, a repair
    /// bay).
    pub(super) fn pick_target(&self, px: [f32; 2]) -> Option<&PickObject> {
        let view = self.view()?;
        let objects = &self.latest.as_ref()?.objects;
        let ray = view.ray(px[0], px[1]);
        let candidates: Vec<&PickObject> = objects
            .iter()
            .filter(|o| o.selectable || o.enemy || o.structure)
            .collect();
        pick_nearest(&ray, &candidates)
    }

    /// The human's mass-selectable objects (`isMassSelectable`: selectable,
    /// not structures) that are not in `selected`, on screen or across the
    /// map, that `pred` accepts.
    pub(super) fn gather(
        &self,
        selected: &HashSet<ObjectId>,
        screen: bool,
        pred: impl Fn(&PickObject) -> bool,
    ) -> Vec<ObjectId> {
        let (Some(view), Some(latest)) = (self.view(), self.latest.as_ref()) else {
            return Vec::new();
        };
        let mut ids: Vec<ObjectId> = latest
            .objects
            .iter()
            .filter(|o| o.own && o.selectable && !o.structure && !selected.contains(&o.id))
            .filter(|o| pred(o))
            .filter(|o| {
                !screen
                    || view.project(o.center).is_some_and(|p| {
                        (0.0..view.width).contains(&p[0]) && (0.0..view.height).contains(&p[1])
                    })
            })
            .map(|o| o.id)
            .collect();
        ids.sort_unstable();
        ids
    }

    /// Whether the first selected object is a structure, for the
    /// "across map" message.
    pub(super) fn first_selected_structure(&self) -> bool {
        self.latest.as_ref().is_some_and(|l| {
            l.selected
                .first()
                .and_then(|id| l.objects.iter().find(|o| o.id == *id))
                .is_some_and(|o| o.structure)
        })
    }

    /// `MSG_META_SELECT_MATCHING_UNITS` (E):
    /// `selectUnitsMatchingCurrentSelection`, on screen and then, when
    /// that adds none, across the map.
    pub(super) fn select_matching(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let selected: HashSet<ObjectId> = latest.selected.iter().copied().collect();
        let mut kins: Vec<usize> = latest
            .objects
            .iter()
            .filter(|o| o.own && selected.contains(&o.id))
            .map(|o| o.kin)
            .collect();
        kins.sort_unstable();
        kins.dedup();
        if kins.is_empty() {
            self.say("GUI:NothingSelected", &[]);
            return;
        }
        for screen in [true, false] {
            let ids: Vec<ObjectId> = kins
                .iter()
                .flat_map(|&kin| self.gather(&selected, screen, |o| o.kin == kin))
                .collect();
            if !ids.is_empty() {
                if let Some(mut m) = self.message(MSG_CREATE_SELECTED_GROUP_NO_SOUND) {
                    m.append_boolean_argument(false);
                    for &id in &ids {
                        m.append_object_id_argument(id);
                    }
                    self.send(m);
                }
                let label = if screen {
                    "GUI:SelectedAcrossScreen"
                } else {
                    "GUI:SelectedAcrossMap"
                };
                self.say(label, &[]);
                return;
            }
        }
        if !self.first_selected_structure() {
            self.say("GUI:SelectedAcrossMap", &[]);
        }
    }

    /// `MSG_META_SELECT_ALL` (X): a selection with a dozer, harvester,
    /// `IGNORES_SELECT_ALL` or structure in it goes; then
    /// `selectAllUnitsByType` adds the other units, on screen and then,
    /// when that adds none, across the map.
    pub(super) fn select_all_units(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let mut selected: HashSet<ObjectId> = latest.selected.iter().copied().collect();
        let disqualified = latest
            .objects
            .iter()
            .any(|o| selected.contains(&o.id) && (o.select_all_excluded || o.structure));
        if disqualified {
            self.select(&[], true);
            selected.clear();
        }
        let first_structure = !disqualified && self.first_selected_structure();
        for screen in [true, false] {
            let ids = self.gather(&selected, screen, |o| !o.select_all_excluded);
            if !ids.is_empty() {
                self.select(&ids, selected.is_empty());
                self.voice(&ids, Voice::Select);
                let label = if screen {
                    "GUI:SelectedAcrossScreen"
                } else {
                    "GUI:SelectedAcrossMap"
                };
                self.say(label, &[]);
                return;
            }
        }
        if !first_structure {
            self.say("GUI:SelectedAcrossMap", &[]);
        }
    }

    /// `MSG_META_SELECT_NEXT_UNIT`/`PREV_UNIT` (ctrl+right/left) and the
    /// workers' (ctrl+up/down), over the client's drawable list
    /// (`input::cycle_pick`): the pick is selected alone and looked at;
    /// the next worker with nothing selected also plays its voice.
    pub(super) fn cycle_selection(&mut self, kind: input::Cycle) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let Some(i) = input::cycle_pick(&latest.drawables, &latest.selected, kind) else {
            return;
        };
        let (id, position) = (latest.drawables[i].id, latest.drawables[i].position);
        let voice = kind == input::Cycle::NextWorker && latest.selected.is_empty();
        self.select(&[id], true);
        if voice {
            self.voice(&[id], Voice::Select);
        }
        self.radar_look_at(position);
    }

    /// `MSG_META_SELECT_HERO` (ctrl+H).
    pub(super) fn select_hero(&mut self) {
        let Some((id, position)) = self.latest.as_ref().and_then(|l| l.hero) else {
            return;
        };
        self.select(&[id], true);
        self.radar_look_at(position);
    }

    /// `InGameUI::selectNextIdleWorker` (the idle worker button): with one
    /// object selected, the idle dozer after it in the list (wrapping),
    /// else the first; its container if it is inside one, and the camera
    /// looks at it.
    pub(super) fn select_next_idle_worker(&mut self) {
        let Some(latest) = self.latest.as_ref() else {
            return;
        };
        let workers = &latest.idle_workers;
        let Some(first) = workers.first() else {
            return;
        };
        let mut next = *first;
        if let [only] = latest.selected[..] {
            if let Some(i) = workers.iter().position(|w| w.id == only) {
                next = workers[(i + 1) % workers.len()];
            }
        }
        self.select(&[next.select], true);
        self.radar_look_at(next.position);
    }
}
