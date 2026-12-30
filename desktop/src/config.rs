// SPDX-License-Identifier: GPL-3.0-only

//! All settings. They are saved in ~/.config/desktop/settings.toml, which can
//! also be edited by hand: the taskbar follows every change right away.

use std::{
    collections::BTreeMap,
    env, fs, io,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

use crate::{live, theme};

pub use crate::start_look::{
    Layout, Part, StartLook, StartPlace, StartStyle, StartZone, TileSize, place_tiles,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub language: Language,
    pub look: Look,
    pub evening: Evening,
    pub animations: Animations,
    pub displays: Displays,
    pub taskbar: Taskbar,
    pub start: Start,
    pub desktop_icons: DesktopIcons,
    pub desktop_menu: DesktopMenu,
    pub widgets: Widgets,
    pub feedback: Feedback,
    pub clock: Clock,
    pub keyboard: Keyboard,
    pub mouse: Mouse,
    pub touchpad: Touchpad,
    pub notifications: Notifications,
    pub screenshot: Screenshot,
    pub copied: Copied,
    pub shortcuts: Vec<Shortcut>,
    pub idle: Idle,
    pub modules: Modules,
    pub updates: Updates,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Displays {
    /// The plug of the main monitor, like "DP-1". The icons, the widgets, the
    /// pop-ups and new games are there. Without one, it is the one on the left.
    pub main: String,
}

/// Warmer colors and dark mode, from one time until another.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Evening {
    pub night_light: NightLight,
    /// In percent.
    pub strength: u32,
    /// Switches to dark mode in the evening, and back in the morning.
    pub dark_mode: bool,
    /// Like "20:00".
    pub from: String,
    pub to: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NightLight {
    #[default]
    Off,
    Evening,
    Always,
}

impl Default for Evening {
    fn default() -> Self {
        Evening {
            night_light: NightLight::Off,
            strength: 50,
            dark_mode: false,
            from: "20:00".into(),
            to: "07:00".into(),
        }
    }
}

/// What was copied before, see `copied.rs` of the taskbar. It is only kept in
/// memory, never in a file.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Copied {
    pub on: bool,
    pub keep: usize,
}

impl Default for Copied {
    fn default() -> Self {
        Copied { on: true, keep: 25 }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Shortcut {
    /// Like "Super+Shift+B".
    pub keys: String,
    pub command: String,
}

/// How windows and menus appear. The window manager does the work.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Animations {
    pub on: bool,
    /// In percent: 200 is twice as fast.
    pub speed: u32,
    pub windows: AnimationStyle,
    /// The Start menu, and everything else that the taskbar opens.
    pub menus: AnimationStyle,
    pub lock: AnimationStyle,
    pub minimize: bool,
    pub move_windows: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AnimationStyle {
    None,
    Fade,
    Zoom,
    Slide,
    Bounce,
}

impl AnimationStyle {
    pub const ALL: [AnimationStyle; 5] = [
        AnimationStyle::None,
        AnimationStyle::Fade,
        AnimationStyle::Zoom,
        AnimationStyle::Slide,
        AnimationStyle::Bounce,
    ];
}

impl Default for Animations {
    fn default() -> Self {
        Animations {
            on: true,
            speed: 100,
            windows: AnimationStyle::Zoom,
            menus: AnimationStyle::Slide,
            lock: AnimationStyle::Fade,
            minimize: true,
            move_windows: true,
        }
    }
}

/// Pictures of the screen. They always go to the clipboard.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Screenshot {
    /// Also into a file.
    pub save: bool,
    /// Where to. Empty means "Screenshots" in the folder for pictures.
    pub folder: String,
    /// The mouse pointer is on it, too.
    pub pointer: bool,
}

impl Screenshot {
    pub fn folder(&self) -> PathBuf {
        match self.folder.as_str() {
            "" => crate::files::pictures_folder().join("Screenshots"),
            folder => PathBuf::from(folder),
        }
    }
}

impl Default for Screenshot {
    fn default() -> Self {
        Screenshot {
            save: true,
            folder: String::new(),
            pointer: false,
        }
    }
}

/// What is shown and played when the volume, the brightness and such change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Feedback {
    pub place: OsdPlace,
    /// How long the pop-up stays.
    pub seconds: f32,
    /// How loud the sounds are, from 0.0 to 1.0.
    pub loudness: f32,
    /// Also play the sound for sliders and the mouse wheel on the taskbar.
    pub on_taskbar: bool,
    pub volume: Cue,
    pub mute: Cue,
    pub microphone: Cue,
    pub brightness: Cue,
    pub keyboard_light: Cue,
}

/// For one kind of change.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub popup: bool,
    /// "off", a name from `sounds.rs`, or the path of a sound file.
    pub sound: String,
}

