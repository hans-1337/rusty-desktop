// SPDX-License-Identifier: GPL-3.0-only

//! Receives notifications from apps, over D-Bus.
//!
//! This file only talks to the apps. The taskbar decides what to do with a
//! notification, see `notices.rs` there. The rules for both sides are at
//! https://specifications.freedesktop.org/notification-spec/latest/

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

use chrono::{DateTime, Local};
use tiny_skia::Pixmap;
use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    fdo::{RequestNameFlags, RequestNameReply},
    message::{Header, Type},
    zvariant::{OwnedValue, Value},
};

use super::{Event, System, text};
use crate::{
    apps::{self, App},
    icons,
    lang::t,
};

const NAME: &str = "org.freedesktop.Notifications";
const PATH: &str = "/org/freedesktop/Notifications";
/// The size of pictures in memory. Twice as large as on the screen, so that
/// they are also sharp on a screen with large pixels.
const PICTURE: u32 = 96;

/// For our answers to the apps.
static BUS: OnceLock<Connection> = OnceLock::new();
/// The user wants us to show notifications, not another program.
static WANTED: Mutex<bool> = Mutex::new(false);

#[derive(Clone)]
pub struct Notice {
    pub id: u32,
    pub app: App,
    pub title: String,
    pub text: String,
    /// The photo of a person, for example.
    pub picture: Option<Arc<Pixmap>>,
    /// The picture is the most important part of it.
    pub large: bool,
    /// What it is about, if it comes from ourselves.
    pub file: Option<std::path::PathBuf>,
    pub buttons: Vec<Action>,
    /// The app does something after a click on the notification.
    pub opens: bool,
    /// Like an empty battery: it stays until someone has seen it.
    pub urgent: bool,
    /// It isn't worth keeping, such as "Volume 40 %".
    pub passing: bool,
    /// It stays after one of its buttons was used.
    pub resident: bool,
    pub stays: Stays,
    pub time: DateTime<Local>,
    /// The app's name on D-Bus.
    pub sender: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    pub key: String,
    pub label: String,
}

/// How long it is on the screen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stays {
    /// As long as the user has set.
    Usual,
    Forever,
    For(Duration),
}

/// Why a notification is gone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reason {
    Expired = 1,
    ByUser = 2,
    ByApp = 3,
}

pub enum Message {
    New(Box<Notice>),
    /// The app takes one back.
    Close(u32),
    /// The app with this name on D-Bus has quit.
    Gone(String),
    /// Another program receives the notifications.
    Taken,
    /// We receive them.
    Ours,
}

pub fn closed(notice: &Notice, reason: Reason) {
    tell(notice, "NotificationClosed", &(notice.id, reason as u32));
}

/// A click on a button or, with "default", on the notification itself. With the
/// token, the app may bring its window to the front.
pub fn used(notice: &Notice, action: &str, token: Option<&str>) {
    if let Some(token) = token {
        tell(notice, "ActivationToken", &(notice.id, token));
    }
    tell(notice, "ActionInvoked", &(notice.id, action));
}

fn tell<Body>(notice: &Notice, signal: &str, body: &Body)
where
    Body: serde::Serialize + zbus::zvariant::DynamicType,
{
    // Nobody waits for an answer to our own ones.
    if notice.sender.is_empty() {
        return;
    }
    let Some(bus) = BUS.get() else {
        return;
    };
    let app = Some(notice.sender.as_str());
    if let Err(err) = bus.emit_signal(app, PATH, NAME, signal, body) {
        eprintln!("Couldn't answer {}: {err}", notice.app.name);
    }
}

impl System {
    /// For the Settings app.
    pub fn test_notification(&self) {
        self.task(|| {
            let title = t("This is a notification", "Tohle je oznámení");
            let text = t(
                "Messages from your apps look like this.",
                "Takhle vypadají zprávy z vašich aplikací.",
            );
            send(title, text).map_err(|err| err.to_string())
        });
    }

