//! The audio event bank: the INI definitions (`AudioManager::init`'s load
//! order), filename choice (`AudioEventRTS::generateFilename`,
//! `generatePlayInfo`, `adjustForLocalization`) and a cache of decoded
//! files read through the game's file system.

use iron_dunes_data::audio::{AudioEventInfo, AudioEvents, AudioType};
use iron_dunes_formats::audio::{decode_wav, Pcm, WavError};
use iron_dunes_formats::ini::LoadType;
use iron_dunes_formats::mp3::decode_mp3;
use iron_dunes_formats::vfs::FileSystem;
use std::collections::HashMap;
use std::sync::Arc;

/// Bit indices into `AudioEventInfo::control` (`AUDIO_CONTROL_NAMES`).
pub const AC_LOOP: u32 = 1 << 0;
pub const AC_RANDOM: u32 = 1 << 1;
pub const AC_INTERRUPT: u32 = 1 << 4;
/// Bit indices into `AudioEventInfo::sound_type_bits` (`SOUND_TYPE_NAMES`).
pub const ST_UI: u32 = 1 << 0;
pub const ST_WORLD: u32 = 1 << 1;
pub const ST_SHROUDED: u32 = 1 << 2;
pub const ST_GLOBAL: u32 = 1 << 3;
pub const ST_VOICE: u32 = 1 << 4;
pub const ST_PLAYER: u32 = 1 << 5;
pub const ST_ALLIES: u32 = 1 << 6;
pub const ST_ENEMIES: u32 = 1 << 7;
pub const ST_EVERYONE: u32 = 1 << 8;
/// `AP_CRITICAL` in `AUDIO_PRIORITY_NAMES`.
pub const AP_CRITICAL: usize = 4;

/// `GetRegistryLanguage()` for the installed English game.
const LANGUAGE: &[u8] = b"English";

/// The INI files `AudioManager::init` loads, in order.
pub(crate) const AUDIO_INIS: [&[u8]; 10] = [
    b"Data\\INI\\AudioSettings.ini",
    b"Data\\INI\\Default\\Music.ini",
    b"Data\\INI\\Music.ini",
    b"Data\\INI\\Default\\SoundEffects.ini",
    b"Data\\INI\\SoundEffects.ini",
    b"Data\\INI\\Default\\Speech.ini",
    b"Data\\INI\\Speech.ini",
    b"Data\\INI\\Default\\Voice.ini",
    b"Data\\INI\\Voice.ini",
    b"Data\\INI\\MiscAudio.ini",
];

/// The built-in audio events of the secret unit (not in retail).
pub(crate) const KAIJU_AUDIO: &[u8] = b"Data\\INI\\IDTectAudio.ini";

/// A sound ready for the mixer: the portions to play in order (attack,
/// sound, decay), and the per-play values from `generatePlayInfo`.
#[derive(Debug, Clone)]
pub struct Resolved {
    pub event: Vec<u8>,
    pub portions: Vec<Arc<Pcm>>,
    /// `m_volume * m_volumeShift`.
    pub volume: f32,
    pub pitch: f32,
    /// Milliseconds before the first portion.
    pub delay_ms: f32,
    pub min_distance: f32,
    pub max_distance: f32,
    pub limit: i32,
    pub interrupt: bool,
    pub priority: usize,
    pub world: bool,
    /// The index of the sound (not attack or decay) in `portions`.
    pub main: usize,
    /// `AC_LOOP`, and `m_loopCount` as `generatePlayInfo` copies it from
    /// `LoopCount` (0 loops forever: `isPermanentSound`).
    pub looping: bool,
    pub loop_count: i32,
    /// For a looping sound effect, every file of `Sounds` (`None` when it
    /// failed to load): `startNextLoop` calls `generateFilename` again for
    /// each loop, which picks anew.
    pub choices: Vec<Option<Arc<Pcm>>>,
    /// `AC_RANDOM`, and `m_playingAudioIndex` after this play's pick.
    pub random: bool,
    pub pick: i32,
    /// `DelayMin` and `DelayMax` in milliseconds, drawn again per loop.
    pub delay_range: (f32, f32),
    /// Seeds the voice's own `GameAudioRandomValue` draws for its loops.
    pub seed: u64,
    /// `AudioEventInfo::m_type`, the `ST_` bits.
    pub type_bits: u32,
    /// `ST_GLOBAL` or `AP_CRITICAL`: played whatever the distance.
    pub everywhere: bool,
    /// `AT_Streaming` (speech and dialog), heard at `m_speechVolume`.
    pub streaming: bool,
}

