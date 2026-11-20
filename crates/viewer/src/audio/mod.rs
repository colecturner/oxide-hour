//! Game audio for the viewer: decoded sound effects from the audio
//! archives, mixed positionally around the camera's microphone and sent to
//! the desktop's sound server or a WAV file.
//!
//! The hook API, for the playing client and the replay windows:
//! - [`AudioEngine::new`] loads the audio INIs through a `FileSystem`.
//! - [`AudioEngine::open_device`] starts live output, [`AudioEngine::record`]
//!   captures a deterministic mix (1470 frames per logic frame) for
//!   [`AudioEngine::finish`] to write.
//! - [`AudioEngine::observe`] once per logic frame plays the frame's weapon
//!   fire and deaths; [`AudioEngine::end_frame`] advances the recording.
//! - [`AudioEngine::play_voice`] plays an object's `VoiceSelect`,
//!   `VoiceMove` or `VoiceAttack`; [`AudioEngine::play_event`] any event.
//! - [`set_camera`] (any thread) moves the microphone.

pub mod bank;
pub mod eva;
pub mod events;
pub mod filter;
pub mod mixer;
pub mod output;
#[cfg(windows)]
pub mod output_windows;
pub mod render;

use bank::Bank;
use events::{FrameSounds, Tracker};
use mixer::{Listener, Mixer, Voice, FRAMES_PER_LOGIC_FRAME};
#[cfg(not(windows))]
use output::Device;
#[cfg(windows)]
use output_windows::Device;
use oxide_hour_data::thing::ThingFactory;
use oxide_hour_formats::audio::Pcm;
use oxide_hour_formats::vfs::FileSystem;
use oxide_hour_logic::object::{NewObjectContext, Object, ObjectId, ObjectList};
use std::collections::HashMap;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};

/// The unit responses the client plays on orders (indices into
/// `ThingTemplate::audio`, `AUDIO_FIELD_NAMES`).
#[allow(dead_code)] // The hook for the playing client's orders.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VoiceKind {
    Select,
    Move,
    Attack,
}

#[allow(dead_code)]
impl VoiceKind {
    fn field(self) -> usize {
        match self {
            Self::Select => 0,
            Self::Move => 2,
            Self::Attack => 3,
        }
    }
}

/// The latest camera, set by the window thread.
static CAMERA: Mutex<Option<([f32; 3], [f32; 3])>> = Mutex::new(None);

/// Tells the audio where the camera looks (`pivot`, on the ground) and
/// where it is (`eye`). The engine picks this up on its next frame.
pub fn set_camera(pivot: [f32; 3], eye: [f32; 3]) {
    *CAMERA.lock().unwrap_or_else(|p| p.into_inner()) = Some((pivot, eye));
}

/// `AudioManager`'s system volumes, 0 to 1: `m_systemMusicVolume`,
/// `m_systemSoundVolume` (2D), `m_systemSound3DVolume` and
/// `m_systemSpeechVolume`, which `AudioManager::init` takes from the
/// preferences (`m_preferredMusicVolume` and the rest) and the options
/// menu's `saveOptions` sets.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Volumes {
    pub music: f32,
    pub sound: f32,
    pub sound_3d: f32,
    pub speech: f32,
}

/// The options' volumes, set by the window thread; `None` (the replay
/// windows) keeps the `AudioSettings.ini` defaults.
static VOLUMES: Mutex<Option<Volumes>> = Mutex::new(None);

/// `AudioManager::setVolume(volume, affect | AudioAffect_SystemSetting)`
/// for all four (any thread). The engine takes them on its next frame and,
/// as `m_volumeHasChanged` makes `MilesAudioManager::update` do, re-levels
/// the sounds already playing.
pub fn set_volumes(volumes: Volumes) {
    *VOLUMES.lock().unwrap_or_else(|p| p.into_inner()) = Some(volumes);
}

fn wanted_volumes() -> Option<Volumes> {
    *VOLUMES.lock().unwrap_or_else(|p| p.into_inner())
}

/// `AudioManager::update`'s microphone: from the camera pivot toward the
/// camera, stopping at `MicrophoneDesiredHeightAboveTerrain` or at
/// `MicrophoneMaxPercentageBetweenGroundAndCamera` of the way, whichever
/// comes first; oriented along the view.
pub fn microphone(
    pivot: [f32; 3],
    eye: [f32; 3],
    desired_height: f32,
    max_percentage: f32,
) -> Listener {
    let to_camera = [eye[0] - pivot[0], eye[1] - pivot[1], eye[2] - pivot[2]];
    let desired_abs = desired_height + pivot[2];
    let scale = if eye[2] <= desired_abs || to_camera[2] <= 0.0 {
        max_percentage
    } else {
        max_percentage.min(desired_height / to_camera[2])
    };
    let position = [
        pivot[0] + to_camera[0] * scale,
        pivot[1] + to_camera[1] * scale,
        pivot[2] + to_camera[2] * scale,
    ];
    // Forward in the ground plane, then right = forward x up.
    let (fx, fy) = (-to_camera[0], -to_camera[1]);
    let len = (fx * fx + fy * fy).sqrt();
    let right = if len > 1e-3 {
        [fy / len, -fx / len]
    } else {
        [1.0, 0.0]
    };
    Listener {
        position,
        right,
        zoom: 1.0,
    }
}

/// [`microphone`] with the zoom volume of `eye`'s distance from it.
pub fn camera_listener(
    pivot: [f32; 3],
    eye: [f32; 3],
    s: &oxide_hour_data::audio::AudioSettings,
) -> Listener {
    let mut l = microphone(
        pivot,
        eye,
        s.microphone_desired_height_above_terrain,
        s.microphone_max_percentage_between_ground_and_camera,
    );
    l.zoom = mixer::zoom_volume(
        eye,
        l.position,
        s.zoom_min_distance,
        s.zoom_max_distance,
        s.zoom_sound_volume_percentage_amount,
    );
    l
}

/// An object's ambient sound: the event chosen for its damage state, the
/// playing handle, and whether it loops forever (`isPermanentSound`).
struct Ambient {
    event: Option<Vec<u8>>,
    handle: u64,
    permanent: bool,
}

