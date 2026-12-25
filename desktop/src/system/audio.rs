// SPDX-License-Identifier: GPL-3.0-only

//! Speakers and microphones, with `pactl` (works with PipeWire and PulseAudio).

use std::{
    io::{BufRead, BufReader},
    process::{Command, Stdio},
    sync::mpsc,
    thread,
    time::Duration,
};

use serde_json::Value;

use super::{Event, System, output, run};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Audio {
    pub speaker: Side,
    pub microphone: Side,
}

/// All speakers or all microphones.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Side {
    pub devices: Vec<Device>,
    /// The one in use.
    pub chosen: usize,
    /// From 0.0 to 1.0.
    pub volume: f32,
    pub muted: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    id: String,
    pub name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Which {
    Speaker,
    Microphone,
}

impl Which {
    fn default_device(self) -> &'static str {
        match self {
            Which::Speaker => "@DEFAULT_SINK@",
            Which::Microphone => "@DEFAULT_SOURCE@",
        }
    }
    fn kind(self) -> &'static str {
        match self {
            Which::Speaker => "sink",
            Which::Microphone => "source",
        }
    }
}

impl Audio {
    pub fn side(&mut self, which: Which) -> &mut Side {
        match which {
            Which::Speaker => &mut self.speaker,
            Which::Microphone => &mut self.microphone,
        }
    }
}

impl System {
    pub fn set_volume(&self, which: Which, volume: f32) {
        let name = match which {
            Which::Speaker => "speaker",
            Which::Microphone => "microphone",
        };
        self.job(name, move || {
            let percent = format!("{}%", (volume * 100.0).round());
            let command = format!("set-{}-volume", which.kind());
            let _ = run("pactl", &[&command, which.default_device(), &percent]);
        });
    }

    pub fn set_muted(&self, which: Which, muted: bool) {
        self.job("mute", move || {
            let command = format!("set-{}-mute", which.kind());
            let muted = if muted { "1" } else { "0" };
            let _ = run("pactl", &[&command, which.default_device(), muted]);
        });
    }

    pub fn use_device(&self, which: Which, device: &Device) {
        let id = device.id.clone();
        self.job("device", move || {
            let command = format!("set-default-{}", which.kind());
            let _ = run("pactl", &[&command, &id]);
        });
    }
}

/// For the volume keys.
pub fn change_volume(percent: i32) {
    let mut volume = read_side(Which::Speaker).volume + percent as f32 / 100.0;
    volume = volume.clamp(0.0, 1.0);
    let text = format!("{}%", (volume * 100.0).round());
    let _ = run("pactl", &["set-sink-volume", "@DEFAULT_SINK@", &text]);
}

pub fn toggle_mute(which: Which) {
    let command = format!("set-{}-mute", which.kind());
    let _ = run("pactl", &[&command, which.default_device(), "toggle"]);
}

pub(super) fn watch(system: System) {
    let (changes, waiting) = mpsc::channel();
    thread::spawn(move || {
        loop {
            // The first thing after a start is to read the current state.
            if changes.send(()).is_err() {
                return;
            }
            // `setpriv` ends pactl when we end, no matter how. Otherwise each start
            // would leave one behind, until the sound server takes no more programs.
            let subscribed = Command::new("setpriv")
                .args(["--pdeathsig", "TERM", "pactl", "subscribe"])
                .env("LC_ALL", "C.UTF-8")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn();
            if let Ok(mut child) = subscribed {
                let lines = BufReader::new(child.stdout.take().expect("it is piped")).lines();
                for line in lines.map_while(Result::ok) {
                    // Other lines are about programs that ask for the volume, like us.
                    let ours = [" sink #", " source #", " server", " card #"];
                    if ours.iter().any(|part| line.contains(part)) && changes.send(()).is_err() {
                        let _ = child.kill();
                        return;
                    }
                }
                let _ = child.wait();
            }
            // The sound system isn't running (yet).
            thread::sleep(Duration::from_secs(5));
        }
    });
    thread::spawn(move || {
        while waiting.recv().is_ok() {
            // Wait until a slider stopped moving.
            while waiting.recv_timeout(Duration::from_millis(120)).is_ok() {}
            system.send(Event::Audio(Audio {
                speaker: read_side(Which::Speaker),
                microphone: read_side(Which::Microphone),
            }));
        }
    });
}

fn read_side(which: Which) -> Side {
    let list = output(
        "pactl",
        &["--format=json", "list", &format!("{}s", which.kind())],
    );
    let default = output("pactl", &[&format!("get-default-{}", which.kind())]);
    parse(
        &list.unwrap_or_default(),
        default.unwrap_or_default().trim(),
    )
}

fn parse(list: &str, default: &str) -> Side {
    let list: Vec<Value> = serde_json::from_str(list).unwrap_or_default();
    let mut side = Side::default();
    for device in &list {
        let id = device["name"].as_str().unwrap_or_default();
        // A "monitor" records what a speaker plays, it isn't a microphone.
        if id.ends_with(".monitor") {
            continue;
        }
        if id == default || side.devices.is_empty() {
            side.chosen = side.devices.len();
            side.muted = device["mute"].as_bool().unwrap_or(false);
            side.volume = (device["volume"].as_object())
                .into_iter()
                .flat_map(|channels| channels.values())
                .filter_map(|channel| channel["value"].as_f64())
                .fold(0.0, f64::max) as f32
                / 65536.0;
        }
        side.devices.push(Device {
            id: id.into(),
            name: device["description"].as_str().unwrap_or(id).into(),
        });
    }
    side
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_default_device_is_chosen() {
        let list = r#"[
            {"name": "a.monitor", "description": "Monitor", "mute": true, "volume": {}},
            {"name": "a", "description": "First", "mute": true, "volume": {"l": {"value": 65536}}},
            {"name": "b", "description": "Second", "mute": false,
             "volume": {"l": {"value": 16384}, "r": {"value": 32768}}}]"#;
        let side = parse(list, "b");
        assert_eq!(side.devices.len(), 2);
        assert_eq!((side.chosen, side.volume, side.muted), (1, 0.5, false));
        assert_eq!(parse(list, "gone").chosen, 0);
        assert_eq!(parse("", ""), Side::default());
    }
}
