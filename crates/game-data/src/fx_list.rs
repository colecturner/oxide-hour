// Based on EA's FXList.cpp and FXList.h, with View.h and GameType.h for the
// shake and scorch values; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `FXList` blocks: lists of client-side effects ("nuggets") that weapons,
//! deaths and other events play.
use crate::color::{parse_rgb_color, RgbColor};
use crate::fields::{
    parse_angle_real, parse_coord3d, parse_duration_unsigned_int, parse_lookup_list,
    parse_random_variable, parse_velocity_real, Coord3D, RandomVariable,
};
use iron_dunes_core::name_key::{NameKey, NameKeyGenerator};
use iron_dunes_formats::ini::{FieldParser, Ini, IniResult, SEPS};
use std::collections::BTreeMap;

/// `View::CameraShakeType` names, in value order.
pub const SHAKE_TYPE_NAMES: [&str; 6] = [
    "SUBTLE",
    "NORMAL",
    "STRONG",
    "SEVERE",
    "CINE_EXTREME",
    "CINE_INSANE",
];

/// `scorchTypeNames`: `Scorches` values, with `RANDOM` as -1.
const SCORCH_TYPES: [(&str, i32); 6] = [
    ("SCORCH_1", 0),
    ("SCORCH_2", 1),
    ("SCORCH_3", 2),
    ("SCORCH_4", 3),
    ("SHADOW_SCORCH", 4),
    ("RANDOM", -1),
];

/// `SoundFXNugget`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct SoundFx {
    pub sound_name: Vec<u8>,
}

/// `TracerFXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct TracerFx {
    pub tracer_name: Vec<u8>,
    pub bone_name: Vec<u8>,
    /// Per frame; 0 means the caller's speed.
    pub speed: f32,
    pub decay_at: f32,
    pub length: f32,
    pub width: f32,
    pub color: RgbColor,
    pub probability: f32,
}

impl Default for TracerFx {
    fn default() -> Self {
        Self {
            tracer_name: b"GenericTracer".to_vec(),
            bone_name: Vec::new(),
            speed: 0.0,
            decay_at: 1.0,
            length: 10.0,
            width: 1.0,
            color: RgbColor {
                red: 1.0,
                green: 1.0,
                blue: 1.0,
            },
            probability: 1.0,
        }
    }
}

/// `RayEffectFXNugget`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RayEffectFx {
    pub template_name: Vec<u8>,
    pub primary_offset: Coord3D,
    pub secondary_offset: Coord3D,
}

/// `LightPulseFXNugget`.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LightPulseFx {
    pub color: RgbColor,
    pub radius: f32,
    pub bounding_circle_pct: f32,
    /// In frames.
    pub increase_frames: u32,
    pub decrease_frames: u32,
}

/// `ViewShakeFXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct ViewShakeFx {
    /// An index into [`SHAKE_TYPE_NAMES`].
    pub shake: usize,
}

impl Default for ViewShakeFx {
    fn default() -> Self {
        Self { shake: 1 }
    }
}

/// `TerrainScorchFXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct TerrainScorchFx {
    /// A `Scorches` value, or -1 for a random one of the first four.
    pub scorch: i32,
    pub radius: f32,
}

impl Default for TerrainScorchFx {
    fn default() -> Self {
        Self {
            scorch: -1,
            radius: 0.0,
        }
    }
}

/// `ParticleSystemFXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemFx {
    pub name: Vec<u8>,
    pub count: i32,
    pub offset: Coord3D,
    pub radius: RandomVariable,
    pub height: RandomVariable,
    /// In milliseconds; negative keeps the particle system's own delay.
    pub delay: RandomVariable,
    pub rotate_x: f32,
    pub rotate_y: f32,
    pub rotate_z: f32,
    pub orient_to_object: bool,
    pub attach_to_object: bool,
    pub create_at_ground_height: bool,
    pub use_callers_radius: bool,
    /// The constructor never sets this; memory pools hand out zeroed
    /// blocks, so it starts false.
    pub ricochet: bool,
}

