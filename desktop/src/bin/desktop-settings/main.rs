// SPDX-License-Identifier: GPL-3.0-only

//! The Settings app. `desktop-settings sound` opens a certain page.
//!
//! - `rows.rs`: rows of settings, with a text and a control
//! - `pages.rs`: the list of pages, and what is on the simple ones
//! - `apps.rs`: pages of other apps, such as our terminal
//! - `look.rs`, `wallpaper.rs`, `widgets.rs`, `feedback.rs`, `taskbar.rs`, `start.rs`, `displays.rs`, `devices.rs`, `users.rs`: one page
//! - `connections.rs`: hotspot, VPN and printers
//! - `phone.rs`, `disks.rs`, `tasks.rs`, `packs.rs`, `programs.rs`, `shortcuts.rs`, `evening.rs`: what they are called
//! - this file: the window
//!
//! Every change is saved right away to ~/.config/desktop/settings.toml. The
//! taskbar watches that file, so the change can be seen at once.

mod apps;
mod connections;
mod desktop_menu;
mod devices;
mod disks;
mod displays;
mod evening;
mod feedback;
mod lock;
mod lock_look;
mod look;
mod modules;
mod motion;
mod notifications;
mod packs;
mod pages;
mod phone;
mod programs;
mod rows;
mod screenshot;
mod shortcuts;
mod start;
mod taskbar;
mod tasks;
mod two_batteries;
mod updates;
mod users;
mod wallpaper;
mod widgets;

use std::{collections::HashMap, path::PathBuf, thread, time::Duration};

use anyhow::{Context, Result};
use chrono::Utc;
use desktop::{
    apps::{App, SETTINGS_ID},
    canvas::{Fonts, Rect},
    config::{Config, Spot},
    defaults::Purpose,
    handle_touch,
    icons::Icons,
    lang::{self, t},
    modules::Module,
    packs::Pack,
    panels::{BluetoothState, NetworkState},
    startup,
    system::{
        Event, Status, System,
        about::{self, About},
        disks::Disk,
        hotspot::Hotspot,
        locale::{self, Clock},
        printers::Printers,
        vpn::Vpn,
    },
    theme::Theme,
    touch::{self, Touch, Touched},
    ui::{Align, Input, Key, Memory, Painter, SMALL, Ui},
    wayland::{button, key, scroll, shortcut, show, watch_config},
};
use smithay_client_toolkit::{
    compositor::{CompositorHandler, CompositorState},
    delegate_compositor, delegate_keyboard, delegate_output, delegate_pointer, delegate_registry,
    delegate_seat, delegate_shm, delegate_xdg_shell, delegate_xdg_window,
    output::{OutputHandler, OutputState},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            channel::{Event as ChannelEvent, Sender, channel},
            timer::{TimeoutAction, Timer},
        },
        calloop_wayland_source::WaylandSource,
        client::{
            Connection, Dispatch, Proxy, QueueHandle,
            globals::registry_queue_init,
            protocol::{
                wl_keyboard::WlKeyboard,
                wl_output::{Transform, WlOutput},
                wl_pointer::WlPointer,
                wl_seat::WlSeat,
                wl_surface::WlSurface,
                wl_touch::WlTouch,
            },
        },
        protocols::wp::{
            cursor_shape::v1::client::wp_cursor_shape_device_v1::{Shape, WpCursorShapeDeviceV1},
            keyboard_shortcuts_inhibit::zv1::client::{
                zwp_keyboard_shortcuts_inhibit_manager_v1::ZwpKeyboardShortcutsInhibitManagerV1 as ShortcutManager,
                zwp_keyboard_shortcuts_inhibitor_v1::{
                    Event as AllKeysEvent, ZwpKeyboardShortcutsInhibitorV1 as AllKeys,
                },
            },
        },
    },
    registry::{ProvidesRegistryState, RegistryState},
    registry_handlers,
    seat::{
        Capability, SeatHandler, SeatState,
        keyboard::{KeyEvent, KeyboardHandler, Keysym, Modifiers, RawModifiers},
        pointer::{
            PointerEvent, PointerEventKind, PointerHandler, cursor_shape::CursorShapeManager,
        },
    },
    shell::{
        WaylandSurface,
        xdg::{
            XdgShell,
            window::{Window, WindowConfigure, WindowDecorations, WindowHandler},
        },
    },
    shm::{Shm, ShmHandler, slot::SlotPool},
};

