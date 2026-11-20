// Based on EA's Object.cpp, ThingFactory.cpp and GameLogic.cpp; see
// reference/logic.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Logic objects: what `ThingFactory::newObject` makes, with as much of
//! their modules as is ported.
use crate::ai::group::AiGroups;
use crate::body::{self, set_max_height_above_position, BodyGlobals};
use crate::contain::create_payload;
use crate::dispatch::selection::Selections;
use crate::minefield::MinefieldGlobals;
use crate::module::{BehaviorRefs, Helper, Module, ModuleState, ObjectChanges};
use crate::partition::{self, real_to_int, PartitionManager, PlayerMask, Sightings};
use crate::pathfind::Pathfinder;
use crate::player::{PlayerList, MAX_PLAYER_COUNT};
use crate::team::{TeamFactory, MAX_GENERIC_SCRIPTS};
use crate::terrain::{ground_height, ground_normal, normalize, Terrain};
use crate::update::{SleepyUpdates, UpdateRef};
use crate::upgrade::{
    controlling_player, give_upgrade, grant_upgrade, template_mask, update_upgrade_modules,
    UpgradeMask,
};
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_core::random::Random;
use oxide_hour_data::locomotor::LocomotorStore;
use oxide_hour_data::module::{GarrisonContainModuleData, ModuleData, MODULEINTERFACE_BODY};
use oxide_hour_data::player_template::PlayerTemplateStore;
use oxide_hour_data::science::SCIENCE_INVALID;
use oxide_hour_data::special_power::SpecialPowerStore;
use oxide_hour_data::thing::{GeometryInfo, ModuleNugget, ThingFactory, ThingTemplate};
use oxide_hour_data::upgrade::UpgradeCenter;
use oxide_hour_data::weapon::WeaponStore;
use oxide_hour_map::map_object::normalize_angle;
use oxide_hour_map::script::Script;
use std::collections::BTreeMap;
use std::io;
use std::rc::Rc;

/// `ObjectID`.
pub type ObjectId = u32;

/// `INVALID_ID`.
pub const INVALID_ID: ObjectId = 0;

/// `FormationID` (`reference/ea-GameType.h:55-59`).
pub type FormationId = u32;

/// `NO_FORMATION_ID`: the unit is not a member of any formation.
pub const NO_FORMATION_ID: FormationId = 0;

/// `BuildAssistant::ObjectSellInfo`: a structure waiting to finish selling.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SellInfo {
    pub id: ObjectId,
    /// `m_sellFrame`: the frame `sellObject` entered it.
    pub sell_frame: u32,
}

/// `CONSTRUCTION_COMPLETE`: an object's construction percent when built.
pub const CONSTRUCTION_COMPLETE: f32 = -1.0;

/// `OBJECT_STATUS_DESTROYED` and `OBJECT_STATUS_UNDER_CONSTRUCTION`.
pub const OBJECT_STATUS_DESTROYED: u128 = 1 << 1;
pub const OBJECT_STATUS_UNDER_CONSTRUCTION: u128 = 1 << 3;
/// `OBJECT_STATUS_RECONSTRUCTING`, cleared with the construction bit when a
/// rebuild completes.
pub const OBJECT_STATUS_RECONSTRUCTING: u128 = 1 << 21;

/// `LAYER_GROUND`, the `PathfindLayerEnum` every object starts on.
pub const LAYER_GROUND: u8 = 1;
/// `LAYER_WALL`, the last layer, which walls' tops use.
pub const LAYER_WALL: u8 = 15;
/// `DISABLED_COUNT`, the number of `DisabledType`s.
pub const DISABLED_COUNT: usize = 13;

/// `Object`, as far as its constructor and `initObject` are ported.
/// A debris drawable's model and animations, as `doStuffToObj` hands them
/// to `DebrisDrawInterface`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct DebrisArt {
    /// The model name picked from the nugget's names.
    pub model: Vec<u8>,
    /// `OkToChangeModelColor`: the model takes the object's indicator
    /// colour as its house colour.
    pub house_colored: bool,
    /// `m_shadowType`.
    pub shadow_type: u32,
    /// The anim set picked: initial, flying and final.
    pub anims: Option<[Vec<u8>; 3]>,
    /// The nugget's `FXFinal`.
    pub fx_final: Option<oxide_hour_core::name_key::NameKey>,
}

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
    /// `m_behaviors`: the helpers, then the template's behavior modules,
    /// in the order they are made.
    pub modules: Vec<Module>,
    /// `m_body`: the index in `modules` of the last body module.
    pub body: Option<usize>,
    /// Port-only, derived: where `modules` keeps its AI state, so a search
    /// over every object's AI need not walk all of each one's modules.
    pub ai_modules: AiModules,
    /// The private `EFFECTIVELY_DEAD` status.
    pub effectively_dead: bool,
    /// Port-only: the goal's `OpenContain::pruneDeadWanters` has dropped
    /// this dead object from its `m_objectEnterExitInfo`, so its enter or
    /// exit state no longer counts as wanting to enter or exit. Only an
    /// effectively dead object is pruned, and it never enters again.
    pub enter_exit_pruned: bool,
    /// Port-only, a Chinook's: the IDs of deleted objects whose enter or exit
    /// state wanted this container. `~AIUpdateInterface` halts the state
    /// machine, which skips the state's `onExit` and so its
    /// `WANTS_NEITHER`; `m_objectEnterExitInfo` keeps such an entry until
    /// the container's next `pruneDeadWanters` finds no object for it.
    pub stale_wanters: Vec<ObjectId>,
    /// The private `CAPTURED` status (`Object::isCaptured`): set when an
    /// infantry pilot takes a vehicle, and never cleared. It has no effect
    /// on skipping updates.
    pub captured: bool,
    /// `ObjectDefectionHelper::m_defectionDetectionEnd`: the absolute frame
    /// at which the private `UNDETECTED_DEFECTOR` status clears, or 0 when
    /// there is no timer. The helper's own sleepy schedule, not this field,
    /// drives the update; the field records when its timer ends.
    pub defection_detection_end: u32,
    /// `ObjectDefectionHelper`'s `m_defectionDetectionStart`,
    /// `m_defectionDetectionFlashPhase` and `m_doDefectorFX`: saved, and the
    /// phase's wraps play the defector tick.
    pub defection_detection_start: u32,
    pub defection_flash_phase: f32,
    pub defection_do_fx: bool,
    /// `m_name`, the name scripts know the object by.
    pub name: Vec<u8>,
    /// `m_scriptStatus`, `ObjectScriptStatusBit`s.
    pub script_status: u32,
    /// `m_containedBy`, an index in the list, and `m_containedByFrame`.
    /// Set it with [`ObjectList::set_contained_by`], which keeps
    /// [`ObjectList::rider_candidates`] in step.
    pub contained_by: Option<usize>,
    pub contained_by_frame: u32,
    /// The experience tracker's `m_experienceSink`: the object given the
    /// experience this one earns, if any.
    pub experience_sink: ObjectId,
    /// `m_producerID`.
    pub producer: ObjectId,
    /// What a `CreateDebris` nugget gave the object's `W3DDebrisDraw`
    /// (`setModelName`, `setAnimNames`): drawing only, never read by the
    /// logic.
    pub debris: Option<Box<DebrisArt>>,
    /// `m_builderID`.
    pub builder: ObjectId,
    /// `m_disabledTillFrame` and `m_disabledMask`, indexed by
    /// `DisabledType`.
    pub disabled_till_frame: [u32; DISABLED_COUNT],
    pub disabled_mask: u32,
    /// The experience tracker's level, an index into `VETERANCY_NAMES`,
    /// and its experience points.
    pub veterancy_level: usize,
    pub experience: i32,
    /// `m_experienceScalar`.
    pub experience_scalar: f32,
    /// `m_curWeaponSetFlags`, bits indexed by `WEAPON_SET_NAMES`, and
    /// `m_weaponBonusCondition`, by `WEAPON_BONUS_NAMES`.
    pub weapon_set_flags: u32,
    /// `m_weaponSet`.
    pub weapon_set: crate::weapon::WeaponSet,
    pub weapon_bonus_condition: u32,
    /// The drawable's `NIGHT` and `SNOW` model conditions: the art's
    /// [`crate::art::ArtLibrary::time_and_weather`] as it is made, then
    /// the map object's own.
    pub time_and_weather: u128,
    /// The drawable's model conditions the modules set and clear
    /// (`clearAndSetModelConditionState`), as far as they are kept: an
    /// open container's door and an animation-steered turn.
    pub module_conditions: u128,
    /// `m_lastWeaponCondition`: each slot's last `WeaponSetConditionType`
    /// that `adjustModelConditionForWeaponStatus` set, `WSF_INVALID` at
    /// first (see [`crate::ai::attack::WSF_INVALID`]).
    pub last_weapon_condition: [u8; 3],
    pub is_selectable: bool,
    pub is_receiving_difficulty_bonus: bool,
    /// `m_safeOcclusionFrame`.
    pub safe_occlusion_frame: u32,
    pub position: [f32; 3],
    /// `Thing::m_cachedAltitudeAboveTerrain` while `VALID_ALTITUDE_TERRAIN`
    /// is set: the height above the terrain as it was when last asked
    /// since the position was set. Flattened terrain does not drop it.
    pub altitude_cache: std::cell::Cell<Option<f32>>,
    /// `m_formationID`: the user formation the object belongs to, or
    /// [`NO_FORMATION_ID`].
    pub formation_id: FormationId,
    /// `m_formationOffset`: its offset from the formation's center.
    pub formation_offset: [f32; 2],
    /// The `OFF_MAP` private status: the last move left the object
    /// outside the map's extent.
    pub off_map: bool,
    /// `m_iPos`: the integer position (x and y) the trigger areas and
    /// the pathfinder last saw.
    pub i_pos: [i32; 2],
    /// `m_triggerInfo`, the areas it is in or has just entered or exited,
    /// at most `MAX_TRIGGER_AREA_INFOS`.
    pub trigger_info: Vec<TriggerAreaInfo>,
    /// `m_enteredOrExitedFrame`.
    pub entered_or_exited_frame: u32,
    pub orientation: f32,
    /// The transform's rotation (its rows' first three columns) once it
    /// is set whole; `None` while it is `setOrientation`'s, built from
    /// `orientation`.
    pub rotation: Option<[[f32; 3]; 3]>,
    /// `m_objectUpgradesCompleted`.
    pub upgrades_completed: UpgradeMask,
    /// `m_soleHealingBenefactorID` and
    /// `m_soleHealingBenefactorExpirationFrame`: the one object whose
    /// healing that does not stack it takes, until that frame.
    pub sole_healing_benefactor: ObjectId,
    pub sole_healing_benefactor_expiration_frame: u32,
    /// `m_commandSetStringOverride`.
    pub command_set_override: Vec<u8>,
    /// Where the object last looked, shrouded, and added its value and
    /// threat in the partition manager's cells.
    pub sightings: Sightings,
    /// `m_visionSpiedBy`: how many of each player's `SpyVisionUpdate`s are
    /// looking through this object's eyes.
    pub vision_spied_by: [i32; MAX_PLAYER_COUNT],
    /// `m_visionSpiedMask`: the players currently looking through this
    /// object's eyes, as `Object::look` ORs into its looking mask.
    pub vision_spied_mask: PlayerMask,
}

