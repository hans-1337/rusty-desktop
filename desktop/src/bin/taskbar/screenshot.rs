// SPDX-License-Identifier: GPL-3.0-only

//! Pictures of the screen.
//!
//! First, every screen is copied. The copies are shown above everything, so
//! nothing moves anymore while the user chooses an area, a window or a screen.
//! That part goes to the clipboard and into a file, and a notification with a
//! small picture of it appears.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    thread,
    time::Duration,
};

use chrono::Local;
use cosmic_client_toolkit::{
    cosmic_protocols::toplevel_info::v1::client::zcosmic_toplevel_handle_v1::State as WindowState,
    screencopy::{
        CaptureFrame, CaptureOptions, CaptureSession, CaptureSource, FailureReason, Formats, Frame,
        Rect as Damage, ScreencopyFrameData, ScreencopyHandler, ScreencopySessionData,
        ScreencopyState,
    },
    wayland_protocols::ext::workspace::v1::client::ext_workspace_handle_v1::State as Shown,
    workspace::{WorkspaceHandler, WorkspaceState},
};
use desktop::{
    apps::App,
    canvas::Rect,
    config::Screenshot as Settings,
    files,
    lang::t,
    modules::Module,
    system::notifications::{self, Action, Message, Notice, Stays},
    theme::with_opacity,
    ui::{Align, SMALL, TEXT, Ui},
};
use smithay_client_toolkit::{
    reexports::{
        calloop::{
            RegistrationToken,
            channel::{Event as ChannelEvent, channel},
            timer::{TimeoutAction, Timer},
        },
        client::{
            Connection, QueueHandle, WEnum,
            protocol::{
                wl_output::{Transform, WlOutput},
                wl_shm::Format,
            },
        },
    },
    seat::keyboard::Keysym,
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface},
    },
    shm::slot::{Buffer, SlotPool},
};
use tiny_skia::Pixmap;

use crate::{Taskbar, View};

/// The large picture in the notification.
const PREVIEW: (u32, u32) = (2 * 332, 2 * 170);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    #[default]
    Area,
    Window,
    Screen,
}

#[derive(Default)]
pub struct Screenshots {
    /// One above each screen, while the user chooses.
    pub windows: Vec<ShotWindow>,
    /// Those that the window manager is still working on.
    copies: Vec<Copying>,
    pub mode: Mode,
    /// Takes this at once, without asking.
    direct: Option<Mode>,
    timer: Option<RegistrationToken>,
    count: u32,
}

pub struct ShotWindow {
    pub output: WlOutput,
    pub layer: LayerSurface,
    pub view: View,
    /// In the pixels of the screen.
    picture: Pixmap,
    /// The same in the size of this window, and once more, but darker.
    bright: Option<Pixmap>,
    dark: Option<Pixmap>,
    /// Where windows are, the one that was used last comes first.
    areas: Vec<Rect>,
}

struct Copying {
    output: WlOutput,
    session: CaptureSession,
    pool: SlotPool,
    buffer: Option<(Buffer, Format)>,
    picture: Option<Pixmap>,
}

/// What came out of it, for the notification.
struct Saved {
    preview: Option<Pixmap>,
    file: Option<PathBuf>,
    problem: Option<String>,
}

impl Taskbar {
    /// With a mode, that is taken at once. Otherwise the user chooses.
    pub fn take_screenshot(&mut self, direct: Option<Mode>) {
        if !self.shots.windows.is_empty() || !self.shots.copies.is_empty() {
            return;
        }
        if let Some(timer) = self.shots.timer.take() {
            self.events.remove(timer);
        }
        self.shots.direct = direct;
        let outputs = match direct {
            Some(_) => self.active_output().into_iter().collect(),
            None => self.outputs.outputs().collect::<Vec<_>>(),
        };
        let options = match self.config.screenshot.pointer {
            true => CaptureOptions::PaintCursors,
            false => CaptureOptions::empty(),
        };
        for output in outputs {
            let source = CaptureSource::Output(output.clone());
            let data = ScreencopySessionData::default();
            let session =
                (self.screencopy.capturer()).create_session(&source, options, &self.qh, data);
            let pool = SlotPool::new(4096, &self.shm);
            match (session, pool) {
                (Ok(session), Ok(pool)) => self.shots.copies.push(Copying {
                    output,
                    session,
                    pool,
                    buffer: None,
                    picture: None,
                }),
                (Err(err), _) => return self.screenshot_failed(&err.to_string()),
                (_, Err(err)) => return self.screenshot_failed(&err.to_string()),
            }
        }
    }

