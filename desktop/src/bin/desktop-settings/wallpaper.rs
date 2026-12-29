// SPDX-License-Identifier: GPL-3.0-only

//! The page for the wallpaper: moving ones, colors, pictures and videos.

use std::{
    env, fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
};

use desktop::{
    canvas::Rect,
    config::{Config, Fit, OnBattery},
    icons::scaled,
    lang::t,
    live,
    modules::installed,
    system::power::is_laptop,
    theme::{PLAIN, parse, with_opacity},
    ui::{Align, Key, SMALL, Ui, id},
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use tiny_skia::Pixmap;

use crate::{
    Loaded, Settings,
    look::{color, full_path},
    rows::Rows,
};

/// A small version of a wallpaper.
pub struct Preview {
    pub file: PathBuf,
    picture: Pixmap,
    /// In the size that is on the screen.
    shown: Option<Pixmap>,
}

const PREVIEW: (u32, u32) = (152, 95);
const MOST_PREVIEWS: usize = 40;

/// Looks for wallpapers in the usual folders, in the background.
fn load_previews(sender: &Sender<Loaded>) {
    let sender = sender.clone();
    thread::spawn(move || {
        let mut files = Vec::new();
        if let Some(home) = env::home_dir() {
            find_pictures(&home.join("Pictures"), 2, &mut files);
            find_pictures(&home.join("Videos/Wallpapers"), 1, &mut files);
            find_pictures(&home.join(".local/share/wallpapers"), 4, &mut files);
        }
        find_pictures(Path::new("/usr/share/backgrounds"), 3, &mut files);
        find_pictures(Path::new("/usr/share/wallpapers"), 4, &mut files);
        for file in files.into_iter().take(MOST_PREVIEWS) {
            let Some(picture) = preview(&file) else {
                continue;
            };
            if sender
                .send(Loaded::Preview(Preview {
                    file,
                    picture,
                    shown: None,
                }))
                .is_err()
            {
                return;
            }
        }
    });
}

fn find_pictures(folder: &Path, depth: u32, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    // KDE's wallpapers have one picture in many sizes.
    let sizes = folder.file_name().is_some_and(|name| {
        let name = name.to_string_lossy();
        name.starts_with("images")
    });
    let mut largest: Option<(u32, PathBuf)> = None;
    for path in entries {
        if path.is_dir() {
            if depth > 0 {
                find_pictures(&path, depth - 1, files);
            }
            continue;
        }
        let ending = path.extension().unwrap_or_default().to_string_lossy();
        let picture = ["jpg", "jpeg", "png", "webp"].contains(&ending.to_lowercase().as_str());
        if !picture && !live::is_video(&path.to_string_lossy()) {
            continue;
        }
        // KDE also has a small "screenshot.png" next to them.
        if path.file_stem().is_some_and(|name| name == "screenshot") {
            continue;
        }
        if !sizes {
            files.push(path);
            continue;
        }
        let width = (path.file_stem())
            .and_then(|name| name.to_str()?.split_once('x')?.0.parse().ok())
            .unwrap_or(0);
        if largest.as_ref().is_none_or(|(other, _)| width > *other) {
            largest = Some((width, path));
        }
    }
    files.extend(largest.map(|(_, path)| path));
}

/// A picture from the first second of a video.
fn video_picture(file: &Path) -> Option<image::DynamicImage> {
    let output = Command::new("ffmpeg")
        .args(["-nostdin", "-loglevel", "error", "-i"])
        .arg(file)
        .args([
            "-frames:v",
            "1",
            "-vf",
            "scale=608:-2",
            "-c:v",
            "png",
            "-f",
            "image2pipe",
            "-",
        ])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    image::load_from_memory(&output.stdout).ok()
}

fn preview(file: &Path) -> Option<Pixmap> {
    let image = match live::is_video(&file.to_string_lossy()) {
        true => video_picture(file)?,
        false => {
            let image = image::ImageReader::open(file).ok()?;
            image.with_guessed_format().ok()?.decode().ok()?
        }
    };
    let filter = image::imageops::FilterType::Triangle;
    // Twice as large as needed, for screens where everything is larger.
    let (width, height) = (PREVIEW.0 * 2, PREVIEW.1 * 2);
    // Making it smaller in two steps is much faster.
    let image = image
        .thumbnail(width * 2, height * 2)
        .resize_to_fill(width, height, filter)
        .into_rgba8();
    let mut picture = Pixmap::new(width, height)?;
    for (pixel, color) in picture.pixels_mut().iter_mut().zip(image.pixels()) {
        let [red, green, blue, opacity] = color.0;
        *pixel = tiny_skia::ColorU8::from_rgba(red, green, blue, opacity).premultiply();
    }
    Some(picture)
}

impl Preview {
    fn draw(&mut self, ui: &mut Ui, area: Rect) {
        let size = |length: f32| (length * ui.scale()).round() as u32;
        let (width, height) = (size(area.w), size(area.h));
        // Making it smaller takes a while, so that is only done once.
        if (self.shown.as_ref()).is_none_or(|shown| shown.width() != width) {
            self.shown = scaled(&self.picture, width, height);
        }
        if let Some(shown) = &self.shown {
            ui.picture(area, shown.as_ref());
        }
    }
}

/// Small pictures of the moving wallpapers, for the colors they were drawn in.
#[derive(Default)]
pub struct Scenes {
    colors: (bool, String, u32),
    pictures: Vec<Pixmap>,
}

impl Scenes {
    fn update(&mut self, config: &Config, scale: f32) {
        let look = &config.look;
        let colors = (look.dark, look.accent.clone(), scale as u32);
        if self.colors == colors && !self.pictures.is_empty() {
            return;
        }
        self.colors = colors;
        let size = |length: u32| (length as f32 * scale).round() as u32;
        let (width, height) = (size(PREVIEW.0), size(PREVIEW.1));
        self.pictures = (live::NAMES.iter())
            .filter_map(|name| {
                let mut picture = Pixmap::new(width, height)?;
                let options = live::Options {
                    wallpaper: format!("live:{name}"),
                    ..config.live(false)
                };
                let drawn = live::preview(&options, width, height);
                for (pixel, color) in picture.pixels_mut().iter_mut().zip(drawn) {
                    let [blue, green, red, _] = color.to_le_bytes();
                    *pixel = tiny_skia::ColorU8::from_rgba(red, green, blue, 255).premultiply();
                }
                Some(picture)
            })
            .collect();
    }
}

impl Settings {
    pub fn wallpaper_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        self.scenes.update(&self.config, ui.scale());
        let look = &mut self.config.look;
        let mut chosen = None;
        let gap = 10.0;
        let (width, height) = (PREVIEW.0 as f32, PREVIEW.1 as f32);

        rows.title(ui, t("Moving", "Pohyblivé"));
        let place = rows.open(ui);
        rows.y += 14.0;
        let columns = ((place.width + gap) / (width + gap)).floor().max(1.0) as usize;
        for (index, name) in live::NAMES.iter().enumerate() {
            let x = place.x + (index % columns) as f32 * (width + gap);
            let y = rows.y + (index / columns) as f32 * (height + 30.0);
            let area = Rect::new(x, y, width, height);
            let response = ui.touch(("scene", index), area);
            if let Some(picture) = self.scenes.pictures.get(index) {
                ui.picture(area, picture.as_ref());
            }
            ui.highlight(area, 0.0, response);
            let selected = live::scene_name(&look.wallpaper) == Some(name);
            if selected {
                ui.ring(area, 2.0, 3.0, ui.theme.accent);
            }
            let label = Rect::new(x, area.bottom() + 2.0, width, 20.0);
            ui.text(label, Align::Left, ui.style(SMALL), live::label(name));
            if response.left() {
                chosen = Some(format!("live:{name}"));
            }
        }
        rows.y += live::NAMES.len().div_ceil(columns) as f32 * (height + 30.0) + 4.0;
        if live::is_live(&look.wallpaper) {
            let mut fps = look.live_fps as f32;
            let text = t("Most pictures per second", "Nejvíc obrázků za sekundu");
            rows.slider(ui, text, (10.0, 60.0), 5.0, &mut fps);
            look.live_fps = fps as u32;
            if is_laptop() {
                let ways = [OnBattery::Still, OnBattery::Slower, OnBattery::Same];
                let labels = [
                    t("Stand still", "Stát"),
                    t("Slower", "Pomaleji"),
                    t("The same", "Stejně"),
                ];
                let mut way = (ways.iter())
                    .position(|way| *way == look.live_on_battery)
                    .unwrap_or(0);
                let text = t("On battery", "Na baterii");
                if rows.choices(ui, text, "", &labels, &mut way) {
                    look.live_on_battery = ways[way];
                }
            }
        }

        rows.title(ui, t("Pictures and videos", "Obrázky a videa"));
        let row = rows.row(ui, t("Plain color", "Jedna barva"), "", 28.0 * 7.0);
        for (index, plain) in PLAIN.iter().enumerate() {
            let place = Rect::new(
                row.x + (index + 1) as f32 * 28.0,
                row.middle().1 - 11.0,
                22.0,
                22.0,
            );
            if color(ui, ("plain", index), place, plain, look.wallpaper == *plain) {
                chosen = Some(plain.to_string());
            }
        }
        let labels = [
            t("Fill", "Vyplnit"),
            t("Fit", "Přizpůsobit"),
            t("Stretch", "Roztáhnout"),
            t("Center", "Na střed"),
        ];
        let fits = [Fit::Fill, Fit::Fit, Fit::Stretch, Fit::Center];
        let mut fit = fits.iter().position(|fit| *fit == look.wallpaper_fit);
        let text = t("Picture size", "Velikost obrázku");
        if rows.choices(ui, text, "", &labels, fit.get_or_insert(0)) {
            look.wallpaper_fit = fits[fit.unwrap_or(0)];
        }

        if !self.previews_asked {
            self.previews_asked = true;
            load_previews(&self.sender);
        }
        let place = rows.open(ui);
        rows.y += 6.0;
        for index in 0..=self.previews.len() {
            let x = place.x + (index % columns) as f32 * (width + gap);
            let y = rows.y + (index / columns) as f32 * (height + gap);
            let area = Rect::new(x, y, width, height);
            let response = ui.touch(("preview", index), area);
            let selected = match index.checked_sub(1) {
                None => {
                    ui.fill(area, 0.0, ui.theme.card);
                    ui.fill(area, 0.0, with_opacity(ui.theme.accent, 0.35));
                    let style = ui.style(SMALL);
                    let text = t("Gradient", "Přechod");
                    ui.text(area, Align::Center, style, text);
                    look.wallpaper.is_empty()
                }
                Some(index) => {
                    let preview = &mut self.previews[index];
                    preview.draw(ui, area);
                    preview.file.as_os_str() == look.wallpaper.as_str()
                }
            };
            ui.highlight(area, 0.0, response);
            if selected {
                ui.ring(area, 2.0, 3.0, ui.theme.accent);
            }
            if response.left() {
                chosen = Some(match index.checked_sub(1) {
                    None => String::new(),
                    Some(index) => self.previews[index].file.to_string_lossy().into(),
                });
            }
        }
        let count = (self.previews.len() + 1).div_ceil(columns);
        rows.y += count as f32 * (height + gap) + 6.0;

        let text = t("Your own picture or video", "Vlastní obrázek nebo video");
        let hint = "/home/…/picture.jpg";
        let help = t(
            "Those in ~/Pictures and ~/Videos/Wallpapers show up above.",
            "Ty z ~/Pictures a ~/Videos/Wallpapers se ukážou výše.",
        );
        let row = rows.row(ui, text, help, 300.0);
        let path = &mut self.texts.wallpaper;
        ui.field("wallpaper", row, path, hint, false, false);
        let focused = ui.memory.focus == Some(id("wallpaper"));
        if focused && ui.input.key == Some(Key::Enter) {
            let path = path.trim();
            let full = full_path(path);
            if full.is_file() || path.is_empty() || parse(path).is_some() {
                chosen = Some(full.to_string_lossy().into());
                self.status.error = None;
            } else {
                let text = t("There is no such picture:", "Takový obrázek neexistuje:");
                self.status.error = Some(format!("{text} {path}"));
            }
            ui.memory.again = true;
        }
        if let Some(chosen) = chosen {
            self.texts.wallpaper = chosen.clone();
            look.wallpaper = chosen;
        }
        rows.message(ui, &self.status);
        if live::is_video(&self.config.look.wallpaper) && !installed("ffmpeg") {
            let text = t(
                "Videos need the program ffmpeg. Install it with your package manager.",
                "Videa potřebují program ffmpeg. Nainstalujte ho správcem balíčků.",
            );
            rows.problem(ui, text);
        }
    }
}
