// SPDX-License-Identifier: GPL-3.0-only

//! The page for the files on the desktop, and the menu of a right click on it.

use desktop::{
    config::{Action, DesktopMenu, MenuItem},
    lang::t,
    menus::{action_name, is_available},
    modules::Module,
    ui::Ui,
};

use crate::{Settings, pages::list_buttons, rows::Rows};

impl Settings {
    pub fn desktop_menu_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let icons = &mut self.config.desktop_icons;
        rows.title(ui, t("Icons", "Ikony"));
        let text = t("Files and folders", "Soubory a složky");
        let help = t(
            "Shows what is in the folder of the desktop",
            "Zobrazí obsah složky plochy",
        );
        rows.switch(ui, text, help, &mut icons.on);
        let icons_on = icons.on;
        if icons_on {
            let text = t("Icon size", "Velikost ikon");
            rows.slider(ui, text, (24.0, 96.0), 4.0, &mut icons.size);
        }
        rows.title(ui, t("Right-click menu", "Nabídka pravého tlačítka"));
        // The icons have their own window, which also opens the menu.
        if !icons_on && self.is_replaced(ui, rows, Module::Wallpaper) {
            return;
        }
        let dark = self.config.look.dark;
        let menu = &mut self.config.desktop_menu;
        let text = t("Menu on the desktop", "Nabídka na ploše");
        let help = t(
            "Opens with a right click on the wallpaper",
            "Otevře se pravým tlačítkem na tapetě",
        );
        rows.switch(ui, text, help, &mut menu.on);
        if !menu.on {
            return;
        }

        rows.title(ui, t("What is in it", "Co v ní je"));
        let count = menu.items.len();
        let mut change = None;
        for (index, item) in menu.items.iter().enumerate() {
            let missing = !is_available(item, &self.config.modules, icons_on);
            let (name, mut help) = match item {
                MenuItem::Action(action) => (action_name(*action, dark), ""),
                MenuItem::App { app } => {
                    let known = self.apps.iter().find(|known| known.id == *app);
                    (known.map_or(app.as_str(), |app| &app.name), "")
                }
                MenuItem::Command { name, command } => (name.as_str(), command.as_str()),
            };
            if missing {
                help = match item {
                    MenuItem::Action(Action::NewFolder | Action::NewFile | Action::SortIcons) => {
                        t("Hidden: the icons are off", "Skryté: ikony jsou vypnuté")
                    }
                    _ => t(
                        "Hidden: no program for it is installed",
                        "Skryté: chybí na to program",
                    ),
                };
            }
            let area = rows.row(ui, name, help, 100.0);
            change = change.or(list_buttons(ui, "menu", area, index, count));
        }
        if let Some(change) = change {
            change.apply(&mut menu.items);
            ui.memory.again = true;
        }

        rows.title(ui, t("Add", "Přidat"));
        let unused: Vec<Action> = (Action::ALL.into_iter())
            .filter(|action| {
                *action == Action::Line || !menu.items.contains(&MenuItem::Action(*action))
            })
            .collect();
        let mut labels = vec![t("Choose…", "Vyberte…").to_string()];
        labels.extend(
            unused
                .iter()
                .map(|action| action_name(*action, dark).into()),
        );
        let mut chosen = 0;
        if rows.select(ui, t("An item", "Položku"), &labels, &mut chosen) && chosen > 0 {
            menu.items.push(MenuItem::Action(unused[chosen - 1]));
            ui.memory.again = true;
        }
        let name = t("A command: its name", "Příkaz: jeho název");
        let hint = t("Update", "Aktualizovat");
        rows.input(ui, name, "", hint, &mut self.texts.menu_name, false);
        let text = t("What it runs", "Co spustí");
        let help = t("Press Enter to add it", "Přidáte ho klávesou Enter");
        let hint = "kitty sudo pacman -Syu";
        if rows.field(ui, text, help, hint, &mut self.texts.menu_command) {
            let command = std::mem::take(&mut self.texts.menu_command);
            let command = command.trim().to_string();
            let name = std::mem::take(&mut self.texts.menu_name);
            let name = match name.trim() {
                "" => command.clone(),
                name => name.into(),
            };
            menu.items.push(MenuItem::Command { name, command });
            ui.memory.again = true;
        }
        let more: Vec<(String, String)> = (self.apps.iter())
            .filter(|app| {
                let item = MenuItem::App {
                    app: app.id.clone(),
                };
                !menu.items.contains(&item)
            })
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
        let hint = t(
            "Add an app: type its name",
            "Přidat aplikaci: napište její název",
        );
        if let Some(app) = rows.search(ui, &mut self.texts.search, hint, &more) {
            menu.items.push(MenuItem::App { app });
        }

        rows.close(ui);
        let text = t("Start over", "Začít znovu");
        if rows.button(ui, text, "", t("Reset the menu", "Obnovit nabídku")) {
            self.config.desktop_menu = DesktopMenu::default();
        }
    }
}
