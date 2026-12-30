// SPDX-License-Identifier: GPL-3.0-only

//! The small windows that open from the bar.

use std::{path::PathBuf, sync::Arc};

use chrono::{Datelike, Days, Local, Months, NaiveDate};
use desktop::{
    apps::{App, SETTINGS_ID},
    canvas::Rect,
    icons, lang,
    lang::t,
    panels::{self, Place},
    system::{audio::Which, tray},
    theme::with_opacity,
    ui::{Align, SMALL, TEXT, Ui},
};
use tiny_skia::Pixmap;

use crate::{Taskbar, bar::format_date, buttons::Click};

#[derive(Clone, Debug, PartialEq)]
pub enum Popup {
    Start,
    Sound(Which),
    Network,
    Bluetooth,
    Power,
    Keyboard,
    Calendar,
    Notifications,
    /// What was copied before.
    Clipboard,
    /// The menu of a background app, by `tray::Item::key`.
    Tray(String),
    /// The menu of an app button.
    App(String),
    /// The menu of the bar.
    Bar,
    /// The menu of the desktop.
    Desktop,
    /// The menu of a file on the desktop.
    File(PathBuf),
    /// Asks for the new name of a file on the desktop.
    Rename(PathBuf),
    /// Asks whether to delete the selected files for good.
    Delete,
    /// Asks before a file starts something, see `trust.rs`.
    Trust(PathBuf),
    /// The menu of a widget, by its position in the settings.
    Widget(usize),
    /// Next to the Start menu: sleep, restart and so on.
    ShutDown,
}

impl Popup {
    /// It has nothing to do with the bar.
    pub fn is_on_desktop(&self) -> bool {
        matches!(
            self,
            Popup::Desktop
                | Popup::File(_)
                | Popup::Rename(_)
                | Popup::Delete
                | Popup::Trust(_)
                | Popup::Widget(_)
        )
    }
}

/// Where a pop-up is, seen from the bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Above,
    Below,
    /// Next to a bar on the side. Its middle should be at this height.
    Beside(f32),
}

const PAD: f32 = 16.0;
/// The height of a line of a menu.
pub const LINE: f32 = 34.0;

impl Taskbar {
    pub fn popup_width(&self, popup: &Popup) -> f32 {
        match popup {
            Popup::Start => self.start_width(),
            Popup::Tray(_) | Popup::App(_) | Popup::Bar | Popup::Desktop => 260.0,
            Popup::File(_) | Popup::Rename(_) => 240.0,
            Popup::Widget(_) => 220.0,
            Popup::Delete => 300.0,
            Popup::Trust(_) => 340.0,
            Popup::ShutDown => 180.0,
            Popup::Keyboard => 280.0,
            Popup::Calendar => 300.0,
            Popup::Notifications | Popup::Clipboard => 380.0,
            _ => 340.0,
        }
    }

    /// The surface is as high as the pop-up can get. What is drawn is only as
    /// high as its content, the rest is see-through.
    pub fn draw_popup(&mut self, ui: &mut Ui, popup: &Popup, side: Side) -> Rect {
        let (width, space) = ui.size();
        let height = ui.memory.height.clamp(20.0, space);
        let y = match side {
            Side::Above => space - height,
            Side::Below => 0.0,
            Side::Beside(middle) => (middle - height / 2.0).min(space - height).max(0.0).round(),
        };
        let panel = Rect::new(0.0, y, width, height);
        let mut corners = ui.theme.corners;
        let mut background = ui.theme.background;
        if *popup == Popup::Start {
            let look = &self.config.start.look;
            corners = look.corners.unwrap_or(corners).clamp(0.0, 32.0);
            background = with_opacity(background, look.opacity.max(0.3));
        }
        ui.fill(panel, corners, background);
        let end = match popup {
            Popup::Start => self.draw_start(ui, panel),
            Popup::Calendar => self.draw_calendar(ui, panel),
            Popup::Notifications => self.draw_notice_list(ui, panel),
            Popup::Clipboard => self.draw_copied(ui, panel),
            Popup::Tray(key) => self.draw_tray_menu(ui, panel, key),
            Popup::App(app) => self.draw_app_menu(ui, panel, app),
            Popup::Bar => self.draw_bar_menu(ui, panel),
            Popup::Desktop => self.draw_desktop_menu(ui, panel),
            Popup::File(path) => self.draw_file_menu(ui, panel, path),
            Popup::Rename(path) => self.draw_rename(ui, panel, path),
            Popup::Delete => self.draw_delete(ui, panel),
            Popup::Trust(path) => self.draw_trust(ui, panel, path),
            Popup::Widget(index) => self.draw_widget_menu(ui, panel, *index),
            Popup::ShutDown => self.draw_shut_down(ui, panel),
            Popup::Keyboard => self.draw_keyboard(ui, panel),
            Popup::Sound(_) | Popup::Network | Popup::Bluetooth | Popup::Power => {
                self.draw_panel(ui, panel, popup)
            }
        };
        ui.outline(panel, corners, ui.theme.border);
        let wanted = (end - y).min(space).round();
        if wanted != ui.memory.height {
            ui.memory.height = wanted;
            ui.memory.again = true;
        }
        panel
    }

