// SPDX-License-Identifier: GPL-3.0-only

//! The bar itself. It has three zones, and each has a list of items.
//!
//! `item_width` measures an item, `draw_item` draws it. A new one also needs a
//! line in `Item` (config.rs), and a name in the Settings app.

use chrono::Local;
use desktop::{
    canvas::Rect,
    config::{Edge, Item, Length, Zone},
    modules::Module,
    panels::{battery_icon, microphone_icon, volume_icon},
    system::{audio::Which, locale::short_layout},
    theme::with_opacity,
    ui::{Align, Button, SMALL, Ui, WHEEL_STEP},
};

use crate::{Taskbar, buttons::Click, osd::Change, popups::Popup};

const GAP: f32 = 4.0;
/// Between the ends of the bar and its items.
const PAD: f32 = 6.0;
/// The height of a line of the clock, if the bar is on the side.
const CLOCK_LINE: f32 = 16.0;
/// What is left of a hidden bar, to touch it with the mouse.
const STRIP: f32 = 2.0;

/// Where to draw an item.
#[derive(Clone, Copy)]
struct Slot {
    bar: usize,
    /// All of the item. Reaches to the edge of the screen, so that a click at
    /// the very edge hits it.
    touch: Rect,
    /// The part of it on the bar.
    area: Rect,
    /// The bar is on the side of the screen.
    side: bool,
}

impl Slot {
    /// One of several things that share the slot, each with the same size.
    fn part(self, index: usize, size: f32) -> Slot {
        let from = index as f32 * size;
        let part = |area: Rect| match self.side {
            true => Rect::new(area.x, self.area.y + from, area.w, size),
            false => Rect::new(self.area.x + from, area.y, size, area.h),
        };
        Slot {
            touch: part(self.touch),
            area: part(self.area),
            ..self
        }
    }

    /// The background of an app button.
    fn square(&self) -> Rect {
        let Rect { x, y, w, h } = self.area;
        match self.side {
            true => Rect::new(x + 4.0, y + GAP / 2.0, w - 8.0, h - GAP),
            false => Rect::new(x + GAP / 2.0, y + 4.0, w - GAP, h - 8.0),
        }
    }

    /// The background of a small icon.
    fn small(&self) -> Rect {
        let Rect { x, y, w, h } = self.area;
        match self.side {
            true => Rect::new(x + 6.0, y, w - 12.0, h),
            false => Rect::new(x, y + 6.0, w, h - 12.0),
        }
    }
}