    fn screenshot_failed(&mut self, why: &str) {
        self.shots.copies.clear();
        let text = t("Couldn't take the picture", "Snímek se nepovedl");
        eprintln!("{text}: {why}");
        self.tell_screenshot(Saved {
            preview: None,
            file: None,
            problem: Some(why.into()),
        });
    }

    /// Where the window in use is, or else the taskbar that was used last.
    fn active_output(&self) -> Option<WlOutput> {
        let mut windows = self.windows.toplevels();
        let active = windows.find(|window| window.state.contains(&WindowState::Activated));
        let output = active.and_then(|window| window.geometry.keys().next().cloned());
        let bar = self.bars.get(self.last_bar).or(self.bars.first());
        output.or(bar.map(|bar| bar.output.clone()))
    }

    /// The windows that can be seen on a screen.
    fn window_areas(&self, output: &WlOutput) -> Vec<Rect> {
        let mut found: Vec<(u64, Rect)> = (self.windows.toplevels())
            .filter(|window| !window.state.contains(&WindowState::Minimized))
            .filter(|window| {
                let shown = |handle| {
                    let workspace = self.workspaces.workspace_info(handle);
                    workspace.is_none_or(|workspace| workspace.state.contains(Shown::Active))
                };
                window.workspace.is_empty() || window.workspace.iter().any(shown)
            })
            .filter_map(|window| {
                let place = window.geometry.get(output)?;
                let [x, y, w, h] =
                    [place.x, place.y, place.width, place.height].map(|value| value as f32);
                let used = self.last_used.get(&window.foreign_toplevel);
                Some((used.copied().unwrap_or(0), Rect::new(x, y, w, h)))
            })
            .collect();
        found.sort_by_key(|(used, _)| std::cmp::Reverse(*used));
        found.into_iter().map(|(_, area)| area).collect()
    }

    /// All screens are copied, so the user can choose.
    fn open_screenshots(&mut self) {
        self.close_popup();
        for copy in std::mem::take(&mut self.shots.copies) {
            let Some(picture) = copy.picture else {
                continue;
            };
            let layer = self.create_layer(&copy.output, Layer::Overlay, "screenshot");
            layer.set_anchor(Anchor::all());
            layer.set_exclusive_zone(-1);
            // Also needed for the clipboard: only who has the keyboard may use it.
            layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
            layer.commit();
            let scale = self.scale_of(&copy.output) as f32;
            self.shots.windows.push(ShotWindow {
                areas: self.window_areas(&copy.output),
                output: copy.output,
                layer,
                view: View::new((0.0, 0.0), scale),
                picture,
                bright: None,
                dark: None,
            });
        }
    }

    pub fn close_screenshots(&mut self) {
        self.shots.windows.clear();
        self.shots.direct = None;
    }

    /// Now the clipboard can be used, so what was asked for can be taken.
    pub fn screenshot_has_keyboard(&mut self) {
        let (Some(mode), Some(window)) = (self.shots.direct, self.shots.windows.first()) else {
            return;
        };
        let area = match mode {
            Mode::Window => window.areas.first().copied(),
            _ => None,
        };
        self.finish_screenshot(0, area);
    }

