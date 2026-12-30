// SPDX-License-Identifier: GPL-3.0-only

//! The icons of the desktop on all monitors: each one has a window for them,
//! and the mouse can carry icons from one to the other.
//!
//! While the button is down, the window that the mouse started in keeps hearing
//! from it, also about places on another monitor. So that window counts where
//! the mouse is, and the others only draw what comes in.

use std::path::PathBuf;

use desktop::{
    canvas::Rect,
    config::Edge,
    files::{self, Entry, file_name},
    places::{self, Place, Screen, Shown, Spot, nearest_free, spread},
    theme::with_opacity,
    ui::Ui,
};
use smithay_client_toolkit::{
    reexports::client::protocol::wl_output::WlOutput,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};

use crate::{
    Taskbar, View,
    desktop_icons::{EDGE, TEXT_LINE, draw_entry},
};

pub struct IconWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
    /// Icons in the hand were drawn here.
    has_carried: bool,
}

/// The icons in the hand: all that are selected.
pub struct Carried {
    /// The window that the mouse took them from.
    from: usize,
    /// The one below the mouse.
    held: PathBuf,
    moved: (f32, f32),
    /// Counted over all monitors, like everything that has to do with many.
    mouse: (f32, f32),
}

/// How the icons are spread over the window.
pub struct Grid {
    pub icon: f32,
    cell: (f32, f32),
    /// Columns and rows.
    pub size: Place,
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

    pub fn area(&self, (column, row): Place) -> Rect {
        let (width, height) = self.cell;
        let x = EDGE + column as f32 * width;
        let y = EDGE + row as f32 * height;
        Rect::new(x, y, width, height)
    }

