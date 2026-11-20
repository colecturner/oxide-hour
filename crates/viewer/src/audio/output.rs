//! Where the mix goes: the desktop's sound server through `pw-cat`
//! (PipeWire) or `pacat` (PulseAudio) as raw s16le stereo at 44100 Hz, and
//! a WAV file. Piping to the server's own client keeps native audio
//! libraries (and their development headers) out of the build. Windows
//! plays through `output_windows` instead and uses only the WAV half.
#![cfg_attr(windows, allow(dead_code))]

use super::mixer::{Mixer, OUTPUT_RATE};
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Frames per write: about 12 ms.
const CHUNK: usize = 512;
/// How far the writer runs ahead of the wall clock.
const LEAD: Duration = Duration::from_millis(60);

fn spawn_player() -> io::Result<(Child, &'static str)> {
    let rate = OUTPUT_RATE.to_string();
    let candidates: [(&str, Vec<&str>); 2] = [
        (
            "pw-cat",
            vec![
                "--playback",
                "--raw",
                "--format",
                "s16",
                "--rate",
                &rate,
                "--channels",
                "2",
                "--latency",
                "40ms",
                "-",
            ],
        ),
        (
            "pacat",
            vec![
                "--playback",
                "--raw",
                "--format",
                "s16le",
                "--rate",
                &rate,
                "--channels",
                "2",
                "--latency-msec",
                "40",
            ],
        ),
    ];
    let mut last = io::Error::new(io::ErrorKind::NotFound, "no pw-cat or pacat");
    for (program, args) in candidates {
        match Command::new(program)
            .args(&args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
        {
            Ok(child) => return Ok((child, program)),
            Err(e) => last = e,
        }
    }
    Err(last)
}

fn samples_to_bytes(samples: &[i16], out: &mut Vec<u8>) {
    out.clear();
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
}

/// A live output stream fed by a thread that mixes from the shared mixer.
pub struct Device {
    pub program: &'static str,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<io::Result<()>>>,
    child: Child,
}

impl Device {
    pub fn open(mixer: Arc<Mutex<Mixer>>) -> io::Result<Self> {
        let (mut child, program) = spawn_player()?;
        let mut stdin: ChildStdin = child
            .stdin
            .take()
            .ok_or_else(|| io::Error::other("no stdin"))?;
        // Fail now, not on the thread, when the server refuses the stream.
        stdin.write_all(&[0; CHUNK * 4])?;
        std::thread::sleep(Duration::from_millis(50));
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!("{program} exited: {status}")));
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread = std::thread::Builder::new().name("audio-out".into()).spawn(
            move || -> io::Result<()> {
                let started = Instant::now();
                let mut written: u64 = CHUNK as u64;
                let mut bytes = Vec::with_capacity(CHUNK * 4);
                while !thread_stop.load(Ordering::Relaxed) {
                    let played = started.elapsed() + LEAD;
                    let due = (played.as_secs_f64() * f64::from(OUTPUT_RATE)) as u64;
                    if written >= due {
                        std::thread::sleep(Duration::from_millis(4));
                        continue;
                    }
                    let samples = mixer
                        .lock()
                        .unwrap_or_else(|p| p.into_inner())
                        .render(CHUNK);
                    samples_to_bytes(&samples, &mut bytes);
                    stdin.write_all(&bytes)?;
                    written += CHUNK as u64;
                }
                Ok(())
            },
        )?;
        Ok(Self {
            program,
            stop,
            thread: Some(thread),
            child,
        })
    }

    pub fn close(mut self) -> io::Result<()> {
        self.shutdown()
    }

    fn shutdown(&mut self) -> io::Result<()> {
        self.stop.store(true, Ordering::Relaxed);
        let result = match self.thread.take() {
            Some(t) => t
                .join()
                .unwrap_or_else(|_| Err(io::Error::other("audio thread panicked"))),
            None => Ok(()),
        };
        // The thread's end closed stdin; let the player drain, then stop it.
        let _ = self.child.wait();
        result
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        if self.thread.is_some() {
            let _ = self.shutdown();
        }
    }
}

/// Writes 16-bit stereo samples as a PCM WAV file.
pub fn write_wav(path: &Path, samples: &[i16]) -> io::Result<()> {
    let data = (samples.len() * 2) as u32;
    let mut out = Vec::with_capacity(44 + data as usize);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&2u16.to_le_bytes());
    out.extend_from_slice(&OUTPUT_RATE.to_le_bytes());
    out.extend_from_slice(&(OUTPUT_RATE * 4).to_le_bytes());
    out.extend_from_slice(&4u16.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(path, out)
}

/// Peak and RMS (in dBFS) of each whole second of stereo samples.
pub fn level_table(samples: &[i16]) -> Vec<(f32, f32)> {
    samples
        .chunks(OUTPUT_RATE as usize * 2)
        .map(|second| {
            let peak = second
                .iter()
                .map(|s| i32::from(*s).abs())
                .max()
                .unwrap_or(0);
            let power: f64 = second
                .iter()
                .map(|&s| f64::from(s) * f64::from(s))
                .sum::<f64>()
                / second.len().max(1) as f64;
            let db = |v: f64| {
                if v > 0.0 {
                    (20.0 * (v / 32768.0).log10()) as f32
                } else {
                    f32::NEG_INFINITY
                }
            };
            (db(f64::from(peak)), db(power.sqrt()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use oxide_hour_formats::audio::decode_wav;

    #[test]
    fn wav_round_trips_and_levels() {
        let dir = std::env::temp_dir().join(format!("oxide-hour-wav-{}", std::process::id()));
        let path = dir.join("t.wav");
        let mut samples = vec![0i16; OUTPUT_RATE as usize * 2];
        samples.extend(std::iter::repeat_n(16384i16, OUTPUT_RATE as usize * 2));
        write_wav(&path, &samples).unwrap();
        let back = decode_wav(&std::fs::read(&path).unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!((back.sample_rate, back.channels), (OUTPUT_RATE, 2));
        assert_eq!(back.samples, samples);
        let levels = level_table(&samples);
        assert_eq!(levels.len(), 2);
        assert_eq!(levels[0].0, f32::NEG_INFINITY);
        assert!((levels[1].0 + 6.02).abs() < 0.01 && (levels[1].1 + 6.02).abs() < 0.01);
    }
}
