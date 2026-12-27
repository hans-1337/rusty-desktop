// SPDX-License-Identifier: GPL-3.0-only

//! The menu of a right click on the desktop. Which items it has can be changed
//! in the Settings app.
//!
//! A new kind of item also needs a line in `Action` (config.rs), and a name in
//! `menus.rs`.

use desktop::{
    apps::{self, start_command},
    canvas::Rect,
    config::{Action, MenuItem},
    files,
    menus::{action_icon, action_name, is_available},
    ui::Ui,
};

use crate::{Taskbar, popups::LINE};

/// The height of a thin line between the items.
const DIVIDER: f32 = 9.0;

impl Taskbar {
    /// What can be used. Lines only stay between two items.
    fn desktop_menu(&self) -> Vec<MenuItem> {
        let mut items: Vec<MenuItem> = Vec::new();
        let line = MenuItem::Action(Action::Line);
        let paste = MenuItem::Action(Action::Paste);
        let has_files = self.clipboard.has_files();
        for item in &self.config.desktop_menu.items {
            let useless = *item == paste && !has_files
                || *item == line && items.last().is_none_or(|last| *last == line);
            if !useless && is_available(item, &self.config.modules, self.config.desktop_icons.on) {
                items.push(item.clone());
            }
        }
        if items.last() == Some(&line) {
            items.pop();
        }
        items
    }

    /// Zero if there is nothing in it.
    pub fn desktop_menu_height(&self) -> f32 {
        let items = self.desktop_menu();
        if items.is_empty() {
            return 0.0;
        }
        let height = |item: &MenuItem| match item {
            MenuItem::Action(Action::Line) => DIVIDER,
            _ => LINE,
        };
        items.iter().map(height).sum::<f32>() + 12.0
    }

    pub fn draw_desktop_menu(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        // A small screen may be too low for it.
        let area = Rect::new(0.0, panel.y + 6.0, panel.w, panel.h - 12.0);
        let start = ui.begin_scroll("menu", area);
        let mut y = start;
        for (index, item) in self.desktop_menu().iter().enumerate() {
            if *item == MenuItem::Action(Action::Line) {
                let line = Rect::new(panel.x, y + 4.0, panel.w, 1.0);
                ui.fill(line, 0.0, ui.theme.border);
                y += DIVIDER;
                continue;
            }
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            y += LINE;
            let clicked = match item {
                MenuItem::Action(action) => {
                    let label = action_name(*action, self.config.look.dark);
                    let icon = action_icon(*action);
                    ui.line(index, row, Some(icon), label, false).left()
                }
                MenuItem::App { app } => {
                    if !self.apps.contains_key(app)
                        && let Some(found) = apps::find(app)
                    {
                        self.apps.insert(app.clone(), found);
                    }
                    let app = self.apps.get(app);
                    let label = app.map_or("", |app| &app.name);
                    // The empty icon keeps the place for the one of the app.
                    let clicked = ui.line(index, row, Some(""), label, false).left();
                    if let Some(app) = app {
                        ui.app_icon(app, (row.x + 20.0, row.middle().1), 18.0);
                    }
                    clicked
                }
                MenuItem::Command { name, .. } => {
                    ui.line(index, row, Some("bolt"), name, false).left()
                }
            };
            if clicked {
                self.close_popup();
                self.use_menu_item(item);
            }
        }
        ui.end_scroll(y);
        panel.y + 12.0 + (y - start)
    }

    fn use_menu_item(&mut self, item: &MenuItem) {
        match item {
            MenuItem::Action(Action::NewFolder) => self.create_file(files::new_folder),
            MenuItem::Action(Action::NewFile) => self.create_file(files::new_file),
            MenuItem::Action(Action::Paste) => self.paste_icons(),
            MenuItem::Action(Action::SortIcons) => self.sort_icons(),
            MenuItem::Action(Action::Terminal) => run_command("terminal"),
            MenuItem::Action(Action::Files) => run_command("files"),
            MenuItem::Action(Action::Screenshot) => run_command("screenshot"),
            MenuItem::Action(Action::Lock) => run_command("lock"),
            MenuItem::Action(Action::Wallpaper) => self.open_settings("wallpaper"),
            MenuItem::Action(Action::Widgets) => self.open_settings("widgets"),
            MenuItem::Action(Action::Displays) => self.open_settings("displays"),
            MenuItem::Action(Action::Taskbar) => self.open_settings("taskbar"),
            MenuItem::Action(Action::Settings) => self.open_settings(""),
            MenuItem::Action(Action::DarkMode) => {
                self.change_config(|config| config.look.dark = !config.look.dark);
            }
            MenuItem::Action(Action::ShowDesktop) => self.show_desktop(),
            MenuItem::Action(Action::Line) => {}
            MenuItem::App { app } => {
                if let Some(app) = self.apps.get(app) {
                    app.start();
                }
            }
            MenuItem::Command { command, .. } => {
                start_command(&["sh", "-c", command].map(String::from));
            }
        }
    }
}

/// Runs one of the commands of `commands.rs`, in a program of its own.
pub fn run_command(command: &str) {
    match std::env::current_exe() {
        Ok(program) => start_command(&[program.to_string_lossy().into(), command.into()]),
        Err(err) => eprintln!("Couldn't run \"{command}\": {err}"),
    }
}