    /// The place at a point, or the nearest one.
    pub fn place(&self, (x, y): (f32, f32)) -> Place {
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
    /// Every monitor has one.
    pub fn open_icon_windows(&mut self) {
        let missing: Vec<_> = (self.bars.iter())
            .filter(|bar| {
                let mut windows = self.icons.windows.iter();
                !windows.any(|window| window.output == bar.output)
            })
            .map(|bar| (bar.output.clone(), bar.view.scale))
            .collect();
        for (output, scale) in missing {
            let layer = self.create_layer(&output, Layer::Bottom, "desktop-icons");
            layer.set_anchor(Anchor::all());
            self.keep_off_bar(&layer);
            // It gets the keyboard with a click, and loses it to the next window.
            layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            layer.commit();
            self.icons.windows.push(IconWindow {
                output,
                layer,
                // The size stays zero until the window manager is ready for it.
                view: View::new((0.0, 0.0), scale),
                has_carried: false,
            });
        }
    }

    /// The window on the main monitor.
    pub fn main_icon_window(&self) -> usize {
        let main = self.main_bar().map(|bar| &self.bars[bar].output);
        let mut windows = self.icons.windows.iter();
        (windows.position(|window| Some(&window.output) == main)).unwrap_or(0)
    }

    pub fn grid(&self, window: usize) -> Grid {
        let window = self.icons.windows.get(window);
        let size = window.map_or((0.0, 0.0), |window| window.view.size);
        Grid::new(self.config.desktop_icons.size, size)
    }

    fn icon_screens(&self) -> Vec<Screen> {
        (self.icons.windows.iter().enumerate())
            .map(|(index, window)| Screen {
                name: self.output_name(&window.output),
                grid: self.grid(index).size,
            })
            .collect()
    }

    /// Where every icon is.
    pub fn shown_icons(&self) -> Vec<Shown> {
        let entries = self.icons.entries.iter();
        let names: Vec<_> = entries.map(|entry| file_name(&entry.path)).collect();
        let main = self.main_icon_window();
        spread(&names, &self.icons.spots, &self.icon_screens(), main)
    }

    /// The area of an icon in its window.
    pub fn icon_area(&self, shown: Shown) -> Rect {
        self.grid(shown.screen).area(shown.place)
    }

    // Remembering where they are

    /// What to remember for an icon that is put somewhere.
    fn spot(&self, Shown { screen, place }: Shown) -> Spot {
        let window = self.icons.windows.get(screen);
        let name = window.filter(|_| screen != self.main_icon_window());
        let screen = name.map(|window| self.output_name(&window.output));
        Spot {
            screen: screen.unwrap_or_default(),
            place,
        }
    }

    /// Remembers the places of new icons, so that they don't move any more.
    pub fn keep_places(&mut self) {
        let main = self.icons.windows.get(self.main_icon_window());
        if main.is_none_or(|window| window.view.size.0 <= 0.0) {
            return;
        }
        let shown = self.shown_icons();
        let entries = self.icons.entries.iter();
        let names: Vec<_> = entries.map(|entry| file_name(&entry.path)).collect();
        places::keep_new(&mut self.icons.spots, &names, &shown);
        places::save(&self.icons.spots);
    }

    /// Puts a file on a free place, as near as possible to the wanted one.
    pub fn put_icon(&mut self, name: String, window: usize, wanted: Place) {
        let grid = self.grid(window);
        let used: Vec<Place> = (self.shown_icons().iter())
            .zip(&self.icons.entries)
            .filter(|(shown, entry)| shown.screen == window && file_name(&entry.path) != name)
            .map(|(shown, _)| shown.place)
            .collect();
        let place = nearest_free(wanted, &used, grid.size).unwrap_or(wanted);
        let screen = window;
        let spot = self.spot(Shown { screen, place });
        self.icons.spots.insert(name, spot);
        places::save(&self.icons.spots);
    }

    /// New files appear on this monitor instead of the main one.
    pub fn put_icons_on(&mut self, names: &[String], output: &WlOutput) {
        // It may be gone since, or not be ready again.
        let mut windows = self.icons.windows.iter();
        let ready = |it: &IconWindow| it.output == *output && it.view.size.0 > 0.0;
        let Some(window) = windows.position(ready) else {
            return;
        };
        if window == self.main_icon_window() {
            return;
        }
        self.keep_places();
        let shown = self.shown_icons();
        let old = self.icons.entries.iter().zip(shown);
        let (mut all, mut wanted): (Vec<_>, Vec<_>) = (old)
            .filter(|(_, shown)| shown.screen == window)
            .map(|(entry, shown)| (file_name(&entry.path), Some(shown.place)))
            .filter(|(name, _)| !names.contains(name))
            .unzip();
        all.extend(names.iter().cloned());
        wanted.resize(all.len(), None);
        let places = places::arrange(&wanted, self.grid(window).size);
        for (name, place) in all.into_iter().zip(places) {
            if names.contains(&name) {
                let screen = window;
                let spot = self.spot(Shown { screen, place });
                self.icons.spots.insert(name, spot);
            }
        }
        places::save(&self.icons.spots);
    }

    /// Only those on the monitor in use.
    pub fn sort_icons(&mut self) {
        let window = self.icons.in_use;
        let shown = self.shown_icons();
        let screens = self.icon_screens();
        let names: Vec<String> = (self.icons.entries.iter().zip(&shown))
            .filter(|(_, shown)| shown.screen == window)
            .map(|(entry, _)| file_name(&entry.path))
            .collect();
        let places = places::arrange(&vec![None; names.len()], self.grid(window).size);
        for (name, place) in names.into_iter().zip(places) {
            let spot = self.icons.spots.entry(name).or_default();
            // Guests from a missing monitor take what is left between the others.
            if spot.screen.is_empty() || places::find(&screens, &spot.screen).is_some() {
                spot.place = place;
            }
        }
        places::save(&self.icons.spots);
        self.redraw_all();
    }

    // Carrying them

    /// Where the window begins, counted over all monitors.
    fn icon_origin(&self, window: usize) -> (f32, f32) {
        let Some(window) = self.icons.windows.get(window) else {
            return (0.0, 0.0);
        };
        let screen = self.screen_area(&window.output);
        // The taskbar can be in front of it.
        let (width, height) = window.view.size;
        match self.config.taskbar.position {
            Edge::Left => (screen.right() - width, screen.y),
            Edge::Top => (screen.x, screen.bottom() - height),
            Edge::Right | Edge::Bottom => (screen.x, screen.y),
        }
    }

    /// The window at a point, counted over all monitors.
    fn icon_window_at(&self, point: (f32, f32)) -> Option<usize> {
        (self.icons.windows.iter())
            .position(|window| self.screen_area(&window.output).contains(point))
    }

    /// Called whenever the window is drawn that the mouse started in.
    pub fn carry(&mut self, from: usize, held: PathBuf, moved: (f32, f32), mouse: (f32, f32)) {
        let origin = self.icon_origin(from);
        self.icons.carried = Some(Carried {
            from,
            held,
            moved,
            mouse: (origin.0 + mouse.0, origin.1 + mouse.1),
        });
        for index in 0..self.icons.windows.len() {
            let needed = index != from && self.shows_carried(index);
            let window = &mut self.icons.windows[index];
            // Once more after they left, so that they are gone there.
            window.view.needs_draw |= needed || (index != from && window.has_carried);
            window.has_carried = needed;
        }
    }

    /// The mouse has nothing in the hand any more.
    pub fn stop_carrying(&mut self, from: usize) {
        let ours = |carried: &mut Carried| carried.from == from;
        if self.icons.carried.take_if(ours).is_some() {
            for window in &mut self.icons.windows {
                window.has_carried = false;
                window.view.needs_draw = true;
            }
        }
    }

    pub fn is_carried(&self, entry: &Entry) -> bool {
        self.icons.carried.is_some() && self.icons.selected.contains(&entry.path)
    }

    /// The icons in the hand, with their areas in this window. They can be
    /// outside of it.
    fn carried_icons(&self, window: usize) -> Vec<(Entry, Rect)> {
        let Some(carried) = &self.icons.carried else {
            return Vec::new();
        };
        let origin = self.icon_origin(window);
        (self.icons.entries.iter().zip(self.shown_icons()))
            .filter(|(entry, _)| self.icons.selected.contains(&entry.path))
            .map(|(entry, shown)| {
                let from = self.icon_origin(shown.screen);
                let area = self.icon_area(shown).inset(2.0);
                let x = area.x + from.0 + carried.moved.0 - origin.0;
                let y = area.y + from.1 + carried.moved.1 - origin.1;
                (entry.clone(), Rect::new(x, y, area.w, area.h))
            })
            .collect()
    }

    fn shows_carried(&self, index: usize) -> bool {
        let Some(window) = self.icons.windows.get(index) else {
            return false;
        };
        let (width, height) = window.view.size;
        let all = Rect::new(0.0, 0.0, width, height);
        let mouse = self.icons.carried.as_ref().map(|carried| carried.mouse);
        mouse.and_then(|mouse| self.icon_window_at(mouse)) == Some(index)
            || (self.carried_icons(index).iter()).any(|(_, area)| {
                let overlap = area.overlap(&all);
                overlap.w > 0.0 && overlap.h > 0.0
            })
    }

    /// Where the icons would go, and the folder that is there.
    fn below_carried(&self) -> Option<(Shown, Option<Entry>)> {
        let carried = self.icons.carried.as_ref()?;
        // Between two monitors, they stay on the one they are from.
        let screen = self.icon_window_at(carried.mouse).unwrap_or(carried.from);
        let origin = self.icon_origin(screen);
        let mouse = (carried.mouse.0 - origin.0, carried.mouse.1 - origin.1);
        let place = self.grid(screen).place(mouse);
        let to = Shown { screen, place };
        let mut all = self.icons.entries.iter().zip(self.shown_icons());
        let below = all.find(|(_, shown)| *shown == to).map(|(entry, _)| entry);
        let folder = below.filter(|entry| entry.is_folder && !self.is_carried(entry));
        Some((to, folder.cloned()))
    }

    /// They are above all others.
    pub fn draw_carried(&self, ui: &mut Ui, window: usize) {
        let Some((to, folder)) = self.below_carried() else {
            return;
        };
        if to.screen == window {
            let color = match folder {
                Some(_) => with_opacity(ui.theme.accent, 0.45),
                None => [0xff, 0xff, 0xff, 0x1c],
            };
            ui.fill(self.icon_area(to).inset(2.0), ui.radius(), color);
        }
        let icon = self.grid(window).icon;
        for (entry, area) in self.carried_icons(window) {
            draw_entry(ui, &entry, area, icon);
        }
    }

    pub fn drop_carried(&mut self) {
        let below = self.below_carried();
        let (Some((to, folder)), Some(carried)) = (below, self.icons.carried.take()) else {
            return;
        };
        for window in &mut self.icons.windows {
            window.has_carried = false;
        }
        match folder {
            Some(folder) => {
                let files = self.icons.selected.clone();
                let (done, result) = files::paste(&files, &folder.path, true);
                self.icons.remember(done);
                self.file_result(result);
            }
            None => self.place_icons(&carried.held, to),
        }
        self.redraw_all();
    }

    /// Puts icons somewhere else: the one in the hand goes to `to`, the others
    /// keep their distance from it.
    fn place_icons(&mut self, held: &std::path::Path, to: Shown) {
        self.keep_places();
        let all: Vec<_> = (self.icons.entries.iter())
            .map(|entry| entry.path.clone())
            .zip(self.shown_icons())
            .collect();
        let Some((_, from)) = all.iter().find(|(path, _)| path == held).cloned() else {
            return;
        };
        let (group, others): (Vec<_>, Vec<_>) =
            (all.into_iter()).partition(|(path, _)| self.icons.selected.contains(path));
        if let [(path, _)] = group.as_slice()
            && let Some((other, _)) = others.iter().find(|(_, shown)| *shown == to)
            && from.screen == to.screen
        {
            // If there is one already, they swap.
            let (path, other) = (file_name(path), file_name(other));
            self.icons.spots.insert(path, self.spot(to));
            self.icons.spots.insert(other, self.spot(from));
            return places::save(&self.icons.spots);
        }
        let size = self.grid(to.screen).size;
        let mut used: Vec<Place> = (others.iter())
            .filter(|(_, shown)| shown.screen == to.screen)
            .map(|(_, shown)| shown.place)
            .collect();
        for (path, shown) in group {
            let wanted = moved(shown.place, from.place, to.place, size);
            // The others stay where they are.
            let place = nearest_free(wanted, &used, size).unwrap_or(wanted);
            used.push(place);
            let screen = to.screen;
            let spot = self.spot(Shown { screen, place });
            self.icons.spots.insert(file_name(&path), spot);
        }
        places::save(&self.icons.spots);
    }
}

/// The place that is as far from `place` as `to` is from `from`.
fn moved(place: Place, from: Place, to: Place, size: Place) -> Place {
    let shift = |place: usize, from: usize, to: usize, count: usize| {
        (place + to)
            .saturating_sub(from)
            .min(count.saturating_sub(1))
    };
    let column = shift(place.0, from.0, to.0, size.0);
    (column, shift(place.1, from.1, to.1, size.1))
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

    #[test]
    fn a_group_keeps_its_shape() {
        let size = (10, 6);
        assert_eq!(moved((2, 3), (1, 1), (4, 2), size), (5, 4));
        // At the edges, there is no space for that.
        assert_eq!(moved((0, 0), (3, 3), (1, 1), size), (0, 0));
        assert_eq!(moved((5, 5), (1, 1), (9, 5), size), (9, 5));
    }
}