/// `Object::TriggerAreaInfo`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TriggerAreaInfo {
    pub entered: bool,
    pub exited: bool,
    pub is_inside: bool,
    /// An index into the map's polygon triggers.
    pub trigger: usize,
}

/// `MAX_TRIGGER_AREA_INFOS`.
const MAX_TRIGGER_AREA_INFOS: usize = 5;

/// A weapon template's `m_historicDamage`: the frame and place of each
/// blow, oldest first.
pub type HistoricDamage = std::collections::VecDeque<(u32, [f32; 3])>;

/// `GameLogic`'s object list: objects in creation order (the original
/// prepends each to its list, so it walks them newest first), found by
/// ID through its lookup table.
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectList {
    /// `m_nextObjID`.
    pub next_id: ObjectId,
    pub objects: crate::object_slots::ObjectSlots,
    lookup: crate::id_lookup::IdLookup,
    /// The objects in the order `registerObject` lists them: the
    /// original's list is this reversed, as each joins its front.
    pub registered: Vec<usize>,
    /// Port-only, derived: the slots below [`ObjectList::slots_known`] that
    /// `processDestroyList` has not emptied, in index order. A scan over
    /// every object that skips dead slots walks [`ObjectList::slots`]
    /// instead of the whole history of `objects`. Never saved.
    pub slots_in_use: Vec<usize>,
    /// How many of `objects` [`ObjectList::slots_in_use`] accounts for;
    /// the slots from here on are all taken as in use.
    pub slots_known: usize,
    /// The partition manager. A new game updates it, which puts the
    /// objects in its cells, only after the map's objects are made.
    pub partition: PartitionManager,
    /// The pathfinder's ground cells, made by [`pathfind::new_map`].
    pub pathfinder: Pathfinder,
    /// `TheScriptEngine`, if the game runs scripts.
    pub scripts: Option<Box<crate::script_engine::ScriptEngine>>,
    /// `GameLogic::m_hulkMaxLifetimeOverride`, frames; -1 for none.
    pub hulk_max_lifetime_override: i32,
    /// `GameLogic::m_rankLevelLimit`.
    pub rank_level_limit: i32,
    /// `GameLogic::m_superweaponRestriction` (`GameLogic.h:354`): the
    /// `UnsignedShort` limit `ThingTemplate::getMaxSimultaneousOfType`
    /// returns for templates flagged
    /// `maxSimultaneousDeterminedBySuperweaponRestriction`
    /// (`reference/ea-ThingTemplate.cpp:1466-1472`). Set from the game info
    /// at a new game; zero outside a multiplayer game.
    pub superweapon_restriction: u16,
    /// `TheMultiplayerSettings->getMaxBeaconsPerPlayer()`: the beacon cap
    /// `MSG_PLACE_BEACON` enforces
    /// (`reference/ea-GameLogicDispatch.cpp:1606-1698`). Stock is three.
    pub max_beacons_per_player: i32,
    /// `GameLogic::m_thingTemplateBuildableOverrides`, by template.
    pub buildable_overrides: std::collections::HashMap<usize, u8>,
    /// `TheCaveSystem`'s `m_tunnelTrackerVector`.
    pub cave_trackers: Vec<Option<crate::player::TunnelTracker>>,
    /// `GameLogic::m_controlBarOverrides`, by command set and slot.
    pub control_bar_overrides: std::collections::HashMap<(Vec<u8>, usize), Option<usize>>,
    /// Port-only, never saved: the object whose `Object::Object` is
    /// joining its team, before any behavior module is made. Retail's
    /// constructor calls `setTeam` first (`ea-Object.cpp:321`), so the
    /// brownout its power brings disables the object while
    /// `m_behaviors` is still empty: nothing is paused and no module sees
    /// the edge. [`new_object`] does that power change after making the
    /// port's modules and names the object here meanwhile.
    pub modules_unmade: Option<usize>,
    /// `ScriptEngine::m_frameObjectCountChanged`.
    pub frame_object_count_changed: u32,
    /// `m_frameObjectsChangedTriggerAreas`.
    pub frame_objects_changed_trigger_areas: u32,
    /// The teams with `m_enteredOrExited` set, by index.
    pub teams_entered_or_exited: std::collections::BTreeSet<usize>,
    /// `Team::m_shouldAttemptGenericScript` by team index, each slot first
    /// true as `Team::Team` sets it. Empty until a team first runs its
    /// generic scripts; a slot set false is never attempted again.
    pub team_generic_script_attempted: BTreeMap<usize, [bool; MAX_GENERIC_SCRIPTS]>,
    /// `TeamPrototype::m_genericScriptsToRun` by prototype index: every
    /// hook resolved together the first time one of the prototype's teams
    /// attempts a hook, as `TeamPrototype::getGenericScript` does. An empty
    /// or missing name is `None`.
    pub team_generic_scripts: BTreeMap<usize, [Option<Rc<Script>>; MAX_GENERIC_SCRIPTS]>,
    /// `WeaponStore::m_weaponDDI`, oldest first.
    pub delayed_damage: Vec<crate::weapon::DelayedDamage>,
    /// Each weapon template's `m_historicDamage`, by the template's name,
    /// oldest first: the frame and place of each blow.
    pub historic_damage: Vec<(NameKey, HistoricDamage)>,
    /// The terrain logic's bridges, in the order they were added: the
    /// original's list is this reversed, as each joins its front.
    pub bridges: Vec<crate::terrain::Bridge>,
    /// `TerrainLogic`'s `m_bridgeDamageStatesChanged`.
    pub bridge_damage_states_changed: bool,
    /// The sleepy update heap of the listed objects' update modules.
    pub sleepy_updates: SleepyUpdates,
    /// Every object each container ever held, for finding its riders
    /// without walking the whole list.
    pub rider_candidates: RiderIndex,
    /// `AutoDepositUpdate::getUpgradedSupplyBoost`'s function `static`
    /// once looked up (the mask of the upgrade it found, if any). The
    /// original's lasts for the process, not a game.
    pub auto_deposit_boost_upgrade: Option<Option<crate::upgrade::UpgradeMask>>,
    /// `evaluateMoraleBonus`'s function `static`s: the nationalism and
    /// fanaticism upgrades' masks, once looked up.
    pub morale_upgrades: Option<[Option<crate::upgrade::UpgradeMask>; 2]>,
    /// `MoneyCrateCollide::getUpgradedSupplyBoost`'s function `static`,
    /// the same way.
    pub money_crate_boost_upgrade: Option<Option<crate::upgrade::UpgradeMask>>,
    /// `m_objectsToDestroy`.
    pub objects_to_destroy: Vec<usize>,
    /// The effects the last frame asked of the client (not game state).
    pub fx_events: crate::fx_events::FxEvents,
    /// `BuildAssistant::m_sellList`, newest first: a structure enters the
    /// front and leaves when sold or gone.
    pub sell_list: Vec<SellInfo>,
    /// `GlobalData::m_sellPercentage`, copied here because the sell
    /// assistant updates from the object list rather than from the global
    /// data the original reads. A fresh list has the stock 1.0; a caller
    /// loading global data sets it from `GameData::global_data` (retail's
    /// GameData.ini makes it 50%).
    pub sell_percentage: f32,
    /// `GlobalData::m_groupMoveClickToGatherFactor`, copied here for the
    /// same reason: `AIGroup::groupMoveToPosition` reads it, and the
    /// object list is what its ported callers have. The stock default is
    /// 1.0; a caller loading global data sets it from
    /// `GameData::global_data`.
    pub group_move_click_to_gather_factor: f32,
    /// `TheAI`'s `m_groupList` and `m_nextGroupID`: the persistent
    /// `AIGroup`s whose members, sizes, speeds and ids the logic CRC
    /// hashes. A fresh list is `AI::reset`'s empty registry.
    pub ai_groups: AiGroups,
    /// Every player's `m_currentSelection` and `m_squads[NUM_HOTKEY_SQUADS]`
    /// (`reference/.../Common/RTS/Player.h:823-824`). A fresh list is
    /// `Player::init`'s empty squads.
    pub selections: Selections,
    /// `State::friend_checkForTransitions`'s function-static
    /// `checkfortransitionsnum`: how many transition checks are in
    /// progress, across every state machine. A check entered at 20 fails,
    /// so a machine set from inside another's transition has fewer checks
    /// left (`reference/checkouts/ea/.../Common/StateMachine.cpp:116-125`).
    pub transition_depth: u32,
    /// Port-only, transient: the shock wave of the weapon damage being
    /// dealt, which retail carries in the `DamageInfo` a hive hands on to
    /// its slave (`HiveStructureBody::attemptDamage` calls the slave's
    /// `Object::attemptDamage`, which applies it). Set by the weapon's
    /// damage loop for one `attemptDamage` and taken by the first body it
    /// reaches; never saved and `None` between calls.
    pub pending_shockwave: Option<crate::physics::Shockwave>,
    /// Port-only, derived: which templates count as each script type
    /// list's ([`crate::script_conditions::TypeMatches`]). Never saved.
    pub script_type_matches: crate::script_conditions::TypeMatches,
    /// Not in retail: the port's secret unit's game state
    /// ([`crate::kaiju`]); its default in every game without a summon.
    pub kaiju: crate::kaiju::KaijuState,
}

