// SPDX-License-Identifier: GPL-3.0-only

//! The page "Users".

use desktop::{
    lang::t,
    system::users::{self, User},
    ui::{Key, Kind, Ui},
};

use crate::{Settings, rows::Rows};

#[derive(Default)]
pub struct Users {
    pub list: Vec<User>,
    /// The user that was clicked.
    open: Option<String>,
    /// Asks before removing this one.
    remove: Option<String>,
    /// The form for a new user is open.
    adding: bool,
    full_name: String,
    name: String,
    /// The name was typed, so it doesn't follow the full name anymore.
    own_name: bool,
    admin: bool,
    password: String,
    again: String,
    /// What is wrong with the form.
    problem: Option<&'static str>,
}

impl Users {
    pub fn read() -> Self {
        Users {
            list: users::users(),
            ..Default::default()
        }
    }

    /// Something was changed. Keeps what is typed if that failed.
    pub fn refresh(&mut self, worked: bool) {
        self.list = users::users();
        if worked {
            *self = Users::read();
        }
    }

    fn passwords(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let text = t("Password", "Heslo");
        rows.input(ui, text, "", "", &mut self.password, true);
        let text = t("Password again", "Heslo znovu");
        rows.input(ui, text, "", "", &mut self.again, true);
    }

    fn forget_passwords(&mut self) {
        self.password.clear();
        self.again.clear();
        self.problem = None;
    }
}

/// Enter in one of the fields does the same as the first button.
fn entered(ui: &Ui) -> bool {
    let search = Some(desktop::ui::id("find"));
    let focus = ui.memory.focus;
    ui.input.key == Some(Key::Enter) && focus.is_some() && focus != search
}

impl Settings {
    fn change_user(&mut self, change: impl FnOnce() -> Result<(), String> + Send + 'static) {
        self.status.error = None;
        self.status.busy = Some(t("Waiting for permission…", "Čekám na povolení…").into());
        self.system.task(change);
    }

    pub fn users_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.message(ui, &self.status);
        let ready = self.status.busy.is_none();
        for user in self.users.list.clone() {
            let title = match user.full_name.is_empty() {
                true => user.name.clone(),
                false => format!("{} ({})", user.full_name, user.name),
            };
            let kind = match (user.me, user.admin) {
                (true, true) => t("You, administrator", "Vy, správce"),
                (true, false) => t("You", "Vy"),
                (false, true) => t("Administrator", "Správce"),
                (false, false) => t("Normal user", "Běžný uživatel"),
            };
            let open = self.users.open.as_ref() == Some(&user.name);
            if rows.line(ui, &title, "user", kind).left() {
                self.users.open = (!open).then(|| user.name.clone());
                self.users.remove = None;
                self.users.adding = false;
                self.users.forget_passwords();
                ui.memory.again = true;
            }
            if open {
                self.user_options(ui, rows, &user, ready);
            }
        }
        rows.close(ui);

        if !self.users.adding {
            let text = t("Another person", "Další osoba");
            let help = t(
                "With their own files and settings",
                "S vlastními soubory a nastavením",
            );
            if rows.button(ui, text, help, t("Add a user", "Přidat uživatele")) {
                self.users.adding = true;
                self.users.open = None;
                self.users.forget_passwords();
                ui.memory.again = true;
            }
            return rows.close(ui);
        }
        rows.title(ui, t("New user", "Nový uživatel"));
        let form = &mut self.users;
        let text = t("Name", "Jméno");
        if rows.input(ui, text, "", "Jana Nováková", &mut form.full_name, false) && !form.own_name
        {
            form.name = users::suggest(&form.full_name);
        }
        let text = t("Login name", "Přihlašovací jméno");
        if rows.input(ui, text, "", "jana", &mut form.name, false) {
            form.own_name = !form.name.is_empty();
        }
        form.passwords(ui, rows);
        let text = t("Administrator", "Správce");
        let help = t(
            "May install programs and change the computer",
            "Smí instalovat programy a měnit počítač",
        );
        rows.switch(ui, text, help, &mut form.admin);
        let buttons = [
            (t("Create", "Vytvořit"), Kind::Accent),
            (t("Cancel", "Zrušit"), Kind::Normal),
        ];
        let used = rows.buttons(ui, "", &buttons);
        let used = used.or(entered(ui).then_some(0));
        rows.close(ui);
        if let Some(problem) = form.problem {
            rows.problem(ui, problem);
        }
        match used {
            Some(0) if ready => {
                let (name, full_name) = (form.name.clone(), form.full_name.trim().to_string());
                let (password, again) = (form.password.clone(), form.again.clone());
                form.problem = users::check(&form.list, &name, &full_name, &password, &again);
                if form.problem.is_none() {
                    let admin = form.admin;
                    form.forget_passwords();
                    self.change_user(move || users::create(&name, &full_name, &password, admin));
                }
                ui.memory.again = true;
            }
            Some(1) => {
                self.users = Users::read();
                ui.memory.again = true;
            }
            _ => {}
        }
    }

    fn user_options(&mut self, ui: &mut Ui, rows: &mut Rows, user: &User, ready: bool) {
        let admins = self.users.list.iter().filter(|user| user.admin).count();
        // Without any administrator, nobody could change this back.
        if !(user.admin && admins == 1) {
            let mut admin = user.admin;
            let text = t("Administrator", "Správce");
            if rows.switch(ui, text, "", &mut admin) && ready {
                let name = user.name.clone();
                self.change_user(move || users::set_admin(&name, admin));
            }
        }
        self.users.passwords(ui, rows);
        let change = t("Change the password", "Změnit heslo");
        let remove = t("Remove this user", "Odebrat uživatele");
        let buttons = [(change, Kind::Normal), (remove, Kind::Normal)];
        // Nobody can remove themselves.
        let buttons = if user.me { &buttons[..1] } else { &buttons[..] };
        let used = rows.buttons(ui, "", buttons);
        match used.or(entered(ui).then_some(0)) {
            Some(0) if ready => {
                let (password, again) = (self.users.password.clone(), self.users.again.clone());
                self.users.problem = users::check_password(&password, &again);
                if self.users.problem.is_none() {
                    self.users.forget_passwords();
                    let name = user.name.clone();
                    self.change_user(move || users::set_password(&name, &password));
                }
                ui.memory.again = true;
            }
            Some(1) => {
                self.users.remove = Some(user.name.clone());
                ui.memory.again = true;
            }
            _ => {}
        }
        if self.users.remove.as_ref() == Some(&user.name) {
            let text = format!(
                "{} /home/{} {}",
                t("Really? The files in", "Opravdu? Soubory v"),
                user.name,
                t("stay.", "zůstanou.")
            );
            let buttons = [
                (t("Yes, remove", "Ano, odebrat"), Kind::Accent),
                (t("No", "Ne"), Kind::Normal),
            ];
            match rows.buttons(ui, &text, &buttons) {
                Some(0) if ready => {
                    let name = user.name.clone();
                    self.change_user(move || users::remove(&name));
                    self.users.remove = None;
                }
                Some(1) => self.users.remove = None,
                _ => {}
            }
        }
        if let Some(problem) = self.users.problem {
            rows.problem(ui, problem);
        }
    }
}
