// SPDX-License-Identifier: GPL-3.0-only

//! The Start menu. What it consists of is in the settings, see
//! `desktop::start_look`: large parts in the middle, and rows of buttons around
//! them.

use std::env;

use desktop::{
    apps::{self, App},
    canvas::Rect,
    config::{Layout, Part, StartLook, StartZone, TileSize, place_tiles},
    files::{open_folder, user_folder},
    lang::t,
    modules::Module,
    recent::{self, Recent},
    system::run,
    theme::with_opacity,
    ui::{Align, Key, Kind, SMALL, TEXT, Ui},
};

use crate::{
    Taskbar,
    desktop_menu::run_command,
    popups::{LINE, pin_label, toggle_pin},
};

const PAD: f32 = 20.0;
/// The height of an app in a list.
const ROW: f32 = 42.0;
/// The height of a letter between apps.
const LETTER: f32 = 32.0;
/// The width of the icons on the left side.
const SIDE: f32 = 56.0;
/// The height of a row of buttons.
const BAR: f32 = 36.0;
/// Between two tiles.
const TILE_GAP: f32 = 4.0;

#[derive(Default)]
pub struct StartMenu {
    apps: Vec<App>,
    recent: Vec<Recent>,
    search: String,
    /// Show all apps, not just the pinned ones.
    all: bool,
    /// The app that Enter starts.
    selected: usize,
    /// The app with an open menu, and where that is.
    menu: Option<(App, (f32, f32))>,
}

impl StartMenu {
    pub fn open(look: &StartLook) -> Self {
        let apps = apps::all();
        let mut recent = Vec::new();
        if look.middle.contains(&Part::Recent) {
            recent = recent::list(look.recent.clamp(1, 20) as usize);
            // Apps that aren't installed anymore.
            recent.retain(|one| match one {
                Recent::App(id) => apps.iter().any(|app| app.id == *id),
                Recent::File(_) => true,
            });
        }
        StartMenu {
            apps,
            recent,
            all: look.all_apps && !look.middle.contains(&Part::Apps),
            ..Default::default()
        }
    }

    fn find(&self, id: &str) -> Option<&App> {
        self.apps.iter().find(|app| app.id == id)
    }
}

/// What happened while the menu was drawn.
#[derive(Default)]
struct Clicked {
    start: Option<App>,
    part: Option<Part>,
    recent: Option<usize>,
}

fn icon_size(look: &StartLook) -> f32 {
    look.icon_size.clamp(16.0, 96.0)
}

/// The size of one app in the grid.
fn grid_cell(look: &StartLook) -> (f32, f32) {
    let icon = icon_size(look);
    match look.labels {
        true => ((icon + 50.0).max(88.0), icon + 48.0),
        false => (icon + 32.0, icon + 32.0),
    }
}

/// How large a small tile is. A medium one has room for an icon and a name.
fn tile_unit(look: &StartLook) -> f32 {
    ((icon_size(look) + 64.0).max(88.0) / 2.0).round()
}

fn columns(look: &StartLook) -> usize {
    look.columns.clamp(1, 10) as usize
}

fn part_width(look: &StartLook, part: Part) -> f32 {
    let columns = columns(look) as f32;
    match (part, look.layout) {
        (Part::Pinned, Layout::Grid) => (columns * grid_cell(look).0 + 2.0 * PAD).max(240.0),
        (Part::Pinned, Layout::Tiles) => columns * 2.0 * tile_unit(look) + 2.0 * PAD,
        (Part::Pinned, Layout::List) => 340.0,
        (Part::Places, _) => 210.0,
        _ => 300.0,
    }
}

impl Taskbar {
    pub fn start_width(&self) -> f32 {
        let look = &self.config.start.look;
        let widths = look.middle.iter().map(|part| part_width(look, *part));
        let middle = match look.beside {
            true => widths.sum::<f32>(),
            false => widths.fold(0.0, f32::max),
        };
        let side = if look.side.is_empty() { 0.0 } else { SIDE };
        side + middle.max(300.0)
    }

