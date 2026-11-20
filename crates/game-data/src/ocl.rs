// Based on EA's ObjectCreationList.cpp and .h, DeliverPayloadAIUpdate.cpp and
// .h, WeaponSet.h and GameLOD.cpp; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `ObjectCreationList` blocks: lists of things to create or do ("nuggets")
//! when weapons fire, objects die, powers trigger and so on.
use crate::fields::{
    parse_angle_real, parse_angular_velocity_real, parse_bit_string32, parse_coord3d,
    parse_duration_unsigned_int, parse_positive_non_zero_real, Coord3D,
    SECONDS_PER_LOGICFRAME_REAL,
};
use crate::fx_list::FxListStore;
use crate::radius_decal::{self, RadiusDecalTemplate, SHADOW_NAMES};
use crate::weapon::WeaponStore;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{scan_int, FieldParser, Ini, IniErrorKind, IniResult, SEPS};
use std::collections::BTreeMap;

/// `TheWeaponSlotTypeNamesLookupList`, in `WeaponSlotType` order.
pub const WEAPON_SLOT_NAMES: [&str; 3] = ["PRIMARY", "SECONDARY", "TERTIARY"];

/// `DebrisDispositionNames`, one per bit of `DebrisDisposition`.
pub const DEBRIS_DISPOSITION_NAMES: [&str; 9] = [
    "LIKE_EXISTING",
    "ON_GROUND_ALIGNED",
    "SEND_IT_FLYING",
    "SEND_IT_UP",
    "SEND_IT_OUT",
    "RANDOM_FORCE",
    "FLOATING",
    "INHERIT_VELOCITY",
    "WHIRLING",
];

/// `ON_GROUND_ALIGNED`.
pub const ON_GROUND_ALIGNED: u32 = 0x02;

/// EA's `StaticGameLODNames`, in `StaticGameLODLevel` order. The community
/// tree inserts `VeryHigh` before `Custom`.
pub const STATIC_GAME_LOD_NAMES: [&str; 4] = ["Low", "Medium", "High", "Custom"];

/// `FireWeaponNugget`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FireWeaponNugget {
    /// The weapon as found while parsing.
    pub weapon: Option<NameKey>,
}

/// `AttackNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct AttackNugget {
    pub number_of_shots: i32,
    /// An index into [`WEAPON_SLOT_NAMES`].
    pub weapon_slot: i32,
    pub delivery_decal: RadiusDecalTemplate,
    pub delivery_decal_radius: f32,
}

impl Default for AttackNugget {
    fn default() -> Self {
        Self {
            number_of_shots: 1,
            weapon_slot: 0,
            delivery_decal: RadiusDecalTemplate::default(),
            delivery_decal_radius: 0.0,
        }
    }
}

/// `DeliverPayloadData`: the part `DeliverPayloadAIUpdate` uses.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliverPayloadData {
    pub visible_drop_bone_name: Vec<u8>,
    pub visible_sub_object_name: Vec<u8>,
    pub visible_payload_template_name: Vec<u8>,
    pub dist_to_target: f32,
    pub pre_open_distance: f32,
    pub max_attempts: i32,
    pub drop_offset: Coord3D,
    pub drop_variance: Coord3D,
    /// Frames.
    pub drop_delay: u32,
    pub fire_weapon: bool,
    pub self_destruct_object: bool,
    pub visible_num_bones: i32,
    pub dive_start_distance: f32,
    pub dive_end_distance: f32,
    /// An index into [`WEAPON_SLOT_NAMES`], or -1 for none.
    pub strafing_weapon_slot: i32,
    pub visible_items_dropped_per_interval: i32,
    pub inherit_transport_velocity: bool,
    pub is_parachute_directly: bool,
    /// Radians per frame.
    pub exit_pitch_rate: f32,
    /// The FX list as found while parsing.
    pub strafe_fx: Option<NameKey>,
    pub strafe_length: f32,
    /// The weapon as found while parsing.
    pub visible_payload_weapon_template: Option<NameKey>,
    pub delivery_decal: RadiusDecalTemplate,
    pub delivery_decal_radius: f32,
}

