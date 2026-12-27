// SPDX-License-Identifier: GPL-3.0-only

//! The page to replace parts of the desktop by other programs.

use desktop::{
    config::Choice,
    lang::t,
    modules::{Module, installed},
    ui::{Kind, Ui},
};

use crate::{Settings, pages::Page, rows::Rows};

/// What stands below the name of a module.
fn help(module: Module, choice: &Choice) -> String {
    if let Choice::Run(command) = choice
        && !installed(command)
    {
        let program = command.split_whitespace().next().unwrap_or_default();
        return format!("{program} {}", t("isn't installed", "není nainstalovaný"));
    }
    let missing: Vec<_> = (module.known().iter())
        .filter(|known| !known.is_installed())
        .map(|known| known.name)
        .take(3)
        .collect();
    if missing.is_empty() {
        return String::new();
    }
    let text = t("You could install", "Můžete doinstalovat");
    format!("{text} {}", missing.join(", "))
}

impl Settings {
    pub fn modules_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let text = t(
            "Every part of this desktop can be replaced by another program. If that one doesn't \
             work, the built-in one comes back.",
            "Každou část prostředí může nahradit jiný program. Pokud nefunguje, vrátí se \
             vestavěná verze.",
        );
        rows.text(ui, text);
        for module in Module::ALL {
            self.module(ui, rows, module);
        }

        rows.title(ui, t("Start with the desktop", "Spouštět s prostředím"));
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
        let text = t("Add a program", "Přidat program");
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

    fn module(&mut self, ui: &mut Ui, rows: &mut Rows, module: Module) {
        let choice = module.choice_mut(&mut self.config.modules);
        let first = match module.is_built_in() {
            true => t("Built-in", "Vestavěná verze").to_string(),
            false => {
                let found = module.known().iter().find(|known| known.is_installed());
                let name = found.map_or(t("none", "žádný"), |known| known.name);
                format!("{} ({name})", t("Automatic", "Automaticky"))
            }
        };
        let mut options = vec![(first, Choice::Default)];
        for known in module.known().iter().filter(|known| known.is_installed()) {
            options.push((known.name.into(), Choice::Run(known.command.into())));
        }
        if options.iter().all(|(_, option)| option != choice)
            && let Choice::Run(command) = &*choice
        {
            options.push((command.clone(), choice.clone()));
        }
        // Without it, a key would do nothing. That needs no choice.
        if module.is_built_in() && module != Module::Start || module == Module::Passwords {
            options.push((t("Off", "Vypnuto").into(), Choice::Off));
        }

        let current = options.iter().position(|(_, option)| option == choice);
        let mut labels: Vec<_> = options.iter().map(|(label, _)| label.clone()).collect();
        labels.push(t("Another command…", "Jiný příkaz…").into());
        let own = labels.len() - 1;
        let typing = self.own_command == Some(module);
        let mut chosen = if typing { own } else { current.unwrap_or(0) };
        if rows.select_with(
            ui,
            module.name(),
            &help(module, choice),
            &labels,
            &mut chosen,
        ) {
            if let Some((_, option)) = options.into_iter().nth(chosen) {
                *choice = option;
                self.own_command = None;
            } else {
                self.texts.command = match choice {
                    Choice::Run(command) => command.clone(),
                    _ => String::new(),
                };
                self.own_command = Some(module);
                let field = ("field", t("Command", "Příkaz"), "");
                ui.memory.focus = Some(desktop::ui::id(field));
            }
            ui.memory.again = true;
        } else if typing {
            let text = t("Command", "Příkaz");
            let help = match module {
                // The words with a dollar sign are for the shell.
                Module::Wallpaper => t(
                    "Enter saves it. $WALLPAPER is your picture.",
                    "Uloží se Enterem. $WALLPAPER je váš obrázek.",
                ),
                _ => t("Enter saves it", "Uloží se Enterem"),
            };
            let hint = module.known().first().map_or("", |known| known.command);
            if rows.field(ui, text, help, hint, &mut self.texts.command) {
                *choice = Choice::from(std::mem::take(&mut self.texts.command));
                self.own_command = None;
                ui.memory.again = true;
            }
        }
    }

    /// On the page of a module: tells if another program does it.
    pub fn is_replaced(&mut self, ui: &mut Ui, rows: &mut Rows, module: Module) -> bool {
        let text = match module.choice(&self.config.modules) {
            Choice::Default => return false,
            Choice::Off => t("This is turned off.", "Tohle je vypnuté.").into(),
            Choice::Run(command) => format!(
                "{} {command}",
                t(
                    "Another program does this, and has its own settings:",
                    "Tohle dělá jiný program, který má vlastní nastavení:",
                )
            ),
        };
        rows.text(ui, &text);
        let text = t("Which program is used", "Který program se používá");
        if rows.button(ui, text, "", t("Modules", "Moduly")) {
            self.open_page(Page::Modules);
            ui.memory.again = true;
        }
        true
    }
}
