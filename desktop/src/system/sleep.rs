// SPDX-License-Identifier: GPL-3.0-only

//! Before the computer goes to sleep, there has to be time to lock the screen.
//! systemd waits as long as somebody holds a "delay", but five seconds at most.

use std::thread;

use zbus::{
    MatchRule,
    blocking::{Connection, MessageIterator},
    message::Type,
    zvariant::{OwnedFd, OwnedObjectPath},
};

use super::{Event, System};

const LOGIND: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";

pub enum News {
    /// The computer sleeps as soon as this is dropped.
    Soon(Option<OwnedFd>),
    /// Somebody ran `loginctl lock-session`.
    Lock,
}

pub(super) fn watch(system: System) {
    thread::spawn(move || {
        if let Err(err) = listen(&system) {
            eprintln!("The screen won't be locked before sleep: {err}");
        }
    });
}

fn listen(system: &System) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let session = session(&bus);
    let rule = MatchRule::builder()
        .msg_type(Type::Signal)
        .sender(LOGIND)?
        .build();
    // Its own connection, so that waiting messages can't block our questions.
    let messages = MessageIterator::for_match_rule(rule, &Connection::system()?, None)?;
    let mut delay = take_delay(&bus);
    for message in messages.flatten() {
        let header = message.header();
        match header.member().map(|name| name.as_str()) {
            Some("PrepareForSleep") => match message.body().deserialize::<bool>() {
                Ok(true) => system.send(Event::Sleep(News::Soon(delay.take()))),
                _ => delay = take_delay(&bus),
            },
            Some("Lock") if header.path().map(|path| path.as_str()) == session.as_deref() => {
                system.send(Event::Sleep(News::Lock));
            }
            _ => {}
        }
    }
    Ok(())
}

fn session(bus: &Connection) -> Option<String> {
    let id = std::env::var("XDG_SESSION_ID").ok()?;
    let reply = bus.call_method(Some(LOGIND), PATH, Some(MANAGER), "GetSession", &id);
    let path: OwnedObjectPath = reply.ok()?.body().deserialize().ok()?;
    Some(path.to_string())
}

fn take_delay(bus: &Connection) -> Option<OwnedFd> {
    let request = ("sleep", "Rusty Desktop", "Lock the screen", "delay");
    let reply = bus.call_method(Some(LOGIND), PATH, Some(MANAGER), "Inhibit", &request);
    match reply.and_then(|reply| reply.body().deserialize()) {
        Ok(delay) => Some(delay),
        Err(err) => {
            eprintln!("The computer may sleep before the screen is locked: {err}");
            None
        }
    }
}

/// Whether a program wants the computer to stay awake, like `systemd-inhibit`.
pub fn is_forbidden() -> bool {
    let Ok(bus) = Connection::system() else {
        return false;
    };
    let all = super::properties(&bus, LOGIND, PATH, MANAGER).unwrap_or_default();
    let blocked = super::text(&all, "BlockInhibited");
    blocked
        .split(':')
        .any(|what| what == "idle" || what == "sleep")
}
