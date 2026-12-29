// SPDX-License-Identifier: GPL-3.0-only

//! The wallpapers that are computed. Those with a clock are in `clocks.rs`.

use std::f32::consts::TAU;

use chrono::{DateTime, Local};

use super::{Options, clocks};
use crate::theme::{Color, mix};

/// What a picture is drawn for.
pub struct Moment {
    /// Seconds since the wallpaper started.
    pub time: f32,
    pub now: DateTime<Local>,
}

/// Draws the picture for a moment. Every pixel is 0xRRGGBB.
pub type Scene = Box<dyn FnMut(&Moment, &mut [u32]) + Send>;

pub fn scene(name: &str, options: &Options, width: usize, height: usize) -> Scene {
    let colors = Colors::new(options);
    match name {
        "waves" => waves(colors, width, height),
        "stars" => stars(colors, width, height),
        "snow" => snow(colors, width, height),
        "lights" => lights(colors, width, height),
        "tide" => clocks::tide(options, width, height),
        "orbit" => clocks::orbit(options, width, height),
        "constellation" => clocks::constellation(options, width, height),
        _ => aurora(colors, width, height),
    }
}

/// How many pixels are enough for a screen of this size.
pub fn size(name: &str, width: u32, height: u32) -> (u32, u32) {
    let most = match name {
        "aurora" | "lights" => 240,
        "waves" => 640,
        // Text has to be sharp.
        "tide" | "orbit" => 1440,
        _ => 960,
    };
    let part = (most as f32 / width as f32).min(1.0);
    let size = |length: u32| ((length as f32 * part).round() as u32).max(1);
    (size(width), size(height))
}

/// How many pictures in a second look smooth. The slow ones don't need many,
/// and every picture that isn't made saves power.
pub fn enough_fps(name: &str) -> u32 {
    match name {
        "aurora" | "lights" | "stars" => 15,
        "orbit" | "constellation" => 20,
        "waves" | "tide" => 24,
        _ => 30,
    }
}

#[derive(Clone, Copy)]
pub struct Colors {
    pub dark: bool,
    pub back: Color,
    pub accent: Color,
}

impl Colors {
    pub fn new(options: &Options) -> Self {
        Colors {
            dark: options.dark,
            back: match options.dark {
                true => [0x07, 0x0b, 0x14, 0xff],
                false => [0xe9, 0xee, 0xf6, 0xff],
            },
            accent: options.accent,
        }
    }

    /// The accent color, turned around the color circle by a part of it.
    pub fn turned(&self, by: f32) -> Color {
        let [red, green, blue, _] = self.accent.map(|part| part as f32 / 255.0);
        // To brightness and two directions of color, and back.
        let bright = 0.299 * red + 0.587 * green + 0.114 * blue;
        let (u, v) = (0.492 * (blue - bright), 0.877 * (red - bright));
        let (sin, cos) = (by * TAU).sin_cos();
        let (u, v) = (u * cos - v * sin, u * sin + v * cos);
        let (red, blue) = (bright + v / 0.877, bright + u / 0.492);
        let green = (bright - 0.299 * red - 0.114 * blue) / 0.587;
        let part = |value: f32| (value.clamp(0.0, 1.0) * 255.0) as u8;
        [part(red), part(green), part(blue), 255]
    }
}

pub fn pack(color: [f32; 3]) -> u32 {
    let [red, green, blue] = color.map(|part| part.clamp(0.0, 255.0) as u32);
    red << 16 | green << 8 | blue
}

/// Lays a color over a pixel, `amount` goes from 0.0 to 1.0.
pub fn blend(pixel: u32, color: [f32; 3], amount: f32) -> u32 {
    let old = [pixel >> 16 & 255, pixel >> 8 & 255, pixel & 255];
    pack(std::array::from_fn(|i| {
        old[i] as f32 + (color[i] - old[i] as f32) * amount
    }))
}

pub fn parts([red, green, blue, _]: Color) -> [f32; 3] {
    [red as f32, green as f32, blue as f32]
}