impl Default for DeliverPayloadData {
    fn default() -> Self {
        Self {
            visible_drop_bone_name: Vec::new(),
            visible_sub_object_name: Vec::new(),
            visible_payload_template_name: Vec::new(),
            dist_to_target: 0.0,
            pre_open_distance: 0.0,
            max_attempts: 1,
            drop_offset: Coord3D::default(),
            drop_variance: Coord3D::default(),
            drop_delay: 0,
            fire_weapon: false,
            self_destruct_object: false,
            visible_num_bones: 0,
            dive_start_distance: 0.0,
            dive_end_distance: 0.0,
            strafing_weapon_slot: -1,
            visible_items_dropped_per_interval: 0,
            inherit_transport_velocity: false,
            is_parachute_directly: false,
            exit_pitch_rate: 0.0,
            strafe_fx: None,
            strafe_length: 0.0,
            visible_payload_weapon_template: None,
            delivery_decal: RadiusDecalTemplate::default(),
            delivery_decal_radius: 0.0,
        }
    }
}

/// One `Payload` line.
#[derive(Debug, Clone, PartialEq)]
pub struct Payload {
    pub name: Vec<u8>,
    pub count: i32,
}

/// `DeliverPayloadNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct DeliverPayloadNugget {
    pub transport_name: Vec<u8>,
    pub put_in_container_name: Vec<u8>,
    pub payload: Vec<Payload>,
    pub formation_spacing: f32,
    pub convergence_factor: f32,
    pub error_radius: f32,
    /// Frames.
    pub delay_delivery_frames_max: u32,
    pub formation_size: u32,
    pub start_at_preferred_height: bool,
    pub start_at_max_speed: bool,
    pub data: DeliverPayloadData,
}

impl Default for DeliverPayloadNugget {
    fn default() -> Self {
        Self {
            transport_name: Vec::new(),
            put_in_container_name: Vec::new(),
            payload: Vec::new(),
            formation_spacing: 25.0,
            convergence_factor: 0.0,
            error_radius: 0.0,
            delay_delivery_frames_max: 0,
            formation_size: 1,
            start_at_preferred_height: true,
            start_at_max_speed: false,
            data: DeliverPayloadData::default(),
        }
    }
}

/// `ApplyRandomForceNugget`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ApplyRandomForceNugget {
    /// Radians per frame.
    pub spin_rate: f32,
    pub min_mag: f32,
    pub max_mag: f32,
    /// Radians.
    pub min_pitch: f32,
    pub max_pitch: f32,
}

/// `AnimSet`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AnimSet {
    pub initial: Vec<u8>,
    pub flying: Vec<u8>,
    pub final_: Vec<u8>,
}

/// `GenericObjectCreationNugget`, read by `CreateObject` (object names) and
/// `CreateDebris` (model names), each with its own extra fields.
#[derive(Debug, Clone, PartialEq)]
pub struct GenericNugget {
    pub names: Vec<Vec<u8>>,
    pub put_in_container: Vec<u8>,
    pub anim_sets: Vec<AnimSet>,
    /// The FX list as found while parsing.
    pub fx_final: Option<NameKey>,
    pub particle_sys_name: Vec<u8>,
    pub debris_to_generate: i32,
    pub mass: f32,
    pub extra_bounciness: f32,
    /// Per frame.
    pub extra_friction: f32,
    pub offset: Coord3D,
    /// Bits named by [`DEBRIS_DISPOSITION_NAMES`].
    pub disposition: u32,
    pub disposition_intensity: f32,
    /// Radians per frame; negative means unset.
    pub spin_rate: f32,
    pub yaw_rate: f32,
    pub roll_rate: f32,
    pub pitch_rate: f32,
    pub min_mag: f32,
    pub max_mag: f32,
    pub min_pitch: f32,
    pub max_pitch: f32,
    /// Frames, like the other durations below.
    pub min_frames: u32,
    pub max_frames: u32,
    /// Bits named by [`SHADOW_NAMES`].
    pub shadow_type: u32,
    /// An index into [`STATIC_GAME_LOD_NAMES`].
    pub min_lod_required: usize,
    pub invulnerable_time: u32,
    pub min_health: f32,
    pub max_health: f32,
    pub fade_frames: u32,
    pub fade_sound_name: Vec<u8>,
    pub min_distance_a_formation: f32,
    pub min_distance_b_formation: f32,
    pub max_distance_formation: f32,
    pub object_count: i32,
    /// The `AudioEventRTS` event name; `NoSound` leaves it unchanged.
    pub bounce_sound: Vec<u8>,
    pub requires_live_player: bool,
    pub contain_inside_source_object: bool,
    pub preserve_layer: bool,
    /// True for `CreateObject`, false for `CreateDebris`.
    pub names_are_objects: bool,
    pub ok_to_change_model_color: bool,
    pub orient_in_force_direction: bool,
    pub spread_formation: bool,
    pub fade_in: bool,
    pub fade_out: bool,
    pub ignore_primary_obstacle: bool,
    pub inherits_veterancy: bool,
    pub dies_on_bad_land: bool,
    pub skip_if_significantly_airborne: bool,
}