impl Resolved {
    /// `AudioEventRTS::isPermanentSound` (from the event info).
    pub fn permanent(&self) -> bool {
        self.looping && self.loop_count == 0
    }

    /// A sound with one portion played once (tests, music).
    pub fn once(event: Vec<u8>, pcm: Arc<Pcm>) -> Self {
        Self {
            event,
            portions: vec![pcm],
            volume: 1.0,
            pitch: 1.0,
            delay_ms: 0.0,
            min_distance: 0.0,
            max_distance: 0.0,
            limit: 0,
            interrupt: false,
            priority: 0,
            world: false,
            main: 0,
            looping: false,
            loop_count: 1,
            choices: Vec::new(),
            random: false,
            pick: 0,
            delay_range: (0.0, 0.0),
            seed: 1,
            type_bits: ST_EVERYONE,
            everywhere: false,
            streaming: false,
        }
    }
}

/// `AudioEventRTS::generateFilename`'s choice among `count` sounds after
/// `index` (`m_playingAudioIndex`): random avoids repeating the last
/// pick when there are more than two, sequential steps on.
pub fn next_pick(random: bool, index: i32, count: i32, rng: &mut AudioRandom) -> i32 {
    if random {
        let mut which = rng.int(0, count - 1);
        if which == index && count > 2 {
            which = (which + 1) % count;
        }
        which
    } else {
        (index + 1).rem_euclid(count)
    }
}

/// An xorshift generator for `GameAudioRandomValue`: client-side choices
/// that never touch the logic's random streams.
#[derive(Debug, Clone)]
pub struct AudioRandom(u64);

impl AudioRandom {
    pub fn new(seed: u64) -> Self {
        Self(seed | 1)
    }

    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    /// An integer in `lo..=hi`.
    pub fn int(&mut self, lo: i32, hi: i32) -> i32 {
        if hi <= lo {
            return lo;
        }
        lo + (self.next() % (hi - lo + 1) as u64) as i32
    }

    /// A seed for another generator.
    pub fn next_seed(&mut self) -> u64 {
        self.next()
    }

    /// A real in `lo..=hi`.
    pub fn real(&mut self, lo: f32, hi: f32) -> f32 {
        let unit = (self.next() >> 40) as f32 / (1u64 << 24) as f32;
        lo + (hi - lo) * unit
    }
}

pub struct Bank {
    fs: FileSystem,
    pub events: AudioEvents,
    /// `Eva::init`'s `Data\INI\Eva` definitions.
    pub eva: iron_dunes_data::eva::Eva,
    /// Decoded files by archive path; `None` when missing or undecodable.
    cache: HashMap<Vec<u8>, Option<Arc<Pcm>>>,
    /// `m_playingAudioIndex` per event name.
    playing_index: HashMap<Vec<u8>, i32>,
    pub rng: AudioRandom,
    /// Files that failed to load, reported once each.
    pub failures: Vec<String>,
}

impl Bank {
    /// The game's file system, for the client data audio reads besides
    /// its own INIs (`DamageFX`).
    pub fn file_system(&mut self) -> &mut FileSystem {
        &mut self.fs
    }

    /// Loads the audio INIs from `fs`, which the bank keeps for reading
    /// sound files.
    pub fn load(mut fs: FileSystem) -> Self {
        let mut data = iron_dunes_data::GameData::default();
        for name in AUDIO_INIS {
            let mut bytes = Vec::new();
            if matches!(fs.copy(name, &mut bytes), Ok(Some(_))) {
                if let Err(e) = data.load_ini(&bytes, LoadType::Overwrite, None) {
                    eprintln!("audio: {}: {e:?}", String::from_utf8_lossy(name));
                }
            }
        }
        // Not in retail: the secret unit's own sounds, built into the
        // program (`iron_dunes_formats::vfs::BUILTIN`), under names no game
        // event uses.
        let mut bytes = Vec::new();
        if matches!(fs.copy(KAIJU_AUDIO, &mut bytes), Ok(Some(_))) {
            if let Err(e) = data.load_ini(&bytes, LoadType::Overwrite, None) {
                eprintln!("audio: IDTectAudio.ini: {e:?}");
            }
        }
        // `Eva::init`: `loadFileDirectory("Data\INI\Eva")`.
        let mut bytes = Vec::new();
        if matches!(fs.copy(b"Data\\INI\\Eva.ini", &mut bytes), Ok(Some(_))) {
            if let Err(e) = data.load_ini(&bytes, LoadType::Overwrite, None) {
                eprintln!("audio: Eva.ini: {e:?}");
            }
        }
        Self {
            fs,
            events: std::mem::take(&mut data.audio),
            eva: std::mem::take(&mut data.eva),
            cache: HashMap::new(),
            playing_index: HashMap::new(),
            rng: AudioRandom::new(0x1d_a7_5e_ed),
            failures: Vec::new(),
        }
    }

