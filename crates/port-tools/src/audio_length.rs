// Based on EA's GameAudio.cpp (AudioManager::getAudioLengthMS),
// AudioEventRTS.cpp (generateFilename, generatePlayInfo,
// generateFilenamePrefix, adjustForLocalization) and MilesAudioManager.cpp
// (getFileLengthMS); see reference/checkouts/ea/GeneralsMD/Code/.
// Copyright 2025 Electronic Arts Inc.; original (c) 2001-2003 Electronic Arts Inc.
// Modified Rust implementation, 2026. GPL v3 or later with additional terms.
// See LICENSE.md.
//! `TheAudio->getAudioLengthMS` for the script engine's
//! `HAS_FINISHED_SPEECH` and `HAS_FINISHED_AUDIO`: an event's attack,
//! sound and decay files' lengths, read from the installation the first
//! time an event is asked about.
use crate::headless::InstallPaths;
use oxide_hour_data::audio::{AudioEventInfo, AudioEvents, AudioType};
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::object::ObjectList;
use oxide_hour_logic::script_engine::{set_audio_length, AudioLengthHook};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// `GetRegistryLanguage` of an English installation.
const LANGUAGE: &[u8] = b"English";

struct Lengths {
    paths: InstallPaths,
    /// Opened on the first question; `None` inside once it failed.
    fs: Option<Option<FileSystem>>,
    audio: AudioEvents,
    by_file: HashMap<Vec<u8>, f32>,
}

impl Lengths {
    fn fs(&mut self) -> Option<&mut FileSystem> {
        let paths = &self.paths;
        self.fs
            .get_or_insert_with(|| paths.open_file_system().ok())
            .as_mut()
    }