impl Default for ObjectList {
    /// The list `GameLogic::reset` leaves: IDs start at 1.
    fn default() -> Self {
        Self {
            next_id: 1,
            objects: crate::object_slots::ObjectSlots::default(),
            lookup: crate::id_lookup::IdLookup::default(),
            registered: Vec::new(),
            slots_in_use: Vec::new(),
            slots_known: 0,
            partition: PartitionManager::default(),
            pathfinder: Pathfinder::default(),
            scripts: None,
            hulk_max_lifetime_override: -1,
            rank_level_limit: 1000,
            superweapon_restriction: 0,
            max_beacons_per_player: 3,
            buildable_overrides: std::collections::HashMap::new(),
            cave_trackers: Vec::new(),
            control_bar_overrides: std::collections::HashMap::new(),
            modules_unmade: None,
            frame_object_count_changed: 0,
            frame_objects_changed_trigger_areas: 0,
            teams_entered_or_exited: std::collections::BTreeSet::new(),
            team_generic_script_attempted: BTreeMap::new(),
            team_generic_scripts: BTreeMap::new(),
            delayed_damage: Vec::new(),
            historic_damage: Vec::new(),
            bridges: Vec::new(),
            bridge_damage_states_changed: false,
            sleepy_updates: SleepyUpdates::default(),
            rider_candidates: RiderIndex::default(),
            auto_deposit_boost_upgrade: None,
            morale_upgrades: None,
            money_crate_boost_upgrade: None,
            objects_to_destroy: Vec::new(),
            fx_events: crate::fx_events::FxEvents::default(),
            sell_list: Vec::new(),
            sell_percentage: 1.0,
            group_move_click_to_gather_factor: 1.0,
            ai_groups: AiGroups::new(),
            selections: Selections::new(),
            transition_depth: 0,
            pending_shockwave: None,
            script_type_matches: Default::default(),
            kaiju: Default::default(),
        }
    }
}

/// For each container index, the ascending indices of every object whose
/// [`Object::contained_by`] has been set to it: a superset of its riders
/// now, so a walk over these that checks `contained_by` visits exactly the
/// riders a walk over the whole list would, in the same order. Derived
/// data, so two lists compare equal whatever it holds.
#[derive(Debug, Clone, Default)]
pub struct RiderIndex(Vec<Vec<usize>>);

impl PartialEq for RiderIndex {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl RiderIndex {
    fn note(&mut self, container: usize, rider: usize) {
        if self.0.len() <= container {
            self.0.resize_with(container + 1, Vec::new);
        }
        let riders = &mut self.0[container];
        if let Err(at) = riders.binary_search(&rider) {
            riders.insert(at, rider);
        }
    }

    /// Every object ever held by `container`, ascending.
    pub fn candidates(&self, container: usize) -> &[usize] {
        self.0.get(container).map_or(&[], Vec::as_slice)
    }
}

impl ObjectList {
    /// The id-to-slot index, for the snapshot's fresh-load path.
    pub(crate) fn lookup_mut(&mut self) -> &mut crate::id_lookup::IdLookup {
        &mut self.lookup
    }

    /// Sets `rider`'s [`Object::contained_by`], noting it for
    /// [`RiderIndex::candidates`].
    pub fn set_contained_by(&mut self, rider: usize, container: Option<usize>) {
        if let Some(container) = container {
            self.rider_candidates.note(container, rider);
        }
        self.objects[rider].contained_by = container;
    }

    /// The objects whose [`Object::contained_by`] is `container`, ascending:
    /// what a walk over the whole list finds, without walking a long
    /// game's many deleted slots.
    pub fn riders_of(&self, container: usize) -> Vec<usize> {
        self.rider_candidates
            .candidates(container)
            .iter()
            .copied()
            .filter(|&r| self.objects[r].contained_by == Some(container))
            .collect()
    }

    /// `allocateObjectID`: wraps as an unsigned int.
    pub fn allocate_object_id(&mut self) -> ObjectId {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1);
        id
    }

    /// `findObjectByID`, as an index into `objects`.
    pub fn find(&self, id: ObjectId) -> Option<usize> {
        self.lookup.get(id)
    }

    /// Whether the object has not been removed, its slot staying behind
    /// ([`crate::destroy::process_destroy_list`]).
    /// Every slot that may hold an object, in index order: all but those
    /// `processDestroyList` emptied. A test of [`ObjectList::is_live`] or
    /// of partition registration fails for each slot left out, so a scan
    /// over this instead of `0..objects.len()` visits the same objects.
    pub fn slots(&self) -> impl Iterator<Item = usize> + '_ {
        let len = self.objects.len();
        let known = self.slots_known.min(len);
        self.slots_in_use
            .iter()
            .copied()
            .take_while(move |&slot| slot < known)
            .chain(known..len)
    }

    /// [`ObjectList::slots`], collected: for a walk that changes the list.
    pub fn slot_list(&self) -> Vec<usize> {
        self.slots().collect()
    }

    /// Account for the slots pushed since the last call.
    fn note_new_slots(&mut self) {
        let len = self.objects.len();
        if self.slots_known < len {
            self.slots_in_use.extend(self.slots_known..len);
            self.slots_known = len;
        }
    }

    /// Drop an emptied slot from [`ObjectList::slots_in_use`].
    pub(crate) fn note_slot_emptied(&mut self, object: usize) {
        if let Ok(at) = self.slots_in_use.binary_search(&object) {
            self.slots_in_use.remove(at);
        }
    }

    /// The slots a load filled: every other one stays empty.
    pub(crate) fn set_slots_in_use(&mut self, mut slots: Vec<usize>) {
        slots.sort_unstable();
        slots.dedup();
        self.slots_in_use = slots;
        self.slots_known = self.objects.len();
    }

    /// Take every slot as in use again, as a load that fills them does.
    pub(crate) fn reset_slots(&mut self) {
        self.slots_in_use.clear();
        self.slots_known = 0;
        self.note_new_slots();
    }

    pub fn is_live(&self, object: usize) -> bool {
        self.objects[object].id != INVALID_ID
    }

    /// `removeObjectFromLookupTable`.
    pub(crate) fn remove_from_lookup(&mut self, object: usize) {
        self.lookup.remove(self.objects[object].id);
    }

    /// The objects in the order the original's list holds them: `registered`
    /// is the reversed `m_objList`, since each object joins the front when
    /// it registers. A payload made from its container's `onObjectCreated`
    /// registers before the container, so walking the object vector instead
    /// would put the payload first.
    pub fn iter_list(&self) -> impl Iterator<Item = &Object> {
        self.registered
            .iter()
            .rev()
            .map(|&index| &self.objects[index])
            .filter(|o| o.id != INVALID_ID)
    }

    /// `TheAI->createGroup()` followed by `team->getTeamAsAIGroup(group)`:
    /// a new group whose members are the team's list order, each moved out
    /// of its previous group as `AIGroup::add`'s `enterGroup` does
    /// (`reference/ea-AI.cpp:447-459`, `reference/ea-Team.cpp:1433-1445`).
    pub fn create_team_ai_group(&mut self, ctx: &NewObjectContext<'_>, team: usize) -> u32 {
        let members = crate::ai::group::team_group(self, ctx, team);
        let group = self.ai_groups.create_group();
        for member in members {
            let id = self.objects[member].id;
            self.ai_groups.add_member(group, id);
        }
        group
    }

    /// `getGroup()->recomputeGroupSpeed()` for an object whose current
    /// locomotor changed: its group's stored speed goes stale
    /// (`reference/ea-AIUpdate.cpp:882-887`).
    pub(crate) fn recompute_group_speed_of(&mut self, object: usize) {
        if let Some(group) = self.ai_groups.group_of_object(self.objects[object].id) {
            self.ai_groups.mark_dirty(group);
        }
    }

    /// `Object::m_group`'s id for an object index, if it is in a group.
    pub fn ai_group_of_object(&self, object: usize) -> Option<u32> {
        self.ai_groups.group_of_object(self.objects[object].id)
    }

    /// A registry group's live member indexes in `m_memberList` order.
    pub fn ai_group_members(&self, group: u32) -> Vec<usize> {
        let Some(group) = self.ai_groups.group(group) else {
            return Vec::new();
        };
        group
            .members()
            .iter()
            .filter_map(|&id| self.find(id))
            .collect()
    }

    /// `AIGroup::getSpeed`: recompute the stored speed when `m_dirty` and
    /// clear the dirty bit (`AIGroup.cpp:140-150,404-458`).
    pub fn recompute_ai_group_speed(
        &mut self,
        ctx: &NewObjectContext<'_>,
        group: u32,
    ) -> Option<f32> {
        let members = self.ai_group_members(group);
        let speed = crate::ai::group::group_speed(self, ctx, &members);
        let group = self.ai_groups.group_mut(group)?;
        group.set_speed(speed);
        Some(speed)
    }

    /// `Object::~Object`'s `if (m_group) m_group->remove(this);`
    /// (`reference/ea-Object.cpp:650-651`), which destroys the group when it
    /// loses its last member.
    pub fn leave_ai_group(&mut self, object: usize) {
        let id = self.objects[object].id;
        self.ai_groups.leave_group(id);
    }
}

