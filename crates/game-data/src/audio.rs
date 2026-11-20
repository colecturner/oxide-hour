// Based on EA's INIAudioEventInfo.cpp, AudioEventInfo.h and GameAudio.cpp;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MusicTrack`, `AudioEvent`, `DialogEvent`, `AudioSettings` and
//! `MiscAudio` blocks.
use crate::fields::{parse_audio_event_rts, parse_bit_string32, parse_duration_unsigned_int};
use oxide_hour_formats::ini::{scan_int, scan_real, FieldParser, Ini, IniResult, SEPS};
use std::collections::HashMap;

/// `theAudioPriorityNames`.
pub const AUDIO_PRIORITY_NAMES: [&str; 5] = ["LOWEST", "LOW", "NORMAL", "HIGH", "CRITICAL"];
/// `theSoundTypeNames`, the `ST_` bits.
pub const SOUND_TYPE_NAMES: [&str; 9] = [
    "UI", "WORLD", "SHROUDED", "GLOBAL", "VOICE", "PLAYER", "ALLIES", "ENEMIES", "EVERYONE",
];
/// `theAudioControlNames`, the `AC_` bits.
pub const AUDIO_CONTROL_NAMES: [&str; 5] = ["LOOP", "RANDOM", "ALL", "POSTDELAY", "INTERRUPT"];

/// `AudioType`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioType {
    #[default]
    Music,
    Streaming,
    SoundEffect,
}

/// `AudioEventInfo`. The original has no constructor, so an event read
/// without a default to copy starts from whatever its memory held; it is
/// zero here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioEventInfo {
    pub audio_name: Vec<u8>,
    pub filename: Vec<u8>,
    pub volume: f32,
    pub volume_shift: f32,
    pub min_volume: f32,
    pub pitch_shift_min: f32,
    pub pitch_shift_max: f32,
    pub delay_min: i32,
    pub delay_max: i32,
    pub limit: i32,
    pub loop_count: i32,
    /// An index into [`AUDIO_PRIORITY_NAMES`].
    pub priority: usize,
    pub sound_type_bits: u32,
    pub control: u32,
    pub sounds_morning: Vec<Vec<u8>>,
    pub sounds: Vec<Vec<u8>>,
    pub sounds_night: Vec<Vec<u8>>,
    pub sounds_evening: Vec<Vec<u8>>,
    pub attack_sounds: Vec<Vec<u8>>,
    pub decay_sounds: Vec<Vec<u8>>,
    pub low_pass_freq: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub sound_type: AudioType,
}

/// The audio manager's event infos, music track names, settings and
/// miscellaneous sounds.
#[derive(Debug, Clone, Default)]
pub struct AudioEvents {
    pub settings: AudioSettings,
    pub misc: MiscAudio,
    /// `m_allAudioEventInfo`, by the exact name.
    pub infos: HashMap<Vec<u8>, AudioEventInfo>,
    /// `m_musicTracks`, in the order `addTrackName` saw them.
    pub music_tracks: Vec<Vec<u8>>,
}

impl AudioEvents {
    /// `AudioManager::findAudioEventInfo`: by the exact name.
    pub fn find(&self, name: &[u8]) -> Option<&AudioEventInfo> {
        self.infos.get(name)
    }
}

