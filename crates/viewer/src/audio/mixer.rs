//! The software mixer: positional gain and pan from the listener, linear
//! resampling with pitch, per-event `Limit`, and a priority-ordered voice
//! cap (`Sample2DCount` / `Sample3DCount`). Miles did this in retail.

use super::bank::{next_pick, AudioRandom, Resolved, ST_VOICE};
use oxide_hour_data::audio::RangeVolumeFade;

/// The output rate: 44100 Hz stereo, 1470 frames per 30 Hz logic frame.
pub const OUTPUT_RATE: u32 = 44_100;
pub const FRAMES_PER_LOGIC_FRAME: usize = (OUTPUT_RATE / 30) as usize;

/// The microphone and the direction to its right.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Listener {
    pub position: [f32; 3],
    /// A unit vector in the ground plane pointing to the listener's right.
    pub right: [f32; 2],
    /// `AudioManager::m_zoomVolume`: the 3D volume's camera-distance
    /// adjustment (`set3DVolumeAdjustment`), 1 when the camera is close.
    pub zoom: f32,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            position: [0.0; 3],
            right: [1.0, 0.0],
            zoom: 1.0,
        }
    }
}

/// `AudioManager::update`'s zoom volume: with `amount` of the 3D volume
/// given to zooming, it is `1 - amount` with the camera `max` or more from
/// the microphone, rising linearly to 1 at `min`.
pub fn zoom_volume(camera: [f32; 3], microphone: [f32; 3], min: f32, max: f32, amount: f32) -> f32 {
    let mut zoom = 1.0 - amount;
    if amount > 0.0 {
        let d = [
            camera[0] - microphone[0],
            camera[1] - microphone[1],
            camera[2] - microphone[2],
        ];
        let dist = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
        if dist < min {
            zoom = 1.0;
        } else if dist < max {
            let scalar = (dist - min) / (max - min);
            zoom = 1.0 - scalar * amount;
        }
    }
    zoom
}

/// 1.04's `MilesAudioManager::getEffectiveVolume` past the event volume and
/// category: 0 at `max_distance` or beyond; with the range fade on, beyond
/// `min_distance` the volume is scaled by `1 - ((d - min) / (max - min))^e`,
/// with the power taken in double as the CRT `pow` does (`0x4104b0`). EA's
/// released source scales by `min / distance` here instead; 1.04 has no such
/// factor (what is heard still falls off through Miles, [`spatial`]).
pub fn effective_volume(
    volume: f32,
    distance: f32,
    min_distance: f32,
    max_distance: f32,
    fade: RangeVolumeFade,
) -> f32 {
    if distance >= max_distance {
        return 0.0;
    }
    if !fade.enabled || distance <= min_distance {
        return volume;
    }
    let ratio = (distance - min_distance) / (max_distance - min_distance);
    let kept = 1.0 - f64::from(ratio).powf(f64::from(fade.exponent));
    (kept * f64::from(volume)) as f32
}

/// The left and right gains of a sound at `at` heard from `listener`, or
/// `None` past `max_distance`. Within `min_distance` the gain is 1; past it
/// Miles' 3D rolloff falls as `min_distance / distance`. The pan is the
/// sound's direction across the listener, softened inside `min_distance`,
/// with constant power and unity gain at the centre.
pub fn spatial(
    listener: &Listener,
    at: [f32; 3],
    min_distance: f32,
    max_distance: f32,
) -> Option<(f32, f32)> {
    let d = [
        at[0] - listener.position[0],
        at[1] - listener.position[1],
        at[2] - listener.position[2],
    ];
    let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    // `SoundManager::canPlayNow` culls at `distance >= MaxRange`.
    if max_distance > 0.0 && distance >= max_distance {
        return None;
    }
    let min = min_distance.max(1.0);
    let gain = if distance <= min { 1.0 } else { min / distance };
    let across = d[0] * listener.right[0] + d[1] * listener.right[1];
    let pan = if distance > 0.0 {
        (across / distance * (distance / min).min(1.0)).clamp(-1.0, 1.0)
    } else {
        0.0
    };
    // Constant power (sqrt((1 -+ pan) / 2)), scaled by sqrt(2) for unity
    // at the centre and capped at 1.
    let left = (1.0 - pan).sqrt().min(1.0);
    let right = (1.0 + pan).sqrt().min(1.0);
    Some((gain * left, gain * right))
}

