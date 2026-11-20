use oxide_hour_data::audio::{AudioType, AUDIO_PRIORITY_NAMES};
use oxide_hour_data::GameData;
use oxide_hour_formats::ini::{IniErrorKind, LoadType};
use oxide_hour_formats::vfs::FileSystem;
use std::path::Path;

mod common;

use common::load;

const EVENTS: &str = "\
MusicTrack Early
  Filename = early.mp3
End
MusicTrack DefaultMusicTrack
  Volume = 50%
End
MusicTrack Track1
  Filename = track1.mp3
End
AudioEvent DefaultSoundEffect
  Volume = 80
  Priority = normal
  Type = WORLD SHROUDED EVERYONE
  Control = RANDOM
  MinRange = 175
  Sounds = default
End
AudioEvent Boom
  PitchShift = -10 20
  Delay = 30 60
  Control = +LOOP
  Sounds = a, b c=d
  SoundsNight
  LowPassCutoff = 25%
End
AudioEvent Boom
  Limit = 3
End
DialogEvent Speech
  Filename = speech.wav
End
";

#[test]
fn audio_events_follow_the_original() {
    let mut data = GameData::default();
    load(&mut data, EVENTS).unwrap();
    let audio = &data.audio;
    // Only tracks read while a default exists are listed, the default
    // itself among them, as it copies itself.
    assert_eq!(audio.music_tracks, [&b"DefaultMusicTrack"[..], b"Track1"]);
    let track = audio.find(b"Track1").unwrap();
    assert_eq!((track.volume, track.sound_type), (0.5, AudioType::Music));
    assert_eq!(audio.find(b"Early").unwrap().volume, 0.0);
    assert!(audio.find(b"track1").is_none());
    // Defining an event again starts over from the default.
    let boom = audio.find(b"Boom").unwrap();
    assert_eq!(boom.limit, 3);
    assert_eq!(boom.pitch_shift_max, 0.0);
    assert_eq!(boom.sounds, [b"default"]);
    assert_eq!(boom.sound_type, AudioType::SoundEffect);
    assert_eq!(AUDIO_PRIORITY_NAMES[boom.priority], "NORMAL");
    assert_eq!((boom.sound_type_bits, boom.control), (0x106, 0x2));
    assert_eq!(boom.min_distance, 175.0);
    assert_eq!(boom.volume, 80.0 * 0.01);
    let speech = audio.find(b"Speech").unwrap();
    assert_eq!(speech.sound_type, AudioType::Streaming);
    assert_eq!(speech.filename, b"speech.wav");

    let mut data = GameData::default();
    let first = &EVENTS[..EVENTS.find("AudioEvent Boom\n  Limit").unwrap()];
    load(&mut data, first).unwrap();
    let boom = data.audio.find(b"Boom").unwrap();
    assert!((boom.pitch_shift_min - 0.9).abs() < 1e-6);
    assert_eq!(boom.pitch_shift_max, 1.2);
    assert_eq!((boom.delay_min, boom.delay_max), (30, 60));
    assert_eq!(boom.control, 0x3);
    assert_eq!(boom.sounds, [&b"a"[..], b"b", b"c", b"d"]);
    assert!(boom.sounds_night.is_empty());
    assert_eq!(boom.low_pass_freq, 0.25);

    let text = "\
AudioSettings
  Default2DSpeakerType = \"Headphones\"
  Default3DSpeakerType = 4 Speaker
  Preferred3DSW = Miles Fast 2D Positional Audio
  TimeToFadeAudio = 1000
  MinSampleVolume = 40%
End
MiscAudio
  GUIClickSound = GUIClick
  NoCanDoSound = NoSound
End
";
    load(&mut data, text).unwrap();
    let settings = &data.audio.settings;
    // An unquoted speaker type is one token, which matches nothing.
    assert_eq!(
        (
            settings.default_speaker_type_2d,
            settings.default_speaker_type_3d
        ),
        (1, 0)
    );
    assert_eq!(settings.preferred_3d_provider[4], b"Miles");
    assert_eq!(
        (settings.fade_audio_frames, settings.min_volume),
        (30, 40.0 * 0.01)
    );
    // 1.04's constructor fades 3D sounds over their range with exponent 4.
    assert_eq!(
        settings.range_volume_fade,
        oxide_hour_data::audio::RangeVolumeFade {
            enabled: true,
            exponent: 4.0
        }
    );
    let faded = "AudioSettings\n  Use3DSoundRangeVolumeFade = No\n  3DSoundRangeVolumeFadeExponent = 2.5\nEnd\n";
    load(&mut data, faded).unwrap();
    assert_eq!(
        data.audio.settings.range_volume_fade,
        oxide_hour_data::audio::RangeVolumeFade {
            enabled: false,
            exponent: 2.5
        }
    );
    assert_eq!(
        data.audio.misc.sound("GUIClickSound"),
        Some(&b"GUIClick"[..])
    );
    assert_eq!(data.audio.misc.sound("NoCanDoSound"), Some(&b""[..]));
    let bad = "MiscAudio\n  Unknown = 1\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::UnknownToken, 2)));
    let bad = "AudioEvent A\n  Unknown = 1\nEnd\n";
    assert_eq!(load(&mut data, bad), Err((IniErrorKind::UnknownToken, 2)));
}

