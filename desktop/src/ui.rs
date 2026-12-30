// SPDX-License-Identifier: GPL-3.0-only

//! The controls: buttons, switches, sliders, text fields, lists.
//!
//! A window is drawn by a function that calls these methods from top to bottom.
//! Every method draws one control and also tells what the user did with it:
//!
//! ```ignore
//! if ui.button("save", area, "Save", Kind::Accent) {
//!     // it was clicked
//! }
//! ```
//!
//! After each click or key the function runs again, so the window always shows
//! the current state. `Memory` keeps what has to survive between two runs.

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    time::Instant,
};

use tiny_skia::PixmapRef;

use crate::{
    apps::App,
    canvas::{Canvas, Fonts, Rect, Style},
    config::{LogoColor, Taskbar},
    icons::Icons,
    theme::{Color, Theme, brightness, mix, with_opacity},
};

pub const TEXT: f32 = 13.0;
pub const SMALL: f32 = 11.5;

/// Draws text and icons. There is one for all windows of a program.
pub struct Painter {
    pub fonts: Fonts,
    pub icons: Icons,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Left,
    Middle,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Enter,
    Escape,
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Tab,
}

/// What the user did since the last run.
#[derive(Clone, Debug, Default)]
pub struct Input {
    pub press: Option<Button>,
    pub release: Option<Button>,
    /// Pixels, positive is down.
    pub scroll: f32,
    /// It was a mouse wheel, which makes large steps.
    pub wheel: bool,
    pub key: Option<Key>,
    pub text: String,
    /// The key that was pressed, with all others that are held down, such as
    /// "Ctrl+Shift+T". See `shortcut` in wayland.rs.
    pub shortcut: Option<String>,
}

/// What a window remembers between two runs.
#[derive(Default)]
pub struct Memory {
    pub mouse: Option<(f32, f32)>,
    /// All controls of the last run. The ones on top come last.
    controls: Vec<(u64, Rect)>,
    hovered: Option<u64>,
    /// The control that a mouse button went down on.
    held: Option<(u64, Button)>,
    /// Where that was.
    pressed_at: (f32, f32),
    /// The mouse moved far enough since then to carry the control along.
    dragging: bool,
    /// The controls that move with a finger. Sliders only do that sideways.
    movable: Vec<(u64, Sideways)>,
    /// The text field that is in use.
    pub focus: Option<u64>,
    /// The position in the text of that field, counted in characters.
    cursor: usize,
    scrolls: HashMap<u64, Scroll>,
    /// The area that was scrolled last.
    last_scroll: Option<u64>,
    /// Scrolled since the last run, and whether a wheel did it.
    scrolled: (f32, bool),
    /// What is left of it for `Ui::scrolled_steps`.
    step: f32,
    /// Something is moving, so it has to be drawn again for the next picture on
    /// the screen.
    pub moving: bool,
    /// Even keys that usually do something else, like Super+E, are wanted here.
    /// It is only true while something on the screen says so.
    pub wants_all_keys: bool,
    last_run: Option<Instant>,
    /// Tab was pressed: the next text field gets the focus.
    next_field: bool,
    /// Lists that are open, and such.
    flags: HashMap<u64, bool>,
    numbers: HashMap<u64, f32>,
    /// The window has to be drawn again before it is shown.
    pub again: bool,
    /// How high the content was.
    pub height: f32,
}

type Sideways = bool;

/// Where a scroll area is.
#[derive(Clone, Copy, Default)]
struct Scroll {
    position: f32,
    /// Where it is going: a mouse wheel would jump otherwise.
    target: f32,
    /// How high the content is.
    height: f32,
    /// Pixels per second, after a finger let go.
    speed: f32,
}

/// How far one step of a mouse wheel goes, in pixels.
pub const WHEEL_STEP: f32 = 60.0;

impl Scroll {
    /// Never above the start or below the end of the content.
    fn limit(&mut self, area_height: f32) {
        let end = (self.height - area_height).max(0.0);
        self.position = self.position.clamp(0.0, end);
        self.target = self.target.clamp(0.0, end);
        if self.position == 0.0 || self.position == end {
            self.speed = 0.0;
        }
    }

    /// Gets closer to the target, fast at first. Tells whether it is still on the way.
    fn advance(&mut self, seconds: f32) -> bool {
        if self.speed != 0.0 {
            self.position += self.speed * seconds;
            self.target = self.position;
            self.speed *= (-seconds / 0.33).exp();
            if self.speed.abs() < 20.0 {
                self.speed = 0.0;
            }
            return self.speed != 0.0;
        }
        self.position += (self.target - self.position) * (1.0 - (-seconds / 0.045).exp());
        if (self.target - self.position).abs() < 0.5 {
            self.position = self.target;
        }
        self.position != self.target
    }
}

impl Memory {
    /// Scrolling only counts here until the next run. A touchpad does it more
    /// often than the screen can show.
    pub fn scroll(&mut self, pixels: f32, wheel: bool) {
        self.scrolled.0 += pixels;
        self.scrolled.1 = wheel;
    }

    fn at_mouse(&self) -> Option<u64> {
        let mouse = self.mouse?;
        let below = |(_, area): &&(u64, Rect)| area.contains(mouse);
        self.controls.iter().rev().find(below).map(|(id, _)| *id)
    }

