//! Which model a drawable shows: its template's draw modules, the condition
//! state `findBestInfo` picks, and what that state shows (model, hidden and
//! shown sub-objects, muzzle flashes, tracks, debris), plus the module data
//! the client reads (tires, treads, supply bones, sciences).

use super::*;

/// What a template's draw modules show for a given condition.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct DrawChoice {
    pub(super) model_name: Vec<u8>,
    /// Lowercase sub-object names to hide or show.
    pub(super) hide_show: Vec<(Vec<u8>, bool)>,
    /// Lowercase muzzle flash names of every state that shows this model
    /// (see [`model_muzzle_flashes`]).
    pub(super) muzzle_flashes: Vec<Vec<u8>>,
    pub(super) texture_override: Option<Vec<u8>>,
    /// `W3DModelDraw::hideAllHeadlights`: a model draw hides every
    /// sub-object whose name has `HEADLIGHT` in it unless the drawable is
    /// at `NIGHT`. Other draws' render objects keep theirs.
    pub(super) hide_headlights: bool,
}

/// The lowercase muzzle flash names a render object of `model` hides and
/// shows: those of every condition and transition state of the module
/// that shows the same model. `W3DModelDraw::setModelState` keeps one
/// render object across states with the same model (and turret names), and
/// `hideAllMuzzleFlashes` and `handleClientRecoil` only ever touch the
/// current state's flashes. A flash that one state shows and hides
/// therefore stays as the last of them left it, which is hidden once its
/// recoil is over, in a state that does not name it. ShockWave's Ravage
/// tank (Spec_ChinaTankBattleMaster, NVT80) names `PRIMARY TurretFX` in
/// its plain states, but not in `USING_WEAPON_C` (its Ramjet Shells, which
/// name a `MuzzleFX` the model lacks) or `USER_2`. Keying the flash on the
/// current state alone drew TURRETFX01 as solid there: a cannon flash stuck
/// at the barrel after the ramjet shot.
///
/// A render object created directly in a state that does not name its flash
/// shows it in retail, since nothing has hidden it yet; that case is not
/// modelled.
pub(super) fn model_muzzle_flashes(draw: &W3DModelDrawModuleData, model: &[u8]) -> Vec<Vec<u8>> {
    let mut names = BTreeSet::new();
    let states = draw
        .condition_states
        .iter()
        .chain(draw.transition_map.values());
    for s in states.filter(|s| s.model_name.eq_ignore_ascii_case(model)) {
        for n in s.weapon_muzzle_flash.iter().filter(|n| !n.is_empty()) {
            names.insert(n.to_ascii_lowercase());
        }
    }
    names.into_iter().collect()
}

/// A model's sub-objects: lowercase full name, mesh name and bone.
pub(super) type SubObjects = Vec<(Vec<u8>, Vec<u8>, usize)>;

/// A drawable's `m_subObjectVec`: lowercase sub-object names and whether
/// each is hidden, in the order `showSubObject` first named them.
pub type SubObjectOverrides = Vec<(Vec<u8>, bool)>;

/// A template's drawing modules, resolved once.
#[derive(Debug, Clone)]
pub(super) enum DrawModule {
    /// A model draw, a tank draw's tread fields (`W3DTankDraw`,
    /// `W3DOverlordTankDraw`, `W3DTankTruckDraw`) and a truck draw's tire
    /// effects (`W3DTruckDraw` and its kin, `W3DTankTruckDraw`).
    Model(
        W3DModelDrawModuleData,
        Option<Box<TreadData>>,
        Option<Box<TireData>>,
    ),
    Fixed {
        model: Vec<u8>,
        texture: Option<Vec<u8>>,
    },
}