use crate::lock_look::{LockPicture, LockPictures};
use crate::wallpaper::{Preview, Scenes};
use crate::{
    devices::Device, disks::Disks, displays::Displays, packs::Packs, pages::Page, phone::Phone,
    tasks::TaskList, two_batteries::TwoBatteries, users::Users,
};

const SIZE: (u32, u32) = (1000, 700);
const SMALLEST: (u32, u32) = (640, 420);
const SIDE: f32 = 230.0;

fn main() -> Result<()> {
    let connection = Connection::connect_to_env().context("No Wayland desktop is running")?;
    let (globals, queue) = registry_queue_init::<Settings>(&connection)?;
    let qh = queue.handle();
    let mut events = EventLoop::<Settings>::try_new()?;
    let handle = events.handle();

    let config = Config::load();
    lang::set(config.language);
    let page = std::env::args().nth(1).unwrap_or_default();
    let page = Page::find(&page);

    let compositor = CompositorState::bind(&globals, &qh)?;
    let shell = XdgShell::bind(&globals, &qh)?;
    let surface = compositor.create_surface(&qh);
    let window = shell.create_window(surface, WindowDecorations::RequestServer, &qh);
    window.set_title(t("Settings", "Nastavení"));
    window.set_app_id(SETTINGS_ID);
    window.set_min_size(Some(SMALLEST));
    window.commit();

    let shm = Shm::bind(&globals, &qh)?;
    let (system, system_events) = System::start(false);
    let (lists, finished_lists) = channel();
    let mut settings = Settings {
        registry: RegistryState::new(&globals),
        outputs: OutputState::new(&globals, &qh),
        seats: SeatState::new(&globals, &qh),
        cursor_shapes: CursorShapeManager::bind(&globals, &qh).ok(),
        pool: SlotPool::new((SIZE.0 * SIZE.1 * 4) as usize, &shm)?,
        shm,
        events: handle.clone(),
        painter: Some(Painter {
            fonts: Fonts::new(&config.look.font)?,
            icons: Icons::new(&config.look.icon_theme),
        }),
        window,
        size: (0, 0),
        scale: 1.0,
        memory: Memory::default(),
        needs_draw: false,
        picture: None,
        waiting: false,
        mouse: None,
        touch: Touch::default(),
        keyboard: None,
        modifiers: Modifiers::default(),
        closed: false,
        page,
        side_shows: None,
        texts: Texts::new(&config),
        config,
        status: Status::default(),
        system,
        network: NetworkState::default(),
        bluetooth: BluetoothState::default(),
        displays: Displays::new(&globals, &qh),
        devices: Vec::new(),
        users: Users::default(),
        about: None,
        update: updates::Search::default(),
        selected_item: None,
        selected_part: None,
        batteries: TwoBatteries::load(),
        own_command: None,
        own_logo: false,
        qh: qh.clone(),
        lists: Lists::default(),
        sender: lists,
        previews: Vec::new(),
        previews_asked: false,
        scenes: Scenes::default(),
        lock_pictures: LockPictures::default(),
        apps: Vec::new(),
        app_texts: HashMap::new(),
        hotspot: None,
        phone: Phone::default(),
        disks: Disks::default(),
        packs: Packs::default(),
        tasks: TaskList::default(),
        seat: None,
        shortcut_manager: globals.bind(&qh, 1..=1, ()).ok(),
        all_keys: None,
    };
    settings.open_page(page);

    // Long lists take a moment to load, the window shouldn't wait for them.
    let sender = settings.sender.clone();
    thread::spawn(move || {
        let _ = sender.send(Loaded::Layouts(locale::keyboard_layouts()));
        let _ = sender.send(Loaded::Clock(locale::clock()));
        let _ = sender.send(Loaded::Zones(locale::time_zones()));
        let _ = sender.send(Loaded::languages());
        let _ = sender.send(Loaded::Apps(desktop::apps::all()));
    });

    WaylandSource::new(connection, queue)
        .insert(events.handle())
        .map_err(|err| err.error)?;
    handle
        .insert_source(system_events, |event, _, settings| {
            if let ChannelEvent::Msg(event) = event {
                let done = match &event {
                    Event::Done(result) => Some(result.is_ok()),
                    _ => None,
                };
                settings.status.apply(event);
                if let Some(worked) = done {
                    if settings.page == Page::Users {
                        settings.users.refresh(worked);
                    }
                    if settings.page == Page::Power {
                        settings.batteries.done(worked);
                    }
                    settings.read_page_again();
                    // It may have changed the clock or the language.
                    settings.read_system();
                }
                settings.needs_draw = true;
            }
        })
        .map_err(|err| err.error)?;
    handle
        .insert_source(finished_lists, |event, _, settings| {
            if let ChannelEvent::Msg(loaded) = event {
                settings.loaded(loaded);
                settings.needs_draw = true;
            }
        })
        .map_err(|err| err.error)?;
    // For the time, and for how full the memory is.
    let next_minute = || Duration::from_secs(60 - Utc::now().timestamp() as u64 % 60);
    handle
        .insert_source(
            Timer::from_duration(next_minute()),
            move |_, _, settings| {
                settings.needs_draw |= settings.page == Page::Time;
                if settings.page == Page::About {
                    settings.read_about();
                }
                TimeoutAction::ToDuration(next_minute())
            },
        )
        .map_err(|err| err.error)?;
    if let Err(err) = watch_config(&handle, Settings::read_config) {
        eprintln!("Couldn't watch the settings: {err}");
    }

    while !settings.closed {
        events.dispatch(None, &mut settings)?;
        if settings.waiting {
            continue;
        }
        if settings.needs_draw {
            settings.run(Input::default());
        }
        if let Some(picture) = settings.picture.take() {
            let (pool, surface) = (&mut settings.pool, settings.window.wl_surface());
            settings.waiting = show(pool, &settings.qh, surface, &picture, settings.scale);
            settings.needs_draw |= settings.memory.moving;
        }
    }
    Ok(())
}

