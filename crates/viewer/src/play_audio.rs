//! `play`'s sound, on fork AU's [`AudioEngine`]: the frame's weapon fire
//! and deaths as `watch3d` plays them and the human's unit responses. The
//! engine itself plays the construction cue retail has for the local
//! player (a structure finished) once the local player is set;
//! `AudioEngine::built_cues` counts them. A unit out of a factory says its
//! voice through the logic's own sound event.
//!
//! The engine lives on the logic thread, which can see the objects; the
//! window asks for responses through a [`VoiceQueue`]. All of it only reads
//! the logic's state.

use crate::audio::{self, AudioEngine, VoiceKind};
use crate::responses::{Voice, VoicePlayer};
use oxide_hour_logic::object::{NewObjectContext, ObjectId, ObjectList};
use oxide_hour_tools::headless::InstallPaths;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

/// The window's side: responses and interface sounds wait here for the
/// logic thread.
#[derive(Clone, Default)]
pub struct VoiceQueue(
    pub Arc<Mutex<Vec<(ObjectId, Voice)>>>,
    pub Arc<Mutex<Vec<&'static str>>>,
);

impl VoicePlayer for VoiceQueue {
    fn play_voice(&mut self, object: ObjectId, _template: usize, kind: Voice) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((object, kind));
    }

    fn play_ui(&mut self, event: &'static str) {
        self.1.lock().unwrap_or_else(|p| p.into_inner()).push(event);
    }
}

/// What `PlayAudio` counted, for the autotest's report.
#[derive(Debug, Default, Clone, Copy)]
pub struct Counts {
    pub voices: usize,
    /// Interface sounds started, and asked for.
    pub ui: usize,
    pub ui_asked: usize,
}

pub struct PlayAudio {
    engine: AudioEngine,
    queue: VoiceQueue,
    /// `--no-audio`: only the scripts' music runs, unheard.
    silent: bool,
    pub counts: Counts,
}

impl PlayAudio {
    /// The engine, live unless `--no-audio`, recording to `wav` if given.
    /// With neither it is silent: retail's `-noaudio` never finishes a
    /// music track (`hasMusicTrackCompleted` finds no stream), which would
    /// hold a mission's `MUSIC_TRACK_HAS_COMPLETED` forever, so the
    /// scripts' music plays on as with the music volume at zero. `None`
    /// when the audio cannot load.
    pub fn start(
        paths: &InstallPaths,
        live: bool,
        wav: Option<PathBuf>,
        music: bool,
        queue: VoiceQueue,
    ) -> Option<Self> {
        if music && (live || wav.is_some()) {
            // The `Game_*` playlist, as `watch3d --music` plays it.
            audio::request_music();
        }
        let silent = !live && wav.is_none();
        let engine = if silent {
            audio::start_silent(paths)?
        } else {
            audio::start_for_watch(paths, live, wav)?
        };
        Some(Self {
            engine,
            queue,
            silent,
            counts: Counts::default(),
        })
    }

    /// Whose ears the engine is: `AudioEngine::set_local_player`.
    pub fn set_local_player(&mut self, player: Option<usize>) {
        self.engine.set_local_player(player);
    }

    /// `Eva::setShouldPlay` from the interface (`InGameUI::postDraw`'s
    /// superweapon timers).
    pub fn eva_should_play(&mut self, name: &str) {
        self.engine.eva_should_play(name);
    }

    /// FX lists the client played itself (the tree buffer's), whose sounds
    /// the next frame plays.
    pub fn queue_client_fx(&mut self, fx: &[(u32, [f32; 3])]) {
        if !self.silent {
            self.engine.queue_client_fx(fx);
        }
    }

    /// The drawn trucks' powerslide sounds.
    pub fn truck_sounds(&mut self, sounds: &[crate::effects::TruckSound]) {
        if !self.silent {
            self.engine.truck_sounds(sounds);
        }
    }