    /// Whether apps send their notifications to us.
    pub fn receive_notifications(&self, wanted: bool) {
        *WANTED.lock().unwrap() = wanted;
        if !wanted {
            if let Some(bus) = BUS.get() {
                let _ = bus.release_name(NAME);
            }
            return;
        }
        let system = self.clone();
        thread::spawn(move || {
            // The other program may still have to quit.
            for _ in 0..15 {
                let wanted = WANTED.lock().unwrap();
                if !*wanted {
                    return;
                }
                if let Some(bus) = BUS.get() {
                    // Without a queue: when another desktop restarts, it wants
                    // its name back.
                    let flags = RequestNameFlags::DoNotQueue.into();
                    let reply = bus.request_name_with_flags(NAME, flags);
                    if let Ok(RequestNameReply::PrimaryOwner | RequestNameReply::AlreadyOwner) =
                        reply
                    {
                        return system.send(Event::Notification(Message::Ours));
                    }
                }
                drop(wanted);
                thread::sleep(Duration::from_millis(200));
            }
            system.send(Event::Notification(Message::Taken));
        });
    }
}

/// Shows a notification from us, no matter which program receives them.
pub fn send(title: &str, text: &str) -> zbus::Result<()> {
    // 1: normal, 2: urgent
    send_as(1, title, text)
}

/// It stays until someone has seen it.
pub fn send_urgent(title: &str, text: &str) -> zbus::Result<()> {
    send_as(2, title, text)
}

fn send_as(urgency: u8, title: &str, text: &str) -> zbus::Result<()> {
    let actions: [&str; 0] = [];
    let hints = HashMap::from([
        ("desktop-entry", Value::from(apps::SETTINGS_ID)),
        ("urgency", Value::from(urgency)),
    ]);
    let name = t("Settings", "Nastavení");
    let body = (name, 0u32, "", title, text, &actions[..], hints, -1i32);
    let bus = Connection::session()?;
    bus.call_method(Some(NAME), PATH, Some(NAME), "Notify", &body)?;
    Ok(())
}

pub(super) fn watch(system: System) {
    thread::spawn(move || {
        if let Err(err) = serve(system) {
            eprintln!("Couldn't receive notifications: {err}");
        }
    });
}

fn serve(system: System) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let senders = Arc::new(Mutex::new(HashSet::new()));
    let service = Service {
        system: system.clone(),
        senders: senders.clone(),
        last_id: 0,
    };
    bus.object_server().at(PATH, service)?;
    let _ = BUS.set(bus.clone());
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .interface("org.freedesktop.DBus")?
        .member("NameOwnerChanged")?
        .build();
    // Its own connection, so that waiting messages can't block the others.
    for message in MessageIterator::for_match_rule(rule, &Connection::session()?, None)?.flatten() {
        let body = message.body();
        if let Ok((name, _, "")) = body.deserialize::<(&str, &str, &str)>()
            && senders.lock().unwrap().remove(name)
        {
            system.send(Event::Notification(Message::Gone(name.into())));
        }
    }
    Ok(())
}

struct Service {
    system: System,
    /// The apps that sent something and still run.
    senders: Arc<Mutex<HashSet<String>>>,
    last_id: u32,
}

