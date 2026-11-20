// Based on EA's ThingTemplate.cpp and .h, ThingFactory.cpp, INIObject.cpp,
// Geometry.cpp and .h, KindOf.cpp, WeaponSet.cpp and .h, BitFlags.cpp,
// ProductionPrerequisite.cpp and .h, Radar.h, ThingSort.h and AI.h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ThingTemplate` and `ThingFactory`: every object, read from `Object` and
//! `ObjectReskin` blocks, with its modules.
use crate::color::{parse_color_int, Color};
use crate::fields::{
    invalid, parse_angle_real, parse_bit_flags, parse_bit_string32, parse_duration_unsigned_int,
};
use crate::hash::FastHashMap;
use crate::module::{
    data_parser, find_module, ModuleData, ModuleRefs, ModuleType, MODULEINTERFACE_BODY,
    MODULEINTERFACE_CONTAIN,
};
use crate::ocl::WEAPON_SLOT_NAMES;
use crate::player_template::VETERANCY_NAMES;
use crate::radius_decal::SHADOW_NAMES;
use crate::science::{scan_science, ScienceType};
use crate::{parse_label, Label};
use oxide_hour_core::name_key::{NameKey, NAMEKEY_INVALID};
use oxide_hour_formats::ini::{
    scan_bool, scan_int, scan_real, FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS,
};
use std::collections::BTreeMap;

/// `KindOfMaskType::s_bitNameList`.
pub const KIND_OF_NAMES: [&str; 116] = [
    "OBSTACLE",
    "SELECTABLE",
    "IMMOBILE",
    "CAN_ATTACK",
    "STICK_TO_TERRAIN_SLOPE",
    "CAN_CAST_REFLECTIONS",
    "SHRUBBERY",
    "STRUCTURE",
    "INFANTRY",
    "VEHICLE",
    "AIRCRAFT",
    "HUGE_VEHICLE",
    "DOZER",
    "HARVESTER",
    "COMMANDCENTER",
    "LINEBUILD",
    "SALVAGER",
    "WEAPON_SALVAGER",
    "TRANSPORT",
    "BRIDGE",
    "LANDMARK_BRIDGE",
    "BRIDGE_TOWER",
    "PROJECTILE",
    "PRELOAD",
    "NO_GARRISON",
    "WAVEGUIDE",
    "WAVE_EFFECT",
    "NO_COLLIDE",
    "REPAIR_PAD",
    "HEAL_PAD",
    "STEALTH_GARRISON",
    "CASH_GENERATOR",
    "DRAWABLE_ONLY",
    "MP_COUNT_FOR_VICTORY",
    "REBUILD_HOLE",
    "SCORE",
    "SCORE_CREATE",
    "SCORE_DESTROY",
    "NO_HEAL_ICON",
    "CAN_RAPPEL",
    "PARACHUTABLE",
    "CAN_BE_REPULSED",
    "MOB_NEXUS",
    "IGNORED_IN_GUI",
    "CRATE",
    "CAPTURABLE",
    "CLEARED_BY_BUILD",
    "SMALL_MISSILE",
    "ALWAYS_VISIBLE",
    "UNATTACKABLE",
    "MINE",
    "CLEANUP_HAZARD",
    "PORTABLE_STRUCTURE",
    "ALWAYS_SELECTABLE",
    "ATTACK_NEEDS_LINE_OF_SIGHT",
    "WALK_ON_TOP_OF_WALL",
    "DEFENSIVE_WALL",
    "FS_POWER",
    "FS_FACTORY",
    "FS_BASE_DEFENSE",
    "FS_TECHNOLOGY",
    "AIRCRAFT_PATH_AROUND",
    "LOW_OVERLAPPABLE",
    "FORCEATTACKABLE",
    "AUTO_RALLYPOINT",
    "TECH_BUILDING",
    "POWERED",
    "PRODUCED_AT_HELIPAD",
    "DRONE",
    "CAN_SEE_THROUGH_STRUCTURE",
    "BALLISTIC_MISSILE",
    "CLICK_THROUGH",
    "SUPPLY_SOURCE_ON_PREVIEW",
    "PARACHUTE",
    "GARRISONABLE_UNTIL_DESTROYED",
    "BOAT",
    "IMMUNE_TO_CAPTURE",
    "HULK",
    "SHOW_PORTRAIT_WHEN_CONTROLLED",
    "SPAWNS_ARE_THE_WEAPONS",
    "CANNOT_BUILD_NEAR_SUPPLIES",
    "SUPPLY_SOURCE",
    "REVEAL_TO_ALL",
    "DISGUISER",
    "INERT",
    "HERO",
    "IGNORES_SELECT_ALL",
    "DONT_AUTO_CRUSH_INFANTRY",
    "CLIFF_JUMPER",
    "FS_SUPPLY_DROPZONE",
    "FS_SUPERWEAPON",
    "FS_BLACK_MARKET",
    "FS_SUPPLY_CENTER",
    "FS_STRATEGY_CENTER",
    "MONEY_HACKER",
    "ARMOR_SALVAGER",
    "REVEALS_ENEMY_PATHS",
    "BOOBY_TRAP",
    "FS_FAKE",
    "FS_INTERNET_CENTER",
    "BLAST_CRATER",
    "PROP",
    "OPTIMIZED_TREE",
    "FS_ADVANCED_TECH",
    "FS_BARRACKS",
    "FS_WARFACTORY",
    "FS_AIRFIELD",
    "AIRCRAFT_CARRIER",
    "NO_SELECT",
    "REJECT_UNMANNED",
    "CANNOT_RETALIATE",
    "TECH_BASE_DEFENSE",
    "EMP_HARDENED",
    "DEMOTRAP",
    "CONSERVATIVE_BUILDING",
    "IGNORE_DOCKING_BONES",
];

/// `WeaponSetFlags::s_bitNameList`.
pub const WEAPON_SET_NAMES: [&str; 17] = [
    "VETERAN",
    "ELITE",
    "HERO",
    "PLAYER_UPGRADE",
    "CRATEUPGRADE_ONE",
    "CRATEUPGRADE_TWO",
    "VEHICLE_HIJACK",
    "CARBOMB",
    "MINE_CLEARING_DETAIL",
    "WEAPON_RIDER1",
    "WEAPON_RIDER2",
    "WEAPON_RIDER3",
    "WEAPON_RIDER4",
    "WEAPON_RIDER5",
    "WEAPON_RIDER6",
    "WEAPON_RIDER7",
    "WEAPON_RIDER8",
];

/// `ArmorSetFlags::s_bitNameList`.
pub const ARMOR_SET_NAMES: [&str; 8] = [
    "VETERAN",
    "ELITE",
    "HERO",
    "PLAYER_UPGRADE",
    "WEAK_VERSUS_BASEDEFENSES",
    "SECOND_LIFE",
    "CRATE_UPGRADE_ONE",
    "CRATE_UPGRADE_TWO",
];