/// Numbers that look random, but are the same after every start.
pub struct Dice(pub u32);

impl Dice {
    pub fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 % 10000) as f32 / 10000.0
    }
}

/// Bands of light that sway slowly.
fn aurora(colors: Colors, width: usize, height: usize) -> Scene {
    let back = parts(colors.back);
    // On a light background, the colors have to be stronger.
    let light = if colors.dark { 0.7 } else { 0.77 };
    let bands = [(0.0, 0.62, 0.9), (0.12, 0.48, 0.7), (-0.12, 0.75, 0.6)]
        .map(|(turn, place, strength)| (parts(colors.turned(turn)), place, strength * light));
    // How bright a band is at a distance from its line, in quarters of a pixel.
    let steps = height * 8;
    let fades: Vec<f32> = (0..steps * 2)
        .map(|step| {
            let distance = (step as f32 - steps as f32) / 4.0 / height as f32;
            // Sharp at the bottom, and it fades upwards.
            let fade = match distance > 0.0 {
                true => distance * 14.0,
                false => distance * -3.2,
            };
            1.0 / (1.0 + fade * fade * 2.0 + fade)
        })
        .collect();
    Box::new(move |moment, pixels| {
        let (w, h) = (width as f32, height as f32);
        // Where each band is in each column, and how bright.
        let columns: Vec<[_; 3]> = (0..width)
            .map(|x| {
                let across = x as f32 / w;
                std::array::from_fn(|index| {
                    let (color, place, strength) = bands[index];
                    let shift = index as f32 * 1.7;
                    let slow = moment.time * (0.09 + 0.03 * index as f32);
                    let sway = (across * 4.0 + slow + shift).sin() * 0.10
                        + (across * 9.0 - slow * 1.6 + shift).sin() * 0.05;
                    let flicker = 0.65
                        + 0.35
                            * (across * 13.0 + slow * 3.0 + shift * 2.0).sin()
                            * (across * 5.0 - slow * 2.0).cos();
                    let line = (place + sway) * h * 4.0;
                    (color, steps as i32 - line as i32, strength * flicker)
                })
            })
            .collect();
        for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
            for (pixel, bands) in row.iter_mut().zip(&columns) {
                let mut sum = back;
                for (color, start, strength) in bands {
                    let step = (start + y as i32 * 4).clamp(0, fades.len() as i32 - 1);
                    let light = strength * fades[step as usize];
                    for (sum, color) in sum.iter_mut().zip(color) {
                        *sum += (color - *sum) * light;
                    }
                }
                *pixel = pack(sum);
            }
        }
    })
}

/// Hills of water in front of each other. Also for `tide`.
pub struct Water {
    layers: Vec<[f32; 3]>,
    flat: Vec<u32>,
    lines: Vec<Vec<f32>>,
}

impl Water {
    pub fn new(colors: Colors, width: usize, count: usize) -> Self {
        let layers: Vec<[f32; 3]> = (0..count)
            .map(|index| {
                let amount = 0.14 + 0.15 * index as f32;
                let color = colors.turned(0.02 * index as f32);
                parts(mix(colors.back, color, amount))
            })
            .collect();
        Water {
            flat: layers.iter().map(|layer| pack(*layer)).collect(),
            lines: vec![vec![0.0; width]; count],
            layers,
        }
    }

    /// `top` is where the first one begins, and `apart` how far the next ones
    /// are below that. Both are parts of the height.
    pub fn flow(&mut self, time: f32, height: usize, top: f32, apart: f32) {
        for (index, line) in self.lines.iter_mut().enumerate() {
            let place = index as f32;
            let speed = time * (0.16 + 0.05 * place);
            let w = line.len() as f32;
            for (x, line) in line.iter_mut().enumerate() {
                let across = x as f32 / w;
                let wave = (across * (5.0 - place * 0.5) + speed + place * 2.1).sin() * 0.05
                    + (across * (9.0 + place) - speed * 0.7 + place).sin() * 0.022;
                *line = (top + place * apart + wave) * height as f32;
            }
        }
    }

