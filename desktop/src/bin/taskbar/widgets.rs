// SPDX-License-Identifier: GPL-3.0-only

//! Small things on the wallpaper: clocks, a calendar, how busy the computer is.
//!
//! Every widget has its own small window above the icons. So a clock that ticks
//! only draws itself again, not the whole desktop.
//!
//! A new kind needs a line in `WidgetKind` (config.rs), a name and an icon in
//! `menus.rs`, its size in `size` and a function that draws it.

use std::{f32::consts::TAU, time::Duration};

use chrono::{Datelike, Local, Timelike};
use desktop::{
    canvas::Rect,
    config::{Widget, WidgetKind},
    lang::{self, t},
    panels::{battery_level_color, battery_text},
    system::hardware::{Meter, size as bytes},
    theme::{Color, with_opacity},
    ui::{Align, Button, SMALL, TEXT, Ui},
};
use smithay_client_toolkit::{
    reexports::{
        calloop::{
            RegistrationToken,
            timer::{TimeoutAction, Timer},
        },
        client::protocol::wl_output::WlOutput,
    },
    seat::pointer::{PointerEvent, PointerEventKind},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
};

use crate::{
    Taskbar, View,
    popups::{LINE, Popup},
};

/// How often the hardware is measured.
const MEASURE: Duration = Duration::from_secs(2);
/// Widgets end up on a grid of this size, so they are easy to line up.
const GRID: i32 = 8;

#[derive(Default)]
pub struct Widgets {
    pub windows: Vec<WidgetWindow>,
    /// They were opened above this window with the icons.
    above: Option<LayerSurface>,
    meter: Meter,
    timer: Option<RegistrationToken>,
    /// The month in the calendar, counted from the current one.
    months: i32,
}

pub struct WidgetWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
    pub widget: Widget,
    hand: Option<Hand>,
}

/// The mouse holds the widget.
struct Hand {
    /// Where on the widget.
    at: (f32, f32),
    moves: bool,
}

/// In pixels, for a widget of the usual size.
fn size(kind: WidgetKind, batteries: usize) -> (f32, f32) {
    match kind {
        WidgetKind::Clock => (296.0, 128.0),
        WidgetKind::AnalogClock => (184.0, 184.0),
        WidgetKind::Calendar => (276.0, 264.0),
        WidgetKind::Hardware => (296.0, 224.0),
        WidgetKind::Battery => (256.0, 56.0 + 44.0 * batteries.max(1) as f32),
    }
}

impl Taskbar {
    /// Opens and closes them, so that there are those from the settings.
    pub fn update_widgets(&mut self) {
        // The settings get to know the new place at the end.
        if self
            .widgets
            .windows
            .iter()
            .any(|window| window.hand.is_some())
        {
            return;
        }
        let config = &self.config.widgets;
        let wanted: &[Widget] = if config.on { &config.items } else { &[] };
        let Some(main) = self.main_bar().map(|bar| self.bars[bar].output.clone()) else {
            return;
        };
        let mut icons = self.icons.windows.iter();
        let icons = icons.find(|window| window.output == main);
        let icons = icons.map(|window| &window.layer);
        // Below the icons, the mouse couldn't reach them. And they are on the
        // main monitor, whichever that is now.
        let fresh = self.widgets.above.as_ref() == icons
            && (self.widgets.windows.iter()).all(|window| window.output == main);
        let same = fresh
            && wanted.len() == self.widgets.windows.len()
            && (self.widgets.windows.iter())
                .zip(wanted)
                .all(|(window, widget)| window.widget == *widget);
        if same {
            return;
        }
        let wanted = wanted.to_vec();
        let icons = icons.cloned();
        let same_kinds = fresh
            && wanted.len() == self.widgets.windows.len()
            && (self.widgets.windows.iter())
                .zip(&wanted)
                .all(|(window, widget)| window.widget.kind == widget.kind);
        if same_kinds {
            // They were only moved, or got another size.
            for index in 0..wanted.len() {
                self.widgets.windows[index].widget = wanted[index].clone();
                self.place_widget(index);
            }
        } else {
            self.widgets.windows.clear();
            for widget in wanted {
                self.open_widget(widget, main.clone());
            }
        }
        self.widgets.above = icons;
        self.measure();
    }