impl Taskbar {
    /// Returns the part of the surface that reacts to the mouse.
    pub fn draw_bar(&mut self, ui: &mut Ui, bar: usize) -> Rect {
        let (width, height) = ui.size();
        let config = self.config.taskbar.clone();
        let edge = config.position;
        let side = edge.is_side();
        // The bar is long in one direction and thin in the other one. These
        // make an area from its place along the bar and across it.
        let (long, thin) = if side {
            (height, width)
        } else {
            (width, height)
        };
        let area = |along: f32, across: f32, length: f32, thickness: f32| match side {
            true => Rect::new(across, along, thickness, length),
            false => Rect::new(along, across, length, thickness),
        };
        // The edge of the screen is at the end of the surface.
        let at_end = matches!(edge, Edge::Bottom | Edge::Right);
        self.button_areas.clear();
        if !self.is_built_in(Module::Taskbar) {
            // Our pop-ups still need something to belong to. Nobody sees it,
            // and clicks go through.
            return Rect::new(-1.0, -1.0, 0.0, 0.0);
        }
        if self.bars[bar].hidden {
            let across = if at_end { thin - STRIP } else { 0.0 };
            let strip = area(0.0, across, long, STRIP);
            ui.touch("strip", strip);
            return strip;
        }

        let gap = config.gap();
        let thickness = thin - gap;
        let across = if at_end { 0.0 } else { gap };
        let (mut from, mut length) = (gap, long - 2.0 * gap);
        let mut sizes = Zone::ALL.map(|zone| {
            let items = config.zone(zone).iter();
            items.map(|item| self.item_size(ui, *item, thickness)).sum()
        });
        // Many windows get smaller buttons.
        let all: f32 = sizes.iter().sum();
        let missing = all - (length - 2.0 * PAD);
        let mut squeeze = 0.0;
        if missing > 0.0
            && let Some((zone, _)) = config.find(Item::Windows)
        {
            squeeze = missing.min(self.item_size(ui, Item::Windows, thickness));
            sizes[zone as usize] -= squeeze;
        }
        let [left, middle, right] = sizes;
        if config.length == Length::Fit {
            let needed = (left + middle + right + 2.0 * PAD).min(length);
            from = ((long - needed) / 2.0).round();
            length = needed;
        }

        let panel = area(from, across, length, thickness);
        let round = config.floating || config.length == Length::Fit;
        let radius = if round { ui.theme.corners } else { 0.0 };
        ui.fill(
            panel,
            radius,
            with_opacity(ui.theme.background, config.opacity),
        );
        if round {
            ui.outline(panel, radius, ui.theme.border);
        } else {
            // A thin line towards the windows.
            let across = if at_end { 0.0 } else { thin - 1.0 };
            ui.fill(area(from, across, length, 1.0), 0.0, ui.theme.border);
        }
        let touch = area(from, 0.0, length, thin);
        let empty = ui.touch("bar", touch);
        if empty.right() {
            let (x, y) = ui.memory.mouse.unwrap_or_default();
            let mouse = area(if side { y } else { x }, 0.0, 1.0, thin);
            self.toggle(Popup::Bar, bar, mouse);
        } else if empty.left() {
            self.close_popup();
        }

        let first = from + PAD;
        let last = from + length - PAD - right;
        // In the middle of the screen, unless the others need that place.
        let center = ((long - middle) / 2.0).min(last - middle).max(first + left);
        for (zone, start) in Zone::ALL.into_iter().zip([first, center, last]) {
            let mut place = start.round();
            for item in config.zone(zone) {
                let mut size = self.item_size(ui, *item, thickness);
                if *item == Item::Windows {
                    size -= squeeze;
                }
                if size > 0.0 {
                    let slot = Slot {
                        bar,
                        touch: area(place, 0.0, size, thin),
                        area: area(place, across, size, thickness),
                        side,
                    };
                    self.draw_item(ui, *item, slot);
                }
                place += size;
            }
        }
        touch
    }

    /// How long an item is, along the bar. Zero if there is nothing to show,
    /// like the battery of a desktop computer.
    fn item_size(&self, ui: &mut Ui, item: Item, thickness: f32) -> f32 {
        let style = ui.style(SMALL + 0.5);
        let square = thickness - 8.0 + GAP;
        let side = self.config.taskbar.position.is_side();
        match item {
            Item::Start | Item::Overview => square,
            Item::Windows => self.buttons.len() as f32 * square,
            Item::Apps => self.status.tray.len() as f32 * 28.0,
            Item::Keyboard => match self.layout_label() {
                Some(_) if side => 30.0,
                Some(label) => ui.text_width(&label, style).ceil() + 16.0,
                None => 0.0,
            },
            Item::Bluetooth if !self.status.bluetooth.available => 0.0,
            Item::Notifications if !self.is_built_in(Module::Notifications) => 0.0,
            Item::Bluetooth
            | Item::Network
            | Item::Microphone
            | Item::Volume
            | Item::Notifications
            | Item::Desktop => 32.0,
            Item::Battery => match self.battery_label() {
                Some(label) if side => {
                    if label.is_empty() {
                        32.0
                    } else {
                        44.0
                    }
                }
                Some(label) if label.is_empty() => 36.0,
                Some(label) => 42.0 + ui.text_width(&label, style).ceil(),
                None => 0.0,
            },
            Item::Clock if side => self.clock_lines(ui, thickness).len() as f32 * CLOCK_LINE + 14.0,
            Item::Clock => {
                let (time, date) = self.clock_labels();
                let mut width = ui.text_width(&time, style);
                if let Some(date) = date {
                    width = width.max(ui.text_width(&date, style));
                }
                width.ceil() + 16.0
            }
            Item::Space => 16.0,
            Item::Line => 13.0,
        }
    }