impl Default for ParticleSystemFx {
    fn default() -> Self {
        Self {
            name: Vec::new(),
            count: 1,
            offset: Coord3D::default(),
            radius: RandomVariable::constant(0.0),
            height: RandomVariable::constant(0.0),
            delay: RandomVariable::constant(-1.0),
            rotate_x: 0.0,
            rotate_y: 0.0,
            rotate_z: 0.0,
            orient_to_object: false,
            attach_to_object: false,
            create_at_ground_height: false,
            use_callers_radius: false,
            ricochet: false,
        }
    }
}

/// `FXListAtBonePosFXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub struct FxListAtBonePosFx {
    /// The list as found while parsing: `None` for `None` or a list not yet
    /// defined, as the original stores a null pointer then.
    pub fx: Option<NameKey>,
    pub bone_name: Vec<u8>,
    pub orient_to_bone: bool,
}

impl Default for FxListAtBonePosFx {
    fn default() -> Self {
        Self {
            fx: None,
            bone_name: Vec::new(),
            orient_to_bone: true,
        }
    }
}

/// One `FXNugget`.
#[derive(Debug, Clone, PartialEq)]
pub enum FxNugget {
    Sound(SoundFx),
    RayEffect(RayEffectFx),
    Tracer(TracerFx),
    LightPulse(LightPulseFx),
    ViewShake(ViewShakeFx),
    TerrainScorch(TerrainScorchFx),
    ParticleSystem(ParticleSystemFx),
    FxListAtBonePos(FxListAtBonePosFx),
}

/// `FXList`: nuggets in definition order.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct FxList {
    pub nuggets: Vec<FxNugget>,
}

/// `FXListStore`, keyed by the name key of the list's name.
#[derive(Debug, Default)]
pub struct FxListStore {
    pub lists: BTreeMap<NameKey, FxList>,
}

impl FxListStore {
    /// `FXListStore::findFXList`: `None` (any case) is no list and keys
    /// nothing; any other name is keyed, even when no list has it.
    pub fn find(&self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<NameKey> {
        if name.eq_ignore_ascii_case(b"None") {
            return None;
        }
        let key = name_keys.name_to_key(name);
        self.lists.contains_key(&key).then_some(key)
    }
}

struct Parse<'s> {
    list: FxList,
    store: &'s FxListStore,
    name_keys: &'s mut NameKeyGenerator,
}

/// A nugget parser: its own field table, read until `End`, then the nugget
/// is added. A nugget whose fields fail is not added.
fn nugget<T: Default>(
    ini: &mut Ini<'_>,
    parse: &mut Parse<'_>,
    fields: &[(&[u8], FieldParser<T>)],
    wrap: fn(T) -> FxNugget,
) -> IniResult<()> {
    let mut nugget = T::default();
    ini.init_from_ini(&mut nugget, fields)?;
    parse.list.nuggets.push(wrap(nugget));
    Ok(())
}

/// A field parser storing `$parse(ini)?` into `$field`.
macro_rules! field {
    ($name:ident, $ty:ty, $field:ident, $parse:expr) => {
        fn $name(ini: &mut Ini<'_>, nugget: &mut $ty) -> IniResult<()> {
            nugget.$field = $parse(ini)?;
            Ok(())
        }
    };
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

field!(sound_name, SoundFx, sound_name, ascii);

fn sound(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    nugget(ini, parse, &[(b"Name", sound_name)], FxNugget::Sound)
}

field!(ray_name, RayEffectFx, template_name, ascii);
field!(ray_primary, RayEffectFx, primary_offset, parse_coord3d);
field!(ray_secondary, RayEffectFx, secondary_offset, parse_coord3d);

fn ray_effect(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<RayEffectFx>)] = &[
        (b"Name", ray_name),
        (b"PrimaryOffset", ray_primary),
        (b"SecondaryOffset", ray_secondary),
    ];
    nugget(ini, parse, fields, FxNugget::RayEffect)
}

