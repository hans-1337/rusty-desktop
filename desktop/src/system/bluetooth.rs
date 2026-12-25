// SPDX-License-Identifier: GPL-3.0-only

//! Bluetooth, with BlueZ.

use std::{
    collections::HashMap,
    sync::OnceLock,
    thread,
    time::{Duration, Instant},
};

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    fdo,
    message::Type,
    zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value},
};

use super::{Event, System, output, properties, text};
use crate::lang::t;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    /// The computer has Bluetooth.
    pub available: bool,
    pub on: bool,
    pub searching: bool,
    /// The connected ones come first, then the paired ones.
    pub devices: Vec<Device>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    /// Its name on D-Bus.
    pub path: String,
    pub name: String,
    pub icon: &'static str,
    pub paired: bool,
    pub connected: bool,
    /// Percent, if the device tells.
    pub battery: Option<u8>,
    /// Higher is nearer. Zero if unknown.
    pub signal: i16,
}

/// While pairing, the user has to look at the other device.
#[derive(Clone, Debug)]
pub struct Question {
    pub device: String,
    /// The number to compare, or to type on the other device.
    pub code: String,
    /// Whether the user has to agree. If not, the code is only shown.
    pub confirm: bool,
    pub answer: async_channel::Sender<bool>,
}

const BLUEZ: &str = "org.bluez";
const ADAPTER: &str = "org.bluez.Adapter1";
const DEVICE: &str = "org.bluez.Device1";
const AGENT: &str = "/desktop/agent";

type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

impl Bluetooth {
    pub fn connected(&self) -> bool {
        self.on && self.devices.iter().any(|device| device.connected)
    }
}

impl System {
    /// `search` also looks for new devices once it is on.
    pub fn set_bluetooth(&self, on: bool, search: bool) {
        let system = self.clone();
        self.task(move || {
            if on {
                // It may be off because of the airplane mode key.
                output("rfkill", &["unblock", "bluetooth"]);
            }
            set(&adapter()?, ADAPTER, "Powered", on)?;
            if on && search {
                system.search_bluetooth(true);
            }
            Ok(())
        });
    }

    pub fn read_bluetooth(&self) {
        let system = self.clone();
        thread::spawn(move || {
            if let Ok(bus) = Connection::system() {
                system.send(Event::Bluetooth(read(&bus)));
            }
        });
    }

    /// Looks for new devices. BlueZ stops by itself when the program ends.
    pub fn search_bluetooth(&self, on: bool) {
        self.job("bluetooth search", move || {
            let method = if on {
                "StartDiscovery"
            } else {
                "StopDiscovery"
            };
            // Fails when it is on or off already.
            let _ = adapter().and_then(|adapter| call(&adapter, ADAPTER, method));
        });
    }

    pub fn connect_bluetooth(&self, device: &Device, on: bool) {
        let path = device.path.clone();
        let method = if on { "Connect" } else { "Disconnect" };
        self.task(move || call(&path, DEVICE, method));
    }

    pub fn pair_bluetooth(&self, device: &Device) {
        let path = device.path.clone();
        let system = self.clone();
        self.task(move || {
            offer_agent(&system)?;
            let result = call(&path, DEVICE, "Pair");
            system.send(Event::Question(None));
            result?;
            // From now on, it connects by itself.
            set(&path, DEVICE, "Trusted", true)?;
            call(&path, DEVICE, "Connect")
        });
    }

    pub fn forget_bluetooth(&self, device: &Device) {
        let path = device.path.clone();
        self.task(move || {
            let device = ObjectPath::try_from(path).map_err(|err| err.to_string())?;
            let adapter = adapter()?;
            let reply = bus()?.call_method(
                Some(BLUEZ),
                adapter.as_str(),
                Some(ADAPTER),
                "RemoveDevice",
                &device,
            );
            reply.map(|_| ()).map_err(explain)
        });
    }
}

/// Searching and pairing end with the connection that started them, so there is
/// one that stays.
fn bus() -> Result<&'static Connection, String> {
    static BUS: OnceLock<Connection> = OnceLock::new();
    if let Some(bus) = BUS.get() {
        return Ok(bus);
    }
    let bus = Connection::system().map_err(|err| err.to_string())?;
    Ok(BUS.get_or_init(|| bus))
}

fn adapter() -> Result<String, String> {
    let objects = objects(bus()?).unwrap_or_default();
    let mut adapters: Vec<_> = (objects.iter())
        .filter(|(_, interfaces)| interfaces.contains_key(ADAPTER))
        .map(|(path, _)| path.to_string())
        .collect();
    adapters.sort();
    let missing = t("There is no Bluetooth adapter", "Chybí adaptér Bluetooth");
    adapters.into_iter().next().ok_or(missing.into())
}