pub struct Settings {
    registry: RegistryState,
    outputs: OutputState,
    seats: SeatState,
    shm: Shm,
    pool: SlotPool,
    cursor_shapes: Option<CursorShapeManager>,
    events: LoopHandle<'static, Self>,
    /// It is only taken out while the window is drawn.
    painter: Option<Painter>,

    window: Window,
    /// Zero until the window manager tells us.
    size: (u32, u32),
    scale: f32,
    memory: Memory,
    needs_draw: bool,
    /// Drawn, but not on the screen yet.
    picture: Option<tiny_skia::Pixmap>,
    /// The screen isn't ready for another picture yet.
    waiting: bool,
    mouse: Option<(WlPointer, Option<WpCursorShapeDeviceV1>)>,
    touch: Touch,
    keyboard: Option<WlKeyboard>,
    modifiers: Modifiers,
    closed: bool,

    page: Page,
    /// The one that the list on the left was moved to, and its height then.
    side_shows: Option<(Page, f32)>,
    config: Config,
    status: Status,
    system: System,
    network: NetworkState,
    bluetooth: BluetoothState,
    displays: Displays,
    devices: Vec<Device>,
    users: Users,
    about: Option<About>,
    update: updates::Search,
    /// The item of the taskbar that was clicked on the page "Taskbar".
    selected_item: Option<Spot>,
    /// The same in the editor of the Start menu.
    selected_part: Option<(desktop::config::StartZone, usize)>,
    batteries: TwoBatteries,
    /// The module that gets a command typed in by hand.
    own_command: Option<Module>,
    /// The path of a logo gets typed in.
    own_logo: bool,
    qh: QueueHandle<Self>,
    lists: Lists,
    sender: Sender<Loaded>,
    texts: Texts,
    /// Pictures that can be the wallpaper.
    previews: Vec<Preview>,
    /// They take a while, so only when they are needed.
    previews_asked: bool,
    scenes: Scenes,
    lock_pictures: LockPictures,
    apps: Vec<App>,
    /// What is typed on pages of other apps, by the field.
    app_texts: HashMap<u64, String>,
    /// `None` until it is known.
    hotspot: Option<Hotspot>,
    phone: Phone,
    disks: Disks,
    packs: Packs,
    tasks: TaskList,
    seat: Option<WlSeat>,
    shortcut_manager: Option<ShortcutManager>,
    /// While it exists, keys like Super+E come here.
    all_keys: Option<AllKeys>,
}

/// Things to choose from.
#[derive(Default)]
pub struct Lists {
    pub layouts: Vec<(String, String)>,
    pub zones: Vec<String>,
    pub clock: Clock,
    pub language: String,
    pub ready_languages: Vec<String>,
    pub more_languages: Vec<String>,
    pub defaults: Vec<(Purpose, String)>,
    pub startup: Vec<startup::Entry>,
    pub vpns: Vec<Vpn>,
    /// Downloaded files that can be added.
    pub vpn_files: Vec<PathBuf>,
    pub printers: Option<Printers>,
}

