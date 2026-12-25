// SPDX-License-Identifier: GPL-3.0-only

//! The files and folders on the desktop. They are in a see-through window that
//! lies on the wallpaper, on the first screen.
//!
//! What happens to the files themselves is in `files.rs` of the library.

use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use desktop::{
    apps::{self, App},
    canvas::Rect,
    files::{self, Entry, Place, Places, arrange, complain, file_name},
    lang::t,
    theme::with_opacity,
    ui::{Align, Key, SMALL, Ui},
    wayland::watch_folder,
};
use smithay_client_toolkit::{
    reexports::client::protocol::wl_output::WlOutput,
    seat::keyboard::Keysym,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};

use crate::{
    Taskbar, View,
    popups::{LINE, Popup, pin_label, toggle_pin},
};

/// Between the icons and the edge of the screen.
const EDGE: f32 = 8.0;
/// The height of one line of a name.
const TEXT_LINE: f32 = 17.0;
/// Two clicks within this time open a file.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);

pub struct DesktopIcons {
    pub window: Option<IconWindow>,
    folder: PathBuf,
    entries: Vec<Entry>,
    /// Where the user put them.
    places: Places,
    selected: Option<PathBuf>,
    last_click: Option<(PathBuf, Instant)>,
    /// Something in the folder changed.
    outdated: bool,
    /// Where the menu of the desktop was opened: new files appear there.
    pub menu_at: (f32, f32),
    /// What was typed as the new name of a file.
    new_name: String,
    /// It was created just now.
    is_new: bool,
    /// Keys are for the icons, not for a window.
    pub has_keyboard: bool,
}

pub struct IconWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
}

impl DesktopIcons {
    pub fn new() -> Self {
        DesktopIcons {
            window: None,
            folder: files::desktop_folder(),
            entries: Vec::new(),
            places: files::load_places(),
            selected: None,
            last_click: None,
            outdated: true,
            menu_at: (0.0, 0.0),
            new_name: String::new(),
            is_new: false,
            has_keyboard: false,
        }
    }

    fn entry(&self, path: &Path) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    fn selected(&self) -> Option<&Entry> {
        self.entry(self.selected.as_deref()?)
    }
}

/// How the icons are spread over the window.
struct Grid {
    icon: f32,
    cell: (f32, f32),
    /// Columns and rows.
    size: Place,
}

impl Grid {
    fn new(icon: f32, (width, height): (f32, f32)) -> Self {
        let icon = icon.clamp(16.0, 128.0);
        let cell = ((icon + 40.0).max(92.0), icon + 2.0 * TEXT_LINE + 20.0);
        let count = |space: f32, one: f32| ((space - 2.0 * EDGE) / one).floor().max(1.0) as usize;
        Grid {
            icon,
            cell,
            size: (count(width, cell.0), count(height, cell.1)),
        }
    }

    fn area(&self, (column, row): Place) -> Rect {
        let (width, height) = self.cell;
        let x = EDGE + column as f32 * width;
        let y = EDGE + row as f32 * height;
        Rect::new(x, y, width, height)
    }

    /// The place at a point, or the nearest one.
    fn place(&self, (x, y): (f32, f32)) -> Place {
        let nearest = |position: f32, one: f32, count: usize| {
            (((position - EDGE) / one).max(0.0) as usize).min(count - 1)
        };
        let (columns, rows) = self.size;
        (
            nearest(x, self.cell.0, columns),
            nearest(y, self.cell.1, rows),
        )
    }
}

impl Taskbar {
    pub fn watch_desktop(&mut self) {
        let folder = &self.icons.folder;
        if self.config.desktop_icons.on
            && let Err(err) = std::fs::create_dir_all(folder)
        {
            eprintln!("Couldn't create the folder of the desktop: {err}");
        }
        let watching = watch_folder(&self.events, folder, |taskbar: &mut Taskbar| {
            taskbar.icons.outdated = true;
        });
        if let Err(err) = watching {
            eprintln!("Couldn't watch {}: {err}", folder.display());
        }
    }