    pub fn draw_start(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let look = self.config.start.look.clone();
        let mut clicked = Clicked::default();

        if ui.input.key == Some(Key::Escape) {
            if self.start.menu.take().is_none() {
                self.close_popup();
            }
            ui.memory.again = true;
        }
        // While the menu of an app is open, nothing below it reacts.
        let menu = self.start.menu.clone();

        let side = if look.side.is_empty() { 0.0 } else { SIDE };
        let inner = Rect::new(panel.x + side, panel.y, panel.w - side, panel.h);
        let mut y = inner.y;
        // Without a search field, one shows up when something is typed.
        if !look.has_search() {
            let hidden = self.start.search.is_empty();
            let area = match hidden {
                true => Rect::new(-50.0, -50.0, 1.0, 1.0),
                false => Rect::new(inner.x + PAD, y + 14.0, inner.w - 2.0 * PAD, BAR),
            };
            self.draw_search(ui, area);
            if !hidden {
                y += 14.0 + BAR;
            }
        }
        if !look.top.is_empty() {
            let row = Rect::new(inner.x + PAD, y + 14.0, inner.w - 2.0 * PAD, BAR);
            self.draw_button_row(ui, &look, StartZone::Top, row, &mut clicked);
            y += 14.0 + BAR;
        }
        y += 10.0;

        let below = if look.bottom.is_empty() {
            10.0
        } else {
            BAR + 20.0
        };
        let space = ui.size().1 - (y - panel.y) - below;
        let area = Rect::new(inner.x, y, inner.w, space);
        y = match self.start.search.trim().is_empty() {
            true if look.beside => self.draw_beside(ui, &look, area, &mut clicked),
            true => self.draw_below(ui, &look, area, &mut clicked),
            false => self.draw_found(ui, &look, area, &mut clicked),
        };

        if look.bottom.is_empty() {
            y += below;
        } else {
            y += 8.0;
            let line = Rect::new(inner.x, y, inner.w, 1.0);
            ui.fill(line, 0.0, ui.theme.border);
            let row = Rect::new(inner.x + PAD, y + 6.0, inner.w - 2.0 * PAD, BAR);
            self.draw_button_row(ui, &look, StartZone::Bottom, row, &mut clicked);
            y += below - 8.0;
        }
        if !look.side.is_empty() {
            let area = Rect::new(panel.x, panel.y + 8.0, SIDE, y - panel.y - 16.0);
            self.draw_side(ui, &look, area, &mut clicked);
        }
        if ui.input.release.is_some() && clicked.part != Some(Part::Power) {
            // A click somewhere else in the Start menu.
            self.close_flyout();
        }

        if let Some((app, mouse)) = menu {
            self.draw_start_menu(ui, panel, &app, mouse);
        } else if let Some(app) = clicked.start {
            self.start_app(&app);
        } else if let Some(part) = clicked.part {
            self.use_part(part);
        } else if let Some(index) = clicked.recent {
            match self.start.recent.get(index) {
                Some(Recent::App(id)) => {
                    if let Some(app) = self.start.find(id).cloned() {
                        self.start_app(&app);
                    }
                }
                Some(Recent::File(entry)) => {
                    let entry = entry.clone();
                    self.close_popup();
                    let area = Rect::new(40.0, 40.0, 1.0, 1.0);
                    self.open_entry(&entry, self.main_icon_window(), area);
                }
                None => {}
            }
        }
        y
    }

    fn start_app(&mut self, app: &App) {
        self.close_popup();
        app.start();
        if self.config.start.look.middle.contains(&Part::Recent) {
            recent::remember_app(&app.id);
        }
    }

    fn draw_search(&mut self, ui: &mut Ui, area: Rect) {
        let hint = t("Type to search for apps", "Pište a hledejte aplikace");
        if ui.field("search", area, &mut self.start.search, hint, false, true) {
            self.start.selected = 0;
            ui.memory.scroll_to_top("found");
        }
    }

    // The parts in the middle

    /// Next to each other, all of them as high as the settings say.
    fn draw_beside(
        &mut self,
        ui: &mut Ui,
        look: &StartLook,
        area: Rect,
        clicked: &mut Clicked,
    ) -> f32 {
        let height = look.height.clamp(160.0, 900.0).min(area.h);
        let all: f32 = (look.middle.iter())
            .map(|part| part_width(look, *part))
            .sum();
        let mut x = area.x;
        for part in &look.middle {
            // On a small screen, all of them get narrower.
            let width = part_width(look, *part) * area.w / all.max(1.0);
            let place = Rect::new(x, area.y, width, height);
            self.draw_part(ui, look, *part, place, clicked);
            x += width;
        }
        area.y + height
    }

