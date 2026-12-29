// SPDX-License-Identifier: GPL-3.0-only

//! The page "Start menu": ready-made styles, your own ones, and a small copy of
//! the menu where its parts can be dragged to another place.

use desktop::{
    canvas::Rect,
    config::{Layout, Part, Start, StartLook, StartPlace, StartStyle, StartZone},
    lang::t,
    modules::Module,
    theme::with_opacity,
    ui::{Align, Kind, Response, SMALL, TEXT, Ui},
};

use crate::{Settings, rows::Rows};

/// Where a part is in the menu: the zone, and the position in it.
type Spot = (StartZone, usize);

const GAP: f32 = 4.0;

/// A zone in the small copy of the menu, and the parts in it.
struct ZoneArea {
    zone: StartZone,
    area: Rect,
    /// The parts are below each other.
    down: bool,
    parts: Vec<Rect>,
}

/// A part that hangs on the mouse.
struct Carried {
    part: Part,
    /// Where it comes from, `None` for the list of parts to add.
    from: Option<Spot>,
    area: Rect,
    dropped: bool,
}

/// Where a part belongs that is dropped at `mouse`.
fn target(zones: &[ZoneArea], part: Part, (x, y): (f32, f32)) -> Option<Spot> {
    let zone = (zones.iter())
        .filter(|zone| StartLook::fits(part, zone.zone))
        .find(|zone| zone.area.inset(-6.0).contains((x, y)))?;
    let before = |area: &&Rect| match zone.down {
        true => area.middle().1 < y,
        false => area.middle().0 < x,
    };
    Some((zone.zone, zone.parts.iter().filter(before).count()))
}

/// Where a part goes that was clicked, not dragged.
fn usual_spot(look: &StartLook, part: Part) -> Spot {
    let zone = match part {
        Part::Search => StartZone::Top,
        part if part.is_block() => StartZone::Middle,
        _ if look.bottom.is_empty() && !look.side.is_empty() => StartZone::Side,
        _ => StartZone::Bottom,
    };
    (zone, look.zone(zone).len())
}

/// "Mine", or "Mine 2" if there is one already.
fn free_name(start: &Start, wanted: &str) -> String {
    let wanted = match wanted.trim() {
        "" => t("My style", "Můj styl"),
        name => name,
    };
    let taken = |name: &str| {
        let ready = StartLook::ready_made();
        let ready = ready
            .iter()
            .any(|(id, label, _)| *id == name || *label == name);
        ready || start.styles.iter().any(|style| style.name == name)
    };
    let others = (2..).map(|number| format!("{wanted} {number}"));
    (std::iter::once(wanted.to_string()).chain(others))
        .find(|name| !taken(name))
        .unwrap_or_default()
}

impl Settings {
    pub fn start_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if self.is_replaced(ui, rows, Module::Start) {
            return;
        }
        rows.title(ui, t("Style", "Styl"));
        self.style_cards(ui, rows);
        self.style_buttons(ui, rows);

        rows.title(ui, t("Arrange", "Uspořádat"));
        let (zones, carried) = self.start_editor(ui, rows);
        self.start_options(ui, rows);

        rows.title(ui, t("Start button", "Tlačítko Start"));
        self.logo_rows(ui, rows);

        rows.title(ui, t("Pinned apps", "Připnuté aplikace"));
        self.pinned_apps(ui, rows, |config| &mut config.start.pinned);