    /// Once per logic frame, after it ran.
    pub fn frame(&mut self, list: &ObjectList, ctx: &NewObjectContext<'_>, _human: usize) {
        if self.silent {
            self.queue
                .0
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
            self.queue
                .1
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clear();
            self.engine.end_frame();
            return;
        }
        self.engine.observe(list, ctx, true);
        let requests = std::mem::take(&mut *self.queue.0.lock().unwrap_or_else(|p| p.into_inner()));
        for (id, kind) in requests {
            let Some(index) = list.find(id) else {
                continue;
            };
            let kind = match kind {
                Voice::Select => VoiceKind::Select,
                Voice::Move => VoiceKind::Move,
                Voice::Attack => VoiceKind::Attack,
            };
            if self
                .engine
                .play_voice(ctx.things, &list.objects[index], kind)
            {
                self.counts.voices += 1;
            }
        }
        self.play_ui();
        self.engine.end_frame();
    }

    /// The interface sounds asked for.
    fn play_ui(&mut self) {
        let ui = std::mem::take(&mut *self.queue.1.lock().unwrap_or_else(|p| p.into_inner()));
        for event in ui {
            // `TheAudio->addAudioEvent` of an event with no position: 2D.
            self.counts.ui_asked += 1;
            if self.engine.play_event(event.as_bytes(), None) {
                self.counts.ui += 1;
            }
        }
    }

    /// The scripts' `doSpeechPlay`, `doPlaySoundEffect` and
    /// `doPlaySoundEffectAt`: logical audio for the local player, 2D or at
    /// the waypoint.
    pub fn script_sounds(&mut self, sounds: &[crate::script_ui::ScriptSound], local: usize) {
        for sound in sounds {
            if sound.music {
                self.engine.set_music_track(&sound.event, sound.fade);
            } else if !self.silent {
                self.engine
                    .play_owned(&sound.event, sound.at, None, Some(local));
            }
        }
    }

    /// The music track playing and the times it has played through.
    pub fn music_status(&self) -> Option<(Vec<u8>, i32)> {
        self.engine.music_status()
    }

    /// While the game is paused: the options' volume changes still reach
    /// the sounds playing, and the quit menu's buttons click (the audio
    /// updates with the client, not the logic).
    pub fn idle(&mut self) {
        if !self.silent {
            self.play_ui();
        }
        self.engine.update_volumes();
    }

    /// Stops the output and writes the WAV.
    pub fn finish(self) {
        if self.silent {
            return;
        }
        eprintln!(
            "audio: {} sounds started, {} refused; {} responses, {} of {} interface sounds, {} construction cues",
            self.engine.started,
            self.engine.refused,
            self.counts.voices,
            self.counts.ui,
            self.counts.ui_asked,
            self.engine.built_cues
        );
        audio::finish_for_watch(self.engine);
    }
}

/// The shell's sounds (its buttons and the general select's voices),
/// on their own engine while no game plays.
pub struct ShellAudio {
    engine: AudioEngine,
    /// `lastPreviewSound`.
    preview: u64,
}

impl ShellAudio {
    /// Live output, or `None` without `--audio` or a sound server.
    pub fn start(paths: &InstallPaths, live: bool) -> Option<Self> {
        if !live {
            return None;
        }
        let fs = paths.open_file_system().ok()?;
        let mut engine = AudioEngine::new(fs);
        if let Err(e) = engine.open_device() {
            eprintln!("audio: no output device for the shell ({e})");
            return None;
        }
        Some(Self { engine, preview: 0 })
    }

    /// Plays the shell's sounds, a shell update's worth.
    pub fn play(&mut self, sounds: Vec<crate::setup::ShellSound>) {
        use crate::setup::ShellSound;
        for sound in sounds {
            match sound {
                ShellSound::Play(event) => {
                    self.engine.play_event_on(&event, None, None);
                }
                ShellSound::Preview(event) => {
                    if self.preview != 0 {
                        self.engine.stop(self.preview);
                    }
                    self.preview = self.engine.play_event_on(&event, None, None);
                }
            }
        }
        self.engine.update_volumes();
        self.engine.end_frame();
    }

    /// Stops the output.
    pub fn finish(self) {
        audio::finish_for_watch(self.engine);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_queue_hands_responses_over() {
        let queue = VoiceQueue::default();
        let mut window: Box<dyn VoicePlayer> = Box::new(queue.clone());
        window.play_voice(4, 9, Voice::Attack);
        assert_eq!(*queue.0.lock().unwrap(), vec![(4, Voice::Attack)]);
    }
}
