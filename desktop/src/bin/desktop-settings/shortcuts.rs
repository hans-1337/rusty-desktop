// SPDX-License-Identifier: GPL-3.0-only

//! The page for keyboard shortcuts: the user's own, and a list of the others.

use desktop::{
    apps::App,
    config::Shortcut,
    lang::t,
    shortcuts::{is_safe, pretty},
    ui::Ui,
};

use crate::{Settings, rows::Rows};

/// The most useful ones of `data/keybindings.ron`.
fn ready_made() -> [(&'static str, &'static str); 20] {
    [
        ("Win", t("Start menu", "Nabídka Start")),
        (
            "Win+Tab",
            t("All windows and workspaces", "Všechna okna a plochy"),
        ),
        ("Alt+Tab", t("Next window", "Další okno")),
        (
            "Win + ← ↑ → ↓",
            t("Snap the window to a side", "Přichytit okno ke straně"),
        ),
        ("Alt+F4", t("Close the window", "Zavřít okno")),
        ("Win+D", t("Show the desktop", "Ukázat plochu")),
        (
            "Win+V",
            t("What was copied before", "Co se zkopírovalo dříve"),
        ),
        ("Win+Shift+S", t("Screenshot", "Snímek obrazovky")),
        ("Win+L", t("Lock the screen", "Zamknout obrazovku")),
        ("Ctrl+Shift+Esc", t("Running apps", "Spuštěné aplikace")),
        ("Win+E", t("Files", "Soubory")),
        ("Win+T", t("Terminal", "Terminál")),
        ("Win+B", t("Web browser", "Webový prohlížeč")),
        ("Win+N", t("Notifications", "Oznámení")),
        ("Win+I", t("Settings", "Nastavení")),
        (
            "Win+Space",
            t("Next keyboard layout", "Další rozložení klávesnice"),
        ),
        ("Win+1 … 9", t("Go to a workspace", "Přejít na plochu")),
        (
            "Win+Shift+1 … 9",
            t("Move the window to a workspace", "Přesunout okno na plochu"),
        ),
        ("Win+F11", t("Full screen", "Celá obrazovka")),
        ("Win + + −", t("Magnify the screen", "Zvětšit obrazovku")),
    ]
}

impl Settings {
    pub fn shortcuts_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Your own", "Vaše vlastní"));
        let mut removed = None;
        let mut double = false;
        for index in 0..self.config.shortcuts.len() {
            let Shortcut { keys, command } = self.config.shortcuts[index].clone();
            let app = self.app_of(&command);
            let name = app.map_or(command.as_str(), |app| &app.name);
            let help = t(
                "Click the button, then press the keys",
                "Klikněte na tlačítko a stiskněte klávesy",
            );
            let others = self.config.shortcuts.iter().enumerate();
            double |= !keys.is_empty()
                && (others.into_iter()).any(|(other, it)| other != index && it.keys == keys);
            let new = rows.keys(ui, index, name, help, &pretty(&keys));
            if let Some(new) = new {
                // An empty one: Backspace was pressed.
                match new.is_empty() {
                    true => removed = Some(index),
                    false if is_safe(&new) => {
                        self.config.shortcuts[index].keys = new;
                        self.texts.wrong_keys = false;
                    }
                    false => self.texts.wrong_keys = true,
                }
                ui.memory.again = true;
            }
        }
        if let Some(index) = removed {
            self.config.shortcuts.remove(index);
        }

        let mut new = None;
        let more: Vec<(String, String)> = (self.apps.iter())
            .map(|app| (app.id.clone(), app.name.clone()))
            .collect();
        let hint = t(
            "Add an app: type its name",
            "Přidat aplikaci: napište její název",
        );
        if let Some(id) = rows.search(ui, &mut self.texts.search, hint, &more)
            && let Some(app) = self.apps.iter().find(|app| app.id == id)
        {
            new = Some(command_of(app));
        }
        let text = t("Or a command", "Nebo příkaz");
        let help = t("Press Enter to add it", "Přidáte ho klávesou Enter");
        if rows.field(ui, text, help, "kitty nmtui", &mut self.texts.command) {
            new = Some(std::mem::take(&mut self.texts.command).trim().to_string());
        }
        if let Some(command) = new {
            self.config.shortcuts.push(Shortcut {
                keys: String::new(),
                command,
            });
            // The next keys are the new shortcut.
            let last = self.config.shortcuts.len() - 1;
            ui.set_flag(("keys", self.page, last), true);
            ui.memory.focus = None;
        }
        if self.texts.wrong_keys {
            let text = t(
                "These keys are needed for typing. Please add Win, Ctrl or Alt.",
                "Tyto klávesy jsou potřeba pro psaní. Přidejte prosím Win, Ctrl nebo Alt.",
            );
            rows.problem(ui, text);
        } else if double {
            let text = t(
                "Two of them have the same keys, so only one of them works.",
                "Dvě mají stejné klávesy, takže funguje jen jedna z nich.",
            );
            rows.problem(ui, text);
        } else if !self.config.shortcuts.is_empty() {
            let text = t(
                "Yours come first, if one below has the same keys. While choosing, Backspace \
                 removes a shortcut and Esc keeps it.",
                "Vaše mají přednost, pokud má některá níže stejné klávesy. Při vybírání \
                 Backspace zkratku odebere a Esc ji nechá.",
            );
            rows.close(ui);
            rows.text(ui, text);
        }

        rows.title(ui, t("Ready to use", "Připravené"));
        for (keys, text) in ready_made() {
            rows.value(ui, text, keys);
        }
        rows.close(ui);
        let text = t(
            "Shortcuts of the four apps rex, rexplorer, rcode and rzip are on their own pages.",
            "Zkratky aplikací rex, rexplorer, rcode a rzip jsou na jejich vlastních stránkách.",
        );
        rows.text(ui, text);
    }

    fn app_of(&self, command: &str) -> Option<&App> {
        self.apps.iter().find(|app| command_of(app) == command)
    }
}

/// By its name, so that it also works after an update, and in a terminal.
fn command_of(app: &App) -> String {
    let fine = |char: char| char.is_ascii_alphanumeric() || "-_.@+".contains(char);
    match app.id.chars().all(fine) {
        true => format!("taskbar run {}", app.id),
        false => format!("taskbar run '{}'", app.id.replace('\'', r"'\''")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_for_the_shell() {
        let command = |id: &str| command_of(&App::unknown(id));
        assert_eq!(
            command("org.mozilla.firefox"),
            "taskbar run org.mozilla.firefox"
        );
        assert_eq!(command("it's $HOME"), r"taskbar run 'it'\''s $HOME'");
    }
}
