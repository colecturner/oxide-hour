// Based on EA's W3DModelDraw.cpp and .h, rendobj.h (TheAnimModeNames),
// ModelState.h, BitFlags.cpp, GameLOD.cpp, W3DTankDraw.cpp and .h,
// W3DTruckDraw.cpp and .h, W3DTankTruckDraw.cpp and .h,
// W3DOverlordTankDraw.cpp and .h, W3DOverlordTruckDraw.cpp and .h,
// W3DOverlordAircraftDraw.cpp and .h, W3DPoliceCarDraw.cpp,
// W3DDependencyModelDraw.cpp and .h, W3DScienceModelDraw.cpp and .h,
// W3DSupplyDraw.cpp and .h, W3DPropDraw.cpp and .h, W3DLaserDraw.cpp and .h,
// W3DProjectileStreamDraw.cpp and .h and W3DTreeDraw.cpp and .h; see
// reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! Draw module data: the models, condition states and animations an
//! object is drawn with.
use super::{particle_system, ModuleRefs};
use crate::color::{parse_color_int, Color};
use crate::fields::{
    parse_angle_real, parse_bit_flags, parse_bit_string32, parse_duration_unsigned_int,
    parse_positive_non_zero_real, parse_velocity_real, scan_or_invalid,
};
use crate::ocl::{STATIC_GAME_LOD_NAMES, WEAPON_SLOT_NAMES};
use crate::science::{scan_science, ScienceType, SCIENCE_INVALID};
use iron_dunes_core::name_key::{NameKey, NAMEKEY_INVALID};
use iron_dunes_formats::ini::{scan_int, scan_real, Ini, IniErrorKind, IniResult, SEPS};
use std::collections::BTreeMap;

/// `ModelConditionFlags::s_bitNameList` (`ALLOW_SURRENDER` is not
/// defined).
pub const MODEL_CONDITION_NAMES: [&str; 117] = [
    "TOPPLED",
    "FRONTCRUSHED",
    "BACKCRUSHED",
    "DAMAGED",
    "REALLYDAMAGED",
    "RUBBLE",
    "SPECIAL_DAMAGED",
    "NIGHT",
    "SNOW",
    "PARACHUTING",
    "GARRISONED",
    "ENEMYNEAR",
    "WEAPONSET_VETERAN",
    "WEAPONSET_ELITE",
    "WEAPONSET_HERO",
    "WEAPONSET_CRATEUPGRADE_ONE",
    "WEAPONSET_CRATEUPGRADE_TWO",
    "WEAPONSET_PLAYER_UPGRADE",
    "DOOR_1_OPENING",
    "DOOR_1_CLOSING",
    "DOOR_1_WAITING_OPEN",
    "DOOR_1_WAITING_TO_CLOSE",
    "DOOR_2_OPENING",
    "DOOR_2_CLOSING",
    "DOOR_2_WAITING_OPEN",
    "DOOR_2_WAITING_TO_CLOSE",
    "DOOR_3_OPENING",
    "DOOR_3_CLOSING",
    "DOOR_3_WAITING_OPEN",
    "DOOR_3_WAITING_TO_CLOSE",
    "DOOR_4_OPENING",
    "DOOR_4_CLOSING",
    "DOOR_4_WAITING_OPEN",
    "DOOR_4_WAITING_TO_CLOSE",
    "ATTACKING",
    "PREATTACK_A",
    "FIRING_A",
    "BETWEEN_FIRING_SHOTS_A",
    "RELOADING_A",
    "PREATTACK_B",
    "FIRING_B",
    "BETWEEN_FIRING_SHOTS_B",
    "RELOADING_B",
    "PREATTACK_C",
    "FIRING_C",
    "BETWEEN_FIRING_SHOTS_C",
    "RELOADING_C",
    "TURRET_ROTATE",
    "POST_COLLAPSE",
    "MOVING",
    "DYING",
    "AWAITING_CONSTRUCTION",
    "PARTIALLY_CONSTRUCTED",
    "ACTIVELY_BEING_CONSTRUCTED",
    "PRONE",
    "FREEFALL",
    "ACTIVELY_CONSTRUCTING",
    "CONSTRUCTION_COMPLETE",
    "RADAR_EXTENDING",
    "RADAR_UPGRADED",
    "PANICKING",
    "AFLAME",
    "SMOLDERING",
    "BURNED",
    "DOCKING",
    "DOCKING_BEGINNING",
    "DOCKING_ACTIVE",
    "DOCKING_ENDING",
    "CARRYING",
    "FLOODED",
    "LOADED",
    "JETAFTERBURNER",
    "JETEXHAUST",
    "PACKING",
    "UNPACKING",
    "DEPLOYED",
    "OVER_WATER",
    "POWER_PLANT_UPGRADED",
    "CLIMBING",
    "SOLD",
    "RAPPELLING",
    "ARMED",
    "POWER_PLANT_UPGRADING",
    "SPECIAL_CHEERING",
    "CONTINUOUS_FIRE_SLOW",
    "CONTINUOUS_FIRE_MEAN",
    "CONTINUOUS_FIRE_FAST",
    "RAISING_FLAG",
    "CAPTURED",
    "EXPLODED_FLAILING",
    "EXPLODED_BOUNCING",
    "SPLATTED",
    "USING_WEAPON_A",
    "USING_WEAPON_B",
    "USING_WEAPON_C",
    "PREORDER",
    "CENTER_TO_LEFT",
    "LEFT_TO_CENTER",
    "CENTER_TO_RIGHT",
    "RIGHT_TO_CENTER",
    "RIDER1",
    "RIDER2",
    "RIDER3",
    "RIDER4",
    "RIDER5",
    "RIDER6",
    "RIDER7",
    "RIDER8",
    "STUNNED_FLAILING",
    "STUNNED",
    "SECOND_LIFE",
    "JAMMED",
    "ARMORSET_CRATEUPGRADE_ONE",
    "ARMORSET_CRATEUPGRADE_TWO",
    "USER_1",
    "USER_2",
    "DISGUISED",
];
/// `TheAnimModeNames` (`RenderObjClass::AnimMode`).
pub const ANIM_MODE_NAMES: [&str; 6] = [
    "MANUAL",
    "LOOP",
    "ONCE",
    "LOOP_PINGPONG",
    "LOOP_BACKWARDS",
    "ONCE_BACKWARDS",
];
/// `ANIM_MODE_ONCE`.
pub const ANIM_MODE_ONCE: usize = 2;
/// `ANIM_MODE_ONCE_BACKWARDS`.
pub const ANIM_MODE_ONCE_BACKWARDS: usize = 5;

