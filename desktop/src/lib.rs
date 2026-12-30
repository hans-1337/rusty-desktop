// SPDX-License-Identifier: GPL-3.0-only

//! What the taskbar and the Settings app share.
//!
//! - `config.rs`: all settings, and the file they are saved in
//! - `theme.rs`: the colors that follow from the settings
//! - `clipboard.rs`: copying and pasting
//! - `lang.rs`: English and Czech
//! - `canvas.rs`: draws shapes, text and pictures
//! - `icons.rs`: app icons and the small line icons
//! - `ui.rs`: buttons, switches, sliders and so on
//! - `live.rs`: wallpapers that move
//! - `start_look.rs`: the styles of the Start menu
//! - `recent.rs`: files and apps that were used last
//! - `sounds.rs`: short sounds, for example for the volume
//! - `batteries.rs`: when to use which of two batteries, for `rusty-battery`
//! - `panels.rs`: sound, Wi-Fi and battery, for the taskbar and for Settings
//! - `app_settings.rs`: pages of other apps in the Settings app
//! - `apps.rs`: finds installed apps and starts them
//! - `defaults.rs`: which app opens what
//! - `startup.rs`: apps that start after logging in
//! - `evening.rs`: night light, and dark mode in the evening
//! - `shortcuts.rs`: the user's own keyboard shortcuts
//! - `ini.rs`: changes single lines of files
//! - `updates.rs`: looks for a newer version of the desktop
//! - `modules.rs`: which parts can be replaced by other programs
//! - `system/`: sound, network, battery, background apps
//! - `cosmic.rs`: tells the window manager about our settings
//! - `touch.rs`: lets a finger do what the mouse does
//! - `wayland.rs`: puts drawings on the screen, reads the keyboard

pub mod app_settings;
pub mod apps;
pub mod batteries;
pub mod canvas;
pub mod clipboard;
pub mod config;
pub mod cosmic;
pub mod defaults;
pub mod evening;
pub mod files;
mod icon_theme;
pub mod icons;
pub mod ini;
pub mod lang;
pub mod live;
pub mod menus;
pub mod modules;
pub mod packs;
pub mod panels;
pub mod places;
pub mod recent;
pub mod shortcuts;
pub mod sounds;
pub mod start_look;
pub mod startup;
pub mod system;
pub mod theme;
pub mod touch;
pub mod ui;
pub mod updates;
pub mod wayland;