/// The in-game playlist (`AudioManager::nextMusicTrack` over the
/// `MusicTrack`s), or a script's track played over and over, decoded on a
/// thread.
struct Music {
    tracks: Vec<Vec<u8>>,
    next: usize,
    handle: u64,
    /// The track being decoded: name, volume and the decoder's answer.
    pending: Option<(Vec<u8>, f32, Decoding)>,
    /// The track playing, and the times it has played through
    /// (`INFINITE_LOOP_COUNT - AIL_stream_loop_count`).
    current: Vec<u8>,
    completed: i32,
    /// A script's track: it plays, silent, even without `--music`.
    script: bool,
}

type Decoding = Receiver<Result<Pcm, String>>;

pub struct AudioEngine {
    bank: Bank,
    live: Option<(Arc<Mutex<Mixer>>, Device)>,
    /// The logic-time mix: written to the path when one was given,
    /// discarded when the engine is silent ([`Self::silent`]).
    recording: Option<(Option<PathBuf>, Mixer, Vec<i16>)>,
    tracker: Tracker,
    listener: Listener,
    next_handle: u64,
    /// `FiringTracker::m_audioHandle` per object.
    fire_loops: HashMap<ObjectId, u64>,
    /// `TurretAI::m_turretRotOrPitchSound`'s handle per turret.
    turret_loops: HashMap<(ObjectId, usize), u64>,
    /// `W3DTruckDraw::m_powerslideSound`'s handle per truck draw.
    truck_loops: HashMap<(ObjectId, usize), u64>,
    /// The logic modules' held sound handles.
    held: HashMap<(ObjectId, oxide_hour_logic::fx_events::HeldSound), u64>,
    ambients: HashMap<ObjectId, Ambient>,
    /// `TheDamageFXStore`, read on the first frame.
    damage_fxs: Option<oxide_hour_data::damage_fx::DamageFxStore>,
    music: Option<Music>,
    /// `m_fadingAudio`: the music fading out, its gain and the frames
    /// it has faded.
    fading: Vec<(u64, f32, u32)>,
    /// The local (or observed) player whose ears decide what plays
    /// (`shouldPlayLocally`, the shroud test); `None` hears everything.
    local: Option<usize>,
    shroud_query: Option<filter::ShroudQuery>,
    view: Option<filter::View>,
    /// Each object's `fogged_or_worse` for the local player at the end of
    /// the last frame observed.
    fogged: HashMap<ObjectId, bool>,
    eva: eva::Eva,
    eva_watch: eva::Watch,
    /// The options' system volumes once [`set_volumes`] gave them.
    volumes: Option<Volumes>,
    /// EVA speeches started.
    pub speeches: usize,
    /// The local player's cues started for finished buildings
    /// (`VoiceTaskComplete`).
    pub built_cues: usize,
    /// Sounds started and refused (by range, limit or channels), and those
    /// not for the local player or culled by the shroud.
    pub started: usize,
    pub refused: usize,
    pub not_local: usize,
    pub shrouded: usize,
    /// With `OXIDE_HOUR_AUDIO_EVENTS` set, the logic frame of the sounds
    /// being asked for: each request is printed as `AU frame event owner`
    /// (and the sound's position, `at X Y`) on stderr, where retail's
    /// `addAudioEvent` takes it (after its empty and `NoSound` test,
    /// before `shouldPlayLocally`), to compare with a hooked retail
    /// build's log (target/tmp/cl30/mkau.sh).
    trace_frame: Option<u32>,
    /// The FX lists the client itself played since the last frame (the
    /// tree buffer's `ToppleFX` and `BounceFX`, `FXList::doFXPos`),
    /// whose sound nuggets the next observed frame plays.
    client_fx: Vec<(u32, [f32; 3])>,
}

impl AudioEngine {
    pub fn new(fs: FileSystem) -> Self {
        let mut bank = Bank::load(fs);
        let eva_infos = std::mem::take(&mut bank.eva);
        Self {
            bank,
            live: None,
            recording: None,
            tracker: Tracker::default(),
            listener: Listener::default(),
            next_handle: 0,
            fire_loops: HashMap::new(),
            turret_loops: HashMap::new(),
            truck_loops: HashMap::new(),
            held: HashMap::new(),
            ambients: HashMap::new(),
            damage_fxs: None,
            music: None,
            fading: Vec::new(),
            local: None,
            shroud_query: None,
            view: None,
            fogged: HashMap::new(),
            eva: eva::Eva::new(eva_infos),
            eva_watch: eva::Watch::default(),
            volumes: None,
            speeches: 0,
            built_cues: 0,
            started: 0,
            refused: 0,
            not_local: 0,
            shrouded: 0,
            trace_frame: None,
            client_fx: Vec::new(),
        }
    }

    /// Prints a request as retail's `addAudioEvent` receives it, when
    /// tracing (see [`Self::trace_frame`]).
    fn trace_request(&self, event: &[u8], owner: Option<ObjectId>, at: Option<[f32; 3]>) {
        if let Some(frame) = self.trace_frame {
            if !event.is_empty() && event != b"NoSound" {
                let [x, y, _] = at.unwrap_or_default();
                eprintln!(
                    "AU {} {} {} at {} {}",
                    frame,
                    String::from_utf8_lossy(event),
                    owner.unwrap_or(0),
                    x as i32,
                    y as i32
                );
            }
        }
    }

    /// The number of audio events defined.
    pub fn event_count(&self) -> usize {
        self.bank.events.infos.len()
    }

    fn new_mixer(&self) -> Mixer {
        let s = &self.bank.events.settings;
        let mut m = Mixer::new(
            s.sample_count_2d.max(1) as usize,
            s.sample_count_3d.max(1) as usize,
        );
        m.listener = self.listener;
        m
    }

