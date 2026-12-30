// SPDX-License-Identifier: GPL-3.0-only

//! Icons of apps, and the small line icons of the desktop itself.

use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use resvg::usvg;
use tiny_skia::{ColorU8, FilterQuality, Pixmap, PixmapPaint, Transform};

use crate::{
    apps::App,
    canvas::{Canvas, Fonts, Rect, Style},
    files::read_small,
    icon_theme,
    theme::Color,
};

/// Where the wanted icon isn't in the chosen theme, it is searched here.
const OTHER_THEMES: [&str; 3] = ["breeze-dark", "Adwaita", "hicolor"];

pub struct Icons {
    pub theme: String,
    /// Finished icons of apps, by app and size.
    apps: HashMap<(String, u32), Pixmap>,
    /// By the setting, the size and the color.
    logos: HashMap<(String, u32, Option<Color>), Option<Pixmap>>,
    /// Of files, by the name of the icon and its size.
    files: HashMap<(String, u32), Pixmap>,
    lines: HashMap<(&'static str, u32, Color), Pixmap>,
}

impl Icons {
    pub fn new(theme: &str) -> Self {
        Icons {
            theme: theme.into(),
            apps: HashMap::new(),
            lines: HashMap::new(),
            logos: HashMap::new(),
            files: HashMap::new(),
        }
    }

    pub fn app(&mut self, fonts: &mut Fonts, app: &App, size: u32) -> &Pixmap {
        self.apps
            .entry((app.id.clone(), size))
            .or_insert_with(|| match app.id.as_str() {
                crate::apps::SETTINGS_ID => settings_icon(size),
                _ => find(&app.icon, &self.theme, size)
                    .and_then(|file| load(&file, size))
                    .unwrap_or_else(|| letter(fonts, app, size)),
            })
    }

    /// The first of these icons that the theme has. If it has none, our own
    /// drawing of a file or folder.
    pub fn file(&mut self, names: &[String], folder: bool, size: u32) -> &Pixmap {
        let key = names.first().cloned().unwrap_or_default();
        self.files.entry((key, size)).or_insert_with(|| {
            let files = names
                .iter()
                .filter_map(|name| find(name, &self.theme, size));
            let icon = files.filter_map(|file| load(&file, size)).next();
            icon.unwrap_or_else(|| match folder {
                true => line_icon("folder", size, [0xf5, 0xc2, 0x4c, 0xff]),
                false => line_icon("file", size, [0xe0, 0xe0, 0xe0, 0xff]),
            })
        })
    }

    /// One of the icons in `drawing`.
    pub fn line(&mut self, name: &'static str, size: u32, color: Color) -> &Pixmap {
        self.lines
            .entry((name, size, color))
            .or_insert_with(|| line_icon(name, size, color))
    }

    /// See `Taskbar::start_logo`. `None` for the squares, or if there is no such
    /// picture.
    pub fn logo(&mut self, logo: &str, size: u32, color: Option<Color>) -> Option<&Pixmap> {
        let key = (logo.to_string(), size, color);
        self.logos
            .entry(key)
            .or_insert_with(|| {
                let file = match logo {
                    "squares" => return None,
                    "distribution" => find(&distribution("LOGO")?, &self.theme, size)?,
                    path => path.into(),
                };
                let mut logo = load(&file, size)?;
                if let Some(color) = color {
                    paint_over(&mut logo, color);
                }
                Some(logo)
            })
            .as_ref()
    }

