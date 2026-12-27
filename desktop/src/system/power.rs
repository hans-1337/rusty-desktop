// SPDX-License-Identifier: GPL-3.0-only

//! Battery, performance and screen brightness.

use std::{
    collections::HashMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    sync::LazyLock,
    thread,
};

use rustix::event::{PollFd, PollFlags};
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use super::{Event, System, properties, text};

#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    /// From 0.0 to 1.0.
    pub level: f32,
    pub charging: bool,
    /// Plugged in but not charging, for example because of the charge limit.
    pub waiting: bool,
    pub full: bool,
    /// Seconds until it is empty, or full while charging. Zero if unknown.
    pub seconds: i64,
    pub watts: f64,
}

impl Battery {
    /// Whether the computer gets its power from a cable.
    pub fn is_plugged_in(&self) -> bool {
        self.charging || self.waiting || self.full
    }
}

/// One of the batteries. Some laptops have two.
#[derive(Clone, Debug, PartialEq)]
pub struct Cell {
    /// From 0.0 to 1.0.
    pub level: f32,
    pub charging: bool,
    pub discharging: bool,
    /// How much still fits in, compared to when it was new: 1.0 is like new.
    pub health: Option<f32>,
    /// How often it was fully charged, all charging added up.
    pub cycles: Option<u32>,
    /// Watt hours that fit in now, and when it was new.
    pub capacity: Option<(f32, f32)>,
    /// Watts going in or out.
    pub watts: f32,
    /// Its maker and type.
    pub model: String,
    /// It is as full as the charge limit allows.
    pub at_limit: bool,
}

/// Batteries that are always full wear out sooner. This one stops earlier.
#[derive(Clone, Debug, PartialEq)]
pub struct ChargeLimit {
    pub on: bool,
    /// In percent: charging starts below the first, and stops at the second.
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Profiles {
    /// Of "power-saver", "balanced" and "performance", those that exist.
    pub all: Vec<String>,
    pub active: String,
}

const UPOWER: &str = "org.freedesktop.UPower";
const BATTERY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const DEVICE: &str = "org.freedesktop.UPower.Device";
/// Each battery of a laptop has a path like this.
const ONE_BATTERY: &str = "/org/freedesktop/UPower/devices/battery_";
const SUPPLIES: &str = "/sys/class/power_supply";
const PROFILES: &str = "org.freedesktop.UPower.PowerProfiles";
const PROFILES_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

impl System {
    pub fn set_profile(&self, profile: &str) {
        let profile = profile.to_string();
        let system = self.clone();
        self.job("profile", move || {
            let Ok(bus) = Connection::system() else {
                return;
            };
            let result = bus.call_method(
                Some(PROFILES),
                PROFILES_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "Set",
                &(PROFILES, "ActiveProfile", Value::from(profile)),
            );
            if let Err(err) = result {
                system.send(Event::Done(Err(err.to_string())));
            }
            system.send(Event::Profiles(read_profiles(&bus)));
        });
    }

    /// UPower does the work. It asks for no password, and it remembers the limit
    /// after a restart.
    pub fn set_charge_limit(&self, on: bool) {
        let system = self.clone();
        self.task(move || {
            let result = Connection::system().and_then(|bus| {
                for (battery, _) in limited_batteries(&bus) {
                    let method = "EnableChargeThreshold";
                    bus.call_method(Some(UPOWER), battery.as_str(), Some(DEVICE), method, &on)?;
                }
                Ok(())
            });
            if let Ok(bus) = Connection::system() {
                system.send(Event::ChargeLimit(read_limit(&bus)));
                system.send(Event::Battery(read_battery(&bus), own_cells()));
            }
            result.map_err(|err| match err {
                zbus::Error::MethodError(name, text, _) => text.unwrap_or(name.to_string()),
                other => other.to_string(),
            })
        });
    }

    pub fn set_brightness(&self, value: f32) {
        self.job("brightness", move || set_brightness(value));
    }

