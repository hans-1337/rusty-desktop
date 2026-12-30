// SPDX-License-Identifier: GPL-3.0-only

//! Wi-Fi and cable, with NetworkManager.

use std::{
    collections::{HashMap, HashSet},
    thread,
    time::{Duration, Instant},
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedObjectPath, OwnedValue, Value},
};

use super::{Event, System, output, properties, run};
use crate::lang::t;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Network {
    /// NetworkManager is running.
    pub available: bool,
    /// The computer has a Wi-Fi card.
    pub has_wifi: bool,
    pub wifi_on: bool,
    pub wired: bool,
    /// The networks in reach, the strongest first.
    pub wifi: Vec<Wifi>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub name: String,
    /// From 0 to 100.
    pub strength: u32,
    pub secure: bool,
    /// The one in use.
    pub active: bool,
    /// Its password is saved.
    pub known: bool,
}

const MANAGER: &str = "org.freedesktop.NetworkManager";
const MANAGER_PATH: &str = "/org/freedesktop/NetworkManager";

impl Network {
    pub fn active(&self) -> Option<&Wifi> {
        self.wifi.iter().find(|wifi| wifi.active)
    }
}

impl Wifi {
    pub fn icon(&self) -> &'static str {
        match self.strength {
            0..30 => "wifi-0",
            30..60 => "wifi-1",
            _ => "wifi-2",
        }
    }
}

impl System {
    pub fn set_wifi(&self, on: bool) {
        self.task(move || run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]));
    }

    /// Reads the networks again. `scan` looks for new ones, that takes seconds.
    pub fn read_network(&self, scan: bool) {
        let system = self.clone();
        thread::spawn(move || {
            system.send(Event::Network(read(false)));
            if scan {
                system.send(Event::Network(read(true)));
            }
        });
    }

    pub fn disconnect_wifi(&self, name: &str) {
        let name = name.to_string();
        self.task(move || run("nmcli", &["connection", "down", "id", &name]));
    }

    pub fn forget_wifi(&self, name: &str) {
        let name = name.to_string();
        let system = self.clone();
        self.task(move || {
            let result = run("nmcli", &["connection", "delete", "id", &name]);
            system.read_network(false);
            result
        });
    }

    /// The password is only needed for a network that isn't known yet.
    pub fn connect_wifi(&self, name: &str, password: Option<String>) {
        let name = name.to_string();
        let system = self.clone();
        self.task(move || {
            let result = match password {
                None => run("nmcli", &["device", "wifi", "connect", &name]),
                Some(password) => connect(&name, &password).map_err(|err| err.to_string()),
            };
            system.read_network(false);
            result
        });
    }
}

pub(super) fn watch(system: System) {
    thread::spawn(move || {
        system.send(Event::Network(read(false)));
        let rule = MatchRule::builder()
            .msg_type(Type::Signal)
            .interface("org.freedesktop.DBus.Properties")
            .and_then(|rule| rule.path(MANAGER_PATH));
        let (Ok(rule), Ok(bus)) = (rule, Connection::system()) else {
            return;
        };
        let Ok(changes) = MessageIterator::for_match_rule(rule.build(), &bus, Some(64)) else {
            return;
        };
        let mut last = Instant::now();
        for _ in changes.flatten() {
            // One change comes as many messages. Wait for it to settle, and
            // skip the messages that came before the last answer.
            if last.elapsed() > Duration::from_millis(100) {
                thread::sleep(Duration::from_millis(200));
                system.send(Event::Network(read(false)));
                last = Instant::now();
            }
        }
    });
}

fn read(scan: bool) -> Network {
    let Some(radio) = output("nmcli", &["-t", "-f", "WIFI-HW,WIFI", "radio"]) else {
        return Network::default();
    };
    let radio = fields(radio.trim());
    let devices = output("nmcli", &["-t", "-f", "TYPE,STATE", "device"]).unwrap_or_default();
    let device = |kind: &str, state: &str| {
        (devices.lines().map(fields)).any(|line| line[0] == kind && line[1].starts_with(state))
    };
    let known = output("nmcli", &["-t", "-f", "TYPE,NAME", "connection"]).unwrap_or_default();
    let known: HashSet<String> = (known.lines().map(fields))
        .filter(|line| line[0] == "802-11-wireless")
        .map(|mut line| line.swap_remove(1))
        .collect();
    let scan = if scan { "yes" } else { "no" };
    let command = "-t -f IN-USE,SIGNAL,SECURITY,SSID device wifi list --rescan";
    let arguments: Vec<&str> = command.split(' ').chain([scan]).collect();
    let list = output("nmcli", &arguments).unwrap_or_default();
    Network {
        available: true,
        has_wifi: device("wifi", ""),
        wifi_on: radio.get(1).is_some_and(|state| state == "enabled"),
        wired: device("ethernet", "connected"),
        wifi: parse(&list, &known),
    }
}

/// Splits a line of nmcli. A ":" inside of a field is written as "\:".
pub(super) fn fields(line: &str) -> Vec<String> {
    let mut fields = vec![String::new()];
    let mut chars = line.chars();
    while let Some(char) = chars.next() {
        match char {
            ':' => fields.push(String::new()),
            '\\' => fields.last_mut().unwrap().extend(chars.next()),
            _ => fields.last_mut().unwrap().push(char),
        }
    }
    if fields.len() == 1 {
        fields.push(String::new());
    }
    fields
}