    pub fn clear(&mut self) {
        self.logos.clear();
        self.files.clear();
        self.apps.clear();
        self.lines.clear();
    }
}

/// Something about the Linux that is installed, such as its "NAME" or "LOGO".
pub fn distribution(what: &str) -> Option<String> {
    let text = fs::read_to_string("/etc/os-release").ok()?;
    let value = (text.lines())
        .filter_map(|line| line.split_once('='))
        .find(|(name, _)| *name == what)?;
    Some(value.1.trim_matches(['"', '\'']).to_string())
}

/// Gives all of a picture one color.
pub fn paint_over(picture: &mut Pixmap, [red, green, blue, _]: Color) {
    for pixel in picture.pixels_mut() {
        *pixel = ColorU8::from_rgba(red, green, blue, pixel.alpha()).premultiply();
    }
}

/// The line icons, drawn on a square of 16 by 16.
fn drawing(name: &str) -> &'static str {
    match name {
        "start" => {
            "<g fill='C' stroke='none'><rect x='1' y='1' width='6.5' height='6.5' rx='1'/>\
             <rect x='8.5' y='1' width='6.5' height='6.5' rx='1'/>\
             <rect x='1' y='8.5' width='6.5' height='6.5' rx='1'/>\
             <rect x='8.5' y='8.5' width='6.5' height='6.5' rx='1'/></g>"
        }
        "evening" => {
            "<path d='M12.6 9.8A5.6 5.6 0 1 1 6.4 2.6a4.5 4.5 0 0 0 6.2 7.2z'/>\
             <path d='M12 1.8v3M10.5 3.3h3'/>"
        }
        "clipboard" => {
            "<rect x='3' y='3' width='10' height='11' rx='1.5'/>\
             <path d='M6 1.9h4v2.3H6zM5.6 7.6h4.8M5.6 10.4h3.2'/>"
        }
        "shortcuts" => {
            "<path d='M5.8 5.8h4.4v4.4H5.8zM5.8 5.8H4.1a1.7 1.7 0 1 1 1.7-1.7zM10.2 5.8V4.1a1.7 1.7 0 1 1 1.7 1.7zM10.2 10.2h1.7a1.7 1.7 0 1 1-1.7 1.7zM5.8 10.2v1.7a1.7 1.7 0 1 1-1.7-1.7z'/>"
        }
        "apps" => {
            "<rect x='2' y='2' width='5' height='5' rx='1.4'/><rect x='9' y='2' width='5' height='5' rx='1.4'/>\
             <rect x='2' y='9' width='5' height='5' rx='1.4'/><circle cx='11.5' cy='11.5' r='2.5'/>"
        }
        "tasks" => "<path d='M1.6 8.6h2.8l1.8-5 3 9 2-6 1 2h2.2'/>",
        "startup" => "<path d='M8 10.2V5.4M5.9 7.4 8 5.2l2.1 2.2'/><circle cx='8' cy='8' r='6.2'/>",
        "packs" => "<path d='M3.4 13.6 6.9 3h2.2l3.5 10.6M4.7 9.8h6.6'/>",
        "hotspot" => {
            "<circle cx='8' cy='8.4' r='1.2'/>\
             <path d='M5.2 11.2a4 4 0 1 1 5.6 0M3.2 13.2a6.8 6.8 0 1 1 9.6 0'/>"
        }
        "vpn" => {
            "<path d='M8 1.8 2.8 3.7v4c0 3.2 2.2 5.4 5.2 6.5 3-1.1 5.2-3.3 5.2-6.5v-4zM5.7 8l1.7 1.7 3-3.2'/>"
        }
        "disk" => {
            "<rect x='1.8' y='4' width='12.4' height='8' rx='1.6'/>\
             <path d='M1.8 8.8h12.4M11.6 10.4v.1M9.4 10.4v.1'/>"
        }
        "printer" => {
            "<path d='M4.4 5.6V2.2h7.2v3.4M4.4 11.4H2.2V5.6h11.6v5.8h-2.2M4.4 9.2h7.2v4.6H4.4z'/>"
        }
        "overview" => {
            "<rect x='1.8' y='3.6' width='8' height='6.6' rx='1.3'/>\
             <path d='M12 5.8h1a1.2 1.2 0 0 1 1.2 1.2v4.2a1.2 1.2 0 0 1-1.2 1.2H7a1.2 1.2 0 0 1-1.2-1.2'/>"
        }
        "eject" => "<path d='M8 3 2.8 9.4h10.4zM2.8 12.6h10.4'/>",
        "home" => "<path d='M2.2 7.6 8 2.5l5.8 5.1M3.8 6.4v7h8.4v-7M6.6 13.4V9.6h2.8v3.8'/>",
        "download" => "<path d='M8 2v7.6M4.8 6.6 8 9.8l3.2-3.2M2.6 13.4h10.8'/>",
        "music" => {
            "<circle cx='4.6' cy='12' r='1.9'/><circle cx='11.4' cy='10.6' r='1.9'/>\
             <path d='M6.5 12V3.6l6.8-1.4v8.4'/>"
        }
        "video" => {
            "<rect x='1.6' y='3.6' width='12.8' height='8.8' rx='1.5'/>\
             <path d='M6.8 6v4l3.2-2z'/>"
        }
        "terminal" => {
            "<rect x='1.8' y='2.8' width='12.4' height='10.4' rx='1.5'/><path d='M4.4 6l2.2 2-2.2 2M8.2 10.4h3'/>"
        }
        "folder" => {
            "<path d='M1.8 4.6a1.2 1.2 0 0 1 1.2-1.2h3l1.5 1.7H13a1.2 1.2 0 0 1 1.2 1.2v5.1a1.2 1.2 0 0 1-1.2 1.2H3a1.2 1.2 0 0 1-1.2-1.2z'/>"
        }
        "file" => {
            "<path d='M9.4 1.8H4.6a1.2 1.2 0 0 0-1.2 1.2v10a1.2 1.2 0 0 0 1.2 1.2h6.8a1.2 1.2 0 0 0 1.2-1.2V5z M9.4 1.8V5h3.2'/>"
        }
        "files" => {
            "<rect x='1.8' y='2.8' width='12.4' height='10.4' rx='1.5'/><path d='M6 2.8v10.4M8.4 6h3.4M8.4 9h3.4'/>"
        }
        "sort" => {
            "<rect x='2.2' y='2.2' width='4' height='4' rx='1'/><rect x='2.2' y='9.8' width='4' height='4' rx='1'/><path d='M11.2 2.6v10.6M8.6 10.6l2.6 2.7 2.6-2.7'/>"
        }
        "edit" => "<path d='M10.6 2.6l2.8 2.8-7.8 7.8-3.4.6.6-3.4zM9 4.2 11.8 7'/>",
        "camera" => {
            "<path d='M2 5V3.2A1.2 1.2 0 0 1 3.2 2H5M11 2h1.8A1.2 1.2 0 0 1 14 3.2V5M14 11v1.8a1.2 1.2 0 0 1-1.2 1.2H11M5 14H3.2A1.2 1.2 0 0 1 2 12.8V11'/><circle cx='8' cy='8' r='2.4'/>"
        }
        "menu" => {
            "<rect x='3' y='1.8' width='10' height='12.4' rx='1.5'/><path d='M5.4 5h5.2M5.4 8h5.2M5.4 11h5.2'/>"
        }
        "search" => "<circle cx='7' cy='7' r='4.5'/><path d='M10.5 10.5 14 14'/>",
        "volume-off" => "<path d='M2 6h2.5L8 3v10L4.5 10H2zM10.5 6.2l3.6 3.6M14.1 6.2l-3.6 3.6'/>",
        "volume-low" => "<path d='M2 6h2.5L8 3v10L4.5 10H2zM10 6.3a2.5 2.5 0 0 1 0 3.4'/>",
        "volume" => {
            "<path d='M2 6h2.5L8 3v10L4.5 10H2zM10 6.3a2.5 2.5 0 0 1 0 3.4M11.8 4.4a5 5 0 0 1 0 7.2'/>"
        }
        "microphone" => {
            "<rect x='6' y='1.5' width='4' height='7.5' rx='2'/>\
             <path d='M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.5'/>"
        }
        "microphone-off" => {
            "<rect x='6' y='1.5' width='4' height='7.5' rx='2'/>\
             <path d='M3.5 7.5a4.5 4.5 0 0 0 9 0M8 12v2.5M2 2l12 12'/>"
        }
        "wifi-0" => {
            "<g opacity='.35'><path d='M1.5 6.2a9.4 9.4 0 0 1 13 0M4 8.9a5.8 5.8 0 0 1 8 0'/></g>\
             <circle cx='8' cy='12' r='1' fill='C'/>"
        }
        "wifi-1" => {
            "<g opacity='.35'><path d='M1.5 6.2a9.4 9.4 0 0 1 13 0'/></g>\
             <path d='M4 8.9a5.8 5.8 0 0 1 8 0'/><circle cx='8' cy='12' r='1' fill='C'/>"
        }
        "wifi-2" => {
            "<path d='M1.5 6.2a9.4 9.4 0 0 1 13 0M4 8.9a5.8 5.8 0 0 1 8 0'/>\
             <circle cx='8' cy='12' r='1' fill='C'/>"
        }
        "wifi-off" => {
            "<g opacity='.35'><path d='M1.5 6.2a9.4 9.4 0 0 1 13 0M4 8.9a5.8 5.8 0 0 1 8 0'/></g>\
             <circle cx='8' cy='12' r='1' fill='C'/><path d='M3 2.5l10 11'/>"
        }
        "wired" => {
            "<path d='M8 9V6.5M4 9h8M4 9v2.5M12 9v2.5'/><rect x='6' y='2' width='4' height='4'/><rect x='2.5' y='11' width='3' height='3'/><rect x='10.5' y='11' width='3' height='3'/>"
        }
        "settings" => {
            "<circle cx='8' cy='8' r='2.2'/>\
             <path d='M8 1.5v2M8 12.5v2M1.5 8h2M12.5 8h2M3.4 3.4l1.4 1.4M11.2 11.2l1.4 1.4M3.4 12.6l1.4-1.4M11.2 4.8l1.4-1.4'/>\
             <circle cx='8' cy='8' r='4.6'/>"
        }
        "power" => "<path d='M8 1.8v6M4.6 4a5.3 5.3 0 1 0 6.8 0'/>",
        "sleep" => "<path d='M13.5 9.6A6 6 0 1 1 6.4 2.5a4.8 4.8 0 0 0 7.1 7.1z'/>",
        "restart" => "<path d='M13.2 8A5.2 5.2 0 1 1 11 3.7M11.4 1.2v2.9H8.6'/>",
        "sign-out" => "<path d='M9.5 2.5h-6v11h6M6.5 8h7.5M11.3 5.2 14 8l-2.7 2.8'/>",
        "left" => "<path d='M10 3.5 5.5 8l4.5 4.5'/>",
        "right" => "<path d='M6 3.5 10.5 8 6 12.5'/>",
        "up" => "<path d='M3.5 10 8 5.5l4.5 4.5'/>",
        "down" => "<path d='M3.5 6 8 10.5 12.5 6'/>",
        "check" => "<path d='M3 8.5l3.2 3.2L13 4.8'/>",
        "close" => "<path d='M3.5 3.5l9 9M12.5 3.5l-9 9'/>",
        "crop" => "<path d='M4.5 1.5v10h10M1.5 4.5h10v10'/>",
        "minus" => "<path d='M3 8h10'/>",
        "calendar" => {
            "<rect x='2' y='3' width='12' height='11' rx='1.5'/><path d='M2 6.4h12M5.2 1.6v2.6M10.8 1.6v2.6'/>"
        }
        "plus" => "<path d='M8 3v10M3 8h10'/>",
        "sun" => {
            "<circle cx='8' cy='8' r='2.8'/>\
             <path d='M8 1.2v1.6M8 13.2v1.6M1.2 8h1.6M13.2 8h1.6M3.2 3.2l1.1 1.1M11.7 11.7l1.1 1.1M3.2 12.8l1.1-1.1M11.7 4.3l1.1-1.1'/>"
        }
        "picture" => {
            "<rect x='1.8' y='2.8' width='12.4' height='10.4' rx='1.5'/><circle cx='5.4' cy='6.2' r='1'/>\
             <path d='M2.5 12l3.6-3.4 2.2 2 2.6-2.8 3 3'/>"
        }
        "taskbar" => {
            "<rect x='1.8' y='2.8' width='12.4' height='10.4' rx='1.5'/><path d='M2 10.5h12M6 12h4'/>"
        }
        "keyboard" => {
            "<rect x='1' y='4' width='14' height='8.5' rx='1.5'/>\
             <path d='M4 6.8h.1M6.7 6.8h.1M9.3 6.8h.1M12 6.8h.1M5 9.8h6'/>"
        }
        "clock" => "<circle cx='8' cy='8' r='6'/><path d='M8 4.5V8l2.5 1.6'/>",
        "modules" => {
            "<rect x='2.2' y='2.2' width='4.9' height='4.9' rx='1'/><rect x='2.2' y='8.9' width='4.9' height='4.9' rx='1'/><rect x='8.9' y='8.9' width='4.9' height='4.9' rx='1'/><path d='M11.3 2.2v4.9M8.9 4.65h4.9'/>"
        }
        "info" => "<circle cx='8' cy='8' r='6'/><path d='M8 7.3v3.7M8 5v.1'/>",
        "user" => "<circle cx='8' cy='5.3' r='2.8'/><path d='M2.8 14a5.3 5.3 0 0 1 10.4 0'/>",
        "leaf" => {
            "<path d='M3 13C3 6 7 3 13.5 2.8 13.6 9.5 10 12.6 5 11.4M3 13c1.5-3.5 3.5-5 6.5-6.2'/>"
        }
        "balance" => "<path d='M2.5 11.5a6 6 0 1 1 11 0M8 10.5V6'/>",
        "bell" => {
            "<path d='M3 11.4c1-.9 1.3-1.9 1.3-4.2a3.7 3.7 0 0 1 7.4 0c0 2.3.3 3.3 1.3 4.2zM6.7 13.6a1.5 1.5 0 0 0 2.6 0'/>"
        }
        "bell-off" => {
            "<path d='M4.6 5.5a4 4 0 0 0-.3 1.7c0 2.3-.3 3.3-1.3 4.2h8.2M6 4.1a3.7 3.7 0 0 1 5.7 3.1c0 1 .1 1.8.2 2.4M6.7 13.6a1.5 1.5 0 0 0 2.6 0M2.4 2.4l11.2 11.2'/>"
        }
        "keyboard-light" => {
            "<rect x='1' y='7' width='14' height='7' rx='1.5'/><path d='M4 9.5h.1M6.7 9.5h.1M9.3 9.5h.1M12 9.5h.1M5.5 11.8h5M8 1.6v2.6M3.6 2.8l1.3 1.9M12.4 2.8l-1.3 1.9'/>"
        }
        "widgets" => {
            "<rect x='1.8' y='2.2' width='7' height='5' rx='1.1'/><rect x='1.8' y='9' width='4.2' height='4.8' rx='1.1'/><rect x='7.8' y='9' width='6.4' height='4.8' rx='1.1'/><circle cx='12' cy='4.7' r='2.3'/>"
        }
        "popup" => {
            "<rect x='1.8' y='2.8' width='12.4' height='10.4' rx='1.5'/><rect x='4.4' y='8.6' width='7.2' height='2.2' rx='1.1' fill='C'/>"
        }
        "code" => "<path d='M5.2 4.4 1.8 8l3.4 3.6M10.8 4.4 14.2 8l-3.4 3.6M9.2 2.8 6.8 13.2'/>",
        "archive" => {
            "<rect x='1.8' y='2.6' width='12.4' height='3.4' rx='1'/><path d='M2.8 6v6.2a1.2 1.2 0 0 0 1.2 1.2h8a1.2 1.2 0 0 0 1.2-1.2V6M6.4 8.6h3.2'/>"
        }
        "speed" => "<path d='M2.4 11.6a6 6 0 1 1 11.2 0M8 9.6l3-3.4M7.2 9.8h1.6'/>",
        "copy" => {
            "<rect x='5.4' y='5.4' width='8.4' height='8.4' rx='1.3'/><path d='M3.6 10.6a1.3 1.3 0 0 1-1.3-1.3V3.6a1.3 1.3 0 0 1 1.3-1.3h5.7a1.3 1.3 0 0 1 1.3 1.3'/>"
        }
        "cut" => {
            "<circle cx='4' cy='12' r='1.9'/><circle cx='12' cy='12' r='1.9'/><path d='M5.1 10.4 11.6 2M10.9 10.4 4.4 2'/>"
        }
        "paste" => {
            "<rect x='3' y='3' width='10' height='11' rx='1.3'/><path d='M6 3a2 2 0 0 1 4 0v1.4H6z'/>"
        }
        "palette" => {
            "<path d='M8 1.9a6.1 6.1 0 1 0 0 12.2c1.4 0 1.7-1 1.2-1.9-.6-1.1.1-2 1.3-2h1.7c1.2 0 1.9-.8 1.9-2.2A6.1 6.1 0 0 0 8 1.9z'/><path d='M4.9 8.2v.1M6.6 5.2v.1M9.9 5.1v.1'/>"
        }
        "motion" => {
            "<rect x='6.2' y='4' width='8' height='8' rx='1.6'/><path d='M1.4 5.6h2.6M2.4 8h1.6M1.4 10.4h2.6'/>"
        }
        "bolt" => "<path d='M9.2 1.8 3.8 9h3.6l-.8 5.2L12.2 7H8.5z'/>",
        "lock" => {
            "<rect x='3.2' y='7' width='9.6' height='7' rx='1.3'/><path d='M5.2 7V5a2.8 2.8 0 0 1 5.6 0v2'/>"
        }
        "battery" => "<rect x='1.2' y='4.5' width='12' height='7' rx='1.6'/><path d='M14.9 7v2'/>",
        "pin" => {
            "<path d='M9.6 1.9l4.5 4.5-2.8.8-2.9 2.9-.4 2.6L3.3 8l2.6-.4 2.9-2.9zM5.6 10.4 2 14'/>"
        }
        "window" => "<rect x='2' y='2.8' width='12' height='10.4' rx='1.5'/><path d='M2 5.8h12'/>",
        "bluetooth" => "<path d='M4.8 5 11 10.8 8 13.6V2.4l3 2.8L4.8 11'/>",
        "mouse" => "<rect x='4.2' y='1.8' width='7.6' height='12.4' rx='3.8'/><path d='M8 4.6v2'/>",
        "touchpad" => {
            "<rect x='1.8' y='3' width='12.4' height='10' rx='1.6'/><path d='M1.8 10h12.4M8 10v3'/>"
        }
        "display" => {
            "<rect x='1.8' y='2.6' width='12.4' height='8.4' rx='1.2'/><path d='M5.5 13.6h5M8 11v2.6'/>"
        }
        "users" => {
            "<circle cx='6' cy='5.6' r='2.5'/><path d='M1.6 13.4a4.5 4.5 0 0 1 8.8 0\
             M10.4 3.4a2.5 2.5 0 0 1 0 4.4M12 9.6a4.5 4.5 0 0 1 2.4 3.8'/>"
        }
        "headphones" => {
            "<path d='M2.6 10V8a5.4 5.4 0 0 1 10.8 0v2'/><rect x='2' y='9' width='2.8' height='4.6' \
             rx='1'/><rect x='11.2' y='9' width='2.8' height='4.6' rx='1'/>"
        }
        "phone" => {
            "<rect x='4.6' y='1.6' width='6.8' height='12.8' rx='1.4'/><path d='M7.2 12.4h1.6'/>"
        }
        "gamepad" => {
            "<rect x='1.4' y='4.6' width='13.2' height='7.4' rx='3.4'/><path d='M5 6.8v3M3.5 8.3h3\
             M10.6 7.2v.1M12 9v.1'/>"
        }
        "desktop" => "<path d='M2 3.4h12v7.4H2zM2 13.4h12'/>",
        "tray" => {
            "<rect x='2' y='6.2' width='3.4' height='3.6' rx='.8'/><rect x='6.4' y='6.2' width='3.4' \
             height='3.6' rx='.8'/><rect x='10.8' y='6.2' width='3.4' height='3.6' rx='.8'/>"
        }
        "space" => "<path d='M2.4 6v4h11.2V6'/>",
        "line" => "<path d='M8 3v10'/>",
        "trash" => "<path d='M2.8 4.4h10.4M6 4.4V2.6h4v1.8M4 4.4l.6 9h6.8l.6-9M6.8 7v4M9.2 7v4'/>",
        "globe" => {
            "<circle cx='8' cy='8' r='6'/><path d='M2 8h12M8 2c4 4 4 8 0 12M8 2c-4 4-4 8 0 12'/>"
        }
        _ => "",
    }
}