/// `RadarPriorityNames`.
pub const RADAR_PRIORITY_NAMES: [&str; 5] = [
    "INVALID",
    "NOT_ON_RADAR",
    "STRUCTURE",
    "UNIT",
    "LOCAL_UNIT_ONLY",
];

/// `BuildableStatusNames`.
pub const BUILDABLE_STATUS_NAMES: [&str; 4] = ["Yes", "Ignore_Prerequisites", "No", "Only_By_AI"];

/// `BuildCompletionNames`.
pub const BUILD_COMPLETION_NAMES: [&str; 3] =
    ["INVALID", "APPEARS_AT_RALLY_POINT", "PLACED_BY_PLAYER"];

/// `EditorSortingNames`.
pub const EDITOR_SORTING_NAMES: [&str; 14] = [
    "NONE",
    "STRUCTURE",
    "INFANTRY",
    "VEHICLE",
    "SHRUBBERY",
    "MISC_MAN_MADE",
    "MISC_NATURAL",
    "DEBRIS",
    "SYSTEM",
    "AUDIO",
    "TEST",
    "FOR_REVIEW",
    "ROAD",
    "WAYPOINT",
];

/// `GeometryNames`.
pub const GEOMETRY_NAMES: [&str; 3] = ["SPHERE", "CYLINDER", "BOX"];
/// `GEOMETRY_BOX`.
pub const GEOMETRY_BOX: usize = 2;

/// `TheCommandSourceMaskNames`.
pub const COMMAND_SOURCE_MASK_NAMES: [&str; 5] = [
    "FROM_PLAYER",
    "FROM_SCRIPT",
    "FROM_AI",
    "FROM_DOZER",
    "DEFAULT_SWITCH_WEAPON",
];

/// The `DynamicAudioEventRTS` fields, in field table order (without
/// `VoiceSurrender`, which needs `ALLOW_SURRENDER`).
pub const AUDIO_FIELD_NAMES: [&str; 35] = [
    "VoiceSelect",
    "VoiceGroupSelect",
    "VoiceMove",
    "VoiceAttack",
    "VoiceEnter",
    "VoiceFear",
    "VoiceSelectElite",
    "VoiceCreated",
    "VoiceTaskUnable",
    "VoiceTaskComplete",
    "VoiceMeetEnemy",
    "VoiceGarrison",
    "VoiceDefect",
    "VoiceAttackSpecial",
    "VoiceAttackAir",
    "VoiceGuard",
    "SoundMoveStart",
    "SoundMoveStartDamaged",
    "SoundMoveLoop",
    "SoundMoveLoopDamaged",
    "SoundAmbient",
    "SoundAmbientDamaged",
    "SoundAmbientReallyDamaged",
    "SoundAmbientRubble",
    "SoundStealthOn",
    "SoundStealthOff",
    "SoundCreated",
    "SoundOnDamaged",
    "SoundOnReallyDamaged",
    "SoundEnter",
    "SoundExit",
    "SoundPromotedVeteran",
    "SoundPromotedElite",
    "SoundPromotedHero",
    "SoundFallingFromPlane",
];

/// `USE_EXP_VALUE_FOR_SKILL_VALUE`.
pub const USE_EXP_VALUE_FOR_SKILL_VALUE: i32 = -999;

/// `GlobalData::m_defaultOcclusionDelay` before `GameData.ini` (not yet
/// ported) is read: three seconds, as the stock file also sets.
pub const DEFAULT_OCCLUSION_DELAY: u32 = 90;

/// The template new templates copy.
pub const DEFAULT_THING_TEMPLATE: &[u8] = b"DefaultThingTemplate";

/// `GeometryInfo` as read; the bounding values `calcBoundingStuff` derives
/// from these are not kept.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GeometryInfo {
    /// An index into [`GEOMETRY_NAMES`].
    pub geometry_type: usize,
    pub is_small: bool,
    pub height: f32,
    pub major_radius: f32,
    pub minor_radius: f32,
}

impl Default for GeometryInfo {
    fn default() -> Self {
        Self {
            geometry_type: 0,
            is_small: false,
            height: 1.0,
            major_radius: 1.0,
            minor_radius: 1.0,
        }
    }
}

/// `ArmorTemplateSet`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ArmorTemplateSet {
    /// Bits indexed by [`ARMOR_SET_NAMES`].
    pub conditions: u128,
    pub armor: Option<NameKey>,
    pub damage_fx: Option<NameKey>,
}

/// `WeaponTemplateSet`.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponTemplateSet {
    /// Bits indexed by [`WEAPON_SET_NAMES`].
    pub conditions: u128,
    /// One per [`WEAPON_SLOT_NAMES`].
    pub weapons: [Option<NameKey>; 3],
    /// Bits indexed by [`COMMAND_SOURCE_MASK_NAMES`]; all set by default.
    pub auto_choose_sources: [u32; 3],
    /// Bits indexed by [`KIND_OF_NAMES`].
    pub preferred_against: [u128; 3],
    pub share_weapon_reload_time: bool,
    pub weapon_lock_shared_across_sets: bool,
    /// The name of the template whose `WeaponSet` block made the set
    /// (`WeaponTemplateSet::m_thingTemplate`): a template that copies its
    /// sets from `DefaultThingTemplate` or a reskin source keeps that
    /// template's name, which `WeaponSet::xfer` writes.
    pub owner: Vec<u8>,
}

impl Default for WeaponTemplateSet {
    fn default() -> Self {
        Self {
            conditions: 0,
            weapons: [None; 3],
            auto_choose_sources: [u32::MAX; 3],
            preferred_against: [0; 3],
            share_weapon_reload_time: false,
            weapon_lock_shared_across_sets: false,
            owner: Vec::new(),
        }
    }
}

/// One `ProductionPrerequisite`: objects (any one of which satisfies it,
/// resolved after loading) and sciences.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ProductionPrerequisite {
    pub units: Vec<Vec<u8>>,
    pub sciences: Vec<ScienceType>,
}

/// A `ModuleInfo::Nugget`: one module on a template.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleNugget {
    pub name: Vec<u8>,
    pub tag: Vec<u8>,
    /// An index into [`ThingFactory::module_data`].
    pub data: usize,
    pub interfaces: u32,
    pub copied_from_default: bool,
    pub inheritable: bool,
    pub overrideable_by_like_kind: bool,
}

impl ModuleNugget {
    /// Whether the module is a contain (`getContain`'s modules): every
    /// behavior registered with `MODULEINTERFACE_CONTAIN` is one whose class
    /// name ends in `Contain`, and no other is, so the bit answers without
    /// reading the name.
    #[inline]
    pub fn is_contain(&self) -> bool {
        let contain = self.interfaces & MODULEINTERFACE_CONTAIN != 0;
        debug_assert_eq!(
            contain,
            self.name.ends_with(b"Contain"),
            "a contain's interface"
        );
        contain
    }
}

/// One module data block read, with its tag's name key: the factory's
/// `m_moduleDataList`, in reading order, removed modules included.
#[derive(Debug, Clone, PartialEq)]
pub struct ModuleDataEntry {
    pub tag_key: NameKey,
    pub data: ModuleData,
}