    fn draw_panel(&mut self, ui: &mut Ui, panel: Rect, popup: &Popup) -> f32 {
        let place = Place {
            x: panel.x + PAD,
            width: panel.w - 2.0 * PAD,
        };
        let mut y = panel.y + 12.0;
        let (status, system) = (&mut self.status, &self.system);
        let page = match popup {
            Popup::Sound(which) => {
                // The one that was clicked comes first.
                let other = match which {
                    Which::Speaker => Which::Microphone,
                    Which::Microphone => Which::Speaker,
                };
                y = panels::sound(ui, place, y, *which, status, system) + 6.0;
                y = panels::sound(ui, place, y, other, status, system);
                "sound"
            }
            Popup::Network => {
                // Many networks scroll, so that the switch stays in reach.
                let height = (ui.size().1 - 60.0).min(400.0);
                let known = ui.memory.height - 12.0 - 52.0;
                let area = Rect::new(panel.x, y, panel.w, known.clamp(80.0, height));
                let top = ui.begin_scroll("networks", area);
                let mut end = panels::network(ui, place, top, &mut self.network, status, system);
                end = panels::message(ui, place, end, status);
                ui.end_scroll(end);
                y += (end - top).clamp(80.0, height);
                "network"
            }
            Popup::Bluetooth => {
                let state = &mut self.bluetooth;
                y = panels::question(ui, place, y, status);
                y = panels::bluetooth(ui, place, y, state, status, system, false);
                y = panels::message(ui, place, y, status);
                "bluetooth"
            }
            _ => {
                y = panels::power(ui, place, y, status, system);
                y = panels::message(ui, place, y, status);
                "power"
            }
        };
        ui.fill(
            Rect::new(panel.x, y + 4.0, panel.w, 1.0),
            0.0,
            ui.theme.border,
        );
        let row = Rect::new(panel.x + 6.0, y + 9.0, panel.w - 12.0, 32.0);
        let label = t("More settings", "Další nastavení");
        if ui.line("more", row, Some("settings"), label, false).left() {
            self.open_settings(page);
        }
        y + 47.0
    }

    pub fn open_settings(&mut self, page: &str) {
        self.close_popup();
        if let Some(app) = desktop::apps::find(SETTINGS_ID) {
            app.start_with(&[page]);
        }
    }

    fn draw_calendar(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let now = Local::now();
        let inner = Rect::new(panel.x + PAD, panel.y + 12.0, panel.w - 2.0 * PAD, 30.0);
        let time = now.format(self.config.clock.time_format()).to_string();
        ui.text(inner, Align::Left, ui.bold(22.0), &time);
        let date = format_date(&now, &self.config.clock.date_format);
        ui.text(inner, Align::Right, ui.dim(TEXT), &date);
        let mut y = inner.bottom() + 10.0;
        ui.fill(Rect::new(panel.x, y, panel.w, 1.0), 0.0, ui.theme.border);
        y += 8.0;
        let mut months = self.months;
        let end = self.draw_month(ui, inner, y, 34.0, &mut months);
        self.months = months;
        end + 10.0
    }