impl Default for GenericNugget {
    fn default() -> Self {
        Self {
            names: Vec::new(),
            put_in_container: Vec::new(),
            anim_sets: Vec::new(),
            fx_final: None,
            particle_sys_name: Vec::new(),
            debris_to_generate: 1,
            mass: 0.0,
            extra_bounciness: 0.0,
            extra_friction: 0.0,
            offset: Coord3D::default(),
            disposition: ON_GROUND_ALIGNED,
            disposition_intensity: 0.0,
            spin_rate: -1.0,
            yaw_rate: -1.0,
            roll_rate: -1.0,
            pitch_rate: -1.0,
            min_mag: 0.0,
            max_mag: 0.0,
            min_pitch: 0.0,
            max_pitch: 0.0,
            min_frames: 0,
            max_frames: 0,
            shadow_type: 0,
            min_lod_required: 0,
            invulnerable_time: 0,
            min_health: 1.0,
            max_health: 1.0,
            fade_frames: 0,
            fade_sound_name: Vec::new(),
            min_distance_a_formation: 0.0,
            min_distance_b_formation: 0.0,
            max_distance_formation: 0.0,
            object_count: 0,
            bounce_sound: Vec::new(),
            requires_live_player: false,
            contain_inside_source_object: false,
            preserve_layer: true,
            names_are_objects: true,
            ok_to_change_model_color: false,
            orient_in_force_direction: false,
            spread_formation: false,
            fade_in: false,
            fade_out: false,
            ignore_primary_obstacle: false,
            inherits_veterancy: false,
            dies_on_bad_land: false,
            skip_if_significantly_airborne: false,
        }
    }
}

/// One `ObjectCreationNugget`.
#[derive(Debug, Clone, PartialEq)]
pub enum OclNugget {
    /// `CreateObject` or `CreateDebris`.
    Create(GenericNugget),
    ApplyRandomForce(ApplyRandomForceNugget),
    DeliverPayload(DeliverPayloadNugget),
    FireWeapon(FireWeaponNugget),
    Attack(AttackNugget),
}

/// `ObjectCreationList`: nuggets in definition order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ObjectCreationList {
    pub nuggets: Vec<OclNugget>,
}

/// `ObjectCreationListStore`, keyed by the name key of the list's name.
#[derive(Debug, Default, Clone)]
pub struct ObjectCreationListStore {
    pub lists: BTreeMap<NameKey, ObjectCreationList>,
}

impl ObjectCreationListStore {
    /// `findObjectCreationList`: `None` (any case) keys nothing; any other
    /// name is keyed, even when no list has it.
    pub fn find(&self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<NameKey> {
        if name.eq_ignore_ascii_case(b"None") {
            return None;
        }
        let key = name_keys.name_to_key(name);
        self.lists.contains_key(&key).then_some(key)
    }
}

/// The stores that fields look things up in while parsing.
struct Refs<'s> {
    fx_lists: &'s FxListStore,
    weapons: &'s WeaponStore,
    name_keys: &'s mut NameKeyGenerator,
}

impl Refs<'_> {
    /// `INI::parseFXList`.
    fn fx_list(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.fx_lists.find(name, self.name_keys))
    }

    /// `INI::parseWeaponTemplate`.
    fn weapon(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.weapons.find(name, self.name_keys))
    }
}

struct Parse<'s> {
    list: ObjectCreationList,
    refs: Refs<'s>,
}

/// A nugget being read, with the stores its fields may look in.
struct With<'r, 's, T> {
    value: T,
    refs: &'r mut Refs<'s>,
}