#[derive(Debug, Clone)]
pub struct Voice {
    pub sound: Resolved,
    /// Where it plays, or `None` for a 2D (interface) sound.
    pub at: Option<[f32; 3]>,
    /// The category volume (`DefaultSoundVolume` etc.) times the event's.
    pub gain: f32,
    /// The event's own volume, before the category's: what a change of
    /// the system volumes re-levels it from.
    pub base: f32,
    /// The object it follows (`AudioEventRTS::setObjectID`): its position
    /// is updated while it lives, then kept (`OT_Dead`).
    pub owner: Option<u32>,
    /// The engine's handle; 0 for none.
    pub handle: u64,
    /// Music, which takes no sample channel.
    pub music: bool,
    portion: usize,
    position: f64,
    delay: usize,
    /// `AudioEventRTS::m_loopCount` and `m_playingAudioIndex`, kept by the
    /// playing copy of the event.
    loop_count: i32,
    pick: i32,
    rng: AudioRandom,
    serial: u64,
}

/// `MSEC_PER_LOGICFRAME_REAL`: `startNextLoop` re-requests a loop with a
/// longer delay (`m_rerequestOnNextUpdate`) and starts a shorter one at once.
const MSEC_PER_LOGIC_FRAME: f32 = 1000.0 / 30.0;

impl Voice {
    pub fn new(sound: Resolved, at: Option<[f32; 3]>, gain: f32) -> Self {
        let delay = Self::delay_frames(sound.delay_ms);
        let (loop_count, pick, rng) = (sound.loop_count, sound.pick, AudioRandom::new(sound.seed));
        Self {
            sound,
            at,
            gain,
            base: gain,
            owner: None,
            handle: 0,
            music: false,
            portion: 0,
            position: 0.0,
            delay,
            loop_count,
            pick,
            rng,
            serial: 0,
        }
    }

    /// A delay in output frames: `MilesAudioManager` holds a request
    /// while its delay is at least a logic frame, taking a frame off per
    /// update (`shouldProcessRequestThisFrame`, `adjustRequest`), and the
    /// remainder goes to a delay filter with no mix, so the wait is whole
    /// logic frames.
    fn delay_frames(delay_ms: f32) -> usize {
        (delay_ms.max(0.0) / MSEC_PER_LOGIC_FRAME) as usize * FRAMES_PER_LOGIC_FRAME
    }

    fn positional(&self) -> bool {
        self.at.is_some()
    }

    /// Whether it holds a sample channel: sounding, not music, not waiting
    /// on its delay in the request list.
    fn holds_sample(&self) -> bool {
        !self.music && self.delay == 0
    }

    /// `MilesAudioManager::notifyOfAudioCompletion` at the end of a
    /// portion. A looping event treats a finished attack as a finished
    /// sound (`PP_Attack` becomes `PP_Sound`), then `decreaseLoopCount` and
    /// `startNextLoop`: while `hasMoreLoops`, `generateFilename` picks the
    /// next file (`RANDOM` or sequential) and draws a new delay, and the
    /// sound plays again without its attack. Otherwise
    /// `advanceNextPlayPortion`: attack, sound, decay, done.
    fn next_portion(&mut self) {
        self.position = 0.0;
        if self.sound.looping && self.portion <= self.sound.main {
            // `AudioEventRTS::decreaseLoopCount`.
            if self.loop_count == 1 {
                self.loop_count = -1;
            } else if self.loop_count > 1 {
                self.loop_count -= 1;
            }
            // `hasMoreLoops`.
            if self.loop_count >= 0 {
                let count = self.sound.choices.len() as i32;
                if count > 0 {
                    // A sound effect: `generateFilename`.
                    self.pick = next_pick(self.sound.random, self.pick, count, &mut self.rng);
                    let (lo, hi) = self.sound.delay_range;
                    self.sound.delay_ms = self.rng.real(lo, hi);
                    match self.sound.choices[self.pick as usize].clone() {
                        Some(pcm) => self.sound.portions[self.sound.main] = pcm,
                        None => {
                            // No file: `startNextLoop` fails and the
                            // sample stops.
                            self.portion = self.sound.portions.len();
                            return;
                        }
                    }
                }
                self.portion = self.sound.main;
                self.delay = Self::delay_frames(self.sound.delay_ms);
                return;
            }
            // Past the loops: `advanceNextPlayPortion` from `PP_Sound`.
            self.portion = self.sound.main + 1;
            return;
        }
        self.portion += 1;
    }
}

#[derive(Debug, Clone)]
pub struct Mixer {
    pub voices: Vec<Voice>,
    pub listener: Listener,
    pub max_2d: usize,
    pub max_3d: usize,
    serial: u64,
}

/// Why [`Mixer::add`] refused a voice.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refused {
    OutOfRange,
    /// `violatesVoice`: its object already speaks.
    Voice,
    Limit,
    NoChannel,
}

impl Mixer {
    pub fn new(max_2d: usize, max_3d: usize) -> Self {
        Self {
            voices: Vec::new(),
            listener: Listener::default(),
            max_2d: max_2d.max(1),
            max_3d: max_3d.max(1),
            serial: 0,
        }
    }