    pub fn screenshot_key(&mut self, key: Keysym) {
        let mode = match key {
            Keysym::Escape => return self.close_screenshots(),
            Keysym::a | Keysym::A | Keysym::_1 | Keysym::plus => Mode::Area,
            Keysym::w | Keysym::W | Keysym::_2 | Keysym::ecaron => Mode::Window,
            Keysym::s | Keysym::S | Keysym::_3 | Keysym::scaron => Mode::Screen,
            Keysym::Tab => match self.shots.mode {
                Mode::Area => Mode::Window,
                Mode::Window => Mode::Screen,
                Mode::Screen => Mode::Area,
            },
            Keysym::Return | Keysym::KP_Enter => {
                // What is lit up at the moment.
                let mouse = |window: &ShotWindow| window.view.memory.mouse;
                let windows = &self.shots.windows;
                let index = windows.iter().position(|window| mouse(window).is_some());
                let index = index.unwrap_or(0);
                let window = &windows[index];
                let area = match (self.shots.mode, mouse(window)) {
                    (Mode::Window, Some(mouse)) => window_at(&window.areas, mouse),
                    (Mode::Window, None) => window.areas.first().copied(),
                    _ => None,
                };
                return self.finish_screenshot(index, area);
            }
            _ => return,
        };
        self.change_screenshot_mode(mode);
    }

    fn change_screenshot_mode(&mut self, mode: Mode) {
        self.shots.mode = mode;
        for window in &mut self.shots.windows {
            window.view.needs_draw = true;
        }
    }

    /// Menus and such can be opened in the meantime.
    fn wait_for_screenshot(&mut self, seconds: u64) {
        self.close_screenshots();
        let timer = Timer::from_duration(Duration::from_secs(seconds));
        let added = self.events.insert_source(timer, |_, _, taskbar| {
            taskbar.shots.timer = None;
            taskbar.take_screenshot(None);
            TimeoutAction::Drop
        });
        self.shots.timer = added.ok();
    }

    pub fn draw_screenshot(&mut self, ui: &mut Ui, index: usize) {
        let (width, height) = ui.size();
        let whole = Rect::new(0.0, 0.0, width, height);
        let scale = ui.scale();
        let pixels = |length: f32| ((length * scale).round() as u32).max(1);
        let size = (pixels(width), pixels(height));
        let mode = self.shots.mode;
        let direct = self.shots.direct.is_some();
        let Some(window) = self.shots.windows.get_mut(index) else {
            return;
        };
        window.fit(size);
        let (Some(bright), Some(dark)) = (&window.bright, &window.dark) else {
            return;
        };
        if direct {
            // It is only there for a moment.
            return ui.uncover(whole, bright);
        }
        let ground = ui.drag("ground", whole);
        let mouse = ui.memory.mouse;
        let dragged = ground.moved.zip(mouse).map(|((x, y), mouse)| {
            let (from_x, from_y) = (mouse.0 - x, mouse.1 - y);
            Rect::new(from_x.min(mouse.0), from_y.min(mouse.1), x.abs(), y.abs()).overlap(&whole)
        });
        let hovered = mouse.filter(|_| ground.response.hovered || ground.response.held);
        let chosen = match mode {
            Mode::Area => dragged,
            // Without a mouse, it is the window in use.
            Mode::Window if mouse.is_none() => window.areas.first().copied(),
            Mode::Window => hovered.and_then(|mouse| window_at(&window.areas, mouse)),
            Mode::Screen if mouse.is_none() && index == 0 => Some(whole),
            Mode::Screen => hovered.map(|_| whole),
        };
        ui.uncover(whole, dark);
        if let Some(area) = chosen.map(|area| area.overlap(&whole)) {
            ui.uncover(area, bright);
            ui.ring(area, 0.0, 1.5, ui.theme.accent);
            if mode == Mode::Area {
                // How large it gets, in the pixels of the picture.
                let zoom = window.picture.width() as f32 / width;
                let text = format!("{:.0} × {:.0}", area.w * zoom, area.h * zoom);
                let space = ui.text_width(&text, ui.style(SMALL)) + 16.0;
                let below = area.bottom() + 32.0 < height;
                let y = if below {
                    area.bottom() + 6.0
                } else {
                    area.bottom() - 28.0
                };
                let x = (area.right() - space).clamp(0.0, width - space);
                let label = Rect::new(x, y, space, 22.0);
                ui.fill(label, 5.0, with_opacity(ui.theme.background, 0.95));
                ui.text(label, Align::Center, ui.style(SMALL), &text);
            }
        }

        let done = match mode {
            Mode::Area => {
                ground.dropped && dragged.is_some_and(|area| area.w > 3.0 && area.h > 3.0)
            }
            _ => ground.response.left() && !ground.dropped,
        };
        if done {
            return self.finish_screenshot(index, chosen);
        }
        if ground.response.right() {
            return self.close_screenshots();
        }
        // It would only be in the way.
        if ground.moved.is_none() {
            self.draw_screenshot_bar(ui, width);
        }
    }

