// SPDX-License-Identifier: GPL-3.0-only

//! The page "Personalization": wallpaper, colors and fonts.

use std::{
    env, fs,
    path::{Path, PathBuf},
    thread,
};

use desktop::{
    canvas::Rect,
    config::Fit,
    icons::scaled,
    lang::t,
    theme::{ACCENTS, PLAIN, parse},
    ui::{Key, SMALL, Ui},
};
use smithay_client_toolkit::reexports::calloop::channel::Sender;
use tiny_skia::Pixmap;

use crate::{Loaded, Settings, rows::Rows};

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
pub fn load_previews(sender: &Sender<Loaded>) {
    let sender = sender.clone();
    thread::spawn(move || {
        let mut files = Vec::new();
        if let Some(home) = env::home_dir() {
            find_pictures(&home.join("Pictures"), 2, &mut files);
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
        if !["jpg", "jpeg", "png", "webp"].contains(&ending.to_lowercase().as_str()) {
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

fn preview(file: &Path) -> Option<Pixmap> {
    let image = image::ImageReader::open(file).ok()?;
    let image = image.with_guessed_format().ok()?.decode().ok()?;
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

impl Settings {
    pub fn look_page(&mut self, ui: &mut Ui, rows: &mut Rows) {
        rows.title(ui, t("Colors", "Barvy"));
        let look = &mut self.config.look;
        let mut mode = !look.dark as usize;
        let labels = [t("Dark", "Tmavý"), t("Light", "Světlý")];
        let text = t("Mode", "Režim");
        if rows.choices(ui, text, "", &labels, &mut mode) {
            look.dark = mode == 0;
        }
        let row = rows.row(ui, t("Accent color", "Barva zvýraznění"), "", 392.0);
        for (index, accent) in ACCENTS.iter().enumerate() {
            let place = Rect::new(
                row.x + index as f32 * 28.0,
                row.middle().1 - 11.0,
                22.0,
                22.0,
            );
            if color(ui, ("accent", index), place, accent, look.accent == *accent) {
                look.accent = accent.to_string();
                self.texts.accent = look.accent.clone();
            }
        }
        let field = Rect::new(row.right() - 104.0, row.middle().1 - 15.0, 104.0, 30.0);
        let changed = ui.field(
            "accent text",
            field,
            &mut self.texts.accent,
            "#4cc2ff",
            false,
            false,
        );
        if changed && parse(&self.texts.accent).is_some() {
            look.accent = self.texts.accent.clone();
        }

        rows.title(ui, t("Wallpaper", "Tapeta"));
        let mut chosen = None;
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

        let place = rows.open(ui);
        rows.y += 6.0;
        let gap = 10.0;
        let (width, height) = (PREVIEW.0 as f32, PREVIEW.1 as f32);
        let columns = ((place.width + gap) / (width + gap)).floor().max(1.0) as usize;
        for index in 0..=self.previews.len() {
            let x = place.x + (index % columns) as f32 * (width + gap);
            let y = rows.y + (index / columns) as f32 * (height + gap);
            let area = Rect::new(x, y, width, height);
            let response = ui.touch(("preview", index), area);
            let selected = match index.checked_sub(1) {
                None => {
                    ui.fill(area, 0.0, ui.theme.card);
                    ui.fill(
                        area,
                        0.0,
                        desktop::theme::with_opacity(ui.theme.accent, 0.35),
                    );
                    let style = ui.style(SMALL);
                    let text = t("Gradient", "Přechod");
                    ui.text(area, desktop::ui::Align::Center, style, text);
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

        let text = t("Your own picture", "Vlastní obrázek");
        let hint = "/home/…/picture.jpg";
        let help = t(
            "Its path. Pictures in ~/Pictures show up above by themselves.",
            "Cesta k němu. Obrázky v ~/Pictures se výše ukážou samy.",
        );
        let row = rows.row(ui, text, help, 300.0);
        let path = &mut self.texts.wallpaper;
        ui.field("wallpaper", row, path, hint, false, false);
        let focused = ui.memory.focus == Some(desktop::ui::id("wallpaper"));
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

        rows.title(ui, t("Style", "Styl"));
        let text = t("Round corners", "Zaoblené rohy");
        rows.slider(ui, text, (0.0, 20.0), 1.0, &mut look.corners);
        let text = t("Font", "Písmo");
        let help = t("Press Enter to use it", "Potvrďte klávesou Enter");
        if rows.field(ui, text, help, "Noto Sans", &mut self.texts.font) {
            look.font = self.texts.font.trim().into();
        }
        let text = t("App icons", "Ikony aplikací");
        if rows.field(ui, text, help, "breeze-dark", &mut self.texts.icon_theme) {
            look.icon_theme = self.texts.icon_theme.trim().into();
        }
    }
}

/// Replaces "~" by the home folder.
pub fn full_path(path: &str) -> PathBuf {
    match (path.trim().strip_prefix("~/"), env::home_dir()) {
        (Some(rest), Some(home)) => home.join(rest),
        _ => path.trim().into(),
    }
}

/// A round button with a color.
fn color(ui: &mut Ui, name: (&str, usize), area: Rect, code: &str, selected: bool) -> bool {
    let response = ui.touch(name, area);
    let radius = area.w / 2.0;
    ui.fill(area, radius, parse(code).unwrap_or([0; 4]));
    if selected {
        ui.ring(area.inset(-3.0), radius + 3.0, 2.0, ui.theme.text);
    } else if response.hovered {
        ui.ring(area.inset(-3.0), radius + 3.0, 1.0, ui.theme.text_dim);
    } else {
        ui.outline(area, radius, ui.theme.border);
    }
    response.left()
}
