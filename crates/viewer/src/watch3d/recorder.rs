//! [`Recorder`]: `--record`'s frames piped to ffmpeg as raw RGB (also
//! `play --record`).

use super::*;

/// `--record`: frames piped to ffmpeg as raw RGB (also `play --record`).
pub(crate) struct Recorder {
    pub(super) path: PathBuf,
    pub(super) child: Option<std::process::Child>,
    pub(super) size: (usize, usize),
    /// The last frame written.
    pub(crate) last: Option<u32>,
}

impl Recorder {
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            child: None,
            size: (0, 0),
            last: None,
        }
    }

    pub(crate) fn write(&mut self, width: usize, height: usize, rgb: &[u8]) -> io::Result<()> {
        use std::io::Write;
        if self.child.is_none() {
            self.size = (width, height);
            if let Some(parent) = self.path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let child = std::process::Command::new("ffmpeg")
                .args([
                    "-y",
                    "-loglevel",
                    "error",
                    "-f",
                    "rawvideo",
                    "-pix_fmt",
                    "rgb24",
                ])
                .args(["-s", &format!("{width}x{height}"), "-r", "30", "-i", "-"])
                .args(["-c:v", "libx264", "-preset", "medium", "-crf", "20"])
                .args([
                    "-pix_fmt",
                    "yuv420p",
                    "-vf",
                    "pad=ceil(iw/2)*2:ceil(ih/2)*2",
                ])
                .arg(&self.path)
                .stdin(std::process::Stdio::piped())
                .spawn()
                .map_err(|e| io::Error::other(format!("starting ffmpeg: {e}")))?;
            self.child = Some(child);
        }
        if (width, height) != self.size {
            return Err(io::Error::other("the window changed size while recording"));
        }
        let stdin = self
            .child
            .as_mut()
            .and_then(|c| c.stdin.as_mut())
            .ok_or_else(|| io::Error::other("ffmpeg's input closed"))?;
        stdin.write_all(rgb)
    }

    /// Closes ffmpeg's input and waits for it to write the file.
    pub(crate) fn finish(&mut self) -> io::Result<()> {
        let Some(mut child) = self.child.take() else {
            return Ok(());
        };
        drop(child.stdin.take());
        let status = child.wait()?;
        if !status.success() {
            return Err(io::Error::other(format!("ffmpeg failed: {status}")));
        }
        eprintln!(
            "recorded up to frame {} to {}",
            self.last.unwrap_or(0),
            self.path.display()
        );
        Ok(())
    }
}
