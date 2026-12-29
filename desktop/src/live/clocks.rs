// SPDX-License-Identifier: GPL-3.0-only

//! Wallpapers that have the time in the picture.

use std::f32::consts::{PI, TAU};

use chrono::{DateTime, Local, Timelike};

use super::{
    Options,
    scenes::{Colors, Dice, Scene, Water, blend, pack, parts, slope, spot},
};
use crate::{
    canvas::{Canvas, Fonts, Rect, Style},
    theme::mix,
};

/// The time as a text, and where it covers the picture.
struct Digits {
    fonts: Option<Fonts>,
    hours24: bool,
    /// What the mask shows now.
    shown: String,
    /// How much each pixel is covered, from 0 to 255.
    mask: Vec<u8>,
    /// The part of the picture that the text is in.
    left: usize,
    top: usize,
    width: usize,
}

impl Digits {
    fn new(options: &Options) -> Self {
        let fonts = Fonts::new(&options.font).or_else(|_| Fonts::new("sans"));
        Digits {
            fonts: fonts.ok(),
            hours24: options.hours24,
            shown: String::new(),
            mask: Vec::new(),
            left: 0,
            top: 0,
            width: 0,
        }
    }

    /// Writes the time around `middle`, at most as large as `most`. Tells
    /// whether it changed.
    fn update(&mut self, now: &DateTime<Local>, middle: (f32, f32), most: (f32, f32)) -> bool {
        let text = match self.hours24 {
            true => now.format("%H:%M"),
            false => now.format("%-I:%M"),
        }
        .to_string();
        let Some(fonts) = self.fonts.as_mut().filter(|_| text != self.shown) else {
            return false;
        };
        // Measured with a size of 100, then made as large as possible.
        // Digits are about 0.72 times as high as the size of the text.
        let size = (most.0 / fonts.width(&text, 100.0, true) * 100.0).min(most.1 / 0.72);
        let width = fonts.width(&text, size, true).ceil() + 2.0;
        let height = size.ceil();
        let mut canvas = Canvas::new(Rect::new(0.0, 0.0, width, height), 1.0);
        let style = Style {
            size,
            bold: true,
            color: [0xff; 4],
        };
        canvas.text(fonts, &text, style, 1.0, height / 2.0);
        let pixels = canvas.image.pixels();
        self.mask = pixels.iter().map(|pixel| pixel.alpha()).collect();
        self.width = canvas.image.width() as usize;
        self.left = (middle.0 - width / 2.0).max(0.0) as usize;
        self.top = (middle.1 - height / 2.0).max(0.0) as usize;
        self.shown = text;
        true
    }

    /// Lays a color over the picture where the text is. `color` gets how far
    /// down in the text it is, from 0.0 to 1.0.
    fn draw(&self, pixels: &mut [u32], width: usize, color: impl Fn(f32) -> [f32; 3]) {
        let rows = self.mask.len() / self.width.max(1);
        for (y, row) in self.mask.chunks_exact(self.width.max(1)).enumerate() {
            let color = color(y as f32 / rows as f32);
            let start = (self.top + y) * width + self.left;
            let room = width.saturating_sub(self.left);
            let Some(pixels) = pixels.get_mut(start..start + room.min(self.width)) else {
                return;
            };
            let full = pack(color);
            for (pixel, cover) in pixels.iter_mut().zip(row) {
                match cover {
                    0 => {}
                    255 => *pixel = full,
                    _ => *pixel = blend(*pixel, color, *cover as f32 / 255.0),
                }
            }
        }
    }

    /// Places that are spread evenly over the text.
    fn points(&self, count: usize, dice: &mut Dice) -> Vec<(f32, f32)> {
        let covered: Vec<usize> = (0..self.mask.len())
            .filter(|place| self.mask[*place] > 128)
            .collect();
        let part = covered.len() as f32 / count as f32;
        (0..count)
            .filter_map(|index| {
                let place = covered.get(((index as f32 + dice.roll()) * part) as usize)?;
                let (x, y) = (place % self.width, place / self.width);
                Some(((self.left + x) as f32, (self.top + y) as f32))
            })
            .collect()
    }
}

/// The time stands in the water.
pub fn tide(options: &Options, width: usize, height: usize) -> Scene {
    let colors = Colors::new(options);
    let (w, h) = (width as f32, height as f32);
    let glow = if colors.dark { 0.30 } else { 0.22 };
    let sky = slope(
        mix(colors.back, colors.accent, 0.04),
        mix(colors.back, colors.accent, glow),
        width,
        height,
    );
    let strong = if colors.dark {
        [0xff; 4]
    } else {
        colors.accent
    };
    let (top, bottom) = (
        parts(mix(strong, colors.accent, 0.08)),
        parts(colors.accent),
    );
    let mut digits = Digits::new(options);
    let mut water = Water::new(colors, width, 4);
    Box::new(move |moment, pixels| {
        digits.update(&moment.now, (w * 0.5, h * 0.40), (w * 0.72, h * 0.36));
        pixels.copy_from_slice(&sky);
        digits.draw(pixels, width, |down| {
            std::array::from_fn(|i| top[i] + (bottom[i] - top[i]) * down)
        });
        water.flow(moment.time, height, 0.55, 0.11);
        water.draw(width, pixels);
    })
}