    /// Also for the widget. `months` counts from the current one.
    pub fn draw_month(
        &self,
        ui: &mut Ui,
        inner: Rect,
        mut y: f32,
        height: f32,
        months: &mut i32,
    ) -> f32 {
        let today = Local::now().date_naive();
        let month = match *months >= 0 {
            true => today.checked_add_months(Months::new(*months as u32)),
            false => today.checked_sub_months(Months::new(months.unsigned_abs())),
        };
        let month = month.and_then(|day| day.with_day(1)).unwrap_or(today);
        let title = format!("{} {}", lang::month(month.month()), month.year());
        let label = Rect::new(inner.x, y, inner.w, 28.0);
        ui.text(label, Align::Left, ui.bold(TEXT), &title);
        let button = |index: f32| Rect::new(inner.right() - index * 30.0, y, 28.0, 28.0);
        if ui.icon_button("earlier", button(2.0), "up") {
            *months -= 1;
        }
        if ui.icon_button("later", button(1.0), "down") {
            *months += 1;
        }
        let steps = ui.scrolled_steps();
        if steps != 0 {
            *months += steps;
            ui.memory.again = true;
        }
        y += 34.0;

        let size = inner.w / 7.0;
        for day in 0..7 {
            let area = Rect::new(inner.x + day as f32 * size, y, size, 24.0);
            ui.text(area, Align::Center, ui.dim(SMALL), lang::weekday(day));
        }
        y += 26.0;
        let first = first_shown(month);
        for index in 0..42 {
            let Some(day) = first.checked_add_days(Days::new(index)) else {
                break;
            };
            let column = (index % 7) as f32;
            let row = (index / 7) as f32;
            let area = Rect::new(inner.x + column * size, y + row * height, size, height);
            let mut style = ui.style(TEXT);
            if day == today {
                let (x, y) = area.middle();
                let half = height / 2.0 - 2.0;
                let circle = Rect::new(x - half, y - half, 2.0 * half, 2.0 * half);
                ui.fill(circle, half, ui.theme.accent);
                style.color = ui.theme.on_accent;
            } else if day.month() != month.month() {
                style = ui.dim(TEXT);
                style.color[3] /= 2;
            }
            ui.text(area, Align::Center, style, &day.day().to_string());
        }
        y + 6.0 * height
    }

    fn draw_keyboard(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let mut y = panel.y + 6.0;
        for (index, layout) in self.config.keyboard.layouts.clone().iter().enumerate() {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            let name = self.layout_names.iter().find(|(code, _)| code == layout);
            let name = name.map_or(layout.as_str(), |(_, name)| name);
            let selected = index as u32 == self.layout;
            if ui.line(("layout", index), row, None, name, selected).left() {
                self.set_layout(index as u32);
                self.close_popup();
            }
            y += LINE;
        }
        self.settings_line(
            ui,
            panel,
            y,
            t("Keyboard settings", "Nastavení klávesnice"),
            "keyboard",
        )
    }

    pub fn settings_line(
        &mut self,
        ui: &mut Ui,
        panel: Rect,
        y: f32,
        label: &str,
        page: &str,
    ) -> f32 {
        ui.fill(
            Rect::new(panel.x, y + 5.0, panel.w, 1.0),
            0.0,
            ui.theme.border,
        );
        let row = Rect::new(panel.x + 6.0, y + 11.0, panel.w - 12.0, LINE);
        if ui
            .line("settings", row, Some("settings"), label, false)
            .left()
        {
            self.open_settings(page);
        }
        row.bottom() + 6.0
    }

    fn draw_bar_menu(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let pages = [
            (
                "taskbar",
                t("Edit the taskbar", "Upravit hlavní panel"),
                "taskbar",
            ),
            (
                "start",
                t("Start menu settings", "Nastavení nabídky Start"),
                "start",
            ),
            (
                "picture",
                t("Wallpaper and colors", "Tapeta a barvy"),
                "look",
            ),
        ];
        let mut y = panel.y + 6.0;
        for (icon, label, page) in pages {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            if ui.line(page, row, Some(icon), label, false).left() {
                self.open_settings(page);
            }
            y += LINE;
        }
        y + 6.0
    }

    fn draw_app_menu(&mut self, ui: &mut Ui, panel: Rect, id: &str) -> f32 {
        let mut y = panel.y + 6.0;
        let mut row = || {
            y += LINE;
            Rect::new(panel.x + 6.0, y - LINE, panel.w - 12.0, LINE)
        };
        let windows = (self.buttons.iter())
            .find(|button| button.app == id)
            .map(|button| button.windows.clone())
            .unwrap_or_default();
        for (index, window) in windows.iter().enumerate() {
            let line = ui.line(
                ("window", index),
                row(),
                Some("window"),
                &window.title,
                window.active,
            );
            if line.left() {
                self.click(Click::Show(window.id.clone()), id);
                self.close_popup();
            }
        }
        let app = self.apps.get(id).cloned();
        if let Some(app) = app.filter(|app| !app.command.is_empty()) {
            if ui.line("new", row(), Some("plus"), &app.name, false).left() {
                app.start();
                self.close_popup();
            }
            let pinned = self
                .config
                .taskbar
                .pinned
                .iter()
                .any(|pinned| *pinned == app.id);
            let label = pin_label(pinned);
            if ui.line("pin", row(), Some("pin"), label, false).left() {
                self.change_config(|config| toggle_pin(&mut config.taskbar.pinned, &app));
                self.close_popup();
            }
        }
        if !windows.is_empty() {
            let label = match windows.len() {
                1 => t("Close window", "Zavřít okno"),
                _ => t("Close all windows", "Zavřít všechna okna"),
            };
            if ui.line("close", row(), Some("close"), label, false).left() {
                for window in &windows {
                    self.close_window(&window.id);
                }
                self.close_popup();
            }
        }
        y + 6.0
    }