    /// Draws them over whatever is there.
    pub fn draw(&self, width: usize, pixels: &mut [u32]) {
        // The highest and the lowest place of each line. Most rows are above or
        // below all of it, which saves looking at every pixel.
        let ends: Vec<(f32, f32)> = (self.lines.iter())
            .map(|line| {
                let highest = line.iter().copied().fold(f32::MAX, f32::min);
                (highest, line.iter().copied().fold(f32::MIN, f32::max))
            })
            .collect();
        for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
            let down = y as f32 + 0.5;
            let hidden = ends.iter().rposition(|(_, lowest)| down - lowest >= 1.0);
            if let Some(index) = hidden {
                row.fill(self.flat[index]);
            }
            for index in hidden.map_or(0, |index| index + 1)..self.lines.len() {
                if down <= ends[index].0 {
                    continue;
                }
                let (layer, flat) = (self.layers[index], self.flat[index]);
                for (pixel, line) in row.iter_mut().zip(&self.lines[index]) {
                    let cover = down - line;
                    if cover >= 1.0 {
                        *pixel = flat;
                    } else if cover > 0.0 {
                        *pixel = blend(*pixel, layer, cover);
                    }
                }
            }
        }
    }
}

fn waves(colors: Colors, width: usize, height: usize) -> Scene {
    let sky = slope(
        colors.back,
        mix(colors.back, colors.accent, 0.10),
        width,
        height,
    );
    let mut water = Water::new(colors, width, 5);
    Box::new(move |moment, pixels| {
        pixels.copy_from_slice(&sky);
        water.flow(moment.time, height, 0.42, 0.12);
        water.draw(width, pixels);
    })
}

/// From one color at the top to another one at the bottom.
pub fn slope(top: Color, bottom: Color, width: usize, height: usize) -> Vec<u32> {
    let (top, bottom) = (parts(top), parts(bottom));
    let mut pixels = Vec::with_capacity(width * height);
    for y in 0..height {
        let part = y as f32 / height as f32;
        let color = pack(std::array::from_fn(|i| {
            top[i] + (bottom[i] - top[i]) * part
        }));
        pixels.resize(pixels.len() + width, color);
    }
    pixels
}

/// A soft round spot. `strength` goes from 0.0 to 1.0.
pub fn spot(
    pixels: &mut [u32],
    width: usize,
    (x, y): (f32, f32),
    radius: f32,
    color: [f32; 3],
    strength: f32,
) {
    let height = pixels.len() / width;
    let range = |middle: f32, end: usize| {
        let from = (middle - radius).floor().clamp(0.0, end as f32) as usize;
        let to = (middle + radius).ceil().clamp(0.0, end as f32) as usize;
        from..to
    };
    for row in range(y, height) {
        for column in range(x, width) {
            let (dx, dy) = (column as f32 + 0.5 - x, row as f32 + 0.5 - y);
            let part = 1.0 - (dx * dx + dy * dy) / (radius * radius);
            if part <= 0.0 {
                continue;
            }
            let pixel = &mut pixels[row * width + column];
            *pixel = blend(*pixel, color, part * part * strength);
        }
    }
}

