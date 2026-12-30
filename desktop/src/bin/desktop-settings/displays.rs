// SPDX-License-Identifier: GPL-3.0-only

//! The page "Displays". The window manager tells about the monitors with the
//! protocol wlr-output-management, and saves the changes by itself.

use std::time::{Duration, Instant};

use desktop::{
    canvas::Rect,
    lang::t,
    theme::with_opacity,
    ui::{Align, Kind, SMALL, TEXT, Ui},
};
use smithay_client_toolkit::reexports::{
    calloop::timer::{TimeoutAction, Timer},
    client::{
        Connection, Dispatch, Proxy, QueueHandle, WEnum, event_created_child, globals::GlobalList,
        protocol::wl_output::Transform,
    },
    protocols_wlr::output_management::v1::client::{
        zwlr_output_configuration_head_v1::ZwlrOutputConfigurationHeadV1 as ConfigHead,
        zwlr_output_configuration_v1::{
            Event as ConfigEvent, ZwlrOutputConfigurationV1 as NewConfig,
        },
        zwlr_output_head_v1::{self, Event as HeadEvent, ZwlrOutputHeadV1 as HeadProxy},
        zwlr_output_manager_v1::{self, Event as ManagerEvent, ZwlrOutputManagerV1 as Manager},
        zwlr_output_mode_v1::{Event as ModeEvent, ZwlrOutputModeV1 as ModeProxy},
    },
};

use crate::{Settings, rows::Rows};

/// If nobody says that the new settings are fine, the old ones come back.
const TRY: Duration = Duration::from_secs(15);

pub struct Displays {
    manager: Option<Manager>,
    serial: u32,
    heads: Vec<Head>,
    /// How it is.
    now: Vec<Screen>,
    /// How the user wants it.
    draft: Vec<Screen>,
    selected: usize,
    /// Sent to the window manager, with the settings from before.
    sent: Option<Vec<Screen>>,
    /// Waits for the user to say yes.
    trying: Option<(Instant, Vec<Screen>)>,
}