macro_rules! fields {
    ($(($name:literal, $field:ident, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut AudioEventInfo) -> IniResult<()> {
                target.$field = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

macro_rules! bits {
    ($(($name:literal, $field:ident, $names:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut AudioEventInfo) -> IniResult<()> {
                parse_bit_string32(ini, &$names, &mut target.$field)
            }
            parse
        })),*]
    };
}

fn ascii(ini: &mut Ini<'_>) -> IniResult<Vec<u8>> {
    Ok(ini.ascii_string())
}

fn percent(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_percent_to_real()
}

fn real(ini: &mut Ini<'_>) -> IniResult<f32> {
    ini.parse_real()
}

fn int(ini: &mut Ini<'_>) -> IniResult<i32> {
    ini.parse_int()
}

fn priority(ini: &mut Ini<'_>) -> IniResult<usize> {
    ini.parse_index_list(&AUDIO_PRIORITY_NAMES)
}

/// `INI::parseSoundsList`: the rest of the line, split on spaces, tabs,
/// commas and `=`, replacing the list.
fn sounds(ini: &mut Ini<'_>) -> IniResult<Vec<Vec<u8>>> {
    let mut list = Vec::new();
    while let Some(token) = ini.token_or_none(b" \t,=") {
        list.push(token.to_vec());
    }
    Ok(list)
}

/// `parseDelay`: `<min> <max>`, unchecked outside debug builds.
fn delay(ini: &mut Ini<'_>, info: &mut AudioEventInfo) -> IniResult<()> {
    let min = ini.scan_token(scan_int, SEPS)?;
    let max = ini.scan_token(scan_int, SEPS)?;
    info.delay_max = max;
    info.delay_min = min;
    Ok(())
}

/// `parsePitchShift`: `<min> <max>` percentages, each kept as
/// `1 + percent / 100`.
fn pitch_shift(ini: &mut Ini<'_>, info: &mut AudioEventInfo) -> IniResult<()> {
    let min = ini.scan_token(scan_real, SEPS)?;
    let max = ini.scan_token(scan_real, SEPS)?;
    info.pitch_shift_min = 1.0 + min / 100.0;
    info.pitch_shift_max = 1.0 + max / 100.0;
    Ok(())
}

/// `AudioEventInfo::m_audioEventInfo`. The original's table has no end
/// marker, so an unknown field reads past it; here it is an unknown field.
fn field_table() -> Vec<(&'static [u8], FieldParser<AudioEventInfo>)> {
    let mut table: Vec<(&'static [u8], FieldParser<AudioEventInfo>)> = Vec::new();
    table.extend_from_slice(fields!(
        (b"Filename", filename, ascii),
        (b"Volume", volume, percent),
        (b"VolumeShift", volume_shift, percent),
        (b"MinVolume", min_volume, percent),
    ));
    table.push((b"PitchShift", pitch_shift));
    table.push((b"Delay", delay));
    table.extend_from_slice(fields!(
        (b"Limit", limit, int),
        (b"LoopCount", loop_count, int),
        (b"Priority", priority, priority),
    ));
    table.extend_from_slice(bits!(
        (b"Type", sound_type_bits, SOUND_TYPE_NAMES),
        (b"Control", control, AUDIO_CONTROL_NAMES),
    ));
    table.extend_from_slice(fields!(
        (b"Sounds", sounds, sounds),
        (b"SoundsNight", sounds_night, sounds),
        (b"SoundsEvening", sounds_evening, sounds),
        (b"SoundsMorning", sounds_morning, sounds),
        (b"Attack", attack_sounds, sounds),
        (b"Decay", decay_sounds, sounds),
        (b"MinRange", min_distance, real),
        (b"MaxRange", max_distance, real),
        (b"LowPassCutoff", low_pass_freq, percent),
    ));
    table
}

/// `INI::parseMusicTrackDefinition`, `parseAudioEventDefinition` and
/// `parseDialogDefinition`: `<block> <name>`. `newAudioEventInfo` gives
/// the event already of that name, if any, which is then overwritten by
/// the default (`DefaultMusicTrack`, `DefaultSoundEffect` or
/// `DefaultDialog`) when that exists: so a default defined first copies
/// itself, and an event defined again starts over from the default. With
/// a default, a music track's name is added to the track list, again each
/// time it is defined.
pub fn parse_event_definition(
    ini: &mut Ini<'_>,
    events: &mut AudioEvents,
    sound_type: AudioType,
) -> IniResult<()> {
    let name = ini.token(SEPS)?.to_vec();
    let default_name: &[u8] = match sound_type {
        AudioType::Music => b"DefaultMusicTrack",
        AudioType::SoundEffect => b"DefaultSoundEffect",
        AudioType::Streaming => b"DefaultDialog",
    };
    events.infos.entry(name.clone()).or_default();
    if let Some(default) = events.infos.get(default_name).cloned() {
        events.infos.insert(name.clone(), default);
        if sound_type == AudioType::Music {
            events.music_tracks.push(name.clone());
        }
    }
    let info = events.infos.get_mut(&name).unwrap();
    info.audio_name = name;
    info.sound_type = sound_type;
    ini.init_from_ini(info, &field_table())
}

/// `MAX_HW_PROVIDERS`.
pub const MAX_HW_PROVIDERS: usize = 4;

/// `TheSpeakerTypes`.
pub const SPEAKER_TYPES: [&str; 6] = [
    "2 Speakers",
    "Headphones",
    "Surround Sound",
    "4 Speaker",
    "5.1 Surround",
    "7.1 Surround",
];

/// `AudioSettings`. 1.04's constructor (`AudioManager::AudioManager`) zeroes
/// the folder strings and sets [`RangeVolumeFade`]; the other fields a file
/// leaves out are whatever the memory held, zero here.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AudioSettings {
    pub audio_root: Vec<u8>,
    pub sounds_folder: Vec<u8>,
    pub music_folder: Vec<u8>,
    pub streaming_folder: Vec<u8>,
    pub sounds_extension: Vec<u8>,
    pub use_digital: bool,
    pub use_midi: bool,
    pub output_rate: i32,
    pub output_bits: i32,
    pub output_channels: i32,
    pub sample_count_2d: i32,
    pub sample_count_3d: i32,
    pub stream_count: i32,
    pub global_min_range: i32,
    pub global_max_range: i32,
    /// In frames.
    pub drawable_ambient_frames: u32,
    /// In frames.
    pub fade_audio_frames: u32,
    pub max_cache_size: u32,
    pub min_volume: f32,
    /// `Use3DSoundRangeVolumeFade` and `3DSoundRangeVolumeFadeExponent`.
    pub range_volume_fade: RangeVolumeFade,
    /// `Preferred3DHW1` to `4`, then `Preferred3DSW`.
    pub preferred_3d_provider: [Vec<u8>; MAX_HW_PROVIDERS + 1],
    pub relative_2d_volume: f32,
    pub default_sound_volume: f32,
    pub default_3d_sound_volume: f32,
    pub default_speech_volume: f32,
    pub default_music_volume: f32,
    /// An index into [`SPEAKER_TYPES`].
    pub default_speaker_type_2d: u32,
    pub default_speaker_type_3d: u32,
    pub microphone_desired_height_above_terrain: f32,
    pub microphone_max_percentage_between_ground_and_camera: f32,
    pub zoom_min_distance: f32,
    pub zoom_max_distance: f32,
    pub zoom_sound_volume_percentage_amount: f32,
}

/// 1.04's fade of a 3D sound's effective volume between its MinRange and
/// MaxRange (`MilesAudioManager::getEffectiveVolume`): `1 - ((d - min) /
/// (max - min))^exponent`. The `AudioSettings` constructor sets it on with
/// exponent 4, and no shipped AudioSettings.ini changes either field.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RangeVolumeFade {
    pub enabled: bool,
    pub exponent: f32,
}