    /// Opens or closes their window, and reads the folder again if needed.
    pub fn update_icons(&mut self) {
        if !self.config.desktop_icons.on {
            self.icons.window = None;
            return;
        }
        if self.icons.window.is_none() {
            self.open_icon_window();
        }
        if self.icons.outdated {
            self.read_desktop();
        }
    }

    fn read_desktop(&mut self) {
        self.icons.outdated = false;
        let entries = files::list(&self.icons.folder);
        if entries != self.icons.entries {
            // The others don't move when a file appears or goes away.
            self.keep_places();
            self.icons.entries = entries;
            let icons = &mut self.icons;
            let names: HashSet<_> = (icons.entries.iter())
                .map(|entry| file_name(&entry.path))
                .collect();
            icons.places.retain(|name, _| names.contains(name));
            if let Some(window) = &mut self.icons.window {
                window.view.needs_draw = true;
            }
        }
    }

    fn open_icon_window(&mut self) {
        let Some(bar) = self.bars.first() else {
            return;
        };
        let (output, scale) = (bar.output.clone(), bar.view.scale);
        let layer = self.create_layer(&output, Layer::Bottom, "desktop-icons");
        layer.set_anchor(Anchor::all());
        self.keep_off_bar(&layer);
        // It gets the keyboard with a click, and loses it to the next window.
        layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
        layer.commit();
        self.icons.window = Some(IconWindow {
            output,
            layer,
            // The size stays zero until the window manager is ready for it.
            view: View::new((0.0, 0.0), scale),
        });
    }

    fn grid(&self) -> Grid {
        let window = self.icons.window.as_ref();
        let size = window.map_or((0.0, 0.0), |window| window.view.size);
        Grid::new(self.config.desktop_icons.size, size)
    }

    /// Where every icon is.
    fn icon_places(&self, grid: &Grid) -> Vec<Place> {
        let entries = self.icons.entries.iter();
        let names: Vec<_> = entries.map(|entry| file_name(&entry.path)).collect();
        arrange(&names, &self.icons.places, grid.size)
    }

    pub fn draw_icons(&mut self, ui: &mut Ui) {
        let (width, height) = ui.size();
        let ground = ui.touch("ground", Rect::new(0.0, 0.0, width, height));
        if ground.hovered && ui.input.press.is_some() {
            self.icons.selected = None;
        }
        let mouse = ui.memory.mouse.unwrap_or_default();

        let grid = self.grid();
        let places = self.icon_places(&grid);
        let entries = self.icons.entries.clone();
        let mut carried = None;
        let mut open = None;
        let mut menu = None;
        for (index, entry) in entries.iter().enumerate() {
            let area = grid.area(places[index]).inset(2.0);
            let drag = ui.drag(("file", &entry.path), area);
            if drag.response.held && drag.moved.is_none() {
                self.icons.selected = Some(entry.path.clone());
            }
            if let Some(moved) = drag.moved {
                carried = Some((index, moved, drag.dropped));
                continue;
            }
            if self.icons.selected.as_ref() == Some(&entry.path) {
                let color = with_opacity(ui.theme.accent, 0.30);
                ui.fill(area, ui.radius(), color);
                ui.outline(area, ui.radius(), with_opacity(ui.theme.accent, 0.60));
            } else if drag.response.hovered {
                ui.fill(area, ui.radius(), [0xff, 0xff, 0xff, 0x1c]);
            }
            draw_entry(ui, entry, area, grid.icon);
            if drag.response.left() {
                let last = self.icons.last_click.take();
                let twice = last.is_some_and(|(path, time)| {
                    path == entry.path && time.elapsed() < DOUBLE_CLICK
                });
                match twice {
                    true => open = Some(entry),
                    false => self.icons.last_click = Some((entry.path.clone(), Instant::now())),
                }
            } else if drag.response.right() {
                menu = Some(entry);
            }
        }

        // The one in the hand is above all others.
        if let Some((index, moved, dropped)) = carried {
            let entry = &entries[index];
            let to = grid.place(mouse);
            let below = places.iter().position(|place| *place == to);
            let folder = below.filter(|below| *below != index && entries[*below].is_folder);
            if dropped {
                match folder {
                    Some(folder) => {
                        let result = files::move_into(&entry.path, &entries[folder].path);
                        self.file_result(result);
                    }
                    None => self.place_icon(index, to, &places),
                }
                return;
            }
            let target = grid.area(to).inset(2.0);
            let color = match folder {
                Some(_) => with_opacity(ui.theme.accent, 0.45),
                None => [0xff, 0xff, 0xff, 0x1c],
            };
            ui.fill(target, ui.radius(), color);
            let from = grid.area(places[index]).inset(2.0);
            let area = Rect::new(from.x + moved.0, from.y + moved.1, from.w, from.h);
            draw_entry(ui, entry, area, grid.icon);
        }

        if let Some(entry) = open {
            entry.open(&self.config.modules);
        } else if let Some(entry) = menu {
            let area = Rect::new(mouse.0, mouse.1, 1.0, 1.0);
            let height = self.file_menu(entry).len() as f32 * LINE + 12.0;
            self.open_on_icons(Popup::File(entry.path.clone()), height, area);
        } else if ground.right()
            && let Some(window) = &self.icons.window
        {
            let layer = window.layer.clone();
            self.open_desktop_menu(&layer, mouse);
        }
    }