    /// Below each other, each as high as it has to be.
    fn draw_below(
        &mut self,
        ui: &mut Ui,
        look: &StartLook,
        area: Rect,
        clicked: &mut Clicked,
    ) -> f32 {
        let mut heights: Vec<f32> = (look.middle.iter())
            .map(|part| self.part_height(look, *part, area.w))
            .collect();
        // If there isn't enough space, the longest one scrolls more.
        let too_much = heights.iter().sum::<f32>() - area.h;
        if too_much > 0.0
            && let Some(longest) = heights.iter_mut().max_by(|a, b| a.total_cmp(b))
        {
            *longest = (*longest - too_much).max(100.0);
        }
        let mut y = area.y;
        for (part, height) in look.middle.iter().zip(heights) {
            self.draw_part(
                ui,
                look,
                *part,
                Rect::new(area.x, y, area.w, height),
                clicked,
            );
            y += height;
        }
        y
    }

    fn part_height(&self, look: &StartLook, part: Part, width: f32) -> f32 {
        let list = look.height.clamp(160.0, 900.0);
        let rows = look.rows.clamp(1, 8) as f32;
        const TITLE: f32 = 38.0;
        match (part, look.layout) {
            (Part::Pinned, Layout::Grid) => TITLE + rows * grid_cell(look).1 + 6.0,
            (Part::Pinned, Layout::Tiles) => TITLE + rows * 2.0 * tile_unit(look) + 6.0,
            (Part::Places, _) => look.places.len() as f32 * LINE + 12.0,
            (Part::Recent, _) => {
                let columns = (width / 250.0).floor().max(1.0) as usize;
                let lines = self.start.recent.len().div_ceil(columns).max(1);
                TITLE + lines as f32 * ROW + 6.0
            }
            _ => list,
        }
    }

    fn draw_part(
        &mut self,
        ui: &mut Ui,
        look: &StartLook,
        part: Part,
        area: Rect,
        clicked: &mut Clicked,
    ) {
        match part {
            Part::Places => return self.draw_places(ui, look, area, clicked),
            Part::Pinned | Part::Recent => {}
            // The letters are title enough.
            _ if look.letters => return self.draw_apps(ui, look, area, clicked),
            _ => {}
        }
        let has_list = look.middle.contains(&Part::Apps);
        let title = Rect::new(area.x + PAD, area.y, area.w - 2.0 * PAD, 28.0);
        let all = part == Part::Pinned && self.start.all;
        let shown = if all { Part::Apps } else { part };
        ui.text(title, Align::Left, ui.bold(TEXT), shown.label());
        if part == Part::Pinned && !has_list {
            let label = if all { Part::Pinned } else { Part::Apps }.label();
            let width = ui.text_width(label, ui.style(TEXT)) + 24.0;
            let button = Rect::new(title.right() - width, title.y, width, 28.0);
            if ui.button("all", button, label, Kind::Normal) {
                self.start.all = !self.start.all;
                ui.memory.scroll_to_top("pinned");
                ui.memory.scroll_to_top("apps");
                ui.memory.again = true;
            }
        }
        let area = Rect::new(area.x, area.y + 36.0, area.w, area.h - 36.0);
        match part {
            Part::Recent => self.draw_recent(ui, area, clicked),
            Part::Pinned if !all => self.draw_pinned(ui, look, area, clicked),
            _ => self.draw_apps(ui, look, area, clicked),
        }
    }