    pub fn read_brightness(&self) {
        let system = self.clone();
        self.job("read brightness", move || {
            system.send(Event::Brightness(brightness()));
        });
    }
}

pub(super) fn watch(system: System) {
    system.read_brightness();
    thread::spawn(move || {
        let Ok(bus) = Connection::system() else {
            return;
        };
        let send = || {
            system.send(Event::Battery(read_battery(&bus), own_cells()));
            system.send(Event::ChargeLimit(read_limit(&bus)));
            system.send(Event::Profiles(read_profiles(&bus)));
        };
        send();
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .and_then(|rule| rule.path_namespace("/org/freedesktop/UPower"));
        // Its own connection, so that waiting messages can't block our questions.
        let (Ok(rule), Ok(signals)) = (rule, Connection::system()) else {
            return;
        };
        let Ok(changes) = MessageIterator::for_match_rule(rule.build(), &signals, None) else {
            return;
        };
        for change in changes.flatten() {
            let header = change.header();
            let path = header.path().map_or("", |path| path.as_str());
            // Each battery of a laptop reports its level as well, but the one
            // report of all together is enough.
            let relevant = match path {
                BATTERY | PROFILES_PATH => true,
                _ if path.starts_with(ONE_BATTERY) => {
                    let body = change.body();
                    let changes: Result<Changes, _> = body.deserialize();
                    changes.is_ok_and(|(_, new, _)| new.contains_key("ChargeThresholdEnabled"))
                }
                _ => false,
            };
            if relevant {
                send();
            }
        }
    });
}

/// The interface, the new values, and the names of others that changed.
type Changes<'a> = (&'a str, HashMap<&'a str, Value<'a>>, Vec<&'a str>);

/// The batteries that can stop early: their path and properties.
fn limited_batteries(bus: &Connection) -> Vec<(String, HashMap<String, OwnedValue>)> {
    let devices = bus
        .call_method(
            Some(UPOWER),
            "/org/freedesktop/UPower",
            Some(UPOWER),
            "EnumerateDevices",
            &(),
        )
        .and_then(|reply| reply.body().deserialize::<Vec<OwnedObjectPath>>());
    let paths = devices.unwrap_or_default().into_iter();
    paths
        .map(|path| path.to_string())
        .filter(|path| path.starts_with(ONE_BATTERY))
        .filter_map(|path| Some((path.clone(), properties(bus, UPOWER, &path, DEVICE)?)))
        .filter(|(_, all)| yes(all, "ChargeThresholdSupported"))
        .collect()
}

/// `None` if the computer has no such limit.
fn read_limit(bus: &Connection) -> Option<ChargeLimit> {
    if !is_laptop() {
        return None;
    }
    let batteries = limited_batteries(bus);
    let (_, first) = batteries.first()?;
    Some(ChargeLimit {
        on: (batteries.iter()).all(|(_, battery)| yes(battery, "ChargeThresholdEnabled")),
        start: number(first, "ChargeStartThreshold") as u32,
        end: number(first, "ChargeEndThreshold") as u32,
    })
    // Without numbers, there is nothing useful to tell.
    .filter(|limit| (1..100).contains(&limit.end))
}

fn yes(properties: &HashMap<String, OwnedValue>, name: &str) -> bool {
    matches!(
        properties.get(name).map(|value| &**value),
        Some(Value::Bool(true))
    )
}

fn number(properties: &HashMap<String, OwnedValue>, name: &str) -> f64 {
    match properties.get(name).map(|value| &**value) {
        Some(Value::F64(number)) => *number,
        Some(Value::I64(number)) => *number as f64,
        Some(Value::U32(number)) => *number as f64,
        _ => 0.0,
    }
}

fn read_battery(bus: &Connection) -> Option<Battery> {
    if !is_laptop() {
        return None;
    }
    let all = properties(bus, UPOWER, BATTERY, DEVICE)?;
    if !yes(&all, "IsPresent") {
        return None;
    }
    // 1: charging, 2: discharging, 4: full, 5: waits to charge
    let state = number(&all, "State") as u32;
    let charging = state == 1;
    let seconds = match charging {
        true => number(&all, "TimeToFull"),
        false => number(&all, "TimeToEmpty"),
    };
    Some(Battery {
        level: (number(&all, "Percentage") / 100.0) as f32,
        charging,
        waiting: state == 5,
        full: state == 4,
        seconds: seconds as i64,
        watts: number(&all, "EnergyRate"),
    })
}

/// Whether this computer can run on a battery. A desktop shows nothing about
/// batteries, not even with a wireless mouse or an emergency power supply.
pub fn is_laptop() -> bool {
    static LAPTOP: LazyLock<bool> = LazyLock::new(|| {
        // To see what others see: DESKTOP_TEST_COMPUTER=desktop
        if let Ok(kind) = std::env::var("DESKTOP_TEST_COMPUTER") {
            return kind != "desktop";
        }
        let chassis = fs::read_to_string("/sys/class/dmi/id/chassis_type").unwrap_or_default();
        is_portable(&chassis) || has_battery(SUPPLIES)
    });
    *LAPTOP
}

/// The number that the maker of the computer wrote into it. A laptop stays one
/// while its battery is out.
fn is_portable(chassis: &str) -> bool {
    // Portable, laptop, notebook, handheld, sub notebook, tablet, convertible,
    // detachable.
    ["8", "9", "10", "11", "14", "30", "31", "32"].contains(&chassis.trim())
}

fn has_battery(folder: impl AsRef<Path>) -> bool {
    let Ok(mut supplies) = fs::read_dir(folder).map(|supplies| supplies.flatten()) else {
        return false;
    };
    supplies.any(|supply| {
        let read = |name: &str| fs::read_to_string(supply.path().join(name)).unwrap_or_default();
        read("type").trim() == "Battery" && read("scope").trim() != "Device"
    })
}

fn own_cells() -> Vec<Cell> {
    match is_laptop() {
        true => cells(SUPPLIES),
        false => Vec::new(),
    }
}

/// Reads all batteries of the computer, but not those of a mouse or such.
fn cells(folder: impl AsRef<Path>) -> Vec<Cell> {
    let Ok(supplies) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut supplies: Vec<PathBuf> = supplies.flatten().map(|supply| supply.path()).collect();
    supplies.sort();
    supplies.iter().filter_map(|supply| cell(supply)).collect()
}

fn cell(supply: &Path) -> Option<Cell> {
    let read = |name: &str| {
        let text = fs::read_to_string(supply.join(name)).ok()?;
        Some(text.trim().to_string())
    };
    let number = |name: &str| read(name)?.parse::<f32>().ok();
    if read("type")? != "Battery"
        || read("scope").as_deref() == Some("Device")
        || read("present").as_deref() == Some("0")
    {
        return None;
    }
    // Laptops count either energy, in millionths of watt hours, or charge.
    // Multiplied with the voltage, that is the same.
    let volts = (number("voltage_min_design").or(number("voltage_now"))).unwrap_or(0.0) / 1e6;
    let capacity = |name: &str| {
        let energy = number(&format!("energy_{name}")).map(|energy| energy / 1e6);
        let charge = number(&format!("charge_{name}")).map(|charge| charge / 1e6 * volts);
        energy.or(charge).filter(|capacity| *capacity > 0.0)
    };
    let capacity = capacity("full").zip(capacity("full_design"));
    let status = read("status").unwrap_or_default();
    let watts = match number("power_now") {
        Some(power) => power / 1e6,
        None => number("current_now").unwrap_or(0.0) / 1e6 * volts,
    };
    let level = number("capacity")?;
    // It doesn't charge again until it is below the start.
    let end = number("charge_control_end_threshold").filter(|end| *end < 100.0);
    let start = number("charge_control_start_threshold").or(end);
    let model = [read("manufacturer"), read("model_name")];
    Some(Cell {
        level: (level / 100.0).clamp(0.0, 1.0),
        charging: status == "Charging",
        discharging: status == "Discharging",
        // A new battery often holds a bit more than it says.
        health: capacity.map(|(now, new)| (now / new).min(1.0)),
        // Many laptops say zero when they don't know.
        cycles: number("cycle_count")
            .map(|count| count as u32)
            .filter(|count| *count > 0),
        capacity,
        watts: watts.abs(),
        model: model
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" ")
            .trim()
            .into(),
        at_limit: status == "Not charging"
            && end.is_some()
            && start.is_some_and(|start| level >= start),
    })
}