impl Default for RangeVolumeFade {
    fn default() -> Self {
        Self {
            enabled: true,
            exponent: 4.0,
        }
    }
}

/// `parseSpeakerType`: `INI::parseAsciiString` (one token unless quoted)
/// matched exactly against the speaker types, else 0.
fn speaker_type(ini: &mut Ini<'_>) -> IniResult<u32> {
    let name = ini.ascii_string();
    let index = SPEAKER_TYPES.iter().position(|t| t.as_bytes() == name);
    Ok(index.unwrap_or(0) as u32)
}

fn boolean(ini: &mut Ini<'_>) -> IniResult<bool> {
    ini.parse_bool()
}

fn unsigned(ini: &mut Ini<'_>) -> IniResult<u32> {
    ini.parse_unsigned_int()
}

macro_rules! settings {
    ($(($name:literal, $field:ident $(. $sub:ident)? $([$index:literal])?, $parse:expr)),* $(,)?) => {
        &[$(($name, {
            fn parse(ini: &mut Ini<'_>, target: &mut AudioSettings) -> IniResult<()> {
                target.$field $(. $sub)? $([$index])? = $parse(ini)?;
                Ok(())
            }
            parse
        })),*]
    };
}

/// `INI::parseAudioSettingsDefinition`: `AudioSettings`, without a name,
/// over the one settings.
pub fn parse_audio_settings_definition(
    ini: &mut Ini<'_>,
    settings: &mut AudioSettings,
) -> IniResult<()> {
    let fields: &[(&[u8], FieldParser<AudioSettings>)] = settings!(
        (b"AudioRoot", audio_root, ascii),
        (b"SoundsFolder", sounds_folder, ascii),
        (b"MusicFolder", music_folder, ascii),
        (b"StreamingFolder", streaming_folder, ascii),
        (b"SoundsExtension", sounds_extension, ascii),
        (b"UseDigital", use_digital, boolean),
        (b"UseMidi", use_midi, boolean),
        (b"OutputRate", output_rate, int),
        (b"OutputBits", output_bits, int),
        (b"OutputChannels", output_channels, int),
        (b"SampleCount2D", sample_count_2d, int),
        (b"SampleCount3D", sample_count_3d, int),
        (b"StreamCount", stream_count, int),
        (b"Preferred3DHW1", preferred_3d_provider[0], ascii),
        (b"Preferred3DHW2", preferred_3d_provider[1], ascii),
        (b"Preferred3DHW3", preferred_3d_provider[2], ascii),
        (b"Preferred3DHW4", preferred_3d_provider[3], ascii),
        (b"Preferred3DSW", preferred_3d_provider[4], ascii),
        (
            b"Default2DSpeakerType",
            default_speaker_type_2d,
            speaker_type
        ),
        (
            b"Default3DSpeakerType",
            default_speaker_type_3d,
            speaker_type
        ),
        (b"MinSampleVolume", min_volume, percent),
        (
            b"Use3DSoundRangeVolumeFade",
            range_volume_fade.enabled,
            boolean
        ),
        (
            b"3DSoundRangeVolumeFadeExponent",
            range_volume_fade.exponent,
            real
        ),
        (b"GlobalMinRange", global_min_range, int),
        (b"GlobalMaxRange", global_max_range, int),
        (
            b"TimeBetweenDrawableSounds",
            drawable_ambient_frames,
            parse_duration_unsigned_int
        ),
        (
            b"TimeToFadeAudio",
            fade_audio_frames,
            parse_duration_unsigned_int
        ),
        (b"AudioFootprintInBytes", max_cache_size, unsigned),
        (b"Relative2DVolume", relative_2d_volume, percent),
        (b"DefaultSoundVolume", default_sound_volume, percent),
        (b"Default3DSoundVolume", default_3d_sound_volume, percent),
        (b"DefaultSpeechVolume", default_speech_volume, percent),
        (b"DefaultMusicVolume", default_music_volume, percent),
        (
            b"MicrophoneDesiredHeightAboveTerrain",
            microphone_desired_height_above_terrain,
            real
        ),
        (
            b"MicrophoneMaxPercentageBetweenGroundAndCamera",
            microphone_max_percentage_between_ground_and_camera,
            percent
        ),
        (b"ZoomMinDistance", zoom_min_distance, real),
        (b"ZoomMaxDistance", zoom_max_distance, real),
        (
            b"ZoomSoundVolumePercentageAmount",
            zoom_sound_volume_percentage_amount,
            percent
        ),
    );
    ini.init_from_ini(settings, fields)
}

