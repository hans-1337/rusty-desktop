// SPDX-License-Identifier: GPL-3.0-only

//! Videos as a wallpaper.

use std::{
    io::Read,
    process::{Child, ChildStdout, Command, Stdio},
};

use super::Options;
use crate::config::Fit;

/// A video that `ffmpeg` turns into pictures. It waits while nobody reads them.
pub struct Video {
    child: Child,
    output: ChildStdout,
}

/// A larger video would only cost more power.
const MOST_PIXELS: u32 = 1920 * 1200;

pub fn size(width: u32, height: u32, blur: f32) -> (u32, u32) {
    let part = (MOST_PIXELS as f32 / (width * height) as f32)
        .sqrt()
        .min(1.0)
        // A small picture that is made larger looks blurred, and costs less.
        / (blur / 2.0).clamp(1.0, 24.0);
    // Videos want even numbers.
    let size = |length: u32| (((length as f32 * part) as u32) / 2 * 2).max(2);
    (size(width), size(height))
}

impl Video {
    pub fn open(options: &Options, width: u32, height: u32) -> std::io::Result<Self> {
        let size = format!("{width}:{height}");
        let fit = match options.fit {
            Fit::Fill => {
                format!("scale={size}:force_original_aspect_ratio=increase,crop={size}")
            }
            Fit::Stretch => format!("scale={size}"),
            Fit::Fit | Fit::Center => format!(
                "scale={size}:force_original_aspect_ratio=decrease,pad={size}:(ow-iw)/2:(oh-ih)/2"
            ),
        };
        // Lays black or white over it.
        let dim = options.dim.clamp(0.0, 1.0);
        let tone = if options.dark { 0.0 } else { 255.0 * dim };
        let value = format!("val*{:.3}+{tone:.1}", 1.0 - dim);
        let dim = match dim > 0.0 {
            true => format!(",format=gbrp,lutrgb=r={value}:g={value}:b={value}"),
            false => String::new(),
        };
        // `setpriv` ends it together with this program, no matter how that ends.
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "KILL", "ffmpeg", "-nostdin"])
            .args(["-loglevel", "fatal", "-hwaccel", "auto"])
            .args(["-stream_loop", "-1", "-i"])
            .arg(&options.wallpaper)
            .args(["-an", "-sn", "-vf"])
            .arg(format!("fps={},{fit}{dim}", options.fps.clamp(5, 60)))
            .args(["-pix_fmt", "bgr0", "-f", "rawvideo", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().expect("it is piped");
        // Fewer and larger pieces.
        let _ = rustix::pipe::fcntl_setpipe_size(&output, 1 << 20);
        Ok(Video { child, output })
    }

    pub fn read(&mut self, pixels: &mut [u8]) -> std::io::Result<()> {
        self.output.read_exact(pixels)
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn videos_are_not_larger_than_needed() {
        assert_eq!(size(1920, 1080, 0.0), (1920, 1080));
        for blur in [0.0, 30.0, 1000.0] {
            let (width, height) = size(3840, 2160, blur);
            assert!(width * height <= MOST_PIXELS && width % 2 == 0 && height % 2 == 0);
        }
    }
}
