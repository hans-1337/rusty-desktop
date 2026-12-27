// SPDX-License-Identifier: GPL-3.0-only

//! The Start menu.

use std::env;

use desktop::{
    apps::{self, App},
    canvas::Rect,
    config::Layout,
    lang::t,
    modules::Module,
    system::run,
    ui::{Align, Key, Kind, SMALL, TEXT, Ui},
};

use crate::{
    Taskbar,
    desktop_menu::run_command,
    popups::{LINE, pin_label, toggle_pin},
};

const PAD: f32 = 20.0;
/// The height of an app in the list.
const ROW: f32 = 42.0;

#[derive(Default)]
pub struct StartMenu {
    apps: Vec<App>,
    search: String,
    /// Show all apps, not just the pinned ones.
    all: bool,
    /// The app that Enter starts.
    selected: usize,
    /// The app with an open menu, and where that is.
    menu: Option<(App, (f32, f32))>,
}

impl StartMenu {
    pub fn open(all: bool) -> Self {
        StartMenu {
            apps: apps::all(),
            all,
            ..Default::default()
        }
    }
}

impl Taskbar {
    pub fn start_width(&self) -> f32 {
        let config = &self.config.start;
        match config.layout {
            Layout::List => 340.0,
            Layout::Grid => {
                let columns = config.columns.clamp(3, 10) as f32;
                (columns * self.start_cell().0 + 2.0 * PAD).max(340.0)
            }
        }
    }

    /// The size of one app in the grid.
    fn start_cell(&self) -> (f32, f32) {
        let config = &self.config.start;
        let icon = config.icon_size.clamp(16.0, 96.0);
        match config.labels {
            true => ((icon + 50.0).max(88.0), icon + 48.0),
            false => (icon + 32.0, icon + 32.0),
        }
    }

