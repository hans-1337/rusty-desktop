// SPDX-License-Identifier: GPL-3.0-only

//! The files and folders on the desktop. They are in a see-through window that
//! lies on the wallpaper, on the first screen.
//!
//! Keys work like in a file manager: arrows and letters select, Enter opens,
//! Delete moves to the trash, F2 renames, Ctrl+C, X and V copy and move,
//! Ctrl+Z takes back the last change.
//!
//! What happens to the files themselves is in `files.rs` of the library.

use std::{
    collections::HashSet,
    io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use desktop::{
    apps::{self, App},
    canvas::Rect,
    clipboard,
    files::{self, Entry, Place, Places, Undo, arrange, complain, file_name},
    lang::t,
    theme::with_opacity,
    ui::{Align, Button, Key, Kind, SMALL, TEXT, Ui},
    wayland::watch_folder,
};
use smithay_client_toolkit::{
    reexports::{
        calloop::channel::{Event as ChannelEvent, channel},
        client::protocol::wl_output::WlOutput,
    },
    seat::keyboard::{KeyEvent, Keysym},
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
/// Letters that follow each other this fast are the start of one name.
const TYPING: Duration = Duration::from_millis(900);
/// How many changes can be taken back.
const MOST_UNDO: usize = 50;

pub struct DesktopIcons {
    pub window: Option<IconWindow>,
    folder: PathBuf,
    entries: Vec<Entry>,
    /// Where the user put them.
    places: Places,
    selected: Vec<PathBuf>,
    /// The one that was selected last. Arrow keys start from here.
    current: Option<PathBuf>,
    /// They were cut, and move when they are pasted.
    cut: Vec<PathBuf>,
    /// What can be taken back, the latest last. Each step may be many files.
    undo: Vec<Vec<Undo>>,
    /// The start of a name that is being typed.
    typed: (String, Option<Instant>),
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
            selected: Vec::new(),
            current: None,
            cut: Vec::new(),
            undo: Vec::new(),
            typed: Default::default(),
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

    fn select(&mut self, path: PathBuf) {
        self.selected = vec![path.clone()];
        self.current = Some(path);
    }

    fn remember(&mut self, undo: Vec<Undo>) {
        if !undo.is_empty() {
            self.undo.push(undo);
            if self.undo.len() > MOST_UNDO {
                self.undo.remove(0);
            }
        }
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
            // Deleted ones get their old place when that is taken back.
            let deleted: HashSet<_> = (icons.undo.iter().flatten())
                .filter_map(|undo| match undo {
                    Undo::Trashed(from, _) | Undo::Moved(from, _) => Some(file_name(from)),
                    Undo::Created(_) => None,
                })
                .collect();
            let known = |name: &String| names.contains(name) || deleted.contains(name);
            icons.places.retain(|name, _| known(name));
            let exists = |path: &PathBuf| names.contains(&file_name(path));
            icons.selected.retain(exists);
            icons.current = icons.current.take().filter(exists);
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
        let ground = ui.drag("ground", Rect::new(0.0, 0.0, width, height));
        let mouse = ui.memory.mouse.unwrap_or_default();
        let grid = self.grid();
        let places = self.icon_places(&grid);
        let entries = self.icons.entries.clone();
        if ground.response.hovered && ui.input.press.is_some() && !self.control {
            self.icons.selected.clear();
        }
        // Pulling a frame around icons selects them.
        let frame = ground.moved.filter(|_| !ground.dropped).map(|(x, y)| {
            let (from_x, from_y) = (mouse.0 - x, mouse.1 - y);
            Rect::new(from_x.min(mouse.0), from_y.min(mouse.1), x.abs(), y.abs())
        });
        if let Some(frame) = frame {
            let inside = entries.iter().zip(&places).filter(|(_, place)| {
                let overlap = grid.area(**place).inset(10.0).overlap(&frame);
                overlap.w > 0.0 && overlap.h > 0.0
            });
            self.icons.selected = inside.map(|(entry, _)| entry.path.clone()).collect();
            self.icons.current = self.icons.selected.last().cloned();
        }

        let mut carried = None;
        let mut open = None;
        let mut menu = None;
        for (index, entry) in entries.iter().enumerate() {
            let area = grid.area(places[index]).inset(2.0);
            let drag = ui.drag(("file", &entry.path), area);
            if drag.response.held && ui.input.press.is_some() {
                self.press_icon(index, ui.input.press, &entries, &places);
            }
            if let Some(moved) = drag.moved {
                carried = Some((index, moved, drag.dropped));
            }
            if carried.is_some() && self.is_selected(&entry.path) {
                continue;
            }
            if self.is_selected(&entry.path) {
                let color = with_opacity(ui.theme.accent, 0.30);
                ui.fill(area, ui.radius(), color);
                ui.outline(area, ui.radius(), with_opacity(ui.theme.accent, 0.60));
            } else if drag.response.hovered {
                ui.fill(area, ui.radius(), [0xff, 0xff, 0xff, 0x1c]);
            }
            draw_entry(ui, entry, area, grid.icon);
            if self.icons.cut.contains(&entry.path) {
                // They are still there, but only until they are pasted.
                ui.fill(area, ui.radius(), [0x10, 0x10, 0x14, 0x80]);
            }
            if drag.response.left() && !self.control && !self.shift {
                let last = self.icons.last_click.take();
                let twice = last.is_some_and(|(path, time)| {
                    path == entry.path && time.elapsed() < DOUBLE_CLICK
                });
                self.icons.select(entry.path.clone());
                match twice {
                    true => open = Some(entry),
                    false => self.icons.last_click = Some((entry.path.clone(), Instant::now())),
                }
            } else if drag.response.right() {
                menu = Some(entry);
            }
        }

        // Those in the hand are above all others.
        if let Some((held, moved, dropped)) = carried {
            let group: Vec<usize> = (0..entries.len())
                .filter(|index| self.is_selected(&entries[*index].path))
                .collect();
            let to = grid.place(mouse);
            let below = places.iter().position(|place| *place == to);
            let folder = below.filter(|below| !group.contains(below) && entries[*below].is_folder);
            if dropped {
                match folder {
                    Some(folder) => {
                        let files: Vec<_> = (group.iter())
                            .map(|index| entries[*index].path.clone())
                            .collect();
                        let folder = &entries[folder].path;
                        let (done, result) = files::paste(&files, folder, true);
                        self.icons.remember(done);
                        self.file_result(result);
                    }
                    None => self.place_icons(held, &group, to, &places, grid.size),
                }
                return;
            }
            let target = grid.area(to).inset(2.0);
            let color = match folder {
                Some(_) => with_opacity(ui.theme.accent, 0.45),
                None => [0xff, 0xff, 0xff, 0x1c],
            };
            ui.fill(target, ui.radius(), color);
            for index in group {
                let from = grid.area(places[index]).inset(2.0);
                let area = Rect::new(from.x + moved.0, from.y + moved.1, from.w, from.h);
                draw_entry(ui, &entries[index], area, grid.icon);
            }
        }
        if let Some(frame) = frame {
            ui.fill(frame, 3.0, with_opacity(ui.theme.accent, 0.18));
            ui.outline(frame, 3.0, with_opacity(ui.theme.accent, 0.80));
        }

        if let Some(entry) = open {
            self.open_entry(entry, Rect::new(mouse.0, mouse.1, 1.0, 1.0));
        } else if let Some(entry) = menu {
            let area = Rect::new(mouse.0, mouse.1, 1.0, 1.0);
            self.open_file_menu(entry, area);
        } else if ground.response.right()
            && let Some(window) = &self.icons.window
        {
            let layer = window.layer.clone();
            self.open_desktop_menu(&layer, mouse);
        }
    }

    fn is_selected(&self, path: &Path) -> bool {
        self.icons.selected.iter().any(|selected| selected == path)
    }

    /// With Ctrl, one more is selected, with Shift all up to this one.
    fn press_icon(
        &mut self,
        index: usize,
        button: Option<Button>,
        entries: &[Entry],
        places: &[Place],
    ) {
        let path = entries[index].path.clone();
        let icons = &mut self.icons;
        let selected = icons.selected.contains(&path);
        if button != Some(Button::Left) {
            if !selected {
                icons.select(path);
            }
        } else if self.control {
            match selected {
                true => icons.selected.retain(|other| *other != path),
                false => icons.selected.push(path.clone()),
            }
            icons.current = Some(path);
        } else if self.shift
            && let Some(current) = &icons.current
            && let Some(from) = entries.iter().position(|entry| entry.path == *current)
        {
            let (from, to) = (places[from], places[index]);
            let range = from.min(to)..=from.max(to);
            icons.selected = (entries.iter().zip(places))
                .filter(|(_, place)| range.contains(place))
                .map(|(entry, _)| entry.path.clone())
                .collect();
        } else if !selected {
            icons.select(path);
        }
    }

    fn open_file_menu(&mut self, entry: &Entry, area: Rect) {
        let height = self.file_menu(entry).len() as f32 * LINE + 12.0;
        self.open_on_icons(Popup::File(entry.path.clone()), height, area);
    }

    pub fn open_on_icons(&mut self, popup: Popup, height: f32, area: Rect) {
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

    /// Puts icons somewhere else: the one in the hand goes to `to`, the others
    /// keep their distance from it.
    fn place_icons(
        &mut self,
        held: usize,
        group: &[usize],
        to: Place,
        places: &[Place],
        size: Place,
    ) {
        self.keep_places();
        let names: Vec<String> = (self.icons.entries.iter())
            .map(|entry| file_name(&entry.path))
            .collect();
        let from = places[held];
        let new = |place: Place| {
            let shift = |place: usize, from: usize, to: usize, count: usize| {
                (place + to).saturating_sub(from).min(count - 1)
            };
            let column = shift(place.0, from.0, to.0, size.0);
            (column, shift(place.1, from.1, to.1, size.1))
        };
        let targets: Vec<Place> = group.iter().map(|index| new(places[*index])).collect();
        for (index, name) in names.iter().enumerate() {
            if group.contains(&index) || !targets.contains(&places[index]) {
                continue;
            }
            match group {
                // If there is one already, they swap.
                [_] => self.icons.places.insert(name.clone(), from),
                // It looks for a free place.
                _ => self.icons.places.remove(name),
            };
        }
        for (index, target) in group.iter().zip(targets) {
            self.icons.places.insert(names[*index].clone(), target);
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
                self.icons.select(path.clone());
                self.icons.remember(vec![Undo::Created(path.clone())]);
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
                if new != path {
                    let undo = Undo::Moved(path.into(), new.clone());
                    self.icons.remember(vec![undo]);
                }
                self.icons.select(new);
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

    fn move_to_trash(&mut self, paths: &[PathBuf]) {
        let mut done = Vec::new();
        let mut result = Ok(());
        for path in paths {
            match files::move_to_trash(path) {
                Ok(new) => done.push(Undo::Trashed(path.clone(), new)),
                Err(err) => result = result.and(Err(err)),
            }
        }
        self.icons.remember(done);
        self.file_result(result);
    }

    fn undo(&mut self) {
        let Some(steps) = self.icons.undo.pop() else {
            return;
        };
        let mut result = Ok(());
        for step in steps.iter().rev() {
            result = result.and(step.run());
        }
        self.file_result(result);
    }

    // Copying and pasting

    pub fn copy_icons(&mut self, cut: bool) {
        let files = self.icons.selected.clone();
        if files.is_empty() {
            return;
        }
        self.icons.cut = if cut { files.clone() } else { Vec::new() };
        self.clipboard
            .copy(&self.qh, self.serial, clipboard::files(&files, cut));
        self.redraw_all();
    }

    pub fn paste_icons(&mut self) {
        let events = self.events.clone();
        self.clipboard
            .paste_files(&events, |taskbar: &mut Taskbar, files, cut| {
                let folder = taskbar.icons.folder.clone();
                let (sender, finished) = channel();
                let added = taskbar.events.insert_source(finished, |event, _, taskbar| {
                    if let ChannelEvent::Msg((done, result)) = event {
                        taskbar.pasted(done, result);
                    }
                });
                if added.is_err() {
                    return;
                }
                // Large files take a while.
                thread::spawn(move || sender.send(files::paste(&files, &folder, cut)));
            });
    }

    fn pasted(&mut self, done: Vec<Undo>, result: io::Result<()>) {
        self.icons.cut.clear();
        self.icons.selected = (done.iter())
            .filter_map(|undo| match undo {
                Undo::Moved(_, to) | Undo::Created(to) => Some(to.clone()),
                Undo::Trashed(..) => None,
            })
            .collect();
        self.icons.current = self.icons.selected.last().cloned();
        self.icons.remember(done);
        self.file_result(result);
        self.redraw_all();
    }

    /// Deleting for good can't be taken back, so this asks first.
    fn ask_delete(&mut self) {
        let grid = self.grid();
        let first = self.icons.selected.first();
        let index = (self.icons.entries.iter()).position(|entry| Some(&entry.path) == first);
        if let Some(index) = index {
            let area = grid.area(self.icon_places(&grid)[index]);
            self.open_on_icons(Popup::Delete, 118.0, area);
        }
    }

    pub fn draw_delete(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let files = self.icons.selected.clone();
        let text = match files.as_slice() {
            [one] => format!("{} „{}“?", t("Delete", "Smazat"), file_name(one)),
            many => format!("{} {}?", t("Delete files:", "Smazat soubory:"), many.len()),
        };
        let area = Rect::new(panel.x + 16.0, panel.y + 12.0, panel.w - 32.0, 22.0);
        ui.text(area, Align::Left, ui.bold(TEXT), &text);
        let help = t("This can't be taken back.", "Nejde to vzít zpět.");
        let below = Rect::new(area.x, area.bottom(), area.w, 20.0);
        ui.text(below, Align::Left, ui.dim(SMALL), help);
        let half = (area.w - 8.0) / 2.0;
        let button = |index: f32| {
            Rect::new(
                area.x + index * (half + 8.0),
                below.bottom() + 12.0,
                half,
                32.0,
            )
        };
        let label = t("Delete", "Smazat");
        let yes = ui.button("delete", button(0.0), label, Kind::Accent);
        if yes || ui.input.key == Some(Key::Enter) {
            self.close_popup();
            let result = files.iter().try_for_each(|path| files::remove(path));
            self.file_result(result);
        } else if ui.button("keep", button(1.0), t("Cancel", "Zrušit"), Kind::Normal) {
            self.close_popup();
        }
        button(0.0).bottom() + 12.0
    }

    /// An icon, which is also the name of the action in the code, and a label.
    fn file_menu(&self, entry: &Entry) -> Vec<(&'static str, &'static str)> {
        let mut menu = vec![("right", t("Open", "Otevřít"))];
        let copy = [
            ("cut", t("Cut", "Vyjmout")),
            ("copy", t("Copy", "Kopírovat")),
        ];
        // What isn't possible with many at once is left out.
        if self.icons.selected.len() > 1 {
            menu.extend(copy);
            menu.push(("trash", t("Move to trash", "Přesunout do koše")));
            return menu;
        }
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
        menu.extend(copy);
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
                ("right", _) => self.open_selected(),
                ("cut" | "copy", _) => self.copy_icons(action == "cut"),
                ("terminal", _) => files::open_terminal(path, &self.config.modules),
                ("edit", _) => self.ask_name(path.into(), &file_name(path)),
                ("trash", _) => self.move_to_trash(&self.icons.selected.clone()),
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

    fn open_selected(&mut self) {
        let grid = self.grid();
        let places = self.icon_places(&grid);
        let selected = &self.icons.selected;
        let entries: Vec<_> = (self.icons.entries.iter().zip(places))
            .filter(|(entry, _)| selected.contains(&entry.path))
            .map(|(entry, place)| (entry.clone(), grid.area(place)))
            .collect();
        for (entry, area) in entries {
            self.open_entry(&entry, area);
        }
    }

    /// A key while the desktop is in use, not a window.
    pub fn icons_key(&mut self, event: &KeyEvent) {
        let key = event.keysym;
        if self.control {
            match key {
                Keysym::a | Keysym::A => {
                    let entries = self.icons.entries.iter();
                    self.icons.selected = entries.map(|entry| entry.path.clone()).collect();
                    self.redraw_all();
                }
                Keysym::c | Keysym::C => self.copy_icons(false),
                Keysym::x | Keysym::X => self.copy_icons(true),
                Keysym::v | Keysym::V => self.paste_icons(),
                Keysym::z | Keysym::Z | Keysym::y => self.undo(),
                Keysym::N | Keysym::n if self.shift => {
                    self.icons.menu_at = (0.0, 0.0);
                    self.create_file(files::new_folder);
                }
                _ => {}
            }
            return;
        }
        let selected = self.icons.selected.clone();
        let one = match selected.as_slice() {
            [one] => self.icons.entry(one).cloned(),
            _ => None,
        };
        match key {
            Keysym::Left => self.select_next((-1, 0)),
            Keysym::Right => self.select_next((1, 0)),
            Keysym::Up => self.select_next((0, -1)),
            Keysym::Down => self.select_next((0, 1)),
            Keysym::Home => self.select_next((-10000, -10000)),
            Keysym::End => self.select_next((10000, 10000)),
            Keysym::Return | Keysym::KP_Enter => self.open_selected(),
            Keysym::Delete | Keysym::KP_Delete if selected.is_empty() => {}
            Keysym::Delete | Keysym::KP_Delete if self.shift => self.ask_delete(),
            Keysym::Delete | Keysym::KP_Delete => self.move_to_trash(&selected),
            Keysym::F2 => {
                if let Some(entry) = one.filter(|entry| entry.app.is_none()) {
                    let name = file_name(&entry.path);
                    self.ask_name(entry.path, &name);
                }
            }
            Keysym::F5 => {
                self.icons.outdated = true;
                self.icons.entries.clear();
                self.redraw_all();
            }
            Keysym::Menu | Keysym::F10 => {
                let current = self.icons.current.clone();
                let grid = self.grid();
                let index = (self.icons.entries.iter())
                    .position(|entry| Some(&entry.path) == current.as_ref())
                    .filter(|_| !selected.is_empty());
                if let Some(index) = index {
                    let area = grid.area(self.icon_places(&grid)[index]).inset(20.0);
                    let entry = self.icons.entries[index].clone();
                    self.open_file_menu(&entry, area);
                } else if let Some(window) = &self.icons.window {
                    let layer = window.layer.clone();
                    self.open_desktop_menu(&layer, (EDGE, EDGE));
                }
            }
            Keysym::Escape => {
                self.icons.selected.clear();
                self.redraw_all();
            }
            _ => {
                let text = event.utf8.as_deref().unwrap_or_default();
                if text.chars().any(|char| !char.is_control()) {
                    self.find_icon(text);
                }
            }
        }
    }

    /// Selects the next icon in a direction.
    fn select_next(&mut self, (right, down): (i32, i32)) {
        let grid = self.grid();
        let places = self.icon_places(&grid);
        let index = |path: &PathBuf| (self.icons.entries.iter()).position(|it| it.path == *path);
        let current = self.icons.current.as_ref().and_then(index);
        let next = match current {
            // The first key only shows where one is.
            None => (0..places.len()).min_by_key(|index| places[*index]),
            Some(current) if self.icons.selected.is_empty() => Some(current),
            Some(current) => next_place(&places, places[current], (right, down)).or(Some(current)),
        };
        let Some(path) = next.map(|index| self.icons.entries[index].path.clone()) else {
            return;
        };
        if self.shift {
            if !self.icons.selected.contains(&path) {
                self.icons.selected.push(path.clone());
            }
            self.icons.current = Some(path);
        } else {
            self.icons.select(path);
        }
        self.redraw_all();
    }

    /// Selects the first file whose name starts with what is typed.
    fn find_icon(&mut self, text: &str) {
        let now = Instant::now();
        let (typed, last) = &mut self.icons.typed;
        if last.replace(now).is_none_or(|last| now - last > TYPING) {
            typed.clear();
        }
        typed.push_str(&text.to_lowercase());
        let typed = typed.clone();
        let found =
            (self.icons.entries.iter()).find(|entry| entry.name.to_lowercase().starts_with(&typed));
        if let Some(path) = found.map(|entry| entry.path.clone()) {
            self.icons.select(path);
            self.redraw_all();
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
            return self.move_to_trash(&[self.shortcut_of(app)]);
        }
        let result = apps::create_shortcut(app, &self.icons.folder);
        self.file_result(result);
    }
}

/// The nearest icon in a direction, or the outermost one for very large steps.
/// Icons that aren't exactly in line count as further away.
fn next_place(places: &[Place], from: Place, (right, down): (i32, i32)) -> Option<usize> {
    if right.abs() > 1 {
        let all = 0..places.len();
        return match right > 0 {
            true => all.max_by_key(|index| places[*index]),
            false => all.min_by_key(|index| places[*index]),
        };
    }
    let distance = |place: Place| {
        let (x, y) = (
            place.0 as i32 - from.0 as i32,
            place.1 as i32 - from.1 as i32,
        );
        let (along, beside) = match right != 0 {
            true => (x * right, y.abs()),
            false => (y * down, x.abs()),
        };
        (along > 0).then_some(along + beside * 4)
    };
    (0..places.len())
        .filter_map(|index| Some((distance(places[index])?, index)))
        .min()
        .map(|(_, index)| index)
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
    fn arrows_find_the_next_icon() {
        let places = [(0, 0), (0, 1), (0, 4), (3, 1), (9, 9)];
        let next = |from: usize, step| next_place(&places, places[from], step);
        assert_eq!(next(0, (0, 1)), Some(1));
        assert_eq!(next(1, (0, 1)), Some(2));
        assert_eq!(next(1, (1, 0)), Some(3));
        assert_eq!(next(3, (-1, 0)), Some(1));
        assert_eq!(next(0, (-1, 0)), None);
        assert_eq!(next(2, (10000, 10000)), Some(4));
        assert_eq!(next(2, (-10000, -10000)), Some(0));
    }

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