    /// Starts live output; the name of the player program on success.
    pub fn open_device(&mut self) -> io::Result<&'static str> {
        let mixer = Arc::new(Mutex::new(self.new_mixer()));
        let device = Device::open(Arc::clone(&mixer))?;
        let program = device.program;
        self.live = Some((mixer, device));
        Ok(program)
    }

    /// Captures the mix, one logic frame per [`Self::end_frame`], for
    /// [`Self::finish`] to write to `path`.
    pub fn record(&mut self, path: PathBuf) {
        let mixer = self.new_mixer();
        self.recording = Some((Some(path), mixer, Vec::new()));
    }

    /// Mixes at logic time and throws the mix away: the music still
    /// plays through, unheard, as retail's does with its volume at zero,
    /// so `MUSIC_TRACK_HAS_COMPLETED` sees a track end.
    pub fn silent(&mut self) {
        let mixer = self.new_mixer();
        self.recording = Some((None, mixer, Vec::new()));
    }

    /// Plays the in-game music playlist: the `Game_` `MusicTrack`s in
    /// definition order (`nextMusicTrack`), from a random one, quietly.
    pub fn enable_music(&mut self) -> usize {
        let tracks: Vec<Vec<u8>> = self
            .bank
            .events
            .music_tracks
            .iter()
            .filter(|t| t.starts_with(b"Game_") && t.as_slice() != b"Game_Silent")
            .cloned()
            .collect();
        let count = tracks.len();
        if count > 0 {
            let next = self.bank.rng.int(0, count as i32 - 1) as usize;
            self.music = Some(Music {
                tracks,
                next,
                handle: 0,
                pending: None,
                current: Vec::new(),
                completed: 0,
                script: false,
            });
        }
        count
    }

    /// `doMusicTrackChange`: the music playing stops (`AHSV_StopTheMusic`)
    /// or, with `fade`, fades out (`AHSV_StopTheMusicFade`), no longer the
    /// music; `track` plays, looping as an `AT_Music` stream does.
    pub fn set_music_track(&mut self, track: &[u8], fade: bool) {
        if let Some(handle) = self.music.as_ref().map(|m| m.handle).filter(|&h| h != 0) {
            if fade {
                let mut gain = None;
                self.with_mixers(|m| {
                    if let Some(v) = m.voices.iter().find(|v| v.handle == handle) {
                        gain.get_or_insert(v.gain);
                    }
                });
                match gain {
                    Some(gain) => self.fading.push((handle, gain, 0)),
                    None => self.stop(handle),
                }
            } else {
                self.stop(handle);
            }
        }
        self.music = Some(Music {
            tracks: vec![track.to_vec()],
            next: 0,
            handle: 0,
            pending: None,
            current: Vec::new(),
            completed: 0,
            script: true,
        });
    }

    /// The music track playing and the times it has played through.
    pub fn music_status(&self) -> Option<(Vec<u8>, i32)> {
        let m = self.music.as_ref()?;
        (m.handle != 0).then(|| (m.current.clone(), m.completed))
    }

    fn with_mixers(&mut self, mut f: impl FnMut(&mut Mixer)) {
        if let Some((m, _)) = &self.live {
            f(&mut m.lock().unwrap_or_else(|p| p.into_inner()));
        }
        if let Some((_, m, _)) = &mut self.recording {
            f(m);
        }
    }

    /// Whether the sound with `handle` still plays (in the recording when
    /// there is one, which runs at logic time).
    pub fn is_playing(&self, handle: u64) -> bool {
        if let Some((_, m, _)) = &self.recording {
            return m.is_playing(handle);
        }
        match &self.live {
            Some((m, _)) => m
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .is_playing(handle),
            None => false,
        }
    }

    /// `removeAudioEvent`.
    pub fn stop(&mut self, handle: u64) {
        self.with_mixers(|m| m.stop(handle));
    }

    /// Moves the microphone directly (the headless renderer's fixed or
    /// following listener).
    pub fn set_listener(&mut self, listener: Listener) {
        self.listener = listener;
        self.with_mixers(|m| m.listener = listener);
    }

    fn take_camera(&mut self) {
        let camera = CAMERA.lock().unwrap_or_else(|p| p.into_inner()).take();
        if let Some((pivot, eye)) = camera {
            let l = camera_listener(pivot, eye, &self.bank.events.settings);
            self.set_listener(l);
        }
    }

    /// Hears the game as `player` does (`rts::getObservedOrLocalPlayer`):
    /// sounds restricted to a player, allies or enemies play only for it
    /// (`AudioManager::shouldPlayLocally`), and `SHROUDED` world sounds
    /// only from cells it has cleared (`SoundManager::canPlayNow`). `None`,
    /// the default, hears everything. Takes effect at the next
    /// [`Self::observe`].
    pub fn set_local_player(&mut self, player: Option<usize>) {
        self.local = player;
        if player.is_none() {
            self.view = None;
        }
    }

    /// Replaces the shroud test of the local player's partition cells:
    /// `query(position)` answers whether it is `CELLSHROUD_CLEAR`.
    #[allow(dead_code)] // The hook for a client with its own shroud.
    pub fn set_shroud_query(&mut self, query: Option<filter::ShroudQuery>) {
        self.shroud_query = query;
    }

    /// The local player set with [`Self::set_local_player`].
    #[allow(dead_code)] // The hook for the playing client.
    pub fn local_player(&self) -> Option<usize> {
        self.local
    }

    /// `shouldPlayLocally` for `event` owned by `owner` (an object) or
    /// `player` (`setPlayerIndex`); true without a local player.
    fn for_local(&self, event: &[u8], owner: Option<ObjectId>, player: Option<usize>) -> bool {
        let Some(view) = &self.view else {
            return true;
        };
        let Some((bits, sound_type)) = self.bank.type_bits(event) else {
            return true;
        };
        let music = sound_type == oxide_hour_data::audio::AudioType::Music;
        view.should_play_locally(bits, music, view.player_of(owner, player))
    }

    /// `canPlayNow`'s shroud test of a positional sound.
    fn is_clear(&self, at: [f32; 3]) -> bool {
        if self.local.is_none() {
            return true;
        }
        match (&self.shroud_query, &self.view) {
            (Some(query), _) => query(at),
            (None, Some(view)) => view.is_clear(at),
            (None, None) => true,
        }
    }

    /// `getEffectiveVolume`'s category volume for a sound: speech (a
    /// stream) at `m_speechVolume`, a positional sound at
    /// `m_sound3DVolume`, any other at `m_soundVolume`. Without the
    /// options' volumes these are the preferred volumes `OptionPreferences`
    /// gives with no saved options: a negative `Relative2DVolume` lowers
    /// the 2D volume (`getSoundVolume`), a positive one the 3D
    /// (`get3DSoundVolume`).
    fn category(&self, streaming: bool, positional: bool) -> f32 {
        if let Some(v) = self.volumes {
            return if streaming {
                v.speech
            } else if positional {
                v.sound_3d
            } else {
                v.sound
            };
        }
        let s = &self.bank.events.settings;
        let relative = s.relative_2d_volume.clamp(-1.0, 1.0);
        let category = if streaming {
            s.default_speech_volume
        } else if positional {
            s.default_3d_sound_volume * if relative > 0.0 { 1.0 - relative } else { 1.0 }
        } else {
            s.default_sound_volume * if relative < 0.0 { 1.0 + relative } else { 1.0 }
        };
        if category > 0.0 {
            category
        } else {
            1.0
        }
    }

    /// `m_musicVolume`: the options' or the preferred (default) one.
    fn music_volume(&self) -> f32 {
        match self.volumes {
            Some(v) => v.music,
            None => self.bank.events.settings.default_music_volume.max(0.01),
        }
    }

    /// Takes the options' volumes when they changed and re-levels every
    /// playing sound to them (`m_volumeHasChanged`). The game calls it each
    /// frame and while paused.
    pub fn update_volumes(&mut self) {
        let wanted = wanted_volumes();
        let Some(v) = wanted.filter(|_| wanted != self.volumes) else {
            return;
        };
        self.volumes = Some(v);
        self.with_mixers(|m| {
            for voice in &mut m.voices {
                let category = if voice.music {
                    v.music
                } else if voice.sound.streaming {
                    v.speech
                } else if voice.at.is_some() {
                    v.sound_3d
                } else {
                    v.sound
                };
                voice.gain = voice.base * category;
            }
        });
    }

    /// Starts a resolved sound; its handle, or 0 when refused. `music_gain`
    /// marks music, which takes no channel, at that gain.
    fn start(
        &mut self,
        sound: bank::Resolved,
        at: Option<[f32; 3]>,
        owner: Option<ObjectId>,
        music_gain: Option<f32>,
    ) -> u64 {
        // `ST_GLOBAL` and critical sounds are heard everywhere.
        // Streams (speech) play through a 2D stream.
        let at = at.filter(|_| sound.world && !sound.everywhere && !sound.streaming);
        if let Some(p) = at {
            if sound.type_bits & bank::ST_SHROUDED != 0 && !self.is_clear(p) {
                self.shrouded += 1;
                return 0;
            }
        }
        let gain = music_gain
            .unwrap_or_else(|| sound.volume * self.category(sound.streaming, at.is_some()));
        let base = sound.volume;
        let event = sound.event.clone();
        let mut voice = Voice::new(sound, at, gain);
        voice.base = base;
        voice.owner = owner;
        voice.music = music_gain.is_some();
        self.next_handle += 1;
        voice.handle = self.next_handle;
        let mut result = Err(mixer::Refused::NoChannel);
        self.with_mixers(|m| result = m.add(voice.clone()));
        if oxide_hour_core::env::var_os("OXIDE_HOUR_AUDIO_TRACE").is_some() {
            eprintln!(
                "audio: {} at {:?}: {:?}",
                String::from_utf8_lossy(&event),
                at.map(|p| [p[0] as i32, p[1] as i32]),
                result
            );
        }
        if result.is_ok() {
            self.started += 1;
            self.next_handle
        } else {
            self.refused += 1;
            0
        }
    }

    /// Plays `event` at `at` (a world position) or as a 2D sound, following
    /// `owner` while it lives; the handle, or 0 when it did not start.
    pub fn play_event_on(
        &mut self,
        event: &[u8],
        at: Option<[f32; 3]>,
        owner: Option<ObjectId>,
    ) -> u64 {
        self.play_owned(event, at, owner, None)
    }

    /// [`Self::play_event_on`] with the event's player index
    /// (`AudioEventRTS::setPlayerIndex`), which an owner object overrides.
    pub fn play_owned(
        &mut self,
        event: &[u8],
        at: Option<[f32; 3]>,
        owner: Option<ObjectId>,
        player: Option<usize>,
    ) -> u64 {
        self.trace_request(event, owner, at);
        // `addAudioEvent` asks `shouldPlayLocally` before it picks a file.
        if !self.for_local(event, owner, player) {
            self.not_local += 1;
            return 0;
        }
        match self.bank.resolve(event) {
            Some(sound) => self.start(sound, at, owner, None),
            None => 0,
        }
    }

    /// Plays `event` at `at` (a world position) or as a 2D sound; whether
    /// it started.
    #[allow(dead_code)] // The hook for the playing client's interface sounds.
    pub fn play_event(&mut self, event: &[u8], at: Option<[f32; 3]>) -> bool {
        self.play_event_on(event, at, None) != 0
    }

    /// Plays an object's order response, as the client does for the local
    /// player's selection and commands (2D unless the event is `WORLD`),
    /// following the object.
    #[allow(dead_code)] // The hook for the playing client's orders.
    pub fn play_voice(&mut self, things: &ThingFactory, object: &Object, kind: VoiceKind) -> bool {
        let Some(template) = things.templates.get(object.template) else {
            return false;
        };
        let Some(event) = template.audio[kind.field()].clone() else {
            return false;
        };
        self.play_event_on(&event, Some(object.position), Some(object.id)) != 0
    }

    /// `Eva::setShouldPlay` of a message by its name.
    pub fn eva_should_play(&mut self, name: &str) {
        self.eva.set_should_play(eva::message(name));
    }

    /// Queues FX lists the client played itself (`FXList::doFXPos` from
    /// the tree buffer) for the sounds of the next observed frame.
    pub fn queue_client_fx(&mut self, fx: &[(u32, [f32; 3])]) {
        self.client_fx.extend_from_slice(fx);
    }

    /// The drawn trucks' powerslide and landing sounds:
    /// `W3DTruckDraw::doDrawModule` adds `m_powerslideSound` as a slide
    /// starts (keeping its handle) and removes that handle as it ends, and
    /// adds `m_landingSound` as it lands.
    pub fn truck_sounds(&mut self, sounds: &[crate::effects::TruckSound]) {
        for s in sounds {
            // `m_landingSound`: played once, its handle not kept.
            if s.landing {
                if let Some(e) = &s.event {
                    self.play_event_on(e, Some(s.at), Some(s.owner));
                }
                continue;
            }
            let key = (s.owner, s.module);
            if s.start {
                let handle = match &s.event {
                    Some(e) => self.play_event_on(e, Some(s.at), Some(s.owner)),
                    None => 0,
                };
                if let Some(old) = self.truck_loops.insert(key, handle) {
                    self.stop(old);
                }
            } else if let Some(handle) = self.truck_loops.remove(&key) {
                self.stop(handle);
            }
        }
    }

    /// Plays the frame's sounds. Call once per logic frame; with `audible`
    /// false it only keeps up with the state. The number started.
    pub fn observe(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        audible: bool,
    ) -> usize {
        let sounds = self.observe_sounds(list, ctx, audible);
        self.apply(list, &sounds)
    }

    /// The frame's sounds without playing them, for a caller that steers
    /// the listener first; [`Self::apply`] plays them.
    pub fn observe_sounds(
        &mut self,
        list: &ObjectList,
        ctx: &NewObjectContext<'_>,
        audible: bool,
    ) -> FrameSounds {
        self.take_camera();
        self.update_volumes();
        if oxide_hour_core::env::var_os("OXIDE_HOUR_AUDIO_EVENTS").is_some() {
            self.trace_frame = Some(ctx.frame);
        }
        if self.damage_fxs.is_none() {
            let store = crate::effects::load_damage_fxs(self.bank.file_system(), ctx);
            self.damage_fxs = Some(store);
        }
        let mut sounds = self
            .tracker
            .observe(list, ctx, self.damage_fxs.as_ref(), audible);
        let client_fx = std::mem::take(&mut self.client_fx);
        if let Some(local) = self.local {
            // The logic's FX lists and pings test the shroud as the frame's
            // object updates see it, before its `PartitionManager::update`:
            // the last frame's (the view and object statuses kept from it).
            let before = self.view.take();
            self.view = Some(filter::View::from_logic(local, list, ctx));
            let clear_before = |at: [f32; 3]| match (&self.shroud_query, &before) {
                (Some(query), _) => query(at),
                (None, Some(view)) => view.is_clear(at),
                (None, None) => self.is_clear(at),
            };
            let fogged_before = |id: ObjectId| match self.fogged.get(&id) {
                Some(&fogged) => Some(fogged),
                None => list
                    .find(id)
                    .map(|i| crate::fog::fogged_or_worse(list, ctx, i, Some(local))),
            };
            // `FXList::doFXPos` / `doFXObj`: a list the local player
            // cannot see plays none of its sounds.
            sounds.triggers.retain(|t| match t.gate {
                events::FxGate::None => true,
                events::FxGate::Pos => clear_before(t.at),
                events::FxGate::OnlyFor(player) => player == local && clear_before(t.at),
                // An object the logic destroyed later in the frame keeps
                // the old rule (heard), which matches retail's logs; its
                // cached status is not modelled.
                events::FxGate::Obj(id) => {
                    list.find(id).is_none() || fogged_before(id) != Some(true)
                }
            });
            // The ping's `getShroudedStatus(local) <= OBJECTSHROUD_PARTIAL_CLEAR`:
            // any cell the detector covers is clear, not just its centre's.
            sounds
                .pings
                .retain(|(_, object, _, _)| fogged_before(*object) == Some(false));
            self.fogged = list
                .registered
                .iter()
                .map(|&i| {
                    let fogged = crate::fog::fogged_or_worse(list, ctx, i, Some(local));
                    (list.objects[i].id, fogged)
                })
                .collect();
        }
        // The client's own lists (the tree buffer's) play during its
        // update, after the logic's frame.
        if audible {
            let mut client = Vec::new();
            events::client_fx_sounds(&client_fx, ctx.fx_lists, &mut client);
            client.retain(|t| self.is_clear(t.at));
            sounds.triggers.extend(client);
        }
        if let Some(local) = self.local {
            let misc = &self.bank.events.misc;
            let notices = self
                .eva_watch
                .observe(list, ctx, local, &mut self.eva, misc);
            // `play` draws the radar's events from its own watch.
            self.eva_watch.take_radar_events();
            self.eva_watch.take_messages();
            if audible {
                sounds.notices = notices;
                // `Eva::update`, after the logic's frame.
                let now = ctx.frame.saturating_sub(1);
                let speaking = self.is_playing(self.eva.speech);
                let player = ctx.players.players.get(local).map(|p| eva::LocalPlayer {
                    side: &p.side,
                    sufficient_power: p.has_sufficient_power(now),
                });
                sounds.speech = self.eva.update(now, player, speaking);
            } else {
                self.eva.skip_frame();
            }
        }
        sounds
    }

    /// Plays a frame's sounds, moves the sounds that follow objects, keeps
    /// weapon loops and ambient sounds going while their condition holds;
    /// the number of one-shot sounds started.
    pub fn apply(&mut self, list: &ObjectList, sounds: &FrameSounds) -> usize {
        let positions: HashMap<ObjectId, [f32; 3]> = list
            .registered
            .iter()
            .map(|&i| (list.objects[i].id, list.objects[i].position))
            .collect();
        self.with_mixers(|m| m.follow(&|id| positions.get(&id).copied()));
        // The audio update's `processPlayingList` runs before the client's
        // drawables retry their ambient loops.
        let min_volume = self.bank.events.settings.min_volume;
        let sound_3d = self.category(false, true) * self.listener.zoom;
        let sound_2d = self.category(false, false);
        let fade = self.bank.events.settings.range_volume_fade;
        self.with_mixers(|m| m.cull_quiet(min_volume, sound_3d, sound_2d, fade));
        let mut started = 0;
        for id in sounds.fire_loops_ended.iter().chain(&sounds.gone) {
            if let Some(handle) = self.fire_loops.remove(id) {
                self.stop(handle);
            }
        }
        for id in &sounds.gone {
            if let Some(a) = self.ambients.remove(id) {
                self.stop(a.handle);
            }
            let turrets: Vec<_> = self
                .turret_loops
                .keys()
                .filter(|(owner, _)| owner == id)
                .copied()
                .collect();
            for key in turrets {
                if let Some(handle) = self.turret_loops.remove(&key) {
                    self.stop(handle);
                }
            }
            let trucks: Vec<_> = self
                .truck_loops
                .keys()
                .filter(|(owner, _)| owner == id)
                .copied()
                .collect();
            for key in trucks {
                if let Some(handle) = self.truck_loops.remove(&key) {
                    self.stop(handle);
                }
            }
            // A dead dozer's or jet's module goes with its sound handle;
            // the sound itself plays on until it ends or its object goes.
            self.held.retain(|(holder, _), _| holder != id);
        }
        for h in &sounds.held {
            let key = (h.holder, h.slot);
            let handle = self.held.get(&key).copied().unwrap_or(0);
            let playing = handle != 0 && self.is_playing(handle);
            match &h.start {
                Some((event, object, at, unless_playing)) => {
                    if *unless_playing && playing {
                        continue;
                    }
                    let handle = self.play_event_on(event, Some(*at), Some(*object));
                    self.held.insert(key, handle);
                }
                None => {
                    if playing {
                        self.stop(handle);
                    }
                    self.held.remove(&key);
                }
            }
        }
        for &(field, object, at, only_for) in &sounds.misc {
            if only_for.is_some() && self.local.is_some() && only_for != self.local {
                continue;
            }
            let Some(event) = self.bank.events.misc.sound(field).map(<[u8]>::to_vec) else {
                continue;
            };
            if !event.is_empty() && self.play_event_on(&event, Some(at), Some(object)) != 0 {
                started += 1;
            }
        }
        // `setPosition` or `setPlayerIndex`, then `addAudioEvent`.
        for &(field, at, player) in &sounds.misc_at {
            let Some(event) = self.bank.events.misc.sound(field).map(<[u8]>::to_vec) else {
                continue;
            };
            if !event.is_empty() && self.play_owned(&event, at, None, player) != 0 {
                started += 1;
            }
        }
        // `StealthDetectorUpdate`'s ping: only for a local player the
        // detector is not shrouded for (tested in `observe_sounds`) and,
        // while it is stealthed, who owns it.
        for (event, object, at, stealthed_owner) in &sounds.pings {
            if self.local.is_some() && stealthed_owner.is_some() && *stealthed_owner != self.local {
                continue;
            }
            if self.play_event_on(event, Some(*at), Some(*object)) != 0 {
                started += 1;
            }
        }
        // `isLocallyControlled`: an observer controls nothing.
        for (event, object, at, controller) in &sounds.controlled {
            if self.local == Some(*controller)
                && self.play_event_on(event, Some(*at), Some(*object)) != 0
            {
                started += 1;
            }
        }
        for t in &sounds.turret_loops {
            let key = (t.owner, t.slot);
            let handle = self.turret_loops.get(&key).copied().unwrap_or(0);
            let playing = handle != 0 && self.is_playing(handle);
            if t.start {
                // `startRotOrPitchSound`: unless it plays.
                if !playing {
                    if let Some(event) = &t.event {
                        let handle = self.play_event_on(event, Some(t.at), Some(t.owner));
                        self.turret_loops.insert(key, handle);
                    }
                }
            } else if playing {
                // `stopRotOrPitchSound`.
                self.stop(handle);
                self.turret_loops.remove(&key);
            }
        }
        for t in &sounds.triggers {
            match t.kind {
                events::Kind::OneShot => {
                    if self.play_owned(&t.event, Some(t.at), t.owner, t.player) != 0 {
                        started += 1;
                    }
                }
                events::Kind::FireLoop { fresh } => {
                    let Some(owner) = t.owner else { continue };
                    let playing = self
                        .fire_loops
                        .get(&owner)
                        .is_some_and(|&h| self.is_playing(h));
                    if fresh || !playing {
                        let handle = self.play_event_on(&t.event, Some(t.at), Some(owner));
                        if let Some(old) = self.fire_loops.insert(owner, handle) {
                            if old != handle {
                                self.stop(old);
                            }
                        }
                    }
                }
            }
        }
        for n in &sounds.notices {
            let at = n.owner.and_then(|id| positions.get(&id).copied());
            if self.play_owned(&n.event, at, n.owner, n.player) != 0 {
                match n.cue {
                    eva::Cue::Built => self.built_cues += 1,
                    eva::Cue::Radar | eva::Cue::Upgrade | eva::Cue::Stealth => {}
                }
            }
        }
        if let Some(speech) = &sounds.speech {
            // `m_evaSpeech.setPlayerIndex(local)`, then `addAudioEvent`.
            let handle = if speech.is_empty() {
                0
            } else {
                self.play_owned(speech, None, None, self.local)
            };
            self.eva.speech = handle;
            if handle != 0 {
                self.speeches += 1;
            }
        }
        for (id, event, at, created) in &sounds.ambients {
            self.ambient(*id, event.as_deref(), *at, *created);
        }
        self.update_music(false);
        started
    }

    /// `Drawable::startAmbientSound` and its per-frame restart of
    /// permanent sounds: tried only within `MaxRange` of the microphone
    /// (unless global or critical), restarted on a damage state change.
    /// The constructor's try for an object made during the game (`created`)
    /// is from the origin, where the drawable stands until its object is
    /// placed; the sound then follows the object.
    fn ambient(&mut self, id: ObjectId, event: Option<&[u8]>, at: [f32; 3], created: bool) {
        let changed = self
            .ambients
            .get(&id)
            .is_none_or(|a| a.event.as_deref() != event);
        if changed {
            if let Some(old) = self.ambients.remove(&id) {
                self.stop(old.handle);
            }
        } else if !self.ambients[&id].permanent || self.is_playing(self.ambients[&id].handle) {
            return;
        }
        // `Drawable::startAmbientSound` adds the event owned by the
        // drawable: `shouldPlayLocally` first.
        let event_for_local = event.filter(|e| self.for_local(e, Some(id), None));
        let (handle, permanent) = match event_for_local.and_then(|e| self.bank.resolve(e)) {
            Some(sound) => {
                let permanent = sound.permanent();
                let tried_from = if created && changed { [0.0; 3] } else { at };
                let in_range = sound.everywhere
                    || mixer::spatial(
                        &self.listener,
                        tried_from,
                        sound.min_distance,
                        sound.max_distance,
                    )
                    .is_some();
                let handle = if in_range {
                    if let Some(e) = event_for_local {
                        self.trace_request(e, Some(id), Some(at));
                    }
                    self.start(sound, Some(at), Some(id), None)
                } else {
                    0
                };
                (handle, permanent)
            }
            None => (0, false),
        };
        self.ambients.insert(
            id,
            Ambient {
                event: event.map(<[u8]>::to_vec),
                handle,
                permanent,
            },
        );
    }

    /// Starts the next track when none plays; `block` waits for its decode
    /// (the deterministic recording).
    fn update_music(&mut self, block: bool) {
        let Some(music) = &mut self.music else {
            return;
        };
        if music.handle != 0 {
            let handle = music.handle;
            if self.is_playing(handle) {
                return;
            }
            if let Some(m) = &mut self.music {
                m.handle = 0;
                m.completed += 1;
            }
        }
        let Some(music) = &mut self.music else {
            return;
        };
        if music.pending.is_none() {
            for _ in 0..music.tracks.len() {
                let name = music.tracks[music.next].clone();
                music.next = (music.next + 1) % music.tracks.len();
                if let Some((bytes, volume)) = self.bank.music_file(&name) {
                    let (send, receive) = std::sync::mpsc::channel();
                    let spawned = std::thread::Builder::new()
                        .name("music-decode".into())
                        .spawn(move || {
                            let _ = send.send(bank::decode_sound(&bytes));
                        });
                    if spawned.is_ok() {
                        music.pending = Some((name, volume, receive));
                    }
                    break;
                }
            }
        }
        let Some((name, volume, receive)) = &music.pending else {
            return;
        };
        let decoded = if block {
            receive.recv().ok()
        } else {
            receive.try_recv().ok()
        };
        let Some(decoded) = decoded else {
            return;
        };
        let (name, volume) = (name.clone(), *volume);
        music.pending = None;
        let silent = music.script && !MUSIC.load(std::sync::atomic::Ordering::Relaxed);
        if music.current != name {
            music.current = name.clone();
            music.completed = 0;
        }
        let pcm = match decoded {
            Ok(pcm) if pcm.frames() > 0 => Arc::new(pcm),
            Ok(_) => return,
            Err(e) => {
                eprintln!("audio: music {}: {e}", String::from_utf8_lossy(&name));
                return;
            }
        };
        eprintln!(
            "audio: music {} ({:.0} s)",
            String::from_utf8_lossy(&name),
            pcm.frames() as f32 / pcm.sample_rate as f32
        );
        // `getEffectiveVolume` for AT_Music: the event's volume times
        // `m_musicVolume`.
        let gain = if silent {
            0.0
        } else {
            volume * self.music_volume()
        };
        let mut sound = bank::Resolved::once(name, pcm);
        sound.volume = volume;
        sound.priority = bank::AP_CRITICAL;
        sound.everywhere = true;
        let handle = self.start(sound, None, None, Some(gain));
        if let Some(m) = &mut self.music {
            m.handle = handle;
        }
    }

    /// `processFadingList`: each fading track a frame quieter, down to
    /// nothing over `TimeToFadeAudio`'s frames, then stopped.
    fn process_fading(&mut self) {
        let frames = self.bank.events.settings.fade_audio_frames;
        let mut fading = std::mem::take(&mut self.fading);
        fading.retain_mut(|(handle, gain, faded)| {
            let handle = *handle;
            if *faded >= frames {
                self.stop(handle);
                return false;
            }
            *faded += 1;
            let volume = *gain * (1.0 - *faded as f32 / frames as f32);
            self.with_mixers(|m| {
                if let Some(v) = m.voices.iter_mut().find(|v| v.handle == handle) {
                    v.gain = volume;
                }
            });
            true
        });
        self.fading = fading;
    }

    /// Advances the recording by one logic frame.
    pub fn end_frame(&mut self) {
        self.process_fading();
        let block = self.recording.is_some();
        self.update_music(block);
        if let Some((path, m, samples)) = &mut self.recording {
            let mix = m.render(FRAMES_PER_LOGIC_FRAME);
            if path.is_some() {
                samples.extend(mix);
            }
        }
    }
    /// Stops live output and writes the recording; the recorded samples.
    pub fn finish(mut self) -> io::Result<Option<(PathBuf, Vec<i16>)>> {
        if let Some((_, device)) = self.live.take() {
            device.close()?;
        }
        for failure in self.bank.failures.iter().take(10) {
            eprintln!("audio: {failure}");
        }
        if self.bank.failures.len() > 10 {
            eprintln!("audio: {} more files failed", self.bank.failures.len() - 10);
        }
        match self.recording.take() {
            Some((Some(path), _, samples)) => {
                output::write_wav(&path, &samples)?;
                Ok(Some((path, samples)))
            }
            _ => Ok(None),
        }
    }
}

