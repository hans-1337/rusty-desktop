// SPDX-License-Identifier: GPL-3.0-only

//! The files and folders on the desktop. They are in a see-through window that
//! lies on the wallpaper. How they are spread over many monitors is in
//! `icon_screens.rs`.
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
    files::{self, Entry, Undo, complain, file_name},
    lang::t,
    places::{self, Place, Shown, Spots},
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
};

use crate::{
    Taskbar,
    icon_screens::{Carried, IconWindow},
    popups::{LINE, Popup, pin_label, toggle_pin},
};

/// Between the icons and the edge of the screen.
pub const EDGE: f32 = 8.0;
/// The height of one line of a name.
pub const TEXT_LINE: f32 = 17.0;
/// Two clicks within this time open a file.
const DOUBLE_CLICK: Duration = Duration::from_millis(500);
/// Letters that follow each other this fast are the start of one name.
const TYPING: Duration = Duration::from_millis(900);
/// How many changes can be taken back.
const MOST_UNDO: usize = 50;

pub struct DesktopIcons {
    /// One for each monitor.
    pub windows: Vec<IconWindow>,
    /// The one that was used last, for keys and new files.
    pub in_use: usize,
    folder: PathBuf,
    pub entries: Vec<Entry>,
    /// Where the user put them.
    pub spots: Spots,
    pub selected: Vec<PathBuf>,
    /// Those that the mouse holds.
    pub carried: Option<Carried>,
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

impl DesktopIcons {
    pub fn new() -> Self {
        DesktopIcons {
            windows: Vec::new(),
            in_use: 0,
            folder: files::desktop_folder(),
            entries: Vec::new(),
            spots: places::load(),
            selected: Vec::new(),
            carried: None,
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

    /// They open again in the right place.
    pub fn close_windows(&mut self) {
        self.windows.clear();
        self.carried = None;
        self.in_use = 0;
    }

    fn entry(&self, path: &Path) -> Option<&Entry> {
        self.entries.iter().find(|entry| entry.path == path)
    }

    fn select(&mut self, path: PathBuf) {
        self.selected = vec![path.clone()];
        self.current = Some(path);
    }

    pub fn remember(&mut self, undo: Vec<Undo>) {
        if !undo.is_empty() {
            self.undo.push(undo);
            if self.undo.len() > MOST_UNDO {
                self.undo.remove(0);
            }
        }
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

    /// Opens or closes their windows, and reads the folder again if needed.
    pub fn update_icons(&mut self) {
        if !self.config.desktop_icons.on {
            self.icons.close_windows();
            return;
        }
        self.open_icon_windows();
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
            icons.spots.retain(|name, _| known(name));
            let exists = |path: &PathBuf| names.contains(&file_name(path));
            icons.selected.retain(exists);
            icons.current = icons.current.take().filter(exists);
            for window in &mut self.icons.windows {
                window.view.needs_draw = true;
            }
        }
    }

    pub fn draw_icons(&mut self, ui: &mut Ui, window: usize) {
        let (width, height) = ui.size();
        let ground = ui.drag("ground", Rect::new(0.0, 0.0, width, height));
        let mouse = ui.memory.mouse.unwrap_or_default();
        let shown = self.shown_icons();
        let icons: Vec<(Entry, Rect, Shown)> = (self.icons.entries.iter().cloned())
            .zip(shown)
            .filter(|(_, shown)| shown.screen == window)
            .map(|(entry, shown)| (entry, self.icon_area(shown), shown))
            .collect();
        let selected = self.icons.selected.clone();
        if ground.response.hovered && ui.input.press.is_some() && !self.control {
            self.icons.selected.clear();
        }
        // Pulling a frame around icons selects them.
        let frame = ground.moved.filter(|_| !ground.dropped).map(|(x, y)| {
            let (from_x, from_y) = (mouse.0 - x, mouse.1 - y);
            Rect::new(from_x.min(mouse.0), from_y.min(mouse.1), x.abs(), y.abs())
        });
        if let Some(frame) = frame {
            let inside = icons.iter().filter(|(_, area, _)| {
                let overlap = area.inset(10.0).overlap(&frame);
                overlap.w > 0.0 && overlap.h > 0.0
            });
            self.icons.selected = inside.map(|(entry, ..)| entry.path.clone()).collect();
            self.icons.current = self.icons.selected.last().cloned();
        }

        let mut carried = None;
        let mut hovered = None;
        for (entry, area, shown) in &icons {
            let drag = ui.drag(("file", &entry.path), area.inset(2.0));
            if drag.response.held && ui.input.press.is_some() {
                self.press_icon(entry, *shown, ui.input.press);
            }
            if let Some(moved) = drag.moved {
                carried = Some((entry.path.clone(), moved, drag.dropped));
            }
            if drag.response.hovered {
                hovered = Some(&entry.path);
            }
            if drag.response.left() && !self.control && !self.shift {
                self.click_icon(entry, window, mouse);
            } else if drag.response.right() {
                let area = Rect::new(mouse.0, mouse.1, 1.0, 1.0);
                self.open_file_menu(entry, window, area);
            }
        }
        match carried {
            Some((held, moved, dropped)) => {
                self.carry(window, held, moved, mouse);
                if dropped {
                    return self.drop_carried();
                }
            }
            None => self.stop_carrying(window),
        }
        if self.icons.selected != selected {
            // It may have been on another monitor before.
            for (index, other) in self.icons.windows.iter_mut().enumerate() {
                other.view.needs_draw |= index != window;
            }
        }

        for (entry, area, _) in &icons {
            if !self.is_carried(entry) {
                self.draw_icon(ui, entry, area.inset(2.0), hovered == Some(&entry.path));
            }
        }
        self.draw_carried(ui, window);
        if let Some(frame) = frame {
            ui.fill(frame, 3.0, with_opacity(ui.theme.accent, 0.18));
            ui.outline(frame, 3.0, with_opacity(ui.theme.accent, 0.80));
        }
        if ground.response.right()
            && let Some(window) = self.icons.windows.get(window)
        {
            let layer = window.layer.clone();
            self.open_desktop_menu(&layer, mouse);
        }
    }

    fn draw_icon(&self, ui: &mut Ui, entry: &Entry, area: Rect, hovered: bool) {
        if self.is_selected(&entry.path) {
            let color = with_opacity(ui.theme.accent, 0.30);
            ui.fill(area, ui.radius(), color);
            ui.outline(area, ui.radius(), with_opacity(ui.theme.accent, 0.60));
        } else if hovered {
            ui.fill(area, ui.radius(), [0xff, 0xff, 0xff, 0x1c]);
        }
        draw_entry(ui, entry, area, self.grid(0).icon);
        if self.icons.cut.contains(&entry.path) {
            // They are still there, but only until they are pasted.
            ui.fill(area, ui.radius(), [0x10, 0x10, 0x14, 0x80]);
        }
    }

    /// The second click in a short time opens the file.
    fn click_icon(&mut self, entry: &Entry, window: usize, mouse: (f32, f32)) {
        let last = self.icons.last_click.take();
        let twice =
            last.is_some_and(|(path, time)| path == entry.path && time.elapsed() < DOUBLE_CLICK);
        self.icons.select(entry.path.clone());
        if twice {
            self.open_entry(entry, window, Rect::new(mouse.0, mouse.1, 1.0, 1.0));
        } else {
            self.icons.last_click = Some((entry.path.clone(), Instant::now()));
        }
    }

    fn is_selected(&self, path: &Path) -> bool {
        self.icons.selected.iter().any(|selected| selected == path)
    }

    /// With Ctrl, one more is selected, with Shift all up to this one.
    fn press_icon(&mut self, entry: &Entry, shown: Shown, button: Option<Button>) {
        let path = entry.path.clone();
        let selected = self.is_selected(&path);
        if button != Some(Button::Left) {
            if !selected {
                self.icons.select(path);
            }
        } else if self.control {
            match selected {
                true => self.icons.selected.retain(|other| *other != path),
                false => self.icons.selected.push(path.clone()),
            }
            self.icons.current = Some(path);
        } else if self.shift
            && let Some(from) = self.current_icon()
            && from.screen == shown.screen
        {
            let range = from.place.min(shown.place)..=from.place.max(shown.place);
            self.icons.selected = (self.icons.entries.iter().zip(self.shown_icons()))
                .filter(|(_, other)| other.screen == from.screen && range.contains(&other.place))
                .map(|(entry, _)| entry.path.clone())
                .collect();
        } else if !selected {
            self.icons.select(path);
        }
    }

    fn shown_icon(&self, path: &Path) -> Option<Shown> {
        let index = (self.icons.entries.iter()).position(|entry| entry.path == path)?;
        self.shown_icons().get(index).copied()
    }

    fn current_icon(&self) -> Option<Shown> {
        self.shown_icon(self.icons.current.as_deref()?)
    }

    fn open_file_menu(&mut self, entry: &Entry, window: usize, area: Rect) {
        let height = self.file_menu(entry).len() as f32 * LINE + 12.0;
        self.open_on_icons(Popup::File(entry.path.clone()), window, height, area);
    }

    pub fn open_on_icons(&mut self, popup: Popup, window: usize, height: f32, area: Rect) {
        if let Some(window) = self.icons.windows.get(window) {
            let layer = window.layer.clone();
            self.open_on_desktop(&layer, popup, height, area);
        }
    }

    /// Creates a file or folder where the menu was opened, and asks for its name.
    pub fn create_file(&mut self, create: fn(&Path) -> io::Result<PathBuf>) {
        match create(&self.icons.folder) {
            Ok(path) => {
                self.keep_places();
                let window = self.icons.in_use;
                let place = self.grid(window).place(self.icons.menu_at);
                self.put_icon(file_name(&path), window, place);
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
        let Some(shown) = self.shown_icon(&path) else {
            return;
        };
        self.icons.new_name = name.into();
        self.icons.is_new = false;
        let area = self.icon_area(shown);
        // Right below the icon, where the name is.
        let icon = Rect::new(area.x, area.y, area.w, self.grid(shown.screen).icon + 8.0);
        self.open_on_icons(Popup::Rename(path), shown.screen, 52.0, icon);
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
                if let Some(spot) = self.icons.spots.remove(&file_name(path)) {
                    self.icons.spots.insert(file_name(&new), spot);
                    places::save(&self.icons.spots);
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

    pub fn file_result(&mut self, result: io::Result<()>) {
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
        let window = self.icons.windows.get(self.icons.in_use);
        let output = window.map(|window| window.output.clone());
        self.clipboard
            .paste_files(&events, move |taskbar: &mut Taskbar, files, cut| {
                let folder = taskbar.icons.folder.clone();
                let (sender, finished) = channel();
                let added = taskbar
                    .events
                    .insert_source(finished, move |event, _, taskbar| {
                        if let ChannelEvent::Msg((done, result)) = event {
                            taskbar.pasted(done, result, output.as_ref());
                        }
                    });
                if added.is_err() {
                    return;
                }
                // Large files take a while.
                thread::spawn(move || sender.send(files::paste(&files, &folder, cut)));
            });
    }

    fn pasted(&mut self, done: Vec<Undo>, result: io::Result<()>, output: Option<&WlOutput>) {
        self.icons.cut.clear();
        self.icons.selected = (done.iter())
            .filter_map(|undo| match undo {
                Undo::Moved(_, to) | Undo::Created(to) => Some(to.clone()),
                Undo::Trashed(..) => None,
            })
            .collect();
        self.icons.current = self.icons.selected.last().cloned();
        let selected = self.icons.selected.iter();
        let names: Vec<String> = selected.map(|path| file_name(path)).collect();
        if let Some(output) = output {
            self.put_icons_on(&names, output);
        }
        self.icons.remember(done);
        self.file_result(result);
        self.redraw_all();
    }

    /// Deleting for good can't be taken back, so this asks first.
    fn ask_delete(&mut self) {
        let first = self.icons.selected.first();
        if let Some(shown) = first.and_then(|path| self.shown_icon(path)) {
            let area = self.icon_area(shown);
            self.open_on_icons(Popup::Delete, shown.screen, 118.0, area);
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
        let entries: Vec<_> = (self.icons.entries.iter().cloned())
            .zip(self.shown_icons())
            .filter(|(entry, _)| self.is_selected(&entry.path))
            .collect();
        for (entry, shown) in entries {
            self.open_entry(&entry, shown.screen, self.icon_area(shown));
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
                let entry = current.filter(|_| !selected.is_empty());
                let entry = entry.and_then(|path| self.icons.entry(&path).cloned());
                if let Some(entry) = entry
                    && let Some(shown) = self.current_icon()
                {
                    let area = self.icon_area(shown).inset(20.0);
                    self.open_file_menu(&entry, shown.screen, area);
                } else if let Some(window) = self.icons.windows.get(self.icons.in_use) {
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
        // They stay on the monitor of the current one.
        let current = self.current_icon();
        let screen = current.map_or(self.icons.in_use, |shown| shown.screen);
        let (paths, places): (Vec<_>, Vec<_>) = (self.icons.entries.iter())
            .zip(self.shown_icons())
            .filter(|(_, shown)| shown.screen == screen)
            .map(|(entry, shown)| (entry.path.clone(), shown.place))
            .unzip();
        let current = current.and_then(|shown| places.iter().position(|it| *it == shown.place));
        let next = match current {
            // The first key only shows where one is.
            None => (0..places.len()).min_by_key(|index| places[*index]),
            Some(current) if self.icons.selected.is_empty() => Some(current),
            Some(current) => next_place(&places, places[current], (right, down)).or(Some(current)),
        };
        let Some(path) = next.map(|index| paths[index].clone()) else {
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
pub fn draw_entry(ui: &mut Ui, entry: &Entry, area: Rect, icon: f32) {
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
}
