// SPDX-License-Identifier: GPL-3.0-only

//! Commands for keyboard shortcuts: `taskbar start` opens the Start menu of the
//! taskbar that is running already.

use std::{env, fs, os::unix::net::UnixDatagram, path::PathBuf};

use anyhow::{Context, Result, bail};
use desktop::{
    config::Config,
    modules::{self, Module},
    system::audio::{self, Which},
};
use smithay_client_toolkit::reexports::calloop::{
    Interest, LoopHandle, Mode, PostAction, generic::Generic,
};

use crate::{Taskbar, change_brightness};

/// Every desktop has its own, so that a test window doesn't disturb.
fn socket() -> PathBuf {
    let folder = env::var_os("XDG_RUNTIME_DIR").unwrap_or_else(|| "/tmp".into());
    let display = env::var("WAYLAND_DISPLAY").unwrap_or_default();
    PathBuf::from(folder).join(format!("taskbar-{}", display.replace('/', "-")))
}

pub fn run(command: &str) -> Result<()> {
    match command {
        "volume-up" => audio::change_volume(5),
        "volume-down" => audio::change_volume(-5),
        "mute" => audio::toggle_mute(Which::Speaker),
        "mute-mic" => audio::toggle_mute(Which::Microphone),
        "brightness-up" | "brightness-down" => {
            change_brightness(if command == "brightness-up" {
                0.05
            } else {
                -0.05
            });
            let _ = send("brightness");
        }
        "start" | "next-layout" | "notifications" | "do-not-disturb" => {
            send(command).context("The taskbar isn't running")?
        }
        "terminal" => return Err(modules::become_program(Module::Terminal)),
        "files" => return Err(modules::become_program(Module::Files)),
        // The taskbar looks after the lock screen. Without one, or without a
        // taskbar, the other way tells what is missing.
        "lock" => {
            let modules = Config::load().modules;
            if Module::Lock.command(&modules).is_none() || send(command).is_err() {
                return Err(modules::become_program(Module::Lock));
            }
        }
        "screenshot" => return Err(modules::become_program(Module::Screenshot)),
        _ => bail!(
            "Usage: taskbar [start | notifications | do-not-disturb | next-layout | volume-up | \
             volume-down | mute | mute-mic | brightness-up | brightness-down | terminal | files | \
             lock | screenshot]"
        ),
    }
    Ok(())
}

fn send(command: &str) -> std::io::Result<()> {
    UnixDatagram::unbound()?.send_to(command.as_bytes(), socket())?;
    Ok(())
}

pub fn listen(events: &LoopHandle<'static, Taskbar>) -> Result<()> {
    // Left behind by one that was killed.
    let _ = fs::remove_file(socket());
    let listener = UnixDatagram::bind(socket())?;
    listener.set_nonblocking(true)?;
    let source = Generic::new(listener, Interest::READ, Mode::Level);
    events
        .insert_source(source, |_, listener, taskbar| {
            let mut buffer = [0; 64];
            while let Ok(length) = listener.recv(&mut buffer) {
                taskbar.command(&String::from_utf8_lossy(&buffer[..length]));
            }
            Ok(PostAction::Continue)
        })
        .map_err(|err| err.error)?;
    Ok(())
}

pub fn stop_listening() {
    let _ = fs::remove_file(socket());
}