/// What making an object reads and changes besides the object list.
pub struct NewObjectContext<'a> {
    pub things: &'a ThingFactory,
    pub locomotors: &'a LocomotorStore,
    pub players: &'a mut PlayerList,
    pub teams: &'a mut TeamFactory,
    pub name_keys: &'a mut NameKeyGenerator,
    /// The logic random stream.
    pub random: &'a mut Random,
    /// `AIData`'s `EnableRepulsors`.
    pub enable_repulsors: bool,
    /// `GameLogic::getFrame`.
    pub frame: u32,
    /// `GlobalData::m_baseRegenHealthPercentPerSecond`.
    pub base_regen_health_percent_per_second: f32,
    /// `AIData`'s `ForceIdleMSEC`, in frames.
    pub force_idle_frames: u32,
    /// `GlobalData::m_baseValuePerSupplyBox`.
    pub base_value_per_supply_box: i32,
    /// `GlobalData`'s `m_maxTunnelCapacity`.
    pub max_tunnel_capacity: i32,
    /// `TheUpgradeCenter`.
    pub upgrades: &'a UpgradeCenter,
    /// The control bar's command buttons and sets.
    pub commands: &'a oxide_hour_data::command::CommandButtons,
    /// `TheAI`'s `AIData`.
    pub ai_data: &'a oxide_hour_data::ai_data::AiData,
    /// `TheWeaponStore`.
    pub weapons: &'a WeaponStore,
    /// `TheObjectCreationListStore`.
    pub ocls: &'a oxide_hour_data::ocl::ObjectCreationListStore,
    /// `TheFXListStore`.
    pub fx_lists: &'a oxide_hour_data::fx_list::FxListStore,
    /// `TheCrateSystem`.
    pub crates: &'a oxide_hour_data::crate_data::CrateSystem,
    /// `TheRankInfoStore`.
    pub ranks: &'a oxide_hour_data::rank::RankStore,
    /// `TheSpecialPowerStore`.
    pub special_powers: &'a SpecialPowerStore,
    /// `TheScienceStore`.
    pub sciences: &'a oxide_hour_data::science::ScienceStore,
    /// `TheArmorStore`.
    pub armors: &'a oxide_hour_data::armor::ArmorStore,
    pub player_templates: &'a PlayerTemplateStore,
    pub body: BodyGlobals,
    pub minefield: MinefieldGlobals,
    /// The map's terrain, if loaded.
    pub terrain: Option<&'a Terrain<'a>>,
    /// The art the asset manager loads, for its pristine bones; none is
    /// as if every model were missing.
    pub art: Option<&'a std::cell::RefCell<crate::art::ArtLibrary>>,
}

/// `ThingTemplate::findWeaponTemplateSet`, the sparse match finder's best
/// set for the flags: the most of their bits, then the fewest other bits
/// (the first of equals). Returns its index.
pub(crate) fn find_weapon_template_set(template: &ThingTemplate, flags: u32) -> Option<usize> {
    let flags = u128::from(flags);
    let mut result = None;
    let (mut best_match, mut best_extraneous) = (0, 999);
    for (i, set) in template.weapon_sets.iter().enumerate() {
        let matched = (flags & set.conditions).count_ones();
        let extraneous = (!flags & set.conditions).count_ones();
        if matched > best_match || (matched >= best_match && extraneous < best_extraneous) {
            result = Some(i);
            best_match = matched;
            best_extraneous = extraneous;
        }
    }
    result
}

fn can_possibly_have_any_weapon(template: &ThingTemplate) -> bool {
    let sets = &template.weapon_sets;
    sets.iter()
        .any(|set| set.weapons.iter().any(Option::is_some))
}

/// `Object::setVisionSpied`: change the spying reference count for one
/// player and, when the count crosses 0, rebuild `m_visionSpiedMask` and
/// re-run the object's partition look. Only a crossing refreshes, as the
/// original's `needRefresh` edge test does.
pub(crate) fn set_vision_spied(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    setting: bool,
    by_whom: usize,
) {
    let need_refresh = {
        let o = &mut list.objects[object];
        let count = &mut o.vision_spied_by[by_whom];
        if setting {
            *count = count.wrapping_add(1);
            *count == 1
        } else {
            *count = count.wrapping_sub(1);
            *count == 0
        }
    };
    if need_refresh {
        let o = &mut list.objects[object];
        let mut mask = 0;
        for (player, &count) in o.vision_spied_by.iter().enumerate() {
            if count > 0 {
                mask |= 1 << player;
            }
        }
        o.vision_spied_mask = mask;
        crate::partition::handle_partition_cell_maintenance(list, ctx, object);
    }
}

/// The construction completion `DozerAIUpdate` and
/// `Player::onStructureConstructionComplete` perform: clearing
/// `OBJECT_STATUS_UNDER_CONSTRUCTION` through `Object::setStatus` destroys
/// every friendly mine under the new structure's footprint (and kills enemy
/// mines), then `OBJECT_STATUS_RECONSTRUCTING` is cleared and the
/// construction percent becomes complete (`ea-DozerAIUpdate.cpp` 564-565,
/// `ea-Object.cpp` 1070-1090).
pub fn finish_structure_construction(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
) -> io::Result<()> {
    crate::properties::clear_object_status(list, ctx, object, OBJECT_STATUS_UNDER_CONSTRUCTION)?;
    crate::properties::clear_object_status(list, ctx, object, OBJECT_STATUS_RECONSTRUCTING)?;
    // `clearModelConditionFlags(AWAITING_CONSTRUCTION,
    // PARTIALLY_CONSTRUCTED, ACTIVELY_BEING_CONSTRUCTED)` (ea-DozerAIUpdate.cpp:571-572).
    use crate::art::condition_bit;
    list.objects[object].module_conditions &= !(condition_bit("AWAITING_CONSTRUCTION")
        | condition_bit("PARTIALLY_CONSTRUCTED")
        | condition_bit("ACTIVELY_BEING_CONSTRUCTED"));
    list.objects[object].construction_percent = CONSTRUCTION_COMPLETE;
    Ok(())
}

/// What [`build_object`] made.
pub(crate) struct BuiltObject {
    pub object: Object,
    /// How many helpers come before the behavior modules.
    pub helpers: usize,
    /// A module constructor's `createAWallFromMyFootprint`.
    pub pathfind_wall: bool,
    /// The surfaces valid at the origin, where the object still is.
    pub origin_surfaces: Option<u32>,
}

/// The `Object` constructor's own part of [`new_object`]: the helpers and
/// the behavior modules made in order, drawing from the logic random
/// stream and allocating the name keys the original allocates, and the
/// object's own values as the constructor leaves them. The object is not
/// listed anywhere yet. A snapshot's load makes each saved object this
/// way, with `scratch_player` so that the module constructors leave the
/// loaded player alone, then loads the saved state over it.
pub(crate) fn build_object(
    list: &ObjectList,
    ctx: &mut NewObjectContext<'_>,
    template: usize,
    id: ObjectId,
    team: usize,
    status: u128,
    scratch_player: bool,
) -> io::Result<BuiltObject> {
    let things = ctx.things;
    let thing = &things.templates[template];
    let vision_range = thing.vision_range;
    let mut shroud_clearing_range = thing.shroud_clearing_range;
    if shroud_clearing_range == -1.0 {
        shroud_clearing_range = vision_range;
    }
    let prototype = &ctx.teams.prototypes[ctx.teams.teams[team].prototype];
    let owner = prototype.owner;
    let original_team_name = prototype.name.clone();

    let modules = &thing.behavior_modules;
    let mut helpers = vec![Helper::SpecialModelCondition];
    if !modules.iter().any(|m| m.name == b"InactiveBody") {
        helpers.extend([Helper::StatusDamage, Helper::SubdualDamage]);
    }
    if ctx.enable_repulsors && kind_of!(thing, "CAN_BE_REPULSED") {
        helpers.push(Helper::Repulsor);
    }
    if !kind_of!(thing, "SHRUBBERY") {
        helpers.push(Helper::Defection);
    }
    if can_possibly_have_any_weapon(thing) {
        helpers.extend([
            Helper::WeaponStatus,
            Helper::FiringTracker,
            Helper::TempWeaponBonus,
        ]);
    }
    // Each helper's tag is a static name key, made on first use, as is
    // `PhysicsBehavior` after the first behavior module.
    let now = ctx.frame;
    let mut made = Vec::with_capacity(helpers.len() + modules.len());
    for &helper in &helpers {
        ctx.name_keys.name_to_key(helper.tag());
        made.push(Module::helper(helper, now));
    }
    // The object is still at the origin.
    let origin_surfaces = list.pathfinder.valid_surfaces_at(LAYER_GROUND, 0.0, 0.0);
    let mut changes = ObjectChanges {
        hulk_lifetime: (list.hulk_max_lifetime_override != -1
            && kind_of!(&things.templates[template], "HULK"))
        .then_some(list.hulk_max_lifetime_override as u32),
        ..ObjectChanges::default()
    };
    {
        let mut scratch;
        let player = if scratch_player {
            scratch = ctx.players.players[owner].clone();
            &mut scratch
        } else {
            &mut ctx.players.players[owner]
        };
        let mut refs = BehaviorRefs {
            locomotors: ctx.locomotors,
            geometry: &thing.geometry,
            now,
            base_regen_health_percent_per_second: ctx.base_regen_health_percent_per_second,
            thing,
            body: ctx.body,
            origin_surfaces,
            special_powers: ctx.special_powers,
            status,
            weapons: ctx.weapons,
            // The constructor has the object's controlling player; once
            // its modules are made, `onObjectCreated` may change them.
            player: Some(player),
        };
        for (i, nugget) in modules.iter().enumerate() {
            let data = &things.module_data[nugget.data].data;
            made.push(Module::behavior(
                i,
                nugget,
                data,
                &mut refs,
                ctx.random,
                &mut changes,
            )?);
            if i == 0 {
                ctx.name_keys.name_to_key(b"PhysicsBehavior");
            }
        }
    }
    // The object's body is the last one made.
    let body = modules
        .iter()
        .rposition(|m| m.interfaces & MODULEINTERFACE_BODY != 0)
        .map(|i| helpers.len() + i);
    let mut geometry = thing.geometry;
    if let Some(z) = changes.max_height_above_position {
        set_max_height_above_position(&mut geometry, z);
    }

    let object = Object {
        id,
        template,
        team,
        original_team_name,
        status: status | changes.status,
        layer: LAYER_GROUND,
        construction_percent: CONSTRUCTION_COMPLETE,
        geometry,
        vision_range,
        shroud_clearing_range,
        shroud_range: 0.0,
        ai_modules: AiModules::of(&made),
        modules: made,
        body,
        effectively_dead: changes.effectively_dead,
        enter_exit_pruned: false,
        stale_wanters: Vec::new(),
        captured: false,
        defection_detection_end: 0,
        defection_detection_start: 0,
        defection_flash_phase: 0.0,
        defection_do_fx: false,
        name: Vec::new(),
        script_status: 0,
        contained_by: None,
        contained_by_frame: 0,
        experience_sink: INVALID_ID,
        producer: INVALID_ID,
        debris: None,
        builder: INVALID_ID,
        disabled_till_frame: [0; DISABLED_COUNT],
        disabled_mask: 0,
        veterancy_level: 0,
        experience: 0,
        experience_scalar: 1.0,
        weapon_set_flags: changes.weapon_set_flags,
        weapon_set: crate::weapon::WeaponSet::default(),
        weapon_bonus_condition: 0,
        time_and_weather: ctx.art.map_or(0, |art| art.borrow().time_and_weather),
        module_conditions: 0,
        last_weapon_condition: [crate::ai::attack::WSF_INVALID; 3],
        is_selectable: kind_of!(thing, "SELECTABLE"),
        // The constructor's FALSE; `initObject` turns it on through
        // `setReceivingDifficultyBonus` (see `new_object`).
        is_receiving_difficulty_bonus: false,
        safe_occlusion_frame: ctx.frame.wrapping_add(thing.occlusion_delay),
        position: [0.0; 3],
        altitude_cache: std::cell::Cell::new(None),
        formation_id: NO_FORMATION_ID,
        formation_offset: [0.0; 2],
        off_map: false,
        i_pos: [0, 0],
        trigger_info: Vec::new(),
        entered_or_exited_frame: 0,
        // `Thing::Thing` makes the transform the identity: until something
        // orients it, m01 is +0, not the -0 `setOrientation(0)` builds.
        rotation: changes.orientation.is_none().then_some([
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ]),
        orientation: match changes.orientation {
            Some(angle) => normalize_angle(angle)?,
            None => 0.0,
        },
        upgrades_completed: 0,
        sole_healing_benefactor: INVALID_ID,
        sole_healing_benefactor_expiration_frame: 0,
        command_set_override: Vec::new(),
        sightings: Sightings::default(),
        vision_spied_by: [0; MAX_PLAYER_COUNT],
        vision_spied_mask: 0,
    };
    Ok(BuiltObject {
        object,
        helpers: helpers.len(),
        pathfind_wall: changes.pathfind_wall,
        origin_surfaces,
    })
}

