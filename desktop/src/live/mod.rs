// SPDX-License-Identifier: GPL-3.0-only

//! Wallpapers that move: some that are computed, and videos.
//!
//! This folder is the same in Rusty Desktop (desktop/src/live) and Rusty Lock
//! (src/live). If you change it, copy it to the other one.
//!
//! The computed ones are drawn small. The graphics card makes them as large as
//! the screen, which costs almost nothing and also makes them soft. To add one,
//! write a function like `waves` in `scenes.rs`, and add its name to `NAMES`
//! and `scene`.
//!
//! Every wallpaper has a thread of its own. It sleeps until somebody asks for
//! the next picture, so nothing happens while the wallpaper can't be seen.

mod clocks;
mod scenes;
mod video;

use std::{
    path::Path,
    sync::mpsc::{self, Sender},
    thread,
    time::Instant,
};

use chrono::Local;

use crate::{config::Fit, lang::t, theme::Color};
use scenes::Moment;
use video::Video;

/// They are called "live:aurora" and so on in the settings.
pub const NAMES: [&str; 8] = [
    "aurora",
    "waves",
    "stars",
    "snow",
    "lights",
    // These have a clock in the picture.
    "tide",
    "orbit",
    "constellation",
];

pub fn label(name: &str) -> &'static str {
    match name {
        "aurora" => t("Aurora", "Polární záře"),
        "waves" => t("Waves", "Vlny"),
        "stars" => t("Stars", "Hvězdy"),
        "snow" => t("Snow", "Sníh"),
        "tide" => t("Tide (clock)", "Příliv (hodiny)"),
        "orbit" => t("Orbit (clock)", "Oběžnice (hodiny)"),
        "constellation" => t("Constellation (clock)", "Souhvězdí (hodiny)"),
        _ => t("Lights", "Světla"),
    }
}

/// The name of a computed wallpaper.
pub fn scene_name(wallpaper: &str) -> Option<&str> {
    wallpaper
        .strip_prefix("live:")
        .filter(|name| NAMES.contains(name))
}

pub fn has_clock(wallpaper: &str) -> bool {
    scene_name(wallpaper).is_some_and(|name| ["tide", "orbit", "constellation"].contains(&name))
}

pub fn is_video(wallpaper: &str) -> bool {
    let ending = Path::new(wallpaper).extension().unwrap_or_default();
    let ending = ending.to_string_lossy().to_lowercase();
    ["mp4", "webm", "mkv", "mov", "avi", "m4v", "gif"].contains(&ending.as_str())
}

pub fn is_live(wallpaper: &str) -> bool {
    scene_name(wallpaper).is_some() || is_video(wallpaper)
}

/// How a moving wallpaper looks.
#[derive(Clone, Debug)]
pub struct Options {
    pub wallpaper: String,
    pub dark: bool,
    pub accent: Color,
    /// For the time in the picture.
    pub font: String,
    pub hours24: bool,
    pub fps: u32,
    /// Only for videos.
    pub fit: Fit,
    pub blur: f32,
    /// How much black or white is laid over a video, from 0.0 to 1.0.
    pub dim: f32,
}

impl Options {
    /// Not more pictures than this wallpaper needs to look smooth.
    pub fn fps(&self) -> u32 {
        let fps = self.fps.clamp(1, 60);
        scene_name(&self.wallpaper).map_or(fps, |name| fps.min(scenes::enough_fps(name)))
    }
}

/// Every pixel is 0xRRGGBB. That is also how the window manager wants it.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

/// One picture, for a preview.
pub fn preview(options: &Options, width: u32, height: u32) -> Vec<u32> {
    let mut pixels = vec![0; (width * height) as usize];
    let name = scene_name(&options.wallpaper).unwrap_or_default();
    let mut draw = scenes::scene(name, options, width as usize, height as usize);
    let now = Local::now();
    // The first picture is only the start of the movement in some of them.
    for time in [0.0, 7.0] {
        draw(&Moment { time, now }, &mut pixels);
    }
    pixels
}

/// Makes the pictures for one screen. Dropping it ends the thread.
pub struct Player {
    /// Asks for a picture. An old one can come along, to use its memory again.
    ask: Sender<Vec<u8>>,
}