/// `ThingTemplate`. Fields the constructor leaves unset start at zero:
/// templates come from a zeroing memory pool.
#[derive(Debug, Clone, PartialEq)]
pub struct ThingTemplate {
    pub name: Vec<u8>,
    pub template_id: u16,
    pub reskinned_from: Option<Vec<u8>>,
    pub display_name: Label,
    /// An index into [`RADAR_PRIORITY_NAMES`].
    pub radar_priority: u8,
    pub transport_slot_count: u8,
    pub fence_width: f32,
    pub fence_x_offset: f32,
    pub is_bridge: bool,
    pub armor_sets: Vec<ArmorTemplateSet>,
    pub armor_copied_from_default: bool,
    pub weapon_sets: Vec<WeaponTemplateSet>,
    pub weapons_copied_from_default: bool,
    pub vision_range: f32,
    pub shroud_clearing_range: f32,
    pub shroud_reveal_to_all_range: f32,
    pub placement_view_angle: f32,
    pub factory_exit_width: f32,
    pub factory_extra_bib_width: f32,
    /// One per [`VETERANCY_NAMES`].
    pub skill_point_values: [i32; 4],
    pub experience_values: [i32; 4],
    pub experience_required: [i32; 4],
    pub is_trainable: bool,
    pub enter_guard: bool,
    pub hijack_guard: bool,
    pub side: Vec<u8>,
    pub prerequisites: Vec<ProductionPrerequisite>,
    /// An index into [`BUILDABLE_STATUS_NAMES`].
    pub buildable: u8,
    pub build_cost: u16,
    pub build_time: f32,
    pub refund_value: u16,
    /// An index into [`BUILD_COMPLETION_NAMES`].
    pub build_completion: u8,
    pub energy_production: i32,
    pub energy_bonus: i32,
    pub is_forbidden: bool,
    pub is_prerequisite: bool,
    pub display_color: Color,
    /// An index into [`EDITOR_SORTING_NAMES`].
    pub editor_sorting: u8,
    /// Bits indexed by [`KIND_OF_NAMES`].
    pub kind_of: u128,
    pub command_set: Vec<u8>,
    pub build_variations: Vec<Vec<u8>>,
    pub behavior_modules: Vec<ModuleNugget>,
    pub draw_modules: Vec<ModuleNugget>,
    pub client_update_modules: Vec<ModuleNugget>,
    pub select_portrait: Vec<u8>,
    pub button_image: Vec<u8>,
    pub upgrade_cameos: [Vec<u8>; 5],
    /// One per [`AUDIO_FIELD_NAMES`]; `NoSound` is `None`.
    pub audio: [Option<Vec<u8>>; AUDIO_FIELD_NAMES.len()],
    /// `UnitSpecificSounds`: the first sound given for a name counts.
    pub per_unit_sounds: BTreeMap<Vec<u8>, Vec<u8>>,
    /// `UnitSpecificFX`: the first FX list given for a name counts.
    pub per_unit_fx: BTreeMap<Vec<u8>, Option<NameKey>>,
    pub asset_scale: f32,
    pub geometry: GeometryInfo,
    /// Bits indexed by [`SHADOW_NAMES`].
    pub shadow_type: u8,
    pub shadow_size_x: f32,
    pub shadow_size_y: f32,
    pub shadow_offset_x: f32,
    pub shadow_offset_y: f32,
    pub shadow_texture: Vec<u8>,
    pub occlusion_delay: u32,
    pub instance_scale_fuzziness: f32,
    pub structure_rubble_height: u8,
    pub threat_value: u16,
    pub max_simultaneous_of_type: u16,
    pub max_simultaneous_determined_by_superweapon_restriction: bool,
    pub max_simultaneous_link_key: NameKey,
    pub crusher_level: u8,
    pub crushable_level: u8,
    /// `m_moduleParsingMode`: a block that fails inside `AddModule` and the
    /// like leaves it set, and copies of the template inherit it.
    pub module_parse_mode: ModuleParseMode,
    /// `m_moduleBeingReplacedName` and `m_moduleBeingReplacedTag`, empty
    /// outside `ReplaceModule`.
    pub module_being_replaced: (Vec<u8>, Vec<u8>),
    /// `Overridable::m_isOverride`: a template map.ini created or copied for
    /// an override, which `reset` would delete.
    pub is_override: bool,
}

impl Default for ThingTemplate {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            template_id: 0,
            reskinned_from: None,
            display_name: Label::new(),
            radar_priority: 0,
            transport_slot_count: 0,
            fence_width: 0.0,
            fence_x_offset: 0.0,
            is_bridge: false,
            armor_sets: Vec::new(),
            armor_copied_from_default: false,
            weapon_sets: Vec::new(),
            weapons_copied_from_default: false,
            vision_range: 0.0,
            shroud_clearing_range: -1.0,
            shroud_reveal_to_all_range: -1.0,
            placement_view_angle: 0.0,
            factory_exit_width: 0.0,
            factory_extra_bib_width: 0.0,
            skill_point_values: [USE_EXP_VALUE_FOR_SKILL_VALUE; 4],
            experience_values: [0; 4],
            experience_required: [0; 4],
            is_trainable: false,
            enter_guard: false,
            hijack_guard: false,
            side: Vec::new(),
            prerequisites: Vec::new(),
            buildable: 0,
            build_cost: 0,
            build_time: 1.0,
            refund_value: 0,
            build_completion: 1,
            energy_production: 0,
            energy_bonus: 0,
            is_forbidden: false,
            is_prerequisite: false,
            display_color: 0,
            editor_sorting: 0,
            kind_of: 0,
            command_set: Vec::new(),
            build_variations: Vec::new(),
            behavior_modules: Vec::new(),
            draw_modules: Vec::new(),
            client_update_modules: Vec::new(),
            select_portrait: Vec::new(),
            button_image: Vec::new(),
            upgrade_cameos: Default::default(),
            audio: std::array::from_fn(|_| None),
            per_unit_sounds: BTreeMap::new(),
            per_unit_fx: BTreeMap::new(),
            asset_scale: 0.0,
            geometry: GeometryInfo::default(),
            shadow_type: 0,
            shadow_size_x: 0.0,
            shadow_size_y: 0.0,
            shadow_offset_x: 0.0,
            shadow_offset_y: 0.0,
            shadow_texture: Vec::new(),
            occlusion_delay: DEFAULT_OCCLUSION_DELAY,
            instance_scale_fuzziness: 0.0,
            structure_rubble_height: 0,
            threat_value: 0,
            max_simultaneous_of_type: 0,
            max_simultaneous_determined_by_superweapon_restriction: false,
            max_simultaneous_link_key: NAMEKEY_INVALID,
            crusher_level: 0,
            crushable_level: 255,
            module_parse_mode: ModuleParseMode::Normal,
            module_being_replaced: (Vec::new(), Vec::new()),
            is_override: false,
        }
    }
}

