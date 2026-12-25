// SPDX-License-Identifier: GPL-3.0-only

//! The colors of the desktop: red, green, blue, opacity.

use crate::config::Config;

pub type Color = [u8; 4];

#[derive(Clone, Debug, PartialEq)]
pub struct Theme {
    pub dark: bool,
    pub accent: Color,
    /// For text on top of the accent color.
    pub on_accent: Color,
    /// The frame of a window. The window manager draws title bars in this color
    /// too, see `DARK` and `LIGHT` in src/shell/element/titlebar.rs.
    pub frame: Color,
    /// Behind everything in a window or a pop-up.
    pub background: Color,
    /// The box around some settings.
    pub card: Color,
    pub border: Color,
    pub text: Color,
    pub text_dim: Color,
    /// Buttons and text fields.
    pub control: Color,
    /// Laid over a button below the mouse, or that is held down.
    pub hover: Color,
    pub pressed: Color,
    pub corners: f32,
}

/// Suggestions for the accent color.
pub const ACCENTS: [&str; 10] = [
    "#4cc2ff", "#0078d4", "#8764b8", "#e3008c", "#e74856", "#f7630c", "#ffb900", "#10893e",
    "#00b7c3", "#7a7574",
];

/// Suggestions for a wallpaper of just one color.
pub const PLAIN: [&str; 6] = [
    "#1b1b1f", "#20303f", "#2b2440", "#1f3a2e", "#40262b", "#d8dde3",
];

impl Theme {
    pub fn new(config: &Config) -> Self {
        let accent = parse(&config.look.accent).unwrap_or([0x4c, 0xc2, 0xff, 0xff]);
        let on_accent = match brightness(accent) > 0.55 {
            true => [0x10, 0x10, 0x10, 0xff],
            false => [0xff; 4],
        };
        let corners = config.look.corners.clamp(0.0, 16.0);
        if config.look.dark {
            Theme {
                dark: true,
                accent,
                on_accent,
                frame: [0x0b, 0x0b, 0x0d, 0xff],
                background: [0x12, 0x12, 0x15, 0xff],
                card: [0x1b, 0x1b, 0x1f, 0xff],
                border: [0xff, 0xff, 0xff, 0x12],
                text: [0xf4, 0xf4, 0xf6, 0xff],
                text_dim: [0xff, 0xff, 0xff, 0x90],
                control: [0xff, 0xff, 0xff, 0x12],
                hover: [0xff, 0xff, 0xff, 0x10],
                pressed: [0xff, 0xff, 0xff, 0x08],
                corners,
            }
        } else {
            Theme {
                dark: false,
                accent,
                on_accent,
                frame: [0xe8, 0xe8, 0xec, 0xff],
                background: [0xf5, 0xf5, 0xf7, 0xff],
                card: [0xff, 0xff, 0xff, 0xff],
                border: [0x00, 0x00, 0x00, 0x18],
                text: [0x1a, 0x1a, 0x1a, 0xff],
                text_dim: [0x00, 0x00, 0x00, 0x98],
                control: [0x00, 0x00, 0x00, 0x0c],
                hover: [0x00, 0x00, 0x00, 0x0e],
                pressed: [0x00, 0x00, 0x00, 0x18],
                corners,
            }
        }
    }
}

/// Reads a color like "#4cc2ff".
pub fn parse(text: &str) -> Option<Color> {
    let digits = text.strip_prefix('#')?;
    if digits.len() != 6 || !digits.is_ascii() {
        return None;
    }
    let part = |at| u8::from_str_radix(&digits[at..at + 2], 16).ok();
    Some([part(0)?, part(2)?, part(4)?, 0xff])
}

/// How bright a color looks, from 0.0 to 1.0.
pub fn brightness([red, green, blue, _]: Color) -> f32 {
    (red as f32 * 0.299 + green as f32 * 0.587 + blue as f32 * 0.114) / 255.0
}

pub fn with_opacity([red, green, blue, _]: Color, opacity: f32) -> Color {
    [red, green, blue, (opacity.clamp(0.0, 1.0) * 255.0) as u8]
}

pub fn mix(a: Color, b: Color, amount: f32) -> Color {
    std::array::from_fn(|i| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * amount).round() as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colors() {
        assert_eq!(parse("#4cc2ff"), Some([0x4c, 0xc2, 0xff, 0xff]));
        assert_eq!(parse("4cc2ff"), None);
        assert_eq!(parse("#4cc2f"), None);
        assert_eq!(parse("#ěšabc"), None);
        for color in ACCENTS.iter().chain(&PLAIN) {
            assert!(parse(color).is_some());
        }
    }
}
