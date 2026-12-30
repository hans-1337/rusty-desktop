// SPDX-License-Identifier: GPL-3.0-only

//! Puts settings below each other: a text on the left, a control on the right.
//!
//! Rows that follow each other share one card. `title`, `text` and `close` end
//! a card, the next row starts a new one.

use std::collections::HashMap;

use desktop::{
    apps::App,
    canvas::Rect,
    lang::t,
    panels::{self, Place},
    system::Status,
    ui::{Align, Key, Kind, Response, SMALL, TEXT, Ui},
};

use crate::pages::Page;

pub struct Rows {
    pub x: f32,
    pub width: f32,
    pub y: f32,
    page: Page,
    /// Where the current card starts.
    card: Option<f32>,
    /// How many cards there were.
    count: usize,
    /// Makes a difference between controls that are called the same.
    pub group: &'static str,
    pub group_number: usize,
    /// What the buttons belong to, if several things have the same ones. Without
    /// this, a click on one of them would count for the last.
    pub thing: String,
    /// How often each button was there. Even two things with the same name must
    /// never share one.
    seen: HashMap<u64, usize>,
}

pub const ROW: f32 = 52.0;
/// Between the edge of a card and what is on it.
pub const PAD: f32 = 18.0;

impl Rows {
    pub fn new(page: Page, x: f32, width: f32, y: f32) -> Self {
        Rows {
            x,
            width,
            y,
            page,
            card: None,
            count: 0,
            group: "",
            group_number: 0,
            thing: String::new(),
            seen: HashMap::new(),
        }
    }

    /// The name of a button that belongs to only one thing.
    fn own_name(&mut self, kind: &str, text: &str) -> (u64, usize) {
        let name = desktop::ui::id((kind, text, self.group, &self.thing));
        let count = self.seen.entry(name).or_insert(0);
        *count += 1;
        (name, *count)
    }

    /// Goes on with the card, or starts one. Returns where its content is.
    pub fn open(&mut self, ui: &mut Ui) -> Place {
        let place = Place {
            x: self.x + PAD,
            width: self.width - 2.0 * PAD,
        };
        if self.card.is_none() {
            // The card is as high as it was the last time. If that's wrong, it
            // is drawn again before anybody sees it.
            let height = ui.memory_number(("card", self.page, self.count));
            let card = Rect::new(self.x, self.y, self.width, height);
            let radius = ui.theme.corners * 1.25;
            ui.fill(card, radius, ui.theme.card);
            self.card = Some(self.y);
        }
        place
    }

    /// A thin line, if there is something above it on the same card.
    fn divide(&mut self, ui: &mut Ui) -> Place {
        let first = self.card.is_none_or(|start| start == self.y);
        let place = self.open(ui);
        if !first {
            let line = Rect::new(place.x, self.y, place.width, 1.0);
            ui.fill(line, 0.0, ui.theme.border);
        }
        place
    }

    pub fn close(&mut self, ui: &mut Ui) {
        if let Some(start) = self.card.take() {
            ui.remember_number(("card", self.page, self.count), self.y - start);
            self.count += 1;
            self.y += 14.0;
        }
    }

    pub fn title(&mut self, ui: &mut Ui, text: &str) {
        self.close(ui);
        self.y += 8.0;
        let area = Rect::new(self.x + 2.0, self.y, self.width, 22.0);
        let style = ui.bold(TEXT);
        ui.text(area, Align::Left, style, text);
        self.y += 30.0;
    }

    pub fn text(&mut self, ui: &mut Ui, text: &str) {
        self.close(ui);
        let style = ui.dim(TEXT);
        self.y += ui.paragraph(self.x + 2.0, self.y, self.width, style, text) + 8.0;
    }

    /// Something the user has to correct.
    pub fn problem(&mut self, ui: &mut Ui, text: &str) {
        self.close(ui);
        let mut style = ui.dim(TEXT);
        style.color = panels::BAD;
        self.y += ui.paragraph(self.x + 2.0, self.y, self.width, style, text) + 14.0;
    }

    /// Returns the area for the control.
    pub fn row(&mut self, ui: &mut Ui, text: &str, help: &str, width: f32) -> Rect {
        self.row_from(ui, 0.0, text, help, width)
    }

    /// The same for an app, with its icon in front.
    pub fn app_row(&mut self, ui: &mut Ui, app: &App, help: &str, width: f32) -> Rect {
        let middle = self.y + ROW / 2.0;
        let area = self.row_from(ui, 38.0, &app.name, help, width);
        ui.app_icon(app, (self.x + PAD + 12.0, middle), 24.0);
        area
    }