/// `W3DModelDrawModuleData::findBestInfo`: without the module's ignored
/// conditions, the state with the most of the bits among its condition
/// sets, then the fewest bits not asked for; the first of equals, each
/// state's sets tried last first.
pub fn find_best_info(
    draw: &W3DModelDrawModuleData,
    condition: u128,
) -> Option<&ModelConditionInfo> {
    let bits = condition & !draw.ignore_condition_states;
    let mut best = None;
    let (mut best_yes, mut best_extra) = (0, 999);
    for state in &draw.condition_states {
        for yes in state.conditions_yes.iter().rev() {
            let matched = (bits & yes).count_ones();
            let extra = (!bits & yes).count_ones();
            if matched > best_yes || (matched >= best_yes && extra < best_extra) {
                best = Some(state);
                best_yes = matched;
                best_extra = extra;
            }
        }
    }
    best
}

/// Which of a draw module's states a drawable is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum StateRef {
    /// A tree or prop draw's one model.
    Fixed,
    /// An index into the module's condition states.
    State(usize),
    /// A transition state, by its signature.
    Transition(u64),
    /// A debris draw's model, an index into the library's debris names
    /// (`W3DDebrisDraw::setModelName`, per drawable).
    Debris(u32),
}

/// What a draw module's state shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    /// No model (`None`).
    Nothing,
    Model(u32),
    /// A particle emitter prototype (`ParticleEmitterClass`).
    Emitter(u32),
    /// A model that does not load.
    Failed,
}