    fn draw_item(&mut self, ui: &mut Ui, item: Item, slot: Slot) {
        let Slot {
            bar,
            touch,
            area,
            side,
        } = slot;
        let style = ui.style(SMALL + 0.5);
        match item {
            Item::Start => self.draw_start_button(ui, slot),
            Item::Windows => self.draw_buttons(ui, slot),
            Item::Apps => self.draw_tray(ui, slot),
            Item::Clock => {
                self.status_button(ui, slot, "clock", Popup::Calendar);
                if side {
                    let lines = self.clock_lines(ui, area.w);
                    for (index, text) in lines.iter().enumerate() {
                        let y = area.y + 7.0 + index as f32 * CLOCK_LINE;
                        let line = Rect::new(area.x, y, area.w, CLOCK_LINE);
                        ui.text(line, Align::Center, style, text);
                    }
                    return;
                }
                let (time, date) = self.clock_labels();
                let text = Rect::new(area.x + 8.0, area.y, area.w - 16.0, area.h);
                let (_, middle) = area.middle();
                let line = |y: f32| Rect::new(text.x, y, text.w, 16.0);
                match date {
                    // A low bar has only room for one line.
                    Some(date) if area.h >= 38.0 => {
                        ui.text(line(middle - 16.0), Align::Right, style, &time);
                        ui.text(line(middle), Align::Right, style, &date);
                    }
                    _ => ui.text(text, Align::Center, style, &time),
                }
            }
            Item::Battery => {
                self.status_button(ui, slot, "battery", Popup::Power);
                if let Some(battery) = &self.status.battery {
                    let place = match side {
                        true => (area.middle().0, area.y + 16.0),
                        false => (area.x + 18.0, area.middle().1),
                    };
                    battery_icon(ui, place, battery);
                }
                let text = self.battery_label().unwrap_or_default();
                if side {
                    let label = Rect::new(area.x, area.y + 24.0, area.w, 16.0);
                    ui.text(label, Align::Center, style, &text);
                } else {
                    let label = Rect::new(area.x + 34.0, area.y, area.w - 34.0, area.h);
                    ui.text(label, Align::Left, style, &text);
                }
            }
            Item::Volume | Item::Microphone => {
                let which = match item {
                    Item::Volume => Which::Speaker,
                    _ => Which::Microphone,
                };
                let popup = Popup::Sound(which);
                let clicked = self.status_button(ui, slot, (which, "sound"), popup);
                let sound = self.status.audio.side(which);
                // The wheel changes the volume, the middle button mutes.
                let over = ui.memory.mouse.is_some_and(|mouse| touch.contains(mouse));
                if over && ui.input.scroll != 0.0 && !sound.devices.is_empty() {
                    let steps = std::mem::take(&mut ui.input.scroll) / WHEEL_STEP;
                    sound.volume = (sound.volume - 0.02 * steps).clamp(0.0, 1.0);
                    self.system.set_volume(which, sound.volume);
                    // The icon alone wouldn't show how loud it is now.
                    if which == Which::Speaker && self.plays_on_taskbar() {
                        self.changed(Change::Volume);
                    }
                }
                if clicked == Some(Button::Middle) {
                    self.toggle_mute(which);
                }
                let sound = self.status.audio.side(which);
                let icon = match which {
                    Which::Speaker => volume_icon(sound.volume, sound.muted),
                    Which::Microphone => microphone_icon(sound.muted),
                };
                let color = match sound.devices.is_empty() {
                    true => ui.theme.text_dim,
                    false => ui.theme.text,
                };
                ui.icon(icon, area.middle(), 16.0, color);
            }
            Item::Network => {
                let network = &self.status.network;
                let icon = match network.active() {
                    _ if network.wired => "wired",
                    Some(wifi) => wifi.icon(),
                    None => "wifi-off",
                };
                self.status_button(ui, slot, "network", Popup::Network);
                ui.icon(icon, area.middle(), 16.0, ui.theme.text);
            }
            Item::Bluetooth => {
                self.status_button(ui, slot, "bluetooth", Popup::Bluetooth);
                let color = match (self.status.bluetooth.on, self.status.bluetooth.connected()) {
                    (_, true) => ui.accent_text(),
                    (true, false) => ui.theme.text,
                    (false, false) => ui.theme.text_dim,
                };
                ui.icon("bluetooth", area.middle(), 16.0, color);
            }
            Item::Keyboard => {
                self.status_button(ui, slot, "keyboard", Popup::Keyboard);
                let label = self.layout_label().unwrap_or_default();
                ui.text(area, Align::Center, style, &label);
            }
            Item::Notifications => {
                self.bell = touch;
                let popup = Popup::Notifications;
                let clicked = self.status_button(ui, slot, "notifications", popup);
                if clicked == Some(Button::Middle) {
                    self.change_do_not_disturb();
                }
                let (x, y) = area.middle();
                let (icon, color) = match self.config.notifications.do_not_disturb {
                    true => ("bell-off", ui.theme.text_dim),
                    false => ("bell", ui.theme.text),
                };
                ui.icon(icon, (x, y), 16.0, color);
                if self.notices.any_new() {
                    let dot = Rect::new(x + 2.5, y - 8.5, 7.0, 7.0);
                    ui.fill(dot, 3.5, ui.theme.accent);
                }
            }
            Item::Overview => {
                let response = ui.touch("overview", touch);
                ui.highlight(slot.small(), ui.radius(), response);
                ui.icon("overview", area.middle(), 20.0, ui.theme.text);
                if response.left() {
                    self.toggle_overview();
                } else if response.right() {
                    self.toggle(Popup::Bar, bar, touch);
                }
            }
            Item::Desktop => {
                let response = ui.touch("desktop", touch);
                ui.highlight(slot.small(), ui.radius(), response);
                ui.icon("desktop", area.middle(), 16.0, ui.theme.text);
                if response.left() {
                    self.close_popup();
                    self.show_desktop();
                } else if response.right() {
                    self.toggle(Popup::Bar, bar, touch);
                }
            }
            Item::Space => {}
            Item::Line => {
                let (x, y) = area.middle();
                let (width, height) = (area.w * 0.45, area.h * 0.45);
                let line = match side {
                    true => Rect::new(x - width / 2.0, y.round(), width, 1.0),
                    false => Rect::new(x.round(), y - height / 2.0, 1.0, height),
                };
                ui.fill(line, 0.0, with_opacity(ui.theme.text, 0.2));
            }
        }
    }