fn read_profiles(bus: &Connection) -> Profiles {
    let Some(all) = properties(bus, PROFILES, PROFILES_PATH, PROFILES) else {
        return Profiles::default();
    };
    let list = all
        .get("Profiles")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| Vec::<HashMap<String, OwnedValue>>::try_from(value).ok())
        .unwrap_or_default();
    Profiles {
        all: list
            .iter()
            .map(|profile| text(profile, "Profile"))
            .collect(),
        active: text(&all, "ActiveProfile"),
    }
}

fn backlight() -> Option<(PathBuf, f32)> {
    let screen = fs::read_dir("/sys/class/backlight")
        .ok()?
        .flatten()
        .next()?;
    let max = fs::read_to_string(screen.path().join("max_brightness")).ok()?;
    Some((screen.path(), max.trim().parse().ok()?))
}

pub fn brightness() -> Option<f32> {
    let (screen, max) = backlight()?;
    let now = fs::read_to_string(screen.join("brightness")).ok()?;
    Some(now.trim().parse::<f32>().ok()? / max)
}

pub fn set_brightness(value: f32) {
    if let Some((screen, max)) = backlight() {
        // Never completely dark.
        let value = (value.clamp(0.02, 1.0) * max).round() as u32;
        set_light("backlight", &screen, value);
    }
}