/// A monitor, as the window manager tells it.
struct Head {
    proxy: HeadProxy,
    modes: Vec<(ModeProxy, Mode)>,
    current: Option<ModeProxy>,
    screen: Screen,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Mode {
    width: i32,
    height: i32,
    /// In thousandths of a Hertz.
    refresh: i32,
    preferred: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
struct Screen {
    /// The plug, like "HDMI-A-1".
    name: String,
    model: String,
    millimeters: (i32, i32),
    enabled: bool,
    modes: Vec<Mode>,
    mode: usize,
    x: i32,
    y: i32,
    scale: f64,
    /// 0 to 3: quarter turns. 4 to 7: mirrored as well.
    transform: u32,
}

impl Screen {
    fn mode(&self) -> Mode {
        self.modes.get(self.mode).copied().unwrap_or_default()
    }

    /// The size in the arrangement: a larger scale makes a screen smaller.
    fn size(&self) -> (i32, i32) {
        let mode = self.mode();
        let part = |pixels: i32| (pixels as f64 / self.scale.max(0.1)).round().max(1.0) as i32;
        match self.transform % 2 {
            1 => (part(mode.height), part(mode.width)),
            _ => (part(mode.width), part(mode.height)),
        }
    }

    fn title(&self) -> String {
        match self.model.is_empty() || self.model == self.name {
            true => self.name.clone(),
            false => format!("{} ({})", self.model, self.name),
        }
    }

    fn overlaps(&self, other: &Screen) -> bool {
        let ((w, h), (other_w, other_h)) = (self.size(), other.size());
        self.x < other.x + other_w
            && other.x < self.x + w
            && self.y < other.y + other_h
            && other.y < self.y + h
    }

    /// They share an edge, so that the mouse can go from one to the other.
    fn touches(&self, other: &Screen) -> bool {
        let ((w, h), (other_w, other_h)) = (self.size(), other.size());
        let beside = self.x == other.x + other_w || other.x == self.x + w;
        let above = self.y == other.y + other_h || other.y == self.y + h;
        beside && self.y < other.y + other_h && other.y < self.y + h
            || above && self.x < other.x + other_w && other.x < self.x + w
    }

    /// Moves it to the nearest free place at the edge of one of the others.
    fn snap(&mut self, others: &[Screen]) {
        let (w, h) = self.size();
        // Along the edge: stay, but line up the corners when they are near.
        let along = |wanted: i32, size: i32, start: i32, length: i32| {
            let share = size.min(length) / 4;
            let near = length / 10;
            let end = start + length - size;
            if (wanted - start).abs() <= near {
                start
            } else if (wanted - end).abs() <= near {
                end
            } else {
                wanted.clamp(start - size + share, start + length - share)
            }
        };
        let mut best: Option<(i64, (i32, i32))> = None;
        for other in others {
            let (other_w, other_h) = other.size();
            let x = along(self.x, w, other.x, other_w);
            let y = along(self.y, h, other.y, other_h);
            let places = [
                (other.x - w, y),
                (other.x + other_w, y),
                (x, other.y - h),
                (x, other.y + other_h),
            ];
            for (x, y) in places {
                let mut there = self.clone();
                (there.x, there.y) = (x, y);
                if others.iter().any(|other| there.overlaps(other)) {
                    continue;
                }
                let (dx, dy) = ((x - self.x) as i64, (y - self.y) as i64);
                let distance = dx * dx + dy * dy;
                if best.is_none_or(|(least, _)| distance < least) {
                    best = Some((distance, (x, y)));
                }
            }
        }
        if let Some((_, (x, y))) = best {
            (self.x, self.y) = (x, y);
        }
    }
}

/// Closes gaps between the screens and separates those on top of each other.
/// `moved` was just placed by the user, the others make room.
fn tidy(screens: &mut [Screen], moved: Option<usize>) {
    let mut left: Vec<usize> = (0..screens.len()).filter(|i| screens[*i].enabled).collect();
    // The moved one comes last: it goes to the others, not they to it.
    left.sort_by_key(|i| (Some(*i) == moved, screens[*i].x, screens[*i].y));
    let mut done: Vec<Screen> = Vec::new();
    while !left.is_empty() {
        let fits = |i: &usize| {
            let screen = &screens[*i];
            !done.iter().any(|other| screen.overlaps(other))
                && (done.is_empty() || done.iter().any(|other| screen.touches(other)))
        };
        let next = left.iter().position(fits);
        let index = left.remove(next.unwrap_or(0));
        if next.is_none() {
            screens[index].snap(&done);
        }
        done.push(screens[index].clone());
    }
    // The top left corner is zero.
    let x = done.iter().map(|screen| screen.x).min().unwrap_or(0);
    let y = done.iter().map(|screen| screen.y).min().unwrap_or(0);
    for screen in screens.iter_mut().filter(|screen| screen.enabled) {
        screen.x -= x;
        screen.y -= y;
    }
}

impl Displays {
    pub fn new(globals: &GlobalList, qh: &QueueHandle<Settings>) -> Self {
        Displays {
            manager: globals.bind(qh, 1..=4, ()).ok(),
            serial: 0,
            heads: Vec::new(),
            now: Vec::new(),
            draft: Vec::new(),
            selected: 0,
            sent: None,
            trying: None,
        }
    }

    /// For the page "About".
    pub fn describe(&self) -> Vec<String> {
        let enabled = self.now.iter().filter(|screen| screen.enabled);
        enabled
            .map(|screen| {
                let mode = screen.mode();
                let mut text = format!("{}, {} × {}", screen.title(), mode.width, mode.height);
                if mode.refresh > 0 {
                    text += &format!(", {:.0} Hz", mode.refresh as f32 / 1000.0);
                }
                let (w, h) = screen.millimeters;
                let inches = (w as f32).hypot(h as f32) / 25.4;
                if inches > 1.0 {
                    text += &format!(", {inches:.0}″");
                }
                text
            })
            .collect()
    }

    /// The window manager has sent everything.
    fn update(&mut self) {
        self.now = (self.heads.iter())
            .map(|head| {
                let mut screen = head.screen.clone();
                screen.modes = head.modes.iter().map(|(_, mode)| *mode).collect();
                let current = |(proxy, _): &(ModeProxy, Mode)| Some(proxy) == head.current.as_ref();
                let preferred = |mode: &Mode| mode.preferred;
                screen.mode = (head.modes.iter().position(current))
                    .or_else(|| screen.modes.iter().position(preferred))
                    .unwrap_or(0);
                if screen.scale <= 0.0 {
                    screen.scale = 1.0;
                }
                screen
            })
            .collect();
        self.now.sort_by(|a, b| a.name.cmp(&b.name));
        self.draft = self.now.clone();
        self.selected = self.selected.min(self.now.len().saturating_sub(1));
    }

    fn send(&mut self, screens: &[Screen], qh: &QueueHandle<Settings>) {
        let Some(manager) = &self.manager else {
            return;
        };
        let config = manager.create_configuration(self.serial, qh, ());
        for head in &self.heads {
            let wanted = screens
                .iter()
                .find(|screen| screen.name == head.screen.name);
            let Some(screen) = wanted.filter(|screen| screen.enabled) else {
                config.disable_head(&head.proxy);
                continue;
            };
            let settings = config.enable_head(&head.proxy, qh, ());
            if let Some((mode, _)) = head.modes.get(screen.mode) {
                settings.set_mode(mode);
            }
            settings.set_position(screen.x, screen.y);
            settings.set_scale(screen.scale);
            settings
                .set_transform(Transform::try_from(screen.transform).unwrap_or(Transform::Normal));
        }
        config.apply();
    }
}

impl Settings {
    pub fn displays_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        if self.displays.manager.is_none() || self.displays.draft.is_empty() {
            let text = t(
                "This desktop doesn't let other programs arrange the displays.",
                "Toto prostředí nedovoluje jiným programům nastavit obrazovky.",
            );
            return rows.text(ui, text);
        }
        rows.message(ui, &self.status);
        self.apply_row(ui, rows);
        self.arrangement(ui, rows);
        let displays = &mut self.displays;
        let count = displays.draft.len();
        if count > 1 {
            let labels: Vec<String> = displays.draft.iter().map(Screen::title).collect();
            let text = t("Display", "Obrazovka");
            rows.select(ui, text, &labels, &mut displays.selected);
        }
        let selected = displays.selected;
        // Only one that is in use already, not one that is still to be applied.
        if count > 1 && displays.now.get(selected).is_some_and(|now| now.enabled) {
            let name = &displays.draft[selected].name;
            main_display(ui, rows, name, &mut self.config.displays.main);
        }
        let enabled = displays
            .draft
            .iter()
            .filter(|screen| screen.enabled)
            .count();
        let screen = &mut displays.draft[selected];
        let before = screen.clone();
        if count > 1 && !(screen.enabled && enabled == 1) {
            let text = t("Use this display", "Používat tuto obrazovku");
            rows.switch(ui, text, "", &mut screen.enabled);
        }
        if screen.enabled {
            screen_options(ui, rows, screen);
        }
        if *screen != before {
            tidy(&mut displays.draft, None);
            ui.memory.again = true;
        }
        rows.close(ui);
    }

    /// Always there, so that nothing moves when there is something to apply.
    fn apply_row(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let displays = &mut self.displays;
        if let Some((end, _)) = &displays.trying {
            let seconds = end.saturating_duration_since(Instant::now()).as_secs() + 1;
            let text = t("Does it look right?", "Vypadá to dobře?");
            let text = format!("{text} ({seconds})");
            let buttons = [
                (t("Keep it", "Nechat"), Kind::Accent),
                (t("Go back", "Vrátit"), Kind::Normal),
            ];
            match rows.buttons(ui, &text, &buttons) {
                Some(0) => displays.trying = None,
                Some(_) => self.undo_displays(),
                None => {}
            }
        } else if displays.draft != displays.now {
            let buttons = [
                (t("Apply", "Použít"), Kind::Accent),
                (t("Cancel", "Zrušit"), Kind::Normal),
            ];
            let text = t("Use the new settings?", "Použít nové nastavení?");
            match rows.buttons(ui, text, &buttons) {
                Some(0) => {
                    let draft = displays.draft.clone();
                    displays.sent = Some(displays.now.clone());
                    displays.send(&draft, &self.qh);
                    self.status.error = None;
                }
                Some(_) => displays.draft = displays.now.clone(),
                None => {}
            }
        } else {
            let text = match displays.draft.len() {
                1 => t(
                    "Connect another monitor to arrange them here",
                    "Po připojení dalšího monitoru je tu uspořádáte",
                ),
                _ => t(
                    "Drag the displays the way they stand on your desk",
                    "Přetáhněte obrazovky tak, jak stojí na stole",
                ),
            };
            rows.row(ui, text, "", 0.0);
        }
        rows.close(ui);
    }

    /// The monitors as rectangles, to drag around.
    fn arrangement(&mut self, ui: &mut Ui, rows: &mut Rows) {
        let displays = &mut self.displays;
        let place = rows.open(ui);
        let area = Rect::new(place.x, rows.y + 14.0, place.width, 230.0);
        rows.y = area.bottom() + 14.0;
        ui.fill(area, ui.theme.corners, ui.theme.frame);
        let shown: Vec<usize> = (0..displays.draft.len())
            .filter(|index| displays.draft[*index].enabled)
            .collect();
        let end = |side: fn(&Screen) -> i32| {
            let ends = shown.iter().map(|index| side(&displays.draft[*index]));
            ends.max().unwrap_or(1).max(1) as f32
        };
        let (width, height) = (
            end(|screen| screen.x + screen.size().0),
            end(|screen| screen.y + screen.size().1),
        );
        let factor = ((area.w - 80.0) / width)
            .min((area.h - 60.0) / height)
            .min(0.12);
        let (middle_x, middle_y) = area.middle();
        let left = middle_x - width * factor / 2.0;
        let top = middle_y - height * factor / 2.0;

        let mut dropped = None;
        // The one that is dragged is on top of the others.
        let mut order = shown.clone();
        order.sort_by_key(|index| *index == displays.selected);
        let many = shown.len() > 1;
        for index in order {
            let screen = &displays.draft[index];
            let (w, h) = screen.size();
            let mut card = Rect::new(
                left + screen.x as f32 * factor,
                top + screen.y as f32 * factor,
                w as f32 * factor,
                h as f32 * factor,
            );
            let drag = ui.drag(("screen", index), card);
            if drag.response.held || drag.response.left() {
                displays.selected = index;
            }
            if let Some((x, y)) = drag.moved.filter(|_| many) {
                card.x += x;
                card.y += y;
                displays.selected = index;
                if drag.dropped {
                    dropped = Some((index, (x / factor) as i32, (y / factor) as i32));
                }
            }
            let selected = displays.selected == index;
            let card = card.inset(2.0);
            let radius = ui.radius();
            ui.fill(card, radius, ui.theme.card);
            if selected {
                ui.fill(card, radius, with_opacity(ui.theme.accent, 0.2));
                ui.ring(card, radius, 2.0, ui.theme.accent);
            } else {
                ui.outline(card, radius, ui.theme.text_dim);
            }
            ui.highlight(card, radius, drag.response);
            let mode = screen.mode();
            let line = |y: f32| Rect::new(card.x + 6.0, middle(card) + y, card.w - 12.0, 20.0);
            let is_main = many && screen.name == self.config.displays.main;
            let name = match is_main {
                true => format!("★ {}", screen.name),
                false => screen.name.clone(),
            };
            ui.text(line(-20.0), Align::Center, ui.bold(TEXT), &name);
            let size = format!("{} × {}", mode.width, mode.height);
            ui.text(line(0.0), Align::Center, ui.dim(SMALL), &size);
        }
        if let Some((index, x, y)) = dropped {
            displays.draft[index].x += x;
            displays.draft[index].y += y;
            tidy(&mut displays.draft, Some(index));
            ui.memory.again = true;
        }
    }

    pub fn undo_displays(&mut self) {
        if let Some((_, old)) = self.displays.trying.take() {
            self.displays.send(&old, &self.qh);
        }
    }

    /// The window manager uses the new settings now.
    fn displays_applied(&mut self) {
        let Some(old) = self.displays.sent.take() else {
            return;
        };
        self.displays.trying = Some((Instant::now() + TRY, old));
        let second = Duration::from_secs(1);
        let timer =
            self.events
                .insert_source(Timer::from_duration(second), move |_, _, settings| {
                    settings.needs_draw = true;
                    match &settings.displays.trying {
                        Some((end, _)) if *end <= Instant::now() => {
                            settings.undo_displays();
                            TimeoutAction::Drop
                        }
                        Some(_) => TimeoutAction::ToDuration(second),
                        None => TimeoutAction::Drop,
                    }
                });
        if timer.is_err() {
            // Nobody would undo it.
            self.undo_displays();
        }
    }
}

fn middle(area: Rect) -> f32 {
    area.middle().1
}

/// Used right away: it can't make the picture go away.
fn main_display(ui: &mut Ui, rows: &mut Rows, name: &str, main: &mut String) {
    let text = t("Main display", "Hlavní obrazovka");
    let help = t(
        "Icons, widgets, Start, notifications and new games open here",
        "Tady jsou ikony, widgety, Start, oznámení a nové hry",
    );
    let mut on = main == name;
    if rows.switch(ui, text, help, &mut on) {
        *main = if on { name.into() } else { String::new() };
    }
}

fn screen_options(ui: &mut Ui, rows: &mut Rows, screen: &mut Screen) {
    let mode = screen.mode();
    let mut sizes: Vec<(i32, i32)> = Vec::new();
    for mode in &screen.modes {
        if !sizes.contains(&(mode.width, mode.height)) {
            sizes.push((mode.width, mode.height));
        }
    }
    sizes.sort_by_key(|(width, height)| std::cmp::Reverse(width * height));
    let best = screen.modes.iter().find(|mode| mode.preferred);
    let labels: Vec<String> = (sizes.iter())
        .map(|(width, height)| {
            let recommended =
                best.is_some_and(|mode| (mode.width, mode.height) == (*width, *height));
            let note = match recommended && sizes.len() > 1 {
                true => t(" (recommended)", " (doporučeno)"),
                false => "",
            };
            format!("{width} × {height}{note}")
        })
        .collect();
    let mut chosen = (sizes.iter())
        .position(|size| *size == (mode.width, mode.height))
        .unwrap_or(0);
    if rows.select(ui, t("Resolution", "Rozlišení"), &labels, &mut chosen) {
        let fastest = (screen.modes.iter().enumerate())
            .filter(|(_, mode)| (mode.width, mode.height) == sizes[chosen])
            .max_by_key(|(_, mode)| mode.refresh);
        screen.mode = fastest.map_or(screen.mode, |(index, _)| index);
    }

    let mut rates: Vec<usize> = (0..screen.modes.len())
        .filter(|index| {
            let other = screen.modes[*index];
            (other.width, other.height) == (screen.mode().width, screen.mode().height)
        })
        .collect();
    rates.sort_by_key(|index| std::cmp::Reverse(screen.modes[*index].refresh));
    let rate = |index: usize| format!("{:.2} Hz", screen.modes[index].refresh as f32 / 1000.0);
    if rates.len() < 2 {
        let text = t("Refresh rate", "Obnovovací frekvence");
        let help = t(
            "This display has no other one for this resolution",
            "Obrazovka pro toto rozlišení jinou nemá",
        );
        let area = rows.row(ui, text, help, 120.0);
        ui.text(area, Align::Right, ui.style(TEXT), &rate(screen.mode));
    } else {
        let mut labels: Vec<String> = rates.iter().map(|index| rate(*index)).collect();
        labels[0] += t(" (highest)", " (nejvyšší)");
        let mut chosen = rates
            .iter()
            .position(|index| *index == screen.mode)
            .unwrap_or(0);
        if rows.select(
            ui,
            t("Refresh rate", "Obnovovací frekvence"),
            &labels,
            &mut chosen,
        ) {
            screen.mode = rates[chosen];
        }
    }

    let scales = [1.0, 1.25, 1.5, 1.75, 2.0];
    let labels = ["100 %", "125 %", "150 %", "175 %", "200 %"];
    let mut chosen = (scales.iter())
        .position(|scale| (scale - screen.scale).abs() < 0.01)
        .unwrap_or(usize::MAX);
    let text = t("Size of everything", "Velikost všeho");
    if rows.choices(ui, text, "", &labels, &mut chosen) {
        screen.scale = scales[chosen];
    }

    let labels = ["0°", "90°", "180°", "270°"];
    let mut chosen = (screen.transform % 4) as usize;
    if rows.choices(ui, t("Rotation", "Otočení"), "", &labels, &mut chosen) {
        screen.transform = chosen as u32;
    }
}

// Messages from the window manager.

impl Dispatch<Manager, ()> for Settings {
    fn event(
        settings: &mut Self,
        _: &Manager,
        event: ManagerEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            ManagerEvent::Head { head } => settings.displays.heads.push(Head {
                proxy: head,
                modes: Vec::new(),
                current: None,
                screen: Screen::default(),
            }),
            ManagerEvent::Done { serial } => {
                settings.displays.serial = serial;
                settings.displays.update();
                settings.needs_draw = true;
            }
            ManagerEvent::Finished => settings.displays.manager = None,
            _ => {}
        }
    }