/// `ACBitsNames`, the condition state `Flags`.
pub const AC_BITS_NAMES: [&str; 10] = [
    "RANDOMSTART",
    "START_FRAME_FIRST",
    "START_FRAME_LAST",
    "ADJUST_HEIGHT_BY_CONSTRUCTION_PERCENT",
    "PRISTINE_BONE_POS_IN_FINAL_FRAME",
    "MAINTAIN_FRAME_ACROSS_STATES",
    "RESTART_ANIM_WHEN_COMPLETE",
    "MAINTAIN_FRAME_ACROSS_STATES2",
    "MAINTAIN_FRAME_ACROSS_STATES3",
    "MAINTAIN_FRAME_ACROSS_STATES4",
];

/// `INIReadFlagsType` bits: the state's animations were copied from the
/// default state, and which kinds of animation it read.
pub const ANIMS_COPIED_FROM_DEFAULT_STATE: u32 = 1 << 0;
pub const GOT_NONIDLE_ANIMS: u32 = 1 << 1;
pub const GOT_IDLE_ANIMS: u32 = 1 << 2;

/// `W3DAnimationInfo` as read; the animation itself loads later.
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationInfo {
    /// Lowercase.
    pub name: Vec<u8>,
    pub is_idle: bool,
    pub distance_covered: f32,
}

/// `ModelConditionInfo::HideShowSubObjInfo`.
#[derive(Debug, Clone, PartialEq)]
pub struct HideShowSubObject {
    /// Lowercase.
    pub name: Vec<u8>,
    pub hide: bool,
}

/// `ParticleSysBoneInfo`: a bone and the particle system attached to it,
/// both kept by name.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSysBone {
    /// Lowercase.
    pub bone: Vec<u8>,
    pub particle_system: Vec<u8>,
}

/// `ModelConditionInfo::TurretInfo`, the parts read from INI.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TurretInfo {
    pub angle_key: NameKey,
    pub pitch_key: NameKey,
    /// Radians.
    pub art_angle: f32,
    pub art_pitch: f32,
}

impl Default for TurretInfo {
    fn default() -> Self {
        Self {
            angle_key: NAMEKEY_INVALID,
            pitch_key: NAMEKEY_INVALID,
            art_angle: 0.0,
            art_pitch: 0.0,
        }
    }
}

/// `ModelConditionInfo`: one condition or transition state.
#[derive(Debug, Clone, PartialEq)]
pub struct ModelConditionInfo {
    /// The condition sets selecting this state, bits indexed by
    /// [`MODEL_CONDITION_NAMES`]; aliases add more.
    pub conditions_yes: Vec<u128>,
    /// Lowercase; `None` is empty.
    pub model_name: Vec<u8>,
    pub hide_show: Vec<HideShowSubObject>,
    /// Lowercase bone names other modules may ask for, in the order the
    /// bone fields added them.
    pub public_bones: Vec<Vec<u8>>,
    /// One per [`WEAPON_SLOT_NAMES`], lowercase; `None` is empty.
    pub weapon_fire_fx_bone: [Vec<u8>; 3],
    pub weapon_recoil_bone: [Vec<u8>; 3],
    pub weapon_muzzle_flash: [Vec<u8>; 3],
    pub weapon_launch_bone: [Vec<u8>; 3],
    pub weapon_hide_show_bone: [Vec<u8>; 3],
    pub animations: Vec<AnimationInfo>,
    pub transition_key: NameKey,
    pub allow_to_finish_key: NameKey,
    /// Bits indexed by [`AC_BITS_NAMES`].
    pub flags: u32,
    /// [`ANIMS_COPIED_FROM_DEFAULT_STATE`] and the other read flags.
    pub ini_read_flags: u32,
    /// An index into [`ANIM_MODE_NAMES`].
    pub mode: usize,
    pub particle_sys_bones: Vec<ParticleSysBone>,
    /// `buildTransitionSig`: the source state's key in the high 32 bits,
    /// the destination's in the low; 0 for condition states.
    pub transition_sig: u64,
    pub anim_min_speed_factor: f32,
    pub anim_max_speed_factor: f32,
    /// `MAX_TURRETS`: `Turret...` and `AltTurret...`.
    pub turrets: [TurretInfo; 2],
    /// `HAS_PROJECTILE_BONES`: some weapon launch bone is named.
    pub has_projectile_bones: bool,
}