impl Player {
    /// `show` gets each picture. It returns false when nobody wants more.
    pub fn start(
        options: Options,
        width: u32,
        height: u32,
        show: impl Fn(Frame) -> bool + Send + 'static,
    ) -> Self {
        let (ask, waiting) = mpsc::channel::<Vec<u8>>();
        thread::spawn(move || {
            if let Some(name) = scene_name(&options.wallpaper) {
                let (width, height) = scenes::size(name, width, height);
                let mut draw = scenes::scene(name, &options, width as usize, height as usize);
                let mut drawn = vec![0u32; (width * height) as usize];
                let started = Instant::now();
                while let Ok(mut pixels) = waiting.recv() {
                    let moment = Moment {
                        time: started.elapsed().as_secs_f32(),
                        now: Local::now(),
                    };
                    draw(&moment, &mut drawn);
                    pixels.resize(drawn.len() * 4, 0);
                    for (to, from) in pixels.chunks_exact_mut(4).zip(&drawn) {
                        to.copy_from_slice(&from.to_le_bytes());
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
                return;
            }
            let (width, height) = video::size(width, height, options.blur);
            let mut video = match Video::open(&options, width, height) {
                Ok(video) => video,
                Err(err) => return eprintln!("Videos need the program ffmpeg: {err}"),
            };
            while let Ok(mut pixels) = waiting.recv() {
                pixels.resize((width * height * 4) as usize, 0);
                if let Err(err) = video.read(&mut pixels) {
                    return eprintln!("Couldn't play {}: {err}", options.wallpaper);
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

    fn options(name: &str) -> Options {
        Options {
            wallpaper: format!("live:{name}"),
            dark: true,
            accent: [0x4c, 0xc2, 0xff, 0xff],
            font: "sans".into(),
            hours24: true,
            fps: 30,
            fit: Fit::Fill,
            blur: 0.0,
            dim: 0.0,
        }
    }

    #[test]
    fn names() {
        assert_eq!(scene_name("live:waves"), Some("waves"));
        assert_eq!(scene_name("live:nothing"), None);
        assert!(is_live("/a/b.MP4") && is_live("live:snow"));
        assert!(!is_live("/a/b.png") && !is_live("") && !is_live("#102030"));
        assert!(has_clock("live:tide") && !has_clock("live:waves"));
    }

    #[test]
    fn slow_ones_need_fewer_pictures() {
        assert_eq!(options("aurora").fps(), 15);
        assert_eq!(options("snow").fps(), 30);
        let few = Options {
            fps: 5,
            ..options("aurora")
        };
        assert_eq!(few.fps(), 5);
    }

    #[test]
    fn every_scene_draws_and_moves() {
        for name in NAMES {
            for (width, height) in [(1920, 1080), (1080, 1920), (100, 40)] {
                let (width, height) = scenes::size(name, width, height);
                assert!(width <= 1440 && width > 0 && height > 0);
                let size = (width as usize, height as usize);
                let mut draw = scenes::scene(name, &options(name), size.0, size.1);
                let mut first = vec![0; size.0 * size.1];
                let mut second = first.clone();
                let now = Local::now();
                draw(&Moment { time: 1.0, now }, &mut first);
                let now = now + chrono::TimeDelta::seconds(8);
                draw(&Moment { time: 9.0, now }, &mut second);
                assert!(first != second, "{name} stands still");
                assert!(first.iter().all(|pixel| pixel >> 24 == 0));
            }
        }
    }

    #[test]
    fn players_answer_every_question() {
        let (sender, frames) = mpsc::channel();
        let show = move |frame| sender.send(frame).is_ok();
        let player = Player::start(options("aurora"), 640, 400, show);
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

    /// cargo test --release how_long -- --ignored --nocapture
    #[test]
    #[ignore = "only measures"]
    fn how_long_a_picture_takes() {
        for name in NAMES {
            let (width, height) = scenes::size(name, 1920, 1080);
            let size = (width as usize, height as usize);
            let mut draw = scenes::scene(name, &options(name), size.0, size.1);
            let mut pixels = vec![0; size.0 * size.1];
            let start = Instant::now();
            for step in 0..60 {
                let moment = Moment {
                    time: step as f32 / 30.0,
                    now: Local::now(),
                };
                draw(&moment, &mut pixels);
            }
            println!("{name}: {:.2} ms", start.elapsed().as_secs_f32() / 0.06);
        }
    }
}
