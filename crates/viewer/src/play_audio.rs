//! `play`'s sound, on fork AU's [`AudioEngine`]: the frame's weapon fire
//! and deaths as `watch3d` plays them, the human's unit responses, and the
//! two production cues retail plays for the local player:
//! - a structure finished: the dozer's `VoiceTaskComplete`
//!   (`DozerAIUpdate`'s construction-complete UI, `isLocallyViewed`);
//! - a unit out of a factory: its `VoiceCreated` and per-unit `VoiceCreate`
//!   (`ProductionUpdate`).
//!
//! The engine lives on the logic thread, which can see the objects; the
//! window asks for responses through a [`VoiceQueue`]. All of it only reads
//! the logic's state.

use crate::audio::{self, AudioEngine, VoiceKind};
use crate::responses::{Voice, VoicePlayer};
use iron_dunes_data::thing::AUDIO_FIELD_NAMES;
use iron_dunes_logic::object::{
    NewObjectContext, ObjectId, ObjectList, INVALID_ID, OBJECT_STATUS_DESTROYED,
    OBJECT_STATUS_UNDER_CONSTRUCTION,
};
use iron_dunes_tools::headless::InstallPaths;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

fn field(name: &str) -> usize {
    AUDIO_FIELD_NAMES
        .iter()
        .position(|n| *n == name)
        .expect("an audio field")
}

/// The window's side: responses wait here for the logic thread.
#[derive(Clone, Default)]
pub struct VoiceQueue(pub Arc<Mutex<Vec<(ObjectId, Voice)>>>);

impl VoicePlayer for VoiceQueue {
    fn play_voice(&mut self, object: ObjectId, _template: usize, kind: Voice) {
        self.0
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .push((object, kind));
    }
}

/// What `PlayAudio` counted, for the autotest's report.
#[derive(Debug, Default, Clone, Copy)]
pub struct Counts {
    pub voices: usize,
    pub built: usize,
    pub created: usize,
}

pub struct PlayAudio {
    engine: AudioEngine,
    queue: VoiceQueue,
    /// The human's objects last frame: whether each was under
    /// construction.
    seen: HashMap<ObjectId, bool>,
    first: bool,
    pub counts: Counts,
}

impl PlayAudio {
    /// The engine, live unless `--no-audio`, recording to `wav` if given;
    /// `None` when neither is wanted or the audio cannot load.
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
        let engine = audio::start_for_watch(paths, live, wav)?;
        Some(Self {
            engine,
            queue,
            seen: HashMap::new(),
            first: true,
            counts: Counts::default(),
        })
    }

    /// Whose ears the engine is: `AudioEngine::set_local_player`.
    pub fn set_local_player(&mut self, player: Option<usize>) {
        self.engine.set_local_player(player);
    }

    /// Once per logic frame, after it ran.
    pub fn frame(&mut self, list: &ObjectList, ctx: &NewObjectContext<'_>, human: usize) {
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
        self.production_cues(list, ctx, human);
        self.engine.end_frame();
    }

    fn production_cues(&mut self, list: &ObjectList, ctx: &NewObjectContext<'_>, human: usize) {
        let (task_complete, created) = (field("VoiceTaskComplete"), field("VoiceCreated"));
        let structure = 1u128
            << iron_dunes_data::thing::KIND_OF_NAMES
                .iter()
                .position(|k| *k == "STRUCTURE")
                .expect("STRUCTURE");
        let mut now = HashMap::new();
        let mut cues: Vec<(Vec<u8>, [f32; 3], bool)> = Vec::new();
        for &index in &list.registered {
            let o = &list.objects[index];
            if o.status & OBJECT_STATUS_DESTROYED != 0 {
                continue;
            }
            let team = &ctx.teams.teams[o.team];
            if ctx.teams.prototypes[team.prototype].owner != human {
                continue;
            }
            let building = o.status & OBJECT_STATUS_UNDER_CONSTRUCTION != 0;
            now.insert(o.id, building);
            if self.first {
                continue;
            }
            let template = &ctx.things.templates[o.template];
            match self.seen.get(&o.id) {
                // Finished: the builder's "task complete".
                Some(true) if !building => {
                    let dozer = (o.builder != INVALID_ID)
                        .then(|| list.find(o.builder))
                        .flatten()
                        .map(|i| &list.objects[i]);
                    if let Some(d) = dozer {
                        if let Some(event) = &ctx.things.templates[d.template].audio[task_complete]
                        {
                            cues.push((event.clone(), d.position, true));
                        }
                    }
                }
                // New out of a factory: its "created".
                None if template.kind_of & structure == 0 && o.producer != INVALID_ID => {
                    // `getVoiceCreated()`, then the first of a batch's
                    // `getPerUnitSound("VoiceCreate")`.
                    let per_unit = template.per_unit_sounds.get(&b"VoiceCreate"[..]);
                    for event in [template.audio[created].as_ref(), per_unit]
                        .into_iter()
                        .flatten()
                    {
                        cues.push((event.clone(), o.position, false));
                    }
                }
                _ => {}
            }
        }
        for (event, at, built) in cues {
            if self.engine.play_event(&event, Some(at)) {
                if built {
                    self.counts.built += 1;
                } else {
                    self.counts.created += 1;
                }
            }
        }
        self.seen = now;
        self.first = false;
    }

    /// Stops the output and writes the WAV.
    pub fn finish(self) {
        eprintln!(
            "audio: {} sounds started, {} refused; {} responses, {} construction and {} unit cues",
            self.engine.started,
            self.engine.refused,
            self.counts.voices,
            self.counts.built,
            self.counts.created
        );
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

    #[test]
    fn the_cue_fields_exist() {
        assert_eq!(AUDIO_FIELD_NAMES[field("VoiceCreated")], "VoiceCreated");
        assert_eq!(
            AUDIO_FIELD_NAMES[field("VoiceTaskComplete")],
            "VoiceTaskComplete"
        );
    }
}