    /// Whether moving the mouse there changes anything.
    pub fn move_mouse(&mut self, mouse: Option<(f32, f32)>) -> bool {
        if self.mouse == mouse {
            return false;
        }
        self.mouse = mouse;
        self.held.is_some() || self.at_mouse() != self.hovered
    }

    /// Forgets that a button is down: something else uses that now.
    pub fn release(&mut self) {
        self.held = None;
        self.dragging = false;
    }

    /// Another page starts at its top again.
    pub fn scroll_to_top(&mut self, name: impl Hash) {
        self.scrolls.remove(&id(name));
    }

    // For the touchscreen, see `touch.rs`.

    /// Whether the control below the finger moves with it. Otherwise, the page
    /// scrolls.
    pub fn carries(&self, sideways: bool) -> bool {
        let control = self.at_mouse();
        (self.movable.iter()).any(|(id, only)| Some(*id) == control && (sideways || !only))
    }

    /// Goes on with this speed for a moment, in pixels per second.
    pub fn keep_scrolling(&mut self, speed: f32) {
        let last = self.last_scroll.and_then(|id| self.scrolls.get_mut(&id));
        if let Some(scroll) = last.filter(|_| speed.abs() > 100.0) {
            scroll.speed = speed.clamp(-6000.0, 6000.0);
            self.moving = true;
        }
    }

    pub fn stop_scrolling(&mut self) {
        for scroll in self.scrolls.values_mut() {
            scroll.speed = 0.0;
            scroll.target = scroll.position;
        }
    }
}

/// What the user does with a control.
#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub hovered: bool,
    /// A mouse button is down on it.
    pub held: bool,
    pub clicked: Option<Button>,
}

impl Response {
    pub fn left(&self) -> bool {
        self.clicked == Some(Button::Left)
    }
    pub fn right(&self) -> bool {
        self.clicked == Some(Button::Right)
    }
    pub fn middle(&self) -> bool {
        self.clicked == Some(Button::Middle)
    }
}

/// A control that can also be carried somewhere else with the mouse.
#[derive(Clone, Copy, Debug, Default)]
pub struct Drag {
    pub response: Response,
    /// How far it was carried, while that goes on and when it ends.
    pub moved: Option<(f32, f32)>,
    /// It was let go just now.
    pub dropped: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Normal,
    /// The most important button.
    Accent,
    /// Without a background.
    Flat,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

pub struct Ui<'a> {
    pub painter: &'a mut Painter,
    pub memory: &'a mut Memory,
    pub theme: Theme,
    pub input: Input,
    /// Since the last run, if something is moving.
    seconds: f32,
    canvas: Canvas,
    /// The canvases below the current scroll area, and where its content starts.
    below: Vec<(u64, Rect, f32, Canvas)>,
    controls: Vec<(u64, Rect)>,
}

/// Names a control. Lists use a name and a number: `id(("app", 3))`.
pub fn id(name: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    name.hash(&mut hasher);
    hasher.finish()
}

impl<'a> Ui<'a> {
    pub fn new(
        painter: &'a mut Painter,
        memory: &'a mut Memory,
        theme: Theme,
        mut input: Input,
        (width, height): (f32, f32),
        scale: f32,
    ) -> Self {
        let now = Instant::now();
        let last = memory.last_run.replace(now).filter(|_| memory.moving);
        let seconds = last.map_or(1.0 / 60.0, |last| (now - last).as_secs_f32().min(0.05));
        memory.moving = false;
        memory.movable.clear();
        let (scrolled, wheel) = std::mem::take(&mut memory.scrolled);
        if scrolled != 0.0 {
            input.scroll += scrolled;
            input.wheel = wheel;
        }
        memory.again = false;
        memory.wants_all_keys = false;
        memory.hovered = memory.at_mouse();
        if let Some(button) = input.press {
            memory.held = memory.hovered.map(|id| (id, button));
            memory.pressed_at = memory.mouse.unwrap_or_default();
            memory.dragging = false;
            memory.focus = None;
        }
        Ui {
            painter,
            memory,
            theme,
            input,
            seconds,
            canvas: Canvas::new(Rect::new(0.0, 0.0, width, height), scale),
            below: Vec::new(),
            controls: Vec::new(),
        }
    }

    /// Ends this run. The picture can be shown unless `Memory::again` is set.
    pub fn finish(self) -> tiny_skia::Pixmap {
        self.memory.controls = self.controls;
        if self.input.release.is_some() {
            self.memory.held = None;
        }
        // Something else may be below the mouse now.
        if self.memory.at_mouse() != self.memory.hovered {
            // While it scrolls, that happens all the time and can wait for the
            // next picture.
            self.memory.again |= !self.memory.moving;
        }
        self.canvas.image
    }

    pub fn size(&self) -> (f32, f32) {
        let area = self
            .below
            .first()
            .map_or(&self.canvas, |(.., canvas)| canvas)
            .area();
        (area.w, area.h)
    }

    pub fn scale(&self) -> f32 {
        self.canvas.scale
    }

    /// Makes an area react to the mouse.
    pub fn touch(&mut self, name: impl Hash, area: Rect) -> Response {
        self.touch_id(id(name), area)
    }