/// Reads one nugget's fields up to its `End` (the first table naming a
/// field wins, as with `initFromINIMulti`), then adds it. A nugget whose
/// fields fail is not added.
fn nugget<'p, 's, T>(
    ini: &mut Ini<'_>,
    parse: &'p mut Parse<'s>,
    value: T,
    fields: &[(&[u8], FieldParser<With<'p, 's, T>>)],
    wrap: fn(T) -> OclNugget,
) -> IniResult<()> {
    let mut with = With {
        value,
        refs: &mut parse.refs,
    };
    ini.init_from_ini(&mut with, fields)?;
    parse.list.nuggets.push(wrap(with.value));
    Ok(())
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn weapon_slot(ini: &mut Ini<'_>) -> IniResult<i32> {
    Ok(ini.parse_index_list(&WEAPON_SLOT_NAMES)? as i32)
}

type Fire<'r, 's> = With<'r, 's, FireWeaponNugget>;

fn fire_weapon_field(ini: &mut Ini<'_>, with: &mut Fire<'_, '_>) -> IniResult<()> {
    with.value.weapon = with.refs.weapon(ini)?;
    Ok(())
}

fn fire_weapon(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<Fire<'_, '_>>)] = &[(b"Weapon", fire_weapon_field)];
    nugget(
        ini,
        parse,
        FireWeaponNugget::default(),
        fields,
        OclNugget::FireWeapon,
    )
}

type Attack<'r, 's> = With<'r, 's, AttackNugget>;

field!(
    attack_shots,
    Attack<'_, '_>,
    value.number_of_shots,
    Ini::parse_int
);
field!(attack_slot, Attack<'_, '_>, value.weapon_slot, weapon_slot);
field!(
    attack_decal_radius,
    Attack<'_, '_>,
    value.delivery_decal_radius,
    Ini::parse_real
);

fn attack_decal(ini: &mut Ini<'_>, with: &mut Attack<'_, '_>) -> IniResult<()> {
    radius_decal::parse(ini, &mut with.value.delivery_decal)
}

fn attack(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<Attack<'_, '_>>)] = &[
        (b"NumberOfShots", attack_shots),
        (b"WeaponSlot", attack_slot),
        (b"DeliveryDecal", attack_decal),
        (b"DeliveryDecalRadius", attack_decal_radius),
    ];
    nugget(
        ini,
        parse,
        AttackNugget::default(),
        fields,
        OclNugget::Attack,
    )
}

type Deliver<'r, 's> = With<'r, 's, DeliverPayloadNugget>;