    fn row_from(&mut self, ui: &mut Ui, indent: f32, text: &str, help: &str, width: f32) -> Rect {
        let place = self.divide(ui);
        let width = width.min(place.width * 0.75);
        let label = Rect::new(
            place.x + indent,
            self.y,
            place.width - indent - width - 12.0,
            ROW,
        );
        if help.is_empty() {
            ui.text(label, Align::Left, ui.style(TEXT), text);
        } else {
            let half = |y: f32| Rect::new(label.x, self.y + y, label.w, 20.0);
            ui.text(half(7.0), Align::Left, ui.style(TEXT), text);
            ui.text(half(26.0), Align::Left, ui.dim(SMALL), help);
        }
        let right = place.x + place.width;
        let area = Rect::new(right - width, self.y + 10.0, width, ROW - 20.0);
        self.y += ROW;
        area
    }

    /// A row that is one large button.
    pub fn line(&mut self, ui: &mut Ui, name: &str, icon: &'static str, help: &str) -> Response {
        let place = self.divide(ui);
        let area = Rect::new(self.x, self.y, self.width, ROW);
        let response = ui.touch(("row", name), area);
        ui.highlight(area.inset(5.0), ui.radius(), response);
        let (_, middle) = area.middle();
        ui.icon(icon, (place.x + 8.0, middle), 16.0, ui.theme.text);
        let label = Rect::new(place.x + 30.0, self.y, place.width - 30.0, ROW);
        ui.text(label, Align::Left, ui.style(TEXT), name);
        ui.text(label, Align::Right, ui.dim(TEXT), help);
        self.y += ROW;
        response
    }

    pub fn switch(&mut self, ui: &mut Ui, text: &str, help: &str, on: &mut bool) -> bool {
        let area = self.row(ui, text, help, 40.0);
        ui.switch(
            ("switch", text, self.group),
            area.right(),
            area.middle().1,
            on,
        )
    }

    pub fn choices(
        &mut self,
        ui: &mut Ui,
        text: &str,
        help: &str,
        labels: &[&str],
        chosen: &mut usize,
    ) -> bool {
        let longest = (labels.iter())
            .map(|label| ui.text_width(label, ui.style(TEXT)))
            .fold(0.0, f32::max);
        let width = (longest + 28.0) * labels.len() as f32;
        let area = self.row(ui, text, help, width);
        ui.choices(("choices", text, self.group), area, labels, chosen)
    }

    /// Many choices, in a list that opens with a click.
    pub fn select(
        &mut self,
        ui: &mut Ui,
        text: &str,
        labels: &[String],
        chosen: &mut usize,
    ) -> bool {
        self.select_with(ui, text, "", labels, chosen)
    }

    pub fn select_with(
        &mut self,
        ui: &mut Ui,
        text: &str,
        help: &str,
        labels: &[String],
        chosen: &mut usize,
    ) -> bool {
        let area = self.row(ui, text, help, 230.0);
        let name = ("select", text, self.group);
        let open = ui.flag(name);
        let response = ui.touch(name, area);
        ui.fill(area, ui.radius(), ui.theme.control);
        ui.highlight(area, ui.radius(), response);
        let label = Rect::new(area.x + 12.0, area.y, area.w - 40.0, area.h);
        let current = labels.get(*chosen).map_or("", String::as_str);
        ui.text(label, Align::Left, ui.style(TEXT), current);
        let arrow = (area.right() - 16.0, area.middle().1);
        let icon = if open { "up" } else { "down" };
        ui.icon(icon, arrow, 12.0, ui.theme.text_dim);
        if response.left() {
            ui.set_flag(name, !open);
        }
        if !open {
            return false;
        }
        let mut changed = false;
        for (index, label) in labels.iter().enumerate() {
            let line = Rect::new(area.x, self.y, area.w, 30.0);
            if (ui.line((name, index), line, None, label, index == *chosen)).left() {
                changed = *chosen != index;
                *chosen = index;
                ui.set_flag(name, false);
            }
            self.y += 31.0;
        }
        self.y += 8.0;
        changed
    }

    pub fn slider(
        &mut self,
        ui: &mut Ui,
        text: &str,
        (from, to): (f32, f32),
        step: f32,
        value: &mut f32,
    ) {
        let shown = match step < 1.0 {
            true => format!("{} %", (*value * 100.0).round()),
            false => format!("{}", value.round()),
        };
        self.slider_with(ui, text, (from, to), step, value, &shown);
    }