    /// `generateFilenamePrefix`.
    fn prefix(&self, sound_type: AudioType, localized: bool) -> Vec<u8> {
        filename_prefix(&self.events.settings, sound_type, localized)
    }

    /// `generateFilenamePrefix + name + generateFilenameExtension`, then
    /// `adjustForLocalization`: the language folder wins when it holds the
    /// file.
    fn path(&mut self, sound_type: AudioType, name: &[u8], extension: bool) -> Vec<u8> {
        let mut file = name.to_vec();
        if extension && sound_type != AudioType::Music {
            file.push(b'.');
            file.extend_from_slice(&self.events.settings.sounds_extension);
        }
        let mut localized = self.prefix(sound_type, true);
        localized.extend_from_slice(&file);
        if self.cache.get(&localized).is_some_and(Option::is_some) {
            return localized;
        }
        if !self.cache.contains_key(&localized) {
            let pcm = self.read(&localized);
            let found = pcm.is_some();
            self.cache.insert(localized.clone(), pcm);
            if found {
                return localized;
            }
        }
        let mut plain = self.prefix(sound_type, false);
        plain.extend_from_slice(&file);
        plain
    }

    fn read(&mut self, path: &[u8]) -> Option<Arc<Pcm>> {
        let mut bytes = Vec::new();
        match self.fs.copy(path, &mut bytes) {
            Ok(Some(_)) => {}
            _ => return None,
        }
        match decode_sound(&bytes) {
            Ok(pcm) if pcm.frames() > 0 => Some(Arc::new(pcm)),
            Ok(_) => None,
            Err(e) => {
                self.failures
                    .push(format!("{}: {e}", String::from_utf8_lossy(path)));
                None
            }
        }
    }

    /// A music track's file (`AT_Music`: `AudioRoot\MusicFolder\Filename`,
    /// localized first) and its volume, read but not decoded, so that a
    /// thread can decode it.
    pub fn music_file(&mut self, track: &[u8]) -> Option<(Vec<u8>, f32)> {
        let info = self.events.find(track)?;
        if info.filename.is_empty() {
            return None;
        }
        let (filename, volume) = (info.filename.clone(), info.volume);
        let mut bytes = Vec::new();
        for localized in [true, false] {
            let mut path = self.prefix(AudioType::Music, localized);
            path.extend_from_slice(&filename);
            bytes.clear();
            if matches!(self.fs.copy(&path, &mut bytes), Ok(Some(_))) {
                return Some((bytes, volume));
            }
        }
        self.failures
            .push(format!("{}: missing", String::from_utf8_lossy(&filename)));
        None
    }

    fn load_pcm(&mut self, path: Vec<u8>) -> Option<Arc<Pcm>> {
        if let Some(entry) = self.cache.get(&path) {
            return entry.clone();
        }
        let pcm = self.read(&path);
        if pcm.is_none()
            && !self
                .failures
                .iter()
                .any(|f| f.as_bytes().starts_with(&path))
        {
            self.failures
                .push(format!("{}: missing", String::from_utf8_lossy(&path)));
        }
        self.cache.insert(path, pcm.clone());
        pcm
    }

    /// The event's `ST_` bits, for the filters that run before a play is
    /// resolved (`shouldPlayLocally`); `None` for an unknown event.
    pub fn type_bits(&self, event: &[u8]) -> Option<(u32, AudioType)> {
        self.events
            .find(event)
            .map(|i| (i.sound_type_bits, i.sound_type))
    }

