// SPDX-License-Identifier: GPL-3.0-only

//! Wallpapers that move: some that are computed, and videos.
//!
//! The computed ones are drawn small. The graphics card makes them as large as
//! the screen, which costs almost nothing and also makes them soft. To add one,
//! write a function like `waves`, and add its name to `NAMES` and `scene`.
//!
//! Every wallpaper has a thread of its own. It sleeps until the taskbar asks for
//! the next picture, so nothing happens while the wallpaper can't be seen.

use std::{
    f32::consts::TAU,
    io::Read,
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
    sync::mpsc::{self, Sender},
    thread,
    time::Instant,
};

use crate::{
    config::{Fit, Look},
    lang::t,
    theme::{Color, mix, parse},
};

/// They are called "live:aurora" and so on in the settings.
pub const NAMES: [&str; 5] = ["aurora", "waves", "stars", "snow", "lights"];

pub fn label(name: &str) -> &'static str {
    match name {
        "aurora" => t("Aurora", "Polární záře"),
        "waves" => t("Waves", "Vlny"),
        "stars" => t("Stars", "Hvězdy"),
        "snow" => t("Snow", "Sníh"),
        _ => t("Lights", "Světla"),
    }
}

/// The name of a computed wallpaper.
pub fn scene_name(wallpaper: &str) -> Option<&str> {
    wallpaper
        .strip_prefix("live:")
        .filter(|name| NAMES.contains(name))
}

pub fn is_video(wallpaper: &str) -> bool {
    let ending = Path::new(wallpaper).extension().unwrap_or_default();
    let ending = ending.to_string_lossy().to_lowercase();
    ["mp4", "webm", "mkv", "mov", "avi", "m4v", "gif"].contains(&ending.as_str())
}

pub fn is_live(wallpaper: &str) -> bool {
    scene_name(wallpaper).is_some() || is_video(wallpaper)
}

/// Every pixel is 0xRRGGBB. That is also how the window manager wants it.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// Draws the picture for a time in seconds.
type Scene = Box<dyn FnMut(f32, &mut [u32]) + Send>;

fn scene(name: &str, colors: Colors, width: usize, height: usize) -> Scene {
    match name {
        "waves" => waves(colors, width, height),
        "stars" => stars(colors, width, height),
        "snow" => snow(colors, width, height),
        "lights" => lights(colors, width, height),
        _ => aurora(colors, width, height),
    }
}

/// How many pixels are enough for a screen of this size.
fn scene_size(name: &str, width: u32, height: u32) -> (u32, u32) {
    let most = match name {
        "aurora" | "lights" => 320,
        "waves" => 640,
        _ => 960,
    };
    let part = (most as f32 / width as f32).min(1.0);
    let size = |length: u32| ((length as f32 * part).round() as u32).max(1);
    (size(width), size(height))
}

/// One picture, for the preview in Settings.
pub fn preview(name: &str, look: &Look, width: u32, height: u32) -> Vec<u32> {
    let mut pixels = vec![0; (width * height) as usize];
    let mut draw = scene(name, Colors::new(look), width as usize, height as usize);
    draw(7.0, &mut pixels);
    pixels
}

#[derive(Clone, Copy)]
struct Colors {
    dark: bool,
    back: Color,
    accent: Color,
}

impl Colors {
    fn new(look: &Look) -> Self {
        Colors {
            dark: look.dark,
            back: match look.dark {
                true => [0x07, 0x0b, 0x14, 0xff],
                false => [0xe9, 0xee, 0xf6, 0xff],
            },
            accent: parse(&look.accent).unwrap_or([0x4c, 0xc2, 0xff, 0xff]),
        }
    }

