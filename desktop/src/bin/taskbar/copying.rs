// SPDX-License-Identifier: GPL-3.0-only

//! Copies a screen or a window: the window manager writes it into memory that is
//! shared with it.

use cosmic_client_toolkit::screencopy::{
    CaptureOptions, CaptureSession, CaptureSource, Formats, Frame, Rect as Damage,
    ScreencopyFrameData, ScreencopySessionData,
};
use smithay_client_toolkit::{
    reexports::client::{
        QueueHandle, WEnum,
        protocol::{wl_output::Transform, wl_shm::Format},
    },
    shm::slot::{Buffer, SlotPool},
};
use tiny_skia::Pixmap;

use crate::Taskbar;

pub struct Copy {
    pub session: CaptureSession,
    pool: SlotPool,
    buffer: Option<(Buffer, Format)>,
}

impl Taskbar {
    /// First, the window manager tells how large it is, see `Copy::begin`.
    pub fn start_copy(
        &self,
        source: &CaptureSource,
        options: CaptureOptions,
    ) -> anyhow::Result<Copy> {
        let data = ScreencopySessionData::default();
        let capturer = self.screencopy.capturer();
        Ok(Copy {
            session: capturer.create_session(source, options, &self.qh, data)?,
            pool: SlotPool::new(4096, &self.shm)?,
            buffer: None,
        })
    }
}

impl Copy {
    /// Only takes one picture, later calls do nothing.
    pub fn begin(&mut self, formats: &Formats, qh: &QueueHandle<Taskbar>) -> Result<(), String> {
        if self.buffer.is_some() {
            return Ok(());
        }
        let known = [
            Format::Xrgb8888,
            Format::Argb8888,
            Format::Xbgr8888,
            Format::Abgr8888,
        ];
        let format = known
            .into_iter()
            .find(|format| formats.shm_formats.contains(format))
            .ok_or("unknown colors")?;
        let size = formats.buffer_size;
        let (width, height) = (size.0 as i32, size.1 as i32);
        let (buffer, _) = (self.pool)
            .create_buffer(width, height, width * 4, format)
            .map_err(|err| err.to_string())?;
        let all = Damage {
            x: 0,
            y: 0,
            width,
            height,
        };
        let data = ScreencopyFrameData::default();
        (self.session).capture(buffer.wl_buffer(), &[all], qh, data);
        self.buffer = Some((buffer, format));
        Ok(())
    }

    /// The window manager has written it.
    pub fn finish(&mut self, info: &Frame) -> Option<Pixmap> {
        let (buffer, format) = self.buffer.as_ref()?;
        let size = (buffer.stride() as u32 / 4, buffer.height() as u32);
        let turned = match info.transform {
            WEnum::Value(turned) => turned,
            WEnum::Unknown(_) => Transform::Normal,
        };
        upright(self.pool.canvas(buffer)?, size, *format, turned)
    }
}

/// Makes a picture of what the window manager wrote into memory. A screen can be
/// mounted on its side, or upside down.
fn upright(
    data: &[u8],
    (width, height): (u32, u32),
    format: Format,
    turned: Transform,
) -> Option<Pixmap> {
    let sideways = matches!(
        turned,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    );
    let (w, h) = if sideways {
        (height, width)
    } else {
        (width, height)
    };
    let mut picture = Pixmap::new(w, h)?;
    let blue_first = matches!(format, Format::Xrgb8888 | Format::Argb8888);
    for (index, to) in picture.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as u32 % w, index as u32 / w);
        // Where this point of the upright picture is in the memory.
        let (x, y) = match turned {
            Transform::_90 => (y, height - 1 - x),
            Transform::_180 => (width - 1 - x, height - 1 - y),
            Transform::_270 => (width - 1 - y, x),
            Transform::Flipped => (width - 1 - x, y),
            Transform::Flipped90 => (y, x),
            Transform::Flipped180 => (x, height - 1 - y),
            Transform::Flipped270 => (width - 1 - y, height - 1 - x),
            _ => (x, y),
        };
        let from = (y as usize * width as usize + x as usize) * 4;
        let color = data.get(from..from + 4)?;
        let (red, blue) = if blue_first { (2, 0) } else { (0, 2) };
        to.copy_from_slice(&[color[red], color[1], color[blue], 255]);
    }
    Some(picture)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two rows of three pixels: 1 2 3, 4 5 6. Red is the number.
    fn sample() -> Pixmap {
        let mut picture = Pixmap::new(3, 2).unwrap();
        for (index, pixel) in picture.data_mut().chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[index as u8 + 1, 0, 9, 255]);
        }
        picture
    }

    #[test]
    fn turned_screens() {
        // What is in the memory of a turned screen, which shows 1 2 3, 4 5 6.
        let cases = [
            (Transform::Normal, (3, 2), [1, 2, 3, 4, 5, 6]),
            (Transform::_90, (2, 3), [3, 6, 2, 5, 1, 4]),
            (Transform::_180, (3, 2), [6, 5, 4, 3, 2, 1]),
            (Transform::_270, (2, 3), [4, 1, 5, 2, 6, 3]),
            (Transform::Flipped, (3, 2), [3, 2, 1, 6, 5, 4]),
            (Transform::Flipped180, (3, 2), [4, 5, 6, 1, 2, 3]),
        ];
        for (turned, size, reds_in_memory) in cases {
            let memory: Vec<u8> = (reds_in_memory.iter())
                .flat_map(|red| [9, 0, *red, 0])
                .collect();
            let picture = upright(&memory, size, Format::Xrgb8888, turned).unwrap();
            assert_eq!(picture, sample(), "{turned:?}");
        }
    }
}