fn parse(list: &str, known: &HashSet<String>) -> Vec<Wifi> {
    let mut wifi: Vec<Wifi> = Vec::new();
    for line in list.lines().map(fields) {
        let [in_use, strength, security, name] = &line[..] else {
            continue;
        };
        if name.is_empty() {
            continue;
        }
        let new = Wifi {
            name: name.clone(),
            strength: strength.parse().unwrap_or(0),
            secure: !security.is_empty() && security != "--",
            active: in_use == "*",
            known: known.contains(name),
        };
        // A large network has several stations with the same name.
        match wifi.iter_mut().find(|wifi| wifi.name == new.name) {
            Some(old) if new.active || (!old.active && new.strength > old.strength) => *old = new,
            Some(_) => {}
            None => wifi.push(new),
        }
    }
    wifi.sort_by_key(|wifi| (!wifi.active, std::cmp::Reverse(wifi.strength)));
    wifi
}

/// Connects to a new network. This doesn't use nmcli, because all users of the
/// computer could see the password in its command line.
fn connect(name: &str, password: &str) -> Result<(), Box<dyn std::error::Error>> {
    let bus = Connection::system()?;
    let device = wifi_device(&bus)?;
    let wireless = "org.freedesktop.NetworkManager.Device.Wireless";
    let stations = call(&bus, device.as_str(), wireless, "GetAllAccessPoints")?;
    let stations: Vec<OwnedObjectPath> = stations.body().deserialize()?;
    let station = stations
        .iter()
        .find(|station| {
            let station = get(&bus, station, "org.freedesktop.NetworkManager.AccessPoint");
            let ssid = station.get("Ssid").and_then(|ssid| ssid.try_clone().ok());
            ssid.and_then(|ssid| Vec::<u8>::try_from(ssid).ok()) == Some(name.into())
        })
        .ok_or(t("The network is out of reach", "Síť není v dosahu"))?;

    // NetworkManager fills in everything else.
    let security = HashMap::from([("psk", Value::from(password))]);
    let settings = HashMap::from([("802-11-wireless-security", security)]);
    if start(&bus, settings, &device, station)? {
        return Ok(());
    }
    Err(t(
        "Couldn't connect. Is the password right?",
        "Nepodařilo se připojit. Je heslo správně?",
    )
    .into())
}

fn call(
    bus: &Connection,
    path: &str,
    interface: &str,
    method: &str,
) -> zbus::Result<zbus::Message> {
    bus.call_method(Some(MANAGER), path, Some(interface), method, &())
}

fn get(bus: &Connection, path: &OwnedObjectPath, interface: &str) -> HashMap<String, OwnedValue> {
    properties(bus, MANAGER, path.as_str(), interface).unwrap_or_default()
}

fn is(value: Option<&OwnedValue>, wanted: u32) -> bool {
    matches!(value.map(|value| &**value), Some(Value::U32(number)) if *number == wanted)
}

pub(super) fn wifi_device(bus: &Connection) -> Result<OwnedObjectPath, Box<dyn std::error::Error>> {
    let devices = call(bus, MANAGER_PATH, MANAGER, "GetDevices")?;
    let devices: Vec<OwnedObjectPath> = devices.body().deserialize()?;
    let device = devices.into_iter().find(|device| {
        let device = get(bus, device, "org.freedesktop.NetworkManager.Device");
        is(device.get("DeviceType"), 2)
    });
    let none = t(
        "This computer has no Wi-Fi card",
        "Tento počítač nemá kartu Wi-Fi",
    );
    Ok(device.ok_or(none)?)
}

pub(super) type Settings<'a> = HashMap<&'a str, HashMap<&'a str, Value<'a>>>;

/// Saves a new connection and starts it. If that doesn't work, it isn't kept.
pub(super) fn start(
    bus: &Connection,
    settings: Settings,
    device: &OwnedObjectPath,
    station: &OwnedObjectPath,
) -> Result<bool, Box<dyn std::error::Error>> {
    let reply = bus.call_method(
        Some(MANAGER),
        MANAGER_PATH,
        Some(MANAGER),
        "AddAndActivateConnection",
        &(settings, device, station),
    )?;
    let (saved, active): (OwnedObjectPath, OwnedObjectPath) = reply.body().deserialize()?;

    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(40) {
        thread::sleep(Duration::from_millis(300));
        let state = get(
            bus,
            &active,
            "org.freedesktop.NetworkManager.Connection.Active",
        );
        if is(state.get("State"), 2) {
            return Ok(true);
        }
        // It is gone, or on its way out.
        if state.is_empty() || is(state.get("State"), 3) || is(state.get("State"), 4) {
            break;
        }
    }
    // Don't keep a wrong password.
    let settings = "org.freedesktop.NetworkManager.Settings.Connection";
    let _ = call(bus, saved.as_str(), settings, "Delete");
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks() {
        let list = "*:40:WPA2:Home\n :90:WPA2:Home\n :70::Caf\\:e\n :50:WPA3:\n :80:WPA2:Next";
        let known = HashSet::from(["Home".to_string()]);
        let wifi = parse(list, &known);
        let names: Vec<_> = wifi.iter().map(|wifi| wifi.name.as_str()).collect();
        assert_eq!(names, ["Home", "Next", "Caf:e"]);
        assert!(wifi[0].active && wifi[0].known && wifi[0].strength == 40);
        assert!(!wifi[2].secure && !wifi[2].known);
    }
}