fn call(path: &str, interface: &str, method: &str) -> Result<(), String> {
    let reply = bus()?.call_method(Some(BLUEZ), path, Some(interface), method, &());
    reply.map(|_| ()).map_err(explain)
}

fn set(path: &str, interface: &str, name: &str, on: bool) -> Result<(), String> {
    let reply = bus()?.call_method(
        Some(BLUEZ),
        path,
        Some("org.freedesktop.DBus.Properties"),
        "Set",
        &(interface, name, Value::from(on)),
    );
    reply.map(|_| ()).map_err(explain)
}

/// BlueZ answers with names like "org.bluez.Error.AuthenticationFailed".
fn explain(err: zbus::Error) -> String {
    let zbus::Error::MethodError(name, text, _) = &err else {
        return err.to_string();
    };
    let failed = t(
        "The device didn't answer. Is it on and close by?",
        "Zařízení neodpovědělo. Je zapnuté a blízko?",
    );
    match name.as_str().rsplit('.').next().unwrap_or_default() {
        "AuthenticationFailed" | "AuthenticationRejected" | "AuthenticationCanceled" => {
            t("Pairing was refused", "Párování bylo odmítnuto").into()
        }
        "AuthenticationTimeout" | "ConnectionAttemptFailed" | "NoReply" => failed.into(),
        "Blocked" => t(
            "Bluetooth is turned off by a switch or key of the computer",
            "Bluetooth je vypnuté přepínačem nebo klávesou počítače",
        )
        .into(),
        _ => match text {
            // Short codes like "br-connection-page-timeout" help nobody.
            Some(text) if text.contains(' ') => text.clone(),
            _ => failed.into(),
        },
    }
}

fn objects(bus: &Connection) -> Option<Objects> {
    let reply = bus
        .call_method(
            Some(BLUEZ),
            "/",
            Some("org.freedesktop.DBus.ObjectManager"),
            "GetManagedObjects",
            &(),
        )
        .ok()?;
    reply.body().deserialize().ok()
}

pub(super) fn watch(system: System) {
    thread::spawn(move || {
        let (Ok(bus), Ok(signals)) = (Connection::system(), Connection::system()) else {
            return;
        };
        let send = || system.send(Event::Bluetooth(read(&bus)));
        let rule = MatchRule::builder().msg_type(Type::Signal).sender(BLUEZ);
        let changes =
            rule.and_then(|rule| MessageIterator::for_match_rule(rule.build(), &signals, Some(64)));
        send();
        let Ok(changes) = changes else {
            return;
        };
        let mut last = Instant::now();
        for _ in changes.flatten() {
            // During a search there are many messages, one answer is enough.
            if last.elapsed() > Duration::from_millis(100) {
                thread::sleep(Duration::from_millis(250));
                send();
                last = Instant::now();
            }
        }
    });
}

fn is(properties: &HashMap<String, OwnedValue>, name: &str) -> bool {
    let value = properties.get(name).map(|value| &**value);
    matches!(value, Some(Value::Bool(true)))
}

fn read(bus: &Connection) -> Bluetooth {
    objects(bus).map(parse).unwrap_or_default()
}

fn parse(objects: Objects) -> Bluetooth {
    let mut adapters: Vec<_> = (objects.iter())
        .filter_map(|(path, interfaces)| Some((path, interfaces.get(ADAPTER)?)))
        .collect();
    adapters.sort_by_key(|(path, _)| path.as_str());
    let Some((_, adapter)) = adapters.first() else {
        return Bluetooth::default();
    };
    let mut devices: Vec<Device> = (objects.iter())
        .filter_map(|(path, interfaces)| {
            let device = interfaces.get(DEVICE)?;
            let battery = interfaces.get("org.bluez.Battery1");
            let number = |value: Option<&OwnedValue>| match value.map(|value| &**value) {
                Some(Value::I16(number)) => *number,
                Some(Value::U8(number)) => *number as i16,
                _ => 0,
            };
            Some(Device {
                path: path.to_string(),
                name: text(device, "Name"),
                icon: icon(&text(device, "Icon")),
                paired: is(device, "Paired"),
                connected: is(device, "Connected"),
                battery: battery.map(|battery| number(battery.get("Percentage")) as u8),
                signal: number(device.get("RSSI")),
            })
        })
        // Without a name, nobody knows what it is.
        .filter(|device| !device.name.is_empty())
        .collect();
    // By name, because the signal changes all the time.
    devices.sort_by_key(|device| {
        let name = device.name.to_lowercase();
        (!device.connected, !device.paired, name, device.path.clone())
    });
    Bluetooth {
        available: true,
        on: is(adapter, "Powered"),
        searching: is(adapter, "Discovering"),
        devices,
    }
}

fn icon(name: &str) -> &'static str {
    match name {
        _ if name.starts_with("audio") => "headphones",
        "input-mouse" => "mouse",
        "input-tablet" => "touchpad",
        "input-keyboard" => "keyboard",
        "input-gaming" => "gamepad",
        "phone" => "phone",
        "computer" | "video-display" => "display",
        _ => "bluetooth",
    }
}

