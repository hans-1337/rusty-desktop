// SPDX-License-Identifier: GPL-3.0-only

//! The pages about apps: which one opens what, and which ones start by
//! themselves.

use std::thread;

use desktop::{
    apps::App,
    defaults::{self, Purpose},
    lang::t,
    startup,
    ui::{Kind, Ui},
};

use crate::{Loaded, Settings, rows::Rows};

impl Settings {
    /// Both take a moment, so a thread does it.
    pub fn read_defaults(&self) {
        let sender = self.sender.clone();
        thread::spawn(move || sender.send(Loaded::Defaults(defaults::read())));
    }

    pub fn read_startup(&self) {
        let sender = self.sender.clone();
        thread::spawn(move || sender.send(Loaded::Startup(startup::read())));
    }

    pub fn defaults_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let text = t(
            "These apps open when you click a file or a link.",
            "Tyto aplikace se otevřou, když kliknete na soubor nebo odkaz.",
        );
        rows.text(ui, text);
        if self.lists.defaults.is_empty() || self.apps.is_empty() {
            return rows.text(ui, t("Looking for apps…", "Hledám aplikace…"));
        }
        let mut new = None;
        for (purpose, current) in &self.lists.defaults {
            let fitting: Vec<&App> = (self.apps.iter())
                .filter(|app| purpose.fits(app) || app.id == *current)
                .collect();
            if fitting.is_empty() {
                let text = t(
                    "No app for it is installed",
                    "Žádná aplikace není nainstalovaná",
                );
                rows.row(ui, purpose.name(), text, 0.0);
                continue;
            }
            let mut labels: Vec<String> = fitting.iter().map(|app| app.name.clone()).collect();
            let mut chosen = fitting.iter().position(|app| app.id == *current);
            if chosen.is_none() {
                labels.push(t("Not chosen", "Nevybráno").into());
                chosen = Some(labels.len() - 1);
            }
            let mut chosen = chosen.unwrap_or(0);
            if rows.select(ui, purpose.name(), &labels, &mut chosen)
                && let Some(app) = fitting.get(chosen)
            {
                new = Some((*purpose, app.id.clone()));
            }
        }
        if let Some((purpose, app)) = new {
            self.choose_default(purpose, app);
            ui.memory.again = true;
        }
    }

    fn choose_default(&mut self, purpose: Purpose, app: String) {
        if let Err(err) = defaults::choose(purpose, &app) {
            let text = t("Couldn't save it", "Nepodařilo se to uložit");
            self.status.error = Some(format!("{text}: {err}"));
            return;
        }
        self.status.error = None;
        for (other, current) in &mut self.lists.defaults {
            if *other == purpose {
                current.clone_from(&app);
            }
        }
    }

    pub fn startup_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let text = t(
            "These apps start after you log in. The fewer there are, the sooner the computer is \
             ready.",
            "Tyto aplikace se spustí po přihlášení. Čím méně jich je, tím dřív je počítač \
             připravený.",
        );
        rows.text(ui, text);
        let mut result = Ok(());
        let mut changed = false;
        for entry in &self.lists.startup {
            let mut app = App::unknown(entry.file.trim_end_matches(".desktop"));
            app.name.clone_from(&entry.name);
            app.icon.clone_from(&entry.icon);
            let help = match entry.is_system {
                true => t("Installed for everybody", "Nainstalováno pro všechny"),
                false => entry.command.as_str(),
            };
            let area = rows.app_row(ui, &app, help, if entry.is_system { 40.0 } else { 76.0 });
            let mut on = entry.on;
            let (_, middle) = area.middle();
            if ui.switch(("startup", &entry.file), area.right(), middle, &mut on) {
                result = startup::switch(entry, on);
                changed = true;
            }
            if !entry.is_system {
                let cross = desktop::canvas::Rect::new(area.x, middle - 14.0, 28.0, 28.0);
                if ui.icon_button(("no startup", &entry.file), cross, "close") {
                    result = startup::remove(entry);
                    changed = true;
                }
            }
        }
        let known = |app: &App| {
            let file = format!("{}.desktop", app.id);
            self.lists.startup.iter().any(|entry| entry.file == file)
        };
        let more: Vec<(String, String)> = (self.apps.iter())
            .filter(|app| !known(app) && app.id != desktop::apps::SETTINGS_ID)
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
        let hint = t(
            "Add an app: type its name",
            "Přidat aplikaci: napište její název",
        );
        if let Some(id) = rows.search(ui, &mut self.texts.search, hint, &more)
            && let Some(app) = self.apps.iter().find(|app| app.id == id)
        {
            result = startup::add(app);
            changed = true;
        }
        if changed {
            self.status.error = result.err().map(|err| {
                let text = t("Couldn't save it", "Nepodařilo se to uložit");
                format!("{text}: {err}")
            });
            self.read_startup();
            ui.memory.again = true;
        }
        self.also_start(ui, rows);
    }

    /// For programs without a file of their own.
    fn also_start(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Commands", "Příkazy"));
        let mut removed = None;
        for (index, command) in self.config.modules.also_start.iter().enumerate() {
            let button = [(t("Remove", "Odebrat"), Kind::Normal)];
            if rows.buttons(ui, command, &button).is_some() {
                removed = Some(index);
            }
        }
        if let Some(index) = removed {
            self.config.modules.also_start.remove(index);
            ui.memory.again = true;
        }
        let text = t("Add a command", "Přidat příkaz");
        let help = t("Press Enter to add it", "Přidáte ho klávesou Enter");
        if rows.field(ui, text, help, "nm-applet", &mut self.texts.also_start) {
            let command = std::mem::take(&mut self.texts.also_start);
            let command = command.trim().to_string();
            let list = &mut self.config.modules.also_start;
            if !list.contains(&command) {
                list.push(command);
            }
            ui.memory.again = true;
        }
    }
}