    pub fn draw_start(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let config = self.config.start.clone();
        let (left, width) = (panel.x + PAD, panel.w - 2.0 * PAD);
        let mut y = panel.y + PAD;

        if ui.input.key == Some(Key::Escape) {
            if self.start.menu.take().is_none() {
                self.close_popup();
            }
            ui.memory.again = true;
        }
        // While the menu of an app is open, nothing below it reacts.
        let menu = self.start.menu.clone();

        if config.search {
            let area = Rect::new(left, y, width, 36.0);
            let hint = t("Type to search for apps", "Pište a hledejte aplikace");
            if ui.field("search", area, &mut self.start.search, hint, false, true) {
                self.start.selected = 0;
                ui.memory.scroll_to_top("apps");
            }
            y += 50.0;
        }

        let searching = !self.start.search.trim().is_empty();
        let shown: Vec<App> = if searching {
            let found = apps::search(&self.start.apps, &self.start.search);
            found.into_iter().cloned().collect()
        } else if self.start.all {
            self.start.apps.clone()
        } else {
            let pinned = config.pinned.iter();
            pinned
                .filter_map(|id| self.start.apps.iter().find(|app| app.id == *id))
                .cloned()
                .collect()
        };

        let title = match (searching, self.start.all) {
            (true, _) => t("Found", "Nalezeno"),
            (_, true) => t("All apps", "Všechny aplikace"),
            _ => t("Pinned", "Připnuté"),
        };
        let row = Rect::new(left, y, width, 28.0);
        ui.text(row, Align::Left, ui.bold(TEXT), title);
        if !searching {
            let label = match self.start.all {
                true => t("Pinned", "Připnuté"),
                false => t("All apps", "Všechny aplikace"),
            };
            let size = ui.text_width(label, ui.style(TEXT)) + 24.0;
            let button = Rect::new(row.right() - size, y, size, 28.0);
            if ui.button("all", button, label, Kind::Normal) {
                self.start.all = !self.start.all;
                self.start.selected = 0;
                ui.memory.scroll_to_top("apps");
            }
        }
        y += 38.0;

        let columns = match config.layout {
            Layout::Grid => (width / self.start_cell().0).floor().max(1.0) as usize,
            Layout::List => 1,
        };
        let cell = match config.layout {
            Layout::Grid => (width / columns as f32, self.start_cell().1),
            Layout::List => (width, ROW),
        };
        let rows = match config.layout {
            Layout::Grid => config.rows.clamp(1, 8) as f32,
            Layout::List => config.rows.clamp(1, 8) as f32 * 2.5,
        };
        let footer = if config.user || config.power {
            56.0
        } else {
            12.0
        };
        let space = ui.size().1 - (y - panel.y) - footer;
        let area = Rect::new(panel.x + 8.0, y, panel.w - 16.0, (rows * cell.1).min(space));

        self.move_selection(ui, columns, shown.len());
        let row_height = cell.1;
        if ui.input.key.is_some() {
            let top = (self.start.selected / columns) as f32 * row_height;
            ui.scroll_to("apps", area.h, top, top + row_height);
        }
        let top = ui.begin_scroll("apps", area);
        let mut start = None;
        for (index, app) in shown.iter().enumerate() {
            let x = left + (index % columns) as f32 * cell.0;
            let y = top + (index / columns) as f32 * row_height;
            let cell = Rect::new(x, y, cell.0, cell.1);
            // Most apps are out of sight, don't load their icons yet.
            if cell.bottom() < area.y || cell.y > area.bottom() {
                continue;
            }
            let response = ui.touch(("start app", &app.id), cell);
            let box_area = cell.inset(2.0);
            if searching && index == self.start.selected {
                ui.fill(box_area, ui.radius(), ui.theme.control);
            }
            ui.highlight(box_area, ui.radius(), response);
            let icon = config.icon_size.clamp(16.0, 96.0);
            let style = ui.style(SMALL);
            match config.layout {
                Layout::Grid if config.labels => {
                    ui.app_icon(app, (cell.middle().0, y + 10.0 + icon / 2.0), icon);
                    let text = Rect::new(x + 5.0, y + icon + 15.0, cell.w - 10.0, 24.0);
                    ui.text(text, Align::Center, style, &app.name);
                }
                Layout::Grid => ui.app_icon(app, cell.middle(), icon),
                Layout::List => {
                    let icon = icon.min(ROW - 12.0);
                    let (_, middle) = cell.middle();
                    ui.app_icon(app, (x + 10.0 + icon / 2.0, middle), icon);
                    let text = Rect::new(x + icon + 24.0, y, cell.w - icon - 30.0, cell.h);
                    ui.text(text, Align::Left, ui.style(TEXT), &app.name);
                }
            }
            if response.left() {
                start = Some(app.clone());
            } else if response.right() {
                self.start.menu = ui.memory.mouse.map(|mouse| (app.clone(), mouse));
            }
        }
        if shown.is_empty() {
            let text = match searching {
                true => t("Nothing found", "Nic nenalezeno"),
                false => t(
                    "Right-click an app to pin it here",
                    "Aplikaci sem připnete pravým tlačítkem",
                ),
            };
            let place = Rect::new(left, top, width, 40.0);
            ui.text(place, Align::Center, ui.dim(TEXT), text);
        }
        let count = shown.len().div_ceil(columns).max(1) as f32;
        ui.end_scroll(top + count * row_height);
        if ui.input.key == Some(Key::Enter) && searching {
            start = shown.get(self.start.selected).cloned();
        }
        y = area.bottom();

        if config.user || config.power {
            y += 8.0;
            ui.fill(Rect::new(panel.x, y, panel.w, 1.0), 0.0, ui.theme.border);
            let row = Rect::new(left, y + 6.0, width, 36.0);
            if config.user {
                let name = user_name();
                ui.icon("user", (left + 10.0, row.middle().1), 16.0, ui.theme.text);
                let text = Rect::new(left + 28.0, row.y, width - 120.0, row.h);
                ui.text(text, Align::Left, ui.style(TEXT), &name);
            }
            let button = |index: f32| Rect::new(row.right() - index * 38.0, row.y, 36.0, 36.0);
            if config.power {
                let place = button(1.0);
                if self.flyout.is_some() {
                    ui.fill(place, ui.radius(), ui.theme.control);
                }
                if ui.icon_button("power", place, "power") {
                    self.toggle_shut_down();
                } else if ui.input.release.is_some() {
                    // A click somewhere else in the Start menu.
                    self.close_flyout();
                }
            }
            let place = button(if config.power { 2.0 } else { 1.0 });
            if ui.icon_button("open settings", place, "settings") {
                self.open_settings("");
            }
            y += 48.0;
        } else {
            y += footer;
        }

        if let Some((app, mouse)) = menu {
            self.draw_start_menu(ui, panel, &app, mouse);
        } else if let Some(app) = start {
            self.close_popup();
            app.start();
        }
        y
    }