    /// Starts a voice, applying the event's `Limit` (with `INTERRUPT` the
    /// oldest instance stops, otherwise the new one is dropped) and the
    /// channel cap (the lowest-priority, oldest voice below the new one's
    /// priority gives way).
    pub fn add(&mut self, mut voice: Voice) -> Result<(), Refused> {
        if let Some(at) = voice.at {
            if spatial(
                &self.listener,
                at,
                voice.sound.min_distance,
                voice.sound.max_distance,
            )
            .is_none()
            {
                return Err(Refused::OutOfRange);
            }
        }
        // `SoundManager::violatesVoice`: a `VOICE` sound whose object
        // already plays one (`isObjectPlayingVoice`) is refused, unless it
        // interrupts (`isInterrupting`), when `canPlayNow` passes it at
        // once, past the limit (both then play).
        let speaks = |v: &Voice| v.sound.type_bits & ST_VOICE != 0 && v.owner == voice.owner;
        let violates = voice.sound.type_bits & ST_VOICE != 0
            && voice.owner.is_some_and(|o| o != 0)
            && self.voices.iter().any(speaks);
        if violates && !voice.sound.interrupt {
            return Err(Refused::Voice);
        }
        if voice.sound.limit > 0 && !violates {
            let same: Vec<usize> = (0..self.voices.len())
                .filter(|&i| self.voices[i].sound.event == voice.sound.event)
                .collect();
            if same.len() >= voice.sound.limit as usize {
                if !voice.sound.interrupt {
                    return Err(Refused::Limit);
                }
                let oldest = *same
                    .iter()
                    .min_by_key(|&&i| self.voices[i].serial)
                    .expect("limit is positive");
                self.voices.remove(oldest);
            }
        }
        // Only a sounding voice holds a sample: one waiting on its delay is
        // a request (`m_audioRequests`), which `canPlayNow`'s
        // `m_numPlaying3DSamples` does not count and
        // `killLowestPrioritySoundImmediately` cannot take.
        let positional = voice.positional();
        let cap = if positional { self.max_3d } else { self.max_2d };
        let channel = |v: &Voice| v.holds_sample() && v.positional() == positional;
        let used = self.voices.iter().filter(|v| channel(v)).count();
        if !voice.music && used >= cap {
            let victim = (0..self.voices.len())
                .filter(|&i| channel(&self.voices[i]))
                .filter(|&i| self.voices[i].sound.priority < voice.sound.priority)
                .min_by_key(|&i| (self.voices[i].sound.priority, self.voices[i].serial));
            match victim {
                // A delayed request passes `isPlayingLowerPriority` now and
                // takes its sample when its delay ends.
                Some(_) if voice.delay > 0 => {}
                Some(i) => {
                    self.voices.remove(i);
                }
                None => return Err(Refused::NoChannel),
            }
        }
        self.serial += 1;
        voice.serial = self.serial;
        self.voices.push(voice);
        Ok(())
    }

    /// Whether the voice with `handle` still plays.
    pub fn is_playing(&self, handle: u64) -> bool {
        handle != 0 && self.voices.iter().any(|v| v.handle == handle)
    }

    /// `removeAudioEvent`: stops the voice with `handle`; a loop with a
    /// decay portion goes on to play it.
    pub fn stop(&mut self, handle: u64) {
        if handle == 0 {
            return;
        }
        self.voices.retain_mut(|v| {
            if v.handle != handle {
                return true;
            }
            let decay = v.sound.main + 1;
            if v.portion <= v.sound.main && decay < v.sound.portions.len() {
                v.portion = decay;
                v.position = 0.0;
                v.delay = 0;
                true
            } else {
                false
            }
        });
    }

    /// `MilesAudioManager::processPlayingList`'s cull of quiet 3D sounds:
    /// a playing positional voice whose effective volume (1.04's
    /// `getEffectiveVolume`: the event's volume and shift, `m_sound3DVolume`,
    /// then the range fade, nothing at `MaxRange` or past it), divided by
    /// `m_soundVolume` when `m_sound3DVolume` is above 0, is below
    /// `MinSampleVolume` is released. Voices still waiting on their delay
    /// are requests, not yet in the playing list. A looping ambient that is
    /// killed this way is retried by its drawable the next frame, so it is
    /// requested every frame until it is loud enough to stay.
    pub fn cull_quiet(
        &mut self,
        min_volume: f32,
        sound_3d: f32,
        sound_2d: f32,
        fade: RangeVolumeFade,
    ) {
        let listener = self.listener.position;
        let sound_3d = sound_3d.clamp(0.0, 1.0);
        let divisor = if sound_3d > 0.0 { sound_2d } else { 1.0 };
        self.voices.retain(|v| {
            let Some(at) = v.at else {
                return true;
            };
            if v.music || v.delay > 0 {
                return true;
            }
            let d = [
                listener[0] - at[0],
                listener[1] - at[1],
                listener[2] - at[2],
            ];
            let distance = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
            let volume = effective_volume(
                v.base * sound_3d,
                distance,
                v.sound.min_distance,
                v.sound.max_distance,
                fade,
            );
            volume / divisor >= min_volume
        });
    }

