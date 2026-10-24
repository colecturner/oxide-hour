// Based on EA's Object.cpp, ThingFactory.cpp and GameLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Logic objects: what `ThingFactory::newObject` makes, so far without
//! their modules' state.
use crate::game_logic::is_kind_of;
use crate::player::PlayerList;
use crate::team::TeamFactory;
use iron_dunes_core::name_key::NameKeyGenerator;
use iron_dunes_core::random::Random;
use iron_dunes_data::thing::{GeometryInfo, ThingFactory, ThingTemplate};
use std::collections::BTreeMap;
use std::io;

/// `ObjectID`.
pub type ObjectId = u32;

/// `INVALID_ID`.
pub const INVALID_ID: ObjectId = 0;

/// `CONSTRUCTION_COMPLETE`: an object's construction percent when built.
pub const CONSTRUCTION_COMPLETE: f32 = -1.0;

/// `LAYER_GROUND`, the `PathfindLayerEnum` every object starts on.
pub const LAYER_GROUND: u8 = 1;

/// The helper modules the `Object` constructor puts before the template's
/// behavior modules, in that order, with their module tags.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Helper {
    /// `ObjectSMCHelper`, on every object.
    SpecialModelCondition,
    /// `StatusDamageHelper`, unless the template has an `InactiveBody`.
    StatusDamage,
    /// `SubdualDamageHelper`, unless the template has an `InactiveBody`.
    SubdualDamage,
    /// `ObjectRepulsorHelper`, when the AI enables repulsors and the
    /// template is `CAN_BE_REPULSED`.
    Repulsor,
    /// `ObjectDefectionHelper`, unless the template is `SHRUBBERY`.
    Defection,
    /// `ObjectWeaponStatusHelper`, `FiringTracker` and
    /// `TempWeaponBonusHelper`, when the template can have a weapon.
    WeaponStatus,
    FiringTracker,
    TempWeaponBonus,
}

impl Helper {
    /// The module tag the helper's static module data names.
    pub fn tag(self) -> &'static [u8] {
        match self {
            Self::SpecialModelCondition => b"ModuleTag_SMCHelper",
            Self::StatusDamage => b"ModuleTag_StatusDamageHelper",
            Self::SubdualDamage => b"ModuleTag_SubdualDamageHelper",
            Self::Repulsor => b"ModuleTag_RepulsorHelper",
            Self::Defection => b"ModuleTag_DefectionHelper",
            Self::WeaponStatus => b"ModuleTag_WeaponStatusHelper",
            Self::FiringTracker => b"ModuleTag_FiringTrackerHelper",
            Self::TempWeaponBonus => b"ModuleTag_TempWeaponBonusHelper",
        }
    }
}

/// `Object`, as far as its constructor and `initObject` are ported.
#[derive(Debug, Clone, PartialEq)]
pub struct Object {
    pub id: ObjectId,
    /// An index into [`ThingFactory::templates`]: after the build
    /// variation, if any, was picked.
    pub template: usize,
    /// An index into [`TeamFactory::teams`].
    pub team: usize,
    /// `m_originalTeamName`: the team's prototype name when it was set.
    pub original_team_name: Vec<u8>,
    /// Bits indexed by `OBJECT_STATUS_NAMES`.
    pub status: u128,
    /// A `PathfindLayerEnum`.
    pub layer: u8,
    pub construction_percent: f32,
    pub geometry: GeometryInfo,
    pub vision_range: f32,
    pub shroud_clearing_range: f32,
    pub shroud_range: f32,
    pub helpers: Vec<Helper>,
    /// The template's behavior modules, as indexes into its
    /// `behavior_modules`, in the order they are made.
    pub behavior_modules: Vec<usize>,
    /// The experience tracker's level, an index into `VETERANCY_NAMES`,
    /// and its experience points.
    pub veterancy_level: usize,
    pub experience: i32,
    pub is_selectable: bool,
    pub is_receiving_difficulty_bonus: bool,
    /// `m_safeOcclusionFrame`.
    pub safe_occlusion_frame: u32,
    pub position: [f32; 3],
    pub orientation: f32,
}

/// `GameLogic`'s object list: objects in creation order (the original
/// prepends each to its list, so it walks them newest first), found by
/// ID through its lookup table.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectList {
    /// `m_nextObjID`.
    pub next_id: ObjectId,
    pub objects: Vec<Object>,
    lookup: BTreeMap<ObjectId, usize>,
}

impl Default for ObjectList {
    /// The list `GameLogic::reset` leaves: IDs start at 1.
    fn default() -> Self {
        Self {
            next_id: 1,
            objects: Vec::new(),
            lookup: BTreeMap::new(),
        }
    }
}

impl ObjectList {
    /// `allocateObjectID`: wraps as an unsigned int.
    pub fn allocate_object_id(&mut self) -> ObjectId {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// `findObjectByID`, as an index into `objects`.
    pub fn find(&self, id: ObjectId) -> Option<usize> {
        self.lookup.get(&id).copied()
    }

    /// The objects in the order the original's list holds them.
    pub fn iter_list(&self) -> impl Iterator<Item = &Object> {
        self.objects.iter().rev()
    }
}

/// What making an object reads and changes besides the object list.
pub struct NewObjectContext<'a> {
    pub things: &'a ThingFactory,
    pub players: &'a mut PlayerList,
    pub teams: &'a mut TeamFactory,
    pub name_keys: &'a mut NameKeyGenerator,
    /// The logic random stream.
    pub random: &'a mut Random,
    /// `AIData`'s `EnableRepulsors`.
    pub enable_repulsors: bool,
    /// `GameLogic::getFrame`.
    pub frame: u32,
}