    fn open_on_icons(&mut self, popup: Popup, height: f32, area: Rect) {
        if let Some(window) = &self.icons.window {
            let layer = window.layer.clone();
            self.open_on_desktop(&layer, popup, height, area);
        }
    }

    /// Remembers where every icon is now.
    fn keep_places(&mut self) {
        let window = self.icons.window.as_ref();
        let ready = window.is_some_and(|window| window.view.size.0 > 0.0);
        if !ready || self.icons.entries.is_empty() {
            return;
        }
        let places = self.icon_places(&self.grid());
        for (entry, place) in self.icons.entries.iter().zip(places) {
            self.icons.places.insert(file_name(&entry.path), place);
        }
        files::save_places(&self.icons.places);
    }

    /// Puts an icon somewhere else. If there is one already, they swap.
    fn place_icon(&mut self, index: usize, to: Place, places: &[Place]) {
        self.keep_places();
        let names = self.icons.entries.iter().map(|entry| &entry.path);
        for (other, path) in names.enumerate() {
            if other == index {
                self.icons.places.insert(file_name(path), to);
            } else if places[other] == to {
                self.icons.places.insert(file_name(path), places[index]);
            }
        }
        files::save_places(&self.icons.places);
    }

    pub fn sort_icons(&mut self) {
        self.icons.places.clear();
        files::save_places(&self.icons.places);
        self.redraw_all();
    }

    /// Creates a file or folder where the menu was opened, and asks for its name.
    pub fn create_file(&mut self, create: fn(&Path) -> io::Result<PathBuf>) {
        match create(&self.icons.folder) {
            Ok(path) => {
                self.keep_places();
                let grid = self.grid();
                let place = grid.place(self.icons.menu_at);
                if !self.icon_places(&grid).contains(&place) {
                    self.icons.places.insert(file_name(&path), place);
                    files::save_places(&self.icons.places);
                }
                self.icons.entries = files::list(&self.icons.folder);
                self.icons.selected = Some(path.clone());
                self.ask_name(path, "");
                self.icons.is_new = true;
            }
            Err(err) => self.file_result(Err(err)),
        }
    }

    fn ask_name(&mut self, path: PathBuf, name: &str) {
        let grid = self.grid();
        let index = (self.icons.entries.iter()).position(|entry| entry.path == path);
        let Some(place) = index.map(|index| self.icon_places(&grid)[index]) else {
            return;
        };
        self.icons.new_name = name.into();
        self.icons.is_new = false;
        let area = grid.area(place);
        // Right below the icon, where the name is.
        let icon = Rect::new(area.x, area.y, area.w, grid.icon + 8.0);
        self.open_on_icons(Popup::Rename(path), 52.0, icon);
    }