fn line_icon(name: &str, size: u32, [red, green, blue, opacity]: Color) -> Pixmap {
    let color = format!("#{red:02x}{green:02x}{blue:02x}");
    let text = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 16 16'>\
         <g opacity='{}' fill='none' stroke='{color}' stroke-width='1.1' stroke-linecap='round' \
         stroke-linejoin='round'>{}</g></svg>",
        opacity as f32 / 255.0,
        drawing(name).replace("'C'", &format!("'{color}'")),
    );
    svg(text.as_bytes(), size).unwrap_or_else(|| empty(size))
}

fn empty(size: u32) -> Pixmap {
    Pixmap::new(size.max(1), size.max(1)).expect("the size isn't zero")
}

fn svg(data: &[u8], size: u32) -> Option<Pixmap> {
    let tree = usvg::Tree::from_data(data, &usvg::Options::default(), &Default::default()).ok()?;
    let mut picture = Pixmap::new(size, size)?;
    let (width, height) = (tree.size().width(), tree.size().height());
    let zoom = size as f32 / width.max(height);
    let transform = Transform::from_scale(zoom, zoom).post_translate(
        (size as f32 - width * zoom) / 2.0,
        (size as f32 - height * zoom) / 2.0,
    );
    resvg::render(&tree, transform, &mut picture.as_mut());
    Some(picture)
}