    fn touch_id(&mut self, id: u64, area: Rect) -> Response {
        let visible = area.overlap(&self.canvas.area());
        if visible.w <= 0.0 || visible.h <= 0.0 {
            return Response::default();
        }
        self.controls.push((id, visible));
        let hovered = self.memory.hovered == Some(id);
        let held = self.memory.held.filter(|(held, _)| *held == id);
        let clicked = held
            .map(|(_, button)| button)
            .filter(|button| hovered && self.input.release == Some(*button));
        if clicked.is_some() {
            self.memory.again = true;
        }
        Response {
            hovered,
            held: held.is_some() && clicked.is_none(),
            clicked,
        }
    }

    /// Like `touch`, for something that can be carried around.
    pub fn drag(&mut self, name: impl Hash, area: Rect) -> Drag {
        let id = id(name);
        self.memory.movable.push((id, false));
        self.drag_id(id, area)
    }

    /// The same for something in a list that a finger should scroll instead.
    pub fn drag_with_mouse(&mut self, name: impl Hash, area: Rect) -> Drag {
        self.drag_id(id(name), area)
    }

    fn drag_id(&mut self, id: u64, area: Rect) -> Drag {
        let mut response = self.touch_id(id, area);
        let held = self.memory.held == Some((id, Button::Left));
        let mut drag = Drag::default();
        if let Some((x, y)) = self.memory.mouse.filter(|_| held) {
            let (from_x, from_y) = self.memory.pressed_at;
            let moved = (x - from_x, y - from_y);
            self.memory.dragging |= moved.0.hypot(moved.1) > 5.0;
            if self.memory.dragging {
                drag.moved = Some(moved);
                drag.dropped = self.input.release == Some(Button::Left);
                self.memory.again |= drag.dropped;
                response.clicked = None;
            }
        }
        drag.response = response;
        drag
    }

    // Drawing

    pub fn fill(&mut self, area: Rect, radius: f32, color: Color) {
        self.canvas.fill(area, radius, color);
    }

    pub fn outline(&mut self, area: Rect, radius: f32, color: Color) {
        self.canvas.outline(area, radius, 1.0, color);
    }

    pub fn ring(&mut self, area: Rect, radius: f32, width: f32, color: Color) {
        self.canvas.outline(area, radius, width, color);
    }

    pub fn stroke(&mut self, points: &[(f32, f32)], width: f32, color: Color) {
        self.canvas.stroke(points, width, color);
    }

    pub fn shape(&mut self, points: &[(f32, f32)], color: Color) {
        self.canvas.shape(points, color);
    }

    pub fn photo(&mut self, area: Rect, picture: PixmapRef) {
        self.canvas.photo(area, picture);
    }

    pub fn icon(&mut self, name: &'static str, (x, y): (f32, f32), size: f32, color: Color) {
        let pixels = (size * self.canvas.scale).round() as u32;
        let icon = self.painter.icons.line(name, pixels, color);
        (self.canvas).picture(x - size / 2.0, y - size / 2.0, icon.as_ref());
    }

    pub fn app_icon(&mut self, app: &App, (x, y): (f32, f32), size: f32) {
        let pixels = (size * self.canvas.scale).round() as u32;
        let Painter { fonts, icons } = &mut *self.painter;
        let icon = icons.app(fonts, app, pixels);
        (self.canvas).picture(x - size / 2.0, y - size / 2.0, icon.as_ref());
    }

    /// See `Icons::file`.
    pub fn file_icon(&mut self, names: &[String], folder: bool, (x, y): (f32, f32), size: f32) {
        let pixels = (size * self.canvas.scale).round() as u32;
        let icon = self.painter.icons.file(names, folder, pixels);
        (self.canvas).picture(x - size / 2.0, y - size / 2.0, icon.as_ref());
    }

    /// See `Canvas::uncover`.
    pub fn uncover(&mut self, area: Rect, picture: &tiny_skia::Pixmap) {
        self.canvas.uncover(area, picture);
    }

    /// A picture that has the right size already.
    pub fn picture(&mut self, area: Rect, picture: PixmapRef) {
        self.canvas.picture(area.x, area.y, picture);
    }

    /// The logo on the Start button.
    pub fn logo(&mut self, taskbar: &Taskbar, (x, y): (f32, f32), size: f32) {
        let color = match taskbar.start_logo_color {
            LogoColor::Plain if self.theme.dark => Some([0xff; 4]),
            LogoColor::Plain => Some(self.theme.text),
            LogoColor::Accent => Some(self.theme.accent),
            LogoColor::Original => None,
        };
        // Logos have less of an edge than the squares.
        let large = (size * 1.15).round();
        let pixels = (large * self.canvas.scale).round() as u32;
        let logo = (self.painter.icons).logo(&taskbar.start_logo, pixels, color);
        match logo {
            Some(logo) => (self.canvas).picture(x - large / 2.0, y - large / 2.0, logo.as_ref()),
            None => self.icon("start", (x, y), size, color.unwrap_or(self.theme.accent)),
        }
    }

    pub fn style(&self, size: f32) -> Style {
        Style {
            size,
            bold: false,
            color: self.theme.text,
        }
    }

    pub fn dim(&self, size: f32) -> Style {
        Style {
            color: self.theme.text_dim,
            ..self.style(size)
        }
    }

    pub fn bold(&self, size: f32) -> Style {
        Style {
            bold: true,
            ..self.style(size)
        }
    }