    /// The accent color, turned around the color circle by a part of it.
    fn turned(&self, by: f32) -> Color {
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

fn pack(color: [f32; 3]) -> u32 {
    let [red, green, blue] = color.map(|part| part.clamp(0.0, 255.0) as u32);
    red << 16 | green << 8 | blue
}

fn parts([red, green, blue, _]: Color) -> [f32; 3] {
    [red as f32, green as f32, blue as f32]
}

/// Numbers that look random, but are the same after every start.
struct Dice(u32);

impl Dice {
    fn roll(&mut self) -> f32 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 17;
        self.0 ^= self.0 << 5;
        (self.0 % 10000) as f32 / 10000.0
    }
}

/// Bands of light that sway slowly.
fn aurora(colors: Colors, width: usize, height: usize) -> Scene {
    let back = parts(colors.back);
    let bands =
        [(0.0, 0.62, 0.9), (0.12, 0.48, 0.7), (-0.12, 0.75, 0.6)].map(|(turn, place, strength)| {
            let color = parts(colors.turned(turn));
            // On a light background, the colors have to be stronger.
            let strength = if colors.dark {
                strength
            } else {
                strength * 1.1
            };
            (color, place, strength * 0.7)
        });
    Box::new(move |time, pixels| {
        let (w, h) = (width as f32, height as f32);
        for x in 0..width {
            let across = x as f32 / w;
            // Where each band is in this column, and how bright.
            let columns: [_; 3] = std::array::from_fn(|index| {
                let (color, place, strength) = bands[index];
                let shift = index as f32 * 1.7;
                let slow = time * (0.09 + 0.03 * index as f32);
                let sway = (across * 4.0 + slow + shift).sin() * 0.10
                    + (across * 9.0 - slow * 1.6 + shift).sin() * 0.05;
                let flicker = 0.65
                    + 0.35
                        * (across * 13.0 + slow * 3.0 + shift * 2.0).sin()
                        * (across * 5.0 - slow * 2.0).cos();
                (color, (place + sway) * h, strength * flicker)
            });
            for y in 0..height {
                let mut sum = back;
                for (color, line, strength) in columns {
                    let distance = (y as f32 - line) / h;
                    // Sharp at the bottom, and it fades upwards.
                    let fade = match distance > 0.0 {
                        true => distance * 14.0,
                        false => distance * -3.2,
                    };
                    let light = strength / (1.0 + fade * fade * 2.0 + fade);
                    for (sum, color) in sum.iter_mut().zip(color) {
                        *sum += (color - *sum) * light;
                    }
                }
                pixels[y * width + x] = pack(sum);
            }
        }
    })
}

/// Hills of water in front of each other.
fn waves(colors: Colors, width: usize, height: usize) -> Scene {
    const COUNT: usize = 5;
    let (back, accent) = (colors.back, colors.accent);
    let layers: [[f32; 3]; COUNT] = std::array::from_fn(|index| {
        let amount = 0.14 + 0.15 * index as f32;
        parts(mix(back, colors.turned(0.02 * index as f32), amount))
    });
    let top = parts(back);
    let sky = parts(mix(back, accent, 0.10));
    let mut lines = vec![[0.0f32; COUNT]; width];
    Box::new(move |time, pixels| {
        let (w, h) = (width as f32, height as f32);
        for (x, line) in lines.iter_mut().enumerate() {
            let across = x as f32 / w;
            for (index, line) in line.iter_mut().enumerate() {
                let place = index as f32;
                let speed = time * (0.16 + 0.05 * place);
                let wave = (across * (5.0 - place * 0.5) + speed + place * 2.1).sin() * 0.05
                    + (across * (9.0 + place) - speed * 0.7 + place).sin() * 0.022;
                *line = (0.42 + place * 0.12 + wave) * h;
            }
        }
        for (y, row) in pixels.chunks_exact_mut(width).enumerate() {
            let down = y as f32;
            let part = down / h;
            let start: [f32; 3] = std::array::from_fn(|i| top[i] + (sky[i] - top[i]) * part);
            for (pixel, line) in row.iter_mut().zip(&lines) {
                let mut color = start;
                for (line, layer) in line.iter().zip(&layers) {
                    let cover = (down - line + 0.5).clamp(0.0, 1.0);
                    for (color, layer) in color.iter_mut().zip(layer) {
                        *color += (layer - *color) * cover;
                    }
                }
                *pixel = pack(color);
            }
        }
    })
}

/// From one color at the top to another one at the bottom.
fn slope(top: Color, bottom: Color, width: usize, height: usize) -> Vec<u32> {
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
fn spot(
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
            let light = part * part * strength;
            let pixel = &mut pixels[row * width + column];
            let old = [*pixel >> 16 & 255, *pixel >> 8 & 255, *pixel & 255];
            *pixel = pack(std::array::from_fn(|i| {
                old[i] as f32 + (color[i] - old[i] as f32) * light
            }));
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
    Box::new(move |time, pixels| {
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
    Box::new(move |time, pixels| {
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
    Box::new(move |time, pixels| {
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

/// A video that `ffmpeg` turns into pictures. It waits while nobody reads them.
struct Video {
    child: Child,
    output: ChildStdout,
}

/// A larger video would only cost more power.
const MOST_PIXELS: u32 = 1920 * 1200;

fn video_size(width: u32, height: u32) -> (u32, u32) {
    let part = (MOST_PIXELS as f32 / (width * height) as f32)
        .sqrt()
        .min(1.0);
    // Videos want even numbers.
    let size = |length: u32| (((length as f32 * part) as u32) / 2 * 2).max(2);
    (size(width), size(height))
}

impl Video {
    fn open(look: &Look, width: u32, height: u32) -> std::io::Result<Self> {
        let size = format!("{width}:{height}");
        let fit = match look.wallpaper_fit {
            Fit::Fill => {
                format!("scale={size}:force_original_aspect_ratio=increase,crop={size}")
            }
            Fit::Stretch => format!("scale={size}"),
            Fit::Fit | Fit::Center => format!(
                "scale={size}:force_original_aspect_ratio=decrease,pad={size}:(ow-iw)/2:(oh-ih)/2"
            ),
        };
        // `setpriv` ends it together with the taskbar, no matter how that ends.
        let mut child = Command::new("setpriv")
            .args(["--pdeathsig", "KILL", "ffmpeg", "-nostdin"])
            .args(["-loglevel", "fatal", "-hwaccel", "auto"])
            .args(["-stream_loop", "-1", "-i"])
            .arg(&look.wallpaper)
            .args(["-an", "-sn", "-vf"])
            .arg(format!("fps={},{fit}", look.live_fps.clamp(5, 60)))
            .args(["-pix_fmt", "bgr0", "-f", "rawvideo", "-"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()?;
        let output = child.stdout.take().expect("it is piped");
        // Fewer and larger pieces.
        let _ = rustix::pipe::fcntl_setpipe_size(&output, 1 << 20);
        Ok(Video { child, output })
    }
}

impl Drop for Video {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Makes the pictures for one screen. Dropping it ends the thread.
pub struct Player {
    /// Asks for a picture. An old one can come along, to use its memory again.
    ask: Sender<Vec<u8>>,
}

impl Player {
    /// `show` gets each picture. It returns false when nobody wants more.
    pub fn start(
        look: &Look,
        width: u32,
        height: u32,
        show: impl Fn(Frame) -> bool + Send + 'static,
    ) -> Self {
        let (ask, waiting) = mpsc::channel::<Vec<u8>>();
        let look = look.clone();
        thread::spawn(move || {
            if let Some(name) = scene_name(&look.wallpaper) {
                let (width, height) = scene_size(name, width, height);
                let mut draw = scene(name, Colors::new(&look), width as usize, height as usize);
                let mut drawn = vec![0u32; (width * height) as usize];
                let started = Instant::now();
                while let Ok(mut pixels) = waiting.recv() {
                    draw(started.elapsed().as_secs_f32(), &mut drawn);
                    pixels.clear();
                    pixels.extend(drawn.iter().flat_map(|pixel| pixel.to_le_bytes()));
                    let frame = Frame {
                        width,
                        height,
                        pixels,
                    };
                    if !show(frame) {
                        return;
                    }
                }
                return;
            }
            let (width, height) = video_size(width, height);
            let mut video = match Video::open(&look, width, height) {
                Ok(video) => video,
                Err(err) => return eprintln!("Videos need the program ffmpeg: {err}"),
            };
            while let Ok(mut pixels) = waiting.recv() {
                pixels.resize((width * height * 4) as usize, 0);
                if let Err(err) = video.output.read_exact(&mut pixels) {
                    return eprintln!("Couldn't play {}: {err}", look.wallpaper);
                }
                let frame = Frame {
                    width,
                    height,
                    pixels,
                };
                if !show(frame) {
                    return;
                }
            }
        });
        Player { ask }
    }

    pub fn ask(&self, old: Vec<u8>) {
        let _ = self.ask.send(old);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(scene_name("live:waves"), Some("waves"));
        assert_eq!(scene_name("live:nothing"), None);
        assert!(is_live("/a/b.MP4") && is_live("live:snow"));
        assert!(!is_live("/a/b.png") && !is_live("") && !is_live("#102030"));
    }

    #[test]
    fn every_scene_draws_and_moves() {
        let look = Look::default();
        for name in NAMES {
            for (width, height) in [(1920, 1080), (1080, 1920), (100, 40)] {
                let (width, height) = scene_size(name, width, height);
                assert!(width <= 960 && width > 0 && height > 0);
                let size = (width as usize, height as usize);
                let mut draw = scene(name, Colors::new(&look), size.0, size.1);
                let mut first = vec![0; size.0 * size.1];
                let mut second = first.clone();
                draw(1.0, &mut first);
                draw(9.0, &mut second);
                assert!(first != second, "{name} stands still");
                assert!(first.iter().all(|pixel| pixel >> 24 == 0));
            }
        }
    }

    #[test]
    fn players_answer_every_question() {
        let look = Look {
            wallpaper: "live:aurora".into(),
            ..Default::default()
        };
        let (sender, frames) = mpsc::channel();
        let player = Player::start(&look, 640, 400, move |frame| sender.send(frame).is_ok());
        for _ in 0..3 {
            player.ask(Vec::new());
            let frame = frames.recv().unwrap();
            assert_eq!(
                frame.pixels.len(),
                (frame.width * frame.height * 4) as usize
            );
        }
        drop(player);
        assert!(frames.recv().is_err());
    }

    #[test]
    fn videos_are_not_larger_than_needed() {
        assert_eq!(video_size(1920, 1080), (1920, 1080));
        let (width, height) = video_size(3840, 2160);
        assert!(width * height <= MOST_PIXELS && width % 2 == 0 && height % 2 == 0);
    }
}
