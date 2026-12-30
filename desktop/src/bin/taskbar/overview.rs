// SPDX-License-Identifier: GPL-3.0-only

//! All windows next to each other, and the workspaces above them. A click opens
//! one, and a window can be carried to another workspace.

use std::collections::HashMap;

use cosmic_client_toolkit::{
    cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State as WindowState,
    screencopy::{CaptureOptions, CaptureSession, CaptureSource, Formats, Frame},
    wayland_protocols::ext::workspace::v1::client::ext_workspace_handle_v1::{
        ExtWorkspaceHandleV1, State as Shown,
    },
};
use desktop::{
    canvas::Rect,
    lang::t,
    theme::with_opacity,
    ui::{Align, SMALL, TEXT, Ui},
};
use smithay_client_toolkit::{
    reexports::client::{Proxy, protocol::wl_output::WlOutput},
    seat::keyboard::Keysym,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};
use tiny_skia::Pixmap;

use crate::{Taskbar, View, WindowId, copying::Copy, screenshot::shrink};

/// Larger pictures of windows aren't kept.
const PICTURE: (u32, u32) = (960, 600);
const EDGE: f32 = 40.0;
const GAP: f32 = 24.0;
/// The title above a window.
const TITLE: f32 = 34.0;
const WORKSPACE: (f32, f32) = (168.0, 60.0);

#[derive(Default)]
pub struct Overview {
    pub window: Option<OverviewWindow>,
    /// Those that the window manager is still working on.
    copies: Vec<(WindowId, Copy)>,
    /// `None` if there can't be one.
    pictures: HashMap<WindowId, Option<Pixmap>>,
    /// Chosen with the keys.
    selected: usize,
}

pub struct OverviewWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
}

/// A window in the overview.
struct Shot {
    id: WindowId,
    app: String,
    title: String,
}

struct Place {
    handle: ExtWorkspaceHandleV1,
    name: String,
    active: bool,
}

enum Wanted {
    Close,
    Open(WindowId),
    End(WindowId),
    Go(ExtWorkspaceHandleV1),
    Carry(WindowId, ExtWorkspaceHandleV1),
}

impl Taskbar {
    pub fn toggle_overview(&mut self) {
        if self.overview.window.is_some() {
            return self.close_overview();
        }
        let Some(output) = self.active_output() else {
            return;
        };
        self.close_popup();
        let layer = self.create_layer(&output, Layer::Overlay, "overview");
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        layer.commit();
        let scale = self.scale_of(&output) as f32;
        self.overview.window = Some(OverviewWindow {
            output,
            layer,
            view: View::new((0.0, 0.0), scale),
        });
        // Like Alt+Tab, it starts with the window that was used before.
        self.overview.selected = (self.overview_windows().len() > 1) as usize;
        self.overview_changed();
    }

    pub fn close_overview(&mut self) {
        self.overview = Overview::default();
    }

    /// Windows or workspaces came, went or changed.
    pub fn overview_changed(&mut self) {
        let Some(window) = &mut self.overview.window else {
            return;
        };
        window.view.needs_draw = true;
        for shot in self.overview_windows() {
            let known = self.overview.pictures.contains_key(&shot.id)
                || self.overview.copies.iter().any(|(id, _)| *id == shot.id);
            if known {
                continue;
            }
            let source = CaptureSource::Toplevel(shot.id.clone());
            match self.start_copy(&source, CaptureOptions::empty()) {
                Ok(copy) => self.overview.copies.push((shot.id, copy)),
                Err(err) => {
                    eprintln!("No picture of a window: {err}");
                    self.overview.pictures.insert(shot.id, None);
                }
            }
        }
    }