impl Cue {
    fn new(sound: &str) -> Self {
        Cue {
            popup: true,
            sound: sound.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OsdPlace {
    Top,
    Center,
    #[default]
    Bottom,
}

impl Default for Feedback {
    fn default() -> Self {
        Feedback {
            place: OsdPlace::Bottom,
            seconds: 1.5,
            loudness: 0.7,
            on_taskbar: true,
            volume: Cue::new("drop"),
            mute: Cue::new("low"),
            microphone: Cue::new("off"),
            brightness: Cue::new("off"),
            keyboard_light: Cue::new("off"),
        }
    }
}

/// Small things on the wallpaper, such as a clock.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Widgets {
    pub on: bool,
    /// Of their background, from 0.0 (see-through) to 1.0.
    pub opacity: f32,
    /// They can't be moved with the mouse.
    pub locked: bool,
    pub items: Vec<Widget>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Widget {
    pub kind: WidgetKind,
    /// Its upper left corner, in pixels from that of the screen.
    #[serde(default)]
    pub x: i32,
    #[serde(default)]
    pub y: i32,
    #[serde(default = "one")]
    pub size: f32,
}

fn one() -> f32 {
    1.0
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WidgetKind {
    Clock,
    /// With hands.
    AnalogClock,
    Calendar,
    /// How busy the computer is.
    Hardware,
    Battery,
}

impl WidgetKind {
    pub const ALL: [WidgetKind; 5] = [
        WidgetKind::Clock,
        WidgetKind::AnalogClock,
        WidgetKind::Calendar,
        WidgetKind::Hardware,
        WidgetKind::Battery,
    ];
}

impl Default for Widgets {
    fn default() -> Self {
        Widgets {
            on: true,
            opacity: 0.75,
            locked: false,
            items: Vec::new(),
        }
    }
}

/// What happens when nobody uses the computer.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Idle {
    /// Also when the lid is closed, or "Sleep" is chosen in the Start menu.
    pub lock_before_sleep: bool,
    pub plugged_in: Waits,
    pub on_battery: Waits,
}

/// After how many minutes. Zero means never.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Waits {
    pub screen_off: u32,
    pub lock: u32,
    pub sleep: u32,
}

impl Default for Idle {
    fn default() -> Self {
        Idle {
            lock_before_sleep: true,
            plugged_in: Waits {
                screen_off: 10,
                lock: 10,
                sleep: 0,
            },
            on_battery: Waits {
                screen_off: 5,
                lock: 5,
                sleep: 15,
            },
        }
    }
}

/// Newer versions of the desktop, see `updates.rs`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Updates {
    pub look_at_startup: bool,
}

impl Default for Updates {
    fn default() -> Self {
        Updates {
            look_at_startup: true,
        }
    }
}

/// Which program does what, see `modules.rs`.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Modules {
    pub taskbar: Choice,
    pub start: Choice,
    pub notifications: Choice,
    pub wallpaper: Choice,
    pub terminal: Choice,
    pub files: Choice,
    pub lock: Choice,
    pub screenshot: Choice,
    pub passwords: Choice,
    /// Commands that start together with the desktop.
    pub also_start: Vec<String>,
}

/// In the file it is "default", "off", or a command such as "waybar".
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Choice {
    /// The built-in one, or the first program that is installed.
    #[default]
    Default,
    Off,
    Run(String),
}

impl From<String> for Choice {
    fn from(text: String) -> Self {
        match text.trim() {
            "" | "default" => Choice::Default,
            "off" => Choice::Off,
            command => Choice::Run(command.into()),
        }
    }
}

