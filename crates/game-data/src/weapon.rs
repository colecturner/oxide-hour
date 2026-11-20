// Based on EA's Weapon.cpp and Weapon.h, with ObjectStatusTypes.cpp and the
// INI.cpp field parsers they use; see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `Weapon` blocks: `WeaponTemplate`s, which objects' weapon sets name.
use crate::armor::{DAMAGE_TYPE_NAMES, DEATH_NAMES};
use crate::fields::{
    duration_msecs_to_frames, parse_angle_real, parse_bit_in_int32, parse_bit_string32,
    parse_coord2d, parse_duration_unsigned_int, parse_velocity_real, Coord2D, PI,
};
use crate::fx_list::FxListStore;
use crate::player_template::VETERANCY_NAMES;
use oxide_hour_core::name_key::{NameKey, NameKeyGenerator};
use oxide_hour_formats::ini::{
    scan_int, scan_percent_to_real, FieldParser, Ini, IniErrorKind, IniResult, LoadType, SEPS,
    SEPS_COLON,
};

/// `ObjectStatusMaskType::s_bitNameList`, in `ObjectStatusTypes` order.
pub const OBJECT_STATUS_NAMES: [&str; 45] = [
    "NONE",
    "DESTROYED",
    "CAN_ATTACK",
    "UNDER_CONSTRUCTION",
    "UNSELECTABLE",
    "NO_COLLISIONS",
    "NO_ATTACK",
    "AIRBORNE_TARGET",
    "PARACHUTING",
    "REPULSOR",
    "HIJACKED",
    "AFLAME",
    "BURNED",
    "WET",
    "IS_FIRING_WEAPON",
    "IS_BRAKING",
    "STEALTHED",
    "DETECTED",
    "CAN_STEALTH",
    "SOLD",
    "UNDERGOING_REPAIR",
    "RECONSTRUCTING",
    "MASKED",
    "IS_ATTACKING",
    "USING_ABILITY",
    "IS_AIMING_WEAPON",
    "NO_ATTACK_FROM_AI",
    "IGNORING_STEALTH",
    "IS_CARBOMB",
    "DECK_HEIGHT_OFFSET",
    "STATUS_RIDER1",
    "STATUS_RIDER2",
    "STATUS_RIDER3",
    "STATUS_RIDER4",
    "STATUS_RIDER5",
    "STATUS_RIDER6",
    "STATUS_RIDER7",
    "STATUS_RIDER8",
    "FAERIE_FIRE",
    "KILLING_SELF",
    "REASSIGN_PARKING",
    "BOOBY_TRAPPED",
    "IMMOBILE",
    "DISGUISED",
    "DEPLOYED",
];

/// `TheWeaponReloadNames`, in `WeaponReloadType` order.
pub const WEAPON_RELOAD_NAMES: [&str; 3] = ["YES", "NO", "RETURN_TO_BASE"];

/// `TheWeaponPrefireNames`, in `WeaponPrefireType` order.
pub const WEAPON_PREFIRE_NAMES: [&str; 3] = ["PER_SHOT", "PER_ATTACK", "PER_CLIP"];

/// `TheWeaponAffectsMaskNames`, one per bit of `WeaponAffectsMaskType`.
pub const WEAPON_AFFECTS_MASK_NAMES: [&str; 7] = [
    "SELF",
    "ALLIES",
    "ENEMIES",
    "NEUTRALS",
    "SUICIDE",
    "NOT_SIMILAR",
    "NOT_AIRBORNE",
];

/// `TheWeaponCollideMaskNames`, one per bit of `WeaponCollideMaskType`.
pub const WEAPON_COLLIDE_MASK_NAMES: [&str; 9] = [
    "ALLIES",
    "ENEMIES",
    "STRUCTURES",
    "SHRUBBERY",
    "PROJECTILES",
    "WALLS",
    "SMALL_MISSILES",
    "BALLISTIC_MISSILES",
    "CONTROLLED_STRUCTURES",
];

/// `WeaponAntiMaskType` bits.
pub const WEAPON_ANTI_AIRBORNE_VEHICLE: u32 = 0x01;
pub const WEAPON_ANTI_GROUND: u32 = 0x02;
pub const WEAPON_ANTI_PROJECTILE: u32 = 0x04;
pub const WEAPON_ANTI_SMALL_MISSILE: u32 = 0x08;
pub const WEAPON_ANTI_MINE: u32 = 0x10;
pub const WEAPON_ANTI_AIRBORNE_INFANTRY: u32 = 0x20;
pub const WEAPON_ANTI_BALLISTIC_MISSILE: u32 = 0x40;
pub const WEAPON_ANTI_PARACHUTE: u32 = 0x80;

