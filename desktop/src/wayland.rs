// SPDX-License-Identifier: GPL-3.0-only

//! Small things that the taskbar and the Settings app both need to talk to the
//! window manager.

use std::{io, os::fd::OwnedFd, path::Path};

use rustix::fs::inotify;
use smithay_client_toolkit::{
    reexports::{
        calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic},
        client::{
            Dispatch, QueueHandle,
            protocol::{wl_callback::WlCallback, wl_shm, wl_surface::WlSurface},
        },
    },
    seat::{
        keyboard::{KeyEvent, Keysym},
        pointer::{AxisScroll, BTN_LEFT, BTN_MIDDLE, BTN_RIGHT},
    },
    shm::slot::SlotPool,
};
use tiny_skia::Pixmap;

use crate::{
    config,
    ui::{Button, Key, WHEEL_STEP},
};

/// Puts a picture on the screen. `CompositorHandler::frame` is called when it is
/// time for the next one: drawing more often would only make everything slow.
/// Returns false if nothing was shown, so that this won't happen.
pub fn show<T>(
    pool: &mut SlotPool,
    qh: &QueueHandle<T>,
    surface: &WlSurface,
    picture: &Pixmap,
    scale: f32,
) -> bool
where
    T: Dispatch<WlCallback, WlSurface> + 'static,
{
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let format = wl_shm::Format::Argb8888;
    let (buffer, canvas) = match pool.create_buffer(width, height, width * 4, format) {
        Ok(buffer) => buffer,
        Err(err) => {
            eprintln!("Couldn't draw: {err}");
            return false;
        }
    };
    // Wayland wants blue first, tiny-skia has red first.
    for (to, from) in canvas
        .chunks_exact_mut(4)
        .zip(picture.data().chunks_exact(4))
    {
        // As one number, which is much faster than one color after the other.
        let color = u32::from_le_bytes([from[0], from[1], from[2], from[3]]);
        let (red, blue) = (color & 0xff, color >> 16 & 0xff);
        let color = color & 0xff00_ff00 | red << 16 | blue;
        to.copy_from_slice(&color.to_le_bytes());
    }
    surface.set_buffer_scale(scale as i32);
    surface.damage_buffer(0, 0, width, height);
    if let Err(err) = buffer.attach_to(surface) {
        eprintln!("Couldn't draw: {err}");
        return false;
    }
    surface.frame(qh, surface.clone());
    surface.commit();
    true
}

pub fn button(code: u32) -> Option<Button> {
    match code {
        BTN_LEFT => Some(Button::Left),
        BTN_MIDDLE => Some(Button::Middle),
        BTN_RIGHT => Some(Button::Right),
        _ => None,
    }
}

/// How far to scroll, in pixels, and whether it was a mouse wheel.
pub fn scroll(axis: &AxisScroll) -> (f32, bool) {
    match axis.value120 {
        0 => (axis.absolute as f32, false),
        steps => (steps as f32 / 120.0 * WHEEL_STEP, true),
    }
}

/// A key that moves the cursor and such, or the text that was typed.
pub fn key(event: &KeyEvent, control: bool) -> (Option<Key>, String) {
    let key = match event.keysym {
        Keysym::Return | Keysym::KP_Enter => Key::Enter,
        Keysym::Escape => Key::Escape,
        Keysym::BackSpace => Key::Backspace,
        Keysym::Delete => Key::Delete,
        Keysym::Left => Key::Left,
        Keysym::Right => Key::Right,
        Keysym::Up => Key::Up,
        Keysym::Down => Key::Down,
        Keysym::Home => Key::Home,
        Keysym::End => Key::End,
        Keysym::Tab => Key::Tab,
        _ => {
            let text = event.utf8.clone().filter(|_| !control);
            return (None, text.unwrap_or_default());
        }
    };
    (Some(key), String::new())
}

/// Calls `changed` whenever the settings file changes.
pub fn watch_config<T: 'static>(
    events: &LoopHandle<'static, T>,
    changed: impl FnMut(&mut T) + 'static,
) -> io::Result<()> {
    std::fs::create_dir_all(config::folder())?;
    // Editors and we ourselves replace the file, so watch its folder.
    let kinds = inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::CLOSE_WRITE;
    watch(events, &config::folder(), kinds, changed)
}

/// Calls `changed` whenever a file or folder in it appears, goes away or gets
/// another name.
pub fn watch_folder<T: 'static>(
    events: &LoopHandle<'static, T>,
    folder: &Path,
    changed: impl FnMut(&mut T) + 'static,
) -> io::Result<()> {
    let kinds = inotify::WatchFlags::CREATE
        | inotify::WatchFlags::DELETE
        | inotify::WatchFlags::MOVE
        | inotify::WatchFlags::ATTRIB
        | inotify::WatchFlags::CLOSE_WRITE;
    watch(events, folder, kinds, changed)
}

fn watch<T: 'static>(
    events: &LoopHandle<'static, T>,
    folder: &Path,
    kinds: inotify::WatchFlags,
    mut changed: impl FnMut(&mut T) + 'static,
) -> io::Result<()> {
    let watcher: OwnedFd =
        inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    inotify::add_watch(&watcher, folder, kinds)?;
    let source = Generic::new(watcher, Interest::READ, Mode::Level);
    events
        .insert_source(source, move |_, watcher, data| {
            let mut buffer = [0; 4096];
            let watcher: &OwnedFd = watcher;
            while rustix::io::read(watcher, &mut buffer).is_ok_and(|count| count > 0) {}
            changed(data);
            Ok(PostAction::Continue)
        })
        .map(|_| ())
        .map_err(|err| io::Error::other(err.to_string()))
}