/// A quiet night sky, with a shooting star now and then.
fn stars(colors: Colors, width: usize, height: usize) -> Scene {
    // Stars need a dark sky, also in light mode.
    let night = [0x05, 0x08, 0x12, 0xff];
    let horizon = mix(night, colors.accent, 0.22);
    let sky = slope(night, horizon, width, height);
    let mut dice = Dice(0x5eed_1234);
    let stars: Vec<_> = (0..260)
        .map(|_| {
            let near = dice.roll();
            let color = parts(mix([255; 4], colors.accent, dice.roll() * 0.5));
            let place = (dice.roll(), dice.roll().powf(1.3));
            (place, near * near, dice.roll() * TAU, color)
        })
        .collect();
    Box::new(move |moment, pixels| {
        let time = moment.time;
        pixels.copy_from_slice(&sky);
        let (w, h) = (width as f32, height as f32);
        let unit = w / 960.0;
        for ((x, y), near, shift, color) in &stars {
            let x = (x + time * (0.0006 + 0.0016 * near)).fract() * w;
            let twinkle = 0.7 + 0.3 * (time * (0.6 + near) + shift).sin();
            let radius = (1.0 + 1.5 * near) * unit.max(0.6);
            let strength = (0.35 + 0.65 * near) * twinkle;
            spot(pixels, width, (x, y * h), radius, *color, strength);
        }
        let every = 11.0;
        let since = time % every;
        if since < 0.9 {
            let mut dice = Dice((time / every) as u32 * 7919 + 77);
            dice.roll();
            let from = (dice.roll() * 0.7 + 0.1, dice.roll() * 0.35);
            for step in 0..24 {
                let along = since / 0.9 - step as f32 * 0.008;
                if along > 0.0 {
                    let x = (from.0 + along * 0.28) * w;
                    let y = (from.1 + along * 0.20) * h;
                    let strength = (1.0 - step as f32 / 24.0) * (1.0 - since / 0.9);
                    spot(pixels, width, (x, y), 1.6 * unit, [255.0; 3], strength);
                }
            }
        }
    })
}

fn snow(colors: Colors, width: usize, height: usize) -> Scene {
    let (top, bottom) = match colors.dark {
        true => (colors.back, mix(colors.back, colors.accent, 0.32)),
        // White snow needs something darker behind it.
        false => (
            mix([0x7a, 0x8a, 0xa2, 0xff], colors.accent, 0.25),
            mix([0xc6, 0xd2, 0xe2, 0xff], colors.accent, 0.15),
        ),
    };
    let sky = slope(top, bottom, width, height);
    let mut dice = Dice(0x0051_10e5);
    let flakes: Vec<_> = (0..190)
        .map(|_| {
            let near = dice.roll();
            ((dice.roll(), dice.roll()), near, dice.roll() * TAU)
        })
        .collect();
    Box::new(move |moment, pixels| {
        let time = moment.time;
        pixels.copy_from_slice(&sky);
        let (w, h) = (width as f32, height as f32);
        let unit = w / 960.0;
        for ((x, y), near, shift) in &flakes {
            let down = (y + time * (0.02 + 0.045 * near)).fract() * 1.08 - 0.04;
            let sway = (time * (0.3 + 0.3 * near) + shift).sin() * (0.006 + 0.012 * near);
            let x = (x + sway + time * 0.004).rem_euclid(1.0);
            let radius = (1.4 + 3.6 * near * near) * unit.max(0.6);
            let strength = 0.35 + 0.5 * near;
            spot(
                pixels,
                width,
                (x * w, down * h),
                radius,
                [255.0; 3],
                strength,
            );
        }
    })
}

/// Large soft circles, like the lights of a city in a photo.
fn lights(colors: Colors, width: usize, height: usize) -> Scene {
    let sky = slope(
        colors.back,
        mix(colors.back, colors.accent, 0.12),
        width,
        height,
    );
    let mut dice = Dice(0x00c1_7ee5);
    let circles: Vec<_> = (0..22)
        .map(|_| {
            let color = parts(colors.turned(dice.roll() * 0.3 - 0.15));
            let place = (dice.roll(), dice.roll());
            (place, 0.05 + 0.13 * dice.roll(), dice.roll() * TAU, color)
        })
        .collect();
    Box::new(move |moment, pixels| {
        let time = moment.time;
        pixels.copy_from_slice(&sky);
        let (w, h) = (width as f32, height as f32);
        for ((x, y), size, shift, color) in &circles {
            let slow = time * 0.07;
            let x = x + (slow + shift).sin() * 0.09;
            let y = y + (slow * 0.8 + shift * 2.0).cos() * 0.09;
            let strength = 0.30 + 0.16 * (time * 0.23 + shift * 3.0).sin();
            spot(pixels, width, (x * w, y * h), size * w, *color, strength);
        }
    })
}