        // Comes last, so that it is above everything else.
        if let Some(carried) = carried {
            rows.close(ui);
            self.carry_part(ui, &zones, carried);
        }
    }

    /// All styles, as small pictures.
    fn style_cards(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.close(ui);
        const COLUMNS: usize = 3;
        const HEIGHT: f32 = 158.0;
        let start = &mut self.config.start;
        let ready = StartLook::ready_made().into_iter();
        let styles: Vec<(String, String, StartLook)> = ready
            .map(|(id, label, look)| (id.into(), label.into(), look))
            .chain((start.styles.iter()).map(|style| {
                let name = style.name.clone();
                (name.clone(), name, style.look.clone())
            }))
            .collect();
        let width = (rows.width - (COLUMNS - 1) as f32 * 12.0) / COLUMNS as f32;
        for (index, (id, label, look)) in styles.iter().enumerate() {
            let x = rows.x + (index % COLUMNS) as f32 * (width + 12.0);
            let y = rows.y + (index / COLUMNS) as f32 * (HEIGHT + 12.0);
            let card = Rect::new(x, y, width, HEIGHT);
            let radius = ui.theme.corners;
            let response = ui.touch(("style", id), card);
            ui.fill(card, radius, ui.theme.card);
            ui.highlight(card, radius, response);
            let screen = Rect::new(x + 10.0, y + 10.0, width - 20.0, HEIGHT - 46.0);
            draw_small(ui, look, screen);
            let text = Rect::new(x + 12.0, card.bottom() - 32.0, width - 24.0, 28.0);
            let chosen = start.style == *id;
            let style = if chosen {
                ui.bold(TEXT)
            } else {
                ui.style(TEXT)
            };
            ui.text(text, Align::Left, style, label);
            if chosen {
                ui.ring(card, radius, 2.0, ui.theme.accent);
                if start.look != *look {
                    let text_changed = t("changed", "upraveno");
                    ui.text(text, Align::Right, ui.dim(SMALL), text_changed);
                }
            }
            if response.left() {
                start.style = id.clone();
                start.look = look.clone();
                self.selected_part = None;
            }
        }
        let lines = styles.len().div_ceil(COLUMNS) as f32;
        rows.y += lines * (HEIGHT + 12.0) + 2.0;
    }

    /// What can be done with the chosen style.
    fn style_buttons(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let start = &mut self.config.start;
        let own = start
            .styles
            .iter()
            .position(|style| style.name == start.style);
        let original = start.original();
        let changed = original.as_ref() != Some(&start.look);
        if changed {
            let text = t("You changed this style", "Tento styl jste upravili");
            let mut buttons = vec![(t("Undo", "Vrátit"), Kind::Normal)];
            if own.is_some() {
                buttons.push((t("Save changes", "Uložit změny"), Kind::Accent));
            }
            match (rows.buttons(ui, text, &buttons), own) {
                (Some(0), _) => start.look = original.unwrap_or_default(),
                (Some(_), Some(own)) => start.styles[own].look = start.look.clone(),
                _ => {}
            }
        }
        let area = rows.row(
            ui,
            t("Your own style", "Vlastní styl"),
            t(
                "Saves what you see on this page",
                "Uloží vše z této stránky",
            ),
            330.0,
        );
        let label = t("Create", "Vytvořit");
        let width = ui.text_width(label, ui.style(TEXT)) + 32.0;
        let field = Rect::new(area.x, area.y, area.w - width - 8.0, area.h);
        let hint = t("My style", "Můj styl");
        ui.field(
            "style name",
            field,
            &mut self.texts.style,
            hint,
            false,
            false,
        );
        let button = Rect::new(area.right() - width, area.y, width, area.h);
        if ui.button("create style", button, label, Kind::Accent) {
            let name = free_name(start, &self.texts.style);
            start.styles.push(StartStyle {
                name: name.clone(),
                look: start.look.clone(),
            });
            start.style = name;
            self.texts.style.clear();
            ui.memory.again = true;
        }
        if let Some(own) = own {
            let name = start.style.clone();
            let label = t("Delete", "Smazat");
            // The menu stays as it is, it just isn't saved under this name.
            if rows.button(ui, &name, "", label) {
                start.styles.remove(own);
                start.style = "horizon".into();
                ui.memory.again = true;
            }
        }
    }

    fn start_editor(&mut self, ui: &mut Ui, rows: &mut Rows) -> (Vec<ZoneArea>, Option<Carried>) {
        let text = t(
            "Drag a part to move it, or out of the menu to remove it.",
            "Přetažením část přesunete, mimo nabídku ji odeberete.",
        );
        rows.text(ui, text);
        let place = rows.open(ui);
        let top = rows.y + 16.0;
        let (zones, bottom) = self.start_zones(ui, Rect::new(place.x, top, place.width, 0.0));

        let mut carried = None;
        for ZoneArea {
            zone, area, parts, ..
        } in &zones
        {
            ui.fill(*area, ui.radius(), ui.theme.frame);
            ui.outline(*area, ui.radius(), ui.theme.border);
            if parts.is_empty() {
                let style = ui.dim(SMALL);
                ui.text(area.inset(4.0), Align::Center, style, zone_name(*zone));
            }
            for (index, area) in parts.iter().enumerate() {
                let part = self.config.start.look.zone(*zone)[index];
                let drag = ui.drag(("part", zone, index), *area);
                if let Some((x, y)) = drag.moved {
                    // An empty place stays where it was.
                    ui.outline(*area, ui.radius(), ui.theme.border);
                    carried = Some(Carried {
                        part,
                        from: Some((*zone, index)),
                        area: Rect::new(area.x + x, area.y + y, area.w, area.h),
                        dropped: drag.dropped,
                    });
                    continue;
                }
                let selected = self.selected_part == Some((*zone, index));
                draw_part(ui, part, *area, selected, drag.response);
                if drag.response.left() {
                    self.selected_part = (!selected).then_some((*zone, index));
                }
            }
        }
        rows.y = bottom + 14.0;

        // What else could be in the menu.
        let label = Rect::new(place.x, rows.y, place.width, 20.0);
        ui.text(label, Align::Left, ui.dim(SMALL), t("Add", "Přidat"));
        rows.y += 26.0;
        let (mut x, mut y) = (place.x, rows.y);
        for part in Part::BLOCKS.into_iter().chain(Part::BUTTONS) {
            if part.is_block() && self.config.start.look.has(StartZone::Middle, part) {
                continue;
            }
            let width = ui.text_width(part.label(), ui.style(TEXT)) + 46.0;
            if x + width > place.x + place.width && x > place.x {
                x = place.x;
                y += 40.0;
            }
            let area = Rect::new(x, y, width, 34.0);
            x += width + 8.0;
            let drag = ui.drag(("add part", part), area);
            if let Some((x, y)) = drag.moved {
                carried = Some(Carried {
                    part,
                    from: None,
                    area: Rect::new(area.x + x, area.y + y, area.w, area.h),
                    dropped: drag.dropped,
                });
            }
            draw_part(ui, part, area, false, drag.response);
            ui.outline(area, ui.radius(), ui.theme.border);
            if drag.response.left() {
                let look = &mut self.config.start.look;
                look.put(part, None, usual_spot(look, part));
                ui.memory.again = true;
            }
        }
        rows.y = y + 48.0;

        // For those who don't want to drag.
        if let Some((zone, index)) = self.selected_part {
            match self.config.start.look.zone(zone).get(index) {
                Some(part) => {
                    if rows.button(ui, part.label(), "", t("Remove", "Odebrat")) {
                        self.config.start.look.remove((zone, index));
                        self.selected_part = None;
                        ui.memory.again = true;
                    }
                }
                None => self.selected_part = None,
            }
        }
        rows.close(ui);
        (zones, carried)
    }

    /// Divides the small copy of the menu. Also returns where it ends.
    fn start_zones(&self, ui: &mut Ui, place: Rect) -> (Vec<ZoneArea>, f32) {
        const LINE: f32 = 32.0;
        let look = &self.config.start.look;
        let down = |area: Rect, count: usize, height: f32| -> Vec<Rect> {
            let place = |index| {
                let y = area.y + GAP + index as f32 * (height + GAP);
                Rect::new(area.x + GAP, y, area.w - 2.0 * GAP, height)
            };
            (0..count).map(place).collect()
        };
        let needed = |count: usize, height: f32| count as f32 * (height + GAP) + GAP;

        let places = look.middle.contains(&Part::Places);
        let side_width = 150.0;
        let mut inner = place;
        inner.x += side_width + 8.0;
        inner.w -= side_width + 8.0;
        if places {
            inner.w -= side_width + 8.0;
        }
        let row = LINE + 2.0 * GAP;
        let count = look.middle.len();
        let middle = match look.beside {
            true => 96.0,
            false => needed(count, LINE).max(96.0),
        };
        let mut height = 2.0 * (row + 8.0) + middle;
        height = height.max(needed(look.side.len(), LINE));
        if places {
            height = height.max(needed(look.places.len(), LINE));
        }

        let side = Rect::new(place.x, place.y, side_width, height);
        let top = Rect::new(inner.x, place.y, inner.w, row);
        let bottom = Rect::new(inner.x, place.y + height - row, inner.w, row);
        let start = top.bottom() + 8.0;
        let middle = Rect::new(inner.x, start, inner.w, bottom.y - 8.0 - start);
        let mut along = |area: Rect, parts: &[Part]| -> Vec<Rect> {
            let widths: Vec<f32> = (parts.iter())
                .map(|part| match part {
                    Part::Space => 34.0,
                    Part::Search => 120.0,
                    part => ui.text_width(part.label(), ui.style(TEXT)) + 42.0,
                })
                .collect();
            let all = widths.iter().map(|width| width + GAP).sum::<f32>() + GAP;
            let shrink = (area.w / all).min(1.0);
            let mut x = area.x + GAP;
            (widths.into_iter())
                .map(|width| {
                    let part = Rect::new(x, area.y + GAP, width * shrink, LINE);
                    x = part.right() + GAP * shrink;
                    part
                })
                .collect()
        };
        let zone = |zone, area, down, parts| ZoneArea {
            zone,
            area,
            down,
            parts,
        };
        let blocks = match look.beside {
            true => {
                let width = (middle.w - GAP) / count.max(1) as f32;
                let part = |index| {
                    let x = middle.x + GAP + index as f32 * width;
                    Rect::new(x, middle.y + GAP, width - GAP, middle.h - 2.0 * GAP)
                };
                (0..count).map(part).collect()
            }
            false => {
                let height = (middle.h - GAP) / count.max(1) as f32 - GAP;
                down(middle, count, height)
            }
        };
        let mut zones = vec![
            zone(
                StartZone::Side,
                side,
                true,
                down(side, look.side.len(), LINE),
            ),
            zone(StartZone::Top, top, false, along(top, &look.top)),
            zone(StartZone::Middle, middle, !look.beside, blocks),
            zone(
                StartZone::Bottom,
                bottom,
                false,
                along(bottom, &look.bottom),
            ),
        ];
        if places {
            let area = Rect::new(inner.right() + 8.0, place.y, side_width, height);
            let parts = down(area, look.places.len(), LINE);
            zones.push(zone(StartZone::Places, area, true, parts));
        }
        (zones, place.y + height)
    }

    /// Shows the part at the mouse, and where it would go.
    fn carry_part(&mut self, ui: &mut Ui, zones: &[ZoneArea], carried: Carried) {
        let mouse = ui.memory.mouse.unwrap_or_default();
        let to = target(zones, carried.part, mouse);
        let look = &mut self.config.start.look;
        if carried.dropped {
            self.selected_part = None;
            match (carried.from, to) {
                (from, Some(to)) => look.put(carried.part, from, to),
                // Only where it can't be meant for another place in the menu.
                (Some(from), None) if !zones.iter().any(|zone| zone.area.contains(mouse)) => {
                    look.remove(from);
                }
                _ => {}
            }
            return;
        }
        if let Some((zone, index)) = to
            && let Some(zone) = zones.iter().find(|other| other.zone == zone)
        {
            ui.fill(zone.area, ui.radius(), with_opacity(ui.theme.accent, 0.10));
            let (next, last) = (zone.parts.get(index), zone.parts.last());
            let mark = if zone.down {
                let y = match (next, last) {
                    (Some(next), _) => next.y - GAP / 2.0,
                    (None, Some(last)) => last.bottom() + GAP / 2.0,
                    _ => zone.area.y + GAP,
                };
                Rect::new(zone.area.x + 4.0, y - 1.5, zone.area.w - 8.0, 3.0)
            } else {
                let x = match (next, last) {
                    (Some(next), _) => next.x - GAP / 2.0,
                    (None, Some(last)) => last.right() + GAP / 2.0,
                    _ => zone.area.x + GAP,
                };
                Rect::new(x - 1.5, zone.area.y + 4.0, 3.0, zone.area.h - 8.0)
            };
            ui.fill(mark, 1.5, ui.theme.accent);
        }
        let area = carried.area;
        ui.fill(area, ui.radius(), ui.theme.card);
        draw_part(ui, carried.part, area, true, Response::default());
        if to.is_none() && carried.from.is_some() {
            let hint = Rect::new(area.middle().0 - 60.0, area.bottom() + 4.0, 120.0, 18.0);
            ui.text(hint, Align::Center, ui.bold(SMALL), t("Remove", "Odebrat"));
        }
    }

    fn start_options(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let corners = self.config.look.corners;
        let look = &mut self.config.start.look;
        let number = |ui: &mut Ui, rows: &mut Rows, text, range, value: &mut u32| {
            let mut position = *value as f32;
            rows.slider(ui, text, range, 1.0, &mut position);
            *value = position as u32;
        };
        let has = |look: &StartLook, part| look.middle.contains(&part);

        rows.title(ui, t("Menu", "Nabídka"));
        let places = [
            StartPlace::Button,
            StartPlace::Left,
            StartPlace::Middle,
            StartPlace::Right,
        ];
        let labels = [
            t("At the button", "U tlačítka"),
            t("Left", "Vlevo"),
            t("Middle", "Uprostřed"),
            t("Right", "Vpravo"),
        ];
        let mut chosen = places.iter().position(|place| *place == look.place);
        let text = t("Opens", "Otevře se");
        if rows.choices(ui, text, "", &labels, chosen.get_or_insert(0)) {
            look.place = places[chosen.unwrap_or(0)];
        }
        let labels = [t("Below", "Pod sebou"), t("Side by side", "Vedle sebe")];
        let mut beside = look.beside as usize;
        let text = t("The large parts", "Velké části");
        if rows.choices(ui, text, "", &labels, &mut beside) {
            look.beside = beside == 1;
        }
        if look.beside || has(look, Part::Apps) {
            let text = t("Height", "Výška");
            rows.slider(ui, text, (240.0, 800.0), 20.0, &mut look.height);
        }
        let text = t("Names on buttons", "Názvy na tlačítkách");
        rows.switch(ui, text, "", &mut look.button_names);
        let text = t("Background opacity", "Neprůhlednost pozadí");
        rows.slider(ui, text, (0.3, 1.0), 0.05, &mut look.opacity);
        let mut own = look.corners.is_some();
        let text = t("Its own round corners", "Vlastní zaoblení rohů");
        if rows.switch(ui, text, "", &mut own) {
            look.corners = own.then_some(corners);
        }
        if let Some(corners) = &mut look.corners {
            let text = t("Round corners", "Zaoblené rohy");
            rows.slider(ui, text, (0.0, 32.0), 1.0, corners);
        }

        if has(look, Part::Pinned) {
            rows.title(ui, Part::Pinned.label());
            let layouts = [Layout::Grid, Layout::List, Layout::Tiles];
            let labels = [
                t("Grid", "Mřížka"),
                t("List", "Seznam"),
                t("Tiles", "Dlaždice"),
            ];
            let help = match look.layout {
                Layout::Tiles => t(
                    "Right-click a tile in the menu for its size",
                    "Velikost dlaždice změníte pravým tlačítkem v nabídce",
                ),
                _ => "",
            };
            let mut chosen = layouts.iter().position(|one| *one == look.layout);
            let text = t("Layout", "Rozložení");
            if rows.choices(ui, text, help, &labels, chosen.get_or_insert(0)) {
                look.layout = layouts[chosen.unwrap_or(0)];
            }
            if look.layout != Layout::List {
                let text = t("Columns", "Sloupce");
                number(ui, rows, text, (2.0, 10.0), &mut look.columns);
                if !look.beside {
                    let text = t("Rows", "Řádky");
                    number(ui, rows, text, (1.0, 8.0), &mut look.rows);
                }
                rows.switch(ui, t("App names", "Názvy aplikací"), "", &mut look.labels);
            }
            if look.layout == Layout::Tiles {
                let text = t("Colored tiles", "Barevné dlaždice");
                rows.switch(ui, text, "", &mut look.colored_tiles);
            }
            let text = t("Icon size", "Velikost ikon");
            rows.slider(ui, text, (16.0, 64.0), 4.0, &mut look.icon_size);
            if !has(look, Part::Apps) {
                let text = t("Start with all apps", "Začít všemi aplikacemi");
                let help = t("Instead of the pinned ones", "Místo připnutých");
                rows.switch(ui, text, help, &mut look.all_apps);
            }
        }
        rows.title(ui, t("Lists", "Seznamy"));
        let text = t("Letters between apps", "Písmena mezi aplikacemi");
        rows.switch(ui, text, "", &mut look.letters);
        if has(look, Part::Recent) {
            let text = t("Recent apps and files", "Nedávné aplikace a soubory");
            number(ui, rows, text, (2.0, 12.0), &mut look.recent);
        }
    }
}