    fn draw_screenshot_bar(&mut self, ui: &mut Ui, width: f32) {
        let modes = [
            (Mode::Area, "crop", t("Area", "Oblast")),
            (Mode::Window, "window", t("Window", "Okno")),
            (Mode::Screen, "display", t("Screen", "Obrazovka")),
        ];
        let later = [(3, t("In 3 s", "Za 3 s")), (10, t("In 10 s", "Za 10 s"))];
        let space = |ui: &mut Ui, label: &str| ui.text_width(label, ui.style(TEXT)) + 24.0;
        let mut all = 8.0 + 40.0;
        for (_, _, label) in modes {
            all += space(ui, label) + 22.0 + 4.0;
        }
        for (_, label) in later {
            all += space(ui, label) + 4.0;
        }
        all += 26.0;
        let panel = Rect::new(((width - all) / 2.0).round().max(0.0), 18.0, all, 48.0);
        // Clicks between the buttons aren't meant for the picture.
        ui.touch("bar", panel);
        let corners = ui.theme.corners * 1.5;
        ui.fill(panel, corners, ui.theme.background);
        ui.outline(panel, corners, ui.theme.border);
        let radius = ui.radius();
        let mut x = panel.x + 7.0;
        let mut wanted = None;
        for (mode, icon, label) in modes {
            let area = Rect::new(x, panel.y + 7.0, space(ui, label) + 22.0, 34.0);
            x = area.right() + 4.0;
            let response = ui.touch(("mode", label), area);
            let selected = mode == self.shots.mode;
            if selected {
                ui.fill(area, radius, with_opacity(ui.theme.accent, 0.25));
                ui.outline(area, radius, with_opacity(ui.theme.accent, 0.6));
            }
            ui.highlight(area, radius, response);
            ui.icon(icon, (area.x + 19.0, area.middle().1), 16.0, ui.theme.text);
            let text = Rect::new(area.x + 34.0, area.y, area.w - 34.0, area.h);
            ui.text(text, Align::Left, ui.style(TEXT), label);
            if response.left() {
                wanted = Some(mode);
            }
        }
        let line = |x: f32| Rect::new(x + 4.0, panel.y + 13.0, 1.0, 22.0);
        ui.fill(line(x), 0.0, ui.theme.border);
        x += 13.0;
        let mut wait = None;
        for (seconds, label) in later {
            let area = Rect::new(x, panel.y + 7.0, space(ui, label), 34.0);
            x = area.right() + 4.0;
            let response = ui.touch(("later", seconds), area);
            ui.highlight(area, radius, response);
            ui.text(area, Align::Center, ui.style(TEXT), label);
            if response.left() {
                wait = Some(seconds);
            }
        }
        ui.fill(line(x), 0.0, ui.theme.border);
        let close = Rect::new(panel.right() - 41.0, panel.y + 7.0, 34.0, 34.0);
        if ui.icon_button("close screenshot", close, "close") {
            self.close_screenshots();
        } else if let Some(seconds) = wait {
            self.wait_for_screenshot(seconds);
        } else if let Some(mode) = wanted {
            self.change_screenshot_mode(mode);
        }
    }