pub enum Loaded {
    Layouts(Vec<(String, String)>),
    Zones(Vec<String>),
    Clock(Clock),
    Languages(String, Vec<String>, Vec<String>),
    Apps(Vec<App>),
    Preview(Preview),
    About(About),
    Update(updates::Search),
    Lock(LockPicture),
    Defaults(Vec<(Purpose, String)>),
    Startup(Vec<startup::Entry>),
    Vpns(Vec<Vpn>, Vec<PathBuf>),
    Hotspot(Hotspot),
    Printers(Printers),
    Packs(Vec<Pack>, Vec<String>, Vec<PathBuf>),
    Installed(Result<Vec<String>, String>),
    Disks(Vec<Disk>),
    Largest(Vec<(PathBuf, u64)>),
    /// A file came from the phone.
    Arrived(String),
}

/// What is in the text fields.
pub struct Texts {
    pub wallpaper: String,
    /// The same for the lock screen.
    pub lock_picture: String,
    pub accent: String,
    pub date_format: String,
    pub search: String,
    pub layout: String,
    /// The command for a module, and one that starts with the desktop.
    pub command: String,
    pub also_start: String,
    pub time: String,
    /// The search for settings.
    pub find: String,
    /// The path of a logo, and a command for the desktop's menu.
    pub logo: String,
    pub menu_name: String,
    pub menu_command: String,
    /// The name of a new style for the Start menu.
    pub style: String,
    /// The last keys can't be a shortcut.
    pub wrong_keys: bool,
    /// For one VPN, and the file of a new one.
    pub vpn_password: String,
    pub vpn_file: String,
    /// The name of a USB stick, and a file with a pack.
    pub label: String,
    pub pack: String,
}

impl Texts {
    fn new(config: &Config) -> Self {
        Texts {
            wallpaper: config.look.wallpaper.clone(),
            lock_picture: String::new(),
            accent: config.look.accent.clone(),
            date_format: config.clock.date_format.clone(),
            search: String::new(),
            layout: String::new(),
            command: String::new(),
            also_start: String::new(),
            time: String::new(),
            find: String::new(),
            logo: match config.taskbar.start_logo.as_str() {
                "distribution" | "squares" => String::new(),
                path => path.into(),
            },
            menu_name: String::new(),
            menu_command: String::new(),
            style: String::new(),
            wrong_keys: false,
            vpn_password: String::new(),
            vpn_file: String::new(),
            label: String::new(),
            pack: String::new(),
        }
    }
}

impl Loaded {
    fn languages() -> Self {
        let (ready, more) = locale::languages();
        Loaded::Languages(locale::system_language(), ready, more)
    }
}

impl Settings {
    fn loaded(&mut self, loaded: Loaded) {
        match loaded {
            Loaded::Layouts(layouts) => self.lists.layouts = layouts,
            Loaded::Zones(zones) => self.lists.zones = zones,
            Loaded::Clock(clock) => self.lists.clock = clock,
            Loaded::Languages(language, ready, more) => {
                self.lists.language = language;
                self.lists.ready_languages = ready;
                self.lists.more_languages = more;
            }
            Loaded::Apps(apps) => self.apps = apps,
            Loaded::Preview(preview) => self.previews.push(preview),
            Loaded::About(about) => self.about = Some(about),
            Loaded::Update(update) => self.update = update,
            Loaded::Lock(picture) => self.lock_pictures.loaded(picture),
            Loaded::Defaults(defaults) => self.lists.defaults = defaults,
            Loaded::Startup(startup) => self.lists.startup = startup,
            Loaded::Vpns(vpns, files) => (self.lists.vpns, self.lists.vpn_files) = (vpns, files),
            Loaded::Hotspot(mut hotspot) => {
                // It didn't start: what the user typed stays.
                if let Some(typed) = self.hotspot.take().filter(|_| !hotspot.saved) {
                    (hotspot.name, hotspot.password) = (typed.name, typed.password);
                }
                self.hotspot = Some(hotspot);
            }
            Loaded::Printers(printers) => self.lists.printers = Some(printers),
            Loaded::Packs(packs, fonts, downloads) => self.packs.loaded(packs, fonts, downloads),
            Loaded::Installed(result) => self.pack_installed(result),
            Loaded::Disks(disks) => self.disks.loaded(disks),
            Loaded::Largest(largest) => self.disks.counted(largest),
            Loaded::Arrived(name) => self.phone.arrived.push(name),
        }
    }