#[zbus::interface(name = "org.freedesktop.Notifications")]
impl Service {
    /// `replaces` is the number of an older one, or zero. The rest of what an
    /// app may tell about its notification is in the `hints`.
    #[allow(clippy::too_many_arguments)]
    async fn notify(
        &mut self,
        app_name: &str,
        replaces: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<String>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
        #[zbus(header)] header: Header<'_>,
    ) -> u32 {
        let id = match replaces {
            0 => {
                self.last_id = self.last_id.checked_add(1).unwrap_or(1);
                self.last_id
            }
            old => old,
        };
        let sender = header.sender().map(|name| name.to_string());
        let sender = sender.unwrap_or_default();
        self.senders.lock().unwrap().insert(sender.clone());

        let app = find_app(&text(&hints, "desktop-entry"), app_name, app_icon);
        let (buttons, opens) = read_actions(actions);
        let notice = Notice {
            id,
            title: one_line(summary),
            text: plain_text(body),
            picture: read_picture(&hints, app_icon, &app).map(Arc::new),
            large: false,
            file: None,
            app,
            buttons,
            opens,
            urgent: matches!(
                hints.get("urgency").map(|value| &**value),
                Some(Value::U8(2) | Value::I32(2) | Value::U32(2))
            ),
            passing: yes(&hints, "transient"),
            resident: yes(&hints, "resident"),
            stays: match expire_timeout {
                0 => Stays::Forever,
                ..0 => Stays::Usual,
                // Long enough to notice it.
                time => Stays::For(Duration::from_millis(time.max(1000) as u64)),
            },
            time: Local::now(),
            sender,
        };
        let message = Message::New(Box::new(notice));
        self.system.send(Event::Notification(message));
        id
    }

    async fn close_notification(&self, id: u32) {
        self.system.send(Event::Notification(Message::Close(id)));
    }