field!(transport, Deliver<'_, '_>, value.transport_name, ascii);
field!(
    preferred_height,
    Deliver<'_, '_>,
    value.start_at_preferred_height,
    Ini::parse_bool
);
field!(
    max_speed,
    Deliver<'_, '_>,
    value.start_at_max_speed,
    Ini::parse_bool
);
field!(
    formation_size,
    Deliver<'_, '_>,
    value.formation_size,
    Ini::parse_unsigned_int
);
field!(
    formation_spacing,
    Deliver<'_, '_>,
    value.formation_spacing,
    Ini::parse_real
);
field!(
    convergence,
    Deliver<'_, '_>,
    value.convergence_factor,
    Ini::parse_real
);
field!(
    error_radius,
    Deliver<'_, '_>,
    value.error_radius,
    Ini::parse_real
);
field!(
    delay_max,
    Deliver<'_, '_>,
    value.delay_delivery_frames_max,
    parse_duration_unsigned_int
);
field!(
    deliver_container,
    Deliver<'_, '_>,
    value.put_in_container_name,
    ascii
);
field!(
    distance,
    Deliver<'_, '_>,
    value.data.dist_to_target,
    Ini::parse_real
);
field!(
    pre_open,
    Deliver<'_, '_>,
    value.data.pre_open_distance,
    Ini::parse_real
);
field!(
    max_attempts,
    Deliver<'_, '_>,
    value.data.max_attempts,
    Ini::parse_int
);
field!(
    drop_delay,
    Deliver<'_, '_>,
    value.data.drop_delay,
    parse_duration_unsigned_int
);
field!(
    drop_offset,
    Deliver<'_, '_>,
    value.data.drop_offset,
    parse_coord3d
);
field!(
    drop_variance,
    Deliver<'_, '_>,
    value.data.drop_variance,
    parse_coord3d
);
field!(
    inherit_velocity,
    Deliver<'_, '_>,
    value.data.inherit_transport_velocity,
    Ini::parse_bool
);
field!(
    exit_pitch,
    Deliver<'_, '_>,
    value.data.exit_pitch_rate,
    parse_angular_velocity_real
);
field!(
    parachute,
    Deliver<'_, '_>,
    value.data.is_parachute_directly,
    Ini::parse_bool
);
field!(
    items_per_interval,
    Deliver<'_, '_>,
    value.data.visible_items_dropped_per_interval,
    Ini::parse_int
);
field!(
    drop_bone,
    Deliver<'_, '_>,
    value.data.visible_drop_bone_name,
    ascii
);
field!(
    sub_object,
    Deliver<'_, '_>,
    value.data.visible_sub_object_name,
    ascii
);
field!(
    num_bones,
    Deliver<'_, '_>,
    value.data.visible_num_bones,
    Ini::parse_int
);
field!(
    visible_payload,
    Deliver<'_, '_>,
    value.data.visible_payload_template_name,
    ascii
);
field!(
    self_destruct,
    Deliver<'_, '_>,
    value.data.self_destruct_object,
    Ini::parse_bool
);
field!(
    deliver_fire,
    Deliver<'_, '_>,
    value.data.fire_weapon,
    Ini::parse_bool
);
field!(
    dive_start,
    Deliver<'_, '_>,
    value.data.dive_start_distance,
    Ini::parse_real
);
field!(
    dive_end,
    Deliver<'_, '_>,
    value.data.dive_end_distance,
    Ini::parse_real
);
field!(
    strafing_slot,
    Deliver<'_, '_>,
    value.data.strafing_weapon_slot,
    weapon_slot
);
field!(
    strafe_length,
    Deliver<'_, '_>,
    value.data.strafe_length,
    Ini::parse_real
);
field!(
    deliver_decal_radius,
    Deliver<'_, '_>,
    value.data.delivery_decal_radius,
    Ini::parse_real
);

/// `DeliverPayloadNugget::parsePayload`: `<name> [count]`, count 1 if
/// absent.
fn payload(ini: &mut Ini<'_>, with: &mut Deliver<'_, '_>) -> IniResult<()> {
    let name = ini.owned_token()?;
    let count = match ini.token_or_none(SEPS) {
        None => 1,
        Some(token) => match scan_int(token) {
            Some(count) => count,
            None => {
                let detail = format!("cannot scan {}", String::from_utf8_lossy(token));
                return Err(ini.error(IniErrorKind::InvalidData, detail));
            }
        },
    };
    with.value.payload.push(Payload { name, count });
    Ok(())
}

fn visible_weapon(ini: &mut Ini<'_>, with: &mut Deliver<'_, '_>) -> IniResult<()> {
    with.value.data.visible_payload_weapon_template = with.refs.weapon(ini)?;
    Ok(())
}

fn strafe_fx(ini: &mut Ini<'_>, with: &mut Deliver<'_, '_>) -> IniResult<()> {
    with.value.data.strafe_fx = with.refs.fx_list(ini)?;
    Ok(())
}

fn deliver_decal(ini: &mut Ini<'_>, with: &mut Deliver<'_, '_>) -> IniResult<()> {
    radius_decal::parse(ini, &mut with.value.data.delivery_decal)
}