    /// Without an area, the whole screen is taken.
    fn finish_screenshot(&mut self, index: usize, area: Option<Rect>) {
        if index >= self.shots.windows.len() {
            return;
        }
        let window = self.shots.windows.swap_remove(index);
        let picture = match area {
            Some(area) => {
                // Without asking the user, the picture can be ready before
                // the window over the screen has a size.
                let info = self.outputs.info(&window.output);
                let (width, height) = match info.and_then(|info| info.logical_size) {
                    Some((width, height)) => (width as f32, height as f32),
                    None => window.view.size,
                };
                let zoom = (
                    window.picture.width() as f32 / width.max(1.0),
                    window.picture.height() as f32 / height.max(1.0),
                );
                cut(&window.picture, area, zoom)
            }
            None => Some(window.picture.clone()),
        };
        let Some(picture) = picture else {
            return self.close_screenshots();
        };
        // The file and the clipboard get the same. Whoever needs it first waits
        // until it is ready.
        let picture = Arc::new(picture);
        let image: desktop::clipboard::Data = {
            let picture = picture.clone();
            Arc::new(LazyLock::new(Box::new(move || encode(&picture))))
        };
        (self.clipboard).copy_data(&self.qh, self.serial, vec![("image/png", image.clone())]);
        // This has to stay until the clipboard is ours.
        drop(window);
        self.close_screenshots();

        let settings = self.config.screenshot.clone();
        let (sender, finished) = channel();
        let added = (self.events).insert_source(finished, |event, _, taskbar| {
            if let ChannelEvent::Msg(saved) = event {
                taskbar.tell_screenshot(saved);
            }
        });
        if let Err(err) = added {
            eprintln!("The picture isn't saved: {err}");
            return;
        }
        thread::spawn(move || {
            let result = settings.save.then(|| save(&settings, &image));
            let (file, problem) = match result {
                Some(Ok(file)) => (Some(file), None),
                Some(Err(err)) => (None, Some(err.to_string())),
                None => (None, None),
            };
            let preview = shrink(&picture);
            sender.send(Saved {
                preview,
                file,
                problem,
            })
        });
    }

    fn tell_screenshot(&mut self, saved: Saved) {
        let title = match (&saved.preview, &saved.problem) {
            (None, _) => t("Couldn't take the picture", "Snímek se nepovedl"),
            (_, None) => t("Copied to the clipboard", "Zkopírováno do schránky"),
            _ => t("Only copied, not saved", "Jen zkopírováno, neuloženo"),
        };
        let name = saved.file.as_deref().map(files::file_name);
        let text = saved.problem.or(name).unwrap_or_default();
        if !self.is_built_in(Module::Notifications) || self.notices.taken {
            thread::spawn(move || notifications::send(title, &text));
            return;
        }
        let action = |key: &str, label: &str| Action {
            key: key.into(),
            label: label.into(),
        };
        let buttons = match &saved.file {
            Some(_) => vec![
                action("default", t("Open", "Otevřít")),
                action("folder", t("Folder", "Složka")),
                action("trash", t("Delete", "Smazat")),
            ],
            None => Vec::new(),
        };
        let mut app = App::unknown("rusty-screenshot");
        app.name = t("Screenshots", "Snímky obrazovky").into();
        app.icon = "applets-screenshooter".into();
        self.shots.count += 1;
        let notice = Notice {
            // Those of apps count up from one.
            id: u32::MAX - self.shots.count,
            app,
            title: title.into(),
            text,
            picture: saved.preview.map(Arc::new),
            large: true,
            file: saved.file,
            buttons,
            opens: true,
            urgent: false,
            passing: false,
            resident: false,
            stays: Stays::Usual,
            time: Local::now(),
            sender: String::new(),
        };
        self.notice_message(Message::New(Box::new(notice)));
    }
}

impl ShotWindow {
    /// Makes the pictures that are shown, once the size of the window is known.
    fn fit(&mut self, (width, height): (u32, u32)) {
        let fits = |picture: &Pixmap| (picture.width(), picture.height()) == (width, height);
        if self.bright.as_ref().is_some_and(fits) {
            return;
        }
        let bright = match fits(&self.picture) {
            true => Some(self.picture.clone()),
            false => desktop::icons::scaled(&self.picture, width, height),
        };
        let mut dark = bright.clone();
        if let Some(dark) = &mut dark {
            for byte in dark.data_mut() {
                *byte = (*byte as u16 * 140 / 255) as u8;
            }
            for pixel in dark.data_mut().chunks_exact_mut(4) {
                pixel[3] = 255;
            }
        }
        (self.bright, self.dark) = (bright, dark);
    }
}