/// The position of `name` in [`KIND_OF_NAMES`], as a mask bit.
pub(crate) fn kind_of_bit(name: &str) -> u128 {
    let index = KIND_OF_NAMES.iter().position(|kind| *kind == name);
    1 << index.expect("a KindOf name")
}

impl ThingTemplate {
    fn is_any_kind_of(&self, names: &[&str]) -> bool {
        names
            .iter()
            .any(|name| self.kind_of & kind_of_bit(name) != 0)
    }

    /// `ThingTemplate::setCopiedFromDefault`.
    fn set_copied_from_default(&mut self) {
        self.armor_copied_from_default = true;
        self.weapons_copied_from_default = true;
        for list in self.module_lists_mut() {
            for nugget in list.iter_mut() {
                nugget.copied_from_default = true;
            }
        }
    }

    /// `Overridable::markAsOverride`.
    fn mark_as_override(&mut self) {
        self.is_override = true;
    }

    fn module_lists_mut(&mut self) -> [&mut Vec<ModuleNugget>; 3] {
        [
            &mut self.behavior_modules,
            &mut self.draw_modules,
            &mut self.client_update_modules,
        ]
    }

    /// `ThingTemplate::validate`: a template with no shadow texture gets
    /// `shadow` (sphere, cylinder) or `shadows` (box). The other checks are
    /// debug-build assertions.
    fn validate(&mut self) {
        if self.shadow_texture.is_empty() {
            self.shadow_texture = if self.geometry.geometry_type == GEOMETRY_BOX {
                b"shadows".to_vec()
            } else {
                b"shadow".to_vec()
            };
        }
    }

    /// `ModuleInfo::clearCopiedFromDefaultEntries` on each module list, for
    /// a new module `name` with `interfaces`: modules copied from the
    /// default (or reskin source) sharing an interface are dropped, except
    /// inheritable ones (the default auto-heal survives only on trainable
    /// templates) and those overrideable by like kind (dropped for a module
    /// of the same name, for templates immune to the GPS scrambler, and for
    /// templates that are not candidates for it).
    fn clear_copied_from_default_entries(&mut self, interfaces: u32, name: &[u8]) {
        const IMMUNE_TO_GPS_SCRAMBLER: [&str; 16] = [
            "AIRCRAFT",
            "SHRUBBERY",
            "OPTIMIZED_TREE",
            "STRUCTURE",
            "DRAWABLE_ONLY",
            "MOB_NEXUS",
            "IGNORED_IN_GUI",
            "CLEARED_BY_BUILD",
            "DEFENSIVE_WALL",
            "BALLISTIC_MISSILE",
            "SUPPLY_SOURCE",
            "BOAT",
            "INERT",
            "BRIDGE",
            "LANDMARK_BRIDGE",
            "BRIDGE_TOWER",
        ];
        const GPS_SCRAMBLER_CANDIDATES: [&str; 4] =
            ["SCORE", "VEHICLE", "INFANTRY", "PORTABLE_STRUCTURE"];
        let disallowed = self.is_any_kind_of(&IMMUNE_TO_GPS_SCRAMBLER);
        let candidate = self.is_any_kind_of(&GPS_SCRAMBLER_CANDIDATES);
        let trainable = self.is_trainable;
        for list in self.module_lists_mut() {
            list.retain(|nugget| {
                if nugget.interfaces & interfaces == 0 || !nugget.copied_from_default {
                    return true;
                }
                if nugget.inheritable {
                    nugget.tag != b"ModuleTag_DefaultAutoHealBehavior" || trainable
                } else if nugget.overrideable_by_like_kind {
                    !(nugget.name == name || disallowed || !candidate)
                } else {
                    false
                }
            });
        }
    }

    /// `ThingTemplate::removeModuleInfo`: removes every module with `tag`
    /// (case-sensitive) and returns the name of the last one removed.
    fn remove_module_info(&mut self, tag: &[u8]) -> Option<Vec<u8>> {
        let mut removed = None;
        for list in self.module_lists_mut() {
            list.retain(|nugget| {
                if nugget.tag == tag {
                    removed = Some(nugget.name.clone());
                    false
                } else {
                    true
                }
            });
        }
        removed
    }
}

/// `ThingFactory`: templates in definition order (the original links each
/// new one at the front of its list), found by case-sensitive name. Map
/// overrides are extra templates linked after their master: `find` returns
/// the end of that chain, as object creation does
/// (`reference/ea-Object.cpp:236`), while `m_templateHashMap` keeps naming
/// the master for `newOverride` (`reference/ea-ThingFactory.cpp:169-196`).
#[derive(Debug, Clone)]
pub struct ThingFactory {
    pub templates: Vec<ThingTemplate>,
    pub module_data: Vec<ModuleDataEntry>,
    pub next_template_id: u16,
    /// `m_templateHashMap`: each name's master template.
    index: FastHashMap<Vec<u8>, usize>,
    /// Each name's final override (`Overridable::getFinalOverride`).
    final_index: FastHashMap<Vec<u8>, usize>,
    /// Derived: `final_of[i]` is `final_index[templates[i].name]`, kept in
    /// step by the two functions that change `final_index`, so
    /// [`ThingFactory::resolve`] needs no name hash.
    final_of: Vec<usize>,
    /// Derived: the template indices that share each name.
    members: FastHashMap<Vec<u8>, Vec<usize>>,
}

impl Default for ThingFactory {
    fn default() -> Self {
        Self {
            templates: Vec::new(),
            module_data: Vec::new(),
            next_template_id: 1,
            index: FastHashMap::default(),
            final_index: FastHashMap::default(),
            final_of: Vec::new(),
            members: FastHashMap::default(),
        }
    }
}

impl ThingFactory {
    /// `ThingFactory::findTemplate`, returning the end of the override chain
    /// (the original's callers final-override before use, e.g.
    /// `reference/ea-Object.cpp:236`).
    pub fn find(&self, name: &[u8]) -> Option<&ThingTemplate> {
        self.find_index(name).map(|index| &self.templates[index])
    }

    /// [`ThingFactory::find`], as an index into `templates`.
    pub fn find_index(&self, name: &[u8]) -> Option<usize> {
        self.final_index.get(name).copied()
    }

    /// `ThingFactory::findTemplateInternal`: the master template in
    /// `m_templateHashMap`, before any overrides.
    fn find_master_index(&self, name: &[u8]) -> Option<usize> {
        self.index.get(name).copied()
    }

    /// The final override of a template index (`Overridable::getFinalOverride`).
    /// Creation from an index stored before map.ini must resolve it, as
    /// `Object::Object` does (`reference/ea-Object.cpp:236`).
    pub fn resolve(&self, index: usize) -> usize {
        match self.final_of.get(index) {
            Some(&resolved) => resolved,
            None => {
                let name = &self.templates[index].name;
                self.final_index.get(name).copied().unwrap_or(index)
            }
        }
    }