/// `TheWeaponBonusNames`, in `WeaponBonusConditionType` order.
pub const WEAPON_BONUS_NAMES: [&str; 27] = [
    "GARRISONED",
    "HORDE",
    "CONTINUOUS_FIRE_MEAN",
    "CONTINUOUS_FIRE_FAST",
    "NATIONALISM",
    "PLAYER_UPGRADE",
    "DRONE_SPOTTING",
    "DEMORALIZED_OBSOLETE",
    "ENTHUSIASTIC",
    "VETERAN",
    "ELITE",
    "HERO",
    "BATTLEPLAN_BOMBARDMENT",
    "BATTLEPLAN_HOLDTHELINE",
    "BATTLEPLAN_SEARCHANDDESTROY",
    "SUBLIMINAL",
    "SOLO_HUMAN_EASY",
    "SOLO_HUMAN_NORMAL",
    "SOLO_HUMAN_HARD",
    "SOLO_AI_EASY",
    "SOLO_AI_NORMAL",
    "SOLO_AI_HARD",
    "TARGET_FAERIE_FIRE",
    "FANATICISM",
    "FRENZY_ONE",
    "FRENZY_TWO",
    "FRENZY_THREE",
];

/// `TheWeaponBonusFieldNames`, in `WeaponBonus::Field` order.
pub const WEAPON_BONUS_FIELD_NAMES: [&str; 5] =
    ["DAMAGE", "RADIUS", "RANGE", "RATE_OF_FIRE", "PRE_ATTACK"];

/// `WeaponBonus`: multipliers, 1 when unset.
pub type WeaponBonus = [f32; WEAPON_BONUS_FIELD_NAMES.len()];

/// `WeaponBonusSet`: one [`WeaponBonus`] per condition.
pub type WeaponBonusSet = [WeaponBonus; WEAPON_BONUS_NAMES.len()];

/// One value per veterancy level ([`VETERANCY_NAMES`]).
pub type PerVeterancy<T> = [T; VETERANCY_NAMES.len()];