    fn layout_label(&self) -> Option<String> {
        let layouts = &self.config.keyboard.layouts;
        let layout = layouts.get(self.layout as usize).or(layouts.first())?;
        Some(short_layout(layout))
    }

    /// The percentage if it should be shown. `None` without a battery.
    fn battery_label(&self) -> Option<String> {
        let battery = self.status.battery.as_ref()?;
        Some(match self.config.taskbar.battery_percent {
            true => format!("{} %", (battery.level * 100.0).round()),
            false => String::new(),
        })
    }

    fn clock_labels(&self) -> (String, Option<String>) {
        let clock = &self.config.clock;
        let now = Local::now();
        let date = clock.date.then(|| format_date(&now, &clock.date_format));
        (now.format(clock.time_format()).to_string(), date)
    }

    /// The clock on a bar on the side, which has only room for short lines.
    fn clock_lines(&self, ui: &mut Ui, width: f32) -> Vec<String> {
        let (time, date) = self.clock_labels();
        let style = ui.style(SMALL + 0.5);
        let mut fits = |text: &str| ui.text_width(text, style) <= width - 4.0;
        let mut lines = short_lines(&time, &mut fits);
        if let Some(date) = date {
            lines.extend(short_lines(&date, &mut fits));
        }
        lines
    }

    fn draw_start_button(&mut self, ui: &mut Ui, slot: Slot) {
        let square = slot.square();
        let response = ui.touch("start", slot.touch);
        if self.is_open(&Popup::Start) {
            ui.fill(square, ui.radius(), ui.theme.control);
        }
        ui.highlight(square, ui.radius(), response);
        let size = self.config.taskbar.icon_size * 0.8;
        ui.logo(&self.config.taskbar, square.middle(), size);
        if response.left() {
            self.toggle_start(slot.bar, slot.touch);
        } else if response.right() {
            self.toggle(Popup::Bar, slot.bar, slot.touch);
        }
    }

