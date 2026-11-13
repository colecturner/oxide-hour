//! The MP3 decoder on a real game track, when an install is present
//! (IRON_DUNES_INSTALL). With IRON_DUNES_MP3_REFERENCE naming ffmpeg's
//! decode of the same track (`ffmpeg -i C_Chix01.mp3 -f s16le -acodec
//! pcm_s16le ref.raw`), the decode must match it to within 1 LSB RMS.

use iron_dunes_formats::mp3::decode_mp3;
use iron_dunes_formats::vfs::FileSystem;
use std::path::PathBuf;

const TRACK: &[u8] = b"Data\\Audio\\Tracks\\C_Chix01.mp3";

#[test]
fn decodes_a_game_track() {
    let Some(game) = std::env::var_os("IRON_DUNES_INSTALL").map(PathBuf::from) else {
        eprintln!("IRON_DUNES_INSTALL unset; skipped");
        return;
    };
    let base = std::env::var_os("IRON_DUNES_BASE_INSTALL").map(PathBuf::from);
    let mut fs = FileSystem::open(&game, base.as_deref()).unwrap();
    let mut bytes = Vec::new();
    if !matches!(fs.copy(TRACK, &mut bytes), Ok(Some(_))) {
        eprintln!("no {}; skipped", String::from_utf8_lossy(TRACK));
        return;
    }
    let pcm = decode_mp3(&bytes).unwrap();
    assert_eq!((pcm.sample_rate, pcm.channels), (44100, 2));
    let seconds = pcm.frames() as f64 / 44100.0;
    // ffprobe: 1:44.16.
    assert!((seconds - 104.16).abs() < 0.1, "{seconds}");
    let rms = (pcm
        .samples
        .iter()
        .map(|&s| f64::from(s).powi(2))
        .sum::<f64>()
        / pcm.samples.len() as f64)
        .sqrt();
    let peak = pcm
        .samples
        .iter()
        .map(|&s| i32::from(s).abs())
        .max()
        .unwrap();
    eprintln!("decoded {seconds:.2} s, RMS {rms:.1}, peak {peak}");
    assert!(rms > 300.0, "{rms}");

    let Some(reference) = std::env::var_os("IRON_DUNES_MP3_REFERENCE") else {
        return;
    };
    let raw = std::fs::read(reference).unwrap();
    let reference: Vec<i16> = raw
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&b| i16::from_le_bytes(b))
        .collect();
    // ffmpeg drops the decoder delay (529 samples) and the LAME/Xing frame;
    // find the alignment that matches best.
    let probe = 44100 * 2 * 10;
    let best = (0..4000usize)
        .map(|shift| shift * 2)
        .map(|offset| {
            let err: f64 = (0..20000)
                .map(|i| {
                    let a = f64::from(pcm.samples[probe + offset + i]);
                    let b = f64::from(reference[probe + i]);
                    (a - b).powi(2)
                })
                .sum();
            (offset, err)
        })
        .min_by(|a, b| a.1.total_cmp(&b.1))
        .unwrap();
    let offset = best.0;
    let n = reference.len().min(pcm.samples.len() - offset) - 2;
    let (mut err, mut power) = (0.0, 0.0);
    for (&a, &b) in pcm.samples[offset..].iter().zip(&reference).take(n) {
        let (a, b) = (f64::from(a), f64::from(b));
        err += (a - b).powi(2);
        power += b * b;
    }
    let rms_err = (err / n as f64).sqrt();
    let snr = 10.0 * (power / err.max(1e-9)).log10();
    let ref_peak = reference.iter().map(|&s| i32::from(s).abs()).max().unwrap();
    let ref_rms = (power / n as f64).sqrt();
    eprintln!(
        "against ffmpeg: offset {} frames, RMS error {rms_err:.3} LSB, SNR {snr:.1} dB; \
         reference RMS {ref_rms:.1} peak {ref_peak}",
        offset / 2
    );
    assert!(rms_err < 1.0, "{rms_err}");
}
