// SPDX-License-Identifier: GPL-3.0-only

//! The pages of other apps, such as our terminal. What is on them comes from a
//! file of the app, see `app_settings.rs` of the library.

use std::sync::LazyLock;

use desktop::{
    app_settings::{self, AppSettings, ConfigFile, Kind, Row, Text},
    canvas::Rect,
    lang::t,
    theme::{ACCENTS, parse},
    ui::{Key, Ui, id},
};

use crate::{Settings, look::color, rows::Rows};

/// They are searched once. A new app shows up when Settings is opened again.
pub static APPS: LazyLock<Vec<AppSettings>> = LazyLock::new(app_settings::find);

impl Settings {
    pub fn app_page(&mut self, ui: &mut Ui, rows: &mut Rows, app: usize, page: usize) {
        let Some(app) = APPS.get(app) else {
            return;
        };
        let Some(page) = app.pages.get(page) else {
            return;
        };
        let mut file = ConfigFile::open(app);
        if file.is_broken() {
            let text = t(
                "This file has a mistake, so nothing can be changed here:",
                "V tomto souboru je chyba, proto tu nejde nic měnit:",
            );
            return rows.problem(ui, &format!("{text} {}", file.path().display()));
        }
        for (index, row) in page.rows.iter().enumerate() {
            self.app_row(ui, rows, &mut file, index, row);
        }
        let used = t("Everything is saved in", "Všechno se ukládá do");
        rows.text(ui, &format!("{used} {}", file.path().display()));
    }

    fn app_row(
        &mut self,
        ui: &mut Ui,
        rows: &mut Rows,
        file: &mut ConfigFile,
        index: usize,
        row: &Row,
    ) {
        let (name, help) = (row.name.get(), row.help.get());
        match row.kind {
            Kind::Title => rows.title(ui, name),
            Kind::Text => rows.text(ui, name),
            Kind::Switch => {
                let mut on = file.is_on(row);
                if rows.switch(ui, name, help, &mut on) {
                    file.set(&row.key, on.into());
                }
            }
            Kind::Slider => {
                let step = if row.step > 0.0 { row.step } else { 1.0 };
                let old = file.number(row);
                let mut value = old;
                rows.slider(ui, name, (row.from, row.to), step, &mut value);
                if value != old {
                    // Whole numbers stay whole, others get no long tail.
                    file.set(
                        &row.key,
                        match step.fract() == 0.0 {
                            true => (value.round() as i64).into(),
                            false => ((value as f64 * 100.0).round() / 100.0).into(),
                        },
                    );
                }
            }
            Kind::Choice | Kind::List => {
                let current = file.text(row);
                let mut chosen = (row.values.iter())
                    .position(|value| *value == current)
                    .unwrap_or(usize::MAX);
                let labels: Vec<String> = (row.values.iter().enumerate())
                    .map(|(index, value)| {
                        let label = row.labels.get(index).map_or("", Text::get);
                        if label.is_empty() { value } else { label }.to_string()
                    })
                    .collect();
                let changed = if row.kind == Kind::List {
                    rows.select_with(ui, name, help, &labels, &mut chosen)
                } else {
                    let labels: Vec<&str> = labels.iter().map(String::as_str).collect();
                    rows.choices(ui, name, help, &labels, &mut chosen)
                };
                if changed && let Some(value) = row.values.get(chosen) {
                    file.set(&row.key, value.clone().into());
                }
            }
            Kind::Input => {
                let mut text = self.app_text(ui, name, || file.text(row));
                if rows.input(ui, name, help, "", &mut text, false) {
                    // A number stays a number.
                    let number = row.default.as_ref().is_some_and(|value| value.is_integer());
                    match text.trim().parse::<i64>() {
                        Ok(value) if number => file.set(&row.key, value.into()),
                        _ if number => {}
                        _ => file.set(&row.key, text.clone().into()),
                    }
                }
                self.app_texts.insert(id(("field", name, "")), text);
            }
            Kind::Color => {
                let current = file.text(row);
                let area = rows.row(ui, name, help, 392.0);
                let mut chosen = None;
                for (place, accent) in ACCENTS.iter().enumerate() {
                    let x = area.x + place as f32 * 28.0;
                    let circle = Rect::new(x, area.middle().1 - 11.0, 22.0, 22.0);
                    let selected = current == *accent;
                    if color(
                        ui,
                        ("app color", index * 100 + place),
                        circle,
                        accent,
                        selected,
                    ) {
                        // A second click goes back to that of the desktop.
                        chosen = Some(if selected { "" } else { *accent }.to_string());
                    }
                }
                let field = Rect::new(area.right() - 104.0, area.middle().1 - 15.0, 104.0, 30.0);
                let key = ("app color text", index);
                let focused = ui.memory.focus == Some(id(key));
                let mut text = match focused {
                    true => self.app_texts.get(&id(key)).cloned().unwrap_or_default(),
                    false => current.clone(),
                };
                let hint = t("automatic", "automaticky");
                if ui.field(key, field, &mut text, hint, false, false)
                    && (text.is_empty() || parse(&text).is_some())
                {
                    chosen = Some(text.clone());
                }
                self.app_texts.insert(id(key), text);
                if let Some(chosen) = chosen {
                    file.set(&row.key, chosen.into());
                    ui.memory.again = true;
                }
            }
            Kind::Keys => {
                if let Some(keys) = rows.keys(ui, index, name, help, &file.text(row)) {
                    file.set(&row.key, keys.into());
                    ui.memory.again = true;
                }
            }
        }
    }

    /// What is being typed, or else what is in the file.
    fn app_text(&self, ui: &Ui, name: &str, saved: impl Fn() -> String) -> String {
        let field = id(("field", name, ""));
        let typed = self.app_texts.get(&field);
        let focused = ui.memory.focus == Some(field) && ui.input.key != Some(Key::Escape);
        typed.filter(|_| focused).cloned().unwrap_or_else(saved)
    }
}