pub fn load(file: &Path, size: u32) -> Option<Pixmap> {
    let data = read_small(file).ok()?;
    match data.starts_with(b"\x89PNG") {
        true => resize(Pixmap::decode_png(&data).ok()?, size),
        false => svg(&data, size),
    }
}

pub fn find(icon: &str, theme: &str, size: u32) -> Option<PathBuf> {
    if icon.is_empty() {
        return None;
    }
    if icon.starts_with('/') {
        return Some(icon.into());
    }
    std::iter::once(theme)
        .chain(OTHER_THEMES)
        .find_map(|theme| icon_theme::find(icon, theme, size))
}

pub fn resize(mut picture: Pixmap, size: u32) -> Option<Pixmap> {
    // Halve large pictures first, or most of their pixels would be ignored.
    while picture.width().max(picture.height()) >= size * 2 {
        let (width, height) = (picture.width() / 2, picture.height() / 2);
        picture = scaled(&picture, width.max(1), height.max(1))?;
    }
    if picture.width() == size && picture.height() == size {
        return Some(picture);
    }
    scaled(&picture, size, size)
}

/// The picture as large as possible, in the middle.
pub fn scaled(picture: &Pixmap, width: u32, height: u32) -> Option<Pixmap> {
    let mut result = Pixmap::new(width, height)?;
    let zoom = (width as f32 / picture.width() as f32).min(height as f32 / picture.height() as f32);
    let transform = Transform::from_scale(zoom, zoom).post_translate(
        (width as f32 - picture.width() as f32 * zoom) / 2.0,
        (height as f32 - picture.height() as f32 * zoom) / 2.0,
    );
    let paint = PixmapPaint {
        quality: FilterQuality::Bilinear,
        ..Default::default()
    };
    result.draw_pixmap(0, 0, picture.as_ref(), &paint, transform, None);
    Some(result)
}