fn window_at(areas: &[Rect], mouse: (f32, f32)) -> Option<Rect> {
    areas.iter().copied().find(|area| area.contains(mouse))
}

/// A part of a picture. `zoom` is how many pixels a unit of `area` has.
fn cut(picture: &Pixmap, area: Rect, zoom: (f32, f32)) -> Option<Pixmap> {
    let edge =
        |place: f32, zoom: f32, most: u32| ((place * zoom).round().max(0.0) as u32).min(most);
    let (width, height) = (picture.width(), picture.height());
    let (left, right) = (
        edge(area.x, zoom.0, width),
        edge(area.right(), zoom.0, width),
    );
    let (top, bottom) = (
        edge(area.y, zoom.1, height),
        edge(area.bottom(), zoom.1, height),
    );
    let mut part = Pixmap::new(right.checked_sub(left)?, bottom.checked_sub(top)?)?;
    let row = part.width() as usize * 4;
    for (index, to) in part.data_mut().chunks_exact_mut(row).enumerate() {
        let from = ((top as usize + index) * width as usize + left as usize) * 4;
        to.copy_from_slice(&picture.data()[from..from + row]);
    }
    Some(part)
}

/// As a PNG file. The screen isn't see-through, so three colors are enough.
fn encode(picture: &Pixmap) -> Vec<u8> {
    use image::{
        ExtendedColorType, ImageEncoder,
        codecs::png::{CompressionType, FilterType, PngEncoder},
    };
    let colors: Vec<u8> = (picture.data().chunks_exact(4))
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut file = Vec::new();
    let encoder =
        PngEncoder::new_with_quality(&mut file, CompressionType::Fast, FilterType::Adaptive);
    let (width, height) = (picture.width(), picture.height());
    if let Err(err) = encoder.write_image(&colors, width, height, ExtendedColorType::Rgb8) {
        eprintln!("Couldn't save the picture: {err}");
    }
    file
}

fn save(settings: &Settings, image: &[u8]) -> io::Result<PathBuf> {
    let folder = settings.folder();
    fs::create_dir_all(&folder)?;
    let name = Local::now().format("%Y-%m-%d %H.%M.%S").to_string();
    let name = format!("{} {name}", t("Screenshot", "Snímek"));
    let file = free_name(&folder, &name);
    fs::write(&file, image)?;
    Ok(file)
}

/// Two pictures can be taken in the same second.
fn free_name(folder: &Path, name: &str) -> PathBuf {
    let file = |number: u32| match number {
        1 => folder.join(format!("{name}.png")),
        _ => folder.join(format!("{name} ({number}).png")),
    };
    let free = (1..).map(file).find(|file| !file.exists());
    free.expect("some number is free")
}

fn shrink(picture: &Pixmap) -> Option<Pixmap> {
    let (width, height) = (picture.width() as f32, picture.height() as f32);
    let zoom = (PREVIEW.0 as f32 / width)
        .min(PREVIEW.1 as f32 / height)
        .min(1.0);
    // Half the size again and again, or thin lines would get lost.
    let mut small = picture.clone();
    while small.width() as f32 * 0.5 > width * zoom {
        small = halve(&small)?;
    }
    let size = |length: f32| ((length * zoom).round() as u32).max(1);
    desktop::icons::scaled(&small, size(width), size(height))
}

fn halve(picture: &Pixmap) -> Option<Pixmap> {
    let (width, height) = (picture.width(), picture.height());
    let mut half = Pixmap::new((width / 2).max(1), (height / 2).max(1))?;
    let from = picture.data();
    let columns = half.width();
    for (index, to) in half.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as u32 % columns * 2, index as u32 / columns * 2);
        let place = |x: u32, y: u32| {
            (y.min(height - 1) as usize * width as usize + x.min(width - 1) as usize) * 4
        };
        let places = [
            place(x, y),
            place(x + 1, y),
            place(x, y + 1),
            place(x + 1, y + 1),
        ];
        for (color, to) in to.iter_mut().enumerate() {
            let sum: u32 = places.iter().map(|place| from[place + color] as u32).sum();
            *to = (sum / 4) as u8;
        }
    }
    Some(half)
}