/// `watch3d`'s hook: an engine when `--audio` or `--audio-wav` asked for
/// one, reporting (not failing on) a missing sound server.
pub fn start_for_watch(
    paths: &oxide_hour_tools::headless::InstallPaths,
    live: bool,
    wav: Option<PathBuf>,
) -> Option<AudioEngine> {
    if !live && wav.is_none() {
        return None;
    }
    let fs = match paths.open_file_system() {
        Ok(fs) => fs,
        Err(e) => {
            eprintln!("audio: off ({e})");
            return None;
        }
    };
    let mut engine = AudioEngine::new(fs);
    eprintln!("audio: {} events defined", engine.event_count());
    if live {
        match engine.open_device() {
            Ok(program) => eprintln!("audio: playing through {program}"),
            Err(e) => eprintln!("audio: no output device ({e})"),
        }
    }
    if let Some(path) = wav {
        engine.record(path);
    }
    if MUSIC.load(std::sync::atomic::Ordering::Relaxed) {
        eprintln!("audio: {} in-game music tracks", engine.enable_music());
    }
    Some(engine)
}

/// The playing client's engine under `--no-audio`: [`AudioEngine::silent`],
/// for the scripts' music alone.
pub fn start_silent(paths: &oxide_hour_tools::headless::InstallPaths) -> Option<AudioEngine> {
    let fs = paths.open_file_system().ok()?;
    let mut engine = AudioEngine::new(fs);
    engine.silent();
    Some(engine)
}