    /// Moves the voices that follow an object still alive.
    pub fn follow(&mut self, position_of: &dyn Fn(u32) -> Option<[f32; 3]>) {
        for v in &mut self.voices {
            if let (Some(owner), Some(_)) = (v.owner, v.at) {
                if let Some(at) = position_of(owner) {
                    v.at = Some(at);
                }
            }
        }
    }

    /// Adds `frames` stereo frames of the mix to `out` (interleaved; it
    /// holds `2 * frames` samples, which the caller zeroes), retiring
    /// finished voices.
    pub fn mix(&mut self, out: &mut [f32]) {
        let frames = out.len() / 2;
        let listener = self.listener;
        let (max_2d, max_3d) = (self.max_2d, self.max_3d);
        // The samples held as the chunk starts, and who holds them, for a
        // delayed request that takes one as its wait ends.
        let holders: Vec<(u64, usize, bool)> = self
            .voices
            .iter()
            .filter(|v| v.holds_sample())
            .map(|v| (v.serial, v.sound.priority, v.positional()))
            .collect();
        let mut held = [
            holders.iter().filter(|h| !h.2).count(),
            holders.iter().filter(|h| h.2).count(),
        ];
        let mut killed: Vec<u64> = Vec::new();
        // `processRequestList` for a request whose delay has run out:
        // `checkForSample`'s `canPlayNow` (still in range, a free sample
        // or a lower-priority sound to take it from) before it plays.
        let mut take_sample = |v: &Voice, in_range: bool, held: &mut [usize; 2]| -> bool {
            if v.music {
                return true;
            }
            if !in_range {
                return false;
            }
            let positional = v.positional();
            let cap = if positional { max_3d } else { max_2d };
            let slot = usize::from(positional);
            if held[slot] < cap {
                held[slot] += 1;
                return true;
            }
            // `killLowestPrioritySoundImmediately`: the lowest-priority,
            // oldest sound below this one gives up its sample.
            let victim = holders
                .iter()
                .filter(|h| h.2 == positional && h.1 < v.sound.priority && h.0 != v.serial)
                .filter(|h| !killed.contains(&h.0))
                .min_by_key(|h| (h.1, h.0));
            match victim {
                Some(h) => {
                    killed.push(h.0);
                    true
                }
                None => false,
            }
        };
        self.voices.retain_mut(|v| {
            let gains =
                v.at.map(|at| spatial(&listener, at, v.sound.min_distance, v.sound.max_distance));
            // `MilesAudioManager::processPlayingList` kills 3D sounds that
            // fall out of range; a request waiting on its delay is not in
            // the playing list.
            if v.delay == 0 && matches!(gains, Some(None)) {
                return false;
            }
            let in_range = !matches!(gains, Some(None));
            // `m_sound3DVolume` is the zoom times the system 3D volume (in
            // the voice's gain), clamped to 1, which it never reaches with
            // the INI's 80%.
            let (left, right) = match gains {
                Some(Some((l, r))) => (l * listener.zoom, r * listener.zoom),
                Some(None) => (0.0, 0.0),
                None => (1.0, 1.0),
            };
            let (left, right) = (left * v.gain, right * v.gain);
            let mut f = 0;
            if v.delay > 0 {
                let skip = v.delay.min(frames);
                v.delay -= skip;
                f = skip;
                if v.delay == 0 && !take_sample(v, in_range, &mut held) {
                    return false;
                }
            }
            while f < frames {
                let Some(pcm) = v.sound.portions.get(v.portion) else {
                    return false;
                };
                let channels = usize::from(pcm.channels.max(1));
                let len = pcm.frames();
                let step =
                    f64::from(pcm.sample_rate) * f64::from(v.sound.pitch) / f64::from(OUTPUT_RATE);
                while f < frames {
                    let i = v.position as usize;
                    if i >= len {
                        break;
                    }
                    let t = (v.position - i as f64) as f32;
                    let j = (i + 1).min(len - 1);
                    let sample =
                        |frame: usize, c: usize| f32::from(pcm.samples[frame * channels + c]);
                    let (l, r) = if channels == 1 {
                        let s = sample(i, 0) + (sample(j, 0) - sample(i, 0)) * t;
                        (s, s)
                    } else {
                        let l = sample(i, 0) + (sample(j, 0) - sample(i, 0)) * t;
                        let r = sample(i, 1) + (sample(j, 1) - sample(i, 1)) * t;
                        if v.at.is_some() {
                            // Miles plays 3D samples as mono.
                            ((l + r) * 0.5, (l + r) * 0.5)
                        } else {
                            (l, r)
                        }
                    };
                    out[2 * f] += l * left;
                    out[2 * f + 1] += r * right;
                    v.position += step;
                    f += 1;
                }
                if v.position as usize >= len {
                    v.next_portion();
                    if v.delay > 0 {
                        // `startNextLoop` with a delay: the sample is
                        // released and the event re-requested.
                        if !v.music {
                            let slot = usize::from(v.positional());
                            held[slot] = held[slot].saturating_sub(1);
                        }
                        let skip = v.delay.min(frames - f);
                        v.delay -= skip;
                        f += skip;
                        if v.delay == 0 && !take_sample(v, in_range, &mut held) {
                            return false;
                        }
                    }
                }
            }
            v.portion < v.sound.portions.len()
        });
        if !killed.is_empty() {
            self.voices.retain(|v| !killed.contains(&v.serial));
        }
    }