/// `WeaponTemplate`, as parsed. Names of objects, object creation lists
/// and particle systems are kept as written; the original resolves the
/// first two after objects load, and looks particle systems up while
/// parsing (`ParticleSystem.ini` loads earlier, outside the CRC), storing
/// null for an unknown name.
#[derive(Debug, Clone, PartialEq)]
pub struct WeaponTemplate {
    pub name: Vec<u8>,
    pub name_key: NameKey,
    pub primary_damage: f32,
    pub primary_damage_radius: f32,
    pub secondary_damage: f32,
    pub secondary_damage_radius: f32,
    pub shock_wave_amount: f32,
    pub shock_wave_radius: f32,
    pub shock_wave_taper_off: f32,
    pub attack_range: f32,
    pub minimum_attack_range: f32,
    pub request_assist_range: f32,
    /// Radians.
    pub aim_delta: f32,
    pub scatter_radius: f32,
    pub scatter_target_scalar: f32,
    pub infantry_inaccuracy_dist: f32,
    /// An index into [`DAMAGE_TYPE_NAMES`].
    pub damage_type: usize,
    /// An index into [`OBJECT_STATUS_NAMES`].
    pub damage_status_type: usize,
    /// An index into [`DEATH_NAMES`].
    pub death_type: usize,
    /// Distance per frame.
    pub weapon_speed: f32,
    pub min_weapon_speed: f32,
    pub scale_weapon_speed: bool,
    /// Radians.
    pub weapon_recoil: f32,
    pub min_target_pitch: f32,
    pub max_target_pitch: f32,
    pub radius_damage_angle: f32,
    /// Empty when there is none (`None` in any case is cleared).
    pub projectile_name: Vec<u8>,
    /// The `AudioEventRTS` event name; `NoSound` leaves it unchanged.
    pub fire_sound: Vec<u8>,
    /// Frames.
    pub fire_sound_loop_time: u32,
    /// FX lists as found while parsing; `None` for none or not yet defined.
    pub fire_fxs: PerVeterancy<Option<NameKey>>,
    pub projectile_detonate_fxs: PerVeterancy<Option<NameKey>>,
    pub fire_ocl_names: PerVeterancy<Vec<u8>>,
    pub projectile_detonation_ocl_names: PerVeterancy<Vec<u8>>,
    /// Particle system names; empty where never set.
    pub projectile_exhausts: PerVeterancy<Vec<u8>>,
    pub clip_size: i32,
    pub continuous_fire_one_shots_needed: i32,
    pub continuous_fire_two_shots_needed: i32,
    /// Frames, like the other durations below.
    pub continuous_fire_coast_frames: u32,
    pub auto_reload_when_idle_frames: u32,
    pub clip_reload_time: u32,
    pub min_delay_between_shots: i32,
    pub max_delay_between_shots: i32,
    pub shots_per_barrel: i32,
    pub damage_dealt_at_self_position: bool,
    /// Bits named by [`WEAPON_AFFECTS_MASK_NAMES`].
    pub affects_mask: u32,
    /// Bits named by [`WEAPON_COLLIDE_MASK_NAMES`].
    pub collide_mask: u32,
    /// `WEAPON_ANTI_*` bits.
    pub anti_mask: u32,
    /// An index into [`WEAPON_RELOAD_NAMES`].
    pub reload_type: usize,
    /// An index into [`WEAPON_PREFIRE_NAMES`].
    pub prefire_type: usize,
    pub projectile_stream_name: Vec<u8>,
    pub laser_name: Vec<u8>,
    pub laser_bone_name: Vec<u8>,
    /// Created by the first `WeaponBonus` line.
    pub extra_bonus: Option<Box<WeaponBonusSet>>,
    pub historic_bonus_time: u32,
    pub historic_bonus_radius: f32,
    pub historic_bonus_count: i32,
    /// The weapon as found while parsing; `None` for none or not yet defined.
    pub historic_bonus_weapon: Option<NameKey>,
    pub leech_range_weapon: bool,
    pub scatter_targets: Vec<Coord2D>,
    pub capable_of_following_waypoint: bool,
    pub shows_ammo_pips: bool,
    pub allow_attack_garrisoned_bldgs: bool,
    pub play_fx_when_stealthed: bool,
    pub pre_attack_delay: u32,
    pub continue_attack_range: f32,
    pub suspend_fx_delay: u32,
    pub die_on_detonate: bool,
}

impl Default for WeaponTemplate {
    /// The `WeaponTemplate` constructor.
    fn default() -> Self {
        Self {
            name: b"NoNameWeapon".to_vec(),
            name_key: 0,
            primary_damage: 0.0,
            primary_damage_radius: 0.0,
            secondary_damage: 0.0,
            secondary_damage_radius: 0.0,
            shock_wave_amount: 0.0,
            shock_wave_radius: 0.0,
            shock_wave_taper_off: 0.0,
            attack_range: 0.0,
            minimum_attack_range: 0.0,
            request_assist_range: 0.0,
            aim_delta: 0.0,
            scatter_radius: 0.0,
            scatter_target_scalar: 0.0,
            infantry_inaccuracy_dist: 0.0,
            damage_type: 0,
            damage_status_type: 0,
            death_type: 0,
            weapon_speed: 999_999.0,
            min_weapon_speed: 999_999.0,
            scale_weapon_speed: false,
            weapon_recoil: 0.0,
            min_target_pitch: -PI,
            max_target_pitch: PI,
            radius_damage_angle: PI,
            projectile_name: Vec::new(),
            fire_sound: Vec::new(),
            fire_sound_loop_time: 0,
            fire_fxs: [None; 4],
            projectile_detonate_fxs: [None; 4],
            fire_ocl_names: Default::default(),
            projectile_detonation_ocl_names: Default::default(),
            projectile_exhausts: Default::default(),
            clip_size: 0,
            continuous_fire_one_shots_needed: i32::MAX,
            continuous_fire_two_shots_needed: i32::MAX,
            continuous_fire_coast_frames: 0,
            auto_reload_when_idle_frames: 0,
            clip_reload_time: 0,
            min_delay_between_shots: 0,
            max_delay_between_shots: 0,
            shots_per_barrel: 1,
            damage_dealt_at_self_position: false,
            // ALLIES | ENEMIES | NEUTRALS
            affects_mask: 0x02 | 0x04 | 0x08,
            // STRUCTURES
            collide_mask: 0x04,
            anti_mask: WEAPON_ANTI_GROUND,
            reload_type: 0,
            prefire_type: 0,
            projectile_stream_name: Vec::new(),
            laser_name: Vec::new(),
            laser_bone_name: Vec::new(),
            extra_bonus: None,
            historic_bonus_time: 0,
            historic_bonus_radius: 0.0,
            historic_bonus_count: 0,
            historic_bonus_weapon: None,
            leech_range_weapon: false,
            scatter_targets: Vec::new(),
            capable_of_following_waypoint: false,
            shows_ammo_pips: false,
            allow_attack_garrisoned_bldgs: false,
            play_fx_when_stealthed: false,
            pre_attack_delay: 0,
            continue_attack_range: 0.0,
            suspend_fx_delay: 0,
            die_on_detonate: false,
        }
    }
}