    /// The windows of the workspaces in use, the one that was used last first.
    fn overview_windows(&self) -> Vec<Shot> {
        let shown = |handle| {
            let workspace = self.workspaces.workspace_info(handle);
            workspace.is_none_or(|workspace| workspace.state.contains(Shown::Active))
        };
        let mut windows: Vec<_> = (self.windows.toplevels())
            .filter(|window| window.workspace.is_empty() || window.workspace.iter().any(shown))
            .map(|window| {
                let used = self.last_used.get(&window.foreign_toplevel).copied();
                let minimized = window.state.contains(&WindowState::Minimized);
                let app = self.app_of_window.get(&window.app_id);
                let shot = Shot {
                    id: window.foreign_toplevel.clone(),
                    app: app.cloned().unwrap_or_default(),
                    title: window.title.clone(),
                };
                ((minimized, std::cmp::Reverse(used)), shot)
            })
            .collect();
        windows.sort_by_key(|(order, _)| *order);
        windows.into_iter().map(|(_, shot)| shot).collect()
    }

    fn overview_places(&self) -> Vec<Place> {
        let output = self.overview.window.as_ref().map(|window| &window.output);
        let mut places: Vec<_> = (self.workspaces.workspace_groups())
            .filter(|group| output.is_some_and(|output| group.outputs.contains(output)))
            .flat_map(|group| &group.workspaces)
            .filter_map(|handle| self.workspaces.workspace_info(handle))
            .filter(|workspace| !workspace.state.contains(Shown::Hidden))
            .collect();
        places.sort_by(|a, b| a.coordinates.cmp(&b.coordinates).then(a.name.cmp(&b.name)));
        let place = |workspace: &cosmic_client_toolkit::workspace::Workspace| Place {
            handle: workspace.handle.clone(),
            name: workspace.name.clone(),
            active: workspace.state.contains(Shown::Active),
        };
        places.into_iter().map(place).collect()
    }

    pub fn overview_key(&mut self, key: Keysym) {
        let windows = self.overview_windows();
        let count = windows.len();
        let size = (self.overview.window.as_ref()).map_or((0.0, 0.0), |window| window.view.size);
        let columns = grid(count, space(size)).0;
        let selected = self.overview.selected.min(count.saturating_sub(1));
        let last = count.saturating_sub(1);
        self.overview.selected = match key {
            Keysym::Escape => return self.close_overview(),
            Keysym::Return | Keysym::KP_Enter | Keysym::space => {
                return match windows.into_iter().nth(selected) {
                    Some(window) => self.overview_does(Wanted::Open(window.id)),
                    None => self.close_overview(),
                };
            }
            Keysym::Delete => {
                if let Some(window) = windows.into_iter().nth(selected) {
                    self.overview_does(Wanted::End(window.id));
                }
                return;
            }
            Keysym::Tab if selected == last => 0,
            Keysym::Tab | Keysym::Right => (selected + 1).min(last),
            Keysym::ISO_Left_Tab if selected == 0 => last,
            Keysym::ISO_Left_Tab | Keysym::Left => selected.saturating_sub(1),
            Keysym::Down if selected + columns <= last => selected + columns,
            Keysym::Up if selected >= columns => selected - columns,
            _ => selected,
        };
        if let Some(window) = &mut self.overview.window {
            window.view.needs_draw = true;
        }
    }

    fn overview_does(&mut self, wanted: Wanted) {
        match wanted {
            Wanted::Close => self.close_overview(),
            Wanted::Open(window) => {
                // First, or the overview would keep the keyboard.
                self.close_overview();
                if let (Some(handle), Some(seat)) = (self.handle(&window), &self.seat) {
                    self.window_manager.manager.activate(&handle, seat);
                }
            }
            Wanted::End(window) => self.close_window(&window),
            Wanted::Go(workspace) => {
                workspace.activate();
                if let Ok(manager) = self.workspaces.workspace_manager().get() {
                    manager.commit();
                }
                self.overview.selected = 0;
            }
            Wanted::Carry(window, workspace) => {
                let manager = &self.window_manager.manager;
                let output = self.overview.window.as_ref().map(|window| &window.output);
                // Older window managers don't know this.
                if let (Some(handle), Some(output), 4..) =
                    (self.handle(&window), output, manager.version())
                {
                    manager.move_to_ext_workspace(&handle, &workspace, output);
                }
            }
        }
    }

