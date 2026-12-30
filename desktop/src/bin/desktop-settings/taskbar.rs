// SPDX-License-Identifier: GPL-3.0-only

//! The page "Taskbar". On top is a small copy of the bar: its items can be
//! dragged to another place, off the bar, or onto it from the list below.

use chrono::Local;
use desktop::{
    canvas::Rect,
    config::{Edge, Item, Length, LogoColor, Spot, Taskbar, Visibility, Zone},
    icons::{self, distribution},
    lang::t,
    modules::Module,
    panels::battery_icon,
    system::{
        locale::short_layout,
        power::{Battery, is_laptop},
    },
    theme::with_opacity,
    ui::{Align, Kind, Response, SMALL, TEXT, Ui},
};

use crate::{Settings, look::full_path, rows::Rows};

const GAP: f32 = 4.0;
const HEIGHT: f32 = 52.0;

pub fn item_name(item: Item) -> &'static str {
    match item {
        Item::Start => t("Start button", "Tlačítko Start"),
        Item::Windows => t("Apps", "Aplikace"),
        Item::Apps => t("Background apps", "Aplikace na pozadí"),
        Item::Keyboard => t("Keyboard language", "Jazyk klávesnice"),
        Item::Bluetooth => "Bluetooth",
        Item::Network => "Wi-Fi",
        Item::Microphone => t("Microphone", "Mikrofon"),
        Item::Volume => t("Volume", "Hlasitost"),
        Item::Battery => t("Battery", "Baterie"),
        Item::Clock => t("Clock", "Hodiny"),
        Item::Notifications => t("Notifications", "Oznámení"),
        Item::Overview => t("Window overview", "Přehled oken"),
        Item::Desktop => t("Show desktop", "Zobrazit plochu"),
        Item::Space => t("Space", "Mezera"),
        Item::Line => t("Line", "Čára"),
    }
}

fn item_icon(item: Item) -> &'static str {
    match item {
        Item::Start => "start",
        Item::Windows => "window",
        Item::Apps => "tray",
        Item::Keyboard => "keyboard",
        Item::Bluetooth => "bluetooth",
        Item::Network => "wifi-2",
        Item::Microphone => "microphone",
        Item::Volume => "volume",
        Item::Battery => "battery",
        Item::Clock => "clock",
        Item::Notifications => "bell",
        Item::Overview => "overview",
        Item::Desktop => "desktop",
        Item::Space => "space",
        Item::Line => "line",
    }
}

fn zone_name(zone: Zone, side: bool) -> &'static str {
    match zone {
        Zone::Left if side => t("Top", "Nahoře"),
        Zone::Right if side => t("Bottom", "Dole"),
        Zone::Left => t("Left", "Vlevo"),
        Zone::Middle => t("Middle", "Uprostřed"),
        Zone::Right => t("Right", "Vpravo"),
    }
}

/// Where a zone is in the small copy of the bar, and the items in it.
struct ZoneArea {
    zone: Zone,
    area: Rect,
    items: Vec<Rect>,
}

/// An item that hangs on the mouse.
struct Carried {
    item: Item,
    /// Where it comes from, `None` for the list of items to add.
    from: Option<Spot>,
    area: Rect,
    dropped: bool,
}

/// Where an item belongs that is dropped at `mouse`.
fn target(bar: Rect, zones: &[ZoneArea], (x, y): (f32, f32)) -> Option<Spot> {
    // Nobody hits the bar exactly.
    if y < bar.y - 24.0 || y > bar.bottom() + 24.0 {
        return None;
    }
    let zone = zones.iter().rev().find(|zone| x >= zone.area.x);
    let zone = zone.or(zones.first())?;
    let index = zone.items.iter().filter(|item| item.middle().0 < x);
    Some((zone.zone, index.count()))
}