fn deliver_payload(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<Deliver<'_, '_>>)] = &[
        (b"Transport", transport),
        (b"StartAtPreferredHeight", preferred_height),
        (b"StartAtMaxSpeed", max_speed),
        (b"FormationSize", formation_size),
        (b"FormationSpacing", formation_spacing),
        (b"WeaponConvergenceFactor", convergence),
        (b"WeaponErrorRadius", error_radius),
        (b"DelayDeliveryMax", delay_max),
        (b"Payload", payload),
        (b"PutInContainer", deliver_container),
        // DeliverPayloadData::getFieldParse
        (b"DeliveryDistance", distance),
        (b"PreOpenDistance", pre_open),
        (b"MaxAttempts", max_attempts),
        (b"DropDelay", drop_delay),
        (b"DropOffset", drop_offset),
        (b"DropVariance", drop_variance),
        (b"InheritTransportVelocity", inherit_velocity),
        (b"ExitPitchRate", exit_pitch),
        (b"ParachuteDirectly", parachute),
        (b"VisibleItemsDroppedPerInterval", items_per_interval),
        (b"VisibleDropBoneBaseName", drop_bone),
        (b"VisibleSubObjectBaseName", sub_object),
        (b"VisibleNumBones", num_bones),
        (b"VisiblePayloadTemplateName", visible_payload),
        (b"VisiblePayloadWeaponTemplate", visible_weapon),
        (b"SelfDestructObject", self_destruct),
        (b"FireWeapon", deliver_fire),
        (b"DiveStartDistance", dive_start),
        (b"DiveEndDistance", dive_end),
        (b"StrafingWeaponSlot", strafing_slot),
        (b"StrafeWeaponFX", strafe_fx),
        (b"StrafeLength", strafe_length),
        (b"DeliveryDecal", deliver_decal),
        (b"DeliveryDecalRadius", deliver_decal_radius),
    ];
    let value = DeliverPayloadNugget::default();
    nugget(ini, parse, value, fields, OclNugget::DeliverPayload)
}

type Force<'r, 's> = With<'r, 's, ApplyRandomForceNugget>;

field!(
    force_spin,
    Force<'_, '_>,
    value.spin_rate,
    parse_angular_velocity_real
);
field!(force_min_mag, Force<'_, '_>, value.min_mag, Ini::parse_real);
field!(force_max_mag, Force<'_, '_>, value.max_mag, Ini::parse_real);
field!(
    force_min_pitch,
    Force<'_, '_>,
    value.min_pitch,
    parse_angle_real
);
field!(
    force_max_pitch,
    Force<'_, '_>,
    value.max_pitch,
    parse_angle_real
);

fn apply_random_force(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<Force<'_, '_>>)] = &[
        (b"SpinRate", force_spin),
        (b"MinForceMagnitude", force_min_mag),
        (b"MaxForceMagnitude", force_max_mag),
        (b"MinForcePitch", force_min_pitch),
        (b"MaxForcePitch", force_max_pitch),
    ];
    let value = ApplyRandomForceNugget::default();
    nugget(ini, parse, value, fields, OclNugget::ApplyRandomForce)
}

type Generic<'r, 's> = With<'r, 's, GenericNugget>;

/// `parseFrictionPerSec`.
fn friction_per_sec(ini: &mut Ini<'_>) -> IniResult<f32> {
    Ok(ini.parse_real()? * SECONDS_PER_LOGICFRAME_REAL)
}

fn disposition(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    let names = &DEBRIS_DISPOSITION_NAMES;
    parse_bit_string32(ini, names, &mut with.value.disposition)
}

fn shadow(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    parse_bit_string32(ini, &SHADOW_NAMES, &mut with.value.shadow_type)
}

/// `parseDebrisObjectNames`. Retail reads a second token inside the loop
/// body as well as in its step, so every other name is dropped
/// (`A B C D E` keeps `A C E`); the community tree keeps this under
/// `RETAIL_COMPATIBLE_CRC`.
fn names(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    with.value.names.push(ini.owned_token()?);
    while ini.token_or_none(SEPS).is_some() {
        let Some(name) = ini.token_or_none(SEPS) else {
            break;
        };
        with.value.names.push(name.to_vec());
    }
    Ok(())
}

/// `parseAnimSet`: three strings, empty where missing.
fn anim_set(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    let initial = ini.ascii_string();
    let flying = ini.ascii_string();
    let final_ = ini.ascii_string();
    with.value.anim_sets.push(AnimSet {
        initial,
        flying,
        final_,
    });
    Ok(())
}

fn fx_final(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    with.value.fx_final = with.refs.fx_list(ini)?;
    Ok(())
}

/// `INI::parseAudioEventRTS`: `NoSound` (any case) leaves the event as it
/// was.
fn bounce_sound(ini: &mut Ini<'_>, with: &mut Generic<'_, '_>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    if !token.eq_ignore_ascii_case(b"NoSound") {
        with.value.bounce_sound = token.to_vec();
    }
    Ok(())
}

fn lod_level(ini: &mut Ini<'_>) -> IniResult<usize> {
    ini.parse_index_list(&STATIC_GAME_LOD_NAMES)
}

