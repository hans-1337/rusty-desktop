// SPDX-License-Identifier: GPL-3.0-only

//! Small things that the taskbar and the Settings app both need to talk to the
//! window manager.

use std::{io, os::fd::OwnedFd};

use rustix::fs::inotify;
use smithay_client_toolkit::{
    reexports::{
        calloop::{Interest, LoopHandle, Mode, PostAction, generic::Generic},
        client::protocol::{wl_shm, wl_surface::WlSurface},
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
    ui::{Button, Key},
};

/// Puts a picture on the screen.
pub fn show(pool: &mut SlotPool, surface: &WlSurface, picture: &Pixmap, scale: f32) {
    let (width, height) = (picture.width() as i32, picture.height() as i32);
    let format = wl_shm::Format::Argb8888;
    let (buffer, canvas) = match pool.create_buffer(width, height, width * 4, format) {
        Ok(buffer) => buffer,
        Err(err) => return eprintln!("Couldn't draw: {err}"),
    };
    // Wayland wants blue first, tiny-skia has red first.
    for (to, from) in canvas
        .chunks_exact_mut(4)
        .zip(picture.data().chunks_exact(4))
    {
        to.copy_from_slice(&[from[2], from[1], from[0], from[3]]);
    }
    surface.set_buffer_scale(scale as i32);
    surface.damage_buffer(0, 0, width, height);
    if let Err(err) = buffer.attach_to(surface) {
        return eprintln!("Couldn't draw: {err}");
    }
    surface.commit();
}

pub fn button(code: u32) -> Option<Button> {
    match code {
        BTN_LEFT => Some(Button::Left),
        BTN_MIDDLE => Some(Button::Middle),
        BTN_RIGHT => Some(Button::Right),
        _ => None,
    }
}

/// How far to scroll, in pixels.
pub fn scroll(axis: &AxisScroll) -> f32 {
    match axis.value120 {
        0 => axis.absolute as f32,
        steps => steps as f32 / 120.0 * 60.0,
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
    mut changed: impl FnMut(&mut T) + 'static,
) -> io::Result<()> {
    std::fs::create_dir_all(config::folder())?;
    let watcher: OwnedFd =
        inotify::init(inotify::CreateFlags::CLOEXEC | inotify::CreateFlags::NONBLOCK)?;
    // Editors and we ourselves replace the file, so watch its folder.
    let kinds = inotify::WatchFlags::MOVED_TO | inotify::WatchFlags::CLOSE_WRITE;
    inotify::add_watch(&watcher, config::folder(), kinds)?;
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