    fn draw_pinned(&mut self, ui: &mut Ui, look: &StartLook, area: Rect, clicked: &mut Clicked) {
        let pinned: Vec<App> = (self.config.start.pinned.iter())
            .filter_map(|id| self.start.find(id))
            .cloned()
            .collect();
        let inner = Rect::new(area.x + 8.0, area.y, area.w - 16.0, area.h);
        let top = ui.begin_scroll("pinned", inner);
        let (left, width) = (area.x + PAD, area.w - 2.0 * PAD);
        if pinned.is_empty() {
            let text = t(
                "Right-click an app to pin it here",
                "Aplikaci sem připnete pravým tlačítkem",
            );
            let place = Rect::new(left, top, width, 40.0);
            ui.text(place, Align::Center, ui.dim(TEXT), text);
        }
        let places = self.pinned_places(look, &pinned, (left, top), width);
        let mut carried = None;
        for (app, cell) in pinned.iter().zip(&places) {
            // Most apps are out of sight, don't load their icons yet.
            if cell.bottom() < area.y || cell.y > area.bottom() {
                continue;
            }
            // A finger scrolls instead.
            let drag = ui.drag_with_mouse(("pinned app", &app.id), *cell);
            if let Some((x, y)) = drag.moved {
                let moved = Rect::new(cell.x + x, cell.y + y, cell.w, cell.h);
                ui.outline(cell.inset(3.0), ui.radius(), ui.theme.border);
                carried = Some((app, moved, drag.dropped));
                continue;
            }
            self.draw_app(ui, look, app, *cell);
            ui.highlight(cell.inset(2.0), self.tile_radius(ui, look), drag.response);
            if drag.response.left() {
                clicked.start = Some(app.clone());
            } else if drag.response.right() {
                self.start.menu = ui.memory.mouse.map(|mouse| (app.clone(), mouse));
            }
        }
        if let Some((app, cell, dropped)) = carried {
            ui.fill(cell.inset(2.0), ui.radius(), ui.theme.card);
            self.draw_app(ui, look, app, cell);
            // It takes the place of the app that is there.
            let distance = |other: &Rect| {
                let ((x, y), (to_x, to_y)) = (cell.middle(), other.middle());
                (x - to_x).hypot(y - to_y)
            };
            let nearest = (0..places.len())
                .min_by(|a, b| distance(&places[*a]).total_cmp(&distance(&places[*b])));
            if dropped && let Some(nearest) = nearest {
                let (from, to) = (app.id.clone(), pinned[nearest].id.clone());
                self.change_config(|config| move_pin(&mut config.start.pinned, &from, &to));
            }
        }
        let end = places.iter().map(Rect::bottom).fold(top + 40.0, f32::max);
        ui.end_scroll(end);
    }

    /// Where each of the pinned apps goes.
    fn pinned_places(
        &self,
        look: &StartLook,
        apps: &[App],
        (left, top): (f32, f32),
        width: f32,
    ) -> Vec<Rect> {
        if look.layout == Layout::Tiles {
            let sizes: Vec<_> = (apps.iter())
                .map(|app| self.tile_size(app).cells())
                .collect();
            let columns = columns(look) * 2;
            // The same as in `start_width`, unless the screen is too small.
            let unit = (width / columns as f32).min(tile_unit(look));
            let places = place_tiles(&sizes, columns);
            let tiles = places.into_iter().zip(sizes);
            return tiles
                .map(|((x, y), (w, h))| {
                    Rect::new(
                        left + x as f32 * unit,
                        top + y as f32 * unit,
                        w.min(columns) as f32 * unit,
                        h as f32 * unit,
                    )
                })
                .collect();
        }
        let (columns, height) = match look.layout {
            Layout::List => (1, ROW),
            _ => {
                let cell = grid_cell(look);
                ((width / cell.0).floor().max(1.0) as usize, cell.1)
            }
        };
        let cell = width / columns as f32;
        (0..apps.len())
            .map(|index| {
                let x = left + (index % columns) as f32 * cell;
                let y = top + (index / columns) as f32 * height;
                Rect::new(x, y, cell, height)
            })
            .collect()
    }

    fn tile_size(&self, app: &App) -> TileSize {
        let sizes = &self.config.start.tile_sizes;
        sizes.get(&app.id).copied().unwrap_or_default()
    }

    fn tile_radius(&self, ui: &Ui, look: &StartLook) -> f32 {
        look.corners.map_or(ui.radius(), |corners| corners.min(8.0))
    }

    /// One pinned app.
    fn draw_app(&self, ui: &mut Ui, look: &StartLook, app: &App, cell: Rect) {
        let icon = icon_size(look);
        let (x, y) = cell.middle();
        let mut style = ui.style(SMALL);
        match look.layout {
            Layout::List => draw_row(ui, app, cell, icon),
            Layout::Grid if look.labels => {
                ui.app_icon(app, (x, cell.y + 10.0 + icon / 2.0), icon);
                let text = Rect::new(cell.x + 5.0, cell.y + icon + 15.0, cell.w - 10.0, 24.0);
                ui.text(text, Align::Center, style, &app.name);
            }
            Layout::Grid => ui.app_icon(app, (x, y), icon),
            Layout::Tiles => {
                let size = self.tile_size(app);
                let tile = cell.inset(TILE_GAP / 2.0);
                let color = match look.colored_tiles {
                    true => ui.theme.accent,
                    false => ui.theme.control,
                };
                if look.colored_tiles {
                    style.color = ui.theme.on_accent;
                }
                ui.fill(tile, self.tile_radius(ui, look), color);
                if size == TileSize::Small {
                    ui.app_icon(app, (x, y), icon.min(tile.w - 12.0));
                } else if look.labels {
                    ui.app_icon(app, (x, y - 8.0), icon);
                    let text = Rect::new(tile.x + 8.0, tile.bottom() - 24.0, tile.w - 16.0, 20.0);
                    ui.text(text, Align::Left, style, &app.name);
                } else {
                    ui.app_icon(app, (x, y), icon);
                }
            }
        }
    }