field!(tracer_name, TracerFx, tracer_name, ascii);
field!(tracer_bone, TracerFx, bone_name, ascii);
field!(tracer_speed, TracerFx, speed, parse_velocity_real);
field!(tracer_decay, TracerFx, decay_at, Ini::parse_real);
field!(tracer_length, TracerFx, length, Ini::parse_real);
field!(tracer_width, TracerFx, width, Ini::parse_real);
field!(tracer_color, TracerFx, color, parse_rgb_color);
field!(tracer_probability, TracerFx, probability, Ini::parse_real);

fn tracer(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<TracerFx>)] = &[
        (b"TracerName", tracer_name),
        (b"BoneName", tracer_bone),
        (b"Speed", tracer_speed),
        (b"DecayAt", tracer_decay),
        (b"Length", tracer_length),
        (b"Width", tracer_width),
        (b"Color", tracer_color),
        (b"Probability", tracer_probability),
    ];
    nugget(ini, parse, fields, FxNugget::Tracer)
}

field!(pulse_color, LightPulseFx, color, parse_rgb_color);
field!(pulse_radius, LightPulseFx, radius, Ini::parse_real);
field!(
    pulse_pct,
    LightPulseFx,
    bounding_circle_pct,
    Ini::parse_percent_to_real
);
field!(
    pulse_increase,
    LightPulseFx,
    increase_frames,
    parse_duration_unsigned_int
);
field!(
    pulse_decrease,
    LightPulseFx,
    decrease_frames,
    parse_duration_unsigned_int
);

fn light_pulse(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<LightPulseFx>)] = &[
        (b"Color", pulse_color),
        (b"Radius", pulse_radius),
        (b"RadiusAsPercentOfObjectSize", pulse_pct),
        (b"IncreaseTime", pulse_increase),
        (b"DecreaseTime", pulse_decrease),
    ];
    nugget(ini, parse, fields, FxNugget::LightPulse)
}

fn shake_type(ini: &mut Ini<'_>) -> IniResult<usize> {
    const SHAKES: [(&str, usize); 6] = [
        (SHAKE_TYPE_NAMES[0], 0),
        (SHAKE_TYPE_NAMES[1], 1),
        (SHAKE_TYPE_NAMES[2], 2),
        (SHAKE_TYPE_NAMES[3], 3),
        (SHAKE_TYPE_NAMES[4], 4),
        (SHAKE_TYPE_NAMES[5], 5),
    ];
    parse_lookup_list(ini, &SHAKES)
}

field!(shake, ViewShakeFx, shake, shake_type);

fn view_shake(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    nugget(ini, parse, &[(b"Type", shake)], FxNugget::ViewShake)
}

fn scorch_type(ini: &mut Ini<'_>) -> IniResult<i32> {
    parse_lookup_list(ini, &SCORCH_TYPES)
}

field!(scorch, TerrainScorchFx, scorch, scorch_type);
field!(scorch_radius, TerrainScorchFx, radius, Ini::parse_real);

fn terrain_scorch(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<TerrainScorchFx>)] =
        &[(b"Type", scorch), (b"Radius", scorch_radius)];
    nugget(ini, parse, fields, FxNugget::TerrainScorch)
}