/// BlueZ asks this object while pairing.
struct Agent {
    system: System,
}

/// Tells BlueZ to ask us.
fn offer_agent(system: &System) -> Result<(), String> {
    static DONE: OnceLock<()> = OnceLock::new();
    if DONE.get().is_some() {
        return Ok(());
    }
    let bus = bus()?;
    let agent = Agent {
        system: system.clone(),
    };
    let text = |err: zbus::Error| err.to_string();
    bus.object_server().at(AGENT, agent).map_err(text)?;
    let path = ObjectPath::from_static_str_unchecked(AGENT);
    let manager = "org.bluez.AgentManager1";
    let settings = (path, "KeyboardDisplay");
    bus.call_method(
        Some(BLUEZ),
        "/org/bluez",
        Some(manager),
        "RegisterAgent",
        &settings,
    )
    .map_err(explain)?;
    let _ = DONE.set(());
    Ok(())
}

impl Agent {
    async fn ask(&self, device: ObjectPath<'_>, code: String, confirm: bool) -> fdo::Result<()> {
        let path = device.to_string();
        let name = thread::spawn(move || {
            let bus = Connection::system().ok()?;
            let name = text(&properties(&bus, BLUEZ, &path, DEVICE)?, "Name");
            Some(name)
        });
        let (answer, answered) = async_channel::bounded(1);
        self.system.send(Event::Question(Some(Question {
            device: name.join().ok().flatten().unwrap_or_default(),
            code,
            confirm,
            answer,
        })));
        if !confirm {
            return Ok(());
        }
        let yes = answered.recv().await.unwrap_or(false);
        self.system.send(Event::Question(None));
        match yes {
            true => Ok(()),
            false => Err(fdo::Error::Failed("refused".into())),
        }
    }
}

#[zbus::interface(name = "org.bluez.Agent1")]
impl Agent {
    async fn request_confirmation(&self, device: ObjectPath<'_>, code: u32) -> fdo::Result<()> {
        self.ask(device, format!("{code:06}"), true).await
    }

    async fn request_authorization(&self, device: ObjectPath<'_>) -> fdo::Result<()> {
        self.ask(device, String::new(), true).await
    }

    /// For keyboards: the user types the code there. Comes again for each digit.
    async fn display_passkey(&self, device: ObjectPath<'_>, code: u32, _typed: u16) {
        let _ = self.ask(device, format!("{code:06}"), false).await;
    }

    async fn display_pin_code(&self, device: ObjectPath<'_>, code: String) -> fdo::Result<()> {
        self.ask(device, code, false).await
    }

    /// Old devices without a keyboard have a fixed code, nearly always this one.
    async fn request_pin_code(&self, _device: ObjectPath<'_>) -> String {
        "0000".into()
    }

    async fn authorize_service(&self, _device: ObjectPath<'_>, _service: String) {}

    async fn cancel(&self) {
        self.system.send(Event::Question(None));
    }

    async fn release(&self) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices() {
        let value = |value: Value| OwnedValue::try_from(value).unwrap();
        let device = |name: &str, paired: bool, connected: bool| {
            let device = HashMap::from([
                ("Name".to_string(), value(name.into())),
                ("Icon".to_string(), value("audio-headset".into())),
                ("Paired".to_string(), value(paired.into())),
                ("Connected".to_string(), value(connected.into())),
            ]);
            HashMap::from([(DEVICE.to_string(), device)])
        };
        let path = |path: &str| OwnedObjectPath::try_from(path).unwrap();
        let mut objects = Objects::from([
            (path("/a/1"), device("new", false, false)),
            (path("/a/2"), device("Known", true, false)),
            (path("/a/3"), device("active", true, true)),
            (path("/a/4"), device("", false, false)),
        ]);
        assert!(!parse(objects.clone()).available);
        let level = HashMap::from([("Percentage".to_string(), value(80u8.into()))]);
        let active = objects.get_mut(&path("/a/3")).unwrap();
        active.insert("org.bluez.Battery1".into(), level);
        let adapter = HashMap::from([("Powered".to_string(), value(true.into()))]);
        let adapter = HashMap::from([(ADAPTER.to_string(), adapter)]);
        objects.insert(path("/a"), adapter);

        let bluetooth = parse(objects);
        assert!(bluetooth.available && bluetooth.on && bluetooth.connected());
        let names: Vec<_> = (bluetooth.devices.iter())
            .map(|device| device.name.as_str())
            .collect();
        assert_eq!(names, ["active", "Known", "new"]);
        assert_eq!(bluetooth.devices[0].battery, Some(80));
        assert_eq!(bluetooth.devices[1].icon, "headphones");
    }
}
