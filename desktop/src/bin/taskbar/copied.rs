// SPDX-License-Identifier: GPL-3.0-only

//! What was copied before, for Super+V.
//!
//! The window manager tells about everything that is copied, in any program.
//! Texts are kept in memory only, and what a password manager copies isn't
//! kept at all.

use std::{
    io::{Read, Write},
    sync::Mutex,
    thread,
};

use desktop::{
    canvas::Rect,
    lang::t,
    ui::{Align, TEXT, Ui},
};
use rustix::{
    fs::OFlags,
    pipe::{PipeFlags, pipe_with},
};
use smithay_client_toolkit::reexports::{
    calloop::channel::Sender,
    client::{
        Connection, Dispatch, Proxy, QueueHandle, event_created_child, globals::GlobalList,
        protocol::wl_seat::WlSeat,
    },
    protocols::ext::data_control::v1::client::{
        ext_data_control_device_v1::{self as device, ExtDataControlDeviceV1 as Device},
        ext_data_control_manager_v1::{self as manager, ExtDataControlManagerV1 as Manager},
        ext_data_control_offer_v1::{self as offer, ExtDataControlOfferV1 as Offer},
        ext_data_control_source_v1::{self as source, ExtDataControlSourceV1 as Source},
    },
};

use crate::{Taskbar, popups::LINE};

/// The names of plain text, the best ones first.
const TEXTS: [&str; 5] = [
    "text/plain;charset=utf-8",
    "text/plain;charset=UTF-8",
    "UTF8_STRING",
    "text/plain",
    "STRING",
];
/// Password managers add this to what they copy.
const SECRET: &str = "x-kde-passwordManagerHint";
/// Copied files also have a text. They are something else.
const FILES: [&str; 2] = ["text/uri-list", "x-special/gnome-copied-files"];
/// Longer texts aren't kept.
const MOST: usize = 1 << 20;
/// How much of a text is shown.
const SHOWN: usize = 200;

type Kinds = Mutex<Vec<String>>;

pub struct Copied {
    manager: Option<Manager>,
    device: Option<Device>,
    offer: Option<Offer>,
    /// What was taken from the list again, and the text of it.
    source: Option<(Source, String)>,
    /// The newest comes first.
    texts: Vec<String>,
    /// Texts that other programs copied arrive here.
    arrived: Sender<String>,
}

impl Copied {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Taskbar>, arrived: Sender<String>) -> Self {
        Copied {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            device: None,
            offer: None,
            source: None,
            texts: Vec::new(),
            arrived,
        }
    }

    pub fn add_seat(&mut self, qh: &QueueHandle<Taskbar>, seat: &WlSeat) {
        if self.device.is_none() {
            let manager = self.manager.as_ref();
            self.device = manager.map(|manager| manager.get_data_device(seat, qh, ()));
        }
    }

    pub fn add(&mut self, text: String, keep: usize) {
        if text.trim().is_empty() {
            return;
        }
        self.texts.retain(|other| *other != text);
        self.texts.insert(0, text);
        self.texts.truncate(keep.max(1));
    }

    pub fn clear(&mut self) {
        self.texts.clear();
    }

    /// Another program copied something. Reading it takes a moment, so a thread
    /// does that.
    fn read(&self, offer: &Offer) {
        let Some(kind) = (offer.data::<Kinds>()).and_then(|kinds| wanted(&kinds.lock().unwrap()))
        else {
            return;
        };
        let (from, to) = match pipe_with(PipeFlags::CLOEXEC) {
            Ok(ends) => ends,
            Err(err) => return eprintln!("Couldn't read what was copied: {err}"),
        };
        offer.receive(kind.into(), std::os::fd::AsFd::as_fd(&to));
        let arrived = self.arrived.clone();
        thread::spawn(move || {
            // The other program has its own copy of this end.
            let mut text = Vec::new();
            let file = std::fs::File::from(from);
            if file.take(MOST as u64 + 1).read_to_end(&mut text).is_ok()
                && text.len() <= MOST
                && let Ok(text) = String::from_utf8(text)
            {
                let _ = arrived.send(text);
            }
        });
    }
}