    fn open_widget(&mut self, widget: Widget, output: WlOutput) {
        let scale = self.scale_of(&output) as f32;
        let layer = self.create_layer(&output, Layer::Bottom, "widget");
        layer.set_anchor(Anchor::TOP | Anchor::LEFT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        self.widgets.windows.push(WidgetWindow {
            output,
            layer,
            view: View::new((0.0, 0.0), scale),
            widget,
            hand: None,
        });
        self.place_widget(self.widgets.windows.len() - 1);
    }

    fn place_widget(&mut self, index: usize) {
        let batteries = self.status.cells.len();
        let space = (self.outputs.info(&self.widgets.windows[index].output))
            .and_then(|info| info.logical_size)
            .unwrap_or((i32::MAX, i32::MAX));
        let window = &mut self.widgets.windows[index];
        let zoom = window.widget.size.clamp(0.5, 3.0);
        let (width, height) = size(window.widget.kind, batteries);
        let (width, height) = ((width * zoom).round(), (height * zoom).round());
        window.view.zoom = zoom;
        // It has to stay on the screen, also on a smaller one than before.
        let place = |place: i32, space: i32, size: f32| place.min(space - size as i32).max(0);
        let left = place(window.widget.x, space.0, width);
        let top = place(window.widget.y, space.1, height);
        window.layer.set_size(width as u32, height as u32);
        window.layer.set_margin(top, 0, 0, left);
        window.view.needs_draw = true;
        window.layer.commit();
    }

    /// The number of batteries is known a moment after the start.
    pub fn resize_battery_widgets(&mut self) {
        for index in 0..self.widgets.windows.len() {
            if self.widgets.windows[index].widget.kind == WidgetKind::Battery {
                self.place_widget(index);
            }
        }
    }

    /// Measures again and again, while there is a widget that shows it.
    fn measure(&mut self) {
        let shown = |window: &WidgetWindow| window.widget.kind == WidgetKind::Hardware;
        let needed = self.widgets.windows.iter().any(shown);
        if !needed {
            if let Some(timer) = self.widgets.timer.take() {
                self.events.remove(timer);
            }
            return;
        }
        if self.widgets.timer.is_some() {
            return;
        }
        // The first two are close together, as there is no speed before that.
        self.widgets.meter.read();
        let soon = Timer::from_duration(Duration::from_millis(500));
        let added = self.events.insert_source(soon, move |_, _, taskbar| {
            // Nobody sees it at the moment, so it can wait.
            let windows = &mut taskbar.widgets.windows;
            let mut visible = false;
            for window in windows.iter_mut().filter(|window| shown(window)) {
                visible |= !window.view.waiting;
                window.view.needs_draw = true;
            }
            if visible {
                taskbar.widgets.meter.read();
            }
            TimeoutAction::ToDuration(MEASURE)
        });
        self.widgets.timer = added.ok();
    }

    /// The minute is over.
    pub fn tick_widgets(&mut self) {
        for window in &mut self.widgets.windows {
            let kind = window.widget.kind;
            window.view.needs_draw |= matches!(
                kind,
                WidgetKind::Clock | WidgetKind::AnalogClock | WidgetKind::Calendar
            );
        }
    }

    // Moving them

    /// Tells whether the widget is being moved, so that nothing else happens.
    pub fn hold_widget(&mut self, index: usize, event: &PointerEvent) -> bool {
        let locked = self.config.widgets.locked;
        let Some(window) = self.widgets.windows.get_mut(index) else {
            return false;
        };
        let (x, y) = (event.position.0 as f32, event.position.1 as f32);
        match event.kind {
            PointerEventKind::Press { button, .. } => {
                let left = desktop::wayland::button(button) == Some(Button::Left);
                window.hand = (left && !locked).then_some(Hand {
                    at: (x, y),
                    moves: false,
                });
                false
            }
            PointerEventKind::Motion { .. } => {
                let Some(hand) = &mut window.hand else {
                    return false;
                };
                let (dx, dy) = (x - hand.at.0, y - hand.at.1);
                hand.moves |= dx.hypot(dy) > 5.0;
                // The position counts from the corner of the widget, which moves
                // as well. So wait until it is where it should be.
                if hand.moves && !window.view.waiting {
                    window.widget.x = (window.widget.x + dx.round() as i32).max(0);
                    window.widget.y = (window.widget.y + dy.round() as i32).max(0);
                    self.place_widget(index);
                    return true;
                }
                hand.moves
            }
            PointerEventKind::Release { .. } => {
                let moved = window.hand.take().is_some_and(|hand| hand.moves);
                if moved {
                    let grid = |place: i32| (place + GRID / 2) / GRID * GRID;
                    let (x, y) = (grid(window.widget.x), grid(window.widget.y));
                    window.view.memory.release();
                    self.change_config(|config| {
                        if let Some(widget) = config.widgets.items.get_mut(index) {
                            (widget.x, widget.y) = (x, y);
                        }
                    });
                }
                moved
            }
            _ => false,
        }
    }

    // Drawing them

    pub fn draw_widget(&mut self, ui: &mut Ui, index: usize) {
        let Some(window) = self.widgets.windows.get(index) else {
            return;
        };
        let kind = window.widget.kind;
        let (width, height) = ui.size();
        let panel = Rect::new(0.0, 0.0, width, height);
        let whole = ui.touch("widget", panel);
        let radius = match kind {
            WidgetKind::AnalogClock => width / 2.0,
            _ => ui.theme.corners * 2.0,
        };
        let opacity = self.config.widgets.opacity.clamp(0.0, 1.0);
        ui.fill(panel, radius, with_opacity(ui.theme.background, opacity));
        if opacity > 0.0 {
            ui.outline(panel, radius, ui.theme.border);
        } else {
            // Without a background, only white can be read on most pictures.
            ui.theme.text = [0xff; 4];
            ui.theme.text_dim = [0xff, 0xff, 0xff, 0xc8];
        }
        let inner = panel.inset(18.0);
        match kind {
            WidgetKind::Clock => self.draw_clock(ui, inner),
            WidgetKind::AnalogClock => self.draw_hands(ui, panel),
            WidgetKind::Calendar => {
                let mut months = self.widgets.months;
                self.draw_month(ui, inner, inner.y - 6.0, 30.0, &mut months);
                self.widgets.months = months;
            }
            WidgetKind::Hardware => self.draw_hardware(ui, inner),
            WidgetKind::Battery => self.draw_batteries(ui, inner),
        }
        if whole.right() || ui.input.release == Some(Button::Right) {
            let (x, y) = ui.memory.mouse.unwrap_or_default();
            let layer = self.widgets.windows[index].layer.clone();
            let zoom = self.widgets.windows[index].view.zoom;
            let area = Rect::new(x * zoom, y * zoom, 1.0, 1.0);
            let height = 4.0 * LINE + 23.0;
            self.open_on_desktop(&layer, Popup::Widget(index), height, area);
        }
    }

    fn draw_clock(&self, ui: &mut Ui, area: Rect) {
        let now = Local::now();
        let time = now.format(self.config.clock.time_format()).to_string();
        let mut style = ui.bold(54.0);
        // With seconds, it is much wider.
        let width = ui.text_width(&time, style);
        style.size *= (area.w / width).min(1.0);
        ui.text(
            Rect::new(area.x, area.y, area.w, 56.0),
            Align::Left,
            style,
            &time,
        );
        let date = long_date(&now);
        let row = Rect::new(area.x + 2.0, area.y + 66.0, area.w, 22.0);
        ui.text(row, Align::Left, ui.dim(15.0), &date);
    }

    fn draw_hands(&self, ui: &mut Ui, area: Rect) {
        let now = Local::now();
        let (x, y) = area.middle();
        let radius = area.w / 2.0;
        let point = |part: f32, distance: f32| {
            let (sin, cos) = (part * TAU).sin_cos();
            (x + sin * distance, y - cos * distance)
        };
        for hour in 0..12 {
            let part = hour as f32 / 12.0;
            let large = hour % 3 == 0;
            let (from, width) = if large { (0.76, 2.5) } else { (0.82, 1.2) };
            let color = if large {
                ui.theme.text
            } else {
                ui.theme.text_dim
            };
            let ends = [point(part, radius * from), point(part, radius * 0.88)];
            ui.stroke(&ends, width, color);
        }
        let seconds = now.second() as f32;
        let minutes = now.minute() as f32 + seconds / 60.0;
        let hours = (now.hour() % 12) as f32 + minutes / 60.0;
        let hand = |ui: &mut Ui, part: f32, length: f32, width: f32, color: Color| {
            let ends = [point(part, -radius * 0.10), point(part, radius * length)];
            ui.stroke(&ends, width, color);
        };
        hand(ui, hours / 12.0, 0.46, 5.0, ui.theme.text);
        hand(ui, minutes / 60.0, 0.70, 3.5, ui.theme.text);
        if self.config.clock.seconds {
            hand(ui, seconds / 60.0, 0.76, 1.5, ui.theme.accent);
        }
        ui.fill(
            Rect::new(x - 5.0, y - 5.0, 10.0, 10.0),
            5.0,
            ui.theme.accent,
        );
    }

    fn draw_hardware(&self, ui: &mut Ui, area: Rect) {
        let meter = &self.widgets.meter;
        let load = &meter.load;
        let accent = ui.theme.accent;
        let percent = |value: f32| format!("{:.0} %", value * 100.0);

        let top = Rect::new(area.x, area.y - 4.0, area.w, 20.0);
        let title = t("Processor", "Procesor");
        ui.text(top, Align::Left, ui.bold(TEXT), title);
        let mut text = percent(load.processor);
        if let Some(degrees) = load.temperature {
            text = format!("{degrees:.0} °C   {text}");
        }
        ui.text(top, Align::Right, ui.style(TEXT), &text);
        // The last two minutes.
        let graph = Rect::new(area.x, top.bottom() + 6.0, area.w, 56.0);
        ui.fill(graph, ui.radius(), ui.theme.control);
        let inside = graph.inset(3.0);
        let step = inside.w / 59.0;
        let count = meter.history.len();
        let points: Vec<(f32, f32)> = (meter.history.iter().enumerate())
            .map(|(index, value)| {
                let x = inside.right() - (count - 1 - index) as f32 * step;
                (x, inside.bottom() - value * inside.h)
            })
            .collect();
        if let (Some(first), Some(last)) = (points.first(), points.last()) {
            let mut shape = points.clone();
            shape.push((last.0, inside.bottom()));
            shape.push((first.0, inside.bottom()));
            ui.shape(&shape, with_opacity(accent, 0.22));
            ui.stroke(&points, 1.5, accent);
        }

        let mut y = graph.bottom() + 10.0;
        let mut line = |ui: &mut Ui, name: &str, text: &str, part: f32| {
            let row = Rect::new(area.x, y, area.w, 18.0);
            ui.text(row, Align::Left, ui.style(TEXT), name);
            ui.text(row, Align::Right, ui.dim(SMALL), text);
            ui.meter(Rect::new(area.x, y + 21.0, area.w, 5.0), part, accent);
            y += 36.0;
        };
        let used =
            |(used, all): (u64, u64)| format!("{} / {}", bytes(used as f32), bytes(all as f32));
        let memory = used(load.memory_bytes);
        line(ui, t("Memory", "Paměť"), &memory, load.memory);
        line(ui, t("Disk", "Disk"), &used(load.disk_bytes), load.disk);
        let row = Rect::new(area.x, y, area.w, 18.0);
        ui.text(row, Align::Left, ui.style(TEXT), t("Network", "Síť"));
        let speed = |value: f32| format!("{}/s", bytes(value));
        let text = format!("↓ {}   ↑ {}", speed(load.down), speed(load.up));
        ui.text(row, Align::Right, ui.dim(SMALL), &text);
    }

    fn draw_batteries(&self, ui: &mut Ui, area: Rect) {
        let top = Rect::new(area.x, area.y - 4.0, area.w, 20.0);
        let Some(battery) = &self.status.battery else {
            let text = t("No battery", "Bez baterie");
            return ui.text(top, Align::Left, ui.dim(TEXT), text);
        };
        ui.text(top, Align::Left, ui.bold(TEXT), &battery_text(battery));
        let mut y = top.bottom() + 8.0;
        for (index, cell) in self.status.cells.iter().enumerate() {
            let name = match self.status.cells.len() {
                1 => t("Battery", "Baterie").to_string(),
                _ => format!("{} {}", t("Battery", "Baterie"), index + 1),
            };
            let row = Rect::new(area.x, y, area.w, 18.0);
            ui.text(row, Align::Left, ui.style(TEXT), &name);
            let percent = format!("{:.0} %", cell.level * 100.0);
            ui.text(row, Align::Right, ui.dim(TEXT), &percent);
            let color = battery_level_color(cell.level, cell.charging);
            ui.meter(Rect::new(area.x, y + 22.0, area.w, 6.0), cell.level, color);
            y += 44.0;
        }
    }

    pub fn draw_widget_menu(&mut self, ui: &mut Ui, panel: Rect, index: usize) -> f32 {
        let Some(widget) = self.config.widgets.items.get(index).cloned() else {
            self.close_popup();
            return panel.bottom();
        };
        let mut y = panel.y + 6.0;
        let lines = [
            ("larger", "plus", t("Larger", "Větší")),
            ("smaller", "minus", t("Smaller", "Menší")),
            ("remove", "trash", t("Remove", "Odebrat")),
        ];
        for (name, icon, label) in lines {
            let row = Rect::new(panel.x + 6.0, y, panel.w - 12.0, LINE);
            y += LINE;
            if !ui.line(name, row, Some(icon), label, false).left() {
                continue;
            }
            if name == "remove" {
                self.close_popup();
            }
            self.change_config(|config| {
                let items = &mut config.widgets.items;
                match name {
                    "larger" => items[index].size = (widget.size + 0.15).min(3.0),
                    "smaller" => items[index].size = (widget.size - 0.15).max(0.5),
                    _ => drop(items.remove(index)),
                }
            });
        }
        let label = t("Widget settings", "Nastavení widgetů");
        self.settings_line(ui, panel, y, label, "widgets")
    }
}

/// "Saturday, 26 December"
fn long_date(now: &chrono::DateTime<Local>) -> String {
    let day = lang::weekday_name(now.weekday().num_days_from_monday() as usize);
    match lang::is_czech() {
        true => format!("{day} {}. {}", now.day(), lang::month_of(now.month())),
        false => format!("{day}, {} {}", now.day(), lang::month(now.month())),
    }
}