    /// Chooses the file to play for `event` and the play values, or `None`
    /// for an unknown or silent event: `addAudioEvent`'s
    /// `generateFilename` then `generatePlayInfo`, in that order of draws.
    pub fn resolve(&mut self, event: &[u8]) -> Option<Resolved> {
        let info: AudioEventInfo = self.events.find(event)?.clone();
        let min_volume = self.events.settings.min_volume;
        let delay_range = (
            info.delay_min as f32,
            info.delay_max.max(info.delay_min) as f32,
        );
        let random = info.control & AC_RANDOM != 0;
        let looping = info.control & AC_LOOP != 0;
        let mut choices = Vec::new();
        let (main, pick, delay_ms) = match info.sound_type {
            AudioType::Music | AudioType::Streaming => {
                if info.filename.is_empty() {
                    return None;
                }
                let path = self.path(info.sound_type, &info.filename, false);
                // `generateFilename` returns before drawing a delay.
                (self.load_pcm(path)?, -1, 0.0)
            }
            AudioType::SoundEffect => {
                if info.sounds.is_empty() {
                    return None;
                }
                let count = info.sounds.len() as i32;
                let index = *self.playing_index.get(event).unwrap_or(&-1);
                let which = next_pick(random, index, count, &mut self.rng);
                // `addAudioEvent` writes the pick back to the caller's
                // event (`setPlayingAudioIndex`); kept here per name.
                self.playing_index.insert(event.to_vec(), which);
                let delay_ms = self.rng.real(delay_range.0, delay_range.1);
                if looping {
                    for name in &info.sounds {
                        let path = self.path(info.sound_type, name, true);
                        choices.push(self.load_pcm(path));
                    }
                }
                let path = self.path(info.sound_type, &info.sounds[which as usize], true);
                (self.load_pcm(path)?, which, delay_ms)
            }
        };
        // `generatePlayInfo`.
        let pitch = self.rng.real(info.pitch_shift_min, info.pitch_shift_max);
        let volume_shift = self.rng.real(1.0 + info.volume_shift, 1.0);
        let mut portions = Vec::with_capacity(3);
        if !info.attack_sounds.is_empty() {
            let pick = self.rng.int(0, info.attack_sounds.len() as i32 - 1) as usize;
            let path = self.path(info.sound_type, &info.attack_sounds[pick], true);
            portions.extend(self.load_pcm(path));
        }
        let main_index = portions.len();
        portions.push(main);
        if !info.decay_sounds.is_empty() {
            let pick = self.rng.int(0, info.decay_sounds.len() as i32 - 1) as usize;
            let path = self.path(info.sound_type, &info.decay_sounds[pick], true);
            portions.extend(self.load_pcm(path));
        }
        let volume = info.volume * volume_shift;
        // `addAudioEvent` culls muted audio by `getVolume`, the event's
        // volume without its shift.
        if info.volume < min_volume {
            return None;
        }
        let seed = self.rng.next_seed();
        Some(Resolved {
            event: event.to_vec(),
            portions,
            volume,
            pitch: if pitch > 0.0 { pitch } else { 1.0 },
            delay_ms,
            min_distance: info.min_distance,
            max_distance: info.max_distance,
            limit: info.limit,
            interrupt: info.control & AC_INTERRUPT != 0,
            priority: info.priority,
            world: info.sound_type_bits & ST_WORLD != 0,
            main: main_index,
            looping,
            loop_count: info.loop_count,
            choices,
            random,
            pick,
            delay_range,
            seed,
            type_bits: info.sound_type_bits,
            everywhere: info.sound_type_bits & ST_GLOBAL != 0 || info.priority == AP_CRITICAL,
            streaming: info.sound_type == AudioType::Streaming,
        })
    }
}

/// `generateFilenamePrefix`: `AudioRoot\Folder\`, with the language's
/// folder after it when `localized`.
pub(crate) fn filename_prefix(
    s: &iron_dunes_data::audio::AudioSettings,
    sound_type: AudioType,
    localized: bool,
) -> Vec<u8> {
    let mut out = s.audio_root.clone();
    out.push(b'\\');
    out.extend_from_slice(match sound_type {
        AudioType::Music => &s.music_folder,
        AudioType::Streaming => &s.streaming_folder,
        AudioType::SoundEffect => &s.sounds_folder,
    });
    out.push(b'\\');
    if localized {
        out.extend_from_slice(LANGUAGE);
        out.push(b'\\');
    }
    out
}

/// Decodes a WAVE file, or an MP3 when it is not RIFF.
pub fn decode_sound(bytes: &[u8]) -> Result<Pcm, String> {
    match decode_wav(bytes) {
        Err(WavError::NotRiff) => decode_mp3(bytes).map_err(|e| e.to_string()),
        other => other.map_err(|e| e.to_string()),
    }
}

#[cfg(test)]
mod kaiju_tests {
    use super::*;

    #[test]
    fn the_secret_units_sounds_are_built_in() {
        // Needs the game's install (its AudioSettings.ini names the sounds
        // folder); skipped without it.
        let Ok(fs) =
            iron_dunes_tools::headless::InstallPaths::from_env().and_then(|p| p.open_file_system())
        else {
            return;
        };
        let mut bank = Bank::load(fs);
        for event in [
            &b"IDTectVoiceSelect"[..],
            b"IDTectVoiceMove",
            b"IDTectVoiceAttack",
            b"IDTectMoveStart",
            b"IDTectRoarAbility",
            b"IDTectStompAbility",
            b"IDTectBurrowAbility",
        ] {
            assert!(
                bank.resolve(event).is_some(),
                "{}",
                String::from_utf8_lossy(event)
            );
        }
    }
}
