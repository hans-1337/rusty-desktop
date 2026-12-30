// SPDX-License-Identifier: GPL-3.0-only

//! The part of the page "About" that looks for a newer version of the desktop.

use std::thread;

use desktop::{
    config::Updates,
    lang::{self, t},
    ui::{Kind, Ui},
    updates::{self, Version},
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;

use crate::{Loaded, rows::Rows};

/// What is known about newer versions.
#[derive(Clone, Debug, Default)]
pub enum Search {
    #[default]
    NotYet,
    Looking,
    Newest,
    Newer(Version),
    Failed,
}

impl Search {
    fn text(&self) -> String {
        let own = env!("CARGO_PKG_VERSION");
        let text = match self {
            Search::NotYet => return format!("{} {own}", t("You have version", "Máte verzi")),
            Search::Looking => t("One moment…", "Okamžik…"),
            Search::Newest => t("You have the newest version", "Máte nejnovější verzi"),
            Search::Newer(version) => {
                return match lang::is_czech() {
                    true => format!("Vyšla verze {version}, máte {own}"),
                    false => format!("Version {version} is there, you have {own}"),
                };
            }
            Search::Failed => t(
                "That didn't work. Is the internet connected?",
                "Nepovedlo se to. Je připojený internet?",
            ),
        };
        text.into()
    }
}

pub fn rows(
    ui: &mut Ui,
    rows: &mut Rows,
    settings: &mut Updates,
    search: &mut Search,
    sender: &Sender<Loaded>,
) {
    rows.title(ui, t("Updates of the desktop", "Aktualizace prostředí"));
    // Not one that somebody has just built to try it out.
    if !updates::is_installed() {
        let text = t(
            "This one isn't installed, so it can't be updated.",
            "Tohle není nainstalované, takže to nejde aktualizovat.",
        );
        return rows.text(ui, text);
    }
    let text = search.text();
    match search {
        Search::Newer(version) => {
            let buttons = [
                (t("What's new", "Co je nového"), Kind::Normal),
                (t("Update", "Aktualizovat"), Kind::Accent),
            ];
            match rows.buttons(ui, &text, &buttons) {
                Some(0) => version.show_page(),
                Some(_) => updates::install(),
                None => {}
            }
        }
        _ => {
            let label = t("Look now", "Zkontrolovat");
            let looking = matches!(search, Search::Looking);
            if rows.button(ui, &text, "", label) && !looking {
                *search = Search::Looking;
                look(sender.clone());
            }
        }
    }
    let text = t(
        "Look for updates at startup",
        "Hledat aktualizace po spuštění",
    );
    let help = t(
        "Asks GitHub for the newest version. Nothing is installed without you.",
        "Zeptá se GitHubu na nejnovější verzi. Nic se nenainstaluje bez vás.",
    );
    rows.switch(ui, text, help, &mut settings.look_at_startup);
}

fn look(sender: Sender<Loaded>) {
    thread::spawn(move || {
        let search = match updates::look() {
            Ok(Some(version)) => Search::Newer(version),
            Ok(None) => Search::Newest,
            Err(err) => {
                eprintln!("Couldn't look for updates: {err:#}");
                Search::Failed
            }
        };
        let _ = sender.send(Loaded::Update(search));
    });
}