    /// Makes `index` the final override of `name` in `final_index` and in
    /// the derived `final_of` of every template with that name.
    fn set_final(&mut self, name: &[u8], index: usize) {
        self.final_index.insert(name.to_vec(), index);
        if self.final_of.len() < self.templates.len() {
            self.final_of.resize(self.templates.len(), index);
        }
        let members = self.members.entry(name.to_vec()).or_default();
        members.push(index);
        for &member in members.iter() {
            self.final_of[member] = index;
        }
    }

    /// `ThingFactory::newTemplate`: a copy of `DefaultThingTemplate` (if
    /// defined, marked as copied from it) with the next ID and `name`.
    fn new_template(&mut self, name: &[u8]) -> usize {
        let mut template = match self.find_master_index(DEFAULT_THING_TEMPLATE) {
            Some(index) => {
                let mut copy = self.templates[index].clone();
                copy.set_copied_from_default();
                copy
            }
            None => ThingTemplate::default(),
        };
        template.template_id = self.next_template_id;
        self.next_template_id = self.next_template_id.wrapping_add(1);
        template.name = name.to_vec();
        self.templates.push(template);
        let index = self.templates.len() - 1;
        self.index.insert(name.to_vec(), index);
        self.set_final(name, index);
        index
    }

    /// `ThingFactory::newOverride`: a copy of the final override of `name`,
    /// marked as copied from default and as an override, linked after that
    /// final override. The master list and its hash entry are unchanged.
    fn new_override(&mut self, name: &[u8]) -> usize {
        let child = self
            .final_index
            .get(name)
            .copied()
            .expect("newOverride needs a master template");
        let mut template = self.templates[child].clone();
        template.set_copied_from_default();
        template.mark_as_override();
        self.templates.push(template);
        let index = self.templates.len() - 1;
        self.set_final(name, index);
        index
    }
}

/// `ModuleParseMode`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModuleParseMode {
    Normal,
    AddRemoveReplace,
    Inheritable,
    OverrideableByLikeKind,
}

struct Parse<'r, 's> {
    template: ThingTemplate,
    module_data: &'r mut Vec<ModuleDataEntry>,
    refs: &'r mut ModuleRefs<'s>,
}

fn scan<T>(ini: &mut Ini<'_>, scan: fn(&[u8]) -> Option<T>) -> IniResult<T> {
    ini.scan_token(scan, SEPS)
}

/// `INI::parseUnsignedByte`, `INI::parseUnsignedShort` and the other
/// range-checked scans: out of range is `ERROR_BUG`, reported as invalid
/// data.
fn ranged(ini: &mut Ini<'_>, max: i32) -> IniResult<i32> {
    let value = scan(ini, scan_int)?;
    if !(0..=max).contains(&value) {
        return Err(invalid(ini, format!("{value} is out of range")));
    }
    Ok(value)
}

/// `INI::parseByteSizedIndexList`.
fn byte_index(ini: &mut Ini<'_>, names: &[&str]) -> IniResult<u8> {
    Ok(ini.parse_index_list(names)? as u8)
}