/// `MiscAudio::m_fieldParseTable`'s fields, in order.
pub const MISC_AUDIO_FIELDS: [&str; 36] = [
    "RadarNotifyUnitUnderAttackSound",
    "RadarNotifyHarvesterUnderAttackSound",
    "RadarNotifyStructureUnderAttackSound",
    "RadarNotifyUnderAttackSound",
    "RadarNotifyInfiltrationSound",
    "RadarNotifyOnlineSound",
    "RadarNotifyOfflineSound",
    "DefectorTimerTickSound",
    "DefectorTimerDingSound",
    "LockonTickSound",
    "AllCheerSound",
    "BattleCrySound",
    "GUIClickSound",
    "NoCanDoSound",
    "StealthDiscoveredSound",
    "StealthNeutralizedSound",
    "MoneyDepositSound",
    "MoneyWithdrawSound",
    "BuildingDisabled",
    "BuildingReenabled",
    "VehicleDisabled",
    "VehicleReenabled",
    "SplatterVehiclePilotsBrain",
    "TerroristInCarMoveVoice",
    "TerroristInCarAttackVoice",
    "TerroristInCarSelectVoice",
    "CrateHeal",
    "CrateShroud",
    "CrateSalvage",
    "CrateFreeUnit",
    "CrateMoney",
    "UnitPromoted",
    "RepairSparks",
    "SabotageShutDownBuilding",
    "SabotageResetTimeBuilding",
    "AircraftWheelScreech",
];

/// `MiscAudio`: the event name of each of [`MISC_AUDIO_FIELDS`].
#[derive(Debug, Clone, PartialEq)]
pub struct MiscAudio {
    pub sounds: [Vec<u8>; MISC_AUDIO_FIELDS.len()],
}

impl Default for MiscAudio {
    fn default() -> Self {
        MiscAudio {
            sounds: std::array::from_fn(|_| Vec::new()),
        }
    }
}

impl MiscAudio {
    /// The event name read for a field.
    pub fn sound(&self, field: &str) -> Option<&[u8]> {
        let index = MISC_AUDIO_FIELDS.iter().position(|&f| f == field)?;
        Some(&self.sounds[index])
    }
}

/// `INI::parseMiscAudio`: `MiscAudio`, without a name, each field an
/// `INI::parseAudioEventRTS`.
pub fn parse_misc_audio(ini: &mut Ini<'_>, misc: &mut MiscAudio) -> IniResult<()> {
    ini.init_from_ini_any(misc, |ini, misc, field| {
        let Some(index) = MISC_AUDIO_FIELDS.iter().position(|f| f.as_bytes() == field) else {
            return Err(ini.unknown_field(field));
        };
        parse_audio_event_rts(ini, &mut misc.sounds[index])
    })
}
