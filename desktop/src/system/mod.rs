// SPDX-License-Identifier: GPL-3.0-only

//! What the computer is doing: sound, network, battery, background apps.
//!
//! Each part runs in its own thread, which sleeps until something changes and
//! then sends an `Event`. `Status` always has the latest state.

pub mod about;
pub mod audio;
pub mod bluetooth;
pub mod disks;
pub mod hardware;
pub mod hotspot;
pub mod locale;
pub mod network;
pub mod notifications;
pub mod packages;
pub mod phone;
pub mod power;
pub mod printers;
pub mod sleep;
pub mod tasks;
pub mod tray;
pub mod users;
pub mod vpn;

use std::{
    collections::HashMap,
    process::{Command, Stdio},
    sync::mpsc,
    thread,
};

use smithay_client_toolkit::reexports::calloop::channel::{Channel, Sender, channel};
use zbus::{
    blocking::Connection,
    zvariant::{OwnedValue, Value},
};

use crate::sounds::Player;

#[derive(Default)]
pub struct Status {
    pub audio: audio::Audio,
    pub network: network::Network,
    pub bluetooth: bluetooth::Bluetooth,
    /// A Bluetooth device wants to know something.
    pub question: Option<bluetooth::Question>,
    /// All batteries of the computer together.
    pub battery: Option<power::Battery>,
    pub cells: Vec<power::Cell>,
    /// `None` if the computer can't stop charging early.
    pub charge_limit: Option<power::ChargeLimit>,
    pub profiles: power::Profiles,
    pub brightness: Option<f32>,
    /// What to play when something changes, from the settings.
    pub feedback: crate::config::Feedback,
    pub tray: Vec<tray::Item>,
    /// The menu of the background app that was clicked last.
    pub tray_menu: Vec<tray::MenuLine>,
    /// What went wrong with the last thing the user asked for.
    pub error: Option<String>,
    /// Something that takes a while is going on.
    pub busy: Option<String>,
}

pub enum Event {
    Audio(audio::Audio),
    Network(network::Network),
    Bluetooth(bluetooth::Bluetooth),
    Question(Option<bluetooth::Question>),
    Battery(Option<power::Battery>, Vec<power::Cell>),
    ChargeLimit(Option<power::ChargeLimit>),
    Profiles(power::Profiles),
    Brightness(Option<f32>),
    /// A key changed the light of the keyboard. For the taskbar only.
    KeyboardLight(f32),
    /// For the taskbar, it isn't a part of `Status`.
    Notification(notifications::Message),
    /// The same goes for this one.
    Sleep(sleep::News),
    Tray(Vec<tray::Item>),
    TrayMenu(Vec<tray::MenuLine>),
    /// A task from `System::task` ended.
    Done(Result<(), String>),
}

impl Status {
    pub fn apply(&mut self, event: Event) {
        match event {
            Event::Audio(audio) => self.audio = audio,
            Event::Network(network) => self.network = network,
            Event::Bluetooth(bluetooth) => self.bluetooth = bluetooth,
            Event::Question(question) => self.question = question,
            Event::Battery(battery, cells) => {
                self.battery = battery;
                self.cells = cells;
            }
            Event::ChargeLimit(limit) => self.charge_limit = limit,
            Event::Profiles(profiles) => self.profiles = profiles,
            Event::Brightness(brightness) => self.brightness = brightness,
            Event::Notification(_) | Event::Sleep(_) | Event::KeyboardLight(_) => {}
            Event::Tray(tray) => self.tray = tray,
            Event::TrayMenu(menu) => self.tray_menu = menu,
            Event::Done(result) => {
                self.busy = None;
                self.error = result.err();
            }
        }
    }
}

type Job = Box<dyn FnOnce() + Send>;

/// Changes things on the computer, without making the window wait for it.
#[derive(Clone)]
pub struct System {
    events: Sender<Event>,
    jobs: mpsc::Sender<(&'static str, Job)>,
    pub sounds: Player,
}

impl System {
    /// Starts watching. Only the taskbar wants the background apps and the
    /// notifications.
    pub fn start(for_taskbar: bool) -> (Self, Channel<Event>) {
        let (events, receiver) = channel();
        let (jobs, waiting) = mpsc::channel::<(&'static str, Job)>();
        thread::spawn(move || {
            while let Ok(first) = waiting.recv() {
                // While a slider moves, only its latest position matters.
                let mut latest = vec![first];
                for (name, job) in waiting.try_iter() {
                    latest.retain(|(other, _)| *other != name);
                    latest.push((name, job));
                }
                for (_, job) in latest {
                    job();
                }
            }
        });
        let system = System {
            events,
            jobs,
            sounds: Player::start(),
        };
        audio::watch(system.clone());
        bluetooth::watch(system.clone());
        network::watch(system.clone());
        power::watch(system.clone());
        if for_taskbar {
            tray::watch(system.clone());
            notifications::watch(system.clone());
            sleep::watch(system.clone());
            power::watch_keyboard_light(system.clone());
        }
        (system, receiver)
    }

    pub fn send(&self, event: Event) {
        let _ = self.events.send(event);
    }

    /// Runs something quick. A newer job with the same name replaces an older
    /// one that didn't run yet.
    pub fn job(&self, name: &'static str, job: impl FnOnce() + Send + 'static) {
        let _ = self.jobs.send((name, Box::new(job)));
    }

    /// Runs something that may take long or fail. Ends with `Event::Done`.
    pub fn task(&self, task: impl FnOnce() -> Result<(), String> + Send + 'static) {
        let system = self.clone();
        thread::spawn(move || system.send(Event::Done(task())));
    }
}

/// What a command prints, or `None` if it fails.
pub fn output(program: &str, arguments: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(arguments)
        // The output must not depend on the language.
        .env("LC_ALL", "C.UTF-8")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Runs a command, the error is what it prints.
pub fn run(program: &str, arguments: &[&str]) -> Result<(), String> {
    let output = Command::new(program)
        .args(arguments)
        .stdin(Stdio::null())
        .output()
        .map_err(|err| format!("{program}: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&output.stderr);
    let text = text.trim();
    Err(match text.lines().last() {
        Some(line) => line.trim_start_matches("Error: ").into(),
        None => format!("{program}: {}", output.status),
    })
}

/// All properties of something on D-Bus.
fn properties(
    bus: &Connection,
    name: &str,
    path: &str,
    interface: &str,
) -> Option<HashMap<String, OwnedValue>> {
    let reply = bus
        .call_method(
            Some(name),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "GetAll",
            &interface,
        )
        .ok()?;
    reply.body().deserialize().ok()
}

fn text(properties: &HashMap<String, OwnedValue>, name: &str) -> String {
    match properties.get(name).map(|value| &**value) {
        Some(Value::Str(text)) => text.to_string(),
        Some(Value::ObjectPath(path)) => path.to_string(),
        _ => String::new(),
    }
}