/// Makes a picture of what the window manager wrote into memory. A screen can be
/// mounted on its side, or upside down.
fn upright(
    data: &[u8],
    (width, height): (u32, u32),
    format: Format,
    turned: Transform,
) -> Option<Pixmap> {
    let sideways = matches!(
        turned,
        Transform::_90 | Transform::_270 | Transform::Flipped90 | Transform::Flipped270
    );
    let (w, h) = if sideways {
        (height, width)
    } else {
        (width, height)
    };
    let mut picture = Pixmap::new(w, h)?;
    let blue_first = matches!(format, Format::Xrgb8888 | Format::Argb8888);
    for (index, to) in picture.data_mut().chunks_exact_mut(4).enumerate() {
        let (x, y) = (index as u32 % w, index as u32 / w);
        // Where this point of the upright picture is in the memory.
        let (x, y) = match turned {
            Transform::_90 => (y, height - 1 - x),
            Transform::_180 => (width - 1 - x, height - 1 - y),
            Transform::_270 => (width - 1 - y, x),
            Transform::Flipped => (width - 1 - x, y),
            Transform::Flipped90 => (y, x),
            Transform::Flipped180 => (x, height - 1 - y),
            Transform::Flipped270 => (width - 1 - y, height - 1 - x),
            _ => (x, y),
        };
        let from = (y as usize * width as usize + x as usize) * 4;
        let color = data.get(from..from + 4)?;
        let (red, blue) = if blue_first { (2, 0) } else { (0, 2) };
        to.copy_from_slice(&[color[red], color[1], color[blue], 255]);
    }
    Some(picture)
}

impl ScreencopyHandler for Taskbar {
    fn screencopy_state(&mut self) -> &mut ScreencopyState {
        &mut self.screencopy
    }

    /// The window manager told how large the picture gets.
    fn init_done(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        session: &CaptureSession,
        formats: &Formats,
    ) {
        let mut copies = self.shots.copies.iter_mut();
        let copy = copies.find(|copy| copy.session == *session && copy.buffer.is_none());
        let Some(copy) = copy else {
            return;
        };
        let known = [
            Format::Xrgb8888,
            Format::Argb8888,
            Format::Xbgr8888,
            Format::Abgr8888,
        ];
        let format = known
            .into_iter()
            .find(|format| formats.shm_formats.contains(format));
        let (width, height) = formats.buffer_size;
        let Some(format) = format else {
            return self.screenshot_failed("unknown colors");
        };
        let (w, h) = (width as i32, height as i32);
        match copy.pool.create_buffer(w, h, w * 4, format) {
            Ok((buffer, _)) => {
                let all = Damage {
                    x: 0,
                    y: 0,
                    width: w,
                    height: h,
                };
                let data = ScreencopyFrameData::default();
                (copy.session).capture(buffer.wl_buffer(), &[all], qh, data);
                copy.buffer = Some((buffer, format));
            }
            Err(err) => self.screenshot_failed(&err.to_string()),
        }
    }

    fn ready(&mut self, _: &Connection, _: &QueueHandle<Self>, frame: &CaptureFrame, info: Frame) {
        let session = frame.session::<ScreencopyFrameData>();
        let mut copies = self.shots.copies.iter_mut();
        let Some(copy) = copies.find(|copy| Some(&copy.session) == session.as_ref()) else {
            return;
        };
        if let Some((buffer, format)) = &copy.buffer {
            let size = (buffer.stride() as u32 / 4, buffer.height() as u32);
            let turned = match info.transform {
                WEnum::Value(turned) => turned,
                WEnum::Unknown(_) => Transform::Normal,
            };
            let format = *format;
            let data = copy.pool.canvas(buffer);
            copy.picture = data.and_then(|data| upright(data, size, format, turned));
        }
        if copy.picture.is_none() {
            return self.screenshot_failed("no picture");
        }
        if self.shots.copies.iter().all(|copy| copy.picture.is_some()) {
            self.open_screenshots();
        }
    }