/// `WEAPONBONUSCONDITION_SOLO_<HUMAN|AI>_<EASY|NORMAL|HARD>`
/// (`reference/ea-Weapon.h:197-202`), by player type then difficulty.
const WEAPONBONUSCONDITION_SOLO: [[u32; 3]; 2] =
    [[1 << 16, 1 << 17, 1 << 18], [1 << 19, 1 << 20, 1 << 21]];

/// `Object::setReceivingDifficultyBonus`
/// (`reference/ea-Object.cpp:2055-2063`): on a change, the controlling
/// player applies or removes its difficulty bonuses.
pub(crate) fn set_receiving_difficulty_bonus(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    object: usize,
    receive: bool,
) -> io::Result<()> {
    if list.objects[object].is_receiving_difficulty_bonus == receive {
        return Ok(());
    }
    list.objects[object].is_receiving_difficulty_bonus = receive;
    let player = controlling_player(list, ctx, object);
    apply_difficulty_bonuses_for_object(list, ctx, player, object, receive)
}

/// `Player::friend_applyDifficultyBonusesForObject`
/// (`reference/ea-Player.cpp:3370-3402`): only in a single player game,
/// the max health is scaled by `m_soloPlayerHealthBonusForDifficulty`
/// (preserving the health ratio; nothing when the factor is 1) and the
/// player's `SOLO_<type>_<difficulty>` weapon bonus is set or cleared.
/// `getPlayerDifficulty` is the AI's own difficulty, or the script
/// engine's global difficulty for a player without an AI.
fn apply_difficulty_bonuses_for_object(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    player: usize,
    object: usize,
    apply: bool,
) -> io::Result<()> {
    if ctx.players.game_mode != crate::player::GameMode::SinglePlayer {
        return Ok(());
    }
    let p = &ctx.players.players[player];
    let player_type = match p.player_type {
        crate::player::PlayerType::Human => 0,
        crate::player::PlayerType::Computer => 1,
    };
    let difficulty = match &p.ai {
        Some(ai) => ai.difficulty,
        None => list.scripts.as_ref().map_or(1, |e| e.global_difficulty),
    };
    let difficulty = usize::try_from(difficulty)
        .ok()
        .filter(|&d| d < 3)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a difficulty out of range"))?;
    let health_factor = ctx.body.solo_player_health_bonus_for_difficulty[player_type][difficulty];
    if health_factor != 1.0 {
        let max = body::max_health(&list.objects[object]);
        let max = if apply {
            max * health_factor
        } else {
            max / health_factor
        };
        let thing = &ctx.things.templates[list.objects[object].template];
        let rubble = body::set_max_health(
            &mut list.objects[object],
            thing,
            &ctx.body,
            max,
            body::MaxHealthChange::PreserveRatio,
        );
        body::reclassify_rubble(list, ctx, object, rubble)?;
    }
    crate::weapon::set_weapon_bonus_condition(
        list,
        ctx,
        object,
        WEAPONBONUSCONDITION_SOLO[player_type][difficulty],
        apply,
    )
}

/// `ThingFactory::newObject` with the `Object` constructor and
/// `initObject`: returns the new object's index in `objects`.
///
/// A template with build variations is replaced by one picked with the
/// logic random stream (kept when the pick names no template). Without
/// a team, or with one whose player is an observer or dead, the object
/// joins the neutral player's default team, at the front of its members.
/// The helpers and the ported behavior modules are made as the original
/// makes them, drawing from the logic random stream in order, and
/// `registerObject` schedules every update module. The name keys the
/// original allocates on the way are allocated in the same order, and
/// the AI module's `onObjectCreated` enters its idle state. The object
/// joins the partition manager after the create modules, and `initObject`
/// finally loads the weapon set its flags select, after the upgrade
/// modules. Not ported yet: the other modules' constructors,
/// `onObjectCreated` and `onCreate`, template overrides, power, the
/// drawable (and the ghost object an immobile one gets), battle plans and
/// single player difficulty bonuses.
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
    let owner = ctx.teams.prototypes[ctx.teams.teams[team].prototype].owner;
    // becomingTeamMember: joining a team of a player other than the
    // neutral one looks for an AutoDepositUpdate, which finds none, as
    // the modules are not made yet.
    if owner != 0 {
        ctx.name_keys.name_to_key(b"AutoDepositUpdate");
    }

    let modules = &thing.behavior_modules;
    let built = build_object(list, ctx, template, id, team, status, false)?;
    let helpers_made = built.helpers;
    let origin_surfaces = built.origin_surfaces;

    // Notify script conditions to update conditions that consider unit
    // counts; projectiles and inert things are of no general interest.
    if !kind_of!(thing, "PROJECTILE") && !kind_of!(thing, "INERT") {
        list.frame_object_count_changed = ctx.frame;
        list.frame_objects_changed_trigger_areas = ctx.frame;
    }
    list.objects.push(built.object);
    list.note_new_slots();
    // A module constructor's `createAWallFromMyFootprint`, before the map
    // position is assigned: the object is still at the origin.
    if built.pathfind_wall {
        crate::pathfind::wall_from_footprint(list, ctx, index, true);
    }
    // The constructor gives the AI module its team's initial attitude and
    // attack priority.
    let attack_info = crate::script_engine::team_attack_info(list, ctx, team);
    let attitude = ctx.teams.prototypes[ctx.teams.teams[team].prototype]
        .template
        .initial_team_attitude;
    if let Some(ModuleState::Ai(ai)) = list.objects[index]
        .modules
        .iter_mut()
        .rev()
        .map(|m| &mut m.state)
        .find(|s| matches!(s, ModuleState::Ai(_)))
    {
        ai.attitude = attitude;
        if attack_info.is_some() {
            ai.attack_info = attack_info;
        }
    }

    // The experience tracker starts at the level the player produces the
    // template at.
    let key = ctx.name_keys.name_to_key(&thing.name);
    let levels = &ctx.players.players[owner].production_veterancy_levels;
    let level = levels.get(&key).copied().unwrap_or(0);
    set_veterancy_level(list, index, level, ctx)?;

    on_object_created(
        list,
        ctx,
        index,
        helpers_made,
        origin_surfaces,
        status,
        false,
    )?;
    register_object(list, index, modules, ctx.frame);

    // ThingFactory::newObject: each create module's onCreate, then
    // initObject, which runs the upgrade modules.
    for nugget in modules {
        // SupplyWarehouseCreate::onCreate: warehouses are never built.
        if nugget.name == b"SupplyWarehouseCreate" {
            let id = list.objects[index].id;
            for player in &mut ctx.players.players {
                player.supply_warehouses.push(id);
            }
        }
        match &things.module_data[nugget.data].data {
            ModuleData::GrantUpgradeCreate(d) => {
                let building = list.objects[index].status & OBJECT_STATUS_UNDER_CONSTRUCTION;
                if d.exempt_status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0 && building == 0 {
                    grant_upgrade(list, index, &d.upgrade_name, ctx)?;
                }
            }
            // A trainable object of a player with the science (if any)
            // starts at least at the level.
            ModuleData::VeterancyGainCreate(d) => {
                let player = &ctx.players.players[owner];
                let science = d.science_required;
                if (science == SCIENCE_INVALID || player.has_science(science)) && thing.is_trainable
                {
                    set_min_veterancy_level(list, index, d.starting_level, ctx)?;
                }
            }
            _ => {}
        }
    }
    // becomingTeamMember: note we ignore things under construction. The
    // constructor joins the team before it makes any module, so a
    // brownout this power brings neither pauses the object's special
    // powers nor reaches its modules' onDisabledEdge.
    if list.objects[index].status & OBJECT_STATUS_UNDER_CONSTRUCTION == 0 {
        list.modules_unmade = Some(index);
        crate::energy::adjust_power_for_player(list, ctx, index, owner, true);
        list.modules_unmade = None;
    }
    partition::register_object(list, index);
    update_upgrade_modules(list, index, ctx)?;
    // `Object::initObject`: the script engine's difficulty bonuses, then a
    // controller's active battle plans (`reference/ea-Object.cpp:540-553`).
    if !list.objects[index].is_receiving_difficulty_bonus
        && list
            .scripts
            .as_ref()
            .is_none_or(|e| e.objects_should_receive_difficulty_bonus)
    {
        set_receiving_difficulty_bonus(list, ctx, index, true)?;
    }
    let controller = controlling_player(list, ctx, index);
    if ctx.players.players[controller].num_battle_plans_active() > 0 {
        crate::player::apply_battle_plan_bonuses_for_object(list, ctx, controller, index)?;
    }
    // `Object::initObject`: everything (like weapon set flags) is inited,
    // so load the weapon set the flags now select
    // (`reference/ea-Object.cpp:589-593`).
    crate::ai::attack::update_weapon_set(list, ctx, index);
    Ok(index)
}