    pub fn draw_overview(&mut self, ui: &mut Ui) {
        let (width, height) = ui.size();
        let whole = Rect::new(0.0, 0.0, width, height);
        let ground = ui.touch("ground", whole);
        ui.fill(whole, 0.0, with_opacity(ui.theme.frame, 0.96));
        let mut wanted = ground.left().then_some(Wanted::Close);

        let windows = self.overview_windows();
        let places = self.overview_places();
        let (columns, lines) = grid(windows.len(), space((width, height)));
        let area = space((width, height));
        let cell = (
            (area.w - GAP * (columns as f32 - 1.0)) / columns as f32,
            (area.h - GAP * (lines as f32 - 1.0)) / lines as f32,
        );
        let mut carried = None;
        for (index, window) in windows.iter().enumerate() {
            let (column, line) = (index % columns, index / columns);
            // The last line is in the middle.
            let in_line = (windows.len() - line * columns).min(columns) as f32;
            let left = area.x + (area.w - in_line * (cell.0 + GAP) + GAP) / 2.0;
            let place = Rect::new(
                (left + column as f32 * (cell.0 + GAP)).round(),
                (area.y + line as f32 * (cell.1 + GAP)).round(),
                cell.0,
                cell.1,
            );
            let selected = index == self.overview.selected.min(windows.len() - 1);
            let (action, moved) = self.draw_shot(ui, window, place, selected);
            wanted = action.or(wanted);
            if let Some(dropped) = moved {
                carried = Some((window, dropped));
            }
        }
        if windows.is_empty() {
            let text = t("No windows are open here", "Nejsou tu otevřená žádná okna");
            ui.text(area, Align::Center, ui.dim(18.0), text);
        }

        let target = self.draw_workspaces(ui, &places, carried.is_some());
        if let Some((window, dropped)) = carried {
            if let Some((x, y)) = ui.memory.mouse {
                let ghost = Rect::new(x - 90.0, y - 20.0, 180.0, 40.0);
                self.draw_name(ui, window, ghost, true);
            }
            match target {
                Some(index) if dropped && !places[index].active => {
                    let place = places[index].handle.clone();
                    wanted = Some(Wanted::Carry(window.id.clone(), place));
                }
                _ => {}
            }
        } else if let Some(index) = target {
            wanted = Some(Wanted::Go(places[index].handle.clone()));
        }
        if let Some(wanted) = wanted {
            self.overview_does(wanted);
            ui.memory.again = true;
        }
    }

    /// Returns what was clicked, and whether the window is being carried: `true`
    /// when it was dropped.
    fn draw_shot(
        &self,
        ui: &mut Ui,
        window: &Shot,
        place: Rect,
        selected: bool,
    ) -> (Option<Wanted>, Option<bool>) {
        let picture = self.overview.pictures.get(&window.id);
        let picture = picture.and_then(|picture| picture.as_ref());
        let scale = ui.scale();
        let most = (place.w, place.h - TITLE);
        let size = match picture {
            Some(picture) => {
                let (w, h) = (
                    picture.width() as f32 / scale,
                    picture.height() as f32 / scale,
                );
                // Small windows don't get larger than they are.
                let zoom = (most.0 / w).min(most.1 / h).min(1.0);
                ((w * zoom).max(150.0), h * zoom)
            }
            None => (most.0.min(280.0), most.1.min(170.0)),
        };
        let card = Rect::new(
            (place.x + (place.w - size.0) / 2.0).round(),
            (place.y + (most.1 - size.1) / 2.0).round(),
            size.0.round(),
            (size.1 + TITLE).round(),
        );
        let drag = ui.drag(("window", &window.id), card);
        let response = drag.response;
        let round = ui.theme.corners;
        let faded = drag.moved.is_some();
        ui.fill(card, round, ui.theme.card);
        self.draw_name(ui, window, Rect { h: TITLE, ..card }, false);
        let inside = Rect::new(card.x, card.y + TITLE, card.w, card.h - TITLE);
        match picture {
            Some(picture) => {
                let zoom = inside.h / picture.height() as f32;
                let width = picture.width() as f32 * zoom;
                let x = inside.x + (inside.w - width) / 2.0;
                ui.photo(Rect::new(x, inside.y, width, inside.h), picture.as_ref());
            }
            None => {
                if let Some(app) = self.apps.get(&window.app) {
                    ui.app_icon(app, inside.middle(), 56.0);
                }
            }
        }
        if faded {
            ui.fill(card, round, with_opacity(ui.theme.frame, 0.6));
        }
        let frame = card.inset(-3.0);
        if selected || response.hovered {
            let color = match selected {
                true => ui.theme.accent,
                false => with_opacity(ui.theme.text, 0.4),
            };
            ui.ring(frame, round + 3.0, 2.0, color);
        } else {
            ui.outline(card, round, ui.theme.border);
        }
        let cross = Rect::new(
            card.right() - TITLE + 2.0,
            card.y + 2.0,
            TITLE - 4.0,
            TITLE - 4.0,
        );
        let close = ui.icon_button(("end", &window.id), cross, "close");
        let middle = response.clicked == Some(desktop::ui::Button::Middle);
        let wanted = match () {
            _ if close || middle => Some(Wanted::End(window.id.clone())),
            _ if response.left() => Some(Wanted::Open(window.id.clone())),
            _ => None,
        };
        (wanted, drag.moved.map(|_| drag.dropped))
    }

