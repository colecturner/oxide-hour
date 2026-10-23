// Based on EA's INIAudioEventInfo.cpp, AudioEventInfo.h and GameAudio.cpp;
// see reference/game_data.json.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `MusicTrack`, `AudioEvent` and `DialogEvent` blocks.
use crate::fields::parse_bit_string32;
use iron_dunes_formats::ini::{scan_int, scan_real, FieldParser, Ini, IniResult, SEPS};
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

/// The audio manager's event infos and music track names.
#[derive(Debug, Clone, Default)]
pub struct AudioEvents {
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