    event_created_child!(Settings, Manager, [
        zwlr_output_manager_v1::EVT_HEAD_OPCODE => (HeadProxy, ()),
    ]);
}

impl Dispatch<HeadProxy, ()> for Settings {
    fn event(
        settings: &mut Self,
        proxy: &HeadProxy,
        event: HeadEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let heads = &mut settings.displays.heads;
        let Some(index) = heads.iter().position(|head| head.proxy == *proxy) else {
            return;
        };
        let head = &mut heads[index];
        let screen = &mut head.screen;
        match event {
            HeadEvent::Name { name } => screen.name = name,
            HeadEvent::Model { model } if model != "Unknown" => screen.model = model,
            HeadEvent::PhysicalSize { width, height } => screen.millimeters = (width, height),
            HeadEvent::Mode { mode } => head.modes.push((mode, Mode::default())),
            HeadEvent::Enabled { enabled } => screen.enabled = enabled != 0,
            HeadEvent::CurrentMode { mode } => head.current = Some(mode),
            HeadEvent::Position { x, y } => (screen.x, screen.y) = (x, y),
            HeadEvent::Transform { transform } => {
                screen.transform = match transform {
                    WEnum::Value(transform) => transform as u32,
                    WEnum::Unknown(_) => 0,
                }
            }
            HeadEvent::Scale { scale } => screen.scale = scale,
            HeadEvent::Finished => {
                heads.remove(index);
                if proxy.version() >= 3 {
                    proxy.release();
                }
            }
            _ => {}
        }
    }