/// `--music` for the windows: set while parsing the command line, so that
/// the windows' argument structs need no new field.
static MUSIC: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Asks [`start_for_watch`] (and the playing client) for the music
/// playlist.
pub fn request_music() {
    MUSIC.store(true, std::sync::atomic::Ordering::Relaxed);
}

/// `watch3d`'s hook at the end of the run: stops output, writes the WAV.
pub fn finish_for_watch(engine: AudioEngine) {
    match engine.finish() {
        Ok(Some((path, samples))) => eprintln!(
            "audio: wrote {} ({:.1} s)",
            path.display(),
            samples.len() as f32 / 2.0 / mixer::OUTPUT_RATE as f32
        ),
        Ok(None) => {}
        Err(e) => eprintln!("audio: {e}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn voice_fields() {
        use oxide_hour_data::thing::AUDIO_FIELD_NAMES;
        assert_eq!(AUDIO_FIELD_NAMES[VoiceKind::Select.field()], "VoiceSelect");
        assert_eq!(AUDIO_FIELD_NAMES[VoiceKind::Move.field()], "VoiceMove");
        assert_eq!(AUDIO_FIELD_NAMES[VoiceKind::Attack.field()], "VoiceAttack");
    }

    /// `--no-audio`'s silent engine still plays a script's track through,
    /// so `MUSIC_TRACK_HAS_COMPLETED` can come true.
    #[test]
    fn silent_music_completes() {
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            return;
        };
        let Some(mut engine) = start_silent(&paths) else {
            return;
        };
        // Silence60.mp3: a minute long.
        engine.set_music_track(b"Game_Silent", false);
        engine.end_frame();
        assert_eq!(engine.music_status(), Some((b"Game_Silent".to_vec(), 0)));
        let mut frames = 1;
        while engine.music_status().map(|(_, n)| n) == Some(0) && frames < 3000 {
            engine.end_frame();
            frames += 1;
        }
        assert!((1790..=1830).contains(&frames), "{frames}");
        // A change that fades the track out: it fades over the settings'
        // frames, no longer the music, while the new one plays.
        engine.set_music_track(b"Game_Silent", true);
        engine.end_frame();
        let frames = engine.bank.events.settings.fade_audio_frames;
        assert_eq!(engine.fading.len(), 1);
        for _ in 0..frames {
            engine.end_frame();
        }
        assert!(engine.fading.is_empty());
        assert_eq!(engine.music_status(), Some((b"Game_Silent".to_vec(), 0)));
        assert_eq!(engine.finish().unwrap(), None);
    }

    /// A truck's powerslide sound plays from the slide's start, under
    /// its handle, until the slide ends (`W3DTruckDraw::doDrawModule`).
    #[test]
    fn truck_powerslide_sound() {
        use crate::effects::TruckSound;
        let Ok(paths) = oxide_hour_tools::headless::InstallPaths::from_env() else {
            return;
        };
        let Some(mut engine) = start_silent(&paths) else {
            return;
        };
        let owner: ObjectId = 7;
        let at = engine.listener.position;
        let slide = |start| TruckSound {
            landing: false,
            owner,
            module: 0,
            event: Some(b"RocketBuggyPowerslide".to_vec()),
            at,
            start,
        };
        engine.truck_sounds(&[slide(true)]);
        let handle = engine.truck_loops[&(owner, 0)];
        assert_ne!(handle, 0);
        assert!(engine.is_playing(handle));
        engine.truck_sounds(&[slide(false)]);
        assert!(engine.truck_loops.is_empty());
        assert!(!engine.is_playing(handle));
        // A landing plays its sound once and keeps no handle.
        let count = |e: &AudioEngine| e.started + e.refused + e.not_local + e.shrouded;
        let before = count(&engine);
        engine.truck_sounds(&[TruckSound {
            landing: true,
            event: Some(b"RocketBuggyLand".to_vec()),
            ..slide(true)
        }]);
        assert!(engine.truck_loops.is_empty());
        assert_eq!(count(&engine), before + 1);
    }

    #[test]
    fn microphone_placement() {
        // Camera 300 above and 200 behind (-y) the pivot: the desired 50
        // height is reached at 1/6 of the way, under a 25% cap.
        let l = microphone([0.0, 0.0, 10.0], [0.0, -200.0, 310.0], 50.0, 0.25);
        let expect = [0.0, -200.0 / 6.0, 10.0 + 50.0];
        for (a, b) in l.position.iter().zip(expect) {
            assert!((a - b).abs() < 1e-4, "{:?}", l.position);
        }
        // Looking along +y, right is +x.
        assert_eq!(l.right, [1.0, 0.0]);
        // A camera below the desired height uses the percentage.
        let l = microphone([0.0; 3], [100.0, 0.0, 40.0], 50.0, 0.25);
        assert_eq!(l.position, [25.0, 0.0, 10.0]);
        assert_eq!(l.right, [0.0, 1.0]);
    }
}
