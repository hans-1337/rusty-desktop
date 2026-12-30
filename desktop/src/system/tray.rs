// SPDX-License-Identifier: GPL-3.0-only

//! Apps that run in the background and show an icon, such as Steam, Discord or
//! Claude. They all use the "StatusNotifierItem" interface on D-Bus.
//!
//! The apps report to a "watcher". On another desktop there is one already,
//! otherwise this is it.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Duration,
};

use tiny_skia::Pixmap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    fdo::{RequestNameFlags, RequestNameReply},
    message::{Header, Type},
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Value},
};

use super::{Event, System, properties, text};
use crate::icons;

const WATCHER: &str = "org.kde.StatusNotifierWatcher";
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
const ITEM: &str = "org.kde.StatusNotifierItem";
/// How many folders are searched for an icon.
const MOST_FOLDERS: u32 = 300;
const MENU: &str = "com.canonical.dbusmenu";

#[derive(Clone)]
pub struct Item {
    /// Its name on D-Bus and its path there.
    bus: String,
    path: String,
    menu: String,
    /// It has nothing but a menu.
    pub only_menu: bool,
    pub title: String,
    pub picture: Option<Arc<Pixmap>>,
    /// The icon has just one color, which should be that of the text.
    pub plain: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MenuLine {
    id: i32,
    pub label: String,
    pub enabled: bool,
    pub separator: bool,
    pub checked: bool,
    /// It belongs to the last line before it with a smaller level.
    pub level: u32,
    /// It only opens other lines.
    pub parent: bool,
}

impl Item {
    pub fn key(&self) -> String {
        format!("{}{}", self.bus, self.path)
    }

    pub fn has_menu(&self) -> bool {
        self.menu.len() > 1
    }
}

impl System {
    /// A left click. Apps that can't do anything with it show their menu.
    pub fn activate(&self, item: &Item) {
        let (item, system) = (item.clone(), self.clone());
        thread::spawn(move || {
            let Ok(bus) = Connection::session() else {
                return;
            };
            let result = bus.call_method(
                Some(item.bus.as_str()),
                item.path.as_str(),
                Some(ITEM),
                "Activate",
                &(0i32, 0i32),
            );
            if result.is_err() {
                system.open_menu(&item);
            }
        });
    }

    /// The menu arrives as `Event::TrayMenu`.
    pub fn open_menu(&self, item: &Item) {
        let (item, system) = (item.clone(), self.clone());
        thread::spawn(move || {
            system.send(Event::TrayMenu(read_menu(&item).unwrap_or_default()));
        });
    }

    pub fn click_menu(&self, item: &Item, line: &MenuLine) {
        let (item, id) = (item.clone(), line.id);
        thread::spawn(move || {
            let Ok(bus) = Connection::session() else {
                return;
            };
            let _ = bus.call_method(
                Some(item.bus.as_str()),
                item.menu.as_str(),
                Some(MENU),
                "Event",
                &(id, "clicked", Value::from(0i32), 0u32),
            );
        });
    }
}

struct Watcher {
    items: Arc<Mutex<Vec<String>>>,
}

#[zbus::interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    /// An app sends its name or just its path.
    async fn register_status_notifier_item(
        &self,
        service: &str,
        #[zbus(header)] header: Header<'_>,
        #[zbus(signal_emitter)] signals: SignalEmitter<'_>,
    ) {
        let sender = header.sender().map(|name| name.as_str());
        let item = match (service.starts_with('/'), sender) {
            (true, Some(sender)) => format!("{sender}{service}"),
            (true, None) => return,
            // Its unique name tells us when it quits.
            (false, Some(sender)) => format!("{sender}/StatusNotifierItem"),
            (false, None) => format!("{service}/StatusNotifierItem"),
        };
        {
            let mut items = self.items.lock().unwrap();
            if items.contains(&item) {
                return;
            }
            items.push(item.clone());
        }
        let _ = Self::status_notifier_item_registered(&signals, &item).await;
    }

    async fn register_status_notifier_host(&self, _service: &str) {}

    #[zbus(property)]
    async fn registered_status_notifier_items(&self) -> Vec<String> {
        self.items.lock().unwrap().clone()
    }

    #[zbus(property)]
    async fn is_status_notifier_host_registered(&self) -> bool {
        true
    }

    #[zbus(property)]
    async fn protocol_version(&self) -> i32 {
        0
    }

