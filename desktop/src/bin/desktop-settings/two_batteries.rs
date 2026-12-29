// SPDX-License-Identifier: GPL-3.0-only

//! For laptops with two batteries: when to change over to the other one.

use desktop::{
    batteries::{self, SUPPLIES},
    lang::t,
    system::users::as_administrator,
    ui::Ui,
};

use crate::{Settings, rows::Rows};

/// What is on the page, and what is really in use.
pub struct TwoBatteries {
    shown: batteries::Settings,
    saved: batteries::Settings,
    test: Test,
}

#[derive(PartialEq)]
enum Test {
    No,
    Running,
    Worked,
}

impl TwoBatteries {
    pub fn load() -> Self {
        let saved = batteries::Settings::load();
        TwoBatteries {
            shown: saved.clone(),
            saved,
            test: Test::No,
        }
    }

    /// Something that needed the password is done.
    pub fn done(&mut self, worked: bool) {
        if self.test == Test::Running {
            self.test = if worked { Test::Worked } else { Test::No };
        } else {
            // Maybe it wasn't saved after all.
            self.saved = batteries::Settings::load();
        }
    }
}

/// The program is next to this one.
fn helper() -> Option<String> {
    let path = std::env::current_exe()
        .ok()?
        .with_file_name("rusty-battery");
    path.exists().then(|| path.to_string_lossy().into_owned())
}

impl Settings {
    pub fn two_batteries(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let packs = batteries::packs(SUPPLIES);
        if packs.len() < 2 {
            return;
        }
        let Some(helper) = helper() else {
            return;
        };
        let state = &mut self.batteries;
        rows.title(ui, t("Two batteries", "Dvě baterie"));
        let text = t("Change over in time", "Přepnout včas");
        let help = t(
            "Before one is empty, which could turn the computer off",
            "Než se jedna vybije a počítač se vypne",
        );
        rows.switch(ui, text, help, &mut state.shown.on);
        if state.shown.on {
            let text = t("Change over at", "Přepnout při");
            let shown = format!("{} %", state.shown.switch_at);
            let mut level = state.shown.switch_at as f32;
            rows.slider_with(ui, text, (10.0, 50.0), 5.0, &mut level, &shown);
            state.shown.switch_at = level as u32;
            let text = t("If that doesn't work", "Když to nepůjde");
            let help = t("Shut down properly at 3 %", "Při 3 % počítač řádně vypnout");
            rows.switch(ui, text, help, &mut state.shown.shut_down);
        }
        if state.shown != state.saved {
            let text = t("Not saved yet", "Zatím neuloženo");
            let help = t("Needs your password", "Vyžaduje heslo");
            if rows.button(ui, text, help, t("Save", "Uložit")) {
                state.saved = state.shown.clone();
                let new = state.shown.clone();
                let program = helper.clone();
                self.system.task(move || {
                    let (on, off) = (new.on.to_string(), new.shut_down.to_string());
                    let level = new.switch_at.to_string();
                    let script = r#"exec "$1" set "$2" "$3" "$4""#;
                    as_administrator(script, &[&program, &on, &level, &off], "")
                });
            }
        }
        let text = t("Try it", "Vyzkoušet");
        let help = t(
            "Unplugged, both above 15 %. Uses the other one briefly.",
            "Bez kabelu, obě nad 15 %. Krátce použije druhou.",
        );
        let help = match state.test {
            Test::Worked => t("It works on this computer", "Na tomhle počítači to funguje"),
            _ => help,
        };
        let ready = self.status.busy.is_none();
        if rows.button(ui, text, help, t("Test", "Test")) && ready {
            state.test = Test::Running;
            self.status.busy = Some(t("Trying it…", "Zkouším…").into());
            self.status.error = None;
            self.system
                .task(move || as_administrator(r#"exec "$1" test"#, &[&helper], ""));
        }
    }
}
