// SPDX-License-Identifier: GPL-3.0-only

//! Tells after logging in when there is a newer version of the desktop.

use std::{thread, time::Duration};

use anyhow::Result;
use chrono::Local;
use desktop::{
    apps::App,
    lang::{self, t},
    system::notifications::{self, Action, Message, Notice, Stays},
    updates::{self, Version},
};
use smithay_client_toolkit::reexports::calloop::{
    LoopHandle,
    channel::{Event as ChannelEvent, channel},
};

use crate::Taskbar;

/// Those of apps count up from one, and screenshots count down from below this.
const NOTICE: u32 = u32::MAX;
/// Longer than others: right after logging in, it is easy to miss.
const ON_SCREEN: Duration = Duration::from_secs(30);

/// Looks in the background, so nothing has to wait for it.
pub fn look(events: &LoopHandle<'static, Taskbar>) -> Result<()> {
    let (sender, found) = channel();
    events
        .insert_source(found, |event, _, taskbar| {
            if let ChannelEvent::Msg(version) = event {
                taskbar.update_found(version);
            }
        })
        .map_err(|err| err.error)?;
    thread::spawn(move || {
        if let Some(version) = updates::look_at_startup() {
            let _ = sender.send(version);
        }
    });
    Ok(())
}

impl Taskbar {
    fn update_found(&mut self, version: Version) {
        let title = t("An update is ready", "Je tu aktualizace");
        let text = match lang::is_czech() {
            true => format!("Vyšla nová verze prostředí Rusty Desktop: {version}"),
            false => format!("There is a new version of Rusty Desktop: {version}"),
        };
        if self.notices.taken {
            // Another program shows the notifications, and it can't start our
            // update. The page "About" in Settings can.
            thread::spawn(move || {
                if let Err(err) = notifications::send(title, &text) {
                    eprintln!("Couldn't tell about the update to {version}: {err}");
                }
            });
            return;
        }
        self.update = Some(version);
        let mut app = App::unknown("rusty-desktop-update");
        app.name = "Rusty Desktop".into();
        app.icon = "system-software-update".into();
        let button = |key: &str, label: &str| Action {
            key: key.into(),
            label: label.into(),
        };
        let notice = Notice {
            id: NOTICE,
            app,
            title: title.into(),
            text,
            picture: None,
            large: false,
            file: None,
            buttons: vec![
                button("update", t("Update", "Aktualizovat")),
                button("news", t("What's new", "Co je nového")),
            ],
            // Only the buttons do something. A click somewhere else could be a
            // mistake, so it opens the page with the changes.
            opens: true,
            urgent: false,
            passing: false,
            resident: false,
            stays: Stays::For(ON_SCREEN),
            time: Local::now(),
            sender: String::new(),
        };
        self.notice_message(Message::New(Box::new(notice)));
    }

    /// Returns if the notification was the one about an update.
    pub fn use_update_notice(&self, notice: &Notice, key: &str) -> bool {
        let Some(version) = self.update.filter(|_| notice.id == NOTICE) else {
            return false;
        };
        match key {
            "update" => updates::install(),
            _ => version.show_page(),
        }
        true
    }
}