    /// Something was changed, so the lists of the page may be old.
    fn read_page_again(&mut self) {
        match self.page {
            Page::Hotspot | Page::Vpn | Page::Printers => self.read_connections(),
            Page::Disks => {
                self.disks.erasing = None;
                self.read_disks();
            }
            _ => {}
        }
    }

    fn read_system(&self) {
        let sender = self.sender.clone();
        thread::spawn(move || {
            let _ = sender.send(Loaded::Clock(locale::clock()));
            let _ = sender.send(Loaded::languages());
        });
    }

    fn read_about(&self) {
        let (sender, config) = (self.sender.clone(), self.config.clone());
        let screens = self.displays.describe();
        thread::spawn(move || {
            let _ = sender.send(Loaded::About(about::read_all(&config, &screens)));
        });
    }

    pub fn open_page(&mut self, page: Page) {
        if self.page == Page::Bluetooth && page != Page::Bluetooth {
            self.system.search_bluetooth(false);
        }
        if page != Page::Phone {
            // Nobody can reach the computer any more.
            self.phone = Phone::default();
        }
        self.page = page;
        self.selected_item = None;
        self.selected_part = None;
        self.status.error = None;
        self.texts.search.clear();
        self.texts.layout.clear();
        self.app_texts.clear();
        self.memory.scroll_to_top("page");
        self.memory.again = true;
        match page {
            Page::Network => self.system.read_network(true),
            Page::Bluetooth => {
                self.system.read_bluetooth();
                self.system.search_bluetooth(true);
            }
            Page::Power => self.system.read_brightness(),
            Page::Devices => self.devices = devices::devices(),
            Page::Users => self.users = Users::read(),
            Page::About => self.read_about(),
            Page::Defaults => self.read_defaults(),
            Page::Startup => self.read_startup(),
            Page::Hotspot | Page::Vpn | Page::Printers => self.read_connections(),
            Page::Packs => self.read_packs(),
            Page::Disks => {
                self.disks = Disks::default();
                self.read_disks();
                self.read_largest();
            }
            Page::Tasks => self.start_tasks(),
            _ => {}
        }
    }

    fn run(&mut self, mut input: Input) {
        if self.size.0 == 0 {
            return;
        }
        // Usually once, or twice when the first run changed something.
        for _ in 0..6 {
            self.needs_draw = false;
            let Some(mut painter) = self.painter.take() else {
                return;
            };
            let mut memory = std::mem::take(&mut self.memory);
            let size = (self.size.0 as f32, self.size.1 as f32);
            let before = self.config.clone();
            let mut ui = Ui::new(
                &mut painter,
                &mut memory,
                Theme::new(&self.config),
                std::mem::take(&mut input),
                size,
                self.scale,
            );
            self.draw(&mut ui);
            self.picture = Some(ui.finish());
            let again = memory.again || self.memory.again;
            if self.memory.again {
                // Another page was opened.
                memory.scroll_to_top("page");
                memory.focus = None;
            }
            self.memory = memory;
            self.painter = Some(painter);
            self.want_all_keys();
            if self.config != before {
                self.config.save();
                self.config_changed(&before);
            } else if !again {
                return;
            }
        }
    }

    fn draw(&mut self, ui: &mut Ui) {
        let (width, height) = ui.size();
        let whole = Rect::new(0.0, 0.0, width, height);
        ui.fill(whole, 0.0, ui.theme.frame);
        self.draw_side(ui, height);

        // The page is a sheet that lies on the frame of the window.
        let sheet = Rect::new(SIDE, 0.0, width - SIDE, height);
        let round = ui.theme.corners * 1.5;
        let larger = Rect::new(sheet.x, 0.0, sheet.w + round, height + round);
        ui.fill(larger, round, ui.theme.background);
        let area = Rect::new(sheet.x, 8.0, sheet.w - 4.0, height - 8.0);
        let top = ui.begin_scroll("page", area);
        // Very long lines are hard to read.
        let width = (area.w - 56.0).min(780.0);
        let x = area.x + ((area.w - width) / 2.0).round();
        // Above the title, the category that the page belongs to.
        let categories = pages::categories();
        let category = categories.iter().find(|one| one.pages.contains(&self.page));
        let name = category.map_or("", |category| category.name);
        let above = Rect::new(x + 2.0, top + 14.0, width, 18.0);
        ui.text(above, Align::Left, ui.dim(SMALL), name);
        let title = Rect::new(x + 2.0, top + 30.0, width, 36.0);
        ui.text(title, Align::Left, ui.bold(23.0), self.page.label().1);
        let end = self.draw_page(ui, x, width, title.bottom() + 14.0);
        ui.end_scroll(end + 20.0);
    }