    /// Tells the apps what they can use.
    async fn get_capabilities(&self) -> Vec<&'static str> {
        vec![
            "actions",
            "body",
            // Apps then send "&lt;" for "<". Bold text and such isn't shown.
            "body-markup",
            "icon-static",
            "persistence",
        ]
    }

    /// Name, maker, version, and the version of the rules above.
    async fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("desktop", "desktop", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

/// Some apps send a whole number instead of true.
fn yes(hints: &HashMap<String, OwnedValue>, name: &str) -> bool {
    match hints.get(name).map(|value| &**value) {
        Some(Value::Bool(on)) => *on,
        Some(Value::I32(number)) => *number != 0,
        Some(Value::U8(number)) => *number != 0,
        _ => false,
    }
}

/// Many apps don't tell which ".desktop" file is theirs, only their name.
fn find_app(entry: &str, name: &str, icon: &str) -> App {
    let short = |text: &str| text.chars().take(100).collect::<String>();
    let entry = entry.trim_end_matches(".desktop");
    let app = [entry, name]
        .into_iter()
        .filter(|name| !name.is_empty())
        .find_map(apps::find);
    app.unwrap_or_else(|| {
        let name = one_line(match name {
            "" if entry.is_empty() => t("Unknown app", "Neznámá aplikace"),
            "" => entry,
            name => name,
        });
        let mut app = App::unknown(&short(&name));
        app.icon = short(icon.strip_prefix("file://").unwrap_or(icon));
        app
    })
}

/// They come as key, label, key, label. The key "default" is a click on the
/// notification itself.
fn read_actions(actions: Vec<String>) -> (Vec<Action>, bool) {
    let mut buttons = Vec::new();
    let mut opens = false;
    let mut parts = actions.into_iter();
    while let (Some(key), Some(label)) = (parts.next(), parts.next()) {
        if key == "default" {
            opens = true;
        } else if buttons.len() < 6 && !label.trim().is_empty() {
            let label = one_line(&label);
            buttons.push(Action { key, label });
        }
    }
    (buttons, opens)
}

fn read_picture(hints: &HashMap<String, OwnedValue>, icon: &str, app: &App) -> Option<Pixmap> {
    // The older names are from the first versions of the rules.
    let data = |name| from_data(hints.get(name)?);
    let file = |name| from_file(&text(hints, name));
    data("image-data")
        .or_else(|| data("image_data"))
        .or_else(|| file("image-path"))
        .or_else(|| file("image_path"))
        // Not twice the same picture: the icon of the app is shown anyway.
        .or_else(|| (icon != app.icon && icon != app.id).then(|| from_file(icon))?)
        .or_else(|| data("icon_data"))
}

/// Width, height, bytes per line, with opacity?, bits per color, colors, bytes.
type Raw = (i32, i32, i32, bool, i32, i32, Vec<u8>);

fn from_data(value: &OwnedValue) -> Option<Pixmap> {
    let raw = Raw::try_from(value.try_clone().ok()?).ok()?;
    let (width, height, line, _, 8, colors @ (3 | 4), data) = raw else {
        return None;
    };
    let size = 1..=4096;
    if !size.contains(&width) || !size.contains(&height) || line < width * colors {
        return None;
    }
    let mut picture = Pixmap::new(width as u32, height as u32)?;
    let rows = data.chunks(line as usize);
    if rows.len() < height as usize {
        return None;
    }
    for (pixels, row) in (picture.pixels_mut().chunks_mut(width as usize)).zip(rows) {
        for (pixel, color) in pixels.iter_mut().zip(row.chunks_exact(colors as usize)) {
            let opacity = color.get(3).copied().unwrap_or(255);
            let color = tiny_skia::ColorU8::from_rgba(color[0], color[1], color[2], opacity);
            *pixel = color.premultiply();
        }
    }
    icons::resize(picture, PICTURE)
}

/// Apps send a path, an address like "file:///…", or the name of an icon.
fn from_file(name: &str) -> Option<Pixmap> {
    let path = match name.strip_prefix("file://") {
        Some(address) => PathBuf::from(from_address(address)),
        None => icons::find(name, "hicolor", PICTURE)?,
    };
    // Reading from something else than a file could take forever.
    let info = fs::metadata(&path).ok()?;
    if !info.is_file() || info.len() > 30_000_000 {
        return None;
    }
    icons::load(&path, PICTURE).or_else(|| photo(&path))
}

/// Formats that icons don't have, such as JPEG.
fn photo(file: &Path) -> Option<Pixmap> {
    let reader = image::ImageReader::open(file).ok()?;
    let image = reader.with_guessed_format().ok()?.decode().ok()?;
    let image = image.thumbnail(PICTURE * 2, PICTURE * 2).into_rgba8();
    let mut picture = Pixmap::new(image.width(), image.height())?;
    for (pixel, color) in picture.pixels_mut().iter_mut().zip(image.pixels()) {
        let [red, green, blue, opacity] = color.0;
        *pixel = tiny_skia::ColorU8::from_rgba(red, green, blue, opacity).premultiply();
    }
    icons::resize(picture, PICTURE)
}

/// "%20" means a space, and so on.
fn from_address(address: &str) -> String {
    let mut bytes = Vec::new();
    let mut rest = address.as_bytes();
    while let [first, others @ ..] = rest {
        rest = others;
        let code = (others.get(..2))
            .filter(|_| *first == b'%')
            .and_then(|code| std::str::from_utf8(code).ok())
            .and_then(|code| u8::from_str_radix(code, 16).ok());
        if code.is_some() {
            rest = &others[2..];
        }
        bytes.push(code.unwrap_or(*first));
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

fn one_line(text: &str) -> String {
    let text: String = text.chars().take(300).map(visible).collect();
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Characters that aren't meant to be seen become a space.
fn visible(char: char) -> char {
    if char.is_control() { ' ' } else { char }
}

/// Texts may have a bit of HTML in them, like "<b>Jana</b> &amp; Petr". This
/// leaves only the text. A "<" that belongs to the text, as in "a < b", stays.
fn plain_text(text: &str) -> String {
    let mut result = String::new();
    // Nobody reads more than this in a notification.
    let text: String = text.chars().take(4000).collect();
    let mut rest = text.as_str();
    while let Some(char) = rest.chars().next() {
        let found = match char {
            '<' => tag(rest),
            '&' => entity(rest),
            _ => None,
        };
        let (length, new) = found.unwrap_or((char.len_utf8(), char));
        rest = &rest[length..];
        // Stands for a tag that leaves nothing behind.
        if new != '\0' {
            result.push(new);
        }
    }
    // No empty lines, and no spaces at the ends.
    result
        .lines()
        .map(|line| line.chars().map(visible).collect::<String>())
        .map(|line| line.trim().to_string())
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// The length of the tag that the text starts with, and what to show instead.
fn tag(text: &str) -> Option<(usize, char)> {
    let end = text.find('>')?;
    let inside = text[1..end].trim_matches('/');
    let name = inside.split(|char: char| !char.is_ascii_alphanumeric());
    let name = name.into_iter().next()?.to_ascii_lowercase();
    match name.as_str() {
        "br" | "p" => Some((end + 1, '\n')),
        "a" | "b" | "i" | "u" | "s" | "tt" | "em" | "img" | "big" | "sub" | "sup" | "code"
        | "font" | "span" | "small" | "strong" => Some((end + 1, '\0')),
        _ => None,
    }
}

/// The length of a code like "&amp;" at the start, and its character.
fn entity(text: &str) -> Option<(usize, char)> {
    let end = text.find(';').filter(|end| *end <= 10)?;
    let code = &text[1..end];
    let char = match code {
        "amp" => '&',
        "lt" => '<',
        "gt" => '>',
        "quot" => '"',
        "apos" => '\'',
        "nbsp" => ' ',
        _ => {
            let number = code.strip_prefix('#')?;
            let number = match number.strip_prefix(['x', 'X']) {
                Some(number) => u32::from_str_radix(number, 16),
                None => number.parse(),
            };
            char::from_u32(number.ok()?).filter(|char| *char != '\0')?
        }
    };
    Some((end + 1, char))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texts() {
        let tests = [
            ("<b>Jana</b> &amp; Petr", "Jana & Petr"),
            ("a < b, 5 > 3 & done", "a < b, 5 > 3 & done"),
            ("&lt;b&gt; stays", "<b> stays"),
            ("I <3 you", "I <3 you"),
            ("<a href=\"https://a.b/c\">link</a>", "link"),
            ("one<br/>two\n\n\n three ", "one\ntwo\nthree"),
            ("&#39;hi&#x27; &bad; &#0;", "'hi' &bad; &#0;"),
            ("bell\u{7}\there", "bell  here"),
            ("cut <b", "cut <b"),
            ("", ""),
        ];
        for (text, plain) in tests {
            assert_eq!(plain_text(text), plain);
        }
        assert_eq!(one_line(" two\nlines "), "two lines");
        assert_eq!(from_address("/a%20b/%C4%8D%zz%"), "/a b/č%zz%");
    }

    #[test]
    fn actions() {
        let list = ["default", "Open", "reply", "Reply", "x", " ", "odd"];
        let (buttons, opens) = read_actions(list.map(String::from).to_vec());
        assert!(opens);
        assert_eq!(buttons.len(), 1);
        assert_eq!(buttons[0].key, "reply");
    }

    #[test]
    fn pictures() {
        let picture = |raw: Raw| from_data(&Value::from(raw).try_to_owned().unwrap());
        // Two red pixels in each line, then two bytes that belong to nothing.
        let line = [255, 0, 0, 255, 0, 0, 9, 9];
        let good = picture((2, 2, 8, false, 8, 3, line.repeat(2))).unwrap();
        assert_eq!((good.width(), good.height()), (PICTURE, PICTURE));
        let middle = good.pixel(PICTURE / 2, PICTURE / 2).unwrap();
        assert_eq!(
            (middle.red(), middle.green(), middle.alpha()),
            (255, 0, 255)
        );
        // These numbers don't fit together.
        assert!(picture((2, 9, 8, false, 8, 3, line.repeat(2))).is_none());
        assert!(picture((2, 2, 1, false, 8, 3, line.repeat(2))).is_none());
        assert!(picture((-2, 2, 8, false, 8, 3, line.repeat(2))).is_none());
        assert!(picture((9999, 9999, 39996, true, 8, 4, vec![0; 8])).is_none());
    }
}