/// The `Weapon`, `Armor` and `DamageFX` lookups: `None` (any case) is
/// nothing and keys nothing; any other name is keyed, found or not.
fn lookup(
    ini: &mut Ini<'_>,
    refs: &mut ModuleRefs<'_>,
    found: fn(&ModuleRefs<'_>, NameKey) -> bool,
) -> IniResult<Option<NameKey>> {
    let name = ini.token(SEPS)?;
    if name.eq_ignore_ascii_case(b"None") {
        return Ok(None);
    }
    let key = refs.name_keys.name_to_key(name);
    Ok(found(refs, key).then_some(key))
}

struct SetParse<'p, 's, T> {
    set: T,
    refs: &'p mut ModuleRefs<'s>,
}

/// `ArmorTemplateSet::parseArmorTemplateSet`, then
/// `ThingTemplate::parseArmorTemplateSet`: a template still holding the
/// default's sets drops them first; the set is added after its `End`.
fn armor_set(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    if parse.template.armor_copied_from_default {
        parse.template.armor_copied_from_default = false;
        parse.template.armor_sets.clear();
    }
    type A<'p, 's> = SetParse<'p, 's, ArmorTemplateSet>;
    fn conditions(ini: &mut Ini<'_>, set: &mut A<'_, '_>) -> IniResult<()> {
        parse_bit_flags(ini, &ARMOR_SET_NAMES, &mut set.set.conditions)
    }
    fn armor(ini: &mut Ini<'_>, set: &mut A<'_, '_>) -> IniResult<()> {
        set.set.armor = lookup(ini, set.refs, |refs, key| {
            refs.armor.templates.contains_key(&key)
        })?;
        Ok(())
    }
    fn damage_fx(ini: &mut Ini<'_>, set: &mut A<'_, '_>) -> IniResult<()> {
        set.set.damage_fx = lookup(ini, set.refs, |refs, key| {
            refs.damage_fxs.damage_fxs.contains_key(&key)
        })?;
        Ok(())
    }
    let mut set = SetParse {
        set: ArmorTemplateSet::default(),
        refs: &mut *parse.refs,
    };
    let fields: [(&[u8], FieldParser<A<'_, '_>>); 3] = [
        (b"Conditions", conditions),
        (b"Armor", armor),
        (b"DamageFX", damage_fx),
    ];
    ini.init_from_ini(&mut set, &fields)?;
    let set = set.set;
    parse.template.armor_sets.push(set);
    Ok(())
}

/// `WeaponTemplateSet::parseWeaponTemplateSet`, then
/// `ThingTemplate::parseWeaponTemplateSet`, as for armor sets.
fn weapon_set(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    if parse.template.weapons_copied_from_default {
        parse.template.weapons_copied_from_default = false;
        parse.template.weapon_sets.clear();
    }
    type W<'p, 's> = SetParse<'p, 's, WeaponTemplateSet>;
    fn conditions(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        parse_bit_flags(ini, &WEAPON_SET_NAMES, &mut set.set.conditions)
    }
    fn slot(ini: &mut Ini<'_>) -> IniResult<usize> {
        ini.parse_index_list(&WEAPON_SLOT_NAMES)
    }
    fn weapon(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        let slot = slot(ini)?;
        let name = ini.token(SEPS)?;
        set.set.weapons[slot] = set.refs.weapons.find(name, set.refs.name_keys);
        Ok(())
    }
    fn auto_choose(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        let slot = slot(ini)?;
        parse_bit_string32(
            ini,
            &COMMAND_SOURCE_MASK_NAMES,
            &mut set.set.auto_choose_sources[slot],
        )
    }
    fn preferred(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        let slot = slot(ini)?;
        parse_bit_flags(ini, &KIND_OF_NAMES, &mut set.set.preferred_against[slot])
    }
    fn share(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        set.set.share_weapon_reload_time = ini.parse_bool()?;
        Ok(())
    }
    fn lock(ini: &mut Ini<'_>, set: &mut W<'_, '_>) -> IniResult<()> {
        set.set.weapon_lock_shared_across_sets = ini.parse_bool()?;
        Ok(())
    }
    let mut set = SetParse {
        set: WeaponTemplateSet::default(),
        refs: &mut *parse.refs,
    };
    let fields: [(&[u8], FieldParser<W<'_, '_>>); 6] = [
        (b"Conditions", conditions),
        (b"Weapon", weapon),
        (b"AutoChooseSources", auto_choose),
        (b"PreferredAgainst", preferred),
        (b"ShareWeaponReloadTime", share),
        (b"WeaponLockSharedAcrossSets", lock),
    ];
    ini.init_from_ini(&mut set, &fields)?;
    let mut set = set.set;
    set.owner = parse.template.name.clone();
    parse.template.weapon_sets.push(set);
    Ok(())
}

/// `ThingTemplate::parsePrerequisites`: `Object = <names>` adds one
/// prerequisite any of whose objects satisfies it; `Science = <name>` adds
/// one science (keyed before checking it exists).
fn prerequisites(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    fn field(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, name: &[u8]) -> IniResult<()> {
        let prerequisite = match name {
            b"Object" => {
                let mut units = vec![ini.token(SEPS)?.to_vec()];
                while let Some(token) = ini.token_or_none(SEPS) {
                    units.push(token.to_vec());
                }
                ProductionPrerequisite {
                    units,
                    sciences: Vec::new(),
                }
            }
            b"Science" => {
                let token = ini.token(SEPS)?.to_vec();
                let science = scan_science(ini, &token, parse.refs.sciences, parse.refs.name_keys)?;
                ProductionPrerequisite {
                    units: Vec::new(),
                    sciences: vec![science],
                }
            }
            _ => return Err(ini.unknown_field(name)),
        };
        parse.template.prerequisites.push(prerequisite);
        Ok(())
    }
    ini.init_from_ini_any(parse, field)
}

/// `ThingTemplate::parsePerUnitSounds`: clears the map, then each line is
/// `<name> = <sound>`; an existing name keeps its sound.
fn per_unit_sounds(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    fn field(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, name: &[u8]) -> IniResult<()> {
        let sound = ini.token(SEPS)?.to_vec();
        parse
            .template
            .per_unit_sounds
            .entry(name.to_vec())
            .or_insert(sound);
        Ok(())
    }
    parse.template.per_unit_sounds.clear();
    ini.init_from_ini_any(parse, field)
}

/// `ThingTemplate::parsePerUnitFX`: as for sounds, with FX lists looked up.
fn per_unit_fx(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    fn field(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, name: &[u8]) -> IniResult<()> {
        let fx = parse.refs.fx_list(ini)?;
        parse
            .template
            .per_unit_fx
            .entry(name.to_vec())
            .or_insert(fx);
        Ok(())
    }
    parse.template.per_unit_fx.clear();
    ini.init_from_ini_any(parse, field)
}

/// Which `parseModuleName` entry a module field uses.
#[derive(Clone, Copy)]
enum ModuleField {
    Behavior,
    Body,
    Draw,
    ClientUpdate,
}

/// `ThingTemplate::parseModuleName`: `<module> <tag>`, then the module's
/// data block. `Body` takes only body modules and `Behavior` none. Modules
/// copied from the default sharing an interface are dropped first; within
/// `ReplaceModule` the new module must be of the replaced kind under a new
/// tag. The tag is keyed after the data is read. Duplicate tags are only
/// checked by debug builds.
fn module(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, field: ModuleField) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let tag = ini.token(SEPS)?.to_vec();
    let module_type = match field {
        ModuleField::Behavior | ModuleField::Body => ModuleType::Behavior,
        ModuleField::Draw => ModuleType::Draw,
        ModuleField::ClientUpdate => ModuleType::ClientUpdate,
    };
    let template = find_module(&name, module_type);
    let interfaces = template.map_or(0, |template| template.interfaces);
    let is_body = interfaces & MODULEINTERFACE_BODY != 0;
    if matches!(field, ModuleField::Body) != is_body {
        let detail = if is_body {
            "a body module outside Body"
        } else {
            "Body needs a body module"
        };
        return Err(invalid(ini, detail));
    }
    let mode = parse.template.module_parse_mode;
    if ini.load_type() == LoadType::CreateOverrides {
        // `parseModuleName`: a map.ini override may only add modules through
        // `AddModule`/`ReplaceModule`; the copied default entries are kept
        // instead of being cleared by interface.
        if mode != ModuleParseMode::AddRemoveReplace {
            return Err(invalid(ini, "modules in an override need AddModule"));
        }
    } else {
        parse
            .template
            .clear_copied_from_default_entries(interfaces, &name);
    }
    if mode == ModuleParseMode::AddRemoveReplace {
        let (replaced_name, replaced_tag) = &parse.template.module_being_replaced;
        if !replaced_name.is_empty() && *replaced_name != name {
            return Err(invalid(ini, "ReplaceModule must keep the module kind"));
        }
        if !replaced_tag.is_empty() && *replaced_tag == tag {
            return Err(invalid(ini, "ReplaceModule needs a new tag"));
        }
    }
    let Some(template) = template else {
        // The original dereferences the null module data it gets.
        let detail = format!("unknown module {}", String::from_utf8_lossy(&name));
        return Err(invalid(ini, detail));
    };
    let Some(read) = data_parser(template.data) else {
        let detail = format!("module {} ({})", template.name, template.data);
        return Err(ini.error(IniErrorKind::NotPorted, detail));
    };
    let data = read(ini, parse.refs)?;
    let tag_key = parse.refs.name_keys.name_to_key(&tag);
    let is_ai = data.is_ai_module_data();
    parse.module_data.push(ModuleDataEntry { tag_key, data });
    let nugget = ModuleNugget {
        name,
        tag,
        data: parse.module_data.len() - 1,
        interfaces,
        copied_from_default: false,
        inheritable: mode == ModuleParseMode::Inheritable,
        overrideable_by_like_kind: mode == ModuleParseMode::OverrideableByLikeKind,
    };
    let data = &*parse.module_data;
    let list = match module_type {
        ModuleType::Behavior => &mut parse.template.behavior_modules,
        ModuleType::Draw => &mut parse.template.draw_modules,
        ModuleType::ClientUpdate => &mut parse.template.client_update_modules,
    };
    if is_ai {
        // `ModuleInfo::clearAiModuleInfo`.
        list.retain(|nugget| !data[nugget.data].data.is_ai_module_data());
    }
    list.push(nugget);
    Ok(())
}

/// `AddModule`, `InheritableModule` and `OverrideableByLikeKind`: the
/// object's own fields up to `End` in `mode`; nesting is invalid. An
/// error leaves the mode set.
fn module_block(
    ini: &mut Ini<'_>,
    parse: &mut Parse<'_, '_>,
    mode: ModuleParseMode,
) -> IniResult<()> {
    if parse.template.module_parse_mode != ModuleParseMode::Normal {
        return Err(invalid(ini, "nested module block"));
    }
    parse.template.module_parse_mode = mode;
    ini.init_from_ini_any(parse, object_field)?;
    parse.template.module_parse_mode = ModuleParseMode::Normal;
    Ok(())
}