impl Default for ModelConditionInfo {
    fn default() -> Self {
        Self {
            conditions_yes: Vec::new(),
            model_name: Vec::new(),
            hide_show: Vec::new(),
            public_bones: Vec::new(),
            weapon_fire_fx_bone: Default::default(),
            weapon_recoil_bone: Default::default(),
            weapon_muzzle_flash: Default::default(),
            weapon_launch_bone: Default::default(),
            weapon_hide_show_bone: Default::default(),
            animations: Vec::new(),
            transition_key: NAMEKEY_INVALID,
            allow_to_finish_key: NAMEKEY_INVALID,
            flags: 0,
            ini_read_flags: 0,
            mode: ANIM_MODE_ONCE,
            particle_sys_bones: Vec::new(),
            transition_sig: 0,
            anim_min_speed_factor: 1.0,
            anim_max_speed_factor: 1.0,
            turrets: [TurretInfo::default(); 2],
            has_projectile_bones: false,
        }
    }
}

impl ModelConditionInfo {
    /// `ModelConditionInfo::addPublicBone`: lowercase, once each; empty and
    /// `None` add nothing.
    fn add_public_bone(&mut self, bone: &[u8]) {
        if bone.is_empty() || bone.eq_ignore_ascii_case(b"None") {
            return;
        }
        let bone = bone.to_ascii_lowercase();
        if !self.public_bones.contains(&bone) {
            self.public_bones.push(bone);
        }
    }
}

/// `W3DModelDrawModuleData`, which `W3DModelDraw` and
/// `W3DOverlordAircraftDraw` read. The match tables and caches the original
/// fills while drawing are not kept.
#[derive(Debug, Clone, PartialEq)]
pub struct W3DModelDrawModuleData {
    pub condition_states: Vec<ModelConditionInfo>,
    /// Transition states by signature; a later one replaces an earlier.
    pub transition_map: BTreeMap<u64, ModelConditionInfo>,
    pub extra_public_bones: Vec<Vec<u8>>,
    /// Lowercase.
    pub track_file: Vec<u8>,
    pub attach_to_drawable_bone: Vec<u8>,
    /// The index of `DefaultConditionState` in `condition_states`.
    pub default_state: Option<usize>,
    /// Bits indexed by [`WEAPON_SLOT_NAMES`].
    pub projectile_bone_feedback_enabled_slots: u32,
    /// Per frame when read; the default is not converted.
    pub initial_recoil: f32,
    pub max_recoil: f32,
    pub recoil_damping: f32,
    pub recoil_settle: f32,
    /// An index into [`STATIC_GAME_LOD_NAMES`].
    pub min_lod_required: usize,
    /// Bits indexed by [`MODEL_CONDITION_NAMES`].
    pub ignore_condition_states: u128,
    pub ok_to_change_model_color: bool,
    pub animations_require_power: bool,
    pub particles_attached_to_animated_bones: bool,
    pub receives_dynamic_lights: bool,
}

impl Default for W3DModelDrawModuleData {
    fn default() -> Self {
        Self {
            condition_states: Vec::new(),
            transition_map: BTreeMap::new(),
            extra_public_bones: Vec::new(),
            track_file: Vec::new(),
            attach_to_drawable_bone: Vec::new(),
            default_state: None,
            projectile_bone_feedback_enabled_slots: 0,
            initial_recoil: 2.0,
            max_recoil: 3.0,
            recoil_damping: 0.4,
            recoil_settle: 0.065,
            min_lod_required: 0,
            ignore_condition_states: 0,
            ok_to_change_model_color: false,
            animations_require_power: true,
            particles_attached_to_animated_bones: false,
            receives_dynamic_lights: true,
        }
    }
}

fn invalid(ini: &Ini<'_>, detail: &str) -> iron_dunes_formats::ini::IniError {
    ini.error(IniErrorKind::InvalidData, detail)
}

/// `parseAsciiStringLC`: `INI::getNextAsciiString`, lowercased.
fn ascii_string_lc(ini: &mut Ini<'_>) -> Vec<u8> {
    ini.ascii_string().to_ascii_lowercase()
}

/// `ParseCondStateType`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CondState {
    Normal,
    Default,
    Transition,
    Alias,
}

/// `doesStateExist`: some state already has exactly these conditions.
fn state_exists(states: &[ModelConditionInfo], conditions: u128) -> bool {
    states
        .iter()
        .any(|state| state.conditions_yes.contains(&conditions))
}