fn can_possibly_have_any_weapon(template: &ThingTemplate) -> bool {
    let sets = &template.weapon_sets;
    sets.iter()
        .any(|set| set.weapons.iter().any(Option::is_some))
}

/// `ThingFactory::newObject` with the `Object` constructor and
/// `initObject`: returns the new object's index in `objects`.
///
/// A template with build variations is replaced by one picked with the
/// logic random stream (kept when the pick names no template). Without
/// a team, or with one whose player is an observer or dead, the object
/// joins the neutral player's default team, at the front of its members.
/// The name keys the original allocates on the way are allocated in the
/// same order. Not ported yet: the modules themselves (so neither their
/// constructors, some of which draw logic random values, nor
/// `onObjectCreated`, `onCreate` or update scheduling), template
/// overrides, AI attitude, power, the radar, the partition manager, the
/// drawable, upgrades, battle plans and single player difficulty bonuses.
pub fn new_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: usize,
    team: Option<usize>,
    status: u128,
) -> io::Result<usize> {
    let things = ctx.things;
    let mut template = template;
    let variations = &things.templates[template].build_variations;
    if !variations.is_empty() {
        let which = ctx.random.inclusive_i32(0, variations.len() as i32 - 1);
        if let Some(variation) = things.find_index(&variations[which as usize]) {
            template = variation;
        }
    }
    let thing = &things.templates[template];

    let vision_range = thing.vision_range;
    let mut shroud_clearing_range = thing.shroud_clearing_range;
    if shroud_clearing_range == -1.0 {
        shroud_clearing_range = vision_range;
    }
    let id = list.allocate_object_id();
    let index = list.objects.len();

    // setTeam: a team of an inactive player gives way to the neutral
    // default team, as does no team at all.
    let neutral = ctx.players.players[0].default_team;
    let mut team = team.or(neutral);
    if let Some(t) = team {
        let owner = ctx.teams.prototypes[ctx.teams.teams[t].prototype].owner;
        let player = &ctx.players.players[owner];
        if player.observer || player.is_player_dead {
            team = neutral;
        }
    }
    let team =
        team.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "no team for a new object"))?;
    ctx.teams.teams[team].members.insert(0, index);
    let prototype = &ctx.teams.prototypes[ctx.teams.teams[team].prototype];
    let owner = prototype.owner;
    let original_team_name = prototype.name.clone();
    // becomingTeamMember: joining a team of a player other than the
    // neutral one looks for an AutoDepositUpdate, which finds none, as
    // the modules are not made yet.
    if owner != 0 {
        ctx.name_keys.name_to_key(b"AutoDepositUpdate");
    }

    let modules = &thing.behavior_modules;
    let mut helpers = vec![Helper::SpecialModelCondition];
    if !modules.iter().any(|m| m.name == b"InactiveBody") {
        helpers.extend([Helper::StatusDamage, Helper::SubdualDamage]);
    }
    if ctx.enable_repulsors && is_kind_of(thing, "CAN_BE_REPULSED") {
        helpers.push(Helper::Repulsor);
    }
    if !is_kind_of(thing, "SHRUBBERY") {
        helpers.push(Helper::Defection);
    }
    if can_possibly_have_any_weapon(thing) {
        helpers.extend([
            Helper::WeaponStatus,
            Helper::FiringTracker,
            Helper::TempWeaponBonus,
        ]);
    }
    // Each helper's tag is a static name key, made on first use.
    for helper in &helpers {
        ctx.name_keys.name_to_key(helper.tag());
    }
    if !modules.is_empty() {
        ctx.name_keys.name_to_key(b"PhysicsBehavior");
    }

    // The experience tracker starts at the level the player produces the
    // template at, with that level's minimum experience.
    let key = ctx.name_keys.name_to_key(&thing.name);
    let levels = &ctx.players.players[owner].production_veterancy_levels;
    let veterancy_level = levels.get(&key).copied().unwrap_or(0);
    let experience = if veterancy_level == 0 {
        0
    } else {
        thing.experience_required[veterancy_level]
    };

    list.objects.push(Object {
        id,
        template,
        team,
        original_team_name,
        status,
        layer: LAYER_GROUND,
        construction_percent: CONSTRUCTION_COMPLETE,
        geometry: thing.geometry,
        vision_range,
        shroud_clearing_range,
        shroud_range: 0.0,
        helpers,
        behavior_modules: (0..modules.len()).collect(),
        veterancy_level,
        experience,
        is_selectable: is_kind_of(thing, "SELECTABLE"),
        // initObject: the script engine wants difficulty bonuses from the
        // start of every game.
        is_receiving_difficulty_bonus: true,
        safe_occlusion_frame: ctx.frame.wrapping_add(thing.occlusion_delay),
        position: [0.0; 3],
        orientation: 0.0,
    });
    list.lookup.insert(id, index);
    Ok(index)
}