/// Asks the login manager, which allows it to whoever sits at the computer.
fn set_light(kind: &str, device: &Path, value: u32) {
    // A test must not change the real screen.
    if std::env::var_os("DESKTOP_TEST").is_some() {
        return;
    }
    let name = device.file_name().unwrap_or_default().to_string_lossy();
    let result = Connection::system().and_then(|bus| {
        bus.call_method(
            Some("org.freedesktop.login1"),
            "/org/freedesktop/login1/session/auto",
            Some("org.freedesktop.login1.Session"),
            "SetBrightness",
            &(kind, name.as_ref(), value),
        )
    });
    if let Err(err) = result {
        eprintln!("Couldn't change the brightness: {err}");
    }
}

/// The light of the keyboard: its folder, and the brightest step.
fn keyboard_light() -> Option<(PathBuf, u32)> {
    let lights = fs::read_dir("/sys/class/leds").ok()?.flatten();
    let mut lights = lights.map(|light| light.path());
    let light = lights.find(|path| path.to_string_lossy().ends_with("kbd_backlight"))?;
    let max = fs::read_to_string(light.join("max_brightness")).ok()?;
    Some((light, max.trim().parse().ok().filter(|max| *max > 0)?))
}

fn read_keyboard_light(light: &Path) -> Option<u32> {
    let now = fs::read_to_string(light.join("brightness")).ok()?;
    now.trim().parse().ok()
}

/// One step brighter or darker, for keyboards that leave this to the desktop.
/// Returns how bright it is then, from 0.0 to 1.0.
pub fn change_keyboard_light(brighter: bool) -> Option<f32> {
    let (light, max) = keyboard_light()?;
    let now = read_keyboard_light(&light)?;
    // Some have three steps, others have hundreds.
    let step = (max / 10).max(1);
    let new = match brighter {
        true => (now + step).min(max),
        false => now.saturating_sub(step),
    };
    set_light("leds", &light, new);
    Some(new as f32 / max as f32)
}