/// `W3DModelDrawModuleData::parseConditionState`. A default state must
/// come first and only once, with nothing after its name; a normal or
/// transition state starts as a copy of it (its animations marked as
/// copied, so the first `Animation` replaces them). Without a default, the
/// first state must be for no conditions. Conditions may not repeat a
/// state's, use ignored bits, or be empty beside a default. An alias adds
/// conditions to the previous state and reads no block. After the block,
/// a model name is required (`None` is no model), idle and normal
/// animations do not mix, and idle animations and transitions play
/// `ONCE` or `ONCE_BACKWARDS`; transitions take no keys. Transition names
/// are lowercased and keyed, source first.
fn condition_state(
    ini: &mut Ini<'_>,
    data: &mut W3DModelDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    kind: CondState,
) -> IniResult<()> {
    let mut info = ModelConditionInfo::default();
    match kind {
        CondState::Default => {
            if data.default_state.is_some() {
                return Err(invalid(ini, "a second DefaultConditionState"));
            }
            if ini.token_or_none(SEPS).is_some() {
                return Err(invalid(ini, "DefaultConditionState takes no conditions"));
            }
            if !data.condition_states.is_empty() {
                return Err(invalid(ini, "DefaultConditionState must come first"));
            }
            data.default_state = Some(data.condition_states.len());
            info.conditions_yes = vec![0];
        }
        CondState::Transition => {
            let first = ini.token(SEPS)?.to_ascii_lowercase();
            let second = ini.token(SEPS)?.to_ascii_lowercase();
            let first_key = refs.name_keys.name_to_key(&first);
            let second_key = refs.name_keys.name_to_key(&second);
            if first_key == second_key {
                return Err(invalid(ini, "a transition between identical states"));
            }
            if let Some(default) = data.default_state {
                info = data.condition_states[default].clone();
                info.ini_read_flags |= ANIMS_COPIED_FROM_DEFAULT_STATE;
                info.transition_key = NAMEKEY_INVALID;
                info.allow_to_finish_key = NAMEKEY_INVALID;
            }
            info.transition_sig = (u64::from(first_key) << 32) | u64::from(second_key);
        }
        CondState::Alias => {
            if data.condition_states.is_empty() {
                return Err(invalid(ini, "AliasConditionState without a state"));
            }
            let mut conditions = 0;
            parse_bit_flags(ini, &MODEL_CONDITION_NAMES, &mut conditions)?;
            if conditions & data.ignore_condition_states != 0 {
                return Err(invalid(ini, "conditions in IgnoreConditionStates"));
            }
            if state_exists(&data.condition_states, conditions) {
                return Err(invalid(ini, "duplicate condition state"));
            }
            if conditions == 0 && data.default_state.is_some() {
                return Err(invalid(ini, "a NONE state beside DefaultConditionState"));
            }
            let previous = data.condition_states.last_mut().expect("checked above");
            previous.conditions_yes.push(conditions);
            return Ok(());
        }
        CondState::Normal => {
            if let Some(default) = data.default_state {
                info = data.condition_states[default].clone();
                info.ini_read_flags |= ANIMS_COPIED_FROM_DEFAULT_STATE;
                info.conditions_yes.clear();
            }
            let mut conditions = 0;
            parse_bit_flags(ini, &MODEL_CONDITION_NAMES, &mut conditions)?;
            if conditions & data.ignore_condition_states != 0 {
                return Err(invalid(ini, "conditions in IgnoreConditionStates"));
            }
            if data.default_state.is_none() && data.condition_states.is_empty() && conditions != 0 {
                return Err(invalid(ini, "the first ConditionState must be NONE"));
            }
            if conditions == 0 && data.default_state.is_some() {
                return Err(invalid(ini, "a NONE state beside DefaultConditionState"));
            }
            if state_exists(&data.condition_states, conditions) {
                return Err(invalid(ini, "duplicate condition state"));
            }
            info.conditions_yes = vec![conditions];
        }
    }
    let mut state = State { info, refs };
    ini.init_from_ini_any(&mut state, state_field)?;
    let mut info = state.info;
    if info.model_name.is_empty() {
        return Err(invalid(ini, "a state without a model"));
    }
    if info.model_name.eq_ignore_ascii_case(b"None") {
        info.model_name.clear();
    }
    let once = matches!(info.mode, ANIM_MODE_ONCE | ANIM_MODE_ONCE_BACKWARDS);
    let idle = info.ini_read_flags & GOT_IDLE_ANIMS != 0;
    if idle && info.ini_read_flags & GOT_NONIDLE_ANIMS != 0 {
        return Err(invalid(ini, "both Animation and IdleAnimation"));
    }
    if idle && !once {
        return Err(invalid(ini, "idle animations must play ONCE"));
    }
    info.has_projectile_bones = info.weapon_launch_bone.iter().any(|bone| !bone.is_empty());
    if kind == CondState::Transition {
        if idle {
            return Err(invalid(ini, "a transition with idle animations"));
        }
        if !once {
            return Err(invalid(ini, "transitions must play ONCE"));
        }
        if info.transition_key != NAMEKEY_INVALID || info.allow_to_finish_key != NAMEKEY_INVALID {
            return Err(invalid(ini, "a transition with transition keys"));
        }
        data.transition_map.insert(info.transition_sig, info);
    } else {
        data.condition_states.push(info);
    }
    Ok(())
}

/// A condition state being read.
struct State<'r, 's> {
    info: ModelConditionInfo,
    refs: &'r mut ModuleRefs<'s>,
}

/// `parseBoneNameKey`: lowercased, added as a public bone, and keyed
/// unless empty or `None`.
fn bone_name_key(ini: &mut Ini<'_>, state: &mut State<'_, '_>) -> IniResult<NameKey> {
    let bone = ini.token(SEPS)?.to_ascii_lowercase();
    state.info.add_public_bone(&bone);
    if bone.is_empty() || bone.eq_ignore_ascii_case(b"None") {
        return Ok(NAMEKEY_INVALID);
    }
    Ok(state.refs.name_keys.name_to_key(&bone))
}

/// `parseWeaponBoneName`: a weapon slot, then a bone (lowercased; `None`
/// is empty), added as a public bone.
fn weapon_bone(
    ini: &mut Ini<'_>,
    info: &mut ModelConditionInfo,
    bones: fn(&mut ModelConditionInfo) -> &mut [Vec<u8>; 3],
) -> IniResult<()> {
    let slot = ini.parse_index_list(&WEAPON_SLOT_NAMES)?;
    let mut bone = ascii_string_lc(ini);
    if bone.eq_ignore_ascii_case(b"None") {
        bone.clear();
    }
    info.add_public_bone(&bone);
    bones(info)[slot] = bone;
    Ok(())
}

/// `parseShowHideSubObject`: lowercased names to the end of the line, each
/// updating every entry of that name (any case) or adding one; `None`
/// clears the list.
fn show_hide(ini: &mut Ini<'_>, list: &mut Vec<HideShowSubObject>, hide: bool) {
    let mut name = ascii_string_lc(ini);
    if name.eq_ignore_ascii_case(b"None") {
        list.clear();
        return;
    }
    while !name.is_empty() {
        let mut found = false;
        for entry in list
            .iter_mut()
            .filter(|entry| entry.name.eq_ignore_ascii_case(&name))
        {
            entry.hide = hide;
            found = true;
        }
        if !found {
            list.push(HideShowSubObject { name, hide });
        }
        name = ascii_string_lc(ini);
    }
}