    event_created_child!(Settings, HeadProxy, [
        zwlr_output_head_v1::EVT_MODE_OPCODE => (ModeProxy, ()),
    ]);
}

impl Dispatch<ModeProxy, ()> for Settings {
    fn event(
        settings: &mut Self,
        proxy: &ModeProxy,
        event: ModeEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        for head in &mut settings.displays.heads {
            let Some(index) = head.modes.iter().position(|(mode, _)| mode == proxy) else {
                continue;
            };
            let mode = &mut head.modes[index].1;
            match event {
                ModeEvent::Size { width, height } => (mode.width, mode.height) = (width, height),
                ModeEvent::Refresh { refresh } => mode.refresh = refresh,
                ModeEvent::Preferred => mode.preferred = true,
                ModeEvent::Finished => {
                    head.modes.remove(index);
                    if proxy.version() >= 3 {
                        proxy.release();
                    }
                }
                _ => {}
            }
            return;
        }
    }
}

impl Dispatch<NewConfig, ()> for Settings {
    fn event(
        settings: &mut Self,
        proxy: &NewConfig,
        event: ConfigEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        proxy.destroy();
        settings.needs_draw = true;
        match event {
            ConfigEvent::Succeeded => settings.displays_applied(),
            _ => {
                settings.displays.sent = None;
                settings.displays.draft = settings.displays.now.clone();
                let text = t(
                    "The display can't do that, nothing was changed.",
                    "Obrazovka to neumí, nic se nezměnilo.",
                );
                settings.status.error = Some(text.into());
            }
        }
    }
}