    /// `shown` is what stands next to the slider.
    pub fn slider_with(
        &mut self,
        ui: &mut Ui,
        text: &str,
        (from, to): (f32, f32),
        step: f32,
        value: &mut f32,
        shown: &str,
    ) {
        let area = self.row(ui, text, "", 280.0);
        let mut position = (*value - from) / (to - from);
        let bar = Rect::new(area.x, area.y, area.w - 60.0, area.h);
        if ui.slider(("slider", text, self.group), bar, &mut position) {
            let new = from + position * (to - from);
            *value = (new / step).round() * step;
        }
        ui.text(area, Align::Right, ui.style(TEXT), shown);
    }

    /// A text field that is used when Enter is pressed.
    pub fn field(
        &mut self,
        ui: &mut Ui,
        text: &str,
        help: &str,
        hint: &str,
        value: &mut String,
    ) -> bool {
        self.input(ui, text, help, hint, value, false);
        let focused = ui.memory.focus == Some(desktop::ui::id(("field", text, self.group)));
        focused && ui.input.key == Some(Key::Enter) && !value.trim().is_empty()
    }

    /// A text field. Tells whether the text changed.
    pub fn input(
        &mut self,
        ui: &mut Ui,
        text: &str,
        help: &str,
        hint: &str,
        value: &mut String,
        secret: bool,
    ) -> bool {
        let area = self.row(ui, text, help, 240.0);
        ui.field(
            ("field", text, self.group),
            area,
            value,
            hint,
            secret,
            false,
        )
    }

    /// A keyboard shortcut. After a click, the next keys are the new one.
    pub fn keys(
        &mut self,
        ui: &mut Ui,
        index: usize,
        text: &str,
        help: &str,
        current: &str,
    ) -> Option<String> {
        let area = self.row(ui, text, help, 210.0);
        let name = ("keys", self.page, index);
        let waiting = ui.flag(name);
        let kind = if waiting { Kind::Accent } else { Kind::Normal };
        let label = match current {
            _ if waiting => {
                // Also the ones that the window manager would use.
                ui.memory.wants_all_keys = true;
                t("Press the keys…", "Stiskněte klávesy…")
            }
            "" => t("None", "Žádná"),
            keys => keys,
        };
        if ui.button(name, area, label, kind) {
            ui.set_flag(name, !waiting);
            return None;
        }
        let keys = ui.input.shortcut.take().filter(|_| waiting)?;
        ui.input.key = None;
        ui.set_flag(name, false);
        match keys.as_str() {
            "Escape" => None,
            "BackSpace" | "Delete" => Some(String::new()),
            _ => Some(keys),
        }
    }

    /// How much of something is used, like a disk. Returns true after a click.
    pub fn used(
        &mut self,
        ui: &mut Ui,
        icon: &'static str,
        (text, help): (&str, &str),
        share: f32,
        shown: &str,
    ) -> bool {
        let whole = Rect::new(self.x, self.y, self.width, ROW);
        let response = ui.touch(self.own_name("used", text), whole);
        let place = self.divide(ui);
        ui.icon(icon, (place.x + 8.0, whole.middle().1), 16.0, ui.theme.text);
        let area = self.row_from(ui, 30.0, text, help, 270.0);
        // Nearly full is worth a look.
        let color = match share > 0.9 && icon != "folder" {
            true => panels::BAD,
            false => ui.theme.accent,
        };
        let bar = Rect::new(area.x, area.middle().1 - 3.0, 120.0, 6.0);
        ui.meter(bar, share, color);
        ui.text(area, Align::Right, ui.dim(TEXT), shown);
        response.left()
    }

    /// A field that filters what is below it.
    pub fn filter(&mut self, ui: &mut Ui, text: &mut String, hint: &str) {
        self.close(ui);
        let area = Rect::new(self.x, self.y, self.width, 36.0);
        ui.field(("filter", hint), area, text, hint, false, false);
        self.y += 50.0;
    }

    /// Something that can only be read.
    pub fn value(&mut self, ui: &mut Ui, text: &str, value: &str) {
        let area = self.row(ui, text, "", 260.0);
        ui.text(area, Align::Right, ui.dim(TEXT), value);
    }