/// `RemoveModule <tag>` and `ReplaceModule <tag>`: the tag must name a
/// module; `ReplaceModule` then reads its replacement block.
fn remove_module(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, replace: bool) -> IniResult<()> {
    if parse.template.module_parse_mode != ModuleParseMode::Normal {
        return Err(invalid(ini, "nested module block"));
    }
    parse.template.module_parse_mode = ModuleParseMode::AddRemoveReplace;
    let tag = ini.token(SEPS)?.to_vec();
    let Some(name) = parse.template.remove_module_info(&tag) else {
        let detail = format!("no module tagged {}", String::from_utf8_lossy(&tag));
        return Err(invalid(ini, detail));
    };
    if replace {
        parse.template.module_being_replaced = (name, tag);
        ini.init_from_ini_any(parse, object_field)?;
        parse.template.module_being_replaced = Default::default();
    }
    parse.template.module_parse_mode = ModuleParseMode::Normal;
    Ok(())
}

/// `ThingTemplate::parseMaxSimultaneous`.
fn max_simultaneous(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    if token.eq_ignore_ascii_case(b"DeterminedBySuperweaponRestriction") {
        parse
            .template
            .max_simultaneous_determined_by_superweapon_restriction = true;
        parse.template.max_simultaneous_of_type = 0;
        return Ok(());
    }
    let value = match scan_int(token) {
        Some(value) => value,
        None => return Err(invalid(ini, "cannot scan MaxSimultaneousOfType")),
    };
    if !(0..=65535).contains(&value) {
        return Err(invalid(ini, format!("{value} is out of range")));
    }
    parse.template.max_simultaneous_of_type = value as u16;
    parse
        .template
        .max_simultaneous_determined_by_superweapon_restriction = false;
    Ok(())
}

/// The `GeometryInfo` fields: each scans one token (the original then
/// recomputes the bounding values).
fn geometry(ini: &mut Ini<'_>, geometry: &mut GeometryInfo, field: &[u8]) -> IniResult<()> {
    match field {
        b"Geometry" => geometry.geometry_type = ini.parse_index_list(&GEOMETRY_NAMES)?,
        b"GeometryIsSmall" => geometry.is_small = scan(ini, scan_bool)?,
        b"GeometryHeight" => geometry.height = scan(ini, scan_real)?,
        b"GeometryMajorRadius" => geometry.major_radius = scan(ini, scan_real)?,
        _ => geometry.minor_radius = scan(ini, scan_real)?,
    }
    Ok(())
}

/// `ThingTemplate::parseIntList` for four veterancy levels.
fn int_list(ini: &mut Ini<'_>) -> IniResult<[i32; VETERANCY_NAMES.len()]> {
    let mut values = [0; VETERANCY_NAMES.len()];
    for value in &mut values {
        *value = scan(ini, scan_int)?;
    }
    Ok(values)
}

/// `s_objectFieldParseTable`.
fn object_field(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, field: &[u8]) -> IniResult<()> {
    let t = &mut parse.template;
    match field {
        b"DisplayName" => t.display_name = parse_label(ini)?,
        b"RadarPriority" => t.radar_priority = byte_index(ini, &RADAR_PRIORITY_NAMES)?,
        b"TransportSlotCount" => t.transport_slot_count = ranged(ini, 255)? as u8,
        b"FenceWidth" => t.fence_width = ini.parse_real()?,
        b"FenceXOffset" => t.fence_x_offset = ini.parse_real()?,
        b"IsBridge" => t.is_bridge = ini.parse_bool()?,
        b"ArmorSet" => armor_set(ini, parse)?,
        b"WeaponSet" => weapon_set(ini, parse)?,
        b"VisionRange" => t.vision_range = ini.parse_real()?,
        b"ShroudClearingRange" => t.shroud_clearing_range = ini.parse_real()?,
        b"ShroudRevealToAllRange" => t.shroud_reveal_to_all_range = ini.parse_real()?,
        b"PlacementViewAngle" => t.placement_view_angle = parse_angle_real(ini)?,
        b"FactoryExitWidth" => t.factory_exit_width = ini.parse_real()?,
        b"FactoryExtraBibWidth" => t.factory_extra_bib_width = ini.parse_real()?,
        b"SkillPointValue" => t.skill_point_values = int_list(ini)?,
        b"ExperienceValue" => t.experience_values = int_list(ini)?,
        b"ExperienceRequired" => t.experience_required = int_list(ini)?,
        b"IsTrainable" => t.is_trainable = ini.parse_bool()?,
        b"EnterGuard" => t.enter_guard = ini.parse_bool()?,
        b"HijackGuard" => t.hijack_guard = ini.parse_bool()?,
        b"Side" => t.side = ini.ascii_string(),
        b"Prerequisites" => prerequisites(ini, parse)?,
        b"Buildable" => t.buildable = byte_index(ini, &BUILDABLE_STATUS_NAMES)?,
        b"BuildCost" => t.build_cost = ranged(ini, 65535)? as u16,
        b"BuildTime" => t.build_time = ini.parse_real()?,
        b"RefundValue" => t.refund_value = ranged(ini, 65535)? as u16,
        b"BuildCompletion" => t.build_completion = byte_index(ini, &BUILD_COMPLETION_NAMES)?,
        b"EnergyProduction" => t.energy_production = ini.parse_int()?,
        b"EnergyBonus" => t.energy_bonus = ini.parse_int()?,
        b"IsForbidden" => t.is_forbidden = ini.parse_bool()?,
        b"IsPrerequisite" => t.is_prerequisite = ini.parse_bool()?,
        b"DisplayColor" => t.display_color = parse_color_int(ini)?,
        b"EditorSorting" => t.editor_sorting = byte_index(ini, &EDITOR_SORTING_NAMES)?,
        b"KindOf" => parse_bit_flags(ini, &KIND_OF_NAMES, &mut t.kind_of)?,
        b"CommandSet" => t.command_set = ini.ascii_string(),
        b"BuildVariations" => {
            t.build_variations.clear();
            while let Some(token) = ini.token_or_none(SEPS) {
                t.build_variations.push(token.to_vec());
            }
        }
        b"Behavior" => module(ini, parse, ModuleField::Behavior)?,
        b"Body" => module(ini, parse, ModuleField::Body)?,
        b"Draw" => module(ini, parse, ModuleField::Draw)?,
        b"ClientUpdate" => module(ini, parse, ModuleField::ClientUpdate)?,
        b"SelectPortrait" => t.select_portrait = ini.ascii_string(),
        b"ButtonImage" => t.button_image = ini.ascii_string(),
        b"UpgradeCameo1" | b"UpgradeCameo2" | b"UpgradeCameo3" | b"UpgradeCameo4"
        | b"UpgradeCameo5" => {
            t.upgrade_cameos[usize::from(field[12] - b'1')] = ini.ascii_string();
        }
        b"UnitSpecificSounds" => per_unit_sounds(ini, parse)?,
        b"UnitSpecificFX" => per_unit_fx(ini, parse)?,
        b"Scale" => t.asset_scale = ini.parse_real()?,
        b"Geometry"
        | b"GeometryMajorRadius"
        | b"GeometryMinorRadius"
        | b"GeometryHeight"
        | b"GeometryIsSmall" => geometry(ini, &mut t.geometry, field)?,
        b"Shadow" => {
            let mut bits = 0;
            parse_bit_string32(ini, &SHADOW_NAMES, &mut bits)?;
            if bits & 0xffff_ff00 != 0 {
                return Err(invalid(ini, "shadow bits out of range"));
            }
            t.shadow_type = bits as u8;
        }
        b"ShadowSizeX" => t.shadow_size_x = ini.parse_real()?,
        b"ShadowSizeY" => t.shadow_size_y = ini.parse_real()?,
        b"ShadowOffsetX" => t.shadow_offset_x = ini.parse_real()?,
        b"ShadowOffsetY" => t.shadow_offset_y = ini.parse_real()?,
        b"ShadowTexture" => t.shadow_texture = ini.ascii_string(),
        b"OcclusionDelay" => t.occlusion_delay = parse_duration_unsigned_int(ini)?,
        b"AddModule" => module_block(ini, parse, ModuleParseMode::AddRemoveReplace)?,
        b"RemoveModule" => remove_module(ini, parse, false)?,
        b"ReplaceModule" => remove_module(ini, parse, true)?,
        b"InheritableModule" => module_block(ini, parse, ModuleParseMode::Inheritable)?,
        b"OverrideableByLikeKind" => {
            module_block(ini, parse, ModuleParseMode::OverrideableByLikeKind)?
        }
        // `AIUpdateModuleData::parseLocomotorSet` on the first behavior
        // module with AI data (`friend_getAIModuleInfo`). Copied
        // templates share module data, as the original's pointers do.
        b"Locomotor" => {
            let ai = t
                .behavior_modules
                .iter()
                .find(|nugget| parse.module_data[nugget.data].data.is_ai_module_data());
            let Some(index) = ai.map(|nugget| nugget.data) else {
                return Err(invalid(ini, "Locomotor without an AIUpdate module"));
            };
            let ai = parse.module_data[index]
                .data
                .ai_update_mut()
                .expect("AI data");
            ai.parse_locomotor_set(ini, parse.refs)?;
        }
        b"InstanceScaleFuzziness" => t.instance_scale_fuzziness = ini.parse_real()?,
        b"StructureRubbleHeight" => t.structure_rubble_height = ranged(ini, 255)? as u8,
        b"ThreatValue" => t.threat_value = ranged(ini, 65535)? as u16,
        b"MaxSimultaneousOfType" => max_simultaneous(ini, parse)?,
        b"MaxSimultaneousLinkKey" => {
            let name = ini.token(SEPS)?;
            t.max_simultaneous_link_key = parse.refs.name_keys.name_to_key(name);
        }
        b"CrusherLevel" => t.crusher_level = ranged(ini, 255)? as u8,
        b"CrushableLevel" => t.crushable_level = ranged(ini, 255)? as u8,
        _ => match AUDIO_FIELD_NAMES
            .iter()
            .position(|name| name.as_bytes() == field)
        {
            // `INI::parseDynamicAudioEventRTS`: `NoSound` (any case) clears
            // the sound. The audio lookup it then makes keys nothing.
            Some(index) => {
                let token = ini.token(SEPS)?;
                t.audio[index] = (!token.eq_ignore_ascii_case(b"NoSound")).then(|| token.to_vec());
            }
            None => return Err(ini.unknown_field(field)),
        },
    }
    Ok(())
}