/// Three rings: hours, minutes and seconds, with the time in the middle.
pub fn orbit(options: &Options, width: usize, height: usize) -> Scene {
    let colors = Colors::new(options);
    let (w, h) = (width as f32, height as f32);
    let sky = slope(
        colors.back,
        mix(colors.back, colors.accent, 0.12),
        width,
        height,
    );
    let middle = (w * 0.5, h * 0.42);
    let unit = w.min(h);
    let text = parts(match colors.dark {
        true => [0xf6, 0xf7, 0xfa, 0xff],
        false => [0x16, 0x18, 0x20, 0xff],
    });
    let rings = [(0.33, 0.0), (0.29, 0.10), (0.25, -0.12)].map(|(radius, turn)| {
        let color = colors.turned(turn);
        let track = parts(mix(colors.back, color, 0.22));
        (radius * unit, parts(color), track)
    });
    let half = (0.006 * unit).max(1.0);
    let places = rings.map(|(radius, ..)| ring(width, height, middle, radius, half));
    let mut digits = Digits::new(options);
    Box::new(move |moment, pixels| {
        digits.update(&moment.now, middle, (unit * 0.36, unit * 0.16));
        pixels.copy_from_slice(&sky);
        digits.draw(pixels, width, |_| text);
        let now = &moment.now;
        // A leap second would make it more than a second.
        let second = now.second() as f32 + (now.timestamp_subsec_millis().min(999) as f32) / 1000.0;
        let minute = now.minute() as f32 + second / 60.0;
        let hour = (now.hour() % 12) as f32 + minute / 60.0;
        let full = [hour / 12.0, minute / 60.0, second / 60.0];
        for (((radius, color, track), full), places) in rings.into_iter().zip(full).zip(&places) {
            for (index, cover, part) in places {
                let color = if *part <= full { color } else { track };
                pixels[*index] = blend(pixels[*index], color, *cover);
            }
            let angle = full * TAU - PI / 2.0;
            let end = (
                middle.0 + angle.cos() * radius,
                middle.1 + angle.sin() * radius,
            );
            spot(pixels, width, end, half * 7.0, color, 0.5);
            spot(pixels, width, end, half * 3.2, text, 1.0);
        }
    })
}

/// The pixels of a ring: where, how much of it is covered, and how far around it
/// is, from 0.0 at the top to 1.0.
fn ring(
    width: usize,
    height: usize,
    (x, y): (f32, f32),
    radius: f32,
    half: f32,
) -> Vec<(usize, f32, f32)> {
    let mut places = Vec::new();
    for row in 0..height {
        for column in 0..width {
            let (dx, dy) = (column as f32 + 0.5 - x, row as f32 + 0.5 - y);
            let cover = half + 0.5 - (dx.hypot(dy) - radius).abs();
            if cover > 0.0 {
                let part = (dx.atan2(-dy) / TAU).rem_euclid(1.0);
                places.push((row * width + column, cover.min(1.0), part));
            }
        }
    }
    places
}

/// Stars form the time. Every minute, they fly to their new places.
pub fn constellation(options: &Options, width: usize, height: usize) -> Scene {
    const STARS: usize = 800;
    /// In seconds.
    const FLIGHT: f32 = 2.5;
    // Stars need a dark sky, also in light mode.
    let night = [0x05, 0x08, 0x12, 0xff];
    let mut colors = Colors::new(options);
    colors.back = night;
    let (w, h) = (width as f32, height as f32);
    let mut sky = slope(night, mix(night, colors.accent, 0.22), width, height);
    let mut dice = Dice(0x0c0a_57e1);
    for _ in 0..240 {
        let place = (dice.roll() * w, dice.roll() * h);
        let near = dice.roll();
        spot(&mut sky, width, place, 1.0 + near, [255.0; 3], 0.25 * near);
    }
    let unit = (w / 960.0).max(0.6);
    let stars: Vec<_> = (0..STARS)
        .map(|_| {
            let color = parts(mix([0xff; 4], colors.accent, dice.roll() * 0.7));
            let near = dice.roll();
            // At the start, they come from everywhere.
            let place = (dice.roll() * w, dice.roll() * h);
            (color, near, dice.roll() * TAU, place)
        })
        .collect();
    let mut from: Vec<(f32, f32)> = stars.iter().map(|(.., place)| *place).collect();
    let mut to = from.clone();
    let mut started = 0.0;
    let mut digits = Digits::new(options);
    Box::new(move |moment, pixels| {
        let time = moment.time;
        let way = |started: f32| {
            let part = ((time - started) / FLIGHT).clamp(0.0, 1.0);
            // Slow at both ends.
            part * part * (3.0 - 2.0 * part)
        };
        let place = |from: (f32, f32), to: (f32, f32), part: f32| {
            (
                from.0 + (to.0 - from.0) * part,
                from.1 + (to.1 - from.1) * part,
            )
        };
        let part = way(started);
        if digits.update(&moment.now, (w * 0.5, h * 0.40), (w * 0.66, h * 0.34)) {
            let points = digits.points(STARS, &mut dice);
            if points.len() == STARS {
                from = (from.iter().zip(&to))
                    .map(|(from, to)| place(*from, *to, part))
                    .collect();
                to = points;
                started = time;
            }
        }
        let part = way(started);
        pixels.copy_from_slice(&sky);
        for ((color, near, shift, _), (from, to)) in stars.iter().zip(from.iter().zip(&to)) {
            let (x, y) = place(*from, *to, part);
            let drift = (time * 0.5 + shift).sin() * 0.9 * unit;
            let twinkle = 0.75 + 0.25 * (time * (0.6 + near) + shift).sin();
            let radius = (1.6 + 1.5 * near * near) * unit;
            let strength = (0.5 + 0.5 * near) * twinkle;
            spot(pixels, width, (x + drift, y), radius, *color, strength);
        }
    })
}
