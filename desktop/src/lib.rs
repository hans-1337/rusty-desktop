// SPDX-License-Identifier: GPL-3.0-only

//! What the taskbar and the Settings app share.
//!
//! - `config.rs`: all settings, and the file they are saved in
//! - `theme.rs`: the colors that follow from the settings
//! - `lang.rs`: English and Czech
//! - `canvas.rs`: draws shapes, text and pictures
//! - `icons.rs`: app icons and the small line icons
//! - `ui.rs`: buttons, switches, sliders and so on
//! - `panels.rs`: sound, Wi-Fi and battery, for the taskbar and for Settings
//! - `apps.rs`: finds installed apps and starts them
//! - `modules.rs`: which parts can be replaced by other programs
//! - `system/`: sound, network, battery, background apps
//! - `cosmic.rs`: tells the window manager about our settings
//! - `touch.rs`: lets a finger do what the mouse does
//! - `wayland.rs`: puts drawings on the screen, reads the keyboard

pub mod apps;
pub mod canvas;
pub mod config;
pub mod cosmic;
pub mod files;
pub mod icons;
pub mod lang;
pub mod menus;
pub mod modules;
pub mod panels;
pub mod system;
pub mod theme;
pub mod touch;
pub mod ui;
pub mod wayland;
