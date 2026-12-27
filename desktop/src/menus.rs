// SPDX-License-Identifier: GPL-3.0-only

//! What the items of the desktop's menu are called. Both the taskbar and the
//! Settings app show them.

use crate::{
    apps,
    config::{Action, MenuItem, Modules, WidgetKind},
    lang::t,
    modules::Module,
};

/// `dark` tells whether dark mode is on, as one item switches that.
pub fn action_name(action: Action, dark: bool) -> &'static str {
    match action {
        Action::NewFolder => t("New folder", "Nová složka"),
        Action::NewFile => t("New text file", "Nový textový soubor"),
        Action::Paste => t("Paste", "Vložit"),
        Action::SortIcons => t("Sort the icons", "Seřadit ikony"),
        Action::Terminal => t("Open the terminal", "Otevřít terminál"),
        Action::Files => t("Files", "Soubory"),
        Action::Screenshot => t("Take a screenshot", "Vyfotit obrazovku"),
        Action::Wallpaper => t("Wallpaper and colors", "Tapeta a barvy"),
        Action::Widgets => t("Widgets", "Widgety"),
        Action::Displays => t("Display settings", "Nastavení obrazovky"),
        Action::Taskbar => t("Edit the taskbar", "Upravit hlavní panel"),
        Action::Settings => t("Settings", "Nastavení"),
        Action::DarkMode if dark => t("Light mode", "Světlý režim"),
        Action::DarkMode => t("Dark mode", "Tmavý režim"),
        Action::ShowDesktop => t("Show desktop", "Zobrazit plochu"),
        Action::Lock => t("Lock the screen", "Zamknout obrazovku"),
        Action::Line => t("Line", "Čára"),
    }
}

pub fn action_icon(action: Action) -> &'static str {
    match action {
        Action::NewFolder => "folder",
        Action::NewFile => "file",
        Action::Paste => "paste",
        Action::SortIcons => "sort",
        Action::Terminal => "terminal",
        Action::Files => "files",
        Action::Screenshot => "camera",
        Action::Wallpaper => "picture",
        Action::Widgets => "widgets",
        Action::Displays => "display",
        Action::Taskbar => "taskbar",
        Action::Settings => "settings",
        Action::DarkMode => "sun",
        Action::ShowDesktop => "desktop",
        Action::Lock => "lock",
        Action::Line => "line",
    }
}

pub fn widget_name(kind: WidgetKind) -> &'static str {
    match kind {
        WidgetKind::Clock => t("Clock", "Hodiny"),
        WidgetKind::AnalogClock => t("Clock with hands", "Hodiny s ručičkami"),
        WidgetKind::Calendar => t("Calendar", "Kalendář"),
        WidgetKind::Hardware => t("Hardware", "Hardware"),
        WidgetKind::Battery => t("Battery", "Baterie"),
    }
}

pub fn widget_icon(kind: WidgetKind) -> &'static str {
    match kind {
        WidgetKind::Clock | WidgetKind::AnalogClock => "clock",
        WidgetKind::Calendar => "calendar",
        WidgetKind::Hardware => "speed",
        WidgetKind::Battery => "battery",
    }
}

/// Whether the program for an item is installed. `icons` tells whether files are
/// shown on the desktop.
pub fn is_available(item: &MenuItem, modules: &Modules, icons: bool) -> bool {
    let module = match item {
        MenuItem::Action(
            Action::NewFolder | Action::NewFile | Action::SortIcons | Action::Paste,
        ) => return icons,
        MenuItem::Action(Action::Terminal) => Module::Terminal,
        MenuItem::Action(Action::Files) => Module::Files,
        MenuItem::Action(Action::Screenshot) => Module::Screenshot,
        MenuItem::Action(Action::Lock) => Module::Lock,
        MenuItem::App { app } => return apps::find(app).is_some(),
        _ => return true,
    };
    module.command(modules).is_some()
}