    pub fn button(&mut self, ui: &mut Ui, text: &str, help: &str, label: &str) -> bool {
        let width = ui.text_width(label, ui.style(TEXT)) + 32.0;
        let area = self.row(ui, text, help, width);
        ui.button(self.own_name("button", text), area, label, Kind::Normal)
    }

    /// Buttons next to each other, on the right. Returns the one that was used.
    pub fn buttons(&mut self, ui: &mut Ui, text: &str, buttons: &[(&str, Kind)]) -> Option<usize> {
        let widths: Vec<f32> = (buttons.iter())
            .map(|(label, _)| ui.text_width(label, ui.style(TEXT)) + 32.0)
            .collect();
        let all = widths.iter().sum::<f32>() + 8.0 * (widths.len() - 1) as f32;
        let area = self.row(ui, text, "", all);
        let mut x = area.x;
        let mut used = None;
        let name = self.own_name("buttons", text);
        for (index, ((label, kind), width)) in buttons.iter().zip(widths).enumerate() {
            let button = Rect::new(x, area.y, width, area.h);
            if ui.button((name, index), button, label, *kind) {
                used = Some(index);
            }
            x += width + 8.0;
        }
        used
    }

    /// Something that is running, or went wrong.
    pub fn message(&mut self, ui: &mut Ui, status: &Status) {
        if status.busy.is_none() && status.error.is_none() {
            return;
        }
        self.close(ui);
        let place = Place {
            x: self.x + 2.0,
            width: self.width,
        };
        self.y = panels::message(ui, place, self.y, status);
    }

    /// Controls that the taskbar has as well, on their own card.
    pub fn panel(&mut self, ui: &mut Ui, draw: impl FnOnce(&mut Ui, Place, f32) -> f32) {
        self.close(ui);
        let place = self.open(ui);
        self.y = draw(ui, place, self.y + 14.0) + 8.0;
        self.close(ui);
    }

    /// A field to search in a long list. Returns the line that was clicked.
    pub fn search(
        &mut self,
        ui: &mut Ui,
        text: &mut String,
        hint: &str,
        lines: &[(String, String)],
    ) -> Option<String> {
        let place = self.divide(ui);
        let area = Rect::new(place.x, self.y + 10.0, place.width, 34.0);
        ui.field(("search", hint), area, text, hint, false, false);
        self.y += 54.0;
        let wanted = plain(text);
        if wanted.is_empty() {
            return None;
        }
        let found = lines
            .iter()
            .filter(|(code, name)| plain(name).contains(&wanted) || plain(code).contains(&wanted));
        let mut clicked = None;
        let mut count = 0;
        for (code, name) in found.take(8) {
            let row = Rect::new(place.x, self.y, place.width, 32.0);
            let line = ui.line(("found", hint, code), row, Some("plus"), name, false);
            if line.left() {
                clicked = Some(code.clone());
            }
            let part = Rect::new(row.x, row.y, row.w - 12.0, row.h);
            if name != code {
                ui.text(part, Align::Right, ui.dim(SMALL), code);
            }
            self.y += 34.0;
            count += 1;
        }
        if count == 0 {
            let row = Rect::new(place.x, self.y, place.width, 24.0);
            let text = t("Nothing found", "Nic nenalezeno");
            ui.text(row, Align::Left, ui.dim(TEXT), text);
            self.y += 28.0;
        }
        self.y += 8.0;
        if clicked.is_some() {
            text.clear();
            ui.memory.again = true;
        }
        clicked
    }
}

/// For searching: "New York" finds "America/New_York".
pub fn plain(text: &str) -> String {
    text.trim().to_lowercase().replace('_', " ")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// "Erase" was once meant for the last of two USB sticks, whichever one was
    /// clicked, because the buttons of both had the same name.
    #[test]
    fn the_same_button_twice_is_two_buttons() {
        let mut rows = Rows::new(Page::Disks, 0.0, 100.0, 0.0);
        rows.thing = "/dev/sda".into();
        let first = rows.own_name("buttons", "Before you unplug it");
        rows.thing = "/dev/sdb".into();
        let second = rows.own_name("buttons", "Before you unplug it");
        let third = rows.own_name("buttons", "Before you unplug it");
        assert!(first != second && second != third);
        // The next time, each has its name again.
        let mut rows = Rows::new(Page::Disks, 0.0, 100.0, 0.0);
        rows.thing = "/dev/sda".into();
        assert_eq!(first, rows.own_name("buttons", "Before you unplug it"));
    }
}