    /// The search and the list of pages.
    fn draw_side(&mut self, ui: &mut Ui, height: f32) {
        let field = Rect::new(12.0, 8.0, SIDE - 24.0, 34.0);
        let hint = t("Find a setting", "Najít nastavení");
        ui.field("find", field, &mut self.texts.find, hint, false, false);
        let mut wanted = None;
        let area = Rect::new(0.0, 48.0, SIDE - 4.0, height - 48.0);
        let mut y = ui.begin_scroll("side", area);
        let top = y;
        let mut in_use = None;
        if self.texts.find.trim().is_empty() {
            y += 4.0;
            let mut apps = false;
            for category in pages::categories() {
                if category.is_app && !apps {
                    apps = true;
                    y += 10.0;
                    let label = Rect::new(24.0, y, SIDE - 40.0, 20.0);
                    ui.text(
                        label,
                        Align::Left,
                        ui.dim(SMALL),
                        t("Our own apps", "Naše aplikace"),
                    );
                    y += 24.0;
                }
                let open = category.pages.contains(&self.page);
                let row = Rect::new(12.0, y, SIDE - 24.0, 36.0);
                let name = (category.name, category.is_app);
                let line = ui.line(name, row, Some(category.icon), category.name, false);
                if line.left() && !open {
                    wanted = category.pages.first().copied();
                }
                y += 38.0;
                // The one in use unfolds and shows what is in it.
                if !open || category.pages.len() < 2 {
                    if open {
                        let mark = Rect::new(row.x, row.y + 9.0, 3.0, row.h - 18.0);
                        ui.fill(mark, 1.5, ui.theme.accent);
                        in_use = Some((row.y - top, y - top));
                    }
                    continue;
                }
                let from = y;
                for page in &category.pages {
                    let row = Rect::new(38.0, y, SIDE - 50.0, 31.0);
                    let name = page.label().1;
                    let line = ui.line((name, "page"), row, None, name, *page == self.page);
                    if line.left() {
                        wanted = Some(*page);
                    }
                    y += 32.0;
                }
                let line = Rect::new(29.0, from + 2.0, 1.0, y - from - 5.0);
                ui.fill(line, 0.0, ui.theme.border);
                y += 6.0;
                in_use = Some((row.y - top, y - top));
            }
        } else {
            let found = pages::search(&self.texts.find);
            let enter = ui.input.key == Some(Key::Enter);
            if enter && ui.memory.focus == Some(desktop::ui::id("find")) {
                wanted = found.first().map(|(page, _)| *page);
            }
            for (index, (page, name)) in found.iter().enumerate() {
                let row = Rect::new(12.0, y, SIDE - 24.0, 34.0);
                let icon = Some(page.label().0);
                if ui.line(("found", index), row, icon, name, false).left() {
                    wanted = Some(*page);
                }
                y += 36.0;
            }
            if found.is_empty() {
                let row = Rect::new(24.0, y, SIDE - 40.0, 30.0);
                let text = t("Nothing found", "Nic nenalezeno");
                ui.text(row, Align::Left, ui.dim(SMALL), text);
            }
        }
        // Once after opening a page or resizing, so that one can still scroll away.
        if let Some((from, to)) = in_use.filter(|_| self.side_shows != Some((self.page, area.h))) {
            ui.scroll_to("side", area.h, from, to);
            ui.memory.moving = true;
            self.side_shows = Some((self.page, area.h));
        }
        ui.end_scroll(y + 6.0);
        if let Some(page) = wanted {
            self.texts.find.clear();
            self.open_page(page);
        }
    }

    /// The file was changed, by the taskbar or by hand.
    fn read_config(&mut self) {
        match Config::read() {
            Ok(Some(config)) if config != self.config => {
                let old = std::mem::replace(&mut self.config, config);
                self.texts = Texts::new(&self.config);
                self.config_changed(&old);
            }
            Ok(_) => {}
            Err(err) => eprintln!("The settings have a mistake: {err}"),
        }
    }