field!(particle_name, ParticleSystemFx, name, ascii);
field!(particle_count, ParticleSystemFx, count, Ini::parse_int);
field!(particle_offset, ParticleSystemFx, offset, parse_coord3d);
field!(
    particle_radius,
    ParticleSystemFx,
    radius,
    parse_random_variable
);
field!(
    particle_height,
    ParticleSystemFx,
    height,
    parse_random_variable
);
field!(
    particle_delay,
    ParticleSystemFx,
    delay,
    parse_random_variable
);
field!(
    particle_rotate_x,
    ParticleSystemFx,
    rotate_x,
    parse_angle_real
);
field!(
    particle_rotate_y,
    ParticleSystemFx,
    rotate_y,
    parse_angle_real
);
field!(
    particle_rotate_z,
    ParticleSystemFx,
    rotate_z,
    parse_angle_real
);
field!(
    particle_orient,
    ParticleSystemFx,
    orient_to_object,
    Ini::parse_bool
);
field!(
    particle_ricochet,
    ParticleSystemFx,
    ricochet,
    Ini::parse_bool
);
field!(
    particle_attach,
    ParticleSystemFx,
    attach_to_object,
    Ini::parse_bool
);
field!(
    particle_ground,
    ParticleSystemFx,
    create_at_ground_height,
    Ini::parse_bool
);
field!(
    particle_callers,
    ParticleSystemFx,
    use_callers_radius,
    Ini::parse_bool
);

fn particle_system(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<ParticleSystemFx>)] = &[
        (b"Name", particle_name),
        (b"Count", particle_count),
        (b"Offset", particle_offset),
        (b"Radius", particle_radius),
        (b"Height", particle_height),
        (b"InitialDelay", particle_delay),
        (b"RotateX", particle_rotate_x),
        (b"RotateY", particle_rotate_y),
        (b"RotateZ", particle_rotate_z),
        (b"OrientToObject", particle_orient),
        (b"Ricochet", particle_ricochet),
        (b"AttachToObject", particle_attach),
        (b"CreateAtGroundHeight", particle_ground),
        (b"UseCallersRadius", particle_callers),
    ];
    nugget(ini, parse, fields, FxNugget::ParticleSystem)
}

/// The bone-position nugget's `FX` field looks lists up, so its parsers see
/// the whole parse.
struct BonePos<'p, 's> {
    nugget: FxListAtBonePosFx,
    parse: &'p mut Parse<'s>,
}

/// `INI::parseFXList`.
fn bone_fx(ini: &mut Ini<'_>, bone: &mut BonePos<'_, '_>) -> IniResult<()> {
    let name = ini.token(SEPS)?;
    bone.nugget.fx = bone.parse.store.find(name, bone.parse.name_keys);
    Ok(())
}

fn bone_name(ini: &mut Ini<'_>, bone: &mut BonePos<'_, '_>) -> IniResult<()> {
    bone.nugget.bone_name = ini.ascii_string();
    Ok(())
}

fn bone_orient(ini: &mut Ini<'_>, bone: &mut BonePos<'_, '_>) -> IniResult<()> {
    bone.nugget.orient_to_bone = ini.parse_bool()?;
    Ok(())
}

fn fx_list_at_bone_pos(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let mut bone = BonePos {
        nugget: FxListAtBonePosFx::default(),
        parse,
    };
    ini.init_from_ini(
        &mut bone,
        &[
            (b"FX", bone_fx),
            (b"BoneName", bone_name),
            (b"OrientToBone", bone_orient),
        ],
    )?;
    let nugget = FxNugget::FxListAtBonePos(bone.nugget);
    bone.parse.list.nuggets.push(nugget);
    Ok(())
}

/// `FXListStore::parseFXListDefinition`. The original creates the entry and
/// clears it before reading, so a list can find itself, a redefinition
/// starts over, and a failed parse leaves the nuggets read so far.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut FxListStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let key = name_keys.name_to_key(ini.token(SEPS)?);
    store.lists.insert(key, FxList::default());
    let mut parse = Parse {
        list: FxList::default(),
        store,
        name_keys,
    };
    let result = ini.init_from_ini(
        &mut parse,
        &[
            (b"Sound", sound),
            (b"RayEffect", ray_effect),
            (b"Tracer", tracer),
            (b"LightPulse", light_pulse),
            (b"ViewShake", view_shake),
            (b"TerrainScorch", terrain_scorch),
            (b"ParticleSystem", particle_system),
            (b"FXListAtBonePos", fx_list_at_bone_pos),
        ],
    );
    let list = parse.list;
    store.lists.insert(key, list);
    result
}