    /// The icon and the title of a window.
    fn draw_name(&self, ui: &mut Ui, window: &Shot, area: Rect, card: bool) {
        if card {
            ui.fill(area, ui.theme.corners, ui.theme.card);
            ui.ring(area, ui.theme.corners, 2.0, ui.theme.accent);
        }
        let app = self.apps.get(&window.app);
        if let Some(app) = app {
            ui.app_icon(app, (area.x + 19.0, area.middle().1), 18.0);
        }
        let title = match (window.title.as_str(), app) {
            ("", Some(app)) => &app.name,
            (title, _) => title,
        };
        let text = Rect::new(area.x + 36.0, area.y, area.w - 36.0 - TITLE, area.h);
        ui.text(text, Align::Left, ui.style(TEXT), title);
    }

    /// Returns the one that was clicked, or that a window is carried over.
    fn draw_workspaces(&self, ui: &mut Ui, places: &[Place], carrying: bool) -> Option<usize> {
        let (width, _) = ui.size();
        let count = places.len() as f32;
        let gap = 12.0;
        let size = WORKSPACE
            .0
            .min((width - 2.0 * EDGE + gap) / count.max(1.0) - gap);
        let mut x = ((width - count * (size + gap) + gap) / 2.0).round();
        let mut target = None;
        for (index, place) in places.iter().enumerate() {
            let card = Rect::new(x, 24.0, size, WORKSPACE.1);
            x += size + gap;
            let response = ui.touch(("workspace", index), card);
            let over = ui.memory.mouse.is_some_and(|mouse| card.contains(mouse));
            let round = ui.theme.corners;
            ui.fill(card, round, ui.theme.card);
            ui.highlight(card, round, response);
            match place.active || carrying && over {
                true => ui.ring(card, round, 2.0, ui.theme.accent),
                false => ui.outline(card, round, ui.theme.border),
            }
            // The window manager only gives them numbers.
            let name = match place.name.parse::<u32>() {
                Ok(number) => format!("{} {number}", t("Desktop", "Plocha")),
                Err(_) => place.name.clone(),
            };
            let apps = self.apps_on(&place.handle);
            let lines = Rect::new(card.x, card.y + 6.0, card.w, 24.0);
            let style = if place.active {
                ui.bold(TEXT)
            } else {
                ui.style(TEXT)
            };
            ui.text(lines, Align::Center, style, &name);
            let row = Rect::new(card.x, card.y + 30.0, card.w, 22.0);
            if apps.is_empty() {
                ui.text(row, Align::Center, ui.dim(SMALL), t("Empty", "Prázdná"));
            }
            let mut place = row.middle().0 - (apps.len() as f32 - 1.0) * 11.0;
            for app in &apps {
                if let Some(app) = self.apps.get(app) {
                    ui.app_icon(app, (place, row.middle().1), 16.0);
                }
                place += 22.0;
            }
            if response.left() || carrying && over {
                target = Some(index);
            }
        }
        target
    }