    fn failed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &CaptureFrame,
        reason: WEnum<FailureReason>,
    ) {
        self.screenshot_failed(&format!("{reason:?}"));
    }

    /// The screen was unplugged.
    fn stopped(&mut self, _: &Connection, _: &QueueHandle<Self>, session: &CaptureSession) {
        self.shots.copies.retain(|copy| copy.session != *session);
    }
}

impl WorkspaceHandler for Taskbar {
    fn workspace_state(&mut self) -> &mut WorkspaceState {
        &mut self.workspaces
    }

    fn done(&mut self) {}
}

cosmic_client_toolkit::delegate_screencopy!(Taskbar);
cosmic_client_toolkit::delegate_workspace!(Taskbar);

#[cfg(test)]
mod tests {
    use super::*;

    /// Two rows of three pixels: 1 2 3, 4 5 6. Red is the number.
    fn sample() -> Pixmap {
        let mut picture = Pixmap::new(3, 2).unwrap();
        for (index, pixel) in picture.data_mut().chunks_exact_mut(4).enumerate() {
            pixel.copy_from_slice(&[index as u8 + 1, 0, 9, 255]);
        }
        picture
    }

    fn reds(picture: &Pixmap) -> Vec<u8> {
        picture
            .data()
            .chunks_exact(4)
            .map(|pixel| pixel[0])
            .collect()
    }

    #[test]
    fn turned_screens() {
        // What is in the memory of a turned screen, which shows 1 2 3, 4 5 6.
        let cases = [
            (Transform::Normal, (3, 2), [1, 2, 3, 4, 5, 6]),
            (Transform::_90, (2, 3), [3, 6, 2, 5, 1, 4]),
            (Transform::_180, (3, 2), [6, 5, 4, 3, 2, 1]),
            (Transform::_270, (2, 3), [4, 1, 5, 2, 6, 3]),
            (Transform::Flipped, (3, 2), [3, 2, 1, 6, 5, 4]),
            (Transform::Flipped180, (3, 2), [4, 5, 6, 1, 2, 3]),
        ];
        for (turned, size, reds_in_memory) in cases {
            let memory: Vec<u8> = (reds_in_memory.iter())
                .flat_map(|red| [9, 0, *red, 0])
                .collect();
            let picture = upright(&memory, size, Format::Xrgb8888, turned).unwrap();
            assert_eq!(picture, sample(), "{turned:?}");
        }
    }

    #[test]
    fn cutting_a_part_out() {
        let picture = sample();
        let part = cut(&picture, Rect::new(1.0, 0.0, 9.0, 9.0), (1.0, 1.0)).unwrap();
        assert_eq!((part.width(), reds(&part)), (2, vec![2, 3, 5, 6]));
        // On a screen with two pixels per unit.
        let part = cut(&picture, Rect::new(0.5, 0.5, 0.5, 0.5), (2.0, 2.0)).unwrap();
        assert_eq!(reds(&part), [5]);
        assert!(cut(&picture, Rect::new(1.0, 1.0, 0.0, 0.0), (1.0, 1.0)).is_none());
        let file = image::load_from_memory(&encode(&picture))
            .unwrap()
            .to_rgba8();
        assert_eq!(file.as_raw(), picture.data());
    }

    #[test]
    fn previews_fit() {
        let large = Pixmap::new(3840, 2160).unwrap();
        let small = shrink(&large).unwrap();
        assert_eq!((small.width(), small.height()), (604, 340));
        let small = shrink(&sample()).unwrap();
        assert_eq!((small.width(), small.height()), (3, 2));
    }

    #[test]
    fn names_are_free() {
        let folder = std::env::temp_dir().join(format!("shots-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(free_name(&folder, "a"), folder.join("a.png"));
        fs::write(folder.join("a.png"), "").unwrap();
        assert_eq!(free_name(&folder, "a"), folder.join("a (2).png"));
        fs::remove_dir_all(folder).unwrap();
    }
}
