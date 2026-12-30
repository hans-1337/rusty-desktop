// SPDX-License-Identifier: GPL-3.0-only

//! The taskbar, the Start menu and the wallpaper.
//!
//! - `bar.rs`: draws the bar
//! - `buttons.rs`: which app buttons there are and what a click does
//! - `start.rs`: the Start menu
//! - `popups.rs`: the other small windows, such as volume or calendar
//! - `desktop_icons.rs`: the files and folders on the desktop
//! - `icon_screens.rs`: the same on many monitors, and dragging between them
//! - `screens.rs`: which monitor is the main one
//! - `desktop_menu.rs`: the menu of a right click on the desktop
//! - `trust.rs`: asks before a file on the desktop starts something
//! - `widgets.rs`: clocks and such on the wallpaper
//! - `copied.rs`: what was copied before, for Super+V
//! - `osd.rs`: shows the volume and such while it changes
//! - `screenshot.rs`: pictures of the screen
//! - `notices.rs`: notifications from apps
//! - `updates.rs`: tells when there is a newer version of the desktop
//! - `programs.rs`: runs other programs that replace a part of the desktop
//! - `wallpaper.rs`: the picture behind all windows
//! - `moving.rs`: the same for wallpapers that move
//! - `commands.rs`: commands for keyboard shortcuts, like `taskbar volume-up`
//! - `handlers.rs`: receives messages from the window manager (over Wayland)
//! - this file: keeps everything together
//!
//! Nothing runs while nothing changes: it is only drawn again after a change of
//! the windows, the mouse, the time or the computer's status.

mod bar;
mod buttons;
mod commands;
mod copied;
mod copying;
mod desktop_icons;
mod desktop_menu;
mod handlers;
mod icon_screens;
mod idle;
mod moving;
mod notices;
mod osd;
mod overview;
mod popups;
mod programs;
mod screens;
mod screenshot;
mod start;
mod trust;
mod updates;
mod wallpaper;
mod widgets;

use std::{collections::HashMap, os::fd::OwnedFd, thread, time::Duration};

use anyhow::{Context, Result};
use chrono::Utc;
use cosmic_client_toolkit::{
    cosmic_protocols::{
        keyboard_layout::v1::client::zcosmic_keyboard_layout_v1::ZcosmicKeyboardLayoutV1,
        toplevel_info::v1::client::zcosmic_toplevel_handle_v1::{
            State as WindowState, ZcosmicToplevelHandleV1 as WindowHandle,
        },
    },
    keyboard_layout::KeyboardLayoutState,
    screencopy::ScreencopyState,
    toplevel_info::ToplevelInfoState,
    toplevel_management::ToplevelManagerState,
    wayland_protocols::ext::foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1 as WindowId,
    workspace::WorkspaceState,
};
use desktop::{
    apps::{self, App},
    canvas::{Fonts, Rect},
    clipboard::Clipboard,
    config::{self, Config, Edge, Item, StartPlace, Visibility, Zone},
    cosmic, handle_clipboard,
    icons::Icons,
    lang, live,
    modules::Module,
    panels::{BluetoothState, NetworkState},
    system::{Event, Status, System, audio::Which, locale},
    theme::Theme,
    touch::Touch,
    ui::{Input, Memory, Painter, Ui},
    updates::Version,
    wayland::{show, watch_config},
};
use rustix::io::Errno;
use rustix::time::{
    Itimerspec, TimerfdClockId, TimerfdFlags, TimerfdTimerFlags, Timespec, timerfd_create,
    timerfd_settime,
};
use smithay_client_toolkit::{
    activation::ActivationState,
    compositor::{CompositorState, Region},
    output::OutputState,
    reexports::{
        calloop::{
            EventLoop, Interest, LoopHandle, Mode, PostAction,
            channel::{Event as ChannelEvent, Sender, channel},
            generic::Generic,
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_keyboard::WlKeyboard, wl_output::WlOutput, wl_pointer::WlPointer,
                wl_seat::WlSeat, wl_surface::WlSurface,
            },
        },
        protocols::{
            wp::{
                cursor_shape::v1::client::wp_cursor_shape_device_v1::WpCursorShapeDeviceV1,
                viewporter::client::wp_viewporter::WpViewporter,
            },
            xdg::shell::client::xdg_positioner::{Anchor as Corner, ConstraintAdjustment, Gravity},
        },
    },
    registry::RegistryState,
    seat::{SeatState, pointer::cursor_shape::CursorShapeManager},
    shell::{
        WaylandSurface,
        wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface},
        xdg::{XdgPositioner, XdgShell, popup::Popup as PopupSurface},
    },
    shm::{Shm, slot::SlotPool},
};
use tiny_skia::Pixmap;

use crate::{
    buttons::{Button, Click, Window, buttons},
    copied::Copied,
    desktop_icons::DesktopIcons,
    idle::Idle,
    moving::Moving,
    notices::{NoticeWindow, Notices},
    osd::{Change, Osd},
    overview::Overview,
    popups::{Popup, Side},
    programs::Programs,
    screenshot::{Mode as Shot, Screenshots},
    start::StartMenu,
    widgets::Widgets,
};

/// Between the bar and its pop-ups, and between those and the screen's edge.
const POPUP_GAP: f32 = 8.0;