    /// One line of text in the vertical middle of an area. Cut off if too long.
    pub fn text(&mut self, area: Rect, align: Align, style: Style, text: &str) {
        let fonts = &mut self.painter.fonts;
        let text = fonts.shorten(text, style.size, style.bold, area.w + 0.5);
        let width = fonts.width(&text, style.size, style.bold);
        let x = match align {
            Align::Left => area.x,
            Align::Center => area.x + (area.w - width) / 2.0,
            Align::Right => area.right() - width,
        };
        self.canvas.text(fonts, &text, style, x, area.middle().1);
    }

    pub fn text_width(&mut self, text: &str, style: Style) -> f32 {
        self.painter.fonts.width(text, style.size, style.bold)
    }

    /// Text with as many lines as it needs. Returns its height.
    pub fn paragraph(&mut self, x: f32, y: f32, width: f32, style: Style, text: &str) -> f32 {
        let lines = self.painter.fonts.wrap(text, style.size, width);
        let step = (style.size * 1.5).round();
        for (index, line) in lines.iter().enumerate() {
            let area = Rect::new(x, y + index as f32 * step, width, step);
            self.text(area, Align::Left, style, line);
        }
        lines.len() as f32 * step
    }

    /// Splits a text into lines, for a part of the window that has to know its
    /// height first. If there are too many, the last one ends with "…".
    pub fn lines(&mut self, text: &str, style: Style, width: f32, most: usize) -> Vec<String> {
        let fonts = &mut self.painter.fonts;
        let mut lines = Vec::new();
        for part in text.lines() {
            // One more shows that something is missing.
            if lines.len() > most {
                break;
            }
            lines.extend(fonts.wrap_all(part, style, width));
        }
        lines.retain(|line| !line.is_empty());
        if lines.len() > most {
            lines.truncate(most);
            if let Some(last) = lines.last_mut() {
                last.push('…');
                *last = fonts.shorten(last, style.size, style.bold, width);
            }
        }
        lines
    }

    /// The color of a button while the mouse is on it or holds it down.
    pub fn highlight(&mut self, area: Rect, radius: f32, response: Response) {
        if response.held && response.hovered {
            self.fill(area, radius, self.theme.pressed);
        } else if response.hovered {
            self.fill(area, radius, self.theme.hover);
        }
    }

    /// The accent color, changed so far that it can be read as text.
    pub fn accent_text(&self) -> Color {
        let accent = self.theme.accent;
        match (self.theme.dark, brightness(accent)) {
            (true, 0.0..0.5) => mix(accent, [255; 4], 0.45),
            (false, 0.45..) => mix(accent, [0, 0, 0, 255], 0.45),
            _ => accent,
        }
    }

    /// A line that shows how full something is.
    pub fn meter(&mut self, area: Rect, value: f32, color: Color) {
        let radius = area.h / 2.0;
        self.fill(area, radius, with_opacity(self.theme.text, 0.14));
        let width = (area.w * value.clamp(0.0, 1.0)).max(area.h);
        self.fill(Rect { w: width, ..area }, radius, color);
    }

    pub fn radius(&self) -> f32 {
        (self.theme.corners / 2.0).min(6.0)
    }

    // Controls

    pub fn button(&mut self, name: impl Hash, area: Rect, label: &str, kind: Kind) -> bool {
        let response = self.touch(name, area);
        let radius = self.radius();
        let mut style = self.style(TEXT);
        match kind {
            Kind::Normal => self.fill(area, radius, self.theme.control),
            Kind::Accent => {
                self.fill(area, radius, self.theme.accent);
                style.color = self.theme.on_accent;
            }
            Kind::Flat => {}
        }
        self.highlight(area, radius, response);
        self.text(area.inset(6.0), Align::Center, style, label);
        response.left()
    }

    pub fn icon_button(&mut self, name: impl Hash, area: Rect, icon: &'static str) -> bool {
        let response = self.touch(name, area);
        self.highlight(area, self.radius(), response);
        self.icon(icon, area.middle(), 16.0, self.theme.text);
        response.left()
    }

    /// For something that isn't used often, so it isn't as bright.
    pub fn small_icon_button(&mut self, name: impl Hash, area: Rect, icon: &'static str) -> bool {
        let response = self.touch(name, area);
        self.highlight(area, self.radius(), response);
        let color = match response.hovered {
            true => self.theme.text,
            false => self.theme.text_dim,
        };
        self.icon(icon, area.middle(), 12.0, color);
        response.left()
    }

    /// One line of a list or a menu.
    pub fn line(
        &mut self,
        name: impl Hash,
        area: Rect,
        icon: Option<&'static str>,
        label: &str,
        selected: bool,
    ) -> Response {
        let response = self.touch(name, area);
        let radius = self.radius();
        let mut color = self.theme.text;
        if selected {
            self.fill(area, radius, with_opacity(self.theme.accent, 0.16));
            color = self.accent_text();
        }
        self.highlight(area, radius, response);
        let mut x = area.x + 12.0;
        if let Some(icon) = icon {
            self.icon(icon, (x + 8.0, area.middle().1), 16.0, color);
            x += 28.0;
        }
        let place = Rect::new(x, area.y, area.right() - x - 8.0, area.h);
        self.text(place, Align::Left, self.style(TEXT), label);
        response
    }