/// In which format to read it, if it should be kept.
fn wanted(kinds: &[String]) -> Option<&'static str> {
    let has = |name: &str| kinds.iter().any(|kind| kind == name);
    if has(SECRET) || FILES.into_iter().any(has) {
        return None;
    }
    TEXTS.into_iter().find(|kind| has(kind))
}

/// The start of a text, on one line.
fn preview(text: &str) -> String {
    let words = text.split_whitespace();
    let mut line = String::new();
    for word in words {
        if !line.is_empty() {
            line.push(' ');
        }
        line.extend(word.chars().take(SHOWN));
        if line.len() > SHOWN {
            break;
        }
    }
    line
}

impl Taskbar {
    pub fn text_copied(&mut self, text: String) {
        if self.config.copied.on {
            self.copied.add(text, self.config.copied.keep);
        }
    }

    fn copy_again(&mut self, index: usize) {
        if index >= self.copied.texts.len() {
            return;
        }
        let text = self.copied.texts.remove(index);
        if let (Some(manager), Some(device)) = (&self.copied.manager, &self.copied.device) {
            let source = manager.create_data_source(&self.qh, ());
            for kind in TEXTS {
                source.offer(kind.into());
            }
            device.set_selection(Some(&source));
            if let Some((old, _)) = self.copied.source.replace((source, text.clone())) {
                old.destroy();
            }
        }
        self.copied.texts.insert(0, text);
    }

    pub fn draw_copied(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let title = Rect::new(panel.x + 16.0, panel.y + 10.0, panel.w - 32.0, 32.0);
        ui.text(
            title,
            Align::Left,
            ui.bold(TEXT),
            t("Clipboard", "Schránka"),
        );
        let mut y = title.bottom() + 6.0;
        if self.copied.texts.is_empty() {
            let text = match (self.config.copied.on, self.copied.device.is_some()) {
                (_, false) => t(
                    "This window manager doesn't tell what was copied.",
                    "Tento správce oken neřekne, co se zkopírovalo.",
                ),
                (false, _) => t(
                    "The clipboard history is turned off.",
                    "Historie schránky je vypnutá.",
                ),
                _ => t(
                    "Texts that you copy show up here, so you can paste them again.",
                    "Tady se objeví texty, které zkopírujete. Můžete je pak vložit znovu.",
                ),
            };
            let height = ui.paragraph(title.x, y, title.w, ui.dim(TEXT), text);
            y += height + 10.0;
            let label = t("Clipboard settings", "Nastavení schránky");
            return self.settings_line(ui, panel, y, label, "clipboard");
        }
        let clear = t("Clear all", "Vymazat vše");
        let width = ui.text_width(clear, ui.style(TEXT)) + 24.0;
        let button = Rect::new(title.right() - width + 8.0, title.y, width, title.h);
        if ui.line("clear", button, None, clear, false).left() {
            self.copied.clear();
            ui.memory.again = true;
        }

        let row_height = LINE + 4.0;
        let all = self.copied.texts.len() as f32 * row_height;
        let shown = all.min((ui.size().1 - 120.0).clamp(row_height, 10.0 * row_height));
        let area = Rect::new(panel.x, y, panel.w, shown);
        let mut row_y = ui.begin_scroll("copied", area);
        let (mut chosen, mut removed) = (None, None);
        for (index, text) in self.copied.texts.iter().enumerate() {
            let row = Rect::new(panel.x + 6.0, row_y, panel.w - 12.0, row_height);
            let cross = Rect::new(row.right() - 32.0, row.y + 5.0, 28.0, 28.0);
            // The cross is on top of the line, so it has to be asked first.
            if ui.icon_button(("forget", index), cross, "close") {
                removed = Some(index);
            }
            let label = Rect::new(row.x, row.y, row.w - 36.0, row.h);
            let line = ui.line(("copied", index), label, None, &preview(text), false);
            if line.left() {
                chosen = Some(index);
            }
            row_y += row_height;
        }
        ui.end_scroll(row_y);
        y += shown;
        if let Some(index) = removed {
            self.copied.texts.remove(index);
            ui.memory.again = true;
        } else if let Some(index) = chosen {
            self.copy_again(index);
            self.close_popup();
        }
        let help = t(
            "Click a text, then paste it with Ctrl+V.",
            "Klikněte na text a vložte ho pomocí Ctrl+V.",
        );
        let help_area = Rect::new(title.x, y + 4.0, title.w, 28.0);
        ui.text(help_area, Align::Left, ui.dim(desktop::ui::SMALL), help);
        help_area.bottom() + 8.0
    }
}