/// `parseAnimation`: a lowercased name, an optional distance covered and
/// an optional repeat count (at least 1). The first animation of a state
/// copied from the default replaces the copied ones; `None` adds nothing
/// but still counts as read.
fn animation(ini: &mut Ini<'_>, info: &mut ModelConditionInfo, is_idle: bool) -> IniResult<()> {
    let name = ascii_string_lc(ini);
    let distance_covered = match ini.token_or_none(SEPS).map(<[u8]>::to_vec) {
        Some(token) => scan_or_invalid(ini, &token, scan_real)?,
        None => 0.0,
    };
    let times = match ini.token_or_none(SEPS).map(<[u8]>::to_vec) {
        Some(token) => scan_or_invalid(ini, &token, scan_int)?.max(1),
        None => 1,
    };
    if info.ini_read_flags & ANIMS_COPIED_FROM_DEFAULT_STATE != 0 {
        info.ini_read_flags &=
            !(ANIMS_COPIED_FROM_DEFAULT_STATE | GOT_IDLE_ANIMS | GOT_NONIDLE_ANIMS);
        info.animations.clear();
    }
    info.ini_read_flags |= if is_idle {
        GOT_IDLE_ANIMS
    } else {
        GOT_NONIDLE_ANIMS
    };
    if !name.is_empty() && !name.eq_ignore_ascii_case(b"None") {
        let animation = AnimationInfo {
            name,
            is_idle,
            distance_covered,
        };
        for _ in 0..times {
            info.animations.push(animation.clone());
        }
    }
    Ok(())
}

/// The condition state field table (`myFieldParse`).
fn state_field(ini: &mut Ini<'_>, state: &mut State<'_, '_>, field: &[u8]) -> IniResult<()> {
    match field {
        b"Model" => state.info.model_name = ascii_string_lc(ini),
        b"Turret" => state.info.turrets[0].angle_key = bone_name_key(ini, state)?,
        b"TurretArtAngle" => state.info.turrets[0].art_angle = parse_angle_real(ini)?,
        b"TurretPitch" => state.info.turrets[0].pitch_key = bone_name_key(ini, state)?,
        b"TurretArtPitch" => state.info.turrets[0].art_pitch = parse_angle_real(ini)?,
        b"AltTurret" => state.info.turrets[1].angle_key = bone_name_key(ini, state)?,
        b"AltTurretArtAngle" => state.info.turrets[1].art_angle = parse_angle_real(ini)?,
        b"AltTurretPitch" => state.info.turrets[1].pitch_key = bone_name_key(ini, state)?,
        b"AltTurretArtPitch" => state.info.turrets[1].art_pitch = parse_angle_real(ini)?,
        b"ShowSubObject" => show_hide(ini, &mut state.info.hide_show, false),
        b"HideSubObject" => show_hide(ini, &mut state.info.hide_show, true),
        b"WeaponFireFXBone" => weapon_bone(ini, &mut state.info, |i| &mut i.weapon_fire_fx_bone)?,
        b"WeaponRecoilBone" => weapon_bone(ini, &mut state.info, |i| &mut i.weapon_recoil_bone)?,
        b"WeaponMuzzleFlash" => weapon_bone(ini, &mut state.info, |i| &mut i.weapon_muzzle_flash)?,
        b"WeaponLaunchBone" => weapon_bone(ini, &mut state.info, |i| &mut i.weapon_launch_bone)?,
        b"WeaponHideShowBone" => {
            weapon_bone(ini, &mut state.info, |i| &mut i.weapon_hide_show_bone)?
        }
        b"Animation" => animation(ini, &mut state.info, false)?,
        b"IdleAnimation" => animation(ini, &mut state.info, true)?,
        b"AnimationMode" => state.info.mode = ini.parse_index_list(&ANIM_MODE_NAMES)?,
        // `parseLowercaseNameKey`: keyed even when `None`.
        b"TransitionKey" => {
            let name = ini.token(SEPS)?.to_ascii_lowercase();
            state.info.transition_key = state.refs.name_keys.name_to_key(&name);
        }
        b"WaitForStateToFinishIfPossible" => {
            let name = ini.token(SEPS)?.to_ascii_lowercase();
            state.info.allow_to_finish_key = state.refs.name_keys.name_to_key(&name);
        }
        b"Flags" => parse_bit_string32(ini, &AC_BITS_NAMES, &mut state.info.flags)?,
        b"ParticleSysBone" => {
            let bone = ascii_string_lc(ini);
            let particle_system = particle_system(ini)?;
            state.info.particle_sys_bones.push(ParticleSysBone {
                bone,
                particle_system,
            });
        }
        // `parseRealRange`.
        b"AnimationSpeedFactorRange" => {
            let token = ini.token(SEPS)?.to_vec();
            state.info.anim_min_speed_factor = scan_or_invalid(ini, &token, scan_real)?;
            let token = ini.token(SEPS)?.to_vec();
            state.info.anim_max_speed_factor = scan_or_invalid(ini, &token, scan_real)?;
        }
        _ => {
            let detail = format!("unknown field {}", String::from_utf8_lossy(field));
            return Err(ini.error(IniErrorKind::UnknownToken, detail));
        }
    }
    Ok(())
}