    pub fn draw_rename(&mut self, ui: &mut Ui, panel: Rect, path: &Path) -> f32 {
        let area = Rect::new(panel.x + 8.0, panel.y + 8.0, panel.w - 16.0, 36.0);
        let old = file_name(path);
        let name = &mut self.icons.new_name;
        ui.field("name", area, name, &old, false, true);
        if !ui.flag("placed") {
            // Usually the end of the name, like ".txt", should stay.
            let end = match path.is_dir() {
                true => None,
                false => name.rfind('.').filter(|dot| *dot > 0),
            };
            let position = end.map_or(name.chars().count(), |end| name[..end].chars().count());
            ui.place_cursor(position);
            ui.set_flag("placed", true);
        }
        if ui.input.key == Some(Key::Enter) {
            let mut name = self.icons.new_name.trim().to_string();
            // A new text file stays one, also without typing ".txt".
            if self.icons.is_new
                && !name.is_empty()
                && !name.contains('.')
                && let Some(end) = path.extension()
            {
                name = format!("{name}.{}", end.to_string_lossy());
            }
            self.close_popup();
            if !name.is_empty() {
                self.rename_file(path, &name);
            }
        }
        area.bottom() + 8.0
    }

    fn rename_file(&mut self, path: &Path, name: &str) {
        match files::rename(path, name) {
            Ok(new) => {
                // It stays in its place.
                self.keep_places();
                if let Some(place) = self.icons.places.remove(&file_name(path)) {
                    self.icons.places.insert(file_name(&new), place);
                    files::save_places(&self.icons.places);
                }
                self.icons.selected = Some(new);
                self.icons.outdated = true;
            }
            Err(err) => self.file_result(Err(err)),
        }
    }

    fn file_result(&mut self, result: io::Result<()>) {
        self.icons.outdated = true;
        if let Err(err) = result {
            let text = match err.kind() {
                io::ErrorKind::AlreadyExists => t(
                    "There is something with this name already",
                    "Něco s tímto názvem už existuje",
                )
                .into(),
                io::ErrorKind::CrossesDevices => t(
                    "The folder is on another disk. Copy the file there instead.",
                    "Složka je na jiném disku. Soubor tam místo toho zkopírujte.",
                )
                .into(),
                io::ErrorKind::PermissionDenied => {
                    t("You may not change this", "Tohle nesmíte měnit").into()
                }
                _ => err.to_string(),
            };
            complain(text);
        }
    }

    fn move_to_trash(&mut self, path: &Path) {
        self.file_result(files::move_to_trash(path));
    }

    /// An icon, which is also the name of the action in the code, and a label.
    fn file_menu(&self, entry: &Entry) -> Vec<(&'static str, &'static str)> {
        let mut menu = vec![("right", t("Open", "Otevřít"))];
        // Only installed apps can be pinned.
        if let Some(app) = &entry.app {
            if apps::find(&app.id).is_some() {
                let config = &self.config;
                menu.push(("pin", pin_label(config.taskbar.pinned.contains(&app.id))));
                let label = match config.start.pinned.contains(&app.id) {
                    true => t("Unpin from Start", "Odepnout ze Startu"),
                    false => t("Pin to Start", "Připnout na Start"),
                };
                menu.push(("start", label));
            }
            menu.push(("trash", t("Remove from desktop", "Odebrat z plochy")));
            return menu;
        }
        if entry.is_folder {
            let label = t("Open in the terminal", "Otevřít v terminálu");
            menu.push(("terminal", label));
        }
        menu.push(("edit", t("Rename", "Přejmenovat")));
        menu.push(("trash", t("Move to trash", "Přesunout do koše")));
        menu
    }