/// Where an item goes that was clicked, not dragged.
fn usual_spot(taskbar: &Taskbar, item: Item) -> Spot {
    match item {
        Item::Start => (Zone::Middle, 0),
        Item::Overview => match taskbar.find(Item::Start) {
            Some((zone, index)) => (zone, index + 1),
            None => (Zone::Middle, 0),
        },
        Item::Windows => (Zone::Middle, taskbar.middle.len()),
        Item::Notifications | Item::Desktop => (Zone::Right, taskbar.right.len()),
        // The clock usually comes last.
        _ => {
            let clock = taskbar.right.iter().position(|item| *item == Item::Clock);
            (Zone::Right, clock.unwrap_or(taskbar.right.len()))
        }
    }
}

impl Settings {
    pub fn taskbar_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if self.is_replaced(ui, rows, Module::Taskbar) {
            return;
        }
        let (bar, zones, carried) = self.editor(ui, rows);
        self.item_options(ui, rows);

        rows.title(ui, t("Bar", "Lišta"));
        let taskbar = &mut self.config.taskbar;
        let edges = [Edge::Bottom, Edge::Top, Edge::Left, Edge::Right];
        let labels = [
            t("Bottom", "Dole"),
            t("Top", "Nahoře"),
            t("Left", "Vlevo"),
            t("Right", "Vpravo"),
        ];
        let current = edges.iter().position(|edge| *edge == taskbar.position);
        let mut chosen = current.unwrap_or(0);
        if rows.choices(ui, t("Position", "Umístění"), "", &labels, &mut chosen) {
            taskbar.position = edges[chosen];
        }
        let mut fit = (taskbar.length == Length::Fit) as usize;
        let labels = [
            t("Whole screen", "Celá obrazovka"),
            t("Fit", "Podle obsahu"),
        ];
        if rows.choices(ui, t("Length", "Délka"), "", &labels, &mut fit) {
            taskbar.length = if fit == 1 { Length::Fit } else { Length::Full };
        }
        let all = [Visibility::Always, Visibility::Above, Visibility::Hide];
        let labels = [
            t("Always", "Vždy"),
            t("Above windows", "Nad okny"),
            t("Hide", "Skrývat"),
        ];
        let help = match taskbar.visibility {
            Visibility::Always => t(
                "Large windows end where it starts",
                "Velká okna končí u lišty",
            ),
            Visibility::Above => t("Large windows go below it", "Velká okna sahají pod ni"),
            Visibility::Hide => t(
                "Shows up at the edge of the screen",
                "Objeví se u okraje obrazovky",
            ),
        };
        let mut chosen = all.iter().position(|one| *one == taskbar.visibility);
        let text = t("Visible", "Viditelnost");
        if rows.choices(ui, text, help, &labels, chosen.get_or_insert(0)) {
            taskbar.visibility = all[chosen.unwrap_or(0)];
        }
        let text = t("Floating", "Plovoucí");
        let help = t("With a gap to the edge", "S mezerou od okraje");
        rows.switch(ui, text, help, &mut taskbar.floating);
        let text = match taskbar.position.is_side() {
            true => t("Width", "Šířka"),
            false => t("Height", "Výška"),
        };
        rows.slider(ui, text, (32.0, 72.0), 2.0, &mut taskbar.height);
        let text = t("Icon size", "Velikost ikon");
        rows.slider(ui, text, (16.0, 48.0), 2.0, &mut taskbar.icon_size);
        let text = t("Background opacity", "Neprůhlednost pozadí");
        rows.slider(ui, text, (0.0, 1.0), 0.05, &mut taskbar.opacity);

        rows.title(ui, t("Pinned apps", "Připnuté aplikace"));
        self.pinned_apps(ui, rows, |config| &mut config.taskbar.pinned);