    fn draw_apps(&mut self, ui: &mut Ui, look: &StartLook, area: Rect, clicked: &mut Clicked) {
        let (left, width) = (area.x + PAD, area.w - 2.0 * PAD);
        let inner = Rect::new(area.x + 8.0, area.y, area.w - 16.0, area.h);
        let mut y = ui.begin_scroll("apps", inner);
        let mut last = None;
        let icon = icon_size(look).min(28.0);
        for app in &self.start.apps {
            let letter = first_letter(&app.name);
            if look.letters && last != Some(letter) {
                last = Some(letter);
                let row = Rect::new(left + 8.0, y, width - 8.0, LETTER);
                if row.bottom() > area.y && row.y < area.bottom() {
                    let mut style = ui.bold(TEXT);
                    style.color = ui.accent_text();
                    ui.text(row, Align::Left, style, &letter.to_string());
                }
                y += LETTER;
            }
            let row = Rect::new(left, y, width, ROW - 4.0);
            y += row.h;
            if row.bottom() < area.y || row.y > area.bottom() {
                continue;
            }
            let response = ui.touch(("app", &app.id), row);
            ui.highlight(row.inset(1.0), ui.radius(), response);
            draw_row(ui, app, row, icon);
            if response.left() {
                clicked.start = Some(app.clone());
            } else if response.right() {
                self.start.menu = ui.memory.mouse.map(|mouse| (app.clone(), mouse));
            }
        }
        ui.end_scroll(y);
    }

    fn draw_recent(&mut self, ui: &mut Ui, area: Rect, clicked: &mut Clicked) {
        let (left, width) = (area.x + PAD, area.w - 2.0 * PAD);
        let columns = (area.w / 250.0).floor().max(1.0) as usize;
        let cell = width / columns as f32;
        let inner = Rect::new(area.x + 8.0, area.y, area.w - 16.0, area.h);
        let top = ui.begin_scroll("recent", inner);
        if self.start.recent.is_empty() {
            let text = t(
                "Apps and files you use show up here",
                "Tady se objeví aplikace a soubory, které používáte",
            );
            let place = Rect::new(left, top, width, ROW);
            ui.text(place, Align::Left, ui.dim(SMALL), text);
        }
        for (index, one) in self.start.recent.iter().enumerate() {
            let x = left + (index % columns) as f32 * cell;
            let row = Rect::new(x, top + (index / columns) as f32 * ROW, cell, ROW);
            let response = ui.touch(("recent", index), row);
            ui.highlight(row.inset(2.0), ui.radius(), response);
            let app = match one {
                Recent::App(id) => self.start.find(id),
                Recent::File(entry) => entry.app.as_ref(),
            };
            match (one, app) {
                (_, Some(app)) => draw_row(ui, app, row, 24.0),
                (Recent::File(entry), None) => {
                    let middle = (row.x + 22.0, row.middle().1);
                    ui.file_icon(&entry.icons, entry.is_folder, middle, 24.0);
                    let text = Rect::new(row.x + 44.0, row.y, row.w - 50.0, row.h);
                    ui.text(text, Align::Left, ui.style(TEXT), &entry.name);
                }
                _ => {}
            }
            if response.left() {
                clicked.recent = Some(index);
            }
        }
        let rows = self.start.recent.len().div_ceil(columns);
        ui.end_scroll(top + rows as f32 * ROW);
    }

    /// Folders and such, as lines with a name.
    fn draw_places(&mut self, ui: &mut Ui, look: &StartLook, area: Rect, clicked: &mut Clicked) {
        if look.beside {
            let area = Rect::new(area.x + 2.0, area.y, area.w - 12.0, area.h);
            ui.fill(area, ui.radius(), with_opacity(ui.theme.text, 0.05));
        }
        let lines = look.places.iter().filter(|part| **part != Part::Space);
        let used = lines.count() as f32 * LINE;
        let spaces = look.places.len() as f32 - used / LINE;
        let space = (area.h - 12.0 - used).max(0.0) / spaces.max(1.0);
        let mut y = area.y + 6.0;
        for (index, part) in look.places.iter().enumerate() {
            if *part == Part::Space {
                y += space.min(if look.beside { f32::MAX } else { LINE });
                continue;
            }
            let row = Rect::new(area.x + 8.0, y, area.w - 24.0, LINE);
            y += LINE;
            if row.bottom() > area.bottom() + 1.0 {
                break;
            }
            let name = part_name(*part);
            if ui
                .line(("place", index), row, Some(part.icon()), &name, false)
                .left()
            {
                clicked.part = Some(*part);
            }
        }
    }