    pub fn open_tray_menu(&mut self, item: &tray::Item, bar: usize, area: Rect) {
        let popup = Popup::Tray(item.key());
        let was_open = self.is_open(&popup);
        self.close_popup();
        if !was_open {
            // It opens when the app answers.
            self.wanted_menu = Some((item.key(), bar, area));
            self.system.open_menu(item);
        }
    }

    fn draw_tray_menu(&mut self, ui: &mut Ui, panel: Rect, key: &str) -> f32 {
        let item = self.status.tray.iter().find(|item| item.key() == key);
        let Some(item) = item.cloned() else {
            return panel.y + 20.0;
        };
        // Below a line, its own lines can be opened.
        let area = Rect::new(0.0, panel.y + 6.0, panel.w, panel.h - 12.0);
        let mut y = ui.begin_scroll("menu", area);
        let start = y;
        let mut closed_level = None;
        for (index, line) in self.status.tray_menu.clone().iter().enumerate() {
            if closed_level.is_some_and(|level| line.level > level) {
                continue;
            }
            closed_level = None;
            if line.separator {
                let divider = Rect::new(panel.x, y + 4.0, panel.w, 1.0);
                ui.fill(divider, 0.0, ui.theme.border);
                y += 9.0;
                continue;
            }
            let indent = line.level as f32 * 14.0;
            let row = Rect::new(panel.x + 6.0 + indent, y, panel.w - 12.0 - indent, 30.0);
            y += 30.0;
            if !line.enabled {
                let text = Rect::new(row.x + 12.0, row.y, row.w - 20.0, row.h);
                ui.text(text, Align::Left, ui.dim(TEXT), &line.label);
                continue;
            }
            let clicked = ui
                .line(("menu", index), row, None, &line.label, false)
                .left();
            let end = (row.right() - 14.0, row.middle().1);
            if line.checked {
                ui.icon("check", end, 14.0, ui.theme.text);
            }
            if line.parent {
                let open = ui.flag(("submenu", key, index));
                ui.icon(
                    if open { "up" } else { "down" },
                    end,
                    12.0,
                    ui.theme.text_dim,
                );
                if clicked {
                    ui.set_flag(("submenu", key, index), !open);
                }
                if !open {
                    closed_level = Some(line.level);
                }
            } else if clicked {
                self.system.click_menu(&item, line);
                self.close_popup();
            }
        }
        ui.end_scroll(y);
        panel.y + 12.0 + (y - start).max(20.0)
    }

    pub fn draw_tray_icon(&self, ui: &mut Ui, area: Rect, item: &tray::Item) {
        let (x, y) = area.middle();
        let size = (16.0 * ui.scale()).round() as u32;
        let picture = item.picture.as_ref().and_then(|picture| {
            let mut picture = icons::resize(Pixmap::clone(picture), size)?;
            if item.plain {
                icons::paint_over(&mut picture, ui.theme.text);
            }
            Some(Arc::new(picture))
        });
        match picture {
            Some(picture) => {
                let area = Rect::new(x - 8.0, y - 8.0, 16.0, 16.0);
                ui.photo(area, picture.as_ref().as_ref())
            }
            None => ui.app_icon(&App::unknown(&item.title), (x, y), 16.0),
        }
    }
}

pub fn pin_label(pinned: bool) -> &'static str {
    match pinned {
        true => t("Unpin from taskbar", "Odepnout z hlavního panelu"),
        false => t("Pin to taskbar", "Připnout na hlavní panel"),
    }
}

pub fn toggle_pin(pinned: &mut Vec<String>, app: &App) {
    match pinned.iter().position(|id| *id == app.id) {
        Some(index) => {
            pinned.remove(index);
        }
        None => pinned.push(app.id.clone()),
    }
}

/// The Monday on or before the first of a month.
fn first_shown(month: NaiveDate) -> NaiveDate {
    let before = month.weekday().num_days_from_monday() as u64;
    month.checked_sub_days(Days::new(before)).unwrap_or(month)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendars_start_on_monday() {
        let day = |month, day| NaiveDate::from_ymd_opt(2026, month, day).unwrap();
        assert_eq!(first_shown(day(12, 1)), day(11, 30));
        assert_eq!(first_shown(day(6, 1)), day(6, 1));
    }
}