impl ModelLibrary {
    pub(super) fn draw_modules(
        &mut self,
        ctx_things: &oxide_hour_data::thing::ThingFactory,
        template: usize,
    ) -> &[DrawModule] {
        let sciences = &mut self.sciences;
        let supply_prefixes = &mut self.supply_prefixes;
        let dependencies = &mut self.dependencies;
        self.templates.entry(template).or_insert_with(|| {
            let t = &ctx_things.templates[template];
            let mut out = Vec::new();
            for nugget in &t.draw_modules {
                let data = &ctx_things.module_data[nugget.data].data;
                // A dependency draw draws only when its container's draw
                // clears it (`W3DDependencyModelDraw::doDrawModule`).
                if let ModuleData::W3DDependencyModelDraw(d) = data {
                    dependencies.insert(
                        (template, out.len()),
                        d.attach_to_drawable_bone_in_container.clone(),
                    );
                }
                if let ModuleData::W3DScienceModelDraw(d) = data {
                    sciences.insert((template, out.len()), d.required_science);
                }
                if let ModuleData::W3DSupplyDraw(d) = data {
                    supply_prefixes.insert((template, out.len()), d.supply_bone_prefix.clone());
                }
                match data {
                    ModuleData::W3DTreeDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: (!d.texture_name.is_empty()).then(|| d.texture_name.clone()),
                    }),
                    ModuleData::W3DPropDraw(d) => out.push(DrawModule::Fixed {
                        model: d.model_name.clone(),
                        texture: None,
                    }),
                    // Its model is the drawable's, from the object
                    // creation list (`StateRef::Debris`).
                    _ if nugget.name == b"W3DDebrisDraw" => out.push(DrawModule::Fixed {
                        model: Vec::new(),
                        texture: None,
                    }),
                    other => {
                        if let Some(d) = oxide_hour_logic::art::model_draw_data(other) {
                            let tread = match other {
                                ModuleData::W3DTankDraw(t) => Some(Box::new(t.tread.clone())),
                                ModuleData::W3DTankTruckDraw(t) => Some(Box::new(t.tread.clone())),
                                _ => None,
                            };
                            let tires = match other {
                                ModuleData::W3DTruckDraw(t) => Some(Box::new(t.tires.clone())),
                                ModuleData::W3DTankTruckDraw(t) => Some(Box::new(t.tires.clone())),
                                _ => None,
                            };
                            out.push(DrawModule::Model(d.clone(), tread, tires));
                        }
                    }
                }
            }
            out
        })
    }

    /// The science a `W3DScienceModelDraw` module needs the local player
    /// to have; `None` for any other module.
    pub fn required_science(
        &self,
        template: usize,
        module: usize,
    ) -> Option<oxide_hour_data::science::ScienceType> {
        self.sciences.get(&(template, module)).copied()
    }

    /// A `W3DDependencyModelDraw` module's `AttachToBoneInContainer`
    /// (empty when it names none); `None` for any other module.
    pub fn dependency_bone(&self, template: usize, module: usize) -> Option<&[u8]> {
        self.dependencies
            .get(&(template, module))
            .map(Vec::as_slice)
    }

    /// A `W3DSupplyDraw` module's `SupplyBonePrefix`; `None` for any other
    /// module.
    pub fn supply_bone_prefix(&self, template: usize, module: usize) -> Option<&[u8]> {
        self.supply_prefixes
            .get(&(template, module))
            .map(Vec::as_slice)
    }

    /// How many draw modules a template shows.
    pub fn module_count(
        &mut self,
        things: &oxide_hour_data::thing::ThingFactory,
        template: usize,
    ) -> usize {
        self.draw_modules(things, template).len()
    }

    /// A `W3DModelDraw`-like module's data; `None` for a tree or prop.
    pub fn module_data(&self, template: usize, module: usize) -> Option<&W3DModelDrawModuleData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(d, _, _) => Some(d),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// A truck draw's tire fields: the dust and sprays it kicks up.
    pub fn tire_data(&self, template: usize, module: usize) -> Option<&TireData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, _, t) => t.as_deref(),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// A tank draw's tread fields: the debris its treads kick up.
    /// A tank draw's tread fields and whether it is a `W3DTankDraw`, whose
    /// treads also scroll as it pivots (a `W3DTankTruckDraw` has tires too,
    /// and its pivot scrolling is commented out).
    pub fn tread_draw(&self, template: usize, module: usize) -> Option<(&TreadData, bool)> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, t, tires) => t.as_deref().map(|t| (t, tires.is_none())),
            DrawModule::Fixed { .. } => None,
        }
    }

    pub fn tread_data(&self, template: usize, module: usize) -> Option<&TreadData> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(_, t, _) => t.as_deref(),
            DrawModule::Fixed { .. } => None,
        }
    }

    /// The state that shows debris model `name` (lowercased, interned).
    pub fn debris_state(&mut self, name: &[u8]) -> StateRef {
        let name = name.to_ascii_lowercase();
        let i = match self.debris_names.iter().position(|n| *n == name) {
            Some(i) => i,
            None => {
                self.debris_names.push(name);
                self.debris_names.len() - 1
            }
        };
        StateRef::Debris(i as u32)
    }

    /// The state `findBestInfo` picks for the module under `condition`.
    pub fn best_state(&self, template: usize, module: usize, condition: u128) -> Option<StateRef> {
        match self.templates.get(&template)?.get(module)? {
            DrawModule::Model(d, _, _) => {
                let info = find_best_info(d, condition)?;
                let index = d
                    .condition_states
                    .iter()
                    .position(|s| std::ptr::eq(s, info))?;
                Some(StateRef::State(index))
            }
            DrawModule::Fixed { .. } => Some(StateRef::Fixed),
        }
    }

    /// A module's condition or transition state.
    pub fn state_info(
        &self,
        template: usize,
        module: usize,
        state: StateRef,
    ) -> Option<&ModelConditionInfo> {
        let d = self.module_data(template, module)?;
        match state {
            StateRef::Fixed | StateRef::Debris(_) => None,
            StateRef::State(i) => d.condition_states.get(i),
            StateRef::Transition(sig) => d.transition_map.get(&sig),
        }
    }

    /// The model a module's state shows, loaded as needed.
    pub fn state_model(
        &mut self,
        fs: &mut FileSystem,
        things: &oxide_hour_data::thing::ThingFactory,
        template: usize,
        module: usize,
        state: StateRef,
    ) -> Shown {
        self.state_model_with(fs, things, template, module, state, &[], false)
    }

    /// [`Self::state_model`] for a drawable whose `m_subObjectVec` holds
    /// `overrides` (lowercase sub-object names and whether each is hidden,
    /// as `SubObjectsUpgrade` sets them with `showSubObject`):
    /// `doHideShowSubObjs` hides and shows the state's sub-objects, then
    /// `updateSubObjects` applies the overrides over them. A model draw's
    /// headlights show only at `night` (`hideAllHeadlights`, which
    /// `setModelState` runs after them).
    #[allow(clippy::too_many_arguments)]
    pub fn state_model_with(
        &mut self,
        fs: &mut FileSystem,
        things: &oxide_hour_data::thing::ThingFactory,
        template: usize,
        module: usize,
        state: StateRef,
        overrides: &[(Vec<u8>, bool)],
        night: bool,
    ) -> Shown {
        let key = (template, module, state, overrides.to_vec(), night);
        if let Some(shown) = self.state_models.get(&key) {
            return *shown;
        }
        self.draw_modules(things, template);
        let choice = match self.templates[&template].get(module) {
            Some(DrawModule::Model(d, _, _)) => {
                let info = match state {
                    StateRef::State(i) => d.condition_states.get(i),
                    StateRef::Transition(sig) => d.transition_map.get(&sig),
                    StateRef::Fixed | StateRef::Debris(_) => None,
                };
                info.filter(|s| {
                    !s.model_name.is_empty() && !s.model_name.eq_ignore_ascii_case(b"none")
                })
                .map(|s| DrawChoice {
                    model_name: s.model_name.clone(),
                    hide_show: s
                        .hide_show
                        .iter()
                        .map(|h| (h.name.to_ascii_lowercase(), h.hide))
                        .chain(overrides.iter().cloned())
                        .collect(),
                    muzzle_flashes: model_muzzle_flashes(d, &s.model_name),
                    texture_override: None,
                    hide_headlights: !night,
                })
            }
            Some(DrawModule::Fixed { .. }) if matches!(state, StateRef::Debris(_)) => {
                let StateRef::Debris(i) = state else {
                    unreachable!()
                };
                self.debris_names.get(i as usize).map(|name| DrawChoice {
                    model_name: name.clone(),
                    hide_show: Vec::new(),
                    muzzle_flashes: Vec::new(),
                    texture_override: None,
                    hide_headlights: false,
                })
            }
            Some(DrawModule::Fixed { model, texture }) => {
                (!model.is_empty() && !model.eq_ignore_ascii_case(b"none")).then(|| DrawChoice {
                    model_name: model.to_ascii_lowercase(),
                    hide_show: Vec::new(),
                    muzzle_flashes: Vec::new(),
                    texture_override: texture.clone(),
                    hide_headlights: false,
                })
            }
            None => None,
        };
        let shown = match choice {
            None => Shown::Nothing,
            Some(choice) => match self.model(fs, &choice) {
                Some(id) => Shown::Model(id),
                None if self.emitter_names.contains_key(&upper(&choice.model_name)) => {
                    Shown::Emitter(self.emitter_names[&upper(&choice.model_name)])
                }
                None => {
                    self.unresolved.models.insert(upper(&choice.model_name));
                    let name = things.templates[template].name.clone();
                    if self.failed.insert(name.clone(), ()).is_none() {
                        eprintln!(
                            "model: {} ({}) did not load; nothing is drawn for it",
                            String::from_utf8_lossy(&name),
                            String::from_utf8_lossy(&choice.model_name)
                        );
                    }
                    Shown::Failed
                }
            },
        };
        self.state_models.insert(key, shown);
        shown
    }

    /// The model's object-space box (`Get_Obj_Space_Bounding_Box`):
    /// centre and half extents.
    pub fn shadow(&self, model: u32) -> &[crate::shadow::ShadowMesh] {
        self.shadows.get(model as usize).map_or(&[], Vec::as_slice)
    }

    /// The model draws a sub-object `hideAllHeadlights` would hide by day.
    pub fn draws_headlights(&self, model: u32) -> bool {
        self.headlights.contains(&model)
    }
}