field!(container, Generic<'_, '_>, value.put_in_container, ascii);
field!(particles, Generic<'_, '_>, value.particle_sys_name, ascii);
field!(
    count,
    Generic<'_, '_>,
    value.debris_to_generate,
    Ini::parse_int
);
field!(
    ignore_obstacle,
    Generic<'_, '_>,
    value.ignore_primary_obstacle,
    Ini::parse_bool
);
field!(
    orient_force,
    Generic<'_, '_>,
    value.orient_in_force_direction,
    Ini::parse_bool
);
field!(
    bounciness,
    Generic<'_, '_>,
    value.extra_bounciness,
    Ini::parse_real
);
field!(
    friction,
    Generic<'_, '_>,
    value.extra_friction,
    friction_per_sec
);
field!(offset, Generic<'_, '_>, value.offset, parse_coord3d);
field!(
    intensity,
    Generic<'_, '_>,
    value.disposition_intensity,
    Ini::parse_real
);
field!(
    spin,
    Generic<'_, '_>,
    value.spin_rate,
    parse_angular_velocity_real
);
field!(
    yaw,
    Generic<'_, '_>,
    value.yaw_rate,
    parse_angular_velocity_real
);
field!(
    roll,
    Generic<'_, '_>,
    value.roll_rate,
    parse_angular_velocity_real
);
field!(
    pitch,
    Generic<'_, '_>,
    value.pitch_rate,
    parse_angular_velocity_real
);
field!(min_mag, Generic<'_, '_>, value.min_mag, Ini::parse_real);
field!(max_mag, Generic<'_, '_>, value.max_mag, Ini::parse_real);
field!(
    min_pitch,
    Generic<'_, '_>,
    value.min_pitch,
    parse_angle_real
);
field!(
    max_pitch,
    Generic<'_, '_>,
    value.max_pitch,
    parse_angle_real
);
field!(
    min_life,
    Generic<'_, '_>,
    value.min_frames,
    parse_duration_unsigned_int
);
field!(
    max_life,
    Generic<'_, '_>,
    value.max_frames,
    parse_duration_unsigned_int
);
field!(
    spread,
    Generic<'_, '_>,
    value.spread_formation,
    Ini::parse_bool
);
field!(
    min_a,
    Generic<'_, '_>,
    value.min_distance_a_formation,
    Ini::parse_real
);
field!(
    min_b,
    Generic<'_, '_>,
    value.min_distance_b_formation,
    Ini::parse_real
);
field!(
    max_formation,
    Generic<'_, '_>,
    value.max_distance_formation,
    Ini::parse_real
);
field!(fade_in, Generic<'_, '_>, value.fade_in, Ini::parse_bool);
field!(fade_out, Generic<'_, '_>, value.fade_out, Ini::parse_bool);
field!(
    fade_time,
    Generic<'_, '_>,
    value.fade_frames,
    parse_duration_unsigned_int
);
field!(fade_sound, Generic<'_, '_>, value.fade_sound_name, ascii);
field!(
    preserve_layer,
    Generic<'_, '_>,
    value.preserve_layer,
    Ini::parse_bool
);
field!(
    bad_land,
    Generic<'_, '_>,
    value.dies_on_bad_land,
    Ini::parse_bool
);
field!(
    contain_inside,
    Generic<'_, '_>,
    value.contain_inside_source_object,
    Ini::parse_bool
);
field!(
    object_count,
    Generic<'_, '_>,
    value.object_count,
    Ini::parse_int
);
field!(
    veterancy,
    Generic<'_, '_>,
    value.inherits_veterancy,
    Ini::parse_bool
);
field!(
    airborne,
    Generic<'_, '_>,
    value.skip_if_significantly_airborne,
    Ini::parse_bool
);
field!(
    invulnerable,
    Generic<'_, '_>,
    value.invulnerable_time,
    parse_duration_unsigned_int
);
field!(
    min_health,
    Generic<'_, '_>,
    value.min_health,
    Ini::parse_percent_to_real
);
field!(
    max_health,
    Generic<'_, '_>,
    value.max_health,
    Ini::parse_percent_to_real
);
field!(
    live_player,
    Generic<'_, '_>,
    value.requires_live_player,
    Ini::parse_bool
);
field!(
    mass,
    Generic<'_, '_>,
    value.mass,
    parse_positive_non_zero_real
);
field!(
    model_color,
    Generic<'_, '_>,
    value.ok_to_change_model_color,
    Ini::parse_bool
);
field!(min_lod, Generic<'_, '_>, value.min_lod_required, lod_level);