    /// What fits to the words that were typed.
    fn draw_found(
        &mut self,
        ui: &mut Ui,
        look: &StartLook,
        area: Rect,
        clicked: &mut Clicked,
    ) -> f32 {
        let found: Vec<App> = apps::search(&self.start.apps, &self.start.search)
            .into_iter()
            .cloned()
            .collect();
        // As high as without a search, so that the menu doesn't jump.
        let usual = match look.beside {
            true => look.height.clamp(160.0, 900.0),
            false => (look.middle.iter())
                .map(|part| self.part_height(look, *part, area.w))
                .sum(),
        };
        let height = usual.max(240.0).min(area.h);
        let (left, width) = (area.x + PAD, area.w - 2.0 * PAD);
        let title = Rect::new(left, area.y, width, 28.0);
        ui.text(title, Align::Left, ui.bold(TEXT), t("Found", "Nalezeno"));
        let list = Rect::new(area.x + 8.0, area.y + 36.0, area.w - 16.0, height - 36.0);
        self.move_selection(ui, found.len());
        if ui.input.key.is_some() {
            let top = self.start.selected as f32 * ROW;
            ui.scroll_to("found", list.h, top, top + ROW);
        }
        let top = ui.begin_scroll("found", list);
        for (index, app) in found.iter().enumerate() {
            let row = Rect::new(left, top + index as f32 * ROW, width, ROW);
            if row.bottom() < list.y || row.y > list.bottom() {
                continue;
            }
            let response = ui.touch(("found", &app.id), row);
            if index == self.start.selected {
                ui.fill(row.inset(2.0), ui.radius(), ui.theme.control);
            }
            ui.highlight(row.inset(2.0), ui.radius(), response);
            draw_row(ui, app, row, icon_size(look).min(ROW - 12.0));
            if response.left() {
                clicked.start = Some(app.clone());
            } else if response.right() {
                self.start.menu = ui.memory.mouse.map(|mouse| (app.clone(), mouse));
            }
        }
        if found.is_empty() {
            let place = Rect::new(left, top, width, 40.0);
            let text = t("Nothing found", "Nic nenalezeno");
            ui.text(place, Align::Center, ui.dim(TEXT), text);
        }
        ui.end_scroll(top + found.len().max(1) as f32 * ROW);
        if ui.input.key == Some(Key::Enter) {
            clicked.start = found.get(self.start.selected).cloned();
        }
        area.y + height
    }

    fn move_selection(&mut self, ui: &mut Ui, count: usize) {
        let selected = &mut self.start.selected;
        match ui.input.key {
            Some(Key::Down | Key::Tab) => *selected += 1,
            Some(Key::Up) => *selected = selected.saturating_sub(1),
            _ => return,
        }
        *selected = (*selected).min(count.saturating_sub(1));
        ui.memory.again = true;
    }

    // The buttons around them

    /// The row at the top or at the bottom.
    fn draw_button_row(
        &mut self,
        ui: &mut Ui,
        look: &StartLook,
        zone: StartZone,
        row: Rect,
        clicked: &mut Clicked,
    ) {
        let parts = look.zone(zone);
        let widths: Vec<f32> = (parts.iter())
            .map(|part| match part {
                Part::Search | Part::Space => 0.0,
                Part::User => ui.text_width(&user_name(), ui.style(TEXT)).min(160.0) + 48.0,
                _ if look.button_names => ui.text_width(button_name(*part), ui.style(TEXT)) + 48.0,
                _ => BAR,
            })
            .collect();
        // What is left goes to the search field, or else to the empty places.
        let has_search = parts.contains(&Part::Search);
        let gaps = 2.0 * parts.len().saturating_sub(1) as f32;
        let rest = (row.w - widths.iter().sum::<f32>() - gaps).max(0.0);
        let spaces = parts.iter().filter(|part| **part == Part::Space).count();
        let mut x = row.x;
        for (index, (part, width)) in parts.iter().zip(widths).enumerate() {
            let width = match part {
                Part::Search => (rest - 12.0 * spaces as f32 - 6.0).max(80.0),
                Part::Space if has_search => 12.0,
                Part::Space => rest / spaces as f32,
                _ => width,
            };
            let area = Rect::new(x, row.y, width, row.h);
            x += width + 2.0;
            if *part == Part::Search {
                self.draw_search(ui, area);
            } else {
                let names = look.button_names || *part == Part::User;
                self.draw_button(ui, (zone, index), *part, area, names, clicked);
            }
        }
    }