/// `WeaponStore`: templates in definition order.
#[derive(Debug, Clone, Default)]
pub struct WeaponStore {
    pub templates: Vec<WeaponTemplate>,
    /// Derived: each key's first template, rebuilt whenever `templates`
    /// has a different length than when it was built. Templates are only
    /// appended, so the first match a walk finds stays where it is.
    pub index: WeaponKeyIndex,
}

/// [`WeaponStore::index`]: `(templates.len(), key -> first position)`.
#[derive(Debug, Default)]
pub struct WeaponKeyIndex(std::sync::RwLock<(usize, crate::hash::FastHashMap<NameKey, usize>)>);

/// A copy starts empty and is rebuilt on its first lookup (its length
/// differs from the store's).
impl Clone for WeaponKeyIndex {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl WeaponStore {
    /// `findWeaponTemplatePrivate`: the first template with the key.
    pub fn get(&self, key: NameKey) -> Option<&WeaponTemplate> {
        let len = self.templates.len();
        {
            let index = self.index.0.read().unwrap_or_else(|e| e.into_inner());
            if index.0 == len && len != 0 {
                return index.1.get(&key).map(|&at| &self.templates[at]);
            }
        }
        if len < 16 {
            return self.templates.iter().find(|weapon| weapon.name_key == key);
        }
        let mut index = self.index.0.write().unwrap_or_else(|e| e.into_inner());
        let mut map = crate::hash::FastHashMap::with_capacity_and_hasher(len, Default::default());
        for (at, weapon) in self.templates.iter().enumerate() {
            map.entry(weapon.name_key).or_insert(at);
        }
        *index = (len, map);
        index.1.get(&key).map(|&at| &self.templates[at])
    }

    /// `WeaponStore::findWeaponTemplate` (`INI::parseWeaponTemplate`):
    /// `None` (any case) keys nothing; any other name is keyed, even when no
    /// weapon has it.
    pub fn find(&self, name: &[u8], name_keys: &mut NameKeyGenerator) -> Option<NameKey> {
        if name.eq_ignore_ascii_case(b"None") {
            return None;
        }
        let key = name_keys.name_to_key(name);
        self.get(key).map(|weapon| weapon.name_key)
    }
}

struct Parse<'s> {
    weapon: WeaponTemplate,
    store: &'s WeaponStore,
    fx_lists: &'s FxListStore,
    name_keys: &'s mut NameKeyGenerator,
}

impl Parse<'_> {
    /// `INI::parseFXList`.
    fn fx_list(&mut self, ini: &mut Ini<'_>) -> IniResult<Option<NameKey>> {
        let name = ini.token(SEPS)?;
        Ok(self.fx_lists.find(name, self.name_keys))
    }
}

fn index_list<const N: usize>(
    names: &'static [&'static str; N],
) -> impl Fn(&mut Ini<'_>) -> IniResult<usize> {
    move |ini| ini.parse_index_list(names)
}