/// `W3DModelDrawModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn model_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DModelDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"InitialRecoilSpeed" => data.initial_recoil = parse_velocity_real(ini)?,
        b"MaxRecoilDistance" => data.max_recoil = ini.parse_real()?,
        b"RecoilDamping" => data.recoil_damping = ini.parse_real()?,
        b"RecoilSettleSpeed" => data.recoil_settle = parse_velocity_real(ini)?,
        b"OkToChangeModelColor" => data.ok_to_change_model_color = ini.parse_bool()?,
        b"AnimationsRequirePower" => data.animations_require_power = ini.parse_bool()?,
        b"ParticlesAttachedToAnimatedBones" => {
            data.particles_attached_to_animated_bones = ini.parse_bool()?
        }
        // `INI::parseStaticGameLODLevel`.
        b"MinLODRequired" => {
            data.min_lod_required = ini.parse_index_list(&STATIC_GAME_LOD_NAMES)?
        }
        b"ProjectileBoneFeedbackEnabledSlots" => parse_bit_string32(
            ini,
            &WEAPON_SLOT_NAMES,
            &mut data.projectile_bone_feedback_enabled_slots,
        )?,
        b"DefaultConditionState" => condition_state(ini, data, refs, CondState::Default)?,
        b"ConditionState" => condition_state(ini, data, refs, CondState::Normal)?,
        b"AliasConditionState" => condition_state(ini, data, refs, CondState::Alias)?,
        b"TransitionState" => condition_state(ini, data, refs, CondState::Transition)?,
        b"TrackMarks" => data.track_file = ascii_string_lc(ini),
        // `INI::parseAsciiStringVectorAppend`.
        b"ExtraPublicBone" => {
            while let Some(token) = ini.token_or_none(SEPS) {
                data.extra_public_bones.push(token.to_vec());
            }
        }
        b"AttachToBoneInAnotherModule" => data.attach_to_drawable_bone = ascii_string_lc(ini),
        b"IgnoreConditionStates" => parse_bit_flags(
            ini,
            &MODEL_CONDITION_NAMES,
            &mut data.ignore_condition_states,
        )?,
        b"ReceivesDynamicLights" => data.receives_dynamic_lights = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// Tread fields shared by tank draws.
#[derive(Debug, Clone, PartialEq)]
pub struct TreadData {
    pub debris_name_left: Vec<u8>,
    pub debris_name_right: Vec<u8>,
    /// Per frame.
    pub animation_rate: f32,
    pub pivot_speed_fraction: f32,
    pub drive_speed_fraction: f32,
}

impl Default for TreadData {
    fn default() -> Self {
        Self {
            debris_name_left: b"TrackDebrisDirtLeft".to_vec(),
            debris_name_right: b"TrackDebrisDirtRight".to_vec(),
            animation_rate: 0.0,
            pivot_speed_fraction: 0.6,
            drive_speed_fraction: 0.3,
        }
    }
}