/// Each module's `onObjectCreated`, in module order, once every module is
/// made. A snapshot's load (`loading`) runs those that only set up the
/// object's own modules; the objects an overlord, a helix or a garrison
/// makes and the player's tunnels and bounty are the snapshot's own.
#[allow(clippy::too_many_arguments)]
pub(crate) fn on_object_created(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    index: usize,
    helpers_made: usize,
    origin_surfaces: Option<u32>,
    status: u128,
    loading: bool,
) -> io::Result<()> {
    let things = ctx.things;
    let thing = &things.templates[list.objects[index].template];
    let modules = &thing.behavior_modules;
    let now = ctx.frame;
    // onObjectCreated may change the players, so it borrows none.
    let refs = BehaviorRefs {
        locomotors: ctx.locomotors,
        geometry: &thing.geometry,
        now,
        base_regen_health_percent_per_second: ctx.base_regen_health_percent_per_second,
        thing,
        body: ctx.body,
        origin_surfaces,
        special_powers: ctx.special_powers,
        status,
        weapons: ctx.weapons,
        player: None,
    };

    // onObjectCreated, in module order, once every module is made. An
    // overlord makes its payload, each a whole new object, then.
    let ai_module = list.objects[index]
        .modules
        .iter()
        .rposition(|m| matches!(m.state, ModuleState::Ai(_)));
    for (i, nugget) in modules.iter().enumerate() {
        let data = &things.module_data[nugget.data].data;
        let at = helpers_made + i;
        if loading
            && matches!(
                data,
                ModuleData::OverlordContain(_)
                    | ModuleData::HelixContain(_)
                    | ModuleData::CashBountyPower(_)
                    | ModuleData::TunnelContain(_)
                    | ModuleData::GarrisonContain(_)
            )
        {
            continue;
        }
        if let ModuleData::OverlordContain(d) = data {
            create_payload(list, index, at, d, ctx)?;
            continue;
        }
        if let ModuleData::HelixContain(d) = data {
            crate::contain::create_helix_payload(list, ctx, index, at, d)?;
            continue;
        }
        if let ModuleData::DemoTrapUpdate(d) = data {
            crate::demo_trap::on_object_created(list, ctx, index, at, d);
            continue;
        }
        if let ModuleData::ParticleUplinkCannonUpdate(d) = data {
            crate::special_power::on_object_created(list, index, at, d)?;
            continue;
        }
        if let ModuleData::SpectreGunshipUpdate(d) = data {
            crate::spectre::gunship_on_object_created(list, index, at, d)?;
            continue;
        }
        if let ModuleData::SpectreGunshipDeploymentUpdate(d) = data {
            crate::spectre::deployment_on_object_created(list, index, at, d)?;
            continue;
        }
        if let ModuleData::CashBountyPower(d) = data {
            crate::special_power::cash_bounty_on_object_created(list, ctx, index, d)?;
            continue;
        }
        if let ModuleData::BattlePlanUpdate(d) = data {
            crate::battle_plan::on_object_created(list, ctx, index, at, ai_module, d);
            continue;
        }
        // CleanupHazardUpdate::onObjectCreated: the veteran weapon set
        // flag, then its weapon slot's template, which the object's
        // weapons hold (`reference/ea-CleanupHazardUpdate.cpp:101-115`).
        if let ModuleData::CleanupHazardUpdate(_) = data {
            set_weapon_set_flag(list, ctx, index, crate::demo_trap::WEAPONSET_VETERAN);
            continue;
        }
        // TunnelContain::onObjectCreated: the tunnel joins its
        // controlling player's tunnel system, if it has one.
        if let ModuleData::TunnelContain(_) = data {
            let player = controlling_player(list, ctx, index);
            let id = list.objects[index].id;
            if let Some(tunnels) = &mut ctx.players.players[player].tunnel_system {
                tunnels.tunnel_ids.push(id);
            }
            continue;
        }
        // GarrisonContain::onObjectCreated: each initial rider is made on
        // the controlling player's default team, then put inside if the
        // container takes it. A rider it does not take stays in the world,
        // as the original only crashes on the failed check.
        if let ModuleData::GarrisonContain(d) = data {
            create_initial_roster(list, ctx, index, d)?;
            continue;
        }
        let made = &mut list.objects[index].modules;
        if made[at].on_object_created(data, &refs, ctx.random) {
            if let Some(ModuleState::Ai(ai)) = ai_module.map(|m| &mut made[m].state) {
                ai.reset_next_mood_check_time(now, ctx.force_idle_frames);
            }
        }
    }
    Ok(())
}

/// `Object::setWeaponSetFlag` (`reference/ea-Object.cpp:3054-3063`): the
/// bit, then `WeaponSet::updateWeaponSet` at once.
pub fn set_weapon_set_flag(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    bit: u32,
) {
    list.objects[object].weapon_set_flags |= bit;
    crate::ai::attack::update_weapon_set(list, ctx, object);
}

/// `Object::clearWeaponSetFlag` (`reference/ea-Object.cpp:3065-3073`): the
/// bit, then `WeaponSet::updateWeaponSet` at once.
pub fn clear_weapon_set_flag(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    bit: u32,
) {
    list.objects[object].weapon_set_flags &= !bit;
    crate::ai::attack::update_weapon_set(list, ctx, object);
}

/// `GarrisonContain::onObjectCreated`: the initial roster is resolved once,
/// and each rider is made on the controlling player's default team before
/// the container is asked to take it. A rider the container refuses (full,
/// or not valid for it) is left where it was made. A non-empty roster that
/// names no template is bad data, which `ThingFactory::newObject` reports
/// rather than ignores. Without a default team there is nobody to make the
/// rider for; the original assumes one exists.
fn create_initial_roster(
    list: &mut ObjectList,
    ctx: &mut NewObjectContext<'_>,
    container: usize,
    d: &GarrisonContainModuleData,
) -> io::Result<()> {
    let count = d.initial_roster.count;
    if count <= 0 {
        return Ok(());
    }
    let Some(roster) = ctx.things.find_index(&d.initial_roster.template_name) else {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "a garrison's initial roster names no template",
        ));
    };
    for _ in 0..count {
        let player = controlling_player(list, ctx, container);
        let Some(team) = ctx.players.players[player].default_team else {
            break;
        };
        let payload = new_object(list, ctx, roster, Some(team), 0)?;
        if crate::contain::is_valid_for_entering(list, ctx, container, payload, true)? {
            crate::contain::add_entering(list, ctx, container, payload)?;
        }
    }
    Ok(())
}

/// `WeaponSetFlags` bits: `WEAPONSET_VETERAN`, `ELITE` and `HERO`.
const WEAPONSET_VETERANCY: [u32; 3] = [1 << 0, 1 << 1, 1 << 2];
/// `WeaponBonusConditionType` bits: `WEAPONBONUSCONDITION_VETERAN`,
/// `ELITE` and `HERO`.
const WEAPONBONUSCONDITION_VETERANCY: [u32; 3] = [1 << 9, 1 << 10, 1 << 11];

/// `ExperienceTracker::setVeterancyLevel`: a new level brings its minimum
/// experience.
pub fn set_veterancy_level(
    list: &mut ObjectList,
    index: usize,
    level: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    set_veterancy_level_with_feedback(list, index, level, true, ctx)
}

/// `ExperienceTracker::setVeterancyLevel(level, FALSE)`: the same, with no
/// promotion feedback (`provideFeedback` FALSE), as a hijack crate and a
/// rider changing bikes copy a level.
pub fn set_veterancy_level_quietly(
    list: &mut ObjectList,
    index: usize,
    level: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    set_veterancy_level_with_feedback(list, index, level, false, ctx)
}

fn set_veterancy_level_with_feedback(
    list: &mut ObjectList,
    index: usize,
    level: usize,
    feedback: bool,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let old = list.objects[index].veterancy_level;
    if old != level {
        change_veterancy_level(list, index, level, feedback, ctx)?;
    }
    Ok(())
}