    fn draw_side(&mut self, ui: &mut Ui, look: &StartLook, area: Rect, clicked: &mut Clicked) {
        const HEIGHT: f32 = 44.0;
        let parts = &look.side;
        let spaces = parts.iter().filter(|part| **part == Part::Space).count();
        let used = (parts.len() - spaces) as f32 * HEIGHT;
        let space = (area.h - used).max(0.0) / spaces.max(1) as f32;
        let mut y = area.y;
        for (index, part) in parts.iter().enumerate() {
            if *part == Part::Space {
                y += space;
                continue;
            }
            let button = Rect::new(area.x + 8.0, y + 2.0, area.w - 12.0, HEIGHT - 4.0);
            y += HEIGHT;
            let spot = (StartZone::Side, index);
            self.draw_button(ui, spot, *part, button, false, clicked);
        }
    }

    fn draw_button(
        &mut self,
        ui: &mut Ui,
        spot: (StartZone, usize),
        part: Part,
        area: Rect,
        name: bool,
        clicked: &mut Clicked,
    ) {
        if part == Part::Space {
            return;
        }
        if part == Part::Power && self.flyout.is_some() {
            ui.fill(area, ui.radius(), ui.theme.control);
        }
        let response = ui.touch(("start button", spot), area);
        ui.highlight(area, ui.radius(), response);
        let color = ui.theme.text;
        let (x, y) = area.middle();
        if name {
            ui.icon(part.icon(), (area.x + 18.0, y), 16.0, color);
            let text = Rect::new(area.x + 36.0, area.y, area.w - 42.0, area.h);
            let label = match part {
                Part::User => user_name(),
                part => button_name(part).into(),
            };
            ui.text(text, Align::Left, ui.style(TEXT), &label);
        } else {
            ui.icon(part.icon(), (x, y), 16.0, color);
        }
        if response.left() {
            clicked.part = Some(part);
        }
    }

    fn use_part(&mut self, part: Part) {
        let folder = match part {
            Part::Home => Some(env::home_dir().unwrap_or_default()),
            Part::Documents => Some(user_folder("DOCUMENTS", "Documents")),
            Part::Downloads => Some(user_folder("DOWNLOAD", "Downloads")),
            Part::Pictures => Some(user_folder("PICTURES", "Pictures")),
            Part::Music => Some(user_folder("MUSIC", "Music")),
            Part::Videos => Some(user_folder("VIDEOS", "Videos")),
            _ => None,
        };
        if let Some(folder) = folder {
            self.close_popup();
            return open_folder(&folder, &self.config.modules);
        }
        match part {
            Part::Settings => self.open_settings(""),
            Part::User => self.open_settings("users"),
            Part::Power => self.toggle_shut_down(),
            Part::Lock | Part::Sleep | Part::SignOut | Part::Restart | Part::ShutDown => {
                self.shut_down(part)
            }
            // Someone wrote a part into the file that isn't a button.
            _ => {}
        }
    }

    /// The menu of a right click on an app.
    fn draw_start_menu(&mut self, ui: &mut Ui, panel: Rect, app: &App, (x, y): (f32, f32)) {
        // A click anywhere else closes it.
        let outside = ui.touch("outside", panel).clicked.is_some();
        let icons = self.config.desktop_icons.on;
        let is_pinned = self.config.start.pinned.contains(&app.id);
        let tiles = is_pinned && self.config.start.look.layout == Layout::Tiles;
        let lines = 2 + icons as usize + 3 * tiles as usize;
        let size = (230.0, lines as f32 * 34.0 + 12.0);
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
        let contains = |list: &[String]| list.contains(&app.id);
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
        let mut resized = false;
        if tiles {
            let sizes = [
                (TileSize::Small, t("Small tile", "Malá dlaždice")),
                (TileSize::Medium, t("Medium tile", "Střední dlaždice")),
                (TileSize::Wide, t("Wide tile", "Široká dlaždice")),
            ];
            let current = self.tile_size(app);
            for (index, (size, label)) in sizes.into_iter().enumerate() {
                let row = row((lines - 3 + index) as f32);
                let icon = (size == current).then_some("check").or(Some("widgets"));
                if ui.line(("tile", index), row, icon, label, false).left() {
                    resized = true;
                    self.change_config(|config| {
                        config.start.tile_sizes.insert(app.id.clone(), size);
                    });
                }
            }
        }
        if start || taskbar || desktop || outside || resized {
            self.start.menu = None;
            ui.memory.again = true;
        }
    }