fn zone_name(zone: StartZone) -> &'static str {
    match zone {
        StartZone::Side => t("Side", "Strana"),
        StartZone::Top => t("Top", "Nahoře"),
        StartZone::Middle => t("Middle", "Uprostřed"),
        StartZone::Bottom => t("Bottom", "Dole"),
        StartZone::Places => Part::Places.label(),
    }
}

/// One part in the editor.
fn draw_part(ui: &mut Ui, part: Part, area: Rect, selected: bool, response: Response) {
    let radius = ui.radius();
    match selected {
        true => {
            ui.fill(area, radius, with_opacity(ui.theme.accent, 0.2));
            ui.outline(area, radius, ui.theme.accent);
        }
        false => ui.fill(area, radius, ui.theme.control),
    }
    ui.highlight(area, radius, response);
    let (x, y) = area.middle();
    if part == Part::Space && area.w < 60.0 {
        return ui.icon(part.icon(), (x, y), 16.0, ui.theme.text_dim);
    }
    ui.icon(part.icon(), (area.x + 18.0, y), 16.0, ui.theme.text);
    let text = Rect::new(area.x + 34.0, area.y, area.w - 38.0, area.h);
    ui.text(text, Align::Left, ui.style(TEXT), part.label());
}

/// A very small picture of the menu on a screen.
fn draw_small(ui: &mut Ui, look: &StartLook, screen: Rect) {
    let (text, accent) = (ui.theme.text, ui.theme.accent);
    let (faint, light) = (with_opacity(text, 0.16), with_opacity(text, 0.4));
    ui.fill(screen, 4.0, ui.theme.frame);
    let bar = Rect::new(screen.x, screen.bottom() - 8.0, screen.w, 8.0);
    ui.fill(bar, 0.0, faint);
    let unit = screen.w / 230.0;

    let weight = |part: &Part| match (part, look.layout) {
        (Part::Pinned, Layout::Grid) => 20.0 + look.columns as f32 * 14.0,
        (Part::Pinned, Layout::Tiles) => 16.0 + look.columns as f32 * 17.0,
        (Part::Places, _) => 38.0,
        _ => 54.0,
    };
    let widths = look.middle.iter().map(weight);
    let middle = match look.beside {
        true => widths.sum::<f32>(),
        false => widths.fold(0.0, f32::max),
    };
    let side = if look.side.is_empty() { 0.0 } else { 12.0 };
    let width = (middle.max(50.0) + side).min(210.0) * unit;
    let height = (bar.y - screen.y - 10.0).max(20.0);
    let x = match look.place {
        StartPlace::Middle => screen.middle().0 - width / 2.0,
        StartPlace::Right => screen.right() - width - 5.0,
        StartPlace::Left => screen.x + 5.0,
        // It follows the button, which most people have in one of these places.
        StartPlace::Button if look.beside => screen.x + 5.0,
        StartPlace::Button => screen.middle().0 - width / 2.0,
    };
    let panel = Rect::new(x, bar.y - 5.0 - height, width, height);
    let corners = look.corners.unwrap_or(ui.theme.corners) * 0.4;
    ui.fill(panel, corners, ui.theme.background);
    ui.outline(panel, corners, ui.theme.border);

    let dot = 4.0;
    let row = |ui: &mut Ui, parts: &[Part], area: Rect| {
        let has_search = parts.contains(&Part::Search);
        let buttons = parts.iter().filter(|part| **part != Part::Space);
        let used = buttons.count() as f32 * (dot + 3.0);
        let mut x = area.x;
        for part in parts {
            match part {
                Part::Search => {
                    let width = (area.w - used + dot).max(10.0);
                    ui.fill(Rect::new(x, area.y, width, dot + 1.0), 2.0, faint);
                    x += width + 3.0;
                }
                Part::Space if !has_search => x += (area.w - used).max(0.0),
                Part::Space => {}
                _ => {
                    ui.fill(Rect::new(x, area.y, dot, dot), 2.0, light);
                    x += dot + 3.0;
                }
            }
        }
    };
    let side = side * unit;
    let mut inner = Rect::new(panel.x + side, panel.y, panel.w - side, panel.h).inset(5.0);
    if !look.side.is_empty() {
        let buttons = look.side.iter().filter(|part| **part != Part::Space);
        for index in 0..buttons.count() {
            let y = panel.bottom() - 8.0 - index as f32 * (dot + 4.0);
            ui.fill(Rect::new(panel.x + 5.0, y, dot, dot), 2.0, light);
        }
    }
    if !look.top.is_empty() {
        row(ui, &look.top, inner);
        inner.y += dot + 6.0;
        inner.h -= dot + 6.0;
    }
    if !look.bottom.is_empty() {
        let area = Rect::new(inner.x, inner.bottom() - dot, inner.w, dot);
        row(ui, &look.bottom, area);
        inner.h -= dot + 6.0;
    }

    let all: f32 = look.middle.iter().map(weight).sum();
    let mut place = inner;
    for part in &look.middle {
        let share = weight(part) / all.max(1.0);
        let area = match look.beside {
            true => Rect::new(place.x, inner.y, inner.w * share - 4.0, inner.h),
            false => {
                let share = if *part == Part::Recent { 0.7 } else { 1.0 };
                let count = look.middle.len() as f32;
                Rect::new(inner.x, place.y, inner.w, inner.h / count * share - 4.0)
            }
        };
        place.x += area.w + 4.0;
        place.y += area.h + 4.0;
        match (part, look.layout) {
            (Part::Pinned, Layout::Grid | Layout::Tiles) => {
                let tiles = look.layout == Layout::Tiles;
                let columns = look.columns.clamp(1, 10) as f32;
                let cell = area.w / columns;
                let size = if tiles {
                    cell - 2.0
                } else {
                    (cell - 5.0).min(8.0)
                };
                let step = if tiles { cell } else { size + 5.0 };
                let color = match tiles && look.colored_tiles {
                    true => accent,
                    false => with_opacity(accent, 0.55),
                };
                let lines = ((area.h + 3.0) / step).floor().max(1.0) as usize;
                let lines = lines.min(if look.beside { 9 } else { look.rows as usize });
                for index in 0..lines * columns as usize {
                    let (column, line) = (index % columns as usize, index / columns as usize);
                    let x = area.x + column as f32 * cell;
                    let y = area.y + line as f32 * step;
                    let size = size.min(area.bottom() - y);
                    ui.fill(Rect::new(x, y, size, size), 1.5, color);
                }
            }
            _ => {
                let lines = ((area.h + 3.0) / 8.0).floor().max(1.0) as usize;
                for line in 0..lines {
                    let y = area.y + line as f32 * 8.0;
                    if *part != Part::Places {
                        let icon = with_opacity(accent, 0.55);
                        ui.fill(Rect::new(area.x, y, 5.0, 5.0), 1.5, icon);
                    }
                    let start = if *part == Part::Places { 0.0 } else { 8.0 };
                    let width = (area.w - start - 2.0) * [0.9, 0.65, 0.8][line % 3];
                    ui.fill(Rect::new(area.x + start, y + 1.0, width, 3.0), 1.5, faint);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_of_new_styles() {
        let mut start = Start::default();
        assert_eq!(free_name(&start, " Mine "), "Mine");
        assert_eq!(free_name(&start, "Horizon"), "Horizon 2");
        start.styles.push(StartStyle {
            name: "Mine".into(),
            look: StartLook::default(),
        });
        assert_eq!(free_name(&start, "Mine"), "Mine 2");
    }
}