    /// Pinned apps and open windows.
    fn draw_buttons(&mut self, ui: &mut Ui, slot: Slot) {
        let count = self.buttons.len();
        let length = if slot.side { slot.area.h } else { slot.area.w };
        let size = length / count as f32;
        for index in 0..count {
            let button = self.buttons[index].clone();
            let part = slot.part(index, size);
            let (area, square) = (part.touch, part.square());
            self.button_areas.push(square);
            let response = ui.touch(("app", &button.app), area);
            let active = button.is_active();
            if active {
                ui.fill(square, ui.radius(), ui.theme.control);
            }
            ui.highlight(square, ui.radius(), response);
            if let Some(app) = self.apps.get(&button.app) {
                let most = (square.h.max(square.w) - 8.0)
                    .min(square.h.min(square.w) - 2.0)
                    .max(8.0);
                let icon = self.config.taskbar.icon_size.min(most);
                ui.app_icon(app, square.middle(), icon);
            }
            if !button.windows.is_empty() {
                let (length, color) = match active {
                    true => (16.0, ui.theme.accent),
                    false => (6.0, ui.theme.text_dim),
                };
                let (x, y) = square.middle();
                // Next to the edge of the screen.
                let line = match self.config.taskbar.position {
                    Edge::Left => Rect::new(square.x, y - length / 2.0, 3.0, length),
                    Edge::Right => Rect::new(square.right() - 3.0, y - length / 2.0, 3.0, length),
                    _ => Rect::new(x - length / 2.0, square.bottom() - 3.0, length, 3.0),
                };
                ui.fill(line, 1.5, color);
            }
            match response.clicked {
                Some(Button::Left) => {
                    self.close_popup();
                    self.click(button.click(), &button.app);
                }
                Some(Button::Middle) => {
                    self.close_popup();
                    self.click(Click::Start, &button.app);
                }
                Some(Button::Right) => {
                    let app = button.app.clone();
                    self.toggle(Popup::App(app), slot.bar, area);
                }
                None => {}
            }
        }
    }

    /// The icons of background apps.
    fn draw_tray(&mut self, ui: &mut Ui, slot: Slot) {
        for (index, item) in self.status.tray.clone().into_iter().enumerate() {
            let part = slot.part(index, 28.0);
            let (touch, area) = (part.touch, part.area);
            let response = ui.touch(("tray", item.key()), touch);
            ui.highlight(part.small(), ui.radius(), response);
            self.draw_tray_icon(ui, area, &item);
            let menu = item.has_menu();
            if response.right() && menu || response.left() && item.only_menu {
                self.open_tray_menu(&item, slot.bar, touch);
            } else if response.left() {
                self.close_popup();
                // The app may answer with its menu.
                self.wanted_menu = Some((item.key(), slot.bar, touch));
                self.system.activate(&item);
            }
        }
    }

    fn status_button(
        &mut self,
        ui: &mut Ui,
        slot: Slot,
        name: impl std::hash::Hash,
        popup: Popup,
    ) -> Option<Button> {
        let response = ui.touch(name, slot.touch);
        let square = slot.small();
        if self.is_open(&popup) {
            ui.fill(square, ui.radius(), ui.theme.control);
        }
        ui.highlight(square, ui.radius(), response);
        if response.left() {
            self.toggle(popup, slot.bar, slot.touch);
        } else if response.right() {
            self.toggle(Popup::Bar, slot.bar, slot.touch);
        }
        response.clicked
    }
}

/// Splits a time or a date after its dots and colons: "25.12.2026" becomes
/// "25.12." and "2026".
fn short_lines(text: &str, fits: &mut impl FnMut(&str) -> bool) -> Vec<String> {
    // The dot of "25.12." belongs to it, but nothing follows on a colon.
    let trim = |line: &str| line.trim_end_matches([' ', ':', '/', '-', ',']).to_string();
    let mut lines = vec![String::new()];
    for part in text.split_inclusive(|char: char| !char.is_alphanumeric()) {
        let last = lines.last_mut().unwrap();
        let longer = format!("{last}{part}");
        if last.is_empty() || fits(&trim(&longer)) {
            *last = longer;
        } else {
            lines.push(part.into());
        }
    }
    let mut lines: Vec<String> = lines.iter().map(|line| trim(line)).collect();
    lines.retain(|line| !line.is_empty());
    lines
}

/// A wrong format, typed in by hand, must not crash the taskbar.
pub fn format_date(now: &chrono::DateTime<Local>, format: &str) -> String {
    use chrono::format::{Item as Part, StrftimeItems};
    let parts: Vec<_> = StrftimeItems::new(format).collect();
    match parts.contains(&Part::Error) {
        true => format.into(),
        false => now.format_with_items(parts.into_iter()).to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clocks_on_the_side() {
        let lines = |text| short_lines(text, &mut |line: &str| line.len() <= 7);
        assert_eq!(lines("12:07"), ["12:07"]);
        assert_eq!(lines("12:07:33"), ["12:07", "33"]);
        assert_eq!(lines("25.12.2026"), ["25.12.", "2026"]);
        assert_eq!(lines("2026-12-25"), ["2026-12", "25"]);
        assert_eq!(lines("Fri 25 Dec"), ["Fri 25", "Dec"]);
        assert_eq!(lines("Donnerstag"), ["Donnerstag"]);
        assert!(lines("").is_empty());
    }
}