/// Opt-in: OXIDE_HOUR_INSTALL=<Zero Hour dir> [OXIDE_HOUR_BASE_INSTALL=<Generals dir>].
/// Loads the music, sound effect, speech and voice files in
/// `AudioManager::init`'s order. Reads only.
#[test]
fn parses_the_stock_audio_events() {
    let Some(game) = oxide_hour_core::env::var_os("OXIDE_HOUR_INSTALL") else {
        eprintln!("skipped: set OXIDE_HOUR_INSTALL to a Zero Hour 1.04 directory");
        return;
    };
    let base = oxide_hour_core::env::var_os("OXIDE_HOUR_BASE_INSTALL");
    let mut fs = FileSystem::open(Path::new(&game), base.as_deref().map(Path::new)).unwrap();
    let mut data = GameData::default();
    let mut paths = vec!["Data\\INI\\AudioSettings.ini".to_string()];
    for name in ["Music", "SoundEffects", "Speech", "Voice"] {
        for dir in ["Data\\INI\\Default\\", "Data\\INI\\"] {
            paths.push(format!("{dir}{name}.ini"));
        }
    }
    paths.push("Data\\INI\\MiscAudio.ini".to_string());
    {
        for path in paths {
            let mut bytes = Vec::new();
            fs.copy(path.as_bytes(), &mut bytes).unwrap().unwrap();
            let result = data.load_ini(&bytes, LoadType::Overwrite, None);
            assert!(result.is_ok(), "{path}: {result:?}");
        }
    }
    let audio = &data.audio;
    let count = |t| audio.infos.values().filter(|i| i.sound_type == t).count();
    assert_eq!(
        (
            audio.infos.len(),
            count(AudioType::Music),
            count(AudioType::SoundEffect),
            count(AudioType::Streaming)
        ),
        (4048, 69, 1410, 2569)
    );
    // Every track is listed once, the default first.
    assert_eq!(audio.music_tracks.len(), 69);
    assert_eq!(audio.music_tracks[0], b"DefaultMusicTrack");
    let effect = audio.find(b"DefaultSoundEffect").unwrap();
    assert_eq!(
        (effect.limit, effect.priority, effect.sound_type_bits),
        (4, 3, 0x21)
    );
    assert_eq!(
        (effect.min_volume, effect.max_distance),
        (40.0 * 0.01, 800.0)
    );
    let settings = &audio.settings;
    assert_eq!(
        (
            settings.default_speaker_type_2d,
            settings.default_speaker_type_3d
        ),
        (0, 4)
    );
    assert_eq!(
        settings.preferred_3d_provider[4],
        b"Miles Fast 2D Positional Audio"
    );
    assert!(settings.preferred_3d_provider[2].is_empty());
    assert_eq!(
        (settings.max_cache_size, settings.fade_audio_frames),
        (4_194_304, 60)
    );
    assert_eq!(settings.relative_2d_volume, -10.0 * 0.01);
    // Two of the miscellaneous sounds are left unset.
    let unset = audio.misc.sounds.iter().filter(|s| s.is_empty()).count();
    assert_eq!(unset, 2);
    assert_eq!(audio.misc.sound("GUIClickSound"), Some(&b"GUIClick"[..]));
}