    /// A few of the apps with windows there.
    fn apps_on(&self, workspace: &ExtWorkspaceHandleV1) -> Vec<String> {
        let mut apps: Vec<String> = (self.windows.toplevels())
            .filter(|window| window.workspace.contains(workspace))
            .filter_map(|window| self.app_of_window.get(&window.app_id).cloned())
            .collect();
        apps.sort();
        apps.dedup();
        apps.truncate(5);
        apps
    }

    // Pictures of windows. They tell whether the session was one of theirs.

    pub fn thumbnail_starts(&mut self, session: &CaptureSession, formats: &Formats) -> bool {
        let mut copies = self.overview.copies.iter_mut();
        let Some((_, copy)) = copies.find(|(_, copy)| copy.session == *session) else {
            return false;
        };
        if let Err(err) = copy.begin(formats, &self.qh) {
            eprintln!("No picture of a window: {err}");
            return self.thumbnail_failed(session);
        }
        true
    }

    pub fn thumbnail_ready(&mut self, session: &CaptureSession, info: &Frame) -> bool {
        self.thumbnail_ends(session, |copy| shrink(&copy.finish(info)?, PICTURE))
    }

    pub fn thumbnail_failed(&mut self, session: &CaptureSession) -> bool {
        self.thumbnail_ends(session, |_| None)
    }

    fn thumbnail_ends(
        &mut self,
        session: &CaptureSession,
        picture: impl FnOnce(&mut Copy) -> Option<Pixmap>,
    ) -> bool {
        let copies = &mut self.overview.copies;
        let Some(index) = copies.iter().position(|(_, copy)| copy.session == *session) else {
            return false;
        };
        let (window, mut copy) = copies.swap_remove(index);
        self.overview.pictures.insert(window, picture(&mut copy));
        if let Some(window) = &mut self.overview.window {
            window.view.needs_draw = true;
        }
        true
    }
}

/// Where the windows go, below the workspaces.
fn space((width, height): (f32, f32)) -> Rect {
    let top = 24.0 + WORKSPACE.1 + 32.0;
    let (w, h) = (width - 2.0 * EDGE, height - top - EDGE);
    Rect::new(EDGE, top, w.max(100.0), h.max(100.0))
}

/// Columns and lines that make the windows as large as possible.
fn grid(count: usize, area: Rect) -> (usize, usize) {
    let height = |columns: usize| {
        let lines = count.div_ceil(columns);
        let width = (area.w - GAP * (columns as f32 - 1.0)) / columns as f32;
        let height = (area.h - GAP * (lines as f32 - 1.0)) / lines as f32 - TITLE;
        // Most windows are about this wide.
        height.min(width / 1.6)
    };
    // The same size with fewer columns is better, then less stays empty.
    let columns = (2..=count).fold(1, |best, columns| {
        match height(columns) > height(best) + 1.0 {
            true => columns,
            false => best,
        }
    });
    (columns, count.div_ceil(columns).max(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grids_fit_the_screen() {
        let area = space((1920.0, 1080.0));
        assert_eq!(grid(0, area), (1, 1));
        assert_eq!(grid(1, area), (1, 1));
        assert_eq!(grid(2, area), (2, 1));
        assert_eq!(grid(4, area), (2, 2));
        assert_eq!(grid(9, area), (3, 3));
        // A screen on its side.
        assert_eq!(grid(3, space((1080.0, 1920.0))), (1, 3));
        for count in 1..40 {
            let (columns, lines) = grid(count, area);
            assert!(columns * lines >= count && columns * (lines - 1) < count);
        }
    }
}