    fn config_changed(&mut self, old: &Config) {
        self.needs_draw = true;
        let new = &self.config;
        if new.language != old.language {
            lang::set(new.language);
            self.window.set_title(t("Settings", "Nastavení"));
        }
        let Some(painter) = &mut self.painter else {
            return;
        };
        if new.look.font != old.look.font
            && let Ok(fonts) = Fonts::new(&new.look.font)
        {
            painter.fonts = fonts;
        }
        if new.look.icon_theme != old.look.icon_theme {
            painter.icons = Icons::new(&new.look.icon_theme);
        }
        if new.look.dark != old.look.dark || new.look.accent != old.look.accent {
            painter.icons.clear();
        }
    }

    /// While the user chooses a shortcut, the window manager must not use the keys.
    fn want_all_keys(&mut self) {
        let wanted = self.memory.wants_all_keys;
        if !wanted {
            if let Some(all_keys) = self.all_keys.take() {
                all_keys.destroy();
            }
        } else if self.all_keys.is_none()
            && let (Some(manager), Some(seat)) = (&self.shortcut_manager, &self.seat)
        {
            let surface = self.window.wl_surface();
            self.all_keys = Some(manager.inhibit_shortcuts(surface, seat, &self.qh, ()));
        }
    }

    fn key(&mut self, event: &KeyEvent) {
        let (key, text) = key(event, self.modifiers.ctrl);
        let shortcut = shortcut(event, &self.modifiers);
        if key.is_some() || !text.is_empty() || shortcut.is_some() {
            self.run(Input {
                key,
                text,
                shortcut,
                ..Default::default()
            });
        }
    }
}

impl Dispatch<ShortcutManager, ()> for Settings {
    fn event(
        _: &mut Self,
        _: &ShortcutManager,
        event: <ShortcutManager as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // It has none.
        let _ = event;
    }
}

impl Dispatch<AllKeys, ()> for Settings {
    /// Whether it works at the moment. The window manager decides that.
    fn event(
        _: &mut Self,
        _: &AllKeys,
        _: AllKeysEvent,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl WindowHandler for Settings {
    fn request_close(&mut self, conn: &Connection, _: &QueueHandle<Self>, _: &Window) {
        // Nobody said that the new arrangement of the displays is fine.
        self.undo_displays();
        let _ = conn.flush();
        self.closed = true;
    }

    fn configure(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &Window,
        configure: WindowConfigure,
        _: u32,
    ) {
        let (width, height) = configure.new_size;
        let size = |new: Option<std::num::NonZeroU32>, old: u32, default: u32| match (new, old) {
            (Some(new), _) => new.get(),
            (None, 0) => default,
            (None, old) => old,
        };
        self.size = (
            size(width, self.size.0, SIZE.0),
            size(height, self.size.1, SIZE.1),
        );
        self.needs_draw = true;
    }
}

impl Touched for Settings {
    fn touch(&mut self) -> &mut Touch {
        &mut self.touch
    }

    fn loop_handle(&self) -> LoopHandle<'static, Self> {
        self.events.clone()
    }

    fn memory(&mut self, _: &WlSurface) -> Option<&mut Memory> {
        Some(&mut self.memory)
    }

    /// Also for a finger, which works like a mouse.
    fn mouse_event(&mut self, event: &PointerEvent) {
        if event.surface != *self.window.wl_surface() {
            return;
        }
        if let PointerEventKind::Enter { serial } = event.kind
            && let Some((_, Some(cursor))) = &self.mouse
        {
            cursor.set_shape(serial, Shape::Default);
        }
        let position = match event.kind {
            PointerEventKind::Leave { .. } => None,
            _ => Some((event.position.0 as f32, event.position.1 as f32)),
        };
        self.needs_draw |= self.memory.move_mouse(position) || self.memory.moving;
        let mut input = Input::default();
        match &event.kind {
            PointerEventKind::Press { button: code, .. } => input.press = button(*code),
            PointerEventKind::Release { button: code, .. } => input.release = button(*code),
            PointerEventKind::Axis { vertical, .. } => {
                let (pixels, wheel) = scroll(vertical);
                self.memory.scroll(pixels, wheel);
                self.needs_draw |= pixels != 0.0;
            }
            _ => return,
        }
        if input.press.is_some() || input.release.is_some() {
            self.run(input);
        }
    }
}

impl PointerHandler for Settings {
    fn pointer_frame(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlPointer,
        events: &[PointerEvent],
    ) {
        for event in events {
            self.mouse_event(event);
        }
    }
}

impl KeyboardHandler for Settings {
    fn enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
        _: &[u32],
        _: &[Keysym],
    ) {
    }

