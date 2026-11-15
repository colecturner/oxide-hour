//! Live output on Windows: the default WASAPI device through cpal, in
//! shared mode at the device's own rate and format.
//!
//! The mixer always renders s16 stereo at [`OUTPUT_RATE`]; shared-mode
//! WASAPI usually runs at 48 kHz, so the callback resamples linearly and
//! spreads the stereo pair over the device's channels. The cpal stream is
//! not `Send` on every host, so a dedicated thread owns it, as the Linux
//! backend's writer thread owns the player's pipe.

use super::mixer::{Mixer, OUTPUT_RATE};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{FromSample, SampleFormat, SizedSample, StreamConfig};
use std::io;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

/// Mixer frames rendered per refill: about 12 ms, as on Linux.
const CHUNK: usize = 512;

/// Pulls 44.1 kHz stereo from the mixer and resamples it to the device rate.
struct Source {
    mixer: Arc<Mutex<Mixer>>,
    /// Interleaved stereo frames from the last render.
    buffer: Vec<i16>,
    /// Read position in frames, fractional, within `buffer`.
    position: f64,
    step: f64,
}

impl Source {
    fn frame(&self, index: usize) -> (f32, f32) {
        let l = self.buffer.get(index * 2).copied().unwrap_or(0);
        let r = self.buffer.get(index * 2 + 1).copied().unwrap_or(0);
        (f32::from(l) / 32768.0, f32::from(r) / 32768.0)
    }

    fn refill(&mut self) {
        // Keep the last frame so interpolation spans the chunk boundary.
        let frames = self.buffer.len() / 2;
        let tail = if frames > 0 {
            vec![self.buffer[frames * 2 - 2], self.buffer[frames * 2 - 1]]
        } else {
            vec![0, 0]
        };
        let fresh = self
            .mixer
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .render(CHUNK);
        self.position -= frames.saturating_sub(1) as f64;
        self.buffer = tail;
        self.buffer.extend_from_slice(&fresh);
    }

    fn next(&mut self) -> (f32, f32) {
        while self.position + 1.0 >= (self.buffer.len() / 2) as f64 {
            self.refill();
        }
        let index = self.position as usize;
        let t = (self.position - index as f64) as f32;
        let (l0, r0) = self.frame(index);
        let (l1, r1) = self.frame(index + 1);
        self.position += self.step;
        (l0 + (l1 - l0) * t, r0 + (r1 - r0) * t)
    }
}

fn build_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut source: Source,
) -> Result<cpal::Stream, cpal::Error>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = usize::from(config.channels).max(1);
    device.build_output_stream::<T, _, _>(
        config,
        move |data: &mut [T], _| {
            for frame in data.chunks_mut(channels) {
                let (l, r) = source.next();
                for (i, sample) in frame.iter_mut().enumerate() {
                    // Left on even channels, right on odd; mono gets the mix.
                    let v = match (channels, i % 2) {
                        (1, _) => (l + r) * 0.5,
                        (_, 0) => l,
                        _ => r,
                    };
                    *sample = T::from_sample(v);
                }
            }
        },
        |e| eprintln!("audio: WASAPI stream error: {e}"),
        None,
    )
}

fn open_stream(mixer: Arc<Mutex<Mixer>>) -> io::Result<cpal::Stream> {
    let host = cpal::default_host();
    let device = host
        .default_output_device()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no audio output device"))?;
    let supported = device.default_output_config().map_err(io::Error::other)?;
    let format = supported.sample_format();
    let config = supported.config();
    let source = Source {
        mixer,
        buffer: Vec::new(),
        position: 0.0,
        step: f64::from(OUTPUT_RATE) / f64::from(config.sample_rate.max(1)),
    };
    let stream = match format {
        SampleFormat::F32 => build_stream::<f32>(&device, config, source),
        SampleFormat::I16 => build_stream::<i16>(&device, config, source),
        SampleFormat::I32 => build_stream::<i32>(&device, config, source),
        SampleFormat::U16 => build_stream::<u16>(&device, config, source),
        other => {
            return Err(io::Error::other(format!(
                "unsupported output sample format {other:?}"
            )))
        }
    }
    .map_err(io::Error::other)?;
    stream.play().map_err(io::Error::other)?;
    Ok(stream)
}

/// A live output stream fed by the shared mixer.
pub struct Device {
    pub program: &'static str,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Device {
    pub fn open(mixer: Arc<Mutex<Mixer>>) -> io::Result<Self> {
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let (ready_tx, ready_rx) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("audio-out".into())
            .spawn(move || match open_stream(mixer) {
                Ok(stream) => {
                    let _ = ready_tx.send(Ok(()));
                    while !thread_stop.load(Ordering::Relaxed) {
                        std::thread::park_timeout(Duration::from_millis(50));
                    }
                    drop(stream);
                }
                Err(e) => {
                    let _ = ready_tx.send(Err(e));
                }
            })?;
        // Fail now, not on the thread, when the device refuses the stream.
        match ready_rx.recv() {
            Ok(Ok(())) => Ok(Self {
                program: "WASAPI",
                stop,
                thread: Some(thread),
            }),
            Ok(Err(e)) => {
                let _ = thread.join();
                Err(e)
            }
            Err(_) => {
                let _ = thread.join();
                Err(io::Error::other("audio thread panicked"))
            }
        }
    }

    #[allow(dead_code)] // Mirrors the Linux backend's API.
    pub fn close(mut self) -> io::Result<()> {
        self.shutdown();
        Ok(())
    }

    fn shutdown(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            t.thread().unpark();
            let _ = t.join();
        }
    }
}

impl Drop for Device {
    fn drop(&mut self) {
        self.shutdown();
    }
}