    /// An on/off switch with its right end at `right`.
    pub fn switch(&mut self, name: impl Hash, right: f32, middle: f32, on: &mut bool) -> bool {
        let area = Rect::new(right - 40.0, middle - 10.0, 40.0, 20.0);
        let response = self.touch(name, area);
        if response.left() {
            *on = !*on;
        }
        let knob = match response.hovered {
            true => 14.0,
            false => 12.0,
        };
        let knob_area = |x: f32| Rect::new(x - knob / 2.0, middle - knob / 2.0, knob, knob);
        if *on {
            self.fill(area, 10.0, self.theme.accent);
            self.fill(knob_area(area.right() - 10.0), knob, self.theme.on_accent);
        } else {
            self.fill(area, 10.0, self.theme.control);
            self.outline(area, 10.0, self.theme.text_dim);
            self.fill(knob_area(area.x + 10.0), knob, self.theme.text_dim);
        }
        response.left()
    }

    /// `value` goes from 0.0 to 1.0. Tells whether the user changed it.
    pub fn slider(&mut self, name: impl Hash, area: Rect, value: &mut f32) -> bool {
        let id = id(name);
        let response = self.touch_id(id, area);
        self.memory.movable.push((id, true));
        let old = *value;
        let knob = 9.0;
        let (left, width) = (area.x + knob, area.w - 2.0 * knob);
        let used = response.held || response.left();
        if let Some((x, _)) = self.memory.mouse.filter(|_| used) {
            *value = ((x - left) / width).clamp(0.0, 1.0);
        } else if response.hovered && self.below.is_empty() {
            // Not on a page that scrolls: there, it would get in the way.
            let steps = std::mem::take(&mut self.input.scroll) / WHEEL_STEP;
            *value = (*value - steps * 0.05).clamp(0.0, 1.0);
        }
        let middle = area.middle().1;
        let x = left + width * value.clamp(0.0, 1.0);
        let line = Rect::new(left, middle - 2.0, width, 4.0);
        self.fill(line, 2.0, with_opacity(self.theme.text, 0.25));
        let filled = Rect::new(left, middle - 2.0, x - left, 4.0);
        self.fill(filled, 2.0, self.theme.accent);
        let circle = |size: f32| Rect::new(x - size, middle - size, size * 2.0, size * 2.0);
        let outer = match self.theme.dark {
            true => mix(self.theme.background, [255; 4], 0.2),
            false => [255; 4],
        };
        self.fill(circle(knob), knob, outer);
        self.outline(circle(knob), knob, self.theme.border);
        let inner = match (response.held, response.hovered) {
            (true, _) => 4.0,
            (_, true) => 6.0,
            _ => 5.0,
        };
        self.fill(circle(inner), inner, self.theme.accent);
        old != *value
    }

    /// Several choices next to each other.
    pub fn choices(
        &mut self,
        name: impl Hash + Copy,
        area: Rect,
        labels: &[&str],
        chosen: &mut usize,
    ) -> bool {
        let radius = self.radius();
        self.fill(area, radius, self.theme.control);
        let width = area.w / labels.len() as f32;
        let old = *chosen;
        for (index, label) in labels.iter().enumerate() {
            let part = Rect::new(area.x + index as f32 * width, area.y, width, area.h).inset(2.0);
            let response = self.touch((name, index), part);
            if response.left() {
                *chosen = index;
            }
            let mut style = self.style(TEXT);
            if *chosen == index {
                self.fill(part, radius, self.theme.accent);
                style.color = self.theme.on_accent;
            } else {
                self.highlight(part, radius, response);
            }
            self.text(part.inset(4.0), Align::Center, style, label);
        }
        old != *chosen
    }

    /// A field to type in. With `always`, it is in use even without a click.
    pub fn field(
        &mut self,
        name: impl Hash,
        area: Rect,
        text: &mut String,
        hint: &str,
        secret: bool,
        always: bool,
    ) -> bool {
        let id = id(name);
        let response = self.touch_id(id, area);
        let old = text.clone();
        let count = text.chars().count();
        let clicked = response.hovered && self.input.press.is_some();
        if clicked || (always && self.memory.focus.is_none()) {
            self.memory.focus = Some(id);
            self.memory.cursor = count;
        }
        if self.memory.focus == Some(id) && self.input.key == Some(Key::Tab) {
            self.memory.focus = None;
            self.memory.next_field = true;
            self.memory.again = true;
        } else if std::mem::take(&mut self.memory.next_field) {
            self.memory.focus = Some(id);
            self.memory.cursor = count;
            // Only one step per key.
            self.input.key = None;
        }
        let focused = self.memory.focus == Some(id);
        if focused {
            let mut cursor = self.memory.cursor.min(count);
            let place = |text: &str, cursor: usize| {
                let place = text.char_indices().nth(cursor);
                place.map_or(text.len(), |(place, _)| place)
            };
            let typed: String = (self.input.text.chars())
                .filter(|char| !char.is_control())
                .collect();
            text.insert_str(place(text, cursor), &typed);
            cursor += typed.chars().count();
            let count = text.chars().count();
            match self.input.key {
                Some(Key::Backspace) if cursor > 0 => {
                    cursor -= 1;
                    text.remove(place(text, cursor));
                }
                Some(Key::Delete) if cursor < count => {
                    text.remove(place(text, cursor));
                }
                Some(Key::Left) => cursor = cursor.saturating_sub(1),
                Some(Key::Right) => cursor = (cursor + 1).min(count),
                Some(Key::Home) => cursor = 0,
                Some(Key::End) => cursor = count,
                _ => {}
            }
            self.memory.cursor = cursor;
        }

        let radius = self.radius();
        self.fill(area, radius, self.theme.control);
        self.highlight(area, radius, response);
        let edge = match focused {
            true => self.theme.accent,
            false => self.theme.border,
        };
        self.outline(area, radius, edge);
        let place = Rect::new(area.x + 10.0, area.y, area.w - 20.0, area.h);
        let style = self.style(TEXT);
        let shown = match secret {
            true => "•".repeat(text.chars().count()),
            false => text.clone(),
        };
        if shown.is_empty() {
            self.text(place, Align::Left, self.dim(TEXT), hint);
        }
        // Show the end of a text that is too long, that's where one types.
        let mut start = shown.as_str();
        let mut hidden = 0;
        while !start.is_empty() && self.text_width(start, style) > place.w {
            let mut chars = start.chars();
            chars.next();
            start = chars.as_str();
            hidden += 1;
        }
        self.text(place, Align::Left, style, start);
        if focused {
            let before: String = (start.chars())
                .take(self.memory.cursor.saturating_sub(hidden))
                .collect();
            let x = place.x + self.text_width(&before, style);
            let line = Rect::new(x, area.middle().1 - 8.0, 1.0, 16.0);
            self.fill(line, 0.0, self.theme.text);
        }
        if old != *text {
            self.memory.again = true;
        }
        old != *text
    }