impl Dispatch<Manager, ()> for Taskbar {
    fn event(
        _: &mut Self,
        _: &Manager,
        _: manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<Device, ()> for Taskbar {
    fn event(
        taskbar: &mut Self,
        _: &Device,
        event: device::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let copied = &mut taskbar.copied;
        match event {
            device::Event::Selection { id } => {
                if let Some(old) = copied.offer.take() {
                    old.destroy();
                }
                // Our own text is in the list already.
                if let Some(offer) = &id
                    && taskbar.config.copied.on
                    && copied.source.is_none()
                {
                    copied.read(offer);
                }
                copied.offer = id;
            }
            device::Event::PrimarySelection { id: Some(offer) } => offer.destroy(),
            device::Event::Finished => {
                if let Some(device) = copied.device.take() {
                    device.destroy();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Taskbar, Device, [
        device::EVT_DATA_OFFER_OPCODE => (Offer, Kinds::default()),
    ]);
}

impl Dispatch<Offer, Kinds> for Taskbar {
    fn event(
        _: &mut Self,
        _: &Offer,
        event: offer::Event,
        kinds: &Kinds,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let offer::Event::Offer { mime_type } = event {
            kinds.lock().unwrap().push(mime_type);
        }
    }
}

impl Dispatch<Source, ()> for Taskbar {
    fn event(
        taskbar: &mut Self,
        source: &Source,
        event: source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let copied = &mut taskbar.copied;
        let ours = (copied.source.as_ref()).filter(|(ours, _)| ours == source);
        match event {
            source::Event::Send { fd, .. } => {
                let Some((_, text)) = ours else {
                    return;
                };
                let text = text.clone();
                thread::spawn(move || {
                    // Some programs give us a pipe that doesn't wait.
                    if let Ok(flags) = rustix::fs::fcntl_getfl(&fd) {
                        let _ = rustix::fs::fcntl_setfl(&fd, flags - OFlags::NONBLOCK);
                    }
                    // The other end may close early, that's its decision.
                    let _ = std::fs::File::from(fd).write_all(text.as_bytes());
                });
            }
            source::Event::Cancelled => {
                if ours.is_some() {
                    copied.source = None;
                }
                source.destroy();
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use smithay_client_toolkit::reexports::calloop::channel::channel;

    use super::*;

    #[test]
    fn passwords_and_files_are_not_kept() {
        let kinds = |names: &[&str]| {
            names
                .iter()
                .map(|name| name.to_string())
                .collect::<Vec<_>>()
        };
        let text = kinds(&["STRING", "text/plain;charset=utf-8"]);
        assert_eq!(wanted(&text), Some("text/plain;charset=utf-8"));
        assert_eq!(wanted(&kinds(&["text/plain", SECRET])), None);
        assert_eq!(wanted(&kinds(&["text/uri-list", "text/plain"])), None);
        assert_eq!(wanted(&kinds(&["image/png"])), None);
    }

    #[test]
    fn the_newest_comes_first_and_once() {
        let mut copied = Copied {
            manager: None,
            device: None,
            offer: None,
            source: None,
            texts: Vec::new(),
            arrived: channel().0,
        };
        for text in ["a", "b", " \n", "c", "a", "d"] {
            copied.add(text.into(), 3);
        }
        assert_eq!(copied.texts, ["d", "a", "c"]);
        copied.clear();
        assert!(copied.texts.is_empty());
    }

    #[test]
    fn previews_are_one_short_line() {
        assert_eq!(preview("  let a =\n\t1;\n"), "let a = 1;");
        assert!(preview(&"ž".repeat(1 << 20)).chars().count() <= SHOWN + 1);
        assert!(preview(&"word ".repeat(1 << 18)).len() < SHOWN + 10);
    }
}