    /// `generateFilenamePrefix`.
    fn prefix(&self, sound_type: AudioType, localized: bool) -> Vec<u8> {
        let s = &self.audio.settings;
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

    /// `generateFilenameExtension`.
    fn extension(&self, sound_type: AudioType) -> Vec<u8> {
        if sound_type == AudioType::Music {
            return Vec::new();
        }
        let mut out = b".".to_vec();
        out.extend_from_slice(&self.audio.settings.sounds_extension);
        out
    }

    /// `adjustForLocalization`: the language folder's file, if it exists.
    fn localize(&mut self, sound_type: AudioType, path: Vec<u8>) -> Vec<u8> {
        let Some(slash) = path.iter().rposition(|&b| b == b'\\') else {
            return path;
        };
        let mut localized = self.prefix(sound_type, true);
        localized.extend_from_slice(&path[slash + 1..]);
        let exists = self
            .fs()
            .is_some_and(|fs| fs.resolve(&localized).ok().flatten().is_some());
        if exists {
            localized
        } else {
            path
        }
    }

    /// `MilesAudioManager::getFileLengthMS`: the stream's length in whole
    /// milliseconds, 0 for no file.
    fn file_length_ms(&mut self, path: &[u8]) -> f32 {
        if path.is_empty() {
            return 0.0;
        }
        if let Some(&ms) = self.by_file.get(path) {
            return ms;
        }
        let mut bytes = Vec::new();
        let read = self
            .fs()
            .is_some_and(|fs| matches!(fs.copy(path, &mut bytes), Ok(Some(_))));
        let ms = if read { stream_length_ms(&bytes) } else { 0 };
        let ms = ms as f32;
        self.by_file.insert(path.to_vec(), ms);
        ms
    }

    /// `AudioManager::getAudioLengthMS` of a new `AudioEventRTS` for the
    /// event: `generateFilename` and `generatePlayInfo` on a copy, then
    /// the attack, sound and decay files' lengths summed.
    fn event_length_ms(&mut self, name: &[u8]) -> f32 {
        let Some(info) = self.audio.find(name).cloned() else {
            return 0.0;
        };
        let attack = self.part(&info, &info.attack_sounds);
        let sound = self.sound_file(&info);
        let decay = self.part(&info, &info.decay_sounds);
        let attack = self.file_length_ms(&attack);
        let sound = self.file_length_ms(&sound);
        let decay = self.file_length_ms(&decay);
        attack + sound + decay
    }

    /// `generateFilename`: music and streams name their file. A sound
    /// effect's index is `++m_playingAudioIndex` from -1, so the first;
    /// an `AC_RANDOM` event draws it from the audio random stream, which
    /// the logic cannot follow, so the first stands in for it too.
    fn sound_file(&mut self, info: &AudioEventInfo) -> Vec<u8> {
        let mut path = self.prefix(info.sound_type, false);
        match info.sound_type {
            AudioType::Music | AudioType::Streaming => path.extend_from_slice(&info.filename),
            AudioType::SoundEffect => {
                let Some(first) = info.sounds.first() else {
                    return Vec::new();
                };
                path.extend_from_slice(first);
                path.extend_from_slice(&self.extension(info.sound_type));
            }
        }
        self.localize(info.sound_type, path)
    }

    /// `generatePlayInfo`'s attack or decay file: drawn from the audio
    /// random stream for a non-logical event; the first stands in.
    fn part(&mut self, info: &AudioEventInfo, sounds: &[Vec<u8>]) -> Vec<u8> {
        let Some(first) = sounds.first() else {
            return Vec::new();
        };
        let mut path = self.prefix(info.sound_type, false);
        path.extend_from_slice(first);
        path.extend_from_slice(&self.extension(info.sound_type));
        self.localize(info.sound_type, path)
    }
}

/// A stream's length in milliseconds as Miles reports it: a RIFF WAVE
/// file's `data` bytes over its average bytes per second, an MP3's decoded
/// frames over its rate; 0 for anything else.
pub fn stream_length_ms(bytes: &[u8]) -> u64 {
    if bytes.get(0..4) == Some(b"RIFF") && bytes.get(8..12) == Some(b"WAVE") {
        let mut at = 12;
        let mut bytes_per_second = 0u64;
        while let Some(header) = bytes.get(at..at + 8) {
            let size = u32::from_le_bytes(header[4..8].try_into().expect("4 bytes")) as usize;
            let body = at + 8;
            match &header[0..4] {
                b"fmt " => {
                    bytes_per_second = bytes
                        .get(body + 8..body + 12)
                        .map_or(0, |b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
                        .into();
                }
                b"data" => {
                    if bytes_per_second == 0 {
                        return 0;
                    }
                    let size = size.min(bytes.len() - body) as u64;
                    return size * 1000 / bytes_per_second;
                }
                _ => {}
            }
            at = body + size + (size & 1);
        }
        return 0;
    }
    match oxide_hour_formats::mp3::decode_mp3(bytes) {
        Ok(pcm) if pcm.sample_rate > 0 => pcm.frames() as u64 * 1000 / u64::from(pcm.sample_rate),
        _ => 0,
    }
}

/// The hook for a game on `paths`'s installation with these audio events.
pub fn audio_length_hook(paths: &InstallPaths, audio: &AudioEvents) -> AudioLengthHook {
    let lengths = RefCell::new(Lengths {
        paths: paths.clone(),
        fs: None,
        audio: audio.clone(),
        by_file: HashMap::new(),
    });
    AudioLengthHook(Rc::new(move |name: &[u8]| {
        lengths.borrow_mut().event_length_ms(name)
    }))
}

/// [`audio_length_hook`] given to the list's script engine.
pub fn set_audio_lengths(list: &mut ObjectList, paths: &InstallPaths, audio: &AudioEvents) {
    set_audio_length(list, audio_length_hook(paths, audio));
}

#[cfg(test)]
mod tests {
    use super::stream_length_ms;

    fn wav(format: u16, bytes_per_second: u32, data: usize) -> Vec<u8> {
        let mut out = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
        out.extend_from_slice(&16u32.to_le_bytes());
        out.extend_from_slice(&format.to_le_bytes());
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&44100u32.to_le_bytes());
        out.extend_from_slice(&bytes_per_second.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(b"fact");
        out.extend_from_slice(&4u32.to_le_bytes());
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(b"data");
        out.extend_from_slice(&(data as u32).to_le_bytes());
        out.resize(out.len() + data, 0);
        out
    }

    #[test]
    fn a_wave_lasts_its_data_over_its_byte_rate_in_whole_milliseconds() {
        // ijarwe2a.wav: 16-bit mono PCM, 108556 data bytes: 1230 ms, which
        // is 36 logic frames, as retail's GC_Stealth waits.
        assert_eq!(stream_length_ms(&wav(1, 88200, 108556)), 1230);
        // tstea095.wav: IMA ADPCM at 22125 bytes a second, 104448 bytes.
        assert_eq!(stream_length_ms(&wav(0x11, 22125, 104448)), 4720);
        assert_eq!(stream_length_ms(b"not audio"), 0);
    }
}