field!(
    primary_damage,
    Parse<'_>,
    weapon.primary_damage,
    Ini::parse_real
);
field!(
    primary_radius,
    Parse<'_>,
    weapon.primary_damage_radius,
    Ini::parse_real
);
field!(
    secondary_damage,
    Parse<'_>,
    weapon.secondary_damage,
    Ini::parse_real
);
field!(
    secondary_radius,
    Parse<'_>,
    weapon.secondary_damage_radius,
    Ini::parse_real
);
field!(
    shock_amount,
    Parse<'_>,
    weapon.shock_wave_amount,
    Ini::parse_real
);
field!(
    shock_radius,
    Parse<'_>,
    weapon.shock_wave_radius,
    Ini::parse_real
);
field!(
    shock_taper,
    Parse<'_>,
    weapon.shock_wave_taper_off,
    Ini::parse_real
);
field!(
    attack_range,
    Parse<'_>,
    weapon.attack_range,
    Ini::parse_real
);
field!(
    min_range,
    Parse<'_>,
    weapon.minimum_attack_range,
    Ini::parse_real
);
field!(
    assist_range,
    Parse<'_>,
    weapon.request_assist_range,
    Ini::parse_real
);
field!(aim_delta, Parse<'_>, weapon.aim_delta, parse_angle_real);
field!(
    scatter_radius,
    Parse<'_>,
    weapon.scatter_radius,
    Ini::parse_real
);
field!(
    scatter_scalar,
    Parse<'_>,
    weapon.scatter_target_scalar,
    Ini::parse_real
);
field!(
    scatter_infantry,
    Parse<'_>,
    weapon.infantry_inaccuracy_dist,
    Ini::parse_real
);
field!(
    damage_type,
    Parse<'_>,
    weapon.damage_type,
    index_list(&DAMAGE_TYPE_NAMES)
);
field!(
    damage_status,
    Parse<'_>,
    weapon.damage_status_type,
    index_list(&OBJECT_STATUS_NAMES)
);
field!(
    death_type,
    Parse<'_>,
    weapon.death_type,
    index_list(&DEATH_NAMES)
);
field!(
    weapon_speed,
    Parse<'_>,
    weapon.weapon_speed,
    parse_velocity_real
);
field!(
    min_speed,
    Parse<'_>,
    weapon.min_weapon_speed,
    parse_velocity_real
);
field!(
    scale_speed,
    Parse<'_>,
    weapon.scale_weapon_speed,
    Ini::parse_bool
);
field!(recoil, Parse<'_>, weapon.weapon_recoil, parse_angle_real);
field!(
    min_pitch,
    Parse<'_>,
    weapon.min_target_pitch,
    parse_angle_real
);
field!(
    max_pitch,
    Parse<'_>,
    weapon.max_target_pitch,
    parse_angle_real
);
field!(
    damage_angle,
    Parse<'_>,
    weapon.radius_damage_angle,
    parse_angle_real
);
field!(projectile, Parse<'_>, weapon.projectile_name, ascii);
field!(
    sound_loop,
    Parse<'_>,
    weapon.fire_sound_loop_time,
    parse_duration_unsigned_int
);
field!(clip_size, Parse<'_>, weapon.clip_size, Ini::parse_int);
field!(
    fire_one,
    Parse<'_>,
    weapon.continuous_fire_one_shots_needed,
    Ini::parse_int
);
field!(
    fire_two,
    Parse<'_>,
    weapon.continuous_fire_two_shots_needed,
    Ini::parse_int
);
field!(
    fire_coast,
    Parse<'_>,
    weapon.continuous_fire_coast_frames,
    parse_duration_unsigned_int
);
field!(
    idle_reload,
    Parse<'_>,
    weapon.auto_reload_when_idle_frames,
    parse_duration_unsigned_int
);
field!(
    clip_reload,
    Parse<'_>,
    weapon.clip_reload_time,
    parse_duration_unsigned_int
);
field!(
    shots_per_barrel,
    Parse<'_>,
    weapon.shots_per_barrel,
    Ini::parse_int
);
field!(
    self_position,
    Parse<'_>,
    weapon.damage_dealt_at_self_position,
    Ini::parse_bool
);
field!(
    reloads,
    Parse<'_>,
    weapon.reload_type,
    index_list(&WEAPON_RELOAD_NAMES)
);
field!(stream_name, Parse<'_>, weapon.projectile_stream_name, ascii);
field!(laser_name, Parse<'_>, weapon.laser_name, ascii);
field!(laser_bone, Parse<'_>, weapon.laser_bone_name, ascii);
field!(
    historic_time,
    Parse<'_>,
    weapon.historic_bonus_time,
    parse_duration_unsigned_int
);
field!(
    historic_radius,
    Parse<'_>,
    weapon.historic_bonus_radius,
    Ini::parse_real
);
field!(
    historic_count,
    Parse<'_>,
    weapon.historic_bonus_count,
    Ini::parse_int
);
field!(leech, Parse<'_>, weapon.leech_range_weapon, Ini::parse_bool);
field!(
    waypoints,
    Parse<'_>,
    weapon.capable_of_following_waypoint,
    Ini::parse_bool
);
field!(
    ammo_pips,
    Parse<'_>,
    weapon.shows_ammo_pips,
    Ini::parse_bool
);
field!(
    garrisoned,
    Parse<'_>,
    weapon.allow_attack_garrisoned_bldgs,
    Ini::parse_bool
);
field!(
    stealthed_fx,
    Parse<'_>,
    weapon.play_fx_when_stealthed,
    Ini::parse_bool
);
field!(
    pre_attack_delay,
    Parse<'_>,
    weapon.pre_attack_delay,
    parse_duration_unsigned_int
);
field!(
    pre_attack_type,
    Parse<'_>,
    weapon.prefire_type,
    index_list(&WEAPON_PREFIRE_NAMES)
);
field!(
    continue_range,
    Parse<'_>,
    weapon.continue_attack_range,
    Ini::parse_real
);
field!(
    suspend_fx,
    Parse<'_>,
    weapon.suspend_fx_delay,
    parse_duration_unsigned_int
);
field!(
    calls_on_die,
    Parse<'_>,
    weapon.die_on_detonate,
    Ini::parse_bool
);

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

/// `INI::parseAudioEventRTS`: `NoSound` (any case) leaves the event as it
/// was. The audio lookup it then makes keys nothing.
fn fire_sound(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let token = ini.token(SEPS)?;
    if !token.eq_ignore_ascii_case(b"NoSound") {
        parse.weapon.fire_sound = token.to_vec();
    }
    Ok(())
}

/// The `parseAllVetLevels*` and `parsePerVetLevel*` parsers for one field.
macro_rules! veterancy_fields {
    ($all:ident, $per:ident, $field:ident, $value:expr) => {
        fn $all(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
            let value = $value(ini, parse)?;
            parse.weapon.$field = std::array::from_fn(|_| value.clone());
            Ok(())
        }

        fn $per(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
            let level = ini.parse_index_list(&VETERANCY_NAMES)?;
            parse.weapon.$field[level] = $value(ini, parse)?;
            Ok(())
        }
    };
}

fn fx_value(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<Option<NameKey>> {
    parse.fx_list(ini)
}

fn string_value(ini: &mut Ini<'_>, _: &mut Parse<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

/// `INI::parseParticleSystemTemplate`, keeping the name.
fn particle_value(ini: &mut Ini<'_>, _: &mut Parse<'_>) -> IniResult<Vec<u8>> {
    ini.owned_token()
}

veterancy_fields!(fire_fx, vet_fire_fx, fire_fxs, fx_value);
veterancy_fields!(
    detonation_fx,
    vet_detonation_fx,
    projectile_detonate_fxs,
    fx_value
);
veterancy_fields!(fire_ocl, vet_fire_ocl, fire_ocl_names, string_value);
veterancy_fields!(
    detonation_ocl,
    vet_detonation_ocl,
    projectile_detonation_ocl_names,
    string_value
);
veterancy_fields!(exhaust, vet_exhaust, projectile_exhausts, particle_value);

/// Frames from milliseconds held in an `Int`, rounded up and converted back
/// with truncation; MSVC yields `INT_MIN` for values out of range.
fn delay_frames(msec: i32) -> i32 {
    let frames = duration_msecs_to_frames(msec as f32).ceil();
    if (-2_147_483_648.0..2_147_483_648.0).contains(&frames) {
        frames as i32
    } else {
        i32::MIN
    }
}

/// `WeaponTemplate::parseShotDelay`: `<msec>` or `Min:<msec> Max:<msec>`,
/// split at ':' as well. Anything but `Max` after the minimum makes the
/// maximum equal it. EA reads a missing token as a null pointer and crashes
/// comparing it; as in the community tree, it is an error here.
fn shot_delay(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let token = ini.token(SEPS_COLON)?;
    let (min, max) = if token.eq_ignore_ascii_case(b"Min") {
        let min = ini.scan_token(scan_int, SEPS_COLON)?;
        if ini.token(SEPS_COLON)?.eq_ignore_ascii_case(b"Max") {
            (min, ini.scan_token(scan_int, SEPS_COLON)?)
        } else {
            (min, min)
        }
    } else {
        let Some(delay) = scan_int(token) else {
            let detail = format!("cannot scan {}", String::from_utf8_lossy(token));
            return Err(ini.error(IniErrorKind::InvalidData, detail));
        };
        (delay, delay)
    };
    parse.weapon.min_delay_between_shots = delay_frames(min);
    parse.weapon.max_delay_between_shots = delay_frames(max);
    Ok(())
}

fn affects(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse_bit_string32(
        ini,
        &WEAPON_AFFECTS_MASK_NAMES,
        &mut parse.weapon.affects_mask,
    )
}

fn collides(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse_bit_string32(
        ini,
        &WEAPON_COLLIDE_MASK_NAMES,
        &mut parse.weapon.collide_mask,
    )
}

fn anti<const MASK: u32>(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    parse_bit_in_int32(ini, MASK, &mut parse.weapon.anti_mask)
}

/// `WeaponTemplate::parseWeaponBonusSet`: `<condition> <field> <percent>`.
/// The set is created before the line is read.
fn weapon_bonus(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let set = parse
        .weapon
        .extra_bonus
        .get_or_insert_with(|| Box::new(NEW_WEAPON_BONUS_SET));
    parse_weapon_bonus_set(ini, set)
}

/// A new `WeaponBonusSet`: every field of every bonus at 100%.
pub const NEW_WEAPON_BONUS_SET: WeaponBonusSet =
    [[1.0; WEAPON_BONUS_FIELD_NAMES.len()]; WEAPON_BONUS_NAMES.len()];

/// `WeaponBonusSet::parseWeaponBonusSet`: `<condition> <field> <percent>`.
pub fn parse_weapon_bonus_set(ini: &mut Ini<'_>, set: &mut WeaponBonusSet) -> IniResult<()> {
    let condition = ini.parse_index_list(&WEAPON_BONUS_NAMES)?;
    let field = ini.parse_index_list(&WEAPON_BONUS_FIELD_NAMES)?;
    set[condition][field] = ini.scan_token(scan_percent_to_real, SEPS)?;
    Ok(())
}

/// `INI::parseWeaponTemplate`: `None` (any case) keys nothing; any other
/// name is keyed and looked up, the weapon being defined included.
fn historic_weapon(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let name = ini.token(SEPS)?;
    let own = parse.weapon.name_key;
    parse.weapon.historic_bonus_weapon = if parse.name_keys.key_to_name(own) == Some(name) {
        Some(own)
    } else {
        parse.store.find(name, parse.name_keys)
    };
    Ok(())
}

/// `WeaponTemplate::parseScatterTarget`: each line adds one.
fn scatter_target(ini: &mut Ini<'_>, parse: &mut Parse<'_>) -> IniResult<()> {
    let target = parse_coord2d(ini)?;
    parse.weapon.scatter_targets.push(target);
    Ok(())
}

/// `WeaponStore::parseWeaponTemplateDefinition`. A new weapon is added
/// before its fields are read, so it can name itself and a failed parse
/// leaves it partly read. Redefining a weapon outside a map override
/// returns at once in retail builds (debug builds assert), leaving the
/// block's lines to be read as blocks of their own; that is reproduced.
///
/// A map's `INI_LOAD_CREATE_OVERRIDES` of a defined weapon reads into
/// `WeaponStore::newOverride`'s copy, which points back at the stored
/// weapon but is never stored or chained from it: nothing finds it
/// (`findWeaponTemplatePrivate` searches the stored weapons, and
/// `WeaponStore::reset` only frees stored overrides,
/// `reference/ea-Weapon.cpp:1570-1610`, `:1651-1667`). So the block is
/// read, its errors kept, and the copy dropped: a map cannot change a
/// weapon. A map's new weapon is stored as any other.
pub fn parse_definition(
    ini: &mut Ini<'_>,
    store: &mut WeaponStore,
    fx_lists: &FxListStore,
    name_keys: &mut NameKeyGenerator,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let key = name_keys.name_to_key(&name);
    let existing = store.get(key).cloned();
    let is_override = existing.is_some();
    if is_override && ini.load_type() != LoadType::CreateOverrides {
        return Ok(());
    }
    let mut parse = Parse {
        weapon: existing.unwrap_or_else(|| WeaponTemplate {
            name,
            name_key: key,
            ..WeaponTemplate::default()
        }),
        store,
        fx_lists,
        name_keys,
    };
    let fields: &[(&[u8], FieldParser<Parse<'_>>)] = &[
        (b"PrimaryDamage", primary_damage),
        (b"PrimaryDamageRadius", primary_radius),
        (b"SecondaryDamage", secondary_damage),
        (b"SecondaryDamageRadius", secondary_radius),
        (b"ShockWaveAmount", shock_amount),
        (b"ShockWaveRadius", shock_radius),
        (b"ShockWaveTaperOff", shock_taper),
        (b"AttackRange", attack_range),
        (b"MinimumAttackRange", min_range),
        (b"RequestAssistRange", assist_range),
        (b"AcceptableAimDelta", aim_delta),
        (b"ScatterRadius", scatter_radius),
        (b"ScatterTargetScalar", scatter_scalar),
        (b"ScatterRadiusVsInfantry", scatter_infantry),
        (b"DamageType", damage_type),
        (b"DamageStatusType", damage_status),
        (b"DeathType", death_type),
        (b"WeaponSpeed", weapon_speed),
        (b"MinWeaponSpeed", min_speed),
        (b"ScaleWeaponSpeed", scale_speed),
        (b"WeaponRecoil", recoil),
        (b"MinTargetPitch", min_pitch),
        (b"MaxTargetPitch", max_pitch),
        (b"RadiusDamageAngle", damage_angle),
        (b"ProjectileObject", projectile),
        (b"FireSound", fire_sound),
        (b"FireSoundLoopTime", sound_loop),
        (b"FireFX", fire_fx),
        (b"ProjectileDetonationFX", detonation_fx),
        (b"FireOCL", fire_ocl),
        (b"ProjectileDetonationOCL", detonation_ocl),
        (b"ProjectileExhaust", exhaust),
        (b"VeterancyFireFX", vet_fire_fx),
        (b"VeterancyProjectileDetonationFX", vet_detonation_fx),
        (b"VeterancyFireOCL", vet_fire_ocl),
        (b"VeterancyProjectileDetonationOCL", vet_detonation_ocl),
        (b"VeterancyProjectileExhaust", vet_exhaust),
        (b"ClipSize", clip_size),
        (b"ContinuousFireOne", fire_one),
        (b"ContinuousFireTwo", fire_two),
        (b"ContinuousFireCoast", fire_coast),
        (b"AutoReloadWhenIdle", idle_reload),
        (b"ClipReloadTime", clip_reload),
        (b"DelayBetweenShots", shot_delay),
        (b"ShotsPerBarrel", shots_per_barrel),
        (b"DamageDealtAtSelfPosition", self_position),
        (b"RadiusDamageAffects", affects),
        (b"ProjectileCollidesWith", collides),
        (b"AntiAirborneVehicle", anti::<WEAPON_ANTI_AIRBORNE_VEHICLE>),
        (b"AntiGround", anti::<WEAPON_ANTI_GROUND>),
        (b"AntiProjectile", anti::<WEAPON_ANTI_PROJECTILE>),
        (b"AntiSmallMissile", anti::<WEAPON_ANTI_SMALL_MISSILE>),
        (b"AntiMine", anti::<WEAPON_ANTI_MINE>),
        (b"AntiParachute", anti::<WEAPON_ANTI_PARACHUTE>),
        (
            b"AntiAirborneInfantry",
            anti::<WEAPON_ANTI_AIRBORNE_INFANTRY>,
        ),
        (
            b"AntiBallisticMissile",
            anti::<WEAPON_ANTI_BALLISTIC_MISSILE>,
        ),
        (b"AutoReloadsClip", reloads),
        (b"ProjectileStreamName", stream_name),
        (b"LaserName", laser_name),
        (b"LaserBoneName", laser_bone),
        (b"WeaponBonus", weapon_bonus),
        (b"HistoricBonusTime", historic_time),
        (b"HistoricBonusRadius", historic_radius),
        (b"HistoricBonusCount", historic_count),
        (b"HistoricBonusWeapon", historic_weapon),
        (b"LeechRangeWeapon", leech),
        (b"ScatterTarget", scatter_target),
        (b"CapableOfFollowingWaypoints", waypoints),
        (b"ShowsAmmoPips", ammo_pips),
        (b"AllowAttackGarrisonedBldgs", garrisoned),
        (b"PlayFXWhenStealthed", stealthed_fx),
        (b"PreAttackDelay", pre_attack_delay),
        (b"PreAttackType", pre_attack_type),
        (b"ContinueAttackRange", continue_range),
        (b"SuspendFXDelay", suspend_fx),
        (b"MissileCallsOnDie", calls_on_die),
    ];
    let result = ini.init_from_ini(&mut parse, fields);
    let mut weapon = parse.weapon;
    if result.is_ok() && weapon.projectile_name.eq_ignore_ascii_case(b"None") {
        weapon.projectile_name.clear();
    }
    if !is_override {
        store.templates.push(weapon);
    }
    result
}