/// For apps without an icon: the first letter of the name.
fn letter(fonts: &mut Fonts, app: &App, size: u32) -> Pixmap {
    let side = size as f32;
    let mut canvas = Canvas::new(Rect::new(0.0, 0.0, side, side), 1.0);
    canvas.fill(canvas.area(), side / 6.0, [0x00, 0x5f, 0xb8, 0xff]);
    let letter = app.name.chars().find(|char| char.is_alphanumeric());
    let letter = letter.unwrap_or('?').to_uppercase().to_string();
    let style = Style {
        size: side * 0.6,
        bold: true,
        color: [0xff; 4],
    };
    let x = (side - fonts.width(&letter, style.size, true)) / 2.0;
    canvas.text(fonts, &letter, style, x, side / 2.0);
    canvas.image
}

fn settings_icon(size: u32) -> Pixmap {
    let side = size as f32;
    let mut canvas = Canvas::new(Rect::new(0.0, 0.0, side, side), 1.0);
    canvas.fill(canvas.area(), side / 6.0, [0x5c, 0x66, 0x70, 0xff]);
    let inner = (side * 0.7).round();
    let gear = line_icon("settings", inner as u32, [0xff; 4]);
    let margin = (side - inner) / 2.0;
    canvas.picture(margin, margin, gear.as_ref());
    canvas.image
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_icons_can_be_drawn() {
        let source = include_str!("icons.rs");
        let names = source
            .split("fn drawing")
            .nth(1)
            .unwrap()
            .split("_ => \"\"")
            .next()
            .unwrap()
            .lines()
            .filter_map(|line| line.trim().strip_prefix('"')?.split_once("\" =>"))
            .map(|(name, _)| name);
        let mut count = 0;
        for name in names {
            let icon = line_icon(name, 16, [255; 4]);
            assert!(
                icon.pixels().iter().any(|pixel| pixel.alpha() > 0),
                "{name}"
            );
            count += 1;
        }
        assert!(count > 30);
    }
}