    #[zbus(signal)]
    async fn status_notifier_item_registered(
        signals: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_item_unregistered(
        signals: &SignalEmitter<'_>,
        service: &str,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn status_notifier_host_registered(signals: &SignalEmitter<'_>) -> zbus::Result<()>;
}

pub(super) fn watch(system: System) {
    thread::spawn(move || {
        if let Err(err) = watch_items(system) {
            eprintln!("Couldn't watch the background apps: {err}");
        }
    });
}

fn watch_items(system: System) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let own = Arc::new(Mutex::new(Vec::new()));
    let watcher = Watcher { items: own.clone() };
    bus.object_server().at(WATCHER_PATH, watcher)?;
    let reply = bus.request_name_with_flags(WATCHER, RequestNameFlags::DoNotQueue.into());
    let is_watcher = matches!(reply, Ok(RequestNameReply::PrimaryOwner));
    if !is_watcher {
        let host = format!("org.kde.StatusNotifierHost-{}", std::process::id());
        bus.request_name(host.as_str())?;
        let method = "RegisterStatusNotifierHost";
        bus.call_method(Some(WATCHER), WATCHER_PATH, Some(WATCHER), method, &host)?;
    }

    // One thread waits for each kind of message, so none can block the others.
    let (changes, waiting) = mpsc::channel::<Option<String>>();
    let rules = [
        MatchRule::builder().interface(ITEM)?,
        MatchRule::builder().interface(WATCHER)?,
        MatchRule::builder()
            .interface("org.freedesktop.DBus")?
            .member("NameOwnerChanged")?,
    ];
    for rule in rules {
        let changes = changes.clone();
        thread::spawn(move || {
            let Ok(signals) = Connection::session() else {
                return;
            };
            let rule = rule.msg_type(Type::Signal).build();
            let Ok(messages) = MessageIterator::for_match_rule(rule, &signals, None) else {
                return;
            };
            for message in messages.flatten() {
                let owner = message.body().deserialize::<(String, String, String)>();
                let change = match (message.header().interface(), owner) {
                    (Some(name), Ok((gone, _, new))) if name == "org.freedesktop.DBus" => {
                        if !new.is_empty() {
                            continue;
                        }
                        Some(gone)
                    }
                    _ => None,
                };
                if changes.send(change).is_err() {
                    return;
                }
            }
        });
    }
    let _ = changes.send(None);

    let mut shown: Vec<String> = Vec::new();
    while let Ok(change) = waiting.recv() {
        let mut changes = vec![change];
        while let Ok(change) = waiting.recv_timeout(Duration::from_millis(60)) {
            changes.push(change);
        }
        // Programs come and go on D-Bus all the time. Most have no icon.
        let belongs = |item: &String, gone: &str| item.split('/').next() == Some(gone);
        let mut relevant = false;
        for change in changes {
            match change {
                None => relevant = true,
                Some(gone) => {
                    relevant |= shown.iter().any(|item| belongs(item, &gone));
                    own.lock().unwrap().retain(|item| !belongs(item, &gone));
                }
            }
        }
        if !relevant {
            continue;
        }
        shown = match is_watcher {
            true => own.lock().unwrap().clone(),
            false => properties(&bus, WATCHER, WATCHER_PATH, WATCHER)
                .and_then(|mut all| all.remove("RegisteredStatusNotifierItems"))
                .and_then(|items| Vec::<String>::try_from(items).ok())
                .unwrap_or_default(),
        };
        let items = shown.iter().filter_map(|item| read_item(&bus, item));
        system.send(Event::Tray(items.collect()));
    }
    Ok(())
}

fn read_item(bus: &Connection, service: &str) -> Option<Item> {
    let (name, path) = service.split_once('/')?;
    let path = format!("/{path}");
    let all = properties(bus, name, &path, ITEM)?;
    // The app wants to hide its icon.
    if text(&all, "Status") == "Passive" {
        return None;
    }
    let title = [text(&all, "Title"), text(&all, "Id")]
        .into_iter()
        .find(|title| !title.is_empty())
        .unwrap_or_default();
    let (picture, plain) = read_icon(&all);
    Some(Item {
        bus: name.into(),
        path,
        menu: text(&all, "Menu"),
        only_menu: matches!(
            all.get("ItemIsMenu").map(|value| &**value),
            Some(Value::Bool(true))
        ),
        title,
        picture: picture.map(Arc::new),
        plain,
    })
}

fn read_icon(all: &HashMap<String, OwnedValue>) -> (Option<Pixmap>, bool) {
    let name = text(all, "IconName");
    if !name.is_empty() {
        let folder = PathBuf::from(text(all, "IconThemePath"));
        let file = in_folder(&folder, &name, 0, &mut { MOST_FOLDERS })
            .or_else(|| icons::find(&name, "hicolor", 48));
        if let Some(picture) = file.as_ref().and_then(|file| icons::load(file, 48)) {
            let plain = file.is_some_and(|file| file.to_string_lossy().contains("symbolic"));
            return (Some(picture), plain);
        }
    }
    let pictures = all
        .get("IconPixmap")
        .and_then(|value| value.try_clone().ok())
        .and_then(|value| Vec::<(i32, i32, Vec<u8>)>::try_from(value).ok())
        .unwrap_or_default();
    let best = pictures.into_iter().max_by_key(|(width, ..)| *width);
    (best.and_then(|(w, h, data)| from_argb(w, h, &data)), false)
}

/// Some apps bring their icons in a folder of their own. `left` is how many
/// folders may still be searched, it could be the one with everything in it.
fn in_folder(folder: &Path, name: &str, depth: u32, left: &mut u32) -> Option<PathBuf> {
    if !folder.is_absolute() || name.contains('/') || depth > 4 || *left == 0 {
        return None;
    }
    *left -= 1;
    for ending in ["svg", "png"] {
        let file = folder.join(format!("{name}.{ending}"));
        if file.is_file() {
            return Some(file);
        }
    }
    let folders = folder.read_dir().ok()?.flatten();
    folders
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .find_map(|entry| in_folder(&entry.path(), name, depth + 1, left))
}

/// Pictures come as opacity, red, green, blue.
fn from_argb(width: i32, height: i32, data: &[u8]) -> Option<Pixmap> {
    let (width, height) = (u32::try_from(width).ok()?, u32::try_from(height).ok()?);
    if width > 1024 || height > 1024 || data.len() != (width * height * 4) as usize {
        return None;
    }
    let mut picture = Pixmap::new(width, height)?;
    for (pixel, color) in picture.pixels_mut().iter_mut().zip(data.chunks_exact(4)) {
        *pixel =
            tiny_skia::ColorU8::from_rgba(color[1], color[2], color[3], color[0]).premultiply();
    }
    Some(picture)
}

fn read_menu(item: &Item) -> Option<Vec<MenuLine>> {
    let bus = Connection::session().ok()?;
    let (name, menu) = (Some(item.bus.as_str()), item.menu.as_str());
    // Some apps only fill their menu now. Others don't know this question.
    let _ = bus.call_method(name, menu, Some(MENU), "AboutToShow", &0i32);
    let everything = (0i32, -1i32, Vec::<&str>::new());
    let reply = (bus.call_method(name, menu, Some(MENU), "GetLayout", &everything)).ok()?;
    // A line of a menu is: its number, its properties, the lines below it.
    type Line = (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>);
    let (_, (_, _, children)): (u32, Line) = reply.body().deserialize().ok()?;
    let mut lines = Vec::new();
    for child in &children {
        add_line(child, 0, &mut lines);
    }
    Some(lines)
}

fn unpack<'a>(value: &'a Value<'a>) -> &'a Value<'a> {
    match value {
        Value::Value(inner) => unpack(inner),
        value => value,
    }
}

fn add_line(line: &Value, level: u32, lines: &mut Vec<MenuLine>) {
    let Value::Structure(line) = unpack(line) else {
        return;
    };
    let [Value::I32(id), Value::Dict(properties), Value::Array(below)] = line.fields() else {
        return;
    };
    let get = |name: &str| {
        (properties.iter())
            .find(|(key, _)| matches!(unpack(key), Value::Str(key) if key.as_str() == name))
            .map(|(_, value)| unpack(value))
    };
    if matches!(get("visible"), Some(Value::Bool(false))) {
        return;
    }
    let label = match get("label") {
        Some(Value::Str(label)) => clean_label(label),
        _ => String::new(),
    };
    lines.push(MenuLine {
        id: *id,
        label,
        enabled: !matches!(get("enabled"), Some(Value::Bool(false))),
        separator: matches!(get("type"), Some(Value::Str(kind)) if kind.as_str() == "separator"),
        checked: matches!(get("toggle-state"), Some(Value::I32(1))),
        level,
        parent: !below.is_empty(),
    });
    for line in below.inner() {
        add_line(line, level + 1, lines);
    }
}

/// "_File" means that F is underlined, "__" is one "_".
fn clean_label(label: &str) -> String {
    label
        .replace("__", "\0")
        .replace('_', "")
        .replace('\0', "_")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels() {
        assert_eq!(clean_label("_Quit"), "Quit");
        assert_eq!(clean_label("a__b_c"), "a_bc");
    }

    #[test]
    fn pictures() {
        let picture = from_argb(1, 1, &[255, 1, 2, 3]).unwrap();
        assert_eq!(picture.data(), [1, 2, 3, 255]);
        assert!(from_argb(2, 1, &[0; 4]).is_none());
        assert!(from_argb(-1, 1, &[]).is_none());
    }
}