    fn move_selection(&mut self, ui: &mut Ui, columns: usize, count: usize) {
        let selected = &mut self.start.selected;
        match ui.input.key {
            Some(Key::Down) => *selected += columns,
            Some(Key::Up) => *selected = selected.saturating_sub(columns),
            Some(Key::Tab) => *selected += 1,
            Some(Key::Right) if columns > 1 => *selected += 1,
            Some(Key::Left) if columns > 1 => *selected = selected.saturating_sub(1),
            _ => return,
        }
        *selected = (*selected).min(count.saturating_sub(1));
        ui.memory.again = true;
    }

    /// The menu of a right click on an app.
    fn draw_start_menu(&mut self, ui: &mut Ui, panel: Rect, app: &App, (x, y): (f32, f32)) {
        // A click anywhere else closes it.
        let outside = ui.touch("outside", panel).clicked.is_some();
        let icons = self.config.desktop_icons.on;
        let size = (230.0, if icons { 3.0 } else { 2.0 } * 34.0 + 12.0);
        let area = Rect::new(
            x.min(panel.right() - size.0 - 8.0),
            y.min(panel.bottom() - size.1 - 8.0),
            size.0,
            size.1,
        );
        ui.fill(area, ui.radius(), ui.theme.card);
        ui.outline(area, ui.radius(), ui.theme.border);
        let row = |index: f32| {
            Rect::new(
                area.x + 6.0,
                area.y + 6.0 + index * 34.0,
                size.0 - 12.0,
                34.0,
            )
        };
        let contains = |list: &[String]| list.iter().any(|id| *id == app.id);
        let label = match contains(&self.config.start.pinned) {
            true => t("Unpin from Start", "Odepnout ze Startu"),
            false => t("Pin to Start", "Připnout na Start"),
        };
        let start = ui
            .line("pin start", row(0.0), Some("start"), label, false)
            .left();
        let label = pin_label(contains(&self.config.taskbar.pinned));
        let taskbar = ui
            .line("pin taskbar", row(1.0), Some("pin"), label, false)
            .left();
        if start {
            self.change_config(|config| toggle_pin(&mut config.start.pinned, app));
        }
        if taskbar {
            self.change_config(|config| toggle_pin(&mut config.taskbar.pinned, app));
        }
        let mut desktop = false;
        if icons {
            let label = match self.is_on_desktop(app) {
                true => t("Remove from desktop", "Odebrat z plochy"),
                false => t("Add to desktop", "Přidat na plochu"),
            };
            desktop = ui
                .line("desktop", row(2.0), Some("desktop"), label, false)
                .left();
        }
        if desktop {
            self.toggle_on_desktop(app);
        }
        if start || taskbar || desktop || outside {
            self.start.menu = None;
            ui.memory.again = true;
        }
    }

    /// What the power button offers: an icon, which is also its name in the code,
    /// and a label.
    fn shut_down_choices(&self) -> Vec<(&'static str, &'static str)> {
        let mut choices = vec![
            ("sleep", t("Sleep", "Spánek")),
            ("sign-out", t("Sign out", "Odhlásit")),
            ("power", t("Shut down", "Vypnout")),
            ("restart", t("Restart", "Restartovat")),
        ];
        if Module::Lock.command(&self.config.modules).is_some() {
            choices.insert(0, ("lock", t("Lock", "Zamknout")));
        }
        choices
    }

    pub fn shut_down_height(&self) -> f32 {
        self.shut_down_choices().len() as f32 * LINE + 12.0
    }

    pub fn draw_shut_down(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let mut y = panel.y + 6.0;
        for (icon, label) in self.shut_down_choices() {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            y += LINE;
            if !ui.line(icon, row, Some(icon), label, false).left() {
                continue;
            }
            self.close_popup();
            if icon == "lock" {
                run_command("lock");
                continue;
            }
            // In the test window (dev-window.sh) the real computer stays on.
            if env::var_os("DESKTOP_TEST").is_some() {
                eprintln!("Test window: \"{label}\" was clicked, nothing happens");
                continue;
            }
            self.system.task(move || match icon {
                "sleep" => run("systemctl", &["suspend"]),
                "restart" => run("systemctl", &["reboot"]),
                "power" => run("systemctl", &["poweroff"]),
                _ => {
                    let session = env::var("XDG_SESSION_ID").unwrap_or_default();
                    run("loginctl", &["terminate-session", &session])
                }
            });
        }
        y + 6.0
    }
}

fn user_name() -> String {
    env::var("USER").unwrap_or_default()
}