fn main() -> Result<()> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    if let Some(command) = arguments.first() {
        return commands::run(command, &arguments[1..]);
    }

    let connection = Connection::connect_to_env().context("No Wayland desktop is running")?;
    let (globals, queue) = registry_queue_init::<Taskbar>(&connection)?;
    let qh = queue.handle();
    let registry = RegistryState::new(&globals);
    let mut events = EventLoop::<Taskbar>::try_new()?;
    let handle = events.handle();

    let config = Config::load();
    lang::set(config.language);
    cosmic::apply(&config);
    let (system, system_events) = System::start(true);
    let (pictures, finished_pictures) = channel();
    let (programs, ended_programs) = channel();
    let (frames, finished_frames) = channel();
    let (arrived, copied_texts) = channel();

    let shm = Shm::bind(&globals, &qh)?;
    let mut taskbar = Taskbar {
        compositor: CompositorState::bind(&globals, &qh)?,
        layer_shell: LayerShell::bind(&globals, &qh)
            .context("This desktop has no support for taskbars (layer shell)")?,
        xdg_shell: XdgShell::bind(&globals, &qh)?,
        windows: ToplevelInfoState::try_new(&registry, &qh)
            .context("This desktop doesn't tell which windows are open")?,
        window_manager: ToplevelManagerState::try_new(&registry, &qh)
            .context("This desktop doesn't let other programs manage windows")?,
        layout_state: KeyboardLayoutState::new(&registry, &qh),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        activation: ActivationState::bind(&globals, &qh).ok(),
        viewporter: globals.bind(&qh, 1..=1, ()).ok(),
        screencopy: ScreencopyState::new(&globals, &qh),
        workspaces: WorkspaceState::new(&registry, &qh),
        shots: Screenshots::default(),
        overview: Overview::default(),
        low_batteries: Vec::new(),
        update: None,
        clipboard: Clipboard::new(&globals, &qh),
        copied: Copied::new(&globals, &qh, arrived),
        evening: None,
        pool: SlotPool::new(4096, &shm)?,
        shm,
        registry,
        qh: qh.clone(),
        events: handle.clone(),
        painter: Some(Painter {
            fonts: Fonts::new(&config.look.font)?,
            icons: Icons::new(&config.look.icon_theme),
        }),
        bars: Vec::new(),
        wallpapers: Vec::new(),
        icons: DesktopIcons::new(),
        pictures,
        frames,
        moving_count: 0,
        moving_minute: 0,
        widgets: Widgets::default(),
        osd: Osd::default(),
        popup: None,
        flyout: None,
        notice_window: None,
        mouse: None,
        touch: Touch::default(),
        keyboard: None,
        seat: None,
        serial: 0,
        control: false,
        shift: false,
        last_bar: 0,
        apps: HashMap::new(),
        app_of_window: HashMap::new(),
        pinned: Vec::new(),
        last_used: HashMap::new(),
        use_count: 0,
        buttons: Vec::new(),
        button_areas: Vec::new(),
        windows_changed: true,
        status: Status::default(),
        system,
        network: NetworkState::default(),
        bluetooth: BluetoothState::default(),
        hidden_windows: Vec::new(),
        start: StartMenu::default(),
        months: 0,
        layout: 0,
        layout_names: locale::keyboard_layouts(),
        wanted_menu: None,
        notices: Notices::default(),
        bell: Rect::default(),
        programs: Programs::new(programs),
        idle: Idle::new(&globals, &qh),
        config,
    };
    taskbar.status.feedback = taskbar.config.feedback.clone();
    taskbar.find_pinned();

    WaylandSource::new(connection, queue)
        .insert(events.handle())
        .map_err(|err| err.error)?;

    // This kind of timer follows the computer's clock, also after a sleep.
    let timer = timerfd_create(
        TimerfdClockId::Realtime,
        TimerfdFlags::CLOEXEC | TimerfdFlags::NONBLOCK,
    )?;
    taskbar.update_clock(&timer)?;
    let timer = Generic::new(timer, Interest::READ, Mode::Level);
    handle
        .insert_source(timer, |_, timer, taskbar| {
            // Setting it again also clears the event.
            taskbar.update_clock(timer)?;
            Ok(PostAction::Continue)
        })
        .map_err(|err| err.error)?;

    handle
        .insert_source(system_events, |event, _, taskbar| {
            if let ChannelEvent::Msg(event) = event {
                taskbar.system_event(event);
            }
        })
        .map_err(|err| err.error)?;
    handle
        .insert_source(finished_pictures, |event, _, taskbar| {
            if let ChannelEvent::Msg((key, picture)) = event {
                taskbar.show_wallpaper(&key, &picture);
            }
        })
        .map_err(|err| err.error)?;
    handle
        .insert_source(finished_frames, |event, _, taskbar| {
            if let ChannelEvent::Msg((id, frame)) = event {
                taskbar.frame_ready(id, frame);
            }
        })
        .map_err(|err| err.error)?;
    handle
        .insert_source(copied_texts, |event, _, taskbar| {
            if let ChannelEvent::Msg(text) = event {
                taskbar.text_copied(text);
            }
        })
        .map_err(|err| err.error)?;
    handle
        .insert_source(ended_programs, |event, _, taskbar| {
            if let ChannelEvent::Msg(ended) = event {
                taskbar.program_ended(ended);
            }
        })
        .map_err(|err| err.error)?;
    if let Err(err) = watch_config(&handle, Taskbar::read_config) {
        eprintln!("Changes of the settings need a restart: {err}");
    }
    taskbar.watch_desktop();
    if taskbar.config.updates.look_at_startup {
        updates::look(&handle)?;
    }
    if let Err(err) = commands::listen(&handle) {
        eprintln!("Keyboard shortcuts for the taskbar won't work: {err}");
    }

    taskbar.update_programs();

    // Runs until the desktop closes.
    let result = events.run(None, &mut taskbar, Taskbar::refresh);
    taskbar.programs.stop_all();
    commands::stop_listening();
    Ok(result?)
}

pub struct Taskbar {
    registry: RegistryState,
    compositor: CompositorState,
    layer_shell: LayerShell,
    xdg_shell: XdgShell,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    cursor_shapes: Option<CursorShapeManager>,
    activation: Option<ActivationState>,
    viewporter: Option<WpViewporter>,
    screencopy: ScreencopyState,
    workspaces: WorkspaceState,
    shots: Screenshots,
    overview: Overview,
    /// Those that the user was warned about.
    low_batteries: Vec<usize>,
    /// A newer version of the desktop, if there is one.
    update: Option<Version>,
    clipboard: Clipboard,
    copied: Copied,
    /// Whether it was evening the last time we looked, see `check_evening`.
    evening: Option<bool>,
    windows: ToplevelInfoState,
    window_manager: ToplevelManagerState,
    layout_state: KeyboardLayoutState,
    qh: QueueHandle<Self>,
    events: LoopHandle<'static, Self>,
    /// It is only taken out while something is drawn.
    painter: Option<Painter>,

    /// One for each screen, the same goes for the wallpapers.
    bars: Vec<Bar>,
    wallpapers: Vec<Wallpaper>,
    icons: DesktopIcons,
    pictures: Sender<(String, Pixmap)>,
    /// The same for wallpapers that move, see `moving.rs`.
    frames: Sender<(u64, live::Frame)>,
    moving_count: u64,
    /// When those that stand still were drawn last, in minutes.
    moving_minute: i64,
    widgets: Widgets,
    osd: Osd,
    popup: Option<OpenPopup>,
    /// Belongs to the pop-up and opens next to it.
    flyout: Option<OpenPopup>,
    /// Only while there is a notification on the screen.
    notice_window: Option<NoticeWindow>,

    mouse: Option<Mouse>,
    touch: Touch,
    keyboard: Option<Keyboard>,
    seat: Option<WlSeat>,
    /// The number of the last click or key.
    serial: u32,
    /// The Ctrl key is down.
    control: bool,
    shift: bool,
    /// The bar that the mouse was on last.
    last_bar: usize,

