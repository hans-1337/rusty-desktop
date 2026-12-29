// SPDX-License-Identifier: GPL-3.0-only

//! The page about locking the screen, turning it off, and sleep. How the lock
//! screen looks is in `lock_look.rs`.

use std::{fs, process::Command};

use crate::{Settings, pages::Page, rows::Rows};
use desktop::{
    config::Waits,
    lang::{is_czech, t},
    modules::{Module, RUSTY_LOCK, in_terminal, installed},
    system::power::is_laptop,
    ui::{Kind, Ui},
};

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
            let text = t("How it looks", "Jak vypadá");
            if rows.button(ui, text, "", t("Change…", "Změnit…")) {
                self.page = Page::LockScreen;
            }
            self.login_screen(ui, rows);
        }
    }

    /// The login screen can look the same.
    fn login_screen(&mut self, ui: &mut Ui, rows: &mut Rows) {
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

pub fn start(program: &str, arguments: &[&str]) {
    match Command::new(program).args(arguments).spawn() {
        // Somebody has to notice when it ends.
        Ok(mut child) => drop(std::thread::spawn(move || child.wait())),
        Err(err) => eprintln!("Couldn't start {program}: {err}"),
    }
}