/// `ExperienceTracker::setMinVeterancyLevel`: only ever raises the level,
/// quietly.
fn set_min_veterancy_level(
    list: &mut ObjectList,
    index: usize,
    level: usize,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let old = list.objects[index].veterancy_level;
    if old < level {
        // The source gives feedback, but the retail oracle requests no
        // `UnitPromoted` for this level gained as the object is made
        // (`VeterancyGainCreate::onCreate`), so it stays quiet.
        change_veterancy_level(list, index, level, false, ctx)?;
    }
    Ok(())
}

/// `ExperienceTracker::addExperiencePoints`, its bonus scale applied: given
/// to the sink if it is still there, scaled. Otherwise, if trainable, the
/// points may bring a level, by the points each requires.
pub(crate) fn add_experience_points(
    list: &mut ObjectList,
    index: usize,
    gain: i32,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    add_experience(list, index, gain, true, ctx)
}

/// `ExperienceTracker::gainExpForLevel`: what the new level needs, as much of it
/// as there are levels to gain.
pub(crate) fn gain_exp_for_level(
    list: &mut ObjectList,
    index: usize,
    levels: usize,
    can_scale: bool,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let object = &list.objects[index];
    let thing = &ctx.things.templates[object.template];
    let last = thing.experience_required.len().saturating_sub(1).min(3);
    let level = (object.veterancy_level + levels).min(last);
    if level <= object.veterancy_level {
        return Ok(());
    }
    let needed = thing.experience_required[level] - object.experience;
    add_experience(list, index, needed, can_scale, ctx)
}

/// `ExperienceTracker::addExperiencePoints`.
fn add_experience(
    list: &mut ObjectList,
    index: usize,
    gain: i32,
    can_scale: bool,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let object = &list.objects[index];
    let scaled = if can_scale {
        (gain as f32 * object.experience_scalar) as i32
    } else {
        gain
    };
    if let Some(sink) = list.find(object.experience_sink) {
        return add_experience(list, sink, scaled, can_scale, ctx);
    }
    let thing = &ctx.things.templates[object.template];
    if !thing.is_trainable {
        return Ok(());
    }
    let object = &mut list.objects[index];
    object.experience += scaled;
    let mut level = 0;
    while level + 1 < thing.experience_required.len()
        && object.experience >= thing.experience_required[level + 1]
    {
        level += 1;
    }
    let old = object.veterancy_level;
    if old != level {
        object.veterancy_level = level;
        on_veterancy_level_changed(list, index, old, level, true, ctx)?;
    }
    Ok(())
}

/// The new level and experience, then `Object::onVeterancyLevelChanged`.
fn change_veterancy_level(
    list: &mut ObjectList,
    index: usize,
    level: usize,
    feedback: bool,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[index].template];
    let object = &mut list.objects[index];
    let old = object.veterancy_level;
    object.veterancy_level = level;
    object.experience = thing.experience_required[level];
    on_veterancy_level_changed(list, index, old, level, feedback, ctx)
}

/// `Object::onVeterancyLevelChanged`:
/// the upgrade modules run, the new level's veterancy upgrade is given
/// (the old one is kept), the body responds, and the level's weapon set
/// flag and bonus condition replace the others. The set flag update
/// reloads the weapons at once, and each condition change rescans their
/// reload timing as retail's `setWeaponBonusCondition` does. The promotion
/// animation and sound are client effects.
fn on_veterancy_level_changed(
    list: &mut ObjectList,
    index: usize,
    old: usize,
    level: usize,
    feedback: bool,
    ctx: &mut NewObjectContext<'_>,
) -> io::Result<()> {
    let thing = &ctx.things.templates[list.objects[index].template];
    update_upgrade_modules(list, index, ctx)?;
    if let Some(upgrade) = ctx.upgrades.find_veterancy(level, ctx.name_keys) {
        give_upgrade(list, index, template_mask(upgrade), ctx)?;
    }
    let object = &mut list.objects[index];
    let has_active_body = body::active_body_data(object).is_some();
    body::on_veterancy_level_changed(object, thing, &ctx.body, old, level);
    // `ActiveBody::onVeterancyLevelChanged`'s `SoundPromotedVeteran`,
    // `Elite` or `Hero`, played before the object's `UnitPromoted`.
    if feedback && level > old && has_active_body {
        let field = [
            "",
            "SoundPromotedVeteran",
            "SoundPromotedElite",
            "SoundPromotedHero",
        ][level];
        let id = object.id;
        list.fx_events.object_sound(thing, field, id);
    }
    let object = &mut list.objects[index];
    // The promotion's `UnitPromoted` sound (with its animation), for a
    // level gained by an object shown in the GUI; a stealthed, undetected,
    // undisguised object only for a local player in control of it.
    // `provideFeedback` is false for a hijack crate's and a bike rider's
    // copied level (`set_veterancy_level_quietly`), which stay silent.
    if feedback && level > old && !kind_of!(thing, "IGNORED_IN_GUI") {
        const STEALTHED: u128 = 1 << 16;
        const DETECTED: u128 = 1 << 17;
        const DISGUISED: u128 = 1 << 43;
        let hidden = object.status & STEALTHED != 0 && object.status & (DETECTED | DISGUISED) == 0;
        let id = object.id;
        let only_for = hidden.then(|| crate::upgrade::controlling_player(list, ctx, index));
        list.fx_events.push(crate::fx_events::FxEvent::MiscSound {
            field: "UnitPromoted",
            object: id,
            only_for,
        });
    }
    // The original's switch sets or clears each level's flag in order, and
    // every `setWeaponSetFlag`/`clearWeaponSetFlag` reloads the weapon set
    // at once (`reference/ea-Object.cpp:3108-3146`).
    for (i, &bit) in WEAPONSET_VETERANCY.iter().enumerate() {
        if level > 0 && i == level - 1 {
            set_weapon_set_flag(list, ctx, index, bit);
        } else {
            clear_weapon_set_flag(list, ctx, index, bit);
        }
    }
    for (i, &bit) in WEAPONBONUSCONDITION_VETERANCY.iter().enumerate() {
        crate::weapon::set_weapon_bonus_condition(
            list,
            ctx,
            index,
            bit,
            level > 0 && i == level - 1,
        )?;
    }
    Ok(())
}

/// `registerObject`, at the end of the constructor: the object joins the
/// list and the lookup table, and each update module the heap, a module
/// that set no wake frame waking this frame (frame 1 at the start) in
/// the phase of the module it is.
fn register_object(list: &mut ObjectList, index: usize, nuggets: &[ModuleNugget], frame: u32) {
    let id = list.objects[index].id;
    list.lookup.insert(id, index);
    list.registered.push(index);
    let now = frame.max(1);
    for module in 0..list.objects[index].modules.len() {
        let made = &mut list.objects[index].modules[module];
        let phase = made.update_phase(nuggets);
        let Some(update) = made.update.as_mut() else {
            continue;
        };
        if update.next_call_frame() == 0 {
            update.set_next_call_frame(now, phase);
        }
        let at = UpdateRef {
            object: index,
            module,
        };
        list.sleepy_updates.push(&mut list.objects, at);
    }
}

/// `TerrainLogic::getLayerForDestination`: of the ground and the bridges
/// and wall under the point, the layer nearest its height; a wall counts
/// for a point more than half its height above the ground.
pub(crate) fn layer_for_destination(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    pos: [f32; 3],
) -> io::Result<u8> {
    let mut best_layer = LAYER_GROUND;
    let mut best_distance = (pos[2] - ground_height(ctx.terrain, pos[0], pos[1])).abs();
    let wall_height = list.pathfinder.wall_height;
    if best_distance > wall_height / 2.0 && list.pathfinder.is_point_on_wall(pos[0], pos[1]) {
        let delta = (pos[2] - wall_height).abs();
        if delta < best_distance {
            best_layer = LAYER_WALL;
            best_distance = delta;
        }
    }
    // From the list's head, the newest bridge.
    for bridge in list.bridges.iter().rev() {
        if bridge.is_point_on_bridge(pos[0], pos[1]) {
            let delta = (pos[2] - bridge.bridge_height(pos[0], pos[1])?).abs();
            if delta < best_distance {
                best_layer = bridge.layer;
                best_distance = delta;
            }
        }
    }
    Ok(best_layer)
}

/// `Object::setLayer`: the unit leaves its cells on the old layer and
/// stands on the new one's.
pub fn set_layer(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    object: usize,
    layer: u8,
) -> io::Result<()> {
    if list.objects[object].layer != layer {
        crate::pathfind::remove_pos(list, ctx, object)?;
        list.objects[object].layer = layer;
        let pos = list.objects[object].position;
        crate::pathfind::update_pos(list, ctx, object, pos)?;
    }
    Ok(())
}

/// `TerrainLogic::alignOnTerrain`, sticking to the ground: the transform
/// on the layer nearest the position, tilted to its normal, its x axis
/// still pointing at the angle (`makeAlignToNormalMatrix`). A bridge of
/// that layer under the point gives its plane's normal and, if above the
/// ground, its height. On the walls' layer, a point on a wall takes the
/// walls' height and keeps the ground's normal, as `getLayerHeight`
/// returns the wall height after the height map has filled the normal.
/// Any layer but the ground is a little raised.
fn align_on_terrain(
    list: &ObjectList,
    ctx: &NewObjectContext<'_>,
    angle: f32,
    pos: [f32; 3],
) -> io::Result<crate::art::Matrix3D> {
    let layer = layer_for_destination(list, ctx, pos)?;
    let mut height = ground_height(ctx.terrain, pos[0], pos[1]);
    let mut z = ground_normal(ctx.terrain, pos[0], pos[1]);
    if layer == LAYER_WALL {
        if list.pathfinder.is_point_on_wall(pos[0], pos[1]) {
            height = list.pathfinder.wall_height;
        }
        height += 2.5;
    } else if layer != LAYER_GROUND {
        if let Some(bridge) = list
            .bridges
            .iter()
            .find(|b| b.layer == layer && b.is_point_on_bridge(pos[0], pos[1]))
        {
            let (bridge_height, normal) = bridge.bridge_height_and_normal(pos[0], pos[1])?;
            z = normal;
            if bridge_height > height {
                height = bridge_height;
            }
        }
        height += 2.5;
    }
    let (sin, cos) = crate::art::sin_cos_x87(angle);
    let mut x = [cos, sin, 0.0];
    if z[2] != 0.0 {
        x[2] = -(x[0] * z[0] + x[1] * z[1]) / z[2];
        // `x.normalize()` compiles here (0x4ea499-0x4ea4b1) with the new z
        // part squared first: (z² + y²) + x². The y axis's adds x first.
        let len = ((x[2] * x[2] + x[1] * x[1]) + x[0] * x[0]).sqrt();
        if len != 0.0 {
            x = x.map(|c| c / len);
        }
    }
    let y = normalize([
        z[1] * x[2] - z[2] * x[1],
        z[2] * x[0] - z[0] * x[2],
        z[0] * x[1] - z[1] * x[0],
    ]);
    Ok(crate::art::Matrix3D([
        [x[0], y[0], z[0], pos[0]],
        [x[1], y[1], z[1], pos[1]],
        [x[2], y[2], z[2], height],
    ]))
}