impl Dispatch<ConfigHead, ()> for Settings {
    fn event(
        _: &mut Self,
        _: &ConfigHead,
        _: <ConfigHead as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn screen(x: i32, y: i32, width: i32, height: i32) -> Screen {
        Screen {
            enabled: true,
            modes: vec![Mode {
                width,
                height,
                ..Default::default()
            }],
            scale: 1.0,
            x,
            y,
            ..Default::default()
        }
    }

    fn places(screens: &[Screen]) -> Vec<(i32, i32)> {
        screens.iter().map(|screen| (screen.x, screen.y)).collect()
    }

    #[test]
    fn sizes() {
        let mut screen = screen(0, 0, 3000, 2000);
        screen.scale = 1.25;
        assert_eq!(screen.size(), (2400, 1600));
        screen.transform = 1;
        assert_eq!(screen.size(), (1600, 2400));
        screen.transform = 2;
        assert_eq!(screen.size(), (2400, 1600));
    }

    #[test]
    fn dropped_screens_go_to_the_nearest_edge() {
        // Roughly to the right, nearly at the same height.
        let mut screens = [screen(0, 0, 1920, 1080), screen(2100, 60, 1920, 1080)];
        tidy(&mut screens, Some(1));
        assert_eq!(places(&screens), [(0, 0), (1920, 0)]);
        // To the left: the corner moves, so nothing is below zero.
        let mut screens = [screen(0, 0, 1920, 1080), screen(-1500, 400, 1920, 1080)];
        tidy(&mut screens, Some(1));
        assert_eq!(places(&screens), [(1920, 0), (0, 400)]);
        // On top of the other one, a bit further up.
        let mut screens = [screen(0, 0, 1920, 1080), screen(10, -700, 1920, 1080)];
        tidy(&mut screens, Some(1));
        assert_eq!(places(&screens), [(0, 1080), (0, 0)]);
    }

    #[test]
    fn others_close_the_gap() {
        // The middle one of three moves to the right end.
        let mut screens = [
            screen(0, 0, 1000, 1000),
            screen(3000, 0, 1000, 1000),
            screen(2000, 0, 1000, 1000),
        ];
        tidy(&mut screens, Some(1));
        assert_eq!(places(&screens), [(0, 0), (2000, 0), (1000, 0)]);
    }

    #[test]
    fn a_smaller_screen_leaves_no_gap() {
        let mut screens = [screen(0, 0, 2000, 1000), screen(2000, 0, 1000, 1000)];
        screens[0].scale = 2.0;
        tidy(&mut screens, None);
        assert_eq!(places(&screens), [(0, 0), (1000, 0)]);
        // One that is off doesn't count.
        screens[0].enabled = false;
        tidy(&mut screens, None);
        assert_eq!(places(&screens)[1], (0, 0));
    }
}