    fn leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: &WlSurface,
        _: u32,
    ) {
    }

    fn press_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(&event);
    }

    fn repeat_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        event: KeyEvent,
    ) {
        self.key(&event);
    }

    fn release_key(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        _: KeyEvent,
    ) {
    }

    fn update_modifiers(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlKeyboard,
        _: u32,
        modifiers: Modifiers,
        _: RawModifiers,
        _: u32,
    ) {
        self.modifiers = modifiers;
    }
}

impl CompositorHandler for Settings {
    fn scale_factor_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        scale: i32,
    ) {
        self.scale = scale.max(1) as f32;
        self.needs_draw = true;
    }

    fn transform_changed(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: Transform,
    ) {
    }

    /// The screen is ready for another picture.
    fn frame(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlSurface, _: u32) {
        self.waiting = false;
    }

    fn surface_enter(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }

    fn surface_leave(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: &WlSurface,
        _: &WlOutput,
    ) {
    }
}

impl SeatHandler for Settings {
    fn seat_state(&mut self) -> &mut SeatState {
        &mut self.seats
    }

    fn new_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}

    fn new_capability(
        &mut self,
        _: &Connection,
        qh: &QueueHandle<Self>,
        seat: WlSeat,
        capability: Capability,
    ) {
        self.seat = Some(seat.clone());
        match capability {
            Capability::Pointer if self.mouse.is_none() => {
                if let Ok(pointer) = self.seats.get_pointer(qh, &seat) {
                    let shapes = self.cursor_shapes.as_ref();
                    let cursor = shapes.map(|shapes| shapes.get_shape_device(&pointer, qh));
                    self.mouse = Some((pointer, cursor));
                }
            }
            Capability::Touch if self.touch.device.is_none() => {
                self.touch.device = self.seats.get_touch(qh, &seat).ok();
            }
            Capability::Keyboard if self.keyboard.is_none() => {
                let repeat =
                    Box::new(|settings: &mut Settings, _: &WlKeyboard, event| settings.key(&event));
                let events = self.events.clone();
                let seats = &mut self.seats;
                self.keyboard = seats
                    .get_keyboard_with_repeat(qh, &seat, None, events, repeat)
                    .ok();
            }
            _ => {}
        }
    }

    fn remove_capability(
        &mut self,
        _: &Connection,
        _: &QueueHandle<Self>,
        _: WlSeat,
        capability: Capability,
    ) {
        match capability {
            Capability::Pointer => {
                if let Some((pointer, cursor)) = self.mouse.take() {
                    if let Some(cursor) = cursor {
                        cursor.destroy();
                    }
                    pointer.release();
                }
                self.needs_draw |= self.memory.move_mouse(None);
            }
            Capability::Touch => {
                touch::cancel(self);
                if let Some(device) = self.touch.device.take() {
                    device.release();
                }
            }
            Capability::Keyboard => {
                if let Some(keyboard) = self.keyboard.take() {
                    keyboard.release();
                }
            }
            _ => {}
        }
    }

    fn remove_seat(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlSeat) {}
}

impl OutputHandler for Settings {
    fn output_state(&mut self) -> &mut OutputState {
        &mut self.outputs
    }

    fn new_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn update_output(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}

    fn output_destroyed(&mut self, _: &Connection, _: &QueueHandle<Self>, _: WlOutput) {}
}

impl ShmHandler for Settings {
    fn shm_state(&mut self) -> &mut Shm {
        &mut self.shm
    }
}

impl ProvidesRegistryState for Settings {
    fn registry(&mut self) -> &mut RegistryState {
        &mut self.registry
    }
    registry_handlers![OutputState, SeatState];
}

delegate_compositor!(Settings);
delegate_output!(Settings);
delegate_shm!(Settings);
delegate_seat!(Settings);
delegate_pointer!(Settings);
delegate_keyboard!(Settings);
handle_touch!(Settings);
delegate_xdg_shell!(Settings);
delegate_xdg_window!(Settings);
delegate_registry!(Settings);