/// `Thing::setPosition`: an object that sticks to the terrain's slope is
/// aligned on it at its orientation.
pub fn set_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    pos: [f32; 3],
) -> io::Result<()> {
    let object = &mut list.objects[index];
    if kind_of!(
        &ctx.things.templates[object.template],
        "STICK_TO_TERRAIN_SLOPE"
    ) {
        let angle = object.orientation;
        let m = align_on_terrain(list, ctx, angle, pos)?;
        return set_transform_matrix(list, ctx, index, &m);
    }
    let old = object.position;
    object.position = pos;
    // The cached altitude is dropped; `setOrientation` keeps it.
    object.altitude_cache.set(None);
    let angle = object.orientation;
    react_to_transform_change(list, ctx, index, old, angle)
}

/// `Thing::setOrientation`: the transform is made upright at the angle,
/// or aligned on the terrain for an object that sticks to its slope,
/// keeping its position (the original keeps the position it caches even
/// where the alignment moved the transform's height), and the angle is
/// normalized.
pub fn set_orientation(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    angle: f32,
) -> io::Result<()> {
    let object = &mut list.objects[index];
    if kind_of!(
        &ctx.things.templates[object.template],
        "STICK_TO_TERRAIN_SLOPE"
    ) {
        let (old, old_angle) = (object.position, object.orientation);
        let pos = object.position;
        let m = align_on_terrain(list, ctx, angle, pos)?;
        let object = &mut list.objects[index];
        object.orientation = normalize_angle(angle)?;
        let r = m.0;
        object.rotation = Some([
            [r[0][0], r[0][1], r[0][2]],
            [r[1][0], r[1][1], r[1][2]],
            [r[2][0], r[2][1], r[2][2]],
        ]);
        return react_to_transform_change(list, ctx, index, old, old_angle);
    }
    let (old, old_angle) = (object.position, object.orientation);
    // The rotation is built from the angle as given.
    object.orientation = normalize_angle(angle)?;
    object.rotation =
        (object.orientation != angle).then(|| crate::art::orientation_rotation(angle));
    react_to_transform_change(list, ctx, index, old, old_angle)
}

/// `Thing::setTransformMatrix`: the transform's position and rotation,
/// and the orientation `Get_Z_Rotation` takes from it.
pub(crate) fn set_transform_matrix(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    m: &crate::art::Matrix3D,
) -> io::Result<()> {
    let object = &mut list.objects[index];
    let (old, old_angle) = (object.position, object.orientation);
    let r = &m.0;
    object.rotation = Some([
        [r[0][0], r[0][1], r[0][2]],
        [r[1][0], r[1][1], r[1][2]],
        [r[2][0], r[2][1], r[2][2]],
    ]);
    object.position = m.translation();
    object.altitude_cache.set(None);
    object.orientation = m.z_rotation();
    react_to_transform_change(list, ctx, index, old, old_angle)
}

/// `Thing::setTransformMatrix`, for a transform whose rotation stays
/// what it was: the position and the orientation the transform gives.
pub(crate) fn set_transform(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    pos: [f32; 3],
    angle: f32,
) -> io::Result<()> {
    let object = &mut list.objects[index];
    let (old, old_angle) = (object.position, object.orientation);
    object.position = pos;
    object.altitude_cache.set(None);
    object.orientation = angle;
    react_to_transform_change(list, ctx, index, old, old_angle)
}

/// `Object::reactToTransformChange`: moving or turning more than a
/// hundredth dirties the partition cells, and a container redeploys its
/// occupants; moving then updates the trigger areas and the `OFF_MAP`
/// status.
fn react_to_transform_change(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
    old: [f32; 3],
    old_angle: f32,
) -> io::Result<()> {
    let object = &list.objects[index];
    let new = object.position;
    let moved = (0..3).any(|i| (old[i] - new[i]).abs() > 0.01);
    if moved || (old_angle - object.orientation).abs() > 0.01 {
        if list.partition.data.get(index).is_some_and(Option::is_some) {
            list.partition.make_dirty(index, true);
        }
        crate::contain::redeploy_occupants(list, ctx, index)?;
    }
    if moved {
        set_trigger_area_flags_for_change_in_position(list, ctx, index)?;
        set_off_map(list, ctx, index);
    }
    Ok(())
}

/// The end of `reactToTransformChange` for a move: the `OFF_MAP` status
/// is set unless the object is strictly inside the map's extent
/// (`getExtent`: the active boundary, none without terrain).
pub(crate) fn set_off_map(list: &mut ObjectList, ctx: &NewObjectContext<'_>, index: usize) {
    let hi = crate::partition::active_extent_hi(list.partition.active_boundary, ctx.terrain);
    let o = &mut list.objects[index];
    let [x, y, _] = o.position;
    o.off_map = !(0.0 < x && x < hi[0] && 0.0 < y && y < hi[1]);
}

/// `Object::updateTriggerAreaFlags`: the flags are cleared and the areas
/// left are dropped. The original tests the place it writes to, not the
/// one it reads, so this does.
fn update_trigger_area_flags(o: &mut Object) {
    let mut j = 0;
    for i in 0..o.trigger_info.len() {
        if !o.trigger_info[j].is_inside {
            continue;
        }
        o.trigger_info[j] = TriggerAreaInfo {
            entered: false,
            exited: false,
            is_inside: o.trigger_info[i].is_inside,
            trigger: o.trigger_info[i].trigger,
        };
        j += 1;
    }
    o.trigger_info.truncate(j);
}

/// `Object::setTriggerAreaFlagsForChangeInPosition`: not for projectiles
/// or inert objects. Once the integer position changes, an AI object's
/// cells in the pathfinder follow it, and the areas are checked: those it
/// was in are tested with the old position, so an exit is seen a move late.
pub(crate) fn set_trigger_area_flags_for_change_in_position(
    list: &mut ObjectList,
    ctx: &NewObjectContext<'_>,
    index: usize,
) -> io::Result<()> {
    let object = &list.objects[index];
    let thing = &ctx.things.templates[object.template];
    if kind_of!(thing, "PROJECTILE") || kind_of!(thing, "INERT") {
        return Ok(());
    }
    let [x, y, _] = object.position;
    let i_pos = [real_to_int(x), real_to_int(y)];
    if object.i_pos == i_pos {
        return Ok(());
    }
    if !kind_of!(thing, "IMMOBILE") && (kind_of!(thing, "INFANTRY") || kind_of!(thing, "VEHICLE")) {
        // `W3DTreeBuffer::unitMoved`'s radius: the major radius, or a
        // box's smaller one.
        let geom = object.geometry;
        let mut radius = geom.major_radius;
        if geom.geometry_type == oxide_hour_data::thing::GEOMETRY_BOX && radius > geom.minor_radius
        {
            radius = geom.minor_radius;
        }
        let event = crate::fx_events::FxEvent::TerrainObjectMoved {
            object: object.id,
            position: object.position,
            orientation: object.orientation,
            radius,
            crusher_level: thing.crusher_level,
        };
        list.fx_events.push(event);
    }
    if crate::pathfind::ai_module(list, index).is_some() {
        let pos = list.objects[index].position;
        crate::pathfind::update_pos(list, ctx, index, pos)?;
    }
    let triggers = ctx
        .terrain
        .map_or(&[][..], |terrain| terrain.polygon_triggers);
    let team = list.objects[index].team;
    let o = &mut list.objects[index];
    if o.entered_or_exited_frame != 0 && o.entered_or_exited_frame != ctx.frame {
        update_trigger_area_flags(o);
    }
    let mut changed = false;
    let old = o.i_pos;
    for info in &mut o.trigger_info {
        if !triggers[info.trigger].point_in_trigger(old) {
            info.is_inside = false;
            info.exited = true;
            changed = true;
        }
    }
    o.i_pos = i_pos;
    for (trigger, area) in triggers.iter().enumerate() {
        if o.trigger_info.iter().any(|info| info.trigger == trigger) {
            continue;
        }
        if area.point_in_trigger(i_pos) && o.trigger_info.len() < MAX_TRIGGER_AREA_INFOS {
            o.trigger_info.push(TriggerAreaInfo {
                entered: true,
                exited: false,
                is_inside: true,
                trigger,
            });
            changed = true;
        }
    }
    if changed {
        o.entered_or_exited_frame = ctx.frame;
        list.frame_objects_changed_trigger_areas = ctx.frame;
        list.teams_entered_or_exited.insert(team);
    }
    Ok(())
}

/// Which of an object's modules hold an AI state: [`Object::ai_modules`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AiModules {
    None,
    /// Exactly one, at this index.
    One(usize),
    /// More than one; a search walks them all.
    Several,
}

impl AiModules {
    pub fn of(modules: &[Module]) -> Self {
        let mut found = Self::None;
        for (i, m) in modules.iter().enumerate() {
            if matches!(m.state, ModuleState::Ai(_)) {
                found = match found {
                    Self::None => Self::One(i),
                    _ => Self::Several,
                };
            }
        }
        found
    }
}