/// `s_objectReskinFieldParseTable`: draw modules, geometry, fences and the
/// simultaneous-build limits.
fn reskin_field(ini: &mut Ini<'_>, parse: &mut Parse<'_, '_>, field: &[u8]) -> IniResult<()> {
    const RESKIN_FIELDS: [&[u8]; 10] = [
        b"Draw",
        b"Geometry",
        b"GeometryMajorRadius",
        b"GeometryMinorRadius",
        b"GeometryHeight",
        b"GeometryIsSmall",
        b"FenceWidth",
        b"FenceXOffset",
        b"MaxSimultaneousOfType",
        b"MaxSimultaneousLinkKey",
    ];
    if !RESKIN_FIELDS.contains(&field) {
        return Err(ini.unknown_field(field));
    }
    object_field(ini, parse, field)
}

/// `ThingFactory::parseObjectDefinition` for `Object <name>` and, with
/// `reskin_from`, `ObjectReskin <name> <source>`. A new template is a copy
/// of `DefaultThingTemplate` stored before its block is read, so a failed
/// block keeps it as read so far. Defining a name again reads over the
/// stored template (a debug-build assertion only). With
/// `INI_LOAD_CREATE_OVERRIDES`, an existing name gets a new template copied
/// from its final override and linked after it (`newOverride`), while a new
/// name is created and marked as an override. A reskin copies its source
/// (which must already be defined) except name and ID, and reads only the
/// reskin fields. `validate` runs after a successful block.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    factory: &mut ThingFactory,
    refs: &mut ModuleRefs<'_>,
    reskin: bool,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let reskin_from = if reskin {
        Some(ini.token(SEPS)?.to_vec())
    } else {
        None
    };
    let is_override = ini.load_type() == LoadType::CreateOverrides;
    let index = match factory.find_master_index(&name) {
        Some(_) if is_override => factory.new_override(&name),
        Some(index) => index,
        None => {
            let index = factory.new_template(&name);
            if is_override {
                factory.templates[index].mark_as_override();
            }
            index
        }
    };
    let source = match &reskin_from {
        // `parseObjectDefinition` looks the reskin source up with
        // `findTemplate` (the master, before any overrides).
        Some(from) => match factory
            .find_master_index(from)
            .map(|index| factory.templates[index].clone())
        {
            Some(source) => Some(source),
            None => {
                let detail = format!(
                    "ObjectReskin {} before its source {}",
                    String::from_utf8_lossy(&name),
                    String::from_utf8_lossy(from)
                );
                return Err(invalid(ini, detail));
            }
        },
        None => None,
    };
    let mut template = std::mem::take(&mut factory.templates[index]);
    if let Some(source) = source {
        // `ThingTemplate::copyFrom` keeps the name and ID.
        let (name, template_id) = (template.name, template.template_id);
        template = source;
        template.name = name;
        template.template_id = template_id;
        template.set_copied_from_default();
        template.reskinned_from = reskin_from;
    }
    let mut parse = Parse {
        template,
        module_data: &mut factory.module_data,
        refs,
    };
    let field = if reskin { reskin_field } else { object_field };
    let result = ini.init_from_ini_any(&mut parse, field);
    let mut template = parse.template;
    if result.is_ok() {
        template.validate();
    }
    factory.templates[index] = template;
    result
}