    /// What the power button offers.
    fn shut_down_choices(&self) -> Vec<Part> {
        let mut choices = vec![Part::Sleep, Part::SignOut, Part::ShutDown, Part::Restart];
        if Module::Lock.command(&self.config.modules).is_some() {
            choices.insert(0, Part::Lock);
        }
        choices
    }

    pub fn shut_down_height(&self) -> f32 {
        self.shut_down_choices().len() as f32 * LINE + 12.0
    }

    pub fn draw_shut_down(&mut self, ui: &mut Ui, panel: Rect) -> f32 {
        let mut y = panel.y + 6.0;
        for part in self.shut_down_choices() {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            y += LINE;
            if ui
                .line(part, row, Some(part.icon()), part.label(), false)
                .left()
            {
                self.shut_down(part);
            }
        }
        y + 6.0
    }

    fn shut_down(&mut self, part: Part) {
        self.close_popup();
        if part == Part::Lock {
            return run_command("lock");
        }
        // In the test window (dev-window.sh) the real computer stays on.
        if env::var_os("DESKTOP_TEST").is_some() {
            let label = part.label();
            return eprintln!("Test window: \"{label}\" was clicked, nothing happens");
        }
        self.system.task(move || match part {
            Part::Sleep => run("systemctl", &["suspend"]),
            Part::Restart => run("systemctl", &["reboot"]),
            Part::ShutDown => run("systemctl", &["poweroff"]),
            Part::SignOut => {
                let session = env::var("XDG_SESSION_ID").unwrap_or_default();
                run("loginctl", &["terminate-session", &session])
            }
            _ => Ok(()),
        });
    }
}

/// An icon and a name next to it.
fn draw_row(ui: &mut Ui, app: &App, row: Rect, icon: f32) {
    let icon = icon.min(row.h - 8.0);
    let (_, middle) = row.middle();
    ui.app_icon(app, (row.x + 10.0 + icon / 2.0, middle), icon);
    let text = Rect::new(row.x + icon + 22.0, row.y, row.w - icon - 28.0, row.h);
    ui.text(text, Align::Left, ui.style(TEXT), &app.name);
}

/// For the list of all apps: "Č" has its own letter, digits share one.
fn first_letter(name: &str) -> char {
    let first = name.chars().next().unwrap_or('#');
    match first.is_alphabetic() {
        true => first.to_uppercase().next().unwrap_or(first),
        false => '#',
    }
}

/// Moves a pinned app to where another one is.
fn move_pin(pinned: &mut Vec<String>, from: &str, to: &str) {
    let find = |id: &str| pinned.iter().position(|other| other == id);
    if let (Some(from), Some(to)) = (find(from), find(to)) {
        let id = pinned.remove(from);
        pinned.insert(to, id);
    }
}

fn part_name(part: Part) -> String {
    match part {
        Part::User => user_name(),
        part => part.label().into(),
    }
}

/// Shorter than in the settings, where the two have to be told apart.
fn button_name(part: Part) -> &'static str {
    match part {
        Part::Power => Part::ShutDown.label(),
        part => part.label(),
    }
}

fn user_name() -> String {
    env::var("USER").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pinned_apps_change_places() {
        let mut pinned = ["a", "b", "c", "d"].map(String::from).to_vec();
        move_pin(&mut pinned, "a", "c");
        assert_eq!(pinned, ["b", "c", "a", "d"]);
        move_pin(&mut pinned, "d", "b");
        assert_eq!(pinned, ["d", "b", "c", "a"]);
        move_pin(&mut pinned, "missing", "b");
        assert_eq!(pinned.len(), 4);
    }

    #[test]
    fn letters_of_apps() {
        assert_eq!(first_letter("čtečka"), 'Č');
        assert_eq!(first_letter("7-Zip"), '#');
    }
}