    /// The known apps, by `App::id`.
    apps: HashMap<String, App>,
    /// The `App::id` for the name a window gives its app.
    app_of_window: HashMap<String, String>,
    pinned: Vec<String>,
    /// Counts up with each switch to another window.
    use_count: u64,
    last_used: HashMap<WindowId, u64>,
    buttons: Vec<Button<WindowId>>,
    button_areas: Vec<Rect>,
    windows_changed: bool,

    config: Config,
    status: Status,
    system: System,
    network: NetworkState,
    bluetooth: BluetoothState,
    /// The windows that the button "Show desktop" hid.
    hidden_windows: Vec<WindowId>,
    start: StartMenu,
    /// The month in the calendar, counted from the current one.
    months: i32,
    /// The keyboard layout in use, its position in the settings.
    layout: u32,
    layout_names: Vec<(String, String)>,
    /// The menu of a background app that should open when the app sends it.
    wanted_menu: Option<(String, usize, Rect)>,
    notices: Notices,
    /// Where the bell is on the bar.
    bell: Rect,
    programs: Programs,
    idle: Idle,
}

/// Something on the screen that is drawn with `Ui`.
struct View {
    memory: Memory,
    /// Zero until the window manager tells us.
    size: (f32, f32),
    scale: f32,
    /// Everything in it is this much larger, for widgets.
    zoom: f32,
    needs_draw: bool,
    /// Drawn, but not on the screen yet.
    picture: Option<Pixmap>,
    /// The screen isn't ready for another picture yet.
    waiting: bool,
}

struct Bar {
    output: WlOutput,
    layer: LayerSurface,
    view: View,
    /// The part that reacts to the mouse, see `Taskbar::draw_bar`.
    panel: Rect,
    hidden: bool,
    /// It hides soon, unless the mouse comes back.
    leaving: bool,
    /// In front of a window that fills the screen, while a pop-up is open.
    in_front: bool,
}

struct Wallpaper {
    output: WlOutput,
    layer: LayerSurface,
    size: (u32, u32),
    scale: u32,
    /// Names what is on the screen, see `Taskbar::update_wallpapers`.
    key: String,
    moving: Option<Moving>,
}

struct OpenPopup {
    kind: Popup,
    bar: usize,
    side: Side,
    surface: PopupSurface,
    view: View,
    /// The part of the surface that isn't see-through.
    panel: Rect,
}

struct Mouse {
    pointer: WlPointer,
    cursor: Option<WpCursorShapeDeviceV1>,
}

struct Keyboard {
    keyboard: WlKeyboard,
    layout: Option<ZcosmicKeyboardLayoutV1>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Bar(usize),
    Popup,
    Flyout,
    Notices,
    /// The icons on one of the monitors.
    Icons(usize),
    Osd,
    Widget(usize),
    Shot(usize),
    Overview,
}