impl From<Choice> for String {
    fn from(choice: Choice) -> Self {
        match choice {
            Choice::Default => "default".into(),
            Choice::Off => "off".into(),
            Choice::Run(command) => command,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    English,
    Czech,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Look {
    pub dark: bool,
    /// Like "#4cc2ff".
    pub accent: String,
    /// The path of a picture or a video, a color like "#203040", a moving one like
    /// "live:aurora" (see `live.rs`), or empty for a color gradient.
    pub wallpaper: String,
    pub wallpaper_fit: Fit,
    /// The most pictures that a moving wallpaper shows in a second. The slow
    /// ones take fewer.
    pub live_fps: u32,
    pub live_on_battery: OnBattery,
    pub font: String,
    pub icon_theme: String,
    /// The mouse pointer, or empty for the usual one.
    pub pointer_theme: String,
    /// How round corners are, in pixels.
    pub corners: f32,
}

/// What a moving wallpaper does while the computer runs on battery.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum OnBattery {
    /// One picture a minute, so that a clock in it is right.
    #[default]
    Still,
    /// At most `SLOW_FPS` pictures in a second.
    Slower,
    Same,
}

pub const SLOW_FPS: u32 = 10;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// Covers the screen, cuts off what doesn't fit.
    #[default]
    Fill,
    /// Shows the whole picture.
    Fit,
    Stretch,
    Center,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Taskbar {
    pub position: Edge,
    pub length: Length,
    pub visibility: Visibility,
    /// A gap around the bar, so that it doesn't touch the edge of the screen.
    pub floating: bool,
    /// The width, if the bar is on the side.
    pub height: f32,
    pub icon_size: f32,
    /// From 0.0 (see-through) to 1.0.
    pub opacity: f32,
    /// What is on the bar, in this order. For a bar on the side, "left" is the
    /// top end and "right" is the bottom end.
    pub left: Vec<Item>,
    pub middle: Vec<Item>,
    pub right: Vec<Item>,
    pub battery_percent: bool,
    /// On the Start button: "distribution" for the logo of the Linux that is
    /// installed, "squares", or the path of a picture.
    pub start_logo: String,
    pub start_logo_color: LogoColor,
    /// Names of files in /usr/share/applications, without ".desktop".
    pub pinned: Vec<String>,

    // From version 0.2, see `Taskbar::update`.
    #[serde(skip_serializing)]
    align: Option<String>,
    #[serde(skip_serializing)]
    start_button: Option<bool>,
    #[serde(skip_serializing)]
    items: Option<Vec<Item>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Edge {
    #[default]
    Bottom,
    Top,
    Left,
    Right,
}

impl Edge {
    /// The bar stands upright, its items are below each other.
    pub fn is_side(self) -> bool {
        matches!(self, Edge::Left | Edge::Right)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LogoColor {
    /// White, or black in light mode.
    #[default]
    Plain,
    Accent,
    /// As it is in the picture.
    Original,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Length {
    /// As wide as the screen.
    #[default]
    Full,
    /// As wide as what is on the bar.
    Fit,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Visibility {
    /// Maximized windows end where the bar starts.
    #[default]
    Always,
    /// Maximized windows go below the bar.
    Above,
    /// Only while the mouse is at the edge of the screen.
    Hide,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Item {
    Start,
    /// Pinned apps and open windows.
    Windows,
    /// Background apps, such as Steam or Discord.
    Apps,
    Keyboard,
    Bluetooth,
    Network,
    Microphone,
    Volume,
    Battery,
    Clock,
    Notifications,
    /// All windows next to each other, and the workspaces.
    Overview,
    /// Hides all windows, and brings them back.
    Desktop,
    /// An empty place.
    Space,
    /// A thin line.
    Line,
}

impl Item {
    pub const ALL: [Item; 15] = [
        Item::Start,
        Item::Windows,
        Item::Apps,
        Item::Keyboard,
        Item::Bluetooth,
        Item::Network,
        Item::Microphone,
        Item::Volume,
        Item::Battery,
        Item::Clock,
        Item::Notifications,
        Item::Overview,
        Item::Desktop,
        Item::Space,
        Item::Line,
    ];

    /// The others can only be on the bar once.
    pub fn many(self) -> bool {
        matches!(self, Item::Space | Item::Line)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Zone {
    Left,
    Middle,
    Right,
}

impl Zone {
    pub const ALL: [Zone; 3] = [Zone::Left, Zone::Middle, Zone::Right];
}

/// Where something is on the bar: the zone, and the position in it.
pub type Spot = (Zone, usize);

impl Taskbar {
    pub fn zone(&self, zone: Zone) -> &Vec<Item> {
        match zone {
            Zone::Left => &self.left,
            Zone::Middle => &self.middle,
            Zone::Right => &self.right,
        }
    }

    pub fn zone_mut(&mut self, zone: Zone) -> &mut Vec<Item> {
        match zone {
            Zone::Left => &mut self.left,
            Zone::Middle => &mut self.middle,
            Zone::Right => &mut self.right,
        }
    }

    pub fn find(&self, item: Item) -> Option<Spot> {
        Zone::ALL.into_iter().find_map(|zone| {
            let index = self.zone(zone).iter().position(|other| *other == item)?;
            Some((zone, index))
        })
    }

    pub fn remove(&mut self, (zone, index): Spot) -> Option<Item> {
        let items = self.zone_mut(zone);
        (index < items.len()).then(|| items.remove(index))
    }

    /// Returns where the item is then.
    pub fn insert(&mut self, item: Item, (zone, index): Spot) -> Spot {
        let items = self.zone_mut(zone);
        let index = index.min(items.len());
        items.insert(index, item);
        (zone, index)
    }

    /// `to` is a spot on the bar as it is before the move.
    pub fn move_item(&mut self, from: Spot, mut to: Spot) -> Spot {
        let Some(item) = self.remove(from) else {
            return from;
        };
        if from.0 == to.0 && from.1 < to.1 {
            to.1 -= 1;
        }
        self.insert(item, to)
    }

    /// The gap around a floating bar.
    pub fn gap(&self) -> f32 {
        if self.floating { 8.0 } else { 0.0 }
    }

    pub fn thickness(&self) -> f32 {
        self.height.clamp(28.0, 96.0)
    }

    /// Before version 0.3, only the items on the right side could be moved.
    fn update(&mut self) {
        let old_default = [
            Item::Apps,
            Item::Keyboard,
            Item::Network,
            Item::Microphone,
            Item::Volume,
            Item::Battery,
            Item::Clock,
        ];
        if let Some(items) = self.items.take().filter(|items| *items != old_default) {
            self.right = items;
            // Who chose the items doesn't expect a new one.
            self.middle.retain(|item| *item != Item::Overview);
        }
        if self.start_button.take() == Some(false)
            && let Some(spot) = self.find(Item::Start)
        {
            self.remove(spot);
        }
        if self.align.take().as_deref() == Some("left") {
            self.left = std::mem::take(&mut self.middle);
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Start {
    /// The name of the style that was chosen. It may have been changed since then.
    pub style: String,
    #[serde(flatten)]
    pub look: StartLook,
    pub pinned: Vec<String>,
    /// Of pinned apps, if they aren't medium.
    pub tile_sizes: BTreeMap<String, TileSize>,
    /// The user's own.
    pub styles: Vec<StartStyle>,
}

impl Start {
    /// How the chosen style looks without any changes.
    pub fn original(&self) -> Option<StartLook> {
        let own = self.styles.iter().find(|style| style.name == self.style);
        let ready = StartLook::ready_made().into_iter();
        own.map(|style| style.look.clone()).or_else(|| {
            ready
                .filter(|(name, ..)| *name == self.style)
                .map(|(.., look)| look)
                .next()
        })
    }
}

/// The files and folders on the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopIcons {
    pub on: bool,
    pub size: f32,
    /// Files that may start something although they aren't installed apps, see
    /// `trust.rs` of the taskbar.
    pub trusted: Vec<String>,
}

impl Default for DesktopIcons {
    fn default() -> Self {
        DesktopIcons {
            on: true,
            size: 48.0,
            trusted: Vec::new(),
        }
    }
}

/// The menu of a right click on the desktop.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DesktopMenu {
    pub on: bool,
    pub items: Vec<MenuItem>,
}

/// In the file: "terminal", { app = "firefox" }, or
/// { name = "Update", command = "kitty sudo pacman -Syu" }.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum MenuItem {
    Action(Action),
    App { app: String },
    Command { name: String, command: String },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Action {
    NewFolder,
    NewFile,
    /// Files that were copied before.
    Paste,
    SortIcons,
    Terminal,
    Files,
    Screenshot,
    Wallpaper,
    Widgets,
    Displays,
    Taskbar,
    Settings,
    /// Switches between dark and light.
    DarkMode,
    ShowDesktop,
    Lock,
    /// A thin line between other items.
    Line,
}

impl Action {
    pub const ALL: [Action; 16] = [
        Action::NewFolder,
        Action::NewFile,
        Action::Paste,
        Action::SortIcons,
        Action::Terminal,
        Action::Files,
        Action::Screenshot,
        Action::Wallpaper,
        Action::Widgets,
        Action::Displays,
        Action::Taskbar,
        Action::Settings,
        Action::DarkMode,
        Action::ShowDesktop,
        Action::Lock,
        Action::Line,
    ];
}

impl DesktopMenu {
    /// Whoever never changed the menu also gets what is new in it.
    fn update(&mut self) {
        let mut old = DesktopMenu::default().items;
        old.retain(|item| {
            let new = [Action::Paste, Action::Widgets].map(MenuItem::Action);
            !new.contains(item)
        });
        if self.items == old {
            self.items = DesktopMenu::default().items;
        }
    }
}

impl Default for DesktopMenu {
    fn default() -> Self {
        let items = [
            Action::NewFolder,
            Action::NewFile,
            Action::Paste,
            Action::SortIcons,
            Action::Line,
            Action::Terminal,
            Action::Files,
            Action::Line,
            Action::Displays,
            Action::Wallpaper,
            Action::Widgets,
            Action::Taskbar,
            Action::Line,
            Action::Settings,
        ];
        DesktopMenu {
            on: true,
            items: items.map(MenuItem::Action).to_vec(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Clock {
    pub hours_24: bool,
    pub seconds: bool,
    pub date: bool,
    /// See https://docs.rs/chrono/latest/chrono/format/strftime
    pub date_format: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Keyboard {
    /// Like "us", or "cz(qwerty)" for a variant.
    pub layouts: Vec<String>,
    /// Extra options, such as "grp:shifts_toggle" (both Shift keys switch).
    pub options: String,
    /// Milliseconds until a key that is held down repeats.
    pub repeat_delay: u32,
    /// How often it repeats in a second.
    pub repeat_rate: u32,
    /// Num Lock is on after starting the desktop.
    pub num_lock: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mouse {
    /// From -1.0 (slow) to 1.0 (fast).
    pub speed: f32,
    /// Fast movements go further than slow ones.
    pub acceleration: bool,
    /// The page follows the wheel like on a phone.
    pub natural_scroll: bool,
    pub scroll_speed: f32,
    pub left_handed: bool,
    pub pointer_size: u32,
    /// The pointer grows while the mouse is shaken.
    pub shake_to_find: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Touchpad {
    pub enabled: bool,
    pub off_with_mouse: bool,
    pub speed: f32,
    pub acceleration: bool,
    pub natural_scroll: bool,
    pub scroll_speed: f32,
    /// A light touch is a click.
    pub tap: bool,
    /// Two fingers are the right button. Otherwise, the bottom right corner is.
    /// Pressing it with two fingers is a right click. Otherwise, its lower right
    /// corner is. Tapping with two fingers always works.
    pub two_finger_click: bool,
    pub off_while_typing: bool,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifications {
    /// They only go to the list, except for urgent ones.
    pub do_not_disturb: bool,
    /// The same, while a game or a video fills the screen.
    pub quiet_in_fullscreen: bool,
    pub corner: Corner,
    /// How long they are on the screen.
    pub seconds: f32,
    /// Every app that has sent one so far.
    pub apps: Vec<NotifyingApp>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Corner {
    #[default]
    BottomRight,
    TopRight,
    BottomLeft,
    TopLeft,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct NotifyingApp {
    /// See `App::id`.
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub show: Show,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Show {
    /// On the screen, and in the list.
    #[default]
    Always,
    /// Only in the list.
    List,
    Never,
}

impl Notifications {
    pub fn show(&self, app: &str) -> Show {
        let known = self.apps.iter().find(|known| known.id == app);
        known.map_or(Show::Always, |app| app.show)
    }
}

impl Default for Notifications {
    fn default() -> Self {
        Notifications {
            do_not_disturb: false,
            quiet_in_fullscreen: true,
            corner: Corner::BottomRight,
            seconds: 6.0,
            apps: Vec::new(),
        }
    }
}

impl Default for Mouse {
    fn default() -> Self {
        Mouse {
            speed: 0.0,
            acceleration: true,
            natural_scroll: false,
            scroll_speed: 1.0,
            left_handed: false,
            pointer_size: 24,
            shake_to_find: true,
        }
    }
}

impl Default for Touchpad {
    fn default() -> Self {
        Touchpad {
            enabled: true,
            off_with_mouse: false,
            speed: 0.0,
            acceleration: true,
            natural_scroll: true,
            scroll_speed: 1.0,
            tap: true,
            two_finger_click: false,
            off_while_typing: true,
        }
    }
}

impl Default for Look {
    fn default() -> Self {
        Look {
            dark: true,
            accent: "#4cc2ff".into(),
            wallpaper: String::new(),
            wallpaper_fit: Fit::Fill,
            live_fps: 30,
            live_on_battery: OnBattery::Still,
            font: "Noto Sans".into(),
            icon_theme: "breeze-dark".into(),
            pointer_theme: String::new(),
            corners: 8.0,
        }
    }
}

impl Default for Taskbar {
    fn default() -> Self {
        Taskbar {
            position: Edge::Bottom,
            length: Length::Full,
            visibility: Visibility::Always,
            floating: false,
            height: 48.0,
            icon_size: 24.0,
            opacity: 1.0,
            left: Vec::new(),
            middle: vec![Item::Start, Item::Overview, Item::Windows],
            right: vec![
                Item::Apps,
                Item::Keyboard,
                Item::Bluetooth,
                Item::Network,
                Item::Microphone,
                Item::Volume,
                Item::Battery,
                Item::Clock,
                Item::Notifications,
            ],
            battery_percent: false,
            start_logo: "distribution".into(),
            start_logo_color: LogoColor::Plain,
            // Those that aren't installed don't show up.
            pinned: ["rexplorer", "rex", "kitty", "foot", "firefox"]
                .map(String::from)
                .to_vec(),
            align: None,
            start_button: None,
            items: None,
        }
    }
}

impl Default for Start {
    fn default() -> Self {
        Start {
            style: "horizon".into(),
            look: StartLook::default(),
            tile_sizes: BTreeMap::new(),
            styles: Vec::new(),
            pinned: [
                "rexplorer",
                "rex",
                "rcode",
                "rzip",
                "kitty",
                "foot",
                "firefox",
                "steam",
                "discord",
                crate::apps::SETTINGS_ID,
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl Default for Clock {
    fn default() -> Self {
        Clock {
            hours_24: true,
            seconds: false,
            date: true,
            date_format: "%d.%m.%Y".into(),
        }
    }
}

impl Default for Keyboard {
    fn default() -> Self {
        Keyboard {
            layouts: vec!["us".into()],
            options: String::new(),
            repeat_delay: 600,
            repeat_rate: 25,
            num_lock: false,
        }
    }
}

impl Config {
    /// How the wallpaper looks, if it moves.
    pub fn live(&self, on_battery: bool) -> live::Options {
        const ACCENT: theme::Color = [0x4c, 0xc2, 0xff, 0xff];
        let look = &self.look;
        let slower = on_battery && look.live_on_battery == OnBattery::Slower;
        let fps = look.live_fps.clamp(5, 60);
        live::Options {
            wallpaper: look.wallpaper.clone(),
            dark: look.dark,
            accent: theme::parse(&look.accent).unwrap_or(ACCENT),
            font: look.font.clone(),
            hours24: self.clock.hours_24,
            fps: if slower { fps.min(SLOW_FPS) } else { fps },
            fit: look.wallpaper_fit,
            blur: 0.0,
            dim: 0.0,
        }
    }
}

impl Clock {
    pub fn time_format(&self) -> &'static str {
        match (self.hours_24, self.seconds) {
            (true, false) => "%H:%M",
            (true, true) => "%H:%M:%S",
            (false, false) => "%-I:%M %p",
            (false, true) => "%-I:%M:%S %p",
        }
    }
}

/// ~/.config, or where the user moved it.
pub fn config_home() -> PathBuf {
    env::var_os("XDG_CONFIG_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".config")))
        .unwrap_or_else(|| "/tmp".into())
}

/// Where apps keep files of the user, such as icon themes and fonts.
pub fn data_home() -> PathBuf {
    env::var_os("XDG_DATA_HOME")
        .filter(|path| !path.is_empty())
        .map(PathBuf::from)
        .or_else(|| Some(env::home_dir()?.join(".local/share")))
        .unwrap_or_else(|| "/tmp".into())
}

pub fn folder() -> PathBuf {
    config_home().join("desktop")
}

pub fn file() -> PathBuf {
    folder().join("settings.toml")
}

impl Config {
    /// Reads the settings. `None` if there are none yet.
    pub fn read() -> io::Result<Option<Self>> {
        let text = match fs::read_to_string(file()) {
            Ok(text) => text,
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(err) => return Err(err),
        };
        let mut config = parse(&text).map_err(io::Error::other)?;
        config.fit_computer();
        Ok(Some(config))
    }

    /// A computer without a battery doesn't need to show one.
    fn fit_computer(&mut self) {
        if crate::system::power::is_laptop() {
            return;
        }
        let bar = &mut self.taskbar;
        for items in [&mut bar.left, &mut bar.middle, &mut bar.right] {
            items.retain(|item| *item != Item::Battery);
        }
        (self.widgets.items).retain(|widget| widget.kind != WidgetKind::Battery);
    }

    /// Reads the settings when a program starts.
    pub fn load() -> Self {
        match Self::read() {
            Ok(Some(config)) => config,
            Ok(None) => {
                let mut config = Config {
                    keyboard: system_keyboard(),
                    ..Default::default()
                };
                config.fit_computer();
                if env::var("LANG").is_ok_and(|lang| lang.starts_with("cs")) {
                    config.language = Language::Czech;
                }
                config.save();
                config
            }
            Err(err) => {
                // Keep a file with a mistake, it may have been edited by hand.
                eprintln!("{} has a mistake: {err}", file().display());
                let _ = fs::copy(file(), folder().join("settings.toml.broken"));
                Config::default()
            }
        }
    }

    pub fn save(&self) {
        let result = toml::to_string_pretty(self)
            .map_err(io::Error::other)
            .and_then(|text| write(&file(), &text));
        if let Err(err) = result {
            eprintln!("Couldn't save the settings: {err}");
        }
    }
}

fn parse(text: &str) -> Result<Config, toml::de::Error> {
    let mut config: Config = toml::from_str(text)?;
    config.taskbar.update();
    config.desktop_menu.update();
    Ok(config)
}

/// Writes a file in one step, so nobody ever reads half of it. Leaves it alone
/// if it has the right content already.
pub fn write(path: &Path, text: &str) -> io::Result<()> {
    if fs::read_to_string(path).is_ok_and(|old| old == text) {
        return Ok(());
    }
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(format!(".{}", std::process::id()));
    fs::write(&temporary, text)?;
    fs::rename(&temporary, path)
}

/// The keyboard layouts that were chosen when Linux was installed.
fn system_keyboard() -> Keyboard {
    let status = crate::system::output("localectl", &["status"]).unwrap_or_default();
    let get = |name: &str| {
        status
            .lines()
            .find_map(|line| line.trim().strip_prefix(name)?.strip_prefix(": "))
            .unwrap_or_default()
    };
    let mut variants = get("X11 Variant").split(',');
    let layouts: Vec<String> = get("X11 Layout")
        .split(',')
        .filter(|layout| !layout.is_empty())
        .map(|layout| match variants.next() {
            Some(variant) if !variant.is_empty() => format!("{layout}({variant})"),
            _ => layout.into(),
        })
        .collect();
    if layouts.is_empty() {
        return Keyboard::default();
    }
    Keyboard {
        layouts,
        options: get("X11 Options").into(),
        ..Default::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_saving() {
        let mut config = Config::default();
        config.taskbar.left = vec![Item::Clock, Item::Space, Item::Space];
        config.taskbar.visibility = Visibility::Hide;
        config.look.wallpaper = "/a \"b\".png".into();
        let text = toml::to_string_pretty(&config).unwrap();
        assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
    }

    #[test]
    fn styles_of_the_start_menu() {
        let mut start = Start::default();
        assert_eq!(start.original(), Some(start.look.clone()));
        for (name, _, look) in StartLook::ready_made() {
            start.style = name.into();
            assert_eq!(start.original(), Some(look));
        }
        start.look.corners = Some(3.0);
        start.styles.push(StartStyle {
            name: "Mine".into(),
            look: start.look.clone(),
        });
        start.tile_sizes.insert("rex".into(), TileSize::Wide);
        let text = toml::to_string_pretty(&start).unwrap();
        assert_eq!(toml::from_str::<Start>(&text).unwrap(), start);
        // From before there were styles.
        let old = "layout = \"list\"\ncolumns = 6\nicon_size = 24.0\nsearch = true";
        let start: Start = toml::from_str(old).unwrap();
        assert_eq!(start.look.layout, Layout::List);
        assert_eq!(start.look.icon_size, 24.0);
        assert_eq!(start.look.bottom, StartLook::default().bottom);
    }

    #[test]
    fn missing_settings_get_their_default() {
        let config: Config = toml::from_str("[look]\ndark = false\nunknown = 1").unwrap();
        assert!(!config.look.dark);
        assert_eq!(config.look.accent, Look::default().accent);
        assert_eq!(config.taskbar, Taskbar::default());
    }

    #[test]
    fn settings_of_version_0_2_still_work() {
        let old = "[taskbar]\nalign = \"left\"\nstart_button = false\nheight = 40.0\n\
                   items = [\"volume\", \"clock\"]";
        let taskbar = parse(old).unwrap().taskbar;
        assert_eq!(taskbar.height, 40.0);
        assert_eq!(taskbar.left, [Item::Windows]);
        assert!(taskbar.middle.is_empty());
        assert_eq!(taskbar.right, [Item::Volume, Item::Clock]);
        // Nothing was changed: use the new default, that has more on it.
        let old = "[taskbar]\nalign = \"center\"\nstart_button = true\nitems = [\"apps\", \
                   \"keyboard\", \"network\", \"microphone\", \"volume\", \"battery\", \"clock\"]";
        assert_eq!(parse(old).unwrap().taskbar, Taskbar::default());
    }

    #[test]
    fn notifications_of_an_app() {
        let text = "[notifications]\ncorner = \"top-left\"\n[[notifications.apps]]\nid = \"a\"\n\
                    name = \"A\"\n[[notifications.apps]]\nid = \"b\"\nname = \"B\"\nshow = \"never\"";
        let config = parse(text).unwrap();
        assert_eq!(config.notifications.corner, Corner::TopLeft);
        assert!(config.notifications.quiet_in_fullscreen);
        let show = ["a", "b", "new"].map(|app| config.notifications.show(app));
        assert_eq!(show, [Show::Always, Show::Never, Show::Always]);
        let saved = toml::to_string_pretty(&config).unwrap();
        assert_eq!(parse(&saved).unwrap(), config);
    }

    #[test]
    fn moving_items() {
        let new = || Taskbar {
            left: vec![Item::Start, Item::Windows, Item::Clock],
            middle: vec![],
            ..Default::default()
        };
        let mut bar = new();
        // In front of the clock, so after the windows.
        assert_eq!(
            bar.move_item((Zone::Left, 0), (Zone::Left, 2)),
            (Zone::Left, 1)
        );
        assert_eq!(bar.left, [Item::Windows, Item::Start, Item::Clock]);
        bar = new();
        assert_eq!(
            bar.move_item((Zone::Left, 2), (Zone::Left, 0)),
            (Zone::Left, 0)
        );
        assert_eq!(bar.left, [Item::Clock, Item::Start, Item::Windows]);
        bar = new();
        assert_eq!(
            bar.move_item((Zone::Left, 1), (Zone::Middle, 9)),
            (Zone::Middle, 0)
        );
        assert_eq!(bar.find(Item::Windows), Some((Zone::Middle, 0)));
        // Dropped where it was.
        bar = new();
        bar.move_item((Zone::Left, 1), (Zone::Left, 1));
        bar.move_item((Zone::Left, 1), (Zone::Left, 2));
        assert_eq!(bar, new());
    }

    #[test]
    fn an_unchanged_menu_gets_new_items() {
        let mut items = DesktopMenu::default().items;
        items.retain(|item| {
            ![Action::Paste, Action::Widgets]
                .map(MenuItem::Action)
                .contains(item)
        });
        let read = |items: &[MenuItem]| {
            let mut config = Config::default();
            config.desktop_menu.items = items.to_vec();
            parse(&toml::to_string_pretty(&config).unwrap()).unwrap()
        };
        assert_eq!(read(&items).desktop_menu, DesktopMenu::default());
        items.pop();
        assert_eq!(read(&items).desktop_menu.items, items);
    }

    #[test]
    fn widgets_and_feedback() {
        let text = "[feedback]\nloudness = 0.2\n[feedback.volume]\npopup = false\nsound = \"off\"\n\
                    [[widgets.items]]\nkind = \"analog-clock\"\nx = 40\n";
        let config = parse(text).unwrap();
        assert!(!config.feedback.volume.popup && config.feedback.mute.popup);
        let widget = &config.widgets.items[0];
        assert_eq!(
            (widget.kind, widget.x, widget.size),
            (WidgetKind::AnalogClock, 40, 1.0)
        );
        let saved = toml::to_string_pretty(&config).unwrap();
        assert_eq!(parse(&saved).unwrap(), config);
    }

    #[test]
    fn desktop_menu() {
        let config: Config = toml::from_str(
            "[desktop_menu]\nitems = ['terminal', 'dark-mode', { app = 'firefox' }, \
             { name = 'Update', command = 'kitty true' }]",
        )
        .unwrap();
        let items = &config.desktop_menu.items;
        assert!(config.desktop_menu.on);
        assert_eq!(items[1], MenuItem::Action(Action::DarkMode));
        let app = "firefox".to_string();
        assert_eq!(items[2], MenuItem::App { app });
        assert!(matches!(&items[3], MenuItem::Command { name, .. } if name == "Update"));
        // Whatever is in it, it can be saved and read again.
        for items in [vec![], items.clone(), items[2..].to_vec()] {
            let mut config = Config::default();
            config.desktop_menu.items = items;
            let text = toml::to_string_pretty(&config).unwrap();
            assert_eq!(toml::from_str::<Config>(&text).unwrap(), config);
        }
    }
}