    pub fn draw_file_menu(&mut self, ui: &mut Ui, panel: Rect, path: &Path) -> f32 {
        let Some(entry) = self.icons.entry(path).cloned() else {
            // Another program deleted it just now.
            self.close_popup();
            return panel.bottom();
        };
        let mut y = panel.y + 6.0;
        for (action, label) in self.file_menu(&entry) {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            y += LINE;
            if !ui.line(action, row, Some(action), label, false).left() {
                continue;
            }
            self.close_popup();
            match (action, &entry.app) {
                ("right", _) => entry.open(&self.config.modules),
                ("terminal", _) => files::open_terminal(path, &self.config.modules),
                ("edit", _) => self.ask_name(path.into(), &file_name(path)),
                ("trash", _) => self.move_to_trash(path),
                ("pin", Some(app)) => {
                    self.change_config(|config| toggle_pin(&mut config.taskbar.pinned, app));
                }
                ("start", Some(app)) => {
                    self.change_config(|config| toggle_pin(&mut config.start.pinned, app));
                }
                _ => {}
            }
        }
        y + 6.0
    }

    /// A key while the desktop is in use, not a window.
    pub fn icons_key(&mut self, key: Keysym) {
        let Some(entry) = self.icons.selected().cloned() else {
            return;
        };
        match key {
            Keysym::Return | Keysym::KP_Enter => entry.open(&self.config.modules),
            Keysym::Delete => self.move_to_trash(&entry.path),
            Keysym::F2 if entry.app.is_none() => {
                let name = file_name(&entry.path);
                self.ask_name(entry.path, &name);
            }
            Keysym::Escape => {
                self.icons.selected = None;
                self.redraw_all();
            }
            _ => {}
        }
    }

    fn shortcut_of(&self, app: &App) -> PathBuf {
        self.icons.folder.join(format!("{}.desktop", app.id))
    }

    pub fn is_on_desktop(&self, app: &App) -> bool {
        self.icons.entry(&self.shortcut_of(app)).is_some()
    }

    pub fn toggle_on_desktop(&mut self, app: &App) {
        if self.is_on_desktop(app) {
            return self.move_to_trash(&self.shortcut_of(app));
        }
        let result = apps::create_shortcut(app, &self.icons.folder);
        self.file_result(result);
    }
}

/// The icon with its name below. It can be read on any wallpaper.
fn draw_entry(ui: &mut Ui, entry: &Entry, area: Rect, icon: f32) {
    let middle = (area.middle().0, area.y + 6.0 + icon / 2.0);
    match &entry.app {
        Some(app) => ui.app_icon(app, middle, icon),
        None => ui.file_icon(&entry.icons, entry.is_folder, middle, icon),
    }
    let mut style = ui.style(SMALL);
    let lines = ui.lines(&entry.name, style, area.w - 6.0, 2);
    let top = area.y + icon + 10.0;
    for (index, line) in lines.iter().enumerate() {
        let y = top + index as f32 * TEXT_LINE;
        let place = Rect::new(area.x + 3.0, y, area.w - 6.0, TEXT_LINE);
        // A dark edge on all sides, for bright wallpapers.
        style.color = [0, 0, 0, 0x90];
        for (right, down) in [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0), (1.0, 1.0)] {
            let edge = Rect::new(place.x + right, place.y + down, place.w, place.h);
            ui.text(edge, Align::Center, style, line);
        }
        style.color = [0xff; 4];
        ui.text(place, Align::Center, style, line);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_of_the_grid() {
        let grid = Grid::new(48.0, (1920.0, 1032.0));
        for place in [(0, 0), (3, 2), (grid.size.0 - 1, grid.size.1 - 1)] {
            let area = grid.area(place);
            assert_eq!(grid.place(area.middle()), place);
            assert!(area.right() <= 1920.0 && area.bottom() <= 1032.0);
        }
        // Next to the grid, the nearest one counts.
        assert_eq!(grid.place((-50.0, -5.0)), (0, 0));
        assert_eq!(
            grid.place((5000.0, 5000.0)),
            (grid.size.0 - 1, grid.size.1 - 1)
        );
        // The size isn't known yet.
        assert_eq!(Grid::new(48.0, (0.0, 0.0)).size, (1, 1));
    }
}