    /// Moves the cursor of the text field that is in use, counted in characters.
    pub fn place_cursor(&mut self, position: usize) {
        self.memory.cursor = position;
    }

    /// Everything until `end_scroll` can be scrolled. Returns where the content
    /// starts: at the top of the area or, after scrolling, above it.
    pub fn begin_scroll(&mut self, name: impl Hash, area: Rect) -> f32 {
        let id = id(name);
        let scroll = self.memory.scrolls.entry(id).or_default();
        if self.memory.mouse.is_some_and(|mouse| area.contains(mouse)) {
            let pixels = std::mem::take(&mut self.input.scroll);
            scroll.target += pixels;
            // The page stays below the fingers. Only a wheel needs smoothing.
            if !self.input.wheel {
                scroll.position += pixels;
            }
            if pixels != 0.0 {
                scroll.speed = 0.0;
                self.memory.last_scroll = Some(id);
            }
            self.memory.moving |= pixels != 0.0;
        }
        scroll.limit(area.h);
        self.memory.moving |= scroll.advance(self.seconds);
        // On whole pixels, or the text would look different all the time.
        let scale = self.canvas.scale;
        let start = area.y - (scroll.position * scale).round() / scale;

        let content = self.canvas.cut(area);
        let below = std::mem::replace(&mut self.canvas, content);
        self.below.push((id, area, start, below));
        start
    }

    /// `bottom` is where the content ends.
    pub fn end_scroll(&mut self, bottom: f32) {
        let Some((id, area, start, below)) = self.below.pop() else {
            return;
        };
        let content = std::mem::replace(&mut self.canvas, below);
        self.canvas.put(&content);

        let scroll = self.memory.scrolls.entry(id).or_default();
        let old = scroll.position;
        scroll.height = bottom - start;
        scroll.limit(area.h);
        let Scroll {
            position, height, ..
        } = *scroll;
        // The content got shorter.
        if position != old {
            self.memory.again = true;
        }
        let end = height - area.h;
        if end > 0.0 {
            let length = (area.h * area.h / height).max(24.0);
            let y = area.y + (area.h - length) * position / end;
            let bar = Rect::new(area.right() - 4.0, y, 3.0, length);
            self.fill(bar, 1.5, with_opacity(self.theme.text, 0.35));
        }
    }

    /// Scrolls so far that the part from `top` to `bottom` can be seen. The
    /// positions count from the start of the content.
    pub fn scroll_to(&mut self, name: impl Hash, area_height: f32, top: f32, bottom: f32) {
        let scroll = self.memory.scrolls.entry(id(name)).or_default();
        scroll.target = scroll.target.min(top).max(bottom - area_height).max(0.0);
    }

    /// For things that change in steps: how many steps the user scrolled.
    pub fn scrolled_steps(&mut self) -> i32 {
        let all = self.memory.step + std::mem::take(&mut self.input.scroll) / WHEEL_STEP;
        self.memory.step = all.fract();
        all.trunc() as i32
    }

    /// Something that is on or off, such as an open list.
    pub fn flag(&mut self, name: impl Hash) -> bool {
        self.memory.flags.get(&id(name)).copied().unwrap_or(false)
    }

    pub fn set_flag(&mut self, name: impl Hash, on: bool) {
        self.memory.flags.insert(id(name), on);
        self.memory.again = true;
    }

    /// A number from the last run, such as the height of something.
    pub fn memory_number(&self, name: impl Hash) -> f32 {
        self.memory.numbers.get(&id(name)).copied().unwrap_or(0.0)
    }