        rows.close(ui);
        let text = t("Start over", "Začít znovu");
        let help = t("Your pinned apps stay", "Připnuté aplikace zůstanou");
        let label = t("Reset the taskbar", "Obnovit panel");
        if rows.button(ui, text, help, label) {
            let pinned = std::mem::take(&mut self.config.taskbar.pinned);
            self.config.taskbar = Taskbar::default();
            self.config.taskbar.pinned = pinned;
            self.selected_item = None;
        }
        // Comes last, so that it is above everything else.
        if let Some(carried) = carried {
            rows.close(ui);
            self.carry(ui, bar, &zones, carried);
        }
    }

    fn editor(&mut self, ui: &mut Ui, rows: &mut Rows) -> (Rect, Vec<ZoneArea>, Option<Carried>) {
        let text = t(
            "Drag an item to move it, or off the bar to remove it. Click it for its settings.",
            "Přetažením prvek přesunete, mimo lištu ho odeberete. Kliknutím otevřete nastavení.",
        );
        rows.text(ui, text);
        let place = rows.open(ui);
        let labels = rows.y + 10.0;
        let bar = Rect::new(place.x, labels + 24.0, place.width, HEIGHT);
        let radius = ui.theme.corners;
        ui.fill(bar, radius, ui.theme.frame);
        ui.outline(bar, radius, ui.theme.border);

        let zones = self.zones(ui, bar);
        let side = self.config.taskbar.position.is_side();
        let mut carried = None;
        for ZoneArea { zone, area, items } in &zones {
            let label = Rect::new(area.x + 4.0, labels, area.w - 8.0, 20.0);
            let align = match zone {
                Zone::Left => Align::Left,
                Zone::Middle => Align::Center,
                Zone::Right => Align::Right,
            };
            ui.text(label, align, ui.dim(SMALL), zone_name(*zone, side));
            for (index, area) in items.iter().enumerate() {
                let spot = (*zone, index);
                let item = self.config.taskbar.zone(*zone)[index];
                let drag = ui.drag(("item", zone, index), *area);
                if let Some((x, y)) = drag.moved {
                    // An empty place stays where it was.
                    ui.outline(*area, ui.radius(), ui.theme.border);
                    carried = Some(Carried {
                        item,
                        from: Some(spot),
                        area: Rect::new(area.x + x, area.y + y, area.w, area.h),
                        dropped: drag.dropped,
                    });
                    continue;
                }
                let selected = self.selected_item == Some(spot);
                self.draw_item(ui, item, *area, selected, drag.response);
                if drag.response.left() {
                    self.selected_item = (!selected).then_some(spot);
                }
            }
        }
        rows.y = bar.bottom() + 16.0;

        // What else could be on the bar.
        let label = Rect::new(place.x, rows.y, place.width, 20.0);
        ui.text(label, Align::Left, ui.dim(SMALL), t("Add", "Přidat"));
        rows.y += 26.0;
        let (mut x, mut y) = (place.x, rows.y);
        for item in Item::ALL {
            // A desktop computer has no battery that could be shown.
            let useless = item == Item::Battery && !is_laptop();
            if useless || !item.many() && self.config.taskbar.find(item).is_some() {
                continue;
            }
            let name = item_name(item);
            let width = ui.text_width(name, ui.style(TEXT)) + 46.0;
            if x + width > place.x + place.width && x > place.x {
                x = place.x;
                y += 40.0;
            }
            let area = Rect::new(x, y, width, 34.0);
            x += width + 8.0;
            let drag = ui.drag(("add", item), area);
            if let Some((x, y)) = drag.moved {
                carried = Some(Carried {
                    item,
                    from: None,
                    area: Rect::new(area.x + x, area.y + y, area.w, area.h),
                    dropped: drag.dropped,
                });
            }
            palette_item(ui, item, area, drag.response);
            if drag.response.left() {
                let spot = usual_spot(&self.config.taskbar, item);
                self.selected_item = Some(self.config.taskbar.insert(item, spot));
                ui.memory.again = true;
            }
        }
        rows.y = y + 48.0;

        rows.close(ui);
        (bar, zones, carried)
    }

    /// Shows the item at the mouse, and where it would go.
    fn carry(&mut self, ui: &mut Ui, bar: Rect, zones: &[ZoneArea], carried: Carried) {
        let mouse = ui.memory.mouse.unwrap_or_default();
        let to = target(bar, zones, mouse);
        if carried.dropped {
            let taskbar = &mut self.config.taskbar;
            self.selected_item = match (carried.from, to) {
                (Some(from), Some(to)) => Some(taskbar.move_item(from, to)),
                (Some(from), None) => {
                    taskbar.remove(from);
                    None
                }
                (None, Some(to)) => Some(taskbar.insert(carried.item, to)),
                (None, None) => self.selected_item,
            };
            return;
        }
        if let Some((zone, index)) = to
            && let Some(zone) = zones.iter().find(|other| other.zone == zone)
        {
            ui.fill(zone.area, ui.radius(), with_opacity(ui.theme.accent, 0.10));
            let x = match (zone.items.get(index), zone.items.last()) {
                (Some(next), _) => next.x - GAP / 2.0,
                (None, Some(last)) => last.right() + GAP / 2.0,
                (None, None) => zone.area.middle().0,
            };
            let mark = Rect::new(x - 1.5, bar.y + 6.0, 3.0, bar.h - 12.0);
            ui.fill(mark, 1.5, ui.theme.accent);
        }
        let area = carried.area;
        ui.fill(area, ui.radius(), ui.theme.card);
        if carried.from.is_some() {
            self.draw_item(ui, carried.item, area, true, Response::default());
        } else {
            palette_item(ui, carried.item, area, Response::default());
        }
        if to.is_none() && carried.from.is_some() {
            let hint = Rect::new(area.middle().0 - 60.0, area.bottom() + 4.0, 120.0, 18.0);
            ui.text(hint, Align::Center, ui.bold(SMALL), t("Remove", "Odebrat"));
        }
    }

    /// Divides the small copy of the bar.
    fn zones(&self, ui: &mut Ui, bar: Rect) -> Vec<ZoneArea> {
        let taskbar = &self.config.taskbar;
        let widths = Zone::ALL.map(|zone| {
            let items = taskbar.zone(zone).iter();
            items
                .map(|item| self.item_width(ui, *item))
                .collect::<Vec<_>>()
        });
        let size = |widths: &Vec<f32>| {
            let items: f32 = widths.iter().map(|width| width + GAP).sum();
            (items + GAP).max(56.0)
        };
        let all: f32 = widths.iter().map(size).sum();
        // With very many items, all get smaller.
        let shrink = (bar.w / all).min(1.0);
        let extra = (bar.w - all).max(0.0) / 3.0;
        let mut x = bar.x;
        let mut zones = Vec::new();
        for (zone, widths) in Zone::ALL.into_iter().zip(&widths) {
            let area = Rect::new(x, bar.y, size(widths) * shrink + extra, bar.h);
            x += area.w;
            let used: f32 = widths
                .iter()
                .map(|width| (width + GAP) * shrink)
                .sum::<f32>();
            let mut start = match zone {
                Zone::Left => area.x + GAP,
                Zone::Middle => area.middle().0 - (used - GAP) / 2.0,
                Zone::Right => area.right() - used,
            };
            let mut items = Vec::new();
            for width in widths {
                items.push(Rect::new(start, bar.y + 8.0, width * shrink, bar.h - 16.0));
                start += (width + GAP) * shrink;
            }
            zones.push(ZoneArea { zone, area, items });
        }
        zones
    }

    fn shown_apps(&self) -> usize {
        self.config.taskbar.pinned.len().clamp(1, 5)
    }

    fn clock_text(&self) -> String {
        Local::now()
            .format(self.config.clock.time_format())
            .to_string()
    }

    fn item_width(&self, ui: &mut Ui, item: Item) -> f32 {
        match item {
            Item::Windows => self.shown_apps() as f32 * 28.0 + 8.0,
            Item::Clock => ui.text_width(&self.clock_text(), ui.style(SMALL)) + 18.0,
            Item::Space => 28.0,
            Item::Line => 16.0,
            _ => 34.0,
        }
    }

    /// One item on the small copy of the bar.
    fn draw_item(&self, ui: &mut Ui, item: Item, area: Rect, selected: bool, response: Response) {
        let radius = ui.radius();
        if selected {
            ui.fill(area, radius, with_opacity(ui.theme.accent, 0.2));
            ui.outline(area, radius, ui.theme.accent);
        }
        ui.highlight(area, radius, response);
        let (x, y) = area.middle();
        match item {
            Item::Start => ui.logo(&self.config.taskbar, (x, y), 18.0),
            Item::Windows => {
                let count = self.shown_apps();
                let apps: Vec<_> = (self.config.taskbar.pinned.iter().take(count))
                    .map(|id| self.apps.iter().find(|app| app.id == *id))
                    .collect();
                for (index, app) in apps.into_iter().enumerate() {
                    let step = (area.w - 8.0) / count as f32;
                    let place = (area.x + 4.0 + (index as f32 + 0.5) * step, y);
                    match app {
                        Some(app) => ui.app_icon(app, place, 20.0),
                        None => ui.icon("window", place, 16.0, ui.theme.text),
                    }
                }
            }
            Item::Clock => {
                let text = self.clock_text();
                ui.text(area, Align::Center, ui.style(SMALL), &text);
            }
            Item::Keyboard => {
                let layout = self.config.keyboard.layouts.first();
                let label = layout
                    .map(|layout| short_layout(layout))
                    .unwrap_or_default();
                ui.text(area, Align::Center, ui.style(SMALL), &label);
            }
            Item::Battery => {
                let sample = Battery {
                    level: 0.7,
                    charging: false,
                    waiting: false,
                    full: false,
                    seconds: 0,
                    watts: 0.0,
                };
                battery_icon(ui, (x, y), self.status.battery.as_ref().unwrap_or(&sample));
            }
            Item::Space | Item::Line => ui.icon(item_icon(item), (x, y), 16.0, ui.theme.text_dim),
            _ => ui.icon(item_icon(item), (x, y), 16.0, ui.theme.text),
        }
    }

    /// The logo on the Start button. Also on the page of the Start menu.
    pub fn logo_rows(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let taskbar = &mut self.config.taskbar;
        let linux = distribution("NAME").unwrap_or_else(|| "Linux".into());
        let labels = [
            linux,
            t("Squares", "Čtverce").into(),
            t("Your own picture…", "Vlastní obrázek…").into(),
        ];
        let current = match taskbar.start_logo.as_str() {
            _ if self.own_logo => 2,
            "distribution" => 0,
            "squares" => 1,
            _ => 2,
        };
        let mut chosen = current;
        if rows.select(ui, t("Logo", "Logo"), &labels, &mut chosen) {
            self.own_logo = chosen == 2;
            match chosen {
                0 => taskbar.start_logo = "distribution".into(),
                1 => taskbar.start_logo = "squares".into(),
                _ => {}
            }
        }
        if current == 2 {
            let text = t("Picture", "Obrázek");
            let help = t(
                "The path of an svg or png. Enter saves it.",
                "Cesta k svg nebo png. Uloží se Enterem.",
            );
            if rows.field(ui, text, help, "/home/…/logo.svg", &mut self.texts.logo) {
                let path = full_path(&self.texts.logo);
                self.status.error = None;
                if icons::load(&path, 16).is_some() {
                    taskbar.start_logo = path.to_string_lossy().into();
                    self.own_logo = false;
                } else {
                    let text = t("This is no such picture:", "Tohle není takový obrázek:");
                    self.status.error = Some(format!("{text} {}", path.display()));
                }
                ui.memory.again = true;
            }
            rows.message(ui, &self.status);
        }
        let plain = match self.config.look.dark {
            true => t("White", "Bílá"),
            false => t("Black", "Černá"),
        };
        let labels = [plain, t("Accent", "Zvýraznění"), t("Original", "Původní")];
        let colors = [LogoColor::Plain, LogoColor::Accent, LogoColor::Original];
        let mut chosen = taskbar.start_logo_color as usize;
        let text = t("Color of the logo", "Barva loga");
        if rows.choices(ui, text, "", &labels, &mut chosen) {
            taskbar.start_logo_color = colors[chosen];
        }
    }

    /// The settings of the item that was clicked.
    fn item_options(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let Some((zone, index)) = self.selected_item else {
            return;
        };
        let Some(item) = self.config.taskbar.zone(zone).get(index).copied() else {
            // The taskbar was changed somewhere else.
            self.selected_item = None;
            return;
        };
        rows.title(ui, item_name(item));
        let taskbar = &mut self.config.taskbar;
        let mut chosen = zone as usize;
        let side = taskbar.position.is_side();
        let labels = Zone::ALL.map(|zone| zone_name(zone, side));
        if rows.choices(ui, t("Place", "Místo"), "", &labels, &mut chosen) {
            let to = Zone::ALL[chosen];
            // As near as possible to where it was.
            let near = if chosen > zone as usize {
                0
            } else {
                usize::MAX
            };
            self.selected_item = Some(taskbar.move_item((zone, index), (to, near)));
            ui.memory.again = true;
            return;
        }
        let count = taskbar.zone(zone).len();
        let buttons = [
            (t("Further left", "Víc vlevo"), Kind::Normal),
            (t("Further right", "Víc vpravo"), Kind::Normal),
            (t("Remove", "Odebrat"), Kind::Normal),
        ];
        match rows.buttons(ui, t("Move", "Posunout"), &buttons) {
            Some(0) if index > 0 => {
                taskbar.zone_mut(zone).swap(index, index - 1);
                self.selected_item = Some((zone, index - 1));
            }
            Some(1) if index + 1 < count => {
                taskbar.zone_mut(zone).swap(index, index + 1);
                self.selected_item = Some((zone, index + 1));
            }
            Some(2) => {
                taskbar.remove((zone, index));
                self.selected_item = None;
            }
            _ => {}
        }
        match item {
            Item::Start => self.logo_rows(ui, rows),
            Item::Battery => {
                let text = t("Percentage", "Procenta");
                rows.switch(ui, text, "", &mut self.config.taskbar.battery_percent);
            }
            Item::Clock => {
                let clock = &mut self.config.clock;
                rows.switch(ui, t("Date", "Datum"), "", &mut clock.date);
                rows.switch(ui, t("Seconds", "Sekundy"), "", &mut clock.seconds);
                rows.switch(ui, t("24 hours", "24 hodin"), "", &mut clock.hours_24);
            }
            _ => {}
        }
    }
}

