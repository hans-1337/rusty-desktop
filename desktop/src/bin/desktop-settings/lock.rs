// SPDX-License-Identifier: GPL-3.0-only

//! The page about locking the screen, turning it off, and sleep. Below that are
//! the settings of Rusty Lock, which has its own file for them.

use std::{fs, path::PathBuf, process::Command};

use desktop::{
    config::{Waits, config_home, write},
    lang::{is_czech, t},
    modules::{Module, RUSTY_LOCK, in_terminal, installed},
    system::power::is_laptop,
    ui::{Kind, Ui},
};
use toml::{Table, Value};

use crate::{Settings, rows::Rows};

const MINUTES: [u32; 12] = [0, 1, 2, 3, 5, 10, 15, 20, 30, 45, 60, 120];

fn minutes(minutes: u32) -> String {
    match (minutes, is_czech()) {
        (0, _) => t("Never", "Nikdy").into(),
        (1, false) => "1 minute".into(),
        (1, true) => "1 minuta".into(),
        (2..=4, true) => format!("{minutes} minuty"),
        (5..60, true) => format!("{minutes} minut"),
        (60, _) => t("1 hour", "1 hodina").into(),
        (120, _) => t("2 hours", "2 hodiny").into(),
        (_, false) => format!("{minutes} minutes"),
        (_, true) => format!("{minutes} minut"),
    }
}

fn wait(ui: &mut Ui, rows: &mut Rows, name: &str, help: &str, value: &mut u32) {
    let mut times = MINUTES.to_vec();
    // One that was written into the file by hand.
    if !times.contains(value) {
        times.push(*value);
        times.sort();
    }
    let labels: Vec<String> = times.iter().map(|time| minutes(*time)).collect();
    let mut chosen = times.iter().position(|time| time == value).unwrap_or(0);
    if rows.select_with(ui, name, help, &labels, &mut chosen) {
        *value = times[chosen];
    }
}

fn waits(ui: &mut Ui, rows: &mut Rows, waits: &mut Waits, can_lock: bool) {
    let text = t("Turn off the screen after", "Vypnout obrazovku po");
    wait(ui, rows, text, "", &mut waits.screen_off);
    if can_lock {
        wait(
            ui,
            rows,
            t("Lock after", "Zamknout po"),
            "",
            &mut waits.lock,
        );
    }
    wait(ui, rows, t("Sleep after", "Uspat po"), "", &mut waits.sleep);
}

impl Settings {
    pub fn lock_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let command = Module::Lock.command(&self.config.modules);
        let idle = &mut self.config.idle;
        rows.title(
            ui,
            t(
                "When nobody uses the computer",
                "Když počítač nikdo nepoužívá",
            ),
        );
        if self.status.battery.is_some() {
            // Only one of them at a time, or the page would be very long.
            let labels = [t("On battery", "Na baterii"), t("Plugged in", "V zásuvce")];
            let mut chosen = ui.flag("plugged in") as usize;
            if rows.choices(ui, t("Times", "Časy"), "", &labels, &mut chosen) {
                ui.set_flag("plugged in", chosen == 1);
            }
            let which = match chosen {
                0 => &mut idle.on_battery,
                _ => &mut idle.plugged_in,
            };
            waits(ui, rows, which, command.is_some());
        } else {
            waits(ui, rows, &mut idle.plugged_in, command.is_some());
        }
        rows.text(
            ui,
            t(
                "Videos keep the computer awake, music and downloads don't.",
                "Video počítač nenechá usnout, hudba a stahování ano.",
            ),
        );