/// `getCommonFieldParse`, followed by a nugget type's own fields.
fn generic_fields<'r, 's>(
    own: &[(&'static [u8], FieldParser<Generic<'r, 's>>)],
) -> Vec<(&'static [u8], FieldParser<Generic<'r, 's>>)> {
    let common: [(&'static [u8], FieldParser<Generic<'r, 's>>); 30] = [
        (b"PutInContainer", container),
        (b"ParticleSystem", particles),
        (b"Count", count),
        (b"IgnorePrimaryObstacle", ignore_obstacle),
        (b"OrientInForceDirection", orient_force),
        (b"ExtraBounciness", bounciness),
        (b"ExtraFriction", friction),
        (b"Offset", offset),
        (b"Disposition", disposition),
        (b"DispositionIntensity", intensity),
        (b"SpinRate", spin),
        (b"YawRate", yaw),
        (b"RollRate", roll),
        (b"PitchRate", pitch),
        (b"MinForceMagnitude", min_mag),
        (b"MaxForceMagnitude", max_mag),
        (b"MinForcePitch", min_pitch),
        (b"MaxForcePitch", max_pitch),
        (b"MinLifetime", min_life),
        (b"MaxLifetime", max_life),
        (b"SpreadFormation", spread),
        (b"MinDistanceAFormation", min_a),
        (b"MinDistanceBFormation", min_b),
        (b"MaxDistanceFormation", max_formation),
        (b"FadeIn", fade_in),
        (b"FadeOut", fade_out),
        (b"FadeTime", fade_time),
        (b"FadeSound", fade_sound),
        (b"PreserveLayer", preserve_layer),
        (b"DiesOnBadLand", bad_land),
    ];
    let mut fields = common.to_vec();
    fields.extend_from_slice(own);
    fields
}

/// `GenericObjectCreationNugget::parseObject`.
fn create_object(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields = generic_fields(&[
        (b"ContainInsideSourceObject", contain_inside),
        (b"ObjectNames", names),
        (b"ObjectCount", object_count),
        (b"InheritsVeterancy", veterancy),
        (b"SkipIfSignificantlyAirborne", airborne),
        (b"InvulnerableTime", invulnerable),
        (b"MinHealth", min_health),
        (b"MaxHealth", max_health),
        (b"RequiresLivePlayer", live_player),
    ]);
    let value = GenericNugget::default();
    nugget(ini, parse, value, &fields, OclNugget::Create)
}

/// `GenericObjectCreationNugget::parseDebris`. A zero mass only asserts in
/// debug builds; `Mass` itself rejects values not above zero.
fn create_debris(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields = generic_fields(&[
        (b"ModelNames", names),
        (b"Mass", mass),
        (b"AnimationSet", anim_set),
        (b"FXFinal", fx_final),
        (b"OkToChangeModelColor", model_color),
        (b"MinLODRequired", min_lod),
        (b"Shadow", shadow),
        (b"BounceSound", bounce_sound),
    ]);
    let value = GenericNugget {
        names_are_objects: false,
        ..GenericNugget::default()
    };
    nugget(ini, parse, value, &fields, OclNugget::Create)
}

/// `ObjectCreationListStore::parseObjectCreationListDefinition`: like
/// `FXList`, the entry is created and cleared before its nuggets are read,
/// so a redefinition starts over and a failed parse leaves the nuggets read
/// so far.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut ObjectCreationListStore,
    fx_lists: &FxListStore,
    weapons: &WeaponStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let key = name_keys.name_to_key(ini.token(SEPS)?);
    let mut parse = Parse {
        list: ObjectCreationList::default(),
        refs: Refs {
            fx_lists,
            weapons,
            name_keys,
        },
    };
    let result = ini.init_from_ini(
        &mut parse,
        &[
            (b"CreateObject", create_object),
            (b"CreateDebris", create_debris),
            (b"ApplyRandomForce", apply_random_force),
            (b"DeliverPayload", deliver_payload),
            (b"FireWeapon", fire_weapon),
            (b"Attack", attack),
        ],
    );
    store.lists.insert(key, parse.list);
    result
}