    pub fn remember_number(&mut self, name: impl Hash, number: f32) {
        if self.memory.numbers.insert(id(name), number) != Some(number) {
            self.memory.again = true;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;

    struct Test {
        painter: Painter,
        memory: Memory,
    }

    impl Test {
        fn new() -> Self {
            Test {
                painter: Painter {
                    fonts: Fonts::new("sans").unwrap(),
                    icons: Icons::new("hicolor"),
                },
                memory: Memory::default(),
            }
        }

        /// Runs `draw` with an input, then without one like a window does.
        fn run<T>(&mut self, input: Input, mut draw: impl FnMut(&mut Ui) -> T) -> T {
            let theme = Theme::new(&Config::default());
            let size = (200.0, 100.0);
            let mut ui = Ui::new(&mut self.painter, &mut self.memory, theme, input, size, 1.0);
            let result = draw(&mut ui);
            ui.finish();
            result
        }
    }

    fn press(button: Button) -> Input {
        Input {
            press: Some(button),
            ..Default::default()
        }
    }

    fn release(button: Button) -> Input {
        Input {
            release: Some(button),
            ..Default::default()
        }
    }

    #[test]
    fn a_click_is_press_and_release_on_the_same_button() {
        let mut test = Test::new();
        let draw = |ui: &mut Ui| {
            let a = ui.button("a", Rect::new(0.0, 0.0, 50.0, 20.0), "A", Kind::Normal);
            let b = ui.button("b", Rect::new(50.0, 0.0, 50.0, 20.0), "B", Kind::Normal);
            (a, b)
        };
        test.run(Input::default(), draw);
        test.memory.move_mouse(Some((10.0, 10.0)));
        assert_eq!(test.run(press(Button::Left), draw), (false, false));
        assert_eq!(test.run(release(Button::Left), draw), (true, false));
        // Moved away before the release.
        test.run(press(Button::Left), draw);
        test.memory.move_mouse(Some((60.0, 10.0)));
        assert_eq!(test.run(release(Button::Left), draw), (false, false));
        // The right button is no left click.
        test.run(press(Button::Right), draw);
        assert_eq!(test.run(release(Button::Right), draw), (false, false));
    }

    #[test]
    fn tab_goes_to_the_next_field() {
        let mut test = Test::new();
        let mut texts = [String::new(), String::new()];
        let mut type_into = |test: &mut Test, input: Input| {
            test.run(input, |ui| {
                for (index, text) in texts.iter_mut().enumerate() {
                    let area = Rect::new(0.0, index as f32 * 30.0, 100.0, 20.0);
                    ui.field(index, area, text, "", false, index == 0);
                }
            });
            texts.clone()
        };
        let typed = |text: &str| Input {
            text: text.into(),
            ..Default::default()
        };
        let tab = || Input {
            key: Some(Key::Tab),
            ..Default::default()
        };
        type_into(&mut test, typed("a"));
        type_into(&mut test, tab());
        assert_eq!(type_into(&mut test, typed("b")), ["a", "b"]);
        // After the last one comes the first one.
        type_into(&mut test, tab());
        type_into(&mut test, Input::default());
        assert_eq!(type_into(&mut test, typed("c")), ["ac", "b"]);
    }

    #[test]
    fn typing() {
        let mut test = Test::new();
        let mut text = String::new();
        let area = Rect::new(0.0, 0.0, 100.0, 30.0);
        let mut run = |typed: &str, key| {
            let input = Input {
                text: typed.into(),
                key,
                ..Default::default()
            };
            test.run(input, |ui| ui.field("f", area, &mut text, "", false, true));
            text.clone()
        };
        assert_eq!(run("žluť", None), "žluť");
        assert_eq!(run("", Some(Key::Left)), "žluť");
        assert_eq!(run("", Some(Key::Backspace)), "žlť");
        assert_eq!(run("u", None), "žluť");
        assert_eq!(run("", Some(Key::Delete)), "žlu");
        assert_eq!(run("", Some(Key::Delete)), "žlu");
        assert_eq!(run("", Some(Key::Home)), "žlu");
        assert_eq!(run("", Some(Key::Backspace)), "žlu");
    }

    #[test]
    fn dragging_is_no_click() {
        let mut test = Test::new();
        let area = Rect::new(0.0, 0.0, 50.0, 20.0);
        let draw = |ui: &mut Ui| ui.drag("d", area);
        test.run(Input::default(), draw);
        test.memory.move_mouse(Some((10.0, 10.0)));
        // A hand that shakes a little still clicks.
        test.run(press(Button::Left), draw);
        test.memory.move_mouse(Some((12.0, 11.0)));
        let drag = test.run(release(Button::Left), draw);
        assert!(drag.response.left() && drag.moved.is_none() && !drag.dropped);

        test.memory.move_mouse(Some((10.0, 10.0)));
        test.run(press(Button::Left), draw);
        test.memory.move_mouse(Some((150.0, 90.0)));
        assert_eq!(test.run(Input::default(), draw).moved, Some((140.0, 80.0)));
        // Also when it ends where it began.
        test.memory.move_mouse(Some((10.0, 10.0)));
        let drag = test.run(release(Button::Left), draw);
        assert!(drag.dropped && !drag.response.left());
        assert!(test.run(Input::default(), draw).moved.is_none());
    }

    #[test]
    fn a_finger_knows_what_it_moves() {
        let mut test = Test::new();
        let mut value = 0.0;
        test.run(Input::default(), |ui| {
            ui.slider("s", Rect::new(0.0, 0.0, 100.0, 20.0), &mut value);
            ui.drag("d", Rect::new(0.0, 20.0, 100.0, 20.0));
            let button = Rect::new(0.0, 40.0, 100.0, 20.0);
            ui.button("b", button, "B", Kind::Normal);
        });
        let mut carries = |y: f32| {
            test.memory.move_mouse(Some((10.0, y)));
            (test.memory.carries(true), test.memory.carries(false))
        };
        // The page can still be scrolled with a finger on a slider.
        assert_eq!(carries(10.0), (true, false));
        assert_eq!(carries(30.0), (true, true));
        assert_eq!(carries(50.0), (false, false));
        assert_eq!(carries(90.0), (false, false));
    }

    #[test]
    fn a_finger_gives_it_a_swing() {
        let mut test = Test::new();
        let area = Rect::new(0.0, 0.0, 200.0, 100.0);
        let draw = |ui: &mut Ui| {
            let start = ui.begin_scroll("s", area);
            ui.end_scroll(start + 5000.0);
            start
        };
        let wait = || std::thread::sleep(std::time::Duration::from_millis(5));
        test.memory.move_mouse(Some((10.0, 10.0)));
        test.run(Input::default(), draw);
        test.memory.scroll(50.0, false);
        assert_eq!(test.run(Input::default(), draw), -50.0);
        // A slow finger just stops.
        test.memory.keep_scrolling(50.0);
        wait();
        assert_eq!(test.run(Input::default(), draw), -50.0);

        test.memory.keep_scrolling(1000.0);
        wait();
        let first = test.run(Input::default(), draw);
        wait();
        let second = test.run(Input::default(), draw);
        assert!(second < first && first < -50.0 && test.memory.moving);
        // Touching it again holds it.
        test.memory.stop_scrolling();
        wait();
        assert_eq!(test.run(Input::default(), draw), second);
    }

    #[test]
    fn scrolling_stops_at_the_end() {
        let mut test = Test::new();
        let mut scroll = |by: f32| {
            let input = Input {
                scroll: by,
                ..Default::default()
            };
            let draw = |ui: &mut Ui| {
                let y = ui.begin_scroll("s", Rect::new(0.0, 0.0, 200.0, 100.0));
                ui.end_scroll(y + 250.0);
                y
            };
            test.memory.move_mouse(Some((5.0, 5.0)));
            test.run(input, draw);
            test.run(Input::default(), draw)
        };
        // How long the content is turns out when it is drawn for the first time.
        assert_eq!(scroll(0.0), 0.0);
        assert_eq!(scroll(40.0), -40.0);
        assert_eq!(scroll(1000.0), -150.0);
        assert_eq!(scroll(-1000.0), 0.0);
    }

    #[test]
    fn sliders_follow_the_mouse() {
        let mut test = Test::new();
        let mut value = 0.0;
        let area = Rect::new(0.0, 0.0, 118.0, 20.0);
        test.run(Input::default(), |ui| ui.slider("s", area, &mut value));
        test.memory.move_mouse(Some((59.0, 10.0)));
        assert!(test.run(press(Button::Left), |ui| ui.slider("s", area, &mut value)));
        assert_eq!(value, 0.5);
        test.memory.move_mouse(Some((500.0, 90.0)));
        test.run(Input::default(), |ui| ui.slider("s", area, &mut value));
        assert_eq!(value, 1.0);
    }

    #[test]
    fn scrolling() {
        let mut test = Test::new();
        let area = Rect::new(0.0, 0.0, 200.0, 100.0);
        let draw = |ui: &mut Ui| {
            let start = ui.begin_scroll("s", area);
            ui.end_scroll(start + 500.0);
            start
        };
        test.memory.move_mouse(Some((10.0, 10.0)));
        test.run(Input::default(), draw);
        assert!(!test.memory.moving);
        // Many small movements of a touchpad count at once, and right away.
        for _ in 0..10 {
            test.memory.scroll(5.0, false);
        }
        assert_eq!(test.run(Input::default(), draw), -50.0);
        // A wheel gets there in small steps.
        test.memory.scroll(60.0, true);
        let first = test.run(Input::default(), draw);
        assert!((-109.0..=-50.0).contains(&first) && test.memory.moving);
        let mut last = first;
        for _ in 0..200 {
            if !test.memory.moving {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            let now = test.run(Input::default(), draw);
            assert!(now <= last);
            last = now;
        }
        assert_eq!(last, -110.0);
        // Not beyond the ends.
        test.memory.scroll(9000.0, false);
        assert_eq!(test.run(Input::default(), draw), -400.0);
        test.memory.scroll(-9000.0, false);
        assert_eq!(test.run(Input::default(), draw), 0.0);
        // The mouse is somewhere else.
        test.memory.move_mouse(None);
        test.memory.scroll(50.0, false);
        assert_eq!(test.run(Input::default(), draw), 0.0);
    }

    #[test]
    fn steps() {
        let mut test = Test::new();
        let mut scroll = |pixels| {
            test.memory.scroll(pixels, false);
            test.run(Input::default(), |ui| ui.scrolled_steps())
        };
        assert_eq!(scroll(60.0), 1);
        assert_eq!([scroll(25.0), scroll(25.0), scroll(25.0)], [0, 0, 1]);
        assert_eq!(scroll(-135.0), -2);
    }
}