fn tread_field(ini: &mut Ini<'_>, tread: &mut TreadData, field: &[u8]) -> IniResult<bool> {
    match field {
        b"TreadDebrisLeft" => tread.debris_name_left = ini.ascii_string(),
        b"TreadDebrisRight" => tread.debris_name_right = ini.ascii_string(),
        b"TreadAnimationRate" => tread.animation_rate = parse_velocity_real(ini)?,
        b"TreadPivotSpeedFraction" => tread.pivot_speed_fraction = ini.parse_real()?,
        b"TreadDriveSpeedFraction" => tread.drive_speed_fraction = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DTankDrawModuleData`, which `W3DTankDraw` and `W3DOverlordTankDraw`
/// read (the latter's own tread members are never read).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DTankDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub tread: TreadData,
}

/// `W3DTankDrawModuleData`: `W3DModelDrawModuleData`'s tables, then its
/// own.
pub(crate) fn tank_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DTankDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    Ok(model_draw_field(ini, &mut data.model, refs, field)?
        || tread_field(ini, &mut data.tread, field)?)
}

/// Tire and effect fields shared by truck draws; the constructors set
/// none of them.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TireData {
    pub dust_effect_name: Vec<u8>,
    pub dirt_effect_name: Vec<u8>,
    pub powerslide_effect_name: Vec<u8>,
    pub front_left_tire_bone: Vec<u8>,
    pub front_right_tire_bone: Vec<u8>,
    pub rear_left_tire_bone: Vec<u8>,
    pub rear_right_tire_bone: Vec<u8>,
    pub mid_front_left_tire_bone: Vec<u8>,
    pub mid_front_right_tire_bone: Vec<u8>,
    pub mid_rear_left_tire_bone: Vec<u8>,
    pub mid_rear_right_tire_bone: Vec<u8>,
    pub rotation_speed_multiplier: f32,
    pub powerslide_rotation_addition: f32,
}

fn tire_field(ini: &mut Ini<'_>, tires: &mut TireData, field: &[u8]) -> IniResult<bool> {
    let name = match field {
        b"Dust" => &mut tires.dust_effect_name,
        b"DirtSpray" => &mut tires.dirt_effect_name,
        b"PowerslideSpray" => &mut tires.powerslide_effect_name,
        b"LeftFrontTireBone" => &mut tires.front_left_tire_bone,
        b"RightFrontTireBone" => &mut tires.front_right_tire_bone,
        b"LeftRearTireBone" => &mut tires.rear_left_tire_bone,
        b"RightRearTireBone" => &mut tires.rear_right_tire_bone,
        b"MidLeftFrontTireBone" => &mut tires.mid_front_left_tire_bone,
        b"MidRightFrontTireBone" => &mut tires.mid_front_right_tire_bone,
        b"MidLeftRearTireBone" => &mut tires.mid_rear_left_tire_bone,
        b"MidRightRearTireBone" => &mut tires.mid_rear_right_tire_bone,
        b"TireRotationMultiplier" => {
            tires.rotation_speed_multiplier = ini.parse_real()?;
            return Ok(true);
        }
        b"PowerslideRotationAddition" => {
            tires.powerslide_rotation_addition = ini.parse_real()?;
            return Ok(true);
        }
        _ => return Ok(false),
    };
    *name = ini.ascii_string();
    Ok(true)
}

/// `W3DTruckDrawModuleData`, which `W3DTruckDraw`, `W3DPoliceCarDraw` and
/// `W3DOverlordTruckDraw` read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DTruckDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub tires: TireData,
    pub mid_mid_left_tire_bone: Vec<u8>,
    pub mid_mid_right_tire_bone: Vec<u8>,
    pub cab_bone: Vec<u8>,
    pub trailer_bone: Vec<u8>,
    pub cab_rotation_factor: f32,
    pub trailer_rotation_factor: f32,
    pub rotation_damping_factor: f32,
}

/// `W3DTruckDrawModuleData`: `W3DModelDrawModuleData`'s tables, then its
/// own.
pub(crate) fn truck_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DTruckDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if model_draw_field(ini, &mut data.model, refs, field)?
        || tire_field(ini, &mut data.tires, field)?
    {
        return Ok(true);
    }
    match field {
        b"MidLeftMidTireBone" => data.mid_mid_left_tire_bone = ini.ascii_string(),
        b"MidRightMidTireBone" => data.mid_mid_right_tire_bone = ini.ascii_string(),
        b"CabBone" => data.cab_bone = ini.ascii_string(),
        b"TrailerBone" => data.trailer_bone = ini.ascii_string(),
        b"CabRotationMultiplier" => data.cab_rotation_factor = ini.parse_real()?,
        b"TrailerRotationMultiplier" => data.trailer_rotation_factor = ini.parse_real()?,
        b"RotationDamping" => data.rotation_damping_factor = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DTankTruckDrawModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DTankTruckDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub tires: TireData,
    pub tread: TreadData,
}

/// `W3DTankTruckDrawModuleData`: `W3DModelDrawModuleData`'s tables, then
/// its own.
pub(crate) fn tank_truck_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DTankTruckDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    Ok(model_draw_field(ini, &mut data.model, refs, field)?
        || tire_field(ini, &mut data.tires, field)?
        || tread_field(ini, &mut data.tread, field)?)
}

/// `W3DDependencyModelDrawModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DDependencyModelDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub attach_to_drawable_bone_in_container: Vec<u8>,
}

/// `W3DDependencyModelDrawModuleData`: `W3DModelDrawModuleData`'s tables,
/// then its own.
pub(crate) fn dependency_model_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DDependencyModelDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if model_draw_field(ini, &mut data.model, refs, field)? {
        return Ok(true);
    }
    match field {
        b"AttachToBoneInContainer" => {
            data.attach_to_drawable_bone_in_container = ini.ascii_string()
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DScienceModelDrawModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct W3DScienceModelDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub required_science: ScienceType,
}

impl Default for W3DScienceModelDrawModuleData {
    fn default() -> Self {
        Self {
            model: W3DModelDrawModuleData::default(),
            required_science: SCIENCE_INVALID,
        }
    }
}

/// `W3DScienceModelDrawModuleData`: `W3DModelDrawModuleData`'s tables,
/// then `RequiredScience` (`INI::parseScience`: keyed, then required to
/// exist).
pub(crate) fn science_model_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DScienceModelDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if model_draw_field(ini, &mut data.model, refs, field)? {
        return Ok(true);
    }
    match field {
        b"RequiredScience" => {
            let token = ini.owned_token()?;
            data.required_science = scan_science(ini, &token, refs.sciences, refs.name_keys)?;
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DSupplyDrawModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DSupplyDrawModuleData {
    pub model: W3DModelDrawModuleData,
    pub supply_bone_prefix: Vec<u8>,
}

/// `W3DSupplyDrawModuleData`: `W3DModelDrawModuleData`'s tables, then its
/// own.
pub(crate) fn supply_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DSupplyDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    if model_draw_field(ini, &mut data.model, refs, field)? {
        return Ok(true);
    }
    match field {
        b"SupplyBonePrefix" => data.supply_bone_prefix = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DPropDrawModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DPropDrawModuleData {
    pub model_name: Vec<u8>,
}

/// `W3DPropDrawModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn prop_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DPropDrawModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ModelName" => data.model_name = ini.ascii_string(),
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DLaserDrawModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct W3DLaserDrawModuleData {
    pub inner_color: Color,
    pub outer_color: Color,
    pub inner_beam_width: f32,
    pub outer_beam_width: f32,
    pub scroll_rate: f32,
    pub tile: bool,
    pub num_beams: u32,
    /// Frames.
    pub max_intensity_frames: u32,
    pub fade_frames: u32,
    pub texture_name: Vec<u8>,
    pub segments: u32,
    pub arc_height: f32,
    pub segment_overlap_ratio: f32,
    pub tiling_scalar: f32,
}

impl Default for W3DLaserDrawModuleData {
    fn default() -> Self {
        Self {
            inner_color: 0,
            outer_color: 0,
            inner_beam_width: 0.0,
            outer_beam_width: 1.0,
            scroll_rate: 0.0,
            tile: false,
            num_beams: 1,
            max_intensity_frames: 0,
            fade_frames: 0,
            texture_name: Vec::new(),
            segments: 1,
            arc_height: 0.0,
            segment_overlap_ratio: 0.0,
            tiling_scalar: 1.0,
        }
    }
}

/// `W3DLaserDrawModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn laser_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DLaserDrawModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"NumBeams" => data.num_beams = ini.parse_unsigned_int()?,
        b"InnerBeamWidth" => data.inner_beam_width = ini.parse_real()?,
        b"OuterBeamWidth" => data.outer_beam_width = ini.parse_real()?,
        b"InnerColor" => data.inner_color = parse_color_int(ini)?,
        b"OuterColor" => data.outer_color = parse_color_int(ini)?,
        b"MaxIntensityLifetime" => data.max_intensity_frames = parse_duration_unsigned_int(ini)?,
        b"FadeLifetime" => data.fade_frames = parse_duration_unsigned_int(ini)?,
        b"Texture" => data.texture_name = ini.ascii_string(),
        b"ScrollRate" => data.scroll_rate = ini.parse_real()?,
        b"Tile" => data.tile = ini.parse_bool()?,
        b"Segments" => data.segments = ini.parse_unsigned_int()?,
        b"ArcHeight" => data.arc_height = ini.parse_real()?,
        b"SegmentOverlapRatio" => data.segment_overlap_ratio = ini.parse_real()?,
        b"TilingScalar" => data.tiling_scalar = ini.parse_real()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DProjectileStreamDrawModuleData`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct W3DProjectileStreamDrawModuleData {
    pub texture_name: Vec<u8>,
    pub width: f32,
    pub tile_factor: f32,
    pub scroll_rate: f32,
    pub max_segments: i32,
}

/// `W3DProjectileStreamDrawModuleData`: `ModuleData`'s (empty) table, then
/// its own.
pub(crate) fn projectile_stream_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DProjectileStreamDrawModuleData,
    _: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"Texture" => data.texture_name = ini.ascii_string(),
        b"Width" => data.width = ini.parse_real()?,
        b"TileFactor" => data.tile_factor = ini.parse_real()?,
        b"ScrollRate" => data.scroll_rate = ini.parse_real()?,
        b"MaxSegments" => data.max_segments = ini.parse_int()?,
        _ => return Ok(false),
    }
    Ok(true)
}

/// `W3DTreeDrawModuleData`.
#[derive(Debug, Clone, PartialEq)]
pub struct W3DTreeDrawModuleData {
    pub model_name: Vec<u8>,
    pub texture_name: Vec<u8>,
    /// Frames.
    pub frames_to_move_outward: u32,
    pub frames_to_move_inward: u32,
    pub max_outward_movement: f32,
    pub darkening: f32,
    pub topple_fx: Option<NameKey>,
    pub bounce_fx: Option<NameKey>,
    pub stump_name: Vec<u8>,
    pub initial_velocity_percent: f32,
    pub initial_accel_percent: f32,
    pub bounce_velocity_percent: f32,
    pub minimum_topple_speed: f32,
    pub kill_when_toppled: bool,
    pub do_topple: bool,
    pub sink_frames: u32,
    pub sink_distance: f32,
    pub do_shadow: bool,
}

impl Default for W3DTreeDrawModuleData {
    fn default() -> Self {
        Self {
            model_name: Vec::new(),
            texture_name: Vec::new(),
            frames_to_move_outward: 1,
            frames_to_move_inward: 1,
            max_outward_movement: 1.0,
            darkening: 0.0,
            topple_fx: None,
            bounce_fx: None,
            stump_name: Vec::new(),
            initial_velocity_percent: 0.2,
            initial_accel_percent: 0.01,
            bounce_velocity_percent: 0.3,
            minimum_topple_speed: 0.5,
            kill_when_toppled: true,
            do_topple: false,
            sink_frames: 10 * 30,
            sink_distance: 20.0,
            do_shadow: false,
        }
    }
}

/// `W3DTreeDrawModuleData`: `ModuleData`'s (empty) table, then its own.
pub(crate) fn tree_draw_field(
    ini: &mut Ini<'_>,
    data: &mut W3DTreeDrawModuleData,
    refs: &mut ModuleRefs<'_>,
    field: &[u8],
) -> IniResult<bool> {
    match field {
        b"ModelName" => data.model_name = ini.ascii_string(),
        b"TextureName" => data.texture_name = ini.ascii_string(),
        b"MoveOutwardTime" => data.frames_to_move_outward = parse_duration_unsigned_int(ini)?,
        b"MoveInwardTime" => data.frames_to_move_inward = parse_duration_unsigned_int(ini)?,
        b"MoveOutwardDistanceFactor" => data.max_outward_movement = ini.parse_real()?,
        b"DarkeningFactor" => data.darkening = ini.parse_real()?,
        b"ToppleFX" => data.topple_fx = refs.fx_list(ini)?,
        b"BounceFX" => data.bounce_fx = refs.fx_list(ini)?,
        b"StumpName" => data.stump_name = ini.ascii_string(),
        b"KillWhenFinishedToppling" => data.kill_when_toppled = ini.parse_bool()?,
        b"DoTopple" => data.do_topple = ini.parse_bool()?,
        b"InitialVelocityPercent" => data.initial_velocity_percent = ini.parse_percent_to_real()?,
        b"InitialAccelPercent" => data.initial_accel_percent = ini.parse_percent_to_real()?,
        b"BounceVelocityPercent" => data.bounce_velocity_percent = ini.parse_percent_to_real()?,
        b"MinimumToppleSpeed" => data.minimum_topple_speed = parse_positive_non_zero_real(ini)?,
        b"SinkDistance" => data.sink_distance = parse_positive_non_zero_real(ini)?,
        b"SinkTime" => data.sink_frames = parse_duration_unsigned_int(ini)?,
        b"DoShadow" => data.do_shadow = ini.parse_bool()?,
        _ => return Ok(false),
    }
    Ok(true)
}