/// What a pop-up belongs to.
enum Parent<'a> {
    Layer(&'a LayerSurface),
    Popup(&'a PopupSurface),
}

impl View {
    fn new(size: (f32, f32), scale: f32) -> Self {
        View {
            memory: Memory::default(),
            size,
            scale,
            zoom: 1.0,
            needs_draw: true,
            picture: None,
            waiting: false,
        }
    }

    /// Puts what was drawn on the screen, if that is ready. Tells whether it did.
    fn show(&mut self, pool: &mut SlotPool, qh: &QueueHandle<Taskbar>, on: &WlSurface) -> bool {
        if self.waiting {
            return false;
        }
        let Some(picture) = self.picture.take() else {
            return false;
        };
        self.waiting = show(pool, qh, on, &picture, self.scale);
        self.needs_draw |= self.memory.moving;
        true
    }
}

impl Taskbar {
    /// Called after every batch of events.
    fn refresh(&mut self) {
        if std::mem::take(&mut self.windows_changed) {
            self.update_buttons();
            self.overview_changed();
        }
        self.update_icons();
        self.update_widgets();
        self.hide_bars();
        let targets = (0..self.bars.len()).map(Target::Bar).chain([
            Target::Popup,
            Target::Flyout,
            Target::Notices,
            Target::Osd,
            Target::Overview,
        ]);
        let widgets = (0..self.widgets.windows.len()).map(Target::Widget);
        let shots = (0..self.shots.windows.len()).map(Target::Shot);
        let icons = (0..self.icons.windows.len()).map(Target::Icons);
        let targets = targets.chain(icons).chain(widgets).chain(shots);
        for target in targets {
            let ready = |view: &mut View| view.needs_draw && !view.waiting;
            if self.view(target).is_some_and(ready) {
                self.run(target, Input::default());
            }
        }
        self.show();
    }

    fn redraw_all(&mut self) {
        for bar in &mut self.bars {
            bar.view.needs_draw = true;
        }
        for popup in [&mut self.popup, &mut self.flyout].into_iter().flatten() {
            popup.view.needs_draw = true;
        }
        if let Some(window) = &mut self.notice_window {
            window.view.needs_draw = true;
        }
        for window in &mut self.icons.windows {
            window.view.needs_draw = true;
        }
        for window in &mut self.widgets.windows {
            window.view.needs_draw = true;
        }
    }

    fn view(&mut self, target: Target) -> Option<&mut View> {
        (self.any_view(target)).filter(|view| view.size.0 > 0.0)
    }

    /// Also one that has no size yet.
    fn any_view(&mut self, target: Target) -> Option<&mut View> {
        match target {
            Target::Bar(index) => Some(&mut self.bars.get_mut(index)?.view),
            Target::Popup => Some(&mut self.popup.as_mut()?.view),
            Target::Flyout => Some(&mut self.flyout.as_mut()?.view),
            Target::Notices => Some(&mut self.notice_window.as_mut()?.view),
            Target::Icons(index) => Some(&mut self.icons.windows.get_mut(index)?.view),
            Target::Osd => Some(&mut self.osd.window.as_mut()?.view),
            Target::Widget(index) => Some(&mut self.widgets.windows.get_mut(index)?.view),
            Target::Shot(index) => Some(&mut self.shots.windows.get_mut(index)?.view),
            Target::Overview => Some(&mut self.overview.window.as_mut()?.view),
        }
    }

    /// Draws a bar or the pop-up, and does what the user wants with it.
    fn run(&mut self, target: Target, mut input: Input) {
        // Usually once, or twice when the first run changed something.
        for _ in 0..6 {
            let Some(view) = self.view(target) else {
                return;
            };
            view.needs_draw = false;
            let zoom = view.zoom;
            let size = (view.size.0 / zoom, view.size.1 / zoom);
            let scale = view.scale * zoom;
            let mut memory = std::mem::take(&mut view.memory);
            let Some(mut painter) = self.painter.take() else {
                return;
            };
            let theme = Theme::new(&self.config);
            // Not the pop-up itself: a copy would keep it on the screen.
            let popup = self.popup_at(target).map(|popup| {
                let surface = popup.surface.wl_surface().clone();
                (surface, popup.kind.clone(), popup.side)
            });

            let mut ui = Ui::new(
                &mut painter,
                &mut memory,
                theme,
                std::mem::take(&mut input),
                size,
                scale,
            );
            let mut panel = Rect::default();
            match (target, &popup) {
                (Target::Bar(index), _) => panel = self.draw_bar(&mut ui, index),
                (Target::Popup | Target::Flyout, Some((_, kind, side))) => {
                    panel = self.draw_popup(&mut ui, kind, *side);
                }
                (Target::Popup | Target::Flyout, None) => {}
                (Target::Notices, _) => panel = self.draw_notices(&mut ui),
                (Target::Icons(index), _) => self.draw_icons(&mut ui, index),
                (Target::Osd, _) => self.draw_osd(&mut ui),
                (Target::Widget(index), _) => self.draw_widget(&mut ui, index),
                (Target::Shot(index), _) => self.draw_screenshot(&mut ui, index),
                (Target::Overview, _) => self.draw_overview(&mut ui),
            }
            let picture = ui.finish();
            self.painter = Some(painter);

            // A click may have closed the pop-up, or opened another one.
            let now = self.popup_at(target);
            if now.map(|popup| popup.surface.wl_surface())
                != popup.as_ref().map(|(surface, ..)| surface)
            {
                return;
            }
            let Some(view) = self.view(target) else {
                return;
            };
            let again = memory.again;
            view.memory = memory;
            view.picture = Some(picture);
            self.set_panel(target, panel);
            if !again {
                return;
            }
        }
    }

    fn popup_at(&self, target: Target) -> Option<&OpenPopup> {
        match target {
            Target::Popup => self.popup.as_ref(),
            Target::Flyout => self.flyout.as_ref(),
            _ => None,
        }
    }

    /// Clicks next to the panel should go to the windows below.
    fn set_panel(&mut self, target: Target, panel: Rect) {
        let (old, surface) = match target {
            Target::Bar(index) => {
                let bar = &mut self.bars[index];
                (&mut bar.panel, bar.layer.wl_surface())
            }
            Target::Popup | Target::Flyout => {
                let popup = match target {
                    Target::Popup => &mut self.popup,
                    _ => &mut self.flyout,
                };
                match popup {
                    Some(popup) => (&mut popup.panel, popup.surface.wl_surface()),
                    None => return,
                }
            }
            Target::Notices => match &mut self.notice_window {
                Some(window) => (&mut window.panel, window.layer.wl_surface()),
                None => return,
            },
            // All of it reacts, also between the icons.
            Target::Icons(_)
            | Target::Osd
            | Target::Widget(_)
            | Target::Shot(_)
            | Target::Overview => return,
        };
        if *old == panel {
            return;
        }
        *old = panel;
        if let Ok(region) = Region::new(&self.compositor) {
            let [x, y, w, h] = [panel.x, panel.y, panel.w, panel.h].map(|value| value as i32);
            region.add(x, y, w, h);
            surface.set_input_region(Some(region.wl_region()));
        }
    }

    /// Puts what was drawn on the screen.
    fn show(&mut self) {
        for index in 0..self.bars.len() {
            let bar = &mut self.bars[index];
            let surface = bar.layer.wl_surface();
            if bar.view.show(&mut self.pool, &self.qh, surface) {
                self.tell_button_areas(index);
            }
        }
        for popup in [&mut self.popup, &mut self.flyout].into_iter().flatten() {
            let surface = popup.surface.wl_surface();
            popup.view.show(&mut self.pool, &self.qh, surface);
        }
        if let Some(window) = &mut self.notice_window {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
        for window in &mut self.icons.windows {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
        if let Some(window) = &mut self.osd.window {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
        for window in &mut self.widgets.windows {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
        for window in &mut self.shots.windows {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
        if let Some(window) = &mut self.overview.window {
            let surface = window.layer.wl_surface();
            window.view.show(&mut self.pool, &self.qh, surface);
        }
    }

    /// Minimized windows shrink into their button.
    fn tell_button_areas(&self, bar: usize) {
        let surface = self.bars[bar].layer.wl_surface();
        for (button, area) in self.buttons.iter().zip(&self.button_areas) {
            for window in &button.windows {
                if let Some(handle) = self.handle(&window.id) {
                    let [x, y, w, h] = [area.x, area.y, area.w, area.h].map(|value| value as i32);
                    (self.window_manager.manager).set_rectangle(&handle, surface, x, y, w, h);
                }
            }
        }
    }

    // Windows and apps

    fn find_pinned(&mut self) {
        self.pinned.clear();
        for id in &self.config.taskbar.pinned {
            if let Some(app) = apps::find(id)
                && !self.pinned.contains(&app.id)
            {
                self.pinned.push(app.id.clone());
                self.apps.insert(app.id.clone(), app);
            }
        }
        self.windows_changed = true;
    }

    fn update_buttons(&mut self) {
        let infos: Vec<_> = (self.windows.toplevels())
            .map(|info| {
                let active = info.state.contains(&WindowState::Activated);
                let texts = (info.app_id.clone(), info.title.clone());
                (info.foreign_toplevel.clone(), texts, active)
            })
            .collect();

        let mut windows = Vec::with_capacity(infos.len());
        for (id, (app_id, title), active) in infos {
            let was_active = (self.buttons.iter())
                .flat_map(|button| &button.windows)
                .any(|window| window.id == id && window.active);
            if active && !was_active {
                self.use_count += 1;
                self.last_used.insert(id.clone(), self.use_count);
            }
            windows.push(Window {
                last_used: self.last_used.get(&id).copied().unwrap_or(0),
                app: self.app_for(app_id),
                title,
                active,
                id,
            });
        }

        let buttons = buttons(&self.pinned, windows);
        if buttons != self.buttons {
            self.buttons = buttons;
            self.redraw_all();
        }
    }

    fn app_for(&mut self, app_id: String) -> String {
        if let Some(id) = self.app_of_window.get(&app_id) {
            return id.clone();
        }
        let app = apps::find(&app_id).unwrap_or_else(|| App::unknown(&app_id));
        let id = app.id.clone();
        self.apps.entry(id.clone()).or_insert(app);
        self.app_of_window.insert(app_id, id.clone());
        id
    }

    fn handle(&self, window: &WindowId) -> Option<WindowHandle> {
        self.windows.info(window)?.cosmic_toplevel.clone()
    }

    fn click(&self, click: Click<WindowId>, app: &str) {
        let manager = &self.window_manager.manager;
        match click {
            Click::Start => {
                if let Some(app) = self.apps.get(app) {
                    app.start();
                }
            }
            Click::Show(window) => {
                if let (Some(handle), Some(seat)) = (self.handle(&window), &self.seat) {
                    manager.activate(&handle, seat);
                }
            }
            Click::Minimize(window) => {
                if let Some(handle) = self.handle(&window) {
                    manager.set_minimized(&handle);
                }
            }
        }
    }

    /// Hides all windows. If they are hidden already, brings them back.
    pub fn show_desktop(&mut self) {
        let manager = &self.window_manager.manager;
        let open: Vec<_> = (self.windows.toplevels())
            .filter(|info| !info.state.contains(&WindowState::Minimized))
            .map(|info| (info.foreign_toplevel.clone(), info.cosmic_toplevel.clone()))
            .collect();
        if !open.is_empty() {
            self.hidden_windows.clear();
            for (window, handle) in open {
                if let Some(handle) = handle {
                    manager.set_minimized(&handle);
                    self.hidden_windows.push(window);
                }
            }
            return;
        }
        let mut windows = std::mem::take(&mut self.hidden_windows);
        // The one that was used last ends up on top.
        windows.sort_by_key(|window| self.last_used.get(window).copied());
        for window in &windows {
            if let (Some(handle), Some(seat)) = (self.handle(window), &self.seat) {
                manager.unset_minimized(&handle);
                if Some(window) == windows.last() {
                    manager.activate(&handle, seat);
                }
            }
        }
    }

    fn close_window(&self, window: &WindowId) {
        if let Some(handle) = self.handle(window) {
            self.window_manager.manager.close(&handle);
        }
    }

    // Status and settings

    fn update_clock(&mut self, timer: &OwnedFd) -> std::io::Result<()> {
        for bar in &mut self.bars {
            bar.view.needs_draw = true;
        }
        if let Some(popup) = self.popup.as_mut()
            && matches!(popup.kind, Popup::Calendar | Popup::Notifications)
        {
            popup.view.needs_draw = true;
        }
        if let Some(window) = &mut self.notice_window {
            window.view.needs_draw = true;
        }
        self.check_evening();
        self.tick_widgets();
        self.tick_moving();
        let step = if self.config.clock.seconds { 1 } else { 60 };
        // CANCEL_ON_SET: also wake up when the clock jumps, because someone
        // changed it or the computer was asleep.
        let flags = TimerfdTimerFlags::ABSTIME | TimerfdTimerFlags::CANCEL_ON_SET;
        loop {
            let time = Itimerspec {
                it_interval: Timespec::default(),
                it_value: Timespec {
                    tv_sec: (Utc::now().timestamp() / step + 1) * step,
                    tv_nsec: 0,
                },
            };
            match timerfd_settime(timer, flags, &time) {
                // Not a failure: this is how we are told about a jump. The
                // next minute is somewhere else now, so set it again.
                Err(Errno::CANCELED) => {}
                result => return Ok(result.map(|_| ())?),
            }
        }
    }

    fn system_event(&mut self, event: Event) {
        if let Event::Notification(message) = event {
            return self.notice_message(message);
        }
        if let Event::Sleep(news) = event {
            return self.sleep_news(news);
        }
        if let Event::KeyboardLight(level) = event {
            return self.changed(Change::KeyboardLight(level));
        }
        let menu = matches!(event, Event::TrayMenu(_));
        let battery = matches!(event, Event::Battery(..));
        let batteries = self.status.cells.len();
        self.status.apply(event);
        if battery {
            self.update_idle();
            self.update_wallpapers();
            self.update_moving();
            self.watch_batteries();
            if self.status.cells.len() != batteries {
                self.resize_battery_widgets();
            }
        }
        if menu
            && !self.status.tray_menu.is_empty()
            && let Some((key, bar, area)) = self.wanted_menu.take()
            && self.status.tray.iter().any(|item| item.key() == key)
        {
            self.open_popup(Popup::Tray(key), bar, area);
        }
        self.redraw_all();
    }

    /// Night light and dark mode start and end at a time of the day. Who changes
    /// dark mode by hand keeps it until the next of these times.
    fn check_evening(&mut self) {
        let now = self.config.evening.is_now();
        if self.evening.replace(now) == Some(now) {
            return;
        }
        if self.config.evening.dark_mode && self.config.look.dark != now {
            self.change_config(|config| config.look.dark = now);
        } else {
            cosmic::apply(&self.config);
        }
    }

    pub fn change_config(&mut self, change: impl FnOnce(&mut Config)) {
        let mut config = self.config.clone();
        change(&mut config);
        config.save();
        self.use_config(config);
    }

    /// The file was changed, by the Settings app or by hand.
    fn read_config(&mut self) {
        match Config::read() {
            Ok(Some(config)) => self.use_config(config),
            Ok(None) => {}
            Err(err) => eprintln!("The settings have a mistake: {err}"),
        }
    }

    fn use_config(&mut self, config: Config) {
        if config == self.config {
            return;
        }
        let old = std::mem::replace(&mut self.config, config);
        self.status.feedback = self.config.feedback.clone();
        if self.config.feedback.place != old.feedback.place {
            self.close_osd();
        }
        let new = &self.config;
        lang::set(new.language);
        cosmic::apply(new);
        if let Some(painter) = &mut self.painter {
            if new.look.font != old.look.font {
                match Fonts::new(&new.look.font) {
                    Ok(fonts) => painter.fonts = fonts,
                    Err(err) => eprintln!("Couldn't use the font {}: {err}", new.look.font),
                }
            }
            if new.look.icon_theme != old.look.icon_theme {
                painter.icons = Icons::new(&new.look.icon_theme);
            }
            if new.look.dark != old.look.dark || new.look.accent != old.look.accent {
                painter.icons.clear();
            }
        }
        let place = |config: &config::Taskbar| {
            let size = (config.thickness(), config.gap());
            (config.position, size, config.visibility)
        };
        if place(&new.taskbar) != place(&old.taskbar) {
            self.move_bars();
        }
        if self.config.notifications.corner != old.notifications.corner {
            // It opens again in the right place.
            self.notice_window = None;
            self.notices_changed();
        }
        if self.config.taskbar.pinned != old.taskbar.pinned {
            self.find_pinned();
        }
        self.update_wallpapers();
        self.update_moving();
        if self.config.modules != old.modules || self.config.look.wallpaper != old.look.wallpaper {
            self.programs.try_again();
            self.update_programs();
        }
        self.update_idle();
        if !self.config.copied.on {
            self.copied.clear();
        }
        if self.config.evening != old.evening {
            self.evening = None;
            self.check_evening();
        }
        self.redraw_all();
    }

    fn set_layout(&mut self, layout: u32) {
        if let Some(Keyboard {
            layout: Some(control),
            ..
        }) = &self.keyboard
        {
            control.set_group(layout);
        }
    }

    fn command(&mut self, command: &str) {
        match command {
            "start" => {
                let bar = self.bar_in_use();
                self.toggle_start(bar, Rect::new(6.0, 0.0, 40.0, 40.0));
            }
            "next-layout" => {
                let count = self.config.keyboard.layouts.len().max(1) as u32;
                self.set_layout((self.layout + 1) % count);
            }
            "notifications" if !self.is_built_in(Module::Notifications) => {}
            "notifications" => {
                let bar = self.bar_in_use();
                self.unhide(bar);
                let bell = self.config.taskbar.find(Item::Notifications);
                let area = match bell.filter(|_| self.is_built_in(Module::Taskbar)) {
                    Some(_) => self.bell,
                    // Without a bell, it opens at the end of the bar.
                    None => {
                        let size = self.bars.get(bar).map_or((0.0, 0.0), |bar| bar.view.size);
                        Rect::new(size.0, size.1, 0.0, 0.0)
                    }
                };
                self.toggle(Popup::Notifications, bar, area);
            }
            "show-desktop" => self.show_desktop(),
            "overview" => self.toggle_overview(),
            "clipboard" => {
                let bar = self.bar_in_use();
                self.unhide(bar);
                // At the end of the bar, like the notifications.
                let size = self.bars.get(bar).map_or((0.0, 0.0), |bar| bar.view.size);
                let area = Rect::new(size.0, size.1, 0.0, 0.0);
                self.toggle(Popup::Clipboard, bar, area);
            }
            "do-not-disturb" => self.change_do_not_disturb(),
            "lock" => self.lock::<()>(None),
            "screenshot" => self.take_screenshot(None),
            "screenshot-window" => self.take_screenshot(Some(Shot::Window)),
            "screenshot-screen" => self.take_screenshot(Some(Shot::Screen)),
            "volume-up" => self.change_volume(0.05),
            "volume-down" => self.change_volume(-0.05),
            "mute" => self.toggle_mute(Which::Speaker),
            "mute-mic" => self.toggle_mute(Which::Microphone),
            "brightness-up" => self.change_brightness(0.05),
            "brightness-down" => self.change_brightness(-0.05),
            "keyboard-light-up" => self.change_keyboard_light(true),
            "keyboard-light-down" => self.change_keyboard_light(false),
            _ => eprintln!("Unknown command: {command}"),
        }
    }

    // Bars and wallpapers

    fn place_bar(&self, layer: &LayerSurface) {
        let taskbar = &self.config.taskbar;
        // The gap below a floating bar belongs to it, so that a click at the
        // edge of the screen still hits a button.
        let shown = self.is_built_in(Module::Taskbar);
        let height = match shown {
            true => (taskbar.thickness() + taskbar.gap()) as u32,
            false => 1,
        };
        // It is as long as the edge it is at. Zero means: from end to end.
        let (edge, size) = match taskbar.position {
            Edge::Bottom => (Anchor::BOTTOM, (0, height)),
            Edge::Top => (Anchor::TOP, (0, height)),
            Edge::Left => (Anchor::LEFT, (height, 0)),
            Edge::Right => (Anchor::RIGHT, (height, 0)),
        };
        layer.set_anchor(match taskbar.position.is_side() {
            true => edge | Anchor::TOP | Anchor::BOTTOM,
            false => edge | Anchor::LEFT | Anchor::RIGHT,
        });
        layer.set_size(size.0, size.1);
        layer.set_exclusive_zone(match taskbar.visibility {
            // Maximized windows end where the bar starts.
            Visibility::Always if shown => height as i32,
            _ => 0,
        });
    }

    pub fn move_bars(&mut self) {
        self.close_popup();
        for bar in &self.bars {
            self.place_bar(&bar.layer);
            bar.layer.commit();
        }
        // They open again in the right place.
        self.icons.close_windows();
        self.notice_window = None;
        self.notices_changed();
    }

    /// With "hide automatically", a bar goes away a moment after the mouse.
    fn hide_bars(&mut self) {
        let hides =
            self.config.taskbar.visibility == Visibility::Hide && self.is_built_in(Module::Taskbar);
        let popup = (self.popup.as_ref())
            .filter(|popup| !popup.kind.is_on_desktop())
            .map(|popup| popup.bar);
        for index in 0..self.bars.len() {
            let bar = &mut self.bars[index];
            let needed = !hides || bar.view.memory.mouse.is_some() || popup == Some(index);
            if needed {
                bar.leaving = false;
                self.unhide(index);
            } else if !bar.hidden && !bar.leaving {
                bar.leaving = true;
                let layer = bar.layer.clone();
                let timer = Timer::from_duration(Duration::from_millis(500));
                let added = self.events.insert_source(timer, move |_, _, taskbar| {
                    let bar = taskbar.bars.iter_mut().find(|bar| bar.layer == layer);
                    if let Some(bar) = bar.filter(|bar| bar.leaving) {
                        bar.leaving = false;
                        bar.hidden = true;
                        bar.view.needs_draw = true;
                    }
                    TimeoutAction::Drop
                });
                if let Err(err) = added {
                    eprintln!("Couldn't hide the taskbar: {err}");
                }
            }
        }
    }

    fn unhide(&mut self, bar: usize) {
        if let Some(bar) = self.bars.get_mut(bar).filter(|bar| bar.hidden) {
            bar.hidden = false;
            bar.view.needs_draw = true;
        }
    }

    fn add_screen(&mut self, output: WlOutput) {
        if self.is_built_in(Module::Wallpaper) {
            self.add_wallpaper(output.clone());
        }
        let scale = self.scale_of(&output);
        let layer = self.create_layer(&output, Layer::Top, "taskbar");
        self.place_bar(&layer);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        self.bars.push(Bar {
            output,
            layer,
            view: View::new((0.0, 0.0), scale as f32),
            panel: Rect::default(),
            hidden: false,
            leaving: false,
            in_front: false,
        });
    }

    fn scale_of(&self, output: &WlOutput) -> i32 {
        (self.outputs.info(output)).map_or(1, |info| info.scale_factor.max(1))
    }

    fn create_layer(&self, output: &WlOutput, layer: Layer, name: &str) -> LayerSurface {
        let surface = self.compositor.create_surface(&self.qh);
        let shell = &self.layer_shell;
        shell.create_layer_surface(&self.qh, surface, layer, Some(name), Some(output))
    }

    pub fn add_wallpaper(&mut self, output: WlOutput) {
        let layer = self.create_layer(&output, Layer::Background, "wallpaper");
        layer.set_anchor(Anchor::all());
        // Also below the taskbar.
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        layer.commit();
        self.wallpapers.push(Wallpaper {
            scale: self.scale_of(&output) as u32,
            output,
            layer,
            size: (0, 0),
            key: String::new(),
            moving: None,
        });
    }

    pub fn update_wallpapers(&mut self) {
        let on_battery = self.on_battery();
        for index in 0..self.wallpapers.len() {
            let look = &self.config.look;
            let wallpaper = &mut self.wallpapers[index];
            let width = wallpaper.size.0 * wallpaper.scale;
            let height = wallpaper.size.1 * wallpaper.scale;
            // Everything that changes the picture.
            let source = match look.wallpaper.as_str() {
                "" => format!("{} {}", look.dark, look.accent),
                name if live::is_live(name) => {
                    let options = self.config.live(on_battery);
                    format!("{options:?} {name}")
                }
                file => format!("{:?} {file}", look.wallpaper_fit),
            };
            let key = format!("{width} {height} {source}");
            if width == 0 || height == 0 || key == wallpaper.key {
                continue;
            }
            wallpaper.key = key.clone();
            if self.move_wallpaper(index) {
                continue;
            }
            let look = &self.config.look;
            let (look, pictures) = (look.clone(), self.pictures.clone());
            thread::spawn(move || {
                if let Some(picture) = wallpaper::draw(&look, width, height) {
                    let _ = pictures.send((key, picture));
                }
            });
        }
    }

    fn show_wallpaper(&mut self, key: &str, picture: &Pixmap) {
        for wallpaper in &self.wallpapers {
            // It may be outdated already.
            if wallpaper.key != key {
                continue;
            }
            // The picture needs much memory. Its own pool gives that back.
            match SlotPool::new(picture.data().len(), &self.shm) {
                Ok(mut pool) => {
                    let surface = wallpaper.layer.wl_surface();
                    show(
                        &mut pool,
                        &self.qh,
                        surface,
                        picture,
                        wallpaper.scale as f32,
                    );
                }
                Err(err) => eprintln!("Couldn't show the wallpaper: {err}"),
            }
        }
    }

    // Pop-ups

    pub fn is_open(&self, kind: &Popup) -> bool {
        self.popup.as_ref().is_some_and(|popup| popup.kind == *kind)
    }

    pub fn close_popup(&mut self) {
        // The one on top has to go first.
        self.flyout = None;
        self.popup = None;
        for bar in self.bars.iter_mut().filter(|bar| bar.in_front) {
            bar.in_front = false;
            bar.layer.set_layer(Layer::Top);
            bar.layer.commit();
        }
        self.wanted_menu = None;
        self.redraw_all();
    }

    /// `area` is the button that the pop-up belongs to.
    pub fn toggle(&mut self, kind: Popup, bar: usize, area: Rect) {
        let was_open = self.is_open(&kind);
        self.close_popup();
        if !was_open {
            self.open_popup(kind, bar, area);
        }
    }

    fn open_popup(&mut self, kind: Popup, bar: usize, area: Rect) {
        self.close_popup();
        let mut width = self.popup_width(&kind);
        // A full screen window covers the bar and its pop-ups.
        if self.is_fullscreen()
            && let Some(bar) = self.bars.get_mut(bar)
        {
            bar.in_front = true;
            bar.layer.set_layer(Layer::Overlay);
            bar.layer.commit();
        }
        let Some((parent, seat)) = self.bars.get(bar).zip(self.seat.clone()) else {
            return;
        };
        let (bar_width, bar_height) = parent.view.size;
        let scale = parent.view.scale;
        let edge = self.config.taskbar.position;
        let (screen_width, screen_height) = (self.outputs.info(&parent.output))
            .and_then(|info| info.logical_size)
            .map_or((1280.0, 720.0), |(width, height)| {
                (width as f32, height as f32)
            });

        // Along the bar: menus open where their button is, Start as well or in
        // the middle of the screen.
        let long = if edge.is_side() {
            bar_height
        } else {
            bar_width
        };
        let start = self.config.taskbar.find(Item::Start);
        let middle = match kind {
            Popup::Start => match (self.config.start.look.place, start.map(|(zone, _)| zone)) {
                (StartPlace::Left, _) | (StartPlace::Button, Some(Zone::Left)) => 0.0,
                (StartPlace::Right, _) | (StartPlace::Button, Some(Zone::Right)) => long,
                _ => long / 2.0,
            },
            _ if edge.is_side() => area.middle().1,
            _ => area.middle().0,
        };

        let Ok(position) = XdgPositioner::new(&self.xdg_shell) else {
            return;
        };
        let (height, side);
        if edge.is_side() {
            // Its surface is as high as the screen, see `draw_popup`.
            width = width.min(screen_width - bar_width - 2.0 * POPUP_GAP);
            height = (screen_height - 2.0 * POPUP_GAP).max(100.0);
            side = Side::Beside(middle - POPUP_GAP);
            position.set_anchor_rect(0, 0, bar_width as i32, bar_height as i32);
            let (anchor, gravity, offset) = match edge {
                Edge::Right => (Corner::Left, Gravity::Left, -POPUP_GAP),
                _ => (Corner::Right, Gravity::Right, POPUP_GAP),
            };
            position.set_anchor(anchor);
            position.set_gravity(gravity);
            position.set_offset(offset as i32, 0);
        } else {
            width = width.min(bar_width);
            height = (screen_height - bar_height - 2.0 * POPUP_GAP).clamp(100.0, 1000.0);
            let space = (bar_width - width).max(0.0);
            let gap = POPUP_GAP.min(space / 2.0);
            let x = (middle - width / 2.0).clamp(gap, space - gap);
            position.set_anchor_rect((x + width / 2.0) as i32, 0, 1, bar_height as i32);
            position.set_constraint_adjustment(ConstraintAdjustment::SlideX);
            let (anchor, gravity, offset);
            (side, anchor, gravity, offset) = match edge {
                Edge::Top => (Side::Below, Corner::Bottom, Gravity::Bottom, POPUP_GAP),
                _ => (Side::Above, Corner::Top, Gravity::Top, -POPUP_GAP),
            };
            position.set_anchor(anchor);
            position.set_gravity(gravity);
            position.set_offset(0, offset as i32);
        }
        position.set_size(width as i32, height as i32);

        let Some(surface) = self.create_popup(&position, Parent::Layer(&parent.layer), &seat)
        else {
            return;
        };

        self.status.error = None;
        match &kind {
            Popup::Start => self.start = StartMenu::open(&self.config.start.look),
            Popup::Network => {
                self.network = NetworkState::default();
                self.system.read_network(true);
            }
            Popup::Bluetooth => {
                self.bluetooth = BluetoothState::default();
                self.system.read_bluetooth();
            }
            Popup::Power => self.system.read_brightness(),
            Popup::Calendar => self.months = 0,
            Popup::Notifications => self.see_notices(),
            _ => {}
        }
        self.popup = Some(OpenPopup::new(kind, bar, side, surface, scale));
    }

    fn create_popup(
        &self,
        position: &XdgPositioner,
        parent: Parent,
        seat: &WlSeat,
    ) -> Option<PopupSurface> {
        let surface = self.compositor.create_surface(&self.qh);
        let below = match parent {
            Parent::Popup(popup) => Some(popup.xdg_surface()),
            Parent::Layer(_) => None,
        };
        let surface =
            PopupSurface::from_surface(below, position, &self.qh, surface, &self.xdg_shell);
        let surface = match surface {
            Ok(surface) => surface,
            Err(err) => {
                eprintln!("Couldn't open a pop-up: {err}");
                return None;
            }
        };
        if let Parent::Layer(layer) = parent {
            layer.get_popup(surface.xdg_popup());
        }
        // It gets the keyboard, and closes with a click somewhere else.
        surface.xdg_popup().grab(seat, self.serial);
        surface.wl_surface().commit();
        Some(surface)
    }

    /// Opens the menu of the power button next to the Start menu, or closes it.
    pub fn toggle_shut_down(&mut self) {
        if self.close_flyout() {
            return;
        }
        let (Some(start), Some(seat)) = (&self.popup, &self.seat) else {
            return;
        };
        let Ok(position) = XdgPositioner::new(&self.xdg_shell) else {
            return;
        };
        let kind = Popup::ShutDown;
        let (width, height) = (self.popup_width(&kind), self.shut_down_height());
        position.set_size(width as i32, height as i32);
        let [x, y, w, h] =
            [start.panel.x, start.panel.y, start.panel.w, start.panel.h].map(|value| value as i32);
        position.set_anchor_rect(x, y, w, h);
        // Its lower edge is where that of the Start menu is.
        position.set_anchor(Corner::BottomRight);
        position.set_gravity(Gravity::TopRight);
        position.set_offset(POPUP_GAP as i32, 0);
        // On the left side, if there is no space on the right.
        position.set_constraint_adjustment(
            ConstraintAdjustment::FlipX
                | ConstraintAdjustment::SlideX
                | ConstraintAdjustment::SlideY,
        );
        let (bar, scale) = (start.bar, start.view.scale);
        let surface = self.create_popup(&position, Parent::Popup(&start.surface), seat);
        self.flyout = surface.map(|surface| OpenPopup::new(kind, bar, Side::Below, surface, scale));
    }

    /// Tells whether it was open.
    pub fn close_flyout(&mut self) -> bool {
        if let Some(popup) = &mut self.popup {
            popup.view.needs_draw = true;
        }
        self.flyout.take().is_some()
    }

    /// Opens the menu of the desktop at the mouse.
    fn open_desktop_menu(&mut self, layer: &LayerSurface, (x, y): (f32, f32)) {
        self.icons.menu_at = (x, y);
        let mut windows = self.icons.windows.iter();
        if let Some(window) = windows.position(|window| window.layer == *layer) {
            self.icons.in_use = window;
        }
        let height = self.desktop_menu_height();
        if self.config.desktop_menu.on && height > 0.0 {
            let mouse = Rect::new(x, y, 1.0, 1.0);
            self.open_on_desktop(layer, Popup::Desktop, height, mouse);
        }
    }

    /// Opens a pop-up on the wallpaper or among the icons, next to `area`.
    fn open_on_desktop(&mut self, layer: &LayerSurface, kind: Popup, height: f32, area: Rect) {
        self.close_popup();
        let Some(seat) = &self.seat else {
            return;
        };
        let wallpapers = self.wallpapers.iter();
        let mut parents = wallpapers.map(|parent| (&parent.layer, &parent.output));
        let mut icons = (self.icons.windows.iter()).map(|it| (&it.layer, &it.output));
        let mut widgets = (self.widgets.windows.iter()).map(|it| (&it.layer, &it.output));
        let parent = (parents.find(|(parent, _)| *parent == layer))
            .or_else(|| widgets.find(|(parent, _)| *parent == layer))
            .or_else(|| icons.find(|(parent, _)| *parent == layer));
        let Some((_, output)) = parent else {
            return;
        };
        let Ok(position) = XdgPositioner::new(&self.xdg_shell) else {
            return;
        };
        position.set_size(self.popup_width(&kind) as i32, height as i32);
        let [x, y, w, h] = [area.x, area.y, area.w, area.h].map(|value| value as i32);
        position.set_anchor_rect(x, y, w.max(1), h.max(1));
        let (anchor, gravity) = match kind {
            Popup::Rename(_) => (Corner::Bottom, Gravity::Bottom),
            _ => (Corner::BottomRight, Gravity::BottomRight),
        };
        position.set_anchor(anchor);
        position.set_gravity(gravity);
        // At the edges of the screen, it opens to the other side.
        position.set_constraint_adjustment(ConstraintAdjustment::all());
        let bar = self.bars.iter().position(|bar| bar.output == *output);
        let scale = self.scale_of(output) as f32;
        let surface = self.create_popup(&position, Parent::Layer(layer), seat);
        self.popup = surface
            .map(|surface| OpenPopup::new(kind, bar.unwrap_or(0), Side::Below, surface, scale));
    }
}

impl OpenPopup {
    fn new(kind: Popup, bar: usize, side: Side, surface: PopupSurface, scale: f32) -> Self {
        OpenPopup {
            kind,
            bar,
            side,
            surface,
            // The size stays zero until the window manager is ready for it.
            view: View::new((0.0, 0.0), scale),
            panel: Rect::default(),
        }
    }
}

handle_clipboard!(Taskbar);