/// An item in the list below the bar.
fn palette_item(ui: &mut Ui, item: Item, area: Rect, response: Response) {
    ui.fill(area, ui.radius(), ui.theme.control);
    ui.highlight(area, ui.radius(), response);
    let icon = (area.x + 18.0, area.middle().1);
    ui.icon(item_icon(item), icon, 16.0, ui.theme.text);
    let label = Rect::new(area.x + 34.0, area.y, area.w - 40.0, area.h);
    ui.text(label, Align::Left, ui.style(TEXT), item_name(item));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dropping() {
        let zone = |zone, x: f32, items: &[f32]| ZoneArea {
            zone,
            area: Rect::new(x, 100.0, 100.0, 50.0),
            items: (items.iter())
                .map(|x| Rect::new(*x, 108.0, 20.0, 34.0))
                .collect(),
        };
        let zones = [
            zone(Zone::Left, 0.0, &[]),
            zone(Zone::Middle, 100.0, &[120.0, 144.0]),
            zone(Zone::Right, 200.0, &[276.0]),
        ];
        let bar = Rect::new(0.0, 100.0, 300.0, 50.0);
        let target = |x, y| target(bar, &zones, (x, y));
        assert_eq!(target(50.0, 125.0), Some((Zone::Left, 0)));
        assert_eq!(target(-20.0, 125.0), Some((Zone::Left, 0)));
        assert_eq!(target(110.0, 125.0), Some((Zone::Middle, 0)));
        assert_eq!(target(140.0, 160.0), Some((Zone::Middle, 1)));
        assert_eq!(target(190.0, 125.0), Some((Zone::Middle, 2)));
        assert_eq!(target(295.0, 125.0), Some((Zone::Right, 1)));
        assert_eq!(target(150.0, 260.0), None);
    }

    #[test]
    fn new_items_go_before_the_clock() {
        let mut taskbar = Taskbar::default();
        let clock = taskbar.find(Item::Clock).unwrap();
        assert_eq!(usual_spot(&taskbar, Item::Line), clock);
        taskbar.right.clear();
        assert_eq!(usual_spot(&taskbar, Item::Line), (Zone::Right, 0));
    }
}