    /// Mixes `frames` frames to saturated 16-bit samples.
    pub fn render(&mut self, frames: usize) -> Vec<i16> {
        let mut buffer = vec![0.0f32; frames * 2];
        self.mix(&mut buffer);
        buffer
            .iter()
            .map(|&s| s.round().clamp(-32768.0, 32767.0) as i16)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_formats::audio::Pcm;
    use std::sync::Arc;

    fn sound(event: &str, limit: i32, interrupt: bool, priority: usize, frames: usize) -> Resolved {
        let mut s = Resolved::once(
            event.as_bytes().to_vec(),
            Arc::new(Pcm {
                sample_rate: OUTPUT_RATE,
                channels: 1,
                samples: vec![1000; frames],
            }),
        );
        s.min_distance = 100.0;
        s.max_distance = 500.0;
        s.limit = limit;
        s.interrupt = interrupt;
        s.priority = priority;
        s.world = true;
        s
    }

    fn pcm(value: i16, frames: usize) -> Arc<Pcm> {
        Arc::new(Pcm {
            sample_rate: OUTPUT_RATE,
            channels: 1,
            samples: vec![value; frames],
        })
    }

    fn left(out: &[i16]) -> Vec<i16> {
        out.iter().step_by(2).copied().collect()
    }

    #[test]
    fn loops_with_delay_then_decay_on_stop() {
        let mut m = Mixer::new(4, 4);
        // Attack 2 frames of 100, a forever loop of one 3-frame sound of 200
        // with a 40 ms delay (one logic frame) between plays, and a 2-frame
        // decay of 300; 2D.
        let mut s = sound("Loop", 0, false, 1, 0);
        s.portions = vec![pcm(100, 2), pcm(200, 3), pcm(300, 2)];
        s.choices = vec![Some(pcm(200, 3))];
        s.main = 1;
        s.looping = true;
        s.loop_count = 0;
        s.delay_ms = 40.0;
        s.delay_range = (40.0, 40.0);
        let mut v = Voice::new(s, None, 1.0);
        v.handle = 7;
        // The first delay (a whole frame) comes before the attack; the
        // attack's end starts the first loop, which draws its own delay.
        m.add(v).unwrap();
        let f = FRAMES_PER_LOGIC_FRAME;
        let out = left(&m.render(2 * f + 5));
        assert!(out[..f].iter().all(|&s| s == 0));
        assert_eq!(&out[f..f + 2], &[100, 100]);
        assert!(out[f + 2..2 * f + 2].iter().all(|&s| s == 0));
        assert_eq!(&out[2 * f + 2..], &[200, 200, 200]);
        let out = left(&m.render(f + 3));
        assert!(out[..f].iter().all(|&s| s == 0));
        assert_eq!(&out[f..], &[200, 200, 200]);
        assert!(m.is_playing(7));
        // Stopping a loop plays its decay, then it ends.
        m.stop(7);
        let out = m.render(4);
        assert_eq!((out[0], out[2], out[4]), (300, 300, 0));
        assert!(!m.is_playing(7));
        // `LoopCount = 2` with no attack plays the sound twice.
        let mut s = sound("Twice", 0, false, 1, 2);
        s.looping = true;
        s.loop_count = 2;
        s.choices = vec![Some(pcm(1000, 2))];
        m.add(Voice::new(s.clone(), None, 1.0)).unwrap();
        assert_eq!(left(&m.render(6)), [1000, 1000, 1000, 1000, 0, 0]);
        // With an attack the attack's end takes a loop: the sound plays once.
        s.portions.insert(0, pcm(5, 1));
        s.main = 1;
        m.add(Voice::new(s.clone(), None, 1.0)).unwrap();
        assert_eq!(left(&m.render(5)), [5, 1000, 1000, 0, 0]);
        // And `LoopCount = 1` with an attack never reaches the sound.
        s.loop_count = 1;
        m.add(Voice::new(s, None, 1.0)).unwrap();
        assert_eq!(left(&m.render(3)), [5, 0, 0]);
        assert!(m.voices.is_empty());
    }

    #[test]
    fn each_loop_picks_its_file() {
        // Three 1-frame files 1, 2, 3; sequential from the first pick.
        let files = || vec![Some(pcm(1, 1)), Some(pcm(2, 1)), Some(pcm(3, 1))];
        let mut s = sound("Seq", 0, false, 1, 0);
        s.portions = vec![pcm(1, 1)];
        s.choices = files();
        s.looping = true;
        s.loop_count = 5;
        s.pick = 0;
        let mut m = Mixer::new(4, 4);
        m.add(Voice::new(s.clone(), None, 1.0)).unwrap();
        assert_eq!(left(&m.render(6)), [1, 2, 3, 1, 2, 0]);
        // Random never repeats the last pick with more than two files.
        s.random = true;
        s.loop_count = 0;
        s.seed = 12345;
        m.add(Voice::new(s.clone(), None, 1.0)).unwrap();
        let out = left(&m.render(400));
        assert!(out.windows(2).all(|w| w[0] != w[1]), "{out:?}");
        for value in 1..=3 {
            assert!(out.contains(&value));
        }
        // A missing file ends the loop.
        m.voices.clear();
        s.random = false;
        s.choices[1] = None;
        m.add(Voice::new(s, None, 1.0)).unwrap();
        assert_eq!(left(&m.render(3)), [1, 0, 0]);
        assert!(m.voices.is_empty());
    }

    #[test]
    fn follows_its_object_and_dies_out_of_range() {
        let mut m = Mixer::new(4, 4);
        let mut v = Voice::new(sound("Tank", 0, false, 1, 1000), Some([0.0; 3]), 1.0);
        v.owner = Some(42);
        m.add(v).unwrap();
        let out = m.render(1);
        assert_eq!((out[0], out[1]), (1000, 1000));
        // The owner drives right to 200: hard right at half gain.
        m.follow(&|id| (id == 42).then_some([200.0, 0.0, 0.0]));
        let out = m.render(1);
        assert_eq!((out[0], out[1]), (0, 500));
        // The owner is gone: the sound stays where it was (`OT_Dead`).
        m.follow(&|_| None);
        assert_eq!(m.voices[0].at, Some([200.0, 0.0, 0.0]));
        // Past MaxRange the voice is killed.
        m.follow(&|_| Some([900.0, 0.0, 0.0]));
        m.voices[0].owner = Some(1);
        m.follow(&|_| Some([900.0, 0.0, 0.0]));
        m.render(1);
        assert!(m.voices.is_empty());
    }

    #[test]
    fn one_voice_per_object() {
        let mut m = Mixer::new(4, 4);
        let voice = |name: &str, owner: u32, interrupt: bool| {
            let mut s = sound(name, 0, interrupt, 1, 10);
            s.type_bits = ST_VOICE;
            let mut v = Voice::new(s, None, 1.0);
            v.owner = Some(owner);
            v
        };
        m.add(voice("Select", 5, false)).unwrap();
        // The same object cannot speak twice; another object can.
        assert_eq!(m.add(voice("Move", 5, false)), Err(Refused::Voice));
        assert_eq!(m.add(voice("Move", 6, false)), Ok(()));
        // An interrupting voice passes and both play.
        assert_eq!(m.add(voice("Attack", 5, true)), Ok(()));
        assert_eq!(m.voices.len(), 3);
    }

    #[test]
    fn quiet_3d_voices_are_released_by_their_effective_volume() {
        // `processPlayingList`: volume 0.45, 3D volume 0.64, 2D 0.72,
        // MinRange 100, MaxRange 500, 1.04's range fade with exponent 4: at
        // 400 the effective volume is 0.45 * 0.64 * (1 - 0.75^4) / 0.72 =
        // 0.2734, kept at a floor of 0.27 and released at 0.28; a 2D voice
        // is never culled.
        for (floor, kept) in [(0.27, true), (0.28, false)] {
            let mut m = Mixer::new(4, 4);
            let mut s = sound("Quiet", 0, false, 1, 10);
            s.volume = 0.45;
            let mut v = Voice::new(s.clone(), Some([400.0, 0.0, 0.0]), 1.0);
            v.base = 0.45;
            v.handle = 1;
            m.add(v).unwrap();
            let mut flat = Voice::new(s, None, 1.0);
            flat.base = 0.45;
            flat.handle = 2;
            m.add(flat).unwrap();
            m.cull_quiet(floor, 0.64, 0.72, RangeVolumeFade::default());
            assert_eq!(m.is_playing(1), kept, "floor {floor}");
            assert!(m.is_playing(2));
        }
    }

    #[test]
    fn the_range_fade_silences_a_sound_just_inside_its_max_range() {
        // ChinookAmbientLoop (Volume 45, MinRange 100, MaxRange 600) in
        // 18-13-02 1926-1937: retail's effective volume over m_soundVolume
        // falls from 0.395 inside MinRange to MinSampleVolume (0.02) about
        // 7 short of MaxRange, so the loop is released and its drawable
        // asks again while it is still in range.
        let fade = RangeVolumeFade::default();
        let full = 0.39525;
        assert_eq!(effective_volume(full, 90.0, 100.0, 600.0, fade), full);
        let at = |d: f32| effective_volume(full, d, 100.0, 600.0, fade);
        assert!((at(554.7) - 0.125).abs() < 1e-3, "{}", at(554.7));
        assert!(
            at(593.0) > 0.02 && at(594.0) < 0.02,
            "{} {}",
            at(593.0),
            at(594.0)
        );
        assert_eq!(at(600.0), 0.0);
        // Without the fade only MaxRange silences it.
        let off = RangeVolumeFade {
            enabled: false,
            exponent: 4.0,
        };
        assert_eq!(effective_volume(full, 599.0, 100.0, 600.0, off), full);
    }

    #[test]
    fn music_takes_no_channel() {
        let mut m = Mixer::new(1, 1);
        m.add(Voice::new(sound("Ui", 0, false, 1, 10), None, 1.0))
            .unwrap();
        let mut music = Voice::new(sound("Track", 0, false, 0, 10), None, 1.0);
        music.music = true;
        assert_eq!(m.add(music), Ok(()));
        assert_eq!(m.voices.len(), 2);
    }

    #[test]
    fn distance_falloff() {
        let l = Listener::default();
        let (a, b) = spatial(&l, [0.0, 50.0, 0.0], 100.0, 500.0).unwrap();
        assert_eq!(
            (a, b),
            (1.0, 1.0),
            "inside MinRange, ahead: full and centred"
        );
        let (a, b) = spatial(&l, [0.0, 200.0, 0.0], 100.0, 500.0).unwrap();
        assert!((a - 0.5).abs() < 1e-6 && (b - 0.5).abs() < 1e-6, "{a} {b}");
        let (a, b) = spatial(&l, [0.0, 400.0, 0.0], 100.0, 500.0).unwrap();
        assert!((a - 0.25).abs() < 1e-6 && (b - 0.25).abs() < 1e-6);
        assert_eq!(spatial(&l, [0.0, 501.0, 0.0], 100.0, 500.0), None);
    }

    #[test]
    fn pan_follows_listener_right() {
        let l = Listener::default();
        // Hard right at 200: left silent, right at the 0.5 rolloff.
        let (a, b) = spatial(&l, [200.0, 0.0, 0.0], 100.0, 500.0).unwrap();
        assert!(a.abs() < 1e-6 && (b - 0.5).abs() < 1e-6, "{a} {b}");
        let (a, b) = spatial(&l, [-200.0, 0.0, 0.0], 100.0, 500.0).unwrap();
        assert!((a - 0.5).abs() < 1e-6 && b.abs() < 1e-6, "{a} {b}");
        // Turned to face +x, a sound at +x is ahead; +y is on the left.
        let facing_x = Listener {
            position: [0.0; 3],
            right: [0.0, -1.0],
            zoom: 1.0,
        };
        let (a, b) = spatial(&facing_x, [200.0, 0.0, 0.0], 100.0, 500.0).unwrap();
        assert!((a - b).abs() < 1e-6);
        let (a, b) = spatial(&facing_x, [0.0, 200.0, 0.0], 100.0, 500.0).unwrap();
        assert!(a > b && b.abs() < 1e-6);
        // Inside MinRange the pan softens toward the centre.
        let (a, b) = spatial(&l, [50.0, 0.0, 0.0], 100.0, 500.0).unwrap();
        assert!(a > 0.5 && b == 1.0, "{a} {b}");
    }

    /// A loop waiting on its delay is a request, not a playing sample
    /// (`MilesAudioManager::startNextLoop` re-requests it, and
    /// `canPlayNow` counts only `m_numPlaying3DSamples`): it leaves its
    /// channel to others while it waits, and when the wait ends
    /// `checkForSample` gives it a free sample, takes one from a
    /// lower-priority sound, or drops it.
    #[test]
    fn a_delayed_loop_holds_no_channel_while_it_waits() {
        let f = FRAMES_PER_LOGIC_FRAME;
        let looped = |name: &str, priority: usize| {
            let mut s = sound(name, 0, false, priority, 0);
            s.portions = vec![pcm(100, 1)];
            s.choices = vec![Some(pcm(100, 1))];
            s.looping = true;
            s.loop_count = 0;
            s.delay_ms = 3.0 * 1000.0 / 30.0 + 1.0;
            s.delay_range = (s.delay_ms, s.delay_ms);
            s
        };
        let mut m = Mixer::new(1, 1);
        // Waiting on its first delay, the ambient holds no sample: a
        // one-shot of the same priority still starts.
        m.add(Voice::new(looped("Ambient", 1), Some([0.0; 3]), 1.0))
            .unwrap();
        assert_eq!(
            m.add(Voice::new(
                sound("Shot", 0, false, 1, 4 * f),
                Some([0.0; 3]),
                1.0
            )),
            Ok(())
        );
        // Its delay ends while the shot plays: no sample, no lower
        // priority to take from, so it is dropped.
        m.render(3 * f + 1);
        let names: Vec<&[u8]> = m.voices.iter().map(|v| &v.sound.event[..]).collect();
        assert_eq!(names, [&b"Shot"[..]]);
        // A higher-priority loop takes the sample from a lower one.
        let mut m = Mixer::new(1, 1);
        m.add(Voice::new(looped("Ambient", 3), Some([0.0; 3]), 1.0))
            .unwrap();
        m.add(Voice::new(
            sound("Shot", 0, false, 1, 4 * f),
            Some([0.0; 3]),
            1.0,
        ))
        .unwrap();
        m.render(3 * f + 1);
        let names: Vec<&[u8]> = m.voices.iter().map(|v| &v.sound.event[..]).collect();
        assert_eq!(names, [&b"Ambient"[..]]);
    }

    #[test]
    fn limit_interrupt_and_priority_cap() {
        let mut m = Mixer::new(1, 2);
        assert_eq!(
            m.add(Voice::new(
                sound("Gun", 1, false, 1, 10),
                Some([0.0; 3]),
                1.0
            )),
            Ok(())
        );
        assert_eq!(
            m.add(Voice::new(
                sound("Gun", 1, false, 1, 10),
                Some([0.0; 3]),
                1.0
            )),
            Err(Refused::Limit)
        );
        assert_eq!(
            m.add(Voice::new(
                sound("Boom", 1, true, 1, 20),
                Some([0.0; 3]),
                1.0
            )),
            Ok(())
        );
        // INTERRUPT replaces the playing Boom.
        assert_eq!(
            m.add(Voice::new(
                sound("Boom", 1, true, 1, 30),
                Some([0.0; 3]),
                1.0
            )),
            Ok(())
        );
        assert_eq!(m.voices.len(), 2);
        // The 3D cap of 2 is full: equal priority is refused, higher evicts.
        assert_eq!(
            m.add(Voice::new(
                sound("Other", 0, false, 1, 10),
                Some([0.0; 3]),
                1.0
            )),
            Err(Refused::NoChannel)
        );
        assert_eq!(
            m.add(Voice::new(
                sound("Big", 0, false, 3, 10),
                Some([0.0; 3]),
                1.0
            )),
            Ok(())
        );
        let names: Vec<&[u8]> = m.voices.iter().map(|v| &v.sound.event[..]).collect();
        assert_eq!(names, [&b"Boom"[..], b"Big"]);
        // Out of range is refused up front; 2D voices have their own cap.
        assert_eq!(
            m.add(Voice::new(
                sound("Far", 0, false, 1, 10),
                Some([0.0, 900.0, 0.0]),
                1.0
            )),
            Err(Refused::OutOfRange)
        );
        assert_eq!(
            m.add(Voice::new(sound("Ui", 0, false, 1, 10), None, 1.0)),
            Ok(())
        );
    }

    #[test]
    fn mixes_resamples_and_retires() {
        let mut m = Mixer::new(4, 4);
        let mut s = sound("Half", 0, false, 1, 100);
        s.portions = vec![Arc::new(Pcm {
            sample_rate: OUTPUT_RATE / 2,
            channels: 1,
            samples: vec![2000; 100],
        })];
        m.add(Voice::new(s, Some([200.0, 0.0, 0.0]), 0.5)).unwrap();
        let out = m.render(150);
        // Hard right at half rolloff and half gain: 2000 * 0.5 * 0.5.
        assert_eq!((out[0], out[1]), (0, 500));
        // 100 frames at 22050 Hz last 200 output frames.
        assert_eq!(m.voices.len(), 1);
        let out = m.render(100);
        assert_eq!(out[2 * 49 + 1], 500);
        assert_eq!(out[2 * 50 + 1], 0);
        assert!(m.voices.is_empty());
    }
}