        rows.title(ui, t("Lock screen", "Zamykací obrazovka"));
        let Some(command) = command else {
            let text = t(
                "No lock screen is installed. Rusty Lock belongs to this desktop: \
                 github.com/hans-1337/rusty-lock",
                "Žádná není nainstalovaná. K tomuto prostředí patří Rusty Lock: \
                 github.com/hans-1337/rusty-lock",
            );
            return rows.text(ui, text);
        };
        let text = t("Lock before sleep", "Zamknout před spánkem");
        let help = match is_laptop() {
            true => t("Also when you close the lid", "I když zavřete víko"),
            false => "",
        };
        rows.switch(ui, text, help, &mut idle.lock_before_sleep);
        let ours = command == RUSTY_LOCK;
        let text = t("Try it out", "Vyzkoušet");
        let mut buttons = vec![(t("Lock now", "Zamknout teď"), Kind::Normal)];
        if ours {
            buttons.push((t("Preview", "Náhled"), Kind::Normal));
        }
        match rows.buttons(ui, text, &buttons) {
            Some(0) => start("taskbar", &["lock"]),
            Some(_) => start(RUSTY_LOCK, &["--preview"]),
            None => {}
        }
        if ours {
            self.rusty_lock(ui, rows);
        }
    }

    /// The most important settings of Rusty Lock. The rest is in its file.
    fn rusty_lock(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let mut file = LockFile::load();

        rows.title(ui, t("Look", "Vzhled"));
        let themes = ["auto", "dark", "light"];
        let mut chosen = file.position("look", "theme", &themes);
        let labels = [
            t("Like the desktop", "Jako prostředí"),
            t("Dark", "Tmavý"),
            t("Light", "Světlý"),
        ];
        if rows.choices(ui, t("Colors", "Barvy"), "", &labels, &mut chosen) {
            file.set("look", "theme", themes[chosen]);
        }
        let positions = ["center", "left", "right"];
        let mut chosen = file.position("look", "position", &positions);
        let labels = [
            t("Middle", "Uprostřed"),
            t("Left", "Vlevo"),
            t("Right", "Vpravo"),
        ];
        if rows.choices(ui, t("Position", "Umístění"), "", &labels, &mut chosen) {
            file.set("look", "position", positions[chosen]);
        }
        for (section, name, label, usual, range, step) in [
            (
                "clock",
                "size",
                t("Clock size", "Velikost hodin"),
                112.0,
                (40.0, 240.0),
                4.0,
            ),
            (
                "background",
                "blur",
                t("Blur", "Rozmazání"),
                24.0,
                (0.0, 80.0),
                2.0,
            ),
            (
                "background",
                "dim",
                t(
                    "Darken or lighten the picture",
                    "Ztmavit nebo zesvětlit obrázek",
                ),
                0.45,
                (0.0, 0.9),
                0.05,
            ),
        ] {
            let old = file.number(section, name, usual);
            let mut value = old;
            rows.slider(ui, label, range, step, &mut value);
            if value != old {
                // Without the tail of digits that a short number gets.
                let value = (value as f64 * 100.0).round() / 100.0;
                file.set(section, name, value);
            }
        }
        for (section, name, label, usual) in [
            ("clock", "hours24", t("24 hours", "24 hodin"), true),
            ("clock", "seconds", t("Seconds", "Sekundy"), false),
            ("date", "show", t("Date", "Datum"), true),
            ("show", "battery", t("Battery", "Baterie"), true),
            (
                "show",
                "power",
                t("Sleep, restart, shut down", "Spánek, restart, vypnutí"),
                true,
            ),
        ] {
            if name == "battery" && !is_laptop() {
                continue;
            }
            let mut on = file.is_on(section, name, usual);
            if rows.switch(ui, label, "", &mut on) {
                file.set(section, name, on);
            }
        }
        rows.text(
            ui,
            &format!(
                "{} {}",
                t(
                    "Even more can be changed in",
                    "Ještě víc jde změnit v souboru"
                ),
                LockFile::path().display()
            ),
        );

        if !installed("rusty-lock-login") {
            return;
        }
        rows.title(ui, t("Login screen", "Přihlašovací obrazovka"));
        let on = fs::exists("/etc/systemd/system/multi-user.target.wants/rusty-login.service")
            .unwrap_or(false);
        let help = t(
            "Instead of the one you have now",
            "Místo té, kterou máte teď",
        );
        let (text, help, label, action) = match on {
            false => (
                t("Log in with Rusty Lock", "Přihlašovat se přes Rusty Lock"),
                help,
                t("Turn on…", "Zapnout…"),
                "on",
            ),
            true => (
                t("Use this look there, too", "Použít tenhle vzhled i tam"),
                t("Asks for your password", "Zeptá se na heslo"),
                t("Copy…", "Zkopírovat…"),
                "look",
            ),
        };
        if rows.button(ui, text, help, label) {
            login_screen(action);
        }
        if on {
            let text = t(
                "Go back to the old login screen",
                "Vrátit původní přihlašování",
            );
            if rows.button(ui, text, "", t("Turn off…", "Vypnout…")) {
                login_screen("off");
            }
        }
    }
}

/// Runs in a terminal, as it explains what it does and asks for the password.
fn login_screen(action: &str) {
    let end = t("Press Enter to close this window.", "Stiskněte Enter.");
    let script = format!("rusty-lock-login {action}; echo; read -rp '{end} '");
    let mut command = in_terminal();
    command.extend(["bash".into(), "-c".into(), script]);
    let arguments: Vec<&str> = command[1..].iter().map(String::as_str).collect();
    start(&command[0], &arguments);
}

fn start(program: &str, arguments: &[&str]) {
    match Command::new(program).args(arguments).spawn() {
        // Somebody has to notice when it ends.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(err) => eprintln!("Couldn't start {program}: {err}"),
    }
}

/// Changes single settings and leaves the others as they are.
struct LockFile(Option<Table>);

impl LockFile {
    fn path() -> PathBuf {
        config_home().join("rusty-lock/config.toml")
    }

    fn load() -> Self {
        LockFile(match fs::read_to_string(Self::path()) {
            // With a mistake in it, better don't touch it.
            Ok(text) => text.parse().ok(),
            Err(_) => Some(Table::new()),
        })
    }

    fn get(&self, section: &str, name: &str) -> Option<&Value> {
        self.0.as_ref()?.get(section)?.get(name)
    }

    fn position(&self, section: &str, name: &str, choices: &[&str]) -> usize {
        let value = self.get(section, name).and_then(Value::as_str);
        let position = choices.iter().position(|choice| Some(*choice) == value);
        position.unwrap_or(0)
    }

    fn number(&self, section: &str, name: &str, usual: f32) -> f32 {
        match self.get(section, name) {
            Some(Value::Float(number)) => *number as f32,
            Some(Value::Integer(number)) => *number as f32,
            _ => usual,
        }
    }

    fn is_on(&self, section: &str, name: &str, usual: bool) -> bool {
        self.get(section, name)
            .and_then(Value::as_bool)
            .unwrap_or(usual)
    }

    fn set(&mut self, section: &str, name: &str, value: impl Into<Value>) {
        let Some(table) = &mut self.0 else {
            return eprintln!("{} has a mistake", Self::path().display());
        };
        let section = table.entry(section).or_insert_with(|| Table::new().into());
        if let Value::Table(section) = section {
            section.insert(name.into(), value.into());
        }
        if let Err(err) = write(&Self::path(), &table.to_string()) {
            eprintln!("Couldn't save the lock screen's settings: {err}");
        }
    }
}