/// Many laptops change this light themselves, and only tell about it.
pub(super) fn watch_keyboard_light(system: System) {
    let Some((light, max)) = keyboard_light() else {
        return;
    };
    let Ok(mut news) = fs::File::open(light.join("brightness_hw_changed")) else {
        return;
    };
    thread::spawn(move || {
        let mut text = [0; 16];
        loop {
            // Reading it once makes it wait for the next change.
            let _ = news.seek(SeekFrom::Start(0));
            let _ = news.read(&mut text);
            let mut waiting = [PollFd::new(&news, PollFlags::PRI | PollFlags::ERR)];
            match rustix::event::poll(&mut waiting, None) {
                Err(rustix::io::Errno::INTR) => continue,
                Err(_) => return,
                Ok(_) => {}
            }
            if let Some(now) = read_keyboard_light(&light) {
                system.send(Event::KeyboardLight(now as f32 / max as f32));
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn laptops() {
        for (chassis, portable) in [("10\n", true), ("31", true), ("3", false), ("", false)] {
            assert_eq!(is_portable(chassis), portable, "{chassis}");
        }
        let folder = std::env::temp_dir().join(format!("laptop-test-{}", std::process::id()));
        let add = |name: &str, kind: &str, scope: &str| {
            fs::create_dir_all(folder.join(name)).unwrap();
            fs::write(folder.join(name).join("type"), kind).unwrap();
            fs::write(folder.join(name).join("scope"), scope).unwrap();
        };
        add("AC", "Mains\n", "");
        // A wireless mouse, and an emergency power supply.
        add("hidpp_battery_0", "Battery\n", "Device\n");
        add("ups", "UPS\n", "");
        assert!(!has_battery(&folder));
        add("BAT0", "Battery\n", "");
        assert!(has_battery(&folder));
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn batteries() {
        let folder = std::env::temp_dir().join(format!("battery-test-{}", std::process::id()));
        let add = |name: &str, files: &[(&str, &str)]| {
            fs::create_dir_all(folder.join(name)).unwrap();
            for (file, text) in files {
                fs::write(folder.join(name).join(file), format!("{text}\n")).unwrap();
            }
        };
        add("AC", &[("type", "Mains")]);
        // The two batteries of a ThinkPad T480.
        let battery = |full: &'static str, new: &'static str, status: &'static str| {
            vec![
                ("type", "Battery"),
                ("capacity", "31"),
                ("status", status),
                ("energy_full", full),
                ("energy_full_design", new),
                ("cycle_count", "417"),
                ("power_now", "16989000"),
                ("manufacturer", "LGC"),
                ("model_name", "01AV491"),
            ]
        };
        add("BAT1", &battery("26600000", "47500000", "Not charging"));
        add("BAT0", &battery("25190000", "23940000", "Charging"));
        // This one counts charge, and knows little.
        let charge = [
            ("type", "Battery"),
            ("capacity", "100"),
            ("charge_full", "3000000"),
            ("charge_full_design", "4000000"),
            ("voltage_min_design", "10000000"),
            ("cycle_count", "0"),
        ];
        add("BAT2", &charge);
        add(
            "mouse",
            &[("type", "Battery"), ("capacity", "50"), ("scope", "Device")],
        );

        let cells = cells(&folder);
        fs::remove_dir_all(&folder).unwrap();
        assert_eq!(cells.len(), 3);
        assert_eq!(cells[0].health, Some(1.0));
        assert!(cells[0].charging && !cells[1].charging && !cells[1].discharging);
        assert!((cells[1].health.unwrap() - 0.56).abs() < 0.001);
        assert_eq!(cells[1].cycles, Some(417));
        assert_eq!(cells[1].model, "LGC 01AV491");
        assert_eq!(cells[2].capacity, Some((30.0, 40.0)));
        assert_eq!((cells[2].health, cells[2].cycles), (Some(0.75), None));
    }

    #[test]
    fn charge_limits() {
        let folder = std::env::temp_dir().join(format!("limit-test-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let at_limit = |level: &str, status: &str, start: &str, end: &str| {
            for (file, text) in [
                ("type", "Battery"),
                ("capacity", level),
                ("status", status),
                ("charge_control_start_threshold", start),
                ("charge_control_end_threshold", end),
            ] {
                fs::write(folder.join(file), format!("{text}\n")).unwrap();
            }
            cell(&folder).unwrap().at_limit
        };
        assert!(at_limit("80", "Not charging", "70", "80"));
        assert!(at_limit("73", "Not charging", "70", "80"));
        // It waits until the other battery is charged.
        assert!(!at_limit("40", "Not charging", "70", "80"));
        assert!(!at_limit("73", "Charging", "70", "80"));
        assert!(!at_limit("99", "Not charging", "0", "100"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
